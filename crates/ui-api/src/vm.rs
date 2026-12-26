//! Headless view models. The core builds them from app state; themes bind to them.
//!
//! They hold display-ready data only (text, numbers, flags, image references), so a theme
//! needs no logic beyond layout to show them.
//!
//! Their `serde` form is the theme contract: the UI host turns [`AppView`] into the `Vm`
//! properties of `types.slint`, each field kebab-cased (`can_go_back` is `can-go-back`). A
//! field the contract doesn't have is `#[serde(skip)]`: the core's tests read it. The
//! [`mark`]ed fields take a form of their own there, such as an image.

use launcher_api::{ActionStyle, ConfigScope, PluginId, RelPath, SlotId, Tone};
use serde::{Deserialize, Serialize};

/// The screens every theme can show. The Classic theme has all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenId {
    /// Home: the player's games and their systems.
    Home,
    /// The Library's grid of the player's games, with its search, filters and sort.
    Library,
    GameDetail,
    /// Catalog and Search.
    Catalog,
    Downloads,
    Settings,
    /// The emulator plugins, to open one.
    Emulators,
    /// The theme plugins, to open one.
    Themes,
    /// One plugin: on or off, its emulator builds, its settings and folders.
    Plugin,
    /// One game's own settings, from its emulator.
    GameSettings,
    /// Media mode: the videos the `videos` plugins list, to download.
    MediaCatalog,
    /// Media mode: the videos saved in the videos folders, and one group of them.
    MediaLibrary,
    /// Media mode: the Media Hub, the page of one video of the Media Library or the Media Catalog.
    MediaHub,
}

impl ScreenId {
    pub const ALL: [ScreenId; 13] = [
        Self::Home,
        Self::Library,
        Self::GameDetail,
        Self::Catalog,
        Self::Downloads,
        Self::Settings,
        Self::Emulators,
        Self::Themes,
        Self::Plugin,
        Self::GameSettings,
        Self::MediaCatalog,
        Self::MediaLibrary,
        Self::MediaHub,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Library => "library",
            Self::GameDetail => "game-detail",
            Self::Catalog => "catalog",
            Self::Downloads => "downloads",
            Self::Settings => "settings",
            Self::Emulators => "emulators",
            Self::Themes => "themes",
            Self::Plugin => "plugin",
            Self::GameSettings => "game-settings",
            Self::MediaCatalog => "media-catalog",
            Self::MediaLibrary => "media-library",
            Self::MediaHub => "media-hub",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.as_str() == s)
    }
}

/// An image a theme shows. The UI host turns it into pixels.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageRef {
    /// Fetched within the plugin's network allowlist.
    Url { plugin: PluginId, url: String },
    /// A file in a plugin's `assets` folder.
    PluginAsset { plugin: PluginId, path: RelPath },
    /// A file in a host folder, read with the plugin's folder grants.
    Folder { plugin: PluginId, path: launcher_api::HostPath },
    /// The poster that a `videos` plugin hands out for its video `id` (`Video::poster`): a
    /// picture the source posted with the video, not a frame of it.
    VideoPoster { plugin: PluginId, id: String },
    /// The poster a Media Catalog card's title found, as the core keeps it: a series' from
    /// TVmaze or a film's from Wikipedia. `id` names it, such as `tvmaze-5429`.
    TitleArt { id: String },
    /// The shown theme's own picture for a system (`[theme.systems.<SYSTEM>]`). The UI host
    /// decodes it with the theme and puts it in place of the emulator plugin's; the core has
    /// no bytes for it.
    Theme { system: String, picture: SystemPicture },
}

/// One of a system's two pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemPicture {
    Icon,
    Cover,
}

/// One slot item, ready to show. `label` is `<plugin-id>:<item-id>`: themes set it as the
/// rendered item's accessible label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotVm {
    pub slot: SlotId,
    pub plugin: PluginId,
    pub id: String,
    pub label: String,
    pub kind: SlotKind,
    pub text: String,
    /// Badges: the text for small places, such as a card. The same as `text` when the plugin
    /// gives none.
    pub short: String,
    pub tone: Tone,
    pub style: ActionStyle,
    #[serde(serialize_with = "mark::thumb")]
    pub icon: Option<ImageRef>,
    pub rows: Vec<RowVm>,
    /// For actions: what the UI sends back when the player picks it.
    pub action: Option<String>,
    /// As JSON text, "" for none: the theme passes it back unchanged.
    #[serde(serialize_with = "mark::json_text")]
    pub args: serde_json::Value,
    /// For settings panels; as JSON text, "" for none.
    #[serde(serialize_with = "mark::json_text")]
    pub scope: Option<ConfigScope>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Badge,
    Action,
    Section,
    /// Only the plugin's page shows it, after the build: [`PluginPageVm::blocks`].
    Block,
    SettingsPanel,
    /// Only the plugin's page shows it, as its popup: [`PluginPageVm::dialog`].
    Dialog,
}

/// A row of a section or a block. A section's rows have a label and a value only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RowVm {
    pub label: String,
    pub value: String,
    /// A line under the label.
    pub hint: String,
    pub tone: Tone,
    /// From 0 to 1, or -1 for no bar.
    pub progress: f32,
    /// A button: what the UI sends back when the player picks it. "" for a row that only shows.
    pub action: String,
    /// As JSON text, "" for none: the theme passes it back unchanged.
    #[serde(serialize_with = "mark::json_text")]
    pub args: serde_json::Value,
    /// "on" or "off" for a switch, "" for none.
    pub switch: String,
    /// Whether picking the row opens an editor, and the typed line goes back as the action's
    /// args (a JSON string).
    pub input: bool,
    /// A button's place among the buttons of the page's blocks, from 0; -1 for a row that only
    /// shows. The page's focus moves through them after its build.
    pub at: i32,
}

impl RowVm {
    /// A row that only shows: no bar, no button.
    pub fn plain() -> Self {
        Self { progress: -1.0, at: -1, ..Self::default() }
    }
}

/// A game's system, as the plugin of that system describes it (`[system]` in its manifest).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSystemVm {
    /// Its full name, "PlayStation 5"; the system's code when no plugin names it.
    #[serde(rename = "system_name")]
    pub name: String,
    /// Its color, red, green and blue; `None` draws it in the theme's neutral look.
    #[serde(rename = "system_color", serialize_with = "mark::color")]
    pub color: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameCardVm {
    /// The game's [`launcher_api::GameKey`] as text.
    pub key: String,
    pub title: String,
    pub platform: String,
    #[serde(flatten)]
    pub system: GameSystemVm,
    #[serde(serialize_with = "mark::cover")]
    pub cover: Option<ImageRef>,
    pub badges: Vec<SlotVm>,
    pub release_year: Option<u16>,
    /// Out of 5, from a store's catalog.
    pub rating: Option<f32>,
    /// Once the game's details are in.
    #[serde(skip)]
    pub size_bytes: Option<u64>,
    /// `size_bytes` as text, "7.6 GB"; empty when it isn't known.
    pub size: String,
    /// Days since the game last ran; `None` when it never ran.
    #[serde(skip)]
    pub last_played_days: Option<u64>,
    /// `last_played_days` as text: "Today", "Yesterday" or "3 days ago"; empty when it never ran.
    pub last_played: String,
    /// How many releases a catalog offers of the game; 0 for an installed game.
    pub releases: usize,
    /// For a game a catalog offers, how easy its best release is to download: `good`, `low`,
    /// `none` or `unknown` (see [`ReleaseVm::availability`]). Empty for an installed game.
    pub availability: String,
    /// `availability` in words: "Good", "Low", "None", "Unknown"; empty for none.
    pub availability_text: String,
    /// The player hid this Catalog game; it shows only under the Catalog's "Hidden" filter.
    pub hidden: bool,
    /// What can be done with the game: the same for every game and on every screen.
    pub can: GameActionsVm,
    /// For a Catalog game on several consoles, in the Catalog's "All": each console it has,
    /// the card's own first. Empty for a game on one console.
    pub consoles: Vec<ConsoleVm>,
}

/// One console a Catalog game has: its label (`PS5`) and its system.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleVm {
    pub platform: String,
    #[serde(flatten)]
    pub system: GameSystemVm,
}

/// One version of a Catalog game: the game on one console, and how it runs on this PC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameVersionVm {
    /// The version's [`launcher_api::GameKey`] as text: open it to see that version.
    pub key: String,
    pub platform: String,
    #[serde(flatten)]
    pub system: GameSystemVm,
    /// The version this PC runs best (the first one). None is when no version can start here.
    pub best: bool,
    /// For the best version: why it is the best, "Its plugin recommends the least of this PC".
    /// Empty for the others.
    pub why: String,
    /// How it runs here, in a few words: "Playable · Should run well".
    pub how: String,
    /// The version the Game Hub shows.
    pub current: bool,
    /// The player has this version installed.
    pub installed: bool,
}

/// What can be done with a game, worked out once for any game, a Library one or a Catalog
/// offer, of any plugin: every card and the Game Hub draw it the same way.
///
/// - Installed: the main action is Play.
/// - Not installed: the main action is getting it, a download or the store's install.
/// - Uninstall is never the main action: it's in the game's menu.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameActionsVm {
    /// The main action: `play`, `get`, or empty for none.
    pub primary: String,
    /// It is installed, and its plugin can start it (for a Catalog offer, the installed game it
    /// is: Play starts that one).
    pub play: bool,
    /// How to get it when it isn't installed: "Download" (a torrent: pick a release on its
    /// Game Hub) or "Install in Steam". Empty when there is nothing to get.
    pub get: String,
    /// For a store's install, the release whose download asks the store, and the store's
    /// name; empty for a torrent.
    pub get_release: String,
    pub get_store: String,
    /// The key of the installed game Uninstall removes (for a Catalog offer, the installed game
    /// it is); empty when it can't be uninstalled.
    pub uninstall: String,
    /// The store that uninstalls it ("Steam"), asking first in its own way; empty when Marah Launcher
    /// deletes its folder.
    pub uninstall_store: String,
}

