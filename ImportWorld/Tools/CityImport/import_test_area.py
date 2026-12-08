"""Editor API driver only; all geometry/registration is prepared by Rust."""
import json
import os
import datetime
from pathlib import Path
import shutil
import traceback
import unreal

def terrain_covers(region,landscapes):
    rectangles=[[l['center'][0]-l['extent'][0],l['center'][1]-l['extent'][1],l['center'][0]+l['extent'][0],l['center'][1]+l['extent'][1]] for l in landscapes]
    xs=sorted({region[0],region[2]}|{max(region[0],min(region[2],r[i])) for r in rectangles for i in (0,2)})
    for a,b in zip(xs,xs[1:]):
        mid=(a+b)*.5;end=region[1]
        for lo,hi in sorted((r[1],r[3]) for r in rectangles if r[0]<=mid<=r[2]):
            if lo>end:break
            end=max(end,hi)
        if end<region[3]:return False
    return True

project=Path(unreal.Paths.project_dir())
saved=Path(os.environ.get('CITY_IMPORT_OUTPUT',str(project/'ImportWorld/Results/CityImport')))
saved.mkdir(parents=True,exist_ok=True)
manifest=Path(os.environ.get('CITY_IMPORT_MANIFEST',str(project/'ImportWorld/Results/CityImport/SPB_Test/manifest.json')))
map_path='/Game/ThirdPerson/Maps/Saint-Petersburg'
report={'map':map_path,'manifest':str(manifest),'success':False}
try:
    data=json.loads(manifest.read_text('utf8'))
    original=project/'Content/ThirdPerson/Maps/Saint-Petersburg.umap'
    backup=saved/('Backups/Saint-Petersburg_'+datetime.datetime.now().strftime('%Y%m%d_%H%M%S')+'.umap')
    backup.parent.mkdir(exist_ok=True)
    if original.exists() and not backup.exists():shutil.copy2(original,backup)
    report['backup']=str(backup)
    levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    assert levels.load_level(map_path),'Could not load Petersburg map'
    report['world_before']=json.loads(unreal.CityImportLibrary.inspect_current_world())
    source_region=data['statistics']['area_bounds_ue_cm']
    region=[source_region[0],-source_region[3],source_region[2],-source_region[1]]
    landscapes=report['world_before']['landscapes']
    full_city=data['statistics']['mode']=='full_city'
    covered=terrain_covers(region,landscapes)
    assert covered or full_city,'Selected area exceeds existing landscape; prepare terrain before importing this area'
    report['terrain_covers_region']=covered
    if not covered:unreal.log_warning('FULL CITY BUILDINGS ONLY: geometry extends beyond the existing Landscape')
    subsystem=unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    report['actors_before']=len(subsystem.get_all_level_actors())
    report['import_result']=unreal.CityImportLibrary.import_manifest(str(manifest))
    assert report['import_result'].startswith('OK:'),report['import_result']
    report['building_identity_result']=unreal.CityBuildingMaterialLibrary.initialize_building_ids(str(manifest.parent/'instance_sources.jsonl'))
    assert report['building_identity_result'].startswith('OK:'),report['building_identity_result']
    start_override=None
    for actor in subsystem.get_all_level_actors():
        if full_city and actor.get_actor_label()=='SPB_TestPlayerStart':
            p=actor.get_actor_location();start_override=[p.x,p.y if actor.actor_has_tag('SPB_GEO_EAST_SOUTH_UP') else -p.y,p.z]
        if actor.actor_has_tag('SPB_TEST_HELPER'):subsystem.destroy_actor(actor)
    bounds=data['statistics']['area_bounds_ue_cm'];cx=(bounds[0]+bounds[2])/2;cy=(bounds[1]+bounds[3])/2
    raw_start=data['statistics']['player_start_ue_cm']
    start=(start_override or [0,0,200]) if full_city else [raw_start[0],-raw_start[1],raw_start[2]]
    player=subsystem.spawn_actor_from_class(unreal.PlayerStart,unreal.Vector(*start))
    player.set_actor_label('SPB_TestPlayerStart');player.tags=['SPB_TEST_HELPER','SPB_GEO_EAST_SOUTH_UP'];player.set_folder_path('SPB_Optimized/TestArea')
    span=max(bounds[2]-bounds[0],bounds[3]-bounds[1])
    camera=subsystem.spawn_actor_from_class(unreal.CameraActor,unreal.Vector(cx,-cy+span*.45,span*.8))
    camera.set_actor_rotation(unreal.MathLibrary.find_look_at_rotation(camera.get_actor_location(),unreal.Vector(cx,-cy,1000)),False)
    camera.set_actor_label('SPB_TestOverview');camera.tags=['SPB_TEST_HELPER','SPB_GEO_EAST_SOUTH_UP'];camera.set_folder_path('SPB_Optimized/TestArea')
    camera.get_component_by_class(unreal.CameraComponent).set_editor_property('field_of_view',70.)
    assert levels.save_current_level(),'Map save failed'
    actors=subsystem.get_all_level_actors()
    batches=[a for a in actors if a.get_class().get_name()=='CityInstanceBatchActor']
    instances=sum(a.get_editor_property('instances').get_instance_count() for a in batches)
    report.update({'actors_after':len(actors),'batch_actors':len(batches),'instances':instances,'statistics':data['statistics']})
    assert len(batches)>=len(data['batches']),'Source batches missing'
    assert instances==data['statistics']['instances'],'Instance count mismatch'
    report['success']=True
except Exception as error:
    report['error']=str(error);report['traceback']=traceback.format_exc()
finally:
    (saved/'import_report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')
    unreal.log('CITY_IMPORT_RESULT '+json.dumps({k:v for k,v in report.items() if k not in ('statistics','traceback')},ensure_ascii=False))
if not report['success']:raise RuntimeError(report.get('error','City import failed'))
