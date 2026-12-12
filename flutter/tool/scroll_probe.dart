// Test-only: production ViewerPage, GTK mouse wheel and framework touchpad path.
// ignore_for_file: avoid_print
import 'dart:convert';
import 'dart:io';
import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:foss_rdp_client/native_client.dart';

Future<void> runScrollProbe(NativeSession session) async {
  RenderBox? surface;
  void visit(Element element) {
    if (element.widget is RawImage && (element.widget as RawImage).image != null) {
      final render = element.findRenderObject();
      if (render is RenderBox && render.hasSize) surface = render;
    }
    element.visitChildren(visit);
  }
  final deadline = Stopwatch()..start();
  while (surface == null && deadline.elapsed.inSeconds < 15) {
    await Future<void>.delayed(const Duration(milliseconds: 100));
    WidgetsBinding.instance.rootElement?.visitChildren(visit);
  }
  if (surface == null) throw StateError('no production viewer image');
  final center = surface!.localToGlobal(surface!.size.center(Offset.zero));
  print('FRDP_SCROLL_READY ${jsonEncode({'x': center.dx, 'y': center.dy})}');
  final gate = File(Platform.environment['FOSS_RDP_SCROLL_GATE']!);
  while (!gate.existsSync() && deadline.elapsed.inSeconds < 30) {
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  if (!gate.existsSync()) throw StateError('scroll fixture gate timed out');
  const pointer = 9001;
  final binding = WidgetsBinding.instance;
  binding.handlePointerEvent(PointerPanZoomStartEvent(pointer: pointer, position: center));
  var pan = Offset.zero;
  for (final delta in [const Offset(0, 3), const Offset(0, -3),
    const Offset(3, 0), const Offset(-3, 0), const Offset(.25, -.5)]) {
    pan += delta;
    binding.handlePointerEvent(PointerPanZoomUpdateEvent(pointer: pointer,
      position: center, pan: pan, panDelta: delta));
    await Future<void>.delayed(const Duration(milliseconds: 100));
  }
  binding.handlePointerEvent(PointerPanZoomUpdateEvent(pointer: pointer,
    position: center, pan: pan, scale: 2, rotation: 1));
  binding.handlePointerEvent(PointerPanZoomEndEvent(pointer: pointer, position: center));
  await Future<void>.delayed(const Duration(milliseconds: 500));
  print('FRDP_SCROLL_DONE');
  session.disconnect();
  exit(0);
}
