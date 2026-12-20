import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/touch_control.dart';

class _Clock {
  final delays = <Duration>[];
  void Function()? action;

  TouchScheduler get scheduler => (callback, delay) {
    delays.add(delay);
    action = callback;
    return () => action = null;
  };

  bool get armed => action != null;

  void fire() {
    final callback = action;
    action = null;
    callback?.call();
  }
}

class _Bus {
  final ops = <String>[];
  final rels = <Offset>[];
  final wheels = <Offset>[];
  final zooms = <double>[];
  final zoomAnchors = <Offset>[];

  TouchInputCallbacks callbacks() => TouchInputCallbacks(
    onButton: (button, pressed) => ops.add('btn$button:${pressed ? 'd' : 'u'}'),
    onMoveAbsolute: (position) => ops.add('abs'),
    onMoveRelative: (delta) => rels.add(delta),
    onWheel: (dx, dy) => wheels.add(Offset(dx, dy)),
    onZoom: (multiplier, midpoint) {
      zooms.add(multiplier);
      zoomAnchors.add(midpoint);
    },
  );
}

class _Harness {
  final clock = _Clock();
  final bus = _Bus();
  late final controller = TouchGestureController(
    callbacks: bus.callbacks(),
    scheduler: clock.scheduler,
  );
}

