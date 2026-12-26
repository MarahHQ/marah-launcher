//! The app shell: what the launcher does on the UI thread around the theme host. It routes
//! the theme's requests, coalesces renders, loads images, and runs the tick: dev reload, the
//! monitor, the "window shown" line, the Gamescope claim, the trailer, the clock's minute, and
//! the renders while a game runs. It plays the Media Library's video the core names
//! ([`Core::video_playing`]) in the window, and tells the core how far it got.
//!
//! The shell never touches the system itself: it asks its [`Platform`]. The app plugs in the
//! real one; the test kit's `FakePlatform` records each call. The shell reads the time from
//! the core's [`Clock`] port, so a test's `FakeClock` moves it. Timers stay on the platform's
//! side: the shell says when it wants [`AppShell::poll`] again ([`Platform::wake_in`]), and a
//! poll does what is due by the clock.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use launcher_core::{Area, Change, Clock, Core, Timed};
use launcher_ui_api::ThemeError;
use slint_interpreter::ComponentHandle;
use tokio::sync::broadcast::error::TryRecvError;

use crate::host::{PlayerStatus, PlayerTrack, ThemeHost, TrailerRequest, UiRequest, VideoRequest};
use crate::images::ImageKey;
use crate::input::PadButton;
use crate::loader::{ImageLoader, Pixels};

/// The least time from the end of a render to the start of the next: a frame at 60 Hz. A burst
/// of images or core changes renders once a frame, so the frames between keep their time for
/// input and animations. A render that took longer keeps the next one off as long as it took,
/// so renders take at most half of the UI thread's time.
pub const RENDER_GAP: Duration = Duration::from_millis(16);

/// How long images that come in wait to show together. Covers arrive one by one while the
/// player scrolls; each showing on its own would take the UI thread's time from the scroll.
pub const IMAGES_GAP: Duration = Duration::from_millis(100);

/// How often the app calls [`AppShell::on_tick`].
pub const TICK: Duration = Duration::from_millis(250);

/// How often the Running screen renders while a game runs: the time played shows in minutes.
const PLAYING_GAP: Duration = Duration::from_secs(15);

/// How often the core hears how far the video in the window got: its card keeps the place.
const VIDEO_PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// What the system does for the shell: the app's adapter, or the test kit's fake. Every call is
/// on the UI thread. The `window` the calls get is the launcher's.
pub trait Platform {
    /// Runs `work` off the UI thread. An error is a command that failed: the app logs it. Once
    /// `work` ends, the app calls [`AppShell::poll`] on the UI thread.
    fn spawn(&self, work: BoxFuture<'static, Result<(), String>>);
    /// Calls [`AppShell::poll`] on the UI thread `after` from now.
    fn wake_in(&self, after: Duration);
    /// Opens an `https://` page in the system's browser.
    fn open_url(&self, url: &str);
    /// Opens a game's folder or log with the system's opener.
    fn open_path(&self, path: &Path);
    /// Closes the launcher.
    fn quit(&self);
    /// Closes the launcher, and starts it again once it has shut down.
    fn restart(&self);
    /// Writes `line` on its own line to the standard output, where the Marah Launcher session reads it.
    fn announce(&self, line: &str);
    /// Plays the theme's sound `name`, whose file is `bytes`.
    fn play_sound(&self, name: &str, bytes: Arc<[u8]>);
    /// The local time the clock shows, for example "9:38 PM".
    fn local_time(&self) -> String;
    /// The monitors' names.
    fn monitors(&self, window: &slint_interpreter::Window) -> Vec<String>;
    /// Moves `window` to the monitor named `monitor`, full screen there when `fullscreen`.
    /// Nothing when there is no such monitor, or the window is on it already.
    fn move_to_monitor(&self, window: &slint_interpreter::Window, monitor: &str, fullscreen: bool);
    /// Whether `window` has the keyboard focus, as the window system says.
    fn window_focused(&self, window: &slint_interpreter::Window) -> bool;
    /// Makes the launcher's window show where the session needs a step for it (Gamescope).
    /// `true` once done, or when nothing needs doing; `false` asks again on the next tick.
    fn claim_window(&self) -> bool;
    /// Plays the trailer at `url` in the window. The error says why it can't.
    fn play_trailer(&self, url: &str) -> Result<(), String>;
    /// Plays the video file `path` in the window from `start` seconds. The error says why it
    /// can't. The calls below are for the trailer or the video, as one plays at a time.
    fn play_video(&self, path: &Path, start: f64) -> Result<(), String>;
    /// Plays the video the core streams from `url`, an address on this computer, in the window
    /// from `start` seconds. The error says why it can't.
    fn stream_video(&self, url: &str, start: f64) -> Result<(), String>;
    fn pause_player(&self);
    /// Moves the trailer or the video `seconds` on, or back.
    fn seek_player(&self, seconds: f64);
    /// Turns the sound `step` of 100 up, or down.
    fn add_volume(&self, step: f64);
    /// Plays the next audio track, or shows the next subtitles.
    fn next_track(&self, kind: PlayerTrack);
    /// Keeps the screen from sleeping while `on`, as a video plays; `false` lets it sleep again.
    fn keep_awake(&self, on: bool);
    fn close_player(&self);
    /// The state of the trailer or the video, or `None` when none is open.
    fn poll_player(&self) -> Option<PlayerPoll>;
}

/// The trailer or the video open, as the player says.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerPoll {
    Playing(PlayerStatus),
    /// It played to the end: it closes.
    Ended,
    /// It failed, for this reason: it closes.
    Failed(String),
}

