//! The Library's and the Catalog's grids: what the player asked for (a [`GridQuery`]: the
//! search, the filters, the sort and how many pages show), and the games that answer it, read
//! from the library, the downloads and the play times. The reads are pure: the view, the
//! prefetch and the store's descriptions of the Catalog's page all ask the same question the
//! same way.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use launcher_api::{CompatLevel, GameKey};
use launcher_ui_api::{FilterVm, LibraryVm};

use crate::app::Grid;
use crate::game_groups::{GameGroups, ThisPc};
use crate::library::{Entry, LibrarySnapshot};
use crate::ownership::Ownership;
use crate::releases::Offer;
use crate::search::{Name, Other, Query, Rank};
use crate::sessions::PlayTimes;

/// How many more games a Library or Catalog page shows each time.
pub const GRID_PAGE: usize = 60;

/// How many of the player's last searches the core keeps.
pub const RECENT_SEARCHES: usize = 8;

/// How many of the best matches of a search the view names, for a theme's row of them.
pub const BEST_MATCHES: usize = 5;

/// A filter the player turns on or off, shown among a grid's systems. Its text, for a theme, is
/// its chip's id: its name in lower case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridFilter {
    /// "In-game": only games that reach gameplay. The Catalog's only.
    InGame,
    /// "Installed": in the Catalog, the offers of the games the player has.
    Installed,
    /// "Hidden": only the games the player hid; else the Catalog leaves them out.
    Hidden,
}

impl GridFilter {
    /// Its chip's id.
    pub fn as_str(self) -> &'static str {
        match self {
            GridFilter::InGame => "ingame",
            GridFilter::Installed => "installed",
            GridFilter::Hidden => "hidden",
        }
    }
}

/// A press on one of a grid's system chips: a system (a platform label, such as `PS5`), or a
/// filter, which the press turns on or off. It reads and writes as the chip's id: `"PS5"`,
/// `"ingame"`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum SystemChoice {
    Filter(GridFilter),
    System(String),
}

/// How a grid is sorted. Its text, for a theme, is its name in lower case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Title,
    /// Last played first.
    Played,
    /// Largest first.
    Size,
    Smallest,
    Rating,
    /// Newest first.
    Release,
    /// Furthest it runs first.
    Compat,
    /// Newest in the catalog first.
    Added,
}

impl Sort {
    #[cfg(test)]
    const ALL: [Sort; 8] =
        [Sort::Title, Sort::Played, Sort::Size, Sort::Smallest, Sort::Rating, Sort::Release, Sort::Compat, Sort::Added];

    /// Its name, as a theme reads and sends it.
    pub fn as_str(self) -> &'static str {
        match self {
            Sort::Title => "title",
            Sort::Played => "played",
            Sort::Size => "size",
            Sort::Smallest => "smallest",
            Sort::Rating => "rating",
            Sort::Release => "release",
            Sort::Compat => "compat",
            Sort::Added => "added",
        }
    }
}

/// A grid's search, filters, sort and pages.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GridQuery {
    pub grid: Grid,
    pub query: String,
    pub system: Option<String>,
    /// Only games that reach gameplay: the community's result or the player's own.
    pub ingame: bool,
    /// Only the games the player has: in the Catalog, the offers of installed games.
    pub installed: bool,
    /// Only the games the player hid; else the Catalog leaves them out.
    pub hidden: bool,
    pub genre: Option<String>,
    pub sort: Sort,
    /// How many games show: pages of [`GRID_PAGE`], more as the player scrolls.
    pub shown: usize,
}

impl GridQuery {
    /// The Library's: by title.
    pub fn library() -> Self {
        Self {
            grid: Grid::Library,
            query: String::new(),
            system: None,
            ingame: false,
            installed: false,
            hidden: false,
            genre: None,
            sort: Sort::Title,
            shown: GRID_PAGE,
        }
    }

    /// The Catalog's: newest added first.
    pub fn catalog() -> Self {
        Self { grid: Grid::Catalog, sort: Sort::Added, ..Self::library() }
    }

    /// A system, or a filter to turn on or off; `None` clears the system and every filter.
    pub fn set_system(&mut self, choice: Option<SystemChoice>) {
        match choice {
            Some(SystemChoice::System(system)) => self.system = Some(system),
            Some(SystemChoice::Filter(GridFilter::InGame)) => self.ingame = !self.ingame,
            Some(SystemChoice::Filter(GridFilter::Installed)) => self.installed = !self.installed,
            Some(SystemChoice::Filter(GridFilter::Hidden)) => self.hidden = !self.hidden,
            None => {
                self.system = None;
                self.ingame = false;
                self.installed = false;
                self.hidden = false;
            }
        }
    }

    /// The grid's games, searched, filtered and sorted, with the filters' chips.
    pub fn games<'a>(&self, data: &GridData<'a>) -> GridGames<'a> {
        match data.catalog_games.filter(|_| self.grid == Grid::Catalog) {
            Some(kept) => kept.games(self, data),
            None => games(self, data),
        }
    }

    /// The games on the shown pages, in order.
    pub fn page(&self, data: &GridData) -> Vec<GameKey> {
        self.games(data).shown.into_iter().take(self.shown).map(|e| e.key.clone()).collect()
    }
}

/// What a grid reads.
pub(crate) struct GridData<'a> {
    pub library: &'a LibrarySnapshot,
    /// The system each platform's chip is: see [`SystemOf`].
    pub system_of: SystemOf,
    pub ownership: &'a Ownership<'a>,
    pub plays: &'a PlayTimes,
    /// The Catalog shows its "Hidden" filter: no catalog plugin turned it off.
    pub hidden_filter: bool,
    /// What this PC runs, for each game's best version.
    pub pc: ThisPc,
    /// The Catalog's games as its last query found them; `None` to search every time.
    pub catalog_games: Option<&'a CatalogGames>,
}

/// The Catalog's games as its last query found them, for the next query over the same inputs:
/// a new page, a move or a render reads them, and only a change of what the Catalog shows
/// searches its thousands of games again.
#[derive(Debug, Default)]
pub(crate) struct CatalogGames {
    kept: Mutex<Option<Arc<(Asked, Found)>>>,
    /// How many times the Catalog's query ran ([`crate::CoreTimings::catalog_searches`]).
    pub searches: AtomicU64,
    /// For tests: each answer kept is checked against a new query, which must find the same
    /// ([`crate::Core::check_partial_views`]). It finds an input [`Asked`] misses.
    pub check: AtomicBool,
}

/// Everything the Catalog's query reads, except how many pages show. The same `Asked` finds
/// the same games. The shared parts compare by identity, the rest by value; a game's details count through
/// [`LibrarySnapshot::games_rev`], which a new Library counts too.
#[derive(Debug)]
struct Asked {
    query: GridQuery,
    offers: Arc<crate::library::Offers>,
    groups: Arc<GameGroups>,
    community: Arc<HashMap<GameKey, launcher_api::CompatInfo>>,
    games_rev: u64,
    hidden: HashSet<GameKey>,
    results: HashMap<GameKey, CompatLevel>,
    /// Of each download, what says which game it installed: its id, offer, emulator and source.
    jobs: Vec<(String, GameKey, launcher_api::PluginId, launcher_api::HostPath)>,
    /// Of each game install, its installer, source and the game it installed once done.
    installs: Vec<(launcher_api::PluginId, launcher_api::HostPath, Option<String>)>,
    /// Only the Played sort reads them.
    plays: Option<PlayTimes>,
    hidden_filter: bool,
    system_of: HashMap<String, String>,
    pc: ThisPc,
}

