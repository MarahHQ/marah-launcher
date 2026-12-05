//! The player inside the launcher window: a game's trailer, or a video of the Media Library or one
//! the core streams from the Media Catalog (an address on this computer).
//! libmpv, shipped beside the app (or the system's), decodes the video and plays the sound. Its
//! software render API draws each frame into memory on a render thread, and the theme shows the
//! frame as an image. Nothing shares OpenGL state with the UI renderer. Without libmpv the
//! theme opens trailers in the browser, and videos in the system's player. One plays at a time.
//!
//! Called only from the UI thread; frames come back through `frame`, from the render thread,
//! each with the number of the session it belongs to. A frame that reaches the UI after its
//! session closed is late: [`is_current`] says so, and the UI drops it.
#![allow(unsafe_code)] // libmpv's C API, loaded at run time: each call follows mpv/client.h and mpv/render.h.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;

type Handle = *mut c_void;
type RenderCtx = *mut c_void;

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

// From mpv/client.h and mpv/render.h (stable ABI).
const PARAM_END: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_SW_SIZE: c_int = 17;
const PARAM_SW_FORMAT: c_int = 18;
const PARAM_SW_STRIDE: c_int = 19;
const PARAM_SW_POINTER: c_int = 20;
const UPDATE_FRAME: u64 = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const END_FILE_EOF: c_int = 0;
const END_FILE_ERROR: c_int = 4;
/// Frames are drawn at the video's own size, at most this big; the GPU scales them to the screen.
const MAX_SIZE: (i64, i64) = (1920, 1080);

struct Lib {
    _lib: libloading::Library,
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    wait_event: unsafe extern "C" fn(Handle, f64) -> *mut Event,
    terminate_destroy: unsafe extern "C" fn(Handle),
    render_create: unsafe extern "C" fn(*mut RenderCtx, Handle, *mut RenderParam) -> c_int,
    render_set_update_callback: unsafe extern "C" fn(RenderCtx, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    render_update: unsafe extern "C" fn(RenderCtx) -> u64,
    render: unsafe extern "C" fn(RenderCtx, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(RenderCtx),
}

/// Where libmpv is: shipped beside the app first, then the system's.
fn libmpv_candidates() -> Vec<std::path::PathBuf> {
    let exe_dir =
        std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf)).unwrap_or_default();
    let (shipped, system): (&[&str], &[&str]) = if cfg!(target_os = "macos") {
        (
            &["lib/libmpv.2.dylib", "../Frameworks/libmpv.2.dylib"],
            &["/opt/homebrew/lib/libmpv.2.dylib", "/usr/local/lib/libmpv.2.dylib", "libmpv.2.dylib"],
        )
    } else if cfg!(windows) {
        (&["libmpv-2.dll"], &["libmpv-2.dll", "mpv-2.dll"])
    } else {
        // lib/ beside the binary in the tarball; usr/lib beside usr/bin in the AppImage.
        (
            &["lib/libmpv.so.2", "lib/libmpv.so.1", "../lib/libmpv.so.2", "../lib/libmpv.so.1"],
            &["libmpv.so.2", "libmpv.so.1"],
        )
    };
    shipped.iter().map(|p| exe_dir.join(p)).chain(system.iter().map(std::path::PathBuf::from)).collect()
}

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| {
        let lib = libmpv_candidates().iter().find_map(|n| unsafe { libloading::Library::new(n) }.ok())?;
        // Each signature follows libmpv's public C API; the library outlives every pointer.
        unsafe {
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes()).ok()?
                };
            }
            Some(Lib {
                create: sym!("mpv_create"),
                initialize: sym!("mpv_initialize"),
                set_option_string: sym!("mpv_set_option_string"),
                command: sym!("mpv_command"),
                set_property_string: sym!("mpv_set_property_string"),
                get_property: sym!("mpv_get_property"),
                get_property_string: sym!("mpv_get_property_string"),
                free: sym!("mpv_free"),
                wait_event: sym!("mpv_wait_event"),
                terminate_destroy: sym!("mpv_terminate_destroy"),
                render_create: sym!("mpv_render_context_create"),
                render_set_update_callback: sym!("mpv_render_context_set_update_callback"),
                render_update: sym!("mpv_render_context_update"),
                render: sym!("mpv_render_context_render"),
                render_free: sym!("mpv_render_context_free"),
                _lib: lib,
            })
        }
    })
    .as_ref()
}

