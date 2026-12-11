// Opt-in Darling experiment entrypoint. Production lib/main.dart is unchanged.
// These markers distinguish Dart execution/build from actual presentation.
import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../lib/main.dart' as application;

void main() {
  final binding = WidgetsFlutterBinding.ensureInitialized();
  // ignore: avoid_print
  print('FRDP_DART_MAIN_ENTERED');
  binding.pointerRouter.addGlobalRoute((PointerEvent event) {
    if (event is PointerDownEvent) {
      // ignore: avoid_print
      print('FRDP_DART_POINTER_DOWN');
    }
  });
  ServicesBinding.instance.keyboard.addHandler((KeyEvent event) {
    if (event is KeyDownEvent) {
      // ignore: avoid_print
      print('FRDP_DART_KEY_DOWN');
    }
    return false;
  });
  binding.addPostFrameCallback((_) {
    // This is NOT proof of GPU completion or window presentation.
    // ignore: avoid_print
    print('FRDP_DART_FIRST_FRAME_BUILT_NOT_PRESENTED');
  });
  unawaited(Future<void>.delayed(const Duration(seconds: 2), () {
    // ignore: avoid_print
    print('FRDP_DART_EVENT_LOOP_ALIVE');
  }));
  application.main();
}
