"""Update existing groups in place and prove that their geometry did not move."""
import json
import os
from pathlib import Path
import runpy
import shutil
import unreal

project=Path(unreal.Paths.project_dir());out=project/'ImportWorld/Results/CityImport'
backup=out/'Backups/Saint-Petersburg_before_material_pivots.umap'
if not backup.exists():shutil.copy2(project/'Content/ThirdPerson/Maps/Saint-Petersburg.umap',backup)
levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
snapshot={}
for actor in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors():
    if not actor.actor_has_tag('SPB_GENERATED_TEST_V2'):continue
    c=actor.get_editor_property('instances');points=[]
    for index in range(c.get_instance_count()):
        t=c.get_instance_transform(index,world_space=True)
        sample=[]
        for p in ([0,0,0],[50,0,0],[0,50,0],[0,0,50]):
            v=unreal.MathLibrary.transform_location(t,unreal.Vector(*p));sample.append([v.x,v.y,v.z])
        points.append(sample)
    snapshot[actor.get_actor_label()]=points
assert snapshot,'No city groups found'
snapshot_path=out/'preservation_snapshot.json'
snapshot_path.write_text(json.dumps(snapshot),encoding='utf8')
request=out/'update_existing_request.json';request.write_text('{"update_existing_only":true}',encoding='utf8')
result=unreal.CityImportLibrary.import_manifest(str(request))
assert result.startswith('OK:'),result
assert levels.save_current_level()
os.environ['CITY_PRESERVE_SNAPSHOT']=str(snapshot_path)
runpy.run_path(str(Path(__file__).parent/'verify_and_preview.py'),run_name='__city_preview__')
