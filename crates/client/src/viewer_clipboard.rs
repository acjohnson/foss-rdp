use crate::live::LiveSession;
use foss_rdp_core::platform::clipboard::SystemClipboard;
use foss_rdp_protocol::clipboard::{ClipboardBackend, TextItem};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

enum Event {
    Local(Option<TextItem>, Option<Option<Vec<u8>>>),
    Remote(u64, u64, bool),
    RemotePng(u64, u64, bool),
}

pub struct ViewerClipboard {
    backend: Option<SystemClipboard>,
    wanted: bool,
    enabled: bool,
    generation: u64,
    next_poll: Instant,
    worker: Option<JoinHandle<(u64, Event)>>,
}

impl ViewerClipboard {
    pub fn new(allow: bool) -> Self {
        Self::with_backend(allow.then(SystemClipboard::detect).flatten())
    }

    pub fn with_backend(backend: Option<SystemClipboard>) -> Self {
        Self {
            backend,
            wanted: true,
            enabled: false,
            generation: 0,
            next_poll: Instant::now(),
            worker: None,
        }
    }

    pub fn available(&self) -> bool {
        self.backend.is_some()
    }

    pub fn set_wanted(&mut self, session: &LiveSession, wanted: bool) {
        self.wanted = wanted;
        if !wanted && self.enabled {
            let _ = session.set_clipboard(false);
            self.enabled = false;
        }
    }

    pub fn toggle(&mut self, session: &LiveSession) {
        if !self.available() || !session.clipboard_supported() {
            return;
        }
        self.set_wanted(session, !self.wanted);
        if self.wanted {
            println!("Clipboard sharing enabled");
        } else {
            println!("Clipboard sharing disabled");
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
                    Event::Local(text, png) if self.enabled => {
                        if let Some(png) = png {
                            session.observe_clipboard_png(png);
                        }
                        if let Some(text) = text {
                            session.observe_clipboard_item(text);
                        }
                    }
                    Event::Remote(epoch, id, written) => {
                        session.finish_clipboard(epoch, id, written);
                    }
                    Event::RemotePng(epoch, id, written) => {
                        session.finish_clipboard_png(epoch, id, written);
                    }
                    _ => {}
                }
            }
        }
        if connected && self.wanted && !self.enabled && self.backend.is_some() {
            self.enabled = session.set_clipboard_formats(
                true,
                self.backend
                    .as_ref()
                    .is_some_and(ClipboardBackend::supports_png),
            );
        }
        if !self.enabled || !session.clipboard_active() || self.worker.is_some() {
            return;
        }
        let Some(mut backend) = self.backend.clone() else {
            return;
        };
        if let Some((epoch, id, png)) = session.take_clipboard_png() {
            self.worker = Some(std::thread::spawn(move || {
                let written = ClipboardBackend::write_png(&mut backend, &png).unwrap_or(false);
                (generation, Event::RemotePng(epoch, id, written))
            }));
        } else if let Some((epoch, id, text)) = session.take_clipboard_item() {
            self.worker = Some(std::thread::spawn(move || {
                let written = backend.write_item(&text).is_ok();
                (generation, Event::Remote(epoch, id, written))
            }));
        } else if Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + Duration::from_millis(350);
            self.worker = Some(std::thread::spawn(move || {
                let png = ClipboardBackend::read_png(&mut backend).ok();
                let text = backend.read_item().ok().flatten();
                (generation, Event::Local(text, png))
            }));
        }
    }
}
