"""Global resumable geometry deduplication; input assets are read-only.

Only numerical-exact matches form definitive groups. Approximate groups are
review proposals based on finite surface sampling, never automatic replacements.
"""
from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
import csv
from datetime import datetime
from functools import lru_cache
import hashlib
import json
import math
import os
from pathlib import Path
import sqlite3
import sys
import time
import traceback

os.environ.setdefault('OPENBLAS_NUM_THREADS','1')
os.environ.setdefault('OMP_NUM_THREADS','1')
import numpy as np

from scan_boxes import FbxReader, atomic_json
from dedup_geometry import canonicalize, compare_surfaces, features, pack, polygons, triangulate, unpack

VERSION = 1
WORKER_DB = None
WORKER_SAMPLES = 96


def connect(path, readonly=False):
    db = sqlite3.connect(path.resolve().as_uri()+'?mode=ro', uri=True) if readonly else sqlite3.connect(path)
    db.execute('PRAGMA busy_timeout=60000')
    if not readonly:
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('PRAGMA synchronous=FULL')
    return db


def schema(db):
    db.executescript('''
    CREATE TABLE IF NOT EXISTS metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS files(source TEXT PRIMARY KEY,status TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shapes(id INTEGER PRIMARY KEY,fingerprint TEXT UNIQUE NOT NULL,
      diameter REAL,width REAL,height REAL,area REAL,vertices INTEGER,triangles INTEGER,geometry BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS placements(id INTEGER PRIMARY KEY,source TEXT,geometry_id INTEGER,
      model_id INTEGER,name TEXT,kind TEXT,shape_id INTEGER,record TEXT,
      UNIQUE(source,geometry_id,model_id));
    CREATE INDEX IF NOT EXISTS placement_shape ON placements(shape_id);
    CREATE INDEX IF NOT EXISTS placement_kind ON placements(kind);
    CREATE TABLE IF NOT EXISTS near_pairs(a INTEGER,b INTEGER,max_m REAL,p95_m REAL,rms_m REAL,
      result TEXT,PRIMARY KEY(a,b));
    CREATE INDEX IF NOT EXISTS near_pair_b ON near_pairs(b,max_m);
    CREATE INDEX IF NOT EXISTS near_pair_a ON near_pairs(a,max_m);
    CREATE TABLE IF NOT EXISTS errors(stage TEXT,source TEXT,object_id TEXT,description TEXT);
    CREATE TABLE IF NOT EXISTS proposals(tolerance REAL,shape_id INTEGER,representative INTEGER,
      PRIMARY KEY(tolerance,shape_id));
    ''')


def setmeta(db, key, value):
    db.execute('INSERT OR REPLACE INTO metadata VALUES (?,?)',(key,json.dumps(value)))


def getmeta(db, key, default=None):
    row=db.execute('SELECT value FROM metadata WHERE key=?',(key,)).fetchone()
    return json.loads(row[0]) if row else default


def relocated_config(config, project):
    """Translate historical catalogue metadata without changing its geometry."""
    relocation=project/'Results/Relocation'
    if config is None or not (relocation/'hashes.json').exists():
        return config
    config=dict(config)
    scan=str(config.get('scan','')).replace('\\','/')
    for rule in json.loads((relocation/'paths.json').read_text('utf-8-sig')):
        old=rule['Old'].replace('\\','/').rstrip('/')
        if scan.casefold()==old.casefold() or scan.casefold().startswith(old.casefold()+'/'):
            config['scan']=str(Path(rule['New'])/scan[len(old):].lstrip('/'))
            break
    hashes=json.loads((relocation/'hashes.json').read_text('utf-8-sig'))
    config['summary_sha256']=hashes.get(config.get('summary_sha256'),config.get('summary_sha256'))
    return config


def surface_warning(m):
    c=m['approx_face_coverage']
    return not (all(abs(c[i]-1)<=.02 for i in (0,1,2,3,5)) and
                (c[4]<=.001 or abs(c[4]-1)<=.02) and m['nonmanifold_edges']==0 and
                m['connected_components']==1 and m['degenerate_faces']==0)


def cube_candidate(m, tolerance):
    return m['source_vertex_count']==8 and m['quadrilateral_envelope'] and m['max_deviation_m']<=tolerance


