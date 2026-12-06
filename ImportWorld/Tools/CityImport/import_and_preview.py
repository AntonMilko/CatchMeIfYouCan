"""Rendered editor entry point for reimport plus saved-map verification."""
from pathlib import Path
import runpy
scripts=Path(__file__).resolve().parent
runpy.run_path(str(scripts/'import_test_area.py'),run_name='__city_import__')
runpy.run_path(str(scripts/'verify_and_preview.py'),run_name='__city_preview__')
