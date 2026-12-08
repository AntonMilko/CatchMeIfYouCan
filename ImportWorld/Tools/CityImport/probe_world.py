"""Read-only native world bounds probe."""
import json
from pathlib import Path
import unreal
levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
result=json.loads(unreal.CityImportLibrary.inspect_current_world())
(Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityImport/world_probe.json').write_text(json.dumps(result,indent=2),encoding='utf8')
unreal.log('CITY_WORLD_PROBE '+json.dumps(result))
