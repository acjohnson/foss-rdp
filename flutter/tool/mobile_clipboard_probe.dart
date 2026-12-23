// Run only on a disposable Android emulator or iOS simulator. This test
// replaces the system clipboard and talks to the production native channel.
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:foss_rdp_client/native_client.dart';

const _clipboard = MethodChannel('foss_rdp/clipboard');
const _fixture = 'iVBORw0KGgoAAAANSUhEUgAAAAMAAAABCAYAAAAb4BS0AAAAFUlEQVR4nGPg'
    'EpH7/5/hf0O0iCcDAB4wBHIwTSooAAAAAElFTkSuQmCC';

void _require(bool condition, String stage) {
  if (!condition) throw StateError(stage);
}

bool _equal(List<int> a, List<int> b) =>
    a.length == b.length && List.generate(a.length, (i) => a[i] == b[i]).every((v) => v);

Future<void> _run() async {
  _require(Platform.isAndroid || Platform.isIOS, 'expected mobile runtime');
  _require(await _clipboard.invokeMethod<bool>('available') == true, 'native channel');
  const text = 'Formatted 📝';
  const html = '<b>Formatted 📝</b>';
  final plainBytes = utf8.encode(text);
  final formatted = Uint8List.fromList([
    1, 0, 0, 0, plainBytes.length, ...plainBytes, ...utf8.encode(html),
  ]);
  final route = ui.PlatformDispatcher.instance.defaultRouteName;
  await _waitForNativeFocus();
  if (route == '/live') {
    await _runLive();
    return;
  }
  if (route == '/peer-html') {
    final read = await _readWhenFocused();
    _require(read != null && _equal(read, formatted), 'cross-app HTML and fallback');
    return;
  }
  if (route == '/peer-png') {
    final read = await _readWhenFocused();
    await _verifyPng(read);
    return;
  }
  // Android may not have window focus by the first Flutter frame.
  var written = false;
  for (var i = 0; i < 40 && !written; i++) {
    written = await _clipboard.invokeMethod<bool>('write', formatted) == true;
    if (!written) await Future<void>.delayed(const Duration(milliseconds: 250));
  }
  _require(written, 'write native HTML and fallback');
  final read = await _clipboard.invokeMethod<Uint8List>('read');
  _require(read != null && _equal(read, formatted), 'read native HTML and fallback');
  if (Platform.isIOS) {
    final malformed = Uint8List.fromList([1, 0, 0, 0, 12, 65]);
    _require(await _clipboard.invokeMethod<bool>('write', malformed) == false,
        'reject truncated iOS clipboard packet');
    final unchanged = await _clipboard.invokeMethod<Uint8List>('read');
    _require(unchanged != null && _equal(unchanged, formatted),
        'invalid iOS packet replaced the clipboard');
  }
  if (route == '/writer-html') return;

  final png = base64.decode(_fixture);
  final imageItem = Uint8List.fromList([2, ...png]);
  _require(await _clipboard.invokeMethod<bool>('write', imageItem) == true, 'write native PNG');
  await _verifyPng(await _clipboard.invokeMethod<Uint8List>('read'));
}

Future<void> _waitForNativeFocus() async {
  for (var i = 0; i < 80; i++) {
    if (await _clipboard.invokeMethod<bool>('focused') == true) return;
    await Future<void>.delayed(const Duration(milliseconds: 250));
  }
  throw StateError('Mobile clipboard app never became active');
}

Uint8List _textItem(String plain, String html) {
  final data = utf8.encode(plain);
  return Uint8List.fromList([1, 0, 0, 0, data.length, ...data, ...utf8.encode(html)]);
}

