//! Seam 1, core app API: a video of the Media Catalog plays before it is downloaded
//! (`MediaCmd::Stream`). The core serves its file on this computer, at an address with a
//! token, and answers Range requests from the plugin's pieces or from the video's address. The
//! server stops when the player closes the video. Seam 3, the composed host: the window opens
//! the address, and □ (P) on a Catalog card starts it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::common::*;
use crate::media::{Shelf, plugin, source};
use launcher_api::{VIDEO_PIECE, VideoFile};
use launcher_core::{Area, Command, MediaCmd};
use launcher_testkit::{FakeHost, TestCore};

const FILE: &str = "https://cdn.example/file/cats-2.mp4?token=a";
/// An address that stopped working.
const GONE: &str = "https://cdn.example/file/cats-2.mp4?token=old";

/// Three whole pieces and a short one.
fn video_bytes() -> Vec<u8> {
    (0..3 * VIDEO_PIECE + 1000).map(|i| (i % 251) as u8).collect()
}

fn size() -> u64 {
    video_bytes().len() as u64
}

fn pieces(size: Option<u64>) -> VideoFile {
    VideoFile { size, extension: "mp4".into(), pieces: true, ..VideoFile::default() }
}

fn mp4(url: &str) -> VideoFile {
    VideoFile { url: url.into(), size: Some(size()), extension: "mp4".into(), pieces: false }
}

/// The Cats channel; its video `cats/2` comes from `file`, and its pieces are `video_bytes`.
fn shelf(file: VideoFile) -> Arc<Shelf> {
    let shelf = Shelf::with(vec![source("cats", &[(1, 3), (2, 5)])]);
    shelf.files("cats/2", vec![file]);
    shelf.bytes("cats/2", video_bytes());
    shelf.files("cats/1", vec![pieces(Some(size()))]);
    shelf.bytes("cats/1", video_bytes());
    shelf
}

async fn boot_in(home: &Path, shelf: &Arc<Shelf>) -> TestCore {
    let host = FakeHost::new().home(home).plugin(plugin(shelf.clone()));
    host.http().serve(FILE, video_bytes());
    host.http().serve("https://cdn.example/cats/2.jpg", vec![0xFF, 0xD8, 0xFF, 0xE0]);
    let t = host.boot_core().await;
    t.until(Area::Media, |core| core.view().media.media_available).await;
    t
}

fn stream(video: &str) -> Command {
    Command::Media(MediaCmd::Stream { plugin: id("shelf"), video: video.into() })
}

/// Streams `video`, and returns its address.
async fn start(t: &TestCore, video: &str) -> String {
    t.core.dispatch(stream(video)).await.unwrap();
    t.core.video_playing().and_then(|p| p.stream).expect("it streams")
}

/// An answer of the server: its status, its headers (names in lower case), and its body.
#[derive(Debug)]
struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

/// Sends one request to `url` from another thread, and reads the answer to its end. `headers`
/// may give the `Host` the request names.
async fn ask(url: &str, method: &str, headers: &[(&str, &str)]) -> std::io::Result<Answer> {
    let (url, method) = (url.to_owned(), method.to_owned());
    let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    tokio::task::spawn_blocking(move || {
        let rest = url.strip_prefix("http://").expect("an http address");
        let (host, path) = rest.split_at(rest.find('/').unwrap());
        let mut socket = std::net::TcpStream::connect(host)?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let named = headers.iter().find(|(k, _)| k == "Host").map_or(host.to_owned(), |(_, v)| v.clone());
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {named}\r\n");
        for (key, value) in headers.iter().filter(|(k, _)| k != "Host") {
            request.push_str(&format!("{key}: {value}\r\n"));
        }
        request.push_str("\r\n");
        socket.write_all(request.as_bytes())?;
        let mut all = Vec::new();
        // A body cut short ends in a reset on some systems: what came is the answer.
        let _ = socket.read_to_end(&mut all);
        // Closed before its head: status 0.
        let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
            return Ok(Answer { status: 0, headers: BTreeMap::new(), body: Vec::new() });
        };
        let head = String::from_utf8(all[..end].to_vec()).unwrap();
        let mut lines = head.split("\r\n");
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        Ok(Answer { status, headers, body: all[end + 4..].to_vec() })
    })
    .await
    .unwrap()
}

