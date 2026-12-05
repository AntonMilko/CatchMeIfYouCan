"""Continuous box-fit measurements. No replacement tolerance or acceptance gate."""
from collections import Counter
import math

import numpy as np


def hull2(points):
    points = sorted(set(map(tuple, points)))
    if len(points) < 3:
        return np.array(points)
    def cross(a, b, c):
        return (b[0]-a[0])*(c[1]-a[1]) - (b[1]-a[1])*(c[0]-a[0])
    lower, upper = [], []
    for seq, dest in ((points, lower), (reversed(points), upper)):
        for p in seq:
            while len(dest) >= 2 and cross(dest[-2], dest[-1], p) <= 0:
                dest.pop()
            dest.append(p)
    return np.array(lower[:-1] + upper[:-1])


def polygon_area(points):
    return abs(float(np.sum(points[:, 0]*np.roll(points[:, 1], -1) -
                            points[:, 1]*np.roll(points[:, 0], -1)))) / 2


def simplify_hull(hull):
    """Remove only numerical/collinear points, within 0.1 cm, never metre-scale details."""
    hull = hull.copy()
    while len(hull) > 3:
        a, c = np.roll(hull, 1, axis=0), np.roll(hull, -1, axis=0)
        edge = c-a
        length = np.linalg.norm(edge, axis=1)
        error = np.abs(edge[:, 0]*(hull-a)[:, 1]-edge[:, 1]*(hull-a)[:, 0])/np.maximum(length, 1e-12)
        i = int(np.argmin(error))
        if error[i] > 0.1:
            break
        hull = np.delete(hull, i, axis=0)
    return hull


