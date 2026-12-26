//! The public app API: commands in, view models and events out.
//!
//! All state lives in the core, never in a theme, so the UI can be rebuilt (or a theme
//! swapped) at any time without losing navigation, selection, downloads or running games.
//!
//! `Core` is a router. It starts the subsystems over the ports bundle, sends each
//! [`Command`] to the subsystem or the flow that owns it, merges the subsystems' changes, and
//! reads them all into one [`Snapshot`] for the view. A flow is a free function over the core
//! in its own module (`navigation`, `emulator_builds`, `library_reads`, ...): it runs work that
//! crosses areas, such as a plugin read whose answer goes to a subsystem and posts notices.

use std::sync::{Arc, Mutex, MutexGuard};

use futures::stream::BoxStream;
use launcher_api::{Capability, ConfigScope, DownloadRequest, Event, GameKey, JobId, PluginId, Provided, SessionId};
use launcher_ui_api::AppView;
use serde_json::Value;

use crate::changes::{Area, Change, Changes, Notifier};
use crate::downloads::Downloads;
use crate::preferences::{Pref, Preferences, PreferencesSnapshot};
use crate::snapshot::Snapshot;
use crate::view;
// The view reads them from here.
pub(crate) use crate::app_state::{AppState, SettingsPanel};
use crate::{CoreError, CoreResult, Kernel};
use crate::{emulator_builds, library_reads, navigation, plugin_downloads, plugin_settings, release_downloads};

/// A screen the player can go to. The navigation stack ([`crate::stack::Stack`]) holds one
/// visit for each screen the player came through.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Route {
    Home,
    /// The Library's grid of the player's games, with its search, filters and sort.
    Library,
    GameDetail(GameKey),
    Catalog,
    Downloads,
    Settings,
    /// The emulator plugins, to open one.
    Emulators,
    /// The theme plugins, to open one.
    Themes,
    Plugin(PluginId),
    /// One game's own settings.
    GameSettings(GameKey),
    /// Media mode: the videos the `videos` plugins list, to download.
    MediaCatalog,
    /// Media mode: the videos saved in the player's videos folders, and their groups.
    MediaLibrary,
    /// Media mode: one group of the Media Library, by its id.
    MediaGroup(String),
    /// Media mode: the Media Hub, the page of one video.
    MediaHub(crate::media_hub::HubVideo),
}

impl Route {
    /// The game the screen is about: a Game Hub's or a game's settings.
    pub fn game(&self) -> Option<&GameKey> {
        match self {
            Route::GameDetail(game) | Route::GameSettings(game) => Some(game),
            _ => None,
        }
    }

    /// A side sheet: it slides in over the screen it opened from, which stays drawn under it.
    pub fn is_sheet(&self) -> bool {
        matches!(self, Route::Settings | Route::Emulators | Route::Themes | Route::Plugin(_) | Route::GameSettings(_))
    }

    /// A part of the app the player goes to, not a page one opens for Back: Home, the Library,
    /// the Catalog and Media mode's two pages (a Media Library group is the Media Library's).
    /// A Catalog's search lasts while the player stays in its part ([`crate::stack::Stack::part`]).
    pub fn is_part(&self) -> bool {
        matches!(
            self,
            Route::Home
                | Route::Library
                | Route::Catalog
                | Route::MediaCatalog
                | Route::MediaLibrary
                | Route::MediaGroup(_)
        )
    }
}

/// A grid of game cards that tells the core how many columns it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Grid {
    /// The Library's grid, of the installed games.
    Library,
    /// The Catalog's grid, of the games the catalogs offer.
    Catalog,
}

