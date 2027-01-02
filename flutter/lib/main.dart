import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:foss_rdp_texture/foss_rdp_texture.dart';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'keysym.dart';
import 'frame_cadence.dart';
import 'native_client.dart';
import 'client_metrics.dart';
import 'pointer_buttons.dart';
import 'pointer_position.dart';
import 'remote_scroll_region.dart';
import 'touch_control.dart';
import 'video_backend.dart';
import 'viewer_toolbar.dart';

const buildVersion = String.fromEnvironment(
  'FOSS_RDP_BUILD_VERSION',
  defaultValue: 'development (unversioned)',
);

void main(List<String> args) {
  // Desktop launchers can open an explicit endpoint without synthesizing input.
  final endpoint = args.length == 2 && args.first == '--connect'
      ? Uri.tryParse('rdp://${args[1]}')
      : null;
  final valid = endpoint != null && endpoint.host.isNotEmpty &&
      endpoint.hasPort && endpoint.port > 0 && endpoint.port <= 65535 &&
      endpoint.userInfo.isEmpty && endpoint.path.isEmpty &&
      !endpoint.hasQuery && !endpoint.hasFragment;
  runApp(FossRdpApp(home: ConnectPage(endpoint: valid ? endpoint : null)));
}

class FossRdpApp extends StatelessWidget {
  const FossRdpApp({super.key, this.home = const ConnectPage()});

  final Widget home;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'foss-rdp',
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(
          seedColor: const Color(0xff5b6cff),
          brightness: Brightness.dark,
        ),
        useMaterial3: true,
        scaffoldBackgroundColor: const Color(0xff0d1018),
        inputDecorationTheme: const InputDecorationTheme(
          filled: true,
          fillColor: Color(0xff171b26),
          border: OutlineInputBorder(),
        ),
      ),
      home: home,
    );
  }
}

class ConnectPage extends StatefulWidget {
  const ConnectPage({super.key, this.endpoint});

  final Uri? endpoint;

  @override
  State<ConnectPage> createState() => _ConnectPageState();
}

