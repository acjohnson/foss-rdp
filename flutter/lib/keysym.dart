import 'package:flutter/services.dart';

/// Convert Flutter logical keys to the X11 keysyms used by the wire protocol.
/// Use Flutter's named constants rather than assuming its numeric key IDs are
/// X11 values or USB HID usages; they are neither.
int? keysymForLogicalKey(LogicalKeyboardKey key) {
  const special = <LogicalKeyboardKey, int>{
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
  final mapped = special[key];
  if (mapped != null) return mapped;
  final label = key.keyLabel;
  if (label.length == 1 && label.codeUnitAt(0) >= 0x20 && label.codeUnitAt(0) < 0x7f) {
    return label.codeUnitAt(0);
  }
  return null;
}
