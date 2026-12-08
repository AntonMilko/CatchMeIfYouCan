"""Read-only binary FBX box inventory. Requires Python 3.10+ and numpy.

Output coordinates are FBX WORLD coordinates in centimetres, NOT Unreal axes.
No source geometry is changed. Deviations are measured without an acceptance threshold.
"""
from __future__ import annotations

import argparse
import csv
from collections import Counter
from datetime import datetime
import hashlib
import json
import math
from pathlib import Path
import struct
import sys
import time
import traceback
import zlib

import numpy as np

from box_measurements import measure_box, deviation_summary


class FbxReader:
    # Other nodes (normals, UVs, embedded images, animation) are skipped by offset.
    KEEP = {"GlobalSettings", "Objects", "Connections", "Geometry", "Model",
            "Properties70", "P", "Vertices", "PolygonVertexIndex", "C"}

    def __init__(self, path, log=lambda message: None):
        self.path, self.log = path, log
        self.count = 0
        self.last_log = time.monotonic()

    def property(self):
        f = self.f
        kind = f.read(1)
        scalar = {b"Y": "h", b"C": "?", b"I": "i", b"F": "f", b"D": "d", b"L": "q"}
        if kind in scalar:
            fmt = "<" + scalar[kind]
            return struct.unpack(fmt, f.read(struct.calcsize(fmt)))[0]
        if kind in (b"S", b"R"):
            length, = struct.unpack("<I", f.read(4))
            data = f.read(length)
            return data.decode("utf-8", "replace") if kind == b"S" else None
        dtypes = {b"f": "<f4", b"d": "<f8", b"i": "<i4", b"l": "<i8", b"b": "u1", b"c": "u1"}
        if kind not in dtypes:
            raise ValueError(f"Unknown FBX property type {kind!r}")
        count, encoding, length = struct.unpack("<III", f.read(12))
        data = f.read(length)
        if encoding == 1:
            data = zlib.decompress(data)
        elif encoding != 0:
            raise ValueError(f"Unknown array encoding {encoding}")
        result = np.frombuffer(data, dtype=dtypes[kind])
        if len(result) != count:
            raise ValueError("FBX array length mismatch")
        return result

    def node(self):
        f = self.f
        raw = f.read(self.header_size)
        if len(raw) != self.header_size:
            raise ValueError("Truncated FBX node")
        end, count, length, name_length = struct.unpack(self.fmt, raw)
        if end == 0:
            return None
        if end > self.file_size or end <= f.tell():
            raise ValueError("Invalid FBX node offset")
        name = f.read(name_length).decode("ascii", "replace")
        if name not in self.KEEP:
            f.seek(end)
            return ()
        props = [self.property() for _ in range(count)]
        children = []
        while f.tell() < end:
            child = self.node()
            if child is None:
                break
            if child:
                children.append(child)
        f.seek(end)
        if name == "Geometry":
            self.count += 1
            if time.monotonic() - self.last_log >= 5:
                self.log(f"Reading FBX: {self.count:,} geometries found so far")
                self.last_log = time.monotonic()
        return name, props, children

    def read(self):
        with self.path.open("rb") as self.f:
            self.file_size = self.path.stat().st_size
            if self.f.read(23) != b"Kaydara FBX Binary  \x00\x1a\x00":
                raise ValueError("Only binary FBX is supported; source left unchanged")
            self.version, = struct.unpack("<I", self.f.read(4))
            self.fmt = "<QQQB" if self.version >= 7500 else "<IIIB"
            self.header_size = struct.calcsize(self.fmt)
            result = []
            while self.f.tell() < self.file_size:
                node = self.node()
                if node is None:
                    break
                if node:
                    result.append(node)
            return result


def properties(node):
    return {p[1][0]: p[1][4:] for c in node[2] if c[0] == "Properties70"
            for p in c[2] if p[0] == "P"}


