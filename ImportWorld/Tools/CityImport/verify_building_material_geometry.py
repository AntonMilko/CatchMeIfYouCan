"""Check the complete fixture against the export after a real material drag/drop."""
import json
from pathlib import Path
import runpy
import traceback
import unreal

root=Path(unreal.Paths.project_dir());out=root/'ImportWorld/Results/BuildingMaterials'
report={'success':False}
try:
    target=json.loads((out/'ui_target.json').read_text('utf8'))
    assert unreal.get_editor_subsystem(unreal.LevelEditorSubsystem).load_level(target['fixture'])
    folder=root/'ImportWorld/Results/CityImport/SPB_Full_import'
    manifest=json.loads((folder/'manifest.json').read_text('utf8'))
    actors=[a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors() if a.actor_has_tag('SPB_GENERATED_TEST_V2')]
    validate=runpy.run_path(str(Path(__file__).with_name('verify_building_identities.py')))['validate']
    checked,error,pivot=validate(actors,manifest,folder/'instance_sources.jsonl')
    changed=json.loads(unreal.CityBuildingMaterialLibrary.describe_building(target['building_id']))
    assert len(changed['parts'])==7 and all(p['material']==target['material']+'.M_Building_Red' for p in changed['parts'])
    for a in actors:
        c=a.get_editor_property('instances')
        for i in range(c.get_instance_count()):
            s=c.get_instance_transform(i,world_space=False).scale3d
            assert s.x*s.y*s.z>0,(a.get_actor_label(),i,'Mirrored instance')
    report.update(success=True,instances=checked,max_transform_error_cm=error,max_pivot_error_cm=pivot,material_parts=7,positive_local_scales=True)
except Exception as error:
    report.update(error=str(error),traceback=traceback.format_exc())
finally:
    (out/'full_geometry.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    unreal.log('BUILDING_FULL_GEOMETRY '+json.dumps(report))
if not report['success']:raise RuntimeError(report.get('error'))
