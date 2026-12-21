// Opt-in CI probe: real production ViewerPage, real FFI/codec and synthetic X11.
// ignore_for_file: avoid_print
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';
import 'package:flutter/rendering.dart';
import 'package:foss_rdp_client/main.dart';
import 'package:foss_rdp_client/native_client.dart';
import 'package:foss_rdp_client/video_backend.dart';
import 'package:foss_rdp_texture/foss_rdp_texture.dart';
import 'scroll_probe.dart';

ui.Image? currentImage() {
  ui.Image? result;
  void visit(Element element) {
    final widget = element.widget;
    if (widget is RawImage && widget.image != null) {
      result?.dispose();
      result = widget.image!.clone();
    }
    element.visitChildren(visit);
  }

  WidgetsBinding.instance.rootElement?.visitChildren(visit);
  return result;
}

// Flush each lifecycle boundary so native termination cannot hide the last phase.
Future<void> lifecycle(String phase) async {
  print('FRDP_TEXTURE_LIFECYCLE $phase');
  await stdout.flush();
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final session = await NativeSession.connect(
    host: '127.0.0.1',
    port: int.parse(Platform.environment['FOSS_RDP_PROBE_PORT'] ?? '4892'),
  );
  final textureOverride = switch (Platform.environment['FOSS_RDP_PROBE_TEXTURE']) {
    'default' => null,
    '1' => true,
    _ => false,
  };
  final nativeTexture = useLinuxNativeTexture(
    isLinux: Platform.isLinux,
    override: textureOverride,
    environment: Platform.environment['FOSS_RDP_FLUTTER_VIDEO'],
    buildDefault: nativeTextureBuildDefault,
  );
  if (textureOverride == null && !nativeTexture) {
    throw StateError('Linux default must select the native texture');
  }
  final captureKey = GlobalKey();
  runApp(FossRdpApp(home: ViewerPage(session: session,
    useNativeTexture: textureOverride, captureKey: captureKey)));
  if (Platform.environment['FOSS_RDP_PROBE_SCROLL'] == '1') {
    await runScrollProbe(session);
    return;
  }
  final deadline = Stopwatch()..start();
  final duration = int.parse(
    Platform.environment['FOSS_RDP_PROBE_SECONDS'] ?? '0',
  );
  final reconnect = Platform.environment['FOSS_RDP_PROBE_RECONNECT'] == '1';
  final changing = Platform.environment['FOSS_RDP_PROBE_CHANGING'] == '1';
  var announcedImage = false;
  try {
    while (deadline.elapsed < Duration(seconds: duration + 25)) {
      await Future<void>.delayed(const Duration(milliseconds: 200));
      if (reconnect && !announcedImage && (nativeTexture ? (session.textureDiagnostics['submitted'] as int? ?? 0) > 0 : session.timings.imageCallbacks > 0)) {
        announcedImage = true;
        print('FRDP_PROBE_FIRST_IMAGE');
      }
      final report = session.diagnostics();
      final dart = report['dart_flutter']! as Map<String, Object?>;
      final raster =
          dart['viewer_active_flutter_raster']! as Map<String, Object?>;
      final submitted = nativeTexture ? (session.textureDiagnostics['submitted'] as int? ?? 0) : session.timings.imageCallbacks;
      if (submitted < 3 ||
          (raster['samples']! as int) < 1) {
        continue;
      }
      if (deadline.elapsed.inSeconds < duration) continue;
      if (reconnect) {
        final connection = (report['native'] as Map)['connection'] as Map;
        if ((connection['generation'] as int) < 2 ||
            submitted < 6) {
          continue;
        }
      }
      // Inspect after the pending viewer rebuild, not between setState's old
      // image disposal and RawImage receiving its replacement.
      await WidgetsBinding.instance.endOfFrame;
      final boundary = captureKey.currentContext?.findRenderObject();
      final image = nativeTexture && boundary is RenderRepaintBoundary
          ? await boundary.toImage() : currentImage();
      if (image == null) continue;
      try {
        final pixels = await image.toByteData(
          format: ui.ImageByteFormat.rawRgba,
        );
        if (pixels == null) {
          throw StateError('UI image readback returned no pixels');
        }
        final index =
            ((image.height ~/ 2) * image.width + image.width ~/ 2) * 4;
        final rgb = [
          pixels.getUint8(index),
          pixels.getUint8(index + 1),
          pixels.getUint8(index + 2),
        ];
        final colors = reconnect
            ? [
                [0xaa, 0x44, 0x22],
              ]
            : changing
            ? [
                [0x22, 0x66, 0xaa],
                [0xaa, 0x44, 0x22],
              ]
            : [
                [0x22, 0x66, 0xaa],
              ];
        if (!colors.any(
          (color) => List.generate(
            3,
            (i) => (rgb[i] - color[i]).abs() <= 35,
          ).every((v) => v),
        )) {
          throw StateError('UI image does not match synthetic source: $rgb');
        }
        if (Platform.environment['FOSS_RDP_PROBE_TILED'] == '1') {
          // Inspect an 8x6 grid away from the fixed center marker. Quantize
          // colors to tolerate H264 conversion while rejecting uniform roots.
          final tiles = <int>{};
          for (var y = 0; y < 6; y++) {
            for (var x = 0; x < 8; x++) {
              final px = (image.width * (2 * x + 1)) ~/ 16;
              final py = (image.height * (2 * y + 1)) ~/ 12;
              final offset = (py * image.width + px) * 4;
              tiles.add(
                ((pixels.getUint8(offset) >> 4) << 8) |
                    ((pixels.getUint8(offset + 1) >> 4) << 4) |
                    (pixels.getUint8(offset + 2) >> 4),
              );
            }
          }
          if (tiles.length < 16) {
            throw StateError('tiled source not visible in decoded UI image');
          }
          report['synthetic_ui_image_distinct_tiles'] = tiles.length;
        }
        report['elapsed_ms'] = deadline.elapsedMilliseconds;
        final native = report['native']! as Map<String, dynamic>;
        if (nativeTexture) {
          final texture = session.textureDiagnostics;
          if (texture['backend'] != 'linux_pixel_buffer' ||
              (texture['raster_acquisitions'] as int? ?? 0) < (duration > 0 ? 30 : 3) ||
              session.timings.rgbaCopy.snapshot()['samples'] != 0 ||
              session.timings.imageCallbacks != 0) {
            throw StateError('native texture bypass/progress gate failed: $texture');
          }
        } else {
        if ((native['decode']['samples'] as int) < 3 ||
            (native['decoded_queue_residence']['samples'] as int) < 3 ||
            ((dart['rgba_copy'] as Map)['samples'] as int) < 3 ||
            ((dart['image_ready_to_framework_frame_end'] as Map)['samples'] as int) < 3 ||
            ((dart['rgba_to_ui_image_callback'] as Map)['samples'] as int) <
                3) {
          throw StateError('missing client stage samples');
        }
        }
        report['synthetic_ui_image_rgb'] = rgb;
        print('FRDP_CLIENT_TIMING_JSON ${jsonEncode(report)}');
        if (nativeTexture) await lifecycle('pixels_and_progress_verified');
        if (nativeTexture) await lifecycle('viewer_dispose_begin');
        runApp(const SizedBox.shrink());
        await WidgetsBinding.instance.endOfFrame;
        if (nativeTexture) {
          await lifecycle('viewer_dispose_frame_complete');
          if (await NativeTexture.activeCount() != 0) {
            throw StateError('texture registration leaked after viewer disposal');
          }
          for (var cycle = 0; cycle < 3; cycle++) {
            await lifecycle('extra_create_begin_$cycle');
            final extra = await NativeTexture.create();
            await lifecycle('extra_dispose_begin_$cycle');
            await extra.dispose();
            await lifecycle('extra_dispose_complete_$cycle');
          }
          if (await NativeTexture.activeCount() != 0) {
            throw StateError('texture registration leaked after repeated close');
          }
        }
        if (nativeTexture) await lifecycle('all_cleanup_checks_passed');
        exit(0);
      } finally {
        image.dispose();
      }
    }
    throw StateError(
      'timed out waiting for real decoded images and raster timing',
    );
  } catch (error, stack) {
    print('FRDP_CLIENT_TIMING_FAILURE $error\n$stack');
    await stdout.flush();
    session.disconnect();
    exit(1);
  }
}
