//! Seam 1, core app API: the Media Library's player. `Play` says which video the window plays
//! and from where; the host sends back how far it got (`Progress`), and that it stopped or
//! reached the end. The place to resume from is kept in the video's card. At the end of a video
//! in a group, the group's next video plays.

use std::path::Path;

use crate::media_library::{boot, card, folder, group, open_library, put, read, video};
use launcher_core::{Command, MediaCmd, Route};
use launcher_testkit::TestCore;
use launcher_ui_api::VideoPlayingVm;
use serde_json::{Value, json};

fn videos(cmd: MediaCmd) -> Command {
    Command::Media(cmd)
}

/// A video's card that says it is ten minutes long.
fn long(title: &str, file: &str) -> Value {
    let mut card = video(title, file);
    card["seconds"] = json!(600);
    card
}

fn playing(t: &TestCore) -> VideoPlayingVm {
    t.core.view().media.video_playing
}

async fn play(t: &TestCore, title: &str) -> String {
    let id = card(t, title).id;
    t.core.dispatch(videos(MediaCmd::Play(id.clone()))).await.unwrap();
    id
}

async fn progress(t: &TestCore, item: &str, seconds: f64, duration: f64) {
    t.core.dispatch(videos(MediaCmd::Progress { item: item.into(), seconds, duration })).await.unwrap();
}

async fn stop(t: &TestCore, item: &str, seconds: Option<f64>) {
    t.core.dispatch(videos(MediaCmd::Stop { item: item.into(), seconds })).await.unwrap();
}

#[tokio::test]
async fn play_names_the_file_and_stop_keeps_the_place_to_resume_from_in_the_card() {
    let home = tempfile::tempdir().unwrap();
    let apple = folder(home.path()).join("Apple");
    put(&apple, long("Apple", "apple.mp4"));
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(playing(&t).id, "", "nothing plays at first");

    let id = play(&t, "Apple").await;
    let first = playing(&t);
    assert_eq!((first.id.as_str(), first.title.as_str(), first.start), (id.as_str(), "Apple", 0.0));
    assert_eq!(Path::new(&first.file), apple.join("apple.mp4"));

    progress(&t, &id, 30.0, 600.0).await;
    assert_eq!(read(&apple)["position"], json!(30.0), "a card keeps the place while the video plays");

    stop(&t, &id, Some(150.0)).await;
    assert_eq!(playing(&t).id, "", "the player closes");
    assert_eq!(read(&apple)["position"], json!(150.0));
    let shown = card(&t, "Apple");
    assert_eq!((shown.resume.as_str(), shown.progress), ("2:30", 0.25));

    play(&t, "Apple").await;
    let again = playing(&t);
    assert_eq!(again.start, 150.0, "Play resumes");
    assert!(again.serial > first.serial, "each play is a new one, for the host to see");

    stop(&t, &id, None).await;
    t.core.dispatch(videos(MediaCmd::PlayFromStart(id.clone()))).await.unwrap();
    assert_eq!(playing(&t).start, 0.0);
    assert_eq!(read(&apple)["position"], json!(150.0), "a stop with no place keeps the last one");
}

#[tokio::test]
async fn the_first_seconds_and_the_end_keep_no_place_and_the_length_is_kept_once_known() {
    let home = tempfile::tempdir().unwrap();
    let apple = folder(home.path()).join("Apple");
    let mut unknown = video("Apple", "apple.mp4");
    unknown.as_object_mut().unwrap().remove("seconds");
    put(&apple, unknown);
    let t = boot(home.path()).await;
    open_library(&t).await;

    let id = play(&t, "Apple").await;
    stop(&t, &id, Some(3.0)).await;
    assert_eq!(read(&apple)["position"], Value::Null, "the first seconds keep no place");
    assert_eq!(card(&t, "Apple").resume, "");

    play(&t, "Apple").await;
    progress(&t, &id, 300.0, 600.0).await;
    assert_eq!(read(&apple)["seconds"], json!(600), "the player found the length");
    stop(&t, &id, Some(590.0)).await;
    assert_eq!(read(&apple)["position"], Value::Null, "the last seconds count as watched");
    let shown = card(&t, "Apple");
    assert_eq!((shown.resume.as_str(), shown.progress, shown.length.as_str()), ("", 0.0, "10:00"));
}

