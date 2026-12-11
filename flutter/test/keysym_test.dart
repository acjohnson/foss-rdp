import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/keysym.dart';

void main() {
  test('maps Flutter navigation keys to X11 keysyms', () {
    expect(keysymForLogicalKey(LogicalKeyboardKey.arrowUp), 0xff52);
    expect(keysymForLogicalKey(LogicalKeyboardKey.arrowDown), 0xff54);
    expect(keysymForLogicalKey(LogicalKeyboardKey.arrowLeft), 0xff51);
    expect(keysymForLogicalKey(LogicalKeyboardKey.arrowRight), 0xff53);
    expect(keysymForLogicalKey(LogicalKeyboardKey.tab), 0xff09);
    expect(keysymForLogicalKey(LogicalKeyboardKey.home), 0xff50);
    expect(keysymForLogicalKey(LogicalKeyboardKey.pageDown), 0xff56);
  });

  test('maps each physical modifier, function and numpad key', () {
    expect(keysymForLogicalKey(LogicalKeyboardKey.shiftLeft), 0xffe1);
    expect(keysymForLogicalKey(LogicalKeyboardKey.shiftRight), 0xffe2);
    expect(keysymForLogicalKey(LogicalKeyboardKey.controlLeft), 0xffe3);
    expect(keysymForLogicalKey(LogicalKeyboardKey.altRight), 0xffea);
    expect(keysymForLogicalKey(LogicalKeyboardKey.metaRight), 0xffec);
    expect(keysymForLogicalKey(LogicalKeyboardKey.f12), 0xffc9);
    expect(keysymForLogicalKey(LogicalKeyboardKey.numpad5), 0xffb5);
  });

  test('passes basic printable keys and ignores unmapped special keys', () {
    expect(keysymForLogicalKey(LogicalKeyboardKey.keyA), 0x61);
    expect(keysymForLogicalKey(LogicalKeyboardKey.space), 0x20);
    expect(keysymForLogicalKey(LogicalKeyboardKey.audioVolumeUp), isNull);
  });
}
