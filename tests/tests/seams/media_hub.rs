//! Seams 1 and 3: the Media Hub, the page of one video. A card of the Media Library or the
//! Media Catalog opens it. It shows the video's facts and caption, and the page under it keeps
//! its cards, so Back comes to the same card. A Media Library video that a change moves keeps
//! its Hub, and a video that is gone closes it.

use launcher_core::{Area, Command, HubVideo, MediaCmd, Route};
use launcher_ui_api::ScreenId;
use serde_json::json;

use crate::media::{Shelf, plugin, source};
use crate::media_library::{boot, card, folder, open_library, put, shelf_folder, video};

fn hub(id: &str) -> Route {
    Route::MediaHub(HubVideo::Library(id.into()))
}

fn listed(video: &str) -> Route {
    Route::MediaHub(HubVideo::Catalog { plugin: "shelf".parse().unwrap(), video: video.into() })
}

#[tokio::test]
async fn a_library_video_s_hub_shows_its_facts_over_the_group_page_it_came_from() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let mut tom = video("Tom", "tom.mp4");
    tom["description"] = json!("Tom chases Jerry round the house.");
    tom["posted"] = json!("2026-05-14T10:00:00+00:00");
    (tom["width"], tom["height"], tom["position"]) = (json!(1920), json!(1080), json!(30.0));
    put(&folder(home.path()).join("Cartoons/Tom"), tom);
    let t = boot(home.path()).await;
    open_library(&t).await;
    let cartoons = card(&t, "Cartoons").id;
    t.core.dispatch(Command::Navigate(Route::MediaGroup(cartoons.clone()))).await.unwrap();
    let tom = card(&t, "Tom");

    t.core.dispatch(Command::Navigate(hub(&tom.id))).await.unwrap();
    let view = t.core.view();
    assert_eq!(view.screen, ScreenId::MediaHub);
    let shown = &view.media.media_hub;
    assert_eq!(shown.kind, "library");
    assert_eq!(
        (shown.title.as_str(), shown.caption.as_str(), shown.channel.as_str(), shown.posted.as_str()),
        ("Tom", "Tom chases Jerry round the house.", "CATS", "May 14, 2026")
    );
    assert_eq!((shown.length.as_str(), shown.quality.as_str()), ("1:01", "Full HD"));
    assert_eq!(shown.link, "https://t.me/cats/tom.mp4");
    assert_eq!((shown.card.id.as_str(), shown.card.resume.as_str()), (tom.id.as_str(), "0:30"));
    assert_eq!(shown.video.id, "", "no Media Catalog card");
    // The group's page stays under the Hub, with Tom its second card.
    assert_eq!(view.media.library_group_id, cartoons);
    let titles: Vec<String> = view.media.library_cards.iter().map(|c| c.title.clone()).collect();
    assert_eq!(titles, ["Jerry", "Tom"]);
    assert_eq!(shown.place, 1);

    t.core.dispatch(Command::Back).await.unwrap();
    let view = t.core.view();
    assert_eq!(view.screen, ScreenId::MediaLibrary);
    assert_eq!(view.media.library_group_id, cartoons, "back on the group's page");
    assert_eq!(view.media.media_hub.kind, "", "no Hub shows");
}

#[tokio::test]
async fn a_video_the_media_hub_cannot_find_is_refused() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    let refused = t.core.dispatch(Command::Navigate(hub("/no/such/video"))).await.unwrap_err();
    assert!(refused.to_string().contains("no video"), "{refused}");
    let refused = t.core.dispatch(Command::Navigate(listed("cats/9"))).await.unwrap_err();
    assert!(refused.to_string().contains("no video"), "{refused}");
    assert_eq!(t.core.view().screen, ScreenId::MediaLibrary);
}

