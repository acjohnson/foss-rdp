import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_texture/foss_rdp_texture.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test('texture channel transfers only addresses and reports lifecycle', () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(NativeTexture.channel, (call) async {
          calls.add(call);
          if (call.method == 'create') return 7;
          if (call.method == 'active') return 0;
          if (call.method == 'resources') return {'live_gl_names': 0};
          if (call.method == 'stats') return {'submitted': 1};
          return null;
        });
    final texture = await NativeTexture.create(reuseStorage: true);
    expect(calls.last.arguments, {'reuse_storage': true});
    await texture.present(1234);
    expect(calls.last.arguments, {'id': 7, 'frame': 1234});
    expect(await texture.stats(), {'submitted': 1});
    await texture.dispose();
    expect(await NativeTexture.activeCount(), 0);
    expect(await NativeTexture.resources(), {'live_gl_names': 0});
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(NativeTexture.channel, null);
  });
  test('missing platform implementation fails for caller fallback', () async {
    await expectLater(NativeTexture.create(), throwsA(isA<MissingPluginException>()));
  });
}