/// The Media Library's video the shell plays in the window.
struct OpenVideo {
    id: String,
    file: PathBuf,
    /// It streams: no file opens in the system's player.
    streams: bool,
    /// The file loaded: before, its place isn't known.
    loaded: bool,
    /// Where it plays, and its length, as the player last said.
    at: f64,
    duration: f64,
    /// When the core last heard where it is.
    told: Instant,
}

impl OpenVideo {
    /// The command that stops it where the player last said it was, once its file loaded.
    fn stop(self) -> launcher_core::MediaCmd {
        launcher_core::MediaCmd::Stop { item: self.id, seconds: self.loaded.then_some(self.at) }
    }
}

/// How this run of the shell behaves.
pub struct ShellOptions {
    /// Reloads theme files when they change (`--dev`).
    pub dev: bool,
    /// The monitor for this run (`--monitor`). A screen the player picks in Settings wins.
    pub monitor: Option<String>,
    /// Where the image loader keeps its smaller copies.
    pub thumbs: PathBuf,
}

/// The theme's requests, waiting for the next [`AppShell::poll`].
pub type RequestQueue = Rc<RefCell<Vec<UiRequest>>>;

/// An image load that ended: the image, and its pixels or `None` when it left the screen.
type Loaded = (ImageKey, Option<Result<Pixels, String>>);

pub struct AppShell {
    /// The theme host the shell renders through. The app and the tests set it up directly.
    pub ui: ThemeHost,
    core: Core,
    platform: Rc<dyn Platform>,
    clock: Arc<dyn Clock>,
    requests: RequestQueue,
    images: Arc<ImageLoader>,
    loaded: (Sender<Loaded>, Receiver<Loaded>),
    renders: Coalescer,
    /// The core's changes, by area, since the last render: a render builds again only the
    /// parts of the view they move.
    changes: tokio::sync::broadcast::Receiver<Change>,
    /// A change came that names no area (an event of the core's other than a change, or a
    /// test's): the next render builds the whole view.
    unnamed: bool,
    /// A download moved on since the last tick: see [`AppShell::on_download_progress`].
    progressed: bool,
    /// The images wait for the first frame: see [`AppShell::wait_for_first_frame`].
    images_wait: bool,
    tick: TickPolicy,
    dev: bool,
    monitors: Monitors,
    /// How many times the shell rendered.
    rendered: u64,
    /// How long the shell's work on the UI thread took.
    timings: ShellTimings,
    /// Where Log out is: `Closing` while the core closes what runs, `Left` once the shell told
    /// the session and quit.
    log_out: LogOutStep,
    /// The video playing in the window, and the serial of the last play the shell carried out.
    video: Option<OpenVideo>,
    video_serial: i32,
    /// The platform keeps the screen awake: a video plays.
    awake: bool,
}

/// Where Log out is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LogOutStep {
    #[default]
    NotAsked,
    Closing,
    Left,
}

impl AppShell {
    /// A shell over a theme host on `core`. The host shows nothing until the app starts it
    /// (`shell.ui.start_with(..)`).
    pub async fn new(core: Core, platform: Rc<dyn Platform>, clock: Arc<dyn Clock>, options: ShellOptions) -> Self {
        let requests: RequestQueue = Rc::default();
        // A theme's callback runs while the host is busy: its request waits for the next poll.
        let sink = {
            let (requests, platform) = (requests.clone(), platform.clone());
            Rc::new(move |request: UiRequest| {
                let mut queue = requests.borrow_mut();
                if queue.is_empty() {
                    platform.wake_in(Duration::ZERO);
                }
                queue.push(request);
            })
        };
        let ui = ThemeHost::new(core.clone(), sink).await;
        let flag = options.monitor.map(|name| (name, core.prefs().monitor));
        let changes = core.changes();
        Self {
            ui,
            core,
            platform,
            clock,
            requests,
            images: Arc::new(ImageLoader::new(options.thumbs)),
            loaded: channel(),
            renders: Coalescer::default(),
            changes,
            unnamed: false,
            progressed: false,
            images_wait: false,
            tick: TickPolicy::default(),
            dev: options.dev,
            monitors: Monitors { flag, ..Monitors::default() },
            rendered: 0,
            timings: ShellTimings::default(),
            log_out: LogOutStep::NotAsked,
            video: None,
            video_serial: 0,
            awake: false,
        }
    }

    /// The theme's requests waiting for the next poll. Tests read and change it.
    pub fn requests(&self) -> RequestQueue {
        self.requests.clone()
    }

    /// How many times the shell rendered.
    pub fn renders(&self) -> u64 {
        self.rendered
    }