#[tokio::test]
async fn a_catalog_video_s_hub_offers_its_download_and_once_saved_its_copy() {
    let home = tempfile::tempdir().unwrap();
    let mut cats = source("cats", &[(1, 3), (2, 5)]);
    cats.videos[1].caption = "Two cats and a box.\nThe box wins.".into();
    cats.videos[1].via = "Box Club".into();
    // A poster posted with it: a frame of the video never shows.
    cats.videos[1].poster = true;
    let shelf = Shelf::with(vec![cats]);
    let t = launcher_testkit::FakeHost::new().home(home.path()).plugin(plugin(shelf.clone())).boot_core().await;
    t.until(Area::Media, |core| core.view().media.video_loaded).await;
    t.core.dispatch(Command::Navigate(Route::MediaCatalog)).await.unwrap();

    t.core.dispatch(Command::Navigate(listed("cats/2"))).await.unwrap();
    let shown = t.core.view().media.media_hub;
    assert_eq!(shown.kind, "catalog");
    assert_eq!(shown.caption, "Two cats and a box.\nThe box wins.");
    assert_eq!(
        shown.channel, "\u{2068}CATS\u{2069} · from \u{2068}Box Club\u{2069}",
        "each name keeps its own direction"
    );
    assert_eq!((shown.posted.as_str(), shown.length.as_str()), ("Jan 5, 2026", "1:35"));
    assert_eq!(shown.link, "https://t.me/cats/2");
    assert!(shown.video.downloadable && !shown.video.saved);
    assert_eq!(shown.card.id, "", "not saved: no copy to play");
    assert!(shown.cover.is_some() && shown.background.is_some(), "the poster");
    assert_eq!(shown.place, 0, "the newest card");

    // Saved: the Hub finds its copy in the Media Library, by the post's link.
    let mut saved = video("Two cats", "cats.mp4");
    saved["source"]["link"] = json!("https://t.me/cats/2");
    put(&folder(home.path()).join("Two cats"), saved);
    t.core.dispatch(Command::Navigate(listed("cats/2"))).await.unwrap();
    let shown = t.core.view().media.media_hub;
    assert!(shown.video.saved);
    assert_eq!(shown.card.title, "Two cats", "its copy, which Play plays");

    // The plugin no longer lists it: the Hub closes.
    t.core.dispatch(Command::Back).await.unwrap();
    t.core.dispatch(Command::Navigate(listed("cats/1"))).await.unwrap();
    assert_eq!(t.core.view().media.media_hub.place, 1);
    shelf.set(vec![source("cats", &[(2, 5)])]);
    t.until(Area::Navigation, |core| core.view().screen == ScreenId::MediaCatalog).await;
}

#[tokio::test]
async fn the_hub_follows_its_video_when_a_change_moves_it_and_closes_when_it_is_gone() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    std::fs::write(root.join("Birthday.mp4"), b"video").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;
    let loose = card(&t, "Birthday").id;
    t.core.dispatch(Command::Navigate(hub(&loose))).await.unwrap();

    // Its first change moves the loose file into a folder of its own: the Hub goes with it.
    t.core.dispatch(Command::Media(MediaCmd::Favorite { item: loose.clone(), on: true })).await.unwrap();
    let view = t.core.view();
    assert_eq!(view.screen, ScreenId::MediaHub);
    let moved = view.media.media_hub.card.clone();
    assert_eq!(moved.id, root.join("Birthday").to_string_lossy());
    assert!(moved.favorite);

    // Into a group: its folder moves again.
    let cartoons = card(&t, "Cartoons").id;
    let into = MediaCmd::MoveToGroup { video: moved.id.clone(), group: Some(cartoons) };
    t.core.dispatch(Command::Media(into)).await.unwrap();
    let view = t.core.view();
    assert_eq!(view.screen, ScreenId::MediaHub);
    assert_eq!(view.media.media_hub.card.id, root.join("Cartoons/Birthday").to_string_lossy());
    assert_eq!(view.media.media_hub.title, "Birthday");

    // Gone from the disk: the next read closes the Hub.
    std::fs::remove_dir_all(root.join("Cartoons/Birthday")).unwrap();
    let apple = card(&t, "Apple").id;
    t.core.dispatch(Command::Media(MediaCmd::Favorite { item: apple, on: true })).await.unwrap();
    assert_eq!(t.core.view().screen, ScreenId::MediaLibrary);
}

