//! The torrents subsystem: downloads of the releases a catalog offers, through the host's
//! [`Torrents`] port.
//!
//! A download starts only from the player's explicit choice. It first reads the torrent's
//! files (Resolving). When the player agreed on the Game Hub, it then starts with every file
//! checked. Else it waits on the download sheet until the player starts it (Ready). Once it
//! starts, it checks the pieces already on disk and downloads the rest. A finished download seeds while "Keep sharing
//! finished downloads" is on (app.seed_downloads, on by default), at most
//! [`crate::SEED_UPLOAD_LIMIT`]; after a restart it checks its files first and seeds only when
//! they are whole. Stop seeding lasts until the next start; only the setting turns seeding off
//! for good. The rules for what the engine's numbers mean live in [`phase`], once.
//!
//! Each download is saved under `app.torrents.<info hash>` ([`records`]): a restart starts
//! again the ones that were reading their files or downloading, and the ones the VPN paused;
//! the ones the player paused stay paused. Files go to `<folder>/torrent-<info hash>`, a
//! folder the core picks before it adds the download.
//!
//! # The subsystem pattern
//!
//! The core's areas follow one shape, and this module is the first:
//!
//! - It owns its state behind its own lock ([`TorrentsSubsystem`]), and its saved records.
//!   Nothing else holds that lock or writes those keys.
//! - It takes only the ports it needs ([`TorrentPorts`]), never the `Kernel` or the `Core`.
//! - The core sends it commands ([`TorrentsSubsystem::handle`]) and reads it whole
//!   ([`TorrentsSubsystem::snapshot`]). A read changes nothing.
//! - It publishes each change of its state as [`Area::Torrents`] on the core's change signal.
//! - What other areas must do about it goes out as events ([`TorrentEvent`]): the core turns a
//!   finished download into an unpack and a notice. It never calls into the core.
//! - A command that needs another area first (a catalog's release, a packages folder) is
//!   resolved by the core, which then hands the subsystem plain data
//!   ([`TorrentsSubsystem::add`]). The fields the game installs write on a download
//!   ([`HandOff`]) change through one call ([`TorrentsSubsystem::hand_off`]).
//!
//! Locks: the subsystem never calls out while it holds its lock, and the core never takes it
//! while it holds its own state.

pub(crate) mod phase;
pub(crate) mod picks;
mod records;
mod vpn;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use launcher_api::{GameKey, HostPath, PluginId};
use serde::{Deserialize, Serialize};

pub(crate) use self::phase::TorrentState;
use self::phase::{Action, Phase, TorrentStart};
pub(crate) use self::records::Records;
use crate::changes::{Area, Notifier};
use crate::room::{Need, Room};
use crate::vpn::VpnRule;
use crate::{Clock, CoreError, CoreResult, DriveSpace, TorrentFile, Torrents};

/// How many files a download shows; the count says how many there are.
const SHOWN_FILES: usize = 100;
/// The most downloads kept at once.
pub(crate) const MAX_DOWNLOADS: usize = 32;

/// The fields of a download that the game installs write ([`crate::game_installs`]): the
/// unpacking of its archives and the install from it. They are saved with the download.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct HandOff {
    /// Its archives, found when it finished.
    #[serde(default)]
    pub unpack: crate::archives::Unpack,
    /// The game folder the player picked on the install sheet, once they pressed Install.
    #[serde(default)]
    pub install_into: Option<HostPath>,
    /// Why the last Install didn't start, for the install sheet.
    #[serde(skip)]
    pub install_error: String,
}

