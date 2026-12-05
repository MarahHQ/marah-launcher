//! A video's download from the Media Catalog ([`MediaCmd::Download`](crate::MediaCmd)): into a
//! new folder of its own in the player's videos folder, with its card file and its cover once
//! the file is in ([`crate::media_file`]).
//!
//! The download manager fetches the file and checks its size. A video's address on its host
//! works for a while only, so each start of the job asks the plugin for it again
//! ([`launcher_api::Videos::file`]). A download stays saved under `app.video_downloads` until
//! it ends, so the next start goes on with it. A video downloads once: the source link of a
//! video saved or downloading is refused. A download that fails or is cancelled takes its
//! folder with it.
//!
//! A stream of the same video reads what the download wrote from the disk
//! ([`crate::video_stream::OnDisk`]). When the download ends, the place where the player
//! stopped the stream moves to the new card ([`crate::media::stream_saved`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use launcher_api::{Capability, PluginId};
use launcher_ui_api::NoticeKind;
use serde::{Deserialize, Serialize};

use crate::app::{Core, Route};
use crate::changes::Area;
use crate::downloads::{Locate, Located};
use crate::error::require;
use crate::media_file::{self, MediaFile};
use crate::{CoreError, CoreResult};

/// A video download in progress, saved under `app.video_downloads` so the next start goes on
/// with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    plugin: PluginId,
    video: String,
    /// The video's folder.
    dir: PathBuf,
    /// The card to write once the file is in. Its `file` is the file's name in `dir`.
    card: MediaFile,
    /// The cover's address.
    thumbnail: Option<String>,
    /// The plugin hands out the cover's bytes itself: [`launcher_api::Video::serves_thumbnail`].
    #[serde(default)]
    serves_thumbnail: bool,
}

impl Record {
    fn key(&self) -> String {
        format!("{}:{}", self.plugin, self.video)
    }

    fn link(&self) -> String {
        self.card.source.as_ref().map(|s| s.link.clone()).unwrap_or_default()
    }

    fn file(&self) -> PathBuf {
        self.dir.join(self.card.file.as_deref().unwrap_or_default())
    }
}

/// Downloads the video `video` of `plugin`: refused when it can't be downloaded, or when it is
/// saved or downloading already.
pub(crate) async fn download(core: &Core, plugin: &PluginId, video: &str) -> CoreResult<()> {
    let snapshot = core.media().snapshot();
    let (listed, found) = listed(&snapshot, plugin, video)?;
    let title = if found.title.is_empty() { found.id.clone() } else { found.title.clone() };
    if !found.downloadable {
        return Err(CoreError::Invalid(format!("{} can be watched on its page only", crate::display::part(&title))));
    }
    if snapshot.saved.contains(&found.link) {
        return Err(CoreError::Invalid(format!("{} is saved already", crate::display::part(&title))));
    }
    let root = crate::media::video_roots(core)
        .await
        .into_iter()
        .next()
        .ok_or_else(|| CoreError::Invalid(format!("{plugin} has no videos folder")))?;
    if !core.media().start_download(&found.link) {
        return Err(CoreError::Invalid(format!("{} is downloading already", crate::display::part(&title))));
    }
    let link = found.link.clone();
    let started = async {
        // The first answer names the file's extension, and starts the job.
        let first = locate_once(core, plugin, video).await?;
        let file = format!("{}.{}", media_file::folder_name(&title), media_file::extension(&first.extension));
        let dir = tokio::task::spawn_blocking(move || media_file::new_folder(&root, &title))
            .await
            .map_err(|e| CoreError::Io(e.to_string()))?
            .map_err(|e| CoreError::Io(e.to_string()))?;
        let mut card = MediaFile::video(if found.title.is_empty() { &found.id } else { &found.title }, &file);
        card.description = found.caption.clone();
        card.posted = found.posted.clone();
        card.seconds = found.seconds;
        card.width = found.width;
        card.height = found.height;
        let channel = if listed.source.title.is_empty() { &listed.source.id } else { &listed.source.title };
        card.source = Some(media_file::Source {
            plugin: plugin.to_string(),
            video: found.id.clone(),
            link: found.link.clone(),
            channel: channel.clone(),
        });
        let record = Record {
            plugin: plugin.clone(),
            video: video.to_owned(),
            dir,
            card,
            thumbnail: found.thumbnail,
            serves_thumbnail: found.serves_thumbnail,
        };
        let pieces = first.pieces.then(|| pieces_of(core, plugin, video));
        start(core, record, Some(Located { url: first.url, size: first.size, pieces }));
        Ok(())
    };
    let result: CoreResult<()> = started.await;
    if result.is_err() {
        core.media().end_download(&link, None, false);
    }
    result
}

