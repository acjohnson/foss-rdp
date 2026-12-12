import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

/// Flutter Linux emits mouse wheels as signals but touchpad/smooth scrolling
/// as pan/zoom gestures. Both paths must reach the same native wheel API.
class RemoteScrollRegion extends StatefulWidget {
  const RemoteScrollRegion({
    super.key,
    required this.acceptPosition,
    required this.sendWheel,
    required this.child,
    this.generation,
  });

  final bool Function(PointerEvent) acceptPosition;
  final void Function(Offset) sendWheel;
  final Widget child;
  final Object? generation;

  @override
  State<RemoteScrollRegion> createState() => _RemoteScrollRegionState();
}

class _RemoteScrollRegionState extends State<RemoteScrollRegion> {
  final Set<int> _active = {};

  @override
  void didUpdateWidget(RemoteScrollRegion oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The first diagnostics snapshot discovers the already-active generation;
    // it is not a reconnect and must not cut off an in-progress first gesture.
    if (oldWidget.generation != null &&
        widget.generation != oldWidget.generation) {
      _active.clear();
    }
  }

  void _send(PointerEvent event, Offset delta) {
    if (!delta.dx.isFinite || !delta.dy.isFinite || delta == Offset.zero) return;
    if (widget.acceptPosition(event)) widget.sendWheel(delta);
  }

  @override
  Widget build(BuildContext context) => Listener(
    behavior: HitTestBehavior.opaque,
    onPointerSignal: (event) {
      if (event is PointerScrollEvent) _send(event, event.scrollDelta);
    },
    onPointerPanZoomStart: (event) {
      if (widget.acceptPosition(event)) _active.add(event.pointer);
    },
    onPointerPanZoomUpdate: (event) {
      if (_active.contains(event.pointer)) {
        // panDelta is incremental CONTENT movement, opposite the wheel axis.
        // Never send cumulative pan, pinch scale, or rotation as scrolling.
        _send(event, -event.panDelta);
      }
    },
    onPointerCancel: (event) => _active.remove(event.pointer),
    onPointerPanZoomEnd: (event) => _active.remove(event.pointer),
    child: widget.child,
  );
}
