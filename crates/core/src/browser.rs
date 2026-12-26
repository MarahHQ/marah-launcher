//! The folder browser: a sheet over everything that goes through the folders of this computer and
//! its drives. It has a purpose:
//!
//! - [`Purpose::Restore`]: "Restore from another folder". It lists folders and backups, and a
//!   backup restores ([`crate::backups`]).
//! - [`Purpose::Pick`]: pick a folder for a named host folder, such as the game folders. It lists
//!   folders only, and "Use this folder" adds the folder shown to the named folder's list.
//! - [`Purpose::BackupFolder`]: choose the backup folder. It lists folders only, and "Use this
//!   folder" makes the folder shown the backup folder.
//!
//! A pick, of either kind, can make a new folder in the folder shown ([`BrowseCmd::NewFolder`]),
//! and then shows it.
//! - [`Purpose::SystemFiles`]: pick the archive of a plugin's system files. It lists folders and
//!   archives, and an archive imports ([`crate::system_files`]).
//! - [`Purpose::Art`]: pick a picture for a Media Library card's cover or background. It lists
//!   folders and pictures, and a picture chosen ([`BrowseCmd::Choose`]) goes into the card.
//!
//! Its places are Home and its usual folders, each drive (a drive that isn't mounted mounts from
//! here, then the browser opens it), and for a restore the backup folder and the folders restores
//! came from. Its changes are [`Area::Browser`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::backup::BackupFile;
use crate::changes::{Area, Notifier};
use crate::{Core, CoreError, CoreResult};

/// Why the browser's commands do nothing.
const CLOSED: &str = "the folder browser isn't open";

/// What the browser is open for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    /// Restore a backup from a folder other than the backup folder.
    Restore,
    /// Pick a folder for the named host folder (`games`, `packages`): it is added to the folders
    /// that name means.
    Pick(String),
    /// Choose the backup folder: one folder, not a list.
    BackupFolder,
    /// Pick the archive of this plugin's system files, to import: of one of its
    /// `[[consoles]]`, or of its single `[system_files]` with `None`.
    SystemFiles(launcher_api::PluginId, Option<launcher_api::Console>),
    /// Pick a picture for the cover, or with `background` the background, of the Video
    /// Library's video or group `item`.
    Art { item: String, background: bool },
}

/// The folder browser's commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowseCmd {
    /// Opens the browser for `purpose` at `at`. With no folder, a restore opens where the last
    /// restore came from, else at the backup folder; a pick opens at the named folder's first
    /// folder that is there, else at Home.
    Open {
        #[serde(default)]
        at: Option<PathBuf>,
        purpose: Purpose,
    },
    /// Moves the open browser to this folder.
    Go(PathBuf),
    Close,
    /// Lists the hidden folders, or not.
    ShowHidden(bool),
    /// Shows only the entries whose name holds this text, in any case; all for empty text.
    Filter(String),
    /// Mounts the drive with this id, then opens it.
    Mount(String),
    /// A pick: adds the folder shown to the named folder, and closes the browser.
    Use,
    /// A file chosen: a picture for a card's art ([`Purpose::Art`]). The browser closes.
    Choose(PathBuf),
    /// A pick: makes a folder of this name in the folder shown, and opens it. A name that is
    /// empty, holds `/` or `\`, is `.` or `..`, or is there already is refused, as is a folder
    /// that can't be written; a refusal makes nothing and is a notice.
    NewFolder(String),
}

/// What a place the browser goes to is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Downloads,
    Desktop,
    Documents,
    /// The backup folder.
    Backups,
    /// A drive, such as a USB stick, mounted or not.
    Drive,
    /// A folder a restore came from.
    Recent,
}

impl PlaceKind {
    /// Its name for the theme: `home`, `downloads`, … `recent`.
    pub fn as_str(self) -> &'static str {
        match self {
            PlaceKind::Home => "home",
            PlaceKind::Downloads => "downloads",
            PlaceKind::Desktop => "desktop",
            PlaceKind::Documents => "documents",
            PlaceKind::Backups => "backups",
            PlaceKind::Drive => "drive",
            PlaceKind::Recent => "recent",
        }
    }
}