/// Everything the UI can ask the core to do. It reads and writes as JSON with `serde`, each
/// variant by its name: `{"Navigate": "Settings"}`, `"Back"`, `{"Torrent": {"SeedDownloads": true}}`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Command {
    Navigate(Route),
    Back,
    Select(GameKey),
    OpenGame(GameKey),
    /// The Library: list its games again, or hide a game from the Catalog.
    Library(crate::LibraryCmd),
    /// Queues a download and returns. Progress comes as events.
    Download {
        plugin: PluginId,
        request: DownloadRequest,
    },
    PauseDownload(JobId),
    ResumeDownload(JobId),
    /// Stops a download and deletes what it fetched.
    CancelDownload(JobId),
    /// Takes a download that ended off Downloads.
    RemoveDownload(JobId),
    /// `None` installs the newest available version.
    InstallEmulator {
        plugin: PluginId,
        version: Option<String>,
    },
    UpdateEmulator {
        plugin: PluginId,
    },
    UninstallEmulator {
        plugin: PluginId,
        version: String,
    },
    /// Deletes an installed game's folder, and takes it out of the Library. Not while it runs
    /// or its emulator installs a game.
    UninstallGame(GameKey),
    /// The running games: launch one, stop it, and switch between it and the launcher.
    Session(crate::SessionCmd),
    SetConfig {
        plugin: PluginId,
        scope: ConfigScope,
        value: Value,
    },
    /// Sets one field of a settings scope from text, typed by the plugin's schema.
    SetConfigField {
        plugin: PluginId,
        scope: ConfigScope,
        key: String,
        value: String,
    },
    /// Adds `value` to the end of the list field `key` (a field of kind `List`). Text that is
    /// empty is refused, and the plugin's settings check has the last word.
    AddConfigItem {
        plugin: PluginId,
        scope: ConfigScope,
        key: String,
        value: String,
    },
    /// Takes the item at `index` out of the list field `key`.
    RemoveConfigItem {
        plugin: PluginId,
        scope: ConfigScope,
        key: String,
        index: usize,
    },
    /// Sets one option of the current theme.
    SetThemeOption {
        key: String,
        value: String,
    },
    RunAction {
        plugin: PluginId,
        action: String,
        game: Option<GameKey>,
        args: Value,
    },
    /// Imports `plugin`'s system files from the archive `file`, picked in the folder browser,
    /// which closes ([`crate::system_files`]).
    ImportSystemFiles {
        plugin: PluginId,
        file: std::path::PathBuf,
    },
    /// Turns a plugin on or off. A theme stays on, and an emulator that is busy can't be
    /// turned off.
    SetPluginEnabled {
        plugin: PluginId,
        enabled: bool,
    },
    /// Maps a named host folder to these folders. Empty goes back to the plugins' default.
    SetFolders {
        name: String,
        #[serde(deserialize_with = "crate::typed_text::folder_list")]
        paths: Vec<std::path::PathBuf>,
    },
    /// Adds a folder to the folders a named host folder means: to the player's, or to the
    /// default ones when the player chose none. One that is there already isn't added again.
    AddFolder {
        name: String,
        #[serde(deserialize_with = "crate::typed_text::path")]
        path: std::path::PathBuf,
    },
    /// Takes a folder out of the folders a named host folder means. The folder and its files
    /// stay. With none left, the plugins' default comes back.
    RemoveFolder {
        name: String,
        path: std::path::PathBuf,
    },
    /// The folder browser: open it to restore a backup or to pick a folder, move it, mount a
    /// drive from it, use the folder it shows.
    Browse(crate::BrowseCmd),
    /// Sets one of the player's preferences: sounds, full screen, size, the monitor and so
    /// on. [`Pref`] says what values each takes; a size outside its range goes to its nearest
    /// end, and a value of the wrong type is refused.
    Pref(Pref, Value),
    /// The UI host finished swapping to this theme.
    ThemeSwitched(PluginId),
    /// The notices: close one or all, or open what one is about.
    Notice(crate::NoticeCmd),
    /// The Media Catalog: show one source's videos or every source's, or more cards.
    Media(crate::MediaCmd),
    /// Looks for emulator updates and, if automatic updates are on, installs them. An update
    /// for an emulator whose game is running waits until the game closes. The core runs this
    /// every few hours by itself.
    CheckUpdates,
    /// The launcher's own update: look for one, or download it.
    LauncherUpdate(crate::LauncherUpdateCmd),
    /// Settings → Backup: back up, restore, or read the backup folder again.
    Backup(crate::BackupCmd),
    /// "Rate how it runs": asks "How far did it get?" for this game.
    AskResult(GameKey),
    /// The player's answer to "How far did it get?": one of
    /// [`CompatLevel::RESULTS`](launcher_api::CompatLevel::RESULTS) (`ingame`, `menus`, `boots` or
    /// `nothing`), or `None` for "Not now", which keeps nothing. It is the player's own result for
    /// the game, saved, and shown with its compatibility.
    ReportResult(Option<launcher_api::CompatLevel>),
    /// "Send ratings": the player's results go to the community lists that take reports, each
    /// after the player saw it and said yes.
    Ratings(crate::RatingsCmd),
    /// The Library's search text.
    LibrarySearch(String),
    /// The Library's system (a platform label, such as `PS5`), or a filter to turn on or off;
    /// `None` clears the system and every filter.
    LibrarySystem(Option<crate::SystemChoice>),
    /// The Library's genre, or every genre.
    LibraryGenre(Option<String>),
    /// How the Library is sorted: `title`, `played`, `size` (largest first), `smallest`,
    /// `rating`, `release` (newest first), `compat` or `added`.
    LibrarySort(crate::Sort),
    /// The Library shows its next page of games ([`crate::GRID_PAGE`] more).
    LibraryMore,
    /// The Catalog's search text, system, genre and sort, as the Library's.
    CatalogSearch(String),
    CatalogSystem(Option<crate::SystemChoice>),
    CatalogGenre(Option<String>),
    CatalogSort(crate::Sort),
    /// The Catalog shows its next page of games.
    CatalogMore,
    /// The player searched for this: it goes first among the last searches, which the view
    /// gives the Library and the Catalog. A theme sends it when a search is done (Enter, or
    /// the keyboard's Done), not at each key.
    RememberSearch(String),
    /// Forgets the player's last searches.
    ForgetSearches,
    /// How many columns a grid shows, so the core knows the games above and below the
    /// selection.
    GridColumns {
        grid: Grid,
        columns: usize,
    },
    /// A grid has the cards `first` to `first + count` of those shown near its screen: the
    /// view holds only those ([`launcher_ui_api::LibraryVm::first`]), so a grid scrolled far
    /// holds no more than one near the top.
    GridWindow {
        grid: Grid,
        first: usize,
        count: usize,
    },
    /// The catalogs' downloads: download a release, act on a download, install it, and
    /// "Keep sharing finished downloads".
    Torrent(crate::TorrentCmd),
    /// Game installs: install a finished download or a package, delete a download's unpacked
    /// files, stop a download's install.
    GameInstall(crate::GameInstallCmd),
    /// "Download only through a VPN", and the VPNs: connect, disconnect and add them.
    Vpn(crate::VpnCmd),
    /// Something the player asked of the machine: Wi-Fi, Bluetooth, sound, power, Marah OS.
    System(crate::system::SystemCommand),
    /// The drives: mount, unmount or eject one.
    Drive(crate::DriveCmd),
    /// The player agreed to install the emulator a game needs: install it, then play.
    ConfirmInstall,
    /// The player said "not now" to that.
    CancelInstall,
    /// The answer to the question a plugin asks at the start: `true` for its yes button.
    AnswerQuestion(bool),
    /// Where the top bar's tray item `item` shows: `always` in the bar, when `needed`, or only
    /// in the `tray`. The choice is saved by the item's id.
    Tray {
        item: String,
        show: crate::TrayShow,
    },
}

pub use launcher_api::HOST_INSTALL_GAME;

/// Where a game's folder is on disk, through its plugin's folder grants; `None` when the
/// grants refuse it or it isn't a folder.
pub(crate) fn resolve_game_folder(
    kernel: &Kernel,
    game: &GameKey,
    folder: &launcher_api::HostPath,
) -> Option<std::path::PathBuf> {
    crate::snapshot::disk_read();
    kernel.host_folders(&game.plugin)?.resolve(folder).ok().filter(|p| p.is_dir())
}

