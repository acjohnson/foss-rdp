import 'dart:async';
import 'dart:ui';

/// Touch input mode for remote control from a phone or tablet.
///
/// Direct mode mirrors AnyDesk's Direct Mouse: one finger is the cursor where
/// it touches. Touchpad mode mirrors AnyDesk's Touchpad Mode: one finger
/// glides the cursor relatively from wherever it was. Two-finger behavior
/// (wheel scroll, pinch zoom, two-finger tap right click) is identical in
/// both modes.
enum TouchMode { direct, touchpad }

/// Wire-facing callbacks a [TouchGestureController] can request.
class TouchInputCallbacks {
  const TouchInputCallbacks({
    required this.onButton,
    this.onMoveAbsolute,
    this.onMoveRelative,
    this.onWheel,
    this.onZoom,
  });

  /// Mouse buttons in the wire convention: 1 left, 2 middle, 3 right.
  final void Function(int button, bool pressed) onButton;

  /// Direct mode: the remote cursor is placed at this normalized point.
  final void Function(Offset normalized)? onMoveAbsolute;

  /// Touchpad mode: raw finger movement in logical pixels; the owner applies
  /// its sensitivity factor and the current cursor position.
  final void Function(Offset fingerDelta)? onMoveRelative;

  /// Wheel deltas in logical pixels, same sign convention as the desktop
  /// trackpad path: incremental content movement, inverted wheel axis.
  final void Function(double dx, double dy)? onWheel;

  /// Pinch zoom intent: the multiplicative span ratio of this pinch step.
  /// [midpoint] is the live two-finger centroid in the viewer-local logical
  /// space the controller receives positions in: the pan and zoom transforms
  /// sit below the listener, so the point is stable as the viewport moves and
  /// the zoom can be anchored at the fingers.
  final void Function(double multiplier, Offset midpoint)? onZoom;
}

/// Scheduling seam: production schedules a real Timer; tests drive the
/// captured action by hand and use the returned hook to disarm it.
typedef TouchScheduler =
    void Function()? Function(void Function() action, Duration delay);

/// State machine for phone/tablet remote-control gestures.
///
/// Pointers arrive as (id, viewer-local logical position, monotonic stamp);
/// direct-mode callbacks also carry the clamped normalized surface point.
/// Nothing here depends on bindings, timers or rendering, so the gesture
/// matrix is unit-testable against a captured scheduler.
class TouchGestureController {
  TouchGestureController({required this.callbacks, TouchScheduler? scheduler})
    : _schedule = scheduler ?? ((action, delay) => Timer(delay, action).cancel);

  static const Duration longPressDelay = Duration(milliseconds: 500);
  static const double touchSlop = 18;
  static const Duration doubleTapWindow = Duration(milliseconds: 300);
  static const double doubleTapSlop = 60;
  static const Duration twoFingerTapWindow = Duration(milliseconds: 400);
  static const double twoFingerTapSlop = 24;
  static const double pinchStepThreshold = 0.04;
  static const double touchpadSensitivity = 2.0;
  static const int leftButton = 1;
  static const int rightButton = 3;

  final TouchInputCallbacks callbacks;
  final TouchScheduler _schedule;

  TouchMode _mode = TouchMode.direct;
  TouchMode get mode => _mode;
  set mode(TouchMode value) {
    if (_mode == value) return;
    _mode = value;
    reset();
  }

  // Single-pointer tracking.
  int? _pointer;
  Offset _logical = Offset.zero;
  bool _moved = false;
  bool _leftHeld = false;
  bool _rightHeld = false;
  void Function()? _cancelLongPress;

  // Completed-tap memory for the double-tap click/drag chain.
  Offset? _lastTap;
  Duration _lastTapEnd = Duration.zero;

  // Two-finger tracking.
  final Map<int, Offset> _two = {};
  final Map<int, Offset> _twoStart = {};
  double _twoSpan0 = 0;
  Offset _twoCentroid0 = Offset.zero;
  Offset? _twoLastCentroid;
  Duration _twoAt = Duration.zero;
  bool _twoMoved = false;

