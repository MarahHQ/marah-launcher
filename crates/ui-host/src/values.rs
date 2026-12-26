//! One converter from `serde` data to Slint values: how a view model becomes the theme's `Vm`.
//!
//! - A struct or a map becomes a `Struct`, its field names kebab-cased (`can_go_back` is
//!   `can-go-back`). A field that is `None` is left out: Slint gives it its type's default.
//! - A list becomes a model; text, numbers and flags stay as they are; an enum's unit variant
//!   is its `serde` name.
//! - The fields [`launcher_ui_api::mark`] names take a form of their own: an image, a color, an
//!   optional part with its `has-` flag, or a long list of cards kept in place.
//! - With a [`Seen`], a top-level field whose data is the same as at the last conversion is
//!   left out: the theme already has its values.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hasher;

use launcher_ui_api::{AppView, ImageRef, mark};
use serde::Serialize;
use serde::ser::{self, Impossible};
use slint::{ModelRc, VecModel};
use slint_interpreter::{Brush, Color, SharedString, Struct, Value};

use crate::bind::{CardModels, ImageSource, cover_crop, cover_state};
use crate::{Crop, ImageSize};

/// What the converter needs besides the data: the images, and the card lists it keeps.
pub(crate) struct Values<'a> {
    pub images: &'a dyn ImageSource,
    /// The long lists of cards, and the view they come from. Without them, cards convert as
    /// any list.
    pub cards: Option<(&'a CardModels, &'a AppView)>,
    /// A card's cover loads only when this is true: a card far from the screen asks for none.
    pub want_covers: bool,
    /// The top-level fields as last converted: a field with the same data is left out.
    pub seen: Option<&'a RefCell<Seen>>,
    /// The top-level fields known to have the data they had last time: the core kept them as
    /// they were. With `seen`, they are left out without hashing their data.
    pub same: &'a [&'static str],
}

/// What the last conversion of each top-level field gave: a hash of its data, and the images it
/// asked for. While the images and the grids' windows stay as they were, a field whose data
/// hashes the same converts to the same values: it is left out, and its images are asked for
/// again, so they stay loaded and keep loading. Clear it when the images or the windows change,
/// and for a new theme instance.
#[derive(Default)]
pub(crate) struct Seen {
    fields: HashMap<String, (u64, Vec<Asked>)>,
}

impl Seen {
    pub(crate) fn clear(&mut self) {
        self.fields.clear();
    }
}

/// One image a field asked for.
struct Asked {
    image: ImageRef,
    size: ImageSize,
    crop: Crop,
    want: bool,
}

/// The images, writing down each one asked for.
struct Recording<'a> {
    images: &'a dyn ImageSource,
    asked: RefCell<Vec<Asked>>,
}

impl ImageSource for Recording<'_> {
    fn image(&self, image: &ImageRef, size: ImageSize, crop: Crop, want: bool) -> slint::Image {
        self.asked.borrow_mut().push(Asked { image: image.clone(), size, crop, want });
        self.images.image(image, size, crop, want)
    }
    fn failed(&self, image: &ImageRef, size: ImageSize, crop: Crop) -> bool {
        self.images.failed(image, size, crop)
    }
    fn near(&self, grid: &str, index: usize, start: Option<crate::images::Window>) -> bool {
        self.images.near(grid, index, start)
    }
}

/// A hash of `value`'s data, from its JSON form. `None` when
/// it has no JSON form: the field then always converts.
fn hash_of<T: Serialize + ?Sized>(value: &T) -> Option<u64> {
    // The text first, then one hash over it: the hasher fed token by token cost more than the
    // text, on a list of thousands of cards.
    thread_local! {
        static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    TEXT.with_borrow_mut(|text| {
        text.clear();
        serde_json::to_writer(&mut *text, value).ok()?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hasher.write(text);
        Some(hasher.finish())
    })
}

impl Values<'_> {
    pub(crate) fn new(images: &dyn ImageSource) -> Values<'_> {
        Values { images, cards: None, want_covers: true, seen: None, same: &[] }
    }

    /// `value` as a Slint value.
    pub(crate) fn of<T: Serialize + ?Sized>(&self, value: &T) -> Result<Value, Error> {
        Ok(value.serialize(self.at("", "", None))?.value())
    }

    /// The fields of the struct `value`, in their order, as Slint values: each a property of a
    /// global. A field left out is not there.
    pub(crate) fn fields<T: Serialize + ?Sized>(&self, value: &T) -> Result<Vec<(String, Value)>, Error> {
        match value.serialize(self.at("", "", None))? {
            Out::Fields(fields) => Ok(fields),
            _ => Err(ser::Error::custom("not a struct")),
        }
    }

    fn at<'s>(&'s self, field: &str, owner: &str, platform: Option<&str>) -> Ser<'s> {
        Ser { values: self, field: field.to_owned(), owner: owner.to_owned(), platform: platform.map(str::to_owned) }
    }

    fn image(&self, image: Option<ImageRef>, size: ImageSize, crop: Crop, want: bool) -> Value {
        Value::Image(image.map(|r| self.images.image(&r, size, crop, want)).unwrap_or_default())
    }
}

