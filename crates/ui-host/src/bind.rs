//! Turning view models, tokens and images into Slint values on the theme's globals.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use launcher_ui_api::*;
use slint::{Model, ModelRc, VecModel};
use slint_interpreter::{Brush, Color, ComponentInstance, Image, SetPropertyError, SharedString, Value};

use crate::values::{Seen, Values};

/// Images the view refers to. Unknown ones show as empty until loaded.
pub trait ImageSource {
    /// The image at `size`, with `crop` cut off, if it is in, else an empty one; queued for
    /// loading when `want`.
    fn image(&self, image: &ImageRef, size: crate::ImageSize, crop: crate::Crop, want: bool) -> Image;
    /// Whether the image at `size`, with `crop` cut off, couldn't load.
    fn failed(&self, image: &ImageRef, size: crate::ImageSize, crop: crate::Crop) -> bool;
    /// Whether card `index` of the list named `grid` is on screen or near it: near the window
    /// the theme last said for it, or near `start` until it says one (none: not near).
    fn near(&self, grid: &str, index: usize, start: Option<crate::images::Window>) -> bool;
}

/// The theme's decoded pictures for each system (`[theme.systems.<SYSTEM>]`).
pub type ThemeArt = BTreeMap<String, Art<Image>>;

/// `view` with the theme's pictures in place of each system's emulator plugin's: an
/// [`ImageRef::Theme`], which [`ThemedImages`] serves.
pub(crate) fn with_theme_art(view: &AppView, art: &ThemeArt) -> AppView {
    let mut view = view.clone();
    for emulator in &mut view.emulators.emulators {
        let Some(theme) = art.get(&emulator.system) else { continue };
        let at = |picture| ImageRef::Theme { system: emulator.system.clone(), picture };
        if theme.icon.is_some() {
            emulator.icon = Some(at(SystemPicture::Icon));
        }
        if theme.cover.is_some() {
            emulator.cover = Some(at(SystemPicture::Cover));
        }
    }
    view
}

/// The images the view refers to: the theme's own pictures from `art`, the rest from `images`.
pub(crate) struct ThemedImages<'a> {
    pub images: &'a dyn ImageSource,
    pub art: &'a ThemeArt,
}

impl ImageSource for ThemedImages<'_> {
    fn image(&self, image: &ImageRef, size: crate::ImageSize, crop: crate::Crop, want: bool) -> Image {
        match image {
            ImageRef::Theme { system, picture } => {
                self.art.get(system).and_then(|art| art.get(*picture)).cloned().unwrap_or_default()
            }
            other => self.images.image(other, size, crop, want),
        }
    }

    fn failed(&self, image: &ImageRef, size: crate::ImageSize, crop: crate::Crop) -> bool {
        !matches!(image, ImageRef::Theme { .. }) && self.images.failed(image, size, crop)
    }

    fn near(&self, grid: &str, index: usize, start: Option<crate::images::Window>) -> bool {
        self.images.near(grid, index, start)
    }
}

fn text(s: impl AsRef<str>) -> Value {
    Value::String(SharedString::from(s.as_ref()))
}

