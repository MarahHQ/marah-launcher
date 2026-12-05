//! The pictures of the Media Catalog's cards that the core hands out itself: a poster that a
//! video's plugin serves ([`launcher_api::Videos::thumbnail`]), and the posters of series and
//! films that [`crate::media_art`] finds.
//!
//! A card shows, in this order: the poster the source posted with the video
//! ([`launcher_api::Video::poster`]), the poster its title found (a series' from TVmaze, a
//! film's from Wikipedia), and else the theme's cover. A frame of the video never shows:
//! Telegram makes it from the video's start, so it is often black, an ad, or a menu screen.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use launcher_api::PluginId;

use crate::{Core, CoreError, CoreResult};

/// Where the core keeps the posters the plugins serve.
fn videos_dir(core: &Core) -> PathBuf {
    core.kernel().host().data_dir.join("cache/videos")
}

/// The file that keeps the poster of the video `id` of `plugin`.
fn kept_file(dir: &Path, plugin: &PluginId, id: &str) -> PathBuf {
    use sha2::Digest;
    dir.join(hex::encode(sha2::Sha256::digest(format!("poster:{plugin}/{id}"))))
}

/// The bytes of the poster the plugin serves for its video `id`. Kept as they came, as a URL's
/// image is: a warm start doesn't ask the plugin.
pub(crate) async fn served(core: &Core, plugin: &PluginId, id: &str) -> CoreResult<Vec<u8>> {
    let dir = videos_dir(core);
    let kept = kept_file(&dir, plugin, id);
    if let Ok(bytes) = tokio::fs::read(&kept).await {
        return Ok(bytes);
    }
    let kernel = core.kernel();
    let provided = kernel.provided(plugin).await?;
    let videos = crate::error::require(plugin, launcher_api::Capability::Videos, provided.videos)?;
    let bytes = kernel
        .guard(plugin, "videos.thumbnail", videos.thumbnail(id))
        .await?
        .filter(|bytes| !bytes.is_empty())
        .ok_or_else(|| CoreError::Io(format!("{plugin} has no poster for {id}")))?;
    let _ = tokio::fs::create_dir_all(&dir).await;
    if let Err(e) = tokio::fs::write(&kept, &bytes).await {
        tracing::debug!(error = %e, "could not keep a poster");
    }
    Ok(bytes)
}

/// The posters the core keeps for the Media Catalog: what each title found, and the posters,
/// in `cache/series-art`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TitleArt {
    /// Each title looked up, by [`crate::media_art::title_key`], with the id of the poster kept
    /// for it ([`crate::media_art::Found::id`], such as `tvmaze-5429` or `wikidata-Q123`);
    /// `None`: no match, or a match with no poster.
    pub titles: BTreeMap<String, Option<String>>,
}

impl TitleArt {
    /// The titles that have a poster, for the cards.
    pub fn posters(&self) -> BTreeMap<String, String> {
        self.titles.iter().filter_map(|(k, v)| Some((k.clone(), v.clone()?))).collect()
    }
}

/// The folder of the posters titles found.
pub(crate) fn title_dir(core: &Core) -> PathBuf {
    core.kernel().host().data_dir.join("cache/series-art")
}

/// What the titles found. A new name: the `titles.json` of before held TVmaze ids only and
/// looked films up nowhere, so its titles are looked up again.
const TITLES: &str = "posters.json";

/// A poster's id is a file's name: letters, digits and `-` only.
fn is_poster_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Reads what the titles found before. Blocking.
pub(crate) fn read_titles(dir: &Path) -> TitleArt {
    let titles = std::fs::read(dir.join(TITLES)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    TitleArt { titles: titles.unwrap_or_default() }
}

/// Keeps what the title `key` found: the poster `id` and its bytes, or no match. A match whose
/// poster didn't come counts as no match. Returns the id kept. Blocking.
pub(crate) fn keep_title(
    dir: &Path,
    art: &mut TitleArt,
    key: &str,
    id: Option<&str>,
    poster: Option<&[u8]>,
) -> std::io::Result<Option<String>> {
    std::fs::create_dir_all(dir)?;
    let id = match (id, poster) {
        (Some(id), Some(poster)) if is_poster_id(id) => {
            std::fs::write(dir.join(id), poster)?;
            Some(id.to_owned())
        }
        _ => None,
    };
    art.titles.insert(key.to_owned(), id.clone());
    let text = serde_json::to_vec(&art.titles).map_err(std::io::Error::other)?;
    std::fs::write(dir.join(TITLES), text)?;
    Ok(id)
}

/// The bytes of the poster `id` a title found.
pub(crate) async fn title_poster(core: &Core, id: &str) -> CoreResult<Vec<u8>> {
    if !is_poster_id(id) {
        return Err(CoreError::Invalid(format!("{id} names no poster")));
    }
    tokio::fs::read(title_dir(core).join(id)).await.map_err(|e| CoreError::Io(format!("no poster kept as {id}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_s_poster_is_kept_with_what_the_title_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut art = TitleArt::default();
        let kept = keep_title(dir.path(), &mut art, "conan||series", Some("tvmaze-5429"), Some(b"jpeg")).unwrap();
        assert_eq!(kept.as_deref(), Some("tvmaze-5429"));
        let film = keep_title(dir.path(), &mut art, "cars||film", Some("wikidata-Q182153"), Some(b"png")).unwrap();
        assert_eq!(film.as_deref(), Some("wikidata-Q182153"));
        assert_eq!(keep_title(dir.path(), &mut art, "none||film", None, None).unwrap(), None);
        assert_eq!(
            keep_title(dir.path(), &mut art, "bare||film", Some("tvmaze-7"), None).unwrap(),
            None,
            "no poster: no art"
        );
        assert_eq!(
            keep_title(dir.path(), &mut art, "odd||film", Some("../x"), Some(b"x")).unwrap(),
            None,
            "not a file's name"
        );
        assert_eq!(std::fs::read(dir.path().join("tvmaze-5429")).unwrap(), b"jpeg");
        let read = read_titles(dir.path());
        assert_eq!(read, art);
        let posters = BTreeMap::from([
            ("cars||film".to_owned(), "wikidata-Q182153".to_owned()),
            ("conan||series".to_owned(), "tvmaze-5429".to_owned()),
        ]);
        assert_eq!(read.posters(), posters);
    }

    #[test]
    fn the_titles_of_before_are_looked_up_again() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("titles.json"), br#"{"conan|":5429,"cars|":null}"#).unwrap();
        assert_eq!(read_titles(dir.path()), TitleArt::default());
    }
}
