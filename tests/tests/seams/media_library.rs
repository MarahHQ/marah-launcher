//! Seam 1, core app API: the Media Library, Media mode's page of the videos saved in the player's
//! videos folder. Each video and each group is a folder with its card file,
//! `launcher_media.json`. A group shows as one card and opens to a page of its own. Favorites,
//! titles and groups live in the card files and in where the folders are. A file the player put
//! in the folder shows too, and gets its folder and card the first time it changes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::media::{Shelf, plugin, source};
use launcher_core::{Area, Command, LibraryShow, MediaCmd, Route};
use launcher_testkit::{FakeHost, TestCore};
use launcher_ui_api::{LibraryCardVm, ScreenId};
use serde_json::{Value, json};

pub(crate) fn folder(home: &Path) -> PathBuf {
    home.join("Videos").join(launcher_api::brand::PRODUCT_SHORT_NAME)
}

/// Writes the card `card` into `dir`, and the file it names.
pub(crate) fn put(dir: &Path, card: Value) {
    std::fs::create_dir_all(dir).unwrap();
    if let Some(file) = card["file"].as_str() {
        std::fs::write(dir.join(file), b"video").unwrap();
    }
    std::fs::write(dir.join("launcher_media.json"), serde_json::to_vec_pretty(&card).unwrap()).unwrap();
}

pub(crate) fn video(title: &str, file: &str) -> Value {
    json!({ "format": 1, "kind": "video", "title": title, "file": file, "seconds": 61,
            "source": { "plugin": "shelf", "video": "cats/1", "link": format!("https://t.me/cats/{file}"), "channel": "CATS" } })
}

pub(crate) fn group(title: &str) -> Value {
    json!({ "format": 1, "kind": "group", "title": title })
}

pub(crate) fn read(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("launcher_media.json")).unwrap()).unwrap()
}

/// The folder: Cartoons, a group of two videos; Zebra and Apple, two videos of their own.
pub(crate) fn shelf_folder(home: &Path) {
    let root = folder(home);
    put(&root.join("Zebra"), video("Zebra", "zebra.mp4"));
    put(&root.join("Apple"), video("Apple", "apple.mp4"));
    put(&root.join("Cartoons"), group("Cartoons"));
    put(&root.join("Cartoons/Tom"), video("Tom", "tom.mp4"));
    put(&root.join("Cartoons/Jerry"), video("Jerry", "jerry.mkv"));
}

pub(crate) async fn boot(home: &Path) -> TestCore {
    boot_with(home, Shelf::with(vec![source("cats", &[(1, 3)])])).await
}

async fn boot_with(home: &Path, shelf: Arc<Shelf>) -> TestCore {
    let t = FakeHost::new().home(home).plugin(plugin(shelf)).boot_core().await;
    t.until(Area::Media, |core| core.view().media.library_loaded).await;
    t
}

pub(crate) async fn open_library(t: &TestCore) {
    t.core.dispatch(Command::Navigate(Route::MediaLibrary)).await.unwrap();
}

pub(crate) fn cards(t: &TestCore) -> Vec<LibraryCardVm> {
    t.core.view().media.library_cards
}

fn titles(t: &TestCore) -> Vec<String> {
    cards(t).into_iter().map(|c| c.title).collect()
}

pub(crate) fn card(t: &TestCore, title: &str) -> LibraryCardVm {
    cards(t).into_iter().find(|c| c.title == title).unwrap_or_else(|| panic!("no card {title}"))
}

fn videos(cmd: MediaCmd) -> Command {
    Command::Media(cmd)
}

#[tokio::test]
async fn a_library_card_shows_its_file_s_size_a_group_its_videos_and_the_quality_its_card_keeps() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    let mut apple = video("Apple", "apple.mp4");
    (apple["width"], apple["height"]) = (3840.into(), 2160.into());
    put(&root.join("Apple"), apple);
    std::fs::write(root.join("Apple/apple.mp4"), vec![0u8; 3_000_000]).unwrap();
    std::fs::write(root.join("Cartoons/Tom/tom.mp4"), vec![0u8; 2_000_000]).unwrap();
    std::fs::write(root.join("Cartoons/Jerry/jerry.mkv"), vec![0u8; 1_000_000]).unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;
    let apple = card(&t, "Apple");
    assert_eq!((apple.size.as_str(), apple.quality.as_str()), ("3 MB", "4K"));
    let cartoons = card(&t, "Cartoons");
    assert_eq!((cartoons.size.as_str(), cartoons.quality.as_str()), ("3 MB", ""), "a group: all of its videos");
    assert_eq!(card(&t, "Zebra").quality, "", "a card with no picture size has no quality");
}