/// One download, as it is saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TorrentJob {
    /// The torrent's info hash.
    pub id: String,
    /// The game the catalog offers, and the emulator that installs it.
    pub offer: GameKey,
    pub emulator: PluginId,
    /// The console it is for, which names its folders: the release's, else the emulator's.
    /// Empty in a download saved before it was kept: the emulator's console then.
    #[serde(default)]
    pub console: String,
    pub title: String,
    pub version: String,
    pub region: String,
    pub magnet: String,
    /// The folder in the emulator's packages folder, and where that is on disk.
    pub source: HostPath,
    pub folder: PathBuf,
    pub state: TorrentState,
    pub done: u64,
    pub total: u64,
    /// The first [`SHOWN_FILES`] files.
    pub files: Vec<TorrentFile>,
    pub file_count: usize,
    /// The files the player unchecked on the download sheet, by their place in `files`: they
    /// get skip priority, and the engine makes no file for them. While it is Ready, `total` is
    /// the whole torrent's; from its start, what the checked files hold.
    #[serde(default)]
    pub skip: Vec<usize>,
    /// A download with files left out finished in a version whose engine keeps the bytes of
    /// the skipped files that a piece shares with a checked one: it can seed. One that an older
    /// version finished can't: its check would find those pieces missing.
    #[serde(default)]
    pub parts_kept: bool,
    /// "Download and install": once it finishes, it installs into this game folder.
    #[serde(default)]
    pub install_after: Option<InstallAfter>,
    /// It starts, every file checked, once its files are read ([`TorrentCmd::Download`]).
    #[serde(default)]
    pub start_when_read: bool,
    pub error: String,
    #[serde(skip)]
    pub download_rate: u64,
    #[serde(skip)]
    pub upload_rate: u64,
    #[serde(skip)]
    pub peers: u32,
    #[serde(skip)]
    pub seeding: bool,
    /// Checking a finished download's files before it seeds again.
    #[serde(skip)]
    pub verifying: bool,
    /// Paused by "Download only through a VPN": it starts again once the VPN is connected,
    /// after a restart too.
    #[serde(default)]
    pub waiting_vpn: bool,
    /// How the torrent was started this run.
    #[serde(skip)]
    pub start: Option<TorrentStart>,
    /// Since when it has downloaded with no bytes arriving, by the polls.
    #[serde(skip)]
    pub idle_since: Option<Instant>,
    #[serde(flatten)]
    pub hand_off: HandOff,
}

impl TorrentJob {
    fn phase(&self) -> Phase {
        Phase {
            state: self.state,
            done: self.done,
            total: self.total,
            seeding: self.seeding,
            verifying: self.verifying,
            error: self.error.clone(),
        }
    }

    fn set_phase(&mut self, phase: Phase) {
        self.state = phase.state;
        self.done = phase.done;
        self.total = phase.total;
        self.seeding = phase.seeding;
        self.verifying = phase.verifying;
        self.error = phase.error;
    }

    /// Running in the engine, or about to: polled.
    fn running(&self) -> bool {
        self.state.active() || self.seeding || self.verifying
    }

    /// The player left files out. Such a download shares the pieces it has.
    pub fn partial(&self) -> bool {
        !self.skip.is_empty()
    }

    /// A finished download can check its files and seed after a restart.
    fn can_seed(&self) -> bool {
        self.state == TorrentState::Complete && self.error.is_empty() && (!self.partial() || self.parts_kept)
    }

    /// How a download (not a seed-only check) starts, with sharing on or off.
    fn download_start(&self, sharing: bool) -> TorrentStart {
        TorrentStart::Download { seed: sharing }
    }
}

/// Where "Download and install" installs a download once it finishes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct InstallAfter {
    /// The folder the player typed on the download sheet, inside a game folder; `None` for the
    /// one the sheet offers.
    #[serde(default)]
    pub folder: Option<PathBuf>,
    /// The install was started, or tried: it doesn't start by itself again, after a restart
    /// either.
    #[serde(default)]
    pub started: bool,
}

/// What the player can do with a download.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TorrentAction {
    /// Ready, paused, failed or cancelled: download it.
    Start,
    Pause,
    /// Stop it; the files stay.
    Cancel,
    /// Forget a download that isn't running; the files stay.
    Remove,
    /// Forget a download that isn't running, and delete its folder: the downloaded files and
    /// their unpacked copies. An installed game is elsewhere and stays.
    DeleteFiles,
    StopSeeding,
    /// A store's install: open the store's own Downloads page.
    OpenStore,
}

