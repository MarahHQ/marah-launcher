//! Media mode's videos: what every `videos` plugin lists ([`launcher_api::Videos`]), the
//! Media Catalog's choices (the source its chips show, and how many cards it shows), and the
//! Media Library: the videos saved in the player's videos folders ([`crate::media_library`]).
//!
//! It follows the subsystem pattern (see [`crate::notices`]): its own lock, `snapshot`, and its
//! changes as [`Area::Media`]. The reads that ask the plugins are flows over the core:
//! [`refresh`] at the start, after a plugin's settings change, and each time a plugin says its
//! videos changed ([`watch`]). The videos folders are read again ([`rescan`]) when the Video
//! Library opens, after each change the player makes there, and every few seconds while it
//! shows ([`watch_library`]).
//!
//! Media mode is open when a Media screen is on top of the stack. The core keeps the last mode
//! in `app.media_mode`, and the first read of a run that finds videos opens Media mode again
//! when the player left it open.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use launcher_api::{Capability, JobId, PluginId, VideoSource};
use serde::{Deserialize, Serialize};

use crate::app::{Core, Route};
use crate::changes::{Area, Notifier};
use crate::downloads::Job;
use crate::media_library::{self, Root, Shelf};
use crate::preferences::Pref;
use crate::search::{Name, Other, Query, Rank};
use crate::{CoreError, CoreResult};

/// How often the videos folders are read again while the Media Library shows.
const LIBRARY_RESCAN_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// How many cards the Media Catalog shows at first, and how many more each `More` adds.
pub const VIDEO_PAGE: usize = 48;

/// One source as its plugin listed it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub plugin: PluginId,
    pub source: VideoSource,
}

/// What the player does on the Media Catalog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MediaCmd {
    /// Shows only the videos of the source with this id (a chip), or every source's.
    Filter(Option<String>),
    /// Shows [`VIDEO_PAGE`] more cards.
    More,
    /// The Media Catalog's grid has the cards `first` to `first + count` near its screen: the
    /// view holds only those of the cards shown ([`launcher_ui_api::MediaVm::video_first`]).
    Window { first: usize, count: usize },
    /// Downloads the video `video` of `plugin` into the player's videos folder.
    Download { plugin: PluginId, video: String },
    /// Plays the video `video` of `plugin` in the window now, before it is downloaded: a
    /// stream ([`crate::video_stream`]). `video` is the id the plugin lists it by
    /// ([`launcher_api::Video::id`]); the player shows its title. It starts where the player
    /// last stopped watching its stream. Refused when the video can't be downloaded. The window
    /// reports on it as on any video: `Progress`, `Ended` and `Stop` name it by the id
    /// `VideoPlaying` gives it.
    Stream { plugin: PluginId, video: String },
    /// The Media Library shows every card, the favorites, or the groups.
    Show(LibraryShow),
    /// Marks the Media Library's video or group `item` a favorite, or not.
    Favorite { item: String, on: bool },
    /// Gives `item` a new title, in its card only.
    SetTitle { item: String, title: String },
    /// Moves the video `video` into the group `group`, or with `None` out of its group.
    MoveToGroup { video: String, group: Option<String> },
    /// Makes a new group, and moves `video` into it.
    NewGroup { title: String, video: Option<String> },
    /// Moves a group's videos out of it, then takes the group away.
    DeleteGroup(String),
    /// Deletes a group's videos from the disk, then takes the group away. Refused while one of
    /// them plays.
    DeleteGroupWithVideos(String),
    /// Deletes a video from the disk: its file, its card and the card's pictures. Refused
    /// while it plays.
    DeleteVideo(String),
    /// Plays the video `item` in the window, from where the player stopped watching it.
    Play(String),
    /// Plays the video `item` in the window from its start.
    PlayFromStart(String),
    /// Opens the video `item` with the system's player: the app can't play it in the window.
    Open(String),
    /// The window plays `item` at `seconds` of `duration`. A card keeps the place as it goes; a
    /// loose file keeps it only in memory, as its first card moves it ([`crate::media_library`]).
    Progress { item: String, seconds: f64, duration: f64 },
    /// The window played `item` to its end: the next video of its group plays.
    Ended(String),
    /// The window closed `item` at `seconds`, or with `None` where it last said.
    Stop { item: String, seconds: Option<f64> },
    /// The search text of the Media Catalog or the Media Library.
    Search { page: MediaPage, text: String },
    /// How a Media page is sorted. The Media Catalog has no Recently watched.
    Sort { page: MediaPage, sort: MediaSort },
    /// Shows only the videos of one quality, by its name ("4K", "Full HD"), or every quality.
    Quality { page: MediaPage, quality: Option<String> },
    /// The player searched for this: it goes first among the last searches of Media mode. A
    /// theme sends it when a search is done, not at each key.
    RememberSearch(String),
    /// Forgets the last searches of Media mode.
    ForgetSearches,
}

/// One of Media mode's two pages, for the commands they share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaPage {
    Catalog,
    Library,
}

/// How a Media page is sorted. Its text, for a theme, is its name in lower case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaSort {
    /// A to Z.
    #[default]
    Title,
    /// Newest posted first; in the Media Library a video with no date counts from when its
    /// file came into the folder.
    Newest,
    /// Last watched first. The Media Library's only.
    Watched,
    /// Longest first.
    Length,
    /// Largest first.
    Size,
}

impl MediaSort {
    /// Its name, as a theme reads and sends it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Newest => "newest",
            Self::Watched => "watched",
            Self::Length => "length",
            Self::Size => "size",
        }
    }
}

/// The qualities, best first, as [`crate::display::quality_text`] names them: the order of
/// the quality chips.
const QUALITIES: [&str; 5] = ["4K", "2K", "Full HD", "HD", "SD"];

/// A Media page's search, sort and quality. The core keeps them while it runs, as it keeps
/// the games' ([`crate::grid_query::GridQuery`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Find {
    pub query: String,
    pub sort: MediaSort,
    pub quality: Option<String>,
}

impl Find {
    fn sorted(sort: MediaSort) -> Self {
        Self { query: String::new(), sort, quality: None }
    }
}

/// How many seconds a video plays before its place is kept.
const KEEP_AFTER: f64 = 5.0;
/// A stop in a video's last seconds, or past this share of it, counts as watched to the end.
const WATCHED_LAST: f64 = 15.0;
const WATCHED_SHARE: f64 = 0.95;

/// The video the window plays. The host opens `file`, or the address in `stream`, each time
/// `serial` changes.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoPlaying {
    /// The Media Library's id of the video, or for a stream `stream:<plugin>:<video>`.
    pub id: String,
    /// The video's file; empty for a stream.
    pub file: PathBuf,
    /// The address on this computer the video streams from, when it isn't downloaded. It holds
    /// a token: keep it out of logs and the view.
    pub stream: Option<String>,
    /// The plugin, the video and the source link of a stream: for its place, and its download.
    streamed: Option<Streamed>,
    pub title: String,
    /// The second to start at.
    pub start: f64,
    /// One more for each play.
    pub serial: i32,
    /// Where the window last said it is, and the length it found.
    at: Option<f64>,
    duration: Option<f64>,
}

/// The video a stream plays: the video `video` of `plugin`, whose post is at `link`.
#[derive(Clone, Debug, PartialEq)]
struct Streamed {
    plugin: PluginId,
    video: String,
    link: String,
}

/// What the Media Library shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LibraryShow {
    /// The groups, then the videos in no group.
    #[default]
    All,
    /// The favorite groups and videos, those in a group too.
    Favorites,
    /// The groups.
    Groups,
    /// "Continue watching": the videos stopped part way, those in a group too.
    Continue,
}

impl LibraryShow {
    fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Favorites => "favorites",
            Self::Groups => "groups",
            Self::Continue => "continue",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Favorites => "Favorites",
            Self::Groups => "Groups",
            Self::Continue => "Continue watching",
        }
    }
}