#[tokio::test]
async fn a_group_shows_as_one_card_before_the_videos_and_opens_to_its_own_page() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(t.core.view().screen, ScreenId::MediaLibrary);
    assert_eq!(titles(&t), ["Cartoons", "Apple", "Zebra"]);
    let cartoons = card(&t, "Cartoons");
    assert_eq!((cartoons.kind.as_str(), cartoons.count), ("group", 2));
    let apple = card(&t, "Apple");
    assert_eq!((apple.kind.as_str(), apple.length.as_str(), apple.detail.as_str()), ("video", "1:01", "CATS"));

    t.core.dispatch(Command::Navigate(Route::MediaGroup(cartoons.id.clone()))).await.unwrap();
    let view = t.core.view();
    assert_eq!((view.screen, view.media.library_group.as_str()), (ScreenId::MediaLibrary, "Cartoons"));
    assert_eq!(titles(&t), ["Jerry", "Tom"]);
    assert!(cards(&t).iter().all(|c| c.group == cartoons.id));

    t.core.dispatch(Command::Back).await.unwrap();
    assert_eq!(t.core.view().media.library_group, "");
    assert_eq!(titles(&t), ["Cartoons", "Apple", "Zebra"]);
}

#[tokio::test]
async fn a_favorite_is_kept_in_its_card_and_the_favorites_filter_shows_it_wherever_it_is() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    // A key the core doesn't know stays in the card.
    let tom = folder(home.path()).join("Cartoons/Tom");
    let mut with_extra = read(&tom);
    with_extra["kept_by_another_app"] = json!(42);
    put(&tom, with_extra);
    let t = boot(home.path()).await;
    open_library(&t).await;
    t.core.dispatch(Command::Navigate(Route::MediaGroup(card(&t, "Cartoons").id))).await.unwrap();

    t.core.dispatch(videos(MediaCmd::Favorite { item: card(&t, "Tom").id, on: true })).await.unwrap();
    assert!(card(&t, "Tom").favorite);
    assert_eq!((read(&tom)["favorite"].clone(), read(&tom)["kept_by_another_app"].clone()), (json!(true), json!(42)));

    t.core.dispatch(Command::Back).await.unwrap();
    t.core.dispatch(videos(MediaCmd::Show(LibraryShow::Favorites))).await.unwrap();
    assert_eq!(t.core.view().media.library_filter, "favorites");
    assert_eq!(titles(&t), ["Tom"]);

    t.core.dispatch(videos(MediaCmd::Show(LibraryShow::Groups))).await.unwrap();
    assert_eq!(titles(&t), ["Cartoons"]);
    t.core.dispatch(videos(MediaCmd::Show(LibraryShow::All))).await.unwrap();
    assert_eq!(titles(&t).len(), 3);
}

/// The shelf with a quality, a length, a date, a watched time and a place where each test
/// needs one: Apple 4K, long and watched last; Tom HD and stopped part way; Zebra the newest.
fn sorted_shelf(home: &Path) {
    shelf_folder(home);
    let root = folder(home);
    let with = |dir: &str, change: &dyn Fn(&mut Value)| {
        let mut card = read(&root.join(dir));
        change(&mut card);
        put(&root.join(dir), card);
    };
    with("Apple", &|c| {
        (c["width"], c["height"], c["seconds"], c["watched"]) = (3840.into(), 2160.into(), 900.into(), 200.into());
        c["posted"] = "2026-01-02T10:00:00+00:00".into();
    });
    with("Zebra", &|c| c["posted"] = "2026-03-01T10:00:00+00:00".into());
    with("Cartoons/Tom", &|c| {
        (c["width"], c["height"], c["position"], c["watched"]) = (1280.into(), 720.into(), 30.0.into(), 100.into());
        c["posted"] = "2026-02-01T10:00:00+00:00".into();
    });
    with("Cartoons/Jerry", &|c| c["posted"] = "2025-06-01T10:00:00+00:00".into());
}

#[tokio::test]
async fn the_media_library_s_search_finds_videos_inside_groups_and_a_group_by_its_title() {
    use crate::media::find;
    use launcher_core::MediaPage::Library;
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;

    t.core.dispatch(find(Library, "jery")).await.unwrap();
    assert_eq!(titles(&t), ["Jerry"], "a video in a group, by a near spelling");
    let media = t.core.view().media;
    assert_eq!((media.library_query.as_str(), media.library_matches), ("jery", vec!["Jerry".to_owned()]));

    t.core.dispatch(find(Library, "cartoons")).await.unwrap();
    assert_eq!(titles(&t), ["Cartoons"]);
    // The group the search found shows all its videos.
    t.core.dispatch(Command::Navigate(Route::MediaGroup(card(&t, "Cartoons").id))).await.unwrap();
    assert_eq!(titles(&t), ["Jerry", "Tom"]);
    t.core.dispatch(find(Library, "tom")).await.unwrap();
    assert_eq!(titles(&t), ["Tom"], "in a group, a search of its videos");

    t.core.dispatch(Command::Back).await.unwrap();
    t.core.dispatch(find(Library, "")).await.unwrap();
    assert_eq!(titles(&t), ["Cartoons", "Apple", "Zebra"]);
}

