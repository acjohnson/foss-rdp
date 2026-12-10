import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:foss_rdp_client/pointer_buttons.dart';

void main() {
  test('maps Flutter buttons to protocol left, middle, right order', () {
    expect(pointerButtonsForMask(0), isEmpty);
    expect(pointerButtonsForMask(kPrimaryButton), [1]);
    expect(pointerButtonsForMask(kTertiaryButton), [2]);
    expect(pointerButtonsForMask(kSecondaryButton), [3]);
    expect(
      pointerButtonsForMask(kPrimaryButton | kSecondaryButton | kTertiaryButton),
      [1, 2, 3],
    );
  });
}
