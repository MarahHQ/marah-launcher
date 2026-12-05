//! Seam 1, core app API: a Media Library card with no cover gets its show's poster from
//! TVmaze, in the background. The match goes into the card, so a card is looked up once. A
//! film is looked up on Wikidata first; one it doesn't know keeps the theme's cover. A failure
//! of the network writes nothing. The web is a fake server here: no test asks the network.

use std::path::Path;
use std::time::Duration;

use crate::media::{Shelf, plugin};
use crate::media_library::{folder, group, put, read, video};
use launcher_core::Area;
use launcher_testkit::{FakeHost, TestCore};
use serde_json::{Value, json};

const CONAN_SEARCH: &str = "https://api.tvmaze.com/search/shows?q=Detective+Conan";
const CONAN_IMAGES: &str = "https://api.tvmaze.com/shows/5429/images";
const POSTER: &str = "https://static.tvmaze.com/uploads/images/original_untouched/646/1616242.jpg";
const BACKGROUND: &str = "https://static.tvmaze.com/uploads/images/original_untouched/222/556839.jpg";
const LION_SEARCH: &str = "https://api.tvmaze.com/search/shows?q=The+Lion+King";
// Wikidata's search of films only, as the core asks it.
// With the title's year first, then without it.
const LION_FILM_YEAR: &str = "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch=The+Lion+King+1994+haswbstatement%3AP31%3DQ11424%7CP31%3DQ29168811%7CP31%3DQ202866%7CP31%3DQ506240&srlimit=7&format=json";
const LION_FILM: &str = "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch=The+Lion+King+haswbstatement%3AP31%3DQ11424%7CP31%3DQ29168811%7CP31%3DQ202866%7CP31%3DQ506240&srlimit=7&format=json";
// Without the year, by the links to the films.
const LION_FILM_KNOWN: &str = "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch=The+Lion+King+haswbstatement%3AP31%3DQ11424%7CP31%3DQ29168811%7CP31%3DQ202866%7CP31%3DQ506240&srsort=incoming_links_desc&srlimit=7&format=json";
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F'];

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/media_art").join(format!("{name}.json")))
        .unwrap()
}

/// Two episodes of a show, a group of the show with a video named only by its episode, a film,
/// a card with the player's own cover, and a loose file.
fn videos(home: &Path) {
    let root = folder(home);
    put(&root.join("Conan 2"), video("Detective Conan S01E02 1080p", "conan2.mp4"));
    put(&root.join("Conan 3"), video("Detective Conan S01E03 1080p", "conan3.mp4"));
    put(&root.join("Conan"), group("Detective Conan"));
    put(&root.join("Conan/Seven"), video("Episode 7", "seven.mp4"));
    put(&root.join("Lion"), video("The Lion King 1994", "lion.mp4"));
    let mut own = video("Tom and Jerry Episode 1", "tom.mp4");
    own["art"] = json!({ "cover": "launcher_art/cover.png" });
    put(&root.join("Own"), own);
    std::fs::write(root.join("Tom and Jerry - Episode 12.mp4"), b"video").unwrap();
}

async fn boot(home: &Path, serve: bool) -> TestCore {
    // No Media Catalog videos: their own lookups would come between the Media Library's.
    let host = FakeHost::new().home(home).plugin(plugin(Shelf::with(vec![])));
    if serve {
        host.http().serve(CONAN_SEARCH, fixture("search-detective-conan"));
        host.http().serve(CONAN_IMAGES, fixture("images-5429"));
        host.http().serve(POSTER, JPEG);
        host.http().serve(BACKGROUND, JPEG);
        host.http().serve(LION_SEARCH, fixture("search-the-lion-king"));
        // Wikidata knows no film of the name here: the show's search comes next.
        host.http().serve(LION_FILM_YEAR, br#"{"query": {"search": []}}"#);
        host.http().serve(LION_FILM, br#"{"query": {"search": []}}"#);
        host.http().serve(LION_FILM_KNOWN, br#"{"query": {"search": []}}"#);
    }
    host.boot_core().await
}

fn matched(home: &Path, name: &str) -> Value {
    read(&folder(home).join(name))["art_match"].clone()
}

#[tokio::test]
async fn a_show_s_episodes_get_its_poster_and_a_film_no_source_knows_keeps_the_theme_s_cover() {
    let home = tempfile::tempdir().unwrap();
    videos(home.path());
    let t = boot(home.path(), true).await;
    let named = ["Conan 2", "Conan 3", "Conan", "Conan/Seven", "Lion"];
    let done = |_: &launcher_core::Core| named.iter().all(|n| !matched(home.path(), n).is_null());
    t.until(Area::Media, done).await;

    for name in ["Conan 2", "Conan 3", "Conan", "Conan/Seven"] {
        let card = read(&folder(home.path()).join(name));
        assert_eq!(card["art_match"], json!({ "tvmaze": 5429, "wikidata": null, "films": true }));
        assert_eq!(card["art"]["cover"], "launcher_art/cover.jpg");
        assert_eq!(card["art"]["background"], "launcher_art/background.jpg");
    }
    let cards = t.core.view().media.library_cards;
    let conan = cards.iter().find(|c| c.title == "Detective Conan S01E02 1080p").unwrap();
    assert_eq!(t.core.image_bytes(conan.cover.as_ref().unwrap()).await.unwrap(), JPEG);

    let lion = read(&folder(home.path()).join("Lion"));
    let none = json!({ "tvmaze": null, "wikidata": null, "films": true });
    assert_eq!(lion["art_match"], none, "no match: not the Chinese drama");
    assert!(lion["art"]["cover"].is_null(), "the theme's cover shows");

    let sent = t.http.sent();
    assert_eq!(sent.iter().filter(|u| *u == CONAN_SEARCH).count(), 1, "one search for the show: {sent:?}");
    assert!(!sent.iter().any(|u| u.contains("Tom")), "not the player's cover, not a loose file: {sent:?}");
    assert!(matched(home.path(), "Own").is_null());
}

#[tokio::test]
async fn a_failed_lookup_writes_nothing_so_the_next_run_tries_again() {
    let home = tempfile::tempdir().unwrap();
    videos(home.path());
    let t = boot(home.path(), false).await;
    let asked = t.until_clock(Duration::from_secs(1), 60, || !t.http.sent().is_empty()).await;
    assert!(asked, "a lookup ran");
    t.until_clock(Duration::from_secs(1), 10, || false).await;
    for name in ["Conan 2", "Conan 3", "Lion"] {
        assert!(matched(home.path(), name).is_null(), "{name} keeps no match");
    }
    assert_eq!(t.http.sent(), [CONAN_SEARCH], "the others wait for the next change");
}