/// One place the browser goes to: Home, the backup folder, a drive, a recent folder.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowsePlace {
    pub name: String,
    /// Where it is; empty for a drive that isn't mounted.
    pub path: PathBuf,
    pub kind: PlaceKind,
    /// A drive's size, such as "32.0 GB"; a recent folder's path. Empty for the others.
    pub detail: String,
    /// A drive's id, which mounts it ([`BrowseCmd::Mount`]); `None` for the other places.
    pub drive: Option<String>,
    /// A drive the player can take out.
    pub usb: bool,
}

/// A folder, a backup or an archive in the browser's folder.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowseEntry {
    pub path: PathBuf,
    /// A backup's details; `None` for a folder or an archive.
    pub backup: Option<BackupFile>,
    /// A file's size: an archive's for a system files import, a picture's for a card's art. `None`
    /// for a folder or a backup.
    pub archive: Option<u64>,
    /// A folder's: what is in it ("2 backups", "empty", "can't be read"). Empty for a backup,
    /// and for a folder with other things but no backups.
    pub detail: String,
}

/// The folder the browser shows, and where it can go.
#[derive(Clone, Debug, PartialEq)]
pub struct Browser {
    pub purpose: Purpose,
    pub at: PathBuf,
    pub places: Vec<BrowsePlace>,
    /// The drives are being read for the places: the drives in `places` may change.
    pub places_loading: bool,
    /// Its folders (for a restore, those with backups first), then for a restore its backups
    /// newest first. Hidden folders only with `hidden`.
    pub entries: Vec<BrowseEntry>,
    /// Hidden folders are listed.
    pub hidden: bool,
    /// The text the player typed: the view shows only the entries whose name holds it, in any
    /// case. Empty for all.
    pub filter: String,
}

impl Browser {
    /// The entries the filter lets through: by the name, or by the date a backup's row shows.
    pub fn shown(&self) -> impl Iterator<Item = &BrowseEntry> {
        let filter = self.filter.to_lowercase();
        self.entries.iter().filter(move |e| {
            let holds = |text: &str| text.to_lowercase().contains(&filter);
            filter.is_empty()
                || e.path.file_name().is_some_and(|n| holds(&n.to_string_lossy()))
                || e.backup.as_ref().is_some_and(|b| holds(&crate::display::date_time_text(b.made)))
        })
    }
}

/// The browser, while it is open.
pub(crate) struct Browsing {
    state: Mutex<Option<Arc<Browser>>>,
    notifier: Notifier,
}

impl Browsing {
    pub(crate) fn new(notifier: Notifier) -> Self {
        Self { state: Mutex::new(None), notifier }
    }

    fn state(&self) -> MutexGuard<'_, Option<Arc<Browser>>> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The browser, while it is open.
    pub(crate) fn snapshot(&self) -> Option<Arc<Browser>> {
        self.state().clone()
    }

    fn set(&self, browser: Option<Browser>) {
        *self.state() = browser.map(Arc::new);
        self.notifier.changed(Area::Browser);
    }

    pub(crate) fn close(&self) {
        self.set(None);
    }

    /// Opens the browser at `at` for `purpose`, with `places` to go to. Hidden folders stay listed
    /// or not as they were; the filter is cleared.
    async fn open(&self, purpose: Purpose, at: PathBuf, places: Vec<BrowsePlace>, loading: bool) -> CoreResult<()> {
        let hidden = self.snapshot().is_some_and(|b| b.hidden);
        let (dir, listing) = (at.clone(), Listing::of(&purpose));
        let entries = blocking(move || list(&dir, hidden, listing)).await?;
        let filter = String::new();
        self.set(Some(Browser { purpose, at, places, places_loading: loading, entries, hidden, filter }));
        Ok(())
    }

    /// The places, read again, of the browser open for `purpose`. Closed or opened for another
    /// purpose in the meantime: that newer state stays.
    fn set_places(&self, purpose: &Purpose, places: Vec<BrowsePlace>) {
        let mut state = self.state();
        let Some(open) = state.as_ref().filter(|b| &b.purpose == purpose) else { return };
        let mut browser = (**open).clone();
        (browser.places, browser.places_loading) = (places, false);
        *state = Some(Arc::new(browser));
        drop(state);
        self.notifier.changed(Area::Browser);
    }

