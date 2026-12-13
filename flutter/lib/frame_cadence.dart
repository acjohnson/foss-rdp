/// Polling target, not a promise of engine/display refresh. Microsecond periods
/// avoid rounding 90/120 Hz down to an accidental 60 Hz millisecond floor.
Duration framePollInterval(int advertisedFps) {
  final fps = advertisedFps.clamp(1, 240);
  return Duration(microseconds: (1000000 + fps - 1) ~/ fps);
}
