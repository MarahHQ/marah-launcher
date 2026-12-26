//! The memory guard: the heap stays flat while the player pages through a big Catalog, and
//! while they go back and forth between its screens. It counts the live heap with `dhat`, so it
//! is a test binary of its own: its allocator counts every allocation of the process.
//!
//! The bounds are the app's targets for a small device: paging through the whole Catalog adds at
//! most 50 MB, and 20 round trips at most 10 MB more than one. 1000 games, so it runs in a
//! minute or two under `dhat`, which takes a backtrace of each allocation.
//!
//! And the Game Catalog keeps no list in memory once it hands one over, the refreshed copy or
//! its base copy (ADR 0008): the core keeps the heads, and the release store the rest.
//!
//! `dhat` counts one test at a time: [`ONE_AT_A_TIME`] keeps the tests apart.

#[path = "seams/common/mod.rs"]
#[allow(unused_imports, reason = "the seam tests' helpers: this test uses a few of them")]
mod common;

use common::*;
use launcher_core::{Command, Route};
use slint::platform::Key;

#[global_allocator]
static HEAP: dhat::Alloc = dhat::Alloc;

const MB: usize = 1024 * 1024;

/// Held by each test: the heap counts are the whole process's.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The bytes allocated and not freed yet.
fn live() -> usize {
    dhat::HeapStats::get().curr_bytes
}

/// The Game Catalog's PS5 list with `n` games, each with a cover from the store.
fn topics(n: u32) -> serde_json::Value {
    let topics: Vec<serde_json::Value> = (0..n)
        .map(|n| {
            serde_json::json!({ "id": (n + 1).to_string(), "title": format!("[PS5] Game {n:05}"),
            "magnet": format!("magnet:?xt=urn:btih:{:040x}", n + 1), "published_at": "2026-01-01",
            "game_info": { "name": format!("Game {n:05}"), "title_id": format!("PPSA{:05}", n + 1) } })
        })
        .collect();
    serde_json::json!(topics)
}

/// Pages down `times`, loading the covers each page brings near, as the app does.
fn page_down(host: &mut Composed, times: usize) {
    for _ in 0..times {
        host.navigate(Key::PageDown);
        host.settle();
        host.pump();
        host.load_images();
    }
}

#[test]
fn the_heap_stays_flat_while_paging_the_catalog_and_going_back_and_forth() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let _profiler = dhat::Profiler::builder().testing().trim_backtraces(Some(4)).build();
    let mut host = composed(|h| {
        h.plugin(FakeCatalog::new("emu-kyty").system("PS4").games([]).build().console("PS5"))
            .plugin(FakeStore::new("store").covers().build())
            .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
    });
    // Every cover the store names: as big as a store's box art.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(1000, 1500, image::Rgb([40, 90, 170]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    host.test.http.serve_under("https://art.example/", png.into_inner());
    host.ui.start().unwrap();
    host.serve_catalog(&[("ps5", topics(1000))]);
    host.resize(1600.0, 900.0);
    host.dispatch(Command::Navigate(Route::Catalog));
    host.advance(std::time::Duration::from_millis(100));
    host.settle();
    host.pump();
    host.load_images();

    // A few pages first: the grid's own first allocations aren't growth.
    page_down(&mut host, 20);
    let warm = live();
    page_down(&mut host, 60);
    let paged = live();
    let shown = host.core().view().catalog.games.total;
    let covers = host.ui.images_loaded();
    let pixels = host.ui.image_bytes();
    eprintln!(
        "paging: {} MB after 20 pages, {} MB after 80, of {shown} games; {covers} images in memory, {} MB of pixels",
        warm / MB,
        paged / MB,
        pixels / MB
    );
    assert!(covers > 0, "the covers near the screen came in");
    // The cache keeps 90 card covers and 12 big pictures: the pages behind hold none.
    assert!(covers <= 90 + 12, "{covers} images in memory after 80 pages");
    // At the size a 1600 × 900 window shows them: 90 card covers of 224 × 336, and big
    // pictures of the games paged past within three windows of 1680 × 945.
    let most = 90 * 224 * 336 * 4 + 3 * 1680 * 945 * 4;
    assert!(
        pixels <= most,
        "{} MB of pixels for {covers} images, past the {} MB the window shows",
        pixels / MB,
        most / MB
    );
    assert!(
        paged <= warm + 50 * MB,
        "80 pages hold {} MB more than 20: the heap grows with the cards paged past",
        (paged - warm) / MB
    );

    // Back and forth: Home, then the Catalog again, paged down a little.
    let round = |host: &mut Composed| {
        host.dispatch(Command::Navigate(Route::Home));
        host.settle();
        host.pump();
        host.dispatch(Command::Navigate(Route::Catalog));
        host.settle();
        host.pump();
        page_down(host, 1);
    };
    round(&mut host);
    let once = live();
    for _ in 1..20 {
        round(&mut host);
    }
    let twenty = live();
    eprintln!("round trips: {} MB after 1, {} MB after 20", once / MB, twenty / MB);
    assert!(twenty <= once + 10 * MB, "20 round trips hold {} MB more than 1", twenty.saturating_sub(once) / MB);
}