    /// How long the shell's work on the UI thread took so far.
    pub fn timings(&self) -> ShellTimings {
        self.timings
    }

    /// Does what waits on the UI thread: the theme's requests, the images that came in, and a
    /// render whose time came.
    pub fn poll(&mut self) {
        let started = Instant::now();
        self.poll_untimed();
        add(&mut self.timings.polls, started.elapsed());
    }

    fn poll_untimed(&mut self) {
        let requests = std::mem::take(&mut *self.requests.borrow_mut());
        for request in requests {
            if let Err(error) = self.on_request(request) {
                tracing::error!(%error, "the theme's request failed");
            }
        }
        self.take_loaded();
        let now = self.clock.now();
        while let Some(due) = self.renders.due(now) {
            match due {
                Due::Render => {
                    if let Err(error) = self.render_changes() {
                        tracing::error!(%error, "render failed");
                    }
                }
                Due::Images => self.show_images_logged(),
            }
        }
        if let Some(at) = self.renders.next() {
            self.platform.wake_in(at.saturating_duration_since(now));
        }
    }

    /// Does now what waits for its time: the images that came in, then a render or the images
    /// waiting. For a test, whose clock moves only when it says.
    pub fn flush(&mut self) -> Result<(), ThemeError> {
        self.take_loaded();
        match self.renders.take() {
            Some(Due::Render) => self.render_changes(),
            Some(Due::Images) => self.show_images(),
            None => Ok(()),
        }
    }

    /// Carries out one of the theme's requests. A theme switch that fails keeps the current
    /// theme and says why; a render that fails says why.
    pub fn on_request(&mut self, request: UiRequest) -> Result<(), ThemeError> {
        match request {
            UiRequest::Core(command) => {
                let core = self.core.clone();
                self.platform.spawn(Box::pin(async move { core.dispatch(command).await.map_err(|e| e.to_string()) }));
            }
            UiRequest::SwitchTheme(theme) => self.ui.switch(&theme)?,
            UiRequest::OpenUrl(url) => self.platform.open_url(&url),
            UiRequest::OpenPath(path) => self.platform.open_path(&path),
            UiRequest::Quit => self.platform.quit(),
            UiRequest::Restart => self.platform.restart(),
            // The core closes what runs first (the games, Steam's client), showing each step;
            // the tick lets the launcher go once it is done.
            UiRequest::LogOut => {
                if self.log_out == LogOutStep::NotAsked {
                    self.log_out = LogOutStep::Closing;
                    let core = self.core.clone();
                    self.platform.spawn(Box::pin(async move {
                        core.dispatch(launcher_core::Command::System(launcher_core::system::SystemCommand::LogOut))
                            .await
                            .map_err(|e| e.to_string())
                    }));
                }
            }
            UiRequest::Trailer(request) => return self.trailer(request),
            UiRequest::Video(request) => return self.video(request),
            UiRequest::Render => self.ask_render(),
            UiRequest::PlaySound(name) => match self.ui.sound(&name) {
                Some(bytes) => self.platform.play_sound(&name, bytes),
                None => tracing::debug!(%name, "no such sound, or sounds are off"),
            },
        }
        Ok(())
    }

    /// The view may have changed, in no area the shell knows: it asks for a render of the
    /// whole view, at most once each [`RENDER_GAP`].
    pub fn on_core_changed(&mut self) {
        self.unnamed = true;
        self.ask_render();
    }

    /// The core sent events: every event means the view may have changed, so it asks for a
    /// render, at most once each [`RENDER_GAP`]. When `only_changes`, each event was a change of
    /// the state ([`launcher_api::Event::StateChanged`]), which names its area, and the render
    /// builds only what the areas that changed move; else the whole view.
    pub fn on_core_events(&mut self, only_changes: bool) {
        self.unnamed |= !only_changes;
        self.ask_render();
    }

    /// A download moved on. A download reports each piece it gets, many times a second, and a
    /// render binds the whole view: its progress shows with the next tick instead, at most once
    /// each [`TICK`], and not while a video or a trailer covers the screens.
    pub fn on_download_progress(&mut self) {
        self.progressed = true;
    }

    /// An image load ended: it shows with the others that came in, at most once each
    /// [`IMAGES_GAP`].
    pub fn on_pixels(&mut self, key: ImageKey, pixels: Option<Result<Pixels, String>>) {
        self.ui.add_pixels(key, pixels);
        if let Some(wait) = self.renders.ask_images(self.clock.now()) {
            self.platform.wake_in(wait);
        }
    }

    /// A gamepad button was pressed, or held and repeated: it goes to the theme, as the window
    /// system's focus allows (see [`ThemeHost::pad`]).
    pub fn on_pad(&mut self, button: PadButton, repeated: bool) {
        let focused = self.ui.instance().is_none_or(|i| self.platform.window_focused(i.window()));
        self.ui.set_window_focused(focused);
        let pressed = if repeated { self.ui.pad_repeated(button) } else { self.ui.pad(button) };
        if let Err(error) = pressed {
            tracing::warn!(%error, "controller input failed");
        }
    }