impl Asked {
    fn new(query: &GridQuery, data: &GridData) -> Self {
        let library = data.library;
        let owned = data.ownership;
        Asked {
            query: GridQuery { shown: 0, ..query.clone() },
            offers: library.offers.clone(),
            groups: library.groups.clone(),
            community: library.community.clone(),
            games_rev: library.games_rev,
            hidden: library.hidden.clone(),
            results: library.results.clone(),
            jobs: owned
                .jobs()
                .values()
                .map(|j| (j.id.clone(), j.offer.clone(), j.emulator.clone(), j.source.clone()))
                .collect(),
            installs: owned
                .installs()
                .jobs
                .values()
                .map(|g| {
                    let done = g.installed.as_ref().filter(|_| g.phase == crate::game_installs::GamePhase::Done);
                    (g.plugin.clone(), g.source.clone(), done.map(|i| i.title.clone()))
                })
                .collect(),
            plays: (query.sort == Sort::Played).then(|| data.plays.clone()),
            hidden_filter: data.hidden_filter,
            system_of: data.system_of.0.as_ref().clone(),
            pc: data.pc.clone(),
        }
    }
}

impl PartialEq for Asked {
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query
            && Arc::ptr_eq(&self.offers, &other.offers)
            && Arc::ptr_eq(&self.groups, &other.groups)
            && Arc::ptr_eq(&self.community, &other.community)
            && self.games_rev == other.games_rev
            && self.hidden == other.hidden
            && self.results == other.results
            && self.jobs == other.jobs
            && self.installs == other.installs
            && self.plays == other.plays
            && self.hidden_filter == other.hidden_filter
            && self.system_of == other.system_of
            && self.pc == other.pc
    }
}

/// The Catalog's games as a query found them, by key: [`GridGames`] without the borrows.
#[derive(Debug, PartialEq)]
struct Found {
    shown: Vec<GameKey>,
    versions: Vec<(GameKey, Vec<GameKey>)>,
    all: usize,
    systems: Vec<FilterVm>,
    genres: Vec<FilterVm>,
}

impl Found {
    fn of(games: &GridGames) -> Self {
        let keys = |offers: &[&Offer]| offers.iter().map(|o| o.entry.key.clone()).collect();
        let mut versions: Vec<(GameKey, Vec<GameKey>)> =
            games.versions.iter().map(|(k, offers)| ((*k).clone(), keys(offers))).collect();
        versions.sort_by(|a, b| a.0.cmp(&b.0));
        Found {
            shown: games.shown.iter().map(|e| e.key.clone()).collect(),
            versions,
            all: games.all,
            systems: games.systems.clone(),
            genres: games.genres.clone(),
        }
    }

    /// The games found, read from `library`'s offers, which they were found in.
    fn games<'a>(&self, library: &'a LibrarySnapshot) -> GridGames<'a> {
        let offers = &library.offers;
        GridGames {
            shown: self.shown.iter().filter_map(|k| offers.get(k)).map(|o| &o.entry).collect(),
            versions: self
                .versions
                .iter()
                .filter_map(|(k, list)| {
                    let card = offers.get(k)?;
                    Some((&card.entry.key, list.iter().filter_map(|k| offers.get(k)).collect()))
                })
                .collect(),
            all: self.all,
            systems: self.systems.clone(),
            genres: self.genres.clone(),
        }
    }
}

impl CatalogGames {
    /// The Catalog's games for `query` over `data`: the ones found last while nothing they
    /// were found from changed, else a new query's.
    fn games<'a>(&self, query: &GridQuery, data: &GridData<'a>) -> GridGames<'a> {
        let asked = Asked::new(query, data);
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(kept) = kept.filter(|kept| kept.0 == asked) {
            if self.check.load(Ordering::Relaxed) {
                let found = Found::of(&games(query, data));
                assert_eq!(kept.1, found, "the Catalog's kept games aren't what its query finds now");
            }
            return kept.1.games(data.library);
        }
        self.searches.fetch_add(1, Ordering::Relaxed);
        let found = games(query, data);
        *self.kept.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new((asked, Found::of(&found))));
        found
    }
}

/// The system a game's platform shows under in the grids' chips and Home: the system of its
/// plugin for a console of an emulator that groups several (`RETRO` for `NES`), else the
/// platform itself.
#[derive(Clone, Debug, Default)]
pub(crate) struct SystemOf(Arc<HashMap<String, String>>);

impl SystemOf {
    /// From each platform of a group, and the group's system.
    pub fn new(groups: HashMap<String, String>) -> Self {
        Self(Arc::new(groups))
    }

    pub fn of<'a>(&'a self, platform: &'a str) -> &'a str {
        self.0.get(platform).map_or(platform, String::as_str)
    }
}

/// A grid's games, searched, filtered and sorted, before paging, with the filters' chips.
pub(crate) struct GridGames<'a> {
    pub shown: Vec<&'a Entry>,
    /// In the Catalog's "All", the versions each card stands for, by the card's key, the best for
    /// this PC first. Only a card of two or more versions has them (see [`one_per_game`]).
    pub versions: HashMap<&'a GameKey, Vec<&'a Offer>>,
    /// How many games there are before the search and the filters.
    pub all: usize,
    pub systems: Vec<FilterVm>,
    pub genres: Vec<FilterVm>,
}

/// The games beside `game`, at most `most`: in Home's row, one each side; in the Library's or
/// the Catalog's grid, one each side and the ones above and below, when the grid said how many
/// columns it has.
pub(crate) fn neighbours(
    data: &GridData,
    library: &GridQuery,
    catalog: &GridQuery,
    columns: &HashMap<Grid, usize>,
    game: &GameKey,
    most: usize,
) -> Vec<GameKey> {
    let mut found: Vec<GameKey> = Vec::new();
    // In the Catalog's "All", the card of the game `game` is a version of.
    let groups = &data.library.groups;
    let card = |k: &GameKey| k == game || groups.game(k).is_some_and(|g| groups.game(game) == Some(g));
    let mut around = |list: Vec<&GameKey>, steps: &[isize]| {
        let Some(at) = list.iter().position(|k| card(k)) else { return };
        for step in steps {
            if let Some(key) = at.checked_add_signed(*step).and_then(|i| list.get(i))
                && !card(key)
                && !found.contains(key)
            {
                found.push((*key).clone());
            }
        }
    };
    // An offer is in the Catalog's grid; a game of the Library is in Home's row too.
    let query = if data.library.offer(game).is_some() {
        catalog
    } else {
        around(data.library.library().map(|e| &e.key).collect(), &[1, -1]);
        library
    };
    let games = query.games(data);
    let keys: Vec<&GameKey> = games.shown.iter().take(query.shown).map(|e| &e.key).collect();
    match columns.get(&query.grid).copied().filter(|c| *c > 1) {
        Some(c) => around(keys, &[1, -1, c as isize, -(c as isize)]),
        None => around(keys, &[1, -1]),
    }
    found.truncate(most);
    found
}