#[tokio::test]
async fn the_media_library_sorts_groups_first_by_each_sort_and_a_group_by_its_videos() {
    use crate::media::sorted;
    use launcher_core::{MediaPage::Library, MediaSort};
    let home = tempfile::tempdir().unwrap();
    sorted_shelf(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(t.core.view().media.library_sort, "title");

    let order = [
        (MediaSort::Newest, ["Cartoons", "Zebra", "Apple"]),
        (MediaSort::Watched, ["Cartoons", "Apple", "Zebra"]),
        (MediaSort::Length, ["Cartoons", "Apple", "Zebra"]),
        (MediaSort::Title, ["Cartoons", "Apple", "Zebra"]),
    ];
    for (sort, expected) in order {
        t.core.dispatch(sorted(Library, sort)).await.unwrap();
        assert_eq!(titles(&t), expected, "{sort:?}");
    }
    t.core.dispatch(sorted(Library, MediaSort::Newest)).await.unwrap();
    t.core.dispatch(Command::Navigate(Route::MediaGroup(card(&t, "Cartoons").id))).await.unwrap();
    assert_eq!(titles(&t), ["Tom", "Jerry"], "a group's page: the same sort");
}

#[tokio::test]
async fn continue_watching_shows_the_videos_stopped_part_way_wherever_they_are() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    let shows = |t: &TestCore| -> Vec<String> { t.core.view().media.library_shows.into_iter().map(|s| s.id).collect() };
    assert_eq!(shows(&t), ["all", "favorites", "groups"], "nothing to continue: no chip");

    let root = folder(home.path());
    let mut tom = read(&root.join("Cartoons/Tom"));
    tom["position"] = json!(30.0);
    put(&root.join("Cartoons/Tom"), tom);
    // The Media Library reads the folder again as it opens.
    open_library(&t).await;
    assert_eq!(shows(&t), ["all", "continue", "favorites", "groups"]);
    let chip = t.core.view().media.library_shows.into_iter().find(|s| s.id == "continue").unwrap();
    assert_eq!((chip.label.as_str(), chip.count, chip.on), ("Continue watching", 1, false));

    t.core.dispatch(videos(MediaCmd::Show(LibraryShow::Continue))).await.unwrap();
    assert_eq!(t.core.view().media.library_filter, "continue");
    assert_eq!(titles(&t), ["Tom"]);
}

#[tokio::test]
async fn the_media_library_s_quality_chips_filter_its_videos_and_a_group_shows_when_it_has_one() {
    use crate::media::{chips, quality};
    use launcher_core::MediaPage::Library;
    let home = tempfile::tempdir().unwrap();
    sorted_shelf(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(
        chips(&t.core.view().media.library_qualities),
        [("All".into(), 3, true), ("4K".into(), 1, false), ("HD".into(), 1, false)]
    );

    t.core.dispatch(quality(Library, Some("4K"))).await.unwrap();
    assert_eq!(titles(&t), ["Apple"]);
    t.core.dispatch(quality(Library, Some("HD"))).await.unwrap();
    assert_eq!(titles(&t), ["Cartoons"], "the group with an HD video");
    t.core.dispatch(Command::Navigate(Route::MediaGroup(card(&t, "Cartoons").id))).await.unwrap();
    assert_eq!(titles(&t), ["Tom"]);
}

#[tokio::test]
async fn add_to_group_and_remove_from_group_move_the_video_s_folder() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;

    t.core
        .dispatch(videos(MediaCmd::MoveToGroup { video: card(&t, "Apple").id, group: Some(card(&t, "Cartoons").id) }))
        .await
        .unwrap();
    assert!(!root.join("Apple").exists());
    assert_eq!(read(&root.join("Cartoons/Apple"))["title"], "Apple");
    assert_eq!(titles(&t), ["Cartoons", "Zebra"]);
    assert_eq!(card(&t, "Cartoons").count, 3);

    // A new group, with the video it is made for.
    t.core
        .dispatch(videos(MediaCmd::NewGroup { title: "Wild: Animals".into(), video: Some(card(&t, "Zebra").id) }))
        .await
        .unwrap();
    assert_eq!(read(&root.join("Wild_ Animals"))["kind"], "group");
    assert!(root.join("Wild_ Animals/Zebra/zebra.mp4").is_file());
    assert_eq!(titles(&t), ["Cartoons", "Wild: Animals"]);

    // Out of the group: back to the videos folder, under a free name.
    put(&root.join("Tom"), video("Another Tom", "tom2.mp4"));
    t.core.dispatch(Command::Navigate(Route::MediaGroup(card(&t, "Cartoons").id))).await.unwrap();
    t.core.dispatch(videos(MediaCmd::MoveToGroup { video: card(&t, "Tom").id, group: None })).await.unwrap();
    assert_eq!(read(&root.join("Tom (2)"))["title"], "Tom");
    assert_eq!(titles(&t), ["Apple", "Jerry"]);
}

