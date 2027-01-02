import 'dart:ffi' as ffi;
import 'dart:convert';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'native_library.dart';
import 'client_metrics.dart';

final class _NativeSession extends ffi.Opaque {}

final class _NativeStreamInfo extends ffi.Struct {
  @ffi.Uint32()
  external int width;

  @ffi.Uint32()
  external int height;

  @ffi.Uint32()
  external int fps;
}

final class _NativeFrame extends ffi.Struct {
  @ffi.Uint32()
  external int width;

  @ffi.Uint32()
  external int height;

  @ffi.IntPtr()
  external int stride;

  @ffi.IntPtr()
  external int len;

  external ffi.Pointer<ffi.Uint8> data;
}

typedef _ConnectNative =
    ffi.Pointer<_NativeSession> Function(
      ffi.Pointer<Utf8>,
      ffi.Uint16,
      ffi.Uint32,
      ffi.Pointer<_NativeStreamInfo>,
      ffi.Pointer<ffi.Pointer<ffi.Int8>>,
    );
typedef _ConnectDart =
    ffi.Pointer<_NativeSession> Function(
      ffi.Pointer<Utf8>,
      int,
      int,
      ffi.Pointer<_NativeStreamInfo>,
      ffi.Pointer<ffi.Pointer<ffi.Int8>>,
    );

typedef _PollNative =
    ffi.Int32 Function(
      ffi.Pointer<_NativeSession>,
      ffi.Uint32,
      ffi.Pointer<ffi.Pointer<_NativeFrame>>,
      ffi.Pointer<ffi.Pointer<ffi.Int8>>,
    );
typedef _PollDart =
    int Function(
      ffi.Pointer<_NativeSession>,
      int,
      ffi.Pointer<ffi.Pointer<_NativeFrame>>,
      ffi.Pointer<ffi.Pointer<ffi.Int8>>,
    );
typedef _MetricsNative =
    ffi.Pointer<ffi.Int8> Function(ffi.Pointer<_NativeSession>);
typedef _MetricsDart =
    ffi.Pointer<ffi.Int8> Function(ffi.Pointer<_NativeSession>);
typedef _SetAudioNative =
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Uint8);
typedef _SetAudioDart = int Function(ffi.Pointer<_NativeSession>, int);
typedef _DisconnectNative = ffi.Void Function(ffi.Pointer<_NativeSession>);
typedef _DisconnectDart = void Function(ffi.Pointer<_NativeSession>);
typedef _FrameFreeNative = ffi.Void Function(ffi.Pointer<_NativeFrame>);
typedef _FrameFreeDart = void Function(ffi.Pointer<_NativeFrame>);
typedef _StringFreeNative = ffi.Void Function(ffi.Pointer<ffi.Int8>);
typedef _StringFreeDart = void Function(ffi.Pointer<ffi.Int8>);
typedef _PointerMoveNative =
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Float, ffi.Float);
typedef _PointerMoveDart =
    int Function(ffi.Pointer<_NativeSession>, double, double);
typedef _PointerButtonNative =
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Uint8, ffi.Uint8);
typedef _PointerButtonDart =
    int Function(ffi.Pointer<_NativeSession>, int, int);
typedef _KeyNative =
    ffi.Int32 Function(
      ffi.Pointer<_NativeSession>,
      ffi.Uint32,
      ffi.Uint8,
      ffi.Uint8,
    );
typedef _KeyDart = int Function(ffi.Pointer<_NativeSession>, int, int, int);
typedef _WheelNative =
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Float, ffi.Float);
typedef _WheelDart = int Function(ffi.Pointer<_NativeSession>, double, double);
typedef _SetAuthTokenNative =
    ffi.Int32 Function(ffi.Pointer<Utf8>, ffi.Pointer<ffi.Pointer<ffi.Int8>>);
typedef _SetAuthTokenDart =
    int Function(ffi.Pointer<Utf8>, ffi.Pointer<ffi.Pointer<ffi.Int8>>);