/// The Catalog's grid as kept off the Catalog, with the count of the catalog read it was built
/// over. Only the Catalog builds its grid: on another screen the kept one stands, so the view
/// doesn't search and sort every offer again on each render.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShownGrid(Option<(u64, std::sync::Arc<LibraryVm>)>);

impl ShownGrid {
    /// The grid to show: the kept one, while another screen is on; `None` to build it now.
    pub fn get(&self, on_screen: bool) -> Option<LibraryVm> {
        self.0.as_ref().filter(|_| !on_screen).map(|(_, grid)| grid.as_ref().clone())
    }

    /// Keeps `grid`, built over catalog read `read`, unless the kept one is from a later read.
    pub fn keep(&mut self, read: u64, grid: LibraryVm) {
        if self.0.as_ref().is_none_or(|(kept, _)| *kept <= read) {
            self.0 = Some((read, std::sync::Arc::new(grid)));
        }
    }

    /// A grid is kept.
    pub fn kept(&self) -> bool {
        self.0.is_some()
    }

    /// Forgets the last grid: the Catalog went.
    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// The genres a store's catalog gives the game.
fn genres_of(library: &LibrarySnapshot, key: &GameKey) -> Vec<String> {
    library.meta(key).map(|(_, m)| m.genres.clone()).unwrap_or_default()
}

/// The fixed genres of a game a catalog offers (see [`crate::releases::GENRES`]), from its
/// releases' genre words, a store's genres and its releases' store data.
fn offer_genres(library: &LibrarySnapshot, offer: &Offer) -> Vec<String> {
    let store = library.meta(&offer.entry.key).map(|(_, m)| &m.genres);
    let release = crate::releases::metadata_of(offer).map(|m| &m.genres);
    let words: Vec<&str> = offer
        .releases
        .iter()
        .map(|r| r.fact_text(launcher_api::FactKind::Genre))
        .chain(store.into_iter().chain(release).flatten().map(String::as_str))
        .collect();
    crate::releases::genres_in(&words).into_iter().map(str::to_owned).collect()
}

/// How far a game gets, for the "In-game" filter and the sort: the player's own result first,
/// then the community's (for an offer, see [`crate::game_groups::player_result`] and
/// [`crate::game_groups::community`]).
fn reach(library: &LibrarySnapshot, owned: &Ownership, offer: Option<&Offer>, key: &GameKey) -> CompatLevel {
    let level = match offer {
        Some(offer) => crate::game_groups::player_result(library, owned, offer)
            .or_else(|| crate::game_groups::community(library, owned, offer).map(|c| c.level)),
        None => library.result(key).or_else(|| library.detail(key).and_then(|d| d.compat.as_ref()).map(|c| c.level)),
    };
    level.unwrap_or(CompatLevel::Unknown)
}

fn games<'a>(query: &GridQuery, data: &GridData<'a>) -> GridGames<'a> {
    let library = data.library;
    let owned = data.ownership;
    let catalog = query.grid == Grid::Catalog;
    let offers = &library.offers;
    let entries: Vec<&Entry> =
        if catalog { library.offers.iter().map(|o| &o.entry).collect() } else { library.library().collect() };
    // The Catalog's hidden games: out, but for the "Hidden" filter, which shows only them. With
    // the filter turned off in the catalog's settings, its chip goes and it doesn't apply.
    let hidden_filter = catalog && data.hidden_filter;
    let only_hidden = hidden_filter && query.hidden;
    let is_hidden = |e: &Entry| catalog && offers.get(&e.key).is_some_and(|o| hidden_offer(library, o));
    // The cards the player sees: under "All", one per game; under a system, that system's.
    let groups = &library.groups;
    let in_view = |e: &&Entry| query.system.as_ref().is_none_or(|s| data.system_of.of(&e.summary.platform) == s);
    // A game's versions this view shows: in the Catalog, the hidden ones only under "Hidden".
    let versions_of = |key: &'a GameKey| -> Vec<&'a Offer> {
        let versions = groups.versions(key).iter().filter_map(|k| offers.get(k));
        versions.filter(|o| !catalog || hidden_offer(library, o) == only_hidden).collect()
    };
    let cards =
        |list: Vec<&Entry>| if catalog && query.system.is_none() { card_count(groups, &list) } else { list.len() };
    let hidden: Vec<&Entry> = entries.iter().copied().filter(|e| is_hidden(e)).filter(in_view).collect();
    let entries: Vec<&Entry> = entries.into_iter().filter(|e| is_hidden(e) == only_hidden).collect();
    // How many games there are before the search and the filters: hidden ones count nowhere.
    let all = if catalog { card_count(groups, &entries) } else { entries.len() };
    // The Library's chips are the store's genres; the Catalog's are the fixed genres. Read once
    // a game: the search reads them too.
    let genre_cache: std::cell::RefCell<HashMap<&GameKey, Vec<String>>> = Default::default();
    let genres_of_entry = |e: &'a Entry| -> Vec<String> {
        if let Some(genres) = genre_cache.borrow().get(&e.key) {
            return genres.clone();
        }
        let genres = match offers.get(&e.key) {
            Some(o) if catalog => offer_genres(library, o),
            _ => genres_of(library, &e.key),
        };
        genre_cache.borrow_mut().insert(&e.key, genres.clone());
        genres
    };
    let search = Query::new(&query.query);
    // How well a game matches the search (see [`crate::search::score`]): in the Catalog, its
    // best release, with every word in that one release.
    let score = |e: &'a Entry, typos: bool| -> Option<Rank> {
        if search.is_empty() {
            return Some(Rank::default());
        }
        let title = Name::of(&e.summary.title);
        let publisher = library.meta(&e.key).map(|(_, m)| m.publisher.as_str()).unwrap_or_default();
        let genres = || genres_of_entry(e);
        match offers.get(&e.key) {
            Some(o) => o
                .releases
                .iter()
                .filter_map(|r| {
                    let ids = std::iter::once(r.title_id.as_str()).chain(r.title_ids.iter().map(String::as_str));
                    let own = r.fact_text(launcher_api::FactKind::Publisher);
                    let other = Other::new([own, publisher, &r.region, &r.version].into_iter().chain(ids));
                    // A release's own title, when it isn't the game's.
                    let release = (r.title != e.summary.title).then(|| Name::of(&r.title));
                    let names: Vec<&Name> = std::iter::once(&*title).chain(release.as_deref()).collect();
                    crate::search::score(&search, &names, &other, &genres, typos)
                })
                .max(),
            None => {
                let title_id = e.summary.title_id.as_deref().unwrap_or_default();
                crate::search::score(&search, &[&title], &Other::new([title_id, publisher]), &genres, typos)
            }
        }
    };
    let scored = |typos: bool| -> Vec<(&'a Entry, Rank)> {
        entries.iter().filter_map(|e| score(e, typos).map(|s| (*e, s))).collect()
    };
    // Near spellings only when nothing matches as typed.
    let mut found = scored(false);
    let typos = found.is_empty() && !search.is_empty();
    if typos {
        found = scored(true);
    }
    // The hidden games the search finds, as the "Hidden" filter shows them.
    let hidden_count = cards(hidden.into_iter().filter(|e| score(e, typos).is_some()).collect());
    let scores: HashMap<&GameKey, Rank> = found.iter().map(|(e, s)| (&e.key, *s)).collect();
    let searched: Vec<&Entry> = found.into_iter().map(|(e, _)| e).collect();
    // Systems count what the search leaves; genres count what the system leaves too. The
    // Catalog's "All" counts its cards, one per game; a system counts that system's versions.
    // A filter counts the cards it shows: in the system shown, one per game under "All".
    let all_count = if catalog { card_count(groups, &searched) } else { searched.len() };
    let mut systems =
        vec![FilterVm { id: String::new(), label: "All".into(), count: all_count, on: query.system.is_none() }];
    for e in &searched {
        let system = data.system_of.of(&e.summary.platform);
        match systems.iter_mut().find(|s| s.id == system) {
            Some(s) => s.count += 1,
            None => systems.push(FilterVm {
                id: system.to_owned(),
                label: system.to_owned(),
                count: 1,
                on: query.system.as_deref() == Some(system),
            }),
        }
    }
    // The chips after "All" go by their label, A to Z in any case, whatever game sorts first.
    systems[1..].sort_by_cached_key(|s| (s.label.to_lowercase(), s.id.clone()));
    let level = |e: &Entry| reach(library, owned, offers.get(&e.key), &e.key);
    let ingame = cards(searched.iter().copied().filter(in_view).filter(|e| level(e) >= CompatLevel::Ingame).collect());
    // The Catalog's only: the Library's games are the player's own. Shown once a game has a
    // result to filter by.
    let only_ingame = catalog && query.ingame;
    if catalog && (ingame > 0 || query.ingame) {
        systems.push(FilterVm {
            id: GridFilter::InGame.as_str().into(),
            label: "In-game".into(),
            count: ingame,
            on: query.ingame,
        });
    }
    // The Catalog's offers of the games the player has.
    let installed = |e: &Entry| offers.get(&e.key).is_some_and(|o| owned.installed_game(o).is_some());
    let installed_count =
        if catalog { cards(searched.iter().copied().filter(in_view).filter(|e| installed(e)).collect()) } else { 0 };
    if installed_count > 0 || (catalog && query.installed) {
        systems.push(FilterVm {
            id: GridFilter::Installed.as_str().into(),
            label: "Installed".into(),
            count: installed_count,
            on: query.installed,
        });
    }
    if hidden_filter && (hidden_count > 0 || query.hidden) {
        systems.push(FilterVm {
            id: GridFilter::Hidden.as_str().into(),
            label: "Hidden".into(),
            count: hidden_count,
            on: query.hidden,
        });
    }
    let in_system: Vec<&Entry> = searched
        .into_iter()
        .filter(in_view)
        .filter(|e| !only_ingame || level(e) >= CompatLevel::Ingame)
        .filter(|e| !catalog || !query.installed || installed(e))
        .collect();
    // The Catalog's "All": one card per game, of the versions the filters leave.
    let (in_system, mut versions) = if catalog && query.system.is_none() {
        one_per_game(data, &versions_of, in_system)
    } else {
        (in_system, HashMap::new())
    };
    let chips: HashMap<&GameKey, Vec<String>> = in_system.iter().map(|e| (&e.key, genres_of_entry(e))).collect();
    let chips_of = |e: &Entry| chips.get(&e.key).map(Vec::as_slice).unwrap_or_default();
    let mut genre_counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in &in_system {
        for g in chips_of(e).iter().cloned() {
            *genre_counts.entry(g).or_default() += 1;
        }
    }
    let mut genres: Vec<FilterVm> = genre_counts
        .into_iter()
        .map(|(g, count)| FilterVm { on: query.genre.as_ref() == Some(&g), label: g.clone(), id: g, count })
        .collect();
    genres.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.cmp(&b.label)));
    genres.insert(
        0,
        FilterVm { id: String::new(), label: "All genres".into(), count: in_system.len(), on: query.genre.is_none() },
    );
    let mut shown: Vec<&Entry> =
        in_system.into_iter().filter(|e| query.genre.as_ref().is_none_or(|g| chips_of(e).contains(g))).collect();
    let size = |e: &Entry| -> Option<u64> {
        match offers.get(&e.key) {
            Some(o) => owned.best_release(o).size_bytes,
            None => library.detail(&e.key).and_then(|d| d.details.size_bytes),
        }
    };
    // A game's newest version counts, of the ones this view shows: in "All", the versions its
    // card stands for.
    let added = |e: &'a Entry| {
        let newest = |list: &[&Offer]| list.iter().map(|o| o.releases[0].added.clone()).max();
        match versions.get(&e.key) {
            Some(card) => newest(card),
            None => newest(&versions_of(&e.key)),
        }
        .unwrap_or_default()
    };
    // The catalog's own date of its best release first, then the store's, then the year.
    let released = |e: &Entry| {
        let catalog = offers.get(&e.key).and_then(|o| crate::releases::release_day(owned.best_release(o)));
        let store = || library.meta(&e.key).and_then(|(_, m)| crate::releases::date_key(&m.release));
        catalog.or_else(store).or_else(|| e.summary.release_year.map(|y| y.to_string())).unwrap_or_default()
    };
    match query.sort {
        Sort::Played => shown.sort_by_key(|e| std::cmp::Reverse(data.plays.of(&e.key).last)),
        Sort::Size => shown.sort_by_key(|e| std::cmp::Reverse(size(e))),
        // Smallest first; a game whose size isn't known goes last.
        Sort::Smallest => shown.sort_by_key(|e| size(e).unwrap_or(u64::MAX)),
        // Top rated, newest, and best running first; a game without one goes last.
        Sort::Rating => shown.sort_by(|a, b| {
            let score = |e: &Entry| library.meta(&e.key).and_then(|(_, m)| m.rating).map_or(-1.0, |r| r.score);
            score(b).total_cmp(&score(a))
        }),
        Sort::Release => shown.sort_by_cached_key(|e| std::cmp::Reverse(released(e))),
        Sort::Compat => shown.sort_by_cached_key(|e| std::cmp::Reverse(level(e))),
        Sort::Added => shown.sort_by_cached_key(|e| std::cmp::Reverse(added(e))),
        Sort::Title => shown.sort_by_cached_key(|e| e.summary.title.to_lowercase()),
    }
    // A search ranks the games: the best matches first, the sort orders the ones that match
    // as well.
    if !search.is_empty() {
        shown.sort_by_key(|e| std::cmp::Reverse(scores.get(&e.key).copied().unwrap_or_default()));
    }
    versions.retain(|_, versions| versions.len() > 1);
    GridGames { shown, versions, all, systems, genres }
}