#[tokio::test]
async fn a_new_title_changes_only_the_card_and_deleting_a_group_keeps_its_videos() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    std::fs::write(root.join("Cartoons/notes.txt"), b"mine").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;

    t.core.dispatch(videos(MediaCmd::SetTitle { item: card(&t, "Cartoons").id, title: "Toons".into() })).await.unwrap();
    assert_eq!(read(&root.join("Cartoons"))["title"], "Toons");
    let refused = t.core.dispatch(videos(MediaCmd::SetTitle { item: card(&t, "Apple").id, title: "  ".into() })).await;
    assert!(refused.is_err(), "an empty title is refused");

    t.core.dispatch(videos(MediaCmd::DeleteGroup(card(&t, "Toons").id))).await.unwrap();
    assert_eq!(titles(&t), ["Apple", "Jerry", "Tom", "Zebra"]);
    assert!(root.join("Jerry/jerry.mkv").is_file() && root.join("Tom/tom.mp4").is_file());
    // A file of the player's stays, and its folder with it; the group's card goes.
    assert!(root.join("Cartoons/notes.txt").is_file());
    assert!(!root.join("Cartoons/launcher_media.json").exists());
}

#[tokio::test]
async fn deleting_a_group_with_its_videos_deletes_them_and_keeps_the_player_s_files() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    std::fs::write(root.join("Cartoons/Tom/notes.txt"), b"mine").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;
    let groups: Vec<(String, i32)> =
        t.core.view().media.library_groups.into_iter().map(|g| (g.title, g.count)).collect();
    assert_eq!(groups, [("Cartoons".to_owned(), 2)]);

    t.core.dispatch(videos(MediaCmd::DeleteGroupWithVideos(card(&t, "Cartoons").id))).await.unwrap();
    assert_eq!(titles(&t), ["Apple", "Zebra"]);
    assert!(!root.join("Cartoons/Jerry").exists());
    assert!(!root.join("Cartoons/Tom/tom.mp4").exists() && !root.join("Cartoons/launcher_media.json").exists());
    // A file of the player's stays, and the folders it is in.
    assert!(root.join("Cartoons/Tom/notes.txt").is_file());
    let notices = t.core.view().notices;
    assert!(notices.iter().any(|n| n == "Deleted \u{2068}Cartoons\u{2069} and its videos"), "{notices:?}");
}

#[tokio::test]
async fn a_video_s_or_a_group_s_folder_is_its_own_and_a_loose_file_s_the_one_it_is_in() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let root = folder(home.path());
    std::fs::write(root.join("Birthday party.mkv"), b"video").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;

    assert_eq!(t.core.media_folder(&card(&t, "Apple").id), Some(root.join("Apple")));
    assert_eq!(t.core.media_folder(&card(&t, "Cartoons").id), Some(root.join("Cartoons")));
    assert_eq!(t.core.media_folder(&card(&t, "Birthday party").id), Some(root.clone()));
    assert_eq!(t.core.media_folder("no such video"), None);
}

#[tokio::test]
async fn files_the_player_adds_show_and_get_their_card_the_first_time_they_change() {
    let home = tempfile::tempdir().unwrap();
    let root = folder(home.path());
    std::fs::create_dir_all(root.join("Holiday")).unwrap();
    std::fs::write(root.join("Holiday/beach day.mp4"), b"video").unwrap();
    std::fs::write(root.join("Birthday party.mkv"), b"video").unwrap();
    // Not videos, or more than one in a folder with no card: left out.
    std::fs::write(root.join("notes.txt"), b"text").unwrap();
    std::fs::create_dir_all(root.join("Two")).unwrap();
    std::fs::write(root.join("Two/a.mp4"), b"video").unwrap();
    std::fs::write(root.join("Two/b.mp4"), b"video").unwrap();
    // A download on its way: its folder has a part file and no card yet.
    std::fs::create_dir_all(root.join("Coming")).unwrap();
    std::fs::write(root.join("Coming/coming.mp4.part"), b"vid").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(titles(&t), ["beach day", "Birthday party"]);
    // Shown is only read: nothing was written.
    assert!(!root.join("Holiday/launcher_media.json").exists());
    assert!(root.join("Birthday party.mkv").is_file());

    t.core.dispatch(videos(MediaCmd::Favorite { item: card(&t, "Birthday party").id, on: true })).await.unwrap();
    assert!(root.join("Birthday party/Birthday party.mkv").is_file());
    let birthday = read(&root.join("Birthday party"));
    assert_eq!((birthday["title"].clone(), birthday["favorite"].clone()), (json!("Birthday party"), json!(true)));
    assert!(card(&t, "Birthday party").favorite);

    t.core
        .dispatch(videos(MediaCmd::SetTitle { item: card(&t, "beach day").id, title: "Beach".into() }))
        .await
        .unwrap();
    assert_eq!(read(&root.join("Holiday"))["file"], "beach day.mp4");
    assert_eq!(titles(&t), ["Beach", "Birthday party"]);
}

