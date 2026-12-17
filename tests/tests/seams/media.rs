//! Seams 1 and 3: Media mode. The Media Catalog lists what every `videos` plugin lists, newest
//! first, with a chip for each source; Media mode shows only when some plugin lists a source,
//! and the core keeps the last mode for the next start.

use std::sync::{Arc, Mutex, OnceLock};

use crate::common::*;
use launcher_api::{PluginContext, PluginResult, Video, VideoFile, VideoSource, Videos};
use launcher_core::{Area, Command, MediaCmd, MediaPage, MediaSort, Route, VIDEO_PAGE};
use launcher_testkit::{FakeHost, StubPlugin, TestCore};
use launcher_ui_api::ScreenId;

/// A `videos` plugin whose sources the test sets. Each change says so, as a real plugin does.
/// `file` answers with the files the test gives a video, one per ask, the last again and again.
#[derive(Default)]
pub(crate) struct Shelf {
    sources: Mutex<Vec<VideoSource>>,
    files: Mutex<std::collections::BTreeMap<String, Vec<VideoFile>>>,
    asked: std::sync::atomic::AtomicUsize,
    /// The bytes `piece(id, offset)` hands out, by id.
    bytes: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    /// The offsets `piece` was asked for, in order.
    pieces: Mutex<Vec<u64>>,
    /// A `piece` at this offset waits until the gate opens.
    hold: Mutex<Option<(u64, Arc<tokio::sync::Semaphore>)>>,
    /// A `piece` at one of these offsets fails.
    failing: Mutex<std::collections::BTreeSet<u64>>,
    /// The bytes `thumbnail(id)` hands out, by id, and the ids it was asked for, in order.
    thumbnails: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    thumbnails_asked: Mutex<Vec<String>>,
    /// How many times `sources` was asked.
    listed: std::sync::atomic::AtomicUsize,
    ctx: OnceLock<PluginContext>,
}

impl Shelf {
    pub(crate) fn with(sources: Vec<VideoSource>) -> Arc<Self> {
        Arc::new(Self { sources: Mutex::new(sources), ..Self::default() })
    }

    pub(crate) fn set(&self, sources: Vec<VideoSource>) {
        *self.sources.lock().unwrap() = sources;
        let ctx = self.ctx.get().expect("the plugin started");
        ctx.events().publish(launcher_api::VIDEOS_CHANGED, serde_json::Value::Null).unwrap();
    }

    /// The files `file(id)` answers with, in order.
    pub(crate) fn files(&self, id: &str, files: Vec<VideoFile>) {
        self.files.lock().unwrap().insert(id.into(), files);
    }

    /// The bytes of the file `id` that `piece` hands out.
    pub(crate) fn bytes(&self, id: &str, bytes: Vec<u8>) {
        self.bytes.lock().unwrap().insert(id.into(), bytes);
    }

    /// The offsets `piece` was asked for.
    pub(crate) fn pieces(&self) -> Vec<u64> {
        self.pieces.lock().unwrap().clone()
    }

    /// Holds a `piece` at `offset` until the gate gets a permit.
    pub(crate) fn hold(&self, offset: u64) -> Arc<tokio::sync::Semaphore> {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        *self.hold.lock().unwrap() = Some((offset, gate.clone()));
        gate
    }

    /// Each `piece` at `offset` fails, until [`Shelf::heal`].
    pub(crate) fn fail(&self, offset: u64) {
        self.failing.lock().unwrap().insert(offset);
    }

    /// A `piece` at `offset` works again.
    pub(crate) fn heal(&self, offset: u64) {
        self.failing.lock().unwrap().remove(&offset);
    }

    /// The bytes of the thumbnail of `id` that `thumbnail` hands out.
    pub(crate) fn thumbnail(&self, id: &str, bytes: Vec<u8>) {
        self.thumbnails.lock().unwrap().insert(id.into(), bytes);
    }

    /// The ids `thumbnail` was asked for.
    pub(crate) fn thumbnails_asked(&self) -> Vec<String> {
        self.thumbnails_asked.lock().unwrap().clone()
    }

