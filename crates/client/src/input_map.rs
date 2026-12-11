//! minifb key → X11 keysym translation.
//!
//! The wire carries keysyms plus modifier state, not physical scancodes.
//! minifb's logical key identities are mapped to unshifted US symbols here;
//! the server resolves those symbols against its own XKB keymap. This is
//! symbol-based forwarding, not guaranteed physical-position passthrough
//! across arbitrary layouts. Layouts without a requested symbol cannot inject
//! that key. Escape and the Ctrl+Alt+M mute shortcut are consumed locally.

use minifb::Key;

/// X11 keysym for a minifb key, if one exists.
pub fn keysym(key: Key) -> Option<u32> {
    Some(match key {
        Key::Key0 => 0x30,
        Key::Key1 => 0x31,
        Key::Key2 => 0x32,
        Key::Key3 => 0x33,
        Key::Key4 => 0x34,
        Key::Key5 => 0x35,
        Key::Key6 => 0x36,
        Key::Key7 => 0x37,
        Key::Key8 => 0x38,
        Key::Key9 => 0x39,
        Key::A => 0x61,
        Key::B => 0x62,
        Key::C => 0x63,
        Key::D => 0x64,
        Key::E => 0x65,
        Key::F => 0x66,
        Key::G => 0x67,
        Key::H => 0x68,
        Key::I => 0x69,
        Key::J => 0x6a,
        Key::K => 0x6b,
        Key::L => 0x6c,
        Key::M => 0x6d,
        Key::N => 0x6e,
        Key::O => 0x6f,
        Key::P => 0x70,
        Key::Q => 0x71,
        Key::R => 0x72,
        Key::S => 0x73,
        Key::T => 0x74,
        Key::U => 0x75,
        Key::V => 0x76,
        Key::W => 0x77,
        Key::X => 0x78,
        Key::Y => 0x79,
        Key::Z => 0x7a,
        Key::F1 => 0xffbe,
        Key::F2 => 0xffbf,
        Key::F3 => 0xffc0,
        Key::F4 => 0xffc1,
        Key::F5 => 0xffc2,
        Key::F6 => 0xffc3,
        Key::F7 => 0xffc4,
        Key::F8 => 0xffc5,
        Key::F9 => 0xffc6,
        Key::F10 => 0xffc7,
        Key::F11 => 0xffc8,
        Key::F12 => 0xffc9,
        Key::F13 => 0xffca,
        Key::F14 => 0xffcb,
        Key::F15 => 0xffcc,
        Key::Down => 0xff54,
        Key::Left => 0xff51,
        Key::Right => 0xff53,
        Key::Up => 0xff52,
        Key::Apostrophe => 0x27,
        Key::Backquote => 0x60,
        Key::Backslash => 0x5c,
        Key::Comma => 0x2c,
        Key::Equal => 0x3d,
        Key::LeftBracket => 0x5b,
        Key::Minus => 0x2d,
        Key::Period => 0x2e,
        Key::RightBracket => 0x5d,
        Key::Semicolon => 0x3b,
        Key::Slash => 0x2f,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::End => 0xff57,
        Key::Enter => 0xff0d,
        Key::Escape => 0xff1b,
        Key::Home => 0xff50,
        Key::Insert => 0xff63,
        Key::Menu => 0xff67,
        Key::PageDown => 0xff56,
        Key::PageUp => 0xff55,
        Key::Pause => 0xff13,
        Key::Space => 0x20,
        Key::Tab => 0xff09,
        Key::NumLock => 0xff7f,
        Key::CapsLock => 0xffe5,
        Key::ScrollLock => 0xff14,
        Key::LeftShift => 0xffe1,
        Key::RightShift => 0xffe2,
        Key::LeftCtrl => 0xffe3,
        Key::RightCtrl => 0xffe4,
        Key::LeftAlt => 0xffe9,
        Key::RightAlt => 0xffea,
        Key::LeftSuper => 0xffeb,
        Key::RightSuper => 0xffec,
        Key::NumPad0 => 0xffb0,
        Key::NumPad1 => 0xffb1,
        Key::NumPad2 => 0xffb2,
        Key::NumPad3 => 0xffb3,
        Key::NumPad4 => 0xffb4,
        Key::NumPad5 => 0xffb5,
        Key::NumPad6 => 0xffb6,
        Key::NumPad7 => 0xffb7,
        Key::NumPad8 => 0xffb8,
        Key::NumPad9 => 0xffb9,
        Key::NumPadDot => 0xffae,
        Key::NumPadSlash => 0xffaf,
        Key::NumPadAsterisk => 0xffaa,
        Key::NumPadMinus => 0xffad,
        Key::NumPadPlus => 0xffab,
        Key::NumPadEnter => 0xff8d,
        Key::Unknown | Key::Count => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_keys_have_keysyms() {
        assert_eq!(keysym(Key::A), Some(0x61));
        assert_eq!(keysym(Key::Enter), Some(0xff0d));
        assert_eq!(keysym(Key::Escape), Some(0xff1b));
        assert_eq!(keysym(Key::Left), Some(0xff51));
        assert_eq!(keysym(Key::F12), Some(0xffc9));
        assert_eq!(keysym(Key::NumPad5), Some(0xffb5));
    }

    #[test]
    fn unknown_keys_map_to_none() {
        assert_eq!(keysym(Key::Unknown), None);
        assert_eq!(keysym(Key::Count), None);
    }

    #[test]
    fn every_variant_maps_uniquely_or_not_at_all() {
        use std::collections::HashSet;
        let mut seen: HashSet<u32> = HashSet::new();
        let all: [Key; 108] = build_all_keys();
        for key in all {
            if let Some(ks) = keysym(key) {
                assert!(seen.insert(ks), "duplicate keysym {ks:#06x} for {key:?}");
            }
        }
    }

    /// All keysym-bearing variants, in discriminant order.
    fn build_all_keys() -> [Key; 108] {
        use Key::*;
        [
            Key0,
            Key1,
            Key2,
            Key3,
            Key4,
            Key5,
            Key6,
            Key7,
            Key8,
            Key9,
            A,
            B,
            C,
            D,
            E,
            F,
            G,
            H,
            I,
            J,
            K,
            L,
            M,
            N,
            O,
            P,
            Q,
            R,
            S,
            T,
            U,
            V,
            W,
            X,
            Y,
            Z,
            F1,
            F2,
            F3,
            F4,
            F5,
            F6,
            F7,
            F8,
            F9,
            F10,
            F11,
            F12,
            F13,
            F14,
            F15,
            Down,
            Left,
            Right,
            Up,
            Apostrophe,
            Backquote,
            Backslash,
            Comma,
            Equal,
            LeftBracket,
            Minus,
            Period,
            RightBracket,
            Semicolon,
            Slash,
            Backspace,
            Delete,
            End,
            Enter,
            Escape,
            Home,
            Insert,
            Menu,
            PageDown,
            PageUp,
            Pause,
            Space,
            Tab,
            NumLock,
            CapsLock,
            ScrollLock,
            LeftShift,
            RightShift,
            LeftCtrl,
            RightCtrl,
            NumPad0,
            NumPad1,
            NumPad2,
            NumPad3,
            NumPad4,
            NumPad5,
            NumPad6,
            NumPad7,
            NumPad8,
            NumPad9,
            NumPadDot,
            NumPadSlash,
            NumPadAsterisk,
            NumPadMinus,
            NumPadPlus,
            NumPadEnter,
            LeftAlt,
            RightAlt,
            LeftSuper,
            RightSuper,
            Unknown,
            Count,
        ]
    }
}
