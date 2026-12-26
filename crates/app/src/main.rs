//! The launcher.
//!
//! The core runs on a tokio runtime. The UI runs on the main thread in Slint's event loop,
//! where the app shell (`launcher_ui_host::AppShell`) owns the theme host. This file wires the
//! two: core events, controller presses and the tick go to the shell on the UI thread, and the
//! shell reaches the system through `platform.rs`.

mod archives;
mod arenas;
mod args;
mod audio;
mod awake;
mod clock;
mod controller_probe;
mod desktop;
mod disk;
mod gamepad;
mod gpu_probe;
mod hardware;
mod http;
mod libarchive;
mod platform;
mod player;
mod processes;
#[cfg(test)]
mod real_releases;
mod runtime;
mod torrent_storage;
mod torrents;
mod update;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use launcher_core::{Command, Core, HostConfig, Kernel, TokioClock};
use launcher_ui_host::{AppShell, ShellOptions};

// Linked for their compile-time plugin factories.
use emu_kyty as _;
use emu_lichii as _;
use emu_pc as _;
use emu_ps1 as _;
use emu_retro as _;
use emu_shadps4 as _;
use emu_steam as _;
use playstation_store as _;
use release_catalog as _;
use system_host as _;
use telegram_channels as _;
use theme_classic as _;
use theme_default as _;

fn main() {
    // First: the start again with glibc's heap cap set comes before any thread or file.
    arenas::cap();
    let launched = Instant::now();
    // calloop, under the window's event loop, warns when an event comes for a source it has just
    // removed, and then drops the event: no problem, so only its errors show.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,calloop=error".into()),
        )
        .init();
    // The graphics probe the "This PC" check runs in a child process: print the cards, exit.
    let raw: Vec<String> = std::env::args().collect();
    if let Some(at) = raw.iter().position(|a| a == "--supports") {
        std::process::exit(if raw.get(at + 1).is_some_and(|f| args::supports(f)) { 0 } else { 1 });
    }
    if raw.iter().any(|a| a == "--probe-controllers") {
        std::process::exit(if controller_probe::print() { 0 } else { 1 });
    }
    if raw.iter().any(|a| a == "--probe-gpu") {
        let data_dir = raw.iter().position(|a| a == "--data-dir").and_then(|i| raw.get(i + 1)).map(PathBuf::from);
        let found = gpu_probe::print(&data_dir.unwrap_or_else(args::default_data_dir));
        std::process::exit(if found { 0 } else { 1 });
    }
    let args = match args::parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    update::apply_launcher_update(&args.data_dir);
    if let Err(message) = run(args, launched) {
        tracing::error!("{message}");
        eprintln!("launcher: {message}");
        std::process::exit(1);
    }
}

/// The longest the app waits for the core to close down when it quits.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);
/// How long after the shutdown's limit the app ends anyway, whatever still runs.
const EXIT_MARGIN: Duration = Duration::from_secs(5);
/// How long after the start the app logs how its renders went.
const STARTUP_WINDOW: Duration = Duration::from_secs(10);
/// The longest the work held for the first frame waits when the window doesn't say it drew one.
const FIRST_FRAME_LIMIT: Duration = Duration::from_secs(2);

/// What the UI thread owns.
struct App {
    shell: AppShell,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the UI thread's app, once it is there and until it closes.
fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|app| {
        if let Some(app) = app.borrow_mut().as_mut() {
            f(app);
        }
    });
}

/// The catalogs' releases on disk, in the cache folder. `None` when the file doesn't open, as
/// when another launcher holds it: the core then keeps them in memory.
fn release_store(data_dir: &std::path::Path) -> Option<Arc<dyn launcher_core::ReleaseStore>> {
    let folder = data_dir.join("cache");
    let opened = std::fs::create_dir_all(&folder)
        .map_err(|e| format!("{}: {e}", folder.display()))
        .and_then(|()| launcher_release_store::DiskReleases::open(&folder.join("releases.redb")));
    match opened {
        Ok(store) => Some(Arc::new(store)),
        Err(error) => {
            tracing::warn!(%error, "the catalogs' releases stay in memory");
            None
        }
    }
}

