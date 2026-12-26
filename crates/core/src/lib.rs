//! The launcher's microkernel.
//!
//! It owns plugin lifecycle, the registry, the event bus, app state and the public app API.
//! It knows no emulator and no UI toolkit: plugins come in through `launcher-api`, and the UI
//! reads headless view models and sends commands.

mod app;
mod app_state;
mod archive_plan;
mod archives;
pub(crate) mod backup;
mod backups;
mod browser;
mod builds;
mod bus;
mod catalog_reads;
mod changes;
mod closing;
mod config;
mod disks;
mod display;
mod downloads;
mod drives;
mod emulator_builds;
mod error;
mod facades;
mod folders;
mod game_file;
mod game_files;
mod game_groups;
mod game_installs;
mod game_words;
mod grid_query;
mod guard;
mod hardware;
mod kernel;
mod launch;
pub mod launcher_update;
mod library;
mod library_reads;
mod media;
mod media_art;
mod media_cover;
mod media_file;
mod media_hub;
mod media_library;
mod media_match;
mod navigation;
mod notices;
mod order;
mod ownership;
mod plugin_downloads;
mod plugin_settings;
mod ports;
mod preferences;
mod prefetch;
mod process;
mod programs;
mod ratings;
mod redact;
mod release_downloads;
mod release_store;
mod releases;
mod replaced;
mod resolve;
mod room;
mod running;
pub mod sandbox;
mod search;
mod sessions;
mod settings_schema;
mod snapshot;
mod stack;
mod startup;
mod storage;
pub mod system;
mod system_files;
mod themes;
mod timings;
mod torrents;
mod tray;
mod typed_text;
mod uninstall;
mod unpack;
mod video_downloads;
mod video_stream;
mod view;
mod vpn;
mod zsync;

pub use app::{Command, Core, Grid, Route};
pub use archive_plan::{ArchiveEntry, EntryKind, Plan, Planned, UNPACK_SPARE, plan_unpack, room};
pub use archives::embedded_archive;
pub use backups::{BackupCmd, DEFAULT_FOLDER as DEFAULT_BACKUP_FOLDER};
pub use browser::{BrowseCmd, Purpose as BrowsePurpose};
pub use bus::EventBus;
pub use changes::{Area, Change};
pub use config::ConfigService;
pub use downloads::{Job, JobPhase};
pub use drives::DriveCmd;
pub use error::{CoreError, CoreResult, LoadError};
pub use game_installs::GameInstallCmd;
pub use grid_query::{BEST_MATCHES, GRID_PAGE, GridFilter, RECENT_SEARCHES, Sort, SystemChoice};
pub use kernel::{BootReport, HostConfig, Kernel, KernelBuilder, Loader, Origin, PluginInfo, PluginStatus, Rejection};
pub use launcher_update::LauncherUpdateCmd;
pub use library::LibraryCmd;
pub use media::{LibraryShow, MediaCmd, MediaPage, MediaSort, VIDEO_PAGE, VideoPlaying};
pub use media_hub::HubVideo;
pub use notices::NoticeCmd;
pub use ports::{ArchiveError, Escape};
pub use ports::{
    ArchiveKind, Archives, Body, Clock, DriveSpace, Front, Gpu, GroupTree, Hardware, HttpTransport, LoginSession,
    Network, NoArchives, NoDriveSpace, NoHardware, NoLoginSession, NoNetwork, NoOpener, NoTorrents, NoVpn, NoWindows,
    Opened, Opener, PackageError, PackageManager, ProcessExit, ProcessHandle, ProcessSpawner, ProcessTree,
    SEED_UPLOAD_LIMIT, SpawnCommand, Specs, TokioClock, TokioSpawner, TorrentFile, TorrentInfo, TorrentStats, Torrents,
    TransferState, UnpackProgress, Vpn, Windows,
};
pub use preferences::{MAX_SCALE, MIN_SCALE, Pref, PrefKind, PrefSpec, PreferencesSnapshot};
pub use process::{OWN_ENV, own_env};
pub use ratings::RatingsCmd;
pub use release_store::{HeadArt, MemoryReleases, ReleaseHead, ReleaseStore, standing};
pub use sessions::SessionCmd;
pub use snapshot::no_disk_reads;
pub use storage::DirStorage;
pub use themes::{DataTheme, DirFiles};
pub use timings::{CoreTimings, Timed};
pub use torrents::{TorrentAction, TorrentCmd};
pub use tray::{IDS as TRAY_IDS, Show as TrayShow};
/// The path checks every unpacker runs before it writes.
pub use unpack::{inside, link_stays_inside, stays_inside};
pub use view::Standing;
pub use view::TorrentButton;
pub use vpn::VpnCmd;
