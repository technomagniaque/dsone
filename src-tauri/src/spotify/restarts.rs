//! When to start Soloist again after it stopped without being asked to.

use std::time::{Duration, Instant};

/// PipeWire may take a moment to come back; a Soloist that never starts must
/// not be launched for ever.
const WAITS: [u64; 7] = [1, 2, 5, 10, 20, 30, 60];

/// After running this long, the next stop is a new incident.
const STEADY: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Restarts {
    tries: usize,
    up_since: Option<Instant>,
}

impl Restarts {
    /// It runs, whoever started it.
    pub fn started(&mut self, now: Instant) {
        self.up_since = Some(now);
    }

    /// It stopped by accident.
    pub fn stopped(&mut self, now: Instant) {
        let up = self.up_since.take();
        if up.is_some_and(|since| now.duration_since(since) >= STEADY) {
            self.tries = 0;
        }
    }

    /// The user asked for it: all the tries are available again.
    pub fn asked(&mut self) {
        self.tries = 0;
    }

    /// How long to wait before the next try. `None`: leave it to the user.
    pub fn next_wait(&mut self) -> Option<Duration> {
        let wait = WAITS.get(self.tries)?;
        self.tries += 1;
        Some(Duration::from_secs(*wait))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ran(r: &mut Restarts, time: Duration) {
        let start = Instant::now();
        r.started(start);
        r.stopped(start + time);
    }

    #[test]
    fn it_tries_less_and_less_often_then_gives_up() {
        let mut r = Restarts::default();
        let mut last = Duration::ZERO;
        for _ in WAITS {
            // Up for a moment each time: still the same incident.
            ran(&mut r, Duration::from_secs(3));
            let wait = r.next_wait().unwrap();
            assert!(wait > last);
            last = wait;
        }
        ran(&mut r, Duration::from_secs(3));
        assert_eq!(r.next_wait(), None);
    }

    #[test]
    fn a_stop_after_a_good_run_starts_over() {
        let mut r = Restarts::default();
        while r.next_wait().is_some() {}
        ran(&mut r, STEADY);
        assert_eq!(r.next_wait(), Some(Duration::from_secs(1)));
        // That run counts once.
        while r.next_wait().is_some() {}
        r.stopped(Instant::now() + STEADY * 2);
        assert_eq!(r.next_wait(), None);
    }
}