fn run(args: args::Args, launched: Instant) -> Result<(), String> {
    let runtime = runtime::build().map_err(|e| e.to_string())?;
    let mut host = HostConfig::new(&args.data_dir);
    host.home = args::home_dir();
    host.safe_mode = args.safe_mode;
    let extensions = args.extensions.clone().unwrap_or_else(|| args.data_dir.join("extensions"));

    let releases = release_store(&args.data_dir);
    let core = runtime.block_on(async {
        let mut builder = Kernel::builder(host);
        if let Some(releases) = releases {
            builder = builder.release_store(releases);
        }
        let (kernel, report) = builder
            .http(Arc::new(http::ReqwestTransport::new()?))
            .processes(Arc::new(processes::SystemProcesses))
            .windows(Arc::new(desktop::SystemWindows { raise: Box::new(platform::raise_launcher) }))
            .login_session(Arc::new(desktop::SystemLoginSession { login: update::login_program() }))
            .opener(Arc::new(desktop::SystemOpener))
            .hardware(Arc::new(hardware::SystemHardware { data_dir: args.data_dir.clone() }))
            .drives(Arc::new(disk::SystemDrives))
            .torrents(Arc::new(torrents::RqbitTorrents::new(args.data_dir.join("torrents"))))
            .archives(Arc::new(archives::HostArchives))
            .clock(Arc::new(TokioClock))
            .built_in_plugins()
            .discover(&extensions)
            .discover(&args::bundled_extensions())
            .boot()
            .await;
        for rejected in &report.rejected {
            tracing::warn!(source = %rejected.source, error = %rejected.error, "plugin not loaded");
        }
        tracing::info!(plugins = ?report.order, "booted");
        let booted = launched.elapsed();
        // The machine's reads wait for the first frame: see `after_first_frame`.
        let core = Core::start_after_first_frame(kernel).await;
        tracing::info!(
            boot_ms = booted.as_millis(),
            core_ms = (launched.elapsed() - booted).as_millis(),
            "core started"
        );
        for (name, paths) in &args.folders {
            core.dispatch(Command::SetFolders { name: name.clone(), paths: paths.clone() })
                .await
                .map_err(|e| format!("--folder {name}: {e}"))?;
        }
        Ok::<_, String>(core)
    })?;
    let handle = runtime.handle().clone();
    handle.spawn(platform::quit_on_signal());

    let restart = Arc::new(AtomicBool::new(false));
    let system = platform::SystemPlatform {
        runtime: handle.clone(),
        player: audio::Player::start(),
        restart: restart.clone(),
        polling: Arc::default(),
    };
    core.mark_ui_thread();
    let thumbs = args.data_dir.join("cache/thumbs");
    let options = ShellOptions { dev: args.dev, monitor: args.monitor.clone(), thumbs: thumbs.clone() };
    let mut shell = runtime.block_on(AppShell::new(core.clone(), Rc::new(system), Arc::new(TokioClock), options));
    shell.ui.set_can_play_in_window(player::available());
    shell.ui.set_windowed(args.windowed);
    if let Some(size) = args::size_override(std::env::var(launcher_api::brand::env("SCALE")).ok().as_deref()) {
        shell.ui.set_size(size);
    }
    #[cfg(target_os = "macos")]
    shell.ui.set_fullscreen_with(Box::new(platform::simple_fullscreen));
    shell.wait_for_first_frame();
    let theme_started = Instant::now();
    shell
        .ui
        .start_with(args.theme.clone())
        .map_err(|e| format!("no theme started, not even the fallback theme: {e}"))?;
    tracing::info!(theme_ms = theme_started.elapsed().as_millis(), "theme shown");
    let start_held = after_first_frame(core.clone(), handle.clone(), launched);
    on_first_frame(&shell, launched, start_held.clone());
    handle.spawn_blocking(move || launcher_ui_host::sweep_thumbs(&thumbs));
    APP.with(|app| *app.borrow_mut() = Some(App { shell }));

    // Controllers: each press, and the controller's name for the launch splash. The event loop
    // refuses work only once the app closes, so a refusal drops the press.
    gamepad::spawn(
        |button, repeated| {
            let _ =
                slint_interpreter::invoke_from_event_loop(move || with_app(|app| app.shell.on_pad(button, repeated)));
        },
        |name| {
            let _ = slint_interpreter::invoke_from_event_loop(move || with_app(|app| app.shell.on_pad_name(name)));
        },
    );

    // Core events: at most one call waiting on the UI thread; the shell coalesces the renders,
    // and reads which areas changed itself. An event other than a change makes the next render
    // a whole one, so it isn't lost while a call waits. A download's progress waits for the
    // tick: it comes many times a second.
    let pending = Arc::new(AtomicBool::new(false));
    let changed = Arc::new(AtomicBool::new(false));
    let unnamed = Arc::new(AtomicBool::new(false));
    let progressed = Arc::new(AtomicBool::new(false));
    let mut events = core.events();
    handle.spawn(async move {
        while let Some(event) = events.next().await {
            match event {
                launcher_api::Event::StateChanged => changed.store(true, Ordering::SeqCst),
                launcher_api::Event::DownloadProgress { .. } => progressed.store(true, Ordering::SeqCst),
                _ => unnamed.store(true, Ordering::SeqCst),
            }
            if !pending.swap(true, Ordering::SeqCst) {
                let (pending, changed, unnamed, progressed) =
                    (pending.clone(), changed.clone(), unnamed.clone(), progressed.clone());
                // Refused only once the app closes: no render is due then.
                let _ = slint_interpreter::invoke_from_event_loop(move || {
                    pending.store(false, Ordering::SeqCst);
                    let changed = changed.swap(false, Ordering::SeqCst);
                    let unnamed = unnamed.swap(false, Ordering::SeqCst);
                    with_app(|app| {
                        if progressed.swap(false, Ordering::SeqCst) {
                            app.shell.on_download_progress();
                        }
                        if changed || unnamed {
                            app.shell.on_core_events(!unnamed);
                        }
                    });
                });
            }
        }
    });

    let timer = slint::Timer::default();
    let mut loaded = false;
    let ticked = core.clone();
    timer.start(slint::TimerMode::Repeated, launcher_ui_host::TICK, move || {
        with_app(|app| app.shell.on_tick());
        if !loaded && ticked.booted() {
            loaded = true;
            tracing::info!(after_ms = launched.elapsed().as_millis(), "the first library load is done");
        }
    });

    with_app(|app| {
        let rendered = Instant::now();
        if let Err(error) = app.shell.render() {
            tracing::error!(%error, "render failed");
        }
        tracing::info!(render_ms = rendered.elapsed().as_millis(), "the first render bound the view");
    });
    // A window that draws no frame (hidden, or a renderer that doesn't say) holds nothing for long.
    slint::Timer::single_shot(FIRST_FRAME_LIMIT, move || start_held());
    let window = slint::Timer::default();
    let timed = core.clone();
    window.start(slint::TimerMode::SingleShot, STARTUP_WINDOW, move || {
        with_app(|app| log_timings(&timed, &app.shell, launched));
    });

    slint_interpreter::run_event_loop().map_err(|e| e.to_string())?;
    tracing::info!("the window closed: quitting");
    // Whatever hangs from here on doesn't keep the app open: a library's thread, or a call on an
    // X connection the Marah Launcher session is taking away. Log out in the session waits for the app
    // to end, so a hang there froze the TV.
    std::thread::spawn(|| {
        std::thread::sleep(SHUTDOWN_LIMIT + EXIT_MARGIN);
        tracing::warn!("quitting took more than {} s: ending now", (SHUTDOWN_LIMIT + EXIT_MARGIN).as_secs());
        std::process::exit(0);
    });
    drop(timer);
    drop(window);
    APP.with(|app| app.borrow_mut().take());
    tracing::info!("the UI is closed");
    // While the runtime runs: the torrents write down their pieces on its tasks. A shutdown
    // that hangs doesn't keep the app open.
    if runtime.block_on(async { tokio::time::timeout(SHUTDOWN_LIMIT, core.shutdown()).await }).is_err() {
        tracing::warn!("shutting down took more than {} s; quitting anyway", SHUTDOWN_LIMIT.as_secs());
    }
    tracing::info!("shut down");
    // Restart to update: the next start puts the kept update in.
    if restart.load(Ordering::SeqCst) {
        update::restart();
    }
    Ok(())
}

