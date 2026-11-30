//! AICUT_PERF=1: one line a second in the log while video plays — how often the window was drawn, how long
//! building it took (average / longest), the longest gap between draws, how many video frames arrived, and (on
//! Windows) the CPU used by the whole process and by the UI thread alone, in % of one core. For chasing stutter
//! on real machines; with the variable unset nothing is measured.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AICUT_PERF").is_some())
}

struct Second {
    start: Instant,
    renders: u32,
    build: Duration,
    build_max: Duration,
    gap_max: Duration,
    frames: u32,
    cpu: Option<(u64, u64)>,
}

struct State {
    last_render: Option<Instant>,
    sec: Option<Second>,
    frames: u32,
}

static S: Mutex<State> = Mutex::new(State { last_render: None, sec: None, frames: 0 });

/// A video frame became a picture on screen.
pub fn frame() {
    if on() {
        if let Ok(mut s) = S.lock() {
            s.frames += 1;
        }
    }
}

/// The window was built in `build` (call on the UI thread); `playing`: video is playing.
pub fn render(build: Duration, playing: bool) {
    let Ok(mut s) = S.lock() else { return };
    let now = Instant::now();
    let gap = s.last_render.map(|t| now - t).unwrap_or_default();
    s.last_render = Some(now);
    if !playing {
        s.sec = None;
        s.frames = 0;
        return;
    }
    let frames = std::mem::take(&mut s.frames);
    let sec = s.sec.get_or_insert_with(|| Second { start: now, renders: 0, build: Duration::ZERO, build_max: Duration::ZERO, gap_max: Duration::ZERO, frames: 0, cpu: cpu_times() });
    sec.renders += 1;
    sec.build += build;
    sec.build_max = sec.build_max.max(build);
    sec.gap_max = sec.gap_max.max(gap);
    sec.frames += frames;
    let span = now - sec.start;
    if span >= Duration::from_secs(1) {
        let secs = span.as_secs_f64();
        let cpu = match (sec.cpu, cpu_times()) {
            // times in 100 ns units: % of one core = Δ / (secs × 10⁷) × 100
            (Some((p0, m0)), Some((p1, m1))) => format!(", cpu {:.0}% (ui thread {:.0}%)", (p1 - p0) as f64 / secs / 1e5, (m1 - m0) as f64 / secs / 1e5),
            _ => String::new(),
        };
        log::info!(
            "perf: {:.0} draws/s, build avg {:.1} ms max {:.1} ms, longest gap {:.0} ms, {:.0} video frames/s{cpu}",
            sec.renders as f64 / secs,
            sec.build.as_secs_f64() * 1e3 / sec.renders.max(1) as f64,
            sec.build_max.as_secs_f64() * 1e3,
            sec.gap_max.as_secs_f64() * 1e3,
            sec.frames as f64 / secs,
        );
        s.sec = None;
    }
}

/// A thread that logs every second the process works hard while nothing is drawn for playback (a cut, a seek,
/// analysis): what spikes when the user is not playing.
pub fn start_sampler() {
    if !on() {
        return;
    }
    std::thread::Builder::new()
        .name("perf".into())
        .spawn(|| {
            let mut last = cpu_times();
            let mut at = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = cpu_times();
                let secs = at.elapsed().as_secs_f64();
                at = Instant::now();
                if let (Some((p0, _)), Some((p1, _))) = (last, now) {
                    let pct = (p1 - p0) as f64 / secs / 1e5;
                    let playing = S.lock().map(|s| s.sec.is_some()).unwrap_or(false);
                    if pct > 60. && !playing {
                        log::info!("perf: busy, cpu {pct:.0}% (not playing)");
                    }
                }
                last = now;
            }
        })
        .ok();
}

/// Log how long `what` took (when measuring).
pub fn took(what: std::fmt::Arguments, since: Instant) {
    if on() {
        log::info!("perf: {what} took {:.0} ms", since.elapsed().as_secs_f64() * 1e3);
    }
}

/// CPU time used so far by the process and by the calling thread (100 ns units).
#[cfg(windows)]
fn cpu_times() -> Option<(u64, u64)> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes};
    let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.ok()?;
    let process = ft(k) + ft(u);
    unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) }.ok()?;
    Some((process, ft(k) + ft(u)))
}

#[cfg(not(windows))]
fn cpu_times() -> Option<(u64, u64)> {
    None
}