    /// The connected controller's name, for the launch splash, or `None` when none is.
    pub fn on_pad_name(&mut self, name: Option<String>) {
        self.ui.set_pad_name(name);
        self.render_logged();
    }

    /// Every [`TICK`]: dev mode reloads edited theme files, the window goes to its monitor,
    /// the session hears that the window shows, and the view renders when the window's size or
    /// the clock's minute changed, while the boot screen waits for Home's art, and every 15 s
    /// while a game runs. A trailer or a video that plays shows its new status alone: its time
    /// moves with no view built.
    pub fn on_tick(&mut self) {
        let started = Instant::now();
        self.tick_untimed();
        add(&mut self.timings.ticks, started.elapsed());
    }

    fn tick_untimed(&mut self) {
        if self.dev {
            match self.ui.reload_if_changed() {
                Ok(true) => tracing::info!("theme reloaded"),
                Ok(false) => {}
                Err(error) => tracing::error!(%error, "theme edit doesn't load; keeping the last good version"),
            }
        }
        self.place_on_monitor();
        self.follow_video();
        let player_open = match self.platform.poll_player() {
            poll if self.video.is_some() => {
                self.video_polled(poll);
                true
            }
            Some(PlayerPoll::Ended | PlayerPoll::Failed(_)) => {
                self.platform.close_player();
                self.ui.set_trailer(None);
                true
            }
            Some(PlayerPoll::Playing(status)) => {
                self.ui.set_trailer(Some(status));
                true
            }
            None => false,
        };
        let tick = Tick {
            now: self.clock.now(),
            size: self.ui.instance().map(|i| i.window().size()).map(|s| (s.width, s.height)),
            playing: self.core.game_running(),
            waiting: self.ui.waiting_for_art(),
            clock: self.platform.local_time(),
        };
        if player_open && let Err(error) = self.ui.show_player() {
            tracing::error!(%error, "the player's status didn't show");
        }
        // A download's progress shows now, unless the player covers the screens.
        let progressed = !player_open && std::mem::take(&mut self.progressed);
        // The Marah Launcher session reads "log out" when Marah Launcher ends, and ends too instead of starting
        // it again.
        if self.log_out == LogOutStep::Closing && self.core.log_out_ready() {
            self.log_out = LogOutStep::Left;
            self.platform.announce("log out");
            self.platform.quit();
            return;
        }
        let done = self.tick.tick(tick);
        if done.announce {
            // The Marah Launcher session's watchdog waits for this line: a start that never shows a
            // window is started again.
            self.platform.announce("window shown");
        }
        if done.claim {
            self.tick.claimed(self.platform.claim_window());
        }
        if let Some(clock) = done.clock {
            self.ui.set_clock(clock);
        }
        if done.render || progressed {
            self.render_logged();
        }
    }

    /// Shows the current state now, and starts loading the images it needs.
    pub fn render(&mut self) -> Result<(), ThemeError> {
        self.changed_areas();
        self.unnamed = false;
        self.render_with(|ui| ui.render())
    }

    /// Shows the current state now, building again only what the changes since the last
    /// render move, and starts loading the images it needs.
    fn render_changes(&mut self) -> Result<(), ThemeError> {
        let areas = self.changed_areas();
        if std::mem::take(&mut self.unnamed) {
            return self.render_with(|ui| ui.render());
        }
        self.render_with(|ui| ui.render_after(&areas))
    }

    fn render_with(&mut self, show: impl FnOnce(&mut ThemeHost) -> Result<(), ThemeError>) -> Result<(), ThemeError> {
        let _span = tracing::debug_span!("render", n = self.rendered + 1).entered();
        let started = Instant::now();
        let start = self.clock.now();
        self.rendered += 1;
        self.follow_video();
        let shown = show(&mut self.ui);
        self.load_wanted();
        let end = self.clock.now();
        self.renders.rendered(end, end - start);
        add(&mut self.timings.renders, started.elapsed());
        shown
    }

    /// The areas that changed since the last call, each once. A reader that fell behind lost
    /// some: the next render builds the whole view.
    fn changed_areas(&mut self) -> Vec<Area> {
        let mut areas = Vec::new();
        loop {
            match self.changes.try_recv() {
                Ok(change) if !areas.contains(&change.area) => areas.push(change.area),
                Ok(_) => {}
                Err(TryRecvError::Lagged(_)) => self.unnamed = true,
                Err(TryRecvError::Empty | TryRecvError::Closed) => return areas,
            }
        }
    }

    /// The images the renders ask for don't load until [`AppShell::first_frame_shown`]: the
    /// first frame doesn't share the machine with them.
    pub fn wait_for_first_frame(&mut self) {
        self.images_wait = true;
    }

    /// The first frame shows: the images the last render asked for start loading.
    pub fn first_frame_shown(&mut self) {
        self.images_wait = false;
        self.load_wanted();
    }

