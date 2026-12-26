use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use image::GenericImageView;
use launcher_ui_api::ImageRef;
use slint_interpreter::{Image, Rgba8Pixel, SharedPixelBuffer};

/// How big an image is made, by where it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageSize {
    /// Cards, tiles and badges: enough to cover [`THUMB_WIDTH`] by [`THUMB_HEIGHT`], a 2:3 cover
    /// for a card on a 2x screen (see [`scale`]).
    Thumb,
    /// The Game Hub's cover, backgrounds, logos and screenshots: at most what a 1080p screen
    /// shows.
    Full,
}

pub const THUMB_WIDTH: u32 = 512;
pub const THUMB_HEIGHT: u32 = 768;
pub const MAX_WIDTH: u32 = 1920;
pub const MAX_HEIGHT: u32 = 1080;

impl ImageSize {
    pub fn limits(self) -> (u32, u32) {
        match self {
            Self::Thumb => (THUMB_WIDTH, THUMB_HEIGHT),
            Self::Full => (MAX_WIDTH, MAX_HEIGHT),
        }
    }

    /// For file names: `card` or `full`. (Before thumbnails covered the card they were
    /// `thumb`: those copies are too small, and the cache sweep deletes them.)
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Thumb => "card",
            Self::Full => "full",
        }
    }

    /// The most kept in memory; the ones used longest ago go first.
    pub(crate) fn kept(self) -> usize {
        match self {
            Self::Thumb => 90,
            Self::Full => 12,
        }
    }

    /// The most bytes of pixels kept in memory at `shown`: a full image can be a whole
    /// window, so three windows' worth. Cards get [`ImageSize::kept`] cards' boxes: a wide
    /// cover is wider than its box, so fewer of those stay.
    fn budget(self, shown: Shown) -> usize {
        let ((w, h), _) = shown.limits(self);
        let boxes = match self {
            Self::Thumb => self.kept(),
            Self::Full => 3,
        };
        boxes * w as usize * h as usize * 4
    }
}

/// How big the window shows images: its scale, in eighths of a 1080p window's, from 1 to 16,
/// for cards and for full images. Images are held in memory at this size; the copies kept on
/// disk are at [`Shown::MAX`], so a bigger window later loads them sharp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shown {
    card: u8,
    full: u8,
}

impl Shown {
    /// Twice a 1080p window's: a card on a 2x screen, and the size of the kept copies.
    pub const MAX: Shown = Shown { card: 16, full: 16 };

    /// The scale of a window `width` × `height` logical px, at the player's size of
    /// everything `size`, on a screen of scale `scale`. Cards go by its height, as the kit's
    /// `Look.k`: a window lays out at 360 px tall at the least, and a size of 0 is 1. Full
    /// images go by its width too when it is wider than 16:9, so a background still covers it.
    /// Rounded up. `None` before the window has a size.
    pub fn of(width: f32, height: f32, size: f32, scale: f32) -> Option<Shown> {
        if height <= 0.0 || scale <= 0.0 {
            return None;
        }
        let size = if size > 0.0 { size } else { 1.0 };
        let tall = height.max(360.0) / 1080.0 * size * scale;
        let wide = width / 1920.0 * size * scale;
        let eighths = |k: f32| ((k * 8.0).ceil() as u8).clamp(1, 16);
        Some(Shown { card: eighths(tall), full: eighths(tall.max(wide)) })
    }

    /// Whether an image of `size` made at `self` is made the same at `other`: cards go by the
    /// card scale alone, so a window that only gets wider loads no card again.
    fn same_for(self, other: Shown, size: ImageSize) -> bool {
        match size {
            ImageSize::Thumb => self.card == other.card,
            ImageSize::Full => self.full == other.full,
        }
    }

    /// The box `size` fills at this scale, and the most its long side takes: a full image
    /// is at most the window, a thumbnail half a [`Shown::MAX`] one at a 1080p window.
    fn limits(self, size: ImageSize) -> ((u32, u32), u32) {
        let (w, h) = size.limits();
        let part = |n: u32, k: u8, of: u32| (n * u32::from(k).min(of)).div_ceil(of);
        match size {
            ImageSize::Full => ((part(w, self.full, 8), part(h, self.full, 8)), part(MAX_WIDTH, self.full, 8)),
            ImageSize::Thumb => ((part(w, self.card, 16), part(h, self.card, 16)), part(MAX_WIDTH, self.card, 16)),
        }
    }
}

/// What is cut off an image before it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Crop {
    None,
    /// The blue "PS4" band across the top of PS4 box art, when the art has one, as the old
    /// launcher cut it.
    Ps4Band,
}

/// An image at a size, with its cut: what the cache keeps and loads.
pub type ImageKey = (ImageRef, ImageSize, Crop);

/// An image made ready off the UI thread: its pixels, and when it had to be made smaller, the
/// smaller copy as a JPEG to keep, so the next start decodes that instead.
pub struct Prepared {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub smaller: Option<Vec<u8>>,
}

