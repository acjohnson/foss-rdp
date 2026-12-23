//! Connection-local reassembly for optional rich clipboard transfers.
//!
//! Keep one receiver per direction and reset it on disconnect or opt-out.
//! Completed bytes are untrusted and must pass platform format validation
//! before publication. This layer never reads or writes an OS clipboard.

use crate::{
    clipboard::MAX_TEXT_BYTES, clipboard_html::MAX_HTML_BYTES, clipboard_png::MAX_PNG_BYTES,
};
use serde::{Deserialize, Serialize};

pub const CAPABILITY: &str = "clipboard-rich-v1";
pub const MAX_CHUNK_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[serde(rename = "text/plain")]
    Text,
    #[serde(rename = "text/html")]
    Html,
    #[serde(rename = "image/png")]
    Png,
}

impl Format {
    pub const fn limit(self) -> usize {
        match self {
            Self::Text => MAX_TEXT_BYTES,
            Self::Html => MAX_HTML_BYTES,
            Self::Png => MAX_PNG_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Representation {
    pub format: Format,
    pub bytes: u32,
}

/// Ordered messages within one negotiated clipboard transfer.
#[derive(Clone, Serialize, Deserialize)]
// External tagging lets Serde decode the bounded chunk directly.
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    Begin {
        id: u64,
        representations: Vec<Representation>,
    },
    Chunk {
        id: u64,
        format: Format,
        offset: u32,
        #[serde(deserialize_with = "bounded_chunk")]
        bytes: Vec<u8>,
    },
    Finish {
        id: u64,
    },
}

fn bounded_chunk<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct ChunkVisitor;

    impl<'de> serde::de::Visitor<'de> for ChunkVisitor {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "an array of at most {MAX_CHUNK_BYTES} bytes")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(MAX_CHUNK_BYTES));
            while let Some(byte) = seq.next_element()? {
                if bytes.len() == MAX_CHUNK_BYTES {
                    return Err(serde::de::Error::invalid_length(MAX_CHUNK_BYTES + 1, &self));
                }
                bytes.push(byte);
            }
            Ok(bytes)
        }
    }

    deserializer.deserialize_seq(ChunkVisitor)
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Transfer([redacted])")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferError {
    InvalidOffer,
    UnexpectedChunk,
    Incomplete,
}

fn validate_offer(representations: &[Representation]) -> Result<(), TransferError> {
    if representations.is_empty() || representations.len() > 2 {
        return Err(TransferError::InvalidOffer);
    }
    let mut kinds = [false; 3];
    for info in representations {
        let kind = match info.format {
            Format::Text => 0,
            Format::Html => 1,
            Format::Png => 2,
        };
        if kinds[kind]
            || info.bytes as usize > info.format.limit()
            || (info.format != Format::Text && info.bytes == 0)
        {
            return Err(TransferError::InvalidOffer);
        }
        kinds[kind] = true;
    }
    // HTML always carries a text fallback. Image-only selections don't
    // manufacture text; PNG and HTML cannot be combined in this version.
    if kinds[1] && (!kinds[0] || kinds[2]) || kinds[2] && kinds[0] {
        return Err(TransferError::InvalidOffer);
    }
    Ok(())
}

