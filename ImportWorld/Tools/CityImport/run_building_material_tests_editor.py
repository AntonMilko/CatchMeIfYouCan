"""Run transactions in a real editor, then prepare the manual/native UI drag test."""
from pathlib import Path
import os
import runpy
import unreal

unreal.EditorPythonScripting.set_keep_python_script_alive(True)
os.environ['CITY_MATERIAL_TEST_KEEP_FIXTURE']='1'
folder=Path(__file__).parent
levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
sources=Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityImport/SPB_Full_import/instance_sources.jsonl'
result=unreal.CityBuildingMaterialLibrary.initialize_building_ids(str(sources),False)
assert result.startswith('OK:'),result
assert levels.save_current_level()
runpy.run_path(str(folder/'test_building_materials.py'))
runpy.run_path(str(folder/'test_building_material_ui.py'))
