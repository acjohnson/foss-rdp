import 'package:flutter/gestures.dart';

/// Translate Flutter button flags to the first three protocol button numbers.
/// The wire convention is 1 = left, 2 = middle, 3 = right (X11 order),
/// whereas Flutter's secondary and tertiary flags represent right and middle.
List<int> pointerButtonsForMask(int mask) => [
      if ((mask & kPrimaryButton) != 0) 1,
      if ((mask & kTertiaryButton) != 0) 2,
      if ((mask & kSecondaryButton) != 0) 3,
    ];
