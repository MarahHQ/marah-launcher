//! The game file: everything Marah Launcher knows about a game, kept in the game's own folder, so the
//! Library shows the game whole without asking any store again, and the game takes its card
//! with it when its folder moves to another computer.
//!
//! The folder of a game holds `launcher_game.json` in its root and the art in `launcher_art/`:
//!
//! ```text
//! <the game's folder>/
//! ├── launcher_game.json
//! └── launcher_art/
//!     ├── cover.jpg
//!     ├── background.jpg
//!     ├── logo.png
//!     └── screenshot_1.jpg … screenshot_6.jpg
//! ```
//!
//! Every name Marah Launcher writes is lowercase snake_case, and starts with `launcher_` in the game's
//! root. Marah Launcher never renames or deletes the player's own files. The file names its art by paths
//! relative to the game's folder, and only inside `launcher_art/`.
//!
//! The file fits every kind of game. A plugin may keep its own keys in it, such as the PC
//! plugin's `starts` (the files that start the game): the core keeps every key it doesn't own
//! when it writes, and a plugin keeps the core's.

use std::path::Path;

use launcher_api::{GameMetadata, HostPath, ImageSource, Rating, RelPath};
use serde::{Deserialize, Serialize};

/// The file's name, in the game's folder.
pub(crate) const FILE: &str = launcher_api::GAME_FILE;
/// The folder of the art, in the game's folder.
pub(crate) const ART_DIR: &str = launcher_api::ART_FOLDER;
/// The file format this build writes and reads. A file of a later format isn't read.
pub(crate) const FORMAT: u32 = 1;
/// The most screenshots a file keeps.
pub(crate) const MAX_SCREENSHOTS: usize = 6;

/// Where the game came from, when Marah Launcher downloaded it: the Catalog's offer and its release.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Source {
    pub offer: String,
    pub release: String,
}

/// The art's paths, relative to the game's folder: `launcher_art/cover.jpg`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Art {
    pub cover: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
    pub screenshots: Vec<String>,
}

/// One piece of art, by what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArtKind {
    Cover,
    Background,
    Logo,
    /// The screenshot at this place, from 1.
    Screenshot(usize),
}

impl ArtKind {
    fn stem(self) -> String {
        match self {
            ArtKind::Cover => "cover".into(),
            ArtKind::Background => "background".into(),
            ArtKind::Logo => "logo".into(),
            ArtKind::Screenshot(n) => format!("screenshot_{n}"),
        }
    }
}

/// `launcher_game.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GameFile {
    pub format: u32,
    /// The Marah Launcher that wrote it: "Marah Launcher 0.14.0".
    pub written_by: String,
    pub title: String,
    /// The game's console, as its plugin names it: "PS5", "Switch".
    pub platform: String,
    pub title_id: Option<String>,
    pub description: String,
    pub tagline: String,
    pub publisher: String,
    pub genres: Vec<String>,
    /// `YYYY-MM-DD`.
    pub release: String,
    pub rating: Option<Rating>,
    pub age_rating: String,
    pub store_url: String,
    pub trailer: String,
    pub source: Option<Source>,
    pub art: Art,
}

impl GameFile {
    /// The file for a game: its title, console and title id, what the stores and the catalogs
    /// say about it (`about`), where it came from, and the art the folder will hold.
    pub fn new(
        title: &str,
        platform: &str,
        title_id: Option<&str>,
        about: &GameMetadata,
        source: Option<Source>,
        art: Art,
    ) -> Self {
        Self {
            format: FORMAT,
            written_by: format!("{} {}", launcher_api::brand::PRODUCT_NAME, env!("CARGO_PKG_VERSION")),
            title: title.to_owned(),
            platform: platform.to_owned(),
            title_id: title_id.filter(|t| !t.is_empty()).map(str::to_owned),
            description: about.description.clone(),
            tagline: about.tagline.clone(),
            publisher: about.publisher.clone(),
            genres: about.genres.clone(),
            release: about.release.clone(),
            rating: about.rating,
            age_rating: about.age_rating.clone(),
            store_url: about.store_url.clone(),
            trailer: about.trailer.clone(),
            source,
            art,
        }
    }