/// How much `size` scales an image of `width` × `height`, at most 1. A full image fits inside a
/// 1080p screen. A thumbnail covers the card's 512 × 768: cards crop art of any shape to fill
/// them, so a wide picture is made as tall as the card, else the card would stretch a short
/// copy. Its long side stays at most a screen's width.
fn scale(size: ImageSize, shown: Shown, width: u32, height: u32) -> f64 {
    let (w, h) = (f64::from(width), f64::from(height));
    let ((max_w, max_h), long) = shown.limits(size);
    let scale = match size {
        ImageSize::Full => f64::min(f64::from(max_w) / w, f64::from(max_h) / h),
        ImageSize::Thumb => f64::max(f64::from(max_w) / w, f64::from(max_h) / h).min(f64::from(long) / w.max(h)),
    };
    scale.min(1.0)
}

/// `image` made `scale` times smaller, when `scale` is below 1: with SIMD, else with `image`'s
/// own resize for a kind of pixel `fast_image_resize` doesn't take. Transparent pixels don't
/// darken the edges they blend into.
fn shrink(image: image::DynamicImage, scale: f64) -> image::DynamicImage {
    if scale >= 1.0 {
        return image;
    }
    let (width, height) = (f64::from(image.width()), f64::from(image.height()));
    let (w, h) = (((width * scale).round() as u32).max(1), ((height * scale).round() as u32).max(1));
    let mut out = image::DynamicImage::new(w, h, image.color());
    let bilinear = fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Bilinear);
    match fast_image_resize::Resizer::new().resize(
        &image,
        &mut out,
        &fast_image_resize::ResizeOptions::new().resize_alg(bilinear),
    ) {
        Ok(()) => out,
        Err(_) => image.resize_exact(w, h, image::imageops::FilterType::Triangle),
    }
}

/// Decodes PNG, JPEG or WebP, makes it no bigger than `size` needs at `shown` ([`scale`]) and
/// cuts `crop` off. Slow for big art: call it on a worker thread. The copy to keep is the one
/// [`Shown::MAX`] needs, and is already cut: load it again with [`Crop::None`].
pub fn prepare(bytes: &[u8], size: ImageSize, crop: Crop, shown: Shown) -> Result<Prepared, String> {
    let mut decoded = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let scale_kept = scale(size, Shown::MAX, decoded.width(), decoded.height());
    let mut changed = scale_kept < 1.0;
    decoded = shrink(decoded, scale_kept);
    if crop == Crop::Ps4Band {
        let (w, h) = decoded.dimensions();
        let top = (ps4_band(&decoded) * h as f32).round() as u32;
        if top > 0 {
            decoded = decoded.crop_imm(0, top, w, h - top);
            changed = true;
        }
    }
    let mut smaller = None;
    // Art without transparency keeps well as a JPEG.
    if changed && !decoded.color().has_alpha() {
        let mut out = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
        if decoded.to_rgb8().write_with_encoder(encoder).is_ok() {
            smaller = Some(out);
        }
    }
    let scale_shown = scale(size, shown, decoded.width(), decoded.height());
    let rgba = shrink(decoded, scale_shown).to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(Prepared { pixels: SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), w, h), smaller })
}

/// Decodes on this thread, at [`Shown::MAX`]: for tests, and the theme's own small pictures.
pub fn decode(bytes: &[u8], size: ImageSize, crop: Crop) -> Result<Image, String> {
    prepare(bytes, size, crop, Shown::MAX).map(|p| Image::from_rgba8(p.pixels))
}

/// How much of the art's height, from the top, the blue "PS4" band of PS4 box art takes, and
/// a little more; 0 when there is none. The band is rows of mostly PlayStation blue with the
/// white "PS4" lettering, which end within the top fifth.
pub fn ps4_band(art: &impl GenericImageView<Pixel = image::Rgba<u8>>) -> f32 {
    let (w, h) = art.dimensions();
    // Only portrait box art has the band.
    if w < 32 || h < w {
        return 0.0;
    }
    let mut rows = 0;
    for y in 0..h / 5 {
        let (mut blue, mut white, mut n) = (0u32, 0u32, 0u32);
        for x in (0..w).step_by(2) {
            let [r, g, b, _] = art.get_pixel(x, y).0.map(i32::from);
            if b > r + 60 && b > 100 {
                blue += 1;
            } else if r > 200 && g > 200 && b > 200 {
                white += 1;
            }
            n += 1;
        }
        if blue * 2 >= n && (blue + white) * 100 >= n * 85 {
            rows = y + 1;
        } else if rows > 0 || y as f32 > h as f32 * 0.02 {
            // The band ended, or there is none at the very top.
            break;
        }
    }
    let band = rows as f32 / h as f32;
    if (0.04..=0.16).contains(&band) { band + 0.004 } else { 0.0 }
}

/// The images the last render showed and doesn't have: a load still in this set when its
/// turn comes goes on, and one that left it is dropped. Shared with the loader's threads.
#[derive(Clone, Default)]
pub struct StillWanted(Arc<Mutex<HashSet<ImageKey>>>);

impl StillWanted {
    /// A set of `keys`, as a render would leave it.
    #[cfg(test)]
    pub fn with(keys: impl IntoIterator<Item = ImageKey>) -> Self {
        Self(Arc::new(Mutex::new(keys.into_iter().collect())))
    }

    pub fn contains(&self, key: &ImageKey) -> bool {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).contains(key)
    }
}

/// A grid's cards on screen, as the theme says: `first` to `last`, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub first: usize,
    pub last: usize,
}

impl Window {
    /// Before the theme says: the first screens of a grid.
    pub const START: Window = Window { first: 0, last: 29 };