/// In every theme: ✕ on a Media Library video opens its Media Hub on Play, its buttons work
/// with the keys, Options opens the card's menu, and Back comes to the same card, on a group's
/// page too. A group's card still opens its page.
#[test]
fn the_media_hub_works_with_the_keys_from_the_media_library_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        shelf_folder(home.path());
        let mut apple = video("Apple", "apple.mp4");
        apple["description"] = json!("An apple a day.");
        put(&folder(home.path()).join("Apple"), apple);
        std::fs::write(folder(home.path()).join("Apple/apple.mp4"), vec![0u8; 2_000_000]).unwrap();
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        assert_eq!(host.values("library-video-card"), ["Apple", "Zebra"], "{theme}");

        // Apple, the second card: ✕ opens its Hub, on Play.
        host.navigate(Key::RightArrow);
        host.navigate(Key::Return);
        assert_eq!(host.core().view().screen, ScreenId::MediaHub, "{theme}");
        assert_eq!(host.value("media-hub-title"), "Apple", "{theme}");
        assert_eq!(host.value("media-hub-caption"), "An apple a day.", "{theme}");
        assert_eq!(host.values("media-hub-fact"), ["1:01", "2 MB", "CATS"], "{theme}: only the facts known");
        assert!(host.lit("media-hub:play"), "{theme}: the keys start on Play");
        assert_eq!(host.value("media-hub:play"), "Play", "{theme}");
        assert_eq!(host.count("media-hub:download"), 0, "{theme}: a saved video has no Download");

        // Right to Favorite: ✕ marks it.
        host.navigate(Key::RightArrow);
        assert!(host.lit("media-hub:favorite"), "{theme}");
        host.navigate(Key::Return);
        host.until(Area::Media, |core| core.view().media.media_hub.card.favorite);
        host.settle();
        assert_eq!(host.value("media-hub:favorite"), "Remove from Favorites", "{theme}");

        // Options opens the card's menu, over the Hub.
        host.navigate(Key::Menu);
        assert_eq!(host.value("library-menu-title"), "Apple", "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.count("library-menu-title"), 0, "{theme}");

        // Back: the Media Library, with the keys on Apple.
        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");
        assert_eq!(host.focused("library-video-card"), ["Apple"], "{theme}: back on the same card");

        // A group's page: its second video's Hub, and back to it.
        host.navigate(Key::LeftArrow);
        host.navigate(Key::Return);
        assert_eq!(host.value("library-title"), "Cartoons", "{theme}: a group opens its page");
        host.navigate(Key::RightArrow);
        host.navigate(Key::Return);
        assert_eq!(host.value("media-hub-title"), "Tom", "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.value("library-title"), "Cartoons", "{theme}");
        assert_eq!(host.focused("library-video-card"), ["Tom"], "{theme}");
    }
}

/// In every theme: Back from the Hub of a card far down the Media Library's grid shows that
/// card, with the keys on it.
#[test]
fn back_from_the_hub_shows_its_card_far_down_the_grid_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        for n in 1..=20 {
            let title = format!("Clip {n:02}");
            put(&folder(home.path()).join(&title), video(&title, "clip.mp4"));
        }
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        for _ in 0..3 {
            host.navigate(Key::DownArrow);
        }
        let shown = host.focused("library-video-card");
        assert_eq!(shown.len(), 1, "{theme}: a card far down, in view");
        host.navigate(Key::Return);
        assert_eq!(host.value("media-hub-title"), shown[0], "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.focused("library-video-card"), shown, "{theme}: back on it, in view");
    }
}