async fn get(url: &str, range: Option<&str>) -> Answer {
    let range: Vec<(&str, &str)> = range.map(|r| ("Range", r)).into_iter().collect();
    ask(url, "GET", &range).await.expect("the server answers")
}

/// Waits on another thread, for up to 10 s, until `done`.
async fn wait_until(done: impl Fn() -> bool + Send + 'static) -> bool {
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        while !done() {
            if started.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    })
    .await
    .unwrap()
}

/// Waits `wait` on another thread, while the server's tasks run.
async fn pause(wait: Duration) {
    tokio::task::spawn_blocking(move || std::thread::sleep(wait)).await.unwrap();
}

/// Whether the server at `url` takes no more connections.
async fn closed(url: &str) -> bool {
    let host = url.strip_prefix("http://").unwrap().split('/').next().unwrap().to_owned();
    wait_until(move || std::net::TcpStream::connect(&host).is_err()).await
}

#[tokio::test]
async fn a_video_streams_from_its_plugin_s_pieces_and_answers_ranges() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;
    assert!(url.starts_with("http://127.0.0.1:"), "on this computer only: {url}");
    let shown = t.core.view().media.video_playing;
    assert_eq!(shown.title, "cats clip 2", "the player shows its title");
    assert_eq!(shown.file, "", "the address stays out of the view");
    let bytes = video_bytes();

    let whole = get(&url, None).await;
    assert_eq!(whole.status, 200);
    assert_eq!(whole.headers["content-length"], size().to_string());
    assert_eq!(whole.headers["content-type"], "video/mp4");
    assert_eq!(whole.headers["accept-ranges"], "bytes");
    assert!(whole.body == bytes, "the whole file");

    // A range across two pieces.
    let from = VIDEO_PIECE - 50;
    let part = get(&url, Some(&format!("bytes={from}-{}", from + 99))).await;
    assert_eq!(part.status, 206);
    assert_eq!(part.headers["content-range"], format!("bytes {from}-{}/{}", from + 99, size()));
    assert_eq!(part.body, bytes[from as usize..from as usize + 100]);

    let rest = get(&url, Some(&format!("bytes={}-", 3 * VIDEO_PIECE + 10))).await;
    assert_eq!((rest.status, rest.body.as_slice()), (206, &bytes[3 * VIDEO_PIECE as usize + 10..]));
    let last = get(&url, Some("bytes=-10")).await;
    assert_eq!(last.body, bytes[bytes.len() - 10..]);

    let past = get(&url, Some(&format!("bytes={}-", size()))).await;
    assert_eq!(past.status, 416);
    assert_eq!(past.headers["content-range"], format!("bytes */{}", size()));

    let head = ask(&url, "HEAD", &[]).await.unwrap();
    assert_eq!((head.status, head.body.len()), (200, 0));
    assert_eq!(head.headers["content-length"], size().to_string());
}

#[tokio::test]
async fn the_server_answers_only_its_own_address_with_its_token() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    let url = start(&t, "cats/2").await;
    let token = url.split('/').nth(3).unwrap();
    assert_eq!(token.len(), 32, "{url}");

    let guessed = url.replace(token, &"0".repeat(32));
    assert_eq!(get(&guessed, None).await.status, 404, "another token");
    let host = url.split('/').nth(2).unwrap();
    let elsewhere = ask(&url, "GET", &[("Host", "evil.example")]).await.unwrap();
    assert_eq!(elsewhere.status, 404, "a page that names another host");
    assert_eq!(get(&url.replace(token, &format!("{token}/..")), None).await.status, 404);
    assert_eq!(ask(&url, "POST", &[]).await.unwrap().status, 405);
    assert_eq!(ask(&url, "GET", &[("Host", host)]).await.unwrap().status, 200);
}