/// The forum of the catalog the refresh test serves, and the files of its refresh.
const FORUM: &str = "https://xyz.net/forum/viewforum.php?f=546";
const FEED: &str = include_str!("../../plugins/services/release-catalog/fixtures/forum-546.atom");
const PVC: &str = include_str!("../../plugins/services/release-catalog/fixtures/pvc-546.json");

/// The PS5 catalog with `n` releases of the forum [`FORUM`], as the catalog address serves it.
fn catalog(n: u32) -> String {
    let topics: Vec<serde_json::Value> = (0..n)
        .map(|n| {
            serde_json::json!({ "id": (7_000_000 + n).to_string(), "title": format!("[PS5] Game {n:05} [EUR / v1.01]"),
                "size": "1.00 GB", "seeders": 1, "magnet": format!("magnet:?xt=urn:btih:{:040x}", n + 1),
                "published_at": "2026-09-01", "source": FORUM, "platform": "PS5",
                "game_info": { "name": format!("Game {n:05}"), "title_id": format!("PPSA{:05}", n + 1), "region": "EUR",
                    "version": "v1.01", "genre": "Action", "developer": "A studio",
                    "release_summary": format!("Game {n:05}, a game of {n} levels.") } })
        })
        .collect();
    serde_json::json!({ "source": FORUM, "complete": true, "collected_at": "2026-10-01T00:00:00Z",
        "translation": { "language": "en" }, "topic_count": n, "topics": topics })
    .to_string()
}