    /// How many times `sources` was asked.
    pub(crate) fn listed(&self) -> usize {
        self.listed.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times `file` was asked.
    pub(crate) fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[launcher_api::async_trait]
impl Videos for Shelf {
    async fn sources(&self) -> PluginResult<Vec<VideoSource>> {
        self.listed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.sources.lock().unwrap().clone())
    }

    async fn file(&self, id: &str) -> PluginResult<VideoFile> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut files = self.files.lock().unwrap();
        let Some(queue) = files.get_mut(id) else {
            return Err(launcher_api::PluginError::NotFound(format!("no file for {id}")));
        };
        Ok(if queue.len() > 1 { queue.remove(0) } else { queue[0].clone() })
    }

    async fn piece(&self, id: &str, offset: u64) -> PluginResult<Vec<u8>> {
        self.pieces.lock().unwrap().push(offset);
        let held = self.hold.lock().unwrap().clone().filter(|(at, _)| *at == offset);
        if let Some((_, gate)) = held {
            let _ = gate.acquire().await;
        }
        if self.failing.lock().unwrap().contains(&offset) {
            return Err(launcher_api::PluginError::Network(format!("the piece at {offset} didn't come")));
        }
        let all = self.bytes.lock().unwrap();
        let bytes = all.get(id).ok_or_else(|| launcher_api::PluginError::NotFound(format!("no file for {id}")))?;
        let start = (offset as usize).min(bytes.len());
        let end = (start + launcher_api::VIDEO_PIECE as usize).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }

    async fn thumbnail(&self, id: &str) -> PluginResult<Option<Vec<u8>>> {
        self.thumbnails_asked.lock().unwrap().push(id.into());
        Ok(self.thumbnails.lock().unwrap().get(id).cloned())
    }
}

/// The plugin: its files come from `cdn.example`, and it saves videos in `~/Videos/{product}`.
pub(crate) fn plugin(shelf: Arc<Shelf>) -> StubPlugin {
    StubPlugin::from_toml(
        "id = \"shelf\"\nkind = \"service\"\nname = \"Shelf\"\nversion = \"1.0.0\"\nhost_api = \"^0.9\"\n\
         capabilities = [\"videos\"]\n[permissions]\nnetwork = [\"cdn.example\"]\n\
         [[permissions.filesystem]]\nfolder = \"videos\"\nwrite = true\ndefault = \"~/Videos/{product}\"",
    )
    .provides(move |ctx| {
        let _ = shelf.ctx.set(ctx);
        Ok(launcher_api::Provided { videos: Some(shelf.clone()), ..Default::default() })
    })
}

/// A source with a video for each (post, day of January 2026).
pub(crate) fn source(id: &str, posts: &[(u32, u32)]) -> VideoSource {
    let videos = posts
        .iter()
        .map(|&(post, day)| Video {
            id: format!("{id}/{post}"),
            source: id.into(),
            title: format!("{id} clip {post}"),
            posted: format!("2026-01-{day:02}T10:00:00+00:00"),
            seconds: Some(95),
            thumbnail: Some(format!("https://cdn.example/{id}/{post}.jpg")),
            link: format!("https://t.me/{id}/{post}"),
            downloadable: true,
            ..Video::default()
        })
        .collect();
    VideoSource { id: id.into(), title: id.to_uppercase(), videos, updated: Some(1), ..VideoSource::default() }
}

pub(crate) fn two_sources() -> Vec<VideoSource> {
    vec![source("cats", &[(1, 3), (2, 5)]), source("dogs", &[(7, 4)])]
}

async fn boot(shelf: &Arc<Shelf>) -> TestCore {
    let t = FakeHost::new().plugin(plugin(shelf.clone())).boot_core().await;
    t.until(Area::Media, |core| core.view().media.video_loaded).await;
    t
}

fn cards(t: &TestCore) -> Vec<String> {
    t.core.view().media.video_cards.into_iter().map(|c| c.id).collect()
}

fn saved_mode(t: &TestCore) -> serde_json::Value {
    let config = std::fs::read_to_string(t.host.data_dir().join("config.json")).unwrap();
    serde_json::from_str::<serde_json::Value>(&config).unwrap()["app"]["media_mode"].clone()
}

#[tokio::test]
async fn with_no_video_source_media_mode_stays_shut() {
    let t = boot(&Shelf::with(Vec::new())).await;
    assert!(!t.core.view().media.media_available);
    let refused = t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap_err();
    assert!(refused.to_string().contains("no video source"), "{refused}");
    assert_eq!(t.core.view().screen, ScreenId::Home);
}