#[tokio::test]
async fn a_piece_that_fails_is_a_bad_gateway_or_a_short_body_and_is_asked_for_again() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;

    shelf.fail(0);
    shelf.fail(2 * VIDEO_PIECE);
    let first = get(&url, None).await;
    assert_eq!((first.status, first.body.len()), (502, 0), "the first piece fails before the head");
    shelf.heal(0);
    let cut = get(&url, None).await;
    assert_eq!(cut.status, 200, "the first piece is asked for again");
    assert_eq!(cut.body.len() as u64, 2 * VIDEO_PIECE, "the body stops where the piece failed");

    shelf.heal(2 * VIDEO_PIECE);
    let asked = shelf.pieces().iter().filter(|o| **o == 2 * VIDEO_PIECE).count();
    let again = get(&url, None).await;
    assert!(again.body == video_bytes(), "a piece that failed isn't kept");
    assert!(shelf.pieces().iter().filter(|o| **o == 2 * VIDEO_PIECE).count() > asked, "asked for again");
}

#[tokio::test]
async fn pieces_read_once_are_kept_and_the_next_are_read_ahead() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;

    get(&url, Some("bytes=0-99")).await;
    let ahead = shelf.clone();
    assert!(
        wait_until(move || (1..=3).all(|n| ahead.pieces().contains(&(n * VIDEO_PIECE)))).await,
        "read ahead: {:?}",
        shelf.pieces()
    );
    let before = shelf.pieces().len();
    get(&url, None).await;
    get(&url, Some("bytes=100-199")).await;
    assert_eq!(shelf.pieces().len(), before, "each piece was asked once: {:?}", shelf.pieces());
}

#[tokio::test]
async fn a_video_streams_from_its_address_with_ranges() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(mp4(FILE))).await;
    let url = start(&t, "cats/2").await;
    let bytes = video_bytes();

    let part = get(&url, Some("bytes=600000-600099")).await;
    assert_eq!(part.status, 206);
    assert_eq!(part.body, bytes[600_000..600_100]);
    let whole = get(&url, None).await;
    assert!(whole.status == 200 && whole.body == bytes);
    let asked: Vec<(String, u64)> = t.http.requests().into_iter().filter(|(u, _)| u.contains(".mp4")).collect();
    assert_eq!(asked, [(FILE.to_owned(), 600_000), (FILE.to_owned(), 0)]);
}

#[tokio::test]
async fn an_address_that_stops_working_is_asked_for_again() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(mp4(GONE));
    shelf.files("cats/2", vec![mp4(GONE), mp4(FILE)]);
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;

    let part = get(&url, Some("bytes=10-19")).await;
    assert_eq!((part.status, part.body.as_slice()), (206, &video_bytes()[10..20]));
    assert_eq!(shelf.asked(), 2, "once to start, once when the address failed");
}

#[tokio::test]
async fn an_address_off_the_plugin_s_hosts_or_a_file_of_unknown_size_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(mp4("https://elsewhere.example/cats-2.mp4"));
    shelf.files("cats/1", vec![pieces(None)]);
    let t = boot_in(home.path(), &shelf).await;

    let off = t.core.dispatch(stream("cats/2")).await.unwrap_err().to_string();
    assert!(off.contains("may not reach elsewhere.example"), "{off}");
    let unknown = t.core.dispatch(stream("cats/1")).await.unwrap_err().to_string();
    assert!(unknown.contains("size is unknown"), "{unknown}");
    assert!(t.core.video_playing().is_none());
}

#[tokio::test]
async fn with_download_only_through_a_vpn_a_video_streams_only_while_the_vpn_is_connected() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    t.core.dispatch(Command::Vpn(launcher_core::VpnCmd::SetOnly(true))).await.unwrap();

    let refused = t.core.dispatch(stream("cats/2")).await.unwrap_err().to_string();
    assert!(refused.contains("no VPN is connected"), "{refused}");
    assert!(t.core.video_playing().is_none());
    t.network.up("wg0");
    assert!(start(&t, "cats/2").await.starts_with("http://127.0.0.1:"));
}