    /// Starts loading the images the last render asked for and doesn't have. A render does it.
    pub fn load_wanted(&mut self) {
        if self.images_wait {
            return;
        }
        let still = self.ui.still_wanted();
        let Some(shown) = self.ui.images_shown() else { return };
        for key in self.ui.wanted_images() {
            let (core, loader, still, loaded) =
                (self.core.clone(), self.images.clone(), still.clone(), self.loaded.0.clone());
            self.platform.spawn(Box::pin(async move {
                let image = key.0.clone();
                let version = core.image_version(&image).await;
                let fetch = || async move { core.image_bytes(&image).await.map_err(|e| e.to_string()) };
                let pixels = loader.load(fetch, &key, version.as_deref(), shown, &still).await;
                // The shell is gone when the app closed meanwhile.
                let _ = loaded.send((key, pixels));
                Ok(())
            }));
        }
    }

    fn render_logged(&mut self) {
        if let Err(error) = self.render() {
            tracing::error!(%error, "render failed");
        }
    }

    /// Shows the images that came in, with the view already bound: nothing in the core changed.
    fn show_images(&mut self) -> Result<(), ThemeError> {
        let started = Instant::now();
        let start = self.clock.now();
        self.rendered += 1;
        let shown = self.ui.render_images();
        self.load_wanted();
        let end = self.clock.now();
        self.renders.rendered(end, end - start);
        add(&mut self.timings.images, started.elapsed());
        shown
    }

    fn show_images_logged(&mut self) {
        if let Err(error) = self.show_images() {
            tracing::error!(%error, "render failed");
        }
    }

    fn ask_render(&mut self) {
        if let Some(wait) = self.renders.ask_render(self.clock.now()) {
            self.platform.wake_in(wait);
        }
    }

    fn take_loaded(&mut self) {
        while let Ok((key, pixels)) = self.loaded.1.try_recv() {
            self.on_pixels(key, pixels);
        }
    }

    /// The trailer player. A trailer that can't play in the window opens in the browser, and
    /// the player is told why.
    fn trailer(&mut self, request: TrailerRequest) -> Result<(), ThemeError> {
        match request {
            TrailerRequest::Play(url) => match self.platform.play_trailer(&url) {
                Ok(()) => self.ui.set_trailer(Some(PlayerStatus { loading: true, ..PlayerStatus::default() })),
                Err(error) => {
                    tracing::warn!(%error, "the trailer didn't open in the window");
                    self.platform.open_url(&url);
                    self.core.report(format!("The trailer opened in your browser: {error}"));
                }
            },
            TrailerRequest::TogglePause => self.platform.pause_player(),
            TrailerRequest::Seek(seconds) => self.platform.seek_player(seconds),
            TrailerRequest::Close => {
                self.platform.close_player();
                self.ui.set_trailer(None);
            }
        }
        self.render()
    }

    /// Plays the video the core names, when it is a play the shell didn't carry out yet; closes
    /// the video when the core names none. A video that can't play in the window opens in the
    /// system's player, and the player is told why.
    fn follow_video(&mut self) {
        match self.core.video_playing() {
            Some(wanted) if wanted.serial > self.video_serial => {
                self.video_serial = wanted.serial;
                if self.video.take().is_some() || self.ui.trailer().is_some() {
                    self.platform.close_player();
                    self.ui.set_trailer(None);
                }
                let opened = match &wanted.stream {
                    Some(url) => self.platform.stream_video(url, wanted.start),
                    None => self.platform.play_video(&wanted.file, wanted.start),
                };
                match opened {
                    Ok(()) => {
                        self.ui.set_video(Some(PlayerStatus { loading: true, ..PlayerStatus::default() }));
                        self.video = Some(OpenVideo {
                            id: wanted.id,
                            file: wanted.file,
                            streams: wanted.stream.is_some(),
                            loaded: false,
                            at: wanted.start,
                            duration: 0.0,
                            told: self.clock.now(),
                        });
                    }
                    Err(error) => {
                        self.keep_awake(false);
                        tracing::warn!(%error, "the video didn't open in the window");
                        // A stream lives only while the window plays it: the system's player
                        // can't have it.
                        if wanted.stream.is_some() {
                            self.core.report(format!("The video can't play before it is downloaded: {error}"));
                        } else {
                            self.platform.open_path(&wanted.file);
                            self.core.report(format!("The video opened in your video player: {error}"));
                        }
                        self.tell_core(launcher_core::MediaCmd::Stop { item: wanted.id, seconds: None });
                    }
                }
            }
            None => {
                self.close_video();
                // The status left to show the next video of a group loading.
                self.ui.set_video(None);
            }
            _ => {}
        }
    }

