//! Focused selection on the window's real Wayland connection and seat.
use super::wayland::WaylandState;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle,
};

const LIMIT_TEXT: usize = 64 * 1024;
const LIMIT_PNG: usize = 4 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(2);
const PLAIN: &str = "text/plain;charset=utf-8";
const HTML: &str = "text/html";
const PNG: &str = "image/png";

type Contents = Vec<(String, Vec<u8>)>;

#[derive(Default)]
pub(super) struct Selection {
    pub(super) serial: Option<u32>,
    own: Option<WlDataSource>,
    selected: Option<WlDataOffer>,
    dirty: bool,
    incoming: Option<Vec<Incoming>>,
    outgoing: Vec<Outgoing>,
}

struct Incoming {
    file: UnixStream,
    mime: &'static str,
    limit: usize,
    bytes: Vec<u8>,
    finished: bool,
    valid: bool,
    deadline: Instant,
}

struct Outgoing {
    file: File,
    bytes: Vec<u8>,
    offset: usize,
    deadline: Instant,
}

impl Selection {
    pub(super) fn read(&mut self, focused: bool) -> Option<Contents> {
        if !focused {
            self.incoming = None;
            return None;
        }
        if self.dirty {
            self.dirty = false;
            let mut incoming = Vec::new();
            if let Some(offer) = self.selected.as_ref() {
                if let Some(mime_types) = offer.data::<Mutex<Vec<String>>>() {
                    let mime_types = mime_types.lock().ok()?;
                    let available = |mime: &str| mime_types.iter().any(|item| item == mime);
                    let plain = [PLAIN, "text/plain", "UTF8_STRING"]
                        .iter()
                        .copied()
                        .find(|mime| available(mime));
                    for (name, mime, limit) in [
                        (PLAIN, plain, LIMIT_TEXT),
                        (HTML, available(HTML).then_some(HTML), LIMIT_TEXT),
                        (PNG, available(PNG).then_some(PNG), LIMIT_PNG),
                    ] {
                        if let Some(mime) = mime {
                            let (read, write) = UnixStream::pair().ok()?;
                            read.set_nonblocking(true).ok()?;
                            use std::os::fd::AsFd;
                            offer.receive(mime.to_owned(), write.as_fd());
                            incoming.push(Incoming {
                                file: read,
                                mime: name,
                                limit,
                                bytes: Vec::new(),
                                finished: false,
                                valid: false,
                                deadline: Instant::now() + DEADLINE,
                            });
                        }
                    }
                }
            }
            self.incoming = Some(incoming);
        }
        let incoming = self.incoming.as_mut()?;
        let mut buffer = [0; 8192];
        for item in incoming.iter_mut().filter(|item| !item.finished) {
            if Instant::now() >= item.deadline {
                item.finished = true;
                continue;
            }
            // Bound work per frame even for a fast source supplying a large PNG.
            for _ in 0..8 {
                match item.file.read(&mut buffer) {
                    Ok(0) => {
                        item.finished = true;
                        item.valid = true;
                        break;
                    }
                    Ok(n) if n <= item.limit - item.bytes.len() => {
                        item.bytes.extend_from_slice(&buffer[..n])
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    _ => {
                        item.finished = true;
                        break;
                    }
                }
            }
        }
        if incoming.iter().any(|item| !item.finished) {
            return None;
        }
        Some(
            self.incoming
                .take()?
                .into_iter()
                .filter(|item| item.valid)
                .map(|item| (item.mime.to_owned(), item.bytes))
                .collect(),
        )
    }

    pub(super) fn replace(&mut self, offer: Option<WlDataOffer>) {
        if let Some(previous) = self.selected.take() {
            previous.destroy();
        }
        self.selected = offer;
        self.incoming = None;
        self.dirty = true;
    }

    pub(super) fn focus_lost(&mut self) {
        self.serial = None;
        self.incoming = None;
        self.dirty = self.selected.is_some();
    }

    pub(super) fn pump_writes(&mut self) {
        self.outgoing.retain_mut(|item| {
            if Instant::now() >= item.deadline {
                return false;
            }
            let end = (item.offset + 65536).min(item.bytes.len());
            match item.file.write(&item.bytes[item.offset..end]) {
                Ok(0) => false,
                Ok(n) => {
                    item.offset += n;
                    item.offset < item.bytes.len()
                }
                Err(e) => matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
            }
        });
    }

    pub(super) fn write(
        &mut self,
        dr: &WlDataDeviceManager,
        device: &WlDataDevice,
        queue: &QueueHandle<WaylandState>,
        data: Contents,
    ) -> bool {
        let Some(serial) = self.serial else {
            return false;
        };
        if data.is_empty()
            || data.len() > 3
            || data.iter().any(|(mime, bytes)| match mime.as_str() {
                PLAIN | HTML => bytes.len() > LIMIT_TEXT,
                PNG => bytes.len() > LIMIT_PNG,
                _ => true,
            })
        {
            return false;
        }
        let names: Vec<_> = data.iter().map(|(mime, _)| mime.clone()).collect();
        let source = dr.create_data_source(queue, data);
        for mime in names {
            source.offer(mime);
        }
        if source
            .data::<Contents>()
            .is_some_and(|items| items.iter().any(|(name, _)| name == PLAIN))
        {
            source.offer("text/plain".to_owned());
        }
        device.set_selection(Some(&source), serial);
        self.incoming = None;
        self.dirty = false;
        if let Some(old) = self.own.replace(source) {
            old.destroy();
        }
        true
    }
}

delegate_noop!(WaylandState: ignore WlDataDeviceManager);

impl Dispatch<WlDataDevice, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Selection { id } => state.clipboard.replace(id),
            wl_data_device::Event::Enter {
                id: Some(offer), ..
            } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(WaylandState, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Mutex::<Vec<String>>::default())
    ]);
}

impl Dispatch<WlDataOffer, Mutex<Vec<String>>> for WaylandState {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        types: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            if let Ok(mut types) = types.lock() {
                if types.len() < 128 {
                    types.push(mime_type);
                }
            }
        }
    }
}

impl Dispatch<WlDataSource, Contents> for WaylandState {
    fn event(
        state: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        data: &Contents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Cancelled => {
                if state.clipboard.own.as_ref() == Some(source) {
                    state.clipboard.own = None;
                    source.destroy();
                }
            }
            wl_data_source::Event::Send { mime_type, fd } if state.clipboard.outgoing.len() < 4 => {
                let name = if mime_type == "text/plain" {
                    PLAIN
                } else {
                    mime_type.as_str()
                };
                let Some((_, bytes)) = data.iter().find(|(mime, _)| mime == name) else {
                    return;
                };
                let raw = fd.as_raw_fd();
                // SAFETY: fd owns the live descriptor and outlives the fcntl calls.
                let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
                if flags < 0
                    || unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
                {
                    return;
                }
                state.clipboard.outgoing.push(Outgoing {
                    file: File::from(fd),
                    bytes: bytes.clone(),
                    offset: 0,
                    deadline: Instant::now() + DEADLINE,
                });
            }
            _ => {}
        }
    }
}
