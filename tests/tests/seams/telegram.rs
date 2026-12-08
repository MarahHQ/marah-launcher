//! Seam 1, core app API: the Telegram Channels plugin reads the public channels the player set,
//! back to each channel's start, follows the links to other channels' posts, and finds a
//! video's file for a download. Every page is served by the fake network, from pages saved off
//! Telegram (`plugins/services/telegram-channels/fixtures/`).

use crate::common::*;
use launcher_api::{ConfigScope, VideoSource};
use launcher_core::{Command, CoreError};
use launcher_testkit::{FakeHost, TestCore};
use telegram_channels::page::{channel_url, post_url};

const PAGE: &str = include_str!("../../../plugins/services/telegram-channels/fixtures/channel-page.html");
const BEFORE: &str = include_str!("../../../plugins/services/telegram-channels/fixtures/channel-page-before.html");
const POST: &str = include_str!("../../../plugins/services/telegram-channels/fixtures/post-embed.html");
const NO_VIDEO: &str = include_str!("../../../plugins/services/telegram-channels/fixtures/post-embed-no-video.html");
/// The channel's start: the page before its oldest posts, with no post and no page before it.
const START: &str = "<html><body><section class=\"tgme_channel_history\"></section></body></html>";

const TICK: std::time::Duration = std::time::Duration::from_millis(10);

fn plugin() -> launcher_api::PluginId {
    id("telegram-channels")
}

async fn boot() -> TestCore {
    art_knows_nothing(FakeHost::new())
        .built_in(launcher_api::PluginBox::code(telegram_channels::TelegramChannels::default()))
        .boot_core()
        .await
}

/// The `telegram` channel of the saved pages: two pages, then its start.
fn serve_telegram(t: &TestCore) {
    t.http.serve(&channel_url("telegram", None), PAGE);
    t.http.serve(&channel_url("telegram", Some(441)), BEFORE);
    t.http.serve(&channel_url("telegram", Some(420)), START);
}

async fn set(t: &TestCore, value: serde_json::Value) -> Result<(), CoreError> {
    t.core.dispatch(Command::SetConfig { plugin: plugin(), scope: ConfigScope::Emulator, value }).await.map(|_| ())
}

async fn sources(t: &TestCore) -> Vec<VideoSource> {
    let provided = t.core.kernel().provided(&plugin()).await.unwrap();
    provided.videos.unwrap().sources().await.unwrap()
}

/// The sources once `done` says so, or after two seconds of the clock.
async fn sources_when(t: &TestCore, done: impl Fn(&[VideoSource]) -> bool) -> Vec<VideoSource> {
    for _ in 0..200 {
        let now = sources(t).await;
        if done(&now) {
            return now;
        }
        t.clock.advance(TICK).await;
    }
    sources(t).await
}

fn ids(source: &VideoSource) -> Vec<&str> {
    source.videos.iter().map(|v| v.id.as_str()).collect()
}

#[tokio::test]
async fn a_channel_s_videos_are_read_back_to_its_start_newest_first() {
    let t = boot().await;
    serve_telegram(&t);
    t.http.serve(&post_url("durov", 462), NO_VIDEO);
    // The channel it links to is read too, a source of its own: here one with no post.
    t.http.serve(&channel_url("durov", None), START);
    set(&t, serde_json::json!({ "channels": ["@Telegram"] })).await.unwrap();

    let read = sources_when(&t, |s| s.first().is_some_and(|s| s.updated.is_some())).await;
    let [telegram] = read.as_slice() else { panic!("one source: {read:?}") };
    assert_eq!(telegram.id, "telegram");
    assert_eq!(telegram.title, "Telegram News");
    assert_eq!(telegram.problem, None);
    assert_eq!(ids(telegram), ["telegram/459", "telegram/442", "telegram/441", "telegram/423", "telegram/421"]);
    assert!(telegram.videos.iter().all(|v| v.downloadable && v.via.is_empty() && v.thumbnail.is_some()));
    // Once the channel it links to is read too.
    sources_when(&t, |_| t.http.sent().contains(&channel_url("durov", None))).await;
    assert!(t.http.unserved().is_empty(), "asked for pages it wasn't given: {:?}", t.http.unserved());
}

