#!/usr/bin/env python3
"""Audit app-shell logs by boundary; frame-build/timing never imply presentation."""
import argparse
import json
from pathlib import Path
import re

REQUIRED = (
    'FRDP_APP_SHELL_MAIN_ENTERED',
    'FRDP_APPKIT_INITIALIZED',
    'FRDP_NATIVE_BACKING_TRANSFORMS_TESTED',
    'FRDP_FLUTTER_ENGINE_INSTANCE_CREATED',
    'FRDP_NATIVE_WINDOW_CREATED_NOT_PRESENTATION_PROOF',
    'FRDP_NATIVE_VIEW_GEOMETRY_OK',
    'FRDP_DART_MAIN_ENTERED',
    'FRDP_DART_FIRST_FRAME_BUILT_NOT_PRESENTED',
    'FRDP_DART_EVENT_LOOP_ALIVE',
    'FRDP_DART_RASTER_TIMING_RECEIVED_NOT_PRESENTATION_PROOF',
    'FRDP_NATIVE_SYNTHETIC_INPUT_POSTED',
    'FRDP_DART_POINTER_CENTER_DOWN',
    'FRDP_DART_KEY_X_DOWN',
    'FRDP_APP_SHELL_LOOP_COMPLETED',
)
ERRORS = ('FRDP_DART_FRAMEWORK_ERROR', 'FRDP_DART_UNHANDLED_ERROR',
          'FRDP_APP_SHELL_EXCEPTION', 'Unhandled Exception',
          'EXCEPTION CAUGHT BY WIDGETS', '[ERROR:flutter/',
          'Shader compilation error', 'mslc could not compile the source',
          'Iridium: translation failed:', 'Resize timed out')


def audit(text, renderer="impeller"):
    markers = set(re.findall(r'(?<!\w)FRDP_[A-Z_]+(?!\w)', text))
    missing = [item for item in REQUIRED if item not in markers]
    errors = [item for item in ERRORS if item in text]
    return {
        'passed': not missing and not errors,
        'requested_renderer': renderer,
        'missing_markers': missing,
        'error_indicators': errors,
        'dart_entered': 'FRDP_DART_MAIN_ENTERED' in markers,
        'framework_frame_built': 'FRDP_DART_FIRST_FRAME_BUILT_NOT_PRESENTED' in markers,
        'raster_timing_reported': 'FRDP_DART_RASTER_TIMING_RECEIVED_NOT_PRESENTATION_PROOF' in markers,
        'synthetic_appkit_pointer_received_in_dart': 'FRDP_DART_POINTER_CENTER_DOWN' in markers,
        'synthetic_appkit_key_received_in_dart': 'FRDP_DART_KEY_X_DOWN' in markers,
        'visible_presentation_proven': False,
        'hardware_or_x11_input_proven': False,
        'release_build_proven': False,
    }


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--renderer', choices=('impeller', 'skia'), default='impeller')
    args = parser.parse_args()
    result = audit(args.log.read_text(errors='replace'), args.renderer)
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    if not result['passed']:
        raise SystemExit(1)
