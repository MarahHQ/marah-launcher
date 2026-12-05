//! A side sheet (Settings, Emulators, Themes, a plugin's page, a game's settings) slides in
//! over the screen it opened from: that screen stays drawn under it, with its own data and its
//! place, and the keys stay with the sheet.

use launcher_core::{Area, Command, Route};
use launcher_testkit::ThemeDriver;
use launcher_ui_api::ScreenId;
use slint::platform::Key;

use crate::common::*;
use crate::media::{Shelf, plugin, source};
use crate::media_library::{folder, group, put, video};

/// The Media Library with 20 groups of one video each, in `theme`, open from the tray.
fn media_library(theme: &str, home: &std::path::Path) -> Composed {
    for n in 1..=20 {
        let title = format!("Group {n:02}");
        put(&folder(home).join(&title), group(&title));
        put(&folder(home).join(&title).join("Clip"), video("Clip", "clip.mp4"));
    }
    let dir = home.to_path_buf();
    let mut host = composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
    host.ui.start_with(Some(id(theme))).unwrap();
    host.resize(1600.0, 900.0);
    host.until(Area::Media, |core| core.view().media.library_loaded);
    host.settle();
    host.press_first("tray");
    host.press("tray-item", "media");
    host
}

/// Opens Settings over what shows, and checks the screen under it.
fn open_settings(host: &mut Composed, under: ScreenId, theme: &str) {
    host.dispatch(Command::Navigate(Route::Settings));
    host.settle();
    let view = host.core().view();
    assert_eq!((view.screen, view.base), (ScreenId::Settings, under), "{theme}");
}

/// In every theme: Settings opens over the Media Library, which stays under it on the card
/// the keys were on; closing Settings comes back to that card, where the grid was left.
#[test]
fn a_side_sheet_opens_over_the_media_library_which_stays_on_its_card_in_every_theme() {
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        let mut host = media_library(theme, home.path());
        for _ in 0..3 {
            host.navigate(Key::DownArrow);
        }
        let shown = host.focused("library-group-card");
        assert_eq!(shown.len(), 1, "{theme}: a group far down, in view");
        let left_at = host.value("grid-progress");

        open_settings(&mut host, ScreenId::MediaLibrary, theme);
        assert!(host.count("library-group-card") > 0, "{theme}: the Media Library stays under Settings");

        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");
        assert_eq!(host.focused("library-group-card"), shown, "{theme}: back on its card");
        assert_eq!(host.value("grid-progress"), left_at, "{theme}: where the grid was left");
    }
}

/// In every theme: Settings over a group's page keeps that page under it, and over a Media Hub
/// keeps the Hub; closing Settings shows each as it was.
#[test]
fn a_side_sheet_keeps_a_group_s_page_and_a_media_hub_under_it_in_every_theme() {
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        let mut host = media_library(theme, home.path());
        host.navigate(Key::Return);
        assert_eq!(host.value("library-title"), "Group 01", "{theme}: its page");
        open_settings(&mut host, ScreenId::MediaLibrary, theme);
        assert_eq!(host.core().view().media.library_group, "Group 01", "{theme}: the group stays under Settings");
        assert_eq!(host.value("library-title"), "Group 01", "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.value("library-title"), "Group 01", "{theme}: back on its page");

        host.navigate(Key::Return);
        assert_eq!(host.core().view().screen, ScreenId::MediaHub, "{theme}");
        assert_eq!(host.value("media-hub-title"), "Clip", "{theme}");
        open_settings(&mut host, ScreenId::MediaHub, theme);
        assert_eq!(host.value("media-hub-title"), "Clip", "{theme}: the Hub stays under Settings");
        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::MediaHub, "{theme}");
        assert_eq!(host.value("media-hub-title"), "Clip", "{theme}");
    }
}

/// In every theme: Settings over a Game Hub keeps the Hub under it, and over the Game Catalog
/// keeps the Catalog's grid as it was built on its screen.
#[test]
fn a_side_sheet_keeps_a_game_hub_and_the_game_catalog_under_it_in_every_theme() {
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut host = composed_first_run(|h| {
            h.plugin(FakeCatalog::new("emu-a").playable().games(["Alpha", "Beta"]).build())
                .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        });
        host.ui.start_with(Some(id(theme))).unwrap();
        host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
        host.settle();
        host.dispatch(Command::Navigate(Route::GameDetail("emu-a:G0".parse().unwrap())));
        host.settle();
        assert_eq!(host.count("game-options"), 1, "{theme}: the Game Hub shows");
        open_settings(&mut host, ScreenId::GameDetail, theme);
        assert_eq!(host.count("game-options"), 1, "{theme}: the Hub stays under Settings");
        host.navigate(Key::Escape);
        assert_eq!(host.core().view().screen, ScreenId::GameDetail, "{theme}");
        assert_eq!(host.count("game-options"), 1, "{theme}");

        host.dispatch(Command::Navigate(Route::Catalog));
        host.settle();
        let grid = host.core().view().catalog;
        open_settings(&mut host, ScreenId::Catalog, theme);
        assert_eq!(host.core().view().catalog, grid, "{theme}: the Catalog's grid stays as on its screen");
    }
}