#[tokio::test]
async fn at_the_end_of_a_video_in_a_group_the_next_one_plays_from_its_own_place() {
    let home = tempfile::tempdir().unwrap();
    let root = folder(home.path());
    put(&root.join("Cartoons"), group("Cartoons"));
    put(&root.join("Cartoons/Jerry"), long("Jerry", "jerry.mkv"));
    let mut tom = long("Tom", "tom.mp4");
    tom["position"] = json!(20.0);
    put(&root.join("Cartoons/Tom"), tom);
    put(&root.join("Apple"), long("Apple", "apple.mp4"));
    let t = boot(home.path()).await;
    open_library(&t).await;
    let cartoons = card(&t, "Cartoons").id;
    t.core.dispatch(Command::Navigate(Route::MediaGroup(cartoons))).await.unwrap();

    let jerry = play(&t, "Jerry").await;
    progress(&t, &jerry, 100.0, 600.0).await;
    assert_eq!(playing(&t).next, "Tom", "the player can say what plays next");
    t.core.dispatch(videos(MediaCmd::Ended(jerry.clone()))).await.unwrap();
    let next = playing(&t);
    assert_eq!((next.title.as_str(), next.start, next.next.as_str()), ("Tom", 20.0, ""));
    assert_eq!(read(&root.join("Cartoons/Jerry"))["position"], Value::Null, "a video seen to its end keeps no place");

    // A late report of the video before changes nothing.
    progress(&t, &jerry, 120.0, 600.0).await;
    assert_eq!(read(&root.join("Cartoons/Jerry"))["position"], Value::Null);

    t.core.dispatch(videos(MediaCmd::Ended(next.id.clone()))).await.unwrap();
    assert_eq!(playing(&t).id, "", "after the group's last video the player closes");

    // A video in no group plays alone.
    t.core.dispatch(Command::Back).await.unwrap();
    let apple = play(&t, "Apple").await;
    assert_eq!(playing(&t).next, "");
    t.core.dispatch(videos(MediaCmd::Ended(apple))).await.unwrap();
    assert_eq!(playing(&t).id, "");
}

#[tokio::test]
async fn each_play_keeps_when_the_video_was_watched_and_recently_watched_sorts_by_it() {
    use launcher_core::{MediaPage, MediaSort};
    let home = tempfile::tempdir().unwrap();
    let root = folder(home.path());
    for title in ["Apple", "Zebra", "Mango"] {
        put(&root.join(title), long(title, "v.mp4"));
    }
    let t = boot(home.path()).await;
    open_library(&t).await;
    assert_eq!(read(&root.join("Apple"))["watched"], Value::Null, "never watched");

    let apple = play(&t, "Apple").await;
    progress(&t, &apple, 30.0, 600.0).await;
    let watched = read(&root.join("Apple"))["watched"].as_u64().expect("a time in seconds");
    assert!(watched > 1_700_000_000, "seconds since 1970: {watched}");
    stop(&t, &apple, Some(40.0)).await;

    t.clock.advance(std::time::Duration::from_secs(60)).await;
    let zebra = play(&t, "Zebra").await;
    t.core.dispatch(videos(MediaCmd::Ended(zebra))).await.unwrap();
    assert!(read(&root.join("Zebra"))["watched"].as_u64() > Some(watched), "a video seen to its end too");

    t.core.dispatch(videos(MediaCmd::Sort { page: MediaPage::Library, sort: MediaSort::Watched })).await.unwrap();
    let titles: Vec<String> = t.core.view().media.library_cards.into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Zebra", "Apple", "Mango"], "the last watched first; never watched last");
}

#[tokio::test]
async fn a_loose_file_keeps_its_place_in_memory_and_gets_its_card_only_when_it_stops() {
    let home = tempfile::tempdir().unwrap();
    let root = folder(home.path());
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Holiday.mp4"), b"video").unwrap();
    let t = boot(home.path()).await;
    open_library(&t).await;

    let id = play(&t, "Holiday").await;
    stop(&t, &id, Some(2.0)).await;
    assert!(root.join("Holiday.mp4").is_file(), "a stop with no place to keep leaves it where it is");

    play(&t, "Holiday").await;
    progress(&t, &id, 30.0, 600.0).await;
    assert!(root.join("Holiday.mp4").is_file(), "the file the window plays doesn't move");

    stop(&t, &id, None).await;
    let dir = root.join("Holiday");
    assert!(dir.join("Holiday.mp4").is_file(), "it moved into its folder once the window let it go");
    assert_eq!((read(&dir)["position"].clone(), read(&dir)["seconds"].clone()), (json!(30.0), json!(600)));
    assert_eq!(card(&t, "Holiday").resume, "0:30");
}

