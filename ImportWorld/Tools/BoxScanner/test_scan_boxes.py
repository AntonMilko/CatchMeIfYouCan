"""Geometry regressions and an independent binary FBX fixture (32/64-bit nodes)."""
import argparse
import csv
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

import numpy as np

from scan_boxes import FbxReader, model_matrix, rotation, scan_file
from box_measurements import measure_box, deviation_summary


def prism(outline, height=800):
    n = len(outline)
    vertices = np.array([[x, y, z] for z in (0, height) for x, y in outline], dtype=float)
    faces = [list(reversed(range(n))), list(range(n, 2*n))]
    faces.extend([[i, (i+1) % n, (i+1) % n+n, i+n] for i in range(n)])
    return vertices, faces


def cube():
    return prism([(0, 0), (2000, 0), (2000, 1000), (0, 1000)])


def encode_faces(faces):
    result = []
    for face in faces:
        result.extend(face[:-1])
        result.append(-face[-1]-1)
    return np.array(result, dtype=np.int32)


def fixture(path, version=7400):
    """Create minimal FBX independently of the production parser."""
    vertices, faces = cube()
    def prop(value):
        if isinstance(value, str):
            data = value.encode()
            return b'S' + struct.pack('<I', len(data)) + data
        if isinstance(value, int):
            return b'L' + struct.pack('<q', value)
        if isinstance(value, float):
            return b'D' + struct.pack('<d', value)
        kind, data = value
        compressed = zlib.compress(data.tobytes())
        return kind + struct.pack('<III', data.size, 1, len(compressed)) + compressed
    nullsize = 25 if version >= 7500 else 13
    fmt = '<QQQB' if version >= 7500 else '<IIIB'
    def node(name, props, children=()):
        return name, props, children
    def setting(name, *values):
        return node('P', [name, '', '', '', *values])
    tree = [
        node('GlobalSettings', [], [node('Properties70', [], [
            setting('UnitScaleFactor', 100.0), setting('UpAxis', 2), setting('UpAxisSign', 1)])]),
        node('Objects', [], [
            node('Geometry', [10, 'test\x00\x01Geometry', 'Mesh'], [
                node('Vertices', [(b'd', np.asarray(vertices, dtype='<f8').reshape(-1))]),
                node('PolygonVertexIndex', [(b'i', encode_faces(faces).astype('<i4'))])]),
            node('Model', [20, 'test\x00\x01Model', 'Mesh'], [node('Properties70', [], [
                setting('Lcl Translation', 1.0, 2.0, 3.0),
                setting('Lcl Scaling', 2.0, 2.0, 2.0)])])]),
        node('Connections', [], [node('C', ['OO', 10, 20]), node('C', ['OO', 20, 0])])]
    def serialize(item, offset):
        name, props, children = item
        name = name.encode()
        properties = b''.join(prop(p) for p in props)
        current = offset + nullsize + len(name) + len(properties)
        body = b''
        for child in children:
            data = serialize(child, current)
            body += data
            current += len(data)
        if children:
            body += bytes(nullsize)
        end = offset + nullsize + len(name) + len(properties) + len(body)
        return struct.pack(fmt, end, len(props), len(properties), len(name)) + name + properties + body
    data = b'Kaydara FBX Binary  \x00\x1a\x00' + struct.pack('<I', version)
    for item in tree:
        data += serialize(item, len(data))
    path.write_bytes(data + bytes(nullsize))