/// The videos, read whole.
#[derive(Clone, Debug, Default)]
pub(crate) struct MediaSnapshot {
    /// Every source, by plugin, in the plugins' order and each plugin's own.
    pub sources: Arc<Vec<Listed>>,
    /// The source the Media Catalog shows, or `None` for every source.
    pub filter: Option<String>,
    /// How many cards the Media Catalog shows.
    pub shown: usize,
    /// The cards near the grid's screen, as its theme last said: (first, count). `None`
    /// before it says: the view holds every card shown.
    pub window: Option<(usize, usize)>,
    /// Some plugin was read: before, the Media Catalog is loading.
    pub read: bool,
    /// The source links of the videos saved in the videos folders.
    pub saved: Arc<BTreeSet<String>>,
    /// What the videos folders hold.
    pub shelf: Arc<Shelf>,
    /// The videos folders were read: before, the Media Library is loading.
    pub shelf_read: bool,
    /// What the Media Library shows.
    pub show: LibraryShow,
    /// The Media Catalog's search, sort and quality: newest first.
    pub catalog_find: Find,
    /// The Media Library's: by title.
    pub library_find: Find,
    /// The source links of the videos downloading now.
    pub downloading: BTreeSet<String>,
    /// The download job of each video downloading now, by its source link.
    pub jobs: BTreeMap<String, JobId>,
    /// The folders of the downloads whose card isn't written yet: the Media Library leaves
    /// them out.
    pub writing: BTreeSet<PathBuf>,
    /// The video the window plays.
    pub playing: Option<VideoPlaying>,
    /// The serial of the last play.
    pub plays: i32,
    /// The posters kept for the Media Catalog's titles, by [`crate::media_art::title_key`]:
    /// the id each is kept by ([`crate::media_cover::TitleArt`]).
    pub title_art: Arc<BTreeMap<String, String>>,
    /// The `videos` plugins' Media Catalog buttons and badges (`media.action`), by plugin.
    pub buttons: Arc<Vec<(PluginId, Vec<launcher_api::SlotItem>)>>,
    /// How many times the Media Catalog's search went through the videos: shared by the
    /// subsystem and each snapshot ([`crate::CoreTimings::media_searches`]).
    pub searches: Arc<std::sync::atomic::AtomicU64>,
    /// What the Media Catalog's search found.
    pub found: Arc<Found>,
}

impl MediaSnapshot {
    /// Media mode can open: a `videos` plugin lists at least one source, or a video is saved.
    pub fn available(&self) -> bool {
        !self.sources.is_empty() || !self.shelf.is_empty()
    }

    /// The search, sort and quality of `page`. A change of the Media Catalog's shows its first
    /// cards again, as a new search of the games does.
    fn find(&mut self, page: MediaPage) -> &mut Find {
        match page {
            MediaPage::Catalog => {
                self.first_cards();
                &mut self.catalog_find
            }
            MediaPage::Library => &mut self.library_find,
        }
    }

    /// The Media Catalog shows its first page of cards again. The grid's window goes with the
    /// cards it was on, until the grid says its new one.
    fn first_cards(&mut self) {
        self.shown = VIDEO_PAGE;
        self.window = None;
    }
}

struct State {
    snapshot: MediaSnapshot,
    /// The server of the video that streams: it stops when the video playing changes.
    stream: Option<crate::video_stream::Stream>,
    /// The video downloads of this run, by `<plugin>:<video>`: a stream of the same video reads
    /// them first.
    on_disk: HashMap<String, Arc<crate::video_stream::OnDisk>>,
    /// The card folders of the videos whose download ended this run, by `<plugin>:<video>`:
    /// a stream of the same video keeps its place there.
    cards: HashMap<String, PathBuf>,
    /// This run already put Media mode back, or found no reason to.
    restored: bool,
}

/// The videos. Cheap to clone; every clone is the same subsystem.
#[derive(Clone)]
pub(crate) struct MediaSubsystem {
    inner: Arc<Shared>,
}

struct Shared {
    notifier: Notifier,
    state: Mutex<State>,
    /// The window's reports of the video it plays go one at a time: see [`report`].
    reports: tokio::sync::Mutex<()>,
    /// The reads of the videos folders go one at a time: see [`rescan`].
    rescans: tokio::sync::Mutex<()>,
    /// The asks for the plugins' sources go one at a time: see [`refresh`].
    source_reads: tokio::sync::Mutex<()>,
    /// The asks for the plugins' buttons go one at a time: see [`refresh_buttons`].
    button_reads: tokio::sync::Mutex<()>,
    /// The lookups of the cards' art.
    art: Mutex<crate::media_art::Work>,
}