/// One Library filter: a system or a genre, with how many games it has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterVm {
    /// The value to filter by, for example `PS5` or `Shooter`; empty for "All".
    pub id: String,
    pub label: String,
    pub count: usize,
    pub on: bool,
}

/// The Library: every game, searched, filtered by system and genre, and sorted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryVm {
    /// The cards of the grid's window, from the card `first` on, of the `shown` the grid
    /// lays out: card `n` is `games[n - first]`. The grid says its window with the command
    /// GridWindow; before it says, the window is the page around the selected card.
    #[serde(serialize_with = "mark::cards")]
    pub games: Vec<GameCardVm>,
    /// The index of `games[0]` among the cards shown.
    pub first: usize,
    /// How many cards the grid lays out: the pages shown so far, at most `total`. More come
    /// with a "more".
    pub shown: usize,
    /// How many games match, on every page.
    pub total: usize,
    /// How many games there are before the search and the filters.
    pub all: usize,
    /// The selected card's index among the cards shown; it may be out of the window.
    #[serde(serialize_with = "mark::index")]
    pub selected: Option<usize>,
    /// "All", then each system.
    pub systems: Vec<FilterVm>,
    /// "All genres", then each genre, most games first.
    pub genres: Vec<FilterVm>,
    /// `title`, `played`, `size`, `smallest`, `rating`, `release`, `compat` or `added`.
    pub sort: String,
    pub query: String,
    /// The titles of the best matches of `query`, best first, at most five; empty with no
    /// search. A theme shows them over its on-screen keyboard: each is the card at the same
    /// index among the cards shown.
    pub matches: Vec<String>,
    /// The player's last searches, newest first, at most eight. The same in the Library and
    /// the Catalog.
    pub recent: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeVm {
    #[serde(serialize_with = "mark::cards")]
    pub games: Vec<GameCardVm>,
    /// Index into `games`.
    #[serde(serialize_with = "mark::index")]
    pub selected: Option<usize>,
    pub loading: bool,
    /// `games` split by platform, in the order each platform first appears.
    pub groups: Vec<GroupVm>,
    pub library: LibraryVm,
}

/// The library's games on one system: the system, and how many games it has. Not the cards:
/// a theme has them in `HomeVm::games`, and a third copy of every card cost each render.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupVm {
    pub platform: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CompatVm {
    /// For example `playable`.
    pub level: String,
    /// For example `Playable`.
    pub label: String,
    pub notes: String,
    /// When the result was last tested, as `YYYY-MM-DD`; empty when no one says.
    #[serde(skip)]
    pub tested: String,
    /// `tested` as text, "Sep 1, 2026".
    #[serde(rename = "tested")]
    pub tested_text: String,
}

