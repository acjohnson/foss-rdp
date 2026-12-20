import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/keysym.dart';

void main() {
  test('IME characters map preserving composed case', () {
    expect(keysymForCharacter('x'), 0x78);
    expect(keysymForCharacter('X'), 0x58);
    expect(keysymForCharacter('9'), 0x39);
    expect(keysymForCharacter(' '), 0x20);
    expect(keysymForCharacter('!'), 0x21);
    expect(keysymForCharacter('é'), 0xe9);
    expect(keysymForCharacter('λ'), 0x01000000 | 0x3bb);
    expect(keysymForCharacter('\n'), isNull);
    expect(keysymForCharacter(''), isNull);
  });
}
