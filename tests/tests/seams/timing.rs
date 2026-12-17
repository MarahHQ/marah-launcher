//! Opt-in, `MARAH_TIMING=1`: how long the Catalog's view takes to build and bind with the
//! bundled catalogs, which are as big as the project's `assets/catalog/` makes them, and how the
//! renders go in the first 10 s of a start with a big library. Prints the times; checks only
//! that the Catalog and the Library have their games.

use std::time::{Duration, Instant};

use crate::common::*;
use launcher_core::{Command, Route, Timed};
use launcher_testkit::FakeSystem;

#[test]
fn the_catalog_s_view_builds_and_binds_in_time() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    let mut host = composed(|h| {
        h.plugin(FakeCatalog::new("emu-kyty").system("PS5").games(["Alpha"]).build().console("PS5"))
            .plugin(FakeCatalog::new("emu-shadps4").system("PS4").games(["Beta"]).build().console("PS4"))
            .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
    });
    host.ui.start().unwrap();
    // Each view built once, as in the app.
    host.core().check_partial_views(false);
    host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
    let started = Instant::now();
    host.dispatch(Command::Navigate(Route::Catalog));
    eprintln!("first Catalog open, with reading the catalogs: {:?}", started.elapsed());
    let started = Instant::now();
    host.dispatch(Command::Navigate(Route::Home));
    host.dispatch(Command::Navigate(Route::Catalog));
    eprintln!("Catalog open again: {:?}", started.elapsed());

    let total = host.core().view().catalog.games.total;
    assert!(total > 0, "the bundled catalogs have games");
    let runs = 20;
    let started = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(host.core().view());
    }
    eprintln!("{total} games: core.view() {:?} each", started.elapsed() / runs);
    let started = Instant::now();
    for _ in 0..runs {
        host.ui.render().unwrap();
    }
    eprintln!("ui.render() (view and bind) {:?} each", started.elapsed() / runs);
    let started = Instant::now();
    host.dispatch(Command::CatalogSort(launcher_core::Sort::Rating));
    host.dispatch(Command::CatalogSearch("the".into()));
    eprintln!("a sort and a search: {:?}", started.elapsed());
}

/// How many games the start's library has, and over how many game folders.
const GAMES: usize = 500;
const FOLDERS: u32 = 3;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn timed(what: &str, t: &Timed) {
    eprintln!(
        "{what}: {} runs, mean {:.2} ms, worst {:.2} ms, total {:.1} ms",
        t.count,
        ms(t.mean()),
        ms(t.worst),
        ms(t.total)
    );
}

/// The first 10 s of a start, as the app runs it: the theme, the first render, then a frame
/// each 16 ms that runs the work that came back, polls the shell, and ticks it each 250 ms. The
/// library has 500 games over 3 game folders on disk, and a system plugin reads the machine.
#[test]
fn the_first_10_seconds_of_a_start_render_in_time() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    let folders: Vec<tempfile::TempDir> = (0..FOLDERS).map(|_| tempfile::tempdir().unwrap()).collect();
    let titles: Vec<String> = (0..GAMES).map(|i| format!("Game {i:03}")).collect();
    for (i, title) in titles.iter().enumerate() {
        std::fs::create_dir_all(folders[i % FOLDERS as usize].path().join(title)).unwrap();
    }
    let system = FakeSystem::new();
    // As the app runs: the Default theme, the Game Catalog with its bundled catalogs.
    let mut host = composed_first_run(|h| {
        h.plugin(
            FakeCatalog::new("emu-kyty")
                .system("PS5")
                .in_folders_over(FOLDERS)
                .games(titles.iter().map(String::as_str))
                .build()
                .console("PS5"),
        )
        .plugin(FakeCatalog::new("emu-shadps4").system("PS4").games(["Beta"]).build().console("PS4"))
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .plugin(system.plugin())
    });
    let paths = folders.iter().map(|f| f.path().to_path_buf()).collect();
    host.rt.block_on(host.core().dispatch(Command::SetFolders { name: "games".into(), paths })).unwrap();

    let started = Instant::now();
    host.ui.start().unwrap();
    // Each view built once, as in the app.
    host.core().check_partial_views(false);
    let theme = started.elapsed();
    {
        let _inside = host.rt.enter();
        host.core().scan_soon();
    }
    host.render().unwrap();
    let first = started.elapsed();
    let frame = Duration::from_millis(16);
    let mut since_tick = Duration::ZERO;
    let mut waited = Duration::ZERO;
    while waited < Duration::from_secs(10) {
        host.run_work();
        host.advance(frame);
        host.poll();
        since_tick += frame;
        if since_tick >= launcher_ui_host::TICK {
            since_tick = Duration::ZERO;
            host.on_tick();
        }
        waited += frame;
    }
    let all = host.core().view().home.library.all;
    assert_eq!(all, GAMES + 1, "the library has its games, and Beta");

    let (ui, core) = (host.shell.timings(), host.core().timings());
    eprintln!("the theme shown in {:.1} ms; the first render done {:.1} ms after the start", ms(theme), ms(first));
    timed("renders", &ui.renders);
    timed("core views", &core.views);
    timed("snapshots", &core.snapshots);
    timed("files read ahead, off the UI thread", &core.files);
    timed("polls", &ui.polls);
    timed("ticks", &ui.ticks);
    timed("UI lock waits", &core.ui_lock_waits);

    // With the whole library in: what each render costs from now on.
    let runs = 20;
    for _ in 0..runs {
        host.render().unwrap();
    }
    let (after, core_after) = (host.shell.timings().renders.since(&ui.renders), host.core().timings());
    eprintln!("with the library in, a render: mean {:.2} ms", ms(after.mean()));
    let views = core_after.views.since(&core.views);
    let snapshots = core_after.snapshots.since(&core.snapshots);
    eprintln!("  of it, the view {:.2} ms, its snapshot {:.2} ms", ms(views.mean()), ms(snapshots.mean()));
}

