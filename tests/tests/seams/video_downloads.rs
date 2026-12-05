//! Seam 1, core app API: a video from the Media Catalog downloads into the player's videos
//! folder, `~/Videos/{product}`, into a folder of its own with its card file, `launcher_media.json`,
//! and its cover. The download manager checks its size, as a video has no SHA-256. The file's
//! address works for a while only, so each start of the download asks the plugin for it again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::common::*;
use crate::media::{Shelf, plugin, source};
use launcher_api::{Event, JobId, VideoFile};
use launcher_core::{Area, Command, MediaCmd};
use launcher_testkit::{FakeHost, TestCore};

const FILE: &str = "https://cdn.example/file/cats-2.mp4?token=a";
/// The same file at its next address, with a new token.
const FILE_AGAIN: &str = "https://cdn.example/file/cats-2.mp4?token=b";
const THUMB: &str = "https://cdn.example/cats/2.jpg";
/// A JPEG's first bytes, then some more.
const JPEG: [u8; 8] = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];

fn video_bytes() -> Vec<u8> {
    (0..20_000u32).map(|i| (i % 251) as u8).collect()
}

fn mp4(url: &str, size: Option<u64>) -> VideoFile {
    VideoFile { url: url.into(), size, extension: "mp4".into(), pieces: false }
}

/// The Cats channel, its video `cats/2` with a caption, and its file and thumbnail served.
fn shelf() -> Arc<Shelf> {
    let mut cats = source("cats", &[(1, 3), (2, 5)]);
    let two = cats.videos.iter_mut().find(|v| v.id == "cats/2").unwrap();
    two.caption = "Cats at play\nFilmed at home".into();
    (two.width, two.height) = (Some(1280), Some(720));
    // The channel posted a poster with it: the card's cover. A frame never is.
    two.poster = true;
    let shelf = Shelf::with(vec![cats]);
    shelf.files("cats/2", vec![mp4(FILE, Some(20_000))]);
    shelf
}

async fn boot_in(home: &Path, shelf: &Arc<Shelf>) -> TestCore {
    let host = FakeHost::new().home(home).plugin(plugin(shelf.clone()));
    host.http().serve(FILE, video_bytes());
    host.http().serve(FILE_AGAIN, video_bytes());
    host.http().serve(THUMB, JPEG.to_vec());
    let t = host.boot_core().await;
    t.until(Area::Media, |core| core.view().media.media_available).await;
    t
}

fn download(video: &str) -> Command {
    Command::Media(MediaCmd::Download { plugin: id("shelf"), video: video.into() })
}

fn folder(home: &Path) -> PathBuf {
    home.join("Videos").join(launcher_api::brand::PRODUCT_SHORT_NAME)
}

/// The card of `video` on the Media Catalog.
fn card(t: &TestCore, video: &str) -> launcher_ui_api::VideoCardVm {
    t.core.view().media.video_cards.into_iter().find(|c| c.id == video).expect("its card")
}

async fn saved(t: &TestCore, video: &str) {
    t.until(Area::Media, |core| core.view().media.video_cards.iter().any(|c| c.id == video && c.saved)).await;
}

async fn next_event<T>(
    events: &mut futures::stream::BoxStream<'static, Event>,
    pick: impl Fn(&Event) -> Option<T>,
) -> T {
    use futures::StreamExt;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let event = events.next().await.expect("the bus lives as long as the core");
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    })
    .await
    .expect("the event came")
}