class _ConnectPageState extends State<ConnectPage> {
  final _formKey = GlobalKey<FormState>();
  late final _hostController = TextEditingController(
    text: widget.endpoint?.host ?? '192.168.1.10',
  );
  late final _portController = TextEditingController(
    text: widget.endpoint?.port.toString() ?? '4891',
  );
  final _tokenController = TextEditingController();
  bool _connecting = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.endpoint != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) unawaited(_connect());
      });
    }
  }

  @override
  void dispose() {
    _hostController.dispose();
    _portController.dispose();
    _tokenController.dispose();
    super.dispose();
  }

  Future<void> _connect() async {
    if (_connecting || !(_formKey.currentState?.validate() ?? false)) return;
    setState(() {
      _connecting = true;
      _error = null;
    });
    try {
      final token = _tokenController.text.trim();
      final session = await NativeSession.connect(
        host: _hostController.text.trim(),
        port: int.parse(_portController.text.trim()),
        authToken: token.isEmpty ? null : token,
      );
      if (!mounted) {
        session.disconnect();
        return;
      }
      await Navigator.of(context).push<void>(
        MaterialPageRoute<void>(builder: (_) => ViewerPage(session: session)),
      );
    } catch (error) {
      if (mounted) setState(() => _error = _friendlyError(error));
    } finally {
      if (mounted) setState(() => _connecting = false);
    }
  }

  String _friendlyError(Object error) {
    final message = error.toString().replaceFirst('Bad state: ', '');
    if (message.contains('Failed to load dynamic library') ||
        message.contains('Cannot open dynamic library')) {
      return 'Could not load the foss-rdp native library or one of its dependencies: $message';
    }
    // The native error names a command-line flag; a viewer here has a field.
    if (message.contains('requires an auth token')) {
      return 'This server requires an access token. Enter it in the Access token field and connect again.';
    }
    return message;
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 460),
              child: Form(
                key: _formKey,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Container(
                      width: 64,
                      height: 64,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: colors.primaryContainer,
                        borderRadius: BorderRadius.circular(20),
                      ),
                      child: Icon(
                        Icons.desktop_windows_rounded,
                        size: 32,
                        color: colors.onPrimaryContainer,
                      ),
                    ),
                    const SizedBox(height: 28),
                    Text(
                      'Connect to a desktop',
                      style: Theme.of(context).textTheme.headlineMedium
                          ?.copyWith(fontWeight: FontWeight.w700),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      'Enter the address of a foss-rdp server on your local network.',
                      style: Theme.of(context).textTheme.bodyLarge?.copyWith(
                        color: colors.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(height: 8),
                    const SelectableText('foss-rdp $buildVersion'),
                    const SizedBox(height: 28),
                    TextFormField(
                      controller: _hostController,
                      enabled: !_connecting,
                      textInputAction: TextInputAction.next,
                      autocorrect: false,
                      decoration: const InputDecoration(
                        labelText: 'Server address',
                        hintText: '192.168.1.10 or desktop.local',
                        prefixIcon: Icon(Icons.dns_outlined),
                      ),
                      validator: (value) =>
                          value == null || value.trim().isEmpty
                          ? 'Enter a server address'
                          : null,
                    ),
                    const SizedBox(height: 14),
                    TextFormField(
                      controller: _portController,
                      enabled: !_connecting,
                      keyboardType: TextInputType.number,
                      // Enter on the address form submits from here: the token is
                      // optional, so a viewer must not have to walk past its field
                      // to connect. The Windows clipboard CI drives exactly this
                      // key sequence against the packaged app.
                      textInputAction: TextInputAction.done,
                      onFieldSubmitted: (_) => _connect(),
                      decoration: const InputDecoration(
                        labelText: 'Port',
                        prefixIcon: Icon(Icons.settings_ethernet_rounded),
                      ),
                      validator: (value) {
                        final port = int.tryParse(value ?? '');
                        if (port == null || port < 1 || port > 65535) {
                          return 'Enter a port from 1 to 65535';
                        }
                        return null;
                      },
                    ),
                    const SizedBox(height: 14),
                    TextFormField(
                      controller: _tokenController,
                      enabled: !_connecting,
                      autocorrect: false,
                      enableSuggestions: false,
                      obscureText: true,
                      textInputAction: TextInputAction.done,
                      onFieldSubmitted: (_) => _connect(),
                      decoration: const InputDecoration(
                        labelText: 'Access token (optional)',
                        helperText: 'Only for servers that require a token',
                        prefixIcon: Icon(Icons.key_rounded),
                      ),
                    ),
                    if (_error != null) ...[
                      const SizedBox(height: 16),
                      Container(
                        padding: const EdgeInsets.all(14),
                        decoration: BoxDecoration(
                          color: colors.errorContainer,
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Text(
                          _error!,
                          style: TextStyle(color: colors.onErrorContainer),
                        ),
                      ),
                    ],
                    const SizedBox(height: 22),
                    FilledButton.icon(
                      onPressed: _connecting ? null : _connect,
                      icon: _connecting
                          ? const SizedBox.square(
                              dimension: 18,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Icon(Icons.link_rounded),
                      label: Text(_connecting ? 'Connecting…' : 'Connect'),
                    ),
                    const SizedBox(height: 16),
                    Text(
                      'Direct connections. Trusted networks only.',
                      textAlign: TextAlign.center,
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                        color: colors.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class ViewerPage extends StatefulWidget {
  const ViewerPage({
    required this.session,
    this.captureKey,
    this.useNativeTexture,
    this.showToolbar,
    super.key,
  });

  final bool? useNativeTexture;
  final GlobalKey? captureKey;

  /// True forces the touch toolbar (viewer tests); null derives from the
  /// platform so phones and tablets get controls and desktop does not.
  final bool? showToolbar;

  final NativeSession session;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> with WidgetsBindingObserver {
  final _surfaceKey = GlobalKey();
  final _viewerKey = GlobalKey();
  Timer? _timer;
  Timer? _audioTimer;
  Timer? _clipboardTimer;
  static const _windowClipboard = MethodChannel('foss_rdp/clipboard');
  bool? _windowClipboardAvailable;
  bool get _isMobileClipboard => Platform.isAndroid || Platform.isIOS;
  bool _clipboardWanted = true;
  bool _clipboardRequested = false;
  bool _clipboardBusy = false;
  int _clipboardEpoch = 0;
  Object? _clipboardGeneration;
  Map<String, dynamic> _audio = {};
  Map<String, dynamic> _connection = {};
  late final FrameTimingsSubscription _frameTimings;
  late final ImageFrameSubmission _imageSubmission;
  ui.Image? _image;
  NativeTexture? _texture;
  final Stopwatch _viewerClock = Stopwatch()..start();
  bool _creatingImage = false;
  String? _error;
  int _frames = 0;
  int _heldButtons = 0;
  late final TouchGestureController _touch;
  late final TextEditingController _imeController;
  late final FocusNode _imeFocus;
  String _imeBuffer = '';
  bool _keyboardActive = false;
  int _stickyModifiers = 0;
  TouchMode _touchMode = TouchMode.direct;
  double _zoomScale = 1.0;
  Offset _zoomPan = Offset.zero;
  double _cursorX = 0.5;
  double _cursorY = 0.5;

  /// Touch toolbar on phone/tablet; tests force it via [ViewerPage.showToolbar].
  bool get _showControls =>
      widget.showToolbar ?? (Platform.isAndroid || Platform.isIOS);

  NativeSession get _session => widget.session;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _clipboardTimer = Timer.periodic(
      const Duration(milliseconds: 300),
      (_) => unawaited(_syncClipboard()),
    );
    final submissionClock = Stopwatch()..start();
    _imageSubmission = ImageFrameSubmission(
      _session.timings,
      nowMicroseconds: () => submissionClock.elapsedMicroseconds,
      schedule: (callback) => WidgetsBinding.instance.addPostFrameCallback(
        (_) => callback(),
      ),
    );
    _audio = _session.audioStatus;
    _audioTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      final status = _session.audioStatus;
      final connection = _session.connectionStatus;
      final texture = _texture;
      if (texture != null) {
        unawaited(texture.stats().then((stats) {
          if (mounted) _session.textureDiagnostics = {'backend': 'linux_pixel_buffer', ...stats};
        }).catchError((Object _) {}));
      }
      if (connection['generation'] != _connection['generation']) {
        // Stale in-flight gestures would send buttons into a new connection.
        _touch.reset();
        _startPolling();
      }
      if (mounted) {
        setState(() {
          _audio = status;
          _connection = connection;
        });
      }
    });
    _frameTimings = FrameTimingsSubscription(
      _session.timings,
      add: WidgetsBinding.instance.addTimingsCallback,
      remove: WidgetsBinding.instance.removeTimingsCallback,
    );
    _imeController = TextEditingController();
    _imeFocus = FocusNode();
    _imeFocus.addListener(() {
      if (!_imeFocus.hasFocus && _keyboardActive && mounted) {
        setState(() => _keyboardActive = false);
      }
    });
    _touch = TouchGestureController(
      callbacks: TouchInputCallbacks(
        onButton: (button, pressed) => _session.pointerButton(button, pressed),
        // Press jumps also re-sync the tracked cursor: direct drags map
        // their deltas from this baseline onward.
        onMoveAbsolute: (position) {
          _cursorX = position.dx;
          _cursorY = position.dy;
          _session.pointerMove(position.dx, position.dy);
        },
        // Direct drags stream deltas too (the press jump re-anchors the
        // cursor): touchpad glides keep their amplified rate, direct drags
        // map at the plain press-jump rate, and a zoomed viewport follows
        // the cursor with a minimal edge pan, NoMachine-style.
        onMoveRelative: (delta) {
          if (_touchMode == TouchMode.touchpad) {
            _glideBy(delta);
          } else {
            _dragCursorBy(delta);
          }
        },
        // Two fingers stay the plain remote wheel at every zoom. The pan
        // delta arrives in viewer pixels, so the live zoom divides it back
        // down to the surface units the protocol scrolls in.
        onWheel: (dx, dy) =>
            _session.wheel(dx / _zoomScale, dy / _zoomScale),
        onZoom: _applyZoomIntent,
      ),
    );
    _initializeRenderer();
  }

  Future<void> _initializeRenderer() async {
    final useTexture = useLinuxNativeTexture(
      isLinux: Platform.isLinux,
      override: widget.useNativeTexture,
      environment: Platform.environment['FOSS_RDP_FLUTTER_VIDEO'],
      buildDefault: nativeTextureBuildDefault,
    );
    _session.textureDiagnostics = {'backend': 'rgba_ui_image'};
    if (useTexture) {
      try {
        final texture = await NativeTexture.create();
        if (!mounted) { await texture.dispose(); return; }
        _texture = texture;
        _frames = 0;
        _session.textureDiagnostics = {'backend': 'linux_pixel_buffer', 'submitted': 0};
      } catch (error) {
        _session.textureDiagnostics = {'backend': 'rgba_fallback', 'reason': '$error'};
      }
    }
    if (mounted) _startPolling();
  }

  void _startPolling() {
    _timer?.cancel();
    _timer = Timer.periodic(framePollInterval(_session.fps), (_) => _poll());
  }

  @override
  void dispose() {
    _touch.dispose();
    _imeController.dispose();
    _imeFocus.dispose();
    _timer?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    _clipboardTimer?.cancel();
    _cancelClipboard();
    _audioTimer?.cancel();
    _frameTimings.dispose();
    _imageSubmission.dispose();
    _image?.dispose();
    final texture = _texture;
    _texture = null;
    if (texture != null) unawaited(texture.dispose());
    _session.disconnect();
    super.dispose();
  }

  void _poll() {
    if (_error != null) return;
    if (_creatingImage) {
      _session.timings.pollTicksWhileImagePending++;
      return;
    }
    if (_texture != null) { unawaited(_pollTexture()); return; }
    try {
      // Native retains only the latest DECODED image. Poll once rather than
      // repeatedly copying queued full-resolution RGBA buffers on the UI thread.
      final frame = _session.pollFrame();
      if (frame == null) return;
      _creatingImage = true;
      final imageWatch = Stopwatch()..start();
      ui.decodeImageFromPixels(
        frame.rgba,
        frame.width,
        frame.height,
        ui.PixelFormat.rgba8888,
        (image) {
          _creatingImage = false;
          if (!mounted) {
            image.dispose();
            return;
          }
          _session.timings.rgbaToImageCallback.observeMicroseconds(
            imageWatch.elapsedMicroseconds,
          );
          _session.timings.imageCallbacks++;
          _imageSubmission.imageReady();
          final stale = _image;
          setState(() {
            _image = image;
            _frames++;
          });
          if (stale != null) {
            // Retire the replaced image only after the frame that switched
            // to its replacement has painted; a paint scheduled between the
            // decode callbacks must never draw a disposed image.
            WidgetsBinding.instance.addPostFrameCallback((_) => stale.dispose());
          }
        },
        rowBytes: frame.stride,
      );
    } catch (error) {
      _creatingImage = false;
      setState(() => _error = error.toString().replaceFirst('Bad state: ', ''));
    }
  }

  Future<void> _pollTexture() async {
    _creatingImage = true;
    OwnedNativeFrame? frame;
    try {
      final previousWidth = _session.width;
      final previousHeight = _session.height;
      frame = _session.pollOwnedFrame();
      if (frame == null) return;
      final texture = _texture!;
      await texture.present(frame.address);
      frame.transferred();
      if (!mounted) return;
      _frames++;
      // Texture invalidation schedules raster work without rebuilding Dart UI.
      if (_frames == 1 || previousWidth != _session.width ||
          previousHeight != _session.height) {
        setState(() {});
      }
    } catch (error) {
      if (mounted) setState(() => _error = '$error');
    } finally {
      frame?.dispose();
      _creatingImage = false;
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if ((Platform.isAndroid || Platform.isIOS) &&
        state != AppLifecycleState.resumed &&
        _clipboardRequested &&
        mounted) {
      setState(_cancelClipboard);
    }
  }

  void _cancelClipboard() {
    _session.desktopClipboardTick(false);
    if (!_clipboardRequested) return;
    _clipboardEpoch++;
    _clipboardRequested = false;
    if (_windowClipboardAvailable == true) {
      _session.setRichClipboard(false);
    } else {
      _session.setClipboard(false);
    }
  }

  void _toggleClipboard() {
    setState(() {
      _clipboardWanted = !_clipboardWanted;
      if (!_clipboardWanted) _cancelClipboard();
    });
  }

  Future<void> _sendMobileClipboard() async {
    if (!_clipboardWanted || !_clipboardRequested || _clipboardBusy ||
        _windowClipboardAvailable != true ||
        WidgetsBinding.instance.lifecycleState != AppLifecycleState.resumed) {
      return;
    }
    _clipboardBusy = true;
    final epoch = _clipboardEpoch;
    try {
      final data = await _windowClipboard.invokeMethod<Uint8List>('read');
      if (mounted && epoch == _clipboardEpoch && data != null) {
        _session.observeRichClipboard(data, explicit: true);
      }
    } on PlatformException {
      // A denied paste permission must not be treated as an empty clipboard.
    } finally {
      _clipboardBusy = false;
    }
  }

  Future<void> _syncWindowClipboard() async {
    _clipboardBusy = true;
    final epoch = _clipboardEpoch;
    try {
      // Don't consume a pending remote update when the native adapter
      // cannot publish it (unfocused window or inactive application).
      if ((Platform.isLinux || Platform.isIOS || Platform.isAndroid) &&
          await _windowClipboard.invokeMethod<bool>('focused') != true) {
        return;
      }
      if (!mounted || epoch != _clipboardEpoch) return;
      final update = _session.takeRichClipboard();
      if (update != null) {
        var written = false;
        try {
          written = await _windowClipboard.invokeMethod<bool>('write', update.data) ?? false;
        } finally {
          _session.finishRichClipboard(update.generation, update.id, update.data.first, written);
        }
      } else if (Platform.isAndroid || Platform.isLinux) {
        // Android only exposes the clipboard while the app is focused. On
        // iOS, read only on an explicit user action to avoid paste prompts.
        final data = await _windowClipboard.invokeMethod<Uint8List>('read');
        if (mounted && epoch == _clipboardEpoch && data != null) {
          _session.observeRichClipboard(data);
        }
      }
    } on PlatformException {
      // Focus or permission changed while the native operation was pending.
    } finally {
      _clipboardBusy = false;
    }
  }

  Future<void> _syncClipboard() async {
    if (!_clipboardWanted || _clipboardBusy ||
        ((Platform.isAndroid || Platform.isIOS) &&
            WidgetsBinding.instance.lifecycleState != AppLifecycleState.resumed)) {
      return;
    }
    if ((Platform.isLinux || Platform.isMacOS || Platform.isWindows) &&
        _session.desktopClipboardTick(true)) {
      return;
    }
    final flags = _session.clipboardFlags;
    if ((flags & 1) == 0) {
      _clipboardRequested = false;
      return;
    }
    final generation = _session.connectionStatus['generation'];
    if (_clipboardGeneration != generation) {
      _clipboardEpoch++;
      _clipboardRequested = false;
      _clipboardGeneration = generation;
    }
    if ((_isMobileClipboard || Platform.isLinux) && _windowClipboardAvailable == null) {
      _clipboardBusy = true;
      try {
        _windowClipboardAvailable = await _windowClipboard.invokeMethod<bool>('available') ?? false;
      } on MissingPluginException {
        _windowClipboardAvailable = false;
      } on PlatformException {
        _windowClipboardAvailable = false;
      } finally {
        _clipboardBusy = false;
      }
      return;
    }
    if (!_clipboardRequested) {
      _clipboardRequested = _windowClipboardAvailable == true
          ? _session.setRichClipboard(true)
          : _session.setClipboard(true);
      return;
    }
    if ((flags & 2) == 0) return;
    if (_windowClipboardAvailable == true) {
      await _syncWindowClipboard();
      return;
    }
    _clipboardBusy = true;
    final epoch = _clipboardEpoch;
    try {
      final update = _session.takeClipboard();
      if (update != null) {
        var written = false;
        try {
          await Clipboard.setData(ClipboardData(text: update.text));
          written = true;
        } finally {
          _session.finishClipboard(update.generation, update.id, written);
        }
      } else {
        final local = await Clipboard.getData(Clipboard.kTextPlain);
        if (mounted && epoch == _clipboardEpoch && local?.text != null &&
            generation == _session.connectionStatus['generation']) {
          _session.observeClipboard(local!.text!);
        }
      }
    } on PlatformException {
      if (mounted) {
        setState(() {
          _clipboardWanted = false;
          _cancelClipboard();
        });
      }
    } finally {
      _clipboardBusy = false;
    }
  }

  void _applyZoomIntent(double multiplier, Offset pinchMidpoint) {
    if (!mounted) return;
    setState(() {
      final previous = _zoomScale;
      final next = (previous * multiplier).clamp(1.0, 4.0).toDouble();
      if (next != previous) {
        // Zoom around the fingers' midpoint: the content point under the
        // anchor stays there across the step. With m the ratio actually
        // applied after clamping and d = anchor - box center, the pan offset
        // becomes o' = d*(1-m) + m*o (written with the offset on the left of
        // each "*", since Dart has no reversed multiply); d = 0 degrades to
        // a center-anchored step. The gesture controller reports the midpoint
        // in the same viewer space the transform chain offsets.
        final box = _viewerKey.currentContext?.findRenderObject();
        if (box is RenderBox && box.hasSize) {
          final d = pinchMidpoint - box.size.center(Offset.zero);
          final m = next / previous;
          _zoomPan = d * (1 - m) + _zoomPan * m;
        }
      }
      _zoomScale = next;
      _zoomPan = _boundedZoomPan(_zoomPan);
    });
  }

  /// Clamp a tentative pan offset against the viewer box for the current
  /// zoom; before any geometry is laid out nothing can be uncovered, so the
  /// offset is zero.
  Offset _boundedZoomPan(Offset pan) {
    final renderObject = _viewerKey.currentContext?.findRenderObject();
    if (renderObject is! RenderBox || !renderObject.hasSize) {
      return Offset.zero;
    }
    final clamped = clampedZoomPan(
      pan: pan,
      zoom: _zoomScale,
      boxSize: renderObject.size,
      imageSize: Size(
        (_image?.width ?? _session.width).toDouble(),
        (_image?.height ?? _session.height).toDouble(),
      ),
    );
    return clamped ?? Offset.zero;
  }

  void _glideBy(Offset fingerDelta) {
    _moveCursorBy(
      fingerDelta,
      sensitivity: TouchGestureController.touchpadSensitivity,
    );
  }

  /// Direct-mode drag: cursor deltas at the same proportional rate a press
  /// jump uses (sensitivity 1.0), the NoMachine-style zoomed-drag model
  /// where the viewport follows the cursor instead of the fingers.
  void _dragCursorBy(Offset fingerDelta) {
    _moveCursorBy(fingerDelta, sensitivity: 1.0);
  }

  void _moveCursorBy(Offset fingerDelta, {required double sensitivity}) {
    final viewer = _viewerKey.currentContext?.findRenderObject();
    final surface = _surfaceKey.currentContext?.findRenderObject();
    final image = _image;
    if (viewer is! RenderBox || !viewer.hasSize) return;
    if (surface is! RenderBox || !surface.hasSize) return;
    // Finger deltas arrive in viewer space: the pan and zoom transforms live
    // on the video subtree below the listener, so they never entered the
    // delta. Measure the painted rect here, though - the texture path paints
    // its session-sized box through the contain fit while the image path
    // paints at the image's intrinsic size, and only the transform knows
    // which. One screen pixel is then paintedWidth / zoom of the remote
    // image, so the live zoom divides exactly once.
    final painted = MatrixUtils.transformRect(
      surface.getTransformTo(viewer),
      Offset.zero & surface.size,
    );
    final scaled = normalizedCursorDelta(
      fingerDelta: fingerDelta,
      zoom: _zoomScale,
      boxSize: painted.size / _zoomScale,
      imageSize: Size(
        (image?.width ?? _session.width).toDouble(),
        (image?.height ?? _session.height).toDouble(),
      ),
      sensitivity: sensitivity,
    );
    if (scaled == null) return;
    _cursorX = (_cursorX + scaled.dx).clamp(0.0, 1.0).toDouble();
    _cursorY = (_cursorY + scaled.dy).clamp(0.0, 1.0).toDouble();
    _session.pointerMove(_cursorX, _cursorY);
    _panToFollowCursor();
  }

  /// Zoomed-viewport cursor follow, NoMachine-style: pan by the smallest
  /// shift that keeps the remote cursor inside a margin around the screen
  /// edge, so a single drag sweeps the whole desktop screen by screen. A
  /// no-op at or below 1.0, where nothing is uncovered.
  void _panToFollowCursor() {
    if (!mounted || _zoomScale <= 1.0) return;
    final surface = _surfaceKey.currentContext?.findRenderObject();
    final viewer = _viewerKey.currentContext?.findRenderObject();
    if (surface is! RenderBox ||
        !surface.hasSize ||
        viewer is! RenderBox ||
        !viewer.hasSize) {
      return;
    }
    final local = logicalPositionFromNormalized(
      normalized: Offset(_cursorX, _cursorY),
      boxSize: surface.size,
      imageSize: Size(
        (_image?.width ?? _session.width).toDouble(),
        (_image?.height ?? _session.height).toDouble(),
      ),
    );
    final onScreen = viewer.globalToLocal(surface.localToGlobal(local));
    const inset = 48.0;
    final bounds = ui.Rect.fromLTWH(
      inset,
      inset,
      (viewer.size.width - 2 * inset).clamp(0.0, double.infinity).toDouble(),
      (viewer.size.height - 2 * inset).clamp(0.0, double.infinity).toDouble(),
    );
    if (bounds.contains(onScreen)) return;
    // The pan offset sits outside the scale in the transform chain, so it
    // translates the frame 1:1 on screen: the on-screen excess maps
    // directly onto the pan shift, then clamps against the zoom range.
    final shift = Offset(
      onScreen.dx < bounds.left
          ? onScreen.dx - bounds.left
          : onScreen.dx > bounds.right
              ? onScreen.dx - bounds.right
              : 0.0,
      onScreen.dy < bounds.top
          ? onScreen.dy - bounds.top
          : onScreen.dy > bounds.bottom
              ? onScreen.dy - bounds.bottom
              : 0.0,
    );
    setState(() => _zoomPan = _boundedZoomPan(_zoomPan - shift));
  }

  void _sendKeysym(int keysym, bool pressed) {
    final sticky = _stickyModifiers;
    _session.key(keysym, pressed, _modifiers());
    if (pressed && sticky != 0 && mounted) {
      setState(() => _stickyModifiers = 0);
    }
  }

  void _tapKey(int keysym) {
    _sendKeysym(keysym, true);
    _sendKeysym(keysym, false);
  }

  void _toggleSticky(int bit) {
    setState(() => _stickyModifiers ^= bit);
  }

  void _setMode(TouchMode value) {
    setState(() => _touchMode = value);
    _touch.mode = value;
  }

  void _resetZoom() {
    setState(() {
      _zoomScale = 1.0;
      _zoomPan = Offset.zero;
    });
  }

  void _toggleKeyboard() {
    if (_keyboardActive) {
      _imeFocus.unfocus();
      if (mounted) setState(() => _keyboardActive = false);
      return;
    }
    if (mounted) setState(() => _keyboardActive = true);
    _imeFocus.requestFocus();
  }

  void _onImeChanged(String text) {
    final previous = _imeBuffer;
    // The invisible field must not grow forever. Programmatic value changes
    // do not fire onChanged, so this flush can never read as a backspace run.
    if (text.length > 400) {
      _imeBuffer = '';
      _imeController.value = const TextEditingValue(
        text: '',
        selection: TextSelection.collapsed(offset: 0),
      );
      return;
    }
    _imeBuffer = text;
    if (text.length > previous.length) {
      for (final rune in text.substring(previous.length).runes) {
        if (rune == 0x0a) {
          _tapKey(0xff0d);
          continue;
        }
        final keysym = keysymForCharacter(String.fromCharCode(rune));
        if (keysym != null) _tapKey(keysym);
      }
      return;
    }
    for (var count = previous.length - text.length; count > 0; count--) {
      _tapKey(0xff08);
    }
  }

  KeyEventResult _onImeKeys(FocusNode node, KeyEvent event) {
    final keysym = keysymForLogicalKey(event.logicalKey);
    if (keysym == null) return KeyEventResult.ignored;
    _sendKeysym(keysym, event is KeyDownEvent || event is KeyRepeatEvent);
    return KeyEventResult.handled;
  }

  void _toggleAudio() {
    final enabled = _audio['requested'] == true;
    try {
      _session.setAudio(!enabled);
      setState(() => _audio = _session.audioStatus);
    } catch (error) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('$error')));
      }
    }
  }

  Future<void> _showTimings() async {
    final texture = _texture;
    if (texture != null) {
      try {
        final stats = await texture.stats();
        if (mounted && identical(_texture, texture)) {
          _session.textureDiagnostics = {'backend': 'linux_pixel_buffer', ...stats};
        }
      } catch (_) {
        // Keep the most recent successful native snapshot during teardown.
      }
    }
    if (!mounted) return;
    final report = {
      ..._session.diagnostics(),
      'viewer_elapsed_ms': _viewerClock.elapsedMilliseconds,
    };
    if (Platform.environment['FOSS_RDP_FLUTTER_TIMING_LOG'] == '1') {
      stdout.writeln('FRDP_FLUTTER_VIEWER_TIMING ${jsonEncode(report)}');
    }
    final snapshot = const JsonEncoder.withIndent('  ').convert(report);
    showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Client timing'),
        content: SizedBox(
          width: 600,
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text(
                  'Client-local observations, not input-to-photon latency. Flutter timings cover app frames reported while the viewer is active, not individually matched video frames.',
                ),
                const SizedBox(height: 16),
                SelectableText(snapshot),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  /// Map a global pointer position into surface-local logical pixels plus the
  /// clamped normalized remote point; null when no surface is painted yet.
  (Offset, Offset?)? _surfaceMap(
    PointerEvent event, {
    required bool clampOutside,
  }) {
    final renderObject = _surfaceKey.currentContext?.findRenderObject();
    final image = _image;
    if (renderObject is! RenderBox || !renderObject.hasSize || (image == null && _texture == null)) {
      return null;
    }
    final logical = renderObject.globalToLocal(event.position);
    final position = normalizedImagePosition(
      localPosition: logical,
      boxSize: renderObject.size,
      imageSize: Size((image?.width ?? _session.width).toDouble(), (image?.height ?? _session.height).toDouble()),
      clampOutside: clampOutside,
    );
    return (logical, position);
  }

  /// Finger position in the viewer's own logical space. The pan and zoom
  /// transforms sit below the listener on the video subtree, so this point is
  /// stable while the viewport moves: good for gesture deltas, slop, and tap
  /// distance, which must not feed a pan back into the cursor.
  Offset _viewerLocal(PointerEvent event) {
    final viewer = _viewerKey.currentContext?.findRenderObject();
    if (viewer is RenderBox && viewer.hasSize) {
      return viewer.globalToLocal(event.position);
    }
    return event.localPosition;
  }

  bool _sendPointer(PointerEvent event) {
    // Touch is owned by the gesture controller; anything reaching here is
    // mouse, stylus or trackpad.
    if (event.kind == PointerDeviceKind.touch) return false;
    final map = _surfaceMap(event, clampOutside: _heldButtons != 0);
    final position = map?.$2;
    if (position == null) return false;
    _session.pointerMove(position.dx, position.dy);
    return true;
  }

  void _onPointerDown(PointerDownEvent event) {
    if (event.kind == PointerDeviceKind.touch) {
      final map = _surfaceMap(event, clampOutside: true);
      if (map != null && map.$2 != null) {
        _touch.pointerDown(
          event.pointer,
          logical: _viewerLocal(event),
          normalized: map.$2!,
          at: event.timeStamp,
        );
      }
      return;
    }
    if (!_sendPointer(event)) return;
    const mask = kPrimaryButton | kSecondaryButton | kTertiaryButton;
    final pressed = event.buttons & mask;
    final newlyPressed = pressed & ~_heldButtons;
    _heldButtons = pressed;
    for (final button in pointerButtonsForMask(newlyPressed)) {
      _session.pointerButton(button, true);
    }
  }

  void _onPointerUp(PointerUpEvent event) {
    if (event.kind == PointerDeviceKind.touch) {
      _touch.pointerUp(event.pointer, at: event.timeStamp);
      return;
    }
    _sendPointer(event);
    // Up events report the buttons that are still held (usually none), so
    // anything we pressed that is no longer set has been released.
    final stillHeld = event.buttons & _heldButtons;
    final released = _heldButtons & ~stillHeld;
    _heldButtons = stillHeld;
    for (final button in pointerButtonsForMask(released)) {
      _session.pointerButton(button, false);
    }
  }

  void _onPointerCancel(PointerCancelEvent event) {
    if (event.kind == PointerDeviceKind.touch) {
      _touch.pointerCancel(event.pointer);
      return;
    }
    for (final button in pointerButtonsForMask(_heldButtons)) {
      _session.pointerButton(button, false);
    }
    _heldButtons = 0;
  }

  void _onPointerMove(PointerMoveEvent event) {
    if (event.kind == PointerDeviceKind.touch) {
      final map = _surfaceMap(event, clampOutside: true);
      if (map != null) {
        _touch.pointerMove(
          event.pointer,
          logical: _viewerLocal(event),
          normalized: map.$2,
        );
      }
      return;
    }
    _sendPointer(event);
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    final keysym = keysymForLogicalKey(event.logicalKey);
    if (keysym == null) return KeyEventResult.ignored;
    final modifiers = _modifiers();
    final pressed = event is KeyDownEvent || event is KeyRepeatEvent;
    _session.key(keysym, pressed, modifiers);
    return KeyEventResult.handled;
  }

  int _modifiers() {
    final keyboard = HardwareKeyboard.instance;
    final held = (keyboard.isShiftPressed ? 1 : 0) |
        (keyboard.isControlPressed ? 2 : 0) |
        (keyboard.isAltPressed ? 4 : 0) |
        (keyboard.isMetaPressed ? 8 : 0);
    return held | _stickyModifiers;
  }

  void _disconnect() {
    _timer?.cancel();
    _session.disconnect();
    if (mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Focus(
      autofocus: true,
      onKeyEvent: _onKey,
      child: Scaffold(
        appBar: AppBar(
          title: Text(
            '${_session.width} × ${_session.height}'
            '${_connection['state'] == 'reconnecting' ? ' — Reconnecting…' : ''}',
          ),
          actions: [
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Center(
                child: Text(
                  '$_frames frames',
                  style: Theme.of(context).textTheme.labelMedium,
                ),
              ),
            ),
            if (Platform.isIOS && (_session.clipboardFlags & 1) != 0)
              IconButton(
                tooltip: 'Send clipboard to remote',
                onPressed: () => unawaited(_sendMobileClipboard()),
                icon: const Icon(Icons.upload),
              ),
            if ((_session.clipboardFlags & 1) != 0)
              IconButton(
                tooltip: _clipboardWanted
                    ? 'Disable clipboard sharing'
                    : 'Enable clipboard sharing',
                onPressed: _toggleClipboard,
                icon: Icon(
                  _clipboardWanted ? Icons.content_paste : Icons.content_copy,
                ),
              ),
            if (_audio['available'] == true)
              IconButton(
                tooltip: _audio['error'] != null
                    ? 'Audio error: ${_audio['error']}'
                    : _audio['requested'] == true
                    ? 'Mute remote audio'
                    : 'Play remote audio',
                onPressed: _toggleAudio,
                icon: Icon(
                  _audio['error'] != null
                      ? Icons.volume_off
                      : _audio['playing'] == true
                      ? Icons.volume_up
                      : Icons.volume_mute,
                ),
              ),
            IconButton(
              tooltip: 'Client timing',
              onPressed: _showTimings,
              icon: const Icon(Icons.query_stats),
            ),
            IconButton(
              tooltip: 'Disconnect',
              onPressed: _disconnect,
              icon: const Icon(Icons.link_off_rounded),
            ),
          ],
        ),
        body: Stack(
          children: [
            RemoteScrollRegion(
              generation: _connection['generation'],
              acceptPosition: _sendPointer,
              sendWheel: (delta) => _session.wheel(delta.dx, delta.dy),
              child: Listener(
                behavior: HitTestBehavior.opaque,
                onPointerHover: _sendPointer,
                onPointerMove: _onPointerMove,
                onPointerDown: _onPointerDown,
                onPointerUp: _onPointerUp,
                onPointerCancel: _onPointerCancel,
                child: ColoredBox(
                  key: _viewerKey,
                  color: Colors.black,
                  child: ClipRect(
                    // ClipRect sits OUTSIDE Center so the clip box is the
                    // whole viewer area; the scaled surface paints beyond the
                    // letterboxed child and must be cut at the screen edge.
                    child: Center(
                      child: _error != null
                          ? Padding(
                              padding: const EdgeInsets.all(24),
                              child: Text(
                                _error!,
                                textAlign: TextAlign.center,
                                style: TextStyle(color: colors.error),
                              ),
                            )
                          : Transform.translate(
                              offset: _zoomPan,
                              child: Transform.scale(
                                scale: _zoomScale,
                                // No RepaintBoundary here: it would cache the
                                // video at letterbox scale and the zoom
                                // transform would then resample that cache a
                                // second time with a drifting subpixel phase
                                // while panning - the reported shimmer. A
                                // direct paint resamples the frame once.
                                child: _zoomedSurface(),
                              ),
                            ),
                    ),
                  ),
                ),
              ),
            ),
            if (_showControls) ..._touchOverlay(),
          ],
        ),
      ),
    );
  }

  Widget _zoomedSurface() {
    if (_texture != null && _frames > 0) {
      return RepaintBoundary(
        key: widget.captureKey,
        child: FittedBox(fit: BoxFit.contain, child: SizedBox(
          key: _surfaceKey,
          width: _session.width.toDouble(), height: _session.height.toDouble(),
          child: Texture(textureId: _texture!.id),
        )),
      );
    }
    if (_image == null) {
      return const Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          CircularProgressIndicator(),
          SizedBox(height: 16),
          Text('Waiting for the first frame…'),
        ],
      );
    }
    return RawImage(
      key: _surfaceKey,
      image: _image,
      fit: BoxFit.contain,
      // Mipmapped sampling for the wide letterbox decimation; bilinear-only
      // (low) aliases text and fine detail on every frame.
      filterQuality: ui.FilterQuality.medium,
    );
  }

  List<Widget> _touchOverlay() {
    return [
      Positioned(
        left: 10,
        bottom: 64,
        child: IgnorePointer(
          child: Opacity(
            opacity: 0,
            child: Focus(
              onKeyEvent: _onImeKeys,
              child: SizedBox(
                width: 48,
                child: TextField(
                  controller: _imeController,
                  focusNode: _imeFocus,
                  keyboardType: TextInputType.multiline,
                  maxLines: null,
                  textInputAction: TextInputAction.newline,
                  enableSuggestions: false,
                  autocorrect: false,
                  onChanged: _onImeChanged,
                  decoration: const InputDecoration.collapsed(hintText: ''),
                  style: const TextStyle(fontSize: 8, color: Colors.transparent),
                ),
              ),
            ),
          ),
        ),
      ),
      Positioned(
        left: 0,
        right: 0,
        bottom: 0,
        child: ViewerTouchToolbar(
          mode: _touchMode,
          onMode: _setMode,
          stickyModifiers: _stickyModifiers,
          onSticky: _toggleSticky,
          onQuickKey: (id) => _tapKey(id == 'escape' ? 0xff1b : 0xff09),
          keyboardActive: _keyboardActive,
          onKeyboard: _toggleKeyboard,
          zoomScale: _zoomScale,
          onResetZoom: _resetZoom,
        ),
      ),
    ];
  }
}
