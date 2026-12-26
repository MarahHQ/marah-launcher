//! The catalog's copies: bundled, fetched, kept for when a fetch fails, and their meta files.

use super::*;

#[tokio::test]
async fn without_an_address_the_bundled_catalog_is_used() {
    let t = boot().await;
    let list = list(&t).await.expect("a bundled catalog for the PS5");
    assert_eq!(list.source, ReleaseSource::Bundled);
    assert_eq!(list.problem, None);
    assert!(t.http.sent().is_empty(), "nothing is fetched");
}

#[tokio::test]
async fn a_fetched_catalog_is_used_and_kept_for_when_the_fetch_fails() {
    let t = boot().await;
    t.http.serve(URL, catalog("2026-10-18T00:00:00Z"));
    set_address(&t, "https://xyz.dev/catalog/").await.unwrap();

    // The first ask gets the bundled copy; the fetch runs in the background.
    let fetched = list_once(&t, |l| l.source == ReleaseSource::Fetched).await;
    assert_eq!(fetched.source, ReleaseSource::Fetched);
    assert_eq!((fetched.updated.as_str(), fetched.host.as_str()), ("2026-10-18T00:00:00Z", "xyz.dev"));
    assert_eq!(fetched.releases[0].id, HASH);

    // Six hours on, the address answers with a file that doesn't read: the kept copy stays.
    let kept = t.data_dir().join("plugins/release-catalog/fetched/ps5.meta.json");
    let mut stored: serde_json::Value = serde_json::from_slice(&std::fs::read(&kept).unwrap()).unwrap();
    stored["fetched"] = 0.into();
    std::fs::write(&kept, stored.to_string()).unwrap();
    t.http.serve(URL, b"{ not json".to_vec());
    let cached = list_once(&t, |l| l.source == ReleaseSource::Cached).await;
    assert_eq!(cached.source, ReleaseSource::Cached);
    assert_eq!(cached.updated, "2026-10-18T00:00:00Z");
    assert!(cached.problem.unwrap().contains("not a catalog file"));
}

