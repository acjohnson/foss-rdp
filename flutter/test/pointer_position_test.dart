import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/pointer_position.dart';

void main() {
  Offset? map(Offset point, Size box, Size image, {bool drag = false}) =>
      normalizedImagePosition(
        localPosition: point,
        boxSize: box,
        imageSize: image,
        clampOutside: drag,
      );

  test('wide image: subtract vertical letterbox before normalizing', () {
    const box = Size(1000, 1000), image = Size(1920, 1080);
    expect(map(const Offset(0, 218.75), box, image), Offset.zero);
    expect(map(const Offset(1000, 781.25), box, image), const Offset(1, 1));
    expect(map(const Offset(250, 359.375), box, image), const Offset(.25, .25));
    expect(map(const Offset(500, 100), box, image), isNull);
    expect(map(const Offset(500, 900), box, image), isNull);
  });

  test(
    'portrait image: subtract horizontal letterbox and clamp only drags',
    () {
      const box = Size(1000, 500), image = Size(500, 1000);
      expect(map(const Offset(375, 0), box, image), Offset.zero);
      expect(map(const Offset(625, 500), box, image), const Offset(1, 1));
      expect(map(const Offset(0, 250), box, image), isNull);
      expect(
        map(const Offset(0, 250), box, image, drag: true),
        const Offset(0, .5),
      );
      expect(
        map(const Offset(1000, 700), box, image, drag: true),
        const Offset(1, 1),
      );
    },
  );

  test('reject missing image geometry and non-finite coordinates', () {
    expect(map(Offset.zero, Size.zero, const Size(10, 10)), isNull);
    expect(map(Offset.zero, const Size(10, 10), Size.zero), isNull);
    expect(
      map(const Offset(double.nan, 1), const Size(10, 10), const Size(10, 10)),
      isNull,
    );
  });

  for (final dpr in [1.0, 2.0]) {
    testWidgets('actual Center/RawImage geometry, toolbar, resize, DPR $dpr', (
      tester,
    ) async {
      tester.view.devicePixelRatio = dpr;
      tester.view.physicalSize = Size(1000 * dpr, 800 * dpr);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPhysicalSize);
      final recorder = ui.PictureRecorder();
      ui.Canvas(recorder).drawColor(Colors.blue, ui.BlendMode.src);
      final picture = recorder.endRecording();
      final image = picture.toImageSync(400, 200);
      addTearDown(image.dispose);
      addTearDown(picture.dispose);
      final key = GlobalKey();
      Widget viewer() => MaterialApp(
        home: Scaffold(
          appBar: AppBar(title: const Text('Toolbar offsets image origin')),
          body: Center(
            child: RawImage(key: key, image: image, fit: BoxFit.contain),
          ),
        ),
      );
      await tester.pumpWidget(viewer());
      void checkGeometry() {
        final box = key.currentContext!.findRenderObject()! as RenderBox;
        // Use actual image layout, including any intrinsic-size centering.
        final globalQuarter = box.localToGlobal(
          Offset(box.size.width / 4, box.size.height / 4),
        );
        final local = box.globalToLocal(globalQuarter);
        expect(
          map(local, box.size, const Size(400, 200)),
          const Offset(.25, .25),
        );
        expect(
          map(box.globalToLocal(Offset.zero), box.size, const Size(400, 200)),
          isNull,
        );
      }

      checkGeometry();
      tester.view.physicalSize = Size(300 * dpr, 600 * dpr);
      await tester.pump();
      checkGeometry();
      await tester.pumpWidget(const SizedBox.shrink());
    });
  }
}
