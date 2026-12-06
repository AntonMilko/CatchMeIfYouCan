"""Reload the saved map, verify serialized batches and capture a real UE viewport."""
import json
import os
import time
import traceback
from pathlib import Path
import unreal

out=Path(os.environ.get('CITY_IMPORT_OUTPUT',str(Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityImport')))
report={'success':False}
no_render=os.environ.get('CITY_IMPORT_NO_RENDER')=='1'
try:
    if not no_render:unreal.EditorPythonScripting.set_keep_python_script_alive(True)
    manifest=json.loads(Path(os.environ.get('CITY_IMPORT_MANIFEST',str(out/'SPB_Test/manifest.json'))).read_text('utf8'))
    snapshot_path=os.environ.get('CITY_PRESERVE_SNAPSHOT')
    snapshot=json.loads(Path(snapshot_path).read_text('utf8')) if snapshot_path else None
    assert unreal.get_editor_subsystem(unreal.LevelEditorSubsystem).load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
    subsystem=unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    actors=subsystem.get_all_level_actors()
    batches={a.get_actor_label():a for a in actors if a.actor_has_tag('SPB_GENERATED_TEST_V2')}
    actor_batches=[a for a in actors if a.actor_has_tag('SPB_GENERATED_TEST_V2')]
    identities_ready=bool(actor_batches) and all(len(a.get_editor_property('building_ids'))==a.get_editor_property('instances').get_instance_count() for a in actor_batches)
    if identities_ready:
        import runpy
        validate=runpy.run_path(str(Path(__file__).parent/'verify_building_identities.py'))['validate']
        manifest_path=Path(os.environ.get('CITY_IMPORT_MANIFEST',str(out/'SPB_Test/manifest.json')))
        checked,max_error,max_pivot_error=validate(actor_batches,manifest,manifest_path.parent/'instance_sources.jsonl')
        report['stable_building_identity_check']=True
    else:
        assert len(batches)==len(manifest['batches'])
        checked=0;max_error=0.;max_pivot_error=0.
        mesh_bounds={}
        if no_render:
            for mesh in manifest['meshes']:
                lo=[min(p[j] for tri in mesh['triangles_cm'] for p in tri) for j in range(3)]
                hi=[max(p[j] for tri in mesh['triangles_cm'] for p in tri) for j in range(3)]
                mesh_bounds[mesh['key']]=([(lo[j]+hi[j])*.5 for j in range(3)],[(hi[j]-lo[j])*.5 for j in range(3)])
        for batch in manifest['batches']:
            label='SPB_'+batch['cell']+'_'+batch['mesh']
            actor=batches[label];component=actor.get_editor_property('instances')
            assert component.get_instance_count()==len(batch['transforms']),label
            assert component.static_mesh is not None,label
            pivot=actor.get_actor_location()
            if not no_render:
                bounds_center,bounds_extent=actor.get_actor_bounds(False)
                pivot_error=((pivot.x-bounds_center.x)**2+(pivot.y-bounds_center.y)**2+(pivot.z-bounds_center.z)**2)**.5
                max_pivot_error=max(max_pivot_error,pivot_error)
                assert pivot_error<0.2,(label,'Pivot is not at group bounds center',pivot_error)
            group_lo=[float('inf')]*3;group_hi=[-float('inf')]*3
            assert component.get_material(0).get_name()=='M_CityWorldGrid',label
            for index,matrix in enumerate(batch['transforms']):
                actual=component.get_instance_transform(index,world_space=True)
                basis_points=[]
                for sample_index,point in enumerate(([0,0,0],[50,0,0],[0,50,0],[0,0,50])):
                    p=unreal.MathLibrary.transform_location(actual,unreal.Vector(*point))
                    basis_points.append([p.x,p.y,p.z])
                    expected=[sum(matrix[r][j]*point[j] for j in range(3))+matrix[r][3] for r in range(3)]
                    if actor.actor_has_tag('SPB_GEO_EAST_SOUTH_UP'):expected[1]=-expected[1]
                    if snapshot is not None:expected=snapshot[label][index][sample_index]
                    error=sum((a-b)**2 for a,b in zip((p.x,p.y,p.z),expected))**.5
                    max_error=max(max_error,error)
                    assert error<0.2,(label,index,error)
                if no_render:
                    center,extent=mesh_bounds[batch['mesh']]
                    for r in range(3):
                        axes=[(basis_points[j+1][r]-basis_points[0][r])/50. for j in range(3)]
                        c=basis_points[0][r]+sum(axes[j]*center[j] for j in range(3))
                        e=sum(abs(axes[j])*extent[j] for j in range(3))
                        group_lo[r]=min(group_lo[r],c-e);group_hi[r]=max(group_hi[r],c+e)
                checked+=1
            if no_render:
                pivot_error=sum((v-(group_lo[r]+group_hi[r])*.5)**2 for r,v in enumerate((pivot.x,pivot.y,pivot.z)))**.5
                max_pivot_error=max(max_pivot_error,pivot_error)
                assert pivot_error<0.2,(label,'Pivot bounds check',pivot_error)
        assert checked==manifest['statistics']['instances']
    winding_triangles=0
    if hasattr(unreal,'ProceduralMeshLibrary'):
        paths=['/Engine/BasicShapes/Cube']+['/Game/ThirdPerson/CityGenerated/SPB_Test/SM_'+m['key'].replace('-','_') for m in manifest['meshes']]
        for path in paths:
            vertices,indices,normals,uvs,tangents=unreal.ProceduralMeshLibrary.get_section_from_static_mesh(unreal.load_asset(path),0,0)
            assert len(indices)>0,path
            for i in range(0,len(indices),3):
                a,b,c=[vertices[j] for j in indices[i:i+3]]
                normal=normals[indices[i]];u=b-a;v=c-a
                dot=(u.y*v.z-u.z*v.y)*normal.x+(u.z*v.x-u.x*v.z)*normal.y+(u.x*v.y-u.y*v.x)*normal.z
                assert dot<0,(path,i,'Winding differs from Unreal stock cube')
                winding_triangles+=1
    camera=next(a for a in actors if a.get_actor_label()=='SPB_TestOverview')
    viewport_location=camera.get_actor_location();viewport_rotation=camera.get_actor_rotation()
    if max(manifest['statistics']['area_bounds_ue_cm'][2]-manifest['statistics']['area_bounds_ue_cm'][0],manifest['statistics']['area_bounds_ue_cm'][3]-manifest['statistics']['area_bounds_ue_cm'][1])>150000:
        near=next(a for a in batches.values() if a.get_editor_property('instances').static_mesh.get_name()=='SM_box' and a.get_editor_property('instances').get_instance_count()>0 and not a.actor_has_tag('SPB_QUARANTINED_SOURCE'))
        focus=near.get_editor_property('instances').get_instance_transform(0,world_space=True).translation
        viewport_location=focus+unreal.Vector(-5000,-5000,4000)
        viewport_rotation=unreal.MathLibrary.find_look_at_rotation(viewport_location,focus)
    unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).set_level_viewport_camera_info(viewport_location,viewport_rotation)
    assert unreal.get_editor_subsystem(unreal.LevelEditorSubsystem).save_current_level()
    report.update({'success':True,'serialized_batch_actors':len(batches),'serialized_instances':checked,'max_transform_error_cm':max_error,'max_pivot_error_cm':max_pivot_error,'grid_cell_size_cm':100,'verified_winding_triangles':winding_triangles,'world':json.loads(unreal.CityImportLibrary.inspect_current_world())})
    (out/'verification.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    if no_render:
        report['preview_skipped']=True
        (out/'verification.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    else:
        # Only the overview render sees the complete region from above the normal
        # runtime cull distance. This is deliberately after saving the level.
        for actor in batches.values():actor.get_editor_property('instances').set_cull_distances(0,0)
        report['preview_distance_culling_disabled']=True
        screenshot=out/'SPB_Test_Overview.png'
        screenshot.unlink(missing_ok=True)
        world=unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).get_editor_world()
        target=unreal.RenderingLibrary.create_render_target2d(world,1600,1000,unreal.TextureRenderTargetFormat.RTF_RGBA8)
        capture=subsystem.spawn_actor_from_class(unreal.SceneCapture2D,camera.get_actor_location(),camera.get_actor_rotation())
        component=capture.get_component_by_class(unreal.SceneCaptureComponent2D)
        component.set_editor_property('texture_target',target)
        component.set_editor_property('capture_source',unreal.SceneCaptureSource.SCS_FINAL_COLOR_LDR)
        component.set_editor_property('fov_angle',70.)
        component.set_editor_property('capture_every_frame',True)
        started=time.monotonic()
        # A near view makes the metric checker readable; it should average out in the overview.
        detail=None
        for batch in manifest['batches']:
            if batch['mesh']!='box':continue
            for m in batch['transforms']:
                sizes=[sum(m[r][c]**2 for r in range(3))**0.5 for c in range(3)]
                if 10<max(sizes[:2])<50 and sizes[2]>4:
                    detail=unreal.Vector(m[0][3],m[1][3],m[2][3]);break
            if detail is not None:break
        if detail is not None and any(a.actor_has_tag('SPB_GEO_EAST_SOUTH_UP') for a in batches.values()):detail.y=-detail.y
        def finish_preview(delta):
            if time.monotonic()-started>25:
                unreal.unregister_slate_post_tick_callback(tick_handle)
                try:
                    component.capture_scene()
                    unreal.RenderingLibrary.export_render_target(world,target,str(out),'SPB_Test_Overview.png')
                    report['preview_saved']=screenshot.exists()
                    assert report['preview_saved'],'Preview was not written'
                    if detail is not None:
                        eye=detail+unreal.Vector(-3000,-4000,2500)
                        capture.set_actor_location(eye,False,False)
                        capture.set_actor_rotation(unreal.MathLibrary.find_look_at_rotation(eye,detail),False)
                        component.capture_scene()
                        unreal.RenderingLibrary.export_render_target(world,target,str(out),'SPB_Material_Detail.png')
                except Exception as error:
                    report.update({'success':False,'error':str(error),'traceback':traceback.format_exc()})
                finally:
                    (out/'verification.json').write_text(json.dumps(report,indent=2),encoding='utf8')
                    subsystem.destroy_actor(capture)
                    unreal.log('CITY_VERIFICATION '+json.dumps(report))
                    if not no_render:unreal.SystemLibrary.quit_editor()
        tick_handle=unreal.register_slate_post_tick_callback(finish_preview)
except Exception as error:
    report.update({'success':False,'error':str(error),'traceback':traceback.format_exc()})
    (out/'verification.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    unreal.log_error(report['traceback'])
    if not no_render:unreal.SystemLibrary.quit_editor()