#[tokio::test]
async fn media_mode_opens_with_saved_videos_and_no_channel() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot_with(home.path(), Shelf::with(Vec::new())).await;
    assert!(t.core.view().media.media_available);
    open_library(&t).await;
    assert_eq!(titles(&t).len(), 3);
}

#[tokio::test]
async fn the_library_reads_the_folder_again_while_it_shows() {
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let t = boot(home.path()).await;
    open_library(&t).await;
    put(&folder(home.path()).join("Mango"), video("Mango", "mango.mp4"));
    let found = t.until_clock(std::time::Duration::from_secs(1), 10, || titles(&t).contains(&"Mango".to_owned())).await;
    assert!(found, "the new video shows: {:?}", titles(&t));
}

#[tokio::test]
async fn a_picture_chosen_in_the_folder_browser_is_the_card_s_cover() {
    use launcher_core::{BrowseCmd, BrowsePurpose};
    let home = tempfile::tempdir().unwrap();
    shelf_folder(home.path());
    let pictures = home.path().join("Pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    std::fs::write(pictures.join("apple.png"), png).unwrap();
    std::fs::write(pictures.join("notes.txt"), b"text").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;
    let apple = card(&t, "Apple").id;

    let purpose = BrowsePurpose::Art { item: apple.clone(), background: false };
    t.core.dispatch(Command::Browse(BrowseCmd::Open { at: None, purpose })).await.unwrap();
    let browser = t.core.view().browser;
    assert_eq!((browser.purpose.as_str(), browser.title.as_str()), ("art", "Choose a cover"));
    let names: Vec<String> = browser.entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["apple.png"], "the pictures only");

    t.core.dispatch(Command::Browse(BrowseCmd::Choose(pictures.join("apple.png")))).await.unwrap();
    assert!(!t.core.view().browser.open);
    let root = folder(home.path());
    assert_eq!(read(&root.join("Apple"))["art"]["cover"], "launcher_art/cover.png");
    let cover = card(&t, "Apple").cover.expect("a cover");
    assert_eq!(t.core.image_bytes(&cover).await.unwrap(), png);

    // With the browser open: a file that isn't a picture is refused, and the card keeps its cover.
    std::fs::write(pictures.join("fake.png"), b"not a picture").unwrap();
    let purpose = BrowsePurpose::Art { item: apple.clone(), background: false };
    t.core.dispatch(Command::Browse(BrowseCmd::Open { at: None, purpose })).await.unwrap();
    let text = t.core.dispatch(Command::Browse(BrowseCmd::Choose(pictures.join("notes.txt")))).await.unwrap_err();
    assert!(text.to_string().contains("not a PNG, JPEG or WebP"), "{text}");
    let fake = t.core.dispatch(Command::Browse(BrowseCmd::Choose(pictures.join("fake.png")))).await.unwrap_err();
    assert!(fake.to_string().contains("not a picture"), "{fake}");
    assert!(t.core.view().browser.open, "a refused file leaves the browser open");
    assert_eq!(read(&root.join("Apple"))["art"]["cover"], "launcher_art/cover.png");
}

