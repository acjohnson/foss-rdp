import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'native_client.dart';

void main() => runApp(const FossRdpApp());

class FossRdpApp extends StatelessWidget {
  const FossRdpApp({super.key});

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
      home: const ConnectPage(),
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
        MaterialPageRoute<void>(
          builder: (_) => ViewerPage(session: session),
        ),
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
                      style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                            fontWeight: FontWeight.w700,
                          ),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      'Enter the address of a foss-rdp server on your local network.',
                      style: Theme.of(context).textTheme.bodyLarge?.copyWith(
                            color: colors.onSurfaceVariant,
                          ),
                    ),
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
                      validator: (value) => value == null || value.trim().isEmpty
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
                      'Private, direct connections over your LAN',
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
  const ViewerPage({required this.session, super.key});

  final NativeSession session;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> {
  final _surfaceKey = GlobalKey();
  Timer? _timer;
  ui.Image? _image;
  bool _decoding = false;
  String? _error;
  int _frames = 0;
  int _heldButtons = 0;

  NativeSession get _session => widget.session;

  @override
  void initState() {
    super.initState();
    final interval =
        (1000 ~/ _session.fps.clamp(1, 60)).clamp(16, 1000).toInt();
    _timer = Timer.periodic(Duration(milliseconds: interval), (_) => _poll());
  }

  @override
  void dispose() {
    _timer?.cancel();
    _image?.dispose();
    _session.disconnect();
    super.dispose();
  }

  void _poll() {
    if (_decoding || _error != null) return;
    try {
      NativeVideoFrame? newest;
      NativeVideoFrame? next;
      do {
        next = _session.pollFrame();
        if (next != null) newest = next;
      } while (next != null);
      if (newest == null) return;
      final frame = newest;
      _decoding = true;
      ui.decodeImageFromPixels(
        frame.rgba,
        frame.width,
        frame.height,
        ui.PixelFormat.rgba8888,
        (image) {
          _decoding = false;
          if (!mounted) {
            image.dispose();
            return;
          }
          setState(() {
            _image?.dispose();
            _image = image;
            _frames++;
          });
        },
        rowBytes: frame.stride,
      );
    } catch (error) {
      setState(() => _error = error.toString().replaceFirst('Bad state: ', ''));
    }
  }

  void _sendPointer(PointerEvent event) {
    final renderObject = _surfaceKey.currentContext?.findRenderObject();
    if (renderObject is! RenderBox || !renderObject.hasSize) return;
    final local = renderObject.globalToLocal(event.position);
    _session.pointerMove(
      (local.dx / renderObject.size.width).clamp(0.0, 1.0),
      (local.dy / renderObject.size.height).clamp(0.0, 1.0),
    );
  }

  void _onPointerDown(PointerDownEvent event) {
    _sendPointer(event);
    const mask = kPrimaryButton | kSecondaryButton | kTertiaryButton;
    final pressed = event.buttons & mask;
    final newlyPressed = pressed & ~_heldButtons;
    _heldButtons = pressed;
    if ((newlyPressed & kPrimaryButton) != 0) _session.pointerButton(1, true);
    if ((newlyPressed & kSecondaryButton) != 0) _session.pointerButton(2, true);
    if ((newlyPressed & kTertiaryButton) != 0) _session.pointerButton(3, true);
  }

  void _onPointerUp(PointerUpEvent event) {
    _sendPointer(event);
    // Up events report the buttons that are still held (usually none), so
    // anything we pressed that is no longer set has been released.
    final stillHeld = event.buttons & _heldButtons;
    final released = _heldButtons & ~stillHeld;
    _heldButtons = stillHeld;
    if ((released & kPrimaryButton) != 0) _session.pointerButton(1, false);
    if ((released & kSecondaryButton) != 0) _session.pointerButton(2, false);
    if ((released & kTertiaryButton) != 0) _session.pointerButton(3, false);
  }

  void _onPointerSignal(PointerSignalEvent event) {
    if (event is PointerScrollEvent) {
      _session.wheel(event.scrollDelta.dx, event.scrollDelta.dy);
    }
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    final keysym = _keysym(event.logicalKey);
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

  int? _keysym(LogicalKeyboardKey key) {
    const special = <int, int>{
      0x10000000d: 0xff0d, // Enter
      0x10000000c: 0xff09, // Tab
      0x100000008: 0xff08, // Backspace
      0x10000001b: 0xff1b, // Escape
      0x10000007f: 0xffff, // Delete
      0x100000052: 0xff52, // Up
      0x100000051: 0xff51, // Left
      0x100000053: 0xff53, // Right
      0x100000054: 0xff54, // Down
      0x100000050: 0xff50, // Home
      0x100000057: 0xff57, // End
      0x100000055: 0xff55, // Page Up
      0x100000056: 0xff56, // Page Down
      0x100000020: 0x20, // Space
      0x1000000e1: 0xffe1, // Left Shift
      0x1000000e5: 0xffe2, // Right Shift
      0x1000000e0: 0xffe3, // Left Control
      0x1000000e4: 0xffe4, // Right Control
      0x1000000e2: 0xffe9, // Left Alt
      0x1000000e6: 0xffea, // Right Alt
      0x1000000e3: 0xffeb, // Left Meta
      0x1000000e7: 0xffec, // Right Meta
    };
    final specialKey = special[key.keyId];
    if (specialKey != null) return specialKey;
    final label = key.keyLabel;
    if (label.length == 1 && label.codeUnitAt(0) < 128) {
      return label.codeUnitAt(0);
    }
    return null;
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
          title: Text('${_session.width} × ${_session.height}'),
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
            IconButton(
              tooltip: 'Disconnect',
              onPressed: _disconnect,
              icon: const Icon(Icons.link_off_rounded),
            ),
          ],
        ),
        body: Listener(
          key: _surfaceKey,
          behavior: HitTestBehavior.opaque,
          onPointerHover: _sendPointer,
          onPointerMove: _sendPointer,
          onPointerDown: _onPointerDown,
          onPointerUp: _onPointerUp,
          onPointerSignal: _onPointerSignal,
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
                  : _image == null
                      ? const Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            CircularProgressIndicator(),
                            SizedBox(height: 16),
                            Text('Waiting for the first frame…'),
                          ],
                        )
                      : RawImage(image: _image, fit: BoxFit.contain),
            ),
          ),
        ),
      ),
    );
  }
}
