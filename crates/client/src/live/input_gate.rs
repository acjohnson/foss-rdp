use foss_rdp_protocol::InputEvent;
use std::collections::HashSet;

#[derive(Default)]
pub struct InputGate {
    generation: u64,
    down: HashSet<(u8, u32)>,
    blocked: HashSet<(u8, u32)>,
}
impl InputGate {
    /// Held keys/buttons must be released before reuse after a session boundary.
    pub fn accept(
        &mut self,
        connected: bool,
        generation: u64,
        mut event: InputEvent,
    ) -> Option<InputEvent> {
        if generation != self.generation || !connected {
            self.blocked.extend(self.down.drain());
            self.generation = generation;
        }
        let edge = match event {
            InputEvent::Key {
                keysym, pressed, ..
            } => Some(((0, keysym), pressed)),
            InputEvent::PointerButton { button, pressed } => Some(((1, button as u32), pressed)),
            _ => None,
        };
        if let Some((key, pressed)) = edge {
            if !pressed {
                let blocked = self.blocked.remove(&key);
                let down = self.down.remove(&key);
                if blocked || !down {
                    return None;
                }
            } else if !connected || self.blocked.contains(&key) {
                self.blocked.insert(key);
                return None;
            } else {
                self.down.insert(key);
            }
        }
        if !connected {
            return None;
        }
        if let InputEvent::Key {
            ref mut modifiers, ..
        } = event
        {
            for (keys, bit) in [
                ([0xffe1, 0xffe2], 1),
                ([0xffe3, 0xffe4], 2),
                ([0xffe9, 0xffea], 4),
                ([0xffeb, 0xffec], 8),
            ] {
                if keys.iter().any(|key| self.blocked.contains(&(0, *key))) {
                    *modifiers &= !bit;
                }
            }
        }
        Some(event)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn key(pressed: bool) -> InputEvent {
        InputEvent::Key {
            keysym: 97,
            pressed,
            modifiers: 0,
        }
    }
    #[test]
    fn held_and_offline_keys_are_not_replayed() {
        let mut gate = InputGate::default();
        assert!(gate.accept(true, 1, key(true)).is_some());
        assert!(gate.accept(true, 2, key(true)).is_none());
        assert!(gate.accept(true, 2, key(false)).is_none());
        assert!(gate.accept(true, 2, key(true)).is_some());
        assert!(gate.accept(false, 2, key(true)).is_none());
        assert!(gate.accept(true, 3, key(true)).is_none());
        gate.accept(false, 3, key(false));
        assert!(gate.accept(true, 3, key(true)).is_some());
    }
    #[test]
    fn stale_modifier_state_is_not_forwarded() {
        let mut gate = InputGate::default();
        gate.accept(
            true,
            1,
            InputEvent::Key {
                keysym: 0xffe1,
                pressed: true,
                modifiers: 1,
            },
        );
        assert!(matches!(
            gate.accept(
                true,
                2,
                InputEvent::Key {
                    keysym: 97,
                    pressed: true,
                    modifiers: 1
                }
            ),
            Some(InputEvent::Key { modifiers: 0, .. })
        ));
    }
}
