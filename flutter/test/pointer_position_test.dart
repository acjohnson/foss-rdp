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
  Offset? panBounds(Offset delta, double zoom, Size box, Size image) =>
      clampedZoomPan(pan: delta, zoom: zoom, boxSize: box, imageSize: image);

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

  Offset forward(Offset fraction, Size box, Size image) =>
      logicalPositionFromNormalized(
        normalized: fraction,
        boxSize: box,
        imageSize: image,
      );

  test('forward map places fractions inside the contain rect', () {
    const box = Size(1000, 1000), image = Size(1920, 1080);
    // Inverse of the wide-image expectations above: the contain rect is
    // 1000x562.5, centered with a 218.75 top letterbox.
    expect(forward(Offset.zero, box, image), const Offset(0, 218.75));
    expect(
      forward(const Offset(1, 1), box, image),
      const Offset(1000, 781.25),
    );
    expect(
      forward(const Offset(.25, .25), box, image),
      const Offset(250, 359.375),
    );
    const portraitBox = Size(1000, 500), portraitImage = Size(500, 1000);
    expect(
      forward(Offset.zero, portraitBox, portraitImage),
      const Offset(375, 0),
    );
    expect(
      forward(const Offset(1, 1), portraitBox, portraitImage),
      const Offset(625, 500),
    );
  });

  test('forward map and map round-trip across letterbox orientations', () {
    // Binary-exact fractions only, so equality survives float round-trips.
    const box = Size(1000, 1000), image = Size(1920, 1080);
    const portraitBox = Size(500, 1000), landscapeImage = Size(1600, 900);
    for (final fraction in [
      Offset.zero,
      const Offset(.25, .25),
      const Offset(.5, .5),
      const Offset(1, 1),
    ]) {
      final local = forward(fraction, box, image);
      expect(map(local, box, image), fraction);
      final portraitLocal = forward(fraction, portraitBox, landscapeImage);
      expect(map(portraitLocal, portraitBox, landscapeImage), fraction);
    }
  });

  test('reject missing image geometry and non-finite coordinates', () {
    expect(map(Offset.zero, Size.zero, const Size(10, 10)), isNull);
    expect(map(Offset.zero, const Size(10, 10), Size.zero), isNull);
    expect(
      map(const Offset(double.nan, 1), const Size(10, 10), const Size(10, 10)),
      isNull,
    );
  });

  test('zoomed pan bounds open exactly where zoom uncovers the viewer', () {
    const box = Size(1000, 1000), image = Size(1600, 900);
    // The contain rect is 1000x562.5: width fills at 1.0, height is
    // letterboxed until zoom passes 1000 / 562.5.
    expect(panBounds(Offset.zero, 1.0, box, image), Offset.zero);
    expect(panBounds(const Offset(10, 10), 1.0, box, image), Offset.zero);
    expect(
      panBounds(const Offset(10000, 100), 2.0, box, image),
      const Offset(500, 62.5),
    );
    expect(
      panBounds(const Offset(-10000, -100), 2.0, box, image),
      const Offset(-500, -62.5),
    );
    expect(
      panBounds(const Offset(2000, 1000), 4.0, box, image),
      const Offset(1500, 625),
    );
  });

  test('zoomed pan bounds keep the bar axis closed while letterboxed', () {
    const box = Size(500, 1000), image = Size(400, 200);
    // The contain rect is 500x250: width fills, height opens at zoom 4.
    expect(
      panBounds(const Offset(1000, 50), 2.0, box, image),
      const Offset(250, 0),
    );
    expect(
      panBounds(const Offset(1000, 50), 3.75, box, image),
      const Offset(687.5, 0),
    );
    expect(
      panBounds(const Offset(1000, 50), 5.0, box, image),
      const Offset(1000, 50),
    );
  });

  test('zoomed pan clamping rejects degenerate geometry', () {
    expect(
      panBounds(Offset.zero, 2.0, Size.zero, const Size(10, 10)),
      isNull,
    );
    expect(
      panBounds(Offset.zero, 2.0, const Size(10, 10), Size.zero),
      isNull,
    );
    expect(
      panBounds(Offset.zero, 0.0, const Size(10, 10), const Size(10, 10)),
      isNull,
    );
    expect(
      panBounds(
        const Offset(double.nan, 0),
        2.0,
        const Size(10, 10),
        const Size(10, 10),
      ),
      isNull,
    );
  });

  Offset? cursorDelta(
    Offset finger,
    double zoom, {
    double sensitivity = 1.0,
  }) => normalizedCursorDelta(
    fingerDelta: finger,
    zoom: zoom,
    boxSize: const Size(1000, 1000),
    imageSize: const Size(1600, 900),
    sensitivity: sensitivity,
  );

  test('one screen pixel maps to the zoomed paint rect exactly once', () {
    // Contain rect is 1000x562.5 at zoom 1: a full-width drag crosses the
    // whole image and half of it lands at the center.
    expect(cursorDelta(const Offset(1000, 0), 1.0), const Offset(1, 0));
    expect(cursorDelta(const Offset(500, 0), 1.0), const Offset(.5, 0));
    expect(cursorDelta(const Offset(0, 281.25), 1.0), const Offset(0, .5));
    // At 4x the same finger travel covers a quarter of the image, i.e. the
    // zoom divides on top of the contain fit. A second division would cut
    // this to 0.031 - the double-zoom bug.
    expect(cursorDelta(const Offset(500, 0), 4.0), const Offset(.125, 0));
    expect(cursorDelta(const Offset(0, 281.25), 2.0), const Offset(0, .25));
  });

  test('touchpad sensitivity amplifies the screen-space rate', () {
    expect(
      cursorDelta(const Offset(100, 0), 2.0, sensitivity: 2.0),
      const Offset(.1, 0),
    );
  });

  test('cursor delta rejects degenerate geometry', () {
    expect(cursorDelta(const Offset(double.nan, 0), 1.0), isNull);
    expect(cursorDelta(const Offset(10, 0), double.infinity), isNull);
    expect(cursorDelta(const Offset(10, 0), 0.0), isNull);
    expect(
      normalizedCursorDelta(
        fingerDelta: const Offset(10, 0),
        zoom: 1,
        boxSize: Size.zero,
        imageSize: const Size(10, 10),
      ),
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