def rotation(values):
    x, y, z = np.radians(values)
    cx, cy, cz = np.cos([x, y, z])
    sx, sy, sz = np.sin([x, y, z])
    return (np.array([[cz, -sz, 0], [sz, cz, 0], [0, 0, 1]]) @
            np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]]) @
            np.array([[1, 0, 0], [0, cx, -sx], [0, sx, cx]]))


def model_matrix(node):
    p = properties(node)
    # Avoid silently incorrect placement for FBX features not used by this export.
    for key in ("RotationOffset", "RotationPivot", "ScalingOffset", "ScalingPivot",
                "PreRotation", "PostRotation", "GeometricTranslation", "GeometricRotation"):
        if not np.allclose(p.get(key, [0, 0, 0]), 0, atol=1e-9):
            raise ValueError(f"unsupported_transform:{key}")
    if not np.allclose(p.get("GeometricScaling", [1, 1, 1]), 1):
        raise ValueError("unsupported_transform:GeometricScaling")
    if p.get("RotationOrder", [0])[0] != 0:
        raise ValueError("unsupported_transform:RotationOrder")
    result = np.eye(4)
    result[:3, :3] = rotation(p.get("Lcl Rotation", [0, 0, 0])) @ np.diag(p.get("Lcl Scaling", [1, 1, 1]))
    result[:3, 3] = p.get("Lcl Translation", [0, 0, 0])
    return result


def atomic_json(path, data):
    temp = path.with_suffix(path.suffix + ".tmp")
    with temp.open("w", encoding="utf-8") as f:
        json.dump(data, f, ensure_ascii=False, indent=2, allow_nan=False)
    temp.replace(path)


def scan_file(path, args, log):
    nodes = FbxReader(path, log).read()
    settings_node = next((n for n in nodes if n[0] == "GlobalSettings"), ("", [], []))
    settings = properties(settings_node)
    unit = float(settings.get("UnitScaleFactor", [1])[0])
    up = int(settings.get("UpAxis", [1])[0])
    sign = int(settings.get("UpAxisSign", [1])[0])
    if up not in (0, 1, 2) or sign not in (-1, 1) or not math.isfinite(unit) or unit <= 0:
        raise ValueError("Invalid FBX axis/unit settings")
    objs = next(n[2] for n in nodes if n[0] == "Objects")
    geometries = {int(n[1][0]): n for n in objs if n[0] == "Geometry" and n[1][2] == "Mesh"}
    models = {int(n[1][0]): n for n in objs if n[0] == "Model"}
    connections = next((n[2] for n in nodes if n[0] == "Connections"), [])
    placements, parents = [], {}
    for _, p, _ in connections:
        if p[0] != "OO":
            continue
        child, parent = int(p[1]), int(p[2])
        if child in geometries and parent in models:
            placements.append((child, parent))
        if child in models:
            parents[child] = parent
    linked = {g for g, _ in placements}
    for g in geometries.keys() - linked:
        placements.append((g, None))
    # General FBX inheritance requires the SDK; reject parented models explicitly.
    # This exporter uses root-level placements; never guess nested transforms.
    counts, records, rejects = Counter(), [], []
    total = len(placements)
    log(f"Loaded {len(geometries):,} meshes / {total:,} placements; analysing all")
    started, last = time.monotonic(), time.monotonic()
    for i, (gid, mid) in enumerate(placements, 1):
        geo = geometries[gid]
        name = str(geo[1][1]).split("\x00")[0]
        reason = None
        box = None
        try:
            if mid is None:
                reason = "unplaced_geometry"
            elif parents.get(mid, 0) != 0:
                reason = "unsupported_parented_transform"
            else:
                matrix = model_matrix(models[mid])
                children = {c[0]: c[1] for c in geo[2]}
                vertices = np.asarray(children.get("Vertices", [np.array([])])[0], dtype=float).reshape(-1, 3)
                indices = children.get("PolygonVertexIndex", [np.array([], dtype=int)])[0]
                world = (vertices @ matrix[:3, :3].T + matrix[:3, 3]) * unit
                box, reason = measure_box(world, indices, up, sign)
                if box:
                    box.update({"geometry_id": gid, "model_id": mid, "name": name,
                                "model_name": str(models[mid][1][1]).split("\x00")[0],
                                "source_vertex_count": len(vertices),
                                "model_world_matrix_source_units": matrix.tolist()})
        except (ValueError, KeyError, IndexError, np.linalg.LinAlgError) as error:
            reason = str(error)
        if box:
            records.append(box)
            counts["measured"] += 1
            if box["quadrilateral_envelope"]:
                counts["quadrilateral_envelopes"] += 1
        else:
            counts["unmeasured"] += 1
            counts["reason:" + (reason or "unknown")] += 1
            rejects.append({"geometry_id": gid, "model_id": mid, "name": name, "reason": reason})
        if i == total or i % 1000 == 0 or time.monotonic()-last >= 5:
            elapsed = time.monotonic()-started
            eta = elapsed / i * (total-i)
            log(f"Meshes {i:,}/{total:,}; remaining {total-i:,}; measured {counts['measured']:,}; quadrilateral {counts['quadrilateral_envelopes']:,}; "
                f"other {counts['unmeasured']:,}; ETA {eta:.0f}s")
            last = time.monotonic()
    return {"source": str(path), "source_size_bytes": path.stat().st_size,
            "source_mtime_ns": path.stat().st_mtime_ns, "settings": settings,
            "schema_version": 2, "placement_count": total, "counts": dict(counts), "measurements": records,
            "unmeasured": rejects, "deviation_summary_all": deviation_summary(records),
            "deviation_summary_quadrilateral": deviation_summary([r for r in records if r["quadrilateral_envelope"]])}