/// How many videos the Media Catalog's timing has, over how many sources: as many as a
/// player's 18 Telegram channels list.
const VIDEOS: usize = 17_000;
const SOURCES: usize = 18;

/// Opt-in, as above: what a view and a render cost with a Media Catalog of [`VIDEOS`] videos,
/// against the same app with none. Every render builds the Media pages' view, on whatever
/// screen.
#[test]
fn a_big_media_catalog_s_cost_in_each_view_and_render() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    use crate::media::{Shelf, plugin};
    let sources = big_sources();
    for (what, shelf) in [("no videos", Vec::new()), ("17,000 videos", sources)] {
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(shelf.clone()))));
        host.ui.start().unwrap();
        // Each view built once, as in the app.
        host.core().check_partial_views(false);
        host.until(launcher_core::Area::Media, |core| core.view().media.video_loaded);
        host.render().unwrap();
        let runs = 20;
        let started = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(host.core().view());
        }
        let view = started.elapsed() / runs;
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render().unwrap();
        }
        let render = started.elapsed() / runs;
        eprintln!("{what} on Home: core.view() {:.2} ms, ui.render() {:.2} ms", ms(view), ms(render));
        if !host.core().view().media.media_available {
            continue;
        }
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render().unwrap();
        }
        eprintln!("{what} on the Media Catalog: ui.render() {:.2} ms", ms(started.elapsed() / runs));
    }
}

/// Opt-in, as above: what the Telegram plugin's asks cost with copies as big as a player's 18
/// channels, 17,000 videos, the biggest 7,661: its sources, and its Media Catalog buttons.
#[test]
fn the_telegram_plugin_s_asks_with_big_channel_copies() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let host = launcher_testkit::FakeHost::new();
        let sizes: Vec<usize> = std::iter::once(7_661).chain(std::iter::repeat_n(519, 17)).collect();
        let names: Vec<String> = (0..sizes.len()).map(|c| format!("channel{c}")).collect();
        let dir = host.data_dir().join("plugins/telegram-channels/channels");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, size) in names.iter().zip(&sizes) {
            let videos: serde_json::Map<String, serde_json::Value> = (1..=*size as u64)
                .map(|n| {
                    let video = launcher_api::Video {
                        id: format!("{name}/{n}"),
                        source: name.clone(),
                        title: format!("Show {} S01E{:02} 1080p WEB-DL", n % 400, n % 30),
                        caption: "A caption of a few lines.\nWith a second line, and a link.".repeat(3),
                        posted: "2026-05-14T10:00:00+00:00".into(),
                        link: format!("https://t.me/{name}/{n}"),
                        thumbnail: Some(format!("https://cdn4.telesco.pe/file/{n}.jpg")),
                        downloadable: true,
                        ..launcher_api::Video::default()
                    };
                    (n.to_string(), serde_json::to_value(video).unwrap())
                })
                .collect();
            let kept = serde_json::json!({ "format": 5, "title": name, "videos": videos, "newest": size,
                "complete": true, "read": 4_000_000_000_u64 });
            std::fs::write(dir.join(format!("{name}.json")), kept.to_string()).unwrap();
        }
        let config = serde_json::json!({ "plugins": { "telegram-channels": { "emulator": { "channels": names } } } });
        std::fs::write(host.data_dir().join("config.json"), config.to_string()).unwrap();
        let bytes: u64 = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        let plugin = telegram_channels::TelegramChannels::default();
        let t = host.built_in(launcher_api::PluginBox::code(plugin)).boot_core().await;
        let provided = t.core.kernel().provided(&id("telegram-channels")).await.unwrap();
        let (videos, slots) = (provided.videos.unwrap(), provided.slots.unwrap());
        let runs = 5;
        let started = Instant::now();
        let mut count = 0;
        for _ in 0..runs {
            count = videos.sources().await.unwrap().iter().map(|s| s.videos.len()).sum();
        }
        eprintln!("{count} videos in {} MB: sources() {:.1} ms", bytes / 1_000_000, ms(started.elapsed() / runs));
        let request = launcher_api::SlotRequest { slot: launcher_api::SlotId::MediaAction, game: None };
        let started = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(slots.items(&request).await.unwrap());
        }
        eprintln!("items(media.action) {:.1} ms", ms(started.elapsed() / runs));
    });
}

