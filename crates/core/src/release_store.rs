//! Where the core keeps the catalogs' releases out of memory (ADR 0008): each catalog's copy,
//! the heads of its releases to read at a start, and each release whole, to read by key. The
//! app gives a store on disk; the core's own store keeps everything in memory, for tests and
//! for a run whose disk store doesn't open.

use std::collections::HashMap;
use std::sync::Mutex;

use launcher_api::{Fact, FactKind, GameMetadata, ImageSource, Release};

/// The kinds of fact a head keeps: what the grid's filters, sort and groups read.
const HEAD_FACTS: [FactKind; 4] =
    [FactKind::Genre, FactKind::Publisher, FactKind::ReleaseDate, FactKind::Compatibility];

/// What every card, filter, search, sort, group and ownership check reads of a release. A
/// sheet reads the rest, whole, by key ([`ReleaseStore::releases`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleaseHead {
    pub id: String,
    pub topic: String,
    pub title_id: String,
    pub title_ids: Vec<String>,
    pub platform: String,
    pub system: String,
    pub title: String,
    pub version: String,
    pub region: String,
    pub size_bytes: Option<u64>,
    pub added: String,
    pub counted_at: String,
    pub store: String,
    pub hidden: bool,
    pub favorite: bool,
    pub seeders: Option<u64>,
    /// It has a torrent to download.
    pub has_torrent: bool,
    /// Its first picture, for a cover when its store data has none.
    pub picture: Option<String>,
    /// Its facts of the kinds [`HEAD_FACTS`].
    pub facts: Vec<Fact>,
    /// What its store data says that the grid reads.
    pub art: Option<Box<HeadArt>>,
}

/// The part of a release's store data a head keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeadArt {
    pub publisher: String,
    pub genres: Vec<String>,
    /// `YYYY-MM-DD`.
    pub release: String,
    pub icon: Option<ImageSource>,
    pub cover: Option<ImageSource>,
    pub background: Option<ImageSource>,
    pub logo: Option<ImageSource>,
}

impl HeadArt {
    /// As store data, with only these fields.
    pub fn metadata(&self) -> GameMetadata {
        let Self { publisher, genres, release, icon, cover, background, logo } = self.clone();
        GameMetadata { publisher, genres, release, icon, cover, background, logo, ..GameMetadata::default() }
    }
}

impl ReleaseHead {
    /// The head of `release`.
    pub fn of(release: &Release) -> Self {
        let art = release.metadata.as_ref().map(|m| {
            Box::new(HeadArt {
                publisher: m.publisher.clone(),
                genres: m.genres.clone(),
                release: m.release.clone(),
                icon: m.icon.clone(),
                cover: m.cover.clone(),
                background: m.background.clone(),
                logo: m.logo.clone(),
            })
        });
        Self {
            id: release.id.clone(),
            topic: release.topic.clone(),
            title_id: release.title_id.clone(),
            title_ids: release.title_ids.clone(),
            platform: release.platform.clone(),
            system: release.system.clone(),
            title: release.title.clone(),
            version: release.version.clone(),
            region: release.region.clone(),
            size_bytes: release.size_bytes,
            added: release.added.clone(),
            counted_at: release.counted_at.clone(),
            store: release.store.clone(),
            hidden: release.hidden,
            favorite: release.favorite,
            seeders: release.seeders,
            has_torrent: !release.torrent.is_empty(),
            picture: release.image_urls.first().cloned(),
            facts: release.facts.iter().filter(|f| HEAD_FACTS.contains(&f.kind)).cloned().collect(),
            art,
        }
    }

    /// Its first fact of `kind`, which must be one of [`HEAD_FACTS`].
    pub fn fact(&self, kind: FactKind) -> Option<&Fact> {
        debug_assert!(HEAD_FACTS.contains(&kind), "a head keeps no {kind:?} fact");
        self.facts.iter().find(|f| f.kind == kind)
    }

    /// The value of [`Self::fact`], empty for none.
    pub fn fact_text(&self, kind: FactKind) -> &str {
        self.fact(kind).map_or("", |f| f.value.as_str())
    }

    /// It has store data or a picture.
    pub fn has_art(&self) -> bool {
        self.art.is_some() || self.picture.is_some()
    }
}

/// The releases of `releases` that stand: of two with one id, the first.
pub fn standing(releases: &[Release]) -> impl Iterator<Item = &Release> {
    let mut seen = std::collections::HashSet::new();
    releases.iter().filter(move |r| seen.insert(r.id.as_str()))
}