/// The fetched PS5 copy's meta file.
fn fetched_meta(t: &TestCore) -> serde_json::Value {
    let path = t.data_dir().join("plugins/release-catalog/fetched/ps5.meta.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Makes the fetched PS5 copy six hours old.
fn age_the_fetched_copy(t: &TestCore) {
    let mut meta = fetched_meta(t);
    meta["fetched"] = 0.into();
    std::fs::write(t.data_dir().join("plugins/release-catalog/fetched/ps5.meta.json"), meta.to_string()).unwrap();
}

#[tokio::test]
async fn the_meta_file_names_the_fetched_copy_it_goes_with_and_older_copies_go() {
    let t = boot().await;
    t.http.serve(URL, catalog("2026-10-18T00:00:00Z"));
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    list_once(&t, |l| l.source == ReleaseSource::Fetched).await;
    let folder = t.data_dir().join("plugins/release-catalog/fetched");
    let names = || {
        let mut names: Vec<String> =
            std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };
    let first = fetched_meta(&t)["body"].as_str().expect("the meta names its copy").to_owned();
    assert!(first.starts_with("ps5.") && first != "ps5.json", "a new name for each copy: {first}");
    assert_eq!(std::fs::read(folder.join(&first)).unwrap(), catalog("2026-10-18T00:00:00Z").into_bytes());

    // Six hours on, the same file: the copy keeps its name.
    age_the_fetched_copy(&t);
    list_once(&t, |_| fetched_meta(&t)["fetched"] != 0).await;
    assert_eq!(fetched_meta(&t)["body"], first.as_str());

    // Two new files: the copy before stays for a reader that read the meta file before.
    for day in ["2026-10-19T00:00:00Z", "2026-10-20T00:00:00Z"] {
        t.http.serve(URL, catalog(day));
        age_the_fetched_copy(&t);
        list_once(&t, |l| l.updated == day).await;
    }
    let body = fetched_meta(&t)["body"].as_str().unwrap().to_owned();
    assert_eq!(names().len(), 3, "the meta file, the copy it names and the one before: {:?}", names());
    assert_eq!(names().iter().filter(|n| **n != "ps5.meta.json").max(), Some(&body), "the newest copy");
    assert!(!names().contains(&first), "the oldest copy is gone");
}

#[tokio::test]
async fn with_no_copy_kept_a_failed_fetch_falls_back_to_the_bundled_catalog() {
    let t = boot().await;
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    let list = list_once(&t, |l| l.problem.is_some()).await;
    assert_eq!(list.source, ReleaseSource::Bundled);
    assert!(list.problem.is_some(), "the page says why");
}

#[tokio::test]
async fn a_slow_catalog_address_still_gives_the_bundled_catalog_at_once_and_the_fetched_copy_after() {
    let t = FakeHost::new()
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .plugin(FakeCatalog::new("emu-kyty").system("PS4").games([]).build().console("PS5"))
        .boot_core()
        .await;
    // The catalog address answers only when the test lets it, after the core's call timeout.
    let gate = t.http.hold_next(URL);
    t.http.serve(URL, catalog("2026-10-18T00:00:00Z"));
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    let first = tokio::time::timeout(std::time::Duration::from_millis(200), list(&t)).await;
    let first = first.expect("an answer at once").expect("the bundled PS5 catalog");
    assert_eq!((first.source, first.problem), (ReleaseSource::Bundled, None));

    // Past the call timeout, the held fetch is no error.
    t.clock.advance(std::time::Duration::from_millis(600)).await;
    assert!(t.core.view().notices.is_empty(), "{:?}", t.core.view().notices);

    // The fetch ends in the background, and the core reads the catalogs again.
    gate.release();
    let fetched = list_once(&t, |l| l.source == ReleaseSource::Fetched).await;
    assert_eq!(fetched.updated, "2026-10-18T00:00:00Z");
    t.core.dispatch(Command::Navigate(launcher_core::Route::Catalog)).await.unwrap();
    assert_eq!(offers_once(&t, &["release-catalog:emu-kyty/PPSA01234"]).await, ["release-catalog:emu-kyty/PPSA01234"]);
    assert_eq!(t.http.sent(), [URL], "fetched once");
}

/// The PS5 catalog once `done` says it is the one the test waits for, or after a second of the
/// clock: the Game Catalog fetches in its own task, which says only that the catalogs changed.
async fn list_once(t: &TestCore, done: impl Fn(&ReleaseList) -> bool) -> ReleaseList {
    for _ in 0..100 {
        let got = list(t).await;
        if got.as_ref().is_some_and(&done) {
            break;
        }
        t.clock.advance(std::time::Duration::from_millis(10)).await;
    }
    list(t).await.expect("a PS5 catalog")
}

/// The keys of the Catalog's offers, sorted, once they are `keys`.
async fn offers_once(t: &TestCore, keys: &[&str]) -> Vec<String> {
    t.until(Area::Catalogs, |_| offer_keys(t) == keys).await;
    offer_keys(t)
}

#[tokio::test]
async fn an_address_on_a_host_the_manifest_does_not_name_is_refused() {
    let t = boot().await;
    let refused = set_address(&t, "https://other.example/catalog").await.unwrap_err();
    assert!(refused.to_string().contains("other.example"), "{refused}");
    assert!(set_address(&t, "http://xyz.dev/catalog").await.is_err(), "https only");
}

/// A release store in memory that counts its writes.
#[derive(Default)]
struct Counting {
    store: launcher_core::MemoryReleases,
    puts: std::sync::atomic::AtomicUsize,
}

impl Counting {
    fn puts(&self) -> usize {
        self.puts.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl launcher_core::ReleaseStore for Counting {
    fn heads(&self, catalog: &str, copy: &str) -> Option<Vec<launcher_core::ReleaseHead>> {
        self.store.heads(catalog, copy)
    }

    fn put(&self, catalog: &str, copy: &str, releases: &[launcher_api::Release]) -> Result<(), String> {
        self.puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.store.put(catalog, copy, releases)
    }

    fn releases(&self, catalog: &str, ids: &[&str]) -> Vec<launcher_api::Release> {
        self.store.releases(catalog, ids)
    }

    fn forget(&self, catalog: &str) {
        self.store.forget(catalog);
    }

    fn catalogs(&self) -> Vec<String> {
        self.store.catalogs()
    }
}

/// The PS5 catalog's two games: Astro with a title id, Bolt with no picture of any kind.
fn astro_and_bolt() -> String {
    catalog_of(
        "2026-10-01T00:00:00Z",
        serde_json::json!([
            { "id": "1", "title": "[PS5] Astro [EUR / v01.05]", "size": "1 GB",
              "magnet": format!("magnet:?xt=urn:btih:{HASH}"), "published_at": "2026-10-01",
              "game_info": { "name": "Astro", "title_id": "PPSA01234" } },
            { "id": "2", "title": "[PS5] Bolt [EUR]", "size": "1 GB",
              "magnet": format!("magnet:?xt=urn:btih:{}", "b".repeat(40)), "published_at": "2026-10-02",
              "game_info": { "name": "Bolt" } },
        ]),
    )
}

/// A core whose store counts its writes, with the PS5 catalog of [`astro_and_bolt`] fetched,
/// on the Catalog.
async fn counted() -> (TestCore, Arc<Counting>) {
    let store = Arc::new(Counting::default());
    let t = FakeHost::new()
        .release_store(store.clone())
        .plugin(launcher_testkit::FakeCatalog::kyty().build())
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
        .boot_core()
        .await;
    t.http.serve(URL, astro_and_bolt());
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    catalogs_fetched(&t.core).await;
    t.core.dispatch(Command::Navigate(launcher_core::Route::Catalog)).await.unwrap();
    (t, store)
}

fn titles(t: &TestCore) -> Vec<String> {
    t.core.view().catalog.games.games.iter().map(|g| g.title.clone()).collect()
}

#[tokio::test]
async fn a_catalog_read_again_of_a_copy_the_store_holds_writes_nothing() {
    let (t, store) = counted().await;
    assert_eq!(titles(&t), ["Bolt", "Astro"]);
    let puts = store.puts();
    assert!(puts > 0, "the fetched copy went in the store");
    // The same settings again: the plugin says its catalogs changed, and they didn't.
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    t.clock.run_until_idle().await;
    assert_eq!(store.puts(), puts, "no copy written again");
    assert_eq!(titles(&t), ["Bolt", "Astro"]);
}

#[tokio::test]
async fn hiding_the_games_with_no_picture_shows_in_the_catalog_of_a_stored_copy() {
    let (t, _store) = counted().await;
    assert_eq!(titles(&t), ["Bolt", "Astro"]);
    t.core
        .dispatch(Command::SetConfig {
            plugin: id("release-catalog"),
            scope: ConfigScope::Emulator,
            value: serde_json::json!({ "catalog_url": "https://xyz.dev/catalog", "hide_without_images": true }),
        })
        .await
        .unwrap();
    t.until(Area::Catalogs, |core| core.view().catalog.games.games.len() == 1).await;
    assert_eq!(titles(&t), ["Astro"]);
}

#[tokio::test]
async fn an_ask_for_the_header_alone_fetches_the_catalog_address() {
    // No emulator: only the test asks for the PS5 catalog, and only for its header, as the
    // core does when its store holds the copy.
    let t = boot().await;
    t.http.serve(URL, catalog("2026-10-18T00:00:00Z"));
    set_address(&t, "https://xyz.dev/catalog").await.unwrap();
    let provided = t.core.kernel().provided(&id("release-catalog")).await.unwrap();
    let ps5 = launcher_api::Console::new("PS5").unwrap();
    let header = provided.releases.unwrap().header(&ps5).await.unwrap().expect("the PS5 catalog");
    assert!(header.releases.is_empty(), "a header has no releases");
    assert!(!header.copy.is_empty(), "and names its copy");
    assert!(t.until_clock(std::time::Duration::from_millis(10), 100, || t.http.sent() == [URL]).await, "fetched");
}

/// A host whose core keeps its releases in `store`, with the Game Catalog and an emulator for
/// the PS5.
fn with_store(store: Arc<Counting>) -> FakeHost {
    FakeHost::new()
        .release_store(store)
        .plugin(launcher_testkit::FakeCatalog::kyty().build())
        .built_in(launcher_api::PluginBox::code(release_catalog::ReleaseCatalog::default()))
}

/// Copies the file or folder `part` of `from`'s data folder into `to`'s.
fn copy_over(from: &std::path::Path, to: &std::path::Path, part: &str) {
    let (from, to) = (from.join(part), to.join(part));
    if from.is_dir() {
        std::fs::create_dir_all(&to).unwrap();
        for entry in std::fs::read_dir(&from).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

#[tokio::test]
async fn a_start_with_the_store_holding_the_fetched_copy_shows_it_and_writes_nothing() {
    let store = Arc::new(Counting::default());
    let first = with_store(store.clone()).boot_core().await;
    first.http.serve(URL, astro_and_bolt());
    set_address(&first, "https://xyz.dev/catalog").await.unwrap();
    catalogs_fetched(&first.core).await;
    first.core.dispatch(Command::Navigate(launcher_core::Route::Catalog)).await.unwrap();
    let shown = titles(&first);
    assert_eq!(shown, ["Bolt", "Astro"]);
    let puts = store.puts();

    // The next start: the files the first one left, and the store it filled.
    let next = with_store(store.clone());
    copy_over(first.data_dir(), next.data_dir(), "config.json");
    copy_over(first.data_dir(), next.data_dir(), "plugins/release-catalog/fetched");
    let next = next.boot_core().await;
    next.core.dispatch(Command::Navigate(launcher_core::Route::Catalog)).await.unwrap();
    catalogs_fetched(&next.core).await;
    assert_eq!(titles(&next), shown, "the copy the store holds");
    assert_eq!(store.puts(), puts, "no catalog written again");
}

#[tokio::test]
async fn a_console_turned_off_leaves_the_release_store() {
    let (t, store) = counted().await;
    use launcher_core::ReleaseStore as _;
    assert_eq!(store.catalogs().len(), 1, "the PS5 catalog is in the store");
    t.core
        .dispatch(Command::SetConfigField {
            plugin: id("release-catalog"),
            scope: ConfigScope::Emulator,
            key: "show_ps5".into(),
            value: "false".into(),
        })
        .await
        .unwrap();
    t.until(Area::Catalogs, |core| core.view().catalog.games.games.is_empty()).await;
    assert_eq!(store.catalogs(), Vec::<String>::new(), "no catalog of a console turned off");
}