/// Opt-in, as above: the baseline of the work that updates only what changed. With 500 games,
/// the bundled Game Catalog and a Media Catalog of [`VIDEOS`] videos, on each screen: a whole
/// render, the core's view in it, and so the binding; then a render after a change in Notices
/// only, which today builds the game lists again only when a change moves them.
#[test]
fn what_a_render_costs_on_each_screen_with_big_lists() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    use crate::media::{Shelf, plugin};
    let folders: Vec<tempfile::TempDir> = (0..FOLDERS).map(|_| tempfile::tempdir().unwrap()).collect();
    let titles: Vec<String> = (0..GAMES).map(|i| format!("Game {i:03}")).collect();
    for (i, title) in titles.iter().enumerate() {
        std::fs::create_dir_all(folders[i % FOLDERS as usize].path().join(title)).unwrap();
    }
    let sources: Vec<launcher_api::VideoSource> = (0..SOURCES)
        .map(|s| {
            let id = format!("channel{s}");
            let videos = (0..VIDEOS / SOURCES)
                .map(|n| launcher_api::Video {
                    id: format!("{id}/{n}"),
                    source: id.clone(),
                    title: format!("Show {} S01E{:02} 1080p WEB-DL", n % 400, n % 30),
                    posted: format!("2026-{:02}-{:02}T10:{:02}:00+00:00", 1 + n % 12, 1 + n % 28, n % 60),
                    downloadable: true,
                    ..launcher_api::Video::default()
                })
                .collect();
            launcher_api::VideoSource { id: id.clone(), title: format!("Channel {s}"), videos, ..Default::default() }
        })
        .collect();
    let mut host = composed_first_run(|h| {
        h.plugin(
            FakeCatalog::new("emu-kyty")
                .system("PS5")
                .in_folders_over(FOLDERS)
                .games(titles.iter().map(String::as_str))
                .build()
                .console("PS5"),
        )
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .plugin(plugin(Shelf::with(sources)))
    });
    let paths = folders.iter().map(|f| f.path().to_path_buf()).collect();
    host.rt.block_on(host.core().dispatch(Command::SetFolders { name: "games".into(), paths })).unwrap();
    host.ui.start().unwrap();
    // Each view built once, as in the app.
    host.core().check_partial_views(false);
    host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
    host.until(launcher_core::Area::Media, |core| core.view().media.video_loaded);
    host.dispatch(Command::Navigate(Route::Catalog));
    host.dispatch(Command::Navigate(Route::Home));
    assert_eq!(host.core().view().home.library.all, GAMES, "the library has its games");

    let runs = 20;
    let screens = [
        ("Home", Route::Home),
        ("Library", Route::Library),
        ("Game Catalog", Route::Catalog),
        ("Media Catalog", Route::MediaCatalog),
        ("Settings", Route::Settings),
    ];
    eprintln!("{GAMES} games, {VIDEOS} videos, {runs} runs each, mean ms:");
    eprintln!("{:<14} {:>8} {:>8} {:>9} {:>8} {:>10}", "screen", "render", "view", "snapshot", "bind", "notices");
    for (name, route) in screens {
        host.dispatch(Command::Navigate(route));
        host.render().unwrap();
        let (ui, core) = (host.shell.timings(), host.core().timings());
        for _ in 0..runs {
            host.render().unwrap();
        }
        let render = host.shell.timings().renders.since(&ui.renders).mean();
        let view = host.core().timings().views.since(&core.views).mean();
        let snapshot = host.core().timings().snapshots.since(&core.snapshots).mean();
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render_after(&[launcher_core::Area::Notices]).unwrap();
        }
        let notices = started.elapsed() / runs;
        eprintln!(
            "{name:<14} {:>8.2} {:>8.2} {:>9.2} {:>8.2} {:>10.2}",
            ms(render),
            ms(view),
            ms(snapshot),
            ms(render.saturating_sub(view)),
            ms(notices)
        );
    }

    // A move on the Game Catalog's grid: the core hears the selection, and the render after it.
    host.dispatch(Command::Navigate(Route::Catalog));
    host.render().unwrap();
    let keys: Vec<String> = host.core().view().catalog.games.games.iter().take(2).map(|g| g.key.clone()).collect();
    let (ui, core) = (host.shell.timings(), host.core().timings());
    for i in 0..runs as usize {
        host.dispatch(Command::Select(keys[i % keys.len()].parse().unwrap()));
        host.ui.render_after(&[launcher_core::Area::Selection]).unwrap();
    }
    let render = host.shell.timings().renders.since(&ui.renders).mean();
    let view = host.core().timings().views.since(&core.views).mean();
    eprintln!(
        "a move on the Game Catalog: render {:.2}, view {:.2}, bind {:.2}",
        ms(render),
        ms(view),
        ms(render.saturating_sub(view))
    );
}

