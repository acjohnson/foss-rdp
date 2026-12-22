// Standalone Dart runs from outside the Flutter project, so a relative import
// and command-line output are intentional.
// ignore_for_file: avoid_relative_lib_imports, avoid_print

// Run against a built bundle from a different working directory. This uses the
// same loader as the app, then verifies the ABI symbols it needs are present.
import 'dart:ffi';
import 'dart:io';

import '../lib/native_library.dart';

void main(List<String> args) {
  if (args.length != 1) throw ArgumentError('Expected bundle executable path');
  Directory.current = Directory.systemTemp;
  final library = openNativeLibrary(executablePath: args.single);
  for (final symbol in [
    'frdp_session_connect',
    'frdp_session_metrics_json',
    'frdp_session_set_audio',
    'frdp_session_clipboard_flags',
    'frdp_session_desktop_clipboard_tick',
    'frdp_session_set_clipboard',
    'frdp_session_observe_clipboard',
    'frdp_session_take_clipboard',
    'frdp_session_finish_clipboard',
    'frdp_session_poll_frame',
    'frdp_session_disconnect',
    'frdp_frame_free',
    'frdp_string_free',
    'frdp_session_pointer_move',
    'frdp_session_pointer_button',
    'frdp_session_key',
    'frdp_session_wheel',
  ]) {
    library.lookup<Void>(symbol);
  }
  print('Native library loaded and ABI symbols found.');
}