/// Loaded Rust FFI entry points. Create one instance per isolate.
final class _NativeApi {
  _NativeApi() : _library = openNativeLibrary() {
    _connect = _library.lookupFunction<_ConnectNative, _ConnectDart>(
      'frdp_session_connect',
    );
    _poll = _library.lookupFunction<_PollNative, _PollDart>(
      'frdp_session_poll_frame',
    );
    _setAudio = _library.lookupFunction<_SetAudioNative, _SetAudioDart>(
      'frdp_session_set_audio',
    );
    _metrics = _library.lookupFunction<_MetricsNative, _MetricsDart>(
      'frdp_session_metrics_json',
    );
    _disconnect = _library.lookupFunction<_DisconnectNative, _DisconnectDart>(
      'frdp_session_disconnect',
    );
    _frameFree = _library.lookupFunction<_FrameFreeNative, _FrameFreeDart>(
      'frdp_frame_free',
    );
    _stringFree = _library.lookupFunction<_StringFreeNative, _StringFreeDart>(
      'frdp_string_free',
    );
    _pointerMove = _library
        .lookupFunction<_PointerMoveNative, _PointerMoveDart>(
          'frdp_session_pointer_move',
        );
    _pointerButton = _library
        .lookupFunction<_PointerButtonNative, _PointerButtonDart>(
          'frdp_session_pointer_button',
        );
    _key = _library.lookupFunction<_KeyNative, _KeyDart>('frdp_session_key');
    _wheel = _library.lookupFunction<_WheelNative, _WheelDart>(
      'frdp_session_wheel',
    );
    _setAuthToken = _library
        .lookupFunction<_SetAuthTokenNative, _SetAuthTokenDart>(
          'frdp_set_auth_token',
        );
  }

  final ffi.DynamicLibrary _library;
  late final _ConnectDart _connect;
  late final _PollDart _poll;
  late final _DisconnectDart _disconnect;
  late final _MetricsDart _metrics;
  late final _SetAudioDart _setAudio;
  late final _FrameFreeDart _frameFree;
  late final _StringFreeDart _stringFree;
  late final _PointerMoveDart _pointerMove;
  late final _PointerButtonDart _pointerButton;
  late final _KeyDart _key;
  late final _WheelDart _wheel;
  late final _SetAuthTokenDart _setAuthToken;