#[tokio::test]
async fn the_stream_stops_when_the_player_closes_the_video() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;
    let id = t.core.video_playing().unwrap().id;
    let gate = shelf.hold(2 * VIDEO_PIECE);

    // A body on its way: two pieces sent, the third held.
    let reading = tokio::spawn({
        let url = url.clone();
        async move { get(&url, None).await }
    });
    let asked = shelf.clone();
    assert!(wait_until(move || asked.pieces().contains(&(2 * VIDEO_PIECE))).await);
    t.core.dispatch(Command::Media(MediaCmd::Stop { item: id, seconds: Some(1.0) })).await.unwrap();

    let cut = reading.await.unwrap();
    assert!((cut.body.len() as u64) < size(), "the body on its way stops: {} bytes", cut.body.len());
    assert!(closed(&url).await, "no new connection");
    assert!(t.core.video_playing().is_none());
    gate.add_permits(1);
    let asked = shelf.pieces().len();
    pause(Duration::from_millis(300)).await;
    assert_eq!(shelf.pieces().len(), asked, "no piece is read after the stop");
}

#[tokio::test]
async fn another_video_stops_the_stream_before_it() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    let first = start(&t, "cats/2").await;
    let second = start(&t, "cats/1").await;
    assert_ne!(first, second);
    assert!(closed(&first).await, "the first server stops");
    assert_eq!(get(&second, Some("bytes=0-9")).await.status, 206);
    assert_eq!(t.core.view().media.video_playing.title, "cats clip 1");
}

#[tokio::test]
async fn playing_a_stream_again_starts_where_the_player_stopped() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    start(&t, "cats/2").await;
    let first = t.core.video_playing().unwrap();
    assert_eq!(first.start, 0.0);
    let media = |cmd| Command::Media(cmd);
    let item = first.id.clone();
    t.core.dispatch(media(MediaCmd::Progress { item: item.clone(), seconds: 30.0, duration: 95.0 })).await.unwrap();
    t.core.dispatch(media(MediaCmd::Stop { item: item.clone(), seconds: Some(42.0) })).await.unwrap();

    start(&t, "cats/2").await;
    let again = t.core.video_playing().unwrap();
    assert_eq!((again.id.as_str(), again.start), (item.as_str(), 42.0), "it resumes");
    assert!(again.serial > first.serial, "a new play");

    t.core.dispatch(media(MediaCmd::Ended(item.clone()))).await.unwrap();
    assert!(t.core.video_playing().is_none(), "a stream has no next video");
    start(&t, "cats/2").await;
    assert_eq!(t.core.video_playing().unwrap().start, 0.0, "watched to the end: from the start again");
}

#[tokio::test]
async fn a_video_downloads_while_it_streams() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;
    let gate = shelf.hold(VIDEO_PIECE);

    t.core.dispatch(Command::Media(MediaCmd::Download { plugin: id("shelf"), video: "cats/2".into() })).await.unwrap();
    let first = get(&url, Some("bytes=0-99")).await;
    assert_eq!((first.status, first.body.as_slice()), (206, &video_bytes()[..100]), "the stream goes on");
    gate.add_permits(10);
    t.until(Area::Media, |core| core.view().media.video_cards.iter().any(|c| c.id == "cats/2" && c.saved)).await;
    let file =
        home.path().join("Videos").join(launcher_api::brand::PRODUCT_SHORT_NAME).join("cats clip 2/cats clip 2.mp4");
    assert!(std::fs::read(file).unwrap() == video_bytes(), "the download has the whole file");
    let after = get(&url, Some(&format!("bytes={}-", 3 * VIDEO_PIECE))).await;
    assert_eq!(after.body, video_bytes()[3 * VIDEO_PIECE as usize..]);
}

fn download(video: &str) -> Command {
    Command::Media(MediaCmd::Download { plugin: id("shelf"), video: video.into() })
}