    /// What the file says, as a metadata layer. Its art is in the game's folder, `folder`.
    pub fn metadata(&self, folder: &HostPath) -> GameMetadata {
        let image = |path: &String| -> Option<ImageSource> {
            let rel = RelPath::new(format!("{}/{path}", folder.path.as_str())).ok()?;
            Some(ImageSource::Folder(HostPath::new(folder.folder.clone(), folder.root, rel)))
        };
        GameMetadata {
            title: self.title.clone(),
            description: self.description.clone(),
            tagline: self.tagline.clone(),
            publisher: self.publisher.clone(),
            genres: self.genres.clone(),
            release: self.release.clone(),
            rating: self.rating,
            age_rating: self.age_rating.clone(),
            icon: None,
            cover: self.art.cover.as_ref().and_then(image),
            background: self.art.background.as_ref().and_then(image),
            logo: self.art.logo.as_ref().and_then(image),
            screenshots: self.art.screenshots.iter().filter_map(image).collect(),
            store_url: self.store_url.clone(),
            trailer: self.trailer.clone(),
        }
    }

    /// The core wrote its part: the file says more than a plugin's title, if only where the
    /// game came from. A file with only a plugin's part (the PC plugin's `title` and `starts`)
    /// gets the core's.
    pub fn has_details(&self) -> bool {
        let art = &self.art;
        !(self.source.is_none()
            && self.description.is_empty()
            && self.tagline.is_empty()
            && self.publisher.is_empty()
            && self.genres.is_empty()
            && self.release.is_empty()
            && self.rating.is_none()
            && self.age_rating.is_empty()
            && self.store_url.is_empty()
            && self.trailer.is_empty()
            && art.cover.is_none()
            && art.background.is_none()
            && art.logo.is_none()
            && art.screenshots.is_empty())
    }

    /// Drops any art path that isn't a plain file in `launcher_art/`, such as `../x` or a folder
    /// beyond it: the file names only its own art.
    fn keep_own_art(mut self) -> Self {
        let own = |p: &String| is_art_path(p);
        self.art.cover = self.art.cover.filter(own);
        self.art.background = self.art.background.filter(own);
        self.art.logo = self.art.logo.filter(own);
        self.art.screenshots.retain(own);
        self.art.screenshots.truncate(MAX_SCREENSHOTS);
        self
    }
}

/// The art's path for `kind`, from its bytes: `launcher_art/cover.jpg`. `None` when the bytes are
/// no picture this build knows (JPEG, PNG, WebP or GIF).
pub(crate) fn art_path(kind: ArtKind, bytes: &[u8]) -> Option<String> {
    let extension = picture_extension(bytes)?;
    Some(format!("{ART_DIR}/{}.{extension}", kind.stem()))
}

/// The extension of a picture, from its first bytes.
fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    }
}

/// `launcher_art/<name>`: lowercase letters, digits and `_`, then a picture's extension.
pub(crate) fn is_art_path(path: &str) -> bool {
    let Some(name) = path.strip_prefix(&format!("{ART_DIR}/")) else { return false };
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    !stem.is_empty()
        && stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && matches!(extension, "jpg" | "jpeg" | "png" | "webp" | "gif")
}

/// The game file in the folder `dir`. `None` when there is none, it doesn't read, or it is of a
/// later format.
pub(crate) fn read(dir: &Path) -> Option<GameFile> {
    let text = std::fs::read(dir.join(FILE)).ok()?;
    let file: GameFile = match serde_json::from_slice(&text) {
        Ok(file) => file,
        Err(e) => {
            tracing::warn!(error = %e, dir = %dir.display(), "a game file doesn't read");
            return None;
        }
    };
    (file.format >= 1 && file.format <= FORMAT).then(|| file.keep_own_art())
}

/// Writes the game file and its art into the folder `dir`: see [`write_card`]. The keys of the
/// file on disk that the core doesn't own, such as a plugin's `starts`, stay.
pub(crate) fn write(dir: &Path, file: &GameFile, art: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    write_card(dir, FILE, file, art)
}

/// Writes a card file named `name` (a game's or a video's) and its art into the folder `dir`.
/// Each file goes through a temporary file, and the card file goes last: a card on disk names
/// only art that is there. The keys of the card on disk that `card` doesn't have stay.
/// `art`: each piece's path, as [`art_path`] gives it, and its bytes. A folder that is gone
/// stays gone: the game was uninstalled, or the video moved, while its card was on its way.
pub(crate) fn write_card(
    dir: &Path,
    name: &str,
    card: &impl Serialize,
    art: &[(String, Vec<u8>)],
) -> std::io::Result<()> {
    if !dir.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is gone", dir.display())));
    }
    if !art.is_empty() {
        // Not `create_dir_all`: that would make the folder again if it went just now.
        match std::fs::create_dir(dir.join(ART_DIR)) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    for (path, bytes) in art {
        if !is_art_path(path) {
            return Err(std::io::Error::other(format!("{path} is not a path in {ART_DIR}/")));
        }
        replace(&dir.join(path), bytes)?;
    }
    let mut merged: serde_json::Map<String, serde_json::Value> = std::fs::read(dir.join(name))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let ours = serde_json::to_value(card).map_err(std::io::Error::other)?;
    if let serde_json::Value::Object(ours) = ours {
        merged.extend(ours);
    }
    let mut text = serde_json::to_vec_pretty(&serde_json::Value::Object(merged)).map_err(std::io::Error::other)?;
    text.push(b'\n');
    replace(&dir.join(name), &text)
}