/// A store of the catalogs' releases. Blocking: call it off the async threads for a big copy.
pub trait ReleaseStore: Send + Sync {
    /// The heads of the copy `copy` of `catalog`, in the order put, when the store holds that
    /// copy.
    fn heads(&self, catalog: &str, copy: &str) -> Option<Vec<ReleaseHead>>;
    /// Keeps the releases of `releases` that stand ([`standing`]) and their heads as the copy
    /// `copy` of `catalog`, in place of what it kept for `catalog`: all of it, or none of it
    /// when it fails.
    fn put(&self, catalog: &str, copy: &str, releases: &[Release]) -> Result<(), String>;
    /// The releases of `catalog` with the ids `ids`, whole, in the order of `ids`. One it
    /// doesn't hold is left out.
    fn releases(&self, catalog: &str, ids: &[&str]) -> Vec<Release>;
    /// Forgets `catalog`.
    fn forget(&self, catalog: &str);
    /// The names of the catalogs it holds, in no order.
    fn catalogs(&self) -> Vec<String>;
}

/// A catalog's copy as a store keeps it.
struct Kept {
    copy: String,
    heads: Vec<ReleaseHead>,
    releases: HashMap<String, Release>,
}

/// The store in memory: for tests, and for a run whose store on disk doesn't open.
#[derive(Default)]
pub struct MemoryReleases(Mutex<HashMap<String, Kept>>);

impl ReleaseStore for MemoryReleases {
    fn heads(&self, catalog: &str, copy: &str) -> Option<Vec<ReleaseHead>> {
        let kept = self.0.lock().unwrap_or_else(|p| p.into_inner());
        kept.get(catalog).filter(|k| k.copy == copy).map(|k| k.heads.clone())
    }

    fn put(&self, catalog: &str, copy: &str, releases: &[Release]) -> Result<(), String> {
        let heads = standing(releases).map(ReleaseHead::of).collect();
        let releases = standing(releases).map(|r| (r.id.clone(), r.clone())).collect();
        let kept = Kept { copy: copy.to_owned(), heads, releases };
        self.0.lock().unwrap_or_else(|p| p.into_inner()).insert(catalog.to_owned(), kept);
        Ok(())
    }

    fn releases(&self, catalog: &str, ids: &[&str]) -> Vec<Release> {
        let kept = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let Some(kept) = kept.get(catalog) else { return Vec::new() };
        ids.iter().filter_map(|id| kept.releases.get(*id).cloned()).collect()
    }

    fn forget(&self, catalog: &str) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(catalog);
    }

    fn catalogs(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).keys().cloned().collect()
    }
}

/// The app's store, with a store in memory beside it for each catalog the app's store couldn't
/// keep: a disk that refuses a write, or a store that panics. Each read of such a catalog reads
/// the one in memory, until the app's store keeps a later copy of it.
pub(crate) struct WithFallback {
    store: std::sync::Arc<dyn ReleaseStore>,
    memory: MemoryReleases,
    in_memory: Mutex<std::collections::HashSet<String>>,
}

impl WithFallback {
    pub fn new(store: std::sync::Arc<dyn ReleaseStore>) -> Self {
        Self { store, memory: MemoryReleases::default(), in_memory: Mutex::default() }
    }

    fn held(&self, catalog: &str) -> bool {
        self.in_memory.lock().unwrap_or_else(|p| p.into_inner()).contains(catalog)
    }
}

impl ReleaseStore for WithFallback {
    fn heads(&self, catalog: &str, copy: &str) -> Option<Vec<ReleaseHead>> {
        if self.held(catalog) { self.memory.heads(catalog, copy) } else { self.store.heads(catalog, copy) }
    }

    /// Keeps the copy in the app's store, else in memory: an error says the app's store
    /// couldn't, and the copy is kept all the same.
    fn put(&self, catalog: &str, copy: &str, releases: &[Release]) -> Result<(), String> {
        let put = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.store.put(catalog, copy, releases)));
        let error = match put {
            Ok(Ok(())) => {
                if self.in_memory.lock().unwrap_or_else(|p| p.into_inner()).remove(catalog) {
                    self.memory.forget(catalog);
                }
                return Ok(());
            }
            Ok(Err(e)) => e,
            Err(_) => "the release store failed".to_owned(),
        };
        self.memory.put(catalog, copy, releases)?;
        self.in_memory.lock().unwrap_or_else(|p| p.into_inner()).insert(catalog.to_owned());
        Err(error)
    }

    fn releases(&self, catalog: &str, ids: &[&str]) -> Vec<Release> {
        if self.held(catalog) { self.memory.releases(catalog, ids) } else { self.store.releases(catalog, ids) }
    }

    fn forget(&self, catalog: &str) {
        self.in_memory.lock().unwrap_or_else(|p| p.into_inner()).remove(catalog);
        self.memory.forget(catalog);
        self.store.forget(catalog);
    }

    /// Both stores' catalogs: a panic in the app's store names none of its own.
    fn catalogs(&self) -> Vec<String> {
        let stored = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.store.catalogs()));
        let mut names: std::collections::BTreeSet<String> = stored.unwrap_or_default().into_iter().collect();
        names.extend(self.memory.catalogs());
        names.into_iter().collect()
    }
}