/// The player hid `offer` from the Catalog, in Marah Launcher or in its store (Steam's Hidden
/// collection).
pub(crate) fn hidden_offer(library: &LibrarySnapshot, offer: &Offer) -> bool {
    library.hidden(&offer.entry.key) || (!offer.releases.is_empty() && offer.releases.iter().all(|r| r.hidden))
}

/// How many cards `entries` make in the Catalog's "All": one per game.
fn card_count(groups: &GameGroups, entries: &[&Entry]) -> usize {
    let mut games = HashSet::new();
    entries.iter().filter(|e| groups.game(&e.key).is_none_or(|g| games.insert(g))).count()
}

/// `entries` with one card per game, and the versions each card stands for. A game's versions
/// are the ones this view shows (`versions_of`), whatever the search and the filters leave; the
/// best for this PC first (see [`crate::game_groups::best_first`]). Its card is, of its versions
/// among `entries`, the one the player has installed, else the best.
fn one_per_game<'a>(
    data: &GridData<'a>,
    versions_of: &dyn Fn(&'a GameKey) -> Vec<&'a Offer>,
    entries: Vec<&'a Entry>,
) -> (Vec<&'a Entry>, HashMap<&'a GameKey, Vec<&'a Offer>>) {
    let groups = &data.library.groups;
    let listed: HashSet<&GameKey> = entries.iter().map(|e| &e.key).collect();
    let mut games = HashSet::new();
    let mut cards: HashMap<&'a GameKey, Vec<&'a Offer>> = HashMap::new();
    for e in &entries {
        if !groups.game(&e.key).is_some_and(|g| games.insert(g)) {
            continue;
        }
        let best = crate::game_groups::best_first(data.library, data.ownership, &data.pc, &versions_of(&e.key));
        let picks: Vec<&'a Offer> = best.iter().map(|v| v.offer).filter(|o| listed.contains(&o.entry.key)).collect();
        let installed = picks.iter().find(|o| data.ownership.installed_game(o).is_some());
        let card = installed.unwrap_or(&picks[0]);
        cards.insert(&card.entry.key, best.into_iter().map(|v| v.offer).collect());
    }
    let shown = entries.into_iter().filter(|e| groups.game(&e.key).is_none() || cards.contains_key(&e.key)).collect();
    (shown, cards)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use launcher_api::{GameSummary, PluginId, Release};

    use super::*;
    use crate::changes::{Changes, Notifier};
    use crate::game_installs::InstallsSnapshot;
    use crate::library::{LibrarySubsystem, Records};

    fn key(text: &str) -> GameKey {
        text.parse().unwrap()
    }

    fn entry(key_text: &str, title: &str, platform: &str) -> Entry {
        let key = key(key_text);
        let summary = GameSummary {
            id: key.local.clone(),
            title: title.into(),
            platform: platform.into(),
            cover: None,
            tags: Vec::new(),
            release_year: None,
            title_id: None,
            content_id: None,
        };
        Entry { key, summary }
    }

    fn offer(key_text: &str, title: &str, added: &str, size: u64) -> Offer {
        let release = Release {
            id: format!("{key_text}-r"),
            title: title.into(),
            platform: "PS5".into(),
            added: added.into(),
            size_bytes: Some(size),
            ..Release::default()
        };
        Offer {
            entry: entry(key_text, title, "PS5"),
            emulator: PluginId::new("emu").unwrap(),
            catalog: "cat/ps5".into(),
            releases: vec![crate::ReleaseHead::of(&release)],
        }
    }

    /// A library of `games` with `offers`, and the player's hidden games.
    fn library(games: Vec<Entry>, offers: Vec<Offer>, hidden: &[&str]) -> LibrarySnapshot {
        let config = Arc::new(crate::ConfigService::in_memory());
        let notifier = Notifier::new(Changes::new(), crate::EventBus::default());
        let library = LibrarySubsystem::new(Records::new(config), notifier);
        library.set_library(games, HashMap::new(), Vec::new());
        let mut snapshot = library.snapshot();
        snapshot.groups = Arc::new(GameGroups::new(&offers));
        snapshot.offers = Arc::new(offers.into());
        snapshot.hidden = hidden.iter().map(|k| k.parse().unwrap()).collect();
        snapshot
    }

    /// [`library`] of `games` and `offers`, none hidden.
    fn library_with(games: Vec<Entry>, offers: Vec<Offer>) -> LibrarySnapshot {
        library(games, offers, &[])
    }

    /// An offer of `title` on `console` from emulator `emulator`, released in 2024.
    fn version(key_text: &str, title: &str, console: &str, emulator: &str, added: &str) -> Offer {
        let mut offer = offer(key_text, title, added, 1);
        offer.entry.summary.platform = console.into();
        offer.emulator = PluginId::new(emulator).unwrap();
        offer.releases[0].platform = console.into();
        offer.releases[0].facts.push(launcher_api::Fact::new(launcher_api::FactKind::ReleaseDate, "Released", "2024"));
        offer
    }

    /// Astro Bot on PS5 (newest) and PC, and Quest on PS4.
    fn astro_on_two_consoles() -> LibrarySnapshot {
        library(
            Vec::new(),
            vec![
                version("cat:astro-ps5", "Astro Bot", "PS5", "kyty", "2026-10-03"),
                version("cat:astro-pc", "Astro Bot", "PC", "pc", "2026-10-01"),
                version("cat:quest", "Quest", "PS4", "shad", "2026-10-02"),
            ],
            &[],
        )
    }

    /// The emulators of [`astro_on_two_consoles`]: the PC's needs nothing, KytyPS5 the most.
    fn this_pc() -> ThisPc {
        use crate::game_groups::{EmulatorFit, Speed};
        let fit = |recommends| EmulatorFit { speed: Speed::Good, recommends };
        ThisPc {
            system: Some(launcher_api::Platform::Linux),
            emulators: HashMap::from([
                (PluginId::new("kyty").unwrap(), fit([75, 145, 12])),
                (PluginId::new("shad").unwrap(), fit([35, 70, 8])),
                (PluginId::new("pc").unwrap(), fit([0; 3])),
            ]),
        }
    }

    /// The keys `query` shows, and its chips as (id, count), with `pc`.
    fn shown_with(library: &LibrarySnapshot, query: &GridQuery, pc: ThisPc) -> (Vec<String>, Vec<(String, usize)>) {
        let (jobs, installs, plays) = (BTreeMap::new(), InstallsSnapshot::default(), PlayTimes::default());
        let ownership = Ownership::new(library, &jobs, &installs);
        let data = GridData {
            library,
            system_of: SystemOf::default(),
            ownership: &ownership,
            plays: &plays,
            hidden_filter: true,
            pc,
            catalog_games: None,
        };
        let games = query.games(&data);
        let keys = games.shown.iter().map(|e| e.key.local.clone()).collect();
        (keys, games.systems.into_iter().map(|c| (c.id, c.count)).collect())
    }

    /// `read` over `library`, with no downloads and no play time.
    fn over<T>(library: &LibrarySnapshot, plays: &PlayTimes, read: impl FnOnce(&GridData) -> T) -> T {
        let (jobs, installs) = (BTreeMap::new(), InstallsSnapshot::default());
        let ownership = Ownership::new(library, &jobs, &installs);
        let system_of = SystemOf::default();
        read(&GridData {
            library,
            system_of,
            ownership: &ownership,
            plays,
            hidden_filter: true,
            pc: ThisPc::default(),
            catalog_games: None,
        })
    }

    fn keys(library: &LibrarySnapshot, query: &GridQuery) -> Vec<String> {
        over(library, &PlayTimes::default(), |data| query.page(data).iter().map(|k| k.local.clone()).collect())
    }

    #[test]
    fn a_sort_is_one_of_its_names() {
        for sort in Sort::ALL {
            let json = serde_json::to_value(sort).unwrap();
            assert_eq!(json, sort.as_str(), "a theme sends the same name");
            assert_eq!(serde_json::from_value::<Sort>(json).unwrap(), sort);
        }
        let unknown = serde_json::from_value::<Sort>("newest".into()).unwrap_err().to_string();
        assert!(unknown.starts_with("unknown variant `newest`"), "{unknown}");
    }

    #[test]
    fn a_system_chip_reads_as_its_id() {
        let choice = |id: &str| serde_json::from_value::<SystemChoice>(id.into()).unwrap();
        for filter in [GridFilter::InGame, GridFilter::Installed, GridFilter::Hidden] {
            assert_eq!(choice(filter.as_str()), SystemChoice::Filter(filter));
            assert_eq!(serde_json::to_value(SystemChoice::Filter(filter)).unwrap(), filter.as_str());
        }
        assert_eq!(choice("PS5"), SystemChoice::System("PS5".into()));
        assert_eq!(serde_json::to_value(SystemChoice::System("PS5".into())).unwrap(), "PS5");
    }

    #[test]
    fn the_filter_chips_turn_on_and_off_and_none_clears_them() {
        let mut query = GridQuery::catalog();
        query.set_system(Some(SystemChoice::System("PS5".into())));
        query.set_system(Some(SystemChoice::Filter(GridFilter::InGame)));
        query.set_system(Some(SystemChoice::Filter(GridFilter::Hidden)));
        assert_eq!((query.system.as_deref(), query.ingame, query.hidden), (Some("PS5"), true, true));
        query.set_system(Some(SystemChoice::Filter(GridFilter::InGame)));
        assert!(!query.ingame, "a second press turns it off");
        query.set_system(None);
        assert_eq!(query, GridQuery::catalog());
    }

    #[test]
    fn a_search_matches_the_starts_of_words_and_an_apostrophe_joins_its_word() {
        let library = library(
            vec![entry("emu:a", "Assassin's Creed", "PS4"), entry("emu:b", "Bloodborne", "PS4")],
            Vec::new(),
            &[],
        );
        let mut query = GridQuery::library();
        query.query = "assassins cre".into();
        assert_eq!(keys(&library, &query), ["a"]);
        query.query = "borne".into();
        assert_eq!(keys(&library, &query), ["b"], "inside the title");
        query.query = "creed bl".into();
        assert!(keys(&library, &query).is_empty(), "every word, in one game");
    }

    #[test]
    fn a_search_ranks_the_best_matches_first_and_the_sort_orders_the_ones_that_match_as_well() {
        let library = library(
            Vec::new(),
            vec![
                offer("cat:a", "Crisis Core: Final Fantasy VII Reunion", "2026-10-03", 5),
                offer("cat:b", "Final Fantasy VII Rebirth", "2026-10-01", 5),
                offer("cat:c", "Final Fantasy VII Remake", "2026-10-02", 5),
                offer("cat:d", "Fantasy Life", "2026-10-04", 5),
            ],
            &[],
        );
        let found = |text: &str| keys(&library, &GridQuery { query: text.into(), ..GridQuery::catalog() });
        assert_eq!(found(""), ["d", "a", "c", "b"], "no search: newest added first");
        assert_eq!(found("final fantasy 7"), ["c", "b", "a"], "the titles that start with it, newest first");
        assert_eq!(found("ff7"), ["c", "b", "a"], "initials and a number");
        assert_eq!(found("fantasy"), ["d", "a", "c", "b"], "as well matched: the sort");
        assert_eq!(found("final fantsy"), ["a", "c", "b"], "a typo, when nothing matches as typed: the sort");
    }

    #[test]
    fn a_genre_word_finds_the_catalog_s_games_of_that_genre_after_a_title_with_the_word() {
        let mut kart = offer("cat:a", "Kart Party", "2026-10-02", 5);
        kart.releases[0].facts.push(launcher_api::Fact {
            kind: launcher_api::FactKind::Genre,
            value: "Kart, Arcade".into(),
            ..launcher_api::Fact::default()
        });
        let library = library(
            Vec::new(),
            vec![kart, offer("cat:b", "Racing Legends", "2026-10-01", 5), offer("cat:c", "Astro", "2026-10-03", 5)],
            &[],
        );
        let found = |text: &str| keys(&library, &GridQuery { query: text.into(), ..GridQuery::catalog() });
        assert_eq!(found("racing"), ["b", "a"], "the title first, then the game of the Racing genre");
    }

    #[test]
    fn a_search_is_fast_enough_for_each_key_in_a_catalog_of_five_thousand_games() {
        const WORDS: [&str; 12] =
            ["final", "fantasy", "god", "war", "dark", "souls", "racing", "legend", "star", "night", "ring", "city"];
        let offers: Vec<Offer> = (0..5_000)
            .map(|i| {
                let title = format!("{} {} {}", WORDS[i % 12], WORDS[(i / 12) % 12], i % 30);
                offer(&format!("cat:g{i}"), &title, "2026-10-01", 5)
            })
            .collect();
        let library = library(Vec::new(), offers, &[]);
        // Each key of "final fantasy 7", then a typo that matches nothing as typed.
        let typed = "final fantasy 7";
        let mut texts: Vec<String> = (0..=typed.len()).map(|n| typed[..n].to_owned()).collect();
        texts.push("finl fantsy".into());
        let cold = {
            let query = GridQuery { query: "f".into(), ..GridQuery::catalog() };
            let started = std::time::Instant::now();
            over(&library, &PlayTimes::default(), |data| std::hint::black_box(query.games(data).shown.len()));
            started.elapsed()
        };
        // Each text's fastest of a few runs: other tests run at the same time.
        let took: Vec<std::time::Duration> = texts
            .iter()
            .map(|text| {
                let query = GridQuery { query: text.clone(), ..GridQuery::catalog() };
                (0..5)
                    .map(|_| {
                        let started = std::time::Instant::now();
                        over(&library, &PlayTimes::default(), |data| {
                            std::hint::black_box(query.games(data).shown.len())
                        });
                        started.elapsed()
                    })
                    .min()
                    .unwrap()
            })
            .collect();
        let (no_search, keys) = took.split_first().unwrap();
        let slowest = keys.iter().max().copied().unwrap();
        eprintln!(
            "5,000 games: the grid with no search took {no_search:?}; the first key {cold:?}, reading every \
             title; the slowest key after it {slowest:?}"
        );
        // The bound is the same grid read with no search, so it holds on a slower machine too.
        // Here a key takes about 1.5 times that, about 8 ms at the tests' few optimizations: well
        // under a frame of 16 ms.
        assert!(slowest < *no_search * 3, "{slowest:?} for one key, {no_search:?} with no search");
    }

    #[test]
    fn the_system_chips_go_by_their_label_in_any_case_whatever_game_sorts_first() {
        let mut offers = astro_on_two_consoles().offers.to_vec();
        offers.push(version("cat:retro", "Retro", "SWITCH", "switch", "2026-10-04"));
        offers.push(version("cat:arcade", "Arcade", "Arcade", "mame", "2026-10-05"));
        offers.push(version("cat:shop", "Shop", "Steam", "steam", "2026-10-06"));
        let games = offers.iter().map(|o| o.entry.clone()).collect();
        let library = library_with(games, offers);
        let filters = [GridFilter::InGame, GridFilter::Installed, GridFilter::Hidden].map(GridFilter::as_str);
        for sort in Sort::ALL {
            for query in [GridQuery { sort, ..GridQuery::catalog() }, GridQuery { sort, ..GridQuery::library() }] {
                let chips = over(&library, &PlayTimes::default(), |data| query.games(data).systems);
                let chips: Vec<String> =
                    chips.into_iter().map(|c| c.id).filter(|id| !filters.contains(&id.as_str())).collect();
                // "All", then the labels A to Z in any case: "Steam" before "SWITCH".
                assert_eq!(chips, ["", "Arcade", "PC", "PS4", "PS5", "Steam", "SWITCH"], "{sort:?}");
            }
        }
    }

    #[test]
    fn the_catalog_leaves_hidden_games_out_but_for_the_hidden_filter() {
        let library = library(
            Vec::new(),
            vec![offer("cat:a", "Astro", "2026-10-01", 5), offer("cat:b", "Bloodborne", "2026-10-02", 9)],
            &["cat:b"],
        );
        let mut query = GridQuery::catalog();
        assert_eq!(keys(&library, &query), ["a"]);
        query.set_system(Some(SystemChoice::Filter(GridFilter::Hidden)));
        assert_eq!(keys(&library, &query), ["b"]);
        let chips = over(&library, &PlayTimes::default(), |data| query.games(data).systems);
        let hidden = chips.iter().find(|c| c.id == GridFilter::Hidden.as_str()).expect("the Hidden chip");
        assert_eq!((hidden.count, hidden.on), (1, true));
    }

    #[test]
    fn the_sorts_order_the_games() {
        let library = library(
            Vec::new(),
            vec![
                offer("cat:a", "Astro", "2026-10-02", 50),
                offer("cat:b", "bloodborne", "2026-10-03", 5),
                offer("cat:c", "Celeste", "2026-10-01", 20),
            ],
            &[],
        );
        let sorted = |sort: Sort| keys(&library, &GridQuery { sort, ..GridQuery::catalog() });
        assert_eq!(sorted(Sort::Added), ["b", "a", "c"], "newest first");
        assert_eq!(sorted(Sort::Title), ["a", "b", "c"], "in any case");
        assert_eq!(sorted(Sort::Size), ["a", "c", "b"]);
        assert_eq!(sorted(Sort::Smallest), ["b", "c", "a"]);
    }

    #[test]
    fn a_page_shows_as_many_games_as_the_query_asks() {
        let games: Vec<Entry> = (0..5).map(|i| entry(&format!("emu:g{i}"), &format!("Game {i}"), "PS4")).collect();
        let library = library(games, Vec::new(), &[]);
        let query = GridQuery { shown: 2, ..GridQuery::library() };
        assert_eq!(keys(&library, &query), ["g0", "g1"]);
    }

    #[test]
    fn the_neighbours_are_beside_above_and_below_when_the_grid_has_columns() {
        let games: Vec<Entry> = (0..9).map(|i| entry(&format!("emu:g{i}"), &format!("Game {i}"), "PS4")).collect();
        let library = library(games, Vec::new(), &[]);
        let (lib, cat) = (GridQuery::library(), GridQuery::catalog());
        let near = |columns: &HashMap<Grid, usize>| {
            over(&library, &PlayTimes::default(), |data| {
                neighbours(data, &lib, &cat, columns, &key("emu:g4"), 6)
                    .iter()
                    .map(|k| k.local.clone())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(near(&HashMap::new()), ["g5", "g3"]);
        assert_eq!(near(&HashMap::from([(Grid::Library, 3)])), ["g5", "g3", "g7", "g1"]);
    }

    #[test]
    fn all_shows_one_card_per_game_its_best_version_for_this_pc() {
        let library = astro_on_two_consoles();
        let (keys, chips) = shown_with(&library, &GridQuery::catalog(), this_pc());
        assert_eq!(keys, ["astro-pc", "quest"], "the PC's needs no emulator; sorted by the newest version");
        let chip = |id: &str| (id.to_owned(), 1);
        assert_eq!(
            chips,
            [(String::new(), 2), chip("PC"), chip("PS4"), chip("PS5")],
            "All counts cards; no Home systems: by name"
        );
        let (all, _) = shown_with(&library, &GridQuery::catalog(), ThisPc::default());
        assert_eq!(all, ["astro-ps5", "quest"], "nothing known of this PC: the Catalog's order");
    }

    #[test]
    fn the_version_the_player_has_installed_stands_for_its_game() {
        let mut library = astro_on_two_consoles();
        let offers = library.offers.to_vec();
        let installed = library_with(vec![entry("kyty:astro", "Astro Bot", "PS5")], offers);
        library = installed;
        let (keys, _) = shown_with(&library, &GridQuery::catalog(), this_pc());
        assert_eq!(keys, ["astro-ps5", "quest"], "not the best, the PC's: the one Play starts");
    }

    #[test]
    fn a_console_chip_shows_that_console_s_versions_as_before() {
        let library = astro_on_two_consoles();
        let on = |system: &str| {
            let query = GridQuery { system: Some(system.into()), ..GridQuery::catalog() };
            shown_with(&library, &query, this_pc()).0
        };
        assert_eq!(on("PS5"), ["astro-ps5"]);
        assert_eq!(on("PC"), ["astro-pc"]);
        assert_eq!(on("PS4"), ["quest"]);
    }

    #[test]
    fn the_filters_pick_among_a_game_s_versions_first() {
        let mut library = astro_on_two_consoles();
        // The player hid the PC version alone (in an earlier run): All shows the PS5's.
        library.hidden.insert("cat:astro-pc".parse().unwrap());
        assert_eq!(shown_with(&library, &GridQuery::catalog(), this_pc()).0, ["astro-ps5", "quest"]);
        // A search that finds only one version's release shows that version.
        let mut library = astro_on_two_consoles();
        let mut offers = library.offers.to_vec();
        offers[0].releases[0].region = "JPN".into();
        library.offers = Arc::new(offers.into());
        let query = GridQuery { query: "jpn".into(), ..GridQuery::catalog() };
        assert_eq!(shown_with(&library, &query, this_pc()).0, ["astro-ps5"]);
    }

    #[test]
    fn the_filter_chips_count_the_cards_they_show() {
        let mut library = astro_on_two_consoles();
        // Both of Astro Bot's versions reach gameplay; the player hid both of Quest's one.
        for key in ["cat:astro-ps5", "cat:astro-pc"] {
            library.results.insert(key.parse().unwrap(), CompatLevel::Playable);
        }
        library.hidden.insert("cat:quest".parse().unwrap());
        let count_in = |library: &LibrarySnapshot, query: &GridQuery, id: &str| {
            let (_, chips) = shown_with(library, query, this_pc());
            chips.into_iter().find(|(chip, _)| chip == id).map(|(_, n)| n)
        };
        let count = |query: &GridQuery, id: &str| count_in(&library, query, id);
        let ingame = GridFilter::InGame.as_str();
        assert_eq!(count(&GridQuery::catalog(), ingame), Some(1), "All: Astro Bot is one card");
        let on_ingame = GridQuery { ingame: true, ..GridQuery::catalog() };
        assert_eq!(shown_with(&library, &on_ingame, this_pc()).0.len(), 1, "and the chip shows one card");
        let ps5 = GridQuery { system: Some("PS5".into()), ..GridQuery::catalog() };
        assert_eq!(count(&ps5, ingame), Some(1), "PS5: its own version");
        assert_eq!(count(&ps5, GridFilter::Hidden.as_str()), None, "PS5: Quest is on PS4, so no Hidden chip");
        assert_eq!(count(&ps5, ""), Some(1), "the All chip counts its cards");
        let ps4 = GridQuery { system: Some("PS4".into()), ..GridQuery::catalog() };
        assert_eq!(count(&ps4, GridFilter::Hidden.as_str()), Some(1));
        // The player hid Astro Bot too: under Hidden, two cards, not three offers.
        library.hidden.extend(["cat:astro-ps5", "cat:astro-pc"].map(|k| k.parse().unwrap()));
        assert_eq!(count_in(&library, &GridQuery::catalog(), GridFilter::Hidden.as_str()), Some(2));
        let hidden = GridQuery { hidden: true, ..GridQuery::catalog() };
        assert_eq!(shown_with(&library, &hidden, this_pc()).0.len(), 2);
        // A search: the Hidden chip counts what it finds.
        let search = GridQuery { query: "quest".into(), ..GridQuery::catalog() };
        assert_eq!(count_in(&library, &search, GridFilter::Hidden.as_str()), Some(1));
    }

    #[test]
    fn the_installed_chip_counts_a_game_installed_on_two_consoles_once() {
        let offers = astro_on_two_consoles().offers.to_vec();
        let games = vec![entry("kyty:astro", "Astro Bot", "PS5"), entry("pc:astro", "Astro Bot", "PC")];
        let library = library_with(games, offers);
        let installed = |query: &GridQuery| {
            let (_, chips) = shown_with(&library, query, this_pc());
            chips.into_iter().find(|(id, _)| id == GridFilter::Installed.as_str()).map(|(_, n)| n)
        };
        assert_eq!(installed(&GridQuery::catalog()), Some(1), "All: one card");
        for console in ["PS5", "PC"] {
            let query = GridQuery { system: Some(console.into()), ..GridQuery::catalog() };
            assert_eq!(installed(&query), Some(1), "{console}: its own version");
        }
        let on = GridQuery { installed: true, ..GridQuery::catalog() };
        assert_eq!(shown_with(&library, &on, this_pc()).0.len(), 1, "and the chip shows one card");
    }

    #[test]
    fn an_installed_game_the_list_doesn_t_know_leaves_its_offer_the_list_s_result() {
        // The player has Astro Bot by another title id than the one the list knows: the
        // installed game's status says Unknown, the list's look-up In-game.
        let config = Arc::new(crate::ConfigService::in_memory());
        let notifier = Notifier::new(Changes::new(), crate::EventBus::default());
        let subsystem = LibrarySubsystem::new(Records::new(config), notifier);
        let game = entry("kyty:astro", "Astro Bot", "PS5");
        subsystem.set_library(vec![game.clone()], HashMap::new(), Vec::new());
        let mut detail = crate::library::Detail::of(launcher_api::GameDetails {
            summary: game.summary.clone(),
            description: String::new(),
            developer: None,
            genres: Vec::new(),
            size_bytes: None,
            background: None,
            facts: Vec::new(),
            folder: None,
            also: Vec::new(),
            uninstall_link: None,
        });
        let unknown = launcher_api::CompatInfo {
            level: CompatLevel::Unknown,
            notes: None,
            source: None,
            page: Some("https://list.example".into()),
            tested: None,
        };
        detail.compat = Some(unknown.clone());
        subsystem.set_detail(&game.key, detail, None);
        let offer = version("cat:astro-ps5", "Astro Bot", "PS5", "kyty", "2026-10-03");
        let mut library = subsystem.snapshot();
        library.offers = Arc::new(vec![offer.clone()].into());
        let (jobs, installs) = (Default::default(), InstallsSnapshot::default());
        let owned = Ownership::new(&library, &jobs, &installs);
        assert_eq!(owned.installed_game(&offer).map(|g| &g.key), Some(&game.key), "the offer is the installed game");
        let community = |library: &LibrarySnapshot| {
            let owned = Ownership::new(library, &jobs, &installs);
            crate::game_groups::community(library, &owned, &offer).cloned()
        };
        assert_eq!(community(&library), Some(unknown.clone()), "nothing else known: the game's own, with its page");
        let ingame = launcher_api::CompatInfo { level: CompatLevel::Ingame, ..unknown };
        library.community = Arc::new(HashMap::from([(offer.entry.key.clone(), ingame.clone())]));
        assert_eq!(community(&library), Some(ingame));
    }

    #[test]
    fn a_version_hidden_alone_gives_its_card_no_newest_date() {
        let mut library = astro_on_two_consoles();
        // Astro Bot's PS5 version is the newest added of all; the player hid it alone.
        library.hidden.insert("cat:astro-ps5".parse().unwrap());
        let (keys, _) = shown_with(&library, &GridQuery::catalog(), this_pc());
        assert_eq!(keys, ["quest", "astro-pc"], "the PC version's own date: older than Quest's");
    }

    #[test]
    fn a_hidden_version_doesn_t_move_its_game_in_the_added_order_and_a_shown_one_does() {
        let added = GridQuery { sort: Sort::Added, ..GridQuery::catalog() };
        let mut library = astro_on_two_consoles();
        // Astro Bot's card is the PC version, older than Quest; its PS5 version is the newest.
        assert_eq!(shown_with(&library, &added, this_pc()).0, ["astro-pc", "quest"], "the shown PS5 version moves it");
        library.hidden.insert("cat:astro-ps5".parse().unwrap());
        assert_eq!(shown_with(&library, &added, this_pc()).0, ["quest", "astro-pc"], "the hidden one doesn't");
        // Under "Hidden", only the hidden versions count: Quest's own date is newer than Astro Bot's.
        library.hidden.extend(["cat:quest", "cat:astro-pc"].map(|k| k.parse().unwrap()));
        library.hidden.remove(&"cat:astro-ps5".parse().unwrap());
        let hidden = GridQuery { hidden: true, ..added };
        assert_eq!(shown_with(&library, &hidden, this_pc()).0, ["quest", "astro-pc"], "the shown PS5 version doesn't");
    }

    #[test]
    fn the_neighbours_of_a_version_are_its_card_s() {
        let library = astro_on_two_consoles();
        let (lib, cat) = (GridQuery::library(), GridQuery::catalog());
        let near = over(&library, &PlayTimes::default(), |data| {
            neighbours(data, &lib, &cat, &HashMap::new(), &key("cat:astro-pc"), 2)
        });
        assert_eq!(near, [key("cat:quest")], "not the card itself");
    }

    #[test]
    fn the_shown_catalog_grid_stands_while_another_screen_is_on() {
        let grid = |total| LibraryVm { total, ..LibraryVm::default() };
        let mut shown = ShownGrid::default();
        assert_eq!(shown.get(false), None, "none yet: build it");
        shown.keep(1, grid(1));
        assert_eq!(shown.get(false).map(|g| g.total), Some(1), "it stands off screen");
        assert_eq!(shown.get(true), None, "on screen, it is built");
        shown.keep(1, grid(2));
        assert_eq!(shown.get(false).map(|g| g.total), Some(2), "a grid of the same read replaces it");
        shown.keep(0, grid(3));
        assert_eq!(shown.get(false).map(|g| g.total), Some(2), "a grid of an older read is dropped");
        shown.keep(2, grid(4));
        assert_eq!(shown.get(false).map(|g| g.total), Some(4));
        shown.clear();
        assert_eq!(shown.get(false), None);
    }
}