  /// Fingers that moved since the last span anchor. A pinch step is judged
  /// only when both contributed, so a scroll's mid-pair diagonal (one finger
  /// reported before its partner) never masquerades as a pinch step.
  final Set<int> _twoTouched = {};

  void pointerDown(
    int pointer, {
    required Offset logical,
    required Offset normalized,
    required Duration at,
  }) {
    if (_two.length >= 2) return;
    if (_two.isNotEmpty) {
      // One partner of a two-finger gesture already lifted; treat a fresh
      // finger as the replacement partner with re-anchored span.
      if (pointer != _two.keys.single) return;
      _beginTwo(pointer, logical, at);
      return;
    }
    if (_pointer != null) {
      if (pointer == _pointer) return;
      // A second finger joins the first: the pending tap dies and the pair
      // becomes scroll/zoom. Any held button is released for safety.
      _cancelLongPress?.call();
      _cancelLongPress = null;
      _releaseHolds(send: true);
      _two[_pointer!] = _logical;
      _twoStart[_pointer!] = _logical;
      _pointer = null;
      _moved = false;
      _beginTwo(pointer, logical, at);
      return;
    }
    _pointer = pointer;
    _logical = logical;
    _moved = false;
    final chains =
        _lastTap != null &&
        at - _lastTapEnd <= doubleTapWindow &&
        (logical - _lastTap!).distance <= doubleTapSlop;
    _lastTap = null;
    _lastTapEnd = Duration.zero;
    if (chains) {
      // Second tap of a double tap: left goes down now. A quick release is
      // the second click; keeping the finger down and sliding is a drag.
      _leftHeld = true;
      callbacks.onButton(leftButton, true);
      return;
    }
    if (_mode == TouchMode.direct) {
      callbacks.onMoveAbsolute?.call(normalized);
      final tracked = pointer;
      _cancelLongPress = _schedule(() {
        _cancelLongPress = null;
        if (_pointer == tracked && !_moved && !_leftHeld && !_rightHeld) {
          _rightHeld = true;
          callbacks.onButton(rightButton, true);
        }
      }, longPressDelay);
    }
  }

  void pointerMove(int pointer, {required Offset logical, Offset? normalized}) {
    if (pointer == _pointer) {
      final delta = logical - _logical;
      if (!_moved && delta.distance > touchSlop) {
        _moved = true;
        _cancelLongPress?.call();
        _cancelLongPress = null;
      }
      if (_mode == TouchMode.touchpad) {
        callbacks.onMoveRelative?.call(delta);
      } else if (_moved) {
        // Direct drags stream their finger deltas; the viewer jumps the
        // cursor once on the press and then maps the deltas itself, so a
        // zoomed drag can carry the cursor past the visible viewport and
        // the zoomed viewport follows with a minimal pan. A per-move
        // absolute jump would fight that follow-pan mapping.
        callbacks.onMoveRelative?.call(delta);
      }
      _logical = logical;
      return;
    }
    if (!_two.containsKey(pointer)) return;
    _two[pointer] = logical;
    if (_two.length != 2) {
      // The partner finger already lifted; the gesture can no longer be a
      // two-finger tap, so any further drift is ignored.
      _twoMoved = true;
      return;
    }
    _twoTouched.add(pointer);
    final bothMoved = _twoTouched.length == 2;
    if (bothMoved) _twoTouched.clear();
    final positions = _two.values.toList(growable: false);
    final a = positions[0];
    final b = positions[1];
    final centroid = Offset((a.dx + b.dx) / 2, (a.dy + b.dy) / 2);
    final span = (a - b).distance;
    final spanRatio = _twoSpan0 > 0 ? span / _twoSpan0 : 1.0;
    if (bothMoved && (spanRatio - 1).abs() > pinchStepThreshold) {
      _twoMoved = true;
      callbacks.onZoom?.call(spanRatio, centroid);
      _twoSpan0 = span;
    }
    if (_twoLastCentroid != null) {
      // Scrolling is engaged: emit each incremental wheel step, inverted
      // like the desktop trackpad path so content follows the fingers.
      final pan = centroid - _twoLastCentroid!;
      if (pan.distance >= 1) {
        callbacks.onWheel?.call(-pan.dx, -pan.dy);
        _twoLastCentroid = centroid;
      }
    } else if ((centroid - _twoCentroid0).distance > twoFingerTapSlop) {
      // Engagement point: the drift so far is deliberately not emitted so a
      // genuine tap never produces wheel noise.
      _twoLastCentroid = centroid;
      _twoMoved = true;
    }
    if (!_twoMoved) {
      for (final key in _two.keys) {
        if ((_two[key]! - _twoStart[key]!).distance > twoFingerTapSlop) {
          _twoMoved = true;
          break;
        }
      }
    }
  }