    async fn show_hidden(&self, hidden: bool) -> CoreResult<()> {
        let open = self.snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
        let (dir, listing) = (open.at.clone(), Listing::of(&open.purpose));
        let entries = blocking(move || list(&dir, hidden, listing)).await?;
        let mut state = self.state();
        // Moved or closed in the meantime: that newer state stays.
        if state.as_ref().is_some_and(|b| b.at == open.at) {
            let mut browser = (*open).clone();
            (browser.entries, browser.hidden) = (entries, hidden);
            *state = Some(Arc::new(browser));
            drop(state);
            self.notifier.changed(Area::Browser);
        }
        Ok(())
    }

    fn filter(&self, text: String) -> CoreResult<()> {
        let mut browser = (*self.snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?).clone();
        browser.filter = text;
        self.set(Some(browser));
        Ok(())
    }
}

pub(crate) async fn handle(core: &Core, command: BrowseCmd) -> CoreResult<()> {
    match command {
        BrowseCmd::Open { at, purpose } => open(core, at, purpose).await,
        // The places the browser opened with: the drives aren't read again on each move.
        BrowseCmd::Go(at) => {
            let open = core.browsing().snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
            go(core, at, open.purpose.clone(), open.places.clone(), open.places_loading).await
        }
        BrowseCmd::Close => {
            core.browsing().close();
            Ok(())
        }
        BrowseCmd::ShowHidden(hidden) => core.browsing().show_hidden(hidden).await,
        BrowseCmd::Filter(text) => core.browsing().filter(text),
        BrowseCmd::Mount(drive) => {
            let open = core.browsing().snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
            let at = crate::drives::mount(core, &drive).await?;
            // The drive is mounted now: its place has a folder.
            let places = places(core, &open.purpose).await;
            go(core, at, open.purpose.clone(), places, false).await
        }
        BrowseCmd::Use => {
            let open = core.browsing().snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
            match &open.purpose {
                Purpose::Pick(name) => crate::plugin_settings::add_folder(core, name, &open.at).await?,
                Purpose::BackupFolder => {
                    crate::backups::set_folder(core, serde_json::json!(open.at.display().to_string())).await?
                }
                Purpose::Restore | Purpose::SystemFiles(..) | Purpose::Art { .. } => {
                    return Err(CoreError::Invalid("the browser is open to pick a file, not to pick a folder".into()));
                }
            }
            core.browsing().close();
            Ok(())
        }
        BrowseCmd::Choose(file) => {
            let open = core.browsing().snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
            let Purpose::Art { item, background } = &open.purpose else {
                return Err(CoreError::Invalid("the browser is open to pick a folder, not a picture".into()));
            };
            let bytes = blocking(move || read_picture(&file)).await?;
            crate::media::set_art(core, item.clone(), *background, bytes).await?;
            core.browsing().close();
            Ok(())
        }
        BrowseCmd::NewFolder(name) => {
            let open = core.browsing().snapshot().ok_or_else(|| CoreError::Invalid(CLOSED.into()))?;
            if !matches!(open.purpose, Purpose::Pick(_) | Purpose::BackupFolder) {
                return Err(CoreError::Invalid("the browser is open to pick a file, not to pick a folder".into()));
            }
            let at = open.at.clone();
            let made = tokio::task::spawn_blocking(move || make_folder(&at, &name))
                .await
                .map_err(|e| CoreError::Invalid(e.to_string()))?;
            // A refused name is the player's to fix: the notice says why, and the dialog stays.
            match made {
                Ok(made) => go(core, made, open.purpose.clone(), open.places.clone(), open.places_loading).await,
                Err(refused) => {
                    core.notices().problem(format!("No new folder: {refused}"));
                    Ok(())
                }
            }
        }
    }
}

/// Why `name` can't be a new folder's name; `None` when it can. The name is trimmed first.
fn refuse_name(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        Some("type a name for it")
    } else if name.contains(['/', '\\', '\0']) {
        Some("a folder name can't hold / or \\")
    } else if name == "." || name == ".." {
        Some("a folder name can't be . or ..")
    } else {
        None
    }
}

/// Makes the folder `name`, trimmed, in `dir`, and gives its path. Refused, with why: a name
/// [`refuse_name`] refuses, a name that is there already, and a folder that can't be written.
/// A refusal makes nothing.
fn make_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if let Some(why) = refuse_name(name) {
        return Err(why.into());
    }
    let name = name.trim();
    let path = dir.join(name);
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(format!("{name} is here already"));
    }
    match std::fs::create_dir(&path) {
        Ok(()) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(format!("{name} is here already")),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem) => {
            Err("this folder can't be written".into())
        }
        Err(e) => Err(format!("this folder can't be written: {e}")),
    }
}

