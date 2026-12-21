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
import 'video_backend.dart';

const buildVersion = String.fromEnvironment(
  'FOSS_RDP_BUILD_VERSION',
  defaultValue: 'development (unversioned)',
);

void main() => runApp(const FossRdpApp());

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
  const ConnectPage({super.key});

  @override
  State<ConnectPage> createState() => _ConnectPageState();
}

class _ConnectPageState extends State<ConnectPage> {
  final _formKey = GlobalKey<FormState>();
  final _hostController = TextEditingController(text: '192.168.1.10');
  final _portController = TextEditingController(text: '4891');
  bool _connecting = false;
  String? _error;

  @override
  void dispose() {
    _hostController.dispose();
    _portController.dispose();
    super.dispose();
  }

  Future<void> _connect() async {
    if (_connecting || !(_formKey.currentState?.validate() ?? false)) return;
    setState(() {
      _connecting = true;
      _error = null;
    });
    try {
      final session = await NativeSession.connect(
        host: _hostController.text.trim(),
        port: int.parse(_portController.text.trim()),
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
    super.key,
  });

  final bool? useNativeTexture;
  final GlobalKey? captureKey;

  final NativeSession session;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> with WidgetsBindingObserver {
  final _surfaceKey = GlobalKey();
  Timer? _timer;
  Timer? _audioTimer;
  Timer? _clipboardTimer;
  bool _clipboardRequested = false;
  bool _clipboardBusy = false;
  int _clipboardEpoch = 0;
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
        _cancelClipboard();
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
          setState(() {
            _image?.dispose();
            _image = image;
            _frames++;
          });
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
    if (state != AppLifecycleState.resumed && _clipboardRequested && mounted) {
      setState(_cancelClipboard);
    }
  }

  void _cancelClipboard() {
    if (!_clipboardRequested) return;
    _clipboardEpoch++;
    _clipboardRequested = false;
    _session.setClipboard(false);
  }

  void _toggleClipboard() {
    if (_clipboardRequested) {
      setState(_cancelClipboard);
    } else if (_session.setClipboard(true)) {
      setState(() {
        _clipboardEpoch++;
        _clipboardRequested = true;
      });
    }
  }

  Future<void> _syncClipboard() async {
    if (!_clipboardRequested || _clipboardBusy ||
        (_session.clipboardFlags & 2) == 0 ||
        WidgetsBinding.instance.lifecycleState != AppLifecycleState.resumed) {
      return;
    }
    _clipboardBusy = true;
    final epoch = _clipboardEpoch;
    final generation = _session.connectionStatus['generation'];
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
      if (mounted) setState(_cancelClipboard);
    } finally {
      _clipboardBusy = false;
    }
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

  bool _sendPointer(PointerEvent event) {
    final renderObject = _surfaceKey.currentContext?.findRenderObject();
    final image = _image;
    if (renderObject is! RenderBox || !renderObject.hasSize || (image == null && _texture == null)) {
      return false;
    }
    final position = normalizedImagePosition(
      localPosition: renderObject.globalToLocal(event.position),
      boxSize: renderObject.size,
      imageSize: Size((image?.width ?? _session.width).toDouble(), (image?.height ?? _session.height).toDouble()),
      clampOutside: _heldButtons != 0,
    );
    if (position == null) return false;
    _session.pointerMove(position.dx, position.dy);
    return true;
  }

  void _onPointerDown(PointerDownEvent event) {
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
    for (final button in pointerButtonsForMask(_heldButtons)) {
      _session.pointerButton(button, false);
    }
    _heldButtons = 0;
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
    return (keyboard.isShiftPressed ? 1 : 0) |
        (keyboard.isControlPressed ? 2 : 0) |
        (keyboard.isAltPressed ? 4 : 0) |
        (keyboard.isMetaPressed ? 8 : 0);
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
            if ((_session.clipboardFlags & 1) != 0)
              IconButton(
                tooltip: _clipboardRequested
                    ? 'Disable clipboard sharing'
                    : 'Enable clipboard sharing for this session',
                onPressed: _toggleClipboard,
                icon: Icon(
                  _clipboardRequested ? Icons.content_paste : Icons.content_copy,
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
        body: RemoteScrollRegion(
          generation: _connection['generation'],
          acceptPosition: _sendPointer,
          sendWheel: (delta) => _session.wheel(delta.dx, delta.dy),
          child: Listener(
            behavior: HitTestBehavior.opaque,
            onPointerHover: _sendPointer,
            onPointerMove: _sendPointer,
            onPointerDown: _onPointerDown,
            onPointerUp: _onPointerUp,
            onPointerCancel: _onPointerCancel,
            child: ColoredBox(
              color: Colors.black,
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
                    : _texture != null && _frames > 0
                    ? RepaintBoundary(
                        key: widget.captureKey,
                        child: FittedBox(fit: BoxFit.contain, child: SizedBox(
                          key: _surfaceKey,
                          width: _session.width.toDouble(), height: _session.height.toDouble(),
                          child: Texture(textureId: _texture!.id),
                        )),
                      )
                    : _image == null
                    ? const Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          CircularProgressIndicator(),
                          SizedBox(height: 16),
                          Text('Waiting for the first frame…'),
                        ],
                      )
                    : RawImage(
                        key: _surfaceKey,
                        image: _image,
                        fit: BoxFit.contain,
                      ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