  void pointerUp(int pointer, {required Duration at}) {
    if (pointer == _pointer) {
      _finishSingle(at);
      return;
    }
    if (!_two.containsKey(pointer)) return;
    _two.remove(pointer);
    if (_two.isNotEmpty) return;
    if (!_twoMoved && at - _twoAt <= twoFingerTapWindow) {
      callbacks.onButton(rightButton, true);
      callbacks.onButton(rightButton, false);
    }
    _lastTap = null;
    _lastTapEnd = Duration.zero;
    _two.clear();
    _twoStart.clear();
    _twoLastCentroid = null;
    _twoTouched.clear();
  }

  void pointerCancel(int pointer) {
    if (pointer == _pointer) {
      _cancelLongPress?.call();
      _cancelLongPress = null;
      _pointer = null;
      _moved = false;
      _releaseHolds(send: true);
      _lastTap = null;
      _lastTapEnd = Duration.zero;
      return;
    }
    if (_two.remove(pointer) == null) return;
    _twoStart.remove(pointer);
    if (_two.isEmpty) {
      _twoTouched.clear();
      _twoLastCentroid = null;
      _lastTap = null;
      _lastTapEnd = Duration.zero;
    } else {
      // The canceled partner means the survivor can never complete a tap.
      _twoMoved = true;
    }
  }

  /// Release everything in flight; used on mode switches and reconnects.
  void reset() {
    _cancelLongPress?.call();
    _cancelLongPress = null;
    _pointer = null;
    _moved = false;
    _releaseHolds(send: true);
    _two.clear();
    _twoStart.clear();
    _twoLastCentroid = null;
    _twoTouched.clear();
    _lastTap = null;
    _lastTapEnd = Duration.zero;
  }

  void dispose() => reset();

  void _finishSingle(Duration at) {
    _cancelLongPress?.call();
    _cancelLongPress = null;
    _pointer = null;
    if (_leftHeld) {
      _leftHeld = false;
      callbacks.onButton(leftButton, false);
      _lastTap = null;
      _lastTapEnd = Duration.zero;
      return;
    }
    if (_rightHeld) {
      _rightHeld = false;
      callbacks.onButton(rightButton, false);
      _lastTap = null;
      _lastTapEnd = Duration.zero;
      return;
    }
    if (!_moved) {
      callbacks.onButton(leftButton, true);
      callbacks.onButton(leftButton, false);
      _lastTap = _logical;
      _lastTapEnd = at;
      return;
    }
    // A moved finger was cursor-following or a drag: not a tap candidate.
    _lastTap = null;
    _lastTapEnd = Duration.zero;
  }

  void _beginTwo(int pointer, Offset logical, Duration at) {
    _two[pointer] = logical;
    _twoStart[pointer] = logical;
    if (_two.length != 2) return;
    _twoTouched.clear();
    final positions = _two.values.toList(growable: false);
    _twoSpan0 = (positions[0] - positions[1]).distance;
    _twoCentroid0 = Offset(
      (positions[0].dx + positions[1].dx) / 2,
      (positions[0].dy + positions[1].dy) / 2,
    );
    _twoAt = at;
    _twoMoved = false;
    _twoLastCentroid = null;
  }

  void _releaseHolds({required bool send}) {
    if (_leftHeld) {
      _leftHeld = false;
      if (send) callbacks.onButton(leftButton, false);
    }
    if (_rightHeld) {
      _rightHeld = false;
      if (send) callbacks.onButton(rightButton, false);
    }
  }
}