/// Whether the window can play videos (libmpv is installed).
pub fn available() -> bool {
    lib().is_some()
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

/// Wakes the render thread when mpv has a new frame, or when the player closes.
#[derive(Default)]
struct Signal {
    pending: Mutex<bool>,
    cv: Condvar,
}

impl Signal {
    fn notify(&self) {
        *self.pending.lock().unwrap() = true;
        self.cv.notify_one();
    }
}

unsafe extern "C" fn on_update(ctx: *mut c_void) {
    // SAFETY: `ctx` is the `Signal` the player keeps alive until the render context is freed.
    unsafe { (*(ctx as *const Signal)).notify() };
}

/// Raw mpv pointers handed to the render thread. mpv's API is thread-safe; the render context
/// is only used by that thread, and the player waits for it before destroying anything.
struct Ptrs(Handle, RenderCtx);
unsafe impl Send for Ptrs {}

struct Player {
    /// The session's number: each `open` starts a new one.
    session: u64,
    mpv: Handle,
    signal: Arc<Signal>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    loaded: bool,
    ended: Option<Result<(), String>>,
}

/// The last session's number.
static SESSIONS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static PLAYER: RefCell<Option<Player>> = const { RefCell::new(None) };
}

/// Start playing `target`, an address or a file's full path, at `start` seconds. `frame`
/// receives each new frame (from the render thread), with the session's number.
pub fn open(
    target: &str,
    start: f64,
    frame: impl Fn(u64, slint::SharedPixelBuffer<slint::Rgba8Pixel>) + Send + 'static,
) -> Result<(), String> {
    let lib = lib().ok_or("Playing in the window needs libmpv")?;
    close();
    unsafe {
        let mpv = (lib.create)();
        if mpv.is_null() {
            return Err("Could not start the video player".into());
        }
        for (k, v) in [
            ("vo", "libmpv"),
            // The GPU decodes when it can, and mpv copies each frame back to memory for the
            // software renderer; else the CPU decodes.
            ("hwdec", "auto-copy"),
            ("terminal", "no"),
            ("osc", "no"),
            ("ytdl", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("keep-open", "no"),
            ("audio-client-name", launcher_api::brand::PRODUCT_NAME),
            ("cache", "yes"),
            ("idle", "yes"),
            // The player's language first, then the file's default track.
            ("alang", "auto"),
            ("slang", "auto"),
        ] {
            (lib.set_option_string)(mpv, cstr(k).as_ptr(), cstr(v).as_ptr());
        }
        // An option, not loadfile's options argument: that argument moved in mpv 0.38.
        (lib.set_option_string)(mpv, cstr("start").as_ptr(), cstr(&format!("{:.3}", start.max(0.0))).as_ptr());
        if (lib.initialize)(mpv) < 0 {
            (lib.terminate_destroy)(mpv);
            return Err("Could not start the video player".into());
        }
        let api = cstr("sw");
        let mut params = [
            RenderParam { kind: PARAM_API_TYPE, data: api.as_ptr() as *mut c_void },
            RenderParam { kind: PARAM_END, data: std::ptr::null_mut() },
        ];
        let mut ctx: RenderCtx = std::ptr::null_mut();
        if (lib.render_create)(&mut ctx, mpv, params.as_mut_ptr()) < 0 || ctx.is_null() {
            (lib.terminate_destroy)(mpv);
            return Err("This libmpv can't draw video for the launcher".into());
        }
        let signal = Arc::new(Signal::default());
        (lib.render_set_update_callback)(ctx, Some(on_update), Arc::as_ptr(&signal) as *mut c_void);
        // Only now load the file: mpv drops the video track if it starts before a renderer exists.
        let (load, target) = (cstr("loadfile"), cstr(target));
        let mut args = [load.as_ptr(), target.as_ptr(), std::ptr::null()];
        (lib.command)(mpv, args.as_mut_ptr());
        let stop = Arc::new(AtomicBool::new(false));
        let session = SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = move |pixels| frame(session, pixels);
        let ptrs = Ptrs(mpv, ctx);
        let (thread_signal, thread_stop) = (signal.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("trailer".into())
            .spawn(move || {
                let ptrs = ptrs;
                render_loop(lib, ptrs.0, ptrs.1, &thread_signal, &thread_stop, &frame);
                (lib.render_set_update_callback)(ptrs.1, None, std::ptr::null_mut());
                (lib.render_free)(ptrs.1);
            })
            .map_err(|e| e.to_string())?;
        PLAYER.with(|p| {
            *p.borrow_mut() =
                Some(Player { session, mpv, signal, stop, thread: Some(thread), loaded: false, ended: None })
        });
    }
    Ok(())
}

/// 64 bytes, aligned to 64: mpv converts fast only into memory and rows aligned so.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Line([u8; 64]);

/// Draw each new frame into one reused, aligned buffer, then copy it into a fresh buffer for
/// the UI, with every pixel opaque.
fn render_loop(
    lib: &Lib,
    mpv: Handle,
    ctx: RenderCtx,
    signal: &Signal,
    stop: &AtomicBool,
    frame: &dyn Fn(slint::SharedPixelBuffer<slint::Rgba8Pixel>),
) {
    let mut drawn: Vec<Line> = Vec::new();
    loop {
        {
            let mut pending = signal.pending.lock().unwrap();
            while !*pending && !stop.load(Ordering::Acquire) {
                pending = signal.cv.wait(pending).unwrap();
            }
            *pending = false;
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        unsafe {
            if (lib.render_update)(ctx) & UPDATE_FRAME == 0 {
                continue;
            }
            let (w, h) = (get_int(lib, mpv, "dwidth"), get_int(lib, mpv, "dheight"));
            if w <= 0 || h <= 0 {
                continue;
            }
            let scale = (MAX_SIZE.0 as f64 / w as f64).min(MAX_SIZE.1 as f64 / h as f64).min(1.0);
            let (w, h) = (((w as f64 * scale) as u32).max(2), ((h as f64 * scale) as u32).max(2));
            let mut stride = (w as usize * 4).next_multiple_of(64);
            let lines = stride / 64 * h as usize;
            if drawn.len() != lines {
                drawn = vec![Line([0; 64]); lines];
            }
            let mut size = [w as c_int, h as c_int];
            let format = cstr("rgb0");
            let mut params = [
                RenderParam { kind: PARAM_SW_SIZE, data: size.as_mut_ptr() as *mut c_void },
                RenderParam { kind: PARAM_SW_FORMAT, data: format.as_ptr() as *mut c_void },
                RenderParam { kind: PARAM_SW_STRIDE, data: &mut stride as *mut usize as *mut c_void },
                RenderParam { kind: PARAM_SW_POINTER, data: drawn.as_mut_ptr() as *mut c_void },
                RenderParam { kind: PARAM_END, data: std::ptr::null_mut() },
            ];
            if (lib.render)(ctx, params.as_mut_ptr()) < 0 {
                continue;
            }
            // SAFETY: `drawn` is `lines` lines of 64 bytes, `stride * h` bytes, all set.
            let bytes = std::slice::from_raw_parts(drawn.as_ptr() as *const u8, stride * h as usize);
            frame(opaque(bytes, stride, w, h));
        }
    }
}

/// The `w` by `h` picture in `bytes`, rows `stride` apart, as a buffer for the UI. "rgb0"
/// leaves each pixel's fourth byte undefined: every pixel becomes opaque.
fn opaque(bytes: &[u8], stride: usize, w: u32, h: u32) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    let row = w as usize * 4;
    for (to, from) in buffer.make_mut_bytes().chunks_exact_mut(row).zip(bytes.chunks(stride)) {
        for (to, from) in to.as_chunks_mut::<4>().0.iter_mut().zip(from[..row].as_chunks::<4>().0) {
            *to = [from[0], from[1], from[2], 255];
        }
    }
    buffer
}

/// Whether `session` is the one playing: a frame of an earlier one is late.
pub fn is_current(session: u64) -> bool {
    PLAYER.with(|p| p.borrow().as_ref().is_some_and(|p| p.session == session))
}

/// Stop playback and free the player.
pub fn close() {
    let Some(mut p) = PLAYER.with(|p| p.borrow_mut().take()) else { return };
    let Some(lib) = lib() else { return };
    p.stop.store(true, Ordering::Release);
    p.signal.notify();
    if let Some(thread) = p.thread.take() {
        let _ = thread.join();
    }
    unsafe { (lib.terminate_destroy)(p.mpv) };
}

fn with_player<T>(f: impl FnOnce(&Lib, &mut Player) -> T) -> Option<T> {
    let lib = lib()?;
    PLAYER.with(|p| p.borrow_mut().as_mut().map(|p| f(lib, p)))
}

pub fn toggle_pause() {
    with_player(|lib, p| unsafe {
        let paused = get_flag(lib, p.mpv, "pause");
        (lib.set_property_string)(p.mpv, cstr("pause").as_ptr(), cstr(if paused { "no" } else { "yes" }).as_ptr());
    });
}

pub fn seek(seconds: f64, absolute: bool) {
    with_player(|lib, p| unsafe {
        let (cmd, amount, how) =
            (cstr("seek"), cstr(&format!("{seconds:.2}")), cstr(if absolute { "absolute" } else { "relative" }));
        let mut args = [cmd.as_ptr(), amount.as_ptr(), how.as_ptr(), std::ptr::null()];
        (lib.command)(p.mpv, args.as_mut_ptr());
    });
}

/// Turns the sound `step` up, or down when negative.
pub fn add_volume(step: f64) {
    run(&["add", "volume", &format!("{step:.0}")]);
}

/// Plays the next audio track, or shows the next subtitles (then none, then the first again).
pub fn next_track(kind: launcher_ui_host::PlayerTrack) {
    run(&["cycle", if kind == launcher_ui_host::PlayerTrack::Audio { "aid" } else { "sid" }]);
}

/// Runs the mpv command `args` on the open player.
fn run(args: &[&str]) {
    with_player(|lib, p| unsafe {
        let args: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).chain([std::ptr::null()]).collect();
        (lib.command)(p.mpv, ptrs.as_mut_ptr());
    });
}

/// The text of the property `name`, or `None` when it has none.
unsafe fn get_text(lib: &Lib, mpv: Handle, name: &str) -> Option<String> {
    unsafe {
        let text = (lib.get_property_string)(mpv, cstr(name).as_ptr());
        if text.is_null() {
            return None;
        }
        let owned = std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned();
        (lib.free)(text as *mut c_void);
        Some(owned).filter(|t| !t.is_empty())
    }
}

/// The name of the audio track or the subtitles that play: their title, else their language,
/// else their number. `None` for no subtitles.
unsafe fn track_name(lib: &Lib, mpv: Handle, kind: &str) -> Option<String> {
    unsafe {
        let id = get_text(lib, mpv, &format!("current-tracks/{kind}/id"))?;
        get_text(lib, mpv, &format!("current-tracks/{kind}/title"))
            .or_else(|| get_text(lib, mpv, &format!("current-tracks/{kind}/lang")))
            .or(Some(format!("Track {id}")))
    }
}

/// How many tracks of `kind` ("audio", "sub") the file has.
unsafe fn track_count(lib: &Lib, mpv: Handle, kind: &str) -> u32 {
    unsafe {
        let count = get_int(lib, mpv, "track-list/count");
        (0..count).filter(|at| get_text(lib, mpv, &format!("track-list/{at}/type")).as_deref() == Some(kind)).count()
            as u32
    }
}

unsafe fn get_flag(lib: &Lib, mpv: Handle, name: &str) -> bool {
    let mut v: c_int = 0;
    unsafe { (lib.get_property)(mpv, cstr(name).as_ptr(), FORMAT_FLAG, &mut v as *mut c_int as *mut c_void) };
    v != 0
}

unsafe fn get_int(lib: &Lib, mpv: Handle, name: &str) -> i64 {
    let mut v = 0i64;
    unsafe { (lib.get_property)(mpv, cstr(name).as_ptr(), FORMAT_INT64, &mut v as *mut i64 as *mut c_void) };
    v
}

unsafe fn get_double(lib: &Lib, mpv: Handle, name: &str) -> f64 {
    let mut v = 0f64;
    unsafe { (lib.get_property)(mpv, cstr(name).as_ptr(), FORMAT_DOUBLE, &mut v as *mut f64 as *mut c_void) };
    v
}

pub struct Status {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    /// Still opening or buffering.
    pub loading: bool,
    /// The sound's volume, 0 to 100.
    pub volume: f64,
    /// The audio track and the subtitles that play; `None` for no subtitles.
    pub audio: Option<String>,
    pub subtitles: Option<String>,
    /// How many audio tracks and subtitles the file has.
    pub audio_tracks: u32,
    pub subtitle_tracks: u32,
    /// Playback finished (Ok) or failed (Err), and the player should close.
    pub ended: Option<Result<(), String>>,
}

/// Current playback state; also handles mpv's events. Call a few times a second.
pub fn poll() -> Option<Status> {
    with_player(|lib, p| unsafe {
        loop {
            let e = &*(lib.wait_event)(p.mpv, 0.0);
            match e.id {
                EVENT_NONE => break,
                EVENT_FILE_LOADED => p.loaded = true,
                EVENT_END_FILE => {
                    let reason = if e.data.is_null() { 0 } else { *(e.data as *const c_int) };
                    // Only the end of the file is an end: an error, or mpv stopping, isn't.
                    p.ended = Some(match reason {
                        END_FILE_EOF => Ok(()),
                        END_FILE_ERROR => Err("The video couldn't be played".into()),
                        _ => Err("The player stopped".into()),
                    });
                }
                _ => {}
            }
        }
        Status {
            position: get_double(lib, p.mpv, "time-pos"),
            duration: get_double(lib, p.mpv, "duration"),
            paused: get_flag(lib, p.mpv, "pause"),
            loading: !p.loaded || get_flag(lib, p.mpv, "paused-for-cache"),
            volume: get_double(lib, p.mpv, "volume"),
            audio: track_name(lib, p.mpv, "audio"),
            subtitles: track_name(lib, p.mpv, "sub"),
            audio_tracks: track_count(lib, p.mpv, "audio"),
            subtitle_tracks: track_count(lib, p.mpv, "sub"),
            ended: p.ended.clone(),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// mpv's rows are wider than the picture, with an undefined fourth byte: the UI's buffer
    /// has only the picture's pixels, each opaque.
    #[test]
    fn a_drawn_frame_becomes_an_opaque_picture_without_the_rows_padding() {
        let (w, h, stride) = (3, 2, 16);
        let mut bytes = vec![9u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                let at = y * stride + x * 4;
                bytes[at..at + 4].copy_from_slice(&[(10 * y + x) as u8, 1, 2, 0]);
            }
        }
        let picture = super::opaque(&bytes, stride, w as u32, h as u32);
        let pixels: Vec<[u8; 4]> = picture.as_slice().iter().map(|p| [p.r, p.g, p.b, p.a]).collect();
        assert_eq!(
            pixels,
            [[0, 1, 2, 255], [1, 1, 2, 255], [2, 1, 2, 255], [10, 1, 2, 255], [11, 1, 2, 255], [12, 1, 2, 255]]
        );
    }

    /// Plays a short made-up video through the real libmpv and checks frames come. Opt in with
    /// MARAH_PLAYER_TESTS=1; it needs libmpv and ffmpeg on the machine.
    #[test]
    fn libmpv_plays_a_video_into_frames() {
        if std::env::var_os("MARAH_PLAYER_TESTS").is_none() {
            eprintln!("SKIPPED: set MARAH_PLAYER_TESTS=1 to play a video through libmpv");
            return;
        }
        assert!(super::available(), "libmpv: none found");
        let video = std::env::temp_dir().join(format!("marah-launcher-player-test-{}.mp4", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x240:rate=30",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&video)
            .status()
            .expect("ffmpeg");
        assert!(made.success());

        let frames = Arc::new(AtomicUsize::new(0));
        let seen = frames.clone();
        let size = Arc::new(std::sync::Mutex::new((0, 0)));
        let sized = size.clone();
        super::open(video.to_str().unwrap(), 0.0, move |_, pixels| {
            *sized.lock().unwrap() = (pixels.width(), pixels.height());
            seen.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        let started = Instant::now();
        let mut last = None;
        while started.elapsed() < Duration::from_secs(5) {
            last = super::poll();
            if frames.load(Ordering::SeqCst) > 10 && last.as_ref().is_some_and(|s| s.position > 0.2) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        super::close();
        let _ = std::fs::remove_file(&video);
        let status = last.expect("the player answers");
        assert!(frames.load(Ordering::SeqCst) > 10, "{} frames", frames.load(Ordering::SeqCst));
        assert_eq!(*size.lock().unwrap(), (320, 240));
        assert!((status.duration - 2.0).abs() < 0.2, "duration {}", status.duration);
        assert!(status.position > 0.0);
    }

    /// Plays a file of the Media Library through the real libmpv: a path with spaces and
    /// Arabic, from a start second, with two audio tracks and a volume step. Opt in as above.
    #[test]
    fn libmpv_plays_a_library_file_from_its_place_and_changes_tracks() {
        if std::env::var_os("MARAH_PLAYER_TESTS").is_none() {
            eprintln!("SKIPPED: set MARAH_PLAYER_TESTS=1 to play a video through libmpv");
            return;
        }
        let dir = std::env::temp_dir().join(format!("marah-launcher-player-test-{}", std::process::id()));
        let folder = dir.join("كرتون قديم");
        std::fs::create_dir_all(&folder).unwrap();
        let video = folder.join("توم و جيري 1.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error"])
            .args(["-f", "lavfi", "-i", "testsrc=duration=6:size=320x240:rate=30"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=6"])
            .args(["-f", "lavfi", "-i", "sine=frequency=880:duration=6"])
            .args(["-map", "0", "-map", "1", "-map", "2", "-c:v", "mpeg4", "-c:a", "aac"])
            .args(["-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=ara"])
            .arg(&video)
            .status()
            .expect("ffmpeg");
        assert!(made.success());

        super::open(video.to_str().unwrap(), 3.0, |_, _| {}).unwrap();
        let wait = |done: &dyn Fn(&super::Status) -> bool| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(5) {
                if let Some(status) = super::poll().filter(|s| done(s)) {
                    return status;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("the player didn't get there")
        };
        let first = wait(&|s| !s.loading && s.position > 0.0);
        assert!(first.position >= 2.9, "it starts at its place: {}", first.position);
        assert_eq!(first.audio_tracks, 2);
        let audio = first.audio.clone();

        super::next_track(launcher_ui_host::PlayerTrack::Audio);
        super::add_volume(-10.0);
        let changed = wait(&|s| s.audio != audio);
        super::close();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            (changed.volume - (first.volume - 10.0)).abs() < 0.5,
            "volume {} then {}",
            first.volume,
            changed.volume
        );
        assert!(changed.audio.is_some_and(|a| ["eng", "ara"].contains(&a.as_str())));
    }
}