#[tokio::test]
async fn a_downloaded_video_gets_a_folder_of_its_own_with_its_card_and_cover() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    assert!(!card(&t, "cats/2").saved);

    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;

    let dir = folder(home.path()).join("cats clip 2");
    assert_eq!(std::fs::read(dir.join("cats clip 2.mp4")).unwrap(), video_bytes());
    let card: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("launcher_media.json")).unwrap()).unwrap();
    assert_eq!(card["kind"], "video");
    assert_eq!(card["title"], "cats clip 2");
    assert_eq!(card["description"], "Cats at play\nFilmed at home");
    assert_eq!(card["file"], "cats clip 2.mp4");
    assert_eq!(card["seconds"], 95);
    assert_eq!((card["width"].clone(), card["height"].clone()), (1280.into(), 720.into()), "for its quality");
    assert_eq!(card["source"]["link"], "https://t.me/cats/2");
    assert_eq!(card["source"]["plugin"], "shelf");
    assert_eq!(card["source"]["video"], "cats/2");
    assert_eq!(card["art"]["cover"], "launcher_art/cover.jpg");
    assert_eq!(std::fs::read(dir.join("launcher_art/cover.jpg")).unwrap(), JPEG);
    assert!(!dir.join("cats clip 2.mp4.part").exists());
    let records = t.core.kernel().config().get(&["app", "video_downloads"]);
    assert!(records.as_object().is_none_or(|m| m.is_empty()), "forgotten once done: {records}");
}

#[tokio::test]
async fn a_downloaded_video_s_cover_comes_from_its_plugin_when_the_plugin_hands_out_its_poster() {
    const OWN: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 9, 9];
    let home = tempfile::tempdir().unwrap();
    let mut cats = source("cats", &[(2, 5)]);
    (cats.videos[0].thumbnail, cats.videos[0].serves_thumbnail, cats.videos[0].poster) = (None, true, true);
    let shelf = Shelf::with(vec![cats]);
    shelf.files("cats/2", vec![mp4(FILE, Some(20_000))]);
    shelf.thumbnail("cats/2", OWN.to_vec());
    let t = boot_in(home.path(), &shelf).await;

    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;

    let dir = folder(home.path()).join("cats clip 2");
    assert_eq!(std::fs::read(dir.join("launcher_art/cover.jpg")).unwrap(), OWN);
    assert_eq!(shelf.thumbnails_asked(), ["cats/2"]);
}

#[tokio::test]
async fn a_file_of_another_size_fails_and_leaves_no_folder() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf();
    shelf.files("cats/2", vec![mp4(FILE, Some(30_000))]);
    let t = boot_in(home.path(), &shelf).await;
    let mut events = t.core.events();

    t.core.dispatch(download("cats/2")).await.unwrap();
    let error = next_event(&mut events, |e| match e {
        Event::DownloadFailed { error, .. } => Some(error.clone()),
        _ => None,
    })
    .await;
    assert!(error.contains("size"), "{error}");
    t.until(Area::Media, |core| !core.view().media.video_cards.iter().any(|c| c.downloading)).await;
    assert!(!folder(home.path()).join("cats clip 2").exists(), "nothing is left");
    assert!(!card(&t, "cats/2").saved);
}

#[tokio::test]
async fn a_video_downloads_once() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    let gate = t.http.hold_after(FILE, 0);

    t.core.dispatch(download("cats/2")).await.unwrap();
    assert!(card(&t, "cats/2").downloading);
    let twice = t.core.dispatch(download("cats/2")).await.unwrap_err();
    assert!(twice.to_string().contains("downloading already"), "{twice}");

    gate.release();
    saved(&t, "cats/2").await;
    let again = t.core.dispatch(download("cats/2")).await.unwrap_err();
    assert!(again.to_string().contains("saved already"), "{again}");
}

#[tokio::test]
async fn a_paused_video_asks_for_its_file_again_when_it_resumes() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf();
    shelf.files("cats/2", vec![mp4(FILE, Some(20_000)), mp4(FILE_AGAIN, Some(20_000))]);
    let t = boot_in(home.path(), &shelf).await;
    let _gate = t.http.hold_after(FILE, 8_192);
    let mut events = t.core.events();

    t.core.dispatch(download("cats/2")).await.unwrap();
    let job = next_event(&mut events, |e| match e {
        Event::DownloadProgress { job, received: 8_192, .. } => Some(*job),
        _ => None,
    })
    .await;
    t.core.dispatch(Command::PauseDownload(job)).await.unwrap();
    next_event(&mut events, |e| matches!(e, Event::DownloadPaused { .. }).then_some(())).await;
    let part = folder(home.path()).join("cats clip 2/cats clip 2.mp4.part");
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 8_192, "the part file stays");

    t.core.dispatch(Command::ResumeDownload(job)).await.unwrap();
    saved(&t, "cats/2").await;
    assert_eq!(shelf.asked(), 2, "once for each start");
    let asked: Vec<(String, u64)> = t.http.requests().into_iter().filter(|(u, _)| u.contains(".mp4")).collect();
    assert_eq!(asked, [(FILE.to_owned(), 0), (FILE_AGAIN.to_owned(), 8_192)]);
}