def main():
    project = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=project / "ArtSource")
    parser.add_argument("--output", type=Path, default=project / "Results" / "BoxScanner")
    parser.add_argument("--pause", action="store_true", help="Wait for Enter after success OR failure")
    args = parser.parse_args()
    status = 1
    log_file = None
    try:
        args.root = args.root.resolve(strict=True)
        run = args.output.resolve() / datetime.now().strftime("%Y%m%d_%H%M%S_%f")
        run.mkdir(parents=True, exist_ok=False)
        log_file = (run / "scan.log").open("w", encoding="utf-8", buffering=1)
        def log(message):
            line = f"[{datetime.now():%H:%M:%S}] {message}"
            print(line, flush=True)
            log_file.write(line + "\n")
        files = sorted((p for p in args.root.rglob("*") if p.is_file()), key=lambda p: str(p).casefold())
        fbx = [p for p in files if p.suffix.lower() == ".fbx"]
        blends = [p for p in files if p.suffix.lower() == ".blend"]
        blend_only = [str(p.relative_to(args.root)) for p in blends
                      if not any(q.stem.casefold() == p.stem.casefold() for q in p.parent.iterdir() if q.suffix.lower() == ".fbx")]
        summary = {"schema_version": 2, "root": str(args.root), "output": str(run),
                   "coordinate_space": "FBX world, centimetres. Axis conversion to Unreal is NOT applied.",
                   "mode": "measurement_only_no_replacement_threshold",
                   "inventory": dict(Counter(p.suffix.lower() for p in files)),
                   "blend_without_fbx": blend_only, "files_total": len(fbx), "files": [], "errors": []}
        atomic_json(run / "summary.json", summary)
        log(f"Root: {args.root}; FBX files: {len(fbx)}; output: {run}")
        log("Measurement only. No deviation threshold; no replacements approved.")
        log("Source files are READ ONLY. BLEND/BLEND1 are not double-counted; TIFF/WLD are not meshes.")
        for p in blend_only:
            log(f"WARNING: BLEND without matching FBX, not scanned: {p}")
        total_counts = Counter()
        global_measurements = []
        csv_fields = ["source", "geometry_id", "model_id", "name", "quadrilateral_envelope",
                      "width_m", "depth_m", "height_m",
                      "max_deviation_m", "max_deviation_pct_shortest_dimension",
                      "max_face_plane_error_m", "max_corner_displacement_m",
                      "rms_vertex_surface_distance_m", "max_right_angle_error_deg",
                      "footprint_box_fill_ratio", "boundary_edges", "nonmanifold_edges",
                      "connected_components", "degenerate_faces"]
        with (run / "measurements.csv").open("w", encoding="utf-8-sig", newline="") as csv_file:
            csv.DictWriter(csv_file, fieldnames=csv_fields).writeheader()
        with (run / "quadrilaterals.csv").open("w", encoding="utf-8-sig", newline="") as csv_file:
            csv.DictWriter(csv_file, fieldnames=csv_fields).writeheader()
        for index, path in enumerate(fbx, 1):
            relative = str(path.relative_to(args.root))
            log(f"FILE {index}/{len(fbx)}; files remaining after this: {len(fbx)-index}; {relative}")
            try:
                result = scan_file(path, args, log)
                name = f"{index:03d}_{path.stem}_{hashlib.sha256(relative.encode()).hexdigest()[:8]}.json"
                atomic_json(run / name, result)
                total_counts.update(result["counts"])
                with (run / "measurements.csv").open("a", encoding="utf-8", newline="") as csv_file, \
                        (run / "quadrilaterals.csv").open("a", encoding="utf-8", newline="") as quad_file:
                    writer = csv.DictWriter(csv_file, fieldnames=csv_fields, extrasaction="ignore")
                    quad_writer = csv.DictWriter(quad_file, fieldnames=csv_fields, extrasaction="ignore")
                    for record in result["measurements"]:
                        row = {**record, "source": relative, "width_m": record["size_m"][0],
                               "depth_m": record["size_m"][1], "height_m": record["size_m"][2]}
                        writer.writerow(row)
                        if record["quadrilateral_envelope"]:
                            quad_writer.writerow(row)
                        global_measurements.append({k: record[k] for k in ("max_deviation_m", "quadrilateral_envelope")})
                summary["files"].append({"source": relative, "result": name,
                                         "placement_count": result["placement_count"], "counts": result["counts"]})
            except Exception as error:
                log(f"ERROR: {relative}: {error}\n{traceback.format_exc()}")
                summary["errors"].append({"source": relative, "error": str(error)})
            summary["counts"] = dict(total_counts)
            summary["deviation_summary_all"] = deviation_summary(global_measurements)
            summary["deviation_summary_quadrilateral"] = deviation_summary([r for r in global_measurements if r["quadrilateral_envelope"]])
            summary["files_processed"] = index
            atomic_json(run / "summary.json", summary)
            log(f"TOTAL measured {total_counts['measured']:,}; quadrilateral {total_counts['quadrilateral_envelopes']:,}; "
                f"unmeasured {total_counts['unmeasured']:,}; "
                f"file errors {len(summary['errors'])}; files remaining {len(fbx)-index}")
        status = int(bool(summary["errors"] or blend_only or not fbx))
        summary["status"] = "complete" if status == 0 else "complete_with_errors_or_uncovered_sources"
        atomic_json(run / "summary.json", summary)
        log(f"FINISHED: {summary['status']}; results: {run}")
    except KeyboardInterrupt:
        print("Interrupted. Previously completed file reports are preserved.", flush=True)
        status = 130
    except Exception:
        traceback.print_exc()
    finally:
        if log_file:
            log_file.close()
        if args.pause:
            try:
                input("\nFinished. Press ENTER to close this window...")
            except (EOFError, KeyboardInterrupt):
                pass
    return status


if __name__ == "__main__":
    sys.exit(main())