/// [`VIDEOS`] videos over [`SOURCES`] sources, as a player's Telegram channels list them.
fn big_sources() -> Vec<launcher_api::VideoSource> {
    (0..SOURCES)
        .map(|s| {
            let id = format!("channel{s}");
            let videos = (0..VIDEOS / SOURCES)
                .map(|n| launcher_api::Video {
                    id: format!("{id}/{n}"),
                    source: id.clone(),
                    title: format!("Show {} S01E{:02} 1080p WEB-DL", n % 400, n % 30),
                    caption: format!("Episode {n} of the show.\nWatch it here."),
                    posted: format!("2026-{:02}-{:02}T10:{:02}:00+00:00", 1 + n % 12, 1 + n % 28, n % 60),
                    width: Some(if n % 3 == 0 { 1280 } else { 1920 }),
                    height: Some(if n % 3 == 0 { 720 } else { 1080 }),
                    downloadable: true,
                    ..launcher_api::Video::default()
                })
                .collect();
            launcher_api::VideoSource { id: id.clone(), title: format!("Channel {s}"), videos, ..Default::default() }
        })
        .collect()
}

/// Opt-in, as above: a Media Catalog search the player typed and left must not slow down the
/// renders of other screens. Each render on Home costs about the same with the search as
/// without it.
#[test]
fn a_media_search_left_set_keeps_home_s_renders_fast() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    use crate::media::{Shelf, plugin};
    use launcher_core::{MediaCmd, MediaPage};
    let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(big_sources()))));
    host.ui.start().unwrap();
    // Each view built once, as in the app.
    host.core().check_partial_views(false);
    host.until(launcher_core::Area::Media, |core| core.view().media.video_loaded);
    let runs = 20;
    let each = |host: &mut Composed| {
        host.render().unwrap();
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render().unwrap();
        }
        started.elapsed() / runs
    };
    let plain = each(&mut host);
    host.dispatch(Command::Navigate(Route::MediaCatalog));
    // A word no video has: the search goes through every video twice, the second time for
    // near spellings.
    host.dispatch(Command::Media(MediaCmd::Search { page: MediaPage::Catalog, text: "zebra".into() }));
    host.dispatch(Command::Navigate(Route::Home));
    let searched = each(&mut host);
    eprintln!("a render on Home: {:.2} ms, with a Media search left set {:.2} ms", ms(plain), ms(searched));
    assert!(searched < plain * 2 + Duration::from_millis(1), "{searched:?} against {plain:?}");
}

/// Opt-in, as above: the same for a game Catalog search, with the bundled catalogs.
#[test]
fn a_catalog_search_left_set_keeps_home_s_renders_fast() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    let mut host = composed(|h| {
        h.plugin(FakeCatalog::new("emu-kyty").system("PS5").games(["Alpha"]).build().console("PS5"))
            .plugin(FakeCatalog::new("emu-shadps4").system("PS4").games(["Beta"]).build().console("PS4"))
            .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
    });
    host.ui.start().unwrap();
    host.core().check_partial_views(false);
    host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
    host.dispatch(Command::Navigate(Route::Catalog));
    assert!(host.core().view().catalog.games.total > 0, "the bundled catalogs have games");
    host.dispatch(Command::Navigate(Route::Home));
    let runs = 20;
    let each = |host: &mut Composed| {
        host.render().unwrap();
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render().unwrap();
        }
        started.elapsed() / runs
    };
    let plain = each(&mut host);
    host.dispatch(Command::Navigate(Route::Catalog));
    host.dispatch(Command::CatalogSearch("zebra".into()));
    host.dispatch(Command::Navigate(Route::Home));
    let searched = each(&mut host);
    eprintln!("a render on Home: {:.2} ms, with a Catalog search left set {:.2} ms", ms(plain), ms(searched));
    assert!(searched < plain * 2 + Duration::from_millis(1), "{searched:?} against {plain:?}");
}

