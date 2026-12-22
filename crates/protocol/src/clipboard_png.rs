//! Resource checks before passing an untrusted clipboard image to a PNG
//! decoder. This does not validate pixel data, CRCs, or color conversion.

pub const MAX_PNG_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_PNG_DIMENSION: u32 = 4096;
pub const MAX_PNG_PIXELS: u32 = 8 * 1024 * 1024;
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngClipboardError {
    TooLarge,
    InvalidStructure,
    Animated,
}

/// Walk the complete bounded chunk envelope. Reject APNG (including animation
/// chunks after IDAT) and trailing bytes. A successful result is not a decoded
/// image: callers still need a maintained decoder with its own memory limits.
pub fn inspect_clipboard_png(data: &[u8]) -> Result<(u32, u32), PngClipboardError> {
    use PngClipboardError::{Animated, InvalidStructure, TooLarge};

    if data.len() > MAX_PNG_BYTES {
        return Err(TooLarge);
    }
    let mut rest = data.strip_prefix(SIGNATURE).ok_or(InvalidStructure)?;
    let mut geometry = None;
    let mut pixels = false;
    while !rest.is_empty() {
        let [a, b, c, d, t0, t1, t2, t3, tail @ ..] = rest else {
            return Err(InvalidStructure);
        };
        let length = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        let content = tail.get(..length).ok_or(InvalidStructure)?;
        // The CRC follows every chunk, including IEND. The decoder checks its value.
        rest = tail
            .get(length..)
            .and_then(|remaining| remaining.get(4..))
            .ok_or(InvalidStructure)?;
        let kind = [*t0, *t1, *t2, *t3];
        if geometry.is_none() && &kind != b"IHDR" {
            return Err(InvalidStructure);
        }
        match &kind {
            b"IHDR" if geometry.is_none() && content.len() == 13 => {
                let width = u32::from_be_bytes(content[..4].try_into().unwrap());
                let height = u32::from_be_bytes(content[4..8].try_into().unwrap());
                if width == 0 || height == 0 {
                    return Err(InvalidStructure);
                }
                if width > MAX_PNG_DIMENSION
                    || height > MAX_PNG_DIMENSION
                    || width.checked_mul(height).is_none_or(|n| n > MAX_PNG_PIXELS)
                {
                    return Err(TooLarge);
                }
                geometry = Some((width, height));
            }
            b"IHDR" => return Err(InvalidStructure),
            b"acTL" | b"fcTL" | b"fdAT" => return Err(Animated),
            b"IDAT" => pixels |= !content.is_empty(),
            b"IEND" if content.is_empty() && pixels && rest.is_empty() => {
                return geometry.ok_or(InvalidStructure);
            }
            b"IEND" => return Err(InvalidStructure),
            _ => {}
        }
    }
    Err(InvalidStructure)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Envelope fixtures deliberately use placeholder CRCs and IDAT bytes;
    // only the decoder can prove that the image data is valid.
    fn append_chunk(wire: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        wire.extend_from_slice(&(data.len() as u32).to_be_bytes());
        wire.extend_from_slice(kind);
        wire.extend_from_slice(data);
        wire.extend_from_slice(&[0; 4]);
    }

    fn image(width: u32, height: u32, late_animation: bool) -> Vec<u8> {
        let mut wire = SIGNATURE.to_vec();
        let mut header = [0; 13];
        header[..4].copy_from_slice(&width.to_be_bytes());
        header[4..8].copy_from_slice(&height.to_be_bytes());
        header[8] = 8;
        header[9] = 6;
        append_chunk(&mut wire, b"IHDR", &header);
        append_chunk(&mut wire, b"IDAT", &[1]);
        if late_animation {
            append_chunk(&mut wire, b"fdAT", &[0; 4]);
        }
        append_chunk(&mut wire, b"IEND", &[]);
        wire
    }

    #[test]
    fn bounds_geometry_and_encoded_size_before_decode() {
        assert_eq!(inspect_clipboard_png(&image(16, 20, false)), Ok((16, 20)));
        assert_eq!(
            inspect_clipboard_png(&image(4096, 4096, false)),
            Err(PngClipboardError::TooLarge)
        );
        assert_eq!(
            inspect_clipboard_png(&image(u32::MAX, 1, false)),
            Err(PngClipboardError::TooLarge)
        );
        assert_eq!(
            inspect_clipboard_png(&vec![0; MAX_PNG_BYTES + 1]),
            Err(PngClipboardError::TooLarge)
        );
    }

    #[test]
    fn rejects_late_animation_truncation_and_trailing_payload() {
        assert_eq!(
            inspect_clipboard_png(&image(16, 20, true)),
            Err(PngClipboardError::Animated)
        );
        let mut wire = image(16, 20, false);
        assert_eq!(
            inspect_clipboard_png(&wire[..wire.len() - 1]),
            Err(PngClipboardError::InvalidStructure)
        );
        wire.push(0);
        assert_eq!(
            inspect_clipboard_png(&wire),
            Err(PngClipboardError::InvalidStructure)
        );
    }
}
