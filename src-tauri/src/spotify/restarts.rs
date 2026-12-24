//! When to start Soloist again after it stopped without being asked to.

use std::time::Duration;

/// PipeWire may take a moment to come back; a Soloist that never starts must
/// not be launched for ever.
const WAITS: [u64; 7] = [1, 2, 5, 10, 20, 30, 60];

/// After running this long, the next stop is a new incident.
const STEADY: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Restarts {
    tries: usize,
}

impl Restarts {
    /// It stopped, after running for `ran`.
    pub fn stopped(&mut self, ran: Duration) {
        if ran >= STEADY {
            self.tries = 0;
        }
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

    #[test]
    fn it_tries_less_and_less_often_then_gives_up() {
        let mut r = Restarts::default();
        let mut last = Duration::ZERO;
        for _ in WAITS {
            // Up for a moment each time: still the same incident.
            r.stopped(Duration::from_secs(3));
            let wait = r.next_wait().unwrap();
            assert!(wait > last);
            last = wait;
        }
        r.stopped(Duration::from_secs(3));
        assert_eq!(r.next_wait(), None);
    }

    #[test]
    fn a_stop_after_a_good_run_starts_over() {
        let mut r = Restarts::default();
        while r.next_wait().is_some() {}
        r.stopped(STEADY);
        assert_eq!(r.next_wait(), Some(Duration::from_secs(1)));
    }
}