/// The most bytes of a picture file, chosen for a card's art or read to show. Editing programs
/// can put tens of MB of their own data in one.
const MAX_PICTURE: u64 = 64 * 1024 * 1024;

/// Whether `path` is a picture a card's art can be, by its extension.
fn is_picture(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(extension.as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))
}

/// The bytes of the picture chosen at `path`: refused when it isn't one, or is over
/// [`MAX_PICTURE`].
fn read_picture(path: &Path) -> std::io::Result<Vec<u8>> {
    if !is_picture(path) {
        return Err(std::io::Error::other(format!("{} is not a PNG, JPEG or WebP picture", path.display())));
    }
    read_whole(path)
}

/// All the bytes of the picture file `path`, never a part: refused when it is over
/// [`MAX_PICTURE`]. Blocking.
pub(crate) fn read_whole(path: &Path) -> std::io::Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_PICTURE {
        return Err(std::io::Error::other(format!("{} is over {} MB", path.display(), MAX_PICTURE / (1024 * 1024))));
    }
    std::fs::read(path)
}

/// Opens the browser for `purpose`, at `at` or where that purpose starts.
pub(crate) async fn open(core: &Core, at: Option<PathBuf>, purpose: Purpose) -> CoreResult<()> {
    // Which folders are there is a file system read: it runs on a blocking thread.
    let (reader, wanted) = (core.clone(), purpose.clone());
    let start = tokio::task::spawn_blocking(move || start(&reader, at, &wanted)).await;
    let start = start.map_err(|e| CoreError::Invalid(format!("no folder to start from: {e}")))??;
    // It opens at once with the drives last read, then reads them once for its places and the
    // drives a Mount finds: a slow drive read holds nothing.
    let known = places(core, &purpose).await;
    go(core, start, purpose.clone(), known, true).await?;
    crate::drives::refresh(core).await;
    let places = places(core, &purpose).await;
    core.browsing().set_places(&purpose, places);
    Ok(())
}

/// Where the browser opens for `purpose`: `at`, or where that purpose starts.
fn start(core: &Core, at: Option<PathBuf>, purpose: &Purpose) -> CoreResult<PathBuf> {
    Ok(match (at, purpose) {
        (Some(at), _) => at,
        (None, Purpose::Restore) => crate::backups::recent(core)
            .into_iter()
            .next()
            .or_else(|| crate::backups::folder(core).ok().filter(|f| f.is_dir()))
            .or_else(|| core.kernel().host().home.clone())
            .ok_or_else(|| CoreError::Invalid("no folder to start from".into()))?,
        (None, Purpose::BackupFolder) => crate::backups::folder(core)
            .ok()
            .filter(|f| f.is_dir())
            .or_else(|| core.kernel().host().home.clone())
            .or_else(|| std::env::temp_dir().ancestors().last().map(Path::to_path_buf))
            .ok_or_else(|| CoreError::Invalid("no folder to start from".into()))?,
        // The Downloads folder, where an archive usually is, or the Pictures folder, else Home.
        (None, Purpose::SystemFiles(..) | Purpose::Art { .. }) => {
            let home = core.kernel().host().home.clone();
            let usual = match purpose {
                Purpose::Art { .. } => "Pictures",
                _ => "Downloads",
            };
            home.as_ref()
                .map(|h| h.join(usual))
                .filter(|d| d.is_dir())
                .or(home)
                .or_else(|| std::env::temp_dir().ancestors().last().map(Path::to_path_buf))
                .ok_or_else(|| CoreError::Invalid("no folder to start from".into()))?
        }
        // With no home folder, the top of the system's disk: `/`, or `C:\` on Windows.
        (None, Purpose::Pick(name)) => crate::plugin_settings::folder_roots(core, name)
            .into_iter()
            .find(|p| p.is_dir())
            .or_else(|| core.kernel().host().home.clone())
            .or_else(|| std::env::temp_dir().ancestors().last().map(Path::to_path_buf))
            .ok_or_else(|| CoreError::Invalid("no folder to start from".into()))?,
    })
}

/// Opens the browser at `at` for `purpose`, with `places` to go to, still `loading` or not.
async fn go(core: &Core, at: PathBuf, purpose: Purpose, places: Vec<BrowsePlace>, loading: bool) -> CoreResult<()> {
    let folder = tokio::fs::metadata(&at).await.is_ok_and(|m| m.is_dir());
    if !at.is_absolute() || !folder {
        return Err(CoreError::Invalid(format!("{} isn't a folder", at.display())));
    }
    core.browsing().open(purpose, at, places, loading).await
}

