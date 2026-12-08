import 'package:material_ui/material_ui.dart';

void main() => runApp(const FossRdpApp());

/// foss-rdp Flutter client.
///
/// Scaffold stage: the connection UI is in place; the Rust core is loaded
/// through `dart:ffi` once the session API lands in `crates/ffi` (M3, see
/// ARCHITECTURE.md §9). All five platforms (Windows, Linux, macOS, Android,
/// iOS) share this single UI codebase.
class FossRdpApp extends StatelessWidget {
  const FossRdpApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'foss-rdp',
      theme: ThemeData(
        colorSchemeSeed: Colors.indigo,
        useMaterial3: true,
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
  final _hostController = TextEditingController(text: '192.168.1.10');
  final _portController = TextEditingController(text: '4891');
  String _status = 'Not connected';

  @override
  void dispose() {
    _hostController.dispose();
    _portController.dispose();
    super.dispose();
  }

  void _connect() {
    // TODO(M3): load the Rust core via dart:ffi and start a session:
    //
    //   final lib = DynamicLibrary.open(switch (Platform.operatingSystem) {
    //     'windows' => 'foss_rdp_ffi.dll',
    //     'macos' => 'libfoss_rdp_ffi.dylib',
    //     _ => 'libfoss_rdp_ffi.so',
    //   });
    //   final ping = lib.lookupFunction<
    //       Int32 Function(Pointer<Utf8>, Uint16, Pointer<Pointer<Utf8>>),
    //       int Function(Pointer<Utf8>, int, Pointer<Pointer<Utf8>>)>('frdp_ping');
    //
    // For now, report the target instead of connecting.
    setState(() {
      _status =
          'Core library not wired yet — target ${_hostController.text}:${_portController.text}';
    });
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('foss-rdp')),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                TextField(
                  controller: _hostController,
                  decoration: const InputDecoration(
                    labelText: 'Server host',
                    border: OutlineInputBorder(),
                  ),
                ),
                const SizedBox(height: 16),
                TextField(
                  controller: _portController,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    labelText: 'Port',
                    border: OutlineInputBorder(),
                  ),
                ),
                const SizedBox(height: 24),
                FilledButton(
                  onPressed: _connect,
                  child: const Text('Connect'),
                ),
                const SizedBox(height: 24),
                Text(
                  _status,
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
