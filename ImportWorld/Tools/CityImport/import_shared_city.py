"""Import and verify one city from a shared building manifest."""
import gc
import hashlib
import json
import math
import os
from pathlib import Path
import traceback

import unreal


def expected_batches(manifest):
    meshes = {mesh["key"]: mesh["asset_package"] for mesh in manifest["meshes"]}
    batches = {}
    for batch in manifest["batches"]:
        mesh = batch["mesh"]
        label = f"City_{batch['cell']}_{mesh}"
        assert label not in batches, f"Repeated batch {label}"
        matrix = batch["transforms"][0]
        point = (matrix[0][3], -matrix[1][3], matrix[2][3])
        batches[label] = (meshes[mesh], len(batch["transforms"]), point)
    return batches


def inspect(actors, expected, package_only=False):
    batches = {}
    for actor in actors:
        if not actor.actor_has_tag("CITYIMPORT_GENERATED_V1"):
            continue
        component = actor.get_editor_property("instances")
        instance_count = component.get_instance_count()
        assert len(actor.get_editor_property("building_ids")) == instance_count, (
            f"Missing source IDs in {actor.get_actor_label()}"
        )
        if actor.actor_has_tag("CITYOPT_BATCH_V1"):
            spans = []
            for tag in actor.tags:
                value = str(tag)
                if value.startswith("CITYOPT_SOURCE|"):
                    _, start, count, label = value.split("|", 3)
                    spans.append((int(start), int(count), label))
            offset = 0
            for start, count, label in sorted(spans):
                assert start == offset and count > 0, f"Invalid source range for {label}"
                offset += count
            assert offset == instance_count, f"Incomplete source ranges in {actor.get_actor_label()}"
        else:
            spans = [(0, instance_count, actor.get_actor_label())]
        for start, count, label in spans:
            assert label not in batches, f"Repeated batch actor {label}"
            batches[label] = actor, component, start, count
    assert batches.keys() == expected.keys(), "Batch membership differs from the manifest"
    instances = 0
    max_error = 0.0
    for label, (actor, component, start, instance_count) in batches.items():
        path, count, point = expected[label]
        mesh = component.get_editor_property("static_mesh")
        assert mesh.get_path_name().split(".")[0] == path, f"Unexpected shared mesh for {label}"
        assert instance_count == count, f"Instance count differs for {label}"
        position = component.get_instance_transform(start, world_space=not package_only).translation
        if package_only:
            assert component == actor.get_editor_property("root_component"), f"Unexpected root for {label}"
            origin = component.get_editor_property("relative_location")
            scale = component.get_editor_property("relative_scale3d")
            rotation = component.get_editor_property("relative_rotation")
            assert max(abs(rotation.pitch), abs(rotation.yaw), abs(rotation.roll)) < 1e-5
            position = (origin.x + scale.x * position.x, origin.y + scale.y * position.y, origin.z + scale.z * position.z)
        else:
            position = (position.x, position.y, position.z)
        error = math.dist(position, point)
        max_error = max(max_error, error)
        instances += count
    assert max_error <= 0.1, f"Placement changed by {max_error:.3f} cm"
    return {"batches": len(batches), "instances": instances, "max_sample_position_error_cm": max_error}


def run(manifest_path, report):
    data = manifest_path.read_bytes()
    report["manifest_sha256"] = hashlib.sha256(data).hexdigest()
    manifest = json.loads(data)
    del data
    target = manifest["target_map"]
    assert target.startswith("/Game/ThirdPerson/Maps/") and not target.casefold().endswith("/saint-petersburg")
    report.update(map=target, expected=manifest["statistics"])
    expected = expected_batches(manifest)
    del manifest
    gc.collect()

    levels = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    actors = unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    verification = os.environ.get("CITY_IMPORT_VERIFY_ONLY")
    if verification == "package":
        world = unreal.load_object(None, target + "." + target.rsplit("/", 1)[-1])
        assert world is not None, f"Could not load saved world package {target}"
        prefix = world.get_path_name() + ":"
        saved_actors = (actor for actor in unreal.ObjectIterator(unreal.CityInstanceBatchActor)
                        if actor.get_path_name().startswith(prefix))
        report["verified"] = inspect(saved_actors, expected, package_only=True)
        assert report["verified"]["instances"] == report["expected"]["instances"]
        report.update(success=True, verification_only=True, verified_from_package=True)
        return
    if verification == "1":
        assert levels.load_level(target), f"Could not open saved level {target}"
        report["verified"] = inspect(actors.get_all_level_actors(), expected)
        assert report["verified"]["instances"] == report["expected"]["instances"]
        report["verification_only"] = True
        report["success"] = True
        return
    if unreal.EditorAssetLibrary.does_asset_exist(target):
        assert levels.load_level(target), f"Could not open {target}"
    else:
        assert levels.new_level(target), f"Could not create {target}"
        for actor_type, angle in ((unreal.SkyAtmosphere, 0), (unreal.DirectionalLight, -35), (unreal.SkyLight, 0)):
            actors.spawn_actor_from_class(actor_type, unreal.Vector(), unreal.Rotator(angle, 0, 0))
        report["created_level"] = True

    report["import_result"] = unreal.CityImportLibrary.import_manifest(str(manifest_path))
    assert report["import_result"].startswith("OK:"), report["import_result"]
    assert levels.save_current_level(), f"Could not save {target}"
    assert levels.load_level(target), f"Could not reopen {target}"
    report["verified"] = inspect(actors.get_all_level_actors(), expected)
    assert report["verified"]["instances"] == report["expected"]["instances"]
    report["success"] = True


manifest_path = Path(os.environ["CITY_IMPORT_MANIFEST"])
report_path = manifest_path.with_name("import-report.json")
report = {"success": False, "manifest": str(manifest_path)}
try:
    run(manifest_path, report)
except Exception as error:
    report.update(error=str(error), traceback=traceback.format_exc())
finally:
    temp = report_path.with_suffix(".json.tmp")
    temp.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    temp.replace(report_path)
    unreal.log("CITY_SHARED_RESULT " + json.dumps(report, ensure_ascii=False))
if not report["success"]:
    raise RuntimeError(report["error"])