/// In every theme: the switch opens the Media Library, a group opens to its page, and a card's
/// menu marks a favorite and makes a new group with a typed title.
#[test]
fn the_media_library_works_with_the_keys_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        shelf_folder(home.path());
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        // The Media item opens the Media Library.
        host.press("tray-item", "media");
        assert_eq!(host.core().view().screen, ScreenId::MediaLibrary, "{theme}");
        assert_eq!(host.values("library-group-card"), ["Cartoons"], "{theme}");
        assert_eq!(host.values("library-video-card"), ["Apple", "Zebra"], "{theme}");

        // The keys start on the first card, the group: Enter opens it.
        host.navigate(Key::Return);
        assert_eq!(host.value("library-title"), "Cartoons", "{theme}");
        assert_eq!(host.values("library-video-card"), ["Jerry", "Tom"], "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.value("library-title"), "Media Library", "{theme}");

        // Apple's menu: a favorite.
        host.navigate(Key::RightArrow);
        host.navigate(Key::Menu);
        assert_eq!(host.value("library-menu-title"), "Apple", "{theme}");
        host.press_first("library-menu:favorite");
        host.until(Area::Media, |core| {
            core.view().media.library_cards.iter().any(|c| c.title == "Apple" && c.favorite)
        });
        host.settle();
        let apple =
            host.all("library-video-card").into_iter().find(|e| e.accessible_value().as_deref() == Some("Apple"));
        let described = apple.and_then(|e| e.accessible_description()).unwrap_or_default();
        assert!(described.contains("Favorite"), "{theme}: {described}");

        // Zebra into a new group, its title typed.
        host.navigate(Key::RightArrow);
        host.navigate(Key::Menu);
        host.press_first("library-menu:add");
        // Back from the groups lands on the action that opened them, then it opens them again.
        host.navigate(Key::Escape);
        assert!(host.lit("library-menu:add"), "{theme}: back on Add to group");
        host.navigate(Key::Return);
        host.press_first("library-new-group");
        host.type_text("Wild");
        host.navigate(Key::Return);
        host.until(Area::Media, |core| core.view().media.library_groups.len() == 2);
        host.settle();
        assert_eq!(host.values("library-group-card"), ["Cartoons", "Wild"], "{theme}");
        assert_eq!(host.count("library-menu-title"), 0, "{theme}: the menu closed");

        // Apple's cover, from Edit card and the folder browser.
        std::fs::create_dir_all(dir.join("Pictures")).unwrap();
        std::fs::write(dir.join("Pictures/sea.png"), [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9]).unwrap();
        for _ in 0..4 {
            host.navigate(Key::LeftArrow);
        }
        let apple = host.core().view().media.library_cards.iter().position(|c| c.title == "Apple").unwrap();
        for _ in 0..apple {
            host.navigate(Key::RightArrow);
        }
        host.navigate(Key::Menu);
        host.press_first("library-menu:edit");
        host.press_first("library-edit:cover");
        host.until(Area::Browser, |core| core.view().browser.open);
        host.settle();
        assert_eq!(host.values("browser-picture"), ["sea.png"], "{theme}");
        host.press_first("browser-picture");
        host.until(Area::Media, |core| {
            core.view().media.library_cards.iter().any(|c| c.title == "Apple" && c.cover.is_some())
        });
    }
}

