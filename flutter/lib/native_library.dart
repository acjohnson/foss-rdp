import 'dart:ffi' as ffi;
import 'dart:io';

/// Load the Rust bridge from the desktop bundle, regardless of the working
/// directory. Android uses the system's APK library loader; iOS links it in.
ffi.DynamicLibrary openNativeLibrary({String? executablePath}) {
  if (Platform.isIOS) return ffi.DynamicLibrary.process();
  if (Platform.isAndroid) return ffi.DynamicLibrary.open('libfoss_rdp_ffi.so');

  final executable = File(executablePath ?? Platform.resolvedExecutable);
  final directory = executable.parent.path;
  final sep = Platform.pathSeparator;
  if (Platform.isWindows) {
    return ffi.DynamicLibrary.open('$directory${sep}foss_rdp_ffi.dll');
  }
  if (Platform.isMacOS) {
    return ffi.DynamicLibrary.open(
      '$directory${sep}..${sep}Frameworks${sep}libfoss_rdp_ffi.dylib',
    );
  }
  return ffi.DynamicLibrary.open('$directory${sep}lib${sep}libfoss_rdp_ffi.so');
}