/// Waits until the Media Catalog shows `video` saved.
async fn saved(t: &TestCore, video: &str) {
    t.until(Area::Media, |core| core.view().media.video_cards.iter().any(|c| c.id == video && c.saved)).await;
}

/// The requests for the video's address so far.
fn file_requests(t: &TestCore) -> Vec<(String, u64)> {
    t.http.requests().into_iter().filter(|(u, _)| u.contains(".mp4")).collect()
}

#[tokio::test]
async fn a_stream_reads_from_the_disk_what_its_download_wrote() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;
    let held = 2 * VIDEO_PIECE;
    let gate = shelf.hold(held);
    t.core.dispatch(download("cats/2")).await.unwrap();
    // The download asks for the third piece only once the first two are in its file.
    let asked = shelf.clone();
    assert!(wait_until(move || asked.pieces().contains(&held)).await);
    let before = shelf.pieces().len();
    let bytes = video_bytes();

    let first = get(&url, Some("bytes=0-99")).await;
    assert_eq!((first.status, first.body.as_slice()), (206, &bytes[..100]));
    let from = VIDEO_PIECE - 50;
    let across = get(&url, Some(&format!("bytes={from}-{}", from + 99))).await;
    assert_eq!(across.body, bytes[from as usize..from as usize + 100]);
    let asked = shelf.pieces()[before..].to_vec();
    assert!(asked.is_empty(), "the plugin was asked for no piece the download has: {asked:?}");

    // Past what the download wrote: the plugin.
    let past = tokio::spawn({
        let url = url.clone();
        async move { get(&url, Some(&format!("bytes={}-{}", held + 10, held + 19))).await }
    });
    let asked = shelf.clone();
    assert!(wait_until(move || asked.pieces()[before..].contains(&held)).await, "{:?}", shelf.pieces());
    gate.add_permits(10);
    assert_eq!(past.await.unwrap().body, bytes[held as usize + 10..held as usize + 20]);
    saved(&t, "cats/2").await;
}

#[tokio::test]
async fn once_its_download_is_done_a_stream_reads_only_the_file() {
    let home = tempfile::tempdir().unwrap();
    let shelf = shelf(pieces(Some(size())));
    let t = boot_in(home.path(), &shelf).await;
    let url = start(&t, "cats/2").await;
    t.core.dispatch(download("cats/2")).await.unwrap();
    saved(&t, "cats/2").await;
    let before = shelf.pieces().len();

    let whole = get(&url, None).await;
    assert!(whole.status == 200 && whole.body == video_bytes());
    let tail = get(&url, Some("bytes=-10")).await;
    assert_eq!(tail.body, video_bytes()[video_bytes().len() - 10..]);
    assert_eq!(shelf.pieces()[before..], [0u64; 0], "no piece is asked");
}

#[tokio::test]
async fn a_stream_from_an_address_reads_from_the_disk_what_its_download_wrote() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(mp4(FILE))).await;
    let url = start(&t, "cats/2").await;
    let written = 600_000;
    let gate = t.http.hold_after(FILE, written as usize);
    t.core.dispatch(download("cats/2")).await.unwrap();
    let core = t.core.clone();
    assert!(wait_until(move || core.view().downloads.jobs.iter().any(|j| j.received >= written)).await);
    let before = file_requests(&t);
    let bytes = video_bytes();

    let part = get(&url, Some("bytes=500000-500099")).await;
    assert_eq!((part.status, part.body.as_slice()), (206, &bytes[500_000..500_100]));
    assert_eq!(file_requests(&t), before, "nothing the download has is asked for");

    // A range across what the download wrote: the rest from the address.
    let at = written as usize;
    let across = get(&url, Some(&format!("bytes={}-{}", at - 100, at + 99))).await;
    assert_eq!(across.body, bytes[at - 100..at + 100]);
    assert_eq!(file_requests(&t)[before.len()..], [(FILE.to_owned(), written)]);

    gate.release();
    saved(&t, "cats/2").await;
    let before = file_requests(&t);
    let whole = get(&url, None).await;
    assert!(whole.status == 200 && whole.body == bytes);
    assert_eq!(file_requests(&t), before, "once it is done, the address isn't asked");
}

