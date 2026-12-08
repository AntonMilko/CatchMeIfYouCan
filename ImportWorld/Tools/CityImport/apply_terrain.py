"""Unreal editor driver: import georeferenced textures, build Landscape, verify buildings."""
import datetime
import json
import os
from pathlib import Path
import runpy
import shutil
import traceback
import unreal
root=Path(unreal.Paths.project_dir());out=root/'ImportWorld/Results/CityTerrain'
report={'success':False}
try:
    backup=out/'Backups'/('Saint-Petersburg_'+datetime.datetime.now().strftime('%Y%m%d_%H%M%S')+'.umap')
    backup.parent.mkdir(exist_ok=True)
    shutil.copy2(root/'Content/ThirdPerson/Maps/Saint-Petersburg.umap',backup);report['backup']=str(backup)
    levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
    data=json.loads((out/'terrain.json').read_text('utf8'))
    for tile in data['tiles']:
        task=unreal.AssetImportTask();task.filename=str(out/(tile['name']+'.png'))
        task.destination_path='/Game/ThirdPerson/CityGenerated/SPB_Terrain';task.destination_name=tile['name']
        task.automated=True;task.replace_existing=True;task.save=True
        unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
        texture=unreal.load_asset(tile['texture']);assert texture is not None,tile['texture']
        texture.set_editor_property('max_texture_size',8192);texture.set_editor_property('never_stream',True)
        texture.set_editor_property('address_x',unreal.TextureAddress.TA_CLAMP);texture.set_editor_property('address_y',unreal.TextureAddress.TA_CLAMP)
        unreal.EditorAssetLibrary.save_loaded_asset(texture)
    result=unreal.CityTerrainLibrary.apply_terrain(str(out/'terrain.json'));report['result']=result
    assert result.startswith('OK:'),result
    b=data['bounds_m'];cx=(b[0]+b[2])*50;cy=-(b[1]+b[3])*50;span=max(b[2]-b[0],b[3]-b[1])*100
    for actor in unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors():
        if actor.get_actor_label()=='SPB_TestOverview':
            eye=unreal.Vector(cx,cy+span*.45,span*.8)
            actor.set_actor_location(eye,False,False)
            actor.set_actor_rotation(unreal.MathLibrary.find_look_at_rotation(eye,unreal.Vector(cx,cy,0)),False)
    assert levels.save_current_level()
    report.update({'success':True,'coordinate_basis':'Unreal +X east, +Y south, +Z up','georeference_residual_cm':data['registration_max_residual_cm'],'bounds_m_source_east_north':data['bounds_m'],'quarantine':data['quarantine'],'valid_instances':data['valid_instances']})
    (out/'terrain_import_report.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    os.environ['CITY_IMPORT_NO_RENDER']='1';os.environ['CITY_IMPORT_OUTPUT']=str(out)
    os.environ['CITY_IMPORT_MANIFEST']=str(root/'ImportWorld/Results/CityImport/SPB_Full_import/manifest.json')
    runpy.run_path(str(Path(__file__).parent/'verify_and_preview.py'),run_name='__terrain_verify__')
    verified=json.loads((out/'verification.json').read_text('utf8'));assert verified['success'],verified
    assert len(verified['world']['landscapes'])==4
except Exception as error:
    report.update({'success':False,'error':str(error),'traceback':traceback.format_exc()})
    (out/'terrain_import_report.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    raise