void main() {
  test('direct tap jumps the cursor and sends one left click', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.4, 0.3),
      at: const Duration(milliseconds: 10),
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 120));
    expect(h.bus.ops, ['abs', 'btn1:d', 'btn1:u']);
    expect(h.clock.armed, isFalse);
  });

  test('direct hold presses right via long-press and releases on lift', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.clock.fire();
    expect(h.clock.delays.single, TouchGestureController.longPressDelay);
    expect(h.bus.ops, ['abs', 'btn3:d']);
    h.controller.pointerUp(1, at: const Duration(milliseconds: 800));
    expect(h.bus.ops, ['abs', 'btn3:d', 'btn3:u']);
  });

  test('direct movement beyond slop cancels long-press and follows', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerMove(1, logical: const Offset(140, 100), normalized: const Offset(0.7, 0.5));
    expect(h.clock.armed, isFalse);
    expect(h.bus.ops, ['abs']);
    expect(h.bus.rels, [const Offset(40, 0)]);
    h.controller.pointerMove(1, logical: const Offset(160, 120), normalized: const Offset(0.8, 0.6));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 200));
    expect(h.bus.ops, ['abs']);
    expect(h.bus.rels, [const Offset(40, 0), const Offset(20, 20)]);
  });

  test('double-tap-hold drags with the left button', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 120));
    h.controller.pointerDown(
      1,
      logical: const Offset(112, 104),
      normalized: const Offset(0.55, 0.52),
      at: const Duration(milliseconds: 260),
    );
    expect(h.bus.ops, ['abs', 'btn1:d', 'btn1:u', 'btn1:d']);
    h.controller.pointerMove(1, logical: const Offset(200, 190), normalized: const Offset(0.8, 0.75));
    expect(h.bus.ops.last, 'btn1:d');
    expect(h.bus.rels.single, const Offset(88, 86));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 700));
    expect(h.bus.ops.last, 'btn1:u');
  });

  test('two quick taps without hold chain into a plain double click', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 100));
    h.controller.pointerDown(
      1,
      logical: const Offset(108, 104),
      normalized: const Offset(0.53, 0.52),
      at: const Duration(milliseconds: 200),
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 250));
    expect(h.bus.ops, ['abs', 'btn1:d', 'btn1:u', 'btn1:d', 'btn1:u']);
  });

  test('two-finger tap inside the window is a right click', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerDown(
      2,
      logical: const Offset(112, 100),
      normalized: const Offset(0.56, 0.5),
      at: const Duration(milliseconds: 10),
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 80));
    h.controller.pointerUp(2, at: const Duration(milliseconds: 90));
    expect(h.bus.ops, ['abs', 'btn3:d', 'btn3:u']);
  });

  test('two-finger pan scrolls with inverted deltas after engagement', () {
    final h = _Harness();
    h.controller.pointerDown(1, logical: const Offset(0, 0), normalized: const Offset(0, 0), at: Duration.zero);
    h.controller.pointerDown(2, logical: const Offset(60, 0), normalized: const Offset(0.1, 0), at: const Duration(milliseconds: 10));
    // Gentle parallel drift: engagement itself never emits, so there is no
    // wheel noise on the crossing, and a scroll must never be mistaken for
    // a pinch.
    h.controller.pointerMove(1, logical: const Offset(0, 30));
    h.controller.pointerMove(2, logical: const Offset(60, 30));
    expect(h.bus.wheels, isEmpty);
    expect(h.bus.zooms, isEmpty);
    expect(h.bus.zoomAnchors, isEmpty);
    // Post-engagement every finger move emits one incremental wheel step,
    // the inverted centroid move since the last anchor, so a move-pair
    // yields two half-steps that sum to the pair's full drift.
    h.controller.pointerMove(1, logical: const Offset(0, 60));
    h.controller.pointerMove(2, logical: const Offset(60, 60));
    expect(h.bus.wheels, [const Offset(0, -15), const Offset(0, -15)]);
    h.controller.pointerMove(1, logical: const Offset(0, 70));
    h.controller.pointerMove(2, logical: const Offset(60, 70));
    expect(h.bus.wheels, [const Offset(0, -15), const Offset(0, -15), const Offset(0, -5), const Offset(0, -5)]);
    expect(h.bus.zooms, isEmpty);
    expect(h.bus.zoomAnchors, isEmpty);
    h.controller.pointerUp(1, at: const Duration(milliseconds: 600));
    h.controller.pointerUp(2, at: const Duration(milliseconds: 610));
    expect(h.bus.ops, ['abs']);
  });

  test('two-finger spread emits stepwise pinch zoom', () {
    final h = _Harness();
    h.controller.pointerDown(1, logical: const Offset(0, 0), normalized: const Offset(0, 0), at: Duration.zero);
    h.controller.pointerDown(2, logical: const Offset(100, 0), normalized: const Offset(0.2, 0), at: const Duration(milliseconds: 10));
    h.controller.pointerMove(1, logical: const Offset(-5, 0));
    h.controller.pointerMove(2, logical: const Offset(105, 0));
    expect(h.bus.zooms.single, closeTo(1.1, 1e-9));
    // The spread midpoint holds at (50, 0) across the step, and the zoom
    // intent must carry it so the viewer can anchor the step at the fingers.
    expect(h.bus.zoomAnchors.single, const Offset(50, 0));
    h.controller.pointerMove(1, logical: const Offset(-10, 0));
    h.controller.pointerMove(2, logical: const Offset(110, 0));
    expect(h.bus.zooms, hasLength(2));
    expect(h.bus.zooms.last, closeTo(120 / 110, 1e-9));
    expect(h.bus.zoomAnchors, hasLength(2));
    expect(h.bus.zoomAnchors.last, const Offset(50, 0));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 500));
    h.controller.pointerUp(2, at: const Duration(milliseconds: 510));
    expect(h.bus.ops, ['abs']);
  });

  test('pointer cancel releases a held right button', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.clock.fire();
    h.controller.pointerCancel(1);
    expect(h.bus.ops, ['abs', 'btn3:d', 'btn3:u']);
  });

  test('touchpad glide sends relative deltas and a tap still clicks', () {
    final h = _Harness();
    h.controller.mode = TouchMode.touchpad;
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    expect(h.bus.ops, isEmpty);
    h.controller.pointerMove(1, logical: const Offset(110, 100));
    expect(h.bus.rels.single, const Offset(10, 0));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 120));
    expect(h.bus.ops, ['btn1:d', 'btn1:u']);
  });

  test('touchpad double-tap-hold drags relatively', () {
    final h = _Harness();
    h.controller.mode = TouchMode.touchpad;
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 120));
    h.controller.pointerDown(
      1,
      logical: const Offset(112, 106),
      normalized: const Offset(0.55, 0.53),
      at: const Duration(milliseconds: 260),
    );
    h.controller.pointerMove(1, logical: const Offset(127, 112));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 700));
    expect(h.bus.ops, ['btn1:d', 'btn1:u', 'btn1:d', 'btn1:u']);
    expect(h.bus.rels, [const Offset(15, 6)]);
  });

  test('a mode switch mid-gesture releases the held button', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerUp(1, at: const Duration(milliseconds: 120));
    h.controller.pointerDown(
      1,
      logical: const Offset(110, 104),
      normalized: const Offset(0.54, 0.52),
      at: const Duration(milliseconds: 260),
    );
    expect(h.bus.ops.last, 'btn1:d');
    h.controller.mode = TouchMode.touchpad;
    expect(h.bus.ops.last, 'btn1:u');
  });

  test('a joining second finger disarms the pending long-press', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.controller.pointerDown(
      2,
      logical: const Offset(140, 130),
      normalized: const Offset(0.6, 0.55),
      at: const Duration(milliseconds: 10),
    );
    expect(h.clock.armed, isFalse);
    h.clock.fire();
    expect(h.bus.ops, ['abs']);
    h.controller.pointerUp(1, at: const Duration(milliseconds: 60));
    h.controller.pointerUp(2, at: const Duration(milliseconds: 70));
    expect(h.bus.ops.last, 'btn3:u');
  });

  test('held right button follows movement as a right drag', () {
    final h = _Harness();
    h.controller.pointerDown(
      1,
      logical: const Offset(100, 100),
      normalized: const Offset(0.5, 0.5),
      at: Duration.zero,
    );
    h.clock.fire();
    h.controller.pointerMove(1, logical: const Offset(120, 100), normalized: const Offset(0.9, 0.5));
    expect(h.bus.ops, ['abs', 'btn3:d']);
    expect(h.bus.rels.single, const Offset(20, 0));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 400));
    expect(h.bus.ops.last, 'btn3:u');
  });

  test('a third finger is ignored while two are tracked', () {
    final h = _Harness();
    h.controller.pointerDown(1, logical: const Offset(0, 0), normalized: const Offset(0, 0), at: Duration.zero);
    h.controller.pointerDown(2, logical: const Offset(70, 0), normalized: const Offset(0.12, 0), at: const Duration(milliseconds: 10));
    h.controller.pointerDown(3, logical: const Offset(120, 120), normalized: const Offset(0.3, 0.3), at: const Duration(milliseconds: 20));
    h.controller.pointerUp(3, at: const Duration(milliseconds: 30));
    h.controller.pointerUp(1, at: const Duration(milliseconds: 80));
    h.controller.pointerUp(2, at: const Duration(milliseconds: 90));
    expect(h.bus.ops, ['abs', 'btn3:d', 'btn3:u']);
  });
}