def extract(report, source, db, cube_tolerance, log):
    if db.execute('SELECT 1 FROM files WHERE source=? AND status="complete"',(source,)).fetchone():
        log('RESUME: extraction already saved: '+source)
        return
    wanted=[m for m in report['measurements'] if not cube_candidate(m,cube_tolerance)
            and not m['name'].upper().startswith('EXPORT_OSM_MAPNIK')]
    nodes=FbxReader(Path(report['source']),log).read() if wanted else []
    objects=next((n[2] for n in nodes if n[0]=='Objects'),[])
    geometries={int(n[1][0]):n for n in objects if n[0]=='Geometry'}
    unit=float(report['settings'].get('UnitScaleFactor',[1])[0])
    counts=Counter();last=time.monotonic();started=last
    with db:
        for i,m in enumerate(report['measurements'],1):
            sid=None
            saved=dict(m)
            if m['name'].upper().startswith('EXPORT_OSM_MAPNIK'):
                kind='map_underlay'
            elif cube_candidate(m,cube_tolerance):
                kind='cube'
                saved['surface_warning']=surface_warning(m)
            else:
                kind='mesh'
                try:
                    geo=geometries[m['geometry_id']]
                    children={c[0]:c[1] for c in geo[2]}
                    raw=np.asarray(children['Vertices'][0]).reshape(-1,3)
                    matrix=np.array(m['model_world_matrix_source_units'])
                    world=(raw@matrix[:3,:3].T+matrix[:3,3])*unit
                    axes=np.array(m['axes_fbx_world_columns'])
                    local=(world-np.array(m['center_fbx_world_cm']))@axes/100
                    faces=polygons(children['PolygonVertexIndex'][0],len(local))
                    fingerprint,vertices,canonical_rotation=canonicalize(local,faces)
                    row=db.execute('SELECT id FROM shapes WHERE fingerprint=?',(fingerprint,)).fetchone()
                    if row:
                        sid=row[0]
                    else:
                        triangles=triangulate(vertices,faces)
                        diameter,width,height,area=features(vertices,triangles)
                        if not all(math.isfinite(x) for x in (diameter,width,height,area)):
                            raise ValueError('Nonfinite shape features')
                        cursor=db.execute('INSERT INTO shapes(fingerprint,diameter,width,height,area,vertices,triangles,geometry) VALUES (?,?,?,?,?,?,?,?)',
                            (fingerprint,diameter,width,height,area,len(vertices),len(triangles),pack(vertices,triangles)))
                        sid=cursor.lastrowid
                    placement=np.eye(4)
                    placement[:3,:3]=axes@canonical_rotation.T*100
                    placement[:3,3]=m['center_fbx_world_cm']
                    saved['canonical_metres_to_fbx_world_cm']=placement.tolist()
                except Exception as error:
                    kind='unresolved_mesh'
                    saved['error']=str(error)
                    db.execute('INSERT INTO errors VALUES (?,?,?,?)',('extraction',source,str(m['geometry_id']),traceback.format_exc()))
                    log(f'WARNING geometry {m["geometry_id"]}: {error}; preserved for separate import')
            db.execute('INSERT INTO placements(source,geometry_id,model_id,name,kind,shape_id,record) VALUES (?,?,?,?,?,?,?)',
                (source,m['geometry_id'],m['model_id'],m['name'],kind,sid,json.dumps(saved,ensure_ascii=False)))
            counts[kind]+=1
            if i%500==0 or time.monotonic()-last>=5:
                log(f'Extraction {i:,}/{len(report["measurements"]):,}; remaining {len(report["measurements"])-i:,}; '+
                    f'cubes {counts["cube"]:,}; meshes {counts["mesh"]:,}; elapsed {time.monotonic()-started:.0f}s')
                last=time.monotonic()
        for m in report['unmeasured']:
            db.execute('INSERT INTO placements(source,geometry_id,model_id,name,kind,record) VALUES (?,?,?,?,?,?)',
                (source,m['geometry_id'],m['model_id'],m['name'],'unmeasured',json.dumps(m,ensure_ascii=False)))
        db.execute('INSERT OR REPLACE INTO files VALUES (?,?)',(source,'complete'))
    log(f'Extraction saved: {source}: {dict(counts)}')


def worker_init(path,samples):
    global WORKER_DB,WORKER_SAMPLES
    WORKER_DB=connect(Path(path),readonly=True)
    WORKER_SAMPLES=samples


@lru_cache(maxsize=128)
def worker_geometry(sid):
    row=WORKER_DB.execute('SELECT geometry FROM shapes WHERE id=?',(sid,)).fetchone()
    return unpack(row[0])


