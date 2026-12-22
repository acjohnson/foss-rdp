//! Clipboard access through compositor-advertised data-control only. No
//! focus stealing, input injection, or fallback to the XWayland selection.
use foss_rdp_protocol::clipboard::{ClipboardText, TextItem, MAX_TEXT_BYTES};
use foss_rdp_protocol::clipboard_html::sanitize_fragment;
use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

const TICK: Duration = Duration::from_millis(5);
const TIMEOUT: Duration = Duration::from_millis(500);
const MIME_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

const HTML: &str = "text/html";
const PNG: &str = "image/png";

type Representations = Vec<(&'static str, Arc<[u8]>)>;
type SourceData = Arc<Representations>;

type Reply<T> = mpsc::SyncSender<Result<T, ()>>;
enum Command {
    Read(Reply<Option<TextItem>>),
    ReadPng(Reply<Option<Vec<u8>>>),
    Write(SourceData, Reply<()>),
}

#[derive(Clone)]
pub(super) struct WaylandClipboard(mpsc::SyncSender<Command>);
impl WaylandClipboard {
    pub(super) fn new() -> Option<Self> {
        let (ready, result) = mpsc::sync_channel(1);
        let (sender, commands) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("foss-rdp-wayland-clipboard".into())
            .spawn(move || {
                let _ = ext::run(&ready, &commands).or_else(|_| wlr::run(&ready, &commands));
            })
            .ok()?;
        result.recv_timeout(TIMEOUT + TIMEOUT).ok()?.ok()?;
        Some(Self(sender))
    }

    pub(super) fn read(&self) -> Result<Option<ClipboardText>, ()> {
        self.read_item().map(|item| item.map(|item| item.text))
    }

    pub(super) fn read_item(&self) -> Result<Option<TextItem>, ()> {
        let (reply, response) = mpsc::sync_channel(1);
        self.0.try_send(Command::Read(reply)).map_err(|_| ())?;
        response.recv_timeout(TIMEOUT * 3).map_err(|_| ())?
    }

    pub(super) fn write(&self, text: &ClipboardText) -> Result<(), ()> {
        self.write_item(&text.clone().into())
    }

    pub(super) fn write_item(&self, item: &TextItem) -> Result<(), ()> {
        let text: Arc<[u8]> = String::from(item.text.clone()).into_bytes().into();
        let mut data: Vec<_> = MIME_TYPES
            .into_iter()
            .map(|mime| (mime, text.clone()))
            .collect();
        if let Some(html) = &item.html {
            if let Ok(html) = sanitize_fragment(&String::from(html.clone())) {
                data.push((HTML, html.into_bytes().into()));
            }
        }
        self.write_source(data)
    }

    pub(super) fn read_png(&self) -> Result<Option<Vec<u8>>, ()> {
        let (reply, response) = mpsc::sync_channel(1);
        self.0.try_send(Command::ReadPng(reply)).map_err(|_| ())?;
        let result = response.recv_timeout(TIMEOUT * 2).map_err(|_| ())??;
        if let Some(bytes) = &result {
            decode_clipboard_png(bytes).map_err(|_| ())?;
        }
        Ok(result)
    }

    pub(super) fn write_png(&self, bytes: &[u8]) -> Result<(), ()> {
        decode_clipboard_png(bytes).map_err(|_| ())?;
        self.write_source(vec![(PNG, Arc::from(bytes))])
    }

    fn write_source(&self, data: Representations) -> Result<(), ()> {
        let (reply, response) = mpsc::sync_channel(1);
        self.0
            .try_send(Command::Write(Arc::new(data), reply))
            .map_err(|_| ())?;
        response.recv_timeout(TIMEOUT * 2).map_err(|_| ())?
    }
}

struct Transfer {
    file: File,
    data: Arc<[u8]>,
    sent: usize,
    deadline: Instant,
}
impl Transfer {
    fn new(fd: OwnedFd, data: Arc<[u8]>) -> Option<Self> {
        // SAFETY: an owned descriptor from the compositor is open here.
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        if flags < 0
            || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        {
            return None;
        }
        Some(Self {
            file: File::from(fd),
            data,
            sent: 0,
            deadline: Instant::now() + TIMEOUT,
        })
    }

    fn advance(&mut self) -> bool {
        if self.sent == self.data.len() || Instant::now() >= self.deadline {
            return false;
        }
        match self.file.write(&self.data[self.sent..]) {
            Ok(n) => {
                self.sent += n;
                self.sent < self.data.len()
            }
            Err(error) => matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        }
    }
}

fn pump<S>(queue: &mut EventQueue<S>, state: &mut S) -> Result<(), ()> {
    queue.dispatch_pending(state).map_err(|_| ())?;
    queue.flush().map_err(|_| ())?;
    if let Some(guard) = queue.prepare_read() {
        let mut fd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd is a valid initialized pollfd while the guard is held.
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        if ready > 0 {
            guard.read().map_err(|_| ())?;
        } else if ready < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            return Err(());
        }
    }
    queue.dispatch_pending(state).map_err(|_| ())?;
    Ok(())
}