fn number(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

/// The crop of a game's cover: a PS4 cover loses the blue "PS4" band of its box art.
pub(crate) fn cover_crop(platform: &str) -> crate::Crop {
    if platform == "PS4" { crate::Crop::Ps4Band } else { crate::Crop::None }
}

/// A card's cover with `crop`; loaded only when `want`.
/// A card's cover, as its row holds it. Only a card on screen or near it (`want`) holds its
/// cover. A card far from the screen holds none, and it doesn't mark its cover used, so the
/// image cache can let that cover go: a grid scrolled through thousands of cards keeps only the
/// covers of the cards near the screen in memory.
pub(crate) fn cover(images: &dyn ImageSource, r: &Option<ImageRef>, crop: crate::Crop, want: bool) -> Value {
    if !want {
        return Value::Image(Image::default());
    }
    Value::Image(r.as_ref().map(|r| images.image(r, crate::ImageSize::Thumb, crop, true)).unwrap_or_default())
}

/// `GameCard.cover-state` for the cover `shown`: "loading", "ready" or "none".
pub(crate) fn cover_state(images: &dyn ImageSource, r: &Option<ImageRef>, crop: crate::Crop, shown: &Value) -> Value {
    let state = match r {
        None => "none",
        Some(_) if matches!(shown, Value::Image(i) if i.size().width > 0) => "ready",
        Some(r) if images.failed(r, crate::ImageSize::Thumb, crop) => "none",
        Some(_) => "loading",
    };
    text(state)
}

/// The long lists of cards (the Catalog's, the Library's, Home's), each as last shown: the card
/// data and its cover's state, and the list the theme has. A render converts only the cards
/// that changed, and changes only their rows: the rest, often thousands, stay as they are.
/// Each card still asks for its cover, so the covers it shows stay in and load.
#[derive(Default)]
pub struct CardModels(RefCell<HashMap<String, CardList>>);

#[derive(Default)]
struct CardList {
    shown: Vec<(GameCardVm, (u32, u32), Value)>,
    model: Rc<VecModel<Value>>,
}

impl CardModels {
    /// A new theme: its lists start empty.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The list `name` of `view`: `home` (Home's games), `library` or `catalog` (the grids').
    /// Each loads only the covers of the cards near those its theme shows: the window it says
    /// with `Host.grid-window` under the list's name. Until it says one: Home's selected game,
    /// and the first cards of a grid on screen; a grid not shown yet loads none. A grid keeps
    /// the window it said while another screen shows, such as a Game Hub opened from it.
    pub(crate) fn list(&self, name: &str, images: &dyn ImageSource, view: &AppView) -> Value {
        let on = |screen: ScreenId| (view.base == screen).then_some(crate::images::Window::START);
        // A grid's view holds its window of cards: row `i` is card `first + i`.
        let (games, first, start): (&[GameCardVm], usize, Option<crate::images::Window>) = match name {
            // A shell shows Home's selected game on the screens with no game list of their own.
            "home" => {
                let at = view.home.selected.unwrap_or(0);
                (&view.home.games, 0, Some(crate::images::Window { first: at, last: at }))
            }
            "library" => (&view.home.library.games, view.home.library.first, on(ScreenId::Library)),
            "catalog" => (&view.catalog.games.games, view.catalog.games.first, on(ScreenId::Catalog)),
            _ => {
                tracing::error!(list = name, "no such list of cards");
                return Value::Model(ModelRc::default());
            }
        };
        let mut lists = self.0.borrow_mut();
        let list = lists.entry(name.to_owned()).or_default();
        for (i, g) in games.iter().enumerate() {
            let want = images.near(name, first + i, start);
            let crop = cover_crop(&g.platform);
            let shown = cover(images, &g.cover, crop, want);
            // The cover's size, 0 × 0 for none: a cover made again for a window of another size
            // binds again, and the old one's pixels go.
            let loaded = match &shown {
                Value::Image(image) => (image.size().width, image.size().height),
                _ => (0, 0),
            };
            let state = cover_state(images, &g.cover, crop, &shown);
            if list.shown.get(i).is_some_and(|(old, was, old_state)| old == g && *was == loaded && *old_state == state)
            {
                continue;
            }
            let row =
                Values { images, cards: None, want_covers: want, seen: None, same: &[] }.of(g).unwrap_or_else(|e| {
                    tracing::error!(card = %g.key, error = %e, "a card has no Slint form");
                    Value::Void
                });
            if i < list.model.row_count() {
                list.model.set_row_data(i, row);
                list.shown[i] = (g.clone(), loaded, state);
            } else {
                list.model.push(row);
                list.shown.push((g.clone(), loaded, state));
            }
        }
        while list.model.row_count() > games.len() {
            list.model.remove(list.model.row_count() - 1);
        }
        list.shown.truncate(games.len());
        Value::Model(ModelRc::from(list.model.clone()))
    }
}

/// Every `Vm` property for `view`, by name, in the order of its fields. With `seen`, only the
/// properties of the top-level fields whose data changed since the last call ([`Seen`]); those
/// in `same` are known not to have changed.
pub(crate) fn vm_values(
    view: &AppView,
    images: &dyn ImageSource,
    cards: &CardModels,
    seen: Option<&RefCell<Seen>>,
    same: &[&'static str],
) -> Result<Vec<(String, Value)>, String> {
    let values = Values { images, cards: Some((cards, view)), want_covers: true, seen, same };
    values.fields(view).map_err(|e| e.to_string())
}

/// The top-level fields of the parts of the view that `standing` says the core kept as they
/// were: the long lists, whose hashing costs the most.
pub(crate) fn same_fields(standing: launcher_core::Standing) -> Vec<&'static str> {
    let mut same = Vec::new();
    if standing.game_lists {
        same.extend(["home", "catalog"]);
    }
    if standing.media {
        same.extend(["video_cards", "library_cards"]);
    }
    same
}

/// The window, as the theme sees it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// How big everything is drawn: the player's "Size of everything", or MARAH_SCALE.
    pub size: f32,
    /// `width` over `height`; 0 before the window has a size.
    pub aspect: f32,
    pub breakpoint: String,
}

