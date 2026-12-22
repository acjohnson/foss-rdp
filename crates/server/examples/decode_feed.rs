//! Finite LOOPBACK-ONLY prerecorded-access-unit diagnostic, not a production server.
//! Removes capture/encoding from the timed wire path, not JSON/socket overhead.
use foss_rdp_core::{
    capture::{Frame, PixelFormat},
    codec::{
        openh264::{EncoderFrameSkip, EncoderPreset, EncoderSlices, EncoderThreads, EncoderTuning},
        CodecId, EncodedFrame, OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder,
    },
};
use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::FramedConnection;
use serde_json::{json, Value};
use std::{
    io::Write,
    time::{Duration, Instant},
};
const W: usize = 1280;
const H: usize = 720;
const UNITS: usize = 48;
const COUNT: usize = 480;
fn source(index: usize) -> Frame {
    let mut data = vec![255; W * H * 4];
    let colors = [
        [34, 102, 170],
        [170, 68, 34],
        [34, 170, 102],
        [170, 34, 170],
    ];
    for y in 0..H {
        for x in 0..W {
            let color = if !(200..W - 200).contains(&x) && !(160..H - 160).contains(&y) {
                colors[usize::from(x >= W / 2) + 2 * usize::from(y >= H / 2)]
            } else if (600..680).contains(&x) && (320..400).contains(&y) {
                [20 + index as u8 * 3, 40, 80]
            } else {
                [
                    ((x / 32 * 13 + index * 7) % 180 + 30) as u8,
                    ((y / 32 * 17 + index * 5) % 180 + 30) as u8,
                    90,
                ]
            };
            let p = &mut data[(y * W + x) * 4..][..4];
            p[..3].copy_from_slice(&[color[2], color[1], color[0]]);
        }
    }
    Frame {
        width: W as u32,
        height: H as u32,
        stride: W * 4,
        format: PixelFormat::Bgra8,
        data,
        timestamp_us: index as u64 * 8333,
    }
}
fn check(frame: &Frame, index: usize) {
    assert_eq!(
        (frame.width, frame.height, frame.timestamp_us),
        (W as u32, H as u32, index as u64 * 8333)
    );
    for (x, y, color) in [
        (100, 100, [34, 102, 170]),
        (1180, 100, [170, 68, 34]),
        (100, 620, [34, 170, 102]),
        (1180, 620, [170, 34, 170]),
        (640, 360, [20 + (index % UNITS) as u8 * 3, 40, 80]),
    ] {
        let p = &frame.data[(y * W + x) * 4..][..4];
        assert!(
            p[..3].iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 12),
            "decoded marker mismatch at input {index}"
        );
        assert_eq!(p[3], 255);
    }
}
fn load(path: &str) -> Result<Vec<EncodedFrame>, Box<dyn std::error::Error>> {
    let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let units = value["units"].as_array().ok_or("missing corpus")?;
    if units.len() != UNITS {
        return Err("unexpected corpus length".into());
    }
    units
        .iter()
        .enumerate()
        .map(|(i, u)| {
            Ok(EncodedFrame {
                codec: CodecId::H264,
                data: serde_json::from_value(u["data"].clone())?,
                key_frame: u["key_frame"].as_bool().ok_or("missing keyframe flag")?,
                pts_us: i as u64 * 8333,
            })
        })
        .collect()
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if cfg!(debug_assertions) {
        return Err("run this bounded diagnostic with --release".into());
    }
    let args: Vec<_> = std::env::args().collect();
    let action = args
        .get(1)
        .ok_or("make|reference|serve PATH [120|240|unpaced]")?;
    let path = args.get(2).ok_or("missing corpus path")?;
    if action == "make" {
        let mut encoder = OpenH264Encoder::with_tuning(
            120,
            7_000_000,
            EncoderPreset::Balanced,
            EncoderTuning {
                threads: EncoderThreads::Two,
                slices: EncoderSlices::Two,
                frame_skip: EncoderFrameSkip::Disabled,
                ..EncoderTuning::default()
            },
        )?;
        let mut decoder = OpenH264Decoder::new()?;
        let mut units = Vec::new();
        for i in 0..UNITS {
            if i == UNITS / 2 {
                encoder.force_keyframe();
            }
            let encoded = encoder
                .encode(&source(i))?
                .ok_or("no-skip fixture skipped input")?;
            check(&decoder.decode(&encoded)?, i);
            if i == 0 || i == UNITS / 2 {
                assert!(encoded.key_frame);
                check(&OpenH264Decoder::new()?.decode(&encoded)?, i);
            }
            units.push(json!({"key_frame":encoded.key_frame,"data":encoded.data}));
        }
        std::fs::write(
            path,
            serde_json::to_vec(
                &json!({"width":W,"height":H,"units":units,"profile":"camera/balanced/2threads/2slices/no-skip/7Mbps-request"}),
            )?,
        )?;
        return Ok(());
    }
    let units = load(path)?;
    if action == "reference" || action == "reference-yuv" {
        let mut decoder = OpenH264Decoder::new()?;
        let mut decode = Duration::ZERO;
        let wall = Instant::now();
        for i in 0..COUNT {
            let mut encoded = units[i % UNITS].clone();
            encoded.pts_us = i as u64 * 8333;
            let at = Instant::now();
            if action == "reference-yuv" {
                let frame = decoder.decode_yuv(&encoded)?;
                decode += at.elapsed();
                assert_eq!(
                    (frame.width, frame.height, frame.timestamp_us),
                    (W, H, i as u64 * 8333)
                );
                assert_eq!(frame.planes[0].len(), W * H);
                assert_eq!(frame.planes[1].len(), W * H / 4);
                assert_eq!(frame.planes[2].len(), W * H / 4);
            } else {
                let frame = decoder.decode(&encoded)?;
                decode += at.elapsed();
                check(&frame, i);
            }
        }
        println!(
            "DECODE_REFERENCE {}",
            json!({"output":if action=="reference-yuv" {"yuv420"} else {"rgba"},"frames":COUNT,"decode_seconds":decode.as_secs_f64(),"wall_seconds_including_checks":wall.elapsed().as_secs_f64(),"decoded_per_decode_second":COUNT as f64/decode.as_secs_f64(),"endpoint":"direct software decode; excludes checks/cloning from decode time; no mailbox, JSON, network or window"})
        );
        return Ok(());
    }
    if action != "serve" {
        return Err("unknown action".into());
    }
    let rate = match args.get(3).map(String::as_str) {
        Some("120") => 120,
        Some("240") => 240,
        Some("unpaced") => 0,
        _ => return Err("rate must be 120, 240 or unpaced".into()),
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        println!("DECODE_FEED_READY {}",listener.local_addr()?.port()); std::io::stdout().flush()?;
        let (socket,_) = tokio::time::timeout(Duration::from_secs(20),listener.accept()).await??;
        socket.set_nodelay(true)?;
        let mut conn = FramedConnection::from_stream(socket);
        assert!(matches!(conn.recv_message::<ClientMessage>().await?,Some(ClientMessage::Hello {version:PROTOCOL_VERSION,..})));
        conn.send(&ServerMessage::Hello {version:PROTOCOL_VERSION,server_name:"finite-loopback-decode-feed".into(),auth_required:false,audio:None,resumption:None,clipboard:None}).await?;
        assert!(matches!(conn.recv_message::<ClientMessage>().await?,Some(ClientMessage::StartStream {..})));
        conn.send(&ServerMessage::StreamStarted {session_id:"diagnostic".into(),width:W as u32,height:H as u32,fps:120,codec:"h264".into()}).await?;
        // Window startup is excluded from sender timing, separately excluded by
        // first/last client cadence. No production clock or protocol change.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let start = Instant::now();
        let mut ticker = tokio::time::interval(Duration::from_nanos(1_000_000_000u64.checked_div(rate).unwrap_or(1)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut sent = 0;
        let mut send = Duration::ZERO;
        let (mut reader,mut writer) = conn.split();
        let deadline = tokio::time::sleep(Duration::from_secs(45)); tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return Err("finite feed deadline expired".into()),
                message = reader.recv_message::<ClientMessage>() => match message? {
                    Some(ClientMessage::Ping {seq}) => writer.send(&ServerMessage::Pong {seq}).await?,
                    Some(ClientMessage::Bye) | None => break,
                    _ => {},
                },
                _ = async { if rate != 0 { ticker.tick().await; } }, if sent < COUNT => {
                    let encoded = &units[sent%UNITS];
                    let at = Instant::now();
                    writer.send(&ServerMessage::VideoFrame {pts_us:sent as u64*8333,key_frame:encoded.key_frame,data:encoded.data.clone()}).await?;
                    send += at.elapsed(); sent += 1;
                    if sent == COUNT {
                        println!("DECODE_FEED_SENT {}",json!({"frames":sent,"offered_rate":rate,"send_span_seconds":start.elapsed().as_secs_f64(),"json_and_socket_send_seconds":send.as_secs_f64(),"endpoint":"prerecorded access units; JSON/socket backpressure included; no capture/encoding; all ordered frames retained"}));
                    }
                },
            }
        }
        assert_eq!(sent,COUNT,"client ended before entire fixture was sent");
        Ok::<(),Box<dyn std::error::Error>>(())
    })
}
