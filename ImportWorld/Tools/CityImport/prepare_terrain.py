"""Geospatial raster resampling and original ground-height preparation (no source edits)."""
import json
from pathlib import Path
import numpy as np
from PIL import Image

root=Path(__file__).resolve().parents[2];out=root/'Results/CityTerrain';out.mkdir(exist_ok=True)
scan=root/'Results/BoxScanner/20261203_200347_688090'
summary=json.loads((scan/'summary.json').read_text('utf8'))
full=json.loads((root/'Results/CityImport/SPB_Full_import/summary.json').read_text('utf8'))
sources=[]
for i,e in enumerate(summary['files']):
    d=json.loads((scan/e['result']).read_text('utf8'))
    m=next(m for m in d['measurements'] if m['name'].upper().startswith('EXPORT_OSM_MAPNIK'))
    folder=root/'ArtSource'/Path(e['source']).parent
    wld=list(map(float,(folder/'OSM_MAPNIK_WM.wld').read_text().split()))
    assert wld[1]==wld[2]==0 and wld[0]>0 and wld[3]<0
    w,h=Image.open(folder/'OSM_MAPNIK_WM.tif').size
    origin=[wld[4]+wld[0]*(w-1)/2-m['center_fbx_world_cm'][0]/100,wld[5]+wld[3]*(h-1)/2+m['center_fbx_world_cm'][2]/100]
    sources.append(dict(source=e['source'],image=str(folder/'OSM_MAPNIK_WM.tif'),origin=origin,wld=wld,width=w,height=h))
anchor=sources[0]['origin'];residuals=[]
for i,s in enumerate(sources):
    a=s['wld'];w=s['width'];h=s['height']
    s['bounds']=[a[4]-a[0]*.5-anchor[0],a[5]+a[3]*(h-.5)-anchor[1],a[4]+a[0]*(w-.5)-anchor[0],a[5]-a[3]*.5-anchor[1]]
    offset=full['registration']['offsets_fbx_cm'][i]
    residuals.append(float(np.linalg.norm([(s['origin'][0]-anchor[0])*100-offset[0],(s['origin'][1]-anchor[1])*100+offset[2]])))
assert max(residuals)<50,('Raster and building registration disagree',max(residuals))
print('Raster registration residual cm:',max(residuals),flush=True)
manifest=json.loads((root/'Results/CityImport/SPB_Full_import/manifest.json').read_text('utf8'))
mesh_bounds={}
for m in manifest['meshes']:
    v=np.asarray(m['triangles_cm']).reshape(-1,3)
    mesh_bounds[m['key']]=((v.min(0)+v.max(0))*.5,(v.max(0)-v.min(0))*.5)
quarantine=[];valid_bounds=[];instances=0
for b in manifest['batches']:
    c,e=mesh_bounds[b['mesh']];m=np.asarray(b['transforms']);centers=m[:,:3,:3]@c+m[:,:3,3];extents=np.abs(m[:,:3,:3])@e
    if np.any(np.abs(centers[:,:2])>20000000):
        assert len(m)==1 and b['mesh']=='box','Unexpected outlier requires review'
        quarantine.append('SPB_'+b['cell']+'_'+b['mesh']);continue
    valid_bounds.append([*(centers-extents).min(0)[:2]/100,*(centers+extents).max(0)[:2]/100]);instances+=len(m)
v=np.asarray(valid_bounds);rb=np.asarray([s['bounds'] for s in sources])
bounds=[min(v[:,0].min(),rb[:,0].min())-250,min(v[:,1].min(),rb[:,1].min())-250,max(v[:,2].max(),rb[:,2].max())+250,max(v[:,3].max(),rb[:,3].max())+250]
grounds=json.loads((out/'ground_surfaces.json').read_text('utf8'));grids=[]
for g in grounds:
    v=np.asarray(g['vertices_ue_m']);n=round(len(v)**.5);assert n*n==len(v)
    lo=v[:,:2].min(0);hi=v[:,:2].max(0);idx=np.rint((v[:,:2]-lo)/(hi-lo)*(n-1)).astype(int)
    assert len(set(map(tuple,idx)))==len(v),'Ground surface is not a regular grid'
    z=np.zeros((n,n));z[idx[:,1],idx[:,0]]=v[:,2];z[np.abs(z)<.05]=0
    grids.append(dict(source=g['source'],lo=lo,hi=hi,z=z,relief=float(z.max()-z.min())))
grids.sort(key=lambda g:g['relief'])
tiles=[];width=8192;height=4096;quads=504
for iy in range(2):
 for ix in range(2):
    x0=bounds[0]+(bounds[2]-bounds[0])*ix/2;x1=bounds[0]+(bounds[2]-bounds[0])*(ix+1)/2
    y0=bounds[1]+(bounds[3]-bounds[1])*iy/2;y1=bounds[1]+(bounds[3]-bounds[1])*(iy+1)/2
    image=Image.new('RGB',(width,height),(106,119,108))
    for s in sources:
        sx0,sy0,sx1,sy1=s['bounds']
        left=round((sx0-x0)/(x1-x0)*width);top=round((y1-sy1)/(y1-y0)*height)
        right=round((sx1-x0)/(x1-x0)*width);bottom=round((y1-sy0)/(y1-y0)*height)
        if right<=0 or left>=width or bottom<=0 or top>=height:continue
        with Image.open(s['image']) as source:
            resized=source.convert('RGBA').resize((right-left,bottom-top),Image.Resampling.LANCZOS)
            image.paste(resized,(left,top),resized)
    name=f'SPB_Map_{ix}_{iy}';image.save(out/(name+'.png'))
    xs=np.linspace(x0,x1,quads+1);ys=np.linspace(y0,y1,quads+1);z=np.zeros((quads+1,quads+1))
    for g in grids:
        lo,hi=g['lo'],g['hi'];maskx=(xs>=lo[0])&(xs<=hi[0]);masky=(ys>=lo[1])&(ys<=hi[1])
        if not maskx.any() or not masky.any():continue
        n=len(g['z']);u=(xs[maskx]-lo[0])/(hi[0]-lo[0])*(n-1);v=(ys[masky]-lo[1])/(hi[1]-lo[1])*(n-1)
        a=np.minimum(u.astype(int),n-2);b=np.minimum(v.astype(int),n-2);tx=u-a;ty=v-b
        h=(1-ty[:,None])*((1-tx)*g['z'][b[:,None],a]+tx*g['z'][b[:,None],a+1])+ty[:,None]*((1-tx)*g['z'][b[:,None]+1,a]+tx*g['z'][b[:,None]+1,a+1])
        z[np.ix_(masky,maskx)]=h
    encoded=np.rint(32768+z*128);assert encoded.min()>=0 and encoded.max()<=65535
    encoded.astype('<u2').tofile(out/(name+'.r16'))
    tiles.append(dict(name=name,texture='/Game/ThirdPerson/CityGenerated/SPB_Terrain/'+name,bounds_cm=[x0*100,y0*100,x1*100,y1*100],height_file=str(out/(name+'.r16')),quads=quads,height_min_m=float(z.min()),height_max_m=float(z.max())))
    print('Prepared',name,'bounds m',[x0,y0,x1,y1],flush=True)
result=dict(tiles=tiles,quarantine=quarantine,valid_instances=instances,bounds_m=bounds,registration_max_residual_cm=max(residuals),sources=sources,height_sources=[{'source':g['source'],'relief_m':g['relief']} for g in grids])
(out/'terrain.json').write_text(json.dumps(result,indent=2),encoding='utf8')
print(json.dumps({k:v for k,v in result.items() if k not in ('sources','height_sources')},indent=2))
