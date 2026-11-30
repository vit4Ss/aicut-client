//! Source playback through libmpv (the LGPL build, shipped next to aicut.exe as libmpv-2.dll): hardware
//! decoding where it can, its own sound output and audio/video sync, quick exact seeks without restarting.
//! Frames come back through mpv's software render API into memory (BGRA) and are shown like any picture.
//! The library is loaded at run time; without it the caller falls back to the FFmpeg pipes (core/preview.rs).

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct Event {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

const PARAM_INVALID: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_SW_SIZE: c_int = 17;
const PARAM_SW_FORMAT: c_int = 18;
const PARAM_SW_STRIDE: c_int = 19;
const PARAM_SW_POINTER: c_int = 20;
const UPDATE_FRAME: u64 = 1;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_END_FILE: c_int = 7;

type Handle = *mut c_void;
type RenderCtx = *mut c_void;

/// The functions of libmpv this player uses.
struct Api {
    _lib: libloading::Library,
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
    command: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *mut Event,
    terminate_destroy: unsafe extern "C" fn(Handle),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    render_create: unsafe extern "C" fn(*mut RenderCtx, Handle, *mut RenderParam) -> c_int,
    render_set_update_callback: unsafe extern "C" fn(RenderCtx, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    render_update: unsafe extern "C" fn(RenderCtx) -> u64,
    render_render: unsafe extern "C" fn(RenderCtx, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(RenderCtx),
}

// the function pointers are plain C functions; libmpv is thread safe for these uses
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn candidates() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("AICUT_LIBMPV") {
        v.push(p.into());
    }
    let names: &[&str] = if cfg!(windows) { &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"] } else { &["libmpv.so.2", "libmpv.so", "libmpv.so.1"] };
    // next to aicut.exe first (the installer puts it there), then the system's search path
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.extend(names.iter().map(|n| dir.join(n)));
    }
    v.extend(names.iter().map(std::path::PathBuf::from));
    v
}

fn load() -> Result<Api> {
    let mut last = anyhow!(t!("找不到 libmpv"));
    for path in candidates() {
        // SAFETY: loading a shared library runs its initialisers; libmpv's are well behaved
        let lib = match unsafe { libloading::Library::new(&path) } {
            Ok(l) => l,
            Err(e) => {
                last = anyhow!("{}: {e}", path.display());
                continue;
            }
        };
        macro_rules! sym {
            ($name:literal) => {
                // SAFETY: the signature matches mpv/client.h and mpv/render.h (API 2.x)
                *unsafe { lib.get(concat!($name, "\0").as_bytes()) }.map_err(|e| anyhow!("{}: {e}", $name))?
            };
        }
        let api = Api {
            create: sym!("mpv_create"),
            initialize: sym!("mpv_initialize"),
            set_option_string: sym!("mpv_set_option_string"),
            set_property_string: sym!("mpv_set_property_string"),
            get_property: sym!("mpv_get_property"),
            free: sym!("mpv_free"),
            command: sym!("mpv_command"),
            wait_event: sym!("mpv_wait_event"),
            terminate_destroy: sym!("mpv_terminate_destroy"),
            error_string: sym!("mpv_error_string"),
            render_create: sym!("mpv_render_context_create"),
            render_set_update_callback: sym!("mpv_render_context_set_update_callback"),
            render_update: sym!("mpv_render_context_update"),
            render_render: sym!("mpv_render_context_render"),
            render_free: sym!("mpv_render_context_free"),
            _lib: lib,
        };
        log::info!("libmpv: {}", path.display());
        return Ok(api);
    }
    Err(last)
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(|| match load() {
        Ok(a) => Some(a),
        Err(e) => {
            log::info!("libmpv not available, playing with FFmpeg: {e:#}");
            None
        }
    })
    .as_ref()
}

/// libmpv can be used on this computer (waits for it to load; tests).
#[cfg(test)]
fn available() -> bool {
    std::env::var_os("AICUT_NO_MPV").is_none() && api().is_some()
}

/// Load libmpv on a thread of its own, at start: the library is large and loading it the first time after the
/// computer started (and the virus scan of it) took seconds — long enough to freeze the window when it
/// happened on the first click on play.
pub fn preload() {
    if std::env::var_os("AICUT_NO_MPV").is_none() {
        std::thread::Builder::new().name("mpv-load".into()).spawn(|| {
            let t0 = std::time::Instant::now();
            api();
            crate::perf::took(format_args!("loading libmpv"), t0);
        }).ok();
    }
}

/// Whether libmpv can be used, without waiting: None while it is still loading.
pub fn loaded() -> Option<bool> {
    if std::env::var_os("AICUT_NO_MPV").is_some() {
        return Some(false);
    }
    API.get().map(|a| a.is_some())
}

fn err(api: &Api, code: c_int) -> String {
    // SAFETY: mpv_error_string returns a static string for any code
    let s = unsafe { std::ffi::CStr::from_ptr((api.error_string)(code)) };
    s.to_string_lossy().into_owned()
}

enum Cmd {
    Pause(bool),
    Seek(f64),
    Quit,
}

/// What the player thread hands to the UI.
#[derive(Default)]
struct Shared {
    /// Newest frame: serial, size, BGRA bytes.
    frame: Mutex<Option<(u64, (u32, u32), Vec<u8>)>>,
    serial: AtomicU64,
    /// Seconds into the file, as f64 bits.
    time: AtomicU64,
    ended: AtomicBool,
    failed: Mutex<Option<String>>,
}

/// Woken by mpv when a new frame is due.
#[derive(Default)]
struct Wake {
    due: Mutex<bool>,
    cv: Condvar,
}

unsafe extern "C" fn on_update(ctx: *mut c_void) {
    // SAFETY: ctx is the Arc<Wake> the player thread keeps alive until the render context is freed
    let w = unsafe { &*(ctx as *const Wake) };
    *w.due.lock().unwrap() = true;
    w.cv.notify_one();
}

/// One file playing (or paused) in libmpv.
pub struct Mpv {
    tx: Sender<Cmd>,
    wake: Arc<Wake>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Mpv {
    /// Start playing `path` from `start` seconds; frames come at `size` (the picture's own shape).
    /// Open `path` at `start` (paused: ready to play at once, its first frame rendered). Waits for libmpv to
    /// start up — call it off the UI thread.
    pub fn open(path: &Path, start: f64, size: (u32, u32), paused: bool) -> Result<Mpv> {
        let api = api().ok_or_else(|| anyhow!(t!("libmpv 不可用")))?;
        let (tx, rx) = channel();
        let wake = Arc::new(Wake::default());
        let shared = Arc::new(Shared::default());
        shared.time.store(start.to_bits(), Ordering::Relaxed);
        let (ready_tx, ready_rx) = channel::<Result<()>>();
        let path = path.to_path_buf();
        let (w2, s2) = (wake.clone(), shared.clone());
        let thread = std::thread::Builder::new()
            .name("mpv".into())
            .spawn(move || {
                if let Err(e) = run(api, &path, start, size, paused, rx, &w2, &s2, &ready_tx) {
                    log::warn!("mpv: {e:#}");
                    *s2.failed.lock().unwrap() = Some(format!("{e:#}"));
                    ready_tx.send(Err(e)).ok();
                }
            })?;
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Mpv { tx, wake, shared, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => bail!(t!("libmpv 没有响应")),
        }
    }

    fn send(&self, c: Cmd) {
        self.tx.send(c).ok();
        self.wake.cv.notify_one();
    }

    pub fn set_pause(&self, pause: bool) {
        self.send(Cmd::Pause(pause));
    }

    /// Exact seek (keeps playing or paused as it was).
    pub fn seek(&self, t: f64) {
        self.shared.ended.store(false, Ordering::Relaxed);
        self.shared.time.store(t.to_bits(), Ordering::Relaxed);
        self.send(Cmd::Seek(t));
    }

    /// The newest frame if it is newer than `seen` (its serial, size, BGRA).
    pub fn take_frame(&self, seen: u64) -> Option<(u64, (u32, u32), Vec<u8>)> {
        let mut f = self.shared.frame.lock().unwrap();
        if f.as_ref().is_some_and(|(s, _, _)| *s > seen) {
            f.take()
        } else {
            None
        }
    }

    /// The serial of the newest frame rendered so far (frames after it are new).
    pub fn serial(&self) -> u64 {
        self.shared.serial.load(Ordering::Relaxed)
    }

    pub fn time(&self) -> f64 {
        f64::from_bits(self.shared.time.load(Ordering::Relaxed))
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> Option<String> {
        self.shared.failed.lock().unwrap().clone()
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(api: &Api, path: &Path, start: f64, size: (u32, u32), paused: bool, rx: Receiver<Cmd>, wake: &Arc<Wake>, shared: &Shared, ready: &Sender<Result<()>>) -> Result<()> {
    let c = |s: &str| CString::new(s).unwrap();
    // SAFETY: plain libmpv calls on a handle this thread owns; everything is freed below in order
    unsafe {
        let mpv = (api.create)();
        if mpv.is_null() {
            bail!(t!("mpv_create 失败"));
        }
        let opt = |k: &str, v: &str| (api.set_option_string)(mpv, c(k).as_ptr(), c(v).as_ptr());
        for (k, v) in [
            ("vo", "libmpv"),
            ("hwdec", "auto-copy"),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("terminal", "no"),
            ("msg-level", "all=error"),
            ("input-default-bindings", "no"),
            ("osc", "no"),
            ("audio-display", "no"),
            ("hr-seek", "yes"),
            ("start", &format!("{start:.3}")),
            ("pause", if paused { "yes" } else { "no" }),
        ] {
            opt(k, v);
        }
        let r = (api.initialize)(mpv);
        if r < 0 {
            (api.terminate_destroy)(mpv);
            bail!("mpv_initialize: {}", err(api, r));
        }
        let sw = c("sw");
        let mut params = [RenderParam { kind: PARAM_API_TYPE, data: sw.as_ptr() as *mut c_void }, RenderParam { kind: PARAM_INVALID, data: std::ptr::null_mut() }];
        let mut ctx: RenderCtx = std::ptr::null_mut();
        let r = (api.render_create)(&mut ctx, mpv, params.as_mut_ptr());
        if r < 0 {
            (api.terminate_destroy)(mpv);
            bail!("mpv_render_context_create: {}", err(api, r));
        }
        (api.render_set_update_callback)(ctx, Some(on_update), Arc::as_ptr(wake) as *mut c_void);
        let file = c(&path.to_string_lossy());
        let load = c("loadfile");
        let mut args = [load.as_ptr(), file.as_ptr(), std::ptr::null()];
        let r = (api.command)(mpv, args.as_mut_ptr());
        if r < 0 {
            (api.render_free)(ctx);
            (api.terminate_destroy)(mpv);
            bail!("loadfile: {}", err(api, r));
        }
        ready.send(Ok(())).ok();

        let (w, h) = (size.0.max(2) as usize, size.1.max(2) as usize);
        let stride = w * 4;
        // u32 storage: at least pixel-aligned, as the software renderer requires
        let mut buf = vec![0u32; w * h];
        let mut dims = [w as c_int, h as c_int];
        let fmt = c("bgr0");
        let mut stride_v: usize = stride;
        let time_pos = c("time-pos");
        let pause = c("pause");
        'run: loop {
            {
                let mut due = wake.due.lock().unwrap();
                if !*due {
                    due = wake.cv.wait_timeout(due, Duration::from_millis(15)).unwrap().0;
                }
                *due = false;
            }
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    Cmd::Quit => break 'run,
                    Cmd::Pause(p) => {
                        let v = c(if p { "yes" } else { "no" });
                        (api.set_property_string)(mpv, pause.as_ptr(), v.as_ptr());
                    }
                    Cmd::Seek(t) => {
                        let (seek, to, how) = (c("seek"), c(&format!("{t:.3}")), c("absolute+exact"));
                        let mut a = [seek.as_ptr(), to.as_ptr(), how.as_ptr(), std::ptr::null()];
                        (api.command)(mpv, a.as_mut_ptr());
                    }
                }
            }
            if (api.render_update)(ctx) & UPDATE_FRAME != 0 {
                let mut rp = [
                    RenderParam { kind: PARAM_SW_SIZE, data: dims.as_mut_ptr() as *mut c_void },
                    RenderParam { kind: PARAM_SW_FORMAT, data: fmt.as_ptr() as *mut c_void },
                    RenderParam { kind: PARAM_SW_STRIDE, data: &mut stride_v as *mut usize as *mut c_void },
                    RenderParam { kind: PARAM_SW_POINTER, data: buf.as_mut_ptr() as *mut c_void },
                    RenderParam { kind: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                if (api.render_render)(ctx, rp.as_mut_ptr()) >= 0 {
                    // "bgr0": the fourth byte is undefined; the picture is opaque
                    let mut bytes: Vec<u8> = buf.iter().flat_map(|p| p.to_ne_bytes()).collect();
                    for px in bytes.chunks_exact_mut(4) {
                        px[3] = 255;
                    }
                    let serial = shared.serial.fetch_add(1, Ordering::Relaxed) + 1;
                    if serial == 1 {
                        // which decoder mpv ended up with ("no": the processor decodes every frame)
                        let prop = |name: &str| {
                            let n = c(name);
                            let mut out: *mut c_char = std::ptr::null_mut();
                            if (api.get_property)(mpv, n.as_ptr(), 1 /* STRING */, &mut out as *mut *mut c_char as *mut c_void) >= 0 && !out.is_null() {
                                let v = std::ffi::CStr::from_ptr(out).to_string_lossy().into_owned();
                                (api.free)(out as *mut c_void);
                                v
                            } else {
                                "?".into()
                            }
                        };
                        log::info!("libmpv: {} {}x{} decoded with hwdec={}, drawn at {w}x{h}", prop("video-codec"), prop("width"), prop("height"), prop("hwdec-current"));
                    }
                    *shared.frame.lock().unwrap() = Some((serial, (w as u32, h as u32), bytes));
                }
            }
            loop {
                let ev = (api.wait_event)(mpv, 0.);
                if ev.is_null() {
                    break;
                }
                match (*ev).event_id {
                    EVENT_NONE => break,
                    EVENT_END_FILE => shared.ended.store(true, Ordering::Relaxed),
                    EVENT_SHUTDOWN => break 'run,
                    _ => {}
                }
            }
            let mut t = 0f64;
            if (api.get_property)(mpv, time_pos.as_ptr(), FORMAT_DOUBLE, &mut t as *mut f64 as *mut c_void) >= 0 {
                shared.time.store(t.to_bits(), Ordering::Relaxed);
            }
            // keep-open: at the end mpv pauses on the last frame; report it as ended
            let mut eof = c_int::default();
            let eof_name = c("eof-reached");
            if (api.get_property)(mpv, eof_name.as_ptr(), 3 /* FLAG */, &mut eof as *mut c_int as *mut c_void) >= 0 && eof != 0 {
                shared.ended.store(true, Ordering::Relaxed);
            }
        }
        (api.render_free)(ctx);
        (api.terminate_destroy)(mpv);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays a few seconds of a generated clip through libmpv (skipped where libmpv is not installed):
    /// frames arrive at the asked size, time moves on, an exact seek lands where asked, the end is reported.
    #[test]
    fn plays_seeks_and_ends() {
        if !available() {
            eprintln!("libmpv not available: skipped");
            return;
        }
        let Ok(tools) = crate::core::media::Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("m.mp4");
        let st = std::process::Command::new(&tools.ffmpeg)
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=3", "-f", "lavfi", "-i", "sine=d=3", "-shortest", "-c:v", "mpeg4", "-c:a", "aac"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let p = Mpv::open(&src, 0.5, (320, 180), false).unwrap();
        let mut seen = 0;
        let mut frames = 0;
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(6) && !p.ended() {
            if let Some((s, size, bgra)) = p.take_frame(seen) {
                seen = s;
                frames += 1;
                assert_eq!(size, (320, 180));
                assert_eq!(bgra.len(), 320 * 180 * 4);
                assert!(bgra.chunks_exact(4).all(|px| px[3] == 255));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(frames >= 10, "frames: {frames}");
        assert!(p.ended(), "the end is reported (time {})", p.time());
        assert!(p.time() > 2.5);
        p.seek(1.0);
        std::thread::sleep(Duration::from_millis(500));
        assert!((p.time() - 1.0).abs() < 0.6, "seek: {}", p.time());
        drop(p);
    }
}
