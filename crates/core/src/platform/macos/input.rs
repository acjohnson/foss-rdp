//! Accessibility-gated CGEvent injection. Never requests trust remotely.
use crate::{
    input::{InputConnection, InputError, InputInjector},
    platform::macos_keys,
};
use foss_rdp_protocol::InputEvent;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    sync::atomic::Ordering,
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    size: Size,
}
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: *const c_void);
    fn CFDataGetBytePtr(value: *const c_void) -> *const u8;
}
#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, property: *const c_void) -> *const c_void;
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        max: usize,
        actual: *mut usize,
        chars: *mut u16,
    ) -> i32;
}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGEventSourceFlagsState(source: i32) -> u64;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGDisplayIsActive(display: u32) -> bool;
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *const c_void) -> Point;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        kind: u32,
        point: Point,
        button: u32,
    ) -> *mut c_void;
    fn CGEventCreateScrollWheelEvent(
        source: *const c_void,
        units: u32,
        wheels: u32,
        ...
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventGetFlags(event: *const c_void) -> u64;
    fn CGEventPost(tap: u32, event: *const c_void);
}
fn denied() -> InputError {
    InputError::PermissionDenied(
        "Enable Accessibility for the server/terminal locally in System Settings".into(),
    )
}
fn trusted() -> Result<(), InputError> {
    if unsafe { AXIsProcessTrusted() } {
        Ok(())
    } else {
        Err(denied())
    }
}
fn keycode(symbol: u32) -> Result<u16, InputError> {
    if let Some(code) = macos_keys::special_key(symbol) {
        return Ok(code);
    }
    let wanted = macos_keys::unicode(symbol)
        .ok_or_else(|| InputError::Failed(format!("unsupported keysym {symbol:#x}")))?;
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return Err(InputError::Failed("no current keyboard layout".into()));
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let mut found = None;
        if !data.is_null() {
            let layout = CFDataGetBytePtr(data);
            if !layout.is_null() {
                'keys: for modifier in [0, 2, 8, 10] {
                    for key in 0..128 {
                        let mut dead = 0;
                        let mut count = 0;
                        let mut chars = [0u16; 4];
                        if UCKeyTranslate(
                            layout.cast(),
                            key,
                            3,
                            modifier,
                            LMGetKbdType() as u32,
                            1,
                            &mut dead,
                            chars.len(),
                            &mut count,
                            chars.as_mut_ptr(),
                        ) == 0
                            && count <= chars.len()
                        {
                            let text = String::from_utf16_lossy(&chars[..count]);
                            if text == wanted.to_string() {
                                found = Some(key);
                                break 'keys;
                            }
                        }
                    }
                }
            }
        }
        CFRelease(source);
        found.ok_or_else(|| {
            InputError::Failed(format!(
                "keysym {symbol:#x} absent from current keyboard layout"
            ))
        })
    }
}
fn flags(modifiers: u8) -> u64 {
    ((modifiers & 1 != 0) as u64) << 17
        | ((modifiers & 2 != 0) as u64) << 18
        | ((modifiers & 4 != 0) as u64) << 19
        | ((modifiers & 8 != 0) as u64) << 20
        | ((modifiers & 16 != 0) as u64) << 16
}
fn event_flags(original: u64, modifiers: u8) -> u64 {
    // Preserve key-class metadata (numeric keypad/function) and mouse flags;
    // replace only CapsLock/Shift/Control/Option/Command with our tracked state.
    (original & !(0x1f << 16)) | flags(modifiers)
}
fn post(event: *mut c_void, modifiers: u8) -> Result<(), InputError> {
    if event.is_null() {
        return Err(InputError::Failed("CGEvent allocation failed".into()));
    }
    unsafe {
        CGEventSetFlags(event, event_flags(CGEventGetFlags(event), modifiers));
        CGEventPost(0, event);
        CFRelease(event);
    }
    Ok(())
}
fn release_held(
    keys: &BTreeMap<u32, u16>,
    buttons: &BTreeSet<u32>,
    pointer: Point,
    caps: u8,
    mut emit: impl FnMut(*mut c_void, u8) -> Result<(), InputError>,
) -> Result<(), InputError> {
    let mut failed = false;
    for code in keys.values() {
        failed |= emit(
            unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), *code, false) },
            caps,
        )
        .is_err();
    }
    for button in buttons {
        let kind = match button {
            0 => 2,
            1 => 4,
            _ => 26,
        };
        failed |= emit(
            unsafe { CGEventCreateMouseEvent(std::ptr::null(), kind, pointer, *button) },
            caps,
        )
        .is_err();
    }
    if failed {
        Err(InputError::Failed(
            "held-input release allocation failed".into(),
        ))
    } else {
        Ok(())
    }
}
pub(super) struct NativeInput {
    display: u32,
    bounds: Rect,
    pointer: Point,
    keys: BTreeMap<u32, u16>,
    buttons: BTreeSet<u32>,
    modifiers: u8,
    caps: u8,
    connection: Option<InputConnection>,
}
impl NativeInput {
    pub(super) fn open(connection: Option<InputConnection>) -> Result<Self, InputError> {
        trusted()?;
        let display = match &connection {
            Some(connection) => connection
                .monitor
                .as_ref()
                .and_then(|m| m.mapping_id.as_ref())
                .and_then(|id| id.strip_prefix("coregraphics:"))
                .and_then(|id| id.parse().ok())
                .ok_or_else(|| {
                    InputError::Failed("capture did not identify its macOS display".into())
                })?,
            None => unsafe { CGMainDisplayID() },
        };
        let bounds = unsafe { CGDisplayBounds(display) };
        if [
            bounds.origin.x,
            bounds.origin.y,
            bounds.size.width,
            bounds.size.height,
        ]
        .iter()
        .any(|value| !value.is_finite())
            || bounds.size.width < 1.0
            || bounds.size.height < 1.0
        {
            return Err(InputError::Failed(
                "captured display has empty bounds".into(),
            ));
        }
        // A button without a preceding remote move must use the current cursor,
        // not click the display's top-left corner. Keep subsequent remote moves
        // ordered locally instead of racing asynchronous CGEventPost queries.
        let event = unsafe { CGEventCreate(std::ptr::null()) };
        if event.is_null() {
            return Err(InputError::Failed("cannot read current pointer".into()));
        }
        let mut pointer = unsafe { CGEventGetLocation(event) };
        unsafe {
            CFRelease(event);
        }
        if !pointer.x.is_finite() || !pointer.y.is_finite() {
            return Err(InputError::Failed("invalid current pointer".into()));
        }
        pointer.x = pointer
            .x
            .clamp(bounds.origin.x, bounds.origin.x + bounds.size.width - 1.0);
        pointer.y = pointer
            .y
            .clamp(bounds.origin.y, bounds.origin.y + bounds.size.height - 1.0);
        let caps = if unsafe { CGEventSourceFlagsState(0) } & (1 << 16) != 0 {
            16
        } else {
            0
        };
        Ok(Self {
            display,
            bounds,
            pointer,
            keys: BTreeMap::new(),
            buttons: BTreeSet::new(),
            modifiers: caps,
            caps,
            connection,
        })
    }
    fn check(&self) -> Result<(), InputError> {
        trusted()?;
        if self
            .connection
            .as_ref()
            .is_some_and(|c| c.cancelled.load(Ordering::Acquire))
        {
            return Err(InputError::Failed("input connection cancelled".into()));
        }
        let bounds = unsafe { CGDisplayBounds(self.display) };
        if !unsafe { CGDisplayIsActive(self.display) }
            || bounds.origin.x != self.bounds.origin.x
            || bounds.origin.y != self.bounds.origin.y
            || bounds.size.width != self.bounds.size.width
            || bounds.size.height != self.bounds.size.height
        {
            return Err(InputError::Failed(
                "capture display geometry changed; reauthorize input".into(),
            ));
        }
        Ok(())
    }
}
impl InputInjector for NativeInput {
    fn backend_name(&self) -> &'static str {
        "cgevent"
    }
    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        self.check()?;
        match *event {
            InputEvent::Key {
                keysym,
                pressed,
                modifiers,
            } => {
                let code = match self.keys.get(&keysym) {
                    Some(code) => *code,
                    None => keycode(keysym)?,
                };
                // CapsLock is a toggle, absent from the four wire modifier bits.
                // Preserve its state on both down and up, rather than clearing it
                // on every subsequent event or toggling again on auto-repeat.
                let caps = if keysym == 0xffe5 && pressed && !self.keys.contains_key(&keysym) {
                    self.caps ^ 16
                } else {
                    self.caps
                };
                let modifiers = (modifiers & 15) | caps;
                post(
                    unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), code, pressed) },
                    modifiers,
                )?;
                self.caps = caps;
                self.modifiers = modifiers;
                if pressed {
                    self.keys.insert(keysym, code);
                } else {
                    self.keys.remove(&keysym);
                }
            }
            InputEvent::PointerMove { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return Err(InputError::Failed("nonfinite pointer".into()));
                }
                self.pointer = Point {
                    x: self.bounds.origin.x
                        + x.clamp(0.0, 1.0) as f64 * (self.bounds.size.width - 1.0),
                    y: self.bounds.origin.y
                        + y.clamp(0.0, 1.0) as f64 * (self.bounds.size.height - 1.0),
                };
                let button = self.buttons.iter().next().copied().unwrap_or(0);
                let kind = if self.buttons.is_empty() {
                    5
                } else {
                    match button {
                        0 => 6,
                        1 => 7,
                        _ => 27,
                    }
                };
                post(
                    unsafe {
                        CGEventCreateMouseEvent(std::ptr::null(), kind, self.pointer, button)
                    },
                    self.modifiers,
                )?;
            }
            InputEvent::PointerButton { button, pressed } => {
                let button = match button {
                    1 => 0,
                    2 => 2,
                    3 => 1,
                    4 => 3,
                    5 => 4,
                    _ => return Err(InputError::Failed("unsupported mouse button".into())),
                };
                let kind = match (button, pressed) {
                    (0, true) => 1,
                    (0, false) => 2,
                    (1, true) => 3,
                    (1, false) => 4,
                    (_, true) => 25,
                    (_, false) => 26,
                };
                post(
                    unsafe {
                        CGEventCreateMouseEvent(std::ptr::null(), kind, self.pointer, button)
                    },
                    self.modifiers,
                )?;
                if pressed {
                    self.buttons.insert(button);
                } else {
                    self.buttons.remove(&button);
                }
            }
            InputEvent::Wheel { dx, dy } => {
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(InputError::Failed("nonfinite scroll".into()));
                }
                post(
                    unsafe {
                        CGEventCreateScrollWheelEvent(
                            std::ptr::null(),
                            0,
                            2,
                            (-dy).clamp(-10000.0, 10000.0).round() as i32,
                            (-dx).clamp(-10000.0, 10000.0).round() as i32,
                        )
                    },
                    self.modifiers,
                )?;
            }
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<(), InputError> {
        self.check()
    }
    fn release_all(&mut self) -> Result<(), InputError> {
        // Try releases even after cancellation/revocation; the OS may reject
        // them, but we must never silently claim a retained session is safe.
        let permitted = trusted();
        let released = release_held(&self.keys, &self.buttons, self.pointer, self.caps, post);
        permitted?;
        trusted()?;
        released?;
        self.keys.clear();
        self.buttons.clear();
        self.modifiers = self.caps;
        Ok(())
    }
}
impl Drop for NativeInput {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_flags_match_protocol_modifiers() {
        for mask in 0..16 {
            assert_eq!(flags(mask), (mask as u64) << 17);
            let class_flags = (1 << 21) | (1 << 23) | (1 << 8);
            assert_eq!(
                event_flags(class_flags | (0x1f << 16), mask),
                class_flags | flags(mask)
            );
            assert_eq!(flags(mask | 16), ((mask as u64) << 17) | (1 << 16));
        }
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventGetIntegerValueField(event: *const c_void, field: u32) -> i64;
        fn CGEventGetType(event: *const c_void) -> u32;
        fn CGEventGetFlags(event: *const c_void) -> u64;
    }
    #[test]
    fn native_event_fixtures_cover_key_releases_and_all_buttons_without_posting() {
        // These are native event-object fixtures, NOT granted OS injection.
        unsafe {
            for symbol in 0..=0xffff {
                let Some(code) = macos_keys::special_key(symbol) else {
                    continue;
                };
                for down in [true, false] {
                    let event = CGEventCreateKeyboardEvent(std::ptr::null(), code, down);
                    assert!(!event.is_null());
                    assert_eq!(CGEventGetIntegerValueField(event, 9), code as i64);
                    CGEventSetFlags(event, flags(15));
                    assert_eq!(CGEventGetFlags(event), flags(15));
                    CFRelease(event);
                }
            }
            for button in 0..5 {
                let kind = match button {
                    0 => 2,
                    1 => 4,
                    _ => 26,
                };
                let event = CGEventCreateMouseEvent(
                    std::ptr::null(),
                    kind,
                    Point { x: 50.0, y: 80.0 },
                    button,
                );
                assert!(!event.is_null());
                assert_eq!(CGEventGetType(event), kind);
                assert_eq!(CGEventGetIntegerValueField(event, 3), button as i64);
                CFRelease(event);
            }
        }
        println!("CG_EVENT_OBJECT_FIXTURES_CHECKED_NO_POSTING");
    }
    #[test]
    fn held_release_constructs_all_ups_even_after_one_failure_without_posting() {
        let keys: BTreeMap<_, _> = (0..=0xffff)
            .filter_map(|symbol| macos_keys::special_key(symbol).map(|code| (symbol, code)))
            .collect();
        let buttons = (0..5).collect();
        let mut count = 0;
        let result = release_held(
            &keys,
            &buttons,
            Point { x: 20.0, y: 30.0 },
            0,
            |event, modifiers| {
                assert_eq!(modifiers, 0);
                assert!(!event.is_null());
                let kind = unsafe { CGEventGetType(event) };
                assert!(
                    [11, 12, 2, 4, 26].contains(&kind),
                    "not a release event: {kind}"
                );
                unsafe {
                    CFRelease(event);
                }
                count += 1;
                if count == 1 {
                    Err(InputError::Failed("injected emit failure".into()))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(count, keys.len() + 5);
        release_held(
            &keys,
            &buttons,
            Point { x: 20.0, y: 30.0 },
            16,
            |event, modifiers| {
                assert_eq!(
                    modifiers, 16,
                    "release must preserve CapsLock but no held modifiers"
                );
                assert!(!event.is_null());
                unsafe {
                    CFRelease(event);
                }
                Ok(())
            },
        )
        .unwrap();
    }
    #[test]
    fn denied_accessibility_never_prompts() {
        if std::env::var_os("FOSS_RDP_TEST_CAPTURE_DENIED").is_some() {
            assert!(!unsafe { AXIsProcessTrusted() });
            assert!(matches!(
                NativeInput::open(None),
                Err(InputError::PermissionDenied(_))
            ));
            println!("INPUT_NATIVE_DENIAL_CHECKED");
        }
    }
}
