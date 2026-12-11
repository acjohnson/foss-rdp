import 'dart:ui' as ui;

/// Fixed-space client-local observations, not cross-host or photon latency.
class TimingDistribution {
  static const _bounds = <int>[
    100,
    250,
    500,
    1000,
    2000,
    5000,
    10000,
    20000,
    50000,
    100000,
    250000,
    500000,
    1000000,
    5000000,
  ];
  final _buckets = List<int>.filled(_bounds.length + 1, 0);
  int _samples = 0;
  int _total = 0;
  int _max = 0;

  void observeMicroseconds(int value) {
    if (value < 0) {
      throw ArgumentError.value(value, 'value', 'must be nonnegative');
    }
    _samples++;
    _total += value;
    if (value > _max) _max = value;
    final bucket = _bounds.indexWhere((bound) => value <= bound);
    _buckets[bucket < 0 ? _bounds.length : bucket]++;
  }

  int? _percentile(int percent) {
    if (_samples == 0) return null;
    final rank = (_samples * percent + 99) ~/ 100;
    var seen = 0;
    for (var i = 0; i < _buckets.length; i++) {
      seen += _buckets[i];
      if (seen >= rank) {
        final bound = i == _bounds.length ? _max : _bounds[i];
        return bound < _max ? bound : _max;
      }
    }
    return null;
  }

  Map<String, Object?> snapshot() => {
    'samples': _samples,
    'mean_us': _samples == 0 ? null : _total / _samples,
    'max_us': _samples == 0 ? null : _max,
    'p50_upper_us': _percentile(50),
    'p95_upper_us': _percentile(95),
  };
}

class ClientTimings {
  final pollAndCopy = TimingDistribution();
  final rgbaCopy = TimingDistribution();
  final rgbaToImageCallback = TimingDistribution();
  final flutterBuild = TimingDistribution();
  final flutterRaster = TimingDistribution();
  final flutterTotalSpan = TimingDistribution();
  int imageCallbacks = 0;
  int pollTicksWhileImagePending = 0;

  void recordFlutterFrames(List<ui.FrameTiming> frames) {
    for (final frame in frames) {
      flutterBuild.observeMicroseconds(frame.buildDuration.inMicroseconds);
      flutterRaster.observeMicroseconds(frame.rasterDuration.inMicroseconds);
      flutterTotalSpan.observeMicroseconds(frame.totalSpan.inMicroseconds);
    }
  }

  Map<String, Object?> snapshot() => {
    'schema_version': 1,
    'image_callbacks': imageCallbacks,
    'poll_ticks_while_image_pending': pollTicksWhileImagePending,
    'poll_and_copy': pollAndCopy.snapshot(),
    'rgba_copy': rgbaCopy.snapshot(),
    'rgba_to_ui_image_callback': rgbaToImageCallback.snapshot(),
    'viewer_active_flutter_build': flutterBuild.snapshot(),
    'viewer_active_flutter_raster': flutterRaster.snapshot(),
    'viewer_active_flutter_total_span': flutterTotalSpan.snapshot(),
  };
}

typedef FrameReportCallback = void Function(List<ui.FrameTiming>);

/// One viewer subscription. Late batched reports after disposal are ignored.
class FrameTimingsSubscription {
  FrameTimingsSubscription(
    ClientTimings metrics, {
    required void Function(FrameReportCallback) add,
    required void Function(FrameReportCallback) remove,
  }) : _remove = remove {
    _callback = (frames) {
      if (!_closed) metrics.recordFlutterFrames(frames);
    };
    add(_callback);
  }
  final void Function(FrameReportCallback) _remove;
  late final FrameReportCallback _callback;
  bool _closed = false;

  void dispose() {
    if (_closed) return;
    _closed = true;
    _remove(_callback);
  }
}
