"""Apply a city's Landscape and verify its bounds, materials and building instance counts."""
import json
import math
import os
from pathlib import Path
import traceback

import unreal


def install_textures(manifest, directory):
    tools = unreal.AssetToolsHelpers.get_asset_tools()
    for tile in manifest["tiles"]:
        task = unreal.AssetImportTask()
        task.filename = str(directory / (tile["name"] + ".png"))
        task.destination_path = manifest["asset_root"]
        task.destination_name = tile["name"]
        task.automated = True
        task.replace_existing = True
        task.save = False
        tools.import_asset_tasks([task])
        texture = unreal.load_asset(tile["texture"])
        assert texture is not None, f"Could not import {tile['texture']}"
        texture.set_editor_property("max_texture_size", 4096)
        texture.set_editor_property("address_x", unreal.TextureAddress.TA_CLAMP)
        texture.set_editor_property("address_y", unreal.TextureAddress.TA_CLAMP)
        assert unreal.EditorAssetLibrary.save_loaded_asset(texture, False), tile["texture"]


def verify(manifest, actors):
    landscapes = {}
    batches = 0
    count = 0
    for actor in actors:
        if actor.actor_has_tag("CITY_TERRAIN_GEOREFERENCED"):
            landscapes[actor.get_actor_label()] = actor
        if actor.actor_has_tag("CITYIMPORT_GENERATED_V1"):
            batches += 1
            count += actor.get_editor_property("instances").get_instance_count()
    assert batches == manifest["batch_actors"] and count == manifest["instances"], (batches, count)
    assert landscapes.keys() == {tile["name"] for tile in manifest["tiles"]}
    max_error = 0.0
    for tile in manifest["tiles"]:
        actor = landscapes[tile["name"]]
        material = actor.get_editor_property("landscape_material")
        material_package = f"{manifest['asset_root']}/M_{tile['name']}"
        assert material is not None and material.get_path_name().split(".", 1)[0] == material_package
        assert unreal.load_asset(tile["texture"]) is not None
        x0, y0, x1, y1 = tile["bounds_cm"]
        root = actor.get_editor_property("root_component")
        origin = root.get_editor_property("relative_location")
        scale = root.get_editor_property("relative_scale3d")
        assert math.isclose(scale.z, tile["z_scale"]), (tile["name"], scale.z, tile["z_scale"])
        expected = (x0, -y1, x1, -y0)
        actual = (origin.x, origin.y, origin.x + scale.x * tile["quads"], origin.y + scale.y * tile["quads"])
        max_error = max(max_error, math.dist(expected, actual))
    assert max_error < 0.1, f"Landscape bounds differ by {max_error:.3f} cm"
    return dict(landscapes=len(landscapes), building_batches=batches, building_instances=count,
                maximum_alignment_error_cm=max_error)


def run(path, mode):
    report = {"success": False}
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
        target = manifest["target_map"]
        assert target.startswith("/Game/ThirdPerson/Maps/") and not target.endswith("/Saint-Petersburg")
        report["map"] = target
        unreal.log(f"CITY_TERRAIN {mode} {target}")
        if mode == "verify-package":
            world = unreal.load_object(None, target + "." + target.rsplit("/", 1)[-1])
            assert world is not None, f"Could not read {target}"
            prefix = world.get_path_name() + ":"
            report["verification"] = verify(manifest, (
                actor for cls in (unreal.Landscape, unreal.CityInstanceBatchActor)
                for actor in unreal.ObjectIterator(cls) if actor.get_path_name().startswith(prefix)
            ))
            report["verified_from_package"] = True
        else:
            levels = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
            actors = unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
            assert levels.load_level(target), target
            install_textures(manifest, path.parent)
            result = unreal.CityTerrainLibrary.apply_terrain(str(path))
            assert result.startswith("OK:"), result
            report["result"] = result
            report["verification"] = verify(manifest, actors.get_all_level_actors())
            assert levels.save_current_level(), "Landscape map save failed"
            if target.endswith("/Moscow"):
                report["requires_package_verification"] = True
            else:
                assert levels.load_level(target), "Could not reopen saved city"
                report["verification"] = verify(manifest, actors.get_all_level_actors())
        report["success"] = True
    except Exception as error:
        report.update(error=str(error), traceback=traceback.format_exc())
    finally:
        report_path = path.with_name("terrain-report.json")
        temp = report_path.with_suffix(".json.tmp")
        temp.write_text(json.dumps(report, indent=2), encoding="utf-8")
        temp.replace(report_path)
        unreal.log("CITY_TERRAIN_RESULT " + json.dumps(report))
    if not report["success"]:
        raise RuntimeError(report["error"])


mode = os.environ.get("CITY_TERRAIN_MODE", "terrain")
paths = json.loads(os.environ["CITY_TERRAIN_MANIFESTS"]) if "CITY_TERRAIN_MANIFESTS" in os.environ else [os.environ["CITY_TERRAIN_MANIFEST"]]
for manifest_path in paths:
    run(Path(manifest_path), mode)