/// How long [`GameDetailVm::summary`] is at most: one line on Home.
pub const SUMMARY_CHARS: usize = 75;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameDetailVm {
    pub key: String,
    pub title: String,
    pub platform: String,
    #[serde(flatten)]
    pub system: GameSystemVm,
    pub description: String,
    /// `description` on one line, at most [`SUMMARY_CHARS`] characters, for Home.
    pub summary: String,
    pub developer: String,
    pub genres: Vec<String>,
    #[serde(serialize_with = "mark::cover_picture")]
    pub cover: Option<ImageRef>,
    #[serde(serialize_with = "mark::picture")]
    pub background: Option<ImageRef>,
    /// With `has-compat`.
    #[serde(serialize_with = "mark::has")]
    pub compat: Option<CompatVm>,
    pub badges: Vec<SlotVm>,
    pub actions: Vec<SlotVm>,
    pub sections: Vec<SlotVm>,
    /// What can be done with the game: as on its card.
    pub can: GameActionsVm,
    /// The game's own settings from its emulator: one panel, or none.
    pub settings: Vec<SettingsPanelVm>,
    /// What Play does first, for example "Play installs KytyPS5 first". Empty for nothing.
    pub launch_hint: String,
    pub running: bool,
    /// The game's size on disk.
    #[serde(skip)]
    pub size_bytes: Option<u64>,
    /// `size_bytes` as text, "7.6 GB"; empty when it isn't known.
    pub size: String,
    /// The game's name as a picture, from a store's catalog. With `has-logo`.
    #[serde(serialize_with = "mark::has_picture")]
    pub logo: Option<ImageRef>,
    #[serde(skip)]
    pub rating: Option<launcher_api::Rating>,
    /// `rating`: its score out of 5, how many players gave it, and both as text, "4.4 · 3.2K
    /// ratings". 0, 0 and empty for none.
    #[serde(rename = "rating")]
    pub rating_score: f32,
    pub ratings: u64,
    pub rating_text: String,
    /// `YYYY-MM-DD`, or empty.
    #[serde(skip)]
    pub release: String,
    /// `release` as text, "Mar 12, 2024", and its year, "2024".
    #[serde(rename = "release")]
    pub release_text: String,
    pub year: String,
    /// For example `PEGI 12`, from a store's catalog.
    pub age_rating: String,
    #[serde(serialize_with = "mark::pictures")]
    pub screenshots: Vec<ImageRef>,
    /// The game's page in a store, or empty.
    pub store_url: String,
    /// How the game runs through a compatibility layer, from a release's
    /// [`launcher_api::FactKind::Compatibility`] fact: who rates it (`ProtonDB`), the rating's word
    /// (`gold`), and the game's page there. Empty for none.
    pub layer_source: String,
    pub layer_rating: String,
    pub layer_url: String,
    /// How the game runs on this PC, from its emulator's needs: `None` before the check, or
    /// when the system can't say. For a game a catalog offers that doesn't fit in the
    /// download folder, `no` with "Not enough space" and the free space ("10.0 GB free").
    /// With `has-this-pc`.
    #[serde(serialize_with = "mark::has")]
    pub this_pc: Option<VerdictVm>,
    /// Why the game won't start on this PC, such as "This PC can't run KytyPS5 games: No
    /// Vulkan 1.3"; empty when it can.
    pub pc_warning: String,
    /// The player's own result: `ingame`, `menus`, `boots` or `nothing`; empty for none.
    pub your_result: String,
    /// The game has a folder to open, and a log of its last run.
    pub has_folder: bool,
    pub has_log: bool,
    /// The player hid this game from the Catalog: it shows only under the "Hidden" filter.
    pub hidden: bool,
    /// The community compatibility list's page; empty for none.
    pub compat_page: String,
    /// The game's trailer, an `https://` video address; empty for none.
    pub trailer_url: String,
    /// The values of the facts `region`, `age` and `version`; empty when the plugin gives none.
    pub region: String,
    pub age: String,
    pub version: String,
    /// Short facts from the plugin, such as the region; see [`launcher_api::GameFact`].
    pub facts: Vec<launcher_api::GameFact>,
    /// Seconds played, in all.
    #[serde(skip)]
    pub played_secs: u64,
    /// `played_secs` as text, "4 hr 6 min"; empty when the game never ran.
    pub played: String,
    /// Whole days, of 24 hours, since the game last closed. `None` when it never ran.
    #[serde(skip)]
    pub last_played_days: Option<u64>,
    /// `last_played_days` as text: "Today", "Yesterday" or "3 days ago"; empty when it never ran.
    pub last_played: String,
    /// For a game a catalog offers: its releases by version, highest first. Empty for an
    /// installed game.
    pub releases: Vec<ReleaseVm>,
    /// For a Catalog game on several consoles: its versions, the best for this PC first. Empty
    /// for a game on one console.
    pub versions: Vec<GameVersionVm>,
    /// For a game a catalog offers: the name of the program that runs it, `KytyPS5`.
    pub emulator: String,
    /// For a game a catalog offers: where its downloads go; empty when the emulator can't
    /// install downloads.
    pub download_folder: String,
    /// For a game a catalog offers, how easy its best release is to download (see
    /// [`ReleaseVm::availability`]), and that in words; empty for an installed game.
    pub availability: String,
    pub availability_text: String,
    /// Why the download the player last asked for here didn't start; empty when it did.
    pub download_error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
///
/// In the contract its fields are `Vm` properties of their own: `catalog` for `games`, and
/// `catalog-` and the field's name for the others.
pub struct CatalogVm {
    /// A plugin that gives release catalogs is turned on. Without one there is no Catalog:
    /// a theme hides the ways to it.
    #[serde(rename = "catalog_available")]
    pub available: bool,
    /// The games the catalogs offer, as the Library shows its games, with a `New` or
    /// `Installed` badge. Current while the Catalog is the screen; on another screen, the
    /// grid as it last was.
    #[serde(rename = "catalog")]
    pub games: LibraryVm,
    /// Which copy of each catalog is in use, one line each, for example
    /// "KytyPS5: fetched from xyz.dev · updated 2026-10-18 · 120 releases".
    #[serde(rename = "catalog_sources")]
    pub sources: Vec<String>,
    /// How many releases the catalogs list, of every game.
    #[serde(rename = "catalog_releases")]
    pub releases: usize,
    /// When the list was updated, `YYYY-MM-DD`: the newest count of a release's seeders, else
    /// the newest date a catalog gives. Empty when neither says.
    #[serde(skip)]
    pub updated: String,
    /// `updated` as text, "Oct 19, 2026".
    #[serde(rename = "catalog_updated")]
    pub updated_text: String,
    /// The catalog plugins have not answered yet.
    #[serde(rename = "catalog_loading")]
    pub loading: bool,
    /// The catalog plugins' buttons for the Catalog screen (`catalog.action`), such as a
    /// refresh, and their badges, which say what the buttons did.
    #[serde(rename = "catalog_actions")]
    pub actions: Vec<SlotVm>,
    #[serde(rename = "catalog_status")]
    pub status: Vec<SlotVm>,
}

/// One release of a game a catalog offers: a version, for a region, to download.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReleaseVm {
    /// The torrent's info hash.
    pub id: String,
    /// The name of the store that installs it ("Steam"), for a release its store installs;
    /// empty for a torrent. Its download asks the store, with no download sheet.
    pub store: String,
    pub version: String,
    pub region: String,
    #[serde(skip)]
    pub size_bytes: Option<u64>,
    /// `size_bytes` as text, "7.6 GB"; empty when the catalog doesn't say.
    pub size: String,
    /// `YYYY-MM-DD`, or empty.
    #[serde(skip)]
    pub added: String,
    /// `added` as text, "Oct 15, 2026".
    #[serde(rename = "added")]
    pub added_text: String,
    /// Added in the last 14 days.
    pub new: bool,
    pub description: String,
    /// A PC release's system: `Linux`, `Windows` or `macOS`; empty when the catalog doesn't say.
    pub system: String,
    /// Why this computer can't start it, such as "This is a Linux release: it can't run on
    /// Windows"; empty when it can.
    pub not_here: String,
    /// Why the release may not install, such as "Retail PS5 packages can't be installed; pick
    /// a folder, an archive or an exFAT image"; empty for none.
    pub warning: String,
    /// Why it doesn't fit in the download folder, such as "Not enough free space in the
    /// download folder: 50.0 GB needed, 10.0 GB free"; empty when it fits, when the disk
    /// doesn't say, or when it has a download.
    pub no_room: String,
    /// Its download's state (see [`TorrentVm::state`]); empty when it has none.
    pub download: String,
    pub download_progress: f32,
    /// What its Download button says, from `store`, `download` and `download_progress`:
    /// "Download", "Downloading 43%", "Install in Steam".
    pub download_text: String,
    /// Its title, from `version`, `region` and `system`: "Version 1.02 · Europe · Linux", or
    /// "Release · Europe" with no version.
    pub title_text: String,
    /// The catalog's counts in words, from `seeders` and `leechers`: "5 seeders · 1 leecher";
    /// empty when it has no count of seeders.
    pub peers_text: String,
    /// What its download sheet says of it, from `version`, `region`, `size` and the game's
    /// emulator: "Version 1.02 · Europe · 7.6 GB · runs with KytyPS5".
    pub sheet_text: String,
    /// Its row's second line, from `version_label`, `size` and `added`: "Version 3 of 3
    /// (newest) · 7.6 GB · added Oct 15, 2026", with "Size unknown" for no size.
    pub line_text: String,
    /// What its download sheet says when this computer can't start it, from `not_here`: "This
    /// is a Linux release: it can't run on Windows. It installs, but it won't start on this
    /// computer." Empty when it can.
    pub not_here_text: String,
    /// Its place among the game's releases, numbered by version from the lowest: "Version 3
    /// of 3 (newest)" for the highest version.
    pub version_label: String,
    /// The release the game's card shows, and the one to offer first: the version the player
    /// has, then one with art, then the highest version, then the one most people share.
    pub best: bool,
    /// How many people share it, and how many download it, as the catalog counted them;
    /// `None` when the catalog has no count (empty in the contract). They are not live counts.
    #[serde(serialize_with = "mark::count_text")]
    pub seeders: Option<u64>,
    #[serde(serialize_with = "mark::count_text")]
    pub leechers: Option<u64>,
    /// When the catalog counted them, an RFC 3339 time; empty when it doesn't say.
    #[serde(skip)]
    pub counted_at: String,
    /// The day of `counted_at` as text, "Oct 7, 2026".
    #[serde(rename = "counted")]
    pub counted_text: String,
    /// How easy it is to download, from `seeders`: `good` (3 or more), `low` (1 or 2), `none`
    /// (0) or `unknown` (no count), and that in words.
    pub availability: String,
    pub availability_text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadVm {
    /// The job number.
    pub id: u64,
    pub plugin: PluginId,
    pub label: String,
    #[serde(skip)]
    pub received: u64,
    #[serde(skip)]
    pub total: Option<u64>,
    /// 0.0 to 1.0. 0 when the size is unknown.
    pub progress: f32,
    /// `received` and `total` as text, "12.5 MB of 40.0 MB".
    pub progress_text: String,
    /// `queued`, `downloading`, `verifying`, `unpacking`, `paused`, `done`, `failed` or
    /// `cancelled`.
    pub state: String,
    pub error: String,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_cancel: bool,
    /// Bytes a second while it downloads; 0 otherwise.
    #[serde(skip)]
    pub rate: u64,
    /// Paused until the VPN is back.
    #[serde(skip)]
    pub waiting_vpn: bool,
    /// Where it comes from: a video's channel, or the plugin's name.
    pub from: String,
    /// Its state in words, as a game download's: "Downloading", "Paused · waiting for your VPN".
    pub state_text: String,
    /// Its sizes, speed and time left: "670.6 MB of 756.3 MB · 3.1 MB/s · 1 min left".
    pub detail: String,
    /// Its card's buttons, in order: `resume`, `pause`, `cancel`, `remove`, `open-library`.
    pub actions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
///
/// In the contract its fields are `Vm` properties of their own.
pub struct DownloadsVm {
    #[serde(rename = "downloads")]
    pub jobs: Vec<DownloadVm>,
    /// The catalogs' downloads, newest first.
    pub torrents: Vec<TorrentVm>,
    /// "Keep sharing finished downloads".
    #[serde(rename = "seed_downloads")]
    pub seeding: bool,
    /// How many of the catalogs' downloads read their files, check or download now.
    #[serde(rename = "torrents_downloading")]
    pub downloading: usize,
    /// How many of the catalogs' downloads share their finished files now.
    #[serde(rename = "torrents_sharing")]
    pub sharing: usize,
}

/// One download of a release a catalog offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TorrentVm {
    /// The torrent's info hash: what [`launcher_api`]'s host commands name it by.
    pub id: String,
    pub title: String,
    pub version: String,
    pub region: String,
    /// `resolving`, `ready` (the files are listed: the player starts it), `checking`,
    /// `downloading`, `paused`, `complete`, `failed` or `cancelled`.
    pub state: String,
    /// Its state in words, from `state`, `install`, `unpack` and the flags: "Paused · waiting
    /// for your VPN", "Installed in Steam".
    pub state_text: String,
    /// 0.0 to 1.0.
    pub progress: f32,
    #[serde(skip)]
    pub done: u64,
    #[serde(skip)]
    pub total: u64,
    /// Bytes a second.
    #[serde(skip)]
    pub download_rate: u64,
    #[serde(skip)]
    pub upload_rate: u64,
    /// How long the rest takes at `download_rate`, in seconds, while it downloads; 0 when no
    /// bytes arrive.
    #[serde(skip)]
    pub seconds_left: u64,
    #[serde(skip)]
    pub peers: u32,
    /// One line of its sizes, speed and peers, by its state: "1.0 GB of 3.0 GB · 2.0 MB/s ·
    /// 3 peers · 2 hr 5 min left".
    pub detail: String,
    pub seeding: bool,
    /// Checking a finished download's files before it seeds again.
    pub verifying: bool,
    /// Paused by "Download only through a VPN": it starts again by itself once the VPN is
    /// connected.
    pub waiting_vpn: bool,
    pub error: String,
    /// The first files, as "path · size", and how many there are.
    pub files: Vec<String>,
    pub file_count: usize,
    /// What the file list shows: "120 files · 1.5 GB · first 100 shown".
    pub file_summary: String,
    /// Where the files are.
    pub folder: String,
    /// What the player can do now, in order: `start`, `pause`, `play`, `install`,
    /// `stop-seeding`, `cancel`, `remove`, `remove-unpacked`, `cancel-install`, `open-store`
    /// (a store's install). While its archives unpack, `cancel` stops the unpacking.
    pub actions: Vec<String>,
    /// Its install: `installing`, `done`, `failed` or `cancelled`; empty for none yet.
    pub install: String,
    pub install_progress: f32,
    /// Its archives: `waiting`, `unpacking`, `unpacked`, `failed` or `cancelled`; empty when
    /// it holds none.
    pub unpack: String,
    /// 0.0 to 1.0.
    pub unpack_progress: f32,
    /// The installed game, for `play`; empty until it is in the library.
    pub game: String,
    /// What the emulator installs from, for the install sheet.
    pub install_note: String,
    /// The game folder the install sheet offers, with `~` for the home folder; empty when the
    /// emulator has no game folder.
    pub install_folder: String,
    /// Why the last Install didn't start; empty when it did.
    pub install_error: String,
    /// The store doing it, for an install a store does ("Steam"): its id is `store:<plugin>:
    /// <release>`, its state `queued`, `downloading` or `paused` (or `install` `installing`), and
    /// its one action `open-store`, the store's own Downloads page. Empty for a torrent.
    pub store: String,
    /// The download sheet's files, the first ones as `files` lists them, each with a checkbox.
    pub picks: Vec<TorrentPickVm>,
    /// What the checked files come to: "2 of 3 files · 1.2 GB".
    pub picked: String,
    /// The free space on the drive of the download folder, "41.2 GB free"; empty when the
    /// system doesn't say.
    pub download_free: String,
    /// The free space on the drive of the game folder (`install_folder`); empty when the system
    /// doesn't say.
    pub install_free: String,
    /// Why the checked files don't fit in the download folder; empty when they do.
    pub download_room: String,
    /// Why the checked files don't fit in the game folder; empty when they do.
    pub install_room: String,
    /// It installs by itself into the game folder once it finishes: "Download and install".
    pub install_after: bool,
}

/// One file on the download sheet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TorrentPickVm {
    pub path: String,
    /// "1.2 GB".
    pub size: String,
    /// `game`, `update`, `dlc` or `extra`.
    pub kind: String,
    /// It downloads.
    pub on: bool,
    /// The game itself: always on.
    pub locked: bool,
}