#[tokio::test]
async fn open_hands_the_file_to_the_system_s_player() {
    let home = tempfile::tempdir().unwrap();
    let apple = folder(home.path()).join("Apple");
    put(&apple, long("Apple", "apple.mp4"));
    let t = boot(home.path()).await;
    open_library(&t).await;

    t.core.dispatch(videos(MediaCmd::Open(card(&t, "Apple").id))).await.unwrap();
    assert_eq!(t.host.opener.paths(), [apple.join("apple.mp4")]);
    assert_eq!(playing(&t).id, "", "the window plays nothing");
}

mod in_the_window {
    //! The app shell plays the video the core names, in the window, through the platform's
    //! player; it tells the core how far it got, and opens the system's player when the window
    //! can't play the video.

    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use crate::common::{Composed, composed};
    use crate::media::{Shelf, plugin, source};
    use crate::media_library::{folder, group, put, read};
    use launcher_core::{Area, Command, MediaCmd, Route};
    use launcher_testkit::PlatformCall;
    use launcher_ui_host::{PlayerPoll, PlayerStatus, PlayerTrack, UiRequest, VideoRequest};
    use serde_json::json;

    use super::long;

    fn shown(home: &Path) -> Composed {
        let dir = home.to_path_buf();
        let mut host = composed(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.start().unwrap();
        host.until(Area::Media, |core| core.view().media.library_loaded);
        host.dispatch(Command::Navigate(Route::MediaLibrary));
        // The first tick's own calls: the window shows.
        host.on_tick();
        host
    }

    fn id_of(host: &Composed, title: &str) -> String {
        host.core().view().media.library_cards.into_iter().find(|c| c.title == title).unwrap().id
    }

    fn plays(host: &Composed) -> Vec<(PathBuf, f64)> {
        host.platform
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                PlatformCall::PlayVideo { path, start } => Some((path, start)),
                _ => None,
            })
            .collect()
    }

    fn at(position: f64) -> PlayerPoll {
        PlayerPoll::Playing(PlayerStatus { playing: true, position, duration: 600.0, ..PlayerStatus::default() })
    }

    #[test]
    fn the_window_plays_the_video_from_its_place_and_the_card_keeps_where_it_stopped() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        let mut card = long("Apple", "apple.mp4");
        card["position"] = json!(150.0);
        put(&apple, card);
        let mut host = shown(home.path());

        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        assert_eq!(plays(&host), [(apple.join("apple.mp4"), 150.0)]);
        assert_eq!(host.ui.video().map(|v| v.loading), Some(true), "opening");

        // Opening: no place is reported before the file loads.
        host.platform.set_player(Some(PlayerPoll::Playing(PlayerStatus { loading: true, ..PlayerStatus::default() })));
        host.advance(Duration::from_secs(11));
        host.on_tick();
        assert_eq!(host.platform.waiting_work(), 0);

        host.platform.set_player(Some(at(160.0)));
        host.on_tick();
        assert_eq!(host.ui.video().map(|v| v.position), Some(160.0));
        host.platform.set_player(Some(at(171.0)));
        host.advance(Duration::from_secs(11));
        host.on_tick();
        host.run_work();
        assert_eq!(read(&apple)["position"], json!(171.0), "the place goes to the card every few seconds");

        host.platform.set_player(Some(at(200.0)));
        host.on_tick();
        host.on_request(UiRequest::Video(VideoRequest::Volume(-5.0))).unwrap();
        host.on_request(UiRequest::Video(VideoRequest::Track(PlayerTrack::Subtitles))).unwrap();
        host.on_request(UiRequest::Video(VideoRequest::Close)).unwrap();
        let calls = host.platform.calls();
        assert_eq!(
            calls[calls.len() - 4..],
            [
                PlatformCall::AddVolume(-5.0),
                PlatformCall::NextTrack(PlayerTrack::Subtitles),
                PlatformCall::ClosePlayer,
                PlatformCall::KeepAwake(false)
            ]
        );
        assert_eq!(host.ui.video(), None);
        host.run_work();
        assert_eq!(host.core().view().media.video_playing.id, "");
        assert_eq!(read(&apple)["position"], json!(200.0), "close keeps where it stopped");
        host.on_tick();
        assert_eq!(plays(&host).len(), 1, "a closed video doesn't open again");
    }

    /// The theme's `Vm.video-status.position`.
    fn shown_position(host: &Composed) -> f64 {
        let Ok(slint_interpreter::Value::Struct(status)) = host.instance().get_global_property("Vm", "video-status")
        else {
            panic!("Vm.video-status")
        };
        match status.get_field("position") {
            Some(slint_interpreter::Value::Number(n)) => *n,
            other => panic!("position: {other:?}"),
        }
    }

    /// The size of the theme's `Vm.video-frame`.
    fn frame_size(host: &Composed) -> (u32, u32) {
        let Ok(slint_interpreter::Value::Image(frame)) = host.instance().get_global_property("Vm", "video-frame")
        else {
            panic!("Vm.video-frame")
        };
        let size = frame.size();
        (size.width, size.height)
    }

    #[test]
    fn a_playing_video_s_ticks_show_its_time_and_build_no_view_and_close_lets_its_frame_go() {
        let home = tempfile::tempdir().unwrap();
        put(&folder(home.path()).join("Apple"), long("Apple", "apple.mp4"));
        let mut host = shown(home.path());
        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        host.ui.show_video_frame(slint::SharedPixelBuffer::new(4, 2));
        assert_eq!(frame_size(&host), (4, 2));
        // The boot is over: its ticks render only while Home's art loads.
        host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
        host.load_images();
        host.render().unwrap();
        assert!(host.core().booted(), "booted");
        assert!(!host.ui.waiting_for_art(), "Home's art is in");

        let views = host.core().timings().views.count;
        for second in 1..=4 {
            host.platform.set_player(Some(at(f64::from(second))));
            host.on_tick();
            assert_eq!(shown_position(&host), f64::from(second), "each tick shows the time");
        }
        assert_eq!(host.core().timings().views.count, views, "the ticks of a playing video build no view");

        host.on_request(UiRequest::Video(VideoRequest::Close)).unwrap();
        assert_eq!(frame_size(&host), (0, 0), "a closed video's last frame goes");
    }

    #[test]
    fn at_the_end_of_a_video_the_window_plays_the_group_s_next_one() {
        let home = tempfile::tempdir().unwrap();
        let root = folder(home.path());
        put(&root.join("Cartoons"), group("Cartoons"));
        put(&root.join("Cartoons/Jerry"), long("Jerry", "jerry.mkv"));
        put(&root.join("Cartoons/Tom"), long("Tom", "tom.mp4"));
        let mut host = shown(home.path());
        host.dispatch(Command::Navigate(Route::MediaGroup(id_of(&host, "Cartoons"))));

        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Jerry"))));
        host.platform.set_player(Some(at(590.0)));
        host.on_tick();
        host.platform.set_player(Some(PlayerPoll::Ended));
        host.on_tick();
        assert!(host.platform.calls().contains(&PlatformCall::ClosePlayer));
        assert_eq!(
            host.ui.video().map(|v| v.loading),
            Some(true),
            "between two videos the next one loads: no pause sign"
        );
        host.run_work();
        host.on_tick();
        assert_eq!(
            plays(&host),
            [(root.join("Cartoons/Jerry/jerry.mkv"), 0.0), (root.join("Cartoons/Tom/tom.mp4"), 0.0)]
        );
        assert_eq!(host.core().view().media.video_playing.title, "Tom");

        // The last video of the group ends: the player closes.
        host.platform.set_player(Some(at(590.0)));
        host.on_tick();
        host.platform.set_player(Some(PlayerPoll::Ended));
        host.on_tick();
        host.run_work();
        host.on_tick();
        assert_eq!(host.core().view().media.video_playing.id, "");
        assert_eq!(host.ui.video(), None);
    }

    #[test]
    fn close_stops_the_video_the_core_still_names_after_the_window_let_it_go() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        put(&apple, long("Apple", "apple.mp4"));
        let mut host = shown(home.path());

        // The window can't play it: the shell lets it go and asks the core to stop it, but the
        // core hasn't yet.
        host.platform.refuse_player("Playing in the window needs libmpv");
        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        assert_eq!(host.core().view().media.video_playing.title, "Apple");
        assert_eq!(host.platform.waiting_work(), 1);

        host.on_request(UiRequest::Video(VideoRequest::Close)).unwrap();
        assert_eq!(host.platform.waiting_work(), 2, "close asks the core to stop the video too");
        host.run_work();
        assert_eq!(host.core().view().media.video_playing.id, "");
    }

    #[test]
    fn the_screen_stays_awake_only_while_a_video_plays() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        put(&apple, long("Apple", "apple.mp4"));
        let mut host = shown(home.path());
        let awake = |host: &Composed| {
            host.platform
                .calls()
                .into_iter()
                .filter_map(|c| match c {
                    PlatformCall::KeepAwake(on) => Some(on),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        host.platform.set_player(Some(PlayerPoll::Playing(PlayerStatus { loading: true, ..PlayerStatus::default() })));
        host.on_tick();
        assert_eq!(awake(&host), [] as [bool; 0], "not while it opens");

        host.platform.set_player(Some(at(10.0)));
        host.on_tick();
        host.platform.set_player(Some(at(11.0)));
        host.on_tick();
        assert_eq!(awake(&host), [true], "once, while it plays");

        host.platform.set_player(Some(PlayerPoll::Playing(PlayerStatus {
            playing: false,
            position: 11.0,
            duration: 600.0,
            ..PlayerStatus::default()
        })));
        host.on_tick();
        assert_eq!(awake(&host), [true, false], "paused, the screen may sleep");

        host.platform.set_player(Some(at(11.0)));
        host.on_tick();
        host.on_request(UiRequest::Video(VideoRequest::Close)).unwrap();
        assert_eq!(awake(&host), [true, false, true, false], "closed, the screen may sleep");
    }

    #[test]
    fn a_video_the_window_can_t_play_opens_in_the_system_s_player_and_says_why() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        put(&apple, long("Apple", "apple.mp4"));
        let mut host = shown(home.path());
        let file = apple.join("apple.mp4");

        host.platform.refuse_player("Playing in the window needs libmpv");
        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        assert_eq!(
            host.platform.calls()[host.platform.calls().len() - 2..],
            [PlatformCall::PlayVideo { path: file.clone(), start: 0.0 }, PlatformCall::OpenPath(file.clone())]
        );
        host.run_work();
        let view = host.core().view();
        assert_eq!(view.media.video_playing.id, "");
        let said = "The video opened in your video player: Playing in the window needs libmpv";
        assert!(view.notices.iter().any(|n| n == said), "{:?}", view.notices);
    }

    #[test]
    fn a_video_that_fails_part_way_closes_says_why_and_keeps_its_place() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        put(&apple, long("Apple", "apple.mp4"));
        let mut host = shown(home.path());

        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        host.platform.set_player(Some(at(120.0)));
        host.on_tick();
        host.platform.set_player(Some(PlayerPoll::Failed("The player stopped".into())));
        host.on_tick();
        let calls = host.platform.calls();
        assert_eq!(
            calls[calls.len() - 2..],
            [PlatformCall::ClosePlayer, PlatformCall::KeepAwake(false)],
            "no other player opens"
        );
        host.run_work();
        let view = host.core().view();
        assert_eq!(view.media.video_playing.id, "");
        assert!(view.notices.iter().any(|n| n == "The video stopped: The player stopped"), "{:?}", view.notices);
        assert_eq!(read(&apple)["position"], json!(120.0));
    }

    #[test]
    fn a_file_that_fails_to_open_in_the_window_opens_in_the_system_s_player() {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        put(&apple, long("Apple", "apple.mp4"));
        let mut host = shown(home.path());

        host.dispatch(Command::Media(MediaCmd::Play(id_of(&host, "Apple"))));
        host.platform.set_player(Some(PlayerPoll::Failed("The video couldn't be played".into())));
        host.on_tick();
        let calls = host.platform.calls();
        assert_eq!(
            calls[calls.len() - 2..],
            [PlatformCall::ClosePlayer, PlatformCall::OpenPath(apple.join("apple.mp4"))]
        );
        host.run_work();
        assert_eq!(host.core().view().media.video_playing.id, "");
        assert_eq!(read(&apple)["position"], serde_json::Value::Null);
    }
}

