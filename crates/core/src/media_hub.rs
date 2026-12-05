//! The Media Hub: the page of one video, as the Game Hub is the page of one game. It shows a
//! video of the Media Library or of the Media Catalog ([`HubVideo`]): its cover and background,
//! its facts, its caption, and what the player can do with it.
//!
//! The Media page under the Media Hub keeps its cards while the Hub shows: the view model is
//! that page's, with the Hub's video added ([`vm`]). The Hub names the video's place among those
//! cards, so Back comes to the same card.
//!
//! A Media Library video's id is its folder's path, and a change can move it: a loose file
//! moves into a folder of its own on its first change, and a move into a group or out of it
//! moves its folder. Each read of the videos folders follows the Hub's video to its new id, and
//! closes the Hub when its video is gone ([`follow`]).

use launcher_api::PluginId;
use serde::{Deserialize, Serialize};

use crate::app::{Core, Route};
use crate::changes::Area;
use crate::media::{Listed, MediaSnapshot};
use crate::media_library::{self, Shelf};
use crate::stack::Stack;
use crate::{CoreError, CoreResult};

/// The video a Media Hub shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HubVideo {
    /// A video of the Media Library, by its id.
    Library(String),
    /// A video of the Media Catalog: its plugin, and its id there.
    Catalog { plugin: PluginId, video: String },
}

/// Checks that the Media Hub of `video` has a video to show, before it opens. The videos
/// folders are read again first: a Media Catalog video's saved copy shows too.
pub(crate) async fn check(core: &Core, video: &HubVideo) -> CoreResult<()> {
    crate::media::rescan(core).await;
    let s = core.media().snapshot();
    let found = match video {
        HubVideo::Library(id) => s.shelf.videos.iter().any(|v| &v.id == id),
        HubVideo::Catalog { plugin, video } => listed(&s, plugin, video).is_some(),
    };
    match (found, video) {
        (true, _) => Ok(()),
        (false, HubVideo::Library(id)) => Err(CoreError::Invalid(format!("the Media Library has no video {id}"))),
        (false, HubVideo::Catalog { video, .. }) => {
            Err(CoreError::Invalid(format!("the Media Catalog has no video {video}")))
        }
    }
}

/// The video `video` of `plugin`, with the source that lists it.
fn listed<'a>(s: &'a MediaSnapshot, plugin: &PluginId, video: &str) -> Option<(&'a Listed, &'a launcher_api::Video)> {
    s.sources
        .iter()
        .filter(|l| &l.plugin == plugin)
        .find_map(|l| l.source.videos.iter().find(|v| v.id == video).map(|v| (l, v)))
}

/// A read of the videos folders found `after`; `s` holds what was there before. A Media Hub
/// whose video moved follows it to its new id: the one new video of the same videos folder
/// with the same file's name. A Hub whose video is gone, from the folders or from the
/// plugins' lists, closes.
pub(crate) fn follow(core: &Core, s: &MediaSnapshot, after: &Shelf) {
    let before = &s.shelf;
    let mut moves: Vec<(Route, Option<Route>)> = Vec::new();
    for route in core.state().stack.routes() {
        let Route::MediaHub(video) = route else { continue };
        match video {
            HubVideo::Library(id) if after.item(id).is_none() => {
                let to = moved_to(before, after, id).map(|to| Route::MediaHub(HubVideo::Library(to)));
                moves.push((route.clone(), to));
            }
            HubVideo::Catalog { plugin, video } if listed(s, plugin, video).is_none() => {
                moves.push((route.clone(), None));
            }
            _ => {}
        }
    }
    if moves.is_empty() {
        return;
    }
    core.move_stack(|stack| {
        for (from, to) in moves {
            match to {
                Some(to) => stack.rename(&from, to),
                None => stack.close(&from),
            }
        }
    });
    core.changed(Area::Navigation);
}

