//! Latest decoded image wins. H.264 input is always decoded in order first.
use foss_rdp_core::capture::Frame;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

pub struct QueuedFrame {
    pub frame: Frame,
    pub queued_at: Instant,
}
#[derive(Default)]
struct State {
    slot: Option<Result<QueuedFrame, String>>,
    closed: bool,
}
#[derive(Default)]
pub struct FrameMailbox {
    state: Mutex<State>,
    ready: Condvar,
}
pub enum Poll {
    Frame(QueuedFrame),
    Error(String),
    Timeout,
    Closed,
}
impl FrameMailbox {
    /// Returns true only when a previously decoded image was superseded.
    pub fn publish(&self, frame: Result<Frame, String>) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let replaced = matches!(&state.slot, Some(Ok(_)));
        state.slot = Some(frame.map(|frame| QueuedFrame {
            frame,
            queued_at: Instant::now(),
        }));
        self.ready.notify_one();
        replaced
    }
    pub fn clear(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).slot = None;
    }
    pub fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        self.ready.notify_all();
    }
    pub fn poll(&self, timeout: Duration) -> Poll {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (mut state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |state| {
                state.slot.is_none() && !state.closed
            })
            .unwrap_or_else(|e| e.into_inner());
        match state.slot.take() {
            Some(Ok(frame)) => Poll::Frame(frame),
            Some(Err(error)) => Poll::Error(error),
            None if state.closed => Poll::Closed,
            None => Poll::Timeout,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use foss_rdp_core::capture::PixelFormat;
    fn frame(value: u8) -> Frame {
        Frame {
            width: 1,
            height: 1,
            stride: 4,
            format: PixelFormat::Rgba8,
            data: vec![value; 4],
            timestamp_us: 0,
        }
    }
    #[test]
    fn newest_decoded_image_replaces_old_image() {
        let mailbox = FrameMailbox::default();
        assert!(!mailbox.publish(Ok(frame(1))));
        assert!(mailbox.publish(Ok(frame(2))));
        let Poll::Frame(next) = mailbox.poll(Duration::ZERO) else {
            panic!("missing frame");
        };
        assert_eq!(next.frame.data[0], 2);
        assert!(matches!(mailbox.poll(Duration::ZERO), Poll::Timeout));
    }
    #[test]
    fn errors_and_close_are_not_hidden_by_full_frame_slot() {
        let mailbox = FrameMailbox::default();
        mailbox.publish(Ok(frame(1)));
        mailbox.publish(Err("decode failed".into()));
        mailbox.close();
        assert!(matches!(mailbox.poll(Duration::ZERO), Poll::Error(_)));
        assert!(matches!(mailbox.poll(Duration::ZERO), Poll::Closed));
    }
    #[test]
    fn closing_wakes_a_waiting_poller() {
        let mailbox = std::sync::Arc::new(FrameMailbox::default());
        let worker = mailbox.clone();
        let handle = std::thread::spawn(move || worker.poll(Duration::from_secs(10)));
        mailbox.close();
        assert!(matches!(handle.join().unwrap(), Poll::Closed));
    }
}
