//! Seams 1 and 3: a videos plugin's buttons on the Media Catalog (`media.action`), as the
//! Game Catalog has its catalog plugin's Refresh. The first button shows at the far end of the
//! bar, the keys reach it, and Enter runs its action. Its badge shows in the bar. The core asks
//! for them again after the action, and when the plugin says they changed, without reading the
//! videos again.

use std::sync::{Arc, Mutex, OnceLock};

use launcher_api::{
    ActionStyle, Order, PluginContext, PluginResult, SlotContent, SlotId, SlotItem, SlotRequest, Slots, Tone,
};
use launcher_core::{Area, Command, Route};
use launcher_testkit::{FakeHost, StubPlugin};
use serde_json::Value;

use crate::media::{Shelf, source};

/// A videos plugin's Refresh: what its badge says, and the actions it ran.
#[derive(Default)]
struct Refresher {
    ctx: OnceLock<PluginContext>,
    status: Mutex<String>,
    ran: Mutex<Vec<String>>,
}

impl Refresher {
    fn saying(status: &str) -> Arc<Self> {
        Arc::new(Self { status: Mutex::new(status.into()), ..Self::default() })
    }

    /// The badge says `status`, and the plugin tells the core its buttons changed.
    fn say(&self, status: &str) {
        *self.status.lock().unwrap() = status.into();
        let ctx = self.ctx.get().expect("the plugin started");
        ctx.events().publish(launcher_api::SLOTS_CHANGED, Value::Null).unwrap();
    }

    fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }
}

#[launcher_api::async_trait]
impl Slots for Refresher {
    async fn items(&self, request: &SlotRequest) -> PluginResult<Vec<SlotItem>> {
        if request.slot != SlotId::MediaAction {
            return Ok(Vec::new());
        }
        let button = SlotContent::Action {
            label: "Refresh".into(),
            action: "refresh".into(),
            args: Value::Null,
            style: ActionStyle::Secondary,
            icon: None,
        };
        let label = self.status.lock().unwrap().clone();
        let badge = SlotContent::Badge { label, short: String::new(), tone: Tone::Info, icon: None };
        Ok(vec![
            SlotItem { id: "refresh".into(), order: Order::default(), content: button },
            SlotItem { id: "state".into(), order: Order::default(), content: badge },
        ])
    }

    async fn run_action(&self, action: &str, _game: Option<&str>, _args: &Value) -> PluginResult<()> {
        self.ran.lock().unwrap().push(action.into());
        *self.status.lock().unwrap() = "Reading…".into();
        Ok(())
    }
}

fn plugin(shelf: Arc<Shelf>, refresher: Arc<Refresher>) -> StubPlugin {
    StubPlugin::from_toml(
        "id = \"shelf\"\nkind = \"service\"\nname = \"Shelf\"\nversion = \"1.0.0\"\nhost_api = \"^0.9\"\n\
         capabilities = [\"videos\", \"slots\"]",
    )
    .provides(move |ctx| {
        let _ = refresher.ctx.set(ctx);
        Ok(launcher_api::Provided { videos: Some(shelf.clone()), slots: Some(refresher.clone()), ..Default::default() })
    })
}

fn refresh() -> Command {
    Command::RunAction { plugin: "shelf".parse().unwrap(), action: "refresh".into(), game: None, args: Value::Null }
}

#[tokio::test]
async fn a_videos_plugin_s_refresh_and_its_badge_show_on_the_media_catalog_and_run_its_action() {
    let shelf = Shelf::with(vec![source("cats", &[(1, 3)])]);
    let refresher = Refresher::saying("Updated today");
    let t = FakeHost::new().plugin(plugin(shelf.clone(), refresher.clone())).boot_core().await;
    t.until(Area::Media, |core| !core.view().media.media_actions.is_empty()).await;
    let media = t.core.view().media;
    let [button] = media.media_actions.as_slice() else { panic!("one button: {:?}", media.media_actions) };
    assert_eq!(
        (button.text.as_str(), button.label.as_str(), button.action.as_deref()),
        ("Refresh", "shelf:refresh", Some("refresh"))
    );
    let [status] = media.media_status.as_slice() else { panic!("one badge: {:?}", media.media_status) };
    assert_eq!((status.text.as_str(), status.tone), ("Updated today", Tone::Info));

    t.core.dispatch(refresh()).await.unwrap();
    assert_eq!(refresher.ran(), ["refresh"]);
    // The plugin published nothing: the core asks again after the action.
    assert_eq!(t.core.view().media.media_status[0].text, "Reading…", "asked again after its action");

    // The plugin says its buttons changed: the core asks for them again, not for the videos.
    let listed = shelf.listed();
    refresher.say("Reading channel 2 of 3…");
    t.until(Area::Media, |core| core.view().media.media_status[0].text == "Reading channel 2 of 3…").await;
    assert_eq!(shelf.listed(), listed, "the videos are not read again");
}