#[tokio::test]
async fn the_place_of_a_stream_moves_to_its_card_when_its_download_ends() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    start(&t, "cats/2").await;
    let item = t.core.video_playing().unwrap().id;
    let media = |cmd| Command::Media(cmd);
    t.core.dispatch(media(MediaCmd::Stop { item: item.clone(), seconds: Some(42.0) })).await.unwrap();

    t.core.dispatch(download("cats/2")).await.unwrap();
    t.until(Area::Media, |core| {
        core.view().media.library_cards.iter().any(|c| c.title == "cats clip 2" && c.resume == "0:42")
    })
    .await;
    start(&t, "cats/2").await;
    assert_eq!(t.core.video_playing().unwrap().start, 0.0, "the stream's place is forgotten");
}

#[tokio::test]
async fn a_stream_that_still_plays_when_its_download_ends_keeps_its_place_on_the_card() {
    let home = tempfile::tempdir().unwrap();
    let t = boot_in(home.path(), &shelf(pieces(Some(size())))).await;
    start(&t, "cats/2").await;
    let item = t.core.video_playing().unwrap().id;
    let media = |cmd| Command::Media(cmd);
    t.core.dispatch(media(MediaCmd::Progress { item: item.clone(), seconds: 30.0, duration: 95.0 })).await.unwrap();

    t.core.dispatch(download("cats/2")).await.unwrap();
    let card = |resume: &'static str| {
        move |core: &launcher_core::Core| {
            core.view().media.library_cards.iter().any(|c| c.title == "cats clip 2" && c.resume == resume)
        }
    };
    t.until(Area::Media, card("0:30")).await;
    assert_eq!(t.core.video_playing().map(|p| p.id), Some(item.clone()), "it plays on");

    t.core.dispatch(media(MediaCmd::Progress { item: item.clone(), seconds: 50.0, duration: 95.0 })).await.unwrap();
    t.core.dispatch(media(MediaCmd::Stop { item: item.clone(), seconds: Some(61.0) })).await.unwrap();
    t.until(Area::Media, card("1:01")).await;
    start(&t, "cats/2").await;
    assert_eq!(t.core.video_playing().unwrap().start, 0.0, "the place went to the card, not to the stream");
}

/// The window opens the address the core streams from, and a window that can't play it says so
/// without the system's player: the stream lives only while the window plays it.
mod composed_host {
    use crate::common::{composed, id};
    use crate::media::plugin;
    use launcher_core::{Area, Command, MediaCmd, Route};
    use launcher_testkit::PlatformCall;
    use launcher_ui_host::PlayerPoll;

    use super::{pieces, shelf, size};

    fn stream() -> Command {
        Command::Media(MediaCmd::Stream { plugin: id("shelf"), video: "cats/2".into() })
    }

    #[test]
    fn the_window_plays_the_stream_s_address() {
        let shelf = shelf(pieces(Some(size())));
        let mut host = composed(|h| h.plugin(plugin(shelf.clone())));
        host.ui.start().unwrap();
        host.until(Area::Media, |core| core.view().media.media_available);
        host.dispatch(stream());
        let url = host.core().video_playing().and_then(|p| p.stream).unwrap();
        let calls = host.platform.calls();
        assert!(calls.contains(&PlatformCall::StreamVideo { url, start: 0.0 }), "{calls:?}");
        assert!(!calls.iter().any(|c| matches!(c, PlatformCall::PlayVideo { .. } | PlatformCall::OpenPath(_))));
    }