#[tokio::test]
async fn the_media_catalog_lists_every_source_s_videos_newest_first_and_a_chip_shows_one_source() {
    let t = boot(&Shelf::with(two_sources())).await;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    let view = t.core.view();
    assert_eq!(view.screen, ScreenId::MediaCatalog);
    assert_eq!(view.media.video_sources.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["CATS", "DOGS"]);
    assert_eq!(cards(&t), ["cats/2", "dogs/7", "cats/1"]);
    let first = &view.media.video_cards[0];
    assert_eq!((first.source.as_str(), first.length.as_str()), ("CATS", "1:35"));
    assert_eq!(view.media.video_chip, 0, "the All chip");

    t.core.dispatch(Command::Media(MediaCmd::Filter(Some("dogs".into())))).await.unwrap();
    assert_eq!(cards(&t), ["dogs/7"]);
    assert_eq!(t.core.view().media.video_chip, 2);

    t.core.dispatch(Command::Media(MediaCmd::Filter(None))).await.unwrap();
    assert_eq!(cards(&t).len(), 3);
}

#[tokio::test]
async fn a_media_catalog_card_shows_the_file_s_size_and_quality_when_its_plugin_knows_them() {
    let mut cats = source("cats", &[(1, 3), (2, 5)]);
    let film = cats.videos.iter_mut().find(|v| v.id == "cats/2").unwrap();
    (film.size, film.width, film.height) = (Some(1_400_000_000), Some(1920), Some(800));
    let t = boot(&Shelf::with(vec![cats])).await;
    let view = t.core.view();
    let film = view.media.video_cards.iter().find(|c| c.id == "cats/2").unwrap();
    assert_eq!((film.size.as_str(), film.quality.as_str()), ("1.4 GB", "Full HD"), "a wide film is Full HD");
    let clip = view.media.video_cards.iter().find(|c| c.id == "cats/1").unwrap();
    assert_eq!((clip.size.as_str(), clip.quality.as_str()), ("", ""), "not known: nothing shows");
}

pub(crate) fn find(page: MediaPage, text: &str) -> Command {
    Command::Media(MediaCmd::Search { page, text: text.into() })
}

pub(crate) fn sorted(page: MediaPage, sort: MediaSort) -> Command {
    Command::Media(MediaCmd::Sort { page, sort })
}

pub(crate) fn quality(page: MediaPage, quality: Option<&str>) -> Command {
    Command::Media(MediaCmd::Quality { page, quality: quality.map(str::to_owned) })
}

/// The chips of a row as (label, count, on).
pub(crate) fn chips(row: &[launcher_ui_api::FilterVm]) -> Vec<(String, usize, bool)> {
    row.iter().map(|f| (f.label.clone(), f.count, f.on)).collect()
}

#[tokio::test]
async fn the_media_catalog_s_search_finds_every_video_past_the_cards_shown_with_the_game_scoring() {
    let posts: Vec<(u32, u32)> = (1..=VIDEO_PAGE as u32 + 2).map(|post| (post, 2 + post % 27)).collect();
    let mut cats = source("cats", &posts);
    // The oldest video: past the first page of cards.
    let kitten = cats.videos.iter_mut().find(|v| v.id == "cats/1").unwrap();
    (kitten.title, kitten.posted) = ("Sleepy Kitten".into(), "2025-12-01T10:00:00+00:00".into());
    let t = boot(&Shelf::with(vec![cats])).await;
    assert!(!cards(&t).contains(&"cats/1".to_owned()), "past the first page");

    t.core.dispatch(find(MediaPage::Catalog, "kitten")).await.unwrap();
    let media = t.core.view().media;
    assert_eq!((cards(&t), media.video_total), (vec!["cats/1".to_owned()], 1));
    assert_eq!((media.video_query.as_str(), media.video_matches), ("kitten", vec!["Sleepy Kitten".to_owned()]));

    // A typo, when nothing matches as typed.
    t.core.dispatch(find(MediaPage::Catalog, "sleepy kiten")).await.unwrap();
    assert_eq!(cards(&t), ["cats/1"]);
    t.core.dispatch(find(MediaPage::Catalog, "cats clip 3")).await.unwrap();
    assert_eq!(cards(&t).first().map(String::as_str), Some("cats/3"), "the title meant first");

    t.core.dispatch(find(MediaPage::Catalog, "")).await.unwrap();
    assert_eq!(t.core.view().media.video_cards.len(), VIDEO_PAGE, "no search: the first page again");
    assert!(t.core.view().media.video_matches.is_empty());
}

