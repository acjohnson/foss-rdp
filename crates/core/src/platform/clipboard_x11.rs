//! X11 CLIPBOARD selection owner and reader; no desktop helper processes.
use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};
use foss_rdp_protocol::clipboard_html::{sanitize_fragment, MAX_HTML_BYTES};
use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, Property,
    SelectionNotifyEvent, SelectionRequestEvent, Window, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

const DEADLINE: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_millis(5);

type HtmlItem = (ClipboardText, String);
type Reply<T> = SyncSender<Result<T, ()>>;
enum Command {
    Read(Reply<Option<ClipboardText>>),
    Write(ClipboardText, Option<String>, Reply<()>),
    ReadHtml(Reply<Option<HtmlItem>>),
    ReadPng(Reply<Option<Vec<u8>>>),
    WritePng(Vec<u8>, Reply<()>),
}

#[derive(Clone)]
pub(super) struct X11Clipboard(SyncSender<Command>);
impl X11Clipboard {
    pub(super) fn new() -> Option<Self> {
        Self::for_display(None)
    }

    pub(super) fn for_display(display: Option<String>) -> Option<Self> {
        let (sender, commands) = mpsc::sync_channel(1);
        let (ready, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("foss-rdp-x11-clipboard".into())
            .spawn(move || {
                let Ok(mut clipboard) = Selection::connect(display.as_deref()) else {
                    return;
                };
                if ready.send(()).is_ok() {
                    clipboard.run(&commands);
                }
            })
            .ok()?;
        result.recv_timeout(DEADLINE).ok()?;
        Some(Self(sender))
    }

    pub(super) fn read(&self) -> Result<Option<ClipboardText>, ()> {
        let (reply, result) = mpsc::sync_channel(1);
        self.0.try_send(Command::Read(reply)).map_err(|_| ())?;
        result.recv_timeout(DEADLINE + DEADLINE).map_err(|_| ())?
    }

    pub(super) fn write(&self, text: &ClipboardText) -> Result<(), ()> {
        let (reply, result) = mpsc::sync_channel(1);
        self.0
            .try_send(Command::Write(text.clone(), None, reply))
            .map_err(|_| ())?;
        result.recv_timeout(DEADLINE + DEADLINE).map_err(|_| ())?
    }

    pub(super) fn read_html(&self) -> Result<Option<HtmlItem>, ()> {
        let (reply, result) = mpsc::sync_channel(1);
        self.0.try_send(Command::ReadHtml(reply)).map_err(|_| ())?;
        result.recv_timeout(DEADLINE * 4).map_err(|_| ())?
    }

    pub(super) fn write_html(&self, text: &ClipboardText, html: &str) -> Result<(), ()> {
        let html = sanitize_fragment(html).map_err(|_| ())?;
        let (reply, result) = mpsc::sync_channel(1);
        self.0
            .try_send(Command::Write(text.clone(), Some(html), reply))
            .map_err(|_| ())?;
        result.recv_timeout(DEADLINE * 2).map_err(|_| ())?
    }

    pub(super) fn read_png(&self) -> Result<Option<Vec<u8>>, ()> {
        let (reply, result) = mpsc::sync_channel(1);
        self.0.try_send(Command::ReadPng(reply)).map_err(|_| ())?;
        result.recv_timeout(DEADLINE * 3).map_err(|_| ())?
    }

    pub(super) fn write_png(&self, data: &[u8]) -> Result<(), ()> {
        decode_clipboard_png(data).map_err(|_| ())?;
        let (reply, result) = mpsc::sync_channel(1);
        self.0
            .try_send(Command::WritePng(data.to_vec(), reply))
            .map_err(|_| ())?;
        result.recv_timeout(DEADLINE * 2).map_err(|_| ())?
    }
}

struct Selection {
    conn: RustConnection,
    root: Window,
    window: Window,
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    mime: Atom,
    html_target: Atom,
    png_target: Atom,
    incr: Atom,
    property: Atom,
    text: Option<ClipboardText>,
    html: Option<String>,
    png: Option<Vec<u8>>,
}

impl Selection {
    fn connect(display: Option<&str>) -> Result<Self, ()> {
        let (conn, screen) = x11rb::connect(display).map_err(|_| ())?;
        let root = conn.setup().roots[screen].root;
        let window = window(&conn, root)?;
        let atom = |name: &[u8]| -> Result<Atom, ()> {
            Ok(conn
                .intern_atom(false, name)
                .map_err(|_| ())?
                .reply()
                .map_err(|_| ())?
                .atom)
        };
        Ok(Self {
            root,
            window,
            clipboard: atom(b"CLIPBOARD")?,
            targets: atom(b"TARGETS")?,
            utf8: atom(b"UTF8_STRING")?,
            mime: atom(b"text/plain;charset=utf-8")?,
            html_target: atom(b"text/html")?,
            png_target: atom(b"image/png")?,
            incr: atom(b"INCR")?,
            property: atom(b"FOSS_RDP_CLIPBOARD")?,
            conn,
            text: None,
            html: None,
            png: None,
        })
    }

