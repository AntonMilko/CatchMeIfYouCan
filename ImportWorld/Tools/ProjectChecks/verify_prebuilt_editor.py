"""Temporary clean-checkout smoke test; never writes project content."""
import hashlib
import json
from pathlib import Path
import traceback
import unreal

root=Path(unreal.Paths.project_dir())
report={'success':False,'project':str(root)}
try:
    manifest=json.loads((root/'Binaries/Win64/UnrealEditor.modules').read_text('utf8'))
    binary=root/'Binaries/Win64'/manifest['Modules']['CatchMeIfYouCan']
    actual=hashlib.sha256(binary.read_bytes()).hexdigest()
    expected=(root/'expected_binary.sha256').read_text('utf8').strip().lower()
    assert actual==expected,'Editor rebuilt or replaced the supplied module'
    names=('CityInstanceBatchActor','CityImportLibrary','CityTerrainLibrary','CityBuildingMaterialLibrary')
    classes={n:getattr(unreal,n).static_class().get_path_name() for n in names}
    assets=('/Game/ThirdPerson/CityGenerated/SPB_Test/SM_box','/Game/ThirdPerson/CityGenerated/SPB_Test/M_CityWorldGrid')
    assert all(unreal.load_asset(p) is not None for p in assets),'Generated city assets failed to load'
    artifacts=list((root/'Intermediate/Build').rglob('*.obj'))
    assert not artifacts,'C++ compilation unexpectedly ran'
    report.update(success=True,build_id=manifest['BuildId'],binary_sha256=actual,native_classes=classes,city_assets_loaded=True,cpp_compilation_artifacts=0)
except Exception as error:
    report.update(error=str(error),traceback=traceback.format_exc())
finally:
    (root/'prebuilt_verification.json').write_text(json.dumps(report,indent=2),encoding='utf8')
    unreal.log('PREBUILT_EDITOR_CHECK '+json.dumps(report))
if not report['success']:raise RuntimeError(report.get('error'))
