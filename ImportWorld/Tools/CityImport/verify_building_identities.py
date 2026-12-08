"""Validate geometry by stable building identity after material regrouping changes indices."""
import collections
import json
import unreal

def validate(actors,manifest,source_file):
    matrices={(b['cell'],b['mesh']):b['transforms'] for b in manifest['batches']}
    expected=collections.defaultdict(list)
    with source_file.open(encoding='utf8') as rows:
        for line in rows:
            r=json.loads(line);key=(r['source']+'|'+str(r['geometry_id'])+'|'+str(r['model_id'])).casefold()
            expected[key,r['mesh']].append(matrices[r['cell'],r['mesh']][r['instance_index']])
    bounds={}
    for mesh in manifest['meshes']:
        lo=[min(p[j] for t in mesh['triangles_cm'] for p in t) for j in range(3)]
        hi=[max(p[j] for t in mesh['triangles_cm'] for p in t) for j in range(3)]
        bounds[mesh['key']]=([(lo[j]+hi[j])*.5 for j in range(3)],[(hi[j]-lo[j])*.5 for j in range(3)])
    checked=0;max_error=0.;max_pivot=0.
    for actor in actors:
        c=actor.get_editor_property('instances');ids=actor.get_editor_property('building_ids')
        assert len(ids)==c.get_instance_count(),actor.get_actor_label()
        assert c.static_mesh is not None and c.get_material(0) is not None
        mesh=c.static_mesh.get_name()[3:];sign=-1 if actor.actor_has_tag('SPB_GEO_EAST_SOUTH_UP') else 1
        group_lo=[float('inf')]*3;group_hi=[-float('inf')]*3
        for index,identity in enumerate(ids):
            options=expected[str(identity).casefold(),mesh];assert options,(str(identity),mesh,'Unexpected instance')
            t=c.get_instance_transform(index,world_space=True);p=t.translation
            best=min(range(len(options)),key=lambda k:(options[k][0][3]-p.x)**2+(sign*options[k][1][3]-p.y)**2+(options[k][2][3]-p.z)**2)
            m=options.pop(best);points=[]
            for sample in ([0,0,0],[50,0,0],[0,50,0],[0,0,50]):
                actual=unreal.MathLibrary.transform_location(t,unreal.Vector(*sample));actual=[actual.x,actual.y,actual.z];points.append(actual)
                wanted=[sum(m[r][j]*sample[j] for j in range(3))+m[r][3] for r in range(3)];wanted[1]*=sign
                error=sum((x-y)**2 for x,y in zip(actual,wanted))**.5;max_error=max(max_error,error)
                assert error<.2,(str(identity),'Geometry changed',error)
            center,extent=bounds[mesh]
            for r in range(3):
                axes=[(points[j+1][r]-points[0][r])/50 for j in range(3)]
                mid=points[0][r]+sum(axes[j]*center[j] for j in range(3));radius=sum(abs(axes[j])*extent[j] for j in range(3))
                group_lo[r]=min(group_lo[r],mid-radius);group_hi[r]=max(group_hi[r],mid+radius)
            checked+=1
        if len(ids):
            p=actor.get_actor_location();error=sum((x-(group_lo[r]+group_hi[r])*.5)**2 for r,x in enumerate((p.x,p.y,p.z)))**.5
            max_pivot=max(max_pivot,error);assert error<.2,(actor.get_actor_label(),'Pivot changed',error)
    assert checked==manifest['statistics']['instances'] and not any(expected.values()),'Missing building parts'
    return checked,max_error,max_pivot
