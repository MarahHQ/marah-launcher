//! Seam 1, core app API: a store plugin describes the games other plugins find.

use std::time::Duration;

use crate::common::*;
use launcher_core::Command;
use launcher_testkit::FakeHost;
use launcher_ui_api::ImageRef;

#[tokio::test]
async fn the_first_library_load_waits_for_the_stores_descriptions() {
    let t = FakeHost::new()
        .plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha", "Beta"]).build())
        .plugin(
            FakeStore::new("store")
                .knows("CUSA00000", 4.5, "")
                .icon("https://art.example/alpha.png")
                .delay(Duration::from_millis(300))
                .build(),
        )
        .boot_core()
        .await;

    t.core.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh)).await.unwrap();

    let view = t.core.view();
    assert!(view.boot.ready);
    let alpha = view.home.games.iter().find(|g| g.title == "Alpha").unwrap();
    assert_eq!(alpha.rating, Some(4.5), "described before the boot is ready");
    assert_eq!(
        alpha.cover,
        Some(ImageRef::Url { plugin: id("store"), url: "https://art.example/alpha.png".into() }),
        "the store's art in place of the plugin's"
    );
}

#[tokio::test]
async fn a_game_the_store_does_not_know_keeps_its_own_details() {
    let t = FakeHost::new()
        .plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha", "Beta"]).build())
        .plugin(FakeStore::new("store").knows("CUSA00000", 4.5, "").icon("https://art.example/alpha.png").build())
        .boot_core()
        .await;

    t.core.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh)).await.unwrap();

    let view = t.core.view();
    let beta = view.home.games.iter().find(|g| g.title == "Beta").unwrap();
    assert_eq!(beta.rating, None);
    assert_eq!(beta.cover, None, "the plugin's own cover, which is none");
}

#[tokio::test]
async fn the_library_has_no_in_game_filter_and_sorts_by_rating_and_release() {
    let t = FakeHost::new()
        .plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha", "Beta", "Gamma"]).build())
        .plugin(FakeStore::new("store").knows("CUSA00000", 3.0, "").knows("CUSA00001", 4.8, "").build())
        .boot_core()
        .await;
    t.core.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh)).await.unwrap();
    let titles = |t: &launcher_testkit::TestCore| -> Vec<String> {
        t.core.view().home.library.games.iter().map(|g| g.title.clone()).collect()
    };

    // The player's own result: Beta reaches gameplay. The Library has no "In-game" chip, and
    // the filter, if it was on before, doesn't hide the player's games.
    t.core.kernel().config().set(&["app", "results", "emu-a:G1"], "ingame".into()).unwrap();
    t.core
        .dispatch(Command::LibrarySystem(Some(launcher_core::SystemChoice::Filter(launcher_core::GridFilter::InGame))))
        .await
        .unwrap();
    let chips = t.core.view().home.library.systems;
    assert!(chips.iter().all(|f| f.id != launcher_core::GridFilter::InGame.as_str()), "{chips:?}");
    assert_eq!(titles(&t).len(), 3);

    // Top rated first; a game the store doesn't rate goes last.
    t.core.dispatch(Command::LibrarySort(launcher_core::Sort::Rating)).await.unwrap();
    assert_eq!(titles(&t), ["Beta", "Alpha", "Gamma"]);
    t.core.dispatch(Command::LibrarySort(launcher_core::Sort::Compat)).await.unwrap();
    assert_eq!(titles(&t)[0], "Beta", "the game that runs best first");
}

#[tokio::test]
async fn a_slow_store_holds_the_first_load_ten_seconds_on_the_clock_and_no_more() {
    let t = FakeHost::new()
        // Longer than the boot's own limit, so that limit is the one that ends the wait.
        .call_timeout(Duration::from_secs(60))
        .plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha"]).build())
        .plugin(FakeStore::new("store").knows("CUSA00000", 4.5, "").delay(Duration::from_secs(30)).build())
        .boot_core()
        .await;
    let core = t.core.clone();
    let load = tokio::spawn(async move { core.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh)).await });

    t.clock.advance(Duration::from_secs(9)).await;
    assert!(!t.core.view().boot.ready, "the first load waits for the store");
    t.clock.advance(Duration::from_secs(2)).await;
    assert!(t.core.view().boot.ready, "but no more than ten seconds");
    load.await.unwrap().unwrap();
}

/// The boot screen's wall of covers goes with the boot screen: once the start is over, the view
/// holds none of them, so no cover stays in memory for a screen that is gone.
#[tokio::test]
async fn the_boot_wall_lets_its_covers_go_once_the_start_is_over() {
    let t = FakeHost::new()
        .plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha", "Beta"]).build())
        .plugin(FakeStore::new("store").covers().build())
        .boot_core()
        .await;
    t.core.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh)).await.unwrap();
    let view = t.core.view();
    assert!(view.home.games.iter().all(|g| g.cover.is_some()), "the games have covers");
    assert!(view.boot.ready, "the start is over");
    assert!(view.boot.covers.is_empty(), "{} covers for a boot screen that is gone", view.boot.covers.len());
}