impl MediaSubsystem {
    pub fn new(notifier: Notifier) -> Self {
        let snapshot = MediaSnapshot {
            shown: VIDEO_PAGE,
            catalog_find: Find::sorted(MediaSort::Newest),
            library_find: Find::sorted(MediaSort::Title),
            ..MediaSnapshot::default()
        };
        Self {
            inner: Arc::new(Shared {
                notifier,
                state: Mutex::new(State {
                    snapshot,
                    stream: None,
                    on_disk: HashMap::new(),
                    cards: HashMap::new(),
                    restored: false,
                }),
                reports: tokio::sync::Mutex::new(()),
                rescans: tokio::sync::Mutex::new(()),
                source_reads: tokio::sync::Mutex::new(()),
                button_reads: tokio::sync::Mutex::new(()),
                art: Mutex::default(),
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        self.state().snapshot.clone()
    }

    /// The lookups of the cards' art.
    pub fn art_work(&self) -> MutexGuard<'_, crate::media_art::Work> {
        self.inner.art.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps what the plugins listed. A filter on a source that is gone is cleared.
    fn set_sources(&self, mut sources: Vec<Listed>) {
        // Titles show without the dots of a file name ([`crate::display::video_title`]): the
        // cards, the Media Hub, the search and the downloads all read them from here.
        for video in sources.iter_mut().flat_map(|l| &mut l.source.videos) {
            video.title = crate::display::video_title(&video.title);
        }
        {
            let mut state = self.state();
            let snapshot = &mut state.snapshot;
            if snapshot.filter.as_ref().is_some_and(|f| !sources.iter().any(|l| &l.source.id == f)) {
                snapshot.filter = None;
            }
            snapshot.sources = Arc::new(sources);
            snapshot.read = true;
        }
        self.refind();
        self.inner.notifier.changed(Area::Media);
    }

    /// Keeps the `videos` plugins' Media Catalog buttons. Says so only when they changed.
    fn set_buttons(&self, buttons: Vec<(PluginId, Vec<launcher_api::SlotItem>)>) {
        {
            let mut state = self.state();
            if *state.snapshot.buttons == buttons {
                return;
            }
            state.snapshot.buttons = Arc::new(buttons);
        }
        self.inner.notifier.changed(Area::Media);
    }

    /// Keeps what the videos folders hold, and the source links of their videos. Says so only
    /// when it changed, and then returns `true`.
    fn set_shelf(&self, shelf: Shelf) -> bool {
        {
            let mut state = self.state();
            let snapshot = &mut state.snapshot;
            if snapshot.shelf_read && *snapshot.shelf == shelf {
                return false;
            }
            snapshot.saved = Arc::new(shelf.links());
            snapshot.shelf = Arc::new(shelf);
            snapshot.shelf_read = true;
        }
        self.inner.notifier.changed(Area::Media);
        true
    }

    /// Notes that the video of `link` starts to download. `false` when it is saved or
    /// downloading already.
    pub fn start_download(&self, link: &str) -> bool {
        let started = {
            let mut state = self.state();
            let snapshot = &mut state.snapshot;
            !snapshot.saved.contains(link) && snapshot.downloading.insert(link.to_owned())
        };
        if started {
            self.inner.notifier.changed(Area::Media);
        }
        started
    }

    /// Notes the job that downloads the video of `link`, for how far it is.
    pub fn note_job(&self, link: &str, job: JobId) {
        self.state().snapshot.jobs.insert(link.to_owned(), job);
        self.inner.notifier.changed(Area::Media);
    }

    /// Keeps the download of the video `key` (`<plugin>:<video>`), for a stream of it.
    pub fn keep_on_disk(&self, key: String, on_disk: Arc<crate::video_stream::OnDisk>) {
        self.state().on_disk.insert(key, on_disk);
    }

    /// Lets go of the download of the video `key`: it ended without its file.
    pub fn forget_on_disk(&self, key: &str) {
        self.state().on_disk.remove(key);
    }

    /// Finds the download of the video `key` at each call, for its stream. It holds the
    /// subsystem weakly: the stream lives in it.
    pub fn on_disk_finder(&self, key: String) -> crate::video_stream::Local {
        let shared = Arc::downgrade(&self.inner);
        Arc::new(move || {
            let shared = shared.upgrade()?;
            let state = shared.state.lock().unwrap_or_else(|p| p.into_inner());
            state.on_disk.get(&key).cloned()
        })
    }

    /// The card folder of the video `key`, once its download ended this run.
    fn card_of(&self, key: &str) -> Option<PathBuf> {
        self.state().cards.get(key).cloned()
    }

    /// Notes that a download goes into the folder `dir`: the Media Library leaves it out until
    /// [`end_download`](Self::end_download).
    pub fn hold_folder(&self, dir: PathBuf) {
        self.state().snapshot.writing.insert(dir);
    }

    /// Notes that the video of `link` stopped downloading into `dir`: `saved` when its card is
    /// written.
    pub fn end_download(&self, link: &str, dir: Option<&std::path::Path>, saved: bool) {
        {
            let mut state = self.state();
            let snapshot = &mut state.snapshot;
            snapshot.downloading.remove(link);
            snapshot.jobs.remove(link);
            if let Some(dir) = dir {
                snapshot.writing.remove(dir);
            }
            if saved {
                Arc::make_mut(&mut snapshot.saved).insert(link.to_owned());
            }
        }
        self.inner.notifier.changed(Area::Media);
    }

    /// The choices of what the Media Catalog and the Media Library show.
    fn choose(&self, change: impl FnOnce(&mut MediaSnapshot)) {
        change(&mut self.state().snapshot);
        self.refind();
        self.inner.notifier.changed(Area::Media);
    }

    /// The Media Catalog forgets its search, and shows its first cards again: the player left
    /// it for another part of the app.
    pub(crate) fn clear_catalog_search(&self) {
        if !self.state().snapshot.catalog_find.query.is_empty() {
            self.choose(|s| s.find(MediaPage::Catalog).query.clear());
        }
    }

    /// Keeps the grid's window. Says so only when it changed: the grid says it each time its
    /// rows on screen change.
    fn set_window(&self, first: usize, count: usize) {
        {
            let mut state = self.state();
            if state.snapshot.window == Some((first, count)) {
                return;
            }
            state.snapshot.window = Some((first, count));
        }
        self.inner.notifier.changed(Area::Media);
    }

    /// Searches the Media Catalog again when its sources, chip, search, sort or quality changed
    /// ([`Found`]). The search runs outside the lock, so a render doesn't wait for it, and is
    /// kept only when nothing it answers changed since.
    fn refind(&self) {
        let (sources, filter, find, searches) = {
            let state = self.state();
            let s = &state.snapshot;
            if s.found.answers(s) {
                return;
            }
            (s.sources.clone(), s.filter.clone(), s.catalog_find.clone(), s.searches.clone())
        };
        searches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let found = Found::new(&sources, filter.as_ref(), &find);
        let mut state = self.state();
        let s = &mut state.snapshot;
        if found.answers_to(&s.sources, s.filter.as_ref(), &s.catalog_find) {
            s.found = Arc::new(found);
        }
    }

    /// The video the window plays.
    pub fn playing(&self) -> Option<VideoPlaying> {
        self.state().snapshot.playing.clone()
    }

    /// Plays `item` of `file` from `start`, as a new play.
    fn play(&self, item: &media_library::Item, file: PathBuf, start: f64) {
        self.start_play(item.id.clone(), file, item.title(), start, None);
    }

    /// Plays the video `video` of `plugin`, whose post is at `link`, from `start` through
    /// `stream`, as a new play.
    pub fn play_stream(
        &self,
        plugin: &PluginId,
        video: &str,
        link: &str,
        title: &str,
        start: f64,
        stream: crate::video_stream::Stream,
    ) {
        let id = format!("stream:{plugin}:{video}");
        let streamed = Streamed { plugin: plugin.clone(), video: video.to_owned(), link: link.to_owned() };
        self.start_play(id, PathBuf::new(), title.to_owned(), start, Some((streamed, stream)));
    }

    /// Makes the video playing a new one. The server of a stream before stops.
    fn start_play(
        &self,
        id: String,
        file: PathBuf,
        title: String,
        start: f64,
        stream: Option<(Streamed, crate::video_stream::Stream)>,
    ) {
        let before = {
            let mut state = self.state();
            let (url, streamed, server) = match stream {
                Some((streamed, server)) => (Some(server.url().to_owned()), Some(streamed), Some(server)),
                None => (None, None, None),
            };
            let snapshot = &mut state.snapshot;
            snapshot.plays += 1;
            snapshot.playing = Some(VideoPlaying {
                id,
                file,
                stream: url,
                streamed,
                title,
                start,
                serial: snapshot.plays,
                at: None,
                duration: None,
            });
            std::mem::replace(&mut state.stream, server)
        };
        drop(before);
        self.inner.notifier.changed(Area::Media);
    }

    /// Notes where the window plays `item`. `false` when it isn't the video playing: the
    /// report came late.
    fn played_to(&self, item: &str, seconds: f64, duration: Option<f64>) -> bool {
        let mut state = self.state();
        let Some(playing) = state.snapshot.playing.as_mut().filter(|p| p.id == item) else { return false };
        playing.at = Some(seconds);
        playing.duration = duration.or(playing.duration);
        true
    }

    /// Ends the play of `item`, and returns it; `None` when another video plays, or none.
    /// `say`: the view changes now; else the caller plays the next video, or says so.
    fn stop(&self, item: &str, say: bool) -> Option<VideoPlaying> {
        let stopped = {
            let mut state = self.state();
            let playing = &mut state.snapshot.playing;
            if playing.as_ref().is_none_or(|p| p.id != item) {
                return None;
            }
            let stopped = playing.take();
            // Its server stops: the player let go of the address.
            state.stream = None;
            stopped
        };
        if say {
            self.inner.notifier.changed(Area::Media);
        }
        stopped
    }

    /// Keeps the posters the titles found, which the cards show. Says so only when they
    /// changed.
    pub fn set_title_art(&self, posters: BTreeMap<String, String>) {
        {
            let mut state = self.state();
            if *state.snapshot.title_art == posters {
                return;
            }
            state.snapshot.title_art = Arc::new(posters);
        }
        self.inner.notifier.changed(Area::Media);
    }

    /// `true` once per run: the first time it is asked.
    fn restore_once(&self) -> bool {
        !std::mem::replace(&mut self.state().restored, true)
    }
}

/// What the player does on Media mode's pages. A download is a flow of its own: see
/// [`crate::video_downloads`].
pub(crate) async fn handle(core: &Core, command: MediaCmd) -> CoreResult<()> {
    let videos = core.media();
    let shelf = videos.snapshot().shelf;
    let change = match command {
        MediaCmd::Filter(filter) => {
            videos.choose(|s| {
                s.filter = filter;
                s.first_cards();
            });
            return Ok(());
        }
        MediaCmd::Window { first, count } => {
            videos.set_window(first, count);
            return Ok(());
        }
        MediaCmd::More => {
            videos.choose(|s| s.shown += VIDEO_PAGE);
            return Ok(());
        }
        MediaCmd::Show(show) => {
            videos.choose(|s| s.show = show);
            return Ok(());
        }
        MediaCmd::Search { page, text } => {
            videos.choose(|s| s.find(page).query = text);
            return Ok(());
        }
        MediaCmd::Sort { page: MediaPage::Catalog, sort: MediaSort::Watched } => {
            return Err(CoreError::Invalid("the Media Catalog has no watched time to sort by".into()));
        }
        MediaCmd::Sort { page, sort } => {
            videos.choose(|s| s.find(page).sort = sort);
            return Ok(());
        }
        MediaCmd::Quality { page, quality } => {
            videos.choose(|s| s.find(page).quality = quality);
            return Ok(());
        }
        MediaCmd::RememberSearch(text) => return core.preferences().remember_in(Pref::MediaSearches, &text),
        MediaCmd::ForgetSearches => return core.preferences().forget_in(Pref::MediaSearches),
        MediaCmd::Download { plugin, video } => return crate::video_downloads::download(core, &plugin, &video).await,
        MediaCmd::Stream { plugin, video } => return crate::video_stream::play(core, &plugin, &video).await,
        MediaCmd::Play(item) => return play(core, &shelf, &item, true),
        MediaCmd::PlayFromStart(item) => return play(core, &shelf, &item, false),
        MediaCmd::Open(item) => {
            let file = media_library::file_of(&shelf, &item)?;
            return core.ports().opener.open_path(&file).map_err(CoreError::Invalid);
        }
        MediaCmd::Progress { .. } | MediaCmd::Stop { .. } | MediaCmd::Ended(_) => return report(core, command).await,
        MediaCmd::Favorite { item, on } => blocking(move || media_library::favorite(&shelf, &item, on)).await,
        MediaCmd::SetTitle { item, title } => blocking(move || media_library::set_title(&shelf, &item, &title)).await,
        MediaCmd::MoveToGroup { video, group } => {
            blocking(move || media_library::move_to(&shelf, &video, group.as_deref())).await
        }
        MediaCmd::NewGroup { title, video } => {
            blocking(move || media_library::new_group(&shelf, &title, video.as_deref())).await
        }
        MediaCmd::DeleteGroup(group) => blocking(move || media_library::delete_group(&shelf, &group)).await,
        MediaCmd::DeleteGroupWithVideos(group) => {
            if videos.playing().is_some_and(|p| shelf.members(&group).any(|v| v.id == p.id)) {
                return Err(CoreError::Invalid("Close the video before you delete its group".into()));
            }
            let title = shelf.group(&group).map(|g| crate::display::part(&g.title())).unwrap_or_default();
            let deleted = blocking(move || media_library::delete_group_with_videos(&shelf, &group)).await;
            if deleted.is_ok() {
                core.notices().info(format!("Deleted {title} and its videos"));
            }
            deleted
        }
        MediaCmd::DeleteVideo(video) => {
            if videos.playing().is_some_and(|p| p.id == video) {
                return Err(CoreError::Invalid("Close the video before you delete it".into()));
            }
            let title = shelf.item(&video).map(|v| crate::display::part(&v.title())).unwrap_or_default();
            let deleted = blocking(move || media_library::delete_video(&shelf, &video)).await;
            if deleted.is_ok() {
                core.notices().info(format!("Deleted {title}"));
            }
            deleted
        }
    };
    // What changed on disk shows, the part that did when a step failed too.
    rescan(core).await;
    change
}

/// What the window says of the video it plays: how far it got, that it closed, or that it
/// reached the end. The reports go one at a time, each on the shelf the one before left: a
/// late `Progress` can't write over a `Stop`'s place.
async fn report(core: &Core, command: MediaCmd) -> CoreResult<()> {
    let videos = core.media();
    let _one = videos.inner.reports.lock().await;
    let item = match &command {
        MediaCmd::Progress { item, .. } | MediaCmd::Stop { item, .. } | MediaCmd::Ended(item) => item,
        _ => return Ok(()),
    };
    if let Some(streamed) = videos.playing().filter(|p| &p.id == item).and_then(|p| p.streamed) {
        report_stream(core, command, &streamed).await;
        return Ok(());
    }
    let shelf = videos.snapshot().shelf;
    // When it was watched, for Recently watched.
    let now = core.ports().clock.unix_secs();
    // A loose file moves into a folder of its own when its first card is written.
    let loose = |item: &str| shelf.item(item).is_none_or(|i| i.place == media_library::Place::Loose);
    match command {
        MediaCmd::Progress { item, seconds, duration } => {
            let duration = (duration.is_finite() && duration > 0.0).then_some(duration);
            // A loose file is open in the window: it moves only once the window lets it go.
            if !videos.played_to(&item, seconds, duration) || loose(&item) {
                return Ok(());
            }
            let place = resume_point(seconds, duration);
            blocking(move || media_library::keep_place(&shelf, &item, place, duration, now)).await
        }
        MediaCmd::Stop { item, seconds } => {
            let Some(stopped) = videos.stop(&item, true) else { return Ok(()) };
            let Some(at) = seconds.or(stopped.at) else { return Ok(()) };
            let (place, duration) = (resume_point(at, stopped.duration), stopped.duration);
            if place.is_none() && loose(&item) {
                return Ok(());
            }
            let kept = blocking(move || media_library::keep_place(&shelf, &item, place, duration, now)).await;
            rescan(core).await;
            kept
        }
        MediaCmd::Ended(item) => {
            // The overlay stays until the next video plays, or the view says none does.
            let Some(stopped) = videos.stop(&item, false) else { return Ok(()) };
            let next = next_in_group(&shelf, &item).map(|n| n.id.clone());
            let kept = if loose(&item) {
                Ok(())
            } else {
                let (shelf, duration) = (shelf.clone(), stopped.duration);
                blocking(move || media_library::keep_place(&shelf, &item, None, duration, now)).await
            };
            rescan(core).await;
            let played = match &next {
                Some(next) => play(core, &videos.snapshot().shelf, next, true),
                None => Ok(()),
            };
            if next.is_none() || played.is_err() {
                videos.inner.notifier.changed(Area::Media);
            }
            kept.and(played)
        }
        _ => Ok(()),
    }
}

/// What the window says of a video that streams: its place is kept in the core's config, as
/// it has no card. Once its download ended, the place goes to its new card.
async fn report_stream(core: &Core, command: MediaCmd, streamed: &Streamed) {
    let videos = core.media();
    match command {
        MediaCmd::Progress { item, seconds, duration } => {
            let duration = (duration.is_finite() && duration > 0.0).then_some(duration);
            if videos.played_to(&item, seconds, duration) {
                keep_stream_place(core, streamed, resume_point(seconds, duration), duration, false).await;
            }
        }
        MediaCmd::Stop { item, seconds } => {
            let Some(stopped) = videos.stop(&item, true) else { return };
            if let Some(at) = seconds.or(stopped.at) {
                let place = resume_point(at, stopped.duration);
                keep_stream_place(core, streamed, place, stopped.duration, true).await;
            }
        }
        MediaCmd::Ended(item) => {
            // A stream has no group: nothing plays next.
            if let Some(stopped) = videos.stop(&item, true) {
                keep_stream_place(core, streamed, None, stopped.duration, true).await;
            }
        }
        _ => {}
    }
}

/// Keeps the place of the stream of `streamed`, or with `None` forgets it: in the core's
/// config, or on its card once its download ended. `stopped`: the window let the video go, so
/// the Media Library reads the card again.
async fn keep_stream_place(core: &Core, streamed: &Streamed, place: Option<f64>, duration: Option<f64>, stopped: bool) {
    let key = crate::video_stream::place_key(&streamed.plugin, &streamed.video);
    let Some(dir) = core.media().card_of(&key) else {
        crate::video_stream::keep_place(core, &streamed.plugin, &streamed.video, place);
        return;
    };
    if let Err(e) = blocking(move || media_library::keep_place_in(&dir, place, duration)).await {
        tracing::warn!(error = %e, "could not keep a streamed video's place on its card");
    }
    if stopped {
        rescan(core).await;
    }
}

/// The download of the video `video` of `plugin` ended, with its card in `dir`. The place
/// where the player stopped its stream moves to the card, and the stream's place is
/// forgotten. A stream of it that still plays keeps its place on the card from now on.
pub(crate) async fn stream_saved(core: &Core, plugin: &PluginId, video: &str, dir: PathBuf) {
    let videos = core.media();
    // A report of the stream can't come between the move and the note.
    let _one = videos.inner.reports.lock().await;
    let key = crate::video_stream::place_key(plugin, video);
    videos.state().cards.insert(key, dir.clone());
    let Some(place) = crate::video_stream::place(core, plugin, video) else { return };
    match blocking(move || media_library::keep_place_in(&dir, Some(place), None)).await {
        Ok(()) => crate::video_stream::keep_place(core, plugin, video, None),
        Err(e) => tracing::warn!(error = %e, "could not move a streamed video's place to its card"),
    }
}

/// Plays the video `item` in the window: from where the player stopped when `resume`, else
/// from its start.
fn play(core: &Core, shelf: &Shelf, item: &str, resume: bool) -> CoreResult<()> {
    let found = shelf.item(item).ok_or_else(|| CoreError::Invalid(format!("the Media Library has no {item}")))?;
    let file = media_library::file_of(shelf, item)?;
    let start = if resume { found.card.position.unwrap_or(0.0) } else { 0.0 };
    core.media().play(found, file, start);
    Ok(())
}

/// The place to keep for a stop at `seconds` of `duration`: none in the first seconds, and
/// none at the end, as the video was watched.
fn resume_point(seconds: f64, duration: Option<f64>) -> Option<f64> {
    if !seconds.is_finite() || seconds < KEEP_AFTER {
        return None;
    }
    let watched = duration.is_some_and(|d| d - seconds < WATCHED_LAST || seconds >= d * WATCHED_SHARE);
    (!watched).then_some(seconds)
}

/// The video after `item` in its group, in the order the group's page shows them.
fn next_in_group<'a>(shelf: &'a Shelf, item: &str) -> Option<&'a media_library::Item> {
    let group = shelf.item(item)?.group.as_deref()?;
    let mut members: Vec<&media_library::Item> = shelf.members(group).collect();
    by_title(&mut members);
    let at = members.iter().position(|m| m.id == item)?;
    members.get(at + 1).copied()
}

/// Sorts `items` by title, as the Media Library shows them.
fn by_title(items: &mut [&media_library::Item]) {
    items.sort_by_cached_key(|i| (i.title().to_lowercase(), i.id.clone()));
}

/// Makes the picture `bytes` the cover, or with `background` the background, of the Video
/// Library's video or group `item`.
pub(crate) async fn set_art(core: &Core, item: String, background: bool, bytes: Vec<u8>) -> CoreResult<()> {
    let shelf = core.media().snapshot().shelf;
    let kind = if background { crate::game_file::ArtKind::Background } else { crate::game_file::ArtKind::Cover };
    let done = blocking(move || media_library::set_art(&shelf, &item, kind, bytes)).await;
    rescan(core).await;
    done
}

/// Runs a change of the videos folders on a blocking thread.
pub(crate) async fn blocking(work: impl FnOnce() -> CoreResult<()> + Send + 'static) -> CoreResult<()> {
    tokio::task::spawn_blocking(work).await.map_err(|e| CoreError::Io(e.to_string()))?
}

/// The items that answer `search`, each with how well: near spellings only when nothing
/// matches as typed, as the games' grids search ([`crate::search::score`]).
fn searched<T: Copy>(items: Vec<T>, search: &Query, score: impl Fn(T, bool) -> Option<Rank>) -> Vec<(T, Rank)> {
    if search.is_empty() {
        return items.into_iter().map(|i| (i, Rank::default())).collect();
    }
    let found: Vec<(T, Rank)> = items.iter().filter_map(|&i| score(i, false).map(|r| (i, r))).collect();
    if !found.is_empty() {
        return found;
    }
    items.into_iter().filter_map(|i| score(i, true).map(|r| (i, r))).collect()
}

/// How well a title and its other words (a source, a caption) answer `search`.
fn score_of(search: &Query, title: &str, other: &[&str], near: bool) -> Option<Rank> {
    let name = Name::of(title);
    crate::search::score(search, &[&*name], &Other::new(other.iter().copied()), &Vec::<String>::new, near)
}

/// The quality chips of `cards`: All, then each quality a card has (`has`), best first, with
/// how many cards it shows. The quality chosen stays with none, so the player can turn it off.
/// No chips when no card's quality is known.
fn quality_chips<T: Copy>(
    cards: &[T],
    has: impl Fn(T, &str) -> bool,
    chosen: Option<&str>,
) -> Vec<launcher_ui_api::FilterVm> {
    use launcher_ui_api::FilterVm;
    let mut chips = vec![FilterVm { id: String::new(), label: "All".into(), count: cards.len(), on: chosen.is_none() }];
    for quality in QUALITIES {
        let count = cards.iter().filter(|c| has(**c, quality)).count();
        if count > 0 || chosen == Some(quality) {
            chips.push(FilterVm { id: quality.into(), label: quality.into(), count, on: chosen == Some(quality) });
        }
    }
    if chips.len() > 1 { chips } else { Vec::new() }
}

/// The titles of the best matches of `query`, the first `cards`, for a theme's row of them;
/// none with no search.
fn best_matches(query: &str, titles: impl Iterator<Item = String>) -> Vec<String> {
    if crate::search::fold(query).trim().is_empty() {
        return Vec::new();
    }
    titles.take(crate::BEST_MATCHES).collect()
}

/// What the Media Catalog's search found, and what it answers: the sources, the source chip
/// and the search, sort and quality. The subsystem finds it again when one of them changes
/// ([`MediaSubsystem::refind`]), so a render only reads it: a player's channels list thousands
/// of videos, and a render runs on every screen.
#[derive(Debug, Default)]
pub(crate) struct Found {
    sources: Arc<Vec<Listed>>,
    filter: Option<String>,
    find: Find,
    /// The videos found, as (source, video) places, in the order the cards show them.
    pub videos: Vec<(usize, usize)>,
    /// The quality chips of the videos the search found.
    pub qualities: Vec<launcher_ui_api::FilterVm>,
    /// The titles of the best matches, for a theme's row of them.
    pub matches: Vec<String>,
}

impl Found {
    /// Searches every video of `sources` that the chip `filter` shows, newest first, then
    /// keeps those of the quality chosen, in the order `find` sorts them. A search ranks the
    /// videos: the best matches first, and the sort orders the ones that match as well.
    fn new(sources: &Arc<Vec<Listed>>, filter: Option<&String>, find: &Find) -> Self {
        let video = |(l, v): (usize, usize)| &sources[l].source.videos[v];
        // Newest first across the sources; a video listed by two sources once.
        let mut shown: Vec<(usize, usize)> = newest_first(sources)
            .iter()
            .copied()
            .filter(|&(l, _)| filter.is_none_or(|f| f == &sources[l].source.id))
            .collect();
        shown.dedup_by(|a, b| sources[a.0].plugin == sources[b.0].plugin && video(*a).id == video(*b).id);
        // The search, then the quality, over every video the source chip shows: not only the
        // cards shown so far.
        let search = Query::new(&find.query);
        let found = searched(shown, &search, |at, near| {
            let v = video(at);
            score_of(&search, &v.title, &[&sources[at.0].source.title, &v.via, &v.caption], near)
        });
        let quality = |v: &launcher_api::Video| crate::display::quality_text(v.width, v.height);
        let qualities = quality_chips(&found, |(at, _), q| quality(video(at)) == q, find.quality.as_deref());
        let mut shown: Vec<_> = found
            .into_iter()
            .filter(|(at, _)| find.quality.as_deref().is_none_or(|q| quality(video(*at)) == q))
            .collect();
        match find.sort {
            MediaSort::Title => shown.sort_by_cached_key(|(at, _)| video(*at).title.to_lowercase()),
            MediaSort::Length => shown.sort_by_key(|(at, _)| std::cmp::Reverse(video(*at).seconds)),
            MediaSort::Size => shown.sort_by_key(|(at, _)| std::cmp::Reverse(video(*at).size)),
            // Newest is the order they are in; the Media Catalog has no watched time.
            MediaSort::Newest | MediaSort::Watched => {}
        }
        if !search.is_empty() {
            shown.sort_by_key(|(_, rank)| std::cmp::Reverse(*rank));
        }
        let matches = best_matches(&find.query, shown.iter().map(|(at, _)| video(*at).title.clone()));
        Self {
            sources: sources.clone(),
            filter: filter.cloned(),
            find: find.clone(),
            videos: shown.into_iter().map(|(at, _)| at).collect(),
            qualities,
            matches,
        }
    }