    /// What the player says of the video playing. Its place goes to the core every
    /// [`VIDEO_PROGRESS_EVERY`] once the file loaded; at its end the core plays the next one.
    /// A file that fails before it loads opens in the system's player.
    fn video_polled(&mut self, poll: Option<PlayerPoll>) {
        let now = self.clock.now();
        let Some(video) = self.video.as_mut() else { return };
        let status = match poll {
            Some(PlayerPoll::Playing(status)) => status,
            Some(PlayerPoll::Ended) => {
                let Some(video) = self.close_video() else { return };
                // The next video of its group may follow: it loads, with no pause sign before.
                self.ui.set_video(Some(PlayerStatus { loading: true, ..PlayerStatus::default() }));
                return self.tell_core(launcher_core::MediaCmd::Ended(video.id));
            }
            failed => {
                let error = match failed {
                    Some(PlayerPoll::Failed(error)) => error,
                    _ => "the player closed".to_owned(),
                };
                tracing::warn!(%error, "the video stopped");
                let Some(video) = self.close_video() else { return };
                if video.loaded || video.streams {
                    self.core.report(format!("The video stopped: {error}"));
                } else {
                    self.platform.open_path(&video.file);
                    self.core.report(format!("The video opened in your video player: {error}"));
                }
                return self.tell_core(video.stop());
            }
        };
        video.loaded |= !status.loading && status.duration > 0.0;
        let progress = video.loaded && now.saturating_duration_since(video.told) >= VIDEO_PROGRESS_EVERY;
        if video.loaded {
            (video.at, video.duration) = (status.position, status.duration);
        }
        let command = progress.then(|| {
            video.told = now;
            launcher_core::MediaCmd::Progress { item: video.id.clone(), seconds: video.at, duration: video.duration }
        });
        self.keep_awake(status.playing && !status.loading);
        self.ui.set_video(Some(status));
        if let Some(command) = command {
            self.tell_core(command);
        }
    }

    /// The video player's requests. Close keeps where the video stopped.
    fn video(&mut self, request: VideoRequest) -> Result<(), ThemeError> {
        match request {
            VideoRequest::TogglePause => self.platform.pause_player(),
            VideoRequest::Seek(seconds) => self.platform.seek_player(seconds),
            VideoRequest::Volume(step) => self.platform.add_volume(step),
            VideoRequest::Track(kind) => self.platform.next_track(kind),
            VideoRequest::Close => match self.close_video() {
                Some(video) => self.tell_core(video.stop()),
                // The core still names a video the shell let go: it stops it, so the player closes.
                None => {
                    if let Some(playing) = self.core.video_playing() {
                        self.tell_core(launcher_core::MediaCmd::Stop { item: playing.id, seconds: None });
                    }
                }
            },
        }
        self.render()
    }

    /// Closes the video playing in the window, and returns it; `None` when none plays.
    fn close_video(&mut self) -> Option<OpenVideo> {
        let video = self.video.take()?;
        self.platform.close_player();
        self.keep_awake(false);
        self.ui.set_video(None);
        Some(video)
    }

    /// Keeps the screen awake while `on`; the platform hears only of a change.
    fn keep_awake(&mut self, on: bool) {
        if self.awake != on {
            self.awake = on;
            self.platform.keep_awake(on);
        }
    }

    /// Runs a command of the videos on the core, off the UI thread.
    fn tell_core(&self, command: launcher_core::MediaCmd) {
        let core = self.core.clone();
        self.platform.spawn(Box::pin(async move {
            core.dispatch(launcher_core::Command::Media(command)).await.map_err(|e| e.to_string())
        }));
    }

    /// The monitors' names, and the launcher's window moved to the one the player chose. The
    /// window moves once per choice: the player may still drag it elsewhere.
    ///
    /// `--monitor` wins over the saved monitor until the player picks a screen in Settings.
    fn place_on_monitor(&mut self) {
        let saved = self.core.prefs().monitor;
        let state = &mut self.monitors;
        if state.flag.as_ref().is_some_and(|(_, at_start)| *at_start != saved) {
            state.flag = None;
        }
        let wanted = state.flag.as_ref().map(|(name, _)| name.clone()).or(saved);
        let Some(instance) = self.ui.instance() else { return };
        let window = instance.window();
        let names = self.platform.monitors(window);
        let changed = wanted != state.placed;
        if changed && let Some(wanted) = &wanted {
            self.platform.move_to_monitor(window, wanted, self.core.prefs().fullscreen);
        }
        if changed && wanted.as_ref().is_none_or(|w| names.contains(w)) {
            state.placed = wanted;
        }
        if names != state.shown {
            state.shown = names.clone();
            self.ui.set_monitors(names);
        }
    }
}

/// How long the shell's work on the UI thread took: each a count, a total and the longest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShellTimings {
    /// The renders that asked the core for a new view. Images shown with the view already
    /// bound aren't counted.
    pub renders: Timed,
    /// The images shown with the view already bound.
    pub images: Timed,
    /// [`AppShell::poll`], whole: the requests, the images and the renders due.
    pub polls: Timed,
    /// [`AppShell::on_tick`], whole.
    pub ticks: Timed,
}

fn add(timed: &mut Timed, took: Duration) {
    timed.count += 1;
    timed.total += took;
    timed.worst = timed.worst.max(took);
}

/// Where the window is, and what Settings lists.
#[derive(Default)]
struct Monitors {
    /// The names Settings lists.
    shown: Vec<String>,
    /// The monitor the window was moved to.
    placed: Option<String>,
    /// `--monitor`, with the saved monitor at the start.
    flag: Option<(String, Option<String>)>,
}

