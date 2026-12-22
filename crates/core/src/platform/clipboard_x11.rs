//! X11 CLIPBOARD selection owner and reader; no desktop helper processes.
use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};
use foss_rdp_protocol::clipboard_html::{sanitize_fragment, MAX_HTML_BYTES};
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
}

#[derive(Clone)]
pub(super) struct X11Clipboard(SyncSender<Command>);
impl X11Clipboard {
    pub(super) fn new() -> Option<Self> {
        let (sender, commands) = mpsc::sync_channel(1);
        let (ready, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("foss-rdp-x11-clipboard".into())
            .spawn(move || {
                let Ok(mut clipboard) = Selection::connect() else {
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
    incr: Atom,
    property: Atom,
    text: Option<ClipboardText>,
    html: Option<String>,
}

impl Selection {
    fn connect() -> Result<Self, ()> {
        let (conn, screen) = x11rb::connect(None).map_err(|_| ())?;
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
            incr: atom(b"INCR")?,
            property: atom(b"FOSS_RDP_CLIPBOARD")?,
            conn,
            text: None,
            html: None,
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
        let mut accepted = false;
        if let Some(text) = &self.text {
            if request.target == self.targets {
                let mut targets = vec![self.targets, self.utf8, self.mime];
                if self.html.is_some() {
                    targets.push(self.html_target);
                }
                accepted = self
                    .conn
                    .change_property32(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        AtomEnum::ATOM,
                        &targets,
                    )
                    .ok()
                    .is_some_and(|cookie| cookie.check().is_ok());
            } else if request.target == self.html_target {
                if let Some(html) = &self.html {
                    accepted = self
                        .conn
                        .change_property8(
                            PropMode::REPLACE,
                            request.requestor,
                            property,
                            request.target,
                            html.as_bytes(),
                        )
                        .ok()
                        .is_some_and(|cookie| cookie.check().is_ok());
                }
            } else if request.target == self.utf8 || request.target == self.mime {
                let value = String::from(text.clone());
                accepted = self
                    .conn
                    .change_property8(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        request.target,
                        value.as_bytes(),
                    )
                    .ok()
                    .is_some_and(|cookie| cookie.check().is_ok());
            }
        }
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
        self.text = Some(text);
        self.html = html;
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