  late final _clipboardFlags = _library.lookupFunction<
    ffi.Uint8 Function(ffi.Pointer<_NativeSession>),
    int Function(ffi.Pointer<_NativeSession>)
  >('frdp_session_clipboard_flags');
  late final _desktopClipboardTick = _library.lookupFunction<
    ffi.Uint8 Function(ffi.Pointer<_NativeSession>, ffi.Uint8),
    int Function(ffi.Pointer<_NativeSession>, int)
  >('frdp_session_desktop_clipboard_tick');
  late final _setClipboard = _library.lookupFunction<
    _SetAudioNative,
    _SetAudioDart
  >('frdp_session_set_clipboard');
  late final _observeClipboard = _library.lookupFunction<
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint8>, ffi.Size),
    int Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint8>, int)
  >('frdp_session_observe_clipboard');
  late final _takeClipboard = _library.lookupFunction<
    ffi.Pointer<ffi.Int8> Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint64>, ffi.Pointer<ffi.Uint64>),
    ffi.Pointer<ffi.Int8> Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint64>, ffi.Pointer<ffi.Uint64>)
  >('frdp_session_take_clipboard');
  late final _finishClipboard = _library.lookupFunction<
    ffi.Void Function(ffi.Pointer<_NativeSession>, ffi.Uint64, ffi.Uint64, ffi.Uint8),
    void Function(ffi.Pointer<_NativeSession>, int, int, int)
  >('frdp_session_finish_clipboard');

  late final _setRichClipboard = _library.lookupFunction<
    _SetAudioNative,
    _SetAudioDart
  >('frdp_session_set_rich_clipboard');
  late final _observeRichClipboard = _library.lookupFunction<
    ffi.Int32 Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint8>, ffi.Size, ffi.Uint8),
    int Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Uint8>, int, int)
  >('frdp_session_observe_rich_clipboard');
  late final _takeRichClipboard = _library.lookupFunction<
    ffi.Pointer<ffi.Uint8> Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Size>, ffi.Pointer<ffi.Uint64>, ffi.Pointer<ffi.Uint64>),
    ffi.Pointer<ffi.Uint8> Function(ffi.Pointer<_NativeSession>, ffi.Pointer<ffi.Size>, ffi.Pointer<ffi.Uint64>, ffi.Pointer<ffi.Uint64>)
  >('frdp_session_take_rich_clipboard');
  late final _finishRichClipboard = _library.lookupFunction<
    ffi.Void Function(ffi.Pointer<_NativeSession>, ffi.Uint64, ffi.Uint64, ffi.Uint8, ffi.Uint8),
    void Function(ffi.Pointer<_NativeSession>, int, int, int, int)
  >('frdp_session_finish_rich_clipboard');
  late final _freeClipboardBytes = _library.lookupFunction<
    ffi.Void Function(ffi.Pointer<ffi.Uint8>, ffi.Size),
    void Function(ffi.Pointer<ffi.Uint8>, int)
  >('frdp_clipboard_bytes_free');

  /// Present [token] on the connection opened by this worker.
  ///
  /// The native side keeps the token in process-wide state, so it is set in the
  /// isolate that connects rather than relying on another isolate having done
  /// it first. It is never cleared: an open stream's reconnect path reuses it.
  void _useAuthToken(String? token) {
    if (token == null) return;
    final nativeToken = token.toNativeUtf8();
    final error = calloc<ffi.Pointer<ffi.Int8>>();
    try {
      if (_setAuthToken(nativeToken, error) != 0) {
        final message = error.value.address == 0
            ? 'The access token was rejected.'
            : error.value.cast<Utf8>().toDartString();
        if (error.value.address != 0) {
          _stringFree(error.value);
        }
        throw StateError(message);
      }
    } finally {
      calloc.free(error);
      calloc.free(nativeToken);
    }
  }

  static Map<String, int> connectInWorker(
    String host,
    int port,
    int display,
    String? authToken,
  ) {
    final api = _NativeApi();
    api._useAuthToken(authToken);
    final nativeHost = host.toNativeUtf8();
    final info = calloc<_NativeStreamInfo>();
    final error = calloc<ffi.Pointer<ffi.Int8>>();
    try {
      final handle = api._connect(nativeHost, port, display, info, error);
      if (handle.address == 0) {
        final message = error.value.address == 0
            ? 'Could not connect to the server.'
            : error.value.cast<Utf8>().toDartString();
        if (error.value.address != 0) {
          api._stringFree(error.value);
        }
        throw StateError(message);
      }
      return {
        'handle': handle.address,
        'width': info.ref.width,
        'height': info.ref.height,
        'fps': info.ref.fps,
      };
    } finally {
      calloc.free(error);
      calloc.free(info);
      calloc.free(nativeHost);
    }
  }
}

/// A copied decoded frame that is safe to retain on the Dart side.
final class NativeVideoFrame {
  const NativeVideoFrame({
    required this.width,
    required this.height,
    required this.stride,
    required this.rgba,
  });

  final int width;
  final int height;
  final int stride;
  final Uint8List rgba;
}

/// An independent native frame allocation. No session access is needed to free
/// it, so a texture may retain it after the session disconnects.
class OwnedNativeFrame {
  OwnedNativeFrame._(this._api, this._frame);
  final _NativeApi _api;
  final ffi.Pointer<_NativeFrame> _frame;
  bool _owned = true;
  int get address => _frame.address;
  int get width => _frame.ref.width;
  int get height => _frame.ref.height;
  void transferred() { _owned = false; }
  void dispose() {
    if (_owned) { _owned = false; _api._frameFree(_frame); }
  }
}

/// One active server connection and its negotiated stream dimensions.
final class NativeSession {
  NativeSession._(this._api, this._handle, this.width, this.height, this.fps);