/// What is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    /// A render: the core changed.
    Render,
    /// The images that came in, shown with the view already bound.
    Images,
}

/// When renders run: once however many changes or images arrive before. A render runs at once,
/// unless the last one ended less than [`RENDER_GAP`] ago, or less than it took. Images that
/// came in show after [`IMAGES_GAP`], unless a render waiting shows them first.
#[derive(Default)]
struct Coalescer {
    /// When the last render ended.
    last: Option<Instant>,
    /// How long after it the next may start: [`RENDER_GAP`], or the time it took.
    gap: Duration,
    render_at: Option<Instant>,
    images_at: Option<Instant>,
}

impl Coalescer {
    /// Asks for a render. How long until it is due, or `None` when one was asked for already.
    fn ask_render(&mut self, now: Instant) -> Option<Duration> {
        if self.render_at.is_some() {
            return None;
        }
        let at = self.last.map_or(now, |last| (last + self.gap).max(now));
        self.render_at = Some(at);
        Some(at - now)
    }

    /// Asks to show the images that came in. How long until that is due, or `None` when it was
    /// asked for already.
    fn ask_images(&mut self, now: Instant) -> Option<Duration> {
        if self.images_at.is_some() {
            return None;
        }
        self.images_at = Some(now + IMAGES_GAP);
        Some(IMAGES_GAP)
    }

    /// What is due at `now`, once each: a render first. Images due while a render waits are
    /// left to it.
    fn due(&mut self, now: Instant) -> Option<Due> {
        if self.render_at.is_some_and(|at| at <= now) {
            self.render_at = None;
            return Some(Due::Render);
        }
        if self.images_at.is_some_and(|at| at <= now) {
            self.images_at = None;
            if self.render_at.is_none() {
                return Some(Due::Images);
            }
        }
        None
    }

    /// What waits, whatever its time: a render first.
    fn take(&mut self) -> Option<Due> {
        if self.render_at.take().is_some() {
            self.images_at = None;
            return Some(Due::Render);
        }
        self.images_at.take().map(|_| Due::Images)
    }

    /// When the next thing waiting is due.
    fn next(&self) -> Option<Instant> {
        self.render_at.into_iter().chain(self.images_at).min()
    }

    /// A render that took `took` ended at `now`: it showed what a render or images waiting
    /// would have.
    fn rendered(&mut self, now: Instant, took: Duration) {
        self.last = Some(now);
        self.gap = RENDER_GAP.max(took);
        self.render_at = None;
        self.images_at = None;
    }
}

/// What a tick sees.
struct Tick {
    now: Instant,
    /// The window's size in pixels, when there is a window.
    size: Option<(u32, u32)>,
    /// A game runs.
    playing: bool,
    /// The boot screen waits for Home's art.
    waiting: bool,
    /// The local time, as the clock shows it.
    clock: String,
}

/// What a tick does.
#[derive(Debug, Default, PartialEq, Eq)]
struct TickDone {
    /// Tell the session the window shows.
    announce: bool,
    /// Ask the platform to make the window show ([`Platform::claim_window`]).
    claim: bool,
    /// The clock's new text.
    clock: Option<String>,
    render: bool,
}

/// The tick's rules, over what it saw last.
#[derive(Default)]
struct TickPolicy {
    size: Option<(u32, u32)>,
    clock: String,
    announced: bool,
    claimed: bool,
    /// While a game runs: when the Running screen renders next.
    playing_at: Option<Instant>,
}

impl TickPolicy {
    fn tick(&mut self, tick: Tick) -> TickDone {
        let mut done = TickDone::default();
        if !self.announced && tick.size.is_some_and(|(w, h)| w > 0 && h > 0) {
            self.announced = true;
            done.announce = true;
        }
        done.claim = self.announced && !self.claimed;
        let resized = tick.size != self.size;
        self.size = tick.size;
        if tick.clock != self.clock {
            self.clock = tick.clock.clone();
            done.clock = Some(tick.clock);
        }
        let playing = match (tick.playing, self.playing_at) {
            (false, _) => {
                self.playing_at = None;
                false
            }
            (true, Some(at)) if at <= tick.now => {
                self.playing_at = Some(tick.now + PLAYING_GAP);
                true
            }
            (true, Some(_)) => false,
            (true, None) => {
                self.playing_at = Some(tick.now + PLAYING_GAP);
                false
            }
        };
        done.render = resized || done.clock.is_some() || tick.waiting || playing;
        done
    }

    /// What the platform said to the claim: `true` once the window shows.
    fn claimed(&mut self, done: bool) {
        self.claimed = done;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_burst_of_changes_renders_once_a_frame() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        renders.rendered(start, Duration::ZERO);
        assert_eq!(renders.ask_render(start), Some(RENDER_GAP), "the last render was just now");
        for _ in 0..9 {
            assert_eq!(renders.ask_render(start + MS), None, "asked already");
        }
        assert_eq!(renders.due(start + 7 * MS), None);
        assert_eq!(renders.due(start + RENDER_GAP), Some(Due::Render));
        assert_eq!(renders.due(start + RENDER_GAP), None, "once");
    }