/// Where the browser can go: Home, the Downloads, Desktop and Documents folders that are there,
/// for a restore the backup folder, each drive, then for a restore the folders restores came from
/// that no other place is. The drives are the ones last read (`Drives::known`).
/// The folders are read on a blocking thread.
async fn places(core: &Core, purpose: &Purpose) -> Vec<BrowsePlace> {
    let (core, purpose) = (core.clone(), purpose.clone());
    tokio::task::spawn_blocking(move || places_now(&core, &purpose)).await.unwrap_or_default()
}

fn places_now(core: &Core, purpose: &Purpose) -> Vec<BrowsePlace> {
    let mut out = Vec::new();
    let mut add = |name: String, path: PathBuf, kind: PlaceKind| {
        out.push(BrowsePlace { name, path, kind, detail: String::new(), drive: None, usb: false });
    };
    let home = core.kernel().host().home.clone();
    if let Some(home) = &home {
        add("Home".into(), home.clone(), PlaceKind::Home);
        for (name, kind) in
            [("Downloads", PlaceKind::Downloads), ("Desktop", PlaceKind::Desktop), ("Documents", PlaceKind::Documents)]
        {
            let path = home.join(name);
            if path.is_dir() {
                add(name.into(), path, kind);
            }
        }
    }
    let restore = *purpose == Purpose::Restore;
    if restore
        && let Ok(folder) = crate::backups::folder(core)
        && folder.is_dir()
    {
        add("Backup folder".into(), folder, PlaceKind::Backups);
    }
    for drive in core.drives().known() {
        out.push(BrowsePlace {
            name: drive.label,
            path: drive.mount.unwrap_or_default(),
            kind: PlaceKind::Drive,
            detail: drive.size.map(drive_size_text).unwrap_or_default(),
            drive: Some(drive.id),
            usb: drive.usb,
        });
    }
    if restore {
        for path in crate::backups::recent(core) {
            if out.iter().any(|p| p.path == path) {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let shown =
                crate::display::short_home(&path.display().to_string(), home.as_deref().and_then(|h| h.to_str()));
            out.push(BrowsePlace { name, path, kind: PlaceKind::Recent, detail: shown, drive: None, usb: false });
        }
    }
    out
}

/// A drive's size: `1.6 TB` from 1000 GB up, else as other sizes (`32.0 GB`).
pub(crate) fn drive_size_text(bytes: u64) -> String {
    if bytes >= 1_000_000_000_000 { format!("{:.1} TB", bytes as f64 / 1e12) } else { crate::display::size_text(bytes) }
}

/// Runs `work` off the async threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> CoreResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| CoreError::Invalid(e.to_string()))?
        .map_err(|e| CoreError::Invalid(e.to_string()))
}

/// What the browser lists besides folders.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    Folders,
    Backups,
    Archives,
    Pictures,
}

impl Listing {
    fn of(purpose: &Purpose) -> Self {
        match purpose {
            Purpose::Restore => Listing::Backups,
            Purpose::SystemFiles(..) => Listing::Archives,
            Purpose::Art { .. } => Listing::Pictures,
            Purpose::Pick(_) | Purpose::BackupFolder => Listing::Folders,
        }
    }
}