/// Writes `bytes` to `path` through a temporary file beside it.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}

/// The game file's and the art folder's names in 0.2.0 and 0.3.0, which carried the product's
/// name.
const WAS_FILE: &str = launcher_api::brand::FILES_WAS_GAME_FILE;
const WAS_ART_DIR: &str = launcher_api::brand::FILES_WAS_ART_FOLDER;

/// Moves a game folder `dir` written under the old names to [`FILE`] and [`ART_DIR`]: the art
/// folder is renamed, the file's art paths follow it, the new file is written, and the old file
/// goes last. A folder that has the new file already is left as it is, old files and all;
/// nothing is overwritten. Whether it moved.
pub(crate) fn move_old_names(dir: &Path) -> std::io::Result<bool> {
    let old = dir.join(WAS_FILE);
    if !old.is_file() || dir.join(FILE).exists() {
        return Ok(false);
    }
    let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&old)?)?;
    let (was_art, art) = (dir.join(WAS_ART_DIR), dir.join(ART_DIR));
    if was_art.is_dir() && !art.exists() {
        std::fs::rename(&was_art, &art)?;
    }
    renamed_art(&mut file);
    replace(&dir.join(FILE), &serde_json::to_vec_pretty(&file)?)?;
    std::fs::remove_file(&old)?;
    Ok(true)
}

/// Each text in `value` that is a path in the old art folder, as the same path in [`ART_DIR`].
fn renamed_art(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if let Some(rest) = text.strip_prefix(&format!("{WAS_ART_DIR}/")) {
                *text = format!("{ART_DIR}/{rest}");
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(renamed_art),
        serde_json::Value::Object(map) => map.values_mut().for_each(renamed_art),
        _ => {}
    }
}