#[tokio::test]
async fn a_linked_post_s_channel_is_read_in_full_and_its_videos_show_under_it_not_twice() {
    let t = boot().await;
    let page = "<div class=\"tgme_channel_info_header_title\"><span dir=\"auto\">Mine</span></div>\
        <div class=\"tgme_widget_message\" data-post=\"mychannel/3\"><div class=\"tgme_widget_message_text js-message_text\" \
        dir=\"auto\">Watch <a href=\"https://t.me/otherchan/5\">this</a></div></div>";
    let linked = "<div class=\"tgme_widget_message\" data-post=\"otherchan/5\">\
        <a class=\"tgme_widget_message_video_player js-message_video_player\" href=\"https://t.me/otherchan/5\">\
        <i class=\"tgme_widget_message_video_thumb\" style=\"background-image:url('https://cdn4.telesco.pe/file/t.jpg')\"></i>\
        <video src=\"https://cdn4.telesco.pe/file/v.mp4?token=x\"></video>\
        <time class=\"message_video_duration js-message_video_duration\">1:00</time></a>\
        <div class=\"tgme_widget_message_text js-message_text\" dir=\"auto\">Linked clip</div>\
        <a class=\"tgme_widget_message_date\" href=\"https://t.me/otherchan/5\"><time datetime=\"2026-01-01T00:00:00+00:00\">0</time></a></div>";
    t.http.serve(&channel_url("mychannel", None), page);
    t.http.serve(&post_url("otherchan", 5), linked);
    set(&t, serde_json::json!({ "channels": ["mychannel"] })).await.unwrap();

    // While its channel can't be read, the linked post shows under the channel that links to it.
    let unread = channel_url("otherchan", None);
    sources_when(&t, |_| t.http.sent().contains(&unread)).await;
    let read = sources_when(&t, |s| s.first().is_some_and(|s| !s.videos.is_empty())).await;
    assert_eq!(read.len(), 1, "no source for a channel that can't be read: {read:?}");
    let video = &read[0].videos[0];
    assert_eq!(
        (video.id.as_str(), video.source.as_str(), video.via.as_str()),
        ("otherchan/5", "mychannel", "otherchan")
    );
    assert_eq!(video.title, "Linked clip");
    assert_eq!(video.seconds, Some(60));

    // Once its channel is read in full, at the next try: a source of its own, and the video
    // shows there only.
    t.http.serve(&unread, linked);
    t.http.serve(&channel_url("otherchan", Some(5)), START);
    t.clock.advance(std::time::Duration::from_secs(telegram_channels::FRESH)).await;
    let read = sources_when(&t, |s| s.len() == 2).await;
    let [mine, other] = read.as_slice() else { panic!("two sources: {read:?}") };
    assert_eq!(mine.id, "mychannel");
    assert!(mine.videos.is_empty(), "not twice: {:?}", mine.videos);
    assert_eq!(other.id, "otherchan");
    assert_eq!(ids(other), ["otherchan/5"]);
    assert_eq!((other.videos[0].source.as_str(), other.videos[0].via.as_str()), ("otherchan", ""));
    let asked = t.http.sent().iter().filter(|u| **u == post_url("otherchan", 5)).count();
    assert_eq!(asked, 1, "the linked post is read once");

    // Off, the linked channel and its videos are left out.
    set(&t, serde_json::json!({ "channels": ["mychannel"], "follow_links": false })).await.unwrap();
    let read = sources(&t).await;
    let [mine] = read.as_slice() else { panic!("one source: {read:?}") };
    assert!(mine.videos.is_empty());
}

#[tokio::test]
async fn with_follow_links_off_no_linked_post_is_read() {
    let t = boot().await;
    serve_telegram(&t);
    set(&t, serde_json::json!({ "channels": ["telegram"], "follow_links": false })).await.unwrap();
    sources_when(&t, |s| s.first().is_some_and(|s| s.updated.is_some())).await;
    assert!(!t.http.sent().iter().any(|u| u.contains("durov")), "{:?}", t.http.sent());
}