/// The folders of `dir`, each by name, then for [`Listing::Backups`] its backups newest first, or
/// for [`Listing::Archives`] its archives, or for [`Listing::Pictures`] its pictures, by name. For
/// a restore the folders that hold backups come first. Hidden folders and files only with `hidden`; other files and links are left
/// out.
fn list(dir: &Path, hidden: bool, listing: Listing) -> std::io::Result<Vec<BrowseEntry>> {
    let restore = listing == Listing::Backups;
    let mut folders = Vec::new();
    let mut backups = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)?.filter_map(Result::ok) {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name();
        if kind.is_dir() && (hidden || !name.to_string_lossy().starts_with('.')) {
            let inside = inside(&entry.path(), restore);
            folders.push((entry.path(), inside));
        } else if restore
            && kind.is_file()
            && let Some(backup) = crate::backup::backup_file(&entry.path())
        {
            backups.push((entry.path(), backup));
        } else if listing == Listing::Archives
            && kind.is_file()
            && (hidden || !name.to_string_lossy().starts_with('.'))
            && crate::system_files::is_archive(&entry.path())
        {
            files.push((entry.path(), entry.metadata().map(|m| m.len()).unwrap_or(0)));
        } else if listing == Listing::Pictures
            && kind.is_file()
            && (hidden || !name.to_string_lossy().starts_with('.'))
            && is_picture(&entry.path())
        {
            files.push((entry.path(), entry.metadata().map(|m| m.len()).unwrap_or(0)));
        }
    }
    folders.sort_by_key(|(p, inside)| {
        (!matches!(inside, Inside::Backups(_)), p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
    });
    backups.sort_by_key(|b| std::cmp::Reverse(b.1.made));
    let mut out: Vec<BrowseEntry> = folders
        .into_iter()
        .map(|(path, inside)| BrowseEntry { path, backup: None, archive: None, detail: inside.text() })
        .collect();
    out.extend(backups.into_iter().map(|(path, backup)| BrowseEntry {
        path,
        backup: Some(backup),
        archive: None,
        detail: String::new(),
    }));
    files.sort_by_key(|(p, _)| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out.extend(files.into_iter().map(|(path, bytes)| BrowseEntry {
        path,
        backup: None,
        archive: Some(bytes),
        detail: String::new(),
    }));
    Ok(out)
}

/// What is in a folder, as its row says.
enum Inside {
    Backups(usize),
    Empty,
    Other,
    Unreadable,
}

impl Inside {
    fn text(&self) -> String {
        match self {
            Inside::Backups(1) => "1 backup".into(),
            Inside::Backups(n) => format!("{n} backups"),
            Inside::Empty => "empty".into(),
            Inside::Other => String::new(),
            Inside::Unreadable => "can't be read".into(),
        }
    }
}

/// What is in `dir`, by the names of its files: no backup is opened. Backups count only for a
/// restore.
fn inside(dir: &Path, restore: bool) -> Inside {
    let Ok(read) = std::fs::read_dir(dir) else { return Inside::Unreadable };
    let (mut any, mut backups) = (false, 0);
    for entry in read.filter_map(Result::ok) {
        // A pick says only whether a folder is empty: the first entry tells.
        if !restore {
            return Inside::Other;
        }
        any = true;
        if entry.file_type().is_ok_and(|t| t.is_file())
            && entry.file_name().to_str().and_then(crate::backup::archive::kind_of).is_some()
        {
            backups += 1;
        }
    }
    match (backups, any) {
        (0, false) => Inside::Empty,
        (0, true) => Inside::Other,
        (n, _) => Inside::Backups(n),
    }
}

#[cfg(test)]
mod tests {
    use super::{make_folder, refuse_name};

    #[test]
    fn a_new_folder_s_name_is_refused_when_empty_or_a_path() {
        for name in ["", "   ", "a/b", "/", "a\\b", ".", "..", " .. "] {
            assert!(refuse_name(name).is_some(), "{name:?}");
        }
        for name in ["Games", "My games", ".hidden", "a..b", "Jeux d'été"] {
            assert_eq!(refuse_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn a_new_folder_is_made_in_the_folder_with_its_name_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let made = make_folder(dir.path(), "  New games ").unwrap();
        assert_eq!(made, dir.path().join("New games"));
        assert!(made.is_dir());
    }

    #[test]
    fn a_refused_new_folder_makes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Games")).unwrap();
        std::fs::write(dir.path().join("notes"), "x").unwrap();
        for name in ["", "a/b", "..", "Games", "notes"] {
            assert!(make_folder(dir.path(), name).is_err(), "{name:?}");
        }
        assert_eq!(make_folder(dir.path(), "Games").unwrap_err(), "Games is here already");
        let mut names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["Games", "notes"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_can_t_be_written_gets_no_new_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes anywhere: then there is nothing to test.
        if std::fs::create_dir(locked.join("probe")).is_ok() {
            return;
        }
        assert_eq!(make_folder(&locked, "New").unwrap_err(), "this folder can't be written");
        assert!(!locked.join("New").exists());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_drive_of_a_thousand_gb_or_more_says_tb() {
        assert_eq!(super::drive_size_text(1_645_500_000_000), "1.6 TB");
        assert_eq!(super::drive_size_text(32_000_000_000), "32.0 GB");
    }
}