def worker_compare(pair):
    a,b=pair
    try:
        va,ta=worker_geometry(a);vb,tb=worker_geometry(b)
        return a,b,compare_surfaces(va,ta,vb,tb,WORKER_SAMPLES),None
    except Exception:
        return a,b,None,traceback.format_exc()


def candidate_query(sid, feature, ids, values, sorted_diameters, diameter_order, radius):
    # Height span, horizontal diameter and minimum caliper width are invariant
    # under yaw/translation. Each differs by <=2*d for true Hausdorff distance d.
    # This keeps a generous global candidate set; vertex counts/area NEVER filter it.
    lo=np.searchsorted(sorted_diameters,feature[0]-2*radius-1e-6,'left')
    hi=np.searchsorted(sorted_diameters,feature[0]+2*radius+1e-6,'right')
    indices=diameter_order[lo:hi]
    v=values[indices]
    mask=(ids[indices]>sid)&(np.abs(v[:,1]-feature[1])<=2*radius+1e-6)&(np.abs(v[:,2]-feature[2])<=2*radius+1e-6)
    return np.sort(ids[indices[mask]])


def match(db,path,args,log):
    rows=db.execute('SELECT id,diameter,width,height FROM shapes ORDER BY id').fetchall()
    if not rows:
        setmeta(db,'matching_complete',True);db.commit();return True
    ids=np.array([r[0] for r in rows],dtype=np.int64)
    values=np.array([r[1:] for r in rows])
    order=np.argsort(values[:,0]);diameters=values[order,0]
    total=getmeta(db,'candidate_count')
    if total is None:
        total=0
        for i,(sid,feature) in enumerate(zip(ids,values)):
            total+=len(candidate_query(sid,feature,ids,values,diameters,order,args.review_radius_m))
            if i%1000==0:
                log(f'Global index {i:,}/{len(ids):,}; candidate pairs counted {total:,}')
        setmeta(db,'candidate_count',total);db.commit()
    progress=getmeta(db,'matching_progress',{'index':0,'last_b':0,'done':0})
    log(f'GLOBAL MATCH: {len(ids):,} numerical-exact shape groups; {total:,} broad candidate pairs; {progress["done"]:,} already checked')
    executor=ProcessPoolExecutor(max_workers=args.workers,initializer=worker_init,initargs=(str(path),args.samples))
    run_pairs=0;start=time.monotonic();last_log=start
    try:
        for i in range(progress['index'],len(ids)):
            sid=int(ids[i])
            candidates=candidate_query(sid,values[i],ids,values,diameters,order,args.review_radius_m)
            if i==progress['index']:
                candidates=candidates[candidates>progress['last_b']]
            for offset in range(0,len(candidates),args.batch_size):
                batch=[(sid,int(b)) for b in candidates[offset:offset+args.batch_size]]
                if args.max_pairs:
                    batch=batch[:max(0,args.max_pairs-run_pairs)]
                    if not batch:
                        log('Validation pair limit reached; run is PARTIAL, resumable')
                        return False
                # map yields in stable order; each batch + cursor commits atomically.
                pending=executor.map(worker_compare,batch,chunksize=1)
                with db:
                    for a,b,result,error in pending:
                        if error:
                            db.execute('INSERT INTO errors VALUES (?,?,?,?)',('comparison','',f'{a}:{b}',error))
                        elif result['p95_m']<=args.review_radius_m:
                            db.execute('INSERT OR REPLACE INTO near_pairs VALUES (?,?,?,?,?,?)',
                                (a,b,result['max_m'],result['p95_m'],result['rms_m'],json.dumps(result)))
                    progress={'index':i,'last_b':batch[-1][1],'done':progress['done']+len(batch)}
                    setmeta(db,'matching_progress',progress)
                run_pairs+=len(batch)
                elapsed=time.monotonic()-start
                if time.monotonic()-last_log>=5 or offset+len(batch)>=len(candidates):
                    rate=run_pairs/max(elapsed,.001)
                    eta=(total-progress['done'])/max(rate,1e-9)/3600
                    near=db.execute('SELECT count(*) FROM near_pairs').fetchone()[0]
                    log(f'Shapes {i+1:,}/{len(ids):,}; pairs {progress["done"]:,}/{total:,}; remaining {total-progress["done"]:,}; '+
                        f'near pairs {near:,}; {rate:.2f} pairs/s; ETA {eta:.1f}h')
                    last_log=time.monotonic()
                if args.max_pairs and run_pairs>=args.max_pairs:
                    log('Validation pair limit reached; run is PARTIAL, resumable')
                    return False
            progress={'index':i+1,'last_b':0,'done':progress['done']}
            setmeta(db,'matching_progress',progress);db.commit()
        setmeta(db,'matching_complete',True);db.commit()
        return True
    finally:
        if sys.exc_info()[0] is not None and hasattr(executor,'terminate_workers'):
            executor.terminate_workers()
        else:
            executor.shutdown(wait=True,cancel_futures=True)