/// In every theme: the Media Catalog's bar ends with the plugin's Refresh, after the title,
/// and its badge shows in the bar. Right along the bar reaches Refresh last, past the
/// qualities' button where the theme has one, and Enter runs it.
#[test]
fn the_keys_reach_refresh_at_the_end_of_the_media_catalog_s_bar_and_enter_runs_it_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut cats = source("cats", &[(1, 3), (2, 5)]);
        // Two qualities: the default theme's bar has the qualities' button before Refresh, and
        // the classic theme a row of quality chips under the bar.
        (cats.videos[0].width, cats.videos[0].height) = (Some(1920), Some(1080));
        (cats.videos[1].width, cats.videos[1].height) = (Some(1280), Some(720));
        let refresher = Refresher::saying("Updated today");
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(vec![cats]), refresher.clone())));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| !core.view().media.media_actions.is_empty());
        host.settle();
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();
        assert_eq!(host.value("shelf:state"), "Updated today", "{theme}");
        let button = host.first("shelf:refresh");
        let title = host.first("media-catalog-title");
        assert!(
            button.absolute_position().x > title.absolute_position().x + title.size().width,
            "{theme}: Refresh is after the title"
        );

        // On the cards, then up to the bar: the classic theme has its quality chips between.
        host.navigate(Key::RightArrow);
        host.navigate(Key::UpArrow);
        if theme == theme_classic::ID {
            host.navigate(Key::UpArrow);
        }
        for _ in 0..6 {
            host.navigate(Key::RightArrow);
        }
        host.navigate(Key::Return);
        host.until(Area::Media, |_| !refresher.ran().is_empty());
        assert_eq!(refresher.ran(), ["refresh"], "{theme}");
        host.settle();
        assert_eq!(host.value("shelf:state"), "Reading…", "{theme}");
    }
}

/// In every theme, right to left: the bar is mirrored, so Refresh is at its left end, after the
/// title as it reads, and Left along the bar reaches it last.
#[test]
fn refresh_ends_the_media_catalog_s_bar_right_to_left_in_every_theme() {
    use crate::common::{composed_first_run, id};
    use launcher_testkit::ThemeDriver;
    use slint::platform::Key;
    for theme in [theme_classic::ID, theme_default::ID] {
        let mut cats = source("cats", &[(1, 3), (2, 5)]);
        (cats.videos[0].width, cats.videos[0].height) = (Some(1920), Some(1080));
        (cats.videos[1].width, cats.videos[1].height) = (Some(1280), Some(720));
        let refresher = Refresher::saying("Updated today");
        let mut host = composed_first_run(|h| h.plugin(plugin(Shelf::with(vec![cats]), refresher.clone())));
        host.ui.start_with(Some(id(theme))).unwrap();
        host.dispatch(Command::SetThemeOption { key: "direction".into(), value: "rtl".into() });
        host.resize(1600.0, 900.0);
        host.until(Area::Media, |core| !core.view().media.media_actions.is_empty());
        host.settle();
        host.dispatch(Command::Navigate(Route::MediaCatalog));
        host.settle();
        let button = host.first("shelf:refresh");
        let title = host.first("media-catalog-title");
        assert!(
            button.absolute_position().x + button.size().width < title.absolute_position().x,
            "{theme}: Refresh is left of the title"
        );

        host.navigate(Key::LeftArrow);
        host.navigate(Key::UpArrow);
        if theme == theme_classic::ID {
            host.navigate(Key::UpArrow);
        }
        for _ in 0..6 {
            host.navigate(Key::LeftArrow);
        }
        host.navigate(Key::Return);
        host.until(Area::Media, |_| !refresher.ran().is_empty());
        assert_eq!(refresher.ran(), ["refresh"], "{theme}");
    }
}
