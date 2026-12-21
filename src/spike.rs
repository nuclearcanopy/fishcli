//! Lag spike recorder.
//!
//! Always on and nearly free: each frame keeps the time of every stage
//! it went through, and any slow piece of work anywhere in the process
//! (`scope`) leaves a note. When a frame comes up late, or the main loop
//! is held up, one record goes to the log with everything known about
//! that moment: the stage times, the notes, the render laps, the machine
//! load. A summary of the frame gaps is written on exit.
//!
//! The log is `$XDG_CACHE_HOME/fishcli/spikes.log`, started afresh each
//! run. `FISHCLI_SPIKE=0` turns the recorder off; `FISHCLI_SPIKE_MS=n`
//! sets the gap that counts as a spike (default 40).

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static LIMIT_MS: AtomicU32 = AtomicU32::new(40);

/// A slow piece of work seen since the last record.
struct Note {
    at: Instant,
    name: &'static str,
    thread: String,
    ms: f32,
    /// Free text: which cell, which tile.
    what: String,
}

struct State {
    t0: Instant,
    log: Option<std::fs::File>,
    notes: Vec<Note>,
    /// Stage times of the main loop since the last frame went up: name,
    /// total ms, worst single ms, count.
    stages: Vec<(&'static str, f32, f32, u32)>,
    last_show: Option<Instant>,
    /// Frame gaps, in buckets of 1 ms up to 250.
    hist: Vec<u32>,
    spikes: u32,
    proc_last: Proc,
    /// Text the game supplies about where the player is.
    context: String,
}

#[derive(Clone, Copy, Default)]
struct Proc {
    minflt: u64,
    majflt: u64,
    utime: u64,
    stime: u64,
    vol: u64,
    invol: u64,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            t0: Instant::now(),
            log: None,
            notes: Vec::new(),
            stages: Vec::new(),
            last_show: None,
            hist: vec![0; 251],
            spikes: 0,
            proc_last: Proc::default(),
            context: String::new(),
        })
    })
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Start recording. Called once from `main`, never from the tests.
pub fn init() {
    if std::env::var("FISHCLI_SPIKE").is_ok_and(|v| v == "0") {
        return;
    }
    if let Some(ms) = std::env::var("FISHCLI_SPIKE_MS").ok().and_then(|v| v.parse().ok()) {
        LIMIT_MS.store(ms, Ordering::Relaxed);
    }
    let Some(dir) = dirs::cache_dir().map(|d| d.join("fishcli")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(mut f) = std::fs::File::create(dir.join("spikes.log")) else {
        return;
    };
    let _ = writeln!(
        f,
        "fishcli spike log, limit {} ms, {} cores, {}",
        LIMIT_MS.load(Ordering::Relaxed),
        std::thread::available_parallelism().map_or(0, |n| n.get()),
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
    );
    let mut s = state().lock().unwrap();
    s.log = Some(f);
    s.proc_last = proc_now();
    ON.store(true, Ordering::Relaxed);
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn proc_now() -> Proc {
    let mut p = Proc::default();
    // Fields after the command name, which may itself hold spaces.
    let stat = read("/proc/self/stat");
    if let Some(rest) = stat.rsplit(')').next() {
        let f: Vec<&str> = rest.split_whitespace().collect();
        let n = |i: usize| f.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
        p.minflt = n(7);
        p.majflt = n(9);
        p.utime = n(11);
        p.stime = n(12);
    }
    for line in read("/proc/self/status").lines() {
        let v = || line.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
        if line.starts_with("voluntary_ctxt_switches") {
            p.vol = v();
        } else if line.starts_with("nonvoluntary_ctxt_switches") {
            p.invol = v();
        }
    }
    p
}

/// Times a piece of work and leaves a note if it ran long. For work that
/// happens now and then and could hold a frame up: generating a cell,
/// planning a town, writing the save.
pub struct Scope {
    t: Option<Instant>,
    name: &'static str,
    min_ms: f32,
    what: String,
}

pub fn scope(name: &'static str, min_ms: f32) -> Scope {
    Scope { t: on().then(Instant::now), name, min_ms, what: String::new() }
}

impl Scope {
    /// Say which one: the cell, the town.
    pub fn what(mut self, f: impl FnOnce() -> String) -> Self {
        if self.t.is_some() {
            self.what = f();
        }
        self
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let Some(t) = self.t else {
            return;
        };
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        if ms >= self.min_ms {
            note(self.name, ms, std::mem::take(&mut self.what));
        }
    }
}

pub fn note(name: &'static str, ms: f32, what: String) {
    if !on() {
        return;
    }
    let thread = std::thread::current().name().unwrap_or("?").to_string();
    let mut s = state().lock().unwrap();
    if s.notes.len() < 4096 {
        s.notes.push(Note { at: Instant::now(), name, thread, ms, what });
    }
}

/// A stage of the main loop took this long.
pub fn stage(name: &'static str, ms: f32) {
    if !on() {
        return;
    }
    let mut s = state().lock().unwrap();
    match s.stages.iter_mut().find(|e| e.0 == name) {
        Some(e) => {
            e.1 += ms;
            e.2 = e.2.max(ms);
            e.3 += 1;
        }
        None => s.stages.push((name, ms, ms, 1)),
    }
    // A stage that long is a stall whether or not a frame was due.
    let limit = LIMIT_MS.load(Ordering::Relaxed) as f32;
    if ms >= limit && name != "wait" {
        record(&mut s, &format!("STALL in {name}: {ms:.1} ms"), &[], 0.0);
    }
}

/// Time a stage of the main loop.
pub fn timed<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    if !on() {
        return f();
    }
    let t = Instant::now();
    let r = f();
    stage(name, t.elapsed().as_secs_f32() * 1000.0);
    r
}

/// Where the player is, for the next record.
pub fn context(f: impl FnOnce() -> String) {
    if on() {
        state().lock().unwrap().context = f();
    }
}

// ---- render laps --------------------------------------------------------

thread_local! {
    static LAPS: std::cell::RefCell<Vec<(&'static str, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// One lap of the renderer, on the render thread.
pub fn lap(name: &'static str, ms: f32) {
    LAPS.with(|l| l.borrow_mut().push((name, ms)));
}

/// The laps of the frame just drawn, emptying the list.
pub fn take_laps() -> Vec<(&'static str, f32)> {
    LAPS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

// ---- frames -------------------------------------------------------------

/// What the render thread knows about a frame.
#[derive(Default)]
pub struct Frame {
    /// Waiting in the queue before the renderer took it.
    pub queued_ms: f32,
    pub render_ms: f32,
    /// Finished, waiting for the main loop to notice.
    pub landed_ms: f32,
    pub laps: Vec<(&'static str, f32)>,
}

/// A frame has gone up on screen.
pub fn shown(frame: &Frame, show_ms: f32) {
    if !on() {
        return;
    }
    let mut s = state().lock().unwrap();
    let now = Instant::now();
    let gap = s.last_show.map(|t| now.duration_since(t).as_secs_f32() * 1000.0);
    s.last_show = Some(now);
    if let Some(gap) = gap {
        let b = (gap as usize).min(250);
        s.hist[b] += 1;
        let limit = LIMIT_MS.load(Ordering::Relaxed) as f32;
        if gap >= limit {
            let head = format!(
                "SPIKE frame gap {gap:.1} ms: queued {:.1}, render {:.1}, landed-wait {:.1}, show {show_ms:.1}",
                frame.queued_ms, frame.render_ms, frame.landed_ms
            );
            record(&mut s, &head, &frame.laps, gap);
        }
    }
    s.stages.clear();
    // Notes older than a couple of seconds explain nothing any more.
    s.notes.retain(|n| now.duration_since(n.at).as_secs_f32() < 2.0);
}

/// The world went off screen (a menu): the next gap is not a spike.
pub fn hidden() {
    if on() {
        state().lock().unwrap().last_show = None;
    }
}

fn record(s: &mut State, head: &str, laps: &[(&'static str, f32)], gap: f32) {
    s.spikes += 1;
    let now = Instant::now();
    let t = now.duration_since(s.t0).as_secs_f32();
    let mut out = format!("\n[{t:9.3}s] {head}\n");
    if !s.context.is_empty() {
        out += &format!("  where: {}\n", s.context);
    }
    if !s.stages.is_empty() {
        out += "  main loop since last frame:";
        for (name, total, worst, n) in &s.stages {
            out += &format!(" {name} {total:.1}ms(worst {worst:.1}, x{n})");
        }
        out += "\n";
    }
    if !laps.is_empty() {
        let mut l: Vec<_> = laps.to_vec();
        l.sort_by(|a, b| b.1.total_cmp(&a.1));
        out += "  render laps:";
        for (name, ms) in l.iter().take(12) {
            out += &format!(" {name} {ms:.1}");
        }
        out += "\n";
    }
    let window = (gap / 1000.0).max(0.25) + 0.1;
    let mut any = false;
    for n in s.notes.iter().filter(|n| now.duration_since(n.at).as_secs_f32() < window) {
        if !any {
            out += "  slow work in that time:\n";
            any = true;
        }
        let ago = now.duration_since(n.at).as_secs_f32() * 1000.0;
        out += &format!("    {:>7.1} ms  {} [{}] {} (ended {ago:.0} ms ago)\n", n.ms, n.name, n.thread, n.what);
    }
    let p = proc_now();
    let l = s.proc_last;
    out += &format!(
        "  process since last record: minor faults {}, major faults {}, cpu user {} sys {} ticks, switches voluntary {} forced {}\n",
        p.minflt.saturating_sub(l.minflt),
        p.majflt.saturating_sub(l.majflt),
        p.utime.saturating_sub(l.utime),
        p.stime.saturating_sub(l.stime),
        p.vol.saturating_sub(l.vol),
        p.invol.saturating_sub(l.invol),
    );
    s.proc_last = p;
    let pick = |path: &str| read(path).lines().next().unwrap_or("").to_string();
    out += &format!(
        "  machine: loadavg {} | cpu pressure {} | io pressure {} | mem pressure {}\n",
        pick("/proc/loadavg"),
        pick("/proc/pressure/cpu"),
        pick("/proc/pressure/io"),
        pick("/proc/pressure/memory"),
    );
    if let Some(f) = s.log.as_mut() {
        let _ = f.write_all(out.as_bytes());
    }
}

/// Write the frame gap summary. Called on the way out.
pub fn finish() {
    if !on() {
        return;
    }
    let mut s = state().lock().unwrap();
    let total: u32 = s.hist.iter().sum();
    let mut out = format!("\nsummary: {total} frames, {} records\n", s.spikes);
    if total > 0 {
        let pct = |q: f32| {
            let want = (total as f32 * q) as u32;
            let mut acc = 0;
            for (ms, n) in s.hist.iter().enumerate() {
                acc += n;
                if acc >= want {
                    return ms;
                }
            }
            250
        };
        out += &format!(
            "  frame gap ms: p50 {} p90 {} p99 {} p99.9 {} (250 means 250 or more)\n",
            pct(0.5),
            pct(0.9),
            pct(0.99),
            pct(0.999)
        );
        for (lo, hi) in [(0, 8), (8, 17), (17, 25), (25, 40), (40, 70), (70, 120), (120, 250), (250, 251)] {
            let n: u32 = s.hist[lo..hi].iter().sum();
            out += &format!("  {lo:>3}..{hi:<3} ms: {n}\n");
        }
    }
    if let Some(f) = s.log.as_mut() {
        let _ = f.write_all(out.as_bytes());
    }
}