/// Why a value has no Slint form.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

/// One converted value, before its struct takes it.
enum Out {
    Value(Value),
    /// `None`: the struct leaves the field out.
    Absent,
    /// A [`mark::HAS`] field: its `has-` flag, and its value when there is one.
    Has(Option<Value>),
    /// A [`mark::COVER`] field: the image, and its `-state`.
    Cover(Value, Value),
    /// A struct's fields, in their order.
    Fields(Vec<(String, Value)>),
}

impl Out {
    fn value(self) -> Value {
        match self {
            Out::Value(value) | Out::Has(Some(value)) | Out::Cover(value, _) => value,
            Out::Fields(fields) => Value::Struct(fields.into_iter().collect::<Struct>()),
            Out::Absent | Out::Has(None) => Value::Void,
        }
    }
}

/// The serializer for one value: the field it is, the field its struct is in, and the
/// `platform` of its struct so far, which cuts a cover.
struct Ser<'s> {
    values: &'s Values<'s>,
    field: String,
    owner: String,
    platform: Option<String>,
}

/// A value inside a marked field, read back as its type.
fn read<T: serde::de::DeserializeOwned, V: Serialize + ?Sized>(value: &V) -> Result<T, Error> {
    let json = serde_json::to_value(value).map_err(ser::Error::custom)?;
    serde_json::from_value(json).map_err(ser::Error::custom)
}

fn number(n: impl Into<f64>) -> Result<Out, Error> {
    Ok(Out::Value(Value::Number(n.into())))
}

fn kebab(name: &str) -> String {
    name.replace('_', "-")
}

impl<'s> ser::Serializer for Ser<'s> {
    type Ok = Out;
    type Error = Error;
    type SerializeSeq = List<'s>;
    type SerializeTuple = List<'s>;
    type SerializeTupleStruct = List<'s>;
    type SerializeTupleVariant = Impossible<Out, Error>;
    type SerializeMap = Fields<'s>;
    type SerializeStruct = Fields<'s>;
    type SerializeStructVariant = Impossible<Out, Error>;