/// In every theme: a card's menu opens its folder, and Manage groups lists every group with its
/// count, makes a new one, renames one, opens its folder, and deletes one, keeping its videos or
/// deleting them too. Back from the card menu it opened, the sheet has the keys again.
#[test]
fn manage_groups_adds_renames_opens_and_deletes_groups_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        shelf_folder(home.path());
        let root = folder(home.path());
        put(&root.join("Old"), group("Old"));
        put(&root.join("Old/Clip"), video("Clip", "clip.mp4"));
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        // How many times the system's opener opened `path`.
        let opened = |host: &crate::common::Composed, path: &Path| {
            let calls = host.platform.calls();
            calls.iter().filter(|c| matches!(c, launcher_testkit::PlatformCall::OpenPath(p) if p == path)).count()
        };

        // A card's menu: Open folder.
        host.navigate(Key::Menu);
        assert_eq!(host.value("library-menu-title"), "Cartoons", "{theme}");
        host.press_first("library-menu:folder");
        assert_eq!(opened(&host, &root.join("Cartoons")), 1, "{theme}: {:?}", host.platform.calls());

        // Manage groups: New group first, then each group with its count.
        host.press_first("library-manage-groups");
        assert_eq!(host.value("groups-title"), "Manage groups", "{theme}");
        assert_eq!(host.values("groups-group"), ["Cartoons", "Old"], "{theme}");
        let counts: Vec<String> =
            host.all("groups-group").iter().filter_map(|e| e.accessible_description()).map(Into::into).collect();
        assert_eq!(counts, ["2 videos", "1 video"], "{theme}");
        assert!(host.lit("groups-new"), "{theme}: the keys start on New group");

        // The keys: down to Cartoons, right to its icons, Enter on Open folder.
        host.navigate(Key::DownArrow);
        assert_eq!(host.focused("groups-group"), ["Cartoons"], "{theme}");
        host.navigate(Key::RightArrow);
        assert_eq!(host.focused("groups-rename"), ["Cartoons"], "{theme}");
        host.navigate(Key::RightArrow);
        host.navigate(Key::Return);
        assert_eq!(opened(&host, &root.join("Cartoons")), 2, "{theme}: {:?}", host.platform.calls());

        // New group, its title typed: the sheet shows it.
        host.navigate(Key::UpArrow);
        host.navigate(Key::Return);
        assert_eq!(host.value("library-menu-title"), "New group", "{theme}");
        host.type_text("Shows");
        host.navigate(Key::Return);
        host.until(Area::Media, |core| core.view().media.library_groups.len() == 3);
        host.settle();
        assert_eq!(host.values("groups-group"), ["Cartoons", "Old", "Shows"], "{theme}");

        // Rename, and Back from it: the sheet has the keys again.
        host.press("groups-rename", "Shows");
        host.navigate(Key::Escape);
        assert_eq!(host.count("library-menu-title"), 0, "{theme}: the card menu closed");
        assert_eq!(host.count("groups-title"), 1, "{theme}: the sheet stays");
        host.press("groups-rename", "Shows");
        host.type_text("Series");
        host.navigate(Key::Return);
        host.until(Area::Media, |core| core.view().media.library_groups.iter().any(|g| g.title == "Series"));
        host.settle();
        assert_eq!(host.values("groups-group"), ["Cartoons", "Old", "Series"], "{theme}");

        // Delete Cartoons and keep its videos: they move out to the Media Library.
        host.press("groups-delete", "Cartoons");
        let choices: Vec<String> =
            host.all("library-delete-choice").iter().filter_map(|e| e.accessible_value()).map(Into::into).collect();
        assert_eq!(choices, ["Keep the videos", "Delete the videos too", "Not now"], "{theme}");
        assert!(
            host.all("library-delete-choice")[2].accessible_item_selected().unwrap_or_default(),
            "{theme}: on Not now"
        );
        host.all("library-delete-choice")[0].invoke_accessible_default_action();
        host.pump();
        host.until(Area::Media, |core| core.view().media.library_groups.len() == 2);
        host.settle();
        assert!(root.join("Jerry/jerry.mkv").is_file() && root.join("Tom/tom.mp4").is_file(), "{theme}");

        // Delete Old with its video.
        host.press("groups-delete", "Old");
        host.all("library-delete-choice")[1].invoke_accessible_default_action();
        host.pump();
        host.until(Area::Media, |core| core.view().media.library_groups.len() == 1);
        host.settle();
        assert!(!root.join("Old/Clip/clip.mp4").exists() && !root.join("Clip").exists(), "{theme}");

        // An empty group asks only to delete it.
        host.press("groups-delete", "Series");
        assert_eq!(host.count("library-delete-choice"), 2, "{theme}");
        host.navigate(Key::Escape);

        // Escape closes the sheet.
        host.navigate(Key::Escape);
        host.wait(std::time::Duration::from_secs(1));
        assert_eq!(host.count("groups-title"), 0, "{theme}");
        assert_eq!(host.values("groups-group"), Vec::<String>::new(), "{theme}");
    }
}

/// In every theme, a group's page has a Back button, as a system's games page has, and it goes
/// back to the Media Library. The Media Library itself has none.
#[test]
fn a_group_s_page_has_a_back_button_to_the_media_library_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    for (theme, back) in [(theme_classic::ID, "Back"), (theme_default::ID, "systems-back")] {
        let home = tempfile::tempdir().unwrap();
        sorted_shelf(home.path());
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        assert_eq!(host.count(back), 0, "{theme}: the Media Library has no Back button");

        host.press("library-group-card", "Cartoons");
        assert_eq!(host.value("library-title"), "Cartoons", "{theme}");
        // Classic's button counts twice: the button, and its "Back" text.
        assert!(host.count(back) > 0, "{theme}: the group's page has a Back button");
        host.press_first(back);
        host.settle();
        assert_eq!(host.value("library-title"), "Media Library", "{theme}: Back left the group");
        assert_eq!(host.count(back), 0, "{theme}");
    }
}

