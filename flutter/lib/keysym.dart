import 'package:flutter/services.dart';

// Flutter key IDs are not X11 values or USB HID usages; use named keys.
final _specialKeys = <LogicalKeyboardKey, int>{
  LogicalKeyboardKey.enter: 0xff0d,
  LogicalKeyboardKey.tab: 0xff09,
  LogicalKeyboardKey.backspace: 0xff08,
  LogicalKeyboardKey.escape: 0xff1b,
  LogicalKeyboardKey.delete: 0xffff,
  LogicalKeyboardKey.insert: 0xff63,
  LogicalKeyboardKey.arrowUp: 0xff52,
  LogicalKeyboardKey.arrowLeft: 0xff51,
  LogicalKeyboardKey.arrowRight: 0xff53,
  LogicalKeyboardKey.arrowDown: 0xff54,
  LogicalKeyboardKey.home: 0xff50,
  LogicalKeyboardKey.end: 0xff57,
  LogicalKeyboardKey.pageUp: 0xff55,
  LogicalKeyboardKey.pageDown: 0xff56,
  LogicalKeyboardKey.space: 0x20,
  LogicalKeyboardKey.shiftLeft: 0xffe1,
  LogicalKeyboardKey.shiftRight: 0xffe2,
  LogicalKeyboardKey.controlLeft: 0xffe3,
  LogicalKeyboardKey.controlRight: 0xffe4,
  LogicalKeyboardKey.altLeft: 0xffe9,
  LogicalKeyboardKey.altRight: 0xffea,
  LogicalKeyboardKey.metaLeft: 0xffeb,
  LogicalKeyboardKey.metaRight: 0xffec,
  LogicalKeyboardKey.capsLock: 0xffe5,
  LogicalKeyboardKey.numLock: 0xff7f,
  LogicalKeyboardKey.scrollLock: 0xff14,
  LogicalKeyboardKey.f1: 0xffbe,
  LogicalKeyboardKey.f2: 0xffbf,
  LogicalKeyboardKey.f3: 0xffc0,
  LogicalKeyboardKey.f4: 0xffc1,
  LogicalKeyboardKey.f5: 0xffc2,
  LogicalKeyboardKey.f6: 0xffc3,
  LogicalKeyboardKey.f7: 0xffc4,
  LogicalKeyboardKey.f8: 0xffc5,
  LogicalKeyboardKey.f9: 0xffc6,
  LogicalKeyboardKey.f10: 0xffc7,
  LogicalKeyboardKey.f11: 0xffc8,
  LogicalKeyboardKey.f12: 0xffc9,
  LogicalKeyboardKey.f13: 0xffca,
  LogicalKeyboardKey.f14: 0xffcb,
  LogicalKeyboardKey.f15: 0xffcc,
  LogicalKeyboardKey.contextMenu: 0xff67,
  LogicalKeyboardKey.pause: 0xff13,
  LogicalKeyboardKey.numpad0: 0xffb0,
  LogicalKeyboardKey.numpad1: 0xffb1,
  LogicalKeyboardKey.numpad2: 0xffb2,
  LogicalKeyboardKey.numpad3: 0xffb3,
  LogicalKeyboardKey.numpad4: 0xffb4,
  LogicalKeyboardKey.numpad5: 0xffb5,
  LogicalKeyboardKey.numpad6: 0xffb6,
  LogicalKeyboardKey.numpad7: 0xffb7,
  LogicalKeyboardKey.numpad8: 0xffb8,
  LogicalKeyboardKey.numpad9: 0xffb9,
  LogicalKeyboardKey.numpadDecimal: 0xffae,
  LogicalKeyboardKey.numpadDivide: 0xffaf,
  LogicalKeyboardKey.numpadMultiply: 0xffaa,
  LogicalKeyboardKey.numpadSubtract: 0xffad,
  LogicalKeyboardKey.numpadAdd: 0xffab,
  LogicalKeyboardKey.numpadEnter: 0xff8d,
};

/// Convert a Flutter logical key to the X11 keysym used by the wire protocol.
int? keysymForLogicalKey(LogicalKeyboardKey key) {
  final mapped = _specialKeys[key];
  if (mapped != null) return mapped;
  final label = key.keyLabel;
  if (label.length == 1 &&
      label.codeUnitAt(0) >= 0x20 &&
      label.codeUnitAt(0) < 0x7f) {
    final code = label.codeUnitAt(0);
    // Canonical unshifted symbols, matching the Rust viewer. Shift travels
    // separately in the modifier mask.
    return code >= 0x41 && code <= 0x5a ? code + 0x20 : code;
  }
  return null;
}

/// Keysym for a character already composed by a soft IME. Unlike
/// [keysymForLogicalKey], case is preserved: IME text arrives already
/// shifted, with no separate Shift event to fold into the modifier nibble.
int? keysymForCharacter(String character) {
  if (character.runes.length != 1) return null;
  final code = character.runes.first;
  if (code < 0x20 || code == 0x7f) return null;
  if (code < 0x7f) return code;
  if (code <= 0xff) return code;
  return 0x01000000 | code;
}
