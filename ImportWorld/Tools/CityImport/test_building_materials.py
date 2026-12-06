"""Editor integration tests on a template copy; the live city receives identity metadata only."""
import collections
import datetime
import json
import os
from pathlib import Path
import shutil
import traceback
import unreal

root=Path(unreal.Paths.project_dir());out=root/'ImportWorld/Results/BuildingMaterials';out.mkdir(exist_ok=True)
report={'success':False};original='/Game/ThirdPerson/Maps/Saint-Petersburg'
reuse=os.environ.get('CITY_MATERIAL_TEST_FIXTURE')
fixture=reuse or '/Game/ThirdPerson/Maps/Tests/SPB_BuildingMaterial_Test_'+datetime.datetime.now().strftime('%Y%m%d_%H%M%S')
try:
    levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    sources=root/'ImportWorld/Results/CityImport/SPB_Full_import/instance_sources.jsonl'
    if reuse:
        assert levels.load_level(fixture)
        result=unreal.CityBuildingMaterialLibrary.initialize_building_ids(str(sources),False);assert result.startswith('OK:'),result
    else:
        backup=out/('Saint-Petersburg_before_building_ids_'+datetime.datetime.now().strftime('%Y%m%d_%H%M%S')+'.umap')
        shutil.copy2(root/'Content/ThirdPerson/Maps/Saint-Petersburg.umap',backup)
        assert levels.load_level(original)
        result=unreal.CityBuildingMaterialLibrary.initialize_building_ids(str(sources));assert result.startswith('OK:'),result
        assert levels.save_current_level()
        assert levels.new_level_from_template(fixture,original),'Could not create fixture map'
    members=collections.defaultdict(list);batch_ids=collections.defaultdict(set)
    for line in sources.open(encoding='utf8'):
        r=json.loads(line);key=r['source']+'|'+str(r['geometry_id'])+'|'+str(r['model_id']);label='SPB_'+r['cell']+'_'+r['mesh']
        members[key].append((label,r['instance_index']));batch_ids[label].add(key)
    key=next(k for k,parts in members.items() if '\\10\\' in k and len(parts)>=3 and len(set(p[0] for p in parts))>=2 and any(len(batch_ids[p[0]])>1 for p in parts))
    neighbor=next(k for label,index in members[key] for k in batch_ids[label] if k!=key)
    actors={a.get_actor_label():a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()}
    def describe(k):return json.loads(unreal.CityBuildingMaterialLibrary.describe_building(k))
    def geometry(d):return sorted((p['mesh'],tuple(round(v,4) for pt in p['world_points'] for v in pt)) for p in d['parts'])
    def appearance(d):return sorted((p['mesh'],p['material'],tuple(round(v,4) for pt in p['world_points'] for v in pt)) for p in d['parts'])
    def check_instance_orientation(d):
        by_label={a.get_actor_label():a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()}
        for p in d['parts']:
            a=by_label[p['actor']];c=a.get_editor_property('instances')
            s=c.get_instance_transform(p['index'],world_space=False).scale3d
            assert s.x*s.y*s.z>0,'Mirrored instance breaks HISM face culling'
            s=a.get_actor_scale3d()
            assert s.x*s.y*s.z<0,'Geographic reflection must stay on the component'
    part=describe(key)['parts'][0]
    default=unreal.load_asset('/Game/ThirdPerson/CityGenerated/SPB_Test/M_CityWorldGrid')
    assert unreal.CityBuildingMaterialLibrary.apply_building_material(actors[part['actor']],part['index'],default).startswith('OK:')
    actors={a.get_actor_label():a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()}
    part=describe(key)['parts'][0];actor=actors[part['actor']];index=part['index']
    before=describe(key);neighbor_before=describe(neighbor)
    tools=unreal.AssetToolsHelpers.get_asset_tools();mat_path='/Game/ThirdPerson/CityGenerated/BuildingMaterialTests/M_Building_Red'
    material=unreal.load_asset(mat_path)
    if material is None:
        material=tools.create_asset('M_Building_Red','/Game/ThirdPerson/CityGenerated/BuildingMaterialTests',unreal.Material,unreal.MaterialFactoryNew())
        color=unreal.MaterialEditingLibrary.create_material_expression(material,unreal.MaterialExpressionConstant3Vector)
        color.set_editor_property('constant',unreal.LinearColor(.8,.015,.02,1))
        unreal.MaterialEditingLibrary.connect_material_property(color,'',unreal.MaterialProperty.MP_BASE_COLOR)
        unreal.MaterialEditingLibrary.recompile_material(material);unreal.EditorAssetLibrary.save_loaded_asset(material)
    result=unreal.CityBuildingMaterialLibrary.apply_building_material(actor,index,material);assert result.startswith('OK:'),result
    changed=describe(key);assert len(changed['parts'])==len(before['parts'])
    check_instance_orientation(changed)
    assert all(p['material']==mat_path+'.M_Building_Red' for p in changed['parts'])
    assert geometry(changed)==geometry(before),'Building geometry moved'
    assert appearance(describe(neighbor))==appearance(neighbor_before),'Neighbour changed'
    assert changed['total_world_instances']==before['total_world_instances'],'Instances lost'
    world=unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).get_editor_world()
    unreal.SystemLibrary.execute_console_command(world,'TRANSACTION UNDO')
    assert appearance(describe(key))==appearance(before),'Undo failed'
    unreal.SystemLibrary.execute_console_command(world,'TRANSACTION REDO')
    assert appearance(describe(key))==appearance(changed),'Redo failed'
    check_instance_orientation(describe(key))
    assert levels.save_current_level();assert levels.load_level(fixture)
    assert appearance(describe(key))==appearance(changed),'Save/reload lost material assignment'
    check_instance_orientation(describe(key))
    assert appearance(describe(neighbor))==appearance(neighbor_before),'Save/reload changed neighbour'
    report.update({'success':True,'fixture_map':fixture,'building_id':key,'parts':len(before['parts']),'source_groups':len(set(p['actor'] for p in before['parts'])),'world_instances':before['total_world_instances'],'undo':True,'redo':True,'save_reload':True,'neighbour_unchanged':True,'geometry_unchanged':True})
    # Restore the fixture to the default material, ready for the real drag/drop test.
    current=describe(key)['parts'][0];actors={a.get_actor_label():a for a in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()}
    default=unreal.load_asset(before['parts'][0]['material'])
    assert unreal.CityBuildingMaterialLibrary.apply_building_material(actors[current['actor']],current['index'],default).startswith('OK:')
    assert levels.save_current_level()
    (out/'ui_target.json').write_text(json.dumps({'building_id':key,'neighbor':neighbor,'fixture':fixture,'material':mat_path,'before':describe(key),'neighbor_before':describe(neighbor)},indent=2),encoding='utf8')
    if not os.environ.get('CITY_MATERIAL_TEST_KEEP_FIXTURE'):assert levels.load_level(original)
except Exception as error:
    report.update({'error':str(error),'traceback':traceback.format_exc()})
finally:
    (out/'integration.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    unreal.log('BUILDING_MATERIAL_TEST '+json.dumps(report))
if not report['success']:raise RuntimeError(report.get('error'))