/// The Media Catalog's search goes through every video once for each change of what it
/// shows: its search, chip, quality or sort, or the videos listed. A render, on any screen,
/// reads what it found. A player's channels list thousands of videos.
#[tokio::test]
async fn the_media_catalog_s_search_runs_once_a_change_and_never_for_a_render() {
    let shelf = Shelf::with(two_sources());
    let t = boot(&shelf).await;
    let searches = || t.core.timings().media_searches;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    t.core.dispatch(find(MediaPage::Catalog, "clip")).await.unwrap();
    let after_search = searches();
    // Downloads keeps the Media Catalog under it: its search stays.
    t.core.dispatch(Command::Navigate(Route::Downloads)).await.unwrap();
    for _ in 0..10 {
        t.core.view();
    }
    assert_eq!(searches(), after_search, "the renders on Downloads searched again");

    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    for _ in 0..10 {
        t.core.view();
    }
    assert_eq!(searches(), after_search, "the renders of the Media Catalog searched again");
    assert_eq!(cards(&t), ["cats/2", "dogs/7", "cats/1"], "what it found");

    t.core.dispatch(find(MediaPage::Catalog, "dogs")).await.unwrap();
    assert_eq!(cards(&t), ["dogs/7"], "a new search finds again");
    t.core.dispatch(Command::Media(MediaCmd::Filter(Some("cats".into())))).await.unwrap();
    assert!(cards(&t).is_empty(), "a chip finds again");
    t.core.dispatch(Command::Media(MediaCmd::Filter(None))).await.unwrap();
    shelf.set(vec![source("dogs", &[(7, 4), (8, 6)])]);
    t.until(Area::Media, |core| core.view().media.video_cards.len() == 2).await;
    assert_eq!(cards(&t), ["dogs/8", "dogs/7"], "new videos listed: it finds again");
}

/// The Media Catalog's search goes when the player goes to another part of the app: the
/// games, or the Media Library. A page it opens, such as Downloads, keeps it for Back.
#[tokio::test]
async fn the_media_catalog_s_search_clears_when_the_player_leaves_it_for_another_part() {
    for away in [Route::Home, Route::Library, Route::MediaLibrary] {
        let t = boot(&Shelf::with(two_sources())).await;
        t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
        t.core.dispatch(find(MediaPage::Catalog, "dogs")).await.unwrap();
        t.core.dispatch(Command::Navigate(Route::Downloads)).await.unwrap();
        t.core.dispatch(Command::Back).await.unwrap();
        assert_eq!(t.core.view().media.video_query, "dogs", "Back from Downloads keeps the search");
        assert_eq!(cards(&t), ["dogs/7"]);

        t.core.dispatch(Command::Navigate(away.clone())).await.unwrap();
        t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
        assert_eq!(t.core.view().media.video_query, "", "{away:?}: the search went");
        assert_eq!(cards(&t), ["cats/2", "dogs/7", "cats/1"], "{away:?}: every video again");
    }
}

#[tokio::test]
async fn the_media_catalog_sorts_by_title_newest_length_or_size_but_not_by_watched() {
    let mut cats = source("cats", &[(1, 3), (2, 5), (3, 4)]);
    for (video, (title, seconds, size)) in cats.videos.iter_mut().zip([
        ("Bravo", Some(300), Some(2_000)),
        ("Alpha", Some(30), None),
        ("Charlie", None, Some(9_000)),
    ]) {
        (video.title, video.seconds, video.size) = (title.into(), seconds, size);
    }
    let t = boot(&Shelf::with(vec![cats])).await;
    assert_eq!(t.core.view().media.video_sort, "newest");
    assert_eq!(cards(&t), ["cats/2", "cats/3", "cats/1"]);

    let order = [
        (MediaSort::Title, ["cats/2", "cats/1", "cats/3"]),
        (MediaSort::Length, ["cats/1", "cats/2", "cats/3"]),
        (MediaSort::Size, ["cats/3", "cats/1", "cats/2"]),
        (MediaSort::Newest, ["cats/2", "cats/3", "cats/1"]),
    ];
    for (sort, expected) in order {
        t.core.dispatch(sorted(MediaPage::Catalog, sort)).await.unwrap();
        assert_eq!(cards(&t), expected, "{sort:?}");
    }
    let refused = t.core.dispatch(sorted(MediaPage::Catalog, MediaSort::Watched)).await.unwrap_err();
    assert!(refused.to_string().contains("watched"), "{refused}");
    assert_eq!(t.core.view().media.video_sort, "newest", "the sort stays");
}