/// One settings field, flattened from the plugin's JSON Schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldVm {
    pub key: String,
    pub label: String,
    pub help: String,
    pub kind: FieldKind,
    /// The current value as text.
    pub value: String,
    /// For `Choice`.
    pub choices: Vec<String>,
    /// What to call each choice, in the order of `choices`: "" when the plugin names none.
    #[serde(rename = "labels")]
    pub choice_labels: Vec<String>,
    /// For `List`: the values in the list, in order. `value` is them joined by ", ".
    pub items: Vec<String>,
    /// A secret, such as a key (`writeOnly` in the schema): `value` is dots, or "" for none,
    /// never the secret. Its editor starts empty.
    pub secret: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Toggle,
    Number,
    Text,
    Choice,
    /// A list of short texts, shown as chips: `AddConfigItem` adds one, `RemoveConfigItem` takes
    /// one out.
    List,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsPanelVm {
    /// The slot item this panel came from.
    pub slot: SlotVm,
    pub fields: Vec<FieldVm>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeChoiceVm {
    pub id: PluginId,
    pub name: String,
    pub current: bool,
}

/// The launcher's own update, for Settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LauncherUpdateVm {
    /// off | idle | checking | current | available | downloading | ready | installed | system |
    /// failed. `installed`: the package manager put it in, a restart starts it. `system`: it
    /// comes with Marah OS's next update.
    pub state: String,
    /// The running version: "0.1.0".
    pub current: String,
    /// The newer one, when there is one.
    pub version: String,
    /// What to tell the player: "Marah Launcher 0.2.0 is ready · restart to update".
    pub text: String,
    /// How an update goes in: swap | installer (both at the next start) | package (the
    /// system's package manager, now) | system (Marah OS's update).
    pub method: String,
}

/// This PC: its processor, memory and graphics, and a verdict per emulator.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HardwareVm {
    /// The check has run.
    pub known: bool,
    /// "Apple M4 Max · 14 cores".
    pub cpu: String,
    /// "36 GB".
    pub memory: String,
    /// One line per card: "NVIDIA GeForce RTX 3090 · 24 GB · Vulkan 1.3".
    pub graphics: Vec<String>,
    pub verdicts: Vec<VerdictVm>,
}

/// How one emulator's games run here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VerdictVm {
    pub plugin: String,
    /// The plugin's name, which names its console: "PS5".
    pub emulator: String,
    /// good | slow | no | unknown
    pub level: String,
    /// "Should run well", "May run slowly", "Won't start" or "Can't tell yet".
    pub headline: String,
    /// Why, for all but good: "Integrated GPU".
    pub why: String,
}

///
/// In the contract its fields are `Vm` properties of their own: `settings` for `panels`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsVm {
    /// The launcher's own update.
    pub launcher_update: LauncherUpdateVm,
    /// This PC, and how each emulator's games run on it.
    pub hardware: HardwareVm,
    #[serde(rename = "settings")]
    pub panels: Vec<SettingsPanelVm>,
    pub themes: Vec<ThemeChoiceVm>,
    /// The current theme's options.
    pub theme_options: Vec<FieldVm>,
    /// Named host folders that plugins ask for, and where the player put them.
    pub folders: Vec<FolderVm>,
    /// Theme sounds play.
    pub sounds: bool,
    /// The theme moves: off, the host sets its motion tokens to 0.
    pub animations: bool,
    /// The launcher's window fills the screen.
    pub fullscreen: bool,
    /// The launcher comes back to the front when a game closes.
    pub return_on_exit: bool,
    /// Emulator updates install by themselves, after the emulator's game closes.
    pub auto_update: bool,
    /// A minute after the start, each turned-on emulator with no build gets its newest build.
    pub auto_install: bool,
    /// The size of everything the theme draws, from 0.8 to 1.4.
    pub scale: f32,
    /// This build can start when the player logs in: it is installed.
    pub can_start_at_login: bool,
    /// The launcher starts when the player logs in.
    pub start_at_login: bool,
    /// Why the system refused the last change to it. Empty when it didn't.
    pub start_at_login_error: String,
    /// The on-screen keyboard's letters as the player switched them last: en or ar. Empty until
    /// the player switches: the keyboard is then Arabic in a right to left layout.
    pub keyboard_language: String,
    /// "Download only through a VPN", and the VPNs.
    pub vpn: VpnSettingsVm,
    /// Settings → Backup.
    pub backup: BackupVm,
}

/// Settings → Backup: the backup folder, the job in progress, and the backups there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BackupVm {
    /// The backup folder, with the home folder as `~`.
    pub folder: String,
    /// The free space on its drive, such as "120.5 GB free". Empty when the folder isn't there
    /// or the system doesn't say.
    pub free: String,
    /// A backup or a restore runs.
    pub running: bool,
    /// The job running is a restore.
    pub restoring: bool,
    /// How far the job is, from 0 to 1.
    pub progress: f32,
    /// What the last job did, or why it failed. Empty before one.
    pub status: String,
    /// `status` says why it failed.
    pub failed: bool,
    /// A restore finished: Marah Launcher starts again to finish it.
    pub restart: bool,
    /// Newest first.
    pub backups: Vec<BackupFileVm>,
    /// What a backup holds on this computer now, joined with ", ": "Marah Launcher settings, Switch
    /// keys, PS5 saves".
    pub holds: String,
    /// The large items, which a backup takes only when asked, joined with ", ". Empty when no
    /// plugin has one.
    pub large: String,
    /// The backup folder when the player chose none, with the home folder as `~`.
    pub default_folder: String,
}

/// The folder browser: a folder's folders (and for a restore its backups), and the places to go
/// to. It is open for a restore ("Restore from another folder") or to pick a folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderBrowserVm {
    pub open: bool,
    /// `restore`, `pick`, or `art` (a picture for a Media Library card).
    pub purpose: String,
    /// For a pick: the name of the folder the pick goes to (`games`), and its title ("Game
    /// folders"). Empty for a restore.
    pub folder: String,
    pub folder_title: String,
    /// What the sheet is for, as its title: "Restore a backup", "Add to Game folders", "Choose
    /// the backup folder".
    pub title: String,
    /// The folder shown, with the home folder as `~`.
    pub shown: String,
    /// Its parent, a full path for Browse Go. Empty at the top.
    pub parent: String,
    /// The folder's path, one part each from `~` or the top; the last is the folder.
    pub crumbs: Vec<BrowseCrumbVm>,
    pub places: Vec<BrowsePlaceVm>,
    /// The drives are being read for the places: the drives in `places` may change.
    pub places_loading: bool,
    /// The index in `places` of the place that is the folder shown; -1 when none is.
    pub place: i32,
    /// The folders with backups, the other folders, then the backups newest first: those whose
    /// name holds `filter`. For a pick, the folders only.
    pub entries: Vec<BrowseEntryVm>,
    /// Hidden folders are listed (Browse ShowHidden).
    pub hidden: bool,
    /// The text that filters the entries (Browse Filter). Empty for all.
    pub filter: String,
}

/// One part of the browser's path: `~`, `Downloads`, `old-pc`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowseCrumbVm {
    pub name: String,
    /// A full path, for Browse Go.
    pub path: String,
}

/// A place the browser goes to: Home, the backup folder, a drive, a recent folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowsePlaceVm {
    pub name: String,
    /// A full path, for Browse Go. Empty for a drive that isn't mounted.
    pub path: String,
    /// home | downloads | desktop | documents | backups | drive | recent.
    pub kind: String,
    /// A drive's size, such as "32.0 GB"; a recent folder's path. Empty for the others.
    pub detail: String,
    /// A drive's id, for Browse Mount. Empty for the other places.
    pub drive: String,
    /// A drive is mounted; true for the other places.
    pub mounted: bool,
    /// A drive the player can take out, such as a USB stick: its icon. False for a drive inside
    /// the PC and for the other places.
    pub usb: bool,
}

/// A folder, or a backup, in the browser's folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowseEntryVm {
    /// The folder's or the file's name.
    pub name: String,
    /// A full path: for Browse Go (a folder) or Backup RestoreFile (a backup).
    pub path: String,
    pub folder: bool,
    /// A folder's: "2 backups", "empty", "can't be read", or empty. Empty for a backup.
    pub detail: String,
    /// A backup's: as in [`BackupFileVm`]. Empty for a folder.
    pub date: String,
    pub size: String,
    pub items: String,
    /// The computer that made the backup; empty when it doesn't say.
    pub computer: String,
    /// A newer Marah Launcher made the backup: this one doesn't restore it.
    pub newer: bool,
}

