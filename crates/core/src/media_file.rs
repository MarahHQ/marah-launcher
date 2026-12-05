//! The card file of Media mode: everything the launcher knows about a video or a group of
//! videos, kept in its own folder in the player's videos folder, as a game's file is
//! ([`crate::game_file`]):
//!
//! ```text
//! <the videos folder>/
//! ├── <a video>/
//! │   ├── launcher_media.json     kind "video": title, caption, source, art
//! │   ├── launcher_art/           cover.jpg, background.jpg
//! │   └── <the video>.mp4
//! └── <a group>/
//!     ├── launcher_media.json     kind "group": title, art
//!     ├── launcher_art/
//!     └── <a video>/ …            one level only
//! ```
//!
//! The card names its art by paths relative to its folder, only inside `launcher_art/`. The
//! core keeps every key of a card it doesn't own when it writes.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::game_file::{ART_DIR, is_art_path, write_card};

/// The card's name, in a video's or a group's folder.
pub(crate) const FILE: &str = launcher_api::MEDIA_FILE;
/// The card format this build writes and reads. A card of a later format isn't read.
pub(crate) const FORMAT: u32 = 1;
/// The most bytes of a folder name made from a title: well under the 255 bytes most file
/// systems allow, with room for " (2)" and the file's extension.
const MAX_NAME: usize = 120;

/// What a card is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    #[default]
    Video,
    Group,
}

/// Where a downloaded video came from. `link` is the video's own page, such as its Telegram
/// post: one link is downloaded once.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Source {
    pub plugin: String,
    pub video: String,
    pub link: String,
    /// The source's name, as the Media Catalog's chip shows it.
    pub channel: String,
}

/// The art's paths, relative to the card's folder: `launcher_art/cover.jpg`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Art {
    pub cover: Option<String>,
    pub background: Option<String>,
}

/// What the search for a card's art found ([`crate::media_art`]): a TVmaze show's id or a
/// Wikidata film's, or neither for no match. A card with one is not looked up again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ArtMatch {
    pub tvmaze: Option<u64>,
    pub wikidata: Option<String>,
    /// The search looked for a film too. A "no match" without it is from before films had a
    /// source: the card is looked up again.
    pub films: bool,
}

/// `launcher_media.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MediaFile {
    pub format: u32,
    /// The launcher that wrote it: its name and version, as "<name> 0.24.0".
    pub written_by: String,
    pub kind: Kind,
    pub title: String,
    pub description: String,
    /// A video's file, in its folder.
    pub file: Option<String>,
    /// When the video was posted, as its source said (RFC 3339).
    pub posted: String,
    /// The video's length.
    pub seconds: Option<u64>,
    /// The picture's width and height in pixels, when its source said: for the quality.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub source: Option<Source>,
    pub art: Art,
    /// What the search for its art found. Not written when there is none, so a write from a
    /// card read before the search keeps the match on the disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_match: Option<ArtMatch>,
    /// The player marked it a favorite.
    pub favorite: bool,
    /// Where the player stopped watching, in seconds: Play resumes there.
    pub position: Option<f64>,
    /// When the player last watched it, in seconds since 1970 (UTC): for Recently watched.
    pub watched: Option<u64>,
}

impl MediaFile {
    /// A video's card.
    pub fn video(title: &str, file: &str) -> Self {
        Self {
            format: FORMAT,
            written_by: format!("{} {}", launcher_api::brand::PRODUCT_NAME, env!("CARGO_PKG_VERSION")),
            kind: Kind::Video,
            title: title.to_owned(),
            file: Some(file.to_owned()),
            ..Self::default()
        }
    }

    /// A group's card.
    pub fn group(title: &str) -> Self {
        Self { kind: Kind::Group, file: None, ..Self::video(title, "") }
    }

    /// Drops any art path that isn't a plain file in `launcher_art/`, and a video file that
    /// isn't a plain name in the card's folder.
    fn keep_own(mut self) -> Self {
        self.art.cover = self.art.cover.filter(|p| is_art_path(p));
        self.art.background = self.art.background.filter(|p| is_art_path(p));
        self.file = self.file.filter(|f| is_plain_name(f));
        self
    }
}

/// A name of one file in a folder: no separator, not `.` or `..`.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\'])
}

/// The card in the folder `dir`. `None` when there is none, it doesn't read, or it is of a
/// later format.
pub(crate) fn read(dir: &Path) -> Option<MediaFile> {
    let text = std::fs::read(dir.join(FILE)).ok()?;
    let file: MediaFile = match serde_json::from_slice(&text) {
        Ok(file) => file,
        Err(e) => {
            tracing::warn!(error = %e, dir = %dir.display(), "a media card doesn't read");
            return None;
        }
    };
    (file.format >= 1 && file.format <= FORMAT).then(|| file.keep_own())
}

/// Writes the card and its art into the folder `dir`: see [`write_card`].
pub(crate) fn write(dir: &Path, file: &MediaFile, art: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    write_card(dir, FILE, file, art)
}

/// The folders in `dir`, by name, but its art folder.
pub(crate) fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n != ART_DIR))
        .collect();
    dirs.sort();
    dirs
}