class MeasurementTests(unittest.TestCase):
    def measure(self, vertices, faces, **kwargs):
        return measure_box(vertices, encode_faces(faces), up_axis=2, **kwargs)

    def test_exact_box(self):
        box, reason = self.measure(*cube())
        self.assertIsNone(reason)
        np.testing.assert_allclose(sorted(box['size_m']), [8, 10, 20], atol=1e-6)
        np.testing.assert_allclose(box['center_fbx_world_cm'], [1000, 500, 400], atol=.001)
        self.assertLess(box['max_deviation_m'], 1e-7)
        self.assertTrue(box['quadrilateral_envelope'])
        self.assertFalse(box['replacement_approved'])

    def test_rotation_translation_and_large_coordinates(self):
        vertices, faces = cube()
        rot = rotation([0, 0, 37])
        offset = np.array([8e7, -7e7, 500])
        box, reason = self.measure(vertices @ rot.T + offset, faces)
        self.assertIsNone(reason)
        np.testing.assert_allclose(box['center_fbx_world_cm'], np.array([1000, 500, 400]) @ rot.T + offset, atol=.01)
        self.assertAlmostEqual(np.linalg.det(box['axes_fbx_world_columns']), 1, places=7)
        axes = np.array(box['axes_fbx_world_columns'])
        local = (vertices @ rot.T + offset - box['center_fbx_world_cm']) @ axes
        np.testing.assert_allclose(np.ptp(local, axis=0), box['size_cm'], atol=.01)
        self.assertLess(box['max_deviation_m'], 1e-5)

    def test_y_up_with_rotation_and_scale(self):
        vertices, faces = cube()
        world = vertices @ rotation([-90, 0, 0]).T * 100
        box, reason = measure_box(world, encode_faces(faces), up_axis=1)
        self.assertIsNone(reason)
        np.testing.assert_allclose(box['center_fbx_world_cm'], [100000, 40000, -50000], atol=.01)

    def test_half_metre_and_multiple_metres_recorded_without_filter(self):
        values = []
        for error_cm in (4, 50, 150, 300):
            vertices, faces = cube()
            vertices[6, 0] -= error_cm
            box, reason = self.measure(vertices, faces)
            self.assertIsNone(reason)
            self.assertFalse(box['replacement_approved'])
            self.assertAlmostEqual(box['max_deviation_m'], error_cm/100, places=6)
            values.append(box['max_deviation_m'])
        self.assertEqual(values, sorted(values))

    def test_large_trapezoid_is_measured_as_quadrilateral(self):
        box, reason = self.measure(*prism([(0,0), (2000,0), (1500,1000), (0,1000)]))
        self.assertIsNone(reason)
        self.assertTrue(box['quadrilateral_envelope'])
        self.assertGreaterEqual(box['max_deviation_m'], 4)
        self.assertGreater(box['max_right_angle_error_deg'], 10)

    def test_l_shape_measured_but_not_labelled_quadrilateral(self):
        box, reason = self.measure(*prism([(0,0), (2000,0), (2000,500), (500,500), (500,1000), (0,1000)]))
        self.assertIsNone(reason)
        self.assertFalse(box['quadrilateral_envelope'])
        self.assertGreater(box['max_deviation_m'], 1)

    def test_open_bottom_keeps_topology_diagnostic(self):
        vertices, faces = cube()
        box, reason = self.measure(vertices, faces[1:])
        self.assertIsNone(reason)
        self.assertEqual(box['boundary_edges'], 4)
        self.assertLess(box['max_deviation_m'], 1e-7)
        self.assertEqual(box['approx_face_coverage'][4], 0)

    def test_missing_wall_kept_with_diagnostics(self):
        vertices, faces = cube()
        box, reason = self.measure(vertices, faces[:2]+faces[3:])
        self.assertIsNone(reason)
        self.assertEqual(box['boundary_edges'], 4)
        self.assertFalse(box['replacement_approved'])

    def test_roof_slope_measured(self):
        vertices, faces = cube()
        vertices[[6, 7], 2] += 200
        box, reason = self.measure(vertices, faces)
        self.assertIsNone(reason)
        self.assertGreater(box['max_deviation_m'], 1)

    def test_duplicate_faces_diagnosed(self):
        vertices, faces = cube()
        box, reason = self.measure(vertices, faces+[faces[2]])
        self.assertIsNone(reason)
        self.assertGreater(box['nonmanifold_edges'], 0)

    def test_flat_and_lines_not_measurable(self):
        vertices, faces = cube()
        vertices[:, 2] = 0
        self.assertIsNone(self.measure(vertices, faces)[0])
        self.assertIsNone(self.measure(vertices, [])[0])

    def test_triangulated_split_vertices(self):
        vertices, faces = cube()
        triangles = [t for a,b,c,d in faces for t in ([a,b,c], [a,c,d])]
        split = np.array([vertices[i] for tri in triangles for i in tri])
        split_faces = [list(range(i, i+3)) for i in range(0, len(split), 3)]
        box, reason = self.measure(split, split_faces)
        self.assertIsNone(reason)
        self.assertLess(box['max_deviation_m'], 1e-7)
        self.assertEqual(box['boundary_edges'], 0)

    def test_scenarios_are_cumulative_and_do_not_change_records(self):
        records = [{'max_deviation_m': x} for x in (0, .3, .5, 1.5, 4, 50)]
        result = deviation_summary(records)
        self.assertEqual(result['measured_placements'], 6)
        self.assertEqual(next(s for s in result['scenarios'] if s['max_deviation_m'] == .5)['placements_at_or_below'], 3)
        self.assertEqual(next(s for s in result['scenarios'] if s['max_deviation_m'] == 2)['placements_at_or_below'], 4)
        self.assertEqual(len(records), 6)
        self.assertIsNone(deviation_summary([])['quantiles_m']['0.5'])

    def test_unsupported_pivot_reported(self):
        node = ('Model', [], [('Properties70', [], [('P', ['RotationPivot', '', '', '', 1, 0, 0], [])])])
        with self.assertRaisesRegex(ValueError, 'unsupported_transform'):
            model_matrix(node)

    def test_binary_fbx_end_to_end(self):
        for version in (7400, 7500):
            with self.subTest(version=version), tempfile.TemporaryDirectory() as temp:
                path = Path(temp) / 'fixture.fbx'
                fixture(path, version)
                self.assertEqual(FbxReader(path).read()[0][0], 'GlobalSettings')
                result = scan_file(path, argparse.Namespace(), lambda _: None)
                self.assertEqual(result['counts']['measured'], 1)
                self.assertEqual(result['counts']['quadrilateral_envelopes'], 1)
                np.testing.assert_allclose(result['measurements'][0]['center_fbx_world_cm'], [200100, 100200, 80300], atol=.01)

    def test_cli_writes_csv_and_threshold_scenarios(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / 'input'
            root.mkdir()
            fixture(root / 'fixture.fbx')
            output = Path(temp) / 'output'
            cli = Path(__file__).with_name('scan_boxes.py')
            result = subprocess.run([sys.executable, str(cli), '--root', str(root), '--output', str(output)],
                                    capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            run = next(output.iterdir())
            summary = json.loads((run/'summary.json').read_text('utf8'))
            self.assertEqual(summary['schema_version'], 2)
            self.assertEqual(summary['counts']['quadrilateral_envelopes'], 1)
            self.assertEqual(summary['deviation_summary_quadrilateral']['measured_placements'], 1)
            for name in ['measurements.csv', 'quadrilaterals.csv']:
                with (run/name).open(encoding='utf-8-sig', newline='') as f:
                    rows = list(csv.DictReader(f))
                self.assertEqual(len(rows), 1)
                self.assertIn('height_m', rows[0])
            self.assertIn('remaining 0', result.stdout)


if __name__ == '__main__':
    unittest.main(verbosity=2)