#[tokio::test]
async fn the_media_catalog_s_quality_chips_show_only_the_qualities_present_and_filter_by_one() {
    let mut cats = source("cats", &[(1, 3), (2, 5), (3, 4), (4, 6)]);
    let sizes = [(Some(3840), Some(2160)), (Some(1280), Some(720)), (Some(1280), Some(720)), (None, None)];
    for (video, (width, height)) in cats.videos.iter_mut().zip(sizes) {
        (video.width, video.height) = (width, height);
    }
    let t = boot(&Shelf::with(vec![cats, source("dogs", &[(7, 4)])])).await;
    let media = t.core.view().media;
    assert_eq!(
        chips(&media.video_qualities),
        [("All".into(), 5, true), ("4K".into(), 1, false), ("HD".into(), 2, false)],
        "the best first; an unknown quality only under All"
    );

    t.core.dispatch(quality(MediaPage::Catalog, Some("HD"))).await.unwrap();
    assert_eq!(cards(&t), ["cats/2", "cats/3"]);
    assert!(t.core.view().media.video_qualities.iter().any(|q| q.label == "HD" && q.on));

    // A source with no known quality: the chosen quality's chip stays, to turn it off.
    t.core.dispatch(Command::Media(MediaCmd::Filter(Some("dogs".into())))).await.unwrap();
    assert!(cards(&t).is_empty());
    assert_eq!(chips(&t.core.view().media.video_qualities), [("All".into(), 1, false), ("HD".into(), 0, true)]);
    t.core.dispatch(quality(MediaPage::Catalog, None)).await.unwrap();
    assert_eq!(cards(&t), ["dogs/7"]);
    assert!(t.core.view().media.video_qualities.is_empty(), "no quality known: no chips");
}

#[tokio::test]
async fn media_searches_are_kept_apart_from_the_games_and_the_sort_stays_while_the_player_is_away() {
    let t = boot(&Shelf::with(two_sources())).await;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    t.core.dispatch(find(MediaPage::Catalog, "dogs")).await.unwrap();
    t.core.dispatch(sorted(MediaPage::Catalog, MediaSort::Title)).await.unwrap();
    for text in ["  cats ", "dogs", "Cats"] {
        t.core.dispatch(Command::Media(MediaCmd::RememberSearch(text.into()))).await.unwrap();
    }
    let view = t.core.view();
    assert_eq!(view.media.media_recent, ["Cats", "dogs"], "trimmed, newest first, once in any case");
    assert!(view.home.library.recent.is_empty(), "the games' last searches are their own");

    t.core.dispatch(Command::Navigate(Route::Home)).await.unwrap();
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    // The search went with the player; the sort stays.
    let media = t.core.view().media;
    assert_eq!((media.video_query.as_str(), media.video_sort.as_str()), ("", "title"));
    assert_eq!(cards(&t).len(), 3, "every video again: {:?}", cards(&t));

    t.core.dispatch(Command::Media(MediaCmd::ForgetSearches)).await.unwrap();
    assert!(t.core.view().media.media_recent.is_empty());
}

#[tokio::test]
async fn a_card_shows_the_poster_its_plugin_hands_out_asked_for_once_and_never_a_frame() {
    const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 7, 7];
    let mut cats = source("cats", &[(1, 3), (2, 5), (3, 6)]);
    let own = cats.videos.iter_mut().find(|v| v.id == "cats/2").unwrap();
    (own.thumbnail, own.serves_thumbnail, own.poster) = (None, true, true);
    let frame = cats.videos.iter_mut().find(|v| v.id == "cats/3").unwrap();
    (frame.thumbnail, frame.serves_thumbnail) = (None, true);
    let shelf = Shelf::with(vec![cats]);
    shelf.thumbnail("cats/2", JPEG.to_vec());
    let t = boot(&shelf).await;

    let cards = t.core.view().media.video_cards;
    let picture = |id: &str| cards.iter().find(|c| c.id == id).unwrap().thumbnail.clone();
    let own = picture("cats/2").expect("a poster");
    assert_eq!(own, launcher_ui_api::ImageRef::VideoPoster { plugin: id("shelf"), id: "cats/2".into() });
    assert_eq!(picture("cats/1"), None, "a web frame: the theme's cover");
    assert_eq!(picture("cats/3"), None, "a frame the plugin serves: the theme's cover");
    assert_eq!(t.core.image_bytes(&own).await.unwrap(), JPEG);
    assert_eq!(t.core.image_bytes(&own).await.unwrap(), JPEG);
    assert_eq!(shelf.thumbnails_asked(), ["cats/2"], "the bytes are kept: asked once");

    // A video with none: no bytes, and nothing kept.
    let none = launcher_ui_api::ImageRef::VideoPoster { plugin: id("shelf"), id: "cats/1".into() };
    let err = t.core.image_bytes(&none).await.unwrap_err();
    assert!(err.to_string().contains("no poster"), "{err}");
    assert!(t.core.image_bytes(&none).await.is_err());
    assert_eq!(shelf.thumbnails_asked(), ["cats/2", "cats/1", "cats/1"], "a missing one is asked again");
}