#[tokio::test]
async fn a_video_s_file_is_found_again_on_its_post_s_page_with_its_size() {
    let t = boot().await;
    t.http.serve(&post_url("telegram", 441), POST);
    let file_url = telegram_channels::page::parse(POST).posts[0].videos[0].file.clone().unwrap();
    t.http.serve(&file_url, vec![7u8; 1000]);

    let provided = t.core.kernel().provided(&plugin()).await.unwrap();
    let file = provided.videos.unwrap().file("telegram/441").await.unwrap();
    assert_eq!(file.url, file_url);
    assert_eq!(file.size, Some(1000));
    assert_eq!(file.extension, "mp4");
}

#[tokio::test]
async fn a_channel_that_can_t_be_read_says_why_and_waits_before_it_tries_again() {
    let t = boot().await;
    set(&t, serde_json::json!({ "channels": ["nochannel"] })).await.unwrap();
    let read = sources_when(&t, |s| s.first().is_some_and(|s| s.problem.is_some())).await;
    assert!(read[0].problem.as_deref().is_some_and(|p| p.contains("HTTP 404")), "{read:?}");

    let asked = || t.http.sent().iter().filter(|u| u.contains("nochannel")).count();
    let before = asked();
    for _ in 0..50 {
        sources(&t).await;
        t.clock.advance(std::time::Duration::from_secs(1)).await;
    }
    assert_eq!(asked(), before, "no new try before {} s", telegram_channels::RETRY);
}

#[tokio::test]
async fn a_name_typed_after_the_channel_is_its_title_even_when_its_read_fails() {
    let t = boot().await;
    serve_telegram(&t);
    t.http.serve(&post_url("durov", 462), NO_VIDEO);
    set(&t, serde_json::json!({ "channels": ["@Telegram  My news ", "nochannel Disney Misr", "t.me/durov"] }))
        .await
        .unwrap();
    let read = sources_when(&t, |s| s.len() == 3 && s.iter().all(|s| s.updated.is_some() || s.problem.is_some())).await;
    let titles: Vec<(&str, &str)> = read.iter().map(|s| (s.id.as_str(), s.title.as_str())).collect();
    assert_eq!(titles[..2], [("telegram", "My news"), ("nochannel", "Disney Misr")]);
    assert_eq!(read[2].id, "durov", "a channel with no name typed keeps Telegram's");
    assert!(read[1].problem.is_some());

    // The channel is what counts: the same one under another name is the same channel.
    let error = set(&t, serde_json::json!({ "channels": ["telegram", "@Telegram News"] })).await.unwrap_err();
    assert!(error.to_string().contains("in the list already"), "{error}");
}

#[tokio::test]
async fn signed_out_a_private_link_is_refused_and_a_channel_twice_always_is() {
    let t = boot().await;
    let error = set(&t, serde_json::json!({ "channels": ["https://t.me/+AbCdEfGh123"] })).await.unwrap_err();
    assert!(error.to_string().contains("sign in to Telegram to read a private channel"), "{error}");
    let error = set(&t, serde_json::json!({ "channels": ["telegram", "@Telegram"] })).await.unwrap_err();
    assert!(error.to_string().contains("in the list already"), "{error}");
}

/// The plugin page's Channels field: a list, as chips.
async fn channels_field(t: &TestCore) -> launcher_ui_api::FieldVm {
    t.core.dispatch(Command::Navigate(launcher_core::Route::Plugin(plugin()))).await.unwrap();
    let page = t.core.view().plugin_page.expect("the plugin's page");
    page.panels.iter().flat_map(|p| p.fields.iter()).find(|f| f.key == "channels").expect("a Channels field").clone()
}

fn item(command: &str, value: serde_json::Value) -> Command {
    let mut args =
        serde_json::json!({ "plugin": "telegram-channels", "scope": { "type": "emulator" }, "key": "channels" });
    args.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
    serde_json::from_value(serde_json::json!({ command: args })).unwrap()
}