def report_outputs(db,work,complete,log):
    kinds=dict(db.execute('SELECT kind,count(*) FROM placements GROUP BY kind'))
    shape_ids=[r[0] for r in db.execute('SELECT id FROM shapes ORDER BY id')]
    matching_complete=bool(getmeta(db,'matching_complete',False))
    data={'version':VERSION,'status':'complete' if complete and matching_complete else 'partial',
          'configuration':getmeta(db,'config'),'counts':kinds,'numerical_exact_unique_meshes':len(shape_ids),
          'numerical_exact_repeated_placements':kinds.get('mesh',0)-len(shape_ids),
          'candidate_pairs':getmeta(db,'candidate_count'), 'progress':getmeta(db,'matching_progress'),
          'review_pairs':db.execute('SELECT count(*) FROM near_pairs').fetchone()[0],
          'errors':db.execute('SELECT count(*) FROM errors').fetchone()[0],
          'approximate_matches_are_review_only':True,
          'limitations':['Finite surface sampling, not continuous Hausdorff distance',
            'Four yaw starts with ICP can have local minima; no scale/reflection matching',
            'Counts describe geometry/placements, not semantically verified buildings',
            'Tile coordinate origins are not reconciled; physical location duplicates are not removed',
            'Additional triangulation failures remain unresolved meshes, never silently discarded']}
    if data['errors'] and data['status']=='complete':
        data['status']='complete_with_errors'
    if getmeta(db,'config').get('file_limit') and data['status']=='complete':
        data['status']='complete_validation_subset'
    warnings=0
    for record, in db.execute('SELECT record FROM placements WHERE kind="cube"'):
        warnings+=bool(json.loads(record).get('surface_warning'))
    data['cube_surface_warnings']=warnings
    if complete:
        with (work/'exact_groups.jsonl').open('w',encoding='utf8') as f:
            for sid in shape_ids:
                members=[{'source':r[0],'geometry_id':r[1],'model_id':r[2],'name':r[3],
                          'canonical_metres_to_fbx_world_cm':json.loads(r[4])['canonical_metres_to_fbx_world_cm']}
                         for r in db.execute('SELECT source,geometry_id,model_id,name,record FROM placements WHERE shape_id=?',(sid,))]
                f.write(json.dumps({'shape_id':sid,'representative':members[0],'placements':members},ensure_ascii=False)+'\n')
        with (work/'near_pairs.csv').open('w',encoding='utf-8-sig',newline='') as f:
            writer=csv.writer(f);writer.writerow(['shape_a','shape_b','sample_max_m','sample_p95_m','sample_rms_m'])
            writer.writerows(db.execute('SELECT a,b,max_m,p95_m,rms_m FROM near_pairs ORDER BY max_m'))
        scenarios=[]
        for threshold in (.01,.05,.1,.25,.5,1,2,3):
            assigned={}
            for representative in shape_ids:
                if representative in assigned:
                    continue
                assigned[representative]=representative
                # Query neighbours through disk indexes; do not load millions of
                # pair edges into RAM just to produce proposed groups.
                neighbours=db.execute('''SELECT b FROM near_pairs WHERE a=? AND max_m<=?
                    UNION SELECT a FROM near_pairs WHERE b=? AND max_m<=? ORDER BY 1''',
                    (representative,threshold,representative,threshold))
                for member, in neighbours:
                    if member not in assigned:
                        assigned[member]=representative
            with db:
                db.execute('DELETE FROM proposals WHERE tolerance=?',(threshold,))
                db.executemany('INSERT INTO proposals VALUES (?,?,?)',((threshold,sid,rep) for sid,rep in assigned.items()))
            scenarios.append({'tolerance_m':threshold,'proposed_unique_meshes':len(set(assigned.values())),
                              'review_only':True,'group_rule':'every member matches its representative directly'})
        data['review_group_scenarios']=scenarios
    atomic_json(work/'summary.json',data)
    log(f'REPORT: {data["status"]}; counts {kinds}; numerical-exact unique shapes {len(shape_ids):,}; errors {data["errors"]}')


