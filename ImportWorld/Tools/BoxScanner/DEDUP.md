# Global building deduplication

Run `Run-BuildingDedup.ps1` in a separate PowerShell console. It starts without a
confirmation prompt, logs progress, and waits for Enter after success or failure.
Run the same launcher again after interruption to resume committed work.

Inputs are the completed 18-file measurement run in
`ImportWorld/Results/BoxScanner/20261203_200347_688090`. All FBX sources are read-only. Changed
file sizes/timestamps, changed inventory or changed measurement configuration are
rejected rather than mixing incompatible checkpoints. The script does not perform
export, import, UV changes, normal changes or other source modifications.

## Scope

- Eight-control-point meshes with a quadrilateral envelope and measured box
  deviation <=3 metres are recorded as cube placements, not compared further.
  Surface warnings are preserved separately; no extra 2% coverage filter silently
  overrides the chosen cube tolerance.
- The 18 known `EXPORT_OSM_MAPNIK...` underlays are recorded separately.
- All other measurable meshes from all source files enter ONE global catalogue.
  Source paths, model IDs, original transforms and canonical-to-FBX placement
  matrices are preserved. Unmeasurable source objects remain in the inventory.
- Matching ignores position and compensates yaw rotation. It preserves dimensions,
  height profiles, concavity and roofs. Scale variants and reflected shapes are
  not merged in this version. Differing tessellation can match in the approximate
  surface pass. Existing materials/UVs/normals are not compared: this is geometry
  reuse analysis, before generating the final materials and normals.
- Tile coordinate origins differ and are NOT geographically reconciled here.
  Shape reuse is measured, but duplicate physical locations are not removed.

## Processing

1. Extract and cache geometry from every FBX, with a transactional checkpoint per
   file. Concave polygons are ear-clipped, not filled with a triangle fan. Failed
   triangulation is recorded as an unresolved mesh for separate import/review.
2. Group numerical-exact geometry/connectivity using a 1 micrometre coordinate
   grid in a centred, yaw-aligned frame. Vertex order, polygon start/winding and
   quarter-turn box-axis ambiguity do not affect the fingerprint. These groups
   are conservative: tiny coordinate differences and alternate tessellation can
   leave the same practical shape in separate groups until the surface pass.
3. Create a global candidate index using horizontal diameter, minimum horizontal
   caliper width and height. For a true surface Hausdorff distance <=d under yaw
   and translation, each extent differs by <=2*d. The index uses that broad bound
   with a 3 metre review ceiling. Neither vertex count nor surface area excludes
   candidate pairs. This avoids expensive surface comparisons of obviously
   different sizes while searching across all assets, not just inside each tile.
4. Compare candidates using four yaw starts, sampled-cloud ICP and triangle-surface
   ICP. Measure BOTH directions against actual surface triangles, not only vertex
   clouds. Default surface samples: 96 area-weighted points plus up to 128 source
   vertices and 48 triangle centres per direction. Nearest-point queries to the
   supplied triangles are exact; surface sampling and alignment are approximate.
5. Store all reviewed pairs whose sample p95 error <=3 metres. Store maximum,
   p95, RMS, fractions within several distances, and the B-to-A rigid transform.
   The 3 metre review ceiling is a SEARCH setting, NOT approval to merge buildings.
6. At completion, propose groups for 1/5/10/25/50 cm and 1/2/3 m maximum sampled
   error. Every member must match the group's representative directly; similarity
   is never propagated through an A~B~C chain. These groups remain review-only.

## Outputs and continuation

`ImportWorld/Results/BuildingDedup/saint_petersburg_3m_v1` contains:

- `catalog.sqlite3` (+ WAL/SHM while running): geometry cache, placements, exact
  groups, near pairs, errors, progress and proposed grouping scenarios.
- `scan.log`: appended, flushed console log.
- `summary.json`: counts after extraction and final statistics after matching.
  Live pair progress is logged to console/file and checkpointed in SQLite.
- `exact_groups.jsonl`: completed numerical-exact groups and placement transforms.
- `near_pairs.csv`: completed reviewed pairs and measured errors.
- SQLite `proposals`: `(tolerance, shape_id, representative)` assignments for each
  proposed grouping scenario, with direct representative comparisons.

Each comparison batch and its resume cursor commit together. At most the current
batch is repeated after an abrupt interruption. Errors are explicit and preserved.
An OS file lock prevents two runs writing the same work directory. Default worker
count in the launcher is four; source extraction and catalogue writing stay in
the main process. Completed runs reopen and regenerate reports without repeating
the matching pass. Use another `--work` directory when changing analysis settings.

## Limits

This does not prove continuous geometric identity. Finite sampling can miss small
features, and ICP can settle in local minima on complex/symmetric objects.
Maximum errors in reports are **sampled** maxima, not certified Hausdorff bounds.
Candidate extent bounds are necessary conditions for true surface closeness, not
proof of a match. Approximate unique-asset totals are proposals for visual review.
The catalogue includes measurable map geometry, not a semantic classification of
every object as a building. Raw placement totals include cross-tile duplication.

## Verification

```powershell
python -m unittest discover -s ImportWorld/Tools/BoxScanner -p 'test_*.py' -v
```

For a bounded real-data validation, use a SEPARATE work folder and e.g.
`--file-limit 2 --max-pairs 16 --workers 2 --samples 48 --batch-size 8`.
Pair-limited validation is intentionally marked partial and is resumable. The full
launcher has neither a file limit nor a pair limit.