/// In every theme: back from a group's page, the Media Library shows the place it was left at,
/// with the keys on the group far down its grid. Left for Home and opened again, it starts at
/// its top.
#[test]
fn back_from_a_group_shows_the_library_where_it_was_left_and_a_new_visit_starts_at_the_top() {
    use crate::common::{composed_first_run, id};
    use crate::media_library::group;
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        for n in 1..=20 {
            let title = format!("Group {n:02}");
            put(&folder(home.path()).join(&title), group(&title));
            put(&folder(home.path()).join(&title).join("Clip"), video("Clip", "clip.mp4"));
        }
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        let top = host.value("grid-progress");
        for _ in 0..3 {
            host.navigate(Key::DownArrow);
        }
        let shown = host.focused("library-group-card");
        assert_eq!(shown.len(), 1, "{theme}: a group far down, in view");
        let left_at = host.value("grid-progress");
        assert_ne!(left_at, top, "{theme}: the grid scrolled");
        host.navigate(Key::Return);
        assert_eq!(host.value("library-title"), shown[0], "{theme}: its page");
        host.navigate(Key::Escape);
        assert_eq!(host.focused("library-group-card"), shown, "{theme}: back on it, in view");
        assert_eq!(host.value("grid-progress"), left_at, "{theme}: where it was left");

        // Up to Home, then the Media Library again: its top, with the keys on its first card.
        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::Home, "{theme}");
        host.press_first("tray");
        host.press("tray-item", "media");
        assert_eq!(host.focused("library-group-card"), ["Group 01"], "{theme}: a new visit starts at the top");
        assert_eq!(host.value("grid-progress"), top, "{theme}");
    }
}

/// In every theme: on the Media Library's grid and the Media Catalog's, Page Down (R2) moves the
/// keys three rows down, as three Down presses do, and Page Up (L2) three rows back up.
#[test]
fn page_up_and_page_down_move_three_rows_on_the_media_grids_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use crate::media_library::group;
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        for n in 1..=30 {
            let title = format!("Group {n:02}");
            put(&folder(home.path()).join(&title), group(&title));
            put(&folder(home.path()).join(&title).join("Clip"), video("Clip", "clip.mp4"));
        }
        let posts: Vec<(u32, u32)> = (1..=30).map(|n| (n, 1 + n % 28)).collect();
        let dir = home.path().to_path_buf();
        let mut host = composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &posts)]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded && core.view().media.video_loaded);
        host.settle();

        host.press_first("tray");
        host.press("tray-item", "media");
        let first = host.focused("library-group-card");
        for _ in 0..3 {
            host.navigate(Key::DownArrow);
        }
        let three_down = host.focused("library-group-card");
        assert_ne!(three_down, first, "{theme}");
        for _ in 0..3 {
            host.navigate(Key::UpArrow);
        }
        assert_eq!(host.focused("library-group-card"), first, "{theme}");
        host.navigate(Key::PageDown);
        assert_eq!(host.focused("library-group-card"), three_down, "{theme}: Library, Page Down");
        host.navigate(Key::PageUp);
        assert_eq!(host.focused("library-group-card"), first, "{theme}: Library, Page Up");

        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();
        let first = host.focused("video-card");
        for _ in 0..3 {
            host.navigate(Key::DownArrow);
        }
        let three_down = host.focused("video-card");
        assert_ne!(three_down, first, "{theme}");
        for _ in 0..3 {
            host.navigate(Key::UpArrow);
        }
        assert_eq!(host.focused("video-card"), first, "{theme}");
        host.navigate(Key::PageDown);
        assert_eq!(host.focused("video-card"), three_down, "{theme}: Catalog, Page Down");
        host.navigate(Key::PageUp);
        assert_eq!(host.focused("video-card"), first, "{theme}: Catalog, Page Up");
    }
}

/// In every theme: ✕ on a Media Catalog card opens its Media Hub on Download, ✕ there starts
/// the download, and once it is saved the keys move to Play. Back comes to the same card.
#[test]
fn the_media_hub_downloads_a_catalog_video_with_the_keys_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().to_path_buf();
        let shelf = Shelf::with(vec![source("cats", &[(1, 3), (2, 5)])]);
        let file = "https://cdn.example/file/cats-1.mp4";
        shelf.files(
            "cats/1",
            vec![launcher_api::VideoFile { url: file.into(), size: Some(5), extension: "mp4".into(), pieces: false }],
        );
        let mut host = composed_first_run(|h| h.home(&dir).plugin(plugin(shelf.clone())));
        host.test.http.serve(file, vec![7; 5]);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        host.settle();
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();

        // The second card, the older video: ✕ opens its Hub, on Download.
        host.navigate(Key::RightArrow);
        host.navigate(Key::Return);
        assert_eq!(host.core().view().screen, ScreenId::MediaHub, "{theme}");
        assert_eq!(host.value("media-hub-title"), "cats clip 1", "{theme}");
        assert!(host.lit("media-hub:download"), "{theme}: the keys start on Download");
        assert_eq!(host.count("media-hub:play"), 0, "{theme}: nothing to play before it is saved");
        assert_eq!(host.count("media-hub:post"), 1, "{theme}: Open post");

        // ✕ downloads it. Saved, the Hub offers Play, with the keys on it.
        host.navigate(Key::Return);
        host.until(Area::Media, |core| !core.view().media.media_hub.card.id.is_empty());
        host.settle();
        assert_eq!(host.count("media-hub:download"), 0, "{theme}");
        assert!(host.lit("media-hub:play"), "{theme}: the keys go to Play");

        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::MediaCatalog, "{theme}");
        assert_eq!(host.focused("video-card"), ["cats clip 1"], "{theme}: back on the same card");
    }
}