def main():
    project=Path(__file__).resolve().parents[2]
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--scan',type=Path,default=project/'Results/BoxScanner/20261203_200347_688090')
    parser.add_argument('--work',type=Path,default=project/'Results/BuildingDedup/saint_petersburg_3m_v1')
    parser.add_argument('--cube-tolerance-m',type=float,default=3.)
    parser.add_argument('--review-radius-m',type=float,default=3.,help='Candidate search ceiling; NOT permission to merge')
    parser.add_argument('--samples',type=int,default=96)
    parser.add_argument('--workers',type=int,default=max(1,min(4,(os.cpu_count() or 2)//2)))
    parser.add_argument('--batch-size',type=int,default=32)
    parser.add_argument('--file-limit',type=int,help='Validation only; use separate work directory')
    parser.add_argument('--max-pairs',type=int,help='Validation only; stop partially, resumable')
    args=parser.parse_args()
    db=None;lock=None;logfile=None
    try:
        if args.cube_tolerance_m<0 or args.review_radius_m<=0 or args.samples<16 or args.workers<1 or args.batch_size<1:
            raise ValueError('Invalid limits')
        work=args.work.resolve();work.mkdir(parents=True,exist_ok=True)
        lock=(work/'run.lock').open('a+b')
        lock.seek(0);lock.write(b'0');lock.flush();lock.seek(0)
        if os.name=='nt':
            import msvcrt
            msvcrt.locking(lock.fileno(),msvcrt.LK_NBLCK,1)
        else:
            import fcntl
            fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        logfile=(work/'scan.log').open('a',encoding='utf8',buffering=1)
        def log(message):
            line=f'[{datetime.now():%Y-%m-%d %H:%M:%S}] {message}'
            print(line,flush=True);logfile.write(line+'\n')
        scan=args.scan.resolve();summary_path=scan/'summary.json'
        summary=json.loads(summary_path.read_text('utf8'))
        if summary.get('status')!='complete' or summary.get('errors'):
            raise ValueError('Box measurements must be complete without file errors')
        expected={str((Path(summary['root'])/e['source']).resolve()) for e in summary['files']}
        actual={str(p.resolve()) for p in Path(summary['root']).rglob('*') if p.is_file() and p.suffix.lower()=='.fbx'}
        if actual!=expected:
            raise ValueError('FBX inventory changed: rerun box measurement before deduplication')
        config={'version':VERSION,'scan':str(scan),'summary_sha256':hashlib.sha256(summary_path.read_bytes()).hexdigest(),
                'cube_tolerance_m':args.cube_tolerance_m,'cube_scope':'8 vertices and quadrilateral envelope',
                'review_radius_m':args.review_radius_m,'samples':args.samples,'exact_grid_m':1e-6,'file_limit':args.file_limit}
        path=work/'catalog.sqlite3';db=connect(path);schema(db)
        previous=relocated_config(getmeta(db,'config'),project)
        if previous is not None and previous!=config:
            raise ValueError('Configuration changed; choose a different --work directory')
        setmeta(db,'config',config);db.commit()
        entries=summary['files'][:args.file_limit] if args.file_limit else summary['files']
        log(f'START/RESUME: {len(entries)} FBX files; workers {args.workers}; cube limit {args.cube_tolerance_m}m; review search ceiling {args.review_radius_m}m')
        log('Approximate pairs/groups are REVIEW ONLY. No source assets are modified. Absolute tile positions are not used for shape matching.')
        for i,entry in enumerate(entries,1):
            report=json.loads((scan/entry['result']).read_text('utf8'))
            stat=Path(report['source']).stat()
            if stat.st_size!=report['source_size_bytes'] or stat.st_mtime_ns!=report['source_mtime_ns']:
                raise ValueError('Source FBX changed since measurement: '+report['source'])
            log(f'FILE {i}/{len(entries)}; remaining files {len(entries)-i}; {entry["source"]}')
            extract(report,entry['source'],db,args.cube_tolerance_m,log)
        report_outputs(db,work,False,log)
        complete=bool(getmeta(db,'matching_complete',False)) or match(db,path,args,log)
        report_outputs(db,work,complete,log)
        log('FINISHED. Results: '+str(work))
        return 0 if complete and not db.execute('SELECT count(*) FROM errors').fetchone()[0] else 2
    except KeyboardInterrupt:
        print('Interrupted. Committed checkpoints are preserved; rerun the same launcher to resume.',flush=True)
        return 130
    except Exception:
        traceback.print_exc()
        return 1
    finally:
        if db:db.close()
        if logfile:logfile.close()
        if lock:lock.close()


if __name__=='__main__':
    sys.exit(main())