fn plays_none(host: &crate::common::Composed) -> bool {
    !host.platform.calls().iter().any(|c| matches!(c, launcher_testkit::PlatformCall::PlayVideo { .. }))
}

/// In every theme: a card stopped part way shows how far, Enter opens its Media Hub, which
/// offers to resume it or play it from the start and resumes it in the window, the
/// player's keys reach the player, and Escape closes it. The card's menu plays it from the start.
#[test]
fn the_video_player_works_with_the_keys_in_every_theme() {
    use crate::common::{composed, id};
    use crate::media::{Shelf, plugin, source};
    use launcher_core::Area;
    use launcher_testkit::{PlatformCall, ThemeDriver};
    use launcher_ui_host::PlayerTrack;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let home = tempfile::tempdir().unwrap();
        let apple = folder(home.path()).join("Apple");
        let mut card = long("Apple", "apple.mp4");
        card["position"] = json!(150.0);
        put(&apple, card);
        let dir = home.path().to_path_buf();
        // Not the first run: the boot screen is gone, so the mouse reaches the player.
        let mut host = composed(|h| h.home(&dir).plugin(plugin(Shelf::with(vec![source("cats", &[(1, 3)])]))));
        host.ui.set_can_play_in_window(true);
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| core.view().media.library_loaded);
        // The games are read too: the boot screen goes, and the mouse reaches the screens.
        host.dispatch(launcher_core::Command::Library(launcher_core::LibraryCmd::Refresh));
        host.settle();
        host.press_first("tray");
        // The Media item opens the Media Library.
        host.press("tray-item", "media");
        assert_eq!(host.value("library-card-progress"), "2:30", "{theme}");
        assert_eq!(host.value("library-card-resume"), "2:30", "{theme}");

        // ✕ opens the video's Media Hub, where the player chooses: resume, or play from the start.
        host.navigate(Key::Return);
        assert!(plays_none(&host), "{theme}: nothing plays before the choice");
        assert_eq!(host.value("media-hub:play"), "Resume from 2:30", "{theme}");
        assert_eq!(host.value("media-hub:start"), "Play from the start", "{theme}");
        host.navigate(Key::Escape);
        assert_eq!(host.count("media-hub:play"), 0, "{theme}: Back closes the Hub");
        assert!(plays_none(&host), "{theme}");
        host.navigate(Key::Return);
        host.navigate(Key::Return);
        let file = apple.join("apple.mp4");
        let video_calls = |host: &crate::common::Composed| {
            host.platform
                .calls()
                .into_iter()
                .filter(|c| {
                    !matches!(c, PlatformCall::Announce(_) | PlatformCall::ClaimWindow | PlatformCall::PlaySound(_))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(video_calls(&host), [PlatformCall::PlayVideo { path: file.clone(), start: 150.0 }], "{theme}");
        assert_eq!(host.value("video-title"), "Apple", "{theme}");
        host.settle();
        assert_eq!(
            host.count("media-hub:play"),
            0,
            "{theme}: the player covers the window, the Hub under it is hidden"
        );

        for key in [Key::Return, Key::RightArrow, Key::Tab, Key::Backtab, Key::UpArrow] {
            host.navigate(key);
        }
        host.type_text("a/");
        // Paused at 2:00 of 10:00: a click in the middle of the bar goes to 5:00.
        host.platform.set_player(Some(launcher_ui_host::PlayerPoll::Playing(launcher_ui_host::PlayerStatus {
            position: 120.0,
            duration: 600.0,
            ..launcher_ui_host::PlayerStatus::default()
        })));
        host.on_tick();
        host.settle();
        host.click("video-seek");
        let Some(PlatformCall::SeekPlayer(by)) = video_calls(&host).last().cloned() else {
            panic!("{theme}: the click on the bar didn't seek")
        };
        assert!((by - 180.0).abs() < 0.01, "{theme}: 3 minutes on, to 5:00: {by}");
        host.navigate(Key::Escape);
        let mut calls = video_calls(&host);
        // The bar's seek, checked above: the pixel's place isn't exact.
        calls.retain(|c| !matches!(c, PlatformCall::SeekPlayer(s) if (s - 180.0).abs() < 0.01));
        assert_eq!(
            calls[1..],
            [
                PlatformCall::PausePlayer,
                PlatformCall::SeekPlayer(10.0),
                PlatformCall::SeekPlayer(60.0),
                PlatformCall::SeekPlayer(-60.0),
                PlatformCall::AddVolume(5.0),
                PlatformCall::NextTrack(PlayerTrack::Audio),
                PlatformCall::NextTrack(PlayerTrack::Subtitles),
                PlatformCall::ClosePlayer,
            ],
            "{theme}"
        );
        assert_eq!(host.count("video-title"), 0, "{theme}: the player closed");
        assert_eq!(
            host.core().view().screen,
            launcher_ui_api::ScreenId::MediaHub,
            "{theme}: on the Hub it played from"
        );
        assert_eq!(host.count("media-hub:play"), 1, "{theme}: the Hub shows again");

        host.navigate(Key::Menu);
        host.press_first("library-menu:start");
        assert_eq!(
            video_calls(&host).last(),
            Some(&PlatformCall::PlayVideo { path: file.clone(), start: 0.0 }),
            "{theme}"
        );
    }
}