/// Prepare a transfer without allocating every chunk up front. Callers may
/// interleave iterator steps with other traffic or drop it on opt-out.
/// This validates the shape and sizes, not the payload formats themselves.
pub fn outgoing<'a>(
    id: u64,
    parts: &'a [(Format, &'a [u8])],
) -> Result<impl Iterator<Item = Transfer> + 'a, TransferError> {
    if parts.len() > 2 {
        return Err(TransferError::InvalidOffer);
    }
    let representations = parts
        .iter()
        .map(|&(format, bytes)| {
            Ok(Representation {
                format,
                bytes: u32::try_from(bytes.len()).map_err(|_| TransferError::InvalidOffer)?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    validate_offer(&representations)?;
    let chunks = parts.iter().flat_map(move |&(format, bytes)| {
        bytes
            .chunks(MAX_CHUNK_BYTES)
            .enumerate()
            .map(move |(index, bytes)| Transfer::Chunk {
                id,
                format,
                offset: (index * MAX_CHUNK_BYTES) as u32,
                bytes: bytes.to_vec(),
            })
    });
    Ok(std::iter::once(Transfer::Begin {
        id,
        representations,
    })
    .chain(chunks)
    .chain(std::iter::once(Transfer::Finish { id })))
}

pub struct UnvalidatedItem {
    parts: Vec<(Representation, Vec<u8>)>,
}

impl UnvalidatedItem {
    pub fn into_png(self) -> Option<Vec<u8>> {
        let mut parts = self.into_parts();
        let (format, bytes) = parts.next()?;
        (format == Format::Png && parts.next().is_none()).then_some(bytes)
    }

    pub fn into_parts(self) -> impl Iterator<Item = (Format, Vec<u8>)> {
        self.parts
            .into_iter()
            .map(|(info, bytes)| (info.format, bytes))
    }
}

impl std::fmt::Debug for UnvalidatedItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnvalidatedItem([redacted])")
    }
}

#[derive(Default)]
pub struct Receiver {
    pending: Option<(u64, UnvalidatedItem)>,
}

impl Receiver {
    pub fn receive(
        &mut self,
        transfer: Transfer,
    ) -> Result<Option<UnvalidatedItem>, TransferError> {
        match transfer {
            Transfer::Begin {
                id,
                representations,
            } => {
                self.begin(id, &representations)?;
                Ok(None)
            }
            Transfer::Chunk {
                id,
                format,
                offset,
                bytes,
            } => {
                self.chunk(id, format, offset, &bytes)?;
                Ok(None)
            }
            Transfer::Finish { id } => self.finish(id).map(Some),
        }
    }

    pub fn reset(&mut self) {
        self.pending = None;
    }

    /// Replaces any unfinished item; invalid offers clear stale data too.
    /// This validates metadata without reserving the advertised payload size.
    pub fn begin(
        &mut self,
        id: u64,
        representations: &[Representation],
    ) -> Result<(), TransferError> {
        self.reset();
        validate_offer(representations)?;
        self.pending = Some((
            id,
            UnvalidatedItem {
                parts: representations
                    .iter()
                    .copied()
                    .map(|info| (info, Vec::new()))
                    .collect(),
            },
        ));
        Ok(())
    }

    /// Reliable ordered transport does not require overlap or gap repair.
    /// Any invalid chunk aborts the entire item; partial items are never visible.
    pub fn chunk(
        &mut self,
        id: u64,
        format: Format,
        offset: u32,
        chunk: &[u8],
    ) -> Result<(), TransferError> {
        let mut pending = self.pending.take().ok_or(TransferError::UnexpectedChunk)?;
        if pending.0 != id || chunk.is_empty() || chunk.len() > MAX_CHUNK_BYTES {
            return Err(TransferError::UnexpectedChunk);
        }
        let (info, bytes) = pending
            .1
            .parts
            .iter_mut()
            .find(|(info, _)| info.format == format)
            .ok_or(TransferError::UnexpectedChunk)?;
        if offset as usize != bytes.len() || chunk.len() > info.bytes as usize - bytes.len() {
            return Err(TransferError::UnexpectedChunk);
        }
        bytes.extend_from_slice(chunk);
        self.pending = Some(pending);
        Ok(())
    }

    pub fn finish(&mut self, id: u64) -> Result<UnvalidatedItem, TransferError> {
        let (active, item) = self.pending.take().ok_or(TransferError::Incomplete)?;
        if id != active
            || item
                .parts
                .iter()
                .any(|(info, bytes)| info.bytes as usize != bytes.len())
        {
            return Err(TransferError::Incomplete);
        }
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outgoing_chunks_cross_boundaries_and_round_trip() {
        let image = vec![43; MAX_CHUNK_BYTES + 1];
        let parts = [(Format::Png, image.as_slice())];
        let mut messages = outgoing(12, &parts).unwrap();
        let mut receiver = Receiver::default();
        assert!(receiver
            .receive(messages.next().unwrap())
            .unwrap()
            .is_none());
        for (expected_offset, expected_len) in [(0, MAX_CHUNK_BYTES), (MAX_CHUNK_BYTES, 1)] {
            let message = messages.next().unwrap();
            assert!(matches!(&message, Transfer::Chunk { offset, bytes, .. }
                if *offset as usize == expected_offset && bytes.len() == expected_len));
            assert!(receiver.receive(message).unwrap().is_none());
        }
        let item = receiver.receive(messages.next().unwrap()).unwrap().unwrap();
        assert!(messages.next().is_none());
        drop(messages);
        assert_eq!(
            item.into_parts().collect::<Vec<_>>(),
            vec![(Format::Png, image)]
        );
    }

    #[test]
    fn deserialization_rejects_oversized_chunks() {
        for len in [MAX_CHUNK_BYTES, MAX_CHUNK_BYTES + 1] {
            let message = Transfer::Chunk {
                id: 1,
                format: Format::Png,
                offset: 0,
                bytes: vec![255; len],
            };
            let wire = serde_json::to_vec(&message).unwrap();
            assert_eq!(
                serde_json::from_slice::<Transfer>(&wire).is_ok(),
                len == MAX_CHUNK_BYTES
            );
        }
    }

    #[test]
    fn serialized_transfers_publish_only_on_finish() {
        let mut receiver = Receiver::default();
        let messages = [
            Transfer::Begin {
                id: 7,
                representations: vec![Representation {
                    format: Format::Text,
                    bytes: 6,
                }],
            },
            Transfer::Chunk {
                id: 7,
                format: Format::Text,
                offset: 0,
                bytes: b"secret".to_vec(),
            },
            Transfer::Finish { id: 7 },
        ];
        for (index, message) in messages.into_iter().enumerate() {
            assert_eq!(format!("{message:?}"), "Transfer([redacted])");
            let wire = serde_json::to_vec(&message).unwrap();
            let decoded = serde_json::from_slice(&wire).unwrap();
            let item = receiver.receive(decoded).unwrap();
            if index < 2 {
                assert!(item.is_none());
            } else {
                assert_eq!(
                    item.unwrap().into_parts().collect::<Vec<_>>(),
                    vec![(Format::Text, b"secret".to_vec()),]
                );
            }
        }
    }

    #[test]
    fn representations_are_committed_together_and_redacted() {
        let mut rx = Receiver::default();
        rx.begin(
            3,
            &[
                Representation {
                    format: Format::Text,
                    bytes: 4,
                },
                Representation {
                    format: Format::Html,
                    bytes: 11,
                },
            ],
        )
        .unwrap();
        rx.chunk(3, Format::Html, 0, b"<b>t").unwrap();
        rx.chunk(3, Format::Text, 0, b"text").unwrap();
        rx.chunk(3, Format::Html, 4, b"ext</b>").unwrap();
        let item = rx.finish(3).unwrap();
        assert_eq!(format!("{item:?}"), "UnvalidatedItem([redacted])");
        assert_eq!(
            item.into_parts().collect::<Vec<_>>(),
            vec![
                (Format::Text, b"text".to_vec()),
                (Format::Html, b"<b>text</b>".to_vec()),
            ]
        );
    }

    #[test]
    fn reset_and_bad_chunks_do_not_commit_partial_items() {
        let mut rx = Receiver::default();
        let png = [Representation {
            format: Format::Png,
            bytes: 8,
        }];
        rx.begin(1, &png).unwrap();
        rx.chunk(1, Format::Png, 0, &[0; 4]).unwrap();
        rx.reset();
        assert_eq!(rx.finish(1).unwrap_err(), TransferError::Incomplete);
        rx.begin(2, &png).unwrap();
        assert_eq!(
            rx.chunk(2, Format::Png, 1, &[0; 4]),
            Err(TransferError::UnexpectedChunk)
        );
        assert_eq!(rx.finish(2).unwrap_err(), TransferError::Incomplete);
        let too_large = [Representation {
            format: Format::Png,
            bytes: (MAX_PNG_BYTES + 1) as u32,
        }];
        assert_eq!(rx.begin(3, &too_large), Err(TransferError::InvalidOffer));
    }
}
