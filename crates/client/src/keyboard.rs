//! Preserve native keyboard edges, including taps wholly between video frames.
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use minifb::{InputCallback, Key};

#[derive(Clone, Default)]
pub struct Edges(Arc<Mutex<Vec<(Key, bool)>>>);

impl InputCallback for Edges {
    fn add_char(&mut self, _: u32) {}
    fn set_key_state(&mut self, key: Key, pressed: bool) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((key, pressed));
    }
}

impl Edges {
    pub fn drain(&self) -> Vec<(Key, bool)> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[derive(Default)]
pub struct Keyboard {
    pub held: HashSet<Key>,
    suppressed: HashSet<Key>,
}

impl Keyboard {
    /// Keys held across reconnect must be released before a fresh press.
    pub fn reset(&mut self, held: impl IntoIterator<Item = Key>) {
        self.held = held.into_iter().collect();
        self.suppressed = self.held.clone();
    }

    /// Deliberate local quit chord; Escape is always an ordinary remote key.
    pub fn quit_requested(&self) -> bool {
        [Key::LeftCtrl, Key::LeftAlt, Key::LeftShift, Key::Q]
            .iter()
            .all(|key| self.held.contains(key))
    }

    /// Returns whether this edge belongs on the remote stream. Deduplicates
    /// native repeat presses and pairs suppression of local shortcuts.
    pub fn edge(&mut self, key: Key, pressed: bool, enabled: bool) -> bool {
        let changed = if pressed {
            self.held.insert(key)
        } else {
            self.held.remove(&key)
        };
        if !changed {
            return false;
        }
        if pressed
            && (!enabled
                || (matches!(key, Key::M | Key::B)
                    && self.held.contains(&Key::LeftCtrl)
                    && self.held.contains(&Key::LeftAlt)))
        {
            self.suppressed.insert(key);
        }
        let suppressed = if pressed {
            self.suppressed.contains(&key)
        } else {
            self.suppressed.remove(&key)
        };
        enabled && !suppressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_frame_taps_keep_order_and_modifiers() {
        let mut callback = Edges::default();
        for (key, down) in [
            (Key::LeftShift, true),
            (Key::A, true),
            (Key::A, false),
            (Key::LeftShift, false),
        ] {
            callback.set_key_state(key, down);
        }
        let mut keyboard = Keyboard::default();
        let events: Vec<_> = callback
            .drain()
            .into_iter()
            .map(|(key, down)| {
                assert!(keyboard.edge(key, down, true));
                (key, down, keyboard.held.contains(&Key::LeftShift))
            })
            .collect();
        assert_eq!(
            events,
            vec![
                (Key::LeftShift, true, true),
                (Key::A, true, true),
                (Key::A, false, true),
                (Key::LeftShift, false, false)
            ]
        );
        assert!(callback.drain().is_empty());
    }

    #[test]
    fn escape_is_forwarded_and_obeys_repeat_offline_and_reconnect_rules() {
        let mut keyboard = Keyboard::default();
        assert!(keyboard.edge(Key::Escape, true, true));
        assert!(!keyboard.quit_requested());
        assert!(!keyboard.edge(Key::Escape, true, true));
        assert!(keyboard.edge(Key::Escape, false, true));
        assert!(!keyboard.edge(Key::Escape, true, false));
        assert!(!keyboard.edge(Key::Escape, false, true));
        keyboard.reset([Key::Escape]);
        assert!(!keyboard.edge(Key::Escape, false, true));
        assert!(keyboard.edge(Key::Escape, true, true));
        assert!(keyboard.edge(Key::Escape, false, true));
    }

    #[test]
    fn quit_requires_deliberate_four_key_chord() {
        let mut keyboard = Keyboard::default();
        for key in [Key::LeftCtrl, Key::LeftAlt, Key::LeftShift] {
            keyboard.edge(key, true, true);
            assert!(!keyboard.quit_requested());
        }
        keyboard.edge(Key::Q, true, true);
        assert!(keyboard.quit_requested());
        keyboard.edge(Key::Q, false, true);
        assert!(!keyboard.quit_requested());
    }

    #[test]
    fn reconnect_repeat_and_shortcuts_never_send_orphan_releases() {
        let mut keyboard = Keyboard::default();
        keyboard.reset([Key::A]);
        assert!(!keyboard.edge(Key::A, true, true));
        assert!(!keyboard.edge(Key::A, false, true));
        assert!(keyboard.edge(Key::A, true, true));
        assert!(!keyboard.edge(Key::A, true, true));
        assert!(keyboard.edge(Key::A, false, true));
        for key in [Key::LeftCtrl, Key::LeftAlt] {
            assert!(keyboard.edge(key, true, true));
        }
        assert!(!keyboard.edge(Key::M, true, true));
        assert!(!keyboard.edge(Key::M, false, true));
        assert!(!keyboard.edge(Key::B, true, false));
        assert!(!keyboard.edge(Key::B, false, true));
    }
}