// ext-data-control and wlr-data-control have equivalent clipboard requests,
// but distinct interfaces. Keep permission checks and transfer bounds shared.
macro_rules! backend {
    ($module:ident, $xml:literal, $manager:ident:$Manager:ident, $device:ident:$Device:ident,
     $source:ident:$Source:ident, $offer:ident:$Offer:ident) => {
        mod $module {
            use super::*;
            #[allow(clippy::all, unused_imports, unused_unsafe, non_upper_case_globals)]
            mod wire {
                use wayland_client;
                use wayland_client::protocol::*;
                pub mod __interfaces {
                    use wayland_client::protocol::__interfaces::*;
                    wayland_scanner::generate_interfaces!($xml);
                }
                use self::__interfaces::*;
                wayland_scanner::generate_client_code!($xml);
            }
            use wire::{$device, $manager::$Manager, $offer, $source};
            use $device::$Device;
            use $offer::$Offer;
            use $source::$Source;

            #[derive(Default)]
            struct State {
                current: Option<$Offer>,
                offers: std::collections::HashMap<wayland_client::backend::ObjectId, Vec<String>>,
                own: Option<($Source, SourceData)>,
                transfers: Vec<Transfer>,
                finished: bool,
                globals: Vec<(u32, String)>,
                bound: Option<(u32, u32)>,
            }

            impl Dispatch<wl_registry::WlRegistry, ()> for State {
                fn event(state: &mut Self, _: &wl_registry::WlRegistry, event: wl_registry::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        wl_registry::Event::Global { name, interface, .. } => state.globals.push((name, interface)),
                        wl_registry::Event::GlobalRemove { name } => {
                            state.globals.retain(|(id, _)| *id != name);
                            if state.bound.is_some_and(|(seat, manager)| name == seat || name == manager) {
                                state.finished = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
            wayland_client::delegate_noop!(State: ignore $Manager);

            impl Dispatch<$Device, ()> for State {
                wayland_client::event_created_child!(State, $Device, [
                    $device::EVT_DATA_OFFER_OPCODE => ($Offer, ())
                ]);
                fn event(state: &mut Self, _: &$Device, event: $device::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        $device::Event::Selection { id } => {
                            if let Some(previous) = state.current.take() {
                                state.offers.remove(&previous.id());
                                previous.destroy();
                            }
                            state.current = id;
                        }
                        $device::Event::PrimarySelection { id: Some(offer) } => {
                            state.offers.remove(&offer.id());
                            offer.destroy();
                        }
                        $device::Event::Finished => state.finished = true,
                        _ => {}
                    }
                }
            }

            impl Dispatch<$Offer, ()> for State {
                fn event(state: &mut Self, offer: &$Offer, event: $offer::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    let $offer::Event::Offer { mime_type } = event;
                    if MIME_TYPES.contains(&mime_type.as_str()) || mime_type == PNG || mime_type == HTML {
                        let types = state.offers.entry(offer.id()).or_default();
                        if !types.contains(&mime_type) { types.push(mime_type); }
                    }
                }
            }

            impl Dispatch<$Source, SourceData> for State {
                fn event(state: &mut Self, source: &$Source, event: $source::Event,
                    data: &SourceData, _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        $source::Event::Send { mime_type, fd } => {
                            if state.transfers.len() < 8 {
                                if let Some((_, bytes)) = data.iter().find(|(mime, _)| *mime == mime_type) {
                                    if let Some(transfer) = Transfer::new(fd, Arc::clone(bytes)) {
                                        state.transfers.push(transfer);
                                    }
                                }
                            }
                        }
                        $source::Event::Cancelled => {
                            if state.own.as_ref().is_some_and(|(current, _)| current == source) {
                                state.own = None;
                            }
                            source.destroy();
                        }
                    }
                }
            }

            pub(super) fn run(ready: &Reply<()>, commands: &mpsc::Receiver<Command>) -> Result<(), ()> {
                let connection = Connection::connect_to_env().map_err(|_| ())?;
                let mut queue = connection.new_event_queue();
                let qh = queue.handle();
                let registry = connection.display().get_registry(&qh, ());
                let mut state = State::default();
                queue.roundtrip(&mut state).map_err(|_| ())?;
                let global = |interface: &str| state.globals.iter()
                    .find_map(|(id, name)| (name == interface).then_some(*id)).ok_or(());
                let seat_id = global(wl_seat::WlSeat::interface().name)?;
                let manager_id = global($Manager::interface().name)?;
                let manager: $Manager = registry.bind(manager_id, 1, &qh, ());
                let seat: wl_seat::WlSeat = registry.bind(seat_id, 1, &qh, ());
                state.bound = Some((seat_id, manager_id));
                let device = manager.get_data_device(&seat, &qh, ());
                queue.roundtrip(&mut state).map_err(|_| ())?;
                if state.finished { return Err(()); }
                ready.send(Ok(())).map_err(|_| ())?;
                loop {
                    // Once advertised, loss of the device disables it rather than
                    // silently switching to another compositor or clipboard protocol.
                    if pump(&mut queue, &mut state).is_err() || state.finished { break; }
                    state.transfers.retain_mut(Transfer::advance);
                    match commands.recv_timeout(TICK) {
                        Ok(Command::Read(reply)) => { let _ = reply.send(read(&mut queue, &mut state)); }
                        Ok(Command::ReadPng(reply)) => {
                            let _ = reply.send(read_bytes(&mut queue, &mut state, &[PNG], MAX_PNG_BYTES));
                        }
                        Ok(Command::Write(data, reply)) => {
                            let source = manager.create_data_source(&qh, data.clone());
                            for (mime, _) in data.iter() { source.offer((*mime).into()); }
                            device.set_selection(Some(&source));
                            state.own = Some((source, data));
                            let result = queue.roundtrip(&mut state).map_err(|_| ()).and_then(|_| {
                                if state.finished || state.own.is_none() { Err(()) } else { Ok(()) }
                            });
                            let _ = reply.send(result);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                Ok(())
            }

            fn read(queue: &mut EventQueue<State>, state: &mut State) -> Result<Option<TextItem>, ()> {
                let owner = state.current.clone();
                let own = state.own.as_ref().map(|(source, _)| source.clone());
                let Some(text) = read_bytes(queue, state, &MIME_TYPES, MAX_TEXT_BYTES)?
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| ClipboardText::try_from(text).ok())
                else { return Ok(None); };
                let html = read_bytes(queue, state, &[HTML], MAX_TEXT_BYTES)
                    .ok().flatten()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|html| sanitize_fragment(&html).ok())
                    .and_then(|html| ClipboardText::try_from(html).ok());
                if state.current != owner || state.own.as_ref().map(|(source, _)| source) != own.as_ref() {
                    return Ok(None);
                }
                Ok(Some(TextItem { text, html }))
            }

            fn read_bytes(queue: &mut EventQueue<State>, state: &mut State, accept: &[&str],
                limit: usize) -> Result<Option<Vec<u8>>, ()> {
                if let Some((_, data)) = &state.own {
                    return Ok(data.iter().find(|(mime, bytes)| accept.contains(mime) && bytes.len() <= limit)
                        .map(|(_, bytes)| bytes.to_vec()));
                }
                let Some(offer) = &state.current else { return Ok(None); };
                let Some(mime) = state.offers.get(&offer.id()).and_then(|types|
                    accept.iter().find(|mime| types.iter().any(|value| value == **mime)))
                else { return Ok(None); };
                let (mut pipe, peer) = UnixStream::pair().map_err(|_| ())?;
                pipe.set_nonblocking(true).map_err(|_| ())?;
                offer.receive((*mime).into(), peer.as_fd());
                drop(peer);
                let mut bytes = Vec::new();
                let mut scratch = [0; 64 * 1024];
                let deadline = Instant::now() + TIMEOUT;
                loop {
                    if Instant::now() >= deadline || state.finished { return Err(()); }
                    pump(queue, state)?;
                    state.transfers.retain_mut(Transfer::advance);
                    match pipe.read(&mut scratch) {
                        Ok(0) => break,
                        Ok(n) if bytes.len() + n <= limit => bytes.extend_from_slice(&scratch[..n]),
                        Ok(_) => return Ok(None),
                        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => std::thread::sleep(TICK),
                        Err(_) => return Err(()),
                    }
                }
                Ok(Some(bytes))
            }
        }
    };
}

backend!(ext, "./protocols/ext-data-control-v1.xml",
    ext_data_control_manager_v1:ExtDataControlManagerV1,
    ext_data_control_device_v1:ExtDataControlDeviceV1,
    ext_data_control_source_v1:ExtDataControlSourceV1,
    ext_data_control_offer_v1:ExtDataControlOfferV1);
backend!(wlr, "./protocols/wlr-data-control-unstable-v1.xml",
    zwlr_data_control_manager_v1:ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1:ZwlrDataControlDeviceV1,
    zwlr_data_control_source_v1:ZwlrDataControlSourceV1,
    zwlr_data_control_offer_v1:ZwlrDataControlOfferV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated compositor with a data-control global"]
    fn native_wayland_clipboard_round_trip() {
        if std::env::var_os("FOSS_RDP_TEST_WAYLAND_CLIPBOARD").is_none() {
            return;
        }
        let first = WaylandClipboard::new().expect("first data-control client");
        let second = WaylandClipboard::new().expect("second data-control client");
        let wait_for = |client: &WaylandClipboard, expected: ClipboardText| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if client.read() == Ok(Some(expected.clone())) {
                    return;
                }
                std::thread::sleep(TICK);
            }
            panic!("Wayland clipboard did not reach the expected value");
        };
        let unicode = ClipboardText::try_from("héllo Wayland 📝\n\n".to_owned()).unwrap();
        first.write(&unicode).expect("claim Wayland clipboard");
        wait_for(&second, unicode);
        let large = ClipboardText::try_from("é".repeat(MAX_TEXT_BYTES / 2)).unwrap();
        second.write(&large).expect("replace Wayland clipboard");
        wait_for(&first, large);

        let rich = TextItem {
            text: ClipboardText::try_from("formatted".to_owned()).unwrap(),
            html: Some(ClipboardText::try_from("<b>formatted</b>".to_owned()).unwrap()),
        };
        first.write_item(&rich).expect("publish Wayland HTML");
        wait_for(&second, rich.text.clone());
        assert_eq!(second.read_item(), Ok(Some(rich)));

        use foss_rdp_protocol::clipboard_png::{encode_clipboard_png, RgbaImage};
        let pixels = vec![10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 0];
        let png = encode_clipboard_png(&RgbaImage {
            width: 3,
            height: 1,
            rgba: pixels.clone(),
        })
        .unwrap();
        second.write_png(&png).expect("publish Wayland PNG");
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(Some(bytes)) = first.read_png() {
                let decoded = decode_clipboard_png(&bytes).unwrap();
                assert_eq!((decoded.width, decoded.height), (3, 1));
                assert_eq!(decoded.rgba, pixels);
                assert_eq!(first.read(), Ok(None));
                break;
            }
            assert!(Instant::now() < deadline, "Wayland PNG never arrived");
            std::thread::sleep(TICK);
        }
    }
}
