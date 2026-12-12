import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/remote_scroll_region.dart';

void main() {
  testWidgets('wheel signals and incremental touchpad pans cover all four axes', (tester) async {
    final sent = <Offset>[];
    await tester.pumpWidget(RemoteScrollRegion(
      acceptPosition: (_) => true,
      sendWheel: sent.add,
      child: const SizedBox.expand(),
    ));
    const position = Offset(100, 100);
    for (final delta in [const Offset(0, -10), const Offset(0, 10), const Offset(-10, 0), const Offset(10, 0)]) {
      tester.binding.handlePointerEvent(PointerScrollEvent(position: position, scrollDelta: delta));
    }
    tester.binding.handlePointerEvent(const PointerPanZoomStartEvent(pointer: 7, position: position));
    // Cumulative pan deliberately differs: only incremental panDelta is sent.
    for (final delta in [const Offset(0, 2), const Offset(0, -2), const Offset(2, 0), const Offset(-2, 0)]) {
      tester.binding.handlePointerEvent(PointerPanZoomUpdateEvent(pointer: 7, position: position,
        pan: const Offset(999, 999), panDelta: delta));
    }
    tester.binding.handlePointerEvent(const PointerPanZoomEndEvent(pointer: 7, position: position));
    expect(sent, [const Offset(0, -10), const Offset(0, 10), const Offset(-10, 0), const Offset(10, 0),
      const Offset(0, -2), const Offset(0, 2), const Offset(-2, 0), const Offset(2, 0)]);
  });

  testWidgets('initial generation discovery does not truncate a gesture', (tester) async {
    final sent = <Offset>[];
    Widget region(Object? generation) => RemoteScrollRegion(
      generation: generation, acceptPosition: (_) => true,
      sendWheel: sent.add, child: const SizedBox.expand(),
    );
    const position = Offset(100, 100);
    await tester.pumpWidget(region(null));
    tester.binding.handlePointerEvent(const PointerPanZoomStartEvent(pointer: 11, position: position));
    await tester.pumpWidget(region(1));
    tester.binding.handlePointerEvent(const PointerPanZoomUpdateEvent(pointer: 11, position: position, panDelta: Offset(0, 2)));
    tester.binding.handlePointerEvent(const PointerPanZoomEndEvent(pointer: 11, position: position));
    expect(sent, [const Offset(0, -2)]);
  });

  testWidgets('reject outside starts, zero/pinch/rotation and invalid deltas; reset on generation', (tester) async {
    final sent = <Offset>[];
    var accepts = false;
    Widget region(int generation) => RemoteScrollRegion(
      generation: generation,
      acceptPosition: (_) => accepts,
      sendWheel: sent.add,
      child: const SizedBox.expand(),
    );
    const position = Offset(100, 100);
    await tester.pumpWidget(region(1));
    tester.binding.handlePointerEvent(const PointerPanZoomStartEvent(pointer: 8, position: position));
    accepts = true;
    tester.binding.handlePointerEvent(const PointerPanZoomUpdateEvent(pointer: 8, position: position, panDelta: Offset(0, 2)));
    tester.binding.handlePointerEvent(const PointerPanZoomEndEvent(pointer: 8, position: position));
    tester.binding.handlePointerEvent(const PointerPanZoomStartEvent(pointer: 9, position: position));
    tester.binding.handlePointerEvent(const PointerPanZoomUpdateEvent(pointer: 9, position: position, scale: 2, rotation: 1));
    tester.binding.handlePointerEvent(const PointerScrollEvent(position: position, scrollDelta: Offset(double.nan, 1)));
    await tester.pumpWidget(region(2));
    tester.binding.handlePointerEvent(const PointerPanZoomUpdateEvent(pointer: 9, position: position, panDelta: Offset(0, 2)));
    tester.binding.handlePointerEvent(const PointerPanZoomEndEvent(pointer: 9, position: position));
    expect(sent, isEmpty);
  });
}
