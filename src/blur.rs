//! The game's motion blur (config `MotionBlur On`), as at the game's own frame rate.
//!
//! With it on, Glide's scene (0x4bc2f8, and 0x4bebcc) clears no picture: it draws the scene
//! with a constant alpha of 0x80 (grAlphaCombine local constant, grAlphaBlendFunction
//! 1 - src alpha, src alpha) over the last one, which keeps half of it. That is meant for a
//! picture per frame (60 a second here). The port shows up to 240 pictures a second: each
//! halved the last again, and the halos and lens flares (added, not blended) summed up to
//! about six times their light instead of twice. So each picture starts from the one shown a
//! logic frame before it (`glide::restore_picture`): half the scene now and half the picture
//! a frame ago, as in the original.
//!
//! For that the pictures of the last logic frame are kept, each with its time in the race. (Only
//! the logic frames' own were kept at first: the pictures between them had their ghosts nearer
//! than those, half a frame and a whole one in turn at 120 pictures a second, and all that
//! moved shook, the sky's clouds most of all: issue #28.)

use recomp::ver::Us;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use win32::platform::glide;

/// Where the scenes set the blur's constant colour (the return addresses of their
/// grConstantColorValue calls), before they draw (1.0: 0x48c905, 0x48ea5a).
const BLUR_SET: [Us; 2] = [Us(0x4bc497), Us(0x4becc4)];

/// A kept picture older than this is another race's (or from before a pause): not put back.
const STALE: Duration = Duration::from_millis(500);

/// Kept pictures are at least this far apart (logic frames): at most eight of them, however
/// many pictures a second.
const APART: f64 = 0.125;

/// A kept picture this long ago (logic frames) is done with: the next picture has a nearer one.
const DONE: f64 = 0.95;

/// The choice of the last picture stays unless another is nearer to a logic frame ago by more
/// than this: between two equally near (90 pictures a second) it would go to and fro.
const STAY: f64 = 0.1;

/// A picture kept: its place in `glide`'s store, its time in the race (logic frames), when.
#[derive(Clone, Copy)]
struct Kept {
    slot: usize,
    time: f64,
    at: Instant,
}

struct Blur {
    /// the kept pictures, the newest last
    kept: Vec<Kept>,
    /// the picture being drawn: its time in the race; is it blurred
    time: f64,
    blurred: bool,
    /// how many pictures back the last one's ghost was taken from (1: the newest kept)
    back: usize,
}

static BLUR: Mutex<Blur> =
    Mutex::new(Blur { kept: Vec::new(), time: 0.0, blurred: false, back: 1 });

impl Blur {
    /// A picture at `time` begins.
    fn begin(&mut self, time: f64) {
        self.time = time;
        self.blurred = false;
        // another race, or a pause
        if self.kept.last().is_some_and(|k| k.time > time || k.at.elapsed() >= STALE) {
            self.kept.clear();
        }
    }

    /// The kept picture nearest to a logic frame ago.
    fn ghost(&mut self) -> Option<usize> {
        let n = self.kept.len();
        let off = |back: usize| (self.time - self.kept[n - back].time - 1.0).abs();
        let best = (1..=n).min_by(|&a, &b| off(a).total_cmp(&off(b)))?;
        if self.back > n || off(self.back) > off(best) + STAY {
            self.back = best;
        }
        Some(self.kept[n - self.back].slot)
    }

    /// The picture is drawn: where to keep it, if it is to be kept.
    fn keep(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.blurred) {
            return None;
        }
        let time = self.time;
        if self.kept.last().is_some_and(|k| time - k.time < APART - 0.01) {
            return None;
        }
        self.kept.retain(|k| time - k.time < DONE);
        let slot = (0..).find(|s| self.kept.iter().all(|k| k.slot != *s))?;
        self.kept.push(Kept { slot, time, at: Instant::now() });
        Some(slot)
    }
}

/// The race is drawn as at `time` (logic frames since its start).
pub fn begin(time: f64) {
    BLUR.lock().unwrap().begin(time);
}

/// grConstantColorValue: at the blur's, the picture of a logic frame ago is put back to draw
/// over. The value stays the game's.
pub fn constant_color(value: u32, from: u32) -> u32 {
    if BLUR_SET.iter().any(|a| a.at() == from) {
        let mut b = BLUR.lock().unwrap();
        b.blurred = true;
        if let Some(slot) = b.ghost() {
            glide::restore_picture(slot);
        }
    }
    value
}

/// The race's drawing is done: its picture is kept for those after it.
pub fn drawn() {
    if let Some(slot) = BLUR.lock().unwrap().keep() {
        glide::keep_picture(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far back each picture's ghost is (logic frames), at `fps` pictures a second with
    /// their times off by up to 1/256 of a frame (as `LogicClock::alpha` rounds them); and the
    /// most pictures kept.
    fn lags(fps: f64) -> (Vec<f64>, usize) {
        let mut b = Blur { kept: Vec::new(), time: 0.0, blurred: false, back: 1 };
        let (mut lags, mut slots) = (Vec::new(), 0);
        for i in 0..400 {
            let t = (i as f64 * 60.0 / fps * 256.0).floor() / 256.0;
            b.begin(t);
            b.blurred = true;
            if let Some(s) = b.ghost() {
                lags.push(t - b.kept.iter().find(|k| k.slot == s).unwrap().time);
            }
            if let Some(s) = b.keep() {
                slots = slots.max(s + 1);
            }
        }
        // from the second logic frame on
        (lags.split_off((3.0 * fps / 60.0) as usize), slots)
    }

    #[test]
    fn ghosts_stay_a_logic_frame_behind() {
        for (fps, slots) in [(60.0, 1), (120.0, 2), (180.0, 3), (240.0, 4)] {
            let (l, n) = lags(fps);
            assert!(l.iter().all(|l| (l - 1.0).abs() < 0.02), "{fps}: {l:?}");
            assert_eq!(n, slots, "{fps}");
        }
    }

    #[test]
    fn ghosts_keep_their_distance_at_any_rate() {
        for fps in [75.0, 90.0, 100.0, 144.0, 165.0, 200.0, 360.0] {
            let (l, _) = lags(fps);
            let (lo, hi) = l.iter().fold((9.0f64, 0.0f64), |(a, b), &l| (a.min(l), b.max(l)));
            assert!(hi - lo < 0.2, "{fps}: {lo} to {hi}");
            assert!(lo > 0.6 && hi < 1.4, "{fps}: {lo} to {hi}");
        }
    }

    #[test]
    fn few_pictures_kept_without_a_limit() {
        let (l, n) = lags(2000.0);
        assert!(n <= 8, "{n}");
        assert!(l.iter().all(|l| (l - 1.0).abs() < 0.2));
    }

    #[test]
    fn another_race_starts_anew() {
        let mut b = Blur { kept: Vec::new(), time: 0.0, blurred: false, back: 1 };
        b.begin(500.0);
        b.blurred = true;
        assert!(b.keep().is_some());
        b.begin(0.0);
        assert_eq!(b.ghost(), None);
    }
}