#[tokio::test]
async fn a_video_download_goes_on_after_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    let _gate = t.http.hold_after(FILE, 8_192);
    let mut events = t.core.events();
    t.core.dispatch(download("cats/2")).await.unwrap();
    next_event(&mut events, |e| matches!(e, Event::DownloadProgress { received: 8_192, .. }).then_some(())).await;
    let config = t.host.data_dir().join("config.json");
    let records = t.core.kernel().config().get(&["app", "video_downloads"]);
    assert_eq!(records.as_object().map(|m| m.len()), Some(1), "saved while it runs: {records}");

    let host = FakeHost::new().home(home.path()).plugin(plugin(shelf()));
    host.http().serve(FILE, video_bytes());
    host.http().serve(THUMB, JPEG.to_vec());
    std::fs::copy(&config, host.data_dir().join("config.json")).unwrap();
    drop(t);
    let next = host.boot_core().await;
    saved(&next, "cats/2").await;
    let dir = folder(home.path()).join("cats clip 2");
    assert_eq!(std::fs::read(dir.join("cats clip 2.mp4")).unwrap(), video_bytes());
    let offsets: Vec<u64> =
        next.http.requests().into_iter().filter(|(u, _)| u.contains(".mp4")).map(|(_, o)| o).collect();
    assert_eq!(offsets, [8_192], "it goes on from its part file");
}

#[tokio::test]
async fn a_cancelled_video_leaves_no_folder() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    let _gate = t.http.hold_after(FILE, 8_192);
    let mut events = t.core.events();
    t.core.dispatch(download("cats/2")).await.unwrap();
    let job: JobId = next_event(&mut events, |e| match e {
        Event::DownloadProgress { job, received: 8_192, .. } => Some(*job),
        _ => None,
    })
    .await;

    t.core.dispatch(Command::CancelDownload(job)).await.unwrap();
    t.until(Area::Media, |core| !core.view().media.video_cards.iter().any(|c| c.downloading)).await;
    assert!(!folder(home.path()).join("cats clip 2").exists());
}

#[tokio::test]
async fn two_videos_of_one_title_get_two_folders_and_a_title_is_a_safe_folder_name() {
    let home = tempfile::tempdir().unwrap();
    let mut cats = source("cats", &[(1, 3), (2, 5)]);
    for video in &mut cats.videos {
        video.title = "../Cats: the/best\u{0}?".into();
    }
    let shelf = Shelf::with(vec![cats]);
    shelf.files("cats/1", vec![mp4("https://cdn.example/file/cats-1.mp4", Some(20_000))]);
    shelf.files("cats/2", vec![mp4(FILE, Some(20_000))]);
    let t = boot_in(home.path(), &shelf).await;
    t.http.serve("https://cdn.example/file/cats-1.mp4", video_bytes());
    t.http.serve("https://cdn.example/cats/1.jpg", JPEG.to_vec());

    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;
    t.core.dispatch(download("cats/1")).await.unwrap();
    saved(&t, "cats/1").await;

    let mut names: Vec<String> = std::fs::read_dir(folder(home.path()))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["Cats_ the_best_", "Cats_ the_best_ (2)"]);
}