#[tokio::test]
async fn more_shows_another_page_of_cards() {
    let posts: Vec<(u32, u32)> = (1..=VIDEO_PAGE as u32 + 2).map(|post| (post, 1 + post % 28)).collect();
    let t = boot(&Shelf::with(vec![source("cats", &posts)])).await;
    let videos = t.core.view().media;
    assert_eq!(
        (videos.video_cards.len(), videos.video_total, videos.video_more),
        (VIDEO_PAGE, VIDEO_PAGE as i32 + 2, true)
    );

    t.core.dispatch(Command::Media(MediaCmd::More)).await.unwrap();
    let videos = t.core.view().media;
    assert_eq!((videos.video_cards.len(), videos.video_more), (VIDEO_PAGE + 2, false));
}

/// The grid says which cards are near the screen (its window), and the view holds only
/// those: a player who scrolled far down has thousands of cards loaded, and each render would
/// build them all. With no window said, it holds every card loaded.
#[tokio::test]
async fn the_view_holds_only_the_cards_of_the_grid_s_window() {
    let posts: Vec<(u32, u32)> = (1..=3 * VIDEO_PAGE as u32).map(|post| (post, 1 + post % 28)).collect();
    let t = boot(&Shelf::with(vec![source("cats", &posts)])).await;
    t.core.dispatch(Command::Media(MediaCmd::More)).await.unwrap();
    t.core.dispatch(Command::Media(MediaCmd::More)).await.unwrap();
    let all = cards(&t);
    let videos = t.core.view().media;
    assert_eq!((all.len(), videos.video_first, videos.video_shown), (3 * VIDEO_PAGE, 0, 3 * VIDEO_PAGE as i32));

    t.core.dispatch(Command::Media(MediaCmd::Window { first: VIDEO_PAGE, count: 30 })).await.unwrap();
    let videos = t.core.view().media;
    assert_eq!((videos.video_first, videos.video_shown), (VIDEO_PAGE as i32, 3 * VIDEO_PAGE as i32));
    assert_eq!(cards(&t), all[VIDEO_PAGE..VIDEO_PAGE + 30], "the window's cards, in their places");

    let last = 3 * VIDEO_PAGE - 4;
    t.core.dispatch(Command::Media(MediaCmd::Window { first: last, count: 30 })).await.unwrap();
    assert_eq!(cards(&t), all[last..], "a window past the cards loaded holds those there are");

    // A new chip or search shows the first cards again: the window far down is gone with them.
    t.core.dispatch(Command::Media(MediaCmd::Filter(Some("cats".into())))).await.unwrap();
    assert_eq!(cards(&t), all[..VIDEO_PAGE], "a chip: the first cards");
    t.core.dispatch(Command::Media(MediaCmd::Window { first: last, count: 30 })).await.unwrap();
    t.core.dispatch(find(MediaPage::Catalog, "cats")).await.unwrap();
    assert_eq!(cards(&t).len(), VIDEO_PAGE, "a search: the first cards");
}