/// What the player asks of the catalogs' downloads. Installing one is a
/// [`crate::GameInstallCmd`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TorrentCmd {
    /// Downloads a release of a game the catalogs offer: the player agreed. It reads the
    /// torrent's files first, then starts (`start`) or waits for the player to start it.
    Download {
        offer: GameKey,
        /// The release's id, its torrent's info hash.
        release: String,
        /// The folder the player picked, inside a packages folder (`~/` for the home folder).
        /// `None`: the last one picked for the console, or else the console's folder in the
        /// first packages folder.
        #[serde(default, deserialize_with = "crate::typed_text::folder")]
        folder: Option<PathBuf>,
        /// Starts it, every file checked, once its files are read: the Game Hub's agreement is
        /// enough. Else it waits on the download sheet (Ready).
        #[serde(default)]
        start: bool,
    },
    /// The player's action on a download, by its id.
    Act { id: String, action: TorrentAction },
    /// On the download sheet of a Ready download: checks (`on`) or unchecks file `file`, by its
    /// place in the list; `None` for every file. The game itself stays on, and the parts of an
    /// archive follow each other.
    Pick {
        id: String,
        #[serde(default)]
        file: Option<usize>,
        on: bool,
    },
    /// The player pressed Download, or Download and install (`install`), on the download sheet
    /// of a Ready download: the checked files download. With `install`, it installs by itself
    /// into the game folder `folder` once it finishes (`~/` for the home folder; `None` for the
    /// one the sheet offers).
    Begin {
        id: String,
        #[serde(default)]
        install: bool,
        #[serde(default, deserialize_with = "crate::typed_text::folder")]
        folder: Option<PathBuf>,
    },
    /// "Keep sharing finished downloads": on seeds them; off stops every one.
    SeedDownloads(bool),
}

/// A download to add, with everything the core resolved for it: the release, the emulator
/// and the folder.
#[derive(Clone, Debug)]
pub(crate) struct NewDownload {
    pub id: String,
    pub offer: GameKey,
    pub emulator: PluginId,
    pub console: String,
    pub title: String,
    pub version: String,
    pub region: String,
    pub magnet: String,
    pub source: HostPath,
    pub folder: PathBuf,
    /// The catalog's size, until the torrent's files say.
    pub total: u64,
    /// It starts once its files are read: see [`TorrentCmd::Download`].
    pub start: bool,
}

/// The subsystem's state, read whole. The downloads are shared, not copied.
#[derive(Clone, Debug, Default)]
pub(crate) struct TorrentsSnapshot {
    /// By info hash.
    pub jobs: Arc<BTreeMap<String, TorrentJob>>,
    /// Why the last download the player asked for on a game's Game Hub didn't start, for its
    /// download sheet; gone at the next try or when a Game Hub opens.
    pub download_error: Option<(GameKey, String)>,
    /// "Keep sharing finished downloads".
    pub sharing: bool,
}

/// What other areas must do about a change in the downloads.
#[derive(Clone, Debug)]
pub(crate) enum TorrentEvent {
    /// The download finished: its archives, if it has any, can unpack.
    Finished { id: String, title: String },
    /// The download stopped with an error.
    Stopped { title: String },
    /// Something the player should hear of, such as a folder that didn't delete.
    Problem(String),
    /// The VPNs, as the VPN rule just read them.
    VpnsRead(Vec<crate::Vpn>),
    /// A plugin that waited for the VPN can go on: the VPN is back.
    VpnBack,
}

/// Where the subsystem's events go.
pub(crate) type EventSink = Arc<dyn Fn(TorrentEvent) + Send + Sync>;

/// The ports the subsystem uses, and nothing else.
pub(crate) struct TorrentPorts {
    pub torrents: Arc<dyn Torrents>,
    /// For the free space before a download starts.
    pub drives: Arc<dyn DriveSpace>,
    pub clock: Arc<dyn Clock>,
}

/// How often the watch reads the running torrents, and checks the VPN. How long a download
/// goes with no bytes arriving before it starts again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Polls {
    pub torrents: Duration,
    pub vpn: Duration,
    pub idle: Duration,
}

#[derive(Default)]
struct State {
    /// A change copies them only while a snapshot holds them.
    jobs: Arc<BTreeMap<String, TorrentJob>>,
    /// The watch task runs.
    watching: bool,
    /// The interface the torrent port is bound to; `None` for any.
    vpn_bound: Option<String>,
    /// The kill switch is looking at the VPN.
    vpn_checking: bool,
    download_error: Option<(GameKey, String)>,
}

struct Shared {
    ports: TorrentPorts,
    polls: Polls,
    records: Records,
    /// "Download only through a VPN", with the VPNs.
    vpn: VpnRule,
    notifier: Notifier,
    events: EventSink,
    state: Mutex<State>,
}