/// The file is in and the download's record gone, but the card waits for the cover: the Video
/// Library leaves the folder out until the card is written.
#[tokio::test]
async fn the_media_library_shows_a_download_only_once_its_card_is_written() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf();
    let host = FakeHost::new().home(home.path()).plugin(plugin(shelf.clone()));
    host.http().serve(FILE, video_bytes());
    host.http().serve(THUMB, JPEG.to_vec());
    let cover = host.http().hold_next(THUMB);
    let t = host.boot_core().await;
    t.until(Area::Media, |core| core.view().media.media_available).await;

    t.core.dispatch(download("cats/2")).await.unwrap();
    let file = folder(home.path()).join("cats clip 2/cats clip 2.mp4");
    let no_record =
        || t.core.kernel().config().get(&["app", "video_downloads"]).as_object().is_none_or(|m| m.is_empty());
    let between = t.until_clock(std::time::Duration::from_millis(50), 200, || file.is_file() && no_record()).await;
    assert!(between, "the file is in, and the download's record gone");
    t.core.dispatch(Command::Navigate(launcher_core::Route::MediaLibrary)).await.unwrap();
    assert!(t.core.view().media.library_cards.is_empty(), "no card before its card file");

    cover.release();
    saved(&t, "cats/2").await;
    t.until(Area::Media, |core| core.view().media.library_cards.iter().any(|c| c.title == "cats clip 2")).await;
}

/// A file its plugin hands out itself, as a video read through a sign-in.
fn pieces_shelf(bytes: &[u8]) -> Arc<Shelf> {
    let shelf = shelf();
    let size = Some(bytes.len() as u64);
    shelf.files("cats/2", vec![VideoFile { url: String::new(), size, extension: "mkv".into(), pieces: true }]);
    shelf.bytes("cats/2", bytes.to_vec());
    shelf
}

fn big_bytes() -> Vec<u8> {
    (0..1_300_000u32).map(|i| (i % 241) as u8).collect()
}

#[tokio::test]
async fn a_video_its_plugin_hands_out_downloads_a_piece_at_a_time() {
    let home = tempfile::tempdir().unwrap();
    let shelf = pieces_shelf(&big_bytes());
    let t = boot_in(home.path(), &shelf).await;

    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;

    let dir = folder(home.path()).join("cats clip 2");
    assert_eq!(std::fs::read(dir.join("cats clip 2.mkv")).unwrap(), big_bytes());
    assert_eq!(shelf.pieces(), [0, 524_288, 1_048_576], "the short piece is the last");
    let asked: Vec<String> = t.http.requests().into_iter().map(|(u, _)| u).filter(|u| !u.ends_with(".jpg")).collect();
    assert!(asked.is_empty(), "no address is fetched: {asked:?}");
}

#[tokio::test]
async fn a_resumed_video_of_pieces_goes_back_to_its_last_whole_piece() {
    let home = tempfile::tempdir().unwrap();
    let shelf = pieces_shelf(&big_bytes());
    let gate = shelf.hold(524_288);
    let t = boot_in(home.path(), &shelf).await;
    let mut events = t.core.events();

    t.core.dispatch(download("cats/2")).await.unwrap();
    let job = next_event(&mut events, |e| match e {
        Event::DownloadProgress { job, received: 524_288, .. } => Some(*job),
        _ => None,
    })
    .await;
    t.core.dispatch(Command::PauseDownload(job)).await.unwrap();
    next_event(&mut events, |e| matches!(e, Event::DownloadPaused { .. }).then_some(())).await;
    // Part of the next piece was written before the pause: it is cut off and read again.
    let part = folder(home.path()).join("cats clip 2/cats clip 2.mkv.part");
    let mut written = std::fs::read(&part).unwrap();
    assert_eq!(written.len(), 524_288);
    written.extend_from_slice(&[0xAA; 1_000]);
    std::fs::write(&part, written).unwrap();

    gate.add_permits(1);
    t.core.dispatch(Command::ResumeDownload(job)).await.unwrap();
    saved(&t, "cats/2").await;
    let dir = folder(home.path()).join("cats clip 2");
    assert_eq!(std::fs::read(dir.join("cats clip 2.mkv")).unwrap(), big_bytes());
    assert_eq!(shelf.pieces()[shelf.pieces().len() - 2..], [524_288, 1_048_576]);
    assert_eq!(shelf.asked(), 2, "once for each start");
}

