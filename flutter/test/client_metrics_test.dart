import 'dart:ui' as ui;
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/client_metrics.dart';

void main() {
  test('empty timing is unknown, not zero', () {
    final metric = TimingDistribution().snapshot();
    expect(metric['samples'], 0);
    expect(metric['mean_us'], isNull);
    expect(metric['p95_upper_us'], isNull);
  });
  test('bounded bucket quantiles and mean preserve units', () {
    final metric = TimingDistribution();
    metric.observeMicroseconds(123);
    metric.observeMicroseconds(300);
    expect(metric.snapshot()['mean_us'], 211.5);
    expect(metric.snapshot()['p95_upper_us'], 300);
    expect(() => metric.observeMicroseconds(-1), throwsArgumentError);
  });
  test('large observations are retained without keeping a sample list', () {
    final metric = TimingDistribution();
    for (var i = 0; i < 10000; i++) {
      metric.observeMicroseconds(9000000);
    }
    expect(metric.snapshot()['samples'], 10000);
    expect(metric.snapshot()['p95_upper_us'], 9000000);
  });
  test('viewer sessions own separate timing distributions', () {
    final first = ClientTimings();
    first.rgbaCopy.observeMicroseconds(1);
    expect(
      ClientTimings().snapshot()['rgba_copy'],
      TimingDistribution().snapshot(),
    );
    expect((first.snapshot()['rgba_copy'] as Map)['samples'], 1);
  });
  test(
    'viewer timing subscription records engine durations and detaches once',
    () {
      final metrics = ClientTimings();
      late FrameReportCallback callback;
      var removed = 0;
      final subscription = FrameTimingsSubscription(
        metrics,
        add: (value) => callback = value,
        remove: (value) {
          expect(value, callback);
          removed++;
        },
      );
      final frame = ui.FrameTiming(
        vsyncStart: 0,
        buildStart: 10,
        buildFinish: 35,
        rasterStart: 100,
        rasterFinish: 200,
        rasterFinishWallTime: 200,
      );
      callback([frame]);
      expect(metrics.flutterBuild.snapshot()['max_us'], 25);
      expect(metrics.flutterRaster.snapshot()['max_us'], 100);
      expect(metrics.flutterTotalSpan.snapshot()['max_us'], 200);
      subscription.dispose();
      subscription.dispose();
      callback([frame]);
      expect(removed, 1);
      expect(metrics.flutterBuild.snapshot()['samples'], 1);
    },
  );
  test('image submission is latest-wins with one bounded callback', () {
    final metrics = ClientTimings();
    var now = 100;
    final callbacks = <void Function()>[];
    final tracker = ImageFrameSubmission(metrics,
      nowMicroseconds: () => now, schedule: callbacks.add);
    tracker.imageReady();
    now = 150;
    tracker.imageReady();
    expect(callbacks.length, 1);
    now = 200;
    callbacks.removeAt(0)();
    expect(metrics.imagesSupersededBeforeFrameEnd, 1);
    expect(metrics.imagesSubmittedToFramework, 1);
    expect(metrics.imageReadyToFrameEnd.snapshot()['max_us'], 50);
    tracker.imageReady();
    expect(callbacks.length, 1);
    now = 300;
    callbacks.removeAt(0)();
    expect(metrics.imagesSubmittedToFramework, 2);
  });

  test('late image submission callback after disposal is ignored', () {
    final metrics = ClientTimings();
    final callbacks = <void Function()>[];
    final tracker = ImageFrameSubmission(metrics,
      nowMicroseconds: () => 10, schedule: callbacks.add);
    tracker.imageReady();
    tracker.dispose();
    tracker.dispose();
    callbacks.single();
    tracker.imageReady();
    expect(callbacks.length, 1);
    expect(metrics.imagesSubmittedToFramework, 0);
    expect(metrics.imageReadyToFrameEnd.snapshot()['samples'], 0);
  });

  test('submission rejects backward test clock and permits zero duration', () {
    final metrics = ClientTimings();
    var now = 10;
    late void Function() callback;
    final tracker = ImageFrameSubmission(metrics,
      nowMicroseconds: () => now, schedule: (value) => callback = value);
    tracker.imageReady();
    now = 0;
    callback();
    expect(metrics.imagesSubmittedToFramework, 0);
    tracker.imageReady();
    callback();
    expect(metrics.imagesSubmittedToFramework, 1);
    expect(metrics.imageReadyToFrameEnd.snapshot()['max_us'], 0);
  });

}