  final _NativeApi _api;
  final ffi.Pointer<_NativeSession> _handle;
  int width;
  int height;
  int fps;
  bool _closed = false;
  final timings = ClientTimings();
  Map<String, dynamic> textureDiagnostics = {};

  Map<String, Object?> diagnostics() {
    Map<String, dynamic>? native;
    if (!_closed) {
      final pointer = _api._metrics(_handle);
      if (pointer.address != 0) {
        try {
          native =
              jsonDecode(pointer.cast<Utf8>().toDartString())
                  as Map<String, dynamic>;
        } finally {
          _api._stringFree(pointer);
        }
      }
    }
    return {
      'schema_version': 1,
      'closed': _closed,
      'native': native,
      'dart_flutter': timings.snapshot(),
      'native_texture': textureDiagnostics,
    };
  }

  static Future<NativeSession> connect({
    required String host,
    required int port,
    int display = 0,
    String? authToken,
  }) async {
    final result = await Isolate.run(
      () => _NativeApi.connectInWorker(host, port, display, authToken),
    );
    final api = _NativeApi();
    return NativeSession._(
      api,
      ffi.Pointer<_NativeSession>.fromAddress(result['handle']!),
      result['width']!,
      result['height']!,
      result['fps']!,
    );
  }

  /// Zero-Dart-copy poll for the opt-in texture consumer only. The caller must
  /// either transfer the allocation after a successful native call or free it.
  OwnedNativeFrame? pollOwnedFrame() {
    if (_closed) return null;
    final out = calloc<ffi.Pointer<_NativeFrame>>();
    final error = calloc<ffi.Pointer<ffi.Int8>>();
    try {
      final status = _api._poll(_handle, 0, out, error);
      if (status == 1) return null;
      if (status < 0) {
        throw StateError(error.value.address == 0 ? 'Stream ended' : error.value.cast<Utf8>().toDartString());
      }
      width = out.value.ref.width;
      height = out.value.ref.height;
      return OwnedNativeFrame._(_api, out.value);
    } finally {
      if (error.value.address != 0) _api._stringFree(error.value);
      calloc.free(error);
      calloc.free(out);
    }
  }

  /// Returns a copied RGBA frame, or null when no frame is queued.
  NativeVideoFrame? pollFrame() {
    if (_closed) return null;
    final pollWatch = Stopwatch()..start();
    final frameOut = calloc<ffi.Pointer<_NativeFrame>>();
    final error = calloc<ffi.Pointer<ffi.Int8>>();
    try {
      final status = _api._poll(_handle, 0, frameOut, error);
      if (status == 1) return null;
      if (status < 0) {
        final message = error.value.address == 0
            ? 'The stream ended unexpectedly.'
            : error.value.cast<Utf8>().toDartString();
        throw StateError(message);
      }
      final frame = frameOut.value;
      try {
        final copyWatch = Stopwatch()..start();
        final rgba = Uint8List.fromList(
          frame.ref.data.asTypedList(frame.ref.len),
        );
        timings.rgbaCopy.observeMicroseconds(copyWatch.elapsedMicroseconds);
        width = frame.ref.width;
        height = frame.ref.height;
        return NativeVideoFrame(
          width: frame.ref.width,
          height: frame.ref.height,
          stride: frame.ref.stride,
          rgba: rgba,
        );
      } finally {
        _api._frameFree(frame);
      }
    } finally {
      if (error.value.address != 0) _api._stringFree(error.value);
      calloc.free(error);
      calloc.free(frameOut);
      timings.pollAndCopy.observeMicroseconds(pollWatch.elapsedMicroseconds);
    }
  }

  Map<String, dynamic> get connectionStatus {
    final native = diagnostics()['native'] as Map<String, dynamic>?;
    return native?['connection'] as Map<String, dynamic>? ??
        <String, dynamic>{};
  }

  Map<String, dynamic> get audioStatus {
    final native = diagnostics()['native'] as Map<String, dynamic>?;
    return native?['audio'] as Map<String, dynamic>? ?? <String, dynamic>{};
  }