/// Opt-in, as above: what a render costs once the player scrolled far down the Media
/// Catalog: 2,000 cards loaded, against the first page.
#[test]
fn a_media_catalog_scrolled_far_down_renders_in_time() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    use crate::media::{Shelf, plugin};
    use launcher_core::MediaCmd;
    let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(big_sources()))));
    host.ui.start().unwrap();
    host.core().check_partial_views(false);
    host.resize(1600.0, 900.0);
    host.until(launcher_core::Area::Media, |core| core.view().media.video_loaded);
    host.dispatch(Command::Navigate(Route::MediaCatalog));
    let runs = 20;
    // The theme's requests carried out first, as the app does: the grid says its window.
    let each = |host: &mut Composed| {
        host.render().unwrap();
        rest(host);
        let started = Instant::now();
        for _ in 0..runs {
            host.ui.render().unwrap();
        }
        started.elapsed() / runs
    };
    let first = each(&mut host);
    while host.core().view().media.video_shown < 2_000 {
        host.dispatch(Command::Media(MediaCmd::More));
    }
    let far = each(&mut host);
    host.dispatch(Command::Navigate(Route::Home));
    let home = each(&mut host);
    eprintln!(
        "a render of the Media Catalog: {:.2} ms with its first page, {:.2} ms with 2,000 cards; on Home after: {:.2} ms",
        ms(first),
        ms(far),
        ms(home)
    );
}

/// Opt-in, as above: a fast scroll down the game Catalog with the bundled catalogs, as a held
/// key does: each step's time and how many times the Catalog searched; then, scrolled to the
/// end, what a game's details cost with every card shown.
#[test]
fn a_fast_scroll_down_the_catalog_keeps_each_step_fast() {
    if std::env::var_os("MARAH_TIMING").is_none() {
        return;
    }
    use launcher_ui_host::PadButton;
    let mut host = composed_first_run(|h| {
        h.plugin(FakeCatalog::new("emu-kyty").system("PS5").games(["Alpha"]).build().console("PS5"))
            .plugin(FakeCatalog::new("emu-shadps4").system("PS4").games(["Beta"]).build().console("PS4"))
            .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
    });
    host.ui.start().unwrap();
    host.core().check_partial_views(false);
    host.resize(1600.0, 900.0);
    host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
    host.dispatch(Command::Navigate(Route::Catalog));
    rest(&mut host);
    let total = host.core().view().catalog.games.total;
    let (ui, core) = (host.shell.timings(), host.core().timings());
    let steps = 60;
    let mut worst = Duration::ZERO;
    let started = Instant::now();
    for _ in 0..steps {
        let step = Instant::now();
        host.pad(PadButton::Down);
        worst = worst.max(step.elapsed());
    }
    let took = started.elapsed();
    let (ui_after, core_after) = (host.shell.timings(), host.core().timings());
    let renders = ui_after.renders.since(&ui.renders);
    let views = core_after.views.since(&core.views);
    eprintln!(
        "{total} games, {steps} steps down: {:.2} ms a step, worst {:.2} ms; {} renders mean {:.2} ms; {} views mean {:.2} ms; the Catalog searched {} times",
        ms(took / steps),
        ms(worst),
        renders.count,
        ms(renders.mean()),
        views.count,
        ms(views.mean()),
        core_after.catalog_searches - core.catalog_searches,
    );
    // Scrolled to the end: every card shows, and a game's details build them again.
    while host.core().view().catalog.games.games.len() < total {
        host.dispatch(Command::CatalogMore);
    }
    let before = host.core().view();
    let started = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(host.core().view_after(before.clone(), &[launcher_core::Area::Library]));
    }
    let view = started.elapsed() / 10;
    let started = Instant::now();
    for _ in 0..10 {
        host.ui.render().unwrap();
    }
    eprintln!(
        "all {} cards shown: a view after a game's details {:.2} ms, a whole render {:.2} ms",
        before.catalog.games.games.len(),
        ms(view),
        ms(started.elapsed() / 10)
    );
}