/// The work held for the first frame, to start once it shows: the machine's reads, the first
/// scan of the game folders, and the images. It starts once, however many times it is called.
fn after_first_frame(core: Core, handle: tokio::runtime::Handle, launched: Instant) -> Rc<dyn Fn()> {
    let started = std::cell::Cell::new(false);
    Rc::new(move || {
        if started.replace(true) {
            return;
        }
        tracing::info!(after_ms = launched.elapsed().as_millis(), "the work held for the first frame starts");
        let _inside = handle.enter();
        core.first_frame_shown();
        core.scan_soon();
        with_app(|app| app.shell.first_frame_shown());
    })
}

/// Logs, once, how long after the start the window drew its first frame, and starts the work
/// held for it (`start_held`) once the frame is out.
fn on_first_frame(shell: &AppShell, launched: Instant, start_held: Rc<dyn Fn()>) {
    use slint_interpreter::ComponentHandle;
    let Some(instance) = shell.ui.instance() else { return };
    let mut drawn = false;
    let notifier = instance.window().set_rendering_notifier(move |state, _| {
        if !drawn && matches!(state, slint::RenderingState::AfterRendering) {
            drawn = true;
            tracing::info!(after_ms = launched.elapsed().as_millis(), "the first frame is drawn");
            // Out of the renderer's callback: the work renders, and the frame is still drawing.
            let start_held = start_held.clone();
            slint::Timer::single_shot(Duration::ZERO, move || start_held());
        }
    });
    if let Err(error) = notifier {
        tracing::debug!(%error, "the renderer doesn't say when it draws");
    }
}

/// Logs how the renders went since the start: how many, how long, the part in the disk reads,
/// and the UI thread's waits for the core's state lock.
fn log_timings(core: &Core, shell: &AppShell, launched: Instant) {
    let core = core.timings();
    let ui = shell.timings();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    tracing::info!(
        after_s = launched.elapsed().as_secs(),
        renders = ui.renders.count,
        render_mean_ms = ms(ui.renders.mean()),
        render_worst_ms = ms(ui.renders.worst),
        render_total_ms = ms(ui.renders.total),
        image_renders = ui.images.count,
        image_total_ms = ms(ui.images.total),
        views = core.views.count,
        view_mean_ms = ms(core.views.mean()),
        snapshot_mean_ms = ms(core.snapshots.mean()),
        snapshot_worst_ms = ms(core.snapshots.worst),
        files_mean_ms = ms(core.files.mean()),
        poll_worst_ms = ms(ui.polls.worst),
        tick_worst_ms = ms(ui.ticks.worst),
        lock_waits = core.ui_lock_waits.count,
        lock_wait_total_ms = ms(core.ui_lock_waits.total),
        lock_wait_worst_ms = ms(core.ui_lock_waits.worst),
        "the renders since the start"
    );
}