    #[test]
    fn a_stream_the_window_can_t_play_says_why_and_stops() {
        let shelf = shelf(pieces(Some(size())));
        let mut host = composed(|h| h.plugin(plugin(shelf.clone())));
        host.ui.start().unwrap();
        host.until(Area::Media, |core| core.view().media.media_available);
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.platform.refuse_player("Playing in the window needs libmpv");
        host.dispatch(stream());
        host.run_work();
        let calls = host.platform.calls();
        assert!(calls.iter().any(|c| matches!(c, PlatformCall::StreamVideo { .. })));
        assert!(!calls.iter().any(|c| matches!(c, PlatformCall::OpenPath(_) | PlatformCall::OpenUrl(_))), "{calls:?}");
        let view = host.core().view();
        assert_eq!(view.media.video_playing.id, "");
        let said = "The video can't play before it is downloaded: Playing in the window needs libmpv";
        assert!(view.notices.iter().any(|n| n == said), "{:?}", view.notices);
    }

    #[test]
    fn a_stream_that_fails_in_the_window_says_why_and_its_server_stops() {
        let shelf = shelf(pieces(Some(size())));
        let mut host = composed(|h| h.plugin(plugin(shelf.clone())));
        host.ui.start().unwrap();
        host.until(Area::Media, |core| core.view().media.media_available);
        host.dispatch(stream());
        let url = host.core().video_playing().and_then(|p| p.stream).unwrap();
        host.platform.set_player(Some(PlayerPoll::Failed("The video couldn't be played".into())));
        host.on_tick();
        let calls = host.platform.calls();
        assert!(calls.contains(&PlatformCall::ClosePlayer), "{calls:?}");
        assert!(!calls.iter().any(|c| matches!(c, PlatformCall::OpenPath(_))), "no other player opens: {calls:?}");
        host.run_work();
        let view = host.core().view();
        assert_eq!(view.media.video_playing.id, "");
        let said = "The video stopped: The video couldn't be played";
        assert!(view.notices.iter().any(|n| n == said), "{:?}", view.notices);
        assert!(host.rt.block_on(super::closed(&url)), "its server stops");
    }
}

/// In every theme, □ (P) on a card of the Media Catalog plays it now in the window.
#[test]
fn play_now_on_a_catalog_card_streams_it_in_every_theme() {
    use crate::common::composed;
    use launcher_testkit::PlatformCall;
    for theme in [theme_classic::ID, theme_default::ID] {
        let shelf = shelf(pieces(Some(size())));
        let mut host = composed(|h| h.plugin(plugin(shelf.clone())));
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        host.dispatch(Command::Navigate(launcher_core::Route::MediaCatalog));
        host.settle();
        // The newest card first: cats/2.
        host.navigate(slint::platform::Key::Insert);
        let url = host.core().video_playing().and_then(|p| p.stream).unwrap_or_default();
        assert!(url.starts_with("http://127.0.0.1:"), "{theme}: {url}");
        assert!(
            host.platform.calls().contains(&PlatformCall::StreamVideo { url, start: 0.0 }),
            "{theme}: {:?}",
            host.platform.calls()
        );
        assert_eq!(host.value("video-title"), "cats clip 2", "{theme}");

        // Escape closes it; P plays it now too, though the theme shows a search.
        host.navigate(slint::platform::Key::Escape);
        host.run_work();
        assert!(host.core().video_playing().is_none(), "{theme}");
        host.type_text("p");
        let streams = host.platform.calls().iter().filter(|c| matches!(c, PlatformCall::StreamVideo { .. })).count();
        assert_eq!(streams, 2, "{theme}: {:?}", host.platform.calls());
        assert_eq!(host.core().view().media.video_query, "", "{theme}: P doesn't search");
    }
}