    /// On screen, or within one screen of it.
    pub fn near(&self, index: usize) -> bool {
        let screen = self.last.saturating_sub(self.first) + 1;
        index + screen >= self.first && index <= self.last + screen
    }
}

/// The bytes of `image`'s pixels: four a pixel.
fn bytes(image: &Image) -> usize {
    image.size().width as usize * image.size().height as usize * 4
}

/// Images the view models refer to. A missing one shows as empty and is queued for loading,
/// when it is wanted: a card far from the screen asks for nothing.
pub struct ImageCache {
    /// Each image in memory, and the window's size it was made for.
    loaded: HashMap<ImageKey, (Image, Shown)>,
    failed: HashSet<ImageKey>,
    /// Asked for by the render going on, in the order asked: the first are on screen.
    wanted: RefCell<Vec<ImageKey>>,
    /// Asked for, and not in yet: each at the window's size when it was asked for.
    pending: HashMap<ImageKey, Shown>,
    /// How big the window shows images; `None` before it has a size, when nothing loads.
    shown: Cell<Option<Shown>>,
    /// When each loaded image was last shown, by render.
    used: RefCell<HashMap<ImageKey, u64>>,
    frame: Cell<u64>,
    /// Counts the images that came in or failed: the views converted before show them otherwise.
    revision: u64,
    still: StillWanted,
    /// Each grid's cards on screen, by the grid's name (`library`, `catalog`). Shared with
    /// the theme's `Host.grid-window` callback.
    windows: Windows,
}

/// Each grid's cards on screen, by the grid's name.
pub type Windows = std::rc::Rc<RefCell<HashMap<String, Window>>>;

impl Default for ImageCache {
    fn default() -> Self {
        Self {
            loaded: HashMap::new(),
            failed: HashSet::new(),
            wanted: RefCell::default(),
            pending: HashMap::new(),
            shown: Cell::new(Some(Shown::MAX)),
            used: RefCell::default(),
            frame: Cell::new(0),
            revision: 0,
            still: StillWanted::default(),
            windows: Windows::default(),
        }
    }
}

impl ImageCache {
    /// How big the window shows images now: images in memory at another size load again.
    pub fn set_shown(&self, shown: Option<Shown>) {
        self.shown.set(shown);
    }

    /// How big the window shows images now: the size the images asked for load at.
    pub fn shown(&self) -> Option<Shown> {
        self.shown.get()
    }

    /// Whether `key` is in memory at the window's size now, for its [`ImageSize`].
    fn current(&self, key: &ImageKey) -> bool {
        let now = self.shown.get();
        self.loaded.get(key).is_some_and(|(_, at)| now.is_some_and(|now| at.same_for(now, key.1)))
    }

    /// Starts a render: what it asks for replaces what the last one asked for.
    pub fn begin_render(&self) {
        self.frame.set(self.frame.get() + 1);
        self.wanted.borrow_mut().clear();
    }

    /// Ends a render: lets go of the images used longest ago, past what is kept.
    pub fn end_render(&mut self) {
        let wanted: HashSet<ImageKey> = self.wanted.borrow().iter().cloned().collect();
        *self.still.0.lock().unwrap_or_else(|p| p.into_inner()) = wanted;
        let frame = self.frame.get();
        let shown = self.shown.get().unwrap_or(Shown::MAX);
        for size in [ImageSize::Thumb, ImageSize::Full] {
            let mut of_size: Vec<(u64, ImageKey, usize)> = self
                .loaded
                .iter()
                .filter(|((_, s, _), _)| *s == size)
                .map(|(k, (image, _))| (self.used.borrow().get(k).copied().unwrap_or(0), k.clone(), bytes(image)))
                .collect();
            let (mut count, mut held) = (of_size.len(), of_size.iter().map(|(_, _, b)| b).sum::<usize>());
            of_size.sort_by_key(|(at, _, _)| *at);
            for (at, key, bytes) in of_size {
                // Never what this render shows: the rest are newer still.
                if (count <= size.kept() && held <= size.budget(shown)) || at >= frame {
                    break;
                }
                self.loaded.remove(&key);
                self.used.borrow_mut().remove(&key);
                (count, held) = (count - 1, held - bytes);
            }
        }
    }

    /// The set the loader checks before it loads.
    pub fn still_wanted(&self) -> StillWanted {
        self.still.clone()
    }

    /// Where the theme's reports of the grids' windows go.
    pub fn windows(&self) -> Windows {
        self.windows.clone()
    }

    /// The theme's report of a grid's cards on screen.
    #[cfg(test)]
    pub fn set_window(&self, grid: &str, window: Window) {
        self.windows.borrow_mut().insert(grid.to_owned(), window);
    }

    /// Whether card `index` of `grid` is near the screen: near the window the theme last said
    /// for it, or near `start` until it says one (none: not near).
    pub fn near(&self, grid: &str, index: usize, start: Option<Window>) -> bool {
        self.windows.borrow().get(grid).copied().or(start).is_some_and(|w| w.near(index))
    }