/// The catalogs' downloads. Cheap to clone; every clone is the same subsystem.
#[derive(Clone)]
pub(crate) struct TorrentsSubsystem {
    inner: Arc<Shared>,
}

impl TorrentsSubsystem {
    pub fn new(
        ports: TorrentPorts,
        polls: Polls,
        records: Records,
        vpn: VpnRule,
        notifier: Notifier,
        events: EventSink,
    ) -> Self {
        let state = Mutex::new(State::default());
        Self { inner: Arc::new(Shared { ports, polls, records, vpn, notifier, events, state }) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn port(&self) -> &Arc<dyn Torrents> {
        &self.inner.ports.torrents
    }

    fn emit(&self, event: TorrentEvent) {
        (self.inner.events)(event);
    }

    fn changed(&self) {
        self.inner.notifier.changed(Area::Torrents);
    }

    /// The downloads, the last download error and the sharing setting, as they are now.
    pub fn snapshot(&self) -> TorrentsSnapshot {
        let state = self.state();
        TorrentsSnapshot {
            jobs: state.jobs.clone(),
            download_error: state.download_error.clone(),
            sharing: self.inner.records.sharing(),
        }
    }

    /// One download, as it is now.
    pub fn job(&self, id: &str) -> Option<TorrentJob> {
        self.state().jobs.get(id).cloned()
    }

    /// "Keep sharing finished downloads".
    pub fn sharing(&self) -> bool {
        self.inner.records.sharing()
    }

    /// Keeps why the last download the player asked for didn't start, or clears it.
    pub fn set_download_error(&self, error: Option<(GameKey, String)>) {
        let changed = {
            let mut state = self.state();
            let changed = state.download_error != error;
            state.download_error = error;
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// Changes a download, saves it and publishes the change. `None` when there is no such
    /// download.
    fn update<R>(&self, id: &str, change: impl FnOnce(&mut TorrentJob) -> R) -> Option<R> {
        let (job, out) = {
            let mut state = self.state();
            let job = Arc::make_mut(&mut state.jobs).get_mut(id)?;
            let out = change(job);
            (job.clone(), out)
        };
        self.inner.records.save(&job);
        self.changed();
        Some(out)
    }

    /// Changes the fields the game installs write on download `id` ([`HandOff`]): the
    /// unpacking and the install. The one way in for them.
    pub fn hand_off<R>(&self, id: &str, change: impl FnOnce(&TorrentState, &mut HandOff) -> R) -> Option<R> {
        self.update(id, |job| change(&job.state, &mut job.hand_off))
    }

    /// Runs a command that is the subsystem's alone. The core resolves
    /// [`TorrentCmd::Download`] first: it needs the catalogs and the packages folders.
    pub async fn handle(&self, command: TorrentCmd) -> CoreResult<()> {
        match command {
            TorrentCmd::Act { id, action } => self.act(&id, action).await,
            TorrentCmd::SeedDownloads(on) => {
                self.inner.records.set_sharing(on).map_err(|e| CoreError::Io(e.to_string()))?;
                if !on {
                    self.stop_all_seeding().await;
                }
                self.changed();
                Ok(())
            }
            TorrentCmd::Pick { id, file, on } => {
                self.pick(&id, file, on);
                Ok(())
            }
            TorrentCmd::Download { .. } | TorrentCmd::Begin { .. } => {
                Err(CoreError::Invalid("the core resolves downloads first".into()))
            }
        }
    }

    /// The download is there already.
    pub fn has(&self, id: &str) -> bool {
        self.state().jobs.contains_key(id)
    }

    /// No room for another download.
    pub fn full(&self) -> bool {
        self.state().jobs.len() >= MAX_DOWNLOADS
    }

    /// Adds a download the player asked for, and reads its torrent's files. Nothing downloads
    /// until they are read, and then only when the player agreed to start it
    /// ([`NewDownload::start`]) or starts it.
    pub async fn add(&self, new: NewDownload) -> CoreResult<()> {
        if self.has(&new.id) {
            return Ok(());
        }
        if self.full() {
            return Err(CoreError::Invalid(format!("Remove an old download first (at most {MAX_DOWNLOADS})")));
        }
        let job = TorrentJob {
            id: new.id,
            offer: new.offer,
            emulator: new.emulator,
            title: new.title.chars().filter(|c| !c.is_control()).take(200).collect(),
            version: new.version,
            region: new.region,
            console: new.console,
            magnet: new.magnet,
            source: new.source,
            folder: new.folder,
            state: TorrentState::Resolving,
            done: 0,
            total: new.total,
            files: Vec::new(),
            file_count: 0,
            skip: Vec::new(),
            parts_kept: false,
            install_after: None,
            start_when_read: new.start,
            error: String::new(),
            download_rate: 0,
            upload_rate: 0,
            peers: 0,
            seeding: false,
            verifying: false,
            waiting_vpn: false,
            start: None,
            idle_since: None,
            hand_off: HandOff::default(),
        };
        Arc::make_mut(&mut self.state().jobs).insert(job.id.clone(), job.clone());
        self.inner.records.save(&job);
        self.changed();
        // Even its files come from the swarm: without the VPN it waits.
        if self.vpn_gate(&job.id).await {
            let this = self.clone();
            tokio::spawn(async move { this.resolve(job.id, job.magnet).await });
        }
        Ok(())
    }

    /// The downloads the last run left. The ones that were running start again: one reading its
    /// files reads them again, and one downloading, or paused for the VPN, downloads (through
    /// the VPN gate). The ones the player paused stay paused. Finished ones seed again after a
    /// check of their files, while seeding is on.
    pub fn restore(&self) {
        let mut jobs = self.inner.records.load();
        let mut read_again = Vec::new();
        let mut download = Vec::new();
        for job in &mut jobs {
            job.hand_off.unpack.restored(&job.folder);
            // A download the VPN paused before its files were read reads them first, as when
            // the VPN comes back.
            if job.state == TorrentState::Resolving || (job.waiting_vpn && job.file_count == 0) {
                read_again.push(job.id.clone());
            } else if job.state.active() || (job.waiting_vpn && job.state == TorrentState::Paused) {
                // Paused until it starts, which says whether it may.
                job.state = TorrentState::Paused;
                download.push(job.id.clone());
            }
            job.waiting_vpn = false;
        }
        let seed = self.sharing();
        {
            let mut state = self.state();
            for job in &jobs {
                Arc::make_mut(&mut state.jobs).insert(job.id.clone(), job.clone());
            }
        }
        for job in jobs {
            self.inner.records.save(&job);
            if seed && job.can_seed() {
                let this = self.clone();
                tokio::spawn(async move { this.start(&job.id, TorrentStart::SeedOnly).await });
            }
        }
        for id in read_again {
            let this = self.clone();
            tokio::spawn(async move { this.read_again(&id).await });
        }
        for id in download {
            let this = self.clone();
            tokio::spawn(async move { this.start(&id, TorrentStart::Download { seed }).await });
        }
    }

    /// Stops every torrent, so each writes down the pieces it has. The downloads stay as they
    /// are, so the next launch starts them again.
    pub async fn shutdown(&self) {
        if let Err(error) = self.port().stop_all().await {
            tracing::warn!(%error, "the torrents didn't stop");
        }
    }

    /// Reads the torrent's files again, for a download the VPN or a restart stopped before it
    /// had them.
    async fn read_again(&self, id: &str) {
        let Some(magnet) = self.job(id).map(|j| j.magnet) else { return };
        self.update(id, |job| {
            job.state = TorrentState::Resolving;
            job.error.clear();
        });
        if !self.vpn_gate(id).await {
            return;
        }
        let this = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move { this.resolve(id, magnet).await });
    }

    /// Reads the torrent's files: the download is Ready, and starts at once when the player
    /// agreed to it ([`TorrentJob::start_when_read`]).
    async fn resolve(&self, id: String, magnet: String) {
        match self.port().resolve(&magnet).await {
            Ok(info) => {
                let start = self.update(&id, |job| {
                    if job.state != TorrentState::Resolving {
                        return false;
                    }
                    job.total = info.files.iter().map(|f| f.size).sum();
                    job.file_count = info.files.len();
                    job.files = info.files.into_iter().take(SHOWN_FILES).collect();
                    job.state = TorrentState::Ready;
                    job.start_when_read
                });
                if start == Some(true)
                    && let Err(e) = self.begin(&id, None).await
                {
                    tracing::warn!(%e, "a download didn't start once its files were read");
                }
            }
            Err(e) => {
                self.update(&id, |job| {
                    if job.state == TorrentState::Resolving {
                        job.state = TorrentState::Failed;
                        job.error = format!("The torrent's files couldn't be read: {e}");
                    }
                });
            }
        };
    }

    async fn start(&self, id: &str, how: TorrentStart) {
        if !self.vpn_gate(id).await {
            return;
        }
        let Some(job) = self.job(id) else { return };
        let seeding = how == TorrentStart::SeedOnly;
        self.update(id, |job| {
            job.error.clear();
            job.start = Some(how);
            job.idle_since = None;
            if seeding {
                job.verifying = true;
            } else {
                job.state = TorrentState::Checking;
            }
        });
        if let Err(e) = tokio::fs::create_dir_all(&job.folder).await {
            self.update(id, |job| {
                job.state = TorrentState::Failed;
                job.verifying = false;
                job.error = format!("The download folder couldn't be made: {e}");
            });
            return;
        }
        // After the folder is made: a folder that isn't there has no disk to ask.
        let needed = job.total.saturating_sub(job.done);
        if !seeding
            && let Some(error) =
                Room::read(self.inner.ports.drives.as_ref(), &job.folder, None).short(Need::Download, needed)
        {
            self.update(id, |job| {
                job.state = TorrentState::Failed;
                job.error = error;
            });
            return;
        }
        let only = picks::only(job.file_count, &job.skip);
        if let Err(e) = self.port().start(id, &job.magnet, &job.folder, seeding, only.as_deref()).await {
            self.update(id, |job| {
                job.verifying = false;
                if !seeding {
                    job.state = TorrentState::Failed;
                }
                job.error = e.to_string();
            });
            return;
        }
        self.watch();
    }

    /// Reads the running downloads' state every torrent poll while any runs, and checks the
    /// VPN every VPN poll while one runs or waits for it, or a plugin waits for it, with the
    /// setting on.
    pub fn watch(&self) {
        if std::mem::replace(&mut self.state().watching, true) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let clock = this.inner.ports.clock.clone();
            let polls = this.inner.polls;
            let mut checked = clock.now();
            loop {
                let mut running = this.poll().await;
                let waiting = this.any_waiting_vpn() || this.plugin_waits_for_vpn();
                if (waiting || (running && this.vpn_only()))
                    && clock.now().saturating_duration_since(checked) >= polls.vpn
                {
                    this.check_vpn().await;
                    checked = clock.now();
                    // What it started is read on the next round.
                    running = true;
                }
                if !running && !waiting {
                    break;
                }
                clock.sleep(polls.torrents).await;
            }
            this.state().watching = false;
        });
    }

    /// Reads each running download once, runs the phase rules on what the engine says, and
    /// carries out their actions in order. `false` when none runs.
    async fn poll(&self) -> bool {
        let ids: Vec<String> = self.state().jobs.values().filter(|j| j.running()).map(|j| j.id.clone()).collect();
        let sharing = self.sharing();
        let now = self.inner.ports.clock.now();
        let mut running = false;
        for id in ids {
            let Some(stats) = self.port().stats(&id) else { continue };
            running = true;
            let Some((actions, title, finished, stuck)) = self.update(&id, |job| {
                job.download_rate = stats.download_rate;
                job.upload_rate = stats.upload_rate;
                job.peers = stats.peers;
                let start = if job.verifying {
                    TorrentStart::SeedOnly
                } else {
                    job.start.unwrap_or(job.download_start(sharing))
                };
                let (phase, actions) = phase::next(&job.phase(), &stats, start, sharing);
                // A download with files left out shows as complete once the stubs an older
                // version made are gone (`drop_stubs`), and looks for its archives then.
                if actions.contains(&Action::Finished) && job.partial() {
                    return (actions, job.title.clone(), Some(phase), false);
                }
                job.set_phase(phase);
                if actions.contains(&Action::Finished) {
                    job.hand_off.unpack = crate::archives::Unpack::of(&job.folder);
                }
                let idle = job.state == TorrentState::Downloading && !job.seeding && stats.download_rate == 0;
                job.idle_since = idle.then(|| job.idle_since.unwrap_or(now));
                let stuck =
                    job.idle_since.is_some_and(|since| now.saturating_duration_since(since) >= self.inner.polls.idle);
                (actions, job.title.clone(), None, stuck)
            }) else {
                continue;
            };
            for action in actions {
                match action {
                    Action::Unpause => {
                        if let Err(e) = self.port().unpause(&id).await {
                            tracing::warn!(error = %e, "a torrent didn't connect to seed");
                        }
                    }
                    Action::Stop => {
                        if let Err(e) = self.port().stop(&id).await {
                            tracing::warn!(error = %e, "a torrent didn't stop seeding");
                        }
                        self.update(&id, |job| job.seeding = false);
                    }
                    Action::Finished => {
                        if let Some(phase) = finished.clone() {
                            self.drop_stubs(&id, phase).await;
                        }
                        self.emit(TorrentEvent::Finished { id: id.clone(), title: title.clone() });
                    }
                    Action::Stopped => self.emit(TorrentEvent::Stopped { title: title.clone() }),
                }
            }
            if stuck {
                self.start_again(&id).await;
            }
        }
        running
    }

    /// Stops a download that went [`Polls::idle`] with no bytes arriving and starts it again, as
    /// the player's Pause and Start do. The engine tries a peer that dropped again only after a
    /// wait that grows to an hour, and skips it when the DHT or a tracker finds it again; a peer
    /// can also stay connected and send nothing. A start forgets those waits and connects to
    /// every peer they find.
    async fn start_again(&self, id: &str) {
        tracing::info!(id, "a download got no bytes for a while: starting it again");
        if let Err(e) = self.port().stop(id).await {
            tracing::warn!(error = %e, "a download that got no bytes didn't stop to start again");
            return;
        }
        let Some(job) = self.job(id) else { return };
        self.start(id, job.start.unwrap_or(job.download_start(self.sharing()))).await;
    }

    /// Runs the player's action on a download.
    async fn act(&self, id: &str, action: TorrentAction) -> CoreResult<()> {
        let job = self.job(id).ok_or_else(|| CoreError::Invalid(format!("no download {id}")))?;
        let unpacking = job.hand_off.unpack.phase == crate::archives::UnpackPhase::Unpacking;
        match action {
            TorrentAction::Start
                if matches!(
                    job.state,
                    TorrentState::Ready | TorrentState::Paused | TorrentState::Failed | TorrentState::Cancelled
                ) =>
            {
                // The VPN stopped it before it had its files: it reads them first.
                if job.state == TorrentState::Paused && job.file_count == 0 {
                    self.read_again(id).await;
                } else {
                    self.start(id, job.download_start(self.sharing())).await;
                }
            }
            TorrentAction::Pause if matches!(job.state, TorrentState::Checking | TorrentState::Downloading) => {
                self.port().stop(id).await.map_err(|e| CoreError::Io(e.to_string()))?;
                self.update(id, |job| {
                    job.state = TorrentState::Paused;
                    job.download_rate = 0;
                    job.peers = 0;
                });
            }
            // While its archives unpack, Cancel stops the unpacking.
            TorrentAction::Cancel if unpacking => {
                if let Some(cancel) = &job.hand_off.unpack.cancel {
                    cancel.store(true, std::sync::atomic::Ordering::Release);
                }
            }
            TorrentAction::Cancel if !matches!(job.state, TorrentState::Complete | TorrentState::Cancelled) => {
                self.port().stop(id).await.map_err(|e| CoreError::Io(e.to_string()))?;
                self.update(id, |job| {
                    job.state = TorrentState::Cancelled;
                    job.waiting_vpn = false;
                    job.download_rate = 0;
                    job.peers = 0;
                });
            }
            TorrentAction::Remove if !job.state.active() && !job.seeding => {
                self.port().stop(id).await.map_err(|e| CoreError::Io(e.to_string()))?;
                self.drop_kept(id).await;
                self.forget(id);
            }
            // The core refuses it first while the download's install runs.
            TorrentAction::DeleteFiles if !job.state.active() && !job.seeding && !unpacking => {
                self.port().stop(id).await.map_err(|e| CoreError::Io(e.to_string()))?;
                self.drop_kept(id).await;
                Arc::make_mut(&mut self.state().jobs).remove(id);
                self.inner.records.forget(id);
                // Only the folder Marah Launcher made for this download (`torrent-<id>`).
                let own = job.folder.file_name().is_some_and(|name| name == format!("torrent-{id}").as_str());
                if own
                    && let Err(e) = tokio::fs::remove_dir_all(&job.folder).await
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    self.emit(TorrentEvent::Problem(format!("Couldn't delete {}: {e}", job.folder.display())));
                }
                self.changed();
            }
            TorrentAction::StopSeeding if job.seeding || job.verifying => {
                self.port().stop(id).await.map_err(|e| CoreError::Io(e.to_string()))?;
                self.update(id, |job| {
                    job.seeding = false;
                    job.verifying = false;
                    job.upload_rate = 0;
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Checks or unchecks a file of a Ready download, or every file (`None`).
    fn pick(&self, id: &str, file: Option<usize>, on: bool) {
        self.update(id, |job| {
            if job.state == TorrentState::Ready {
                job.skip = picks::pick(&job.files, &job.skip, file, on);
            }
        });
    }

    /// The download sheet's Download, or Download and install (`then`): the checked files of
    /// Ready download `id` download. The core checked the game folder first.
    pub async fn begin(&self, id: &str, then: Option<InstallAfter>) -> CoreResult<()> {
        let job = self.job(id).ok_or_else(|| CoreError::Invalid(format!("no download {id}")))?;
        if job.state != TorrentState::Ready {
            return Ok(());
        }
        if picks::only(job.file_count, &job.skip).is_some_and(|only| only.is_empty()) {
            return Err(CoreError::Invalid("Choose at least one file".into()));
        }
        let sharing = self.sharing();
        self.update(id, |job| {
            job.total = picks::checked_bytes(&job.files, job.total, &job.skip);
            job.install_after = then;
        });
        self.start(id, job.download_start(sharing)).await;
        Ok(())
    }

    /// "Download and install" may start the install of download `id` now: it was chosen, it
    /// didn't start yet, and Install wasn't pressed. Marks it started, in the saved record too,
    /// so it starts once. The game folder it installs into, when it may.
    pub fn claim_install_after(&self, id: &str) -> Option<InstallAfter> {
        self.update(id, |job| {
            let after = job.install_after.as_mut().filter(|a| !a.started)?;
            if job.hand_off.install_into.is_some() {
                return None;
            }
            after.started = true;
            Some(after.clone())
        })
        .flatten()
    }

    /// A download with files left out just finished. The engine makes no file for a skipped
    /// one, but an older version did, for a download it started: those stubs go, so no
    /// installer takes them for the game's. Then it shows as `phase` (complete, and seeding
    /// when sharing is on) and looks for its archives.
    async fn drop_stubs(&self, id: &str, phase: Phase) {
        let Some(job) = self.job(id) else { return };
        for file in job.skip.iter().filter_map(|i| job.files.get(*i)) {
            let path = std::path::Path::new(&file.path);
            if !path.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
                continue;
            }
            if let Err(e) = tokio::fs::remove_file(job.folder.join(path)).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %e, file = %file.path, "a skipped file's stub didn't go");
            }
            // The folders it leaves empty go too: an empty Update folder is no update.
            for parent in path.ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()) {
                if tokio::fs::remove_dir(job.folder.join(parent)).await.is_err() {
                    break;
                }
            }
        }
        let unpack = crate::archives::Unpack::of(&job.folder);
        self.update(id, |job| {
            job.set_phase(phase);
            job.parts_kept = true;
            job.hand_off.unpack = unpack;
        });
    }

    /// The engine drops what it kept for download `id` outside its folder.
    async fn drop_kept(&self, id: &str) {
        if let Err(e) = self.port().forget(id).await {
            tracing::warn!(error = %e, torrent = %id, "the engine didn't drop what it kept for a download");
        }
    }

    /// Forgets a download: it leaves the list and the config.
    fn forget(&self, id: &str) {
        Arc::make_mut(&mut self.state().jobs).remove(id);
        self.inner.records.forget(id);
        self.changed();
    }

    /// "Keep sharing finished downloads" turned off: every download stops seeding.
    async fn stop_all_seeding(&self) {
        let seeding: Vec<String> =
            self.state().jobs.values().filter(|j| j.seeding || j.verifying).map(|j| j.id.clone()).collect();
        for id in seeding {
            if let Err(e) = self.act(&id, TorrentAction::StopSeeding).await {
                tracing::warn!(error = %e, torrent = %id, "a download didn't stop seeding");
            }
        }
    }
}
