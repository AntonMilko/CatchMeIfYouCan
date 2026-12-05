import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import numpy as np

from box_measurements import measure_box
from dedup_geometry import (canonicalize, closest_surface, compare_surfaces,
                            features, pack, polygons, triangulate, yaw)
from scan_boxes import scan_file
from scan_duplicates import candidate_query, connect, getmeta, match, report_outputs, schema, setmeta
from test_scan_boxes import cube, encode_faces, fixture, prism


def shape(outline=None):
    vertices,faces=cube() if outline is None else prism(outline)
    return vertices/100,faces


class GeometryTests(unittest.TestCase):
    def test_nearest_triangle_inside_and_outside(self):
        triangles=np.array([[[0.,0,0],[1,0,0],[0,1,0]]])
        distance,points=closest_surface(np.array([[.2,.2,1],[2.,0,0]]),triangles)
        np.testing.assert_allclose(distance,[1,1])
        np.testing.assert_allclose(points,[[.2,.2,0],[1,0,0]])

    def test_concave_triangulation_does_not_fill_notch(self):
        v,f=shape([(0,0),(2000,0),(2000,500),(500,500),(500,1000),(0,1000)])
        triangles=triangulate(v,f)
        self.assertAlmostEqual(features(v,triangles)[3],730,places=8)
        d,_=closest_surface(np.array([[15.,8,8]]),triangles)
        self.assertAlmostEqual(d[0],3,places=8)

    def test_exact_key_ignores_order_winding_and_quarter_turn(self):
        v,f=shape();v-=v.mean(axis=0)
        key,_,_=canonicalize(v,f)
        permutation=np.array([3,5,0,2,6,1,7,4])
        inverse=np.argsort(permutation)
        changed=[list(reversed([int(inverse[i]) for i in face])) for face in reversed(f)]
        other,_,_=canonicalize((v@yaw(np.pi/2).T)[permutation],changed)
        self.assertEqual(key,other)

    def test_exact_key_does_not_merge_different_connectivity(self):
        v,f=shape();v-=v.mean(axis=0)
        self.assertNotEqual(canonicalize(v,f)[0],canonicalize(v,f[1:])[0])

    def test_arbitrary_rotation_and_translation_alignment(self):
        v,f=shape([(0,0),(2000,0),(2000,500),(500,500),(500,1000),(0,1000)])
        v-=np.mean(v,axis=0);triangles=triangulate(v,f)
        r=yaw(.17);shift=np.array([.4,-.2,.08])
        moved=v@r.T+shift
        result=compare_surfaces(v,triangles,moved,triangulate(moved,f),48)
        self.assertLess(result['max_m'],.03)

    def test_slight_angle_difference_is_measured(self):
        v,f=shape();v-=v.mean(axis=0)
        other=v.copy();other[6,0]-=.08
        result=compare_surfaces(v,triangulate(v,f),other,triangulate(other,f),48)
        self.assertGreater(result['max_m'],.01)
        self.assertLess(result['max_m'],.3)

    def test_missing_roof_is_not_exact_surface_match(self):
        v,f=shape();v-=v.mean(axis=0)
        result=compare_surfaces(v,triangulate(v,f),v,triangulate(v,[f[0],*f[2:]]),64)
        self.assertGreater(result['max_m'],1)

    def test_different_tessellation_same_surface(self):
        v,f=shape();v-=v.mean(axis=0)
        t=triangulate(v,f)
        subdivided=[]
        for a,b,c in t:
            center=(a+b+c)/3
            subdivided.extend([[a,b,center],[b,c,center],[c,a,center]])
        result=compare_surfaces(v,t,v,np.array(subdivided),48)
        self.assertLess(result['max_m'],1e-6)

    def test_global_index_ignores_vertex_count_and_includes_near_features(self):
        ids=np.array([1,2,3,4])
        values=np.array([[20,10,8],[25,11,8],[40,10,8],[20,30,8]],float)
        order=np.argsort(values[:,0])
        result=candidate_query(1,values[0],ids,values,values[order,0],order,3)
        np.testing.assert_array_equal(result,[2])

    def test_proposals_do_not_chain(self):
        with tempfile.TemporaryDirectory() as temp:
            db=connect(Path(temp)/'catalog.sqlite3');schema(db)
            setmeta(db,'config',{});setmeta(db,'matching_complete',True)
            for sid in (1,2,3):
                db.execute('INSERT INTO shapes(id,fingerprint,geometry) VALUES (?,?,?)',(sid,str(sid),b''))
                record=json.dumps({'canonical_metres_to_fbx_world_cm':np.eye(4).tolist()})
                db.execute('INSERT INTO placements(source,geometry_id,model_id,name,kind,shape_id,record) VALUES (?,?,?,?,?,?,?)',('test',sid,sid,str(sid),'mesh',sid,record))
            for a,b in ((1,2),(2,3)):
                db.execute('INSERT INTO near_pairs VALUES (?,?,?,?,?,?)',(a,b,.1,.1,.1,'{}'))
            db.commit()
            report_outputs(db,Path(temp),True,lambda _:None)
            rows=db.execute('SELECT shape_id,representative FROM proposals WHERE tolerance=.1 ORDER BY shape_id').fetchall()
            self.assertEqual(rows,[(1,1),(2,1),(3,3)])
            db.close()

    def test_cli_exact_group_and_resume(self):
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp)/'sources';root.mkdir()
            scan=Path(temp)/'scan';scan.mkdir()
            entries=[]
            for n in (1,2):
                path=root/f'asset{n}.fbx'
                vertices,faces=cube()
                vertices[6,0]-=.1
                with patch('test_scan_boxes.cube',return_value=(vertices,faces)):
                    fixture(path,7400 if n==1 else 7500)
                report=scan_file(path,argparse.Namespace(),lambda _:None)
                report_path=scan/f'{n}.json';report_path.write_text(json.dumps(report),encoding='utf8')
                entries.append({'source':path.name,'result':report_path.name})
            summary={'status':'complete','errors':[],'root':str(root),'files':entries}
            (scan/'summary.json').write_text(json.dumps(summary),encoding='utf8')
            work=Path(temp)/'work';script=Path(__file__).with_name('scan_duplicates.py')
            cmd=[sys.executable,str(script),'--scan',str(scan),'--work',str(work),'--cube-tolerance-m','0','--workers','1','--samples','16']
            for _ in range(2):
                result=subprocess.run(cmd,capture_output=True,text=True,timeout=45)
                self.assertEqual(result.returncode,0,result.stdout+result.stderr)
                saved=json.loads((work/'summary.json').read_text('utf8'))
                self.assertEqual(saved['counts']['mesh'],2)
                self.assertEqual(saved['numerical_exact_unique_meshes'],1)

    def test_matching_resume_does_not_skip_truncated_batch(self):
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/'catalog.sqlite3'
            db=connect(path);schema(db)
            for sid in (1,2,3):
                v,f=shape();v-=v.mean(axis=0);v[6,0]-=sid*.01
                t=triangulate(v,f);d,w,h,area=features(v,t)
                db.execute('INSERT INTO shapes VALUES (?,?,?,?,?,?,?,?,?)',
                           (sid,str(sid),d,w,h,area,len(v),len(t),pack(v,t)))
            db.commit()
            args=argparse.Namespace(workers=1,samples=16,review_radius_m=3.,batch_size=32,max_pairs=1)
            self.assertFalse(match(db,path,args,lambda _:None))
            self.assertEqual(getmeta(db,'matching_progress')['done'],1)
            args.max_pairs=None
            self.assertTrue(match(db,path,args,lambda _:None))
            self.assertEqual(getmeta(db,'matching_progress')['done'],3)
            self.assertEqual(db.execute('SELECT count(*) FROM near_pairs').fetchone()[0],3)
            db.close()


if __name__=='__main__':
    unittest.main(verbosity=2)