    /// Images to load, once each, on-screen ones first.
    /// Images to load at [`ImageCache::shown`], once each, on-screen ones first. None before the
    /// window has a size.
    pub fn take_wanted(&mut self) -> Vec<ImageKey> {
        let Some(shown) = self.shown.get() else { return Vec::new() };
        let wanted: Vec<ImageKey> = self.wanted.borrow().clone();
        let mut seen = HashSet::new();
        let wanted: Vec<ImageKey> = wanted
            .into_iter()
            .filter(|k| !self.current(k) && !self.failed.contains(k) && !self.pending.contains_key(k))
            .filter(|k| seen.insert(k.clone()))
            .collect();
        self.pending.extend(wanted.iter().map(|k| (k.clone(), shown)));
        wanted
    }

    /// Every image the screen asked for is in at the window's size (or failed).
    pub fn settled(&self) -> bool {
        self.pending.is_empty() && self.wanted.borrow().iter().all(|k| self.current(k) || self.failed.contains(k))
    }

    /// Pixels made ready on a worker thread. `None`: the load was dropped because the image
    /// left the screen first; it may be asked for again.
    /// Pixels for a window of another size than now's are dropped: the next render asks again.
    pub fn insert_pixels(&mut self, key: ImageKey, pixels: Option<Result<SharedPixelBuffer<Rgba8Pixel>, String>>) {
        let now = self.shown.get().unwrap_or(Shown::MAX);
        let asked = self.pending.remove(&key).unwrap_or(now);
        if pixels.is_some() {
            self.revision += 1;
        }
        match pixels {
            None => {}
            Some(Ok(_)) if !asked.same_for(now, key.1) => {}
            Some(Ok(pixels)) => {
                self.loaded.insert(key, (Image::from_rgba8(pixels), now));
            }
            Some(Err(error)) => {
                tracing::warn!(?key, %error, "image not loaded");
                self.failed.insert(key);
            }
        }
    }

    /// An image's bytes, decoded on this thread: for tests.
    #[cfg(test)]
    pub fn insert(&mut self, key: ImageKey, bytes: Result<Vec<u8>, String>) {
        let (size, crop) = (key.1, key.2);
        self.pending.remove(&key);
        self.revision += 1;
        let shown = self.shown.get().unwrap_or(Shown::MAX);
        match bytes.and_then(|b| prepare(&b, size, crop, shown)) {
            Ok(prepared) => {
                self.loaded.insert(key, (Image::from_rgba8(prepared.pixels), shown));
            }
            Err(error) => {
                tracing::warn!(?key, %error, "image not loaded");
                self.failed.insert(key);
            }
        }
    }

    /// Goes up each time an image comes in or fails.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Each grid's cards on screen, as the theme last said.
    pub fn windows_now(&self) -> HashMap<String, Window> {
        self.windows.borrow().clone()
    }

    /// The images asked for that it still keeps track of: in memory, failed or loading.
    pub fn asked(&self) -> Vec<ImageKey> {
        self.loaded.keys().chain(&self.failed).chain(self.pending.keys()).cloned().collect()
    }

    /// How many images are in memory.
    pub fn loaded_count(&self) -> usize {
        self.loaded.len()
    }

    /// The bytes of the pixels of the images in memory: four a pixel.
    pub fn pixel_bytes(&self) -> usize {
        self.loaded.values().map(|(i, _)| bytes(i)).sum()
    }
}

impl crate::bind::ImageSource for ImageCache {
    fn image(&self, image: &ImageRef, size: ImageSize, crop: Crop, want: bool) -> Image {
        let key = (image.clone(), size, crop);
        match self.loaded.get(&key) {
            Some((i, at)) => {
                // Made for a window of another size: it shows until the new one is in.
                if want && Some(*at) != self.shown.get() && !self.failed.contains(&key) {
                    self.wanted.borrow_mut().push(key.clone());
                }
                self.used.borrow_mut().insert(key, self.frame.get());
                i.clone()
            }
            None => {
                if want && !self.failed.contains(&key) {
                    self.wanted.borrow_mut().push(key);
                }
                // A full image that isn't ready shows its card copy, when that is in memory: the
                // Game Hub's cover then never flashes the title card for art its card has.
                if size == ImageSize::Full {
                    let card = (image.clone(), ImageSize::Thumb, crop);
                    if let Some((i, _)) = self.loaded.get(&card) {
                        self.used.borrow_mut().insert(card, self.frame.get());
                        return i.clone();
                    }
                }
                Image::default()
            }
        }
    }

    fn failed(&self, image: &ImageRef, size: ImageSize, crop: Crop) -> bool {
        self.failed.contains(&(image.clone(), size, crop))
    }