/// One backup in the backup folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BackupFileVm {
    /// Its file name: what Backup Restore takes.
    pub file: String,
    /// When it was made: `Nov 9, 2026, 14:30 UTC`.
    pub date: String,
    pub size: String,
    /// What it holds: its items' titles, joined with ", ".
    pub items: String,
    /// The backup a restore made of what was there before.
    pub before_restore: bool,
}

/// "Download only through a VPN", and the VPNs this computer has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VpnSettingsVm {
    /// Why downloads can't go only through a VPN here, such as "Not available on Windows".
    /// Empty when they can.
    pub problem: String,
    /// Downloads go only through the VPN.
    pub only: bool,
    /// The system tells VPNs from other networks. When it can't, `vpns` lists every network
    /// with an address, and the player picks the one the VPN uses.
    pub finds: bool,
    /// The system can add a VPN from a provider's file.
    pub can_import: bool,
    /// The VPN the player picked. Empty: the first connected one, where the system finds VPNs.
    pub chosen: String,
    /// The network interface that downloads go through now. Empty while they wait, and while
    /// the setting is off.
    pub route: String,
    pub vpns: Vec<VpnVm>,
    /// Why the last connect, disconnect or import failed. Empty when it didn't.
    pub error: String,
}

/// One VPN, or one network where the system can't tell VPNs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VpnVm {
    pub name: String,
    /// "WireGuard", "OpenVPN", "VPN" or "Network".
    pub kind: String,
    pub connected: bool,
    /// The system can connect and disconnect it.
    pub switchable: bool,
}

/// One named host folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FolderVm {
    pub name: String,
    /// What Settings calls it: the first plugin's title for it. Empty when none names it.
    pub title: String,
    /// The first plugin's line about it. Empty when none.
    pub help: String,
    /// The folders it means now: the player's, or else the default.
    #[serde(skip)]
    pub paths: Vec<String>,
    /// `paths` joined with "; ", for a text field.
    pub text: String,
    /// Each of `paths`, with the free space on its drive.
    pub list: Vec<FolderPathVm>,
    /// What to show: `text`, or the default when it is empty, with the home folder as `~`.
    pub shown: String,
    /// The plugins' default, if any. Empty when there is none.
    pub default: String,
    /// The names of the plugins that ask for it, and those joined with ", ".
    #[serde(skip)]
    pub requested_by: Vec<String>,
    #[serde(rename = "requested_by")]
    pub requested_by_text: String,
    /// Some plugin may write to it.
    pub write: bool,
}

/// One folder a named host folder means.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderPathVm {
    /// A full path, for the commands AddFolder and RemoveFolder.
    pub path: String,
    /// As Settings shows it, with the home folder as `~`.
    pub shown: String,
    /// The free space on its drive, such as "120.5 GB free"; "Not there" when the folder isn't
    /// there (its drive is out), empty when the system doesn't say.
    pub free: String,
    /// The folder is there.
    pub there: bool,
    /// It was just added, or its drive came back: its games are being looked for.
    pub scanning: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmulatorVm {
    pub plugin: PluginId,
    /// The program's name, the manifest's `emulator_name()`: `KytyPS5`.
    pub name: String,
    /// The id of the system it plays, from its manifest's `[system]` (`PS5`): what the commands
    /// LibrarySystem and CatalogSystem take. Empty when the manifest has none.
    pub system: String,
    /// The system's full name from the same `[system]` ("PlayStation 5"); empty with no system.
    pub system_name: String,
    /// The system's icon and cover from the plugin's assets, or the theme's own for the system.
    #[serde(serialize_with = "mark::thumb")]
    pub icon: Option<ImageRef>,
    #[serde(serialize_with = "mark::picture")]
    pub cover: Option<ImageRef>,
    /// `loaded`, `active` or `failed`.
    pub status: String,
    /// It installs builds of its own. An emulator that only starts games (PC) has none.
    pub has_builds: bool,
    pub installed: Vec<String>,
    pub available: Vec<String>,
    /// A newer version than every installed one, if there is one.
    pub update: Option<String>,
    /// An install, update or uninstall is running.
    pub busy: bool,
    pub panels: Vec<SlotVm>,
    /// Controller profiles the emulator has, as `name (device)`, and those joined with ", ".
    #[serde(skip)]
    pub controllers: Vec<String>,
    #[serde(rename = "controllers")]
    pub controllers_text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginRowVm {
    pub id: PluginId,
    pub name: String,
    /// `emulator`, `service` (code that launches no games, such as a store's details), `system`
    /// (the machine's settings and devices) or `theme`.
    pub kind: String,
    pub version: String,
    pub status: String,
    /// The player has it on.
    pub enabled: bool,
    /// A warning about it, or empty: for one made for other systems, which systems.
    pub note: String,
    /// An emulator's build in use, or empty when none is installed. `version` is the plugin's.
    pub build: String,
    /// `build` with the program's name, once: `shadPS4 v.0.20.0`, `KytyPS5-2026-10-21-e2dd48a`
    /// (the build names it already). Empty when none is installed.
    pub build_label: String,
    /// It installs builds of its own. An emulator that only starts games (PC) has none.
    pub has_builds: bool,
}

/// One plugin's page. A plugin that is turned off has only its row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginPageVm {
    pub plugin: PluginRowVm,
    /// Its builds, when it is an emulator and turned on. With `has-emulator`.
    #[serde(serialize_with = "mark::has")]
    pub emulator: Option<EmulatorVm>,
    /// Its settings panels.
    #[serde(rename = "settings")]
    pub panels: Vec<SettingsPanelVm>,
    /// Its blocks in the `emulator.panel` slot: sections and actions. An emulator's are also
    /// in `emulator`.
    pub sections: Vec<SlotVm>,
    /// The actions of `sections`, for one row each.
    pub actions: Vec<SlotVm>,
    /// The blocks of `sections`, after the build and the actions.
    pub blocks: Vec<SlotVm>,
    /// The buttons in `blocks`, counted.
    pub block_buttons: i32,
    /// The folders it asks for, but not the game folders: those are in Settings.
    pub folders: Vec<FolderVm>,
    /// With settings, `folders` are rows in the first panel, right after the field at this
    /// index (the last one when the plugin names none).
    pub folders_after: i32,
    /// A theme that is the one shown.
    pub current: bool,
    /// The plugin's popup, while it lists one ([`launcher_api::Dialog`]). With `has-dialog`.
    #[serde(serialize_with = "mark::has")]
    pub dialog: Option<DialogVm>,
}

/// A plugin's popup over its page: a title, a few lines, an optional QR code and line to
/// type, and buttons.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialogVm {
    /// The slot item's id; its label is `<plugin>:<id>`.
    pub id: String,
    pub label: String,
    pub title: String,
    pub text: String,
    /// The QR code's squares, row by row, `qr-size` to a row: `true` for a dark one. Empty for
    /// no QR code.
    pub qr: Vec<bool>,
    pub qr_size: i32,
    /// Whether the popup has a line to type.
    pub input: bool,
    pub input_label: String,
    pub placeholder: String,
    /// The line shows dots.
    pub secret: bool,
    /// A problem with the last step, in the danger tone. "" for none.
    pub problem: String,
    pub buttons: Vec<DialogButtonVm>,
    /// The button Enter on the line presses: the first primary one, or the first.
    pub main: i32,
    /// The action Back runs.
    pub close: String,
}

/// A button of a [`DialogVm`]. Its action gets the typed line as its args: `{"text": "…"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogButtonVm {
    pub label: String,
    pub action: String,
    pub primary: bool,
}

///
/// In the contract its fields are `Vm` properties of their own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EmulatorsVm {
    pub emulators: Vec<EmulatorVm>,
    pub plugins: Vec<PluginRowVm>,
    /// `plugins` for the Emulators list: the emulators, then the services that describe their
    /// games.
    pub emulator_plugins: Vec<PluginRowVm>,
    /// `plugins` for the Themes list: the themes, the one shown with the status "in use".
    pub theme_plugins: Vec<PluginRowVm>,
}

/// A game Log out, Restart or Shut down is closing: its title and its own art.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClosingGameVm {
    pub title: String,
    #[serde(serialize_with = "mark::cover_picture")]
    pub cover: Option<ImageRef>,
    #[serde(serialize_with = "mark::picture")]
    pub background: Option<ImageRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunningVm {
    pub session: u64,
    pub key: String,
    pub title: String,
    /// The game's own cover and background, for the launch splash: whatever game is selected,
    /// these are the running game's.
    #[serde(serialize_with = "mark::cover_picture")]
    pub cover: Option<ImageRef>,
    #[serde(serialize_with = "mark::picture")]
    pub background: Option<ImageRef>,
    /// The emulator plugin that runs it, as `Emulator.plugin`.
    pub plugin: PluginId,
    /// The name of the emulator that runs it, for example `KytyPS5`.
    pub emulator: String,
    /// The name of the page with the emulator's keys: its plugin's name, `PS5`.
    pub page: String,
    /// `starting` (until the game's window shows), `running` or `stopping`.
    pub state: String,
    /// Seconds since the game started, when the view was made.
    #[serde(skip)]
    pub elapsed_secs: u64,
    /// `elapsed_secs` as text, "12 min".
    pub elapsed: String,
    /// The game's window is in front, so the gamepad is the game's.
    pub in_front: bool,
    /// The emulator's keyboard keys for the console's buttons, from its manifest's `[[keymap]]`.
    #[serde(default)]
    pub keymap: Vec<launcher_api::KeyBinding>,
}