/// In every theme, a media card has its main action on the pointer's way, as a game's card has
/// Play or Download: a Library video's Play, or Resume where it stopped; a Media Catalog video's
/// Download. A click on it does the action. A group has none: a click opens it.
#[test]
fn a_media_card_s_main_action_is_a_click_away_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::{PlatformCall, ThemeDriver};
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        sorted_shelf(home.path());
        let dir = home.path().to_path_buf();
        let shelf = Shelf::with(vec![source("cats", &[(1, 3)])]);
        let file = "https://cdn.example/file/cats-1.mp4";
        shelf.files(
            "cats/1",
            vec![launcher_api::VideoFile { url: file.into(), size: Some(400), extension: "mp4".into(), pieces: false }],
        );
        let mut host = composed_first_run(|h| h.home(&dir).plugin(plugin(shelf.clone())));
        // The file comes slowly: the card stays downloading.
        host.test.http.serve(file, vec![7; 400]);
        let _gate = host.test.http.hold_after(file, 0);
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
        host.until(Area::Library, |core| core.view().boot.ready);
        host.until(Area::Media, |core| core.view().media.library_loaded && core.view().media.video_loaded);
        host.dispatch(Command::Navigate(Route::MediaLibrary));
        host.settle();

        let mut plays = host.values("library-card-play");
        plays.sort();
        assert_eq!(plays, ["Play Apple", "Play Zebra"], "{theme}: each video's, and none on the group");
        host.click_value("library-card-play", "Play Apple");
        let played = host.platform.calls().into_iter().find_map(|c| match c {
            PlatformCall::PlayVideo { path, .. } => Some(path),
            _ => None,
        });
        assert!(played.is_some_and(|p| p.starts_with(folder(home.path()).join("Apple"))), "{theme}");
        host.navigate(slint::platform::Key::Escape);
        host.run_work();

        host.press("library-group-card", "Cartoons");
        let mut plays = host.values("library-card-play");
        plays.sort();
        assert_eq!(plays, ["Play Jerry", "Resume Tom"], "{theme}: Tom stopped at 0:30");

        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();
        assert_eq!(host.values("video-card-download"), ["Download cats clip 1"], "{theme}");
        host.click_value("video-card-download", "Download cats clip 1");
        host.run_work();
        let cards = host.core().view().media.video_cards;
        assert!(cards.iter().any(|c| c.id == "cats/1" && c.downloading), "{theme}: it downloads");
        assert_eq!(host.count("video-card-download"), 0, "{theme}: a downloading video has no Download");
    }
}

/// In every theme, the keys typed in the search box stay there when the search of the keys
/// typed before them comes back late: the box doesn't go back to the older text.
#[test]
fn a_search_s_late_answer_keeps_the_keys_typed_since_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        sorted_shelf(home.path());
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");

        // "j" on the grid searches at once; "e" comes before the core has answered "j".
        host.send_text("j");
        host.send_text("e");
        host.wait(std::time::Duration::from_millis(50));
        host.wait(std::time::Duration::from_millis(50));
        assert_eq!(host.core().view().media.library_query, "j", "{theme}: the first search ran");
        host.wait(std::time::Duration::from_millis(400));
        assert_eq!(host.core().view().media.library_query, "je", "{theme}: the box kept the e");
        assert_eq!(host.values("library-video-card"), ["Jerry"], "{theme}");
    }
}

/// In every theme, the Media Library's bar works with the keys: Continue watching is a chip, a
/// letter typed on the grid searches inside the groups too, Sort lists the Library's five sorts,
/// and a group's page has the bar but no chips.
#[test]
fn the_media_library_s_bar_works_with_the_keys_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        sorted_shelf(home.path());
        let dir = home.path().to_path_buf();
        let mut host =
            composed_first_run(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.settle();
        host.press_first("tray");
        host.press("tray-item", "media");
        assert_eq!(host.count("library-chip:continue"), 1, "{theme}: Tom was stopped part way");

        // A letter on the grid starts the search; it finds Jerry inside Cartoons.
        host.type_text("j");
        host.type_text("e");
        host.wait(std::time::Duration::from_millis(400));
        assert_eq!(host.core().view().media.library_query, "je", "{theme}");
        assert_eq!(host.values("library-video-card"), ["Jerry"], "{theme}");
        host.navigate(Key::Return);
        assert_eq!(host.core().view().media.media_recent, ["je"], "{theme}");

        // Up to the bar, past the qualities' row where the theme has one; Sort's list.
        host.dispatch(Command::Media(MediaCmd::Search {
            page: launcher_core::MediaPage::Library,
            text: String::new(),
        }));
        host.navigate(Key::UpArrow);
        if theme == theme_classic::ID {
            host.navigate(Key::UpArrow);
        }
        host.navigate(Key::RightArrow);
        assert!(host.lit("media-sort"), "{theme}: on Sort");
        host.navigate(Key::Return);
        assert_eq!(host.values("media-sort-option"), ["title", "newest", "watched", "length", "size"], "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.count("media-sort-option"), 0, "{theme}: Back closes the list");

        // A group's page: the bar, and no chips.
        host.press("library-group-card", "Cartoons");
        assert_eq!(host.value("library-title"), "Cartoons", "{theme}");
        assert_eq!(host.count("media-sort"), 1, "{theme}");
        assert_eq!(host.count("library-chip:all"), 0, "{theme}");
    }
}