/// The `Vm` properties the host gives, not the core: the window, the input, the clock and the
/// monitors. The players' are [`PlayerVm`].
#[derive(serde::Serialize)]
pub(crate) struct HostVm<'a> {
    pub viewport: Viewport,
    pub input_mode: &'a str,
    pub clock: &'a str,
    pub can_play_trailers: bool,
    pub pad_name: &'a str,
    pub monitors: &'a [String],
    pub monitor: String,
}

/// The `Vm` properties of the trailer player and the video player. They change a few times a
/// second while one plays, so they are set on their own, with no view.
#[derive(Default, serde::Serialize)]
pub(crate) struct PlayerVm {
    pub has_trailer: bool,
    pub trailer: TrailerVm,
    pub video_status: VideoStatusVm,
}

/// The video of the Media Library the window plays, as the contract's `VideoStatus`.
#[derive(Default, serde::Serialize)]
pub(crate) struct VideoStatusVm {
    pub playing: bool,
    pub loading: bool,
    /// Seconds.
    pub position: f64,
    pub duration: f64,
    /// 0 to 100.
    pub volume: f64,
    /// The audio track's and the subtitles' names; "" for no subtitles.
    pub audio: String,
    pub subtitles: String,
    pub audio_tracks: i32,
    pub subtitle_tracks: i32,
}

/// The trailer playing, as the contract's `Trailer`.
#[derive(Default, serde::Serialize)]
pub(crate) struct TrailerVm {
    pub playing: bool,
    pub loading: bool,
    /// Seconds.
    pub position: f64,
    pub duration: f64,
}

/// Every `Vm` property the host gives, by name.
pub(crate) fn host_values(host: &HostVm, images: &dyn ImageSource) -> Result<Vec<(String, Value)>, String> {
    Values::new(images).fields(host).map_err(|e| e.to_string())
}

/// Every `Vm` property of the players, by name.
pub(crate) fn player_values(player: &PlayerVm, images: &dyn ImageSource) -> Result<Vec<(String, Value)>, String> {
    Values::new(images).fields(player).map_err(|e| e.to_string())
}

pub fn token_value(value: &TokenValue) -> Value {
    match value {
        TokenValue::Color(rgba) => {
            let [r, g, b, a] = rgba.to_be_bytes();
            Value::Brush(Brush::SolidColor(Color::from_argb_u8(a, r, g, b)))
        }
        TokenValue::Length(n) | TokenValue::Duration(n) => number(*n),
        TokenValue::Int(n) => number(*n),
        TokenValue::Text(s) => text(s),
    }
}