    fn run(&mut self, commands: &Receiver<Command>) {
        loop {
            match commands.recv_timeout(TICK) {
                Ok(Command::Read(reply)) => {
                    let _ = reply.send(self.read());
                }
                Ok(Command::Write(text, html, reply)) => {
                    let _ = reply.send(self.write(text, html));
                }
                Ok(Command::ReadHtml(reply)) => {
                    let _ = reply.send(self.read_html());
                }
                Ok(Command::ReadPng(reply)) => {
                    let _ = reply.send(self.read_png());
                }
                Ok(Command::WritePng(png, reply)) => {
                    let _ = reply.send(self.write_png(png));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(event)) => self.event(event),
                    Ok(None) => break,
                    Err(_) => return,
                }
            }
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::SelectionRequest(request) if request.selection == self.clipboard => {
                self.serve(request);
            }
            Event::SelectionClear(clear) if clear.selection == self.clipboard => {
                self.text = None;
                self.html = None;
                self.png = None;
            }
            _ => {}
        }
    }

    fn serve(&self, request: SelectionRequestEvent) {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let accepted = if request.target == self.targets {
            let mut targets = vec![self.targets];
            if self.text.is_some() {
                targets.extend([self.utf8, self.mime]);
            }
            if self.html.is_some() {
                targets.push(self.html_target);
            }
            if self.png.is_some() {
                targets.push(self.png_target);
            }
            targets.len() > 1
                && self
                    .conn
                    .change_property32(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        AtomEnum::ATOM,
                        &targets,
                    )
                    .ok()
                    .is_some_and(|cookie| cookie.check().is_ok())
        } else if request.target == self.png_target {
            self.png
                .as_deref()
                .is_some_and(|bytes| self.serve_bytes(request, property, bytes))
        } else if request.target == self.html_target {
            self.html
                .as_deref()
                .is_some_and(|html| self.serve_bytes(request, property, html.as_bytes()))
        } else if request.target == self.utf8 || request.target == self.mime {
            self.text.as_ref().is_some_and(|text| {
                self.serve_bytes(request, property, String::from(text.clone()).as_bytes())
            })
        } else {
            false
        };
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if accepted { property } else { NONE },
        };
        let _ = self
            .conn
            .send_event(false, request.requestor, EventMask::NO_EVENT, notify);
        let _ = self.conn.flush();
    }

    fn serve_bytes(&self, request: SelectionRequestEvent, property: Atom, data: &[u8]) -> bool {
        // Split ChangeProperty requests below the core X11 request size limit.
        // Publish SelectionNotify only after the complete property exists.
        let mut remaining = data;
        let mut mode = PropMode::REPLACE;
        loop {
            let (chunk, rest) = remaining.split_at(remaining.len().min(32 * 1024));
            if !self
                .conn
                .change_property8(mode, request.requestor, property, request.target, chunk)
                .ok()
                .is_some_and(|cookie| cookie.check().is_ok())
            {
                let _ = self.conn.delete_property(request.requestor, property);
                return false;
            }
            if rest.is_empty() {
                return true;
            }
            mode = PropMode::APPEND;
            remaining = rest;
        }
    }

    fn owner(&self) -> Result<Window, ()> {
        Ok(self
            .conn
            .get_selection_owner(self.clipboard)
            .map_err(|_| ())?
            .reply()
            .map_err(|_| ())?
            .owner)
    }

    fn write(&mut self, text: ClipboardText, html: Option<String>) -> Result<(), ()> {
        self.claim()?;
        self.text = Some(text);
        self.html = html;
        self.png = None;
        Ok(())
    }

    fn write_png(&mut self, png: Vec<u8>) -> Result<(), ()> {
        self.claim()?;
        self.text = None;
        self.html = None;
        self.png = Some(png);
        Ok(())
    }

    fn claim(&mut self) -> Result<(), ()> {
        // Drain old ownership events before re-acquiring the selection.
        while let Some(event) = self.conn.poll_for_event().map_err(|_| ())? {
            self.event(event);
        }
        self.conn
            .set_selection_owner(self.window, self.clipboard, CURRENT_TIME)
            .map_err(|_| ())?
            .check()
            .map_err(|_| ())?;
        if self.owner()? != self.window {
            return Err(());
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Option<ClipboardText>, ()> {
        let owner = self.owner()?;
        if owner == NONE {
            return Ok(None);
        }
        if owner == self.window {
            return Ok(self.text.clone());
        }
        // A distinct requestor per read prevents a late reply to a timed-out
        // conversion from being mistaken for the next clipboard observation.
        let requestor = window(&self.conn, self.root)?;
        let result = self.convert(requestor, self.utf8).and_then(|value| {
            if value.is_some() {
                Ok(value)
            } else {
                self.convert(requestor, self.mime)
            }
        });
        let _ = self.conn.destroy_window(requestor);
        let _ = self.conn.flush();
        result
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
        let owner = self.owner()?;
        if owner == NONE {
            return Ok(None);
        }
        if owner == self.window {
            return Ok(self.png.clone());
        }
        let requestor = window(&self.conn, self.root)?;
        let png = self.convert_bytes(requestor, self.png_target, MAX_PNG_BYTES);
        let _ = self.conn.destroy_window(requestor);
        let _ = self.conn.flush();
        if self.owner()? != owner {
            return Ok(None);
        }
        let Some(png) = png? else {
            return Ok(None);
        };
        decode_clipboard_png(&png).map_err(|_| ())?;
        Ok(Some(png))
    }

    fn read_html(&mut self) -> Result<Option<HtmlItem>, ()> {
        let owner = self.owner()?;
        if owner == NONE {
            return Ok(None);
        }
        if owner == self.window {
            return Ok(self.text.clone().zip(self.html.clone()));
        }
        let Some(text) = self.read()? else {
            return Ok(None);
        };
        let requestor = window(&self.conn, self.root)?;
        let bytes = self.convert_bytes(requestor, self.html_target, MAX_HTML_BYTES);
        let _ = self.conn.destroy_window(requestor);
        let _ = self.conn.flush();
        if self.owner()? != owner {
            return Ok(None);
        }
        Ok(bytes?
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|html| sanitize_fragment(&html).ok())
            .map(|html| (text, html)))
    }

    fn convert(&mut self, requestor: Window, target: Atom) -> Result<Option<ClipboardText>, ()> {
        Ok(self
            .convert_bytes(requestor, target, MAX_TEXT_BYTES)?
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| ClipboardText::try_from(text).ok()))
    }

    fn convert_bytes(
        &mut self,
        requestor: Window,
        target: Atom,
        limit: usize,
    ) -> Result<Option<Vec<u8>>, ()> {
        self.conn
            .convert_selection(
                requestor,
                self.clipboard,
                target,
                self.property,
                CURRENT_TIME,
            )
            .map_err(|_| ())?;
        self.conn.flush().map_err(|_| ())?;
        let deadline = Instant::now() + DEADLINE;
        loop {
            match self.next_event(deadline)? {
                Event::SelectionNotify(event)
                    if event.requestor == requestor && event.target == target =>
                {
                    if event.property != self.property {
                        return Ok(None);
                    }
                    break;
                }
                event => self.event(event),
            }
        }
        let chunk = self.property(requestor, limit)?;
        let bytes = if chunk.type_ == self.incr {
            let mut bytes = Vec::new();
            loop {
                match self.next_event(deadline)? {
                    Event::PropertyNotify(event)
                        if event.window == requestor
                            && event.atom == self.property
                            && event.state == Property::NEW_VALUE =>
                    {
                        let chunk = self.property(requestor, limit)?;
                        if chunk.type_ != target
                            || chunk.format != 8
                            || chunk.bytes_after != 0
                            || bytes.len() + chunk.value.len() > limit
                        {
                            return Err(());
                        }
                        if chunk.value.is_empty() {
                            break;
                        }
                        bytes.extend(chunk.value);
                    }
                    event => self.event(event),
                }
            }
            bytes
        } else {
            if chunk.type_ != target
                || chunk.format != 8
                || chunk.bytes_after != 0
                || chunk.value.len() > limit
            {
                return Err(());
            }
            chunk.value
        };
        Ok(Some(bytes))
    }

    fn next_event(&self, deadline: Instant) -> Result<Event, ()> {
        while Instant::now() < deadline {
            if let Some(event) = self.conn.poll_for_event().map_err(|_| ())? {
                return Ok(event);
            }
            std::thread::sleep(TICK);
        }
        Err(())
    }

    fn property(
        &self,
        requestor: Window,
        limit: usize,
    ) -> Result<x11rb::protocol::xproto::GetPropertyReply, ()> {
        self.conn
            .get_property(
                true,
                requestor,
                self.property,
                AtomEnum::ANY,
                0,
                (limit / 4 + 1) as u32,
            )
            .map_err(|_| ())?
            .reply()
            .map_err(|_| ())
    }
}

fn window(conn: &RustConnection, root: Window) -> Result<Window, ()> {
    let window = conn.generate_id().map_err(|_| ())?;
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .map_err(|_| ())?
    .check()
    .map_err(|_| ())?;
    Ok(window)
}