#[tokio::test(flavor = "current_thread")]
async fn the_game_catalog_keeps_one_copy_of_a_refreshed_catalog() {
    use launcher_api::{ConfigScope, ReleaseSource};
    use launcher_testkit::FakeHost;
    let _one = ONE_AT_A_TIME.lock().await;
    let _profiler = dhat::Profiler::builder().testing().trim_backtraces(Some(4)).build();
    let t = FakeHost::new()
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .boot_core()
        .await;
    let sources = "https://xyz.dev/catalog-sources.json";
    t.http.serve(
        sources,
        serde_json::json!({ "ps5": { "platform": "PS5",
        "forums": [{ "key": "ps5", "url": FORUM, "tag": "PS5" }] } })
        .to_string(),
    );
    t.http.serve("https://xyz.dev/catalog/ps5.json", catalog(4000));
    t.http.serve(&release_catalog::refresh::feed_url("546"), FEED);
    t.http.serve(&release_catalog::refresh::list_url("546"), PVC);
    let set = |refresh: bool| Command::SetConfig {
        plugin: id("release-catalog"),
        scope: ConfigScope::Emulator,
        value: serde_json::json!({ "catalog_url": "https://xyz.dev/catalog", "sources_url": sources,
            "refresh_from_forums": refresh }),
    };
    let ps5 = launcher_api::Console::new("PS5").unwrap();
    let releases = t.core.kernel().provided(&id("release-catalog")).await.unwrap().releases.unwrap();
    let list = async || releases.releases(&ps5).await.unwrap().expect("a PS5 catalog");
    let tick = std::time::Duration::from_millis(10);

    // The copy fetched from the catalog address, with no refresh.
    t.core.dispatch(set(false)).await.unwrap();
    for _ in 0..100 {
        if list().await.source == ReleaseSource::Fetched {
            break;
        }
        t.clock.advance(tick).await;
    }
    let before = live();
    let one = list().await;
    let size = live() - before;
    assert_eq!(one.source, ReleaseSource::Fetched);
    drop(one);
    let fetched = live();

    // Then the refreshed copy of it.
    t.core.dispatch(set(true)).await.unwrap();
    list().await;
    let kept = t.data_dir().join("plugins/release-catalog/refreshed/ps5.meta.json");
    assert!(t.until_clock(tick, 100, || kept.exists()).await, "the refresh kept its copy");
    let shown = list().await;
    assert_ne!(shown.updated, "2026-10-01T00:00:00Z", "the refreshed copy is shown, with the time of its refresh");
    drop(shown);
    let refreshed = live();
    eprintln!(
        "one list {} KB; {} KB live with the fetched copy, {} KB with the refreshed copy",
        size / 1024,
        fetched / 1024,
        refreshed / 1024
    );
    // The whole heap, the core's too, is less than half a list: the plugin holds no list.
    assert!(
        fetched < size / 2,
        "{} KB live with a fetched list of {} KB: the plugin holds it",
        fetched / 1024,
        size / 1024
    );
    assert!(
        refreshed < fetched + size / 2,
        "the base copy stays in memory beside the refreshed copy: {} KB more, a list is {} KB",
        refreshed.saturating_sub(fetched) / 1024,
        size / 1024
    );
}

/// As many games as the biggest catalogs hold together.
const GAMES: u32 = 13_208;

/// A catalog's topics as the forums have them: each with its facts, words about the game and a
/// cover. The words make a release as big as the bundled catalogs' mean, about 4.5 KB
/// ([`a_release_s_head_is_a_third_of_the_release_or_less`] measures it).
fn rich_topics(n: u32) -> serde_json::Value {
    let words = "Words about the game, its story, its levels and how it plays. ".repeat(46);
    let topics: Vec<serde_json::Value> = (0..n)
        .map(|n| {
            serde_json::json!({ "id": (7_000_000 + n).to_string(), "title": format!("[PS5] Game {n:05} [EUR / v1.01]"),
                "size": "1.00 GB", "seeders": 1, "magnet": format!("magnet:?xt=urn:btih:{:040x}", n + 1),
                "published_at": "2026-09-01", "platform": "PS5",
                "game_info": { "name": format!("Game {n:05}"), "title_id": format!("PPSA{:05}", n + 1), "region": "EUR",
                    "version": "v1.01", "genre": "Action", "developer": "A studio", "publisher": "A publisher",
                    "release_date": "2024-05-06", "cover": format!("https://art.example/{n}.jpg"),
                    "release_summary": format!("Game {n:05}. {words}") } })
        })
        .collect();
    serde_json::json!(topics)
}

/// What the app keeps of a catalog of [`GAMES`] games with `store` holding the releases: the
/// heap the catalog adds, the plugin's and the core's. And the size of a list of them.
async fn kept_of_a_big_catalog(store: Option<std::sync::Arc<dyn launcher_core::ReleaseStore>>) -> (usize, usize) {
    use launcher_testkit::{FakeCatalog, FakeHost};
    let mut host = FakeHost::new().plugin(FakeCatalog::kyty().build());
    if let Some(store) = store {
        host = host.release_store(store);
    }
    let t = host.built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default())).boot_core().await;
    // Served before the count: the fake web's copy of the file isn't the app's.
    t.http.serve(&format!("{CATALOG_URL}/ps5.json"), catalog_file(rich_topics(GAMES)));
    let before = live();
    let address = serde_json::json!({ "catalog_url": CATALOG_URL, "hide_without_images": false });
    t.core
        .dispatch(Command::SetConfig {
            plugin: id("release-catalog"),
            scope: launcher_api::ConfigScope::Emulator,
            value: address,
        })
        .await
        .unwrap();
    catalogs_fetched(&t.core).await;
    t.core.dispatch(Command::Navigate(Route::Catalog)).await.unwrap();
    assert_eq!(t.core.view().catalog.games.all, GAMES as usize, "every game is offered");
    let grown = live().saturating_sub(before);
    // A list of them, as the plugin hands it out.
    let ps5 = launcher_api::Console::new("PS5").unwrap();
    let releases = t.core.kernel().provided(&id("release-catalog")).await.unwrap().releases.unwrap();
    let at = live();
    let list = releases.releases(&ps5).await.unwrap().expect("a PS5 catalog");
    let size = live().saturating_sub(at);
    drop(list);
    (grown, size)
}