/// The video `video` of `plugin` as the Media Catalog lists it, with its source.
pub(crate) fn listed<'a>(
    snapshot: &'a crate::media::MediaSnapshot,
    plugin: &PluginId,
    video: &str,
) -> CoreResult<(&'a crate::media::Listed, launcher_api::Video)> {
    snapshot
        .sources
        .iter()
        .filter(|l| &l.plugin == plugin)
        .find_map(|l| l.source.videos.iter().find(|v| v.id == video).map(|v| (l, v.clone())))
        .ok_or_else(|| CoreError::Invalid(format!("{plugin} lists no video {video}")))
}

/// The plugin's answer for the file of `video`.
pub(crate) async fn locate_once(core: &Core, plugin: &PluginId, video: &str) -> CoreResult<launcher_api::VideoFile> {
    let kernel = core.kernel();
    let provided = kernel.provided(plugin).await?;
    let videos = require(plugin, Capability::Videos, provided.videos)?;
    kernel.guard(plugin, "videos.file", videos.file(video)).await
}

/// The pieces of the file of `video`, from its plugin: for a file it hands out itself.
pub(crate) fn pieces_of(core: &Core, plugin: &PluginId, video: &str) -> crate::downloads::Pieces {
    let weak = Arc::downgrade(&core.inner);
    let (plugin, video) = (plugin.clone(), video.to_owned());
    Arc::new(move |offset| {
        let (weak, plugin, video) = (weak.clone(), plugin.clone(), video.clone());
        Box::pin(async move {
            let said = |e: CoreError| launcher_api::PluginError::Other(e.to_string());
            let inner =
                weak.upgrade().ok_or_else(|| launcher_api::PluginError::Other("the launcher is closing".into()))?;
            let kernel = Core { inner }.kernel().clone();
            let provided = kernel.provided(&plugin).await.map_err(said)?;
            let videos = require(&plugin, Capability::Videos, provided.videos).map_err(said)?;
            kernel.guard(&plugin, "videos.piece", videos.piece(&video, offset)).await.map_err(said)
        })
    })
}

/// Saves the record and queues the job. `first`: the address to use at the job's first start,
/// when the plugin was just asked.
fn start(core: &Core, record: Record, first: Option<Located>) {
    // Its record goes when the file is in, before its card is written: until then the Video
    // Library leaves its folder out.
    core.media().hold_folder(record.dir.clone());
    let kernel = core.kernel();
    let key = record.key();
    match serde_json::to_value(&record) {
        Ok(saved) => {
            if let Err(e) = kernel.config().set(&["app", "video_downloads", &key], saved) {
                tracing::warn!(error = %e, "could not save the video download");
            }
        }
        Err(e) => tracing::warn!(error = %e, "could not save the video download"),
    }
    let weak = Arc::downgrade(&core.inner);
    let first = Arc::new(Mutex::new(first));
    let (plugin, video) = (record.plugin.clone(), record.video.clone());
    let locate: Locate = Arc::new(move || {
        let (weak, first, plugin, video) = (weak.clone(), first.clone(), plugin.clone(), video.clone());
        Box::pin(async move {
            if let Some(located) = first.lock().unwrap_or_else(|p| p.into_inner()).take() {
                return Ok(located);
            }
            let inner = weak.upgrade().ok_or_else(|| CoreError::Download("the launcher is closing".into()))?;
            let core = Core { inner };
            let file = locate_once(&core, &plugin, &video).await?;
            let pieces = file.pieces.then(|| pieces_of(&core, &plugin, &video));
            Ok(Located { url: file.url, size: file.size, pieces })
        })
    });
    let saved_at = ["app", "video_downloads", &key].map(String::from).to_vec();
    let written = Arc::new(crate::downloads::Written::default());
    let on_disk = crate::video_stream::OnDisk { file: record.file(), written: written.clone() };
    core.media().keep_on_disk(key.clone(), Arc::new(on_disk));
    let job = crate::downloads::FileJob {
        label: record.card.title.clone(),
        from: record.card.source.as_ref().map(|s| s.channel.clone()).unwrap_or_default(),
        dest: record.file(),
        locate,
        saved_at: Some(saved_at),
        written: Some(written),
    };
    let (job, done) = core.inner.downloads.submit_file(&record.plugin, job);
    core.media().note_job(&record.link(), job);
    core.changed(Area::Downloads);
    let core = core.clone();
    tokio::spawn(async move {
        match done.await {
            Ok(Ok(_)) => {
                let saved = write_card(&core, &record).await;
                if let Err(e) = &saved {
                    tracing::warn!(dir = %record.dir.display(), error = %e, "could not write a video's card");
                    core.notices().opening(
                        NoticeKind::Error,
                        Route::Downloads,
                        format!(
                            "{} downloaded, but its card wasn't written: {e}",
                            crate::display::part(&record.card.title)
                        ),
                    );
                } else {
                    crate::media::stream_saved(&core, &record.plugin, &record.video, record.dir.clone()).await;
                }
                core.media().end_download(&record.link(), Some(&record.dir), saved.is_ok());
                crate::media::rescan(&core).await;
            }
            Ok(Err(e)) => {
                tracing::info!(video = %record.video, error = %e, "a video download ended without its file");
                core.media().forget_on_disk(&record.key());
                let dir = record.dir.clone();
                let file = record.file();
                let _ = tokio::task::spawn_blocking(move || clean_up(&dir, &file)).await;
                core.media().end_download(&record.link(), Some(&record.dir), false);
            }
            // The launcher is closing: the record stays for the next start.
            Err(_) => {}
        }
    });
}