/// The start of a run: loading, and on the first run the Welcome screen with its checklist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BootVm {
    /// The library and the first game's details are in, and the start's installs are over: the
    /// emulators' builds and the plugins' own work, such as the Switch firmware.
    pub ready: bool,
    /// The start's installs run: the boot screen shows their checklist on every run, not only
    /// on the first.
    pub installing: bool,
    /// The player hasn't been welcomed yet: the theme shows Welcome until `finish-welcome`.
    pub welcome: bool,
    /// 0 to 1.
    pub progress: f32,
    /// "Loading..." or "All set · 5 installed games found".
    pub status: String,
    pub steps: Vec<BootStepVm>,
    /// Covers of the library, for a wall behind the screen. Empty once the start is ready: they
    /// don't stay in memory after the boot screen.
    #[serde(serialize_with = "mark::thumbs")]
    pub covers: Vec<ImageRef>,
}

/// One line of the boot checklist: "KytyPS5 emulator · Latest build".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BootStepVm {
    pub label: String,
    pub detail: String,
    /// `waiting`, `working`, `done` or `failed`.
    pub state: String,
}

/// Everything a theme can show, rebuilt from app state after every change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
///
/// Each field is a `Vm` property, but for `catalog`, `downloads`, `settings` and `emulators`,
/// whose fields are. An optional part comes with `has-` and its name, such as `has-detail`.
pub struct AppView {
    pub screen: ScreenId,
    /// The screen that fills the window: `screen`, or under side sheets (Settings, Emulators,
    /// Themes, a plugin's page, a game's settings) the screen they opened from.
    pub base: ScreenId,
    /// Which way the screens last moved: `forward` (a screen went on top), `back`, or empty
    /// for neither (the first screen, a plugin's page in place of another's).
    pub nav_direction: String,
    /// The game a Game Detail screen shows.
    #[serde(serialize_with = "mark::text")]
    pub game: Option<String>,
    pub can_go_back: bool,
    pub home: HomeVm,
    #[serde(serialize_with = "mark::has")]
    pub detail: Option<GameDetailVm>,
    #[serde(flatten)]
    pub catalog: CatalogVm,
    #[serde(flatten)]
    pub downloads: DownloadsVm,
    /// Media mode's videos.
    #[serde(flatten)]
    pub media: MediaVm,
    #[serde(flatten)]
    pub settings: SettingsVm,
    #[serde(flatten)]
    pub emulators: EmulatorsVm,
    /// The plugin the Plugin screen shows.
    #[serde(serialize_with = "mark::has")]
    pub plugin_page: Option<PluginPageVm>,
    #[serde(serialize_with = "mark::has")]
    pub running: Option<RunningVm>,
    /// Short messages for the player, newest last: the text of `notice_cards`.
    pub notices: Vec<String>,
    /// The notices the theme shows, newest last. The core keeps at most `MAX_NOTICES`.
    pub notice_cards: Vec<NoticeVm>,
    /// The folder browser, over everything while it is open.
    pub browser: FolderBrowserVm,
    /// A game was started whose emulator isn't installed: the player is asked first.
    #[serde(serialize_with = "mark::has")]
    pub install_prompt: Option<InstallPromptVm>,
    /// A question a plugin asks at the start, before its work downloads anything: "Install Switch
    /// firmware 22.5.0?". The theme shows it over the boot screen.
    #[serde(serialize_with = "mark::has")]
    pub question: Option<QuestionVm>,
    pub boot: BootVm,
    /// Work going on in the background, for example "Downloading game art 3/40".
    #[serde(serialize_with = "mark::text")]
    pub task: Option<String>,
    /// "How far did it get?", from "Rate how it runs": the game's title.
    #[serde(serialize_with = "mark::has")]
    pub result_prompt: Option<String>,
    /// "Send ratings", from Settings: the player's results that wait to go to the community
    /// lists, then each report as it will be sent.
    pub ratings: RatingsVm,
    /// Log out, Restart or Shut down is closing what runs first: the step it is at, for example
    /// "Closing <game>", "Closing Steam", then "Logging out". The theme covers the screen
    /// with it.
    #[serde(serialize_with = "mark::text")]
    pub closing: Option<String>,
    /// The game the closing step closes, while the step is about one: the theme shows it as a
    /// launch shows it. None for a step about anything else.
    #[serde(serialize_with = "mark::has")]
    pub closing_game: Option<ClosingGameVm>,
    /// The machine's settings: network, sound, Bluetooth, battery, power, Marah OS.
    pub system: SystemVm,
    /// The top bar's tray: every item the bar can show, sorted, each with whether it is in the
    /// bar now ([`TrayItemVm::in_bar`]). The core builds it; a theme draws whatever it holds.
    pub tray: Vec<TrayItemVm>,
    /// The items in the bar now, in order, by their place in `tray`.
    pub tray_bar: Vec<i32>,
    /// The items the tray lists, in order, by their place in `tray`: all of them but a battery
    /// the PC doesn't have, which stays in `tray` so the bar can close its place.
    pub tray_rows: Vec<i32>,
}

/// Media mode's videos: the Media Catalog's sources, its chips' choice, and its cards.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaVm {
    /// Media mode can open: a `videos` plugin lists a source. The tray's Media item shows then.
    pub media_available: bool,
    /// The `videos` plugins were read: before, the Media Catalog says it is loading.
    pub video_loaded: bool,
    /// Every source, as the chips show them.
    pub video_sources: Vec<VideoSourceVm>,
    /// The source the Media Catalog shows, by its id; "" for every source.
    pub video_filter: String,
    /// The chip of `video_filter`: 0 for All, else its source's place in `video_sources` + 1.
    pub video_chip: i32,
    /// The cards of the grid's window, from the card `video_first` on, in the order the
    /// Media Catalog shows them.
    pub video_cards: Vec<VideoCardVm>,
    /// How many videos the filter shows in all.
    pub video_total: i32,
    /// The place of `video_cards`' first card among the cards shown: the view holds only the
    /// cards of the grid's window (`Videos(Window)`), from this one on.
    pub video_first: i32,
    /// How many cards the Media Catalog shows: the first of the `video_total` videos. The grid
    /// has a place for each; `video_cards` fills those of its window.
    pub video_shown: i32,
    /// There are more than `video_cards`: `Videos(More)` shows the next ones.
    pub video_more: bool,
    /// The Media Catalog's search text.
    pub video_query: String,
    /// How the Media Catalog is sorted: `newest`, `title`, `length` or `size`.
    pub video_sort: String,
    /// The Media Catalog's quality chips: All, then each quality its videos have, best first.
    /// Empty when no video's quality is known.
    pub video_qualities: Vec<FilterVm>,
    /// The titles of the best matches of `video_query`, best first, at most five; empty with
    /// no search. Each is the card at the same index in `video_cards`.
    pub video_matches: Vec<String>,
    /// The `videos` plugins' buttons for the Media Catalog (`media.action`), such as a refresh
    /// of the sources, and their badges, which say what the buttons did.
    pub media_actions: Vec<SlotVm>,
    pub media_status: Vec<SlotVm>,
    /// The player's last searches of Media mode, newest first, at most eight. The same on both
    /// pages, and apart from the games'.
    pub media_recent: Vec<String>,
    /// The videos folders were read: before, the Media Library says it is loading.
    pub library_loaded: bool,
    /// What the Media Library shows: "all", "continue", "favorites" or "groups".
    pub library_filter: String,
    /// The chips of what the Media Library shows, each with its cards: All, Continue watching
    /// (only while a video is stopped part way), Favorites and Groups. Their ids are the
    /// values of `library_filter`.
    pub library_shows: Vec<FilterVm>,
    /// The Media Library's search text, its quality chips and the best matches of its search,
    /// as the Media Catalog's. A search at the top finds the videos in a group too.
    pub library_query: String,
    /// How the Media Library is sorted: `title`, `newest`, `watched`, `length` or `size`.
    pub library_sort: String,
    pub library_qualities: Vec<FilterVm>,
    pub library_matches: Vec<String>,
    /// The title of the group the Media Library shows; "" at its top.
    pub library_group: String,
    /// The id of that group; "" at the top.
    pub library_group_id: String,
    /// Every group, by title: where "Add to group" can move a video.
    pub library_groups: Vec<LibraryGroupVm>,
    /// The cards the Media Library shows: the groups first, then the videos, each by title.
    pub library_cards: Vec<LibraryCardVm>,
    /// The video the window plays; its `id` is "" when none plays.
    pub video_playing: VideoPlayingVm,
    /// The video the Media Hub shows; its `kind` is "" when no Media Hub shows. The Media
    /// page under the Hub keeps its cards meanwhile.
    pub media_hub: MediaHubVm,
}