def measure_box(vertices_cm, polygon_indices, up_axis=1, up_sign=1):
    """Measure every non-flat mesh; large deviations are recorded, never rejected.

    Reference: minimum-area enclosing rectangle of horizontal convex hull,
    extruded between minimum/maximum elevation. Score is the maximum of:
    (1) each polygon's best box-plane maximum vertex deviation;
    (2) each ideal box corner's distance to the nearest source vertex.
    This is a conservative discrete diagnostic, NOT an exact surface Hausdorff
    distance, a least-squares fit, or permission to replace a mesh.
    """
    vertices_cm = np.asarray(vertices_cm, dtype=float)
    flat = np.asarray(polygon_indices, dtype=np.int64)
    if len(vertices_cm) < 4 or len(flat) < 3:
        return None, "too_few_vertices_or_no_faces"
    if not np.isfinite(vertices_cm).all():
        return None, "nonfinite_vertices"
    ends = np.flatnonzero(flat < 0)
    if not len(ends) or ends[-1] != len(flat)-1:
        return None, "invalid_polygon_indices"
    indices = np.where(flat < 0, -flat-1, flat)
    if indices.min() < 0 or indices.max() >= len(vertices_cm):
        return None, "invalid_polygon_indices"
    # Use actual positions for fitting/measurement; weld only for topology.
    origin = vertices_cm.mean(axis=0)
    points = vertices_cm-origin
    _, remap = np.unique(np.round(points / 0.001).astype(np.int64), axis=0, return_inverse=True)
    horizontal = [i for i in range(3) if i != up_axis]
    xy, z = points[:, horizontal], points[:, up_axis]*up_sign
    hull = hull2(xy)
    if len(hull) < 3 or np.ptp(z) < 0.001:
        return None, "flat_or_degenerate"
    edges = np.roll(hull, -1, axis=0)-hull
    angles = np.unique(np.round(np.mod(np.arctan2(edges[:, 1], edges[:, 0]), math.pi/2), 12))
    best = None
    for angle in angles:
        c, s = math.cos(angle), math.sin(angle)
        basis = np.array([[c, -s], [s, c]])
        projected = hull @ basis
        area = float(np.prod(np.ptp(projected, axis=0)))
        if best is None or area < best[0]:
            best = area, basis
    area, basis = best
    if area <= 1e-12:
        return None, "flat_or_degenerate"
    local = np.column_stack((xy @ basis, z))
    lo, hi = local.min(axis=0), local.max(axis=0)
    size = hi-lo
    if min(size) < 0.001:
        return None, "flat_or_degenerate"
    corner_errors = []
    for corner in np.ndindex(2, 2, 2):
        target = np.where(corner, hi, lo)
        corner_errors.append(float(np.min(np.linalg.norm(local-target, axis=1))))
    surface_errors = np.min(np.minimum(np.abs(local-lo), np.abs(local-hi)), axis=1)
    face_areas, face_errors = np.zeros(6), []
    edge_counts, adjacency = Counter(), {}
    degenerate_faces, start = 0, 0
    for end in ends:
        ids = indices[start:end+1]
        start = end+1
        if len(ids) < 3:
            degenerate_faces += 1
            continue
        face = local[ids]
        distances = np.column_stack((np.max(np.abs(face-lo), axis=0),
                                     np.max(np.abs(face-hi), axis=0))).reshape(-1)
        face_id = int(np.argmin(distances))
        face_errors.append(float(distances[face_id]))
        plane_axes = [i for i in range(3) if i != face_id//2]
        face_areas[face_id] += polygon_area(face[:, plane_axes])
        if len(set(remap[ids])) < 3:
            degenerate_faces += 1
        for a, b in zip(remap[ids], np.roll(remap[ids], -1)):
            a, b = int(a), int(b)
            edge_counts[tuple(sorted((a, b)))] += 1
            adjacency.setdefault(a, set()).add(b)
            adjacency.setdefault(b, set()).add(a)
    if not face_errors:
        return None, "no_valid_faces"
    remaining, components = set(adjacency), 0
    while remaining:
        components += 1
        pending = [next(iter(remaining))]
        while pending:
            v = pending.pop()
            if v in remaining:
                remaining.remove(v)
                pending.extend(adjacency[v] & remaining)
    outline = simplify_hull(hull)
    angles_deg = []
    for i in range(len(outline)):
        a, b = outline[i-1]-outline[i], outline[(i+1) % len(outline)]-outline[i]
        cosine = float(np.dot(a, b)/max(np.linalg.norm(a)*np.linalg.norm(b), 1e-12))
        angles_deg.append(math.degrees(math.acos(np.clip(cosine, -1, 1))))
    expected = np.repeat([size[1]*size[2], size[0]*size[2], size[0]*size[1]], 2)
    axes = np.zeros((3, 3))
    axes[horizontal, :2] = basis
    axes[up_axis, 2] = up_sign
    if np.linalg.det(axes) < 0:
        axes[:, 1] *= -1
    mid = (lo+hi)/2
    center = origin.copy()
    center[horizontal] += basis @ mid[:2]
    center[up_axis] += mid[2]*up_sign
    max_face, max_corner = max(face_errors), max(corner_errors)
    deviation = max(max_face, max_corner)
    # A quadrilateral convex envelope alone doesn't prove the building has no
    # courtyard, interior walls, or a pitched roof. Preserve diagnostics for review.
    result = {
        "center_fbx_world_cm": center.tolist(), "axes_fbx_world_columns": axes.tolist(),
        "size_cm": size.tolist(), "size_m": (size/100).tolist(),
        "quadrilateral_envelope": len(outline) == 4,
        "footprint_hull_corner_count": len(outline),
        "footprint_hull_local_cm": outline.tolist(),
        "footprint_hull_area_m2": polygon_area(hull)/10000,
        "footprint_box_fill_ratio": polygon_area(hull)/area,
        "footprint_angles_deg": angles_deg,
        "max_right_angle_error_deg": max(abs(a-90) for a in angles_deg),
        "max_deviation_m": deviation/100,
        "max_deviation_pct_shortest_dimension": deviation/min(size)*100,
        "max_face_plane_error_m": max_face/100,
        "rms_face_plane_error_m": float(np.sqrt(np.mean(np.square(face_errors))))/100,
        "max_corner_displacement_m": max_corner/100,
        "corner_displacements_m": [v/100 for v in corner_errors],
        "max_vertex_surface_distance_m": float(max(surface_errors))/100,
        "rms_vertex_surface_distance_m": float(np.sqrt(np.mean(surface_errors**2)))/100,
        "approx_face_coverage": (face_areas/expected).tolist(),
        "boundary_edges": sum(c == 1 for c in edge_counts.values()),
        "nonmanifold_edges": sum(c > 2 for c in edge_counts.values()),
        "connected_components": components, "degenerate_faces": degenerate_faces,
        "replacement_approved": False,
    }
    return result, None


def deviation_summary(records):
    """Cumulative what-if counts only. These thresholds never discard records."""
    values = np.array([r["max_deviation_m"] for r in records], dtype=float)
    return {
        "measured_placements": len(records),
        "quantiles_m": {str(q): float(np.quantile(values, q)) if len(values) else None
                        for q in (0, .25, .5, .75, .9, .95, .99, 1)},
        "scenarios": [{"max_deviation_m": t, "placements_at_or_below": int(np.count_nonzero(values <= t)),
                       "placements_above": int(np.count_nonzero(values > t))}
                      for t in (.05, .1, .2, .5, 1, 2, 3, 5, 10)],
    }