Future<void> _runLive() async {
  // adb reverse only exposes the isolated host listener to this emulator.
  final session = await NativeSession.connect(host: '127.0.0.1', port: 39088);
  try {
    Future<void> until(bool Function() check, String stage) async {
      for (var i = 0; i < 120; i++) {
        if (check()) return;
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
      throw StateError(stage);
    }

    Future<void> copy(Uint8List item, {bool explicit = true}) async {
      for (var i = 0; i < 40; i++) {
        if (await _clipboard.invokeMethod<bool>('write', item) == true) {
          final data = await _clipboard.invokeMethod<Uint8List>('read');
          if (data != null && _equal(data, item)) {
            session.observeRichClipboard(data, explicit: explicit);
            return;
          }
        }
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
      throw StateError('could not copy through focused native clipboard');
    }

    Future<Uint8List> paste(int kind) async {
      for (var i = 0; i < 160; i++) {
        final delivery = session.takeRichClipboard();
        if (delivery != null) {
          _require(delivery.data.first == kind, 'unexpected remote clipboard kind');
          var written = false;
          try {
            written = await _clipboard.invokeMethod<bool>('write', delivery.data) == true;
          } finally {
            session.finishRichClipboard(delivery.generation, delivery.id, kind, written);
          }
          _require(written, 'write remote clipboard to Android');
          final local = await _clipboard.invokeMethod<Uint8List>('read');
          _require(local != null && _equal(local, delivery.data), 'native remote paste changed bytes');
          return local!;
        }
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
      throw StateError('remote clipboard update did not arrive');
    }

    await until(() => (session.clipboardFlags & 1) != 0, 'live clipboard unsupported');
    _require(session.setRichClipboard(true), 'request rich clipboard consent');
    await until(() => (session.clipboardFlags & 2) != 0, 'live clipboard consent missing');
    await copy(_textItem('Android baseline', ''), explicit: false);
    await copy(_textItem('Android formatted 📝', '<b>Android formatted 📝</b>'), explicit: false);
    final rich = await paste(1);
    _require(_equal(rich, _textItem('Server formatted 📝', '<i>Server formatted 📝</i>')),
        'server HTML or plain fallback changed');
    await copy(Uint8List.fromList([2, ...base64.decode(_fixture)]), explicit: false);
    final png = await paste(2);
    final codec = await ui.instantiateImageCodec(png.sublist(1));
    try {
      final frame = await codec.getNextFrame();
      try {
        final image = frame.image;
        _require(image.width == 2 && image.height == 1, 'server PNG dimensions');
        final data = (await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba))!;
        final pixels = data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes);
        _require(_equal(pixels, [255, 0, 255, 128, 30, 60, 90, 255]), 'server PNG RGB and alpha');
      } finally {
        frame.image.dispose();
      }
    } finally {
      codec.dispose();
    }
  } finally {
    session.disconnect();
  }
}

Future<Uint8List?> _readWhenFocused() async {
  for (var i = 0; i < 40; i++) {
    final data = await _clipboard.invokeMethod<Uint8List>('read');
    if (data != null && data.isNotEmpty) return data;
    await Future<void>.delayed(const Duration(milliseconds: 250));
  }
  return null;
}

Future<void> _verifyPng(Uint8List? pasted) async {
  final imageItem = Uint8List.fromList([2, ...base64.decode(_fixture)]);
  // Exact bytes preserve the source RGB even at alpha zero. Image APIs that
  // premultiply color can legitimately lose those otherwise invisible values.
  _require(pasted != null && _equal(pasted, imageItem), 'native PNG bytes changed');
  final codec = await ui.instantiateImageCodec(pasted!.sublist(1));
  try {
    final frame = await codec.getNextFrame();
    try {
      final image = frame.image;
      _require(image.width == 3 && image.height == 1, 'native PNG dimensions');
      final pixels = await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
      final rgba = pixels!.buffer.asUint8List(pixels.offsetInBytes, pixels.lengthInBytes);
      _require(_equal(rgba.sublist(0, 8), [10, 20, 30, 255, 255, 0, 255, 128]),
          'native PNG RGB and partial alpha');
      _require(rgba[11] == 0, 'native PNG zero alpha');
    } finally {
      frame.image.dispose();
    }
  } finally {
    codec.dispose();
  }
}

class _Probe extends StatefulWidget {
  const _Probe();

  @override
  State<_Probe> createState() => _ProbeState();
}

class _ProbeState extends State<_Probe> {
  String _status = 'Testing native clipboard…';

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      final String status;
      try {
        await _run().timeout(const Duration(seconds: 45));
        status = 'FOSS_MOBILE_CLIPBOARD_PASS';
      } catch (error) {
        final failure = 'FOSS_MOBILE_CLIPBOARD_FAIL: $error';
        debugPrint(failure);
        if (mounted) setState(() => _status = failure);
        return;
      }
      debugPrint(status);
      if (mounted) setState(() => _status = status);
    });
  }

  @override
  Widget build(BuildContext context) => Directionality(
    textDirection: TextDirection.ltr,
    child: Center(child: Text(_status)),
  );
}

void main() => runApp(const _Probe());
