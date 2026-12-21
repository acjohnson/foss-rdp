use foss_rdp_client::live::LiveSession;
use foss_rdp_core::platform::clipboard::SystemClipboard;
use foss_rdp_protocol::clipboard::{ClipboardBackend, ClipboardText};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

enum Event {
    Local(Option<ClipboardText>),
    Remote(u64, u64, bool),
}

pub struct ViewerClipboard {
    available: bool,
    enabled: bool,
    generation: u64,
    next_poll: Instant,
    worker: Option<JoinHandle<(u64, Event)>>,
}

impl ViewerClipboard {
    pub fn new() -> Self {
        Self {
            available: SystemClipboard::detect().is_some(),
            enabled: false,
            generation: 0,
            next_poll: Instant::now(),
            worker: None,
        }
    }

    pub fn toggle(&mut self, session: &LiveSession) {
        if self.available && session.set_clipboard(!self.enabled) {
            self.enabled = !self.enabled;
            if self.enabled {
                println!("Clipboard sharing requested for this session");
            } else {
                println!("Clipboard sharing disabled");
            }
        }
    }

    pub fn tick(&mut self, session: &LiveSession, generation: u64, connected: bool) {
        if self.generation != generation || !connected {
            self.enabled = false;
            self.generation = generation;
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.is_finished())
        {
            let (worker_generation, event) = self.worker.take().unwrap().join().unwrap();
            if worker_generation == generation && connected {
                match event {
                    Event::Local(Some(text)) if self.enabled => {
                        session.observe_clipboard(text);
                    }
                    Event::Remote(epoch, id, written) => {
                        session.finish_clipboard(epoch, id, written);
                    }
                    _ => {}
                }
            }
        }
        if !self.enabled || !session.clipboard_active() || self.worker.is_some() {
            return;
        }
        if let Some((epoch, id, text)) = session.take_clipboard() {
            self.worker = Some(std::thread::spawn(move || {
                let written = SystemClipboard::detect()
                    .is_some_and(|mut backend| backend.write_text(&text).is_ok());
                (generation, Event::Remote(epoch, id, written))
            }));
        } else if Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + Duration::from_millis(350);
            self.worker = Some(std::thread::spawn(move || {
                let text = SystemClipboard::detect()
                    .and_then(|mut backend| backend.read_text().ok().flatten());
                (generation, Event::Local(text))
            }));
        }
    }
}
