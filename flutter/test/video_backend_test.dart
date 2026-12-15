import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/video_backend.dart';

void main() {
  test('Linux release defaults to RGBA and can opt in at runtime', () {
    bool select(String? environment, {bool buildDefault = false}) =>
        useLinuxNativeTexture(
          isLinux: true,
          override: null,
          environment: environment,
          buildDefault: buildDefault,
        );
    expect(select(null), isFalse);
    expect(select('texture'), isTrue);
    expect(select('rgba', buildDefault: true), isFalse);
    expect(select('unknown', buildDefault: true), isTrue);
  });

  test('explicit probe choices win and non-Linux stays on RGBA', () {
    expect(
      useLinuxNativeTexture(
        isLinux: true,
        override: false,
        environment: 'texture',
        buildDefault: true,
      ),
      isFalse,
    );
    expect(
      useLinuxNativeTexture(
        isLinux: false,
        override: true,
        environment: 'texture',
        buildDefault: true,
      ),
      isFalse,
    );
  });
}
