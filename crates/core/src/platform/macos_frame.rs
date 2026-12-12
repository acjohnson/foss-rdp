//! Checked geometry shared by the native CoreGraphics backend and host tests.

/// Limit a single capture allocation to 512 MiB, including Retina displays.
pub(super) fn packed_layout(
    width: usize,
    height: usize,
) -> Result<(u32, u32, usize, usize), &'static str> {
    let w = u32::try_from(width).map_err(|_| "capture width overflow")?;
    let h = u32::try_from(height).map_err(|_| "capture height overflow")?;
    if w == 0 || h == 0 {
        return Err("empty capture image");
    }
    let stride = width.checked_mul(4).ok_or("capture stride overflow")?;
    let length = stride
        .checked_mul(height)
        .ok_or("capture allocation overflow")?;
    if length > 512 * 1024 * 1024 {
        return Err("capture exceeds 512 MiB safety limit");
    }
    Ok((w, h, stride, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retina_and_odd_width_are_tightly_packed() {
        assert_eq!(packed_layout(6016, 3384), Ok((6016, 3384, 24064, 81432576)));
        assert_eq!(packed_layout(3, 2), Ok((3, 2, 12, 24)));
    }

    #[test]
    fn rejects_empty_overflow_and_excessive_allocation() {
        for (w, h) in [
            (0, 1),
            (1, 0),
            (usize::MAX, 1),
            (1, usize::MAX),
            (16384, 16384),
        ] {
            assert!(packed_layout(w, h).is_err(), "{w}x{h}");
        }
    }
}