/// In every theme, the Media Catalog's grid says its window as it scrolls, and each card it
/// builds shows its own video: the view holds only the window's cards.
#[test]
fn the_media_catalog_s_grid_says_its_window_and_shows_each_card_in_its_place_in_every_theme() {
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let posts: Vec<(u32, u32)> = (1..=3 * VIDEO_PAGE as u32).map(|post| (post, 1 + post % 28)).collect();
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(vec![source("cats", &posts)]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.dispatch(Command::Media(MediaCmd::More));
        host.dispatch(Command::Media(MediaCmd::More));
        host.settle();
        rest(&mut host);
        let shows = |host: &crate::common::Composed| {
            let media = host.core().view().media;
            let window: Vec<String> = media.video_cards.iter().map(|c| c.title.clone()).collect();
            let tiles = host.values("video-card");
            assert!(!tiles.is_empty(), "{theme}: cards show");
            assert!(tiles.iter().all(|t| window.contains(t)), "{theme}: {tiles:?} not all in {window:?}");
            media
        };
        let top = shows(&host);
        assert_eq!(top.video_shown, 3 * VIDEO_PAGE as i32, "{theme}");
        assert_eq!(top.video_first, 0, "{theme}");
        assert!(top.video_cards.len() < 3 * VIDEO_PAGE, "{theme}: the grid said its window");

        for _ in 0..15 {
            host.navigate(Key::DownArrow);
        }
        host.settle();
        rest(&mut host);
        let down = shows(&host);
        assert!(down.video_first > 0, "{theme}: the window moved down with the grid");
    }
}

#[tokio::test]
async fn media_mode_is_kept_and_opens_again_at_the_next_start() {
    let shelf = Shelf::with(two_sources());
    let t = boot(&shelf).await;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    assert_eq!(saved_mode(&t), true);

    let host = FakeHost::new().plugin(plugin(Shelf::with(two_sources())));
    std::fs::copy(t.host.data_dir().join("config.json"), host.data_dir().join("config.json")).unwrap();
    let next = host.boot_core().await;
    next.until(Area::Navigation, |core| core.view().screen == ScreenId::MediaCatalog).await;

    // Back to the games: the next start opens on them.
    t.core.dispatch(Command::Back).await.unwrap();
    assert_eq!(t.core.view().screen, ScreenId::Home);
    assert_eq!(saved_mode(&t), false);
}

#[tokio::test]
async fn when_the_last_source_goes_media_mode_closes() {
    let shelf = Shelf::with(two_sources());
    let t = boot(&shelf).await;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();
    t.core.dispatch(Command::Media(MediaCmd::Filter(Some("dogs".into())))).await.unwrap();

    // A source that is gone takes its chip's filter with it.
    shelf.set(vec![source("cats", &[(1, 3)])]);
    t.until(Area::Media, |core| core.view().media.video_sources.len() == 1).await;
    assert_eq!(t.core.view().media.video_filter, "");
    assert_eq!(cards(&t), ["cats/1"]);

    shelf.set(Vec::new());
    t.until(Area::Navigation, |core| core.view().screen == ScreenId::Home).await;
    assert!(!t.core.view().media.media_available);
}

/// In every theme, Up from a Media page's chips moves the keys into the top bar, on Search: Enter
/// opens the Media Catalog, Down gives the keys back to the page, and Back from the bar leaves.
#[test]
fn up_from_a_media_page_s_chips_is_the_top_bar_where_search_opens_the_media_catalog_in_every_theme() {
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(two_sources()))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.media_available);
        host.settle();
        host.press_first("status:media");
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");

        // No saved video: the keys start on the chips, and Up is the top bar's Search.
        host.navigate(Key::UpArrow);
        assert!(host.lit("Search"), "{theme}: Up from the chips is Search");
        host.navigate(Key::Return);
        assert_eq!(host.core().view().screen, ScreenId::MediaCatalog, "{theme}");

        // From the first card: Up to the search's bar, Up to the chips, Up to Search, Down back
        // to the chips.
        host.navigate(Key::UpArrow);
        host.navigate(Key::UpArrow);
        host.navigate(Key::UpArrow);
        assert!(host.lit("Search"), "{theme}");
        host.navigate(Key::DownArrow);
        assert!(!host.lit("Search"), "{theme}: Down gives the keys back");
        assert!(host.lit("video-chip:"), "{theme}: on the All chip");

        // Back from the bar leaves the Media Catalog.
        host.navigate(Key::UpArrow);
        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");
    }
}

/// In every theme, the top bar's Media item opens the Media Library under the same top bar. There
/// Search opens the Media Catalog, a chip shows one source, and the same item, now Games, goes
/// back to the games.
#[test]
fn media_mode_shares_the_games_top_bar_with_search_on_the_media_catalog_in_every_theme() {
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(two_sources()))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.media_available);
        host.settle();

        host.press_first("status:media");
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");
        let tray = host.core().view().tray;
        let item = tray.iter().find(|i| i.id == "media").unwrap();
        assert_eq!(
            (item.name.as_str(), item.icon.as_str()),
            ("Games", "gamepad"),
            "{theme}: the same place, the other mode"
        );
        host.press_first("Search");
        assert_eq!(host.core().view().screen, ScreenId::MediaCatalog, "{theme}");
        assert_eq!(host.count("video-card"), 3, "{theme}");

        host.press_first("video-chip:dogs");
        assert_eq!(host.count("video-card"), 1, "{theme}: the Dogs chip shows only its videos");

        host.press_first("status:media");
        assert_eq!(host.core().view().screen, ScreenId::Home, "{theme}");
        host.press_first("status:media");
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}: and back to Media");
    }
}