#[tokio::test]
async fn a_channel_is_added_with_its_name_to_settings_that_have_no_channels_key() {
    let t = boot().await;
    // As a player's settings are once the last channel was taken out.
    set(&t, serde_json::json!({ "follow_links": true })).await.unwrap();
    t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": "@disney_misr Disney Misr" }))).await.unwrap();
    assert_eq!(channels_field(&t).await.items, ["@disney_misr Disney Misr"]);

    // A channel refused says why where the player sees it, not only to the caller.
    let refused = t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": "t.me/+AbCdEfGh123" }))).await;
    assert!(refused.is_err());
    let notices = t.core.view().notices;
    assert!(notices.iter().any(|n| n.starts_with("Not saved: ") && n.contains("sign in to Telegram")), "{notices:?}");
}

#[tokio::test]
async fn channels_are_a_list_field_that_takes_one_channel_at_a_time() {
    let t = boot().await;
    let field = channels_field(&t).await;
    assert_eq!(field.kind, launcher_ui_api::FieldKind::List);
    assert!(field.items.is_empty());

    t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": "@telegram" }))).await.unwrap();
    t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": " t.me/durov " }))).await.unwrap();
    assert_eq!(channels_field(&t).await.items, ["@telegram", "t.me/durov"], "kept as typed, trimmed");

    let twice = t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": "Telegram" }))).await.unwrap_err();
    assert!(twice.to_string().contains("in the list already"), "{twice}");
    let empty = t.core.dispatch(item("AddConfigItem", serde_json::json!({ "value": "  " }))).await.unwrap_err();
    assert!(empty.to_string().contains("type something"), "{empty}");

    t.core.dispatch(item("RemoveConfigItem", serde_json::json!({ "index": 0 }))).await.unwrap();
    assert_eq!(channels_field(&t).await.items, ["t.me/durov"]);
    assert!(t.core.dispatch(item("RemoveConfigItem", serde_json::json!({ "index": 5 }))).await.is_err());
}

/// The Media Catalog's badge of the plugin's Refresh (`media.action`), as the core shows it.
fn media_status(core: &launcher_core::Core) -> (String, launcher_api::Tone) {
    let status = core.view().media.media_status;
    status.first().map(|s| (s.text.clone(), s.tone)).unwrap_or_default()
}

/// Refresh reads every channel now, a fresh one too, and the one it links to. A channel read
/// to its start takes only its newest page. The badge says how far the reads got, then when a
/// channel was last read.
#[tokio::test]
async fn refresh_reads_every_channel_now_and_the_media_catalog_says_how_far_it_got() {
    use launcher_core::Area;
    let t = boot().await;
    serve_telegram(&t);
    t.http.serve(&post_url("durov", 462), NO_VIDEO);
    t.http.serve(&channel_url("durov", None), START);
    set(&t, serde_json::json!({ "channels": ["@Telegram"] })).await.unwrap();
    sources_when(&t, |_| t.http.sent().contains(&channel_url("durov", None))).await;
    t.until(Area::Media, |core| media_status(core).0.starts_with("Updated ")).await;
    let view = t.core.view();
    let [button] = view.media.media_actions.as_slice() else { panic!("{:?}", view.media.media_actions) };
    assert_eq!((button.text.as_str(), button.label.as_str()), ("Refresh", "telegram-channels:media-refresh"));
    let (updated, tone) = media_status(&t.core);
    assert!(updated.ends_with(" UTC"), "{updated}");
    assert_eq!(tone, launcher_api::Tone::Neutral);
    let asked = |url: &str| t.http.sent().iter().filter(|u| *u == url).count();
    let newest = channel_url("telegram", None);
    assert_eq!(asked(&newest), 1);

    // The channel's copy is fresh: Refresh reads it all the same.
    let gate = t.http.hold_next(&newest);
    let refresh = Command::RunAction {
        plugin: plugin(),
        action: telegram_channels::REFRESH.into(),
        game: None,
        args: serde_json::Value::Null,
    };
    t.core.dispatch(refresh).await.unwrap();
    t.until(Area::Media, |core| media_status(core) == ("Reading channel 1 of 2…".into(), launcher_api::Tone::Info))
        .await;
    gate.release();
    t.until(Area::Media, |core| media_status(core).0.starts_with("Updated ")).await;
    assert_eq!(asked(&newest), 2, "read again");
    assert_eq!(asked(&channel_url("durov", None)), 2, "the linked channel too");
    assert_eq!(asked(&channel_url("telegram", Some(441))), 1, "a channel read to its start: its newest page only");
}