/// A folder name made from `title` that every system takes: a separator, a control character
/// or a character Windows refuses is `_`, a run of `_` is one, and no name starts with `.`,
/// `_` or a space or ends with `.` or a space. At most [`MAX_NAME`] bytes, cut between
/// characters. "Video" when nothing is left.
pub(crate) fn folder_name(title: &str) -> String {
    let mut name = String::new();
    for c in title.chars() {
        let c =
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c };
        if !(c == '_' && name.ends_with('_')) {
            name.push(c);
        }
    }
    let mut name = name.trim_start_matches(['.', '_', ' ']).to_owned();
    if name.len() > MAX_NAME {
        let mut cut = MAX_NAME;
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    let name = name.trim_end_matches(['.', ' ']).to_owned();
    if name.is_empty() {
        return "Video".into();
    }
    // Windows keeps these names for its devices, with any extension.
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved { format!("{name}_") } else { name }
}

/// A new folder in `root` named from `title`: `<name>`, or `<name> (2)` and on when that is
/// taken. It makes the folder, so two downloads never share one.
pub(crate) fn new_folder(root: &Path, title: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    let name = folder_name(title);
    for n in 1.. {
        let dir = if n == 1 { root.join(&name) } else { root.join(format!("{name} ({n})")) };
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("some number is free")
}

/// A name in `parent` that no file or folder has: `<name>`, or `<name> (2)` and on, with
/// `<name>` made from `title` ([`folder_name`]). Nothing is made: a rename takes it.
pub(crate) fn free_folder(parent: &Path, title: &str) -> PathBuf {
    let name = folder_name(title);
    (1..)
        .map(|n| if n == 1 { parent.join(&name) } else { parent.join(format!("{name} ({n})")) })
        .find(|dir| std::fs::symlink_metadata(dir).is_err())
        .expect("some number is free")
}

/// The extensions of the video files the Media Library shows when the player puts them in the
/// videos folder.
const VIDEO_EXTENSIONS: [&str; 9] = ["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "mpg", "mpeg"];

/// Whether the file named `name` is a video, by its extension.
pub(crate) fn is_video_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A file extension for a video: up to 8 ASCII letters and digits, lowercase, or `mp4`.
pub(crate) fn extension(extension: &str) -> String {
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    let fits = !extension.is_empty() && extension.len() <= 8 && extension.chars().all(|c| c.is_ascii_alphanumeric());
    if fits { extension } else { "mp4".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_name_drops_what_a_system_refuses() {
        assert_eq!(folder_name("../Cats: the/best\u{0}?"), "Cats_ the_best_");
        assert_eq!(folder_name("  .hidden "), "hidden");
        assert_eq!(folder_name("..."), "Video");
        assert_eq!(folder_name("con"), "con_");
        assert_eq!(folder_name("COM1.mp4"), "COM1.mp4_");
        assert_eq!(folder_name("Comet"), "Comet");
        assert_eq!(folder_name("قطط في البيت"), "قطط في البيت");
    }

    #[test]
    fn a_long_title_is_cut_by_bytes_between_characters() {
        let name = folder_name(&"قط".repeat(100));
        assert!(name.len() <= MAX_NAME, "{}", name.len());
        assert!(name.chars().all(|c| c == 'ق' || c == 'ط'));
    }

    #[test]
    fn a_new_folder_takes_the_next_free_number() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(new_folder(root.path(), "Cats").unwrap(), root.path().join("Cats"));
        assert_eq!(new_folder(root.path(), "Cats").unwrap(), root.path().join("Cats (2)"));
        assert_eq!(new_folder(root.path(), "Cats").unwrap(), root.path().join("Cats (3)"));
    }

    #[test]
    fn a_free_folder_is_named_but_not_made() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(free_folder(root.path(), "Cats"), root.path().join("Cats"));
        std::fs::write(root.path().join("Cats"), b"a file").unwrap();
        assert_eq!(free_folder(root.path(), "Cats"), root.path().join("Cats (2)"));
        assert!(!root.path().join("Cats (2)").exists());
    }

    #[test]
    fn a_video_is_known_by_its_extension() {
        assert!(is_video_name("a.MKV") && is_video_name("b c.mp4"));
        assert!(!is_video_name("a.mp4.part") && !is_video_name("notes.txt") && !is_video_name("mp4"));
    }

    #[test]
    fn a_card_reads_back_with_its_own_art_only_and_keeps_keys_it_does_not_own() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"format": 1, "mine": 7, "file": "../x.mp4"}"#).unwrap();
        assert_eq!(read(dir.path()).unwrap().file, None, "no path out of its folder");

        let mut card = MediaFile::video("Cats", "Cats.mp4");
        card.art.cover = Some("launcher_art/cover.jpg".into());
        card.art.background = Some("../background.jpg".into());
        write(dir.path(), &card, &[("launcher_art/cover.jpg".into(), vec![0xFF, 0xD8, 0xFF])]).unwrap();
        let back = read(dir.path()).unwrap();
        assert_eq!(back.title, "Cats");
        assert_eq!(back.file.as_deref(), Some("Cats.mp4"));
        assert_eq!(back.art.cover.as_deref(), Some("launcher_art/cover.jpg"));
        assert_eq!(back.art.background, None);
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(raw["mine"], 7);
    }

    #[test]
    fn a_jpeg_named_jpeg_is_art_too() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            r#"{"format": 1, "kind": "video", "title": "Bunny", "art": {"cover": "launcher_art/cover.jpeg"}}"#,
        )
        .unwrap();
        assert_eq!(read(dir.path()).unwrap().art.cover.as_deref(), Some("launcher_art/cover.jpeg"));
    }
}
