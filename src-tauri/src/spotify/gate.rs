//! Holds the virtual sound card between a skip or a seek and the moment
//! Soloist has carried it out.
//!
//! The card runs at the pace of its reader. Read too early, it hands over what
//! Soloist is still playing: the old track comes back for the length of the
//! sound card's buffer, or the first moments of the new one go to a stream
//! about to be thrown away.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::{timeout_at, Instant};

/// Opened anyway after this long: a late or missing report must never leave
/// Spotify silent.
const LONGEST: Duration = Duration::from_millis(1500);
/// Several skips in a row may be reported as one.
const LAST_REPORT: Duration = Duration::from_millis(300);

#[derive(Default)]
struct State {
    shut: bool,
    /// The stream is being rebuilt: only its new reader may start the card.
    awaits_reader: bool,
    /// The next cycle hands over what Soloist prepared before the jump.
    leftover: bool,
    ticket: u64,
    /// Jumps asked for, and tracks reported, since the gate was last open.
    asked: u32,
    tracks: u32,
    reported: Option<Instant>,
}

#[derive(Default)]
pub struct Gate {
    state: Mutex<State>,
    changed: Notify,
}

impl Gate {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Before asking Soloist for a jump. `rebuild`: the stream will be rebuilt.
    /// Hand the ticket to `open_when_done`.
    pub fn shut(&self, rebuild: bool) -> u64 {
        let ticket = {
            let mut s = self.lock();
            s.shut = true;
            s.awaits_reader |= rebuild;
            s.leftover = true;
            s.ticket += 1;
            s.asked += 1;
            s.ticket
        };
        // The jump before this one has nothing left to wait for.
        self.changed.notify_waiters();
        ticket
    }

    /// Soloist reported a new track, or a new position in the same one. Does
    /// nothing for a jump made in the Spotify app: the gate is open then.
    pub fn landed(&self, track: bool) {
        {
            let mut s = self.lock();
            if !s.shut {
                return;
            }
            s.tracks += u32::from(track);
            s.reported = Some(Instant::now());
        }
        self.changed.notify_waiters();
    }

    /// Opens once the jump is reported, or after `LONGEST`. A newer jump takes
    /// over the wait.
    pub async fn open_when_done(&self, ticket: u64) {
        let end = Instant::now() + LONGEST;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let until = {
                let s = self.lock();
                if s.ticket != ticket || !s.shut {
                    return;
                }
                match s.reported {
                    Some(_) if s.asked <= 1 || s.tracks >= s.asked => break,
                    Some(at) => end.min(at + LAST_REPORT),
                    None => end,
                }
            };
            if timeout_at(until, changed).await.is_err() {
                break;
            }
        }
        self.open(ticket);
    }

    fn open(&self, ticket: u64) {
        let mut s = self.lock();
        if s.ticket == ticket {
            *s = State {
                ticket,
                awaits_reader: s.awaits_reader,
                leftover: s.leftover,
                ..Default::default()
            };
        }
    }

    /// Nothing is under way any more: a new Soloist, or a jump that failed.
    pub fn reset(&self) {
        {
            let mut s = self.lock();
            *s = State {
                ticket: s.ticket + 1,
                ..Default::default()
            };
        }
        self.changed.notify_waiters();
    }

    pub fn reader_arrived(&self) {
        self.lock().awaits_reader = false;
    }

    /// What Soloist plays now is not to be heard.
    pub fn is_shut(&self) -> bool {
        self.lock().shut
    }

    /// True once after a jump, for the first cycle that comes back.
    pub fn take_leftover(&self) -> bool {
        let mut s = self.lock();
        !s.shut && std::mem::take(&mut s.leftover)
    }

    /// The card may run.
    pub fn lets_through(&self) -> bool {
        let s = self.lock();
        !s.shut && !s.awaits_reader
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Shuts the gate and measures how long it stays shut.
    fn jump(gate: &Arc<Gate>) -> tokio::task::JoinHandle<Duration> {
        let ticket = gate.shut(false);
        let gate = Arc::clone(gate);
        tokio::spawn(async move {
            let t = Instant::now();
            gate.open_when_done(ticket).await;
            t.elapsed()
        })
    }

    const SOON: Duration = Duration::from_millis(200);

    #[tokio::test]
    async fn it_opens_when_soloist_reports_the_jump() {
        let gate = Arc::new(Gate::default());
        let wait = jump(&gate);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!gate.lets_through());
        gate.landed(false);
        assert!(wait.await.unwrap() < SOON);
        assert!(gate.lets_through());
    }

    #[tokio::test]
    async fn it_opens_even_if_soloist_reports_nothing() {
        let gate = Arc::new(Gate::default());
        let waited = jump(&gate).await.unwrap();
        assert!(waited < Duration::from_millis(1700), "{waited:?}");
        assert!(gate.lets_through());
    }

    #[tokio::test]
    async fn a_jump_made_on_the_phone_shuts_nothing() {
        let gate = Arc::new(Gate::default());
        gate.landed(true);
        assert!(gate.lets_through());
        // Nor does it count for the next jump made here.
        let wait = jump(&gate);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!gate.lets_through());
        gate.landed(true);
        assert!(wait.await.unwrap() < SOON);
    }

    #[tokio::test]
    async fn two_quick_skips_wait_for_the_second_track() {
        let gate = Arc::new(Gate::default());
        let (first, second) = (jump(&gate), jump(&gate));
        assert!(first.await.unwrap() < SOON);
        gate.landed(true);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !gate.lets_through(),
            "the track in between must not be heard"
        );
        gate.landed(true);
        assert!(second.await.unwrap() < SOON);
        assert!(gate.lets_through());
    }

    #[tokio::test]
    async fn two_quick_skips_reported_as_one_do_not_block() {
        let gate = Arc::new(Gate::default());
        let (_, second) = (jump(&gate), jump(&gate));
        gate.landed(true);
        assert!(second.await.unwrap() < LAST_REPORT + SOON);
        assert!(gate.lets_through());
    }

    #[tokio::test]
    async fn a_jump_leaves_one_cycle_of_the_old_track_behind() {
        let gate = Arc::new(Gate::default());
        assert!(!gate.take_leftover());
        let wait = jump(&gate);
        tokio::time::sleep(Duration::from_millis(50)).await;
        // A cycle that ends while the gate is shut is not that one.
        assert!(!gate.take_leftover());
        gate.landed(true);
        wait.await.unwrap();
        assert!(gate.take_leftover());
        assert!(!gate.take_leftover());
        // Nothing jumped: what Soloist prepared is still right.
        gate.shut(false);
        gate.reset();
        assert!(!gate.take_leftover());
    }

    #[tokio::test]
    async fn a_rebuilt_stream_is_waited_for() {
        let gate = Arc::new(Gate::default());
        let ticket = gate.shut(true);
        gate.landed(true);
        gate.open_when_done(ticket).await;
        assert!(!gate.lets_through(), "the old reader would eat the start");
        gate.reader_arrived();
        assert!(gate.lets_through());
    }
}