/// In every theme, the Media Catalog's bar works with the keys as the Library's does: Sort opens
/// a list of the sorts, a quality filters the cards, and a letter typed on the grid starts a
/// search that Enter keeps among the last searches.
#[test]
fn the_media_catalog_s_search_sort_and_quality_work_with_the_keys_in_every_theme() {
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut cats = source("cats", &[(1, 3), (2, 5)]);
        (cats.videos[0].width, cats.videos[0].height) = (Some(3840), Some(2160));
        (cats.videos[1].width, cats.videos[1].height) = (Some(1280), Some(720));
        let sources = vec![cats, source("dogs", &[(7, 4)])];
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(sources))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.media_available);
        host.settle();
        host.press_first("status:media");
        host.press_first("Search");
        assert_eq!(host.core().view().screen, ScreenId::MediaCatalog, "{theme}");
        assert_eq!(host.count("video-card"), 3, "{theme}");

        // Up from the first card is the search box, past the row of qualities where the theme
        // has one; Right is Sort, whose list has the sorts.
        host.navigate(Key::UpArrow);
        if theme == theme_classic::ID {
            assert!(host.lit("media-quality:"), "{theme}: the qualities' row is over the grid");
            host.navigate(Key::UpArrow);
        }
        host.navigate(Key::RightArrow);
        assert!(host.lit("media-sort"), "{theme}: on Sort");
        host.navigate(Key::Return);
        assert_eq!(host.values("media-sort-option"), ["newest", "title", "length", "size"], "{theme}");
        host.navigate(Key::DownArrow);
        host.navigate(Key::Return);
        assert_eq!(host.core().view().media.video_sort, "title", "{theme}");
        assert_eq!(host.count("media-sort-option"), 0, "{theme}: the list closed");

        // The qualities: a list under a button of the bar, or a row of chips under it.
        if theme == theme_default::ID {
            host.navigate(Key::RightArrow);
            assert!(host.lit("media-quality"), "{theme}: on the qualities' button");
            host.navigate(Key::Return);
            host.navigate(Key::DownArrow);
            host.navigate(Key::Return);
        } else {
            host.navigate(Key::DownArrow);
            assert!(host.lit("media-quality:"), "{theme}: on the All chip");
            host.navigate(Key::RightArrow);
            host.navigate(Key::Return);
        }
        assert!(host.core().view().media.video_qualities.iter().any(|q| q.id == "4K" && q.on), "{theme}");
        assert_eq!(host.values("video-card"), ["cats clip 1"], "{theme}: the 4K video only");

        // Off again, and down to the grid, where a letter starts a search.
        host.dispatch(quality(MediaPage::Catalog, None));
        host.navigate(Key::DownArrow);
        host.type_text("d");
        host.type_text("o");
        host.wait(std::time::Duration::from_millis(400));
        assert_eq!(host.core().view().media.video_query, "do", "{theme}");
        assert_eq!(host.values("video-card"), ["dogs clip 7"], "{theme}");
        // In the box, P types: it plays now only on the grid.
        host.type_text("p");
        host.wait(std::time::Duration::from_millis(400));
        assert_eq!(host.core().view().media.video_query, "dop", "{theme}: P typed in the box");
        let played = host.platform.calls().into_iter().filter(|c| {
            use launcher_testkit::PlatformCall::{OpenPath, PlayVideo, StreamVideo};
            matches!(c, StreamVideo { .. } | PlayVideo { .. } | OpenPath(_))
        });
        assert_eq!(played.count(), 0, "{theme}: P played nothing");
        host.navigate(Key::Backspace);
        host.wait(std::time::Duration::from_millis(400));
        assert_eq!(host.core().view().media.video_query, "do", "{theme}");
        host.navigate(Key::Return);
        assert_eq!(host.core().view().media.media_recent, ["do"], "{theme}: Enter keeps the search");
    }
}