/// The Media Hub: one video of the Media Library or of the Media Catalog, with its facts. Each
/// text is "" when not known.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaHubVm {
    /// Where the video is: library | catalog. "" when no Media Hub shows.
    pub kind: String,
    pub title: String,
    /// The title runs right to left: it starts with an Arabic or a Hebrew letter. The kit's Hub
    /// lines the title up by the UI's direction, as the Game Hub does.
    pub title_rtl: bool,
    /// The post's text, or the card's description.
    pub caption: String,
    /// The caption runs right to left, as `title_rtl`.
    pub caption_rtl: bool,
    /// Its source's title, as the Media Catalog's chip shows it, and where it is posted when
    /// another source's post links to it: "Cats · from Dogs".
    pub channel: String,
    /// When it was posted, as a date: "May 14, 2026".
    pub posted: String,
    /// How long it plays: "12:34".
    pub length: String,
    /// Its file's size: "1.4 GB".
    pub size: String,
    /// Its quality as the player reads it, such as "Full HD" or "4K".
    pub quality: String,
    /// A Media Library video's cover, a Media Catalog video's thumbnail.
    #[serde(serialize_with = "mark::picture")]
    pub cover: Option<ImageRef>,
    /// A Media Library video's background, a Media Catalog video's thumbnail.
    #[serde(serialize_with = "mark::picture")]
    pub background: Option<ImageRef>,
    /// The post's own page, to open in a browser.
    pub link: String,
    /// The video's card in the Media Library: Play, Favorite and the card's menu name it. A
    /// Media Catalog video's saved copy; its `id` is "" while it isn't saved.
    pub card: LibraryCardVm,
    /// A Media Catalog video's card: Download names it. Its `id` is "" for a Media Library video.
    pub video: VideoCardVm,
    /// The video's place among the cards of the Media page under the Hub, -1 when it isn't
    /// one of them: Back comes to that card.
    pub place: i32,
}

/// The video the window plays: the host opens `file` each time `serial` changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoPlayingVm {
    /// The Media Library's id of the video; "" when none plays.
    pub id: String,
    /// The video's file, a full path.
    pub file: String,
    pub title: String,
    /// The second to start at.
    pub start: f64,
    /// One more for each play, so a play of the same video again is a new one.
    pub serial: i32,
    /// The title of the group's video that plays at the end; "" for none.
    pub next: String,
    /// A stream's plugin and video, as a Media Catalog card names them: the player's Download
    /// downloads it. Both are "" for a video of the Media Library.
    pub plugin: String,
    pub video: String,
    /// Where a stream's download is: download | saving | saved. "" for a video of the Media
    /// Library.
    pub save: String,
    /// How far a stream's download is, 0 to 1, while it saves.
    pub progress: f32,
}

/// One card of the Media Library: a video, or a group of videos.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryCardVm {
    /// Its folder's path, or a loose file's: what the commands name it by.
    pub id: String,
    /// "video" or "group".
    pub kind: String,
    pub title: String,
    /// The title runs right to left: it starts with an Arabic or a Hebrew letter.
    pub title_rtl: bool,
    /// A video's channel; "" for a group.
    pub detail: String,
    /// A video's length, "1:35"; "" when unknown.
    pub length: String,
    /// A video's file's size, or all of a group's, "1.4 GB"; "" when unknown.
    pub size: String,
    /// A video's quality as the player reads it, such as "Full HD" or "4K"; "" when unknown.
    pub quality: String,
    #[serde(serialize_with = "mark::thumb")]
    pub cover: Option<ImageRef>,
    #[serde(serialize_with = "mark::picture")]
    pub background: Option<ImageRef>,
    pub favorite: bool,
    /// The id of the group a video is in; "" for none. "Remove from group" can take it out.
    pub group: String,
    /// A group's videos.
    pub count: i32,
    /// How far the player got in a video, 0 to 1; 0 when it starts from the start.
    pub progress: f32,
    /// Where Play resumes, "12:05"; "" when it starts from the start.
    pub resume: String,
}

/// One group, for the "Add to group" list and Manage groups.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryGroupVm {
    pub id: String,
    pub title: String,
    /// How many videos it has.
    pub count: i32,
}

/// One source of videos, such as a channel: a chip of the Media Catalog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoSourceVm {
    pub id: String,
    /// Its title, or its id when the plugin has none yet.
    pub title: String,
    /// How many videos it has.
    pub count: i32,
    /// Why its last read failed, in words; empty when it worked. Its videos are then the ones
    /// read before.
    pub problem: String,
    /// It was never read yet.
    pub loading: bool,
}

/// One video on the Media Catalog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoCardVm {
    /// The video's id in its plugin.
    pub id: String,
    pub plugin: String,
    pub title: String,
    /// The title runs right to left: it starts with an Arabic or a Hebrew letter.
    pub title_rtl: bool,
    /// The post's whole text.
    pub caption: String,
    /// Its source's title.
    pub source: String,
    /// Where it is posted when another source's post links to it, such as a channel's name;
    /// empty for the source's own.
    pub via: String,
    /// When it was posted, as a date: "May 14, 2026".
    pub posted: String,
    /// How long it plays: "0:06", "12:34", "1:02:03"; empty when not known.
    pub length: String,
    /// Its file's size, "1.4 GB"; empty when not known.
    pub size: String,
    /// Its quality as the player reads it, such as "Full HD" or "4K"; empty when not known.
    pub quality: String,
    #[serde(serialize_with = "mark::thumb")]
    pub thumbnail: Option<ImageRef>,
    /// The post's own page, to open in a browser.
    pub link: String,
    /// It has a file to download; else it can only be seen in the service's own app.
    pub downloadable: bool,
    /// It is saved in the player's videos folder.
    pub saved: bool,
    /// It is downloading now.
    pub downloading: bool,
}

/// One item of the top bar's tray. It says once what it is, how it looks, what it opens and
/// whether the bar shows it now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrayItemVm {
    /// Its stable name: network | audio | bluetooth | drives | vpn | os-updates | power |
    /// downloads | media | emulators | themes. The player's choice is saved by it.
    pub id: String,
    /// The kit's icon for it now, such as `wifi-3`, `volume-mute` or `download`. `battery` draws
    /// the battery with its level.
    pub icon: String,
    /// What the player calls it, such as "Internet".
    pub name: String,
    /// Its state in a few words: "Wi-Fi · Home", "65%", "2 running, 40%". The reason while its
    /// area can't be used, "Checking…" while it is read.
    pub text: String,
    /// status | shortcuts. Status items come first: the machine's areas and the downloads.
    /// Shortcuts open a page and have no state to watch.
    pub group: String,
    /// The player's choice for it: always (in the bar) | needed (in the bar only while it
    /// matters) | tray (only in the tray). An item the player never chose has its own default.
    pub show: String,
    /// The bar shows it now, by `show`, and only while its area can be used.
    pub in_bar: bool,
    /// Its area's state: loading | absent | unsupported | ready. An item with no area is ready.
    pub state: String,
    /// Why its area can't be used, for the player; empty otherwise.
    pub reason: String,
    /// Long work runs in it now: a download, a pairing, an eject.
    pub busy: bool,
    /// What opening it does: panel (the system panel `target`: network, sound, bluetooth or
    /// drives) | screen (the screen `target`, as Navigate names it) | settings (Settings, on the
    /// section `target`) | power (the power menu).
    pub opens: String,
    pub target: String,
    /// Its state for screen readers and tests: "wifi 3", "muted", "on 1", "18 charging".
    pub value: String,
}

impl AppView {
    /// The tray item `id`, for tests and tools. It panics when the tray doesn't have it.
    pub fn tray_item(&self, id: &str) -> &TrayItemVm {
        self.tray.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tray item {id} in {:?}", self.tray))
    }
}

/// "Send ratings": the results the player can send, to pick from, then the picked reports one
/// at a time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RatingsVm {
    /// It is open.
    pub open: bool,
    /// The results not sent yet whose list takes reports, in the order of their game's key.
    pub items: Vec<RatingItemVm>,
    /// A report is on screen, `preview`: the player says whether it goes.
    pub previewing: bool,
    pub preview: ReportPreviewVm,
}

/// A result the player can send.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RatingItemVm {
    /// The game's key, which the command `Ratings` `Pick` takes.
    pub game: String,
    pub title: String,
    /// "In game", "Main menu", "Intro logos" or "Doesn't start".
    pub result: String,
    /// The list it goes to, such as "shadPS4 compatibility list".
    pub list: String,
    pub picked: bool,
}

/// One report, all of it, as it will open in the browser.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReportPreviewVm {
    pub game: String,
    pub game_title: String,
    pub list: String,
    /// Where it opens, such as `github.com/owner/repo/issues/new`.
    pub destination: String,
    /// The report's title and its fields, each as "Label: value".
    pub title: String,
    pub body: String,
    /// What the player still does on the form, or empty.
    pub note: String,
    /// "1 of 3".
    pub step: String,
}

/// The machine's settings, from the system plugins. `areas` says what each system area is:
/// loading, absent, unsupported (with why) or ready. The rest is each ready area's data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemVm {
    /// Marah Launcher is the whole session, with no desktop behind it (the Marah Launcher session,
    /// Marah OS). A fact of the session only: Quit restarts the launcher, and Restart and Shut down
    /// ask by a second press, not in a dialog. It doesn't decide what the player can manage: the
    /// machine's controls show wherever the launcher runs, each by its area's state in `areas`.
    pub whole_screen: bool,
    pub own_os: bool,
    /// Marah OS started from its USB stick, which can install it.
    pub stick: bool,
    /// Every system area, always all of them, in the order of [`AREAS`].
    pub areas: Vec<AreaVm>,

    /// none | wired | wifi
    pub connection: String,
    /// The Wi-Fi network's or the wired connection's name.
    pub network_name: String,
    /// The Wi-Fi signal in bars, 0 to 4 (0 too when not on Wi-Fi).
    pub signal_bars: i32,
    pub wifi: Vec<WifiVm>,

    /// 0 to 100.
    pub volume: i32,
    pub muted: bool,
    pub outputs: Vec<AudioOutputVm>,

    pub bluetooth_on: bool,
    /// How many devices are connected.
    pub connected_devices: i32,
    pub devices: Vec<BluetoothDeviceVm>,

    pub battery_shown: bool,
    pub battery_percent: i32,
    pub battery_charging: bool,

    /// Marah OS's update: "" (not Marah OS) | current | checking | staged | failed.
    pub os_update: String,
    /// What to tell the player: "Restart to update to 2026.10.24".
    pub os_update_text: String,

    /// The disks Marah OS can be installed on (the USB stick only).
    pub disks: Vec<InstallDiskVm>,
    /// Long work going on, and work that just ended.
    pub jobs: Vec<SystemJobVm>,

    /// The first read of the drives isn't over: the list isn't known yet.
    pub drives_listing: bool,
    /// The Drives panel's drives: every drive, inside the PC or plugged in, mounted or not.
    pub drives: Vec<DriveItemVm>,
}