    /// It answers what the snapshot `s` shows.
    fn answers(&self, s: &MediaSnapshot) -> bool {
        self.answers_to(&s.sources, s.filter.as_ref(), &s.catalog_find)
    }

    fn answers_to(&self, sources: &Arc<Vec<Listed>>, filter: Option<&String>, find: &Find) -> bool {
        Arc::ptr_eq(&self.sources, sources) && self.filter.as_ref() == filter && &self.find == find
    }
}

/// The view model of Media mode's pages. `route`: the screen on top, for the group the Video
/// Library shows. `recent`: the player's last searches of Media mode. `downloads`: the download
/// jobs, for how far a stream's download is.
pub(crate) fn vm(s: &MediaSnapshot, route: &Route, recent: Vec<String>, downloads: &[Job]) -> launcher_ui_api::MediaVm {
    use launcher_ui_api::{MediaVm, VideoSourceVm};
    let sources = s
        .sources
        .iter()
        .map(|l| VideoSourceVm {
            id: l.source.id.clone(),
            title: if l.source.title.is_empty() { l.source.id.clone() } else { l.source.title.clone() },
            count: l.source.videos.len() as i32,
            problem: l.source.problem.clone().unwrap_or_default(),
            loading: l.source.updated.is_none() && l.source.problem.is_none(),
        })
        .collect();
    // What the search found: kept by the subsystem for these sources and choices, and found
    // here only for a snapshot made some other way.
    let found = if s.found.answers(s) {
        s.found.clone()
    } else {
        s.searches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Arc::new(Found::new(&s.sources, s.filter.as_ref(), &s.catalog_find))
    };
    let find = &s.catalog_find;
    let total = found.videos.len();
    // The cards shown, and of them only those of the grid's window.
    let shown = total.min(s.shown);
    let (first, end) =
        s.window.map_or((0, shown), |(first, count)| (first.min(shown), first.saturating_add(count).min(shown)));
    let cards = found.videos[first..end]
        .iter()
        .map(|&(l, v)| video_card(s, &s.sources[l], &s.sources[l].source.videos[v]))
        .collect();
    MediaVm {
        media_available: s.available(),
        video_loaded: s.read,
        video_sources: sources,
        video_filter: s.filter.clone().unwrap_or_default(),
        video_chip: s
            .filter
            .as_ref()
            .and_then(|f| s.sources.iter().position(|l| &l.source.id == f))
            .map_or(0, |at| at as i32 + 1),
        video_cards: cards,
        video_total: total as i32,
        video_first: first as i32,
        video_shown: shown as i32,
        video_more: total > s.shown,
        video_query: find.query.clone(),
        video_sort: find.sort.as_str().into(),
        video_qualities: found.qualities.clone(),
        video_matches: found.matches.clone(),
        media_actions: buttons(s, launcher_ui_api::SlotKind::Action),
        media_status: buttons(s, launcher_ui_api::SlotKind::Badge),
        media_recent: recent,
        ..library_vm(s, route, downloads)
    }
}

/// Every video of `sources` as (source, video) places, newest first, and by id when two have
/// the same date. A view sorts thousands of videos, and the sources change only when a plugin
/// lists them again, so the order is kept for the last sources. The kept sources stay until
/// others come, so their address can't be another list's.
fn newest_first(sources: &Arc<Vec<Listed>>) -> Arc<Vec<(usize, usize)>> {
    type Kept = (Arc<Vec<Listed>>, Arc<Vec<(usize, usize)>>);
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    if let Some((kept, order)) = KEPT.lock().unwrap_or_else(|p| p.into_inner()).as_ref()
        && Arc::ptr_eq(kept, sources)
    {
        return order.clone();
    }
    let video = |&(l, v): &(usize, usize)| &sources[l].source.videos[v];
    let mut order: Vec<(usize, usize)> = sources
        .iter()
        .enumerate()
        .flat_map(|(l, listed)| (0..listed.source.videos.len()).map(move |v| (l, v)))
        .collect();
    order.sort_by(|a, b| {
        let (a, b) = (video(a), video(b));
        b.posted.cmp(&a.posted).then_with(|| a.id.cmp(&b.id))
    });
    let order = Arc::new(order);
    *KEPT.lock().unwrap_or_else(|p| p.into_inner()) = Some((sources.clone(), order.clone()));
    order
}

/// The `videos` plugins' Media Catalog buttons (`media.action`) of the kind `kind`: their
/// buttons, or their badges, which say what the buttons did.
fn buttons(s: &MediaSnapshot, kind: launcher_ui_api::SlotKind) -> Vec<launcher_ui_api::SlotVm> {
    let all = s.buttons.iter();
    all.flat_map(|(plugin, items)| crate::view::slot_vms(plugin, launcher_api::SlotId::MediaAction, items.clone()))
        .filter(|s| s.kind == kind)
        .collect()
}

/// The Media Catalog's card of the video `v`, which `l` lists.
pub(crate) fn video_card(s: &MediaSnapshot, l: &Listed, v: &launcher_api::Video) -> launcher_ui_api::VideoCardVm {
    launcher_ui_api::VideoCardVm {
        id: v.id.clone(),
        plugin: l.plugin.to_string(),
        title: v.title.clone(),
        title_rtl: crate::display::rtl(&v.title),
        caption: v.caption.clone(),
        source: if l.source.title.is_empty() { l.source.id.clone() } else { l.source.title.clone() },
        via: v.via.clone(),
        posted: crate::display::date_text(v.posted.get(..10).unwrap_or(&v.posted)),
        length: v.seconds.map(crate::display::clock_text).unwrap_or_default(),
        size: v.size.map(crate::display::size_text).unwrap_or_default(),
        quality: crate::display::quality_text(v.width, v.height).into(),
        thumbnail: cover(s, l, v),
        link: v.link.clone(),
        downloadable: v.downloadable,
        saved: s.saved.contains(&v.link),
        downloading: s.downloading.contains(&v.link),
    }
}

/// A Media Library item's facts for the sorts: a group's are its videos', the newest or the
/// last watched of them, and their lengths and sizes added up.
struct Facts {
    /// When it was posted, else when its file came into the folder: "2026-01-02T10:00:00".
    newest: Option<String>,
    watched: Option<u64>,
    seconds: Option<u64>,
    size: Option<u64>,
}

impl Facts {
    fn of(shelf: &Shelf, item: &media_library::Item) -> Self {
        if item.card.kind != crate::media_file::Kind::Group {
            let posted = item.card.posted.get(..19).filter(|p| !p.is_empty()).map(str::to_owned);
            let added = item.modified.map(|secs| {
                let (y, m, d, hh, mm, ss) = crate::display::utc(secs);
                format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
            });
            return Self {
                newest: posted.or(added),
                watched: item.card.watched,
                seconds: item.card.seconds,
                size: item.size,
            };
        }
        let members: Vec<Self> = shelf.members(&item.id).map(|m| Self::of(shelf, m)).collect();
        let sum = |f: fn(&Self) -> Option<u64>| members.iter().filter_map(f).reduce(|a, b| a + b);
        Self {
            newest: members.iter().filter_map(|m| m.newest.clone()).max(),
            watched: members.iter().filter_map(|m| m.watched).max(),
            seconds: sum(|m| m.seconds),
            size: sum(|m| m.size),
        }
    }
}

/// Sorts the Media Library's `items` by `sort`, the largest or the latest first; those it
/// knows nothing of last, each by title.
fn sort_items(shelf: &Shelf, items: &mut [(&media_library::Item, Rank)], sort: MediaSort) {
    items.sort_by_cached_key(|(i, _)| (i.title().to_lowercase(), i.id.clone()));
    let facts = |i: &media_library::Item| Facts::of(shelf, i);
    match sort {
        MediaSort::Title => {}
        MediaSort::Newest => items.sort_by_cached_key(|(i, _)| std::cmp::Reverse(facts(i).newest)),
        MediaSort::Watched => items.sort_by_cached_key(|(i, _)| std::cmp::Reverse(facts(i).watched)),
        MediaSort::Length => items.sort_by_cached_key(|(i, _)| std::cmp::Reverse(facts(i).seconds)),
        MediaSort::Size => items.sort_by_cached_key(|(i, _)| std::cmp::Reverse(facts(i).size)),
    }
}

/// The Media Library's part of the view model: in a group, its videos; else what `show`
/// picks. Then the search, the quality and the sort: groups first, unless a search ranks them.
fn library_vm(s: &MediaSnapshot, route: &Route, downloads: &[Job]) -> launcher_ui_api::MediaVm {
    use launcher_ui_api::{FilterVm, LibraryGroupVm, MediaVm};
    use media_library::Item;
    let shelf = &s.shelf;
    let group = match route {
        Route::MediaGroup(id) => shelf.group(id),
        _ => None,
    };
    let find = &s.library_find;
    let mut search = Query::new(&find.query);
    // A search at the top finds the videos in a group too. A group the search found by its
    // title shows all its videos.
    let everywhere = !search.is_empty();
    if group.is_some_and(|g| score_of(&search, &g.title(), &[], true).is_some()) {
        search = Query::new("");
    }
    let favorite_groups = || shelf.groups.iter().filter(|g| g.card.favorite);
    let favorite_videos = || shelf.videos.iter().filter(|v| v.card.favorite);
    let loose = || shelf.videos.iter().filter(|v| v.group.is_none());
    let stopped = || shelf.videos.iter().filter(|v| v.card.position.is_some());
    let items: Vec<&Item> = match (group, s.show) {
        (Some(group), _) => shelf.members(&group.id).collect(),
        (None, LibraryShow::All) if everywhere => shelf.groups.iter().chain(&shelf.videos).collect(),
        (None, LibraryShow::All) => shelf.groups.iter().chain(loose()).collect(),
        (None, LibraryShow::Favorites) => favorite_groups().chain(favorite_videos()).collect(),
        (None, LibraryShow::Groups) => shelf.groups.iter().collect(),
        (None, LibraryShow::Continue) => stopped().collect(),
    };
    let found = searched(items, &search, |item, near| {
        let detail = item.card.source.as_ref().map(|s| s.channel.as_str()).unwrap_or_default();
        score_of(&search, &item.title(), &[detail, &item.card.description], near)
    });
    // A video's quality; a group has each quality of its videos.
    let quality = |item: &Item| crate::display::quality_text(item.card.width, item.card.height);
    let has = |item: &Item, q: &str| match item.card.kind {
        crate::media_file::Kind::Group => shelf.members(&item.id).any(|m| quality(m) == q),
        _ => quality(item) == q,
    };
    let qualities = quality_chips(&found, |(item, _), q| has(item, q), find.quality.as_deref());
    let mut shown: Vec<(&Item, Rank)> =
        found.into_iter().filter(|(item, _)| find.quality.as_deref().is_none_or(|q| has(item, q))).collect();
    sort_items(shelf, &mut shown, find.sort);
    if search.is_empty() {
        shown.sort_by_key(|(item, _)| item.card.kind != crate::media_file::Kind::Group);
    } else {
        shown.sort_by_key(|(_, rank)| std::cmp::Reverse(*rank));
    }
    // The chips of what the Library shows, each with its cards. Continue watching only while a
    // video is stopped part way, or while it is on.
    let shows = [LibraryShow::All, LibraryShow::Continue, LibraryShow::Favorites, LibraryShow::Groups]
        .into_iter()
        .map(|show| {
            let count = match show {
                LibraryShow::All => shelf.groups.len() + loose().count(),
                LibraryShow::Continue => stopped().count(),
                LibraryShow::Favorites => favorite_groups().count() + favorite_videos().count(),
                LibraryShow::Groups => shelf.groups.len(),
            };
            FilterVm { id: show.as_str().into(), label: show.label().into(), count, on: s.show == show }
        })
        .filter(|chip| chip.id != LibraryShow::Continue.as_str() || chip.count > 0 || chip.on)
        .collect();
    let card = |item: &Item| library_card(shelf, item);
    let mut all_groups: Vec<&Item> = shelf.groups.iter().collect();
    by_title(&mut all_groups);
    MediaVm {
        library_loaded: s.shelf_read,
        library_filter: s.show.as_str().into(),
        library_shows: shows,
        library_group: group.map(|g| g.title()).unwrap_or_default(),
        library_group_id: group.map(|g| g.id.clone()).unwrap_or_default(),
        library_groups: all_groups
            .into_iter()
            .map(|g| LibraryGroupVm {
                id: g.id.clone(),
                title: g.title(),
                count: i32::try_from(shelf.members(&g.id).count()).unwrap_or(i32::MAX),
            })
            .collect(),
        library_query: find.query.clone(),
        library_sort: find.sort.as_str().into(),
        library_qualities: qualities,
        library_matches: best_matches(&find.query, shown.iter().map(|(item, _)| item.title())),
        library_cards: shown.into_iter().map(|(item, _)| card(item)).collect(),
        video_playing: s
            .playing
            .as_ref()
            .map(|p| {
                let (save, progress) = save_state(s, p.streamed.as_ref(), downloads);
                launcher_ui_api::VideoPlayingVm {
                    id: p.id.clone(),
                    // A stream's address holds its token: it stays in the core.
                    file: p.file.to_string_lossy().into_owned(),
                    title: p.title.clone(),
                    start: p.start,
                    serial: p.serial,
                    next: next_in_group(shelf, &p.id).map(|n| n.title()).unwrap_or_default(),
                    plugin: p.streamed.as_ref().map(|st| st.plugin.to_string()).unwrap_or_default(),
                    video: p.streamed.as_ref().map(|st| st.video.clone()).unwrap_or_default(),
                    save: save.into(),
                    progress,
                }
            })
            .unwrap_or_default(),
        ..MediaVm::default()
    }
}

/// Where the download of a stream is: "" for a video of the Media Library, else `download`,
/// `saving` or `saved`; and how far it is, 0 to 1, while it saves.
fn save_state(s: &MediaSnapshot, streamed: Option<&Streamed>, downloads: &[Job]) -> (&'static str, f32) {
    let Some(streamed) = streamed else { return ("", 0.0) };
    if s.saved.contains(&streamed.link) {
        return ("saved", 1.0);
    }
    if !s.downloading.contains(&streamed.link) {
        return ("download", 0.0);
    }
    let job = s.jobs.get(&streamed.link).and_then(|id| downloads.iter().find(|j| j.id == *id));
    let progress = job.and_then(|j| j.total.filter(|t| *t > 0).map(|t| (j.received as f32 / t as f32).min(1.0)));
    ("saving", progress.unwrap_or(0.0))
}

/// The Media Library's card of `item`, a video or a group.
pub(crate) fn library_card(shelf: &Shelf, item: &media_library::Item) -> launcher_ui_api::LibraryCardVm {
    launcher_ui_api::LibraryCardVm {
        id: item.id.clone(),
        kind: if item.card.kind == crate::media_file::Kind::Group { "group" } else { "video" }.into(),
        title_rtl: crate::display::rtl(&item.title()),
        title: item.title(),
        detail: item.card.source.as_ref().map(|s| s.channel.clone()).unwrap_or_default(),
        length: item.card.seconds.map(crate::display::clock_text).unwrap_or_default(),
        size: match item.card.kind {
            crate::media_file::Kind::Group => shelf.members(&item.id).filter_map(|m| m.size).reduce(|a, b| a + b),
            _ => item.size,
        }
        .map(crate::display::size_text)
        .unwrap_or_default(),
        quality: crate::display::quality_text(item.card.width, item.card.height).into(),
        cover: item.card.art.cover.as_deref().and_then(|art| art_ref(shelf, item, art)),
        background: item.card.art.background.as_deref().and_then(|art| art_ref(shelf, item, art)),
        favorite: item.card.favorite,
        group: item.group.clone().unwrap_or_default(),
        count: shelf.members(&item.id).count() as i32,
        progress: match (item.card.position, item.card.seconds) {
            (Some(at), Some(length)) if length > 0 => (at / length as f64).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        },
        resume: item.card.position.map(|at| crate::display::clock_text(at as u64)).unwrap_or_default(),
    }
}

/// A picture `art` of `item`'s card, read through the grant of its videos folder.
fn art_ref(shelf: &Shelf, item: &media_library::Item, art: &str) -> Option<launcher_ui_api::ImageRef> {
    let root = shelf.roots.get(item.root)?;
    let folder = item.path.strip_prefix(&root.path).ok()?;
    let mut parts: Vec<String> = folder.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    parts.push(art.to_owned());
    let path = launcher_api::RelPath::new(parts.join("/")).ok()?;
    Some(launcher_ui_api::ImageRef::Folder {
        plugin: root.plugin.clone(),
        path: launcher_api::HostPath::new(launcher_api::VIDEOS_FOLDER, root.index, path),
    })
}

/// The picture of the Media Catalog's card of `v`, which `l` lists: the poster its source
/// posted with it, else the poster its title found (its series' or its film's). A frame of the
/// video never shows: it is often black, an ad or a menu screen. `None`: the theme's cover.
pub(crate) fn cover(s: &MediaSnapshot, l: &Listed, v: &launcher_api::Video) -> Option<launcher_ui_api::ImageRef> {
    use launcher_ui_api::ImageRef;
    if v.poster {
        if v.serves_thumbnail {
            return Some(ImageRef::VideoPoster { plugin: l.plugin.clone(), id: v.id.clone() });
        }
        if let Some(url) = &v.thumbnail {
            return Some(ImageRef::Url { plugin: l.plugin.clone(), url: url.clone() });
        }
    }
    let wanted = crate::media_art::catalog_wanted(&l.source, v)?;
    let id = s.title_art.get(&crate::media_art::title_key(&wanted))?;
    Some(ImageRef::TitleArt { id: id.clone() })
}

/// Whether `route` is a Media mode screen.
pub fn is_media(route: &Route) -> bool {
    matches!(route, Route::MediaCatalog | Route::MediaLibrary | Route::MediaGroup(_) | Route::MediaHub(_))
}

/// Asks every `videos` plugin for its sources. Then, the first time this run finds some, opens
/// Media mode when the player left it open; and when none is left, closes Media mode's
/// screens. The asks go one at a time, as the reads of [`rescan`] do: two at once could end out
/// of order, and the older answer would be kept.
pub(crate) async fn refresh(core: &Core) {
    {
        let _one = core.media().inner.source_reads.lock().await;
        let kernel = core.kernel();
        let mut listed = Vec::new();
        for (plugin, provided) in core.providers(Capability::Videos).await {
            let Some(videos) = provided.videos else { continue };
            match kernel.guard(&plugin, "videos.sources", videos.sources()).await {
                Ok(sources) => {
                    listed.extend(sources.into_iter().map(|source| Listed { plugin: plugin.clone(), source }))
                }
                Err(e) => tracing::warn!(plugin = %plugin, "could not list the videos: {e}"),
            }
        }
        core.media().set_sources(listed);
    }
    refresh_buttons(core).await;
    crate::media_art::wake(core);
    rescan(core).await;
    if !core.media().snapshot().available() {
        core.move_stack(|stack| stack.close_where(is_media));
        core.changed(Area::Navigation);
    } else if core.media().restore_once()
        && core.preferences().get(Pref::MediaMode) == serde_json::Value::Bool(true)
        && !core.state().stack.can_go_back()
    {
        crate::navigation::open(core, Route::MediaCatalog);
    }
}

/// Asks every `videos` plugin for its Media Catalog buttons and badges (`media.action`), such
/// as a refresh of its sources and what that refresh does. The asks go one at a time: a badge
/// asked for before the plugin's state changed must not come back after the one asked for since.
pub(crate) async fn refresh_buttons(core: &Core) {
    let _one = core.media().inner.button_reads.lock().await;
    let kernel = core.kernel();
    let request = launcher_api::SlotRequest { slot: launcher_api::SlotId::MediaAction, game: None };
    let mut buttons = Vec::new();
    for (plugin, provided) in core.providers(Capability::Videos).await {
        let Some(slots) = provided.slots else { continue };
        match kernel.guard(&plugin, "slots.items", slots.items(&request)).await {
            Ok(items) => buttons.push((plugin, items)),
            Err(e) => tracing::warn!(plugin = %plugin, "could not read the Media Catalog's buttons: {e}"),
        }
    }
    core.media().set_buttons(buttons);
}

/// The player's videos folders: the folders of each `videos` plugin's `videos` grant
/// ([`launcher_api::VIDEOS_FOLDER`]), each once.
pub(crate) async fn video_roots(core: &Core) -> Vec<PathBuf> {
    library_roots(core).await.into_iter().map(|r| r.path).collect()
}

/// The videos folders, each once, with the plugin whose grant names it.
async fn library_roots(core: &Core) -> Vec<Root> {
    let kernel = core.kernel();
    let mut roots: Vec<Root> = Vec::new();
    for (plugin, _) in core.providers(Capability::Videos).await {
        let Some(folders) = kernel.host_folders(&plugin) else { continue };
        let Ok((found, _)) = folders.roots_of(launcher_api::VIDEOS_FOLDER) else { continue };
        for (index, path) in found.into_iter().enumerate() {
            if !roots.iter().any(|r| r.path == path) {
                roots.push(Root { plugin: plugin.clone(), index: index as u32, path });
            }
        }
    }
    roots
}

/// Reads the videos folders again. A group the player is in that is gone closes, and Media
/// mode closes when it has nothing left to show. A change wakes the lookups of art
/// ([`crate::media_art`]). The reads go one at a time, each started after the one before ended:
/// two at once could end out of order, and a read that started before a download wrote its card
/// would then put back a shelf without that video.
pub(crate) async fn rescan(core: &Core) {
    let _one = core.media().inner.rescans.lock().await;
    let roots = library_roots(core).await;
    let mut skip = crate::video_downloads::pending_dirs(core);
    skip.extend(core.media().snapshot().writing);
    let shelf = tokio::task::spawn_blocking(move || media_library::scan(roots, &skip)).await.unwrap_or_default();
    let gone = |route: &Route| matches!(route, Route::MediaGroup(id) if shelf.group(id).is_none());
    if core.state().stack.any(gone) {
        core.move_stack(|stack| stack.close_where(gone));
        core.changed(Area::Navigation);
    }
    crate::media_hub::follow(core, &core.media().snapshot(), &shelf);
    if core.media().set_shelf(shelf) {
        crate::media_art::wake(core);
    }
    if !core.media().snapshot().available() && core.state().stack.any(is_media) {
        core.move_stack(|stack| stack.close_where(is_media));
        core.changed(Area::Navigation);
    }
}

/// Reads the videos folders again every few seconds while the Media Library shows, also under a
/// side sheet, so a video the player adds or takes away there shows.
pub(crate) fn watch_library(core: &Core) {
    use futures::StreamExt;
    let weak = Arc::downgrade(&core.inner);
    let mut ticks = core.ports().clock.interval(LIBRARY_RESCAN_EVERY);
    tokio::spawn(async move {
        while ticks.next().await.is_some() {
            let Some(inner) = weak.upgrade() else { return };
            let core = Core { inner };
            if matches!(
                core.state().stack.base(),
                Route::MediaLibrary | Route::MediaGroup(_) | Route::MediaHub(crate::media_hub::HubVideo::Library(_))
            ) {
                rescan(&core).await;
            }
        }
    });
}

/// Reads the videos again each time a `videos` plugin says they changed
/// ([`launcher_api::VIDEOS_CHANGED`]).
pub(crate) fn watch(core: &Core) {
    use futures::StreamExt;
    let weak = Arc::downgrade(&core.inner);
    let mut events = core.events();
    tokio::spawn(async move {
        while let Some(event) = events.next().await {
            let launcher_api::Event::Custom { topic, .. } = event else { continue };
            if topic != launcher_api::VIDEOS_CHANGED {
                continue;
            }
            let Some(inner) = weak.upgrade() else { return };
            let core = Core { inner };
            tokio::spawn(async move { refresh(&core).await });
        }
    });
}

/// Keeps Media mode as the player left it: on when a Media screen fills the window, also under
/// a side sheet.
pub(crate) fn note_mode(core: &Core) {
    let media = is_media(core.state().stack.base());
    if core.preferences().get(Pref::MediaMode) != serde_json::Value::Bool(media) {
        // A preference the core sets: a failure to save it changes only the next start.
        if let Err(e) = core.preferences().save(Pref::MediaMode, serde_json::Value::Bool(media)) {
            tracing::warn!("could not keep the mode: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_ui_api::ImageRef;

    #[test]
    fn a_card_shows_its_poster_then_its_title_s_poster_and_never_a_frame() {
        use launcher_api::{Video, VideoSource};
        let plugin: PluginId = "telegram-channels".parse().unwrap();
        let video = |id: &str, title: &str| Video {
            id: id.into(),
            title: title.into(),
            serves_thumbnail: true,
            ..Video::default()
        };
        let source = VideoSource { id: "conan".into(), title: "Conan".into(), ..VideoSource::default() };
        let listed = Listed { plugin: plugin.clone(), source };
        let s = MediaSnapshot {
            title_art: Arc::new(BTreeMap::from([
                ("المحقق كونان||series".to_owned(), "tvmaze-5429".to_owned()),
                ("cars 1||film".to_owned(), "wikidata-Q182153".to_owned()),
            ])),
            ..MediaSnapshot::default()
        };
        let cover = |v: &Video| video_card(&s, &listed, v).thumbnail;

        let poster = Video { poster: true, ..video("conan/1", "المحقق.كونان.29.:.الملاك") };
        assert_eq!(cover(&poster), Some(ImageRef::VideoPoster { plugin: plugin.clone(), id: "conan/1".into() }));
        let episode = video("conan/2", "المحقق.كونان.29.:.الملاك");
        let series = Some(ImageRef::TitleArt { id: "tvmaze-5429".into() });
        assert_eq!(cover(&episode), series, "the series' poster over a frame");
        let film = Some(ImageRef::TitleArt { id: "wikidata-Q182153".into() });
        assert_eq!(cover(&video("conan/3", "Cars 1 بدون ترجمة")), film, "the film's poster");
        assert_eq!(cover(&video("conan/4", "A film")), None, "a frame never: the theme's cover");
        let web = Video {
            serves_thumbnail: false,
            thumbnail: Some("https://cdn.example/p.jpg".into()),
            poster: true,
            ..video("conan/5", "A film")
        };
        assert_eq!(
            cover(&web),
            Some(ImageRef::Url { plugin, url: "https://cdn.example/p.jpg".into() }),
            "a web poster"
        );
    }
}