pub(crate) struct Inner {
    pub kernel: Kernel,
    /// Every port the app plugged in, split per subsystem when the core starts.
    pub ports: crate::ports::Ports,
    pub state: Mutex<AppState>,
    pub downloads: Downloads,
    pub changes: Changes,
    /// The catalogs' downloads.
    pub torrents: crate::torrents::TorrentsSubsystem,
    /// The app's own settings.
    pub preferences: Preferences,
    pub installs: crate::game_installs::GameInstallsSubsystem,
    /// The games and the catalogs' offers.
    pub library: crate::library::LibrarySubsystem,
    /// The running games.
    pub sessions: crate::sessions::SessionsSubsystem,
    /// The emulators' builds and their installs.
    pub builds: crate::builds::BuildsSubsystem,
    pub notices: crate::notices::NoticesSubsystem,
    /// Media mode's videos.
    pub media: crate::media::MediaSubsystem,
    pub launcher_update: crate::launcher_update::LauncherUpdateSubsystem,
    pub vpn: crate::vpn::VpnSubsystem,
    pub backup: crate::backup::BackupSubsystem,
    /// The drives: which there are, their room, and mounting them.
    pub drives: crate::drives::Drives,
    /// The folder browser, while it is open.
    pub browsing: crate::browser::Browsing,
    /// Held while the catalogs are read: see [`crate::catalog_reads::refresh_releases`].
    pub reading_catalogs: tokio::sync::Mutex<()>,
    /// The library's scans: one at a time (`library_reads::refresh_library`).
    pub scans: crate::library_reads::Scans,
    /// How long the reads for a render take, and the UI thread's waits for the state lock.
    pub timings: crate::timings::Timings,
    /// For tests: each partial view is built whole too, and must be the same
    /// ([`Core::check_partial_views`]).
    pub check_views: std::sync::atomic::AtomicBool,
    /// The Catalog's games as its last query found them ([`crate::grid_query::CatalogGames`]).
    pub catalog_games: Arc<crate::grid_query::CatalogGames>,
    /// How many reads of the files the view needs were started ([`crate::snapshot::refresh_files`]).
    pub files_reads: std::sync::atomic::AtomicU64,
    /// How many reads of every game's files were started: they alone read the host folders.
    pub folder_reads: std::sync::atomic::AtomicU64,
    /// The machine's reads started: see [`Core::first_frame_shown`].
    pub machine_read: std::sync::atomic::AtomicBool,
    /// The turns of the reads that go through many files or ask the drives (a scan's listing,
    /// the free space, the drives' list, the files the view needs): [`DISK_TURNS`] at a time,
    /// so they don't all take the disk and the blocking threads at the start.
    pub disk_turns: tokio::sync::Semaphore,
}

/// How many reads that go through many files or ask the drives run at once.
pub(crate) const DISK_TURNS: usize = 2;

/// The app. Cheap to clone; every clone is the same app.
#[derive(Clone)]
pub struct Core {
    pub(crate) inner: Arc<Inner>,
}

impl Core {
    /// Starts the app on a booted kernel and resumes installs a crash interrupted.
    pub async fn start(kernel: Kernel) -> Core {
        let core = Self::start_after_first_frame(kernel).await;
        core.first_frame_shown();
        core
    }

    /// As [`Core::start`], with the machine's reads held (the network, the sound, Bluetooth, the
    /// power, the system updates, the drives, the disks' room and the files the view needs)
    /// until the app says its first frame shows ([`Core::first_frame_shown`]): the first frame
    /// doesn't wait for them.
    pub async fn start_after_first_frame(kernel: Kernel) -> Core {
        // The settings of a restore go back before anything reads them.
        crate::backup::apply_pending(kernel.config(), &kernel.host().data_dir);
        // Then the settings of the plugins a plugin replaced move to it.
        let plugins = kernel.order().iter().filter_map(|id| Some((id, kernel.manifest(id).ok()?)));
        crate::replaced::move_replaced(kernel.config(), plugins);
        let theme = Pref::Theme.load(kernel.config()).as_str().and_then(|s| PluginId::new(s).ok());
        let state = AppState::new(theme);
        let ports = kernel.ports().clone();
        let downloads = Downloads::spawn(crate::downloads::DownloadContext {
            ports: ports.downloads(),
            host: kernel.host().clone(),
            permissions: kernel
                .order()
                .iter()
                .filter_map(|id| Some((id.clone(), kernel.manifest(id).ok()?.permissions.clone())))
                .collect(),
            config: kernel.config().clone(),
            bus: kernel.events().clone(),
            vpn: ports.vpn.clone(),
        });
        let changes = Changes::new();
        let library = crate::library::LibrarySubsystem::new(
            crate::library::Records::new(kernel.config().clone()),
            Notifier::new(changes.clone(), kernel.events().clone()),
        );
        let inner = Arc::new_cyclic(|weak: &std::sync::Weak<Inner>| {
            let weak_sessions = weak.clone();
            let weak = weak.clone();
            // The subsystem's events reach the core while it lives.
            let events: crate::torrents::EventSink = {
                let weak = weak.clone();
                Arc::new(move |event| {
                    if let Some(inner) = weak.upgrade() {
                        crate::release_downloads::torrent_event(&Core { inner }, event);
                    }
                })
            };
            let torrents = crate::torrents::TorrentsSubsystem::new(
                ports.torrents(),
                crate::torrents::Polls {
                    torrents: kernel.host().torrent_poll,
                    vpn: kernel.host().vpn_poll,
                    idle: kernel.host().idle_restart,
                },
                crate::torrents::Records::new(kernel.config().clone()),
                ports.vpn.clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
                events,
            );
            let preferences = Preferences::new(
                kernel.config().clone(),
                ports.preferences(),
                Notifier::new(changes.clone(), kernel.events().clone()),
            );
            let install_events: crate::game_installs::EventSink = Arc::new(move |event| {
                let core = weak.upgrade().map(|inner| Core { inner });
                Box::pin(async move {
                    if let Some(core) = core {
                        crate::release_downloads::install_event(&core, event).await;
                    }
                })
            });
            let installs = crate::game_installs::GameInstallsSubsystem::new(
                ports.installs(Arc::new(torrents.clone()), kernel.host().call_timeout),
                crate::game_installs::Records::new(kernel.config().clone()),
                Notifier::new(changes.clone(), kernel.events().clone()),
                install_events,
            );
            let events: crate::sessions::EventSink = Arc::new(move |event| {
                if let Some(inner) = weak_sessions.upgrade() {
                    Core { inner }.session_event(event);
                }
            });
            let sessions = crate::sessions::SessionsSubsystem::new(
                ports.sessions(),
                crate::sessions::Timings {
                    watch_every: kernel.host().watch_every,
                    show_timeout: kernel.host().show_timeout,
                    hand_over_timeout: kernel.host().hand_over_timeout,
                    prompt_after: kernel.host().prompt_after,
                    stop_grace: kernel.host().stop_grace,
                },
                kernel.config().clone(),
                kernel.events().clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
                events,
            );
            let builds = crate::builds::BuildsSubsystem::new(
                kernel.config().clone(),
                kernel.events().clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
            );
            let notices =
                crate::notices::NoticesSubsystem::new(Notifier::new(changes.clone(), kernel.events().clone()));
            let media = crate::media::MediaSubsystem::new(Notifier::new(changes.clone(), kernel.events().clone()));
            let launcher_update = crate::launcher_update::LauncherUpdateSubsystem::new(
                ports.launcher_update(),
                crate::launcher_update::ThisLauncher {
                    data_dir: kernel.host().data_dir.clone(),
                    install: kernel.host().install,
                    appimage: kernel.host().appimage.clone(),
                },
                kernel.config().clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
            );
            // The setting or the VPNs changed: the downloads' kill switch looks at once.
            let kill_switch = torrents.clone();
            let vpn = crate::vpn::VpnSubsystem::new(
                ports.vpn.clone(),
                kernel.host().home.clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
                Arc::new(move || {
                    let torrents = kill_switch.clone();
                    Box::pin(async move { torrents.vpn_changed().await })
                }),
            );
            let backup = crate::backup::BackupSubsystem::new(
                kernel.config().clone(),
                kernel.host().data_dir.clone(),
                Notifier::new(changes.clone(), kernel.events().clone()),
            );
            let drives = crate::drives::Drives::new(
                ports.drives.clone(),
                Arc::new(crate::drives::MountFolders::here(kernel.host().home.as_deref())),
            );
            let browsing = crate::browser::Browsing::new(Notifier::new(changes.clone(), kernel.events().clone()));
            Inner {
                backup,
                drives,
                browsing,
                preferences,
                kernel,
                ports,
                state: Mutex::new(state),
                downloads,
                changes,
                torrents,
                installs,
                library,
                sessions,
                builds,
                notices,
                media,
                launcher_update,
                vpn,
                reading_catalogs: tokio::sync::Mutex::new(()),
                scans: Default::default(),
                timings: Default::default(),
                check_views: Default::default(),
                catalog_games: Default::default(),
                files_reads: Default::default(),
                folder_reads: Default::default(),
                machine_read: Default::default(),
                disk_turns: tokio::sync::Semaphore::new(DISK_TURNS),
            }
        });
        let core = Core { inner };
        core.installs().clean_up(|plugin| core.kernel().host_folders(plugin));
        crate::system::adopt_vpn(&core).await;
        core.torrents().restore();
        // What finished before this start isn't news: the tray's Downloads waits for new ones.
        crate::tray::seen_now(&core);
        crate::release_downloads::resume_installs_after(&core);
        crate::emulator_builds::resume_installs(&core).await;
        crate::plugin_downloads::resume_downloads(&core);
        crate::video_downloads::resume(&core);
        crate::emulator_builds::schedule_update_checks(&core);
        crate::snapshot::watch_files(&core);
        crate::hardware::check_hardware(&core);
        crate::catalog_reads::watch_catalogs(&core);
        crate::media::watch(&core);
        crate::media::watch_library(&core);
        let reader = core.clone();
        tokio::spawn(async move { crate::media::refresh(&reader).await });
        crate::catalog_reads::watch_store_installs(&core);
        let lister = core.clone();
        tokio::spawn(async move {
            // Only the list: the plugins start when they are first needed, not for this.
            crate::backups::list(&lister).await;
        });
        core
    }