#[tokio::test(flavor = "current_thread")]
async fn the_core_keeps_only_the_heads_of_a_big_catalog_and_the_store_the_rest() {
    let _one = ONE_AT_A_TIME.lock().await;
    let _profiler = dhat::Profiler::builder().testing().trim_backtraces(Some(4)).build();
    let dir = tempfile::tempdir().unwrap();
    let store = launcher_release_store::DiskReleases::open(&dir.path().join("releases.redb")).unwrap();
    let (kept, list) = kept_of_a_big_catalog(Some(std::sync::Arc::new(store))).await;
    eprintln!("the app keeps {} KB of {GAMES} games; a list of them is {} KB", kept / 1024, list / 1024);
    assert!(
        kept < list / 2,
        "the app keeps {} KB of {GAMES} games, a list of them is {} KB: more than their heads",
        kept / 1024,
        list / 1024
    );
}

/// The consoles whose catalogs the Game Catalog bundles.
const BUNDLED: [&str; 7] = ["Genesis", "NES", "PC", "PS1", "PS4", "PS5", "Switch"];

#[tokio::test(flavor = "current_thread")]
async fn a_release_s_head_is_a_third_of_the_release_or_less() {
    use launcher_testkit::FakeHost;
    let _one = ONE_AT_A_TIME.lock().await;
    let _profiler = dhat::Profiler::builder().testing().trim_backtraces(Some(4)).build();
    let t = FakeHost::new()
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .boot_core()
        .await;
    let releases = t.core.kernel().provided(&id("release-catalog")).await.unwrap().releases.unwrap();
    let mut lists = Vec::new();
    for console in BUNDLED {
        let console = launcher_api::Console::new(console).unwrap();
        // Read once, so the plugin's own copy is in before the count.
        releases.releases(&console).await.unwrap();
        lists.push(console);
    }
    let at = live();
    let mut all = Vec::new();
    for console in &lists {
        all.extend(releases.releases(console).await.unwrap().expect("a bundled catalog").releases);
    }
    let whole = live().saturating_sub(at);
    let at = live();
    let heads: Vec<launcher_core::ReleaseHead> = all.iter().map(launcher_core::ReleaseHead::of).collect();
    let held = live().saturating_sub(at);
    let n = heads.len().max(1);
    eprintln!(
        "{n} releases: {} B each whole, {} B each as a head ({} KB, {} KB)",
        whole / n,
        held / n,
        whole / 1024,
        held / 1024
    );
    assert!(held * 3 <= whole, "a head is {} B, a release {} B", held / n, whole / n);
}

/// The most a shown theme and an empty core hold: the theme's lowered tree (about 80 MB of the
/// Classic theme), its images (about 18 MB) and the core, with room for the theme to grow.
/// Slint's compile state (the type loaders, before and after the passes) held 145 MB more, and
/// goes once the theme is built (`third_party/slint-interpreter/NOTICE.md`).
const SHOWN_THEME: usize = 128 * MB;

#[test]
fn a_shown_theme_keeps_none_of_slint_s_compile_state() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let _profiler = dhat::Profiler::builder().testing().trim_backtraces(Some(4)).build();
    let before = live();
    let mut host = composed(|h| h);
    host.ui.start().unwrap();
    host.settle();
    host.pump();
    let held = live() - before;
    assert!(held < SHOWN_THEME, "a shown theme holds {} MB", held / MB);
}
