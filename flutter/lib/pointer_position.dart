import 'package:flutter/painting.dart';

/// Normalize logical-pixel coordinates against the actual BoxFit.contain paint
/// rect, not the surrounding viewer/letterbox. Device pixel ratio cancels out:
/// the source dimensions determine aspect ratio, not a physical-pixel offset.
Offset? normalizedImagePosition({
  required Offset localPosition,
  required Size boxSize,
  required Size imageSize,
  bool clampOutside = false,
}) {
  if (!localPosition.dx.isFinite ||
      !localPosition.dy.isFinite ||
      !boxSize.width.isFinite ||
      !boxSize.height.isFinite ||
      !imageSize.width.isFinite ||
      !imageSize.height.isFinite ||
      boxSize.width <= 0 ||
      boxSize.height <= 0 ||
      imageSize.width <= 0 ||
      imageSize.height <= 0) {
    return null;
  }
  final fitted = applyBoxFit(BoxFit.contain, imageSize, boxSize);
  final rect = Alignment.center.inscribe(
    fitted.destination,
    Offset.zero & boxSize,
  );
  final x = (localPosition.dx - rect.left) / rect.width;
  final y = (localPosition.dy - rect.top) / rect.height;
  if (!clampOutside && (x < 0 || x > 1 || y < 0 || y > 1)) {
    return null;
  }
  return Offset(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
}

/// Normalized units for one logical pixel of finger travel inside the
/// BoxFit.contain paint rect: the touchpad-glide conversion factor. Only the
/// rect SIZE matters here, not its position within the letterbox.
Offset? normalizedDeltaPerLogicalPixel({
  required Size boxSize,
  required Size imageSize,
}) {
  if (!boxSize.width.isFinite ||
      !boxSize.height.isFinite ||
      !imageSize.width.isFinite ||
      !imageSize.height.isFinite ||
      boxSize.width <= 0 ||
      boxSize.height <= 0 ||
      imageSize.width <= 0 ||
      imageSize.height <= 0) {
    return null;
  }
  final fitted = applyBoxFit(BoxFit.contain, imageSize, boxSize);
  if (fitted.destination.width <= 0 || fitted.destination.height <= 0) {
    return null;
  }
  return Offset(1 / fitted.destination.width, 1 / fitted.destination.height);
}
