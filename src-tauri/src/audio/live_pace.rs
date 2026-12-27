//! Keeps the producer of a live stream in step with its player.
//!
//! The socket between them cannot do it: Linux grows the receive buffer on its
//! own, up to tens of megabytes, so the producer ran 10 to 30 seconds ahead of
//! what was heard. The player therefore counts what it really took, and the
//! producer waits for that count.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// Sent but not yet taken: 62 ms of 24/44.1 stereo.
const MAX_AHEAD: u64 = 16 * 1024;
/// The same before the first sound: the decoder reads ahead to find out what it
/// is given, and would wait for good with less.
const FIRST_AHEAD: u64 = 64 * 1024;
const QUERY: &str = "?reader=";

#[derive(Default)]
pub(crate) struct LivePace {
    taken: Mutex<u64>,
    moved: Condvar,
}

#[derive(Default)]
struct Readers {
    last: u64,
    open: HashMap<u64, Weak<LivePace>>,
}

static READERS: LazyLock<Mutex<Readers>> = LazyLock::new(Mutex::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A new reader of `uri`: the address to open, and its count. The reader is
/// known for as long as the count is held.
pub(super) fn open(uri: &str) -> (String, Arc<LivePace>) {
    let pace = Arc::new(LivePace::default());
    let mut r = lock(&READERS);
    r.open.retain(|_, p| p.strong_count() > 0);
    r.last += 1;
    let id = r.last;
    r.open.insert(id, Arc::downgrade(&pace));
    (format!("{uri}{QUERY}{id}"), pace)
}

/// The path of a request, and the count of the reader it names.
#[cfg_attr(not(feature = "spotify"), allow(dead_code))]
pub(crate) fn find(target: &str) -> (&str, Option<Arc<LivePace>>) {
    let Some((path, id)) = target.split_once(QUERY) else {
        return (target, None);
    };
    let pace = id
        .parse()
        .ok()
        .and_then(|id: u64| lock(&READERS).open.get(&id)?.upgrade());
    (path, pace)
}

impl LivePace {
    pub(super) fn took(&self, bytes: u64) {
        *lock(&self.taken) += bytes;
        self.moved.notify_all();
    }

    #[cfg_attr(not(feature = "spotify"), allow(dead_code))]
    pub(crate) fn taken(&self) -> u64 {
        *lock(&self.taken)
    }

    /// Waits up to `limit` for the player to need more than `sent` bytes.
    #[cfg_attr(not(feature = "spotify"), allow(dead_code))]
    pub(crate) fn wants_more(&self, sent: u64, limit: Duration) -> bool {
        let full =
            |taken: &mut u64| sent >= *taken + if *taken == 0 { FIRST_AHEAD } else { MAX_AHEAD };
        let (mut taken, _) = self
            .moved
            .wait_timeout_while(lock(&self.taken), limit, full)
            .unwrap_or_else(|p| p.into_inner());
        !full(&mut taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_is_found_by_its_address_until_it_leaves() {
        let (uri, pace) = open("/token/live.wav");
        let (path, found) = find(&uri);
        assert_eq!(path, "/token/live.wav");
        assert!(Arc::ptr_eq(&found.expect("known"), &pace));
        drop(pace);
        assert!(find(&uri).1.is_none());
        assert_eq!(find("/token/live.wav").0, "/token/live.wav");
    }

    #[test]
    fn the_producer_waits_for_the_player() {
        let (_, pace) = open("x");
        let soon = Duration::from_millis(20);
        assert!(pace.wants_more(FIRST_AHEAD - 1, soon));
        assert!(!pace.wants_more(FIRST_AHEAD, soon));
        pace.took(1);
        assert!(pace.wants_more(MAX_AHEAD, soon));
        assert!(!pace.wants_more(MAX_AHEAD + 1, soon));
        std::thread::scope(|t| {
            let waiting = t.spawn(|| pace.wants_more(MAX_AHEAD + 1, Duration::from_secs(5)));
            pace.took(1);
            assert!(waiting.join().unwrap());
        });
    }
}