/// Sets one global property. A property the theme doesn't have is skipped; a value of the
/// wrong type is an error.
pub fn set(instance: &ComponentInstance, global: &str, name: &str, value: Value) -> Result<(), String> {
    // `Void` means "leave the default", for optional structs.
    if matches!(value, Value::Void) {
        return Ok(());
    }
    let value = match instance.get_global_property(global, name) {
        Ok(old) => {
            let value = reconcile(&old, value);
            if value == old {
                return Ok(());
            }
            value
        }
        Err(_) => value,
    };
    match instance.set_global_property(global, name, value) {
        Ok(()) | Err(SetPropertyError::NoSuchProperty) => Ok(()),
        Err(e) => Err(format!("{global}.{name}: {e}")),
    }
}

/// `new`, with the lists of `old` kept and changed in place. A repeater makes its rows again
/// when it gets another list, so without this every view update would restart the theme's
/// entrance animations and stop its transitions.
fn reconcile(old: &Value, new: Value) -> Value {
    reconcile_at(old, new, Within::Property)
}

/// Where a value is: a property of its own, a field of a struct property, or in a list's row.
#[derive(Clone, Copy, PartialEq)]
enum Within {
    Property,
    Struct,
    Row,
}

/// The `id` or `key` field of a list's row, when it has one.
fn row_key(row: &Value) -> Option<Value> {
    let Value::Struct(fields) = row else { return None };
    fields.get_field("id").or_else(|| fields.get_field("key")).cloned()
}

/// The `id` field of a list's row, when it has one.
fn row_id(row: &Value) -> Option<Value> {
    let Value::Struct(fields) = row else { return None };
    fields.get_field("id").cloned()
}

/// Lists are kept and changed in place, with two exceptions, because a repeater doesn't
/// always see a change made in place to a list that is not a property of its own:
/// - A list inside a list's row (a card's buttons) is kept only while it is the same.
/// - A list inside a struct (a Game Hub's releases) is replaced when its rows are other rows,
///   by their `id` or `key`. A repeater whose struct was set again since it last drew skips
///   a row changed in place, so the Game Hub of one game would show another game's releases.
fn reconcile_at(old: &Value, new: Value, within: Within) -> Value {
    // The same list (a `CardModels` list): it already has its rows.
    if let (Value::Model(a), Value::Model(b)) = (old, &new)
        && a == b
    {
        return new;
    }
    match (old, new) {
        (Value::Model(old_model), Value::Model(new_model)) if within == Within::Row => {
            let same = old_model.row_count() == new_model.row_count()
                && (0..new_model.row_count()).all(|i| old_model.row_data(i) == new_model.row_data(i));
            Value::Model(if same { old_model.clone() } else { new_model })
        }
        (Value::Model(old_model), Value::Model(new_model)) => {
            let Some(rows) = old_model.as_any().downcast_ref::<VecModel<Value>>() else {
                return Value::Model(new_model);
            };
            let count = new_model.row_count();
            let other_rows = (0..count.min(rows.row_count())).any(|i| {
                rows.row_data(i).as_ref().and_then(row_key) != new_model.row_data(i).as_ref().and_then(row_key)
            });
            if within == Within::Struct && other_rows {
                return Value::Model(new_model);
            }
            // In a list of its own, a row whose `id` is gone is removed first. The rows after it
            // then keep their place in the repeater, and their state, such as a notice's timers.
            if within == Within::Property {
                let ids: Vec<Value> =
                    (0..count).filter_map(|i| new_model.row_data(i).as_ref().and_then(row_id)).collect();
                if !ids.is_empty() {
                    for i in (0..rows.row_count()).rev() {
                        if rows.row_data(i).as_ref().and_then(row_id).is_some_and(|id| !ids.contains(&id)) {
                            rows.remove(i);
                        }
                    }
                }
            }
            for i in 0..count {
                let new_row = new_model.row_data(i).unwrap_or_default();
                match rows.row_data(i) {
                    Some(old_row) => {
                        let row = reconcile_at(&old_row, new_row, Within::Row);
                        if row != old_row {
                            rows.set_row_data(i, row);
                        }
                    }
                    None => rows.push(new_row),
                }
            }
            while rows.row_count() > count {
                rows.remove(rows.row_count() - 1);
            }
            Value::Model(old_model.clone())
        }
        (Value::Struct(old_fields), Value::Struct(new_fields)) => {
            let inner = if within == Within::Row { Within::Row } else { Within::Struct };
            Value::Struct(
                new_fields
                    .iter()
                    .map(|(name, value)| {
                        let value = match old_fields.get_field(name) {
                            Some(old) => reconcile_at(old, value.clone(), inner),
                            None => value.clone(),
                        };
                        (name.to_owned(), value)
                    })
                    .collect(),
            )
        }
        (_, new) => new,
    }
}

