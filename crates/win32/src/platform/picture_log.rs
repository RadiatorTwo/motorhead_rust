//! `<PREFIX>_PICTURE_LOG=file` (test switch): one line per picture shown, to find out why the
//! frame rate drops now and then. Glide counts its draws and vertices; the game adds counters
//! of its own (`count`, named by `columns`) and the kind of picture (`kind`). A line: the time
//! since the first picture, the picture's time (since the last one), waited for the pace,
//! handed over, Glide's draws and vertices, then the game's kind and counters.
use std::io::Write;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The game's counters: at most this many.
pub const COUNTERS: usize = 6;

struct Log {
    out: std::io::BufWriter<std::fs::File>,
    start: Instant,
    last: Instant,
    lines: u64,
}

fn log() -> Option<&'static Mutex<Log>> {
    static LOG: OnceLock<Option<Mutex<Log>>> = OnceLock::new();
    LOG.get_or_init(|| {
        let path = recomp::config::env("PICTURE_LOG")?;
        let file = std::fs::File::create(&path).ok()?;
        let now = Instant::now();
        Some(Mutex::new(Log {
            out: std::io::BufWriter::new(file),
            start: now,
            last: now,
            lines: 0,
        }))
    })
    .as_ref()
}

pub fn on() -> bool {
    log().is_some()
}

static DRAWS: AtomicU64 = AtomicU64::new(0);
static VERTICES: AtomicU64 = AtomicU64::new(0);
static GAME: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];
static KIND: AtomicU8 = AtomicU8::new(b'-');
static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();

/// The game's counters' names (their order is `count`'s index), once.
pub fn columns(names: &[&'static str]) {
    let _ = NAMES.set(names[..names.len().min(COUNTERS)].to_vec());
}

/// One of the game's counters goes up by `n` for the picture being drawn.
pub fn count(i: usize, n: u64) {
    GAME[i].fetch_add(n, Relaxed);
}

/// The kind of the picture being drawn (a letter, the game's own).
pub fn kind(k: u8) {
    KIND.store(k, Relaxed);
}

/// Glide drew `vertices` in one draw.
pub(super) fn draw(vertices: usize) {
    DRAWS.fetch_add(1, Relaxed);
    VERTICES.fetch_add(vertices as u64, Relaxed);
}

/// A picture was shown: one line.
pub(super) fn picture(paced: Duration, shown: Duration) {
    let Some(log) = log() else { return };
    let l = &mut *log.lock().unwrap();
    let now = Instant::now();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    // nothing before the game has named its counters (menus, loading)
    let Some(names) = NAMES.get() else {
        DRAWS.store(0, Relaxed);
        VERTICES.store(0, Relaxed);
        GAME.iter().for_each(|g| g.store(0, Relaxed));
        l.last = now;
        l.start = now;
        return;
    };
    if l.lines == 0 {
        let _ = writeln!(
            l.out,
            "t_ms\tms\tpaced\tshown\tdraws\tvertices\tkind\t{}",
            names.join("\t")
        );
    }
    let _ = write!(
        l.out,
        "{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}\t{}\t{}",
        ms(now - l.start),
        ms(now - l.last),
        ms(paced),
        ms(shown),
        DRAWS.swap(0, Relaxed),
        VERTICES.swap(0, Relaxed),
        KIND.swap(b'-', Relaxed) as char
    );
    for g in &GAME[..names.len()] {
        let _ = write!(l.out, "\t{}", g.swap(0, Relaxed));
    }
    let _ = writeln!(l.out);
    l.last = now;
    l.lines += 1;
    if l.lines % 256 == 0 {
        let _ = l.out.flush();
    }
}
