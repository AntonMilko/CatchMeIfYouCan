"""Prepare the isolated fixture for an actual Content Browser -> viewport drag test."""
import json
import time
import traceback
from pathlib import Path
import unreal
out=Path(unreal.Paths.project_dir())/'ImportWorld/Results/BuildingMaterials'
for name in ('shutdown_ui','finish_ui','validate_ui','ui_ready.json','ui_result.json','full_geometry.json'):
    (out/name).unlink(missing_ok=True)
unreal.EditorPythonScripting.set_keep_python_script_alive(True)
target=json.loads((out/'ui_target.json').read_text('utf8'))
levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem);assert levels.load_level(target['fixture'])
def describe(k):return json.loads(unreal.CityBuildingMaterialLibrary.describe_building(k))
def geometry(d):return sorted((p['mesh'],tuple(round(v,4) for pt in p['world_points'] for v in pt)) for p in d['parts'])
def appearance(d):return sorted((p['mesh'],p['material'],tuple(round(v,4) for pt in p['world_points'] for v in pt)) for p in d['parts'])
before=describe(target['building_id']);neighbor=describe(target['neighbor'])
def area(p):
    q=p['world_points'];return sum((q[1][j]-q[0][j])**2 for j in range(3))*sum((q[2][j]-q[0][j])**2 for j in range(3))
part=max(before['parts'],key=area);points=part['world_points'];roof=unreal.Vector(*points[3])
span=max(sum((points[c][j]-points[0][j])**2 for j in range(3))**.5*2 for c in (1,2))
eye=roof+unreal.Vector(-span*.45,span*.55,span*.9)
unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).set_level_viewport_camera_info(eye,unreal.MathLibrary.find_look_at_rotation(eye,roof))
unreal.EditorAssetLibrary.sync_browser_to_objects([target['material']])
(out/'ui_ready.json').write_text(json.dumps({'fixture':target['fixture'],'target':target['building_id'],'parts':len(before['parts']),'roof_cm':part['world_points'][3]},indent=2),encoding='utf8')
last=0;finished=False
def tick(delta):
    global last,finished
    if (out/'shutdown_ui').exists():
        unreal.unregister_slate_post_tick_callback(handle);unreal.SystemLibrary.quit_editor();return
    if (out/'finish_ui').exists():
        unreal.unregister_slate_post_tick_callback(handle)
        assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
        (out/'ui_returned_to_city.json').write_text('{"success":true}',encoding='utf8')
        return
    if (out/'validate_ui').exists():
        (out/'validate_ui').unlink()
        import runpy
        runpy.run_path(str(Path(unreal.Paths.project_dir())/'ImportWorld/Tools/CityImport/verify_building_material_geometry.py'))
        return
    if finished or time.monotonic()-last<2:return
    last=time.monotonic()
    try:
        after=describe(target['building_id'])
        if not after['parts'] or not all(p['material']==target['material']+'.M_Building_Red' for p in after['parts']):return
        assert geometry(after)==geometry(before),'Drag moved geometry'
        assert appearance(describe(target['neighbor']))==appearance(neighbor),'Drag changed neighbour'
        assert after['total_world_instances']==before['total_world_instances'],'Drag lost instances'
        by_label={a.get_actor_label():a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()}
        for p in after['parts']:
            a=by_label[p['actor']];c=a.get_editor_property('instances')
            s=c.get_instance_transform(p['index'],world_space=False).scale3d
            assert s.x*s.y*s.z>0,'Mirrored per-instance scale breaks face culling'
            s=a.get_actor_scale3d();assert s.x*s.y*s.z<0,'Component lost geographic reflection'
        assert levels.save_current_level()
        (out/'ui_result.json').write_text(json.dumps({'success':True,'building_id':target['building_id'],'parts':len(after['parts']),'neighbors_unchanged':True,'geometry_unchanged':True,'instances_preserved':True},indent=2),encoding='utf8')
        finished=True
    except Exception as error:
        (out/'ui_result.json').write_text(json.dumps({'success':False,'error':str(error),'traceback':traceback.format_exc()},indent=2),encoding='utf8');finished=True
handle=unreal.register_slate_post_tick_callback(tick)