    pub fn kernel(&self) -> &Kernel {
        &self.inner.kernel
    }

    /// Every port the app plugged in.
    pub(crate) fn ports(&self) -> &crate::ports::Ports {
        &self.inner.ports
    }

    pub fn events(&self) -> BoxStream<'static, Event> {
        self.inner.kernel.events().stream()
    }

    /// The emulator downloads, as they are now.
    pub(crate) fn download_jobs(&self) -> Vec<crate::Job> {
        self.inner.downloads.jobs()
    }

    /// The catalogs' downloads.
    pub(crate) fn torrents(&self) -> &crate::torrents::TorrentsSubsystem {
        &self.inner.torrents
    }

    /// The app's own settings.
    pub(crate) fn preferences(&self) -> &Preferences {
        &self.inner.preferences
    }

    /// The app's own settings, read whole: sounds, full screen, size, the monitor and so on.
    pub fn prefs(&self) -> PreferencesSnapshot {
        self.preferences().snapshot()
    }

    pub(crate) fn installs(&self) -> &crate::game_installs::GameInstallsSubsystem {
        &self.inner.installs
    }

    /// The games and the catalogs' offers.
    pub(crate) fn library(&self) -> &crate::library::LibrarySubsystem {
        &self.inner.library
    }

    /// The running games.
    pub(crate) fn sessions(&self) -> &crate::sessions::SessionsSubsystem {
        &self.inner.sessions
    }

    /// The emulators' builds and their installs.
    pub(crate) fn builds(&self) -> &crate::builds::BuildsSubsystem {
        &self.inner.builds
    }

    /// What the sessions subsystem says the core must do.
    fn session_event(&self, event: crate::sessions::SessionEvent) {
        match event {
            crate::sessions::SessionEvent::Problem(problem) => self.notices().info(problem),
        }
    }

    /// The notices.
    pub(crate) fn notices(&self) -> &crate::notices::NoticesSubsystem {
        &self.inner.notices
    }

    /// Media mode's videos.
    pub(crate) fn media(&self) -> &crate::media::MediaSubsystem {
        &self.inner.media
    }

    /// Settings → Backup.
    pub(crate) fn backup(&self) -> &crate::backup::BackupSubsystem {
        &self.inner.backup
    }

    /// The drives.
    pub(crate) fn drives(&self) -> &crate::drives::Drives {
        &self.inner.drives
    }

    /// The folder browser.
    pub(crate) fn browsing(&self) -> &crate::browser::Browsing {
        &self.inner.browsing
    }

    /// The launcher's own update.
    pub(crate) fn launcher_update(&self) -> &crate::launcher_update::LauncherUpdateSubsystem {
        &self.inner.launcher_update
    }

    /// "Download only through a VPN", and the VPNs.
    pub(crate) fn vpn(&self) -> &crate::vpn::VpnSubsystem {
        &self.inner.vpn
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, AppState> {
        match self.inner.state.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                let started = std::time::Instant::now();
                let state = self.inner.state.lock().unwrap_or_else(|p| p.into_inner());
                if self.inner.timings.on_ui_thread() {
                    self.inner.timings.ui_lock_waits.add(started.elapsed());
                }
                state
            }
        }
    }

    /// Marks the calling thread as the UI's: its waits for the state lock are counted in
    /// [`Core::timings`].
    pub fn mark_ui_thread(&self) {
        let _ = self.inner.timings.ui_thread.set(std::thread::current().id());
    }

    /// How long the reads for a render took since the core started, and how long the UI thread
    /// waited for the state lock.
    pub fn timings(&self) -> crate::CoreTimings {
        let searches = self.media().snapshot().searches.load(std::sync::atomic::Ordering::Relaxed);
        let catalog_searches = self.inner.catalog_games.searches.load(std::sync::atomic::Ordering::Relaxed);
        crate::CoreTimings { media_searches: searches, catalog_searches, ..self.inner.timings.read() }
    }

    /// Each change of the state, by its area, from now on. The app renders on
    /// [`Event::StateChanged`] instead, which every change also publishes.
    pub fn changes(&self) -> tokio::sync::broadcast::Receiver<Change> {
        self.inner.changes.subscribe()
    }

    /// The state in `area` changed: the core's readers learn which part, and the app that
    /// something did.
    pub(crate) fn changed(&self, area: Area) {
        self.inner.changes.publish(area);
        self.inner.kernel.events().publish(Event::StateChanged);
    }

    /// Shows the player a problem outside the core, such as a theme's logic failing.
    pub fn report(&self, message: String) {
        self.notices().report(message);
    }

    /// Tells the player a setting they changed wasn't saved, and why.
    fn not_saved(&self, error: &CoreError) {
        self.report(format!("Not saved: {error}"));
    }

    /// The whole app, read for a render: every subsystem once, a copy of the state no
    /// subsystem owns, and what the view needs from the plugins, the config and the disk. The
    /// subsystems are read before that state, as the core never holds its lock while it takes a
    /// subsystem's.
    pub(crate) fn snapshot(&self) -> Snapshot<'_> {
        self.inner.timings.snapshots.time(|| self.read_snapshot())
    }

    fn read_snapshot(&self) -> Snapshot<'_> {
        let kernel = self.kernel();
        let library = self.library().snapshot();
        let torrents = self.torrents().snapshot();
        let builds = self.builds().snapshot();
        let state = self.state().clone();
        let detail_game = crate::snapshot::detail_game(&state);
        let files = state.files.clone();
        Snapshot {
            plugins: crate::snapshot::Plugins::new(kernel),
            catalog_games: self.inner.catalog_games.clone(),
            installs: self.installs().snapshot(),
            sessions: self.sessions().snapshot(),
            builds,
            prefs: self.prefs(),
            notices: self.notices().snapshot(),
            media: self.media().snapshot(),
            launcher_update: self.launcher_update().snapshot(),
            backup: self.backup().snapshot(),
            browser: self.browsing().snapshot(),
            drives: self.drives().known(),
            drives_listed: self.drives().listed(),
            backup_folder: crate::backups::folder(self).ok(),
            vpn: self.vpn().snapshot(),
            downloads: self.inner.downloads.jobs(),
            theme_options: state.theme.as_ref().map(|theme| self.theme_options(theme)).unwrap_or(Value::Null),
            hidden_filter: crate::navigation::hidden_filter_on(kernel),
            can_start_at_login: self.ports().login_session.can_start_at_login(),
            tray: crate::tray::load(kernel.config()),
            now: self.ports().clock.now(),
            now_secs: crate::sessions::now_secs(),
            library,
            torrents,
            state,
            detail_game,
            files,
        }
    }

    /// The view models for the current state. A read: it changes nothing. Off the Catalog, its
    /// grid stands as [`Core::keep_catalog_grid`] kept it.
    pub fn view(&self) -> AppView {
        let _span = tracing::debug_span!("view_build").entered();
        self.inner.timings.game_lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner.timings.views.time(|| view::build(&self.snapshot()))
    }

    /// The view models for the current state, after changes in `areas` only since `previous`
    /// was built: its parts that none of the areas moves stand ([`view::Kept`]), and the rest is
    /// built again. When every part moves, as [`Core::view`].
    pub fn view_after(&self, previous: AppView, areas: &[Area]) -> AppView {
        let kept = view::Kept::after(previous, areas);
        if kept.none() {
            return self.view();
        }
        if kept.lists.is_none() {
            self.inner.timings.game_lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let _span = tracing::debug_span!("view_build", partial = true).entered();
        let snapshot = self.snapshot();
        let view = self.inner.timings.views.time(|| view::build_with(&snapshot, kept));
        if self.inner.check_views.load(std::sync::atomic::Ordering::Relaxed) {
            view::same_as_whole(&view, &view::build(&snapshot), areas);
        }
        view
    }

    /// For tests: while `on`, each view built after some areas changed ([`Core::view_after`])
    /// is built whole too, from the same state, and a difference panics, naming the fields.
    /// It finds a part kept from the last view that a change should have built again. The
    /// Catalog's kept games are checked against a new query too. Timings turn it off: it
    /// builds each view twice.
    pub fn check_partial_views(&self, on: bool) {
        self.inner.check_views.store(on, std::sync::atomic::Ordering::Relaxed);
        self.inner.catalog_games.check.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Keeps the Catalog's grid as it is built now, to stand on the other screens: the Catalog
    /// left the top of the stack, or the catalogs were read while it was off screen.
    ///
    /// The catalog read's count is taken before the snapshot, and the catalog read counts after
    /// it stores, so the snapshot is at least as new as the count. A grid built from an older
    /// read than the one kept is dropped: the last grid kept always has the newest catalogs.
    pub(crate) fn keep_catalog_grid(&self) {
        let read = self.state().catalog_reads;
        // Built as on the Catalog, not from the grid kept before, and alone: not the whole view.
        let grid = view::catalog_grid(&self.snapshot());
        self.state().catalog_grid.keep(read, grid);
    }

    /// Changes the stack with `change`, and keeps the Catalog's grid when that takes the
    /// Catalog off the top. The stack moves first, so a catalog read that ends meanwhile sees the
    /// Catalog off the top and keeps its grid too.
    pub(crate) fn move_stack(&self, change: impl FnOnce(&mut crate::stack::Stack)) {
        let (left, downloads, left_media_catalog) = {
            let mut state = self.state();
            let was_on_top = state.stack.route() == &Route::Catalog;
            let was_downloads = state.stack.route() == &Route::Downloads;
            let part = state.stack.part().clone();
            change(&mut state.stack);
            let downloads = was_downloads || state.stack.route() == &Route::Downloads;
            // The player went to another part of the app: the Catalog they left forgets its
            // search, and shows its first page again.
            let moved = state.stack.part() != &part;
            if moved && part == Route::Catalog && !state.catalog_view.query.is_empty() {
                state.catalog_view.query.clear();
                state.catalog_view.shown = crate::GRID_PAGE;
                state.grid_windows.remove(&Grid::Catalog);
            }
            (was_on_top && state.stack.route() != &Route::Catalog, downloads, moved && part == Route::MediaCatalog)
        };
        if left_media_catalog {
            self.media().clear_catalog_search();
        }
        if left {
            self.keep_catalog_grid();
        }
        crate::media::note_mode(self);
        // Downloads opened or closed: the player saw what finished.
        if downloads {
            crate::tray::seen_now(self);
        }
    }

    /// The theme the player picked last, if any.
    pub fn selected_theme(&self) -> Option<PluginId> {
        self.state().theme.clone()
    }

    /// Stored settings for a scope, or the plugin's defaults when nothing is stored.
    pub async fn config_value(&self, plugin: &PluginId, scope: &ConfigScope) -> CoreResult<Value> {
        let stored =
            self.inner.kernel.config().get(&["plugins", plugin.as_str(), &crate::ConfigService::scope_key(scope)]);
        if !stored.is_null() {
            return Ok(stored);
        }
        let provided = self.inner.kernel.provided(plugin).await?;
        match provided.configurator {
            Some(c) => self.inner.kernel.guard(plugin, "configurator.defaults", c.defaults(scope)).await,
            None => Ok(Value::Null),
        }
    }

    /// Closes down before the app quits: the torrents stop first, so each writes down the
    /// pieces it has, then every plugin is deactivated. The downloads stay as they were, so
    /// the next launch starts them again. Call it while the async runtime still runs.
    pub async fn shutdown(&self) {
        self.torrents().shutdown().await;
        self.inner.kernel.shutdown().await;
    }

    /// Runs a command: each goes to the subsystem or the flow that owns it.
    pub async fn dispatch(&self, command: Command) -> CoreResult<()> {
        match &command {
            // Its args can be a line the player typed in a plugin's popup, such as a password.
            Command::RunAction { plugin, action, game, .. } => {
                tracing::debug!(%plugin, action, ?game, "dispatch: a plugin's action, its args left out");
            }
            // A setting can be a secret, such as an app's key.
            Command::SetConfig { plugin, scope, .. } => {
                tracing::debug!(%plugin, ?scope, "dispatch: a plugin's settings, their values left out");
            }
            Command::SetConfigField { plugin, scope, key, .. } => {
                tracing::debug!(%plugin, ?scope, key, "dispatch: a plugin's setting, its value left out");
            }
            command => tracing::debug!(?command, "dispatch"),
        }
        let result = match command {
            Command::Navigate(route) => navigation::navigate(self, route).await,
            Command::Back => navigation::back(self),
            Command::Select(game) => navigation::select_game(self, game).await,
            Command::OpenGame(game) => navigation::open_game_anew(self, game).await,
            Command::LibrarySearch(text) => navigation::set_grid(self, Grid::Library, |v| v.query = text),
            Command::LibrarySystem(system) => navigation::set_grid(self, Grid::Library, |v| v.set_system(system)),
            Command::LibraryGenre(genre) => navigation::set_grid(self, Grid::Library, |v| v.genre = genre),
            Command::LibrarySort(sort) => navigation::set_grid(self, Grid::Library, |v| v.sort = sort),
            Command::LibraryMore => navigation::more(self, Grid::Library),
            Command::CatalogSearch(text) => navigation::set_grid(self, Grid::Catalog, |v| v.query = text),
            Command::CatalogSystem(system) => navigation::set_grid(self, Grid::Catalog, |v| v.set_system(system)),
            Command::CatalogGenre(genre) => navigation::set_grid(self, Grid::Catalog, |v| v.genre = genre),
            Command::CatalogSort(sort) => navigation::set_grid(self, Grid::Catalog, |v| v.sort = sort),
            Command::CatalogMore => navigation::more(self, Grid::Catalog),
            Command::RememberSearch(text) => self.preferences().remember_search(&text),
            Command::ForgetSearches => self.preferences().forget_searches(),
            Command::GridColumns { grid, columns } => navigation::set_columns(self, grid, columns),
            Command::GridWindow { grid, first, count } => navigation::set_window(self, grid, first, count),
            Command::Library(crate::LibraryCmd::Refresh) => library_reads::refresh_library(self).await,
            Command::Library(command) => self.library().handle(command),
            Command::UninstallGame(game) => crate::uninstall::uninstall_game(self, &game).await,
            Command::Download { plugin, request } => plugin_downloads::download(self, &plugin, request).await,
            Command::PauseDownload(job) => self.inner.downloads.pause(job).await,
            Command::ResumeDownload(job) => self.inner.downloads.resume(job).await,
            Command::CancelDownload(job) if self.installs().cancel(job) => Ok(()),
            Command::CancelDownload(job) => self.inner.downloads.cancel(job).await,
            Command::RemoveDownload(job) => {
                self.inner.downloads.remove(job).await?;
                self.changed(Area::Downloads);
                Ok(())
            }
            Command::InstallEmulator { plugin, version } => {
                emulator_builds::install(self, &plugin, version, None).await
            }
            Command::UpdateEmulator { plugin } => emulator_builds::update(self, &plugin).await,
            Command::UninstallEmulator { plugin, version } => emulator_builds::uninstall(self, &plugin, &version).await,
            Command::CheckUpdates => {
                emulator_builds::check_updates(self).await;
                Ok(())
            }
            Command::ConfirmInstall => emulator_builds::confirm_install(self).await,
            Command::AnswerQuestion(yes) => crate::startup::answer(self, yes).await,
            Command::Tray { item, show } => crate::tray::choose(self, &item, show),
            Command::CancelInstall => emulator_builds::cancel_install(self),
            Command::Session(command) => crate::launch::session(self, command).await,
            Command::AskResult(game) => crate::launch::ask_result(self, game),
            Command::ReportResult(level) => crate::launch::report_result(self, level),
            Command::Ratings(command) => crate::ratings::handle(self, command).await,
            Command::SetConfig { plugin, scope, value } => {
                plugin_settings::set_config(self, &plugin, scope, value).await
            }
            // The player changes these on a settings page: one refused says why there, as the
            // text typed is gone once the editor closes.
            Command::SetConfigField { plugin, scope, key, value } => {
                plugin_settings::set_config_field(self, &plugin, scope, key, value)
                    .await
                    .inspect_err(|e| self.not_saved(e))
            }
            Command::AddConfigItem { plugin, scope, key, value } => {
                plugin_settings::change_list(self, &plugin, scope, key, plugin_settings::ListChange::Add(value))
                    .await
                    .inspect_err(|e| self.not_saved(e))
            }
            Command::RemoveConfigItem { plugin, scope, key, index } => {
                plugin_settings::change_list(self, &plugin, scope, key, plugin_settings::ListChange::Remove(index))
                    .await
                    .inspect_err(|e| self.not_saved(e))
            }
            Command::SetThemeOption { key, value } => plugin_settings::set_theme_option(self, key, value),
            Command::RunAction { plugin, action, game, args } => {
                plugin_settings::run_action(self, &plugin, &action, game, args).await
            }
            Command::SetFolders { name, paths } => plugin_settings::set_folders(self, &name, &paths).await,
            Command::AddFolder { name, path } => plugin_settings::add_folder(self, &name, &path).await,
            Command::RemoveFolder { name, path } => plugin_settings::remove_folder(self, &name, &path).await,
            Command::Browse(command) => crate::browser::handle(self, command).await,
            Command::ImportSystemFiles { plugin, file } => {
                // The browser was opened for one console's archive, or for the plugin's one.
                let console = match self.browsing().snapshot().map(|b| b.purpose.clone()) {
                    Some(crate::browser::Purpose::SystemFiles(of, console)) if of == plugin => console,
                    _ => None,
                };
                self.browsing().close();
                crate::system_files::import(self, &plugin, console.as_ref(), &file).await
            }
            Command::SetPluginEnabled { plugin, enabled } => {
                plugin_settings::set_plugin_enabled(self, &plugin, enabled).await
            }
            Command::ThemeSwitched(theme) => self.theme_switched(theme),
            Command::Pref(Pref::BackupFolder, value) => crate::backups::set_folder(self, value).await,
            Command::Pref(pref, value) => self.preferences().set(pref, value).await,
            Command::Torrent(command) => release_downloads::torrent(self, command).await,
            Command::GameInstall(command) => release_downloads::game_install(self, command).await,
            Command::Vpn(command) => self.vpn().handle(command).await,
            Command::System(command) => crate::system::run(self, command).await,
            Command::Drive(command) => crate::drives::handle(self, command).await,
            Command::Notice(crate::NoticeCmd::Open(id)) => navigation::open_notice(self, id).await,
            Command::Notice(command) => self.notices().handle(command),
            Command::Media(command) => crate::media::handle(self, command).await,
            Command::LauncherUpdate(crate::LauncherUpdateCmd::Check) => {
                crate::system::check_launcher_update(self).await
            }
            Command::LauncherUpdate(command) => self.launcher_update().handle(command).await,
            Command::Backup(command) => crate::backups::handle(self, command).await,
        };
        if let Err(error) = &result {
            tracing::warn!(%error, "command failed");
        }
        result
    }

    /// Activates every plugin with `capability`, skipping (with a notice) those that fail.
    pub(crate) async fn providers(&self, capability: Capability) -> Vec<(PluginId, Provided)> {
        let mut out = Vec::new();
        for plugin in self.inner.kernel.providers(capability) {
            match self.inner.kernel.provided(&plugin).await {
                Ok(provided) => out.push((plugin, provided)),
                Err(e) => self.notices().problem(e.to_string()),
            }
        }
        out
    }

    /// The game's folder on disk, through its plugin's folder grants. `None` before its
    /// details are in, or when it has no folder.
    pub fn game_folder(&self, game: &GameKey) -> Option<std::path::PathBuf> {
        let folder = self.library().snapshot().detail(game)?.details.folder.clone()?;
        resolve_game_folder(&self.inner.kernel, game, &folder)
    }

    /// The folder of the Media Library's video or group `id`, for its Open folder: its own, or
    /// for a loose video file the folder it is in. `None` when the Library has no `id`.
    pub fn media_folder(&self, id: &str) -> Option<std::path::PathBuf> {
        let shelf = self.media().snapshot().shelf;
        crate::media_library::folder_of(&shelf, id).ok().filter(|p| p.is_dir())
    }

    /// The folder of the download `id`, for its Open folder: once it installed, the installed
    /// game's folder. `None` before the folder is on disk.
    pub fn download_folder(&self, id: &str) -> Option<std::path::PathBuf> {
        let job = self.torrents().job(id)?;
        let game = self.installs().snapshot().latest(&job.emulator, &job.source).and_then(|g| g.installed.clone());
        let kernel = &self.inner.kernel;
        let installed = game.and_then(|g| {
            let manifest = kernel.manifest(&job.emulator).ok()?;
            let host = kernel.host();
            crate::folders::resolve(
                kernel.config(),
                host.home.as_deref(),
                host.platform,
                &manifest.permissions,
                &g.dest,
            )
            .ok()
        });
        installed.filter(|p| p.is_dir()).or(Some(job.folder).filter(|p| p.is_dir()))
    }

    /// The emulator's log of the game's last run. `None` before it ran.
    pub fn game_log(&self, game: &GameKey) -> Option<std::path::PathBuf> {
        Some(crate::sessions::log_path(&self.inner.kernel.host().data_dir, game)).filter(|p| p.is_file())
    }

    /// The app's first frame shows: the machine's reads start, then run on the system's tick.
    /// Once; [`Core::start`] does it at once. Call it inside the async runtime.
    pub fn first_frame_shown(&self) {
        if !self.inner.machine_read.swap(true, std::sync::atomic::Ordering::SeqCst) {
            crate::system::schedule_refresh(self);
        }
    }

    /// A turn of the reads that go through many files or ask the drives: see
    /// [`Inner::disk_turns`]. The read holds it while it runs, and leaves it when it ends or
    /// its caller stops waiting.
    pub(crate) async fn disk_turn(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        self.inner.disk_turns.acquire().await.ok()
    }

    /// Looks for games in every game folder in the background, as at the start: the library
    /// stands as it is meanwhile, and a scan already due takes this one with it.
    pub fn scan_soon(&self) {
        crate::library_reads::scan_soon(self, Vec::new());
    }

    /// The first library load of the run, with the store's art and details, is done.
    pub fn booted(&self) -> bool {
        self.library().booted()
    }

    /// Log out closed what ran ([`crate::system::SystemCommand::LogOut`]): the launcher can go
    /// now.
    pub fn log_out_ready(&self) -> bool {
        self.state().log_out_ready
    }

    /// A game is running.
    pub fn game_running(&self) -> bool {
        self.sessions().running()
    }

    /// The video the window plays, for the host to open: see [`crate::MediaCmd::Play`].
    pub fn video_playing(&self) -> Option<crate::VideoPlaying> {
        self.media().playing()
    }

    /// The running games' sessions, to stop them.
    pub fn running_sessions(&self) -> Vec<SessionId> {
        self.sessions().session_ids()
    }

    /// A game has the screen: the gamepad is the game's, not the launcher's. The desktop says
    /// which window is in front; when it can't, the last window the launcher showed counts.
    /// Cheap: it reads the sessions' state, so the UI can ask on every press.
    pub fn game_in_front(&self) -> bool {
        self.sessions().game_in_front()
    }

    /// The player's option values for a theme.
    pub fn theme_options(&self, theme: &PluginId) -> Value {
        self.inner.kernel.config().get(&["app", "theme-options", theme.as_str()])
    }

    /// Records the theme the UI shows, without saving it as the player's choice. The UI host
    /// calls this at start, including when it falls back to the default theme.
    pub fn set_active_theme(&self, theme: PluginId) {
        self.state().theme = Some(theme);
    }

    /// The bytes of an image a view model refers to. URLs are fetched within the plugin's
    /// network allowlist. A video's poster comes from its plugin ([`crate::media_cover`]).
    pub async fn image_bytes(&self, image: &launcher_ui_api::ImageRef) -> CoreResult<Vec<u8>> {
        let kernel = &self.inner.kernel;
        match image {
            launcher_ui_api::ImageRef::PluginAsset { plugin, path } => {
                let provided = kernel.provided(plugin).await?;
                let from_plugin = provided.assets.as_ref().and_then(|files| files.read(path));
                let from_dir = || {
                    let folder = kernel.manifest(plugin).ok()?.assets.clone()?;
                    let dir = kernel.plugin_dir(plugin).ok()??;
                    launcher_api::Files::read(&crate::DirFiles::new(folder.under(dir)), path)
                };
                from_plugin.or_else(from_dir).ok_or_else(|| CoreError::Io(format!("{plugin} has no asset {path}")))
            }
            launcher_ui_api::ImageRef::Theme { system, .. } => {
                Err(CoreError::Io(format!("the theme's picture for {system} is the UI host's, not the core's")))
            }
            launcher_ui_api::ImageRef::Folder { plugin, path } => {
                let folders = kernel.host_folders(plugin).ok_or_else(|| CoreError::UnknownPlugin(plugin.clone()))?;
                folders.read_picture(path).await.map_err(|error| CoreError::Plugin { plugin: plugin.clone(), error })
            }
            launcher_ui_api::ImageRef::VideoPoster { plugin, id } => crate::media_cover::served(self, plugin, id).await,
            launcher_ui_api::ImageRef::TitleArt { id } => crate::media_cover::title_poster(self, id).await,
            launcher_ui_api::ImageRef::Url { plugin, url } => {
                // Kept as it came, in the image cache: a warm start doesn't touch the network.
                use sha2::Digest;
                let cached = kernel.host().data_dir.join("cache/net").join(hex::encode(sha2::Sha256::digest(url)));
                if let Ok(bytes) = tokio::fs::read(&cached).await {
                    return Ok(bytes);
                }
                let permissions = &kernel.manifest(plugin)?.permissions;
                let request = launcher_api::HttpRequest::get(url.clone());
                let response = crate::facades::send_checked(self.ports().http.as_ref(), plugin, permissions, request)
                    .await
                    .map_err(|error| CoreError::Plugin { plugin: plugin.clone(), error })?;
                if response.status == 200 {
                    if let Some(dir) = cached.parent() {
                        let _ = tokio::fs::create_dir_all(dir).await;
                    }
                    if let Err(e) = tokio::fs::write(&cached, &response.body).await {
                        tracing::debug!(error = %e, "could not keep an image");
                    }
                    Ok(response.body)
                } else {
                    Err(CoreError::Io(format!("HTTP {} for {url}", response.status)))
                }
            }
        }
    }

    /// Which version of its file `image` is now, for a cache of its pictures: another one when
    /// the player replaces a cover under the same name. `None` for an image that isn't a file
    /// in a player's folder, or whose file doesn't read.
    pub async fn image_version(&self, image: &launcher_ui_api::ImageRef) -> Option<String> {
        let launcher_ui_api::ImageRef::Folder { plugin, path } = image else { return None };
        self.inner.kernel.host_folders(plugin)?.version(path).await
    }

    /// Saves `theme` as the player's choice and announces [`Event::ThemeChanged`]. The UI host
    /// calls it once the new theme is on screen.
    pub fn theme_switched(&self, theme: PluginId) -> CoreResult<()> {
        let from = self.state().theme.replace(theme.clone());
        self.preferences().save(Pref::Theme, Value::from(theme.as_str()))?;
        self.inner.kernel.events().publish(Event::ThemeChanged { from, to: theme });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(command: Command) {
        let json = serde_json::to_string(&command).expect("a command serializes");
        let back: Command = serde_json::from_str(&json).expect("a command deserializes");
        assert_eq!(back, command, "{json}");
    }

    #[test]
    fn commands_read_as_json_by_their_variant_names() {
        let read = |json: &str| serde_json::from_str::<Command>(json).expect(json);
        assert_eq!(read(r#"{"Navigate": "Settings"}"#), Command::Navigate(Route::Settings));
        assert_eq!(read(r#""Back""#), Command::Back);
        assert_eq!(
            read(r#"{"Torrent": {"SeedDownloads": true}}"#),
            Command::Torrent(crate::TorrentCmd::SeedDownloads(true))
        );
        assert_eq!(read(r#"{"Pref": ["sounds", false]}"#), Command::Pref(Pref::Sounds, Value::Bool(false)));
    }

    #[test]
    fn every_kind_of_command_goes_to_json_and_back() {
        let game = GameKey::new(PluginId::new("emu").unwrap(), "astro");
        round_trip(Command::Navigate(Route::GameDetail(game.clone())));
        round_trip(Command::Select(game.clone()));
        round_trip(Command::GridColumns { grid: Grid::Catalog, columns: 6 });
        round_trip(Command::GridWindow { grid: Grid::Library, first: 42, count: 30 });
        round_trip(Command::SetConfig {
            plugin: game.plugin.clone(),
            scope: ConfigScope::Game("astro".into()),
            value: serde_json::json!({ "fps": 60 }),
        });
        round_trip(Command::Session(crate::SessionCmd::Launch(game.clone())));
        round_trip(Command::Torrent(crate::TorrentCmd::Act { id: "abc".into(), action: crate::TorrentAction::Pause }));
        round_trip(Command::System(crate::system::SystemCommand::JoinWifi {
            ssid: "home".into(),
            password: Some("secret".into()),
        }));
        round_trip(Command::SetFolders { name: "games".into(), paths: vec!["/games".into()] });
        round_trip(Command::ReportResult(None));
        round_trip(Command::ReportResult(Some(launcher_api::CompatLevel::Menus)));
        // The Classic theme sends the result's name.
        let menus: Command = serde_json::from_str(r#"{"ReportResult":"menus"}"#).unwrap();
        assert_eq!(menus, Command::ReportResult(Some(launcher_api::CompatLevel::Menus)));
        assert!(serde_json::from_str::<Command>(r#"{"ReportResult":"great"}"#).is_err());
    }
}