    fn serialize_bool(self, v: bool) -> Result<Out, Error> {
        Ok(Out::Value(Value::Bool(v)))
    }
    fn serialize_i8(self, v: i8) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_i16(self, v: i16) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_i32(self, v: i32) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_i64(self, v: i64) -> Result<Out, Error> {
        number(v as f64)
    }
    fn serialize_u8(self, v: u8) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_u16(self, v: u16) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_u32(self, v: u32) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_u64(self, v: u64) -> Result<Out, Error> {
        number(v as f64)
    }
    fn serialize_f32(self, v: f32) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_f64(self, v: f64) -> Result<Out, Error> {
        number(v)
    }
    fn serialize_char(self, v: char) -> Result<Out, Error> {
        Ok(Out::Value(Value::String(SharedString::from(v.to_string()))))
    }
    fn serialize_str(self, v: &str) -> Result<Out, Error> {
        Ok(Out::Value(Value::String(SharedString::from(v))))
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<Out, Error> {
        Err(ser::Error::custom(format!("{}: bytes have no Slint form", self.field)))
    }
    fn serialize_none(self) -> Result<Out, Error> {
        Ok(Out::Absent)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Out, Error> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<Out, Error> {
        Ok(Out::Absent)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Out, Error> {
        Ok(Out::Absent)
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<Out, Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, name: &'static str, value: &T) -> Result<Out, Error> {
        let values = self.values;
        let crop = cover_crop(self.platform.as_deref().unwrap_or_default());
        Ok(match name {
            mark::THUMB => Out::Value(values.image(read(value)?, ImageSize::Thumb, Crop::None, true)),
            mark::PICTURE => Out::Value(values.image(read(value)?, ImageSize::Full, Crop::None, true)),
            mark::COVER_PICTURE => Out::Value(values.image(read(value)?, ImageSize::Full, crop, true)),
            mark::COVER => {
                let image: Option<ImageRef> = read(value)?;
                let shown = crate::bind::cover(values.images, &image, crop, values.want_covers);
                let state = cover_state(values.images, &image, crop, &shown);
                Out::Cover(shown, state)
            }
            mark::COLOR => {
                let [a, r, g, b] = read::<u32, _>(value)?.to_be_bytes();
                Out::Value(Value::Brush(Brush::SolidColor(Color::from_argb_u8(a, r, g, b))))
            }
            mark::HAS => match value.serialize(self)? {
                Out::Absent => Out::Has(None),
                out => Out::Has(Some(out.value())),
            },
            mark::CARDS => match values.cards {
                Some((cards, view)) => Out::Value(cards.list(&self.owner, values.images, view)),
                None => value.serialize(self)?,
            },
            _ => value.serialize(self)?,
        })
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: &T,
    ) -> Result<Out, Error> {
        Err(ser::Error::custom(format!("{}: the enum variant {variant} has no Slint form", self.field)))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<List<'s>, Error> {
        Ok(List { ser: self, rows: Vec::with_capacity(len.unwrap_or_default()) })
    }
    fn serialize_tuple(self, len: usize) -> Result<List<'s>, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<List<'s>, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(ser::Error::custom(format!("{}: the enum variant {variant} has no Slint form", self.field)))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Fields<'s>, Error> {
        Ok(Fields::new(self.values, &self.field, None))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Fields<'s>, Error> {
        self.serialize_map(None)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(ser::Error::custom(format!("{}: the enum variant {variant} has no Slint form", self.field)))
    }
}

/// A list's rows, as a model.
struct List<'s> {
    ser: Ser<'s>,
    rows: Vec<Value>,
}

impl List<'_> {
    fn push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let row = value.serialize(self.ser.values.at(&self.ser.field, &self.ser.owner, None))?;
        self.rows.push(row.value());
        Ok(())
    }

    fn done(self) -> Result<Out, Error> {
        Ok(Out::Value(Value::Model(ModelRc::new(VecModel::from(self.rows)))))
    }
}

impl ser::SerializeSeq for List<'_> {
    type Ok = Out;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Out, Error> {
        self.done()
    }
}

impl ser::SerializeTuple for List<'_> {
    type Ok = Out;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Out, Error> {
        self.done()
    }
}

impl ser::SerializeTupleStruct for List<'_> {
    type Ok = Out;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Out, Error> {
        self.done()
    }
}

/// A struct's fields, or a map's entries, as a Slint struct.
struct Fields<'s> {
    values: &'s Values<'s>,
    /// The field this struct is in: it names a list of cards.
    owner: String,
    /// The struct's `platform`, once it has come.
    platform: Option<String>,
    fields: Vec<(String, Value)>,
    /// A map's key, until its value comes.
    key: Option<String>,
}

impl<'s> Fields<'s> {
    fn new(values: &'s Values<'s>, owner: &str, platform: Option<String>) -> Self {
        Fields { values, owner: owner.to_owned(), platform, fields: Vec::new(), key: None }
    }

    fn done(self) -> Result<Out, Error> {
        Ok(Out::Fields(self.fields))
    }

    fn field<T: Serialize + ?Sized>(&mut self, name: &str, value: &T) -> Result<(), Error> {
        let Some(seen) = self.values.seen else {
            let out = value.serialize(self.values.at(name, &self.owner, self.platform.as_deref()))?;
            return self.push(name, out);
        };
        // A top-level field: left out when its data is as last time, with its images asked
        // for again. A field known to be the same isn't even hashed.
        if self.values.same.contains(&name)
            && let Some((_, asked)) = seen.borrow().fields.get(name)
        {
            for a in asked {
                self.values.images.image(&a.image, a.size, a.crop, a.want);
            }
            return Ok(());
        }
        let hash = hash_of(value);
        if let Some(hash) = hash
            && let Some((last, asked)) = seen.borrow().fields.get(name)
            && *last == hash
        {
            for a in asked {
                self.values.images.image(&a.image, a.size, a.crop, a.want);
            }
            return Ok(());
        }
        let recording = Recording { images: self.values.images, asked: RefCell::default() };
        let values = Values {
            images: &recording,
            cards: self.values.cards,
            want_covers: self.values.want_covers,
            seen: None,
            same: &[],
        };
        let out = value.serialize(values.at(name, &self.owner, self.platform.as_deref()))?;
        self.push(name, out)?;
        if let Some(hash) = hash {
            seen.borrow_mut().fields.insert(name.to_owned(), (hash, recording.asked.into_inner()));
        }
        Ok(())
    }