/// In every theme: ✕ on a Media Catalog card opens its Hub with the cover on the card on its
/// first frame, and the cover then grows into its own place.
#[test]
fn the_media_hub_s_cover_grows_from_the_catalog_card_it_opened_from_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().to_path_buf();
        let shelf = Shelf::with(vec![source("cats", &[(1, 3), (2, 5)])]);
        let mut host = composed_first_run(|h| h.home(&dir).plugin(plugin(shelf.clone())));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        host.settle();
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();
        host.navigate(Key::RightArrow);
        let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(host.instance(), "video-card");
        let card = found.into_iter().find(|e| e.accessible_item_selected() == Some(true)).expect("a selected card");
        let (from, width) = (card.absolute_position(), card.size().width);

        host.send_key(Key::Return);
        host.pump();
        host.ui.render().unwrap();
        assert_eq!(host.core().view().screen, ScreenId::MediaHub, "{theme}");
        let cover = host.first("media-hub-cover");
        let at = cover.absolute_position();
        assert!(
            (at.x - from.x).abs() < 2.0 && (at.y - from.y).abs() < 2.0,
            "{theme}: starts on the card: {at:?}, the card {from:?}"
        );
        assert!((cover.size().width - width).abs() < 2.0, "{theme}: the card's size");

        host.settle();
        let place = host.first("media-hub-cover").absolute_position();
        assert!((place.x - from.x).abs() > 2.0 || (place.y - from.y).abs() > 2.0, "{theme}: it moved: {place:?}");
    }
}

/// In every theme: Down reads on down a long caption, a step at a time, and stops at its end;
/// Up goes back, and the last Up shows the page's top again.
#[test]
fn down_and_up_read_a_long_caption_in_the_media_hub_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        shelf_folder(home.path());
        let mut apple = video("Apple", "apple.mp4");
        let long: Vec<String> = (1..=80).map(|n| format!("Line {n} of a long story about apples.")).collect();
        apple["description"] = json!(long.join("\n"));
        put(&folder(home.path()).join("Apple"), apple);
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        host.navigate(Key::RightArrow);
        host.navigate(Key::Return);
        assert_eq!(host.value("media-hub-title"), "Apple", "{theme}");
        let y = |host: &mut crate::common::Composed| host.first("media-hub-caption").absolute_position().y;
        // The column has risen into its place.
        host.settle();
        let top = y(&mut host);

        // Each Down reads further: the caption moves up, until its end.
        let mut last = top;
        let mut steps = 0;
        for _ in 0..20 {
            host.navigate(Key::DownArrow);
            host.settle();
            let now = y(&mut host);
            if (now - last).abs() < 1.0 {
                break;
            }
            assert!(now < last, "{theme}: Down reads on: {now} after {last}");
            last = now;
            steps += 1;
        }
        assert!(steps >= 2, "{theme}: a long caption takes a few steps: {steps}");
        assert!(steps < 20, "{theme}: it stops at the end");

        // Up goes back, to the page's top.
        for _ in 0..steps + 1 {
            host.navigate(Key::UpArrow);
            host.settle();
        }
        let back = y(&mut host);
        assert!((back - top).abs() < 1.0, "{theme}: back at the top: {back}, the top {top}, {steps} steps");
        assert!(host.lit("media-hub:play"), "{theme}: with the keys on Play");
    }
}