/// The new id of the video `id` of `before`, in `after`: the one video that is new there, in
/// the same videos folder, with a file of the same name.
fn moved_to(before: &Shelf, after: &Shelf, id: &str) -> Option<String> {
    let old = before.item(id)?;
    let name = media_library::file_of(before, id).ok()?.file_name()?.to_owned();
    let mut found = after.videos.iter().filter(|v| {
        v.root == old.root
            && before.item(&v.id).is_none()
            && media_library::file_of(after, &v.id).ok().and_then(|f| f.file_name().map(|n| n == name)) == Some(true)
    });
    let to = found.next()?;
    // Two new videos of that name: which one it is isn't known.
    found.next().is_none().then(|| to.id.clone())
}

/// The view model of Media mode's pages, for the screen that fills the window ([`Stack::base`]):
/// under a side sheet, the page it opened from keeps its cards. With a Media Hub, the page under
/// it keeps its cards, and `media_hub` shows the Hub's video. `recent`: the player's last searches of Media
/// mode. `downloads`: the download jobs, for how far a stream's download is.
pub(crate) fn vm(
    s: &MediaSnapshot,
    stack: &Stack,
    recent: Vec<String>,
    downloads: &[crate::downloads::Job],
) -> launcher_ui_api::MediaVm {
    let (page, hub) = match stack.base() {
        Route::MediaHub(video) => (stack.under_base(), Some(video)),
        route => (route, None),
    };
    let mut vm = crate::media::vm(s, page, recent, downloads);
    if let Some(video) = hub {
        vm.media_hub = hub_vm(s, video, &vm);
    }
    vm
}

/// The Media Hub of `video`. `page`: the view model of the page under it, for the video's place
/// among its cards. Empty when the video is gone.
fn hub_vm(s: &MediaSnapshot, video: &HubVideo, page: &launcher_ui_api::MediaVm) -> launcher_ui_api::MediaHubVm {
    use launcher_ui_api::MediaHubVm;
    let date = |posted: &str| crate::display::date_text(posted.get(..10).unwrap_or(posted));
    match video {
        HubVideo::Library(id) => {
            let Some(item) = s.shelf.item(id) else { return MediaHubVm::default() };
            let card = crate::media::library_card(&s.shelf, item);
            MediaHubVm {
                kind: "library".into(),
                title: card.title.clone(),
                title_rtl: card.title_rtl,
                caption: item.card.description.clone(),
                caption_rtl: crate::display::rtl(&item.card.description),
                channel: card.detail.clone(),
                posted: date(&item.card.posted),
                length: card.length.clone(),
                size: card.size.clone(),
                quality: card.quality.clone(),
                cover: card.cover.clone(),
                background: card.background.clone(),
                link: item.card.source.as_ref().map(|s| s.link.clone()).unwrap_or_default(),
                place: page.library_cards.iter().position(|c| &c.id == id).map_or(-1, |at| at as i32),
                card,
                video: Default::default(),
            }
        }
        HubVideo::Catalog { plugin, video } => {
            let Some((l, v)) = listed(s, plugin, video) else { return MediaHubVm::default() };
            let shown = crate::media::video_card(s, l, v);
            // Its copy in the Media Library, once saved: Play plays it.
            let saved = s
                .shelf
                .videos
                .iter()
                .find(|i| !v.link.is_empty() && i.card.source.as_ref().is_some_and(|src| src.link == v.link));
            MediaHubVm {
                kind: "catalog".into(),
                title: shown.title.clone(),
                title_rtl: shown.title_rtl,
                caption: shown.caption.clone(),
                caption_rtl: crate::display::rtl(&shown.caption),
                channel: if shown.via.is_empty() {
                    shown.source.clone()
                } else {
                    // Each name keeps its own direction: an Arabic name in the English line.
                    use crate::display::part;
                    format!("{} · from {}", part(&shown.source), part(&shown.via))
                },
                posted: shown.posted.clone(),
                length: shown.length.clone(),
                size: shown.size.clone(),
                quality: shown.quality.clone(),
                cover: shown.thumbnail.clone(),
                background: shown.thumbnail.clone(),
                link: shown.link.clone(),
                place: page
                    .video_cards
                    .iter()
                    .position(|c| c.id == shown.id && c.plugin == shown.plugin)
                    .map_or(-1, |at| at as i32),
                card: saved.map(|i| crate::media::library_card(&s.shelf, i)).unwrap_or_default(),
                video: shown,
            }
        }
    }
}
