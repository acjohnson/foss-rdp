//! Non-printing X11 key identities to macOS virtual key codes. Printable keys
//! are resolved against the host's current Unicode keyboard layout at runtime.
pub(super) fn special_key(keysym: u32) -> Option<u16> {
    Some(match keysym {
        0xff08 => 51,
        0xff09 => 48,
        0xff0d => 36,
        0xff1b => 53,
        0xffff => 117,
        0xff63 => 114,          // Insert -> Help
        0xff67 => 110,          // contextual menu
        0xff7f => 71,           // NumLock -> keypad Clear
        0xff14 | 0xffcb => 107, // ScrollLock / F14
        0xff13 | 0xffcc => 113, // Pause / F15
        0xff61 | 0xffca => 105, // Print / F13
        0xff50 => 115,
        0xff57 => 119,
        0xff51 => 123,
        0xff52 => 126,
        0xff53 => 124,
        0xff54 => 125,
        0xff55 => 116,
        0xff56 => 121,
        0xffe1 => 56,
        0xffe2 => 60,
        0xffe3 => 59,
        0xffe4 => 62,
        0xffe5 => 57,
        0xffe9 => 58,
        0xffea => 61,
        0xffeb => 55,
        0xffec => 54,
        0xffbe => 122,
        0xffbf => 120,
        0xffc0 => 99,
        0xffc1 => 118,
        0xffc2 => 96,
        0xffc3 => 97,
        0xffc4 => 98,
        0xffc5 => 100,
        0xffc6 => 101,
        0xffc7 => 109,
        0xffc8 => 103,
        0xffc9 => 111,
        0xffaa => 67,
        0xffab => 69,
        0xffad => 78,
        0xffae => 65,
        0xffaf => 75,
        0xff8d => 76,
        0xffbd => 81,
        0xffb0 => 82,
        0xffb1 => 83,
        0xffb2 => 84,
        0xffb3 => 85,
        0xffb4 => 86,
        0xffb5 => 87,
        0xffb6 => 88,
        0xffb7 => 89,
        0xffb8 => 91,
        0xffb9 => 92,
        _ => return None,
    })
}
pub(super) fn unicode(keysym: u32) -> Option<char> {
    match keysym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keysym),
        0x01000100..=0x0110ffff => char::from_u32(keysym & 0xffffff),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_nonprinting_keys_are_distinct_and_bounded() {
        let keys = [
            0xff08, 0xff09, 0xff0d, 0xff1b, 0xffff, 0xff50, 0xff57, 0xff51, 0xff52, 0xff53, 0xff54,
            0xff55, 0xff56, 0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe5, 0xffe9, 0xffea, 0xffeb, 0xffec,
        ];
        let mut codes = std::collections::BTreeSet::new();
        for key in keys
            .into_iter()
            .chain(0xffbe..=0xffc9)
            .chain(0xffb0..=0xffb9)
            .chain([0xffaa, 0xffab, 0xffad, 0xffae, 0xffaf, 0xff8d, 0xffbd])
        {
            let code = special_key(key).unwrap();
            assert!(code < 128);
            assert!(codes.insert(code), "duplicate {key:x}");
        }
        assert_eq!(special_key(0), None);
        assert_eq!(special_key(0x61), None);
    }
    #[test]
    fn both_clients_entire_supported_key_set_has_a_native_mapping_path() {
        let rust = include_str!("../../../client/src/input_map.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let flutter = include_str!("../../../../flutter/lib/keysym.dart")
            .split("};")
            .next()
            .unwrap();
        let mut keys = std::collections::BTreeSet::new();
        for source in [rust, flutter] {
            for token in source.split(|c: char| !c.is_ascii_hexdigit() && c != 'x') {
                if let Some(hex) = token.strip_prefix("0x") {
                    let key = u32::from_str_radix(hex, 16).unwrap();
                    assert!(
                        special_key(key).is_some() || unicode(key).is_some(),
                        "unsupported client key {key:x}"
                    );
                    keys.insert(key);
                }
            }
        }
        assert!(keys.len() >= 100);
        // macOS has no native PC lock/pause semantics; these are its physical
        // Clear/F14/F15 counterparts, not a claim of identical OS behavior.
        assert_eq!(special_key(0xff7f), Some(71));
        assert_eq!(special_key(0xff14), special_key(0xffcb));
        assert_eq!(special_key(0xff13), special_key(0xffcc));
    }
    #[test]
    fn printable_symbols_do_not_assume_a_us_physical_layout() {
        for key in 0x20..=0x7e {
            assert_eq!(unicode(key), char::from_u32(key));
        }
        assert_eq!(unicode(0x010020ac), Some('€'));
        assert_eq!(unicode(0x0100d800), None);
        assert_eq!(unicode(0xff51), None);
    }
}
