//! Compile the compositor's XKB keymap into the lookup needed for remote input.
//!
//! The protocol carries X11 keysyms, while the virtual-keyboard protocol
//! requires evdev keycodes and XKB modifier masks. This helper does not create
//! a virtual device or inject input.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr;

use crate::input::modifiers;

// The functions below are the stable libxkbcommon C API. CompiledKeymap owns
// plain Rust data; no XKB pointer crosses threads or escapes compile().
#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_context_new(flags: u32) -> *mut c_void;
    fn xkb_context_unref(context: *mut c_void);
    fn xkb_keymap_new_from_string(
        context: *mut c_void,
        string: *const c_char,
        format: u32,
        flags: u32,
    ) -> *mut c_void;
    fn xkb_keymap_unref(keymap: *mut c_void);
    fn xkb_keymap_num_layouts(keymap: *mut c_void) -> u32;
    fn xkb_keymap_min_keycode(keymap: *mut c_void) -> u32;
    fn xkb_keymap_max_keycode(keymap: *mut c_void) -> u32;
    fn xkb_keymap_num_levels_for_key(keymap: *mut c_void, key: u32, layout: u32) -> u32;
    fn xkb_keymap_key_get_syms_by_level(
        keymap: *mut c_void,
        key: u32,
        layout: u32,
        level: u32,
        syms_out: *mut *const u32,
    ) -> c_int;
    fn xkb_keymap_mod_get_index(keymap: *mut c_void, name: *const c_char) -> u32;
}

struct Context(*mut c_void);
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: a Context owns exactly one non-null libxkbcommon reference.
        unsafe { xkb_context_unref(self.0) };
    }
}

struct Keymap(*mut c_void);
impl Drop for Keymap {
    fn drop(&mut self) {
        // SAFETY: a Keymap owns exactly one non-null libxkbcommon reference.
        unsafe { xkb_keymap_unref(self.0) };
    }
}

/// A resolved map for a single XKB layout.
pub(super) struct CompiledKeymap {
    keycodes: HashMap<u32, u32>,
    modifier_masks: [u32; 4],
    caps_lock_mask: u32,
    num_lock_mask: u32,
}

impl CompiledKeymap {
    /// Parse a compositor-supplied XKB text-v1 keymap, including its NUL.
    /// Fail closed on invalid text, unsupported multiple layouts or missing
    /// required modifier names. Only base and Shift levels are supported.
    pub(super) fn compile(bytes: &[u8]) -> Result<Self, String> {
        const MAX_KEYMAP_BYTES: usize = 4 * 1024 * 1024;
        if bytes.is_empty() || bytes.len() > MAX_KEYMAP_BYTES || bytes.last() != Some(&0) {
            return Err("invalid or oversized Wayland keyboard keymap".into());
        }
        let text = CString::new(&bytes[..bytes.len() - 1])
            .map_err(|_| "keyboard keymap contains an embedded NUL")?;
        // SAFETY: zero is XKB_CONTEXT_NO_FLAGS and no borrowed pointer is
        // retained beyond the Context guard's lifetime.
        let raw_context = unsafe { xkb_context_new(0) };
        if raw_context.is_null() {
            return Err("cannot create XKB context".into());
        }
        let context = Context(raw_context);
        // SAFETY: context is valid, text is NUL-terminated; 1 is TEXT_V1 and
        // 0 is XKB_KEYMAP_COMPILE_NO_FLAGS.
        let raw_keymap = unsafe { xkb_keymap_new_from_string(context.0, text.as_ptr(), 1, 0) };
        if raw_keymap.is_null() {
            return Err("cannot parse compositor keyboard keymap".into());
        }
        let keymap = Keymap(raw_keymap);
        // SAFETY: keymap is a live libxkbcommon reference.
        let layouts = unsafe { xkb_keymap_num_layouts(keymap.0) };
        if layouts != 1 {
            return Err(format!(
                "keyboard has {layouts} layouts; exactly one is supported"
            ));
        }
        // SAFETY: keymap is a live libxkbcommon reference.
        let (min, max) = unsafe {
            (
                xkb_keymap_min_keycode(keymap.0),
                xkb_keymap_max_keycode(keymap.0),
            )
        };
        if min > max || max > 4096 {
            return Err("invalid keyboard keycode range".into());
        }
        let mut keycodes = HashMap::new();
        // Prefer an unshifted binding if the same keysym appears at several
        // levels. Store evdev keycodes (XKB keycodes include an offset of 8).
        for level in 0..2 {
            for code in min.max(8)..=max {
                // SAFETY: keymap is live and code/layout are bounded above.
                let levels = unsafe { xkb_keymap_num_levels_for_key(keymap.0, code, 0) };
                if level >= levels {
                    continue;
                }
                let mut syms = ptr::null();
                // SAFETY: syms points to an output slot and libxkbcommon
                // returns a borrowed array valid while keymap remains alive.
                let count = unsafe {
                    xkb_keymap_key_get_syms_by_level(keymap.0, code, 0, level, &mut syms)
                };
                if count <= 0 || syms.is_null() {
                    continue;
                }
                if count > 64 {
                    return Err("invalid XKB keysym count".into());
                }
                // SAFETY: libxkbcommon returned `count` valid entries and the
                // array is borrowed only until the next library call.
                let values = unsafe { std::slice::from_raw_parts(syms, count as usize) };
                for &symbol in values {
                    if symbol != 0 {
                        keycodes.entry(symbol).or_insert(code - 8);
                    }
                }
            }
        }
        let mask = |name: &str| -> Option<u32> {
            let name = CString::new(name).ok()?;
            // SAFETY: keymap is live and the name is NUL-terminated.
            let index = unsafe { xkb_keymap_mod_get_index(keymap.0, name.as_ptr()) };
            (index < 32).then(|| 1u32 << index)
        };
        let modifier_masks = [
            mask("Shift").ok_or("missing XKB Shift modifier")?,
            mask("Control").ok_or("missing XKB Control modifier")?,
            mask("Mod1").ok_or("missing XKB Alt modifier")?,
            mask("Mod4").ok_or("missing XKB Meta modifier")?,
        ];
        Ok(Self {
            keycodes,
            modifier_masks,
            caps_lock_mask: mask("Lock").unwrap_or(0),
            num_lock_mask: mask("Mod2").unwrap_or(0),
        })
    }