/// Moves every game folder under `root` written under the old names, down to three folders
/// deep (`<console>/<game>`, and a folder inside one). How many moved; a folder that fails is
/// logged and left for the next start.
pub(crate) fn move_old_names_under(root: &Path) -> usize {
    let mut moved = 0;
    let mut level = vec![root.to_path_buf()];
    for _ in 0..3 {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let path = entry.path();
                match move_old_names(&path) {
                    Ok(true) => moved += 1,
                    Ok(false) => {}
                    Err(e) => tracing::warn!(dir = %path.display(), error = %e, "a game folder kept its old names"),
                }
                next.push(path);
            }
        }
        level = next;
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2];
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn about() -> GameMetadata {
        GameMetadata {
            title: "Store Title".into(),
            description: "A football game.".into(),
            publisher: "Nintendo".into(),
            genres: vec!["Sports".into()],
            release: "2022-06-10".into(),
            rating: Some(Rating { score: 4.5, total: 120 }),
            age_rating: "PEGI 3".into(),
            ..GameMetadata::default()
        }
    }

    fn folder() -> HostPath {
        HostPath::new("games", 0, RelPath::new("SWITCH/Mario Strikers").unwrap())
    }

    #[test]
    fn art_is_named_by_what_it_is_and_by_its_bytes() {
        assert_eq!(art_path(ArtKind::Cover, JPG).as_deref(), Some("launcher_art/cover.jpg"));
        assert_eq!(art_path(ArtKind::Logo, PNG).as_deref(), Some("launcher_art/logo.png"));
        assert_eq!(art_path(ArtKind::Screenshot(3), JPG).as_deref(), Some("launcher_art/screenshot_3.jpg"));
        assert_eq!(
            art_path(ArtKind::Background, b"RIFF\0\0\0\0WEBPVP8 ").as_deref(),
            Some("launcher_art/background.webp")
        );
        assert_eq!(art_path(ArtKind::Cover, b"<html>").as_deref(), None, "a page is no picture");
    }

    #[test]
    fn a_written_file_reads_back_with_its_art() {
        let dir = tempfile::tempdir().unwrap();
        let art = Art {
            cover: Some("launcher_art/cover.jpg".into()),
            logo: Some("launcher_art/logo.png".into()),
            ..Art::default()
        };
        let source = Source { offer: "release-catalog:switch/1".into(), release: "6223729".into() };
        let file = GameFile::new("Mario Strikers", "Switch", Some("010019401051C000"), &about(), Some(source), art);

        write(
            dir.path(),
            &file,
            &[("launcher_art/cover.jpg".into(), JPG.to_vec()), ("launcher_art/logo.png".into(), PNG.to_vec())],
        )
        .unwrap();

        assert_eq!(read(dir.path()), Some(file));
        assert_eq!(std::fs::read(dir.path().join("launcher_art/cover.jpg")).unwrap(), JPG);
        let names: Vec<String> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.iter().all(|n| n.starts_with("launcher_")), "no temporary file is left: {names:?}");
    }

    #[test]
    fn its_metadata_points_into_the_game_s_folder() {
        let art = Art {
            cover: Some("launcher_art/cover.jpg".into()),
            screenshots: vec!["launcher_art/screenshot_1.jpg".into()],
            ..Art::default()
        };
        let file = GameFile::new("Mario Strikers", "Switch", None, &about(), None, art);

        let meta = file.metadata(&folder());

        let at = |path: &str| ImageSource::Folder(HostPath::new("games", 0, RelPath::new(path).unwrap()));
        assert_eq!(meta.cover, Some(at("SWITCH/Mario Strikers/launcher_art/cover.jpg")));
        assert_eq!(meta.screenshots, [at("SWITCH/Mario Strikers/launcher_art/screenshot_1.jpg")]);
        assert_eq!(meta.background, None);
        assert_eq!(meta.title, "Mario Strikers", "the game's own title, not the store's");
        assert_eq!(meta.publisher, "Nintendo");
        assert_eq!(meta.rating, Some(Rating { score: 4.5, total: 120 }));
    }

    #[test]
    fn a_file_names_only_art_in_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let text = serde_json::json!({
            "format": 1,
            "title": "A",
            "art": {
                "cover": "../../etc/passwd.jpg",
                "background": "launcher_art/Back Ground.jpg",
                "logo": "launcher_art/logo.png",
                "screenshots": ["launcher_art/sub/screenshot_1.jpg", "launcher_art/screenshot_2.jpg"]
            }
        });
        std::fs::write(dir.path().join(FILE), text.to_string()).unwrap();

        let file = read(dir.path()).unwrap();

        assert_eq!(file.art.cover, None, "outside its folder");
        assert_eq!(file.art.background, None, "not snake_case");
        assert_eq!(file.art.logo.as_deref(), Some("launcher_art/logo.png"));
        assert_eq!(file.art.screenshots, ["launcher_art/screenshot_2.jpg"]);
    }

    #[test]
    fn a_file_of_a_later_format_or_that_does_not_read_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None, "no file");
        std::fs::write(dir.path().join(FILE), r#"{"format": 2, "title": "A"}"#).unwrap();
        assert_eq!(read(dir.path()), None, "a later format");
        std::fs::write(dir.path().join(FILE), "{not json").unwrap();
        assert_eq!(read(dir.path()), None, "broken");
        std::fs::write(dir.path().join(FILE), r#"{"format": 1, "title": "A", "new_field": true}"#).unwrap();
        assert_eq!(read(dir.path()).map(|f| f.title).as_deref(), Some("A"), "a field it doesn't know is left out");
    }

    #[test]
    fn writing_keeps_the_keys_of_the_rest_of_marah() {
        let dir = tempfile::tempdir().unwrap();
        let pc = r#"{"format": 1, "title": "Cuphead", "starts": [{"kind": "native", "path": "Cuphead.x86_64"}]}"#;
        std::fs::write(dir.path().join(FILE), pc).unwrap();
        assert!(!read(dir.path()).unwrap().has_details(), "the PC plugin's part alone");

        let file = GameFile::new("Cuphead", "PC", None, &about(), None, Art::default());
        write(dir.path(), &file, &[]).unwrap();

        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(written["starts"], serde_json::json!([{"kind": "native", "path": "Cuphead.x86_64"}]));
        assert_eq!(written["publisher"], "Nintendo");
        assert!(read(dir.path()).unwrap().has_details());
    }

    /// The game was uninstalled while its file was on its way: the folder stays gone.
    #[test]
    fn a_game_file_doesn_t_bring_back_a_folder_that_was_deleted() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("CUSA04118");
        let file = GameFile::new("A", "PS4", None, &about(), None, Art::default());
        let art = [("launcher_art/cover.jpg".to_owned(), JPG.to_vec())];
        assert!(write(&dir, &file, &art).is_err(), "nothing to write into");
        assert!(!dir.exists(), "the folder stays gone");
    }

    #[test]
    fn writing_refuses_art_outside_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = GameFile::new("A", "PS5", None, &GameMetadata::default(), None, Art::default());
        assert!(write(dir.path(), &file, &[("../cover.jpg".into(), JPG.to_vec())]).is_err());
        assert!(!dir.path().join(FILE).exists(), "nothing is written");
    }
}