/// In every theme, a Media Catalog video's Media Hub offers Play now, after Download, and ✕ on
/// it plays the video now in the window.
#[test]
fn play_now_in_a_catalog_video_s_hub_streams_it_in_every_theme() {
    use crate::common::composed;
    use launcher_testkit::PlatformCall;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let shelf = shelf(pieces(Some(size())));
        let mut host = composed(|h| h.plugin(plugin(shelf.clone())));
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        host.dispatch(Command::Navigate(launcher_core::Route::MediaCatalog));
        host.settle();
        // The newest card first: cats/2. ✕ opens its Hub, on Download; Play now is next.
        host.navigate(Key::Return);
        assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::MediaHub, "{theme}");
        assert!(host.lit("media-hub:download"), "{theme}: the keys start on Download");
        assert_eq!(host.value("media-hub:stream"), "Play now", "{theme}");
        host.navigate(Key::RightArrow);
        assert!(host.lit("media-hub:stream"), "{theme}: the keys move to Play now");
        host.navigate(Key::Return);
        let url = host.core().video_playing().and_then(|p| p.stream).unwrap_or_default();
        assert!(url.starts_with("http://127.0.0.1:"), "{theme}: {url}");
        assert!(
            host.platform.calls().contains(&PlatformCall::StreamVideo { url, start: 0.0 }),
            "{theme}: {:?}",
            host.platform.calls()
        );
    }
}

/// In every theme, the player of a stream has Download: Options (Menu) or D starts the download,
/// and the button then says how far it is, then that the video is saved. The video plays on.
#[test]
fn the_player_s_download_saves_the_stream_and_says_how_far_in_every_theme() {
    use crate::common::composed;
    for (theme, key) in [(theme_classic::ID, "menu"), (theme_default::ID, "d")] {
        let shelf = shelf(pieces(Some(size())));
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().to_path_buf();
        let mut host = composed(|h| h.home(&dir).plugin(plugin(shelf.clone())));
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        let held = 2 * VIDEO_PIECE;
        let gate = shelf.hold(held);
        host.dispatch(stream("cats/2"));
        host.settle();
        let item = host.core().video_playing().unwrap().id;
        assert_eq!(host.value("video-download"), "Download", "{theme}");

        match key {
            "menu" => host.navigate(slint::platform::Key::Menu),
            _ => host.type_text(key),
        }
        let core = host.core().clone();
        let two_pieces = held as f32 / size() as f32;
        let saving = move || core.view().media.video_playing.progress >= two_pieces;
        assert!(host.rt.block_on(wait_until(saving)), "{theme}: {:?}", host.core().view().media.video_playing);
        host.run_work();
        host.settle();
        let shown = format!("Saving {}%", (two_pieces * 100.0).round());
        assert_eq!(host.value("video-download"), shown, "{theme}");

        gate.add_permits(10);
        host.until(Area::Media, |core| core.view().media.video_playing.save == "saved");
        host.run_work();
        host.settle();
        assert_eq!(host.value("video-download"), "Saved", "{theme}");
        assert_eq!(host.core().video_playing().map(|p| p.id), Some(item), "{theme}: it plays on");
    }
}

/// In every theme, a Media Catalog video's Media Hub keeps Play now while the video downloads,
/// beside "Downloading…".
#[test]
fn the_hub_offers_play_now_while_its_video_downloads_in_every_theme() {
    use crate::common::composed;
    use launcher_testkit::PlatformCall;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let shelf = shelf(pieces(Some(size())));
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().to_path_buf();
        let mut host = composed(|h| h.home(&dir).plugin(plugin(shelf.clone())));
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.video_loaded);
        let gate = shelf.hold(VIDEO_PIECE);
        host.dispatch(Command::Navigate(launcher_core::Route::MediaCatalog));
        host.settle();
        // The newest card: cats/2. ✕ opens its Hub on Download, and ✕ again downloads it.
        host.navigate(Key::Return);
        host.navigate(Key::Return);
        host.until(Area::Media, |core| core.view().media.media_hub.video.downloading);
        host.run_work();
        host.settle();
        assert_eq!(host.value("media-hub:download"), "Downloading…", "{theme}");
        assert_eq!(host.value("media-hub:stream"), "Play now", "{theme}: Play now stays");

        host.navigate(Key::RightArrow);
        assert!(host.lit("media-hub:stream"), "{theme}");
        host.navigate(Key::Return);
        assert!(
            host.platform.calls().iter().any(|c| matches!(c, PlatformCall::StreamVideo { .. })),
            "{theme}: {:?}",
            host.platform.calls()
        );
        gate.add_permits(10);
    }
}
