//! Bounded, process-local detached consent leases. Tokens are bearer secrets
//! for trusted networks, not a substitute for authenticated encryption.
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, Weak,
};
use std::time::{Duration, Instant};

pub const GRACE: Duration = Duration::from_secs(30);
const MAX_DETACHED: usize = 8;

pub fn token() -> Option<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub struct Signal {
    pub revoked: AtomicBool,
    pub detach: AtomicBool,
}

struct Entry<T> {
    value: T,
    expires: Instant,
    display: u32,
    revoked: Arc<Signal>,
}

pub struct Leases<T> {
    entries: Mutex<HashMap<String, Entry<T>>>,
    issued: Mutex<HashMap<String, Weak<Signal>>>,
}

impl<T> Default for Leases<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            issued: Mutex::new(HashMap::new()),
        }
    }
}

impl<T> Leases<T> {
    pub fn register(&self, token: &str) -> Arc<Signal> {
        let revoked = Arc::new(Signal {
            revoked: AtomicBool::new(false),
            detach: AtomicBool::new(false),
        });
        self.issued
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(token.to_owned(), Arc::downgrade(&revoked));
        revoked
    }

    pub fn expire(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| {
                entry.expires > Instant::now() && !entry.revoked.revoked.load(Ordering::Acquire)
            });
        self.issued
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, value| value.strong_count() > 0);
    }

    pub fn park(&self, token: String, display: u32, value: T) -> bool {
        self.expire();
        let Some(revoked) = self
            .issued
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&token)
            .and_then(Weak::upgrade)
        else {
            return false;
        };
        if revoked.revoked.load(Ordering::Acquire) {
            return false;
        }
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= MAX_DETACHED || entries.contains_key(&token) {
            return false;
        }
        entries.insert(
            token,
            Entry {
                value,
                display,
                expires: Instant::now() + GRACE,
                revoked,
            },
        );
        true
    }

    pub fn take(&self, token: &str, display: u32) -> Option<T> {
        // Remove atomically: concurrent/replayed claims cannot own the same
        // resources. Even a wrong-display claim consumes this capability.
        let entry = self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(token)?;
        (entry.display == display
            && entry.expires > Instant::now()
            && !entry.revoked.revoked.load(Ordering::Acquire))
        .then_some(entry.value)
    }

    pub fn request_detach(&self, token: &str) -> bool {
        let issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
        let Some(flag) = issued.get(token).and_then(Weak::upgrade) else {
            return false;
        };
        if flag.revoked.load(Ordering::Acquire) {
            return false;
        }
        flag.detach.store(true, Ordering::Release);
        true
    }

    pub fn revoke(&self, token: &str) {
        if let Some(flag) = self
            .issued
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token)
            .and_then(Weak::upgrade)
        {
            flag.revoked.store(true, Ordering::Release);
        }
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(token);
    }
}

pub fn start_reaper<T: Send + 'static>(leases: Arc<Leases<T>>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            leases.expire();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_use_display_binding_rotation_and_unknown_claims() {
        let leases = Leases::default();
        let original = token().unwrap();
        let rotated = token().unwrap();
        let _original_flag = leases.register(&original);
        let _rotated_flag = leases.register(&rotated);
        assert_eq!(original.len(), 64);
        assert_ne!(original, rotated);
        assert!(leases.park(original.clone(), 1, 42));
        assert_eq!(leases.take("unknown", 1), None);
        assert_eq!(leases.take(&original, 1), Some(42));
        assert_eq!(leases.take(&original, 1), None);
        assert!(leases.park(rotated.clone(), 1, 42));
        assert_eq!(leases.take(&rotated, 0), None);
        assert_eq!(leases.take(&rotated, 1), None);
    }

    #[test]
    fn bounded_expiring_revocable_and_process_local() {
        let leases = Leases::default();
        let mut flags = Vec::new();
        for index in 0..MAX_DETACHED {
            flags.push(leases.register(&index.to_string()));
            assert!(leases.park(index.to_string(), 0, index));
        }
        flags.push(leases.register("overflow"));
        flags.push(leases.register("replacement"));
        assert!(!leases.park("overflow".into(), 0, 9));
        leases.revoke("0");
        assert_eq!(leases.take("0", 0), None);
        assert!(leases.park("replacement".into(), 0, 9));
        leases
            .entries
            .lock()
            .unwrap()
            .values_mut()
            .for_each(|e| e.expires = Instant::now());
        leases.expire();
        assert!(leases.entries.lock().unwrap().is_empty());
        assert_eq!(Leases::<usize>::default().take("replacement", 0), None);
    }

    #[test]
    fn revoke_before_park_cannot_be_lost_in_a_disconnect_race() {
        let leases = Leases::default();
        let signal = leases.register("approved");
        assert!(leases.request_detach("approved"));
        assert!(signal.detach.load(Ordering::Acquire));
        leases.revoke("approved");
        assert!(!leases.park("approved".into(), 0, 42));
        assert!(!leases.request_detach("approved"));
        assert_eq!(leases.take("approved", 0), None);
        assert!(!leases.request_detach("unknown"));
    }

    #[test]
    fn concurrent_claims_have_exactly_one_owner() {
        let leases = Arc::new(Leases::default());
        let _signal = leases.register("approved");
        assert!(leases.park("approved".into(), 0, 42));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let mut claimants = Vec::new();
        for _ in 0..2 {
            let leases = Arc::clone(&leases);
            let barrier = Arc::clone(&barrier);
            claimants.push(std::thread::spawn(move || {
                barrier.wait();
                leases.take("approved", 0)
            }));
        }
        barrier.wait();
        let wins = claimants
            .into_iter()
            .filter_map(|task| task.join().unwrap())
            .count();
        assert_eq!(wins, 1);
    }
}
