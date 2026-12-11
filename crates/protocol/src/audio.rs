//! Optional, explicitly negotiated Linux audio format. PCM packets are independently droppable.
use serde::{
    de::{Error, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use std::fmt;

pub const AUDIO_FORMAT: &str = "pcm_s16le_48000_stereo_20ms_v1";
pub const AUDIO_PACKET_BYTES: usize = 3840;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioPacket {
    pub sequence: u64,
    /// Server-local capture timestamp, never subtracted from a client clock.
    pub pts_us: u64,
    #[serde(deserialize_with = "bounded_pcm")]
    pub data: Vec<u8>,
}
impl AudioPacket {
    pub fn valid(&self) -> bool {
        self.data.len() == AUDIO_PACKET_BYTES
    }
}
fn bounded_pcm<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    struct Pcm;
    impl<'de> Visitor<'de> for Pcm {
        type Value = Vec<u8>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "exactly {AUDIO_PACKET_BYTES} PCM bytes")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut pcm = Vec::with_capacity(AUDIO_PACKET_BYTES);
            while let Some(byte) = seq.next_element::<u8>()? {
                if pcm.len() == AUDIO_PACKET_BYTES {
                    return Err(A::Error::custom("oversized audio packet"));
                }
                pcm.push(byte);
            }
            if pcm.len() != AUDIO_PACKET_BYTES {
                return Err(A::Error::custom("invalid audio packet length"));
            }
            Ok(pcm)
        }
    }
    d.deserialize_seq(Pcm)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_length_is_bounded_during_deserialization() {
        for size in [0, AUDIO_PACKET_BYTES - 1, AUDIO_PACKET_BYTES + 1, 100_000] {
            let value = serde_json::json!({"sequence":0,"pts_us":0,"data":vec![0;size]});
            assert!(serde_json::from_value::<AudioPacket>(value).is_err());
        }
        let packet = AudioPacket {
            sequence: 2,
            pts_us: 3,
            data: vec![0; AUDIO_PACKET_BYTES],
        };
        assert!(
            serde_json::from_slice::<AudioPacket>(&serde_json::to_vec(&packet).unwrap())
                .unwrap()
                .valid()
        );
    }
}