    fn near(&self, grid: &str, index: usize, start: Option<Window>) -> bool {
        ImageCache::near(self, grid, index, start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bind::ImageSource;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, 90]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn art(n: usize) -> ImageRef {
        ImageRef::Url { plugin: "store".parse().unwrap(), url: format!("https://art.example/{n}.png") }
    }

    #[test]
    fn webp_art_decodes() {
        // Catalog plugins give WebP posters too.
        let img = image::RgbaImage::from_pixel(40, 60, image::Rgba([30, 120, 200, 255]));
        let mut webp = std::io::Cursor::new(Vec::new());
        img.write_to(&mut webp, image::ImageFormat::WebP).unwrap();
        let prepared = prepare(webp.get_ref(), ImageSize::Full, Crop::None, Shown::MAX).unwrap();
        assert_eq!((prepared.pixels.width(), prepared.pixels.height()), (40, 60));
    }

    #[test]
    fn big_art_is_made_screen_sized_once_and_kept_as_a_jpeg() {
        let big = png(3840, 2160);
        let started = std::time::Instant::now();
        let prepared = prepare(&big, ImageSize::Full, Crop::None, Shown::MAX).unwrap();
        let first = started.elapsed();
        assert_eq!((prepared.pixels.width(), prepared.pixels.height()), (1920, 1080));
        let smaller = prepared.smaller.expect("a smaller copy to keep");

        let started = std::time::Instant::now();
        let again = prepare(&smaller, ImageSize::Full, Crop::None, Shown::MAX).unwrap();
        let warm = started.elapsed();
        assert_eq!((again.pixels.width(), again.pixels.height()), (1920, 1080));
        assert!(again.smaller.is_none(), "the kept copy is already small");
        eprintln!("4K PNG: {first:?}; the kept 1080p JPEG: {warm:?}");
    }

    #[test]
    fn a_card_s_cover_is_made_card_sized() {
        let cover = png(1200, 1800);
        let started = std::time::Instant::now();
        let thumb = prepare(&cover, ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        let cold = started.elapsed();
        assert_eq!((thumb.pixels.width(), thumb.pixels.height()), (512, 768));
        let started = std::time::Instant::now();
        prepare(&thumb.smaller.expect("a card-sized copy to keep"), ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        eprintln!("1200x1800 PNG to a card: {cold:?}; the kept card-sized JPEG: {:?}", started.elapsed());
    }

    /// A wide picture as a card's cover: the card crops its sides, so it is made as tall as
    /// the card, not as wide, and stays sharp.
    #[test]
    fn a_wide_cover_is_made_as_tall_as_the_card() {
        let wide = prepare(&png(3840, 2160), ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        assert_eq!((wide.pixels.width(), wide.pixels.height()), (1365, 768));
        let kept = prepare(&wide.smaller.expect("a card-sized copy to keep"), ImageSize::Thumb, Crop::None, Shown::MAX)
            .unwrap();
        assert_eq!((kept.pixels.width(), kept.pixels.height()), (1365, 768), "the kept copy loads as it is");
        assert!(kept.smaller.is_none());
        // A panorama stays at most a screen wide.
        let panorama = prepare(&png(8000, 1000), ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        assert_eq!((panorama.pixels.width(), panorama.pixels.height()), (1920, 240));
    }

    /// The scale of a window at the player's size `size` and the screen's `scale`: by
    /// eighths of a 1080p window's, up to twice that.
    #[test]
    fn the_shown_size_follows_the_window_s_pixels() {
        let of = |width, height, size, scale| Shown::of(width, height, size, scale).map(|s| (s.card, s.full));
        assert_eq!(of(1920.0, 1080.0, 1.0, 1.0), Some((8, 8)));
        assert_eq!(of(1920.0, 1080.0, 1.0, 2.0), Some((16, 16)), "a 2x screen");
        assert_eq!(of(1280.0, 720.0, 1.0, 1.0), Some((6, 6)), "rounded up");
        assert_eq!(of(1920.0, 1080.0, 1.5, 1.0), Some((12, 12)), "the player's size of everything");
        assert_eq!(of(1920.0, 1080.0, 0.0, 1.0), Some((8, 8)), "a size of 0 is 1, as the kit reads it");
        assert_eq!(of(200.0, 200.0, 1.0, 1.0), Some((3, 3)), "a window never lays out below 360 px");
        assert_eq!(of(2560.0, 1080.0, 1.0, 1.0), Some((8, 11)), "a background covers a window wider than 16:9");
        assert_eq!(of(3840.0, 2160.0, 2.0, 2.0), Some((16, 16)), "at most twice a 1080p window's");
        assert_eq!(of(0.0, 0.0, 1.0, 1.0), None, "no window yet");
    }

    /// A card's cover is held at the size the screen shows it, and kept on disk at twice
    /// that: a bigger window or size of everything later reads the kept copy, sharp.
    #[test]
    fn a_cover_is_held_at_the_screen_s_size_and_kept_at_twice_that() {
        let at_1080 = Shown::of(1920.0, 1080.0, 1.0, 1.0).unwrap();
        let thumb = prepare(&png(1000, 1500), ImageSize::Thumb, Crop::None, at_1080).unwrap();
        assert_eq!((thumb.pixels.width(), thumb.pixels.height()), (256, 384));
        let kept = thumb.smaller.expect("a copy to keep");
        let sharp = prepare(&kept, ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        assert_eq!((sharp.pixels.width(), sharp.pixels.height()), (512, 768), "the kept copy is the 2x one");
        let started = std::time::Instant::now();
        let again = prepare(&kept, ImageSize::Thumb, Crop::None, at_1080).unwrap();
        eprintln!("the kept 512x768 JPEG to a 1080p card: {:?}", started.elapsed());
        assert_eq!((again.pixels.width(), again.pixels.height()), (256, 384));
        assert!(again.smaller.is_none(), "the kept copy stays as it is");

        // A small window holds a background at its own size.
        let at_720 = Shown::of(1280.0, 720.0, 1.0, 1.0).unwrap();
        let full = prepare(&png(3840, 2160), ImageSize::Full, Crop::None, at_720).unwrap();
        assert_eq!((full.pixels.width(), full.pixels.height()), (1440, 810));
        let kept = prepare(&full.smaller.expect("a copy to keep"), ImageSize::Full, Crop::None, Shown::MAX).unwrap();
        assert_eq!((kept.pixels.width(), kept.pixels.height()), (1920, 1080));
        // Box art as a big picture in a 1600 × 900 window: as tall as the window.
        let at_900 = Shown::of(1600.0, 900.0, 1.0, 1.0).unwrap();
        let full = prepare(&png(1000, 1500), ImageSize::Full, Crop::None, at_900).unwrap();
        assert_eq!((full.pixels.width(), full.pixels.height()), (630, 945));
        // A wide cover is as tall as the card, and at most half a screen wide.
        let wide = prepare(&png(3840, 2160), ImageSize::Thumb, Crop::None, at_1080).unwrap();
        assert_eq!((wide.pixels.width(), wide.pixels.height()), (683, 384));
    }

    /// The window changes size: what is in memory still shows, and loads again at the new
    /// size. A load for the old size that lands late is dropped.
    #[test]
    fn a_window_of_another_size_loads_its_images_again() {
        let mut cache = ImageCache::default();
        let key = (art(1), ImageSize::Thumb, Crop::None);
        let show = |cache: &mut ImageCache| {
            cache.begin_render();
            let shown = cache.image(&art(1), ImageSize::Thumb, Crop::None, true);
            cache.end_render();
            shown.size().width
        };
        let pixels = |w, h| Some(Ok(SharedPixelBuffer::<Rgba8Pixel>::new(w, h)));
        cache.set_shown(Shown::of(1920.0, 1080.0, 1.0, 1.0));
        show(&mut cache);
        assert_eq!(cache.take_wanted(), vec![key.clone()]);
        cache.insert_pixels(key.clone(), pixels(4, 6));
        assert_eq!(show(&mut cache), 4);
        assert!(cache.take_wanted().is_empty());

        cache.set_shown(Shown::of(3840.0, 2160.0, 1.0, 1.0));
        assert_eq!(show(&mut cache), 4, "the copy in memory shows while the bigger one loads");
        assert_eq!(cache.take_wanted(), vec![key.clone()]);
        // Back to the first size before that load lands: it is dropped, and the copy in
        // memory is the right size again.
        cache.set_shown(Shown::of(1920.0, 1080.0, 1.0, 1.0));
        cache.insert_pixels(key.clone(), pixels(8, 12));
        assert_eq!(show(&mut cache), 4);
        assert!(cache.take_wanted().is_empty());
    }

    /// Before the window has a size nothing loads: it would load at a size the screen doesn't
    /// show.
    #[test]
    fn no_image_loads_before_the_window_has_a_size() {
        let mut cache = ImageCache::default();
        cache.set_shown(None);
        cache.begin_render();
        cache.image(&art(1), ImageSize::Thumb, Crop::None, true);
        cache.end_render();
        assert!(cache.take_wanted().is_empty());
        assert!(!cache.settled());
        cache.set_shown(Shown::of(1920.0, 1080.0, 1.0, 1.0));
        cache.begin_render();
        cache.image(&art(1), ImageSize::Thumb, Crop::None, true);
        cache.end_render();
        assert_eq!(cache.take_wanted().len(), 1);
    }

    /// The big pictures go by their bytes: three windows' worth stay, the ones used longest
    /// ago go first, and never one this render shows.
    #[test]
    fn big_pictures_are_kept_by_their_bytes() {
        let mut cache = ImageCache::default();
        cache.set_shown(Shown::of(1920.0, 1080.0, 1.0, 1.0));
        let window = 1920 * 1080 * 4;
        let picture = |i: usize| (art(i), ImageSize::Full, Crop::None);
        for i in 0..6 {
            cache.insert_pixels(picture(i), Some(Ok(SharedPixelBuffer::new(1920, 1080))));
            cache.begin_render();
            cache.image(&art(i), ImageSize::Full, Crop::None, true);
            cache.end_render();
        }
        assert_eq!(cache.pixel_bytes(), 3 * window, "three windows' worth");
        let kept: HashSet<ImageKey> = cache.asked().into_iter().collect();
        assert_eq!(kept, (3..6).map(picture).collect(), "the last three shown");

        // A screen that shows five at once keeps all five.
        for i in 10..15 {
            cache.insert_pixels(picture(i), Some(Ok(SharedPixelBuffer::new(1920, 1080))));
        }
        cache.begin_render();
        for i in 10..15 {
            cache.image(&art(i), ImageSize::Full, Crop::None, true);
        }
        cache.end_render();
        assert_eq!(cache.pixel_bytes(), 5 * window);
    }

    /// The window gets wider and no taller: cards keep their size, so a thumbnail in memory
    /// doesn't load again, and one asked for before the change is kept when it lands. A full
    /// image does load again: a background covers the window's width too.
    #[test]
    fn a_wider_window_loads_no_thumbnail_again() {
        let mut cache = ImageCache::default();
        let thumb = (art(1), ImageSize::Thumb, Crop::None);
        let late = (art(2), ImageSize::Thumb, Crop::None);
        let full = (art(3), ImageSize::Full, Crop::None);
        let show = |cache: &mut ImageCache| {
            cache.begin_render();
            for key in [&thumb, &late, &full] {
                cache.image(&key.0, key.1, key.2, true);
            }
            cache.end_render();
        };
        let pixels = |w, h| Some(Ok(SharedPixelBuffer::<Rgba8Pixel>::new(w, h)));
        cache.set_shown(Shown::of(1920.0, 1080.0, 1.0, 1.0));
        show(&mut cache);
        assert_eq!(cache.take_wanted().len(), 3);
        cache.insert_pixels(thumb.clone(), pixels(4, 6));
        cache.insert_pixels(full.clone(), pixels(16, 9));

        cache.set_shown(Shown::of(3840.0, 1080.0, 1.0, 1.0));
        cache.insert_pixels(late.clone(), pixels(4, 6));
        show(&mut cache);
        assert_eq!(cache.take_wanted(), vec![full], "only the full image loads again");
        assert_eq!(cache.loaded_count(), 3, "the late thumbnail is kept");
    }

    /// Cards go by their bytes too: at most [`ImageSize::kept`] cards' boxes at the window's
    /// size. Big covers (here four boxes each) leave fewer in memory.
    #[test]
    fn cards_are_kept_by_their_bytes_too() {
        let mut cache = ImageCache::default();
        let shown = Shown::of(1920.0, 1080.0, 1.0, 1.0);
        cache.set_shown(shown);
        let ((w, h), _) = shown.unwrap().limits(ImageSize::Thumb);
        let card = (art(0), ImageSize::Thumb, Crop::None);
        let budget = ImageSize::Thumb.kept() * w as usize * h as usize * 4;
        for i in 0..ImageSize::Thumb.kept() {
            let key = (art(i), card.1, card.2);
            cache.insert_pixels(key, Some(Ok(SharedPixelBuffer::new(2 * w, 2 * h))));
            cache.begin_render();
            cache.image(&art(i), ImageSize::Thumb, Crop::None, true);
            cache.end_render();
        }
        assert!(cache.pixel_bytes() <= budget, "{} bytes over {budget}", cache.pixel_bytes());
        assert_eq!(cache.loaded_count(), ImageSize::Thumb.kept() / 4, "the last shown, four boxes each");
    }

    /// The bytes of the pixels in memory, four for each pixel.
    #[test]
    fn the_cache_counts_the_bytes_of_its_pixels() {
        let mut cache = ImageCache::default();
        cache.insert_pixels((art(1), ImageSize::Thumb, Crop::None), Some(Ok(SharedPixelBuffer::new(4, 6))));
        cache.insert_pixels((art(2), ImageSize::Full, Crop::None), Some(Ok(SharedPixelBuffer::new(10, 10))));
        assert_eq!(cache.pixel_bytes(), (24 + 100) * 4);
    }

    /// A logo with a transparent background, made smaller: it stays transparent, and its
    /// edge doesn't darken from the transparent black around it.
    #[test]
    fn a_transparent_picture_keeps_its_clear_edges() {
        let logo = image::RgbaImage::from_fn(800, 400, |x, _| {
            if (200..600).contains(&x) { image::Rgba([250, 250, 250, 255]) } else { image::Rgba([0, 0, 0, 0]) }
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        logo.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let at_720 = Shown::of(1280.0, 720.0, 1.0, 1.0).unwrap();
        let made = prepare(bytes.get_ref(), ImageSize::Thumb, Crop::None, at_720).unwrap();
        assert!(made.smaller.is_none(), "a transparent picture isn't kept as a JPEG");
        let (w, h) = (made.pixels.width(), made.pixels.height());
        assert!(w < 800, "made smaller: {w} × {h}");
        let pixels = made.pixels.as_slice();
        let at = |x: u32| pixels[(h / 2 * w + x) as usize];
        assert_eq!(at(0).a, 0, "clear stays clear");
        assert_eq!((at(w / 2).r, at(w / 2).a), (250, 255), "the logo stays as it is");
        // Every pixel with some of the logo is as light as the logo.
        assert!(pixels.iter().filter(|p| p.a > 0).all(|p| p.r >= 240), "an edge went dark");
    }

    /// 100 × 160 box art: 16 rows of PlayStation blue with a white "PS4", then red artwork.
    fn ps4_box_art() -> image::RgbaImage {
        let mut art = image::RgbaImage::from_pixel(100, 160, image::Rgba([180, 60, 40, 255]));
        for y in 0..16 {
            for x in 0..100 {
                let logo = (10..30).contains(&x) && (5..11).contains(&y);
                art.put_pixel(x, y, image::Rgba(if logo { [255, 255, 255, 255] } else { [10, 80, 190, 255] }));
            }
        }
        art
    }

    #[test]
    fn the_blue_band_is_found_only_on_ps4_box_art() {
        assert!((ps4_band(&ps4_box_art()) - (16.0 / 160.0 + 0.004)).abs() < 1e-4);
        // A blue sky over the whole top is not a band: it doesn't end in time.
        assert_eq!(ps4_band(&image::RgbaImage::from_pixel(100, 160, image::Rgba([20, 90, 200, 255]))), 0.0);
        // Square store art and wide logos stay as they are.
        assert_eq!(ps4_band(&image::RgbaImage::from_pixel(100, 100, image::Rgba([10, 80, 190, 255]))), 0.0);
        assert_eq!(ps4_band(&image::RgbaImage::from_pixel(160, 100, image::Rgba([10, 80, 190, 255]))), 0.0);
    }

    #[test]
    fn a_ps4_cover_loses_its_band_and_keeps_the_cut_copy() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(ps4_box_art()).to_rgb8().write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let bytes = bytes.into_inner();

        let cut = prepare(&bytes, ImageSize::Thumb, Crop::Ps4Band, Shown::MAX).unwrap();
        assert_eq!((cut.pixels.width(), cut.pixels.height()), (100, 143), "16 rows and a little more go");
        let top = &cut.pixels.as_slice()[0];
        assert_eq!((top.r, top.g, top.b), (180, 60, 40), "the artwork starts at the top");
        assert!(cut.smaller.is_some(), "the cut copy is kept, so the next start doesn't cut again");

        let whole = prepare(&bytes, ImageSize::Thumb, Crop::None, Shown::MAX).unwrap();
        assert_eq!(whole.pixels.height(), 160, "other covers stay whole");
    }

    #[test]
    fn small_art_stays_as_it_is() {
        let prepared = prepare(&png(512, 512), ImageSize::Full, Crop::None, Shown::MAX).unwrap();
        assert_eq!((prepared.pixels.width(), prepared.pixels.height()), (512, 512));
        assert!(prepared.smaller.is_none());
    }

    #[test]
    fn only_cards_near_the_screen_are_asked_for_on_screen_first() {
        let mut cache = ImageCache::default();
        cache.set_window("catalog", Window { first: 40, last: 49 });
        cache.begin_render();
        for i in 0..100 {
            cache.image(&art(i), ImageSize::Thumb, Crop::None, cache.near("catalog", i, Some(Window::START)));
        }
        cache.end_render();
        let wanted: Vec<ImageKey> = cache.take_wanted();
        assert_eq!(wanted.len(), 30, "the 10 on screen and one screen each side");
        assert_eq!(wanted[0].0, art(30));
        assert!(cache.still_wanted().contains(&(art(45), ImageSize::Thumb, Crop::None)));
        assert!(!cache.still_wanted().contains(&(art(5), ImageSize::Thumb, Crop::None)));

        // The player scrolls away: the next render wants other cards; the old ones are stale.
        cache.set_window("catalog", Window { first: 90, last: 99 });
        cache.begin_render();
        for i in 0..100 {
            cache.image(&art(i), ImageSize::Thumb, Crop::None, cache.near("catalog", i, Some(Window::START)));
        }
        cache.end_render();
        assert!(!cache.still_wanted().contains(&(art(45), ImageSize::Thumb, Crop::None)), "left the screen");
        // A dropped load can be asked for again.
        cache.insert_pixels((art(45), ImageSize::Thumb, Crop::None), None);
        cache.set_window("catalog", Window { first: 40, last: 49 });
        cache.begin_render();
        cache.image(&art(45), ImageSize::Thumb, Crop::None, cache.near("catalog", 45, Some(Window::START)));
        cache.end_render();
        assert!(cache.take_wanted().contains(&(art(45), ImageSize::Thumb, Crop::None)));
    }

    #[test]
    fn the_images_used_longest_ago_go_past_what_is_kept() {
        let mut cache = ImageCache::default();
        let pixels = || Some(Ok(SharedPixelBuffer::<Rgba8Pixel>::new(4, 6)));
        let kept = ImageSize::Thumb.kept();
        for i in 0..kept + 10 {
            cache.begin_render();
            cache.image(&art(i), ImageSize::Thumb, Crop::None, true);
            cache.end_render();
            cache.take_wanted();
            cache.insert_pixels((art(i), ImageSize::Thumb, Crop::None), pixels());
            // Shown once more, so it counts as used at this render.
            cache.begin_render();
            cache.image(&art(i), ImageSize::Thumb, Crop::None, true);
            cache.end_render();
        }
        assert_eq!(cache.loaded_count(), kept);
        cache.begin_render();
        assert_eq!(cache.image(&art(0), ImageSize::Thumb, Crop::None, false).size().width, 0, "the oldest went");
        assert_eq!(
            cache.image(&art(kept + 9), ImageSize::Thumb, Crop::None, false).size().width,
            4,
            "the newest stayed"
        );
    }

    /// The Game Hub's cover, while its full copy loads: the card's copy, so the hub never shows
    /// the title card for art the card already has. The full copy still loads, and then shows.
    #[test]
    fn a_full_image_shows_its_card_copy_while_it_loads() {
        let mut cache = ImageCache::default();
        let card = (art(1), ImageSize::Thumb, Crop::Ps4Band);
        let full = (art(1), ImageSize::Full, Crop::Ps4Band);
        cache.insert_pixels(card.clone(), Some(Ok(SharedPixelBuffer::<Rgba8Pixel>::new(4, 6))));

        cache.begin_render();
        let shown = cache.image(&art(1), ImageSize::Full, Crop::Ps4Band, true);
        cache.end_render();
        assert_eq!(shown.size().width, 4, "the card's copy shows");
        assert_eq!(cache.take_wanted(), vec![full.clone()], "the full copy is still asked for");

        cache.insert_pixels(full, Some(Ok(SharedPixelBuffer::<Rgba8Pixel>::new(8, 12))));
        cache.begin_render();
        assert_eq!(cache.image(&art(1), ImageSize::Full, Crop::Ps4Band, true).size().width, 8, "then the full one");
        // Another cut is another image: no copy of it shows.
        assert_eq!(cache.image(&art(1), ImageSize::Full, Crop::None, true).size().width, 0);
        cache.end_render();
    }
}
