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
    /// Server-local packet collection timestamp, never subtracted from a client clock.
    pub pts_us: u64,
    /// Optional native-source estimate of the FIRST sample's time in the same
    /// server clock domain as video. Not collection time or hardware timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_time_us: Option<u64>,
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
    fn legacy_packet_without_sample_time_still_decodes_and_omits_metadata() {
        let value =
            serde_json::json!({"sequence":0,"pts_us":42,"data":vec![0; AUDIO_PACKET_BYTES]});
        let packet: AudioPacket = serde_json::from_value(value).unwrap();
        assert_eq!(packet.sample_time_us, None);
        assert!(serde_json::to_value(packet)
            .unwrap()
            .get("sample_time_us")
            .is_none());
    }
    #[test]
    fn pcm_length_is_bounded_during_deserialization() {
        for size in [0, AUDIO_PACKET_BYTES - 1, AUDIO_PACKET_BYTES + 1, 100_000] {
            let value = serde_json::json!({"sequence":0,"pts_us":0,"data":vec![0;size]});
            assert!(serde_json::from_value::<AudioPacket>(value).is_err());
        }
        let packet = AudioPacket {
            sequence: 2,
            pts_us: 3,
            sample_time_us: None,
            data: vec![0; AUDIO_PACKET_BYTES],
        };
        assert!(
            serde_json::from_slice::<AudioPacket>(&serde_json::to_vec(&packet).unwrap())
                .unwrap()
                .valid()
        );
    }
}

#[cfg(test)]
mod negotiation_tests {
    use crate::ServerMessage;
    #[test]
    fn old_hello_has_no_audio_and_default_hello_omits_field() {
        let old = r#"{"type":"hello","version":1,"server_name":"old","auth_required":false}"#;
        let hello: ServerMessage = serde_json::from_str(old).unwrap();
        assert!(matches!(&hello, ServerMessage::Hello { audio: None, .. }));
        assert!(serde_json::to_value(hello).unwrap().get("audio").is_none());
    }
    #[test]
    fn optional_capability_is_exact_and_audio_packets_roundtrip() {
        let msg = ServerMessage::AudioPacket {
            packet: super::AudioPacket {
                sequence: 7,
                pts_us: 100,
                sample_time_us: Some(80),
                data: vec![42; super::AUDIO_PACKET_BYTES],
            },
        };
        let encoded = serde_json::to_vec(&msg).unwrap();
        assert!(
            matches!(serde_json::from_slice::<ServerMessage>(&encoded).unwrap(),
            ServerMessage::AudioPacket {packet} if packet.sequence == 7 && packet.sample_time_us == Some(80) && packet.valid())
        );
    }
}