    fn push(&mut self, name: &str, out: Out) -> Result<(), Error> {
        let name = kebab(name);
        match out {
            Out::Fields(_) => self.fields.push((name, out.value())),
            Out::Value(value) => {
                if let ("platform", Value::String(platform)) = (name.as_str(), &value) {
                    self.platform = Some(platform.to_string());
                }
                self.fields.push((name, value));
            }
            Out::Absent => {}
            Out::Has(value) => {
                self.fields.push((format!("has-{name}"), Value::Bool(value.is_some())));
                if let Some(value) = value {
                    self.fields.push((name, value));
                }
            }
            Out::Cover(image, state) => {
                self.fields.push((format!("{name}-state"), state));
                self.fields.push((name, image));
            }
        }
        Ok(())
    }
}

impl ser::SerializeStruct for Fields<'_> {
    type Ok = Out;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Result<(), Error> {
        self.field(name, value)
    }
    fn end(self) -> Result<Out, Error> {
        self.done()
    }
}

impl ser::SerializeMap for Fields<'_> {
    type Ok = Out;
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        match serde_json::to_value(key).map_err(ser::Error::custom)? {
            serde_json::Value::String(key) => self.key = Some(key),
            other => return Err(ser::Error::custom(format!("{}: the map key {other} isn't text", self.owner))),
        }
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let key = self.key.take().unwrap_or_default();
        self.field(&key, value)
    }
    fn end(self) -> Result<Out, Error> {
        self.done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Images that are never in.
    struct NoImages;

    impl ImageSource for NoImages {
        fn image(&self, _: &ImageRef, _: ImageSize, _: Crop, _: bool) -> slint_interpreter::Image {
            slint_interpreter::Image::default()
        }
        fn failed(&self, _: &ImageRef, _: ImageSize, _: Crop) -> bool {
            false
        }
        fn near(&self, _: &str, _: usize, _: Option<crate::images::Window>) -> bool {
            true
        }
    }

    fn of<T: Serialize>(value: &T) -> Value {
        Values::new(&NoImages).of(value).unwrap()
    }

    fn field<'v>(value: &'v Value, name: &str) -> &'v Value {
        let Value::Struct(fields) = value else { panic!("not a struct: {value:?}") };
        fields.get_field(name).unwrap_or_else(|| panic!("no field {name} in {value:?}"))
    }

    fn text(s: &str) -> Value {
        Value::String(s.into())
    }

    #[derive(Serialize)]
    struct Inner {
        long_name: String,
        count: u32,
    }

    #[derive(Serialize)]
    struct Outer {
        inner: Inner,
        on: bool,
        missing: Option<String>,
    }

    /// Images that are never in, counting the asks.
    #[derive(Default)]
    struct Counted(RefCell<usize>);

    impl ImageSource for Counted {
        fn image(&self, _: &ImageRef, _: ImageSize, _: Crop, _: bool) -> slint_interpreter::Image {
            *self.0.borrow_mut() += 1;
            slint_interpreter::Image::default()
        }
        fn failed(&self, _: &ImageRef, _: ImageSize, _: Crop) -> bool {
            false
        }
        fn near(&self, _: &str, _: usize, _: Option<crate::images::Window>) -> bool {
            true
        }
    }

    /// A thumbnail, as a view model marks one.
    struct Thumb(ImageRef);

    impl Serialize for Thumb {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_newtype_struct(mark::THUMB, &self.0)
        }
    }

    #[derive(Serialize)]
    struct Top {
        title: String,
        art: Thumb,
    }

    fn top(title: &str) -> Top {
        Top { title: title.into(), art: Thumb(ImageRef::TitleArt { id: "tvmaze-1".into() }) }
    }

    #[test]
    fn a_top_level_field_with_the_same_data_is_left_out_and_asks_for_its_images_again() {
        let (images, seen) = (Counted::default(), RefCell::new(Seen::default()));
        let names = |value: &Top| -> Vec<String> {
            let values = Values { images: &images, cards: None, want_covers: true, seen: Some(&seen), same: &[] };
            values.fields(value).unwrap().into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(&top("a")), ["title", "art"], "the first time, all");
        assert_eq!(*images.0.borrow(), 1);
        assert_eq!(names(&top("a")), Vec::<String>::new(), "the same data: none");
        assert_eq!(*images.0.borrow(), 2, "its image asked for again, so it stays loaded");
        assert_eq!(names(&top("b")), ["title"], "only what changed");
        seen.borrow_mut().clear();
        assert_eq!(names(&top("b")), ["title", "art"], "cleared: all again");
    }

    #[test]
    fn a_field_known_to_be_the_same_is_left_out_unhashed_once_seen() {
        let (images, seen) = (Counted::default(), RefCell::new(Seen::default()));
        let names = |value: &Top, same: &[&'static str]| -> Vec<String> {
            let values = Values { images: &images, cards: None, want_covers: true, seen: Some(&seen), same };
            values.fields(value).unwrap().into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(&top("a"), &["art"]), ["title", "art"], "never seen: it converts");
        // The art's data is the same, but a changed title shows `same` is trusted, not checked.
        let other = Top { title: "b".into(), art: Thumb(ImageRef::TitleArt { id: "tvmaze-2".into() }) };
        assert_eq!(names(&other, &["art"]), ["title"], "the art is left out as the core said");
        assert_eq!(*images.0.borrow(), 2, "its image asked for again, so it stays loaded");
        assert_eq!(names(&other, &[]), ["art"], "not said: its new data converts");
    }

    #[test]
    fn a_nested_struct_becomes_structs_with_kebab_cased_fields() {
        let value = of(&Outer { inner: Inner { long_name: "a".into(), count: 3 }, on: true, missing: None });
        assert_eq!(field(field(&value, "inner"), "long-name"), &text("a"));
        assert_eq!(field(field(&value, "inner"), "count"), &Value::Number(3.0));
        assert_eq!(field(&value, "on"), &Value::Bool(true));
        let Value::Struct(fields) = &value else { unreachable!() };
        assert!(fields.get_field("missing").is_none(), "None is left out: Slint gives the default");
    }

    #[test]
    fn a_list_becomes_a_model_of_its_rows() {
        let value = of(&vec!["a", "b"]);
        let Value::Model(rows) = value else { panic!("not a model") };
        use slint::Model;
        assert_eq!(rows.iter().collect::<Vec<_>>(), [text("a"), text("b")]);
    }

    #[test]
    fn an_enum_s_variant_is_its_serde_name() {
        assert_eq!(of(&launcher_api::Tone::Success), text("success"));
        assert_eq!(of(&launcher_ui_api::SlotKind::SettingsPanel), text("settings_panel"));
    }

    #[test]
    fn an_optional_part_comes_with_its_has_flag() {
        let some = launcher_ui_api::RunningVm {
            session: 1,
            key: "a:b".into(),
            title: "B".into(),
            cover: None,
            background: None,
            plugin: launcher_api::PluginId::new("a").unwrap(),
            emulator: String::new(),
            page: String::new(),
            state: "running".into(),
            elapsed_secs: 0,
            elapsed: "12 min".into(),
            in_front: false,
            keymap: Vec::new(),
        };
        #[derive(Serialize)]
        struct View {
            #[serde(serialize_with = "has")]
            running: Option<launcher_ui_api::RunningVm>,
        }
        fn has<S: serde::Serializer>(v: &Option<launcher_ui_api::RunningVm>, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_newtype_struct(mark::HAS, v)
        }
        let shown = of(&View { running: Some(some) });
        assert_eq!(field(&shown, "has-running"), &Value::Bool(true));
        assert_eq!(field(field(&shown, "running"), "elapsed"), &text("12 min"));
        let none = of(&View { running: None });
        assert_eq!(field(&none, "has-running"), &Value::Bool(false));
        let Value::Struct(fields) = &none else { unreachable!() };
        assert!(fields.get_field("running").is_none());
    }

    #[test]
    fn a_card_s_cover_comes_with_its_state_and_a_system_with_its_color() {
        let card = launcher_ui_api::GameCardVm {
            key: "a:b".into(),
            title: "B".into(),
            platform: "PS4".into(),
            system: launcher_ui_api::GameSystemVm { name: "PlayStation 4".into(), color: Some([0, 0x70, 0xd1]) },
            cover: None,
            badges: Vec::new(),
            release_year: None,
            rating: None,
            size_bytes: None,
            size: String::new(),
            last_played_days: None,
            last_played: String::new(),
            releases: 0,
            availability: String::new(),
            availability_text: String::new(),
            hidden: false,
            can: Default::default(),
            consoles: Vec::new(),
        };
        let value = of(&card);
        assert_eq!(field(&value, "cover-state"), &text("none"), "no cover");
        assert_eq!(field(&value, "system-name"), &text("PlayStation 4"));
        assert_eq!(
            field(&value, "system-color"),
            &Value::Brush(Brush::SolidColor(Color::from_argb_u8(255, 0, 0x70, 0xd1)))
        );
        let Value::Struct(fields) = &value else { unreachable!() };
        assert!(fields.get_field("release-year").is_none(), "absent: the theme reads 0");
    }
}