  void setAudio(bool enabled) {
    if (_closed || _api._setAudio(_handle, enabled ? 1 : 0) != 0) {
      throw StateError('Audio unavailable or control queue full');
    }
  }

  int get clipboardFlags {
    if (_closed) return 0;
    try {
      return _api._clipboardFlags(_handle);
    } on ArgumentError {
      // Allow an older bundled native library to remain video-only.
      return 0;
    }
  }

  bool desktopClipboardTick(bool wanted) {
    if (_closed) return false;
    try {
      return _api._desktopClipboardTick(_handle, wanted ? 1 : 0) != 0;
    } on ArgumentError {
      // Older native libraries retain the Flutter plain-text path.
      return false;
    }
  }

  bool setClipboard(bool enabled) =>
      !_closed && _api._setClipboard(_handle, enabled ? 1 : 0) == 0;

  bool setRichClipboard(bool enabled) {
    if (_closed) return false;
    try {
      return _api._setRichClipboard(_handle, enabled ? 1 : 0) == 0;
    } on ArgumentError {
      return false;
    }
  }

  void observeRichClipboard(Uint8List bytes, {bool explicit = false}) {
    if (_closed || bytes.length > 4 * 1024 * 1024 + 1) return;
    final buffer = calloc<ffi.Uint8>(bytes.isEmpty ? 1 : bytes.length);
    try {
      if (bytes.isNotEmpty) buffer.asTypedList(bytes.length).setAll(0, bytes);
      _api._observeRichClipboard(_handle, buffer, bytes.length, explicit ? 1 : 0);
    } finally {
      calloc.free(buffer);
    }
  }

  ({Uint8List data, int generation, int id})? takeRichClipboard() {
    if (_closed) return null;
    final length = calloc<ffi.Size>();
    final ids = calloc<ffi.Uint64>(2);
    try {
      final bytes = _api._takeRichClipboard(_handle, length, ids, ids + 1);
      if (bytes.address == 0) return null;
      try {
        return (
          data: Uint8List.fromList(bytes.asTypedList(length.value)),
          generation: ids.value,
          id: (ids + 1).value,
        );
      } finally {
        _api._freeClipboardBytes(bytes, length.value);
      }
    } finally {
      calloc.free(ids);
      calloc.free(length);
    }
  }

  void finishRichClipboard(int generation, int id, int kind, bool written) {
    if (!_closed) {
      _api._finishRichClipboard(_handle, generation, id, kind, written ? 1 : 0);
    }
  }

  void observeClipboard(String text) {
    if (_closed || text.length > 65536) return;
    final bytes = utf8.encode(text);
    if (bytes.length > 65536) return;
    final buffer = calloc<ffi.Uint8>(bytes.isEmpty ? 1 : bytes.length);
    try {
      buffer.asTypedList(bytes.length).setAll(0, bytes);
      _api._observeClipboard(_handle, buffer, bytes.length);
    } finally {
      calloc.free(buffer);
    }
  }

  ({String text, int generation, int id})? takeClipboard() {
    if (_closed) return null;
    final values = calloc<ffi.Uint64>(2);
    try {
      final text = _api._takeClipboard(_handle, values, values + 1);
      if (text == ffi.nullptr) return null;
      try {
        return (text: text.cast<Utf8>().toDartString(), generation: values[0], id: values[1]);
      } finally {
        _api._stringFree(text);
      }
    } finally {
      calloc.free(values);
    }
  }

  void finishClipboard(int generation, int id, bool written) {
    if (!_closed) _api._finishClipboard(_handle, generation, id, written ? 1 : 0);
  }

  int pointerMove(double x, double y) => _api._pointerMove(_handle, x, y);

  int pointerButton(int button, bool pressed) =>
      _api._pointerButton(_handle, button, pressed ? 1 : 0);

  int key(int keysym, bool pressed, int modifiers) =>
      _api._key(_handle, keysym, pressed ? 1 : 0, modifiers);

  int wheel(double dx, double dy) => _api._wheel(_handle, dx, dy);

  void disconnect() {
    if (_closed) return;
    _closed = true;
    _api._disconnect(_handle);
  }
}
