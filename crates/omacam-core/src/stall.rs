//! A stream that runs without giving pictures.
//!
//! A backend leaves out frames that failed, so a camera whose image
//! processor gave up looks like one that sends nothing: the last picture
//! stays on screen. The watch measures the time without a good frame. The
//! controller then starts the stream once more, which sets the camera up
//! from scratch, and stops it when that doesn't help.

use std::time::{Duration, Instant};

/// The first frame of a stream may take this long.
pub const FIRST_FRAME: Duration = Duration::from_secs(8);
/// A running stream may pause this long: a camera that recovers by itself
/// (it loads the firmware of its image processor again) needs about 2 s.
pub const PAUSE: Duration = Duration::from_secs(4);
/// Frames of the longest exposure to wait for on top: a new exposure time
/// shows a few frames after it is set.
const LONG_FRAMES: u32 = 4;
/// Pictures for this long, and the camera has recovered: the next failure
/// is a new one, with a restart of its own.
pub const RECOVERED: Duration = Duration::from_secs(30);
/// Two looks further apart than this: the program itself stood still, and
/// frames may wait to be read.
const LATE: Duration = Duration::from_millis(500);

/// What to do about the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    /// Start it again.
    Restart,
    /// It was started again already: stop it and tell the user.
    GiveUp,
}

#[derive(Debug, Clone)]
struct Watched {
    generation: u64,
    /// When the pause began: the start, or the last good frame.
    since: Instant,
    first_frame: Option<Instant>,
}

#[derive(Debug, Clone, Default)]
pub struct StallWatch {
    stream: Option<Watched>,
    looked: Option<Instant>,
    restarted: bool,
}

impl StallWatch {
    /// The stream runs and owes its first frame.
    pub fn on_started(&mut self, generation: u64, now: Instant) {
        self.stream = Some(Watched {
            generation,
            since: now,
            first_frame: None,
        });
        self.looked = Some(now);
    }

    /// A good frame arrived.
    pub fn on_frame(&mut self, generation: u64, now: Instant) {
        let Some(s) = self.stream.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        s.since = now;
        let first = *s.first_frame.get_or_insert(now);
        if now.duration_since(first) >= RECOVERED {
            self.restarted = false;
        }
    }

    /// Look at the stream `generation`, whose frames take up to `longest`
    /// each. Call it several times a second.
    pub fn check(&mut self, generation: u64, longest: Duration, now: Instant) -> Verdict {
        let looked = self.looked.replace(now).unwrap_or(now);
        let Some(s) = self.stream.as_mut().filter(|s| s.generation == generation) else {
            return Verdict::Fine;
        };
        let gap = now.saturating_duration_since(looked);
        if gap > LATE {
            s.since += gap;
        }
        let limit = if s.first_frame.is_some() {
            PAUSE
        } else {
            FIRST_FRAME
        } + longest * LONG_FRAMES;
        if now.saturating_duration_since(s.since) < limit {
            return Verdict::Fine;
        }
        self.stream = None;
        if self.restarted {
            Verdict::GiveUp
        } else {
            self.restarted = true;
            Verdict::Restart
        }
    }

    /// The stream was started again and hasn't recovered yet.
    pub fn restarted(&self) -> bool {
        self.restarted
    }

    /// The user starts over.
    pub fn reset(&mut self) {
        *self = StallWatch::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(33);
    const LOOK: Duration = Duration::from_millis(100);

    /// Look every 100 ms until something is wrong; the time that took.
    fn wait(w: &mut StallWatch, g: u64, longest: Duration, from: Instant) -> (Verdict, Duration) {
        for i in 1..1000 {
            match w.check(g, longest, from + LOOK * i) {
                Verdict::Fine => {}
                v => return (v, LOOK * i),
            }
        }
        (Verdict::Fine, LOOK * 1000)
    }

    #[test]
    fn a_silent_stream_restarts_once_and_then_ends() {
        let t = Instant::now();
        let mut w = StallWatch::default();
        w.on_started(1, t);
        w.on_frame(1, t);
        assert_eq!(wait(&mut w, 1, FRAME, t).0, Verdict::Restart);
        let t = t + Duration::from_secs(10);
        w.on_started(2, t);
        let (v, after) = wait(&mut w, 2, FRAME, t);
        assert_eq!(v, Verdict::GiveUp);
        assert!(after >= FIRST_FRAME, "{after:?}");
    }

    #[test]
    fn pictures_for_a_while_earn_another_restart() {
        let t = Instant::now();
        let mut w = StallWatch::default();
        w.on_started(1, t);
        assert_eq!(wait(&mut w, 1, FRAME, t).0, Verdict::Restart);
        let t = t + Duration::from_secs(10);
        w.on_started(2, t);
        w.on_frame(2, t);
        w.on_frame(2, t + RECOVERED / 2);
        assert!(w.restarted());
        w.on_frame(2, t + RECOVERED);
        assert!(!w.restarted());
    }

    #[test]
    fn a_long_exposure_is_no_failure() {
        let t = Instant::now();
        let mut w = StallWatch::default();
        w.on_started(1, t);
        w.on_frame(1, t);
        let long = Duration::from_secs(2);
        let (v, after) = wait(&mut w, 1, long, t);
        assert_eq!(v, Verdict::Restart);
        assert!(after >= PAUSE + long * LONG_FRAMES, "{after:?}");
    }

    #[test]
    fn time_the_program_stood_still_does_not_count() {
        let t = Instant::now();
        let mut w = StallWatch::default();
        w.on_started(1, t);
        w.on_frame(1, t);
        let t = t + Duration::from_secs(60);
        assert_eq!(w.check(1, FRAME, t), Verdict::Fine);
        assert_eq!(wait(&mut w, 1, Duration::ZERO, t).1, PAUSE);
    }

    #[test]
    fn another_stream_is_not_judged_by_the_last_one() {
        let t = Instant::now();
        let mut w = StallWatch::default();
        w.on_started(1, t);
        assert_eq!(wait(&mut w, 2, FRAME, t).0, Verdict::Fine);
    }
}
