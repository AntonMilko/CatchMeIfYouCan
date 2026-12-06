"""Build a compact review of real eight-control-point meshes; source FBX is read-only."""
import argparse
import base64
from collections import Counter
import gzip
import json
from pathlib import Path

import numpy as np

from scan_boxes import FbxReader


def coverage_ok(m):
    c = m['approx_face_coverage']
    return (all(abs(c[i]-1) <= .02 for i in (0, 1, 2, 3, 5))
            and (c[4] <= .001 or abs(c[4]-1) <= .02)
            and m['connected_components'] == 1 and m['nonmanifold_edges'] == 0
            and m['degenerate_faces'] == 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--template', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    summary = json.loads((args.run/'summary.json').read_text('utf8'))
    byfile, allrows = [], []
    for entry in summary['files']:
        report = json.loads((args.run/entry['result']).read_text('utf8'))
        rows = [m for m in report['measurements'] if m['source_vertex_count'] == 8]
        allrows.extend((entry['source'], m) for m in rows)
        byfile.append((report['source'], rows))
    # Every one of the 3,957 placements outside the 50 cm geometry criteria.
    # Additional low-error examples are explicitly a sample, not the full city.
    selected = {(source, m['model_id']) for source, m in allrows
                if m['max_deviation_m'] > .5 or not m['quadrilateral_envelope']}
    for low, high in ((0, .05), (.05, .2), (.2, .5)):
        band = sorted([(source, m) for source, m in allrows
                       if low < m['max_deviation_m'] <= high], key=lambda x: x[1]['max_deviation_m'])
        if band:
            for index in np.linspace(0, len(band)-1, min(24, len(band))).astype(int):
                source, m = band[index]
                selected.add((source, m['model_id']))
    thresholds = [.05, .1, .2, .5, 1, 2, 3, 5, 10]
    stats = []
    for t in thresholds:
        geom = sum(m['max_deviation_m'] <= t and m['quadrilateral_envelope'] for _, m in allrows)
        checked = sum(m['max_deviation_m'] <= t and m['quadrilateral_envelope'] and coverage_ok(m) for _, m in allrows)
        stats.append([t, geom, checked, len(allrows)-geom])
    records, diagnosis = [], Counter()
    for path, rows in byfile:
        source = str(Path(path).relative_to(summary['root']))
        wanted = [m for m in rows if (source, m['model_id']) in selected]
        if not wanted:
            continue
        nodes = FbxReader(Path(path)).read()
        objects = next(n[2] for n in nodes if n[0] == 'Objects')
        geos = {int(n[1][0]): n for n in objects if n[0] == 'Geometry'}
        report = next(e for e in summary['files'] if e['source'] == source)
        # Source settings carry unit scale; model matrix is already evaluated by scanner.
        saved = json.loads((args.run/report['result']).read_text('utf8'))
        unit = float(saved['settings'].get('UnitScaleFactor', [1])[0])
        tile = Path(path).parent.name
        for m in wanted:
            node = geos[m['geometry_id']]
            children = {c[0]: c[1] for c in node[2]}
            v = np.asarray(children['Vertices'][0]).reshape(-1, 3)
            matrix = np.array(m['model_world_matrix_source_units'])
            world = (v @ matrix[:3, :3].T + matrix[:3, 3])*unit
            axes = np.array(m['axes_fbx_world_columns'])
            local = (world-np.array(m['center_fbx_world_cm'])) @ axes / 100
            dimensions = np.array(m['size_m'])
            flat = np.asarray(children['PolygonVertexIndex'][0], dtype=np.int64)
            indices = np.where(flat < 0, -flat-1, flat)
            ends = np.flatnonzero(flat < 0)
            edges, start = set(), 0
            for end in ends:
                ids = indices[start:end+1]
                start = end+1
                for a, b in zip(ids, np.roll(ids, -1)):
                    if a != b:
                        edges.add(tuple(sorted((int(a), int(b)))))
            assert len(local) == 8 and all(0 <= a < 8 and 0 <= b < 8 for a,b in edges)
            corners = [np.where(c, dimensions[:2]/2, -dimensions[:2]/2)
                       for c in np.ndindex(2, 2)]
            plan_error = max(float(np.min(np.linalg.norm(local[:, :2]-corner, axis=1))) for corner in corners)
            if m['max_deviation_m'] > .5 or not m['quadrilateral_envelope']:
                diagnosis['outside_50cm'] += 1
                if plan_error <= .5:
                    diagnosis['outside_50cm_but_plan_corners_within_50cm'] += 1
                if not coverage_ok(m):
                    diagnosis['outside_50cm_with_surface_diagnostics'] += 1
            records.append([tile, m['name'], round(m['max_deviation_m'], 6),
                            int(coverage_ok(m)), int(m['quadrilateral_envelope']),
                            np.round(dimensions, 4).tolist(), np.round(local, 4).reshape(-1).tolist(),
                            [n for edge in sorted(edges) for n in edge], round(plan_error, 6),
                            [round(x, 3) for x in m['approx_face_coverage']]])
        print(f'Tile {tile}: extracted {len(wanted)} actual source meshes', flush=True)
    payload = {'rows': records, 'stats': stats, 'total': len(allrows),
               'diagnosis': dict(diagnosis), 'source_run': args.run.name,
               'schema': ['tile','name','error3d_m','surface_checks_ok','quad','size_m',
                          'vertices_box_local_m','edge_index_pairs','plan_corner_error_m','coverage']}
    assert len(records) == len(selected), (len(records), len(selected))
    encoded = base64.b64encode(gzip.compress(json.dumps(payload, ensure_ascii=False, separators=(',', ':')).encode('utf8'))).decode('ascii')
    html = args.template.read_text('utf8').replace('__BOX_REVIEW_DATA__', encoded)
    assert '__BOX_REVIEW_DATA__' not in html
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(html, encoding='utf8')
    (args.output.with_suffix('.data.json')).write_text(json.dumps(payload, ensure_ascii=False, separators=(',', ':')), encoding='utf8')
    assert args.output.stat().st_size < 1024*1024, 'Inline visual exceeds size budget'
    print(json.dumps({'placements_displayable': len(records), 'diagnosis': dict(diagnosis),
                      'html_bytes': args.output.stat().st_size, 'output': str(args.output)}, ensure_ascii=False))


if __name__ == '__main__':
    main()