pub fn set_options(instance: &ComponentInstance, values: &BTreeMap<String, OptionValue>) -> Result<(), String> {
    for (name, value) in values {
        let value = match value {
            OptionValue::Choice(choice) => text(choice),
            OptionValue::Color(rgba) => token_value(&TokenValue::Color(*rgba)),
        };
        set(instance, "Options", name, value)?;
    }
    Ok(())
}

pub fn set_tokens(instance: &ComponentInstance, tokens: &BTreeMap<String, TokenValue>) -> Result<(), String> {
    for (name, value) in tokens {
        set(instance, "Tokens", name, token_value(value))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
        Value::Struct(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    fn model(values: Vec<Value>) -> Value {
        Value::Model(ModelRc::new(VecModel::from(values)))
    }

    fn releases(ids: &[&str], size: &str) -> Value {
        record([("releases", model(ids.iter().map(|id| record([("id", text(id)), ("size", text(size))])).collect()))])
    }

    fn list_of(value: &Value) -> ModelRc<Value> {
        let Value::Struct(fields) = value else { panic!("not a struct") };
        let Some(Value::Model(list)) = fields.get_field("releases") else { panic!("no releases") };
        list.clone()
    }

    #[test]
    fn a_list_in_a_struct_is_replaced_by_other_rows_and_changed_in_place_for_the_same_rows() {
        let old = releases(&["a"], "1 GB");
        let same = reconcile(&old, releases(&["a"], "2 GB"));
        assert_eq!(list_of(&same), list_of(&old), "the same rows: the list is kept");
        assert_eq!(list_of(&old).row_data(0), list_of(&releases(&["a"], "2 GB")).row_data(0), "and changed");
        let more = reconcile(&old, releases(&["a", "b"], "2 GB"));
        assert_eq!(list_of(&more), list_of(&old), "a row more: the list is kept");
        let other = reconcile(&old, releases(&["c"], "2 GB"));
        assert_ne!(list_of(&other), list_of(&old), "other rows: another list");
    }

    #[test]
    fn a_cover_is_loading_until_it_is_in_and_none_without_one_or_when_it_fails() {
        let mut images = crate::images::ImageCache::default();
        let art = |n: u32| {
            Some(ImageRef::Url { plugin: "store".parse().unwrap(), url: format!("https://art.example/{n}.png") })
        };
        let state = |images: &crate::images::ImageCache, r: &Option<ImageRef>| {
            let shown = cover(images, r, crate::Crop::None, true);
            cover_state(images, r, crate::Crop::None, &shown)
        };
        assert_eq!(state(&images, &None), text("none"));
        assert_eq!(state(&images, &art(1)), text("loading"));

        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 96, image::Rgb([200, 60, 40]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        images.insert((art(1).unwrap(), crate::ImageSize::Thumb, crate::Crop::None), Ok(png.into_inner()));
        assert_eq!(state(&images, &art(1)), text("ready"));

        images.insert((art(2).unwrap(), crate::ImageSize::Thumb, crate::Crop::None), Err("HTTP 404".into()));
        assert_eq!(state(&images, &art(2)), text("none"), "it couldn't load");
    }

    /// Covers of a list of 300 cards, each cover in memory, after a render on the screen `base`
    /// with the theme's report of `window` for the list `name`, if it made one: the width of each row's cover
    /// (0 when it holds none), and how many covers the cache keeps.
    fn covers_after(name: &str, base: ScreenId, window: Option<crate::images::Window>) -> (Vec<u32>, usize) {
        let art =
            |n: usize| ImageRef::Url { plugin: "store".parse().unwrap(), url: format!("https://art.example/{n}") };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(4, 6, image::Rgb([200, 60, 40]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        let games: Vec<GameCardVm> = (0..300)
            .map(|n| GameCardVm { key: format!("emu:{n}"), cover: Some(art(n)), ..crate::drift::card() })
            .collect();
        let mut view = crate::drift::full_view();
        view.base = base;
        match name {
            "home" => view.home.games = games,
            "catalog" => {
                view.catalog.games.games = games;
                view.catalog.games.first = 0;
            }
            _ => panic!("no list {name}"),
        }
        let mut images = crate::images::ImageCache::default();
        let crop = cover_crop(&crate::drift::card().platform);
        for n in 0..300 {
            images.insert((art(n), crate::ImageSize::Thumb, crop), Ok(png.clone()));
        }
        let cards = CardModels::default();
        if let Some(window) = window {
            images.set_window(name, window);
        }

        images.begin_render();
        let Value::Model(rows) = cards.list(name, &images, &view) else { panic!("no list") };
        images.end_render();

        let covers = (0..rows.row_count())
            .map(|row| match rows.row_data(row) {
                Some(Value::Struct(card)) => match card.get_field("cover") {
                    Some(Value::Image(image)) => image.size().width,
                    other => panic!("no cover: {other:?}"),
                },
                other => panic!("no card: {other:?}"),
            })
            .collect();
        (covers, images.loaded_count())
    }

    #[test]
    fn a_card_far_from_the_screen_lets_its_cover_go() {
        // A Catalog scrolled through 300 cards: each cover came in while its card was near.
        let (covers, kept) =
            covers_after("catalog", ScreenId::Catalog, Some(crate::images::Window { first: 270, last: 299 }));
        assert_eq!(covers[299], 4, "a card on screen shows its cover");
        assert_eq!(covers[0], 0, "a card far above the screen holds no cover");
        assert!(
            kept <= crate::ImageSize::Thumb.kept(),
            "the cache keeps {kept} covers, over its {}",
            crate::ImageSize::Thumb.kept()
        );
    }

    #[test]
    fn home_holds_only_the_covers_its_theme_shows() {
        // A library of 300 games, with Home on the 150th: the theme shows it and its neighbours.
        let (covers, kept) =
            covers_after("home", ScreenId::Home, Some(crate::images::Window { first: 148, last: 155 }));
        assert_eq!(covers[150], 4, "the selected game shows its cover");
        assert_eq!(covers[0], 0, "a game far from the selection holds no cover");
        assert_eq!(covers[299], 0, "nor does one far after it");
        assert!(
            kept <= crate::ImageSize::Thumb.kept(),
            "the cache keeps {kept} covers, over its {}",
            crate::ImageSize::Thumb.kept()
        );
    }

    #[test]
    fn a_grid_not_shown_yet_loads_no_cover() {
        // The Catalog's cards are in the view while Home shows, before the Catalog ever did.
        let (covers, _) = covers_after("catalog", ScreenId::Home, None);
        assert!(
            covers.iter().all(|&w| w == 0),
            "a Catalog off screen holds {} covers",
            covers.iter().filter(|&&w| w > 0).count()
        );
    }
}