    pub(super) fn keycode(&self, keysym: u32) -> Option<u32> {
        self.keycodes.get(&keysym).copied()
    }

    pub(super) fn depressed_modifiers(&self, flags: u8) -> u32 {
        let bits = [
            modifiers::SHIFT,
            modifiers::CTRL,
            modifiers::ALT,
            modifiers::META,
        ];
        bits.into_iter()
            .zip(self.modifier_masks)
            .filter_map(|(flag, mask)| ((flags & flag) != 0).then_some(mask))
            .fold(0, |all, mask| all | mask)
    }

    pub(super) fn lock_mask(&self, keysym: u32) -> u32 {
        match keysym {
            0xffe5 => self.caps_lock_mask, // Caps Lock
            0xff7f => self.num_lock_mask,  // Num Lock
            _ => 0,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::ffi::CStr;

    #[repr(C)]
    struct RuleNames {
        rules: *const c_char,
        model: *const c_char,
        layout: *const c_char,
        variant: *const c_char,
        options: *const c_char,
    }

    #[link(name = "xkbcommon")]
    unsafe extern "C" {
        fn xkb_keymap_new_from_names(
            context: *mut c_void,
            names: *const RuleNames,
            flags: u32,
        ) -> *mut c_void;
        fn xkb_keymap_get_as_string(keymap: *mut c_void, format: u32) -> *mut c_char;
    }

    pub(crate) fn us_keymap() -> Vec<u8> {
        // SAFETY: these calls own the returned references and free them below.
        unsafe {
            let context = Context(xkb_context_new(0));
            assert!(!context.0.is_null());
            let layout = CString::new("us").unwrap();
            let names = RuleNames {
                rules: ptr::null(),
                model: ptr::null(),
                layout: layout.as_ptr(),
                variant: ptr::null(),
                options: ptr::null(),
            };
            let keymap = Keymap(xkb_keymap_new_from_names(context.0, &names, 0));
            assert!(!keymap.0.is_null());
            let raw = xkb_keymap_get_as_string(keymap.0, 1);
            assert!(!raw.is_null());
            let bytes = CStr::from_ptr(raw).to_bytes_with_nul().to_vec();
            libc::free(raw.cast());
            bytes
        }
    }

    #[test]
    fn resolves_us_keys_and_modifiers() {
        let compiled = CompiledKeymap::compile(&us_keymap()).unwrap();
        assert_eq!(compiled.keycode(0x61), Some(30)); // A
        assert_eq!(compiled.keycode(0x41), Some(30)); // Shift+A
        assert_eq!(compiled.keycode(0xff0d), Some(28)); // Enter
        assert_eq!(compiled.keycode(0xffe1), Some(42)); // left Shift
        assert_eq!(compiled.keycode(0xff51), Some(105)); // left arrow
        assert_eq!(compiled.keycode(0xff52), Some(103)); // up arrow
        assert_eq!(compiled.keycode(0xff53), Some(106)); // right arrow
        assert_eq!(compiled.keycode(0xff54), Some(108)); // down arrow
        assert_ne!(compiled.depressed_modifiers(modifiers::SHIFT), 0);
        assert_ne!(compiled.depressed_modifiers(modifiers::CTRL), 0);
        assert_ne!(compiled.lock_mask(0xffe5), 0);
    }

    #[test]
    fn rejects_invalid_keymaps() {
        assert!(CompiledKeymap::compile(b"").is_err());
        assert!(CompiledKeymap::compile(b"invalid\0text\0").is_err());
        assert!(CompiledKeymap::compile(b"invalid\0").is_err());
    }
}
