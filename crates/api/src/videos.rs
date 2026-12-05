//! Videos a plugin lists from its sources, such as the public channels of a chat service, for
//! Media mode's Media Catalog. See [`Videos`].

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::PluginResult;

/// The topic of the [`crate::Event::Custom`] a [`Videos`] plugin publishes when its lists
/// change between the core's asks, for example when a refresh in the background ends. The core
/// then asks for the lists again.
pub const VIDEOS_CHANGED: &str = "videos.changed";

/// The size of a piece [`Videos::piece`] hands out, in bytes: every piece but the last is this
/// big, and each starts at a multiple of it.
pub const VIDEO_PIECE: u64 = 512 * 1024;

/// One source the player set, such as one channel, with the videos found in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSource {
    /// The source's id, as the player set it: a channel's name.
    pub id: String,
    /// The name the source shows, such as the channel's title. Empty: the id.
    pub title: String,
    /// The source's picture, an `https` URL.
    pub picture: Option<String>,
    /// The videos, newest first: the source's own, then the ones its posts link to.
    pub videos: Vec<Video>,
    /// When the list was last read whole, in seconds since 1970 (UTC). `None`: never.
    pub updated: Option<u64>,
    /// Why the last read failed, when it did. The videos are then the copy kept before.
    pub problem: Option<String>,
}

/// One video of a source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    /// The video's id in this plugin, the same at every read: `<channel>/<post>`.
    pub id: String,
    /// The source it was found in: [`VideoSource::id`].
    pub source: String,
    /// Where the video is posted, when that isn't the source itself: a post of another channel
    /// that a post of the source links to. Empty: the source's own.
    pub via: String,
    pub title: String,
    /// The post's whole text.
    pub caption: String,
    /// When it was posted, RFC 3339.
    pub posted: String,
    pub seconds: Option<u64>,
    /// The file's size in bytes, when the plugin knows it.
    pub size: Option<u64>,
    /// The picture's width and height in pixels, when the plugin knows them: the card shows
    /// the quality, such as "Full HD", from them.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// The thumbnail, an `https` URL.
    pub thumbnail: Option<String>,
    /// The plugin hands out the thumbnail's bytes itself ([`Videos::thumbnail`]), as a picture
    /// it reads through a sign-in: the host asks it for them in place of `thumbnail`.
    pub serves_thumbnail: bool,
    /// The thumbnail is a picture the source posted with the video, such as a film's poster,
    /// not a frame of the video. Only a poster shows on the video's card: a frame is often
    /// black, an ad or a menu screen.
    pub poster: bool,
    /// The post's own page, for "Open in Telegram" and as the download's source.
    pub link: String,
    /// `false` when the video can only be seen in the service's own app: no file to download.
    pub downloadable: bool,
}

/// Where to download a video's file now. The address may stop working after a while, so the
/// host asks for it again at each download.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoFile {
    /// An `https` URL on a host of the plugin's `permissions.network`. Empty with `pieces`.
    pub url: String,
    /// The file's size in bytes, when the plugin knows it.
    pub size: Option<u64>,
    /// The file's name extension, without the dot: `mp4`.
    pub extension: String,
    /// The plugin hands the file out itself, a piece at a time ([`Videos::piece`]), as a file
    /// it reads through a sign-in: the host asks it for each piece in place of a URL.
    pub pieces: bool,
}

/// Lists the videos of the sources the player set, and finds a video's file to download.
#[async_trait]
pub trait Videos: Send + Sync {
    /// Every source the player set, with the videos found in each. It returns the copy the
    /// plugin keeps, without waiting for the network, and refreshes it on its own.
    async fn sources(&self) -> PluginResult<Vec<VideoSource>>;

    /// The file of the video `id` ([`Video::id`]). `NotFound` when the video is gone, and
    /// `InvalidInput` when it can't be downloaded.
    async fn file(&self, id: &str) -> PluginResult<VideoFile>;

    /// The piece of the file of the video `id` that starts at `offset`, a multiple of
    /// [`VIDEO_PIECE`]: [`VIDEO_PIECE`] bytes, fewer for the last piece, none past the end. Only
    /// for a [`VideoFile`] with `pieces`.
    async fn piece(&self, id: &str, _offset: u64) -> PluginResult<Vec<u8>> {
        Err(crate::PluginError::InvalidInput(format!("the file of {id} has no pieces")))
    }

    /// The bytes of the thumbnail of the video `id`, an image such as a JPEG: its poster when
    /// the [`Video`] has `poster`, else a frame of it. Only for a [`Video`] with
    /// `serves_thumbnail`. `None`: the video has no thumbnail. The default has none.
    async fn thumbnail(&self, _id: &str) -> PluginResult<Option<Vec<u8>>> {
        Ok(None)
    }
}
