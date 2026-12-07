"""Build georeferenced Landscape tiles from shared city registration and FBX ground."""
import argparse
import json
import math
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(path, data):
    path.write_text(json.dumps(data, indent=2), encoding="utf-8")


def grid(ground):
    vertices = np.asarray(ground["vertices_ue_m"])
    low = vertices[:, :2].min(0)
    high = vertices[:, :2].max(0)
    side = round(len(vertices) ** 0.5)
    if side < 2 or side * side != len(vertices):
        raise ValueError(f"Non-square ground grid in {ground['source']}")
    indices = np.rint((vertices[:, :2] - low) / (high - low) * (side - 1)).astype(int)
    if len(set(map(tuple, indices))) != len(vertices):
        raise ValueError(f"Overlapping ground vertices in {ground['source']}")
    heights = np.zeros((side, side))
    heights[indices[:, 1], indices[:, 0]] = vertices[:, 2]
    heights[np.abs(heights) < 0.05] = 0
    return low, high, heights


def sample(xs, ys, grids):
    z = np.zeros((len(ys), len(xs)))
    for lo, hi, h in grids:
        mx = (xs >= lo[0]) & (xs <= hi[0])
        my = (ys >= lo[1]) & (ys <= hi[1])
        if not mx.any() or not my.any():
            continue
        n = len(h)
        x = (xs[mx] - lo[0]) / (hi[0] - lo[0]) * (n - 1)
        y = (ys[my] - lo[1]) / (hi[1] - lo[1]) * (n - 1)
        a, b = np.minimum(x.astype(int), n - 2), np.minimum(y.astype(int), n - 2)
        u, v = x - a, (y - b)[:, None]
        z[np.ix_(my, mx)] = (1 - v) * ((1 - u) * h[b[:, None], a] + u * h[b[:, None], a + 1]) + v * ((1 - u) * h[(b + 1)[:, None], a] + u * h[(b + 1)[:, None], a + 1])
    return z


def prepare(world, scans, sources_root, output, path, skip_prepared):
    manifest = read(path)
    target = manifest["target_map"]
    statistics = manifest["statistics"]
    name = target.rsplit("/", 1)[-1]
    directory = output / name
    if skip_prepared and (directory / "terrain.json").is_file():
        return
    directory.mkdir(parents=True, exist_ok=True)
    stats = directory / "registration.json"
    heights = directory / "ground_surfaces.json"
    write(stats, statistics)
    subprocess.run([world / "Build/Rust/release/city-ground.exe", scans, stats, heights, sources_root],
                   check=True, stdout=subprocess.DEVNULL)
    sources = []
    for surface in read(heights):
        lo, hi, z = grid(surface)
        image = sources_root / Path(surface["source"]).parent / "OSM_MAPNIK_WM.tif"
        sources.append((image, lo, hi, z))
    positions = np.asarray([(m[0][3], m[1][3]) for b in manifest["batches"] for m in b["transforms"]]) / 100
    del manifest
    low = np.minimum(positions.min(0), np.min([s[1] for s in sources], axis=0)) - 300
    high = np.maximum(positions.max(0), np.max([s[2] for s in sources], axis=0)) + 300
    grids = sorted(((lo, hi, z) for _, lo, hi, z in sources), key=lambda g: np.ptp(g[2]))
    height_scale = max(1, math.ceil(max(np.abs(z).max() for _, _, z in grids) / 255))
    cuts = np.linspace(low, high, 3)
    asset_root = f"/Game/ThirdPerson/CityGenerated/Terrain/{name}"
    tiles = []
    pixels = 4096
    quads = 504
    for iy in range(2):
        for ix in range(2):
            x0, x1 = cuts[ix:ix + 2, 0]
            y0, y1 = cuts[iy:iy + 2, 1]
            mosaic = Image.new("RGB", (pixels, pixels), (106, 119, 108))
            for path, (sx0, sy0), (sx1, sy1), _ in sources:
                left = round((sx0 - x0) / (x1 - x0) * pixels)
                top = round((y1 - sy1) / (y1 - y0) * pixels)
                right = round((sx1 - x0) / (x1 - x0) * pixels)
                bottom = round((y1 - sy0) / (y1 - y0) * pixels)
                if right <= max(0, left) or bottom <= max(0, top) or left >= pixels or top >= pixels:
                    continue
                with Image.open(path) as tif:
                    source = tif.convert("RGBA").resize((right - left, bottom - top), Image.Resampling.LANCZOS)
                    mosaic.paste(source, (left, top), source)
            tile = f"{name}_Map_{ix}_{iy}"
            mosaic.save(directory / f"{tile}.png")
            z = sample(np.linspace(x0, x1, quads + 1), np.linspace(y0, y1, quads + 1), grids)
            data = np.rint(32768 + z * 128 / height_scale)
            if data.min() < 0 or data.max() > 65535:
                raise ValueError(f"Ground elevations exceed the Landscape scale in {tile}")
            height = directory / f"{tile}.r16"
            data.astype("<u2").tofile(height)
            tiles.append(dict(name=tile, texture=f"{asset_root}/{tile}",
                              bounds_cm=[x0 * 100, y0 * 100, x1 * 100, y1 * 100],
                              height_file=height.name, quads=quads, z_scale=height_scale * 100,
                              height_min_m=float(z.min()), height_max_m=float(z.max())))
    write(directory / "terrain.json", dict(target_map=target, asset_root=asset_root, tiles=tiles,
          instances=statistics["instances"], batch_actors=statistics["batch_actors"]))
    print(f"{name}: {len(tiles)} Landscape tiles from {len(sources)} FBX surfaces", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("measurements", type=Path)
    parser.add_argument("buildings", type=Path, help="A city manifest.json or a batch export directory")
    parser.add_argument("output", type=Path)
    parser.add_argument("--skip-prepared", action="store_true")
    parser.add_argument("--source-root", type=Path)
    args = parser.parse_args()
    world = Path(__file__).resolve().parents[2]
    sources_root = (args.source_root or world / "ArtSource").resolve()
    if args.buildings.is_dir():
        manifests = [args.buildings / entry["map"].rsplit("/", 1)[-1] / "manifest.json"
                     for entry in read(args.buildings / "cities.json")["cities"]]
    else:
        manifests = [args.buildings]
    for path in manifests:
        prepare(world, args.measurements.resolve(), sources_root, args.output.resolve(), path, args.skip_prepared)