/// Waits until Downloads' file cards pass `check`, moving the clock.
async fn downloads_when(t: &TestCore, check: impl Fn(&[launcher_ui_api::DownloadVm]) -> bool) -> bool {
    t.until_clock(std::time::Duration::from_millis(100), 100, || check(&t.core.view().downloads.jobs)).await
}

/// The card of the download of `video` on Downloads.
fn job(t: &TestCore, label: &str) -> Option<launcher_ui_api::DownloadVm> {
    t.core.view().downloads.jobs.into_iter().find(|j| j.label == label)
}

#[tokio::test]
async fn a_video_download_s_card_names_its_channel_and_a_finished_or_cancelled_one_can_be_removed() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    let _gate = t.http.hold_after(FILE, 8_192);
    let mut events = t.core.events();
    t.core.dispatch(download("cats/2")).await.unwrap();
    let id = next_event(&mut events, |e| match e {
        Event::DownloadProgress { job, received: 8_192, .. } => Some(*job),
        _ => None,
    })
    .await;
    let running = job(&t, "cats clip 2").expect("its card");
    assert_eq!(running.from, "CATS");
    assert_eq!(running.state_text, "Downloading");
    assert_eq!(running.actions, ["pause", "cancel"]);
    assert_eq!(t.core.view().downloads.downloading, 1, "counted with the games' downloads");
    let refused = t.core.dispatch(Command::RemoveDownload(id)).await.unwrap_err();
    assert!(refused.to_string().contains("cancel it first"), "{refused}");

    t.core.dispatch(Command::CancelDownload(id)).await.unwrap();
    assert!(downloads_when(&t, |jobs| jobs.iter().any(|j| j.state == "cancelled")).await);
    assert_eq!(job(&t, "cats clip 2").unwrap().actions, ["remove"]);
    t.core.dispatch(Command::RemoveDownload(id)).await.unwrap();
    assert!(downloads_when(&t, |jobs| jobs.is_empty()).await, "off the list");
}

#[tokio::test]
async fn a_downloaded_video_s_card_opens_the_media_library() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;
    let done = job(&t, "cats clip 2").expect("its card");
    assert_eq!(done.state_text, "Complete");
    assert_eq!(done.actions, ["open-library", "remove"]);
}

#[tokio::test]
async fn with_download_only_through_a_vpn_a_video_waits_for_the_vpn_and_pauses_when_it_drops() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf()).await;
    t.core.dispatch(Command::Vpn(launcher_core::VpnCmd::SetOnly(true))).await.unwrap();

    // No VPN: it waits, and nothing is fetched.
    t.core.dispatch(download("cats/2")).await.unwrap();
    assert!(downloads_when(&t, |jobs| jobs.iter().any(|j| j.state_text.contains("VPN"))).await, "it waits");
    assert!(t.http.requests().iter().all(|(u, _)| !u.contains(".mp4")), "nothing fetched without the VPN");

    // The VPN connects: it goes on, then drops mid-way: it waits again.
    let _gate = t.http.hold_after(FILE, 8_192);
    t.network.up("wg0");
    assert!(
        t.until_clock(std::time::Duration::from_secs(1), 10, || {
            t.core.view().downloads.jobs.iter().any(|j| j.received == 8_192 && j.state == "downloading")
        })
        .await,
        "it went on with the VPN"
    );
    t.network.down("wg0");
    assert!(
        t.until_clock(std::time::Duration::from_secs(1), 10, || {
            t.core.view().downloads.jobs.iter().any(|j| j.state_text == "Paused · waiting for your VPN")
        })
        .await,
        "the kill switch paused it"
    );
    let part = folder(home.path()).join("cats clip 2/cats clip 2.mp4.part");
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 8_192, "the part file stays");
}