/// The system areas' names, in the order `SystemVm::areas` lists them.
pub const AREAS: [&str; 8] = ["network", "vpn", "bluetooth", "audio", "power", "os_updates", "os_install", "drives"];

impl SystemVm {
    /// The area named `name` (see [`AREAS`]), for tests and tools. It panics when the list
    /// doesn't have it: the list always holds every area.
    pub fn area(&self, name: &str) -> &AreaVm {
        self.areas.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("no area {name} in {:?}", self.areas))
    }
}

/// One system area, as its status icon and its rows show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AreaVm {
    /// network | vpn | bluetooth | audio | power | os_updates | os_install | drives
    pub name: String,
    /// loading | absent | unsupported | ready. loading: its first read isn't over. absent:
    /// nothing here manages it. unsupported: it can't be used here, and `reason` says why.
    /// ready: it works.
    pub state: String,
    /// Why it can't be used, for the player ("No Bluetooth adapter"). A ready area's reason
    /// says which of its actions it refuses (power: restart and shut down). Empty otherwise.
    pub reason: String,
    /// Long work runs in it now: a join, a scan, a pairing, an install, a mount.
    pub busy: bool,
}

impl AreaVm {
    /// The area works here (state ready), for tests and tools.
    pub fn ready(&self) -> bool {
        self.state == "ready"
    }
}

/// One drive of the Drives panel, with its actions as buttons.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DriveItemVm {
    /// The drive's id, for the commands Drive Mount, Unmount and Eject.
    pub drive: String,
    /// The drive's name, and what it is: "64.0 GB · 40.0 GB free · exfat", or "Not mounted".
    pub name: String,
    pub detail: String,
    /// Where it is mounted, for Open and Use for games. Empty while it isn't.
    pub path: String,
    /// internal | usb | card
    pub kind: String,
    /// How full it is, from 0 to 1; -1 when the system doesn't say, such as while it isn't
    /// mounted.
    pub used: f32,
    /// Its buttons, in order: open | use | mount | unmount | eject
    pub actions: Vec<String>,
    /// The action running on it now, one of `actions`; empty while none runs.
    pub busy: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WifiVm {
    pub ssid: String,
    /// 0 to 4.
    pub bars: i32,
    pub secured: bool,
    pub saved: bool,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioOutputVm {
    pub name: String,
    pub description: String,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BluetoothDeviceVm {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstallDiskVm {
    pub path: String,
    /// "512 GB".
    pub size: String,
    pub windows: bool,
    pub usb: bool,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemJobVm {
    /// Names it for cancelling.
    pub id: i32,
    /// join | scan | pair | install | mount | unmount | eject
    pub kind: String,
    /// The network's name, the device's address, the disk.
    pub target: String,
    /// running | done | failed
    pub state: String,
    /// 0 to 100, or -1 when not known.
    pub percent: i32,
    pub text: String,
    /// A finished install: Secure Boot's key screen comes at the restart.
    pub mok: bool,
    /// A finished install: the PC gets NVIDIA's driver on the installed system.
    pub nvidia_later: bool,
}

/// The most notices the core keeps: a new one drops the oldest.
pub const MAX_NOTICES: usize = 3;

/// What a notice tells the player: news (`Info`, the default), something that finished
/// (`Success`) or a problem (`Error`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeKind {
    #[default]
    Info,
    Success,
    Error,
}

impl NoticeKind {
    /// "info", "success" or "error", as the theme contract names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Error => "error",
        }
    }
}

/// One notice: "Download complete: Astro Bot. Install it from Downloads."
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoticeVm {
    /// Names the notice for `NoticeCmd::Dismiss` and `NoticeCmd::Open`.
    pub id: u64,
    pub text: String,
    pub kind: NoticeKind,
    /// The art of the game the notice is about.
    #[serde(serialize_with = "mark::thumb")]
    pub art: Option<ImageRef>,
    /// What clicking the notice opens, for example "Open Downloads". Empty for nothing.
    pub opens: String,
    /// The drive the notice is about, by its id: clicking it opens the Drives panel, not
    /// Notice Open. Empty for the other notices.
    pub drive: String,
}

/// A plugin's question at the start, with its two buttons: `Commands.answer-question`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuestionVm {
    pub title: String,
    pub text: String,
    /// The yes button, such as "Install".
    pub yes: String,
    /// The no button, such as "Not now".
    pub no: String,
}

/// "Install KytyPS5 to play Astro Bot?": what the player is asked before a first play
/// downloads an emulator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstallPromptVm {
    pub plugin: PluginId,
    /// The name of the program that downloads: `KytyPS5`.
    pub emulator: String,
    pub version: String,
    /// The game's title.
    pub game: String,
    /// The download's size, when the plan knows it.
    #[serde(rename = "size")]
    pub size_bytes: Option<u64>,
}

/// The fields whose contract form isn't their plain `serde` form, and the names that mark
/// them. A field marked with a name goes to the serializer as a newtype struct of that name,
/// which a JSON serializer passes through as the value inside. The UI host's serializer reads
/// the name.
pub mod mark {
    use serde::{Serialize, Serializer};

    use super::{GameCardVm, ImageRef};

    /// An `Option<ImageRef>` shown small: a cover, tile or icon. An empty image for none.
    pub const THUMB: &str = "vm.thumb";
    /// An `Option<ImageRef>` shown large: a background, logo or screenshot.
    pub const PICTURE: &str = "vm.picture";
    /// A card's cover: as [`THUMB`], cut as the struct's `platform` needs. It comes with
    /// `<field>-state`: `loading`, `ready` or `none`.
    pub const COVER: &str = "vm.cover";
    /// The Game Hub's cover: as [`PICTURE`], cut as the struct's `platform` needs.
    pub const COVER_PICTURE: &str = "vm.cover-picture";
    /// A color, as `0xAARRGGBB`.
    pub const COLOR: &str = "vm.color";
    /// An `Option` that comes with `has-<field>`. When it is `None` the field is left out.
    pub const HAS: &str = "vm.has";
    /// A long list of game cards, which the host changes in place.
    pub const CARDS: &str = "vm.cards";

    /// A value under a mark's name.
    struct Marked<'a, T: ?Sized>(&'static str, &'a T);

    impl<T: Serialize + ?Sized> Serialize for Marked<'_, T> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_newtype_struct(self.0, self.1)
        }
    }

    pub(crate) fn thumb<S: Serializer>(image: &Option<ImageRef>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(THUMB, image)
    }

    pub(crate) fn thumbs<S: Serializer>(images: &[ImageRef], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(images.iter().map(|image| Marked(THUMB, image)))
    }

    pub(crate) fn picture<S: Serializer>(image: &Option<ImageRef>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(PICTURE, image)
    }

    pub(crate) fn pictures<S: Serializer>(images: &[ImageRef], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(images.iter().map(|image| Marked(PICTURE, image)))
    }

    pub(crate) fn has_picture<S: Serializer>(image: &Option<ImageRef>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(HAS, &image.as_ref().map(|image| Marked(PICTURE, image)))
    }

    pub(crate) fn cover<S: Serializer>(image: &Option<ImageRef>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(COVER, image)
    }

    pub(crate) fn cover_picture<S: Serializer>(image: &Option<ImageRef>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(COVER_PICTURE, image)
    }

    /// Transparent for none: the theme draws it in its neutral look.
    pub(crate) fn color<S: Serializer>(rgb: &Option<[u8; 3]>, s: S) -> Result<S::Ok, S::Error> {
        let argb = rgb.map_or(0, |[r, g, b]| 0xff00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
        s.serialize_newtype_struct(COLOR, &argb)
    }

    pub(crate) fn has<T: Serialize, S: Serializer>(value: &Option<T>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(HAS, value)
    }

    pub(crate) fn cards<S: Serializer>(cards: &[GameCardVm], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(CARDS, cards)
    }

    /// A list position, -1 for none.
    pub(crate) fn index<S: Serializer>(index: &Option<usize>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(index.map_or(-1, |i| i as i64))
    }

    /// Text, "" for none.
    pub(crate) fn text<S: Serializer>(text: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(text.as_deref().unwrap_or_default())
    }

    /// A count as text, "" for none.
    pub(crate) fn count_text<S: Serializer>(count: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&count.map(|n| n.to_string()).unwrap_or_default())
    }

    /// The value as JSON text, "" for none.
    pub(crate) fn json_text<T: Serialize, S: Serializer>(value: &T, s: S) -> Result<S::Ok, S::Error> {
        let json = serde_json::to_value(value).map_err(serde::ser::Error::custom)?;
        s.serialize_str(&if json.is_null() { String::new() } else { json.to_string() })
    }
}
