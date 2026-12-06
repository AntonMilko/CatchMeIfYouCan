# Box deviation measurements (schema v2)

Актуальный запуск выбранных городов и перенос на другой ПК: [PIPELINE_RU.md](../../PIPELINE_RU.md). Ниже описан прежний Python-анализатор; PS1-лаунчеры теперь запускают общий Rust-пайплайн.

The script measures deviations from a rectangular box. **No replacement threshold
is applied.** Half-metre, several-metre and larger errors are all retained.
Original FBX/BLEND assets are never edited. Python 3.10+ and NumPy are required.

Run `Run-BoxScanner.ps1` in a separate PowerShell window, or from a project console:

```powershell
python -u ImportWorld/Tools/BoxScanner/scan_boxes.py --pause
```

Every binary FBX under `ArtSource` is scanned recursively. The launcher requests no
confirmation before scanning and waits for Enter after success or failure. Progress
includes remaining files/meshes. Each run gets a new folder in `ImportWorld/Results/BoxScanner`.

## Outputs

- `quadrilaterals.csv`: placements with a four-corner horizontal convex envelope;
  source paths/IDs, dimensions, deviations in metres and percentages, diagnostics.
- `measurements.csv`: all measurable meshes, including other footprint shapes,
  so potentially interesting candidates are not discarded by the footprint label.
- One JSON per FBX: full measurements, reference box transforms and topology
  diagnostics; unmeasurable objects are listed with reasons.
- `summary.json`: counts, error quantiles and cumulative what-if counts for
  0.05 / 0.1 / 0.2 / 0.5 / 1 / 2 / 3 / 5 / 10 metres, separately for all measured
  meshes and four-corner envelopes. These are scenarios, never acceptance filters.
- `scan.log`: flushed progress and errors. Reports are saved after every file.

Counts are **placements**, not deduplicated unique assets. Identical buildings and
objects duplicated across tile boundaries are not deduplicated at this stage.

## Measurement definition

Reference box: minimum-area enclosing rectangle of the horizontal convex hull,
extruded from minimum to maximum elevation, upright in FBX's declared up axis.
This is a reproducible reference, not a least-squares/minimax fit; another box
position/orientation could reduce the measured error.

- `max_face_plane_error_m`: for each polygon find the box plane minimizing its
  maximum vertex distance; report the maximum of these errors across polygons.
- `max_corner_displacement_m`: maximum distance from an ideal box corner to the
  nearest source vertex. All eight distances are also recorded in JSON.
- `max_deviation_m`: maximum of those two values; used for scenario counts.
- `max_deviation_pct_shortest_dimension`: deviation divided by the shortest box
  dimension, as a percentage. Metre-scale error should be considered with size.
- Other diagnostics: vertex-to-box-surface maximum/RMS, face-plane RMS, footprint
  angles/fill ratio, approximate face coverage, boundary/nonmanifold edge counts,
  connected components and degenerate faces.

This is a discrete diagnostic, **not exact surface-to-surface Hausdorff distance**.
Even zero deviation does not prove a replacement is safe: a missing wall can share
all its remaining corner positions. Review topology/coverage alongside the score.
`replacement_approved` is always false; this stage approves no replacements.

A four-corner convex envelope does not prove four solid walls or no courtyard.
Interior geometry and pitched roofs may exist; retain and inspect the diagnostics.
Collinear hull vertices are simplified only within 0.1 cm numerical precision,
independently of future replacement tolerances. Topology welding uses a 0.001 cm
quantization grid. Measurement itself uses unrounded original positions.
Flat/degenerate geometry, no faces, invalid indices and unsupported transforms
are unmeasurable rather than rejected for their deviation.

## Coordinates and coverage

Coordinates are FBX WORLD centimetres, **not Unreal axes**. `size_cm` contains full
box dimensions, `center_fbx_world_cm` the centre, and columns of
`axes_fbx_world_columns` the box axes. File axis settings and model transforms are
retained. Geographic tile origins and axis conversion must be checked before
engine reconstruction.

Every FBX is processed, including matching names in different folders. BLEND and
BLEND1 are authoring files/backups, not extra placements. BLEND without a matching
same-directory FBX is explicitly reported and marks the run incomplete. TIFF/WLD
and other extensions are inventoried only. ASCII FBX is unsupported. Parented
transforms, pivots and non-XYZ rotation orders are reported as unsupported rather
than guessing their world placement.

Old schema-v1 validation reports in `ImportWorld/Results/BoxScannerValidation` used the former
20 cm filter. Schema-v2 results supersede them; no former threshold is used now.

## Checks

```powershell
python -m unittest discover -s ImportWorld/Tools/BoxScanner -p 'test_*.py' -v
```
