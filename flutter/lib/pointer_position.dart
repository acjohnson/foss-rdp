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

/// The inverse of [normalizedImagePosition]: the box-local logical pixel at
/// which the image fraction [normalized] paints under BoxFit.contain. Only
/// the paint rect matters; the letterbox margins cancel out symmetrically.
Offset logicalPositionFromNormalized({
  required Offset normalized,
  required Size boxSize,
  required Size imageSize,
}) {
  final fitted = applyBoxFit(BoxFit.contain, imageSize, boxSize);
  final rect = Alignment.center.inscribe(
    fitted.destination,
    Offset.zero & boxSize,
  );
  return Offset(
    rect.left + normalized.dx * rect.width,
    rect.top + normalized.dy * rect.height,
  );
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

/// Clamp the pan offset of a viewport that shows an [imageSize] BoxFit.contain
/// paint rect scaled by [zoom] around its center inside a [boxSize] viewer.
/// Each axis stops at the slide that would uncover the viewer edge on that
/// side, and is zero while the axis is still letterboxed at this zoom, so
/// panning can never pull empty space into view. Returns null for invalid
/// geometry.
Offset? clampedZoomPan({
  required Offset pan,
  required double zoom,
  required Size boxSize,
  required Size imageSize,
}) {
  if (!pan.dx.isFinite ||
      !pan.dy.isFinite ||
      !zoom.isFinite ||
      !boxSize.width.isFinite ||
      !boxSize.height.isFinite ||
      !imageSize.width.isFinite ||
      !imageSize.height.isFinite ||
      zoom <= 0 ||
      boxSize.width <= 0 ||
      boxSize.height <= 0 ||
      imageSize.width <= 0 ||
      imageSize.height <= 0) {
    return null;
  }
  final fitted = applyBoxFit(BoxFit.contain, imageSize, boxSize);
  final limit = Offset(
    0.5 * (zoom * fitted.destination.width - boxSize.width),
    0.5 * (zoom * fitted.destination.height - boxSize.height),
  );
  final limitX = limit.dx.clamp(0.0, double.infinity).toDouble();
  final limitY = limit.dy.clamp(0.0, double.infinity).toDouble();
  return Offset(
    pan.dx.clamp(-limitX, limitX).toDouble(),
    pan.dy.clamp(-limitY, limitY).toDouble(),
  );
}
