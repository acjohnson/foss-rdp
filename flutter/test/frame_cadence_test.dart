import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/frame_cadence.dart';

void main() {
  test('high-refresh intervals have no 60 Hz floor', () {
    expect(framePollInterval(60).inMicroseconds, 16667);
    expect(framePollInterval(90).inMicroseconds, 11112);
    expect(framePollInterval(120).inMicroseconds, 8334);
    expect(framePollInterval(144).inMicroseconds, 6945);
    expect(framePollInterval(240).inMicroseconds, 4167);
  });
  test('invalid and excessive peer targets are bounded', () {
    expect(framePollInterval(0), const Duration(seconds: 1));
    expect(framePollInterval(-100), const Duration(seconds: 1));
    expect(framePollInterval(10000), framePollInterval(240));
  });
  test('integer rounding never requests a faster cadence than advertised', () {
    for (var fps = 1; fps <= 240; fps++) {
      final micros = framePollInterval(fps).inMicroseconds;
      expect(micros * fps, greaterThanOrEqualTo(1000000));
      expect(micros * fps, lessThan(1000000 + fps));
    }
  });
}