    #[test]
    fn a_long_render_keeps_the_next_one_off_as_long_as_it_took() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        let took = 3 * RENDER_GAP;
        renders.rendered(start + took, took);
        assert_eq!(renders.ask_render(start + took), Some(took), "from its end, as long as it took");
        assert_eq!(renders.due(start + took + RENDER_GAP), None);
        assert_eq!(renders.due(start + 2 * took), Some(Due::Render));
        renders.rendered(start + 2 * took, Duration::ZERO);
        assert_eq!(renders.ask_render(start + 2 * took), Some(RENDER_GAP), "a quick one: a frame");
    }

    #[test]
    fn a_change_long_after_the_last_render_renders_at_once() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        assert_eq!(renders.ask_render(start), Some(Duration::ZERO), "no render yet");
        assert_eq!(renders.due(start), Some(Due::Render));
        renders.rendered(start, Duration::ZERO);
        let later = start + Duration::from_secs(1);
        assert_eq!(renders.ask_render(later), Some(Duration::ZERO));
        assert_eq!(renders.due(later), Some(Due::Render));
    }

    #[test]
    fn images_show_together_and_a_render_waiting_shows_them() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        assert_eq!(renders.ask_images(start), Some(IMAGES_GAP));
        assert_eq!(renders.ask_images(start + MS), None);
        assert_eq!(renders.due(start + 99 * MS), None);
        assert_eq!(renders.due(start + IMAGES_GAP), Some(Due::Images));

        renders.rendered(start + IMAGES_GAP, Duration::ZERO);
        renders.ask_images(start + IMAGES_GAP);
        let late = start + 2 * IMAGES_GAP;
        renders.ask_render(late - MS);
        assert_eq!(renders.next(), Some(late - MS));
        assert_eq!(renders.due(late), Some(Due::Render));
        renders.rendered(late, Duration::ZERO);
        assert_eq!(renders.due(late), None, "the render showed the images");
        assert_eq!(renders.next(), None);
    }

    #[test]
    fn a_render_now_takes_the_place_of_one_waiting() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        renders.rendered(start, Duration::ZERO);
        renders.ask_render(start);
        renders.rendered(start + MS, Duration::ZERO);
        assert_eq!(renders.due(start + RENDER_GAP), None);
        assert_eq!(renders.next(), None);
    }

    #[test]
    fn what_waits_can_be_taken_before_its_time() {
        let start = Instant::now();
        let mut renders = Coalescer::default();
        renders.rendered(start, Duration::ZERO);
        renders.ask_images(start);
        assert_eq!(renders.take(), Some(Due::Images));
        renders.ask_images(start);
        renders.ask_render(start);
        assert_eq!(renders.take(), Some(Due::Render), "it shows the images too");
        assert_eq!(renders.take(), None);
    }

    fn tick(now: Instant) -> Tick {
        Tick { now, size: Some((1280, 800)), playing: false, waiting: false, clock: "9:38 PM".into() }
    }

    #[test]
    fn the_tick_re_renders_every_15_seconds_while_a_game_runs() {
        let start = Instant::now();
        let mut policy = TickPolicy::default();
        assert!(policy.tick(tick(start)).render, "the first: the window's size and the clock are new");
        let playing = |at| Tick { playing: true, ..tick(at) };
        let mut renders = Vec::new();
        for n in 1..=130 {
            let at = start + TICK * n;
            if policy.tick(playing(at)).render {
                renders.push(at - start);
            }
        }
        assert_eq!(renders, [TICK + PLAYING_GAP, TICK + 2 * PLAYING_GAP]);
        assert!(!policy.tick(tick(start + TICK * 131)).render, "the game ended");
    }

    #[test]
    fn the_tick_renders_when_the_size_the_minute_or_the_art_change() {
        let start = Instant::now();
        let mut policy = TickPolicy::default();
        policy.tick(tick(start));
        assert!(!policy.tick(tick(start + TICK)).render, "nothing changed");
        assert!(policy.tick(Tick { size: Some((1920, 1080)), ..tick(start) }).render);
        let minute = policy.tick(Tick { clock: "9:39 PM".into(), ..tick(start) });
        assert_eq!((minute.render, minute.clock.as_deref()), (true, Some("9:39 PM")));
        assert!(policy.tick(Tick { clock: "9:39 PM".into(), waiting: true, ..tick(start) }).render);
    }

    #[test]
    fn the_window_is_announced_once_it_has_a_size_and_claimed_until_that_works() {
        let start = Instant::now();
        let mut policy = TickPolicy::default();
        let none = policy.tick(Tick { size: Some((0, 0)), ..tick(start) });
        assert!(!none.announce && !none.claim, "no window to show yet");
        let shown = policy.tick(tick(start));
        assert!(shown.announce && shown.claim);
        policy.claimed(false);
        let again = policy.tick(tick(start));
        assert!(!again.announce && again.claim, "announced once, claimed until it works");
        policy.claimed(true);
        assert!(!policy.tick(tick(start)).claim);
    }
}