/// Fetches the cover and writes the card. The cover is the Media Catalog card's picture: its
/// poster, or the poster its title found, never a frame. A video with none, or a cover that
/// doesn't load, leaves the card without one: the Media Library then looks its art up.
async fn write_card(core: &Core, record: &Record) -> std::io::Result<()> {
    let mut card = record.card.clone();
    let mut art = Vec::new();
    let snapshot = core.media().snapshot();
    let cover =
        listed(&snapshot, &record.plugin, &record.video).ok().and_then(|(l, v)| crate::media::cover(&snapshot, l, &v));
    if let Some(image) = cover {
        match core.image_bytes(&image).await {
            Ok(bytes) => {
                if let Some(path) = crate::game_file::art_path(crate::game_file::ArtKind::Cover, &bytes) {
                    card.art.cover = Some(path.clone());
                    art.push((path, bytes));
                }
            }
            Err(e) => tracing::info!(video = %record.video, error = %e, "a video's cover didn't load"),
        }
    }
    let dir = record.dir.clone();
    tokio::task::spawn_blocking(move || media_file::write(&dir, &card, &art)).await.map_err(std::io::Error::other)?
}

/// Removes what a download that ended without its file left: the file, its part, and its
/// folder when nothing else is in it.
fn clean_up(dir: &Path, file: &Path) {
    let _ = std::fs::remove_file(file);
    let mut part = file.as_os_str().to_owned();
    part.push(".part");
    let _ = std::fs::remove_file(PathBuf::from(part));
    // Not `remove_dir_all`: a file the player put there stays, and its folder with it.
    let _ = std::fs::remove_dir(dir);
}

/// The folders of the video downloads on their way: the Media Library leaves them out until
/// their card is written.
pub(crate) fn pending_dirs(core: &Core) -> Vec<PathBuf> {
    let pending = core.kernel().config().get(&["app", "video_downloads"]);
    let Some(pending) = pending.as_object() else { return Vec::new() };
    pending.values().filter_map(|saved| serde_json::from_value::<Record>(saved.clone()).ok()).map(|r| r.dir).collect()
}

/// Goes on with the video downloads that were in progress when the launcher last stopped.
/// Their part files are still there, so each goes on where it stopped.
pub(crate) fn resume(core: &Core) {
    let pending = core.kernel().config().get(&["app", "video_downloads"]);
    let Some(pending) = pending.as_object() else { return };
    for (key, saved) in pending.clone() {
        let Ok(record) = serde_json::from_value::<Record>(saved) else {
            if let Err(e) = core.kernel().config().remove(&["app", "video_downloads", &key]) {
                tracing::warn!(error = %e, "could not forget an unreadable video download");
            }
            continue;
        };
        if !core.media().start_download(&record.link()) {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&record.dir) {
            tracing::warn!(dir = %record.dir.display(), error = %e, "a video download's folder can't be made");
            core.media().end_download(&record.link(), None, false);
            continue;
        }
        tracing::info!(plugin_id = %record.plugin, video = %record.video, "resuming a video download");
        start(core, record, None);
    }
}
