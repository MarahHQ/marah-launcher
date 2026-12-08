//! The Media Library: the videos saved in the player's videos folders, read from their card
//! files ([`crate::media_file`]), and what the player changes in them: a favorite, a title, a
//! group.
//!
//! A read only reads. A video file the player put in a videos folder, or alone in a folder with
//! no card, shows with its file's name as its title. The first change to it writes its card,
//! and a loose file first moves into a folder of its own. A folder with no card and more than
//! one video, or with a part file, shows nothing: a download is on its way there, or the
//! player didn't say which video it is.
//!
//! A group is a folder with a group's card and a folder for each of its videos, one level only.
//! A move into a group or out of it moves the video's folder. A group stays in its videos folder: a
//! video moves only into a group of its own videos folder, as a move between two disks is a
//! copy. Delete a group: its videos move out first, and its folder goes only when nothing of
//! the player's is left in it.

use std::path::{Path, PathBuf};

use launcher_api::PluginId;

use crate::game_file::ART_DIR;
use crate::media_file::{self, Kind, MediaFile};
use crate::{CoreError, CoreResult};

/// One of the player's videos folders, from a `videos` plugin's `videos` grant.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Root {
    /// The plugin whose grant names it: its art reads through that grant.
    pub plugin: PluginId,
    /// Its place among the grant's folders.
    pub index: u32,
    pub path: PathBuf,
}

/// Where an item's card is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In its folder.
    Card,
    /// Nowhere yet: the folder holds one video and no card.
    Bare,
    /// Nowhere yet: the video file is loose in a videos folder or a group's.
    Loose,
}

/// A video or a group of the Media Library.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    /// Its folder's path, or a loose file's: the id the UI names it by.
    pub id: String,
    pub path: PathBuf,
    /// Its videos folder, in [`Shelf::roots`].
    pub root: usize,
    pub card: MediaFile,
    pub place: Place,
    /// The id of the group it is in.
    pub group: Option<String>,
    /// A video's file's size on the disk, in bytes; `None` for a group.
    pub size: Option<u64>,
    /// When a video's file was last changed, in seconds since 1970: when it came into the
    /// folder, for Newest when its card has no date. `None` for a group.
    pub modified: Option<u64>,
}

impl Item {
    /// Its title: the card's, else its folder's or its file's name. Either shows without the
    /// dots of a file name ([`crate::display::video_title`]).
    pub fn title(&self) -> String {
        if !self.card.title.trim().is_empty() {
            return crate::display::video_title(&self.card.title);
        }
        let name = if self.place == Place::Loose { self.path.file_stem() } else { self.path.file_name() };
        name.map(|n| crate::display::video_title(&n.to_string_lossy())).unwrap_or_default()
    }
}

/// What the videos folders hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shelf {
    pub roots: Vec<Root>,
    pub groups: Vec<Item>,
    pub videos: Vec<Item>,
}

impl Shelf {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.videos.is_empty()
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.groups.iter().chain(&self.videos).find(|i| i.id == id)
    }

    pub fn group(&self, id: &str) -> Option<&Item> {
        self.groups.iter().find(|i| i.id == id)
    }

    /// The videos of the group `id`.
    pub fn members<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Item> {
        self.videos.iter().filter(move |v| v.group.as_deref() == Some(id))
    }

    /// The source links of the videos saved.
    pub fn links(&self) -> std::collections::BTreeSet<String> {
        self.videos
            .iter()
            .filter_map(|v| v.card.source.as_ref().map(|s| s.link.clone()))
            .filter(|link| !link.is_empty())
            .collect()
    }

    /// The item `id`, or why there is none.
    fn find(&self, id: &str) -> CoreResult<&Item> {
        self.item(id).ok_or_else(|| CoreError::Invalid(format!("the Media Library has no {id}")))
    }

    fn find_group(&self, id: &str) -> CoreResult<&Item> {
        self.group(id).ok_or_else(|| CoreError::Invalid(format!("the Media Library has no group {id}")))
    }
}

/// Reads the videos folders `roots`. `skip`: the folders of the downloads on their way.
pub(crate) fn scan(roots: Vec<Root>, skip: &[PathBuf]) -> Shelf {
    let mut shelf = Shelf { roots, ..Shelf::default() };
    for at in 0..shelf.roots.len() {
        let root = shelf.roots[at].path.clone();
        for item in items_in(&root, at, None, skip) {
            if item.card.kind != Kind::Group {
                shelf.videos.push(item);
                continue;
            }
            let members = items_in(&item.path, at, Some(&item.id), skip);
            shelf.videos.extend(members.into_iter().filter(|m| m.card.kind == Kind::Video));
            shelf.groups.push(item);
        }
    }
    shelf
}

/// The videos and groups in `dir`: its folders with a card or one video, and its loose videos.
fn items_in(dir: &Path, root: usize, group: Option<&String>, skip: &[PathBuf]) -> Vec<Item> {
    let item = |path: PathBuf, card: MediaFile, place: Place| {
        let file = match place {
            Place::Loose => Some(path.clone()),
            Place::Card | Place::Bare => card.file.as_ref().map(|f| path.join(f)),
        };
        let meta = file.and_then(|f| std::fs::metadata(f).ok()).filter(|m| m.is_file());
        Item {
            id: path.to_string_lossy().into_owned(),
            size: meta.as_ref().map(|m| m.len()),
            modified: meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
            path,
            root,
            card,
            place,
            group: group.cloned(),
        }
    };
    let mut found = Vec::new();
    for folder in media_file::folders_in(dir) {
        if skip.contains(&folder) {
            continue;
        }
        if let Some(card) = media_file::read(&folder) {
            found.push(item(folder, card, Place::Card));
        } else if let Some(file) = only_video(&folder) {
            found.push(item(folder, MediaFile::video(&stem(&file), &file), Place::Bare));
        }
    }
    for file in files_in(dir).into_iter().filter(|name| media_file::is_video_name(name)) {
        found.push(item(dir.join(&file), MediaFile::video(&stem(&file), &file), Place::Loose));
    }
    found
}

/// A file's name without its extension: the title of a video the player put in a folder.
fn stem(file: &str) -> String {
    Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Removes the file `path`, which is ours (a card's old art): one left behind only takes room.
fn remove_ours(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(path = %path.display(), error = %e, "could not remove a card's old file");
    }
}

/// The names of the plain files in `dir`.
fn files_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The one video in `dir`, a folder with no card: none when it has more than one, or a part
/// file of a download on its way.
fn only_video(dir: &Path) -> Option<String> {
    let files = files_in(dir);
    if files.iter().any(|f| f.ends_with(".part")) {
        return None;
    }
    let mut videos = files.into_iter().filter(|f| media_file::is_video_name(f));
    let one = videos.next()?;
    videos.next().is_none().then_some(one)
}

fn io(e: std::io::Error) -> CoreError {
    CoreError::Io(e.to_string())
}

/// Writes the card of `item` with `change` made to it, and returns its folder. A loose file
/// moves first into a new folder of its own beside it.
fn change(item: &Item, change: impl FnOnce(&mut MediaFile)) -> CoreResult<PathBuf> {
    let mut card = item.card.clone();
    if card.title.trim().is_empty() {
        card.title = item.title();
    }
    let dir = match item.place {
        Place::Card | Place::Bare => item.path.clone(),
        Place::Loose => {
            let parent = item.path.parent().ok_or_else(|| CoreError::Invalid(format!("{} has no folder", item.id)))?;
            let file = card.file.clone().unwrap_or_default();
            let dir = media_file::new_folder(parent, &item.title()).map_err(io)?;
            if let Err(e) = std::fs::rename(&item.path, dir.join(&file)) {
                // The new folder is empty: nothing of the player's goes with it.
                if let Err(left) = std::fs::remove_dir(&dir) {
                    tracing::debug!(dir = %dir.display(), error = %left, "an empty video folder stays");
                }
                return Err(io(e));
            }
            dir
        }
    };
    change(&mut card);
    media_file::write(&dir, &card, &[]).map_err(io)?;
    Ok(dir)
}

/// Marks `id` a favorite, or not.
pub(crate) fn favorite(shelf: &Shelf, id: &str, on: bool) -> CoreResult<()> {
    change(shelf.find(id)?, |card| card.favorite = on).map(drop)
}

/// Keeps in `id`'s card where Play resumes, when it was watched (`now`, in seconds since 1970),
/// and the video's length when the card has none.
pub(crate) fn keep_place(
    shelf: &Shelf,
    id: &str,
    position: Option<f64>,
    duration: Option<f64>,
    now: u64,
) -> CoreResult<()> {
    change(shelf.find(id)?, |card| {
        card.position = position;
        card.watched = Some(now);
        if card.seconds.is_none() {
            card.seconds = duration.map(|d| d.round() as u64);
        }
    })
    .map(drop)
}

/// Keeps the place `position` on the card in the folder `dir`, as [`keep_place`] does, for a
/// card the shelf may not hold yet: a video's download just wrote it.
pub(crate) fn keep_place_in(dir: &Path, position: Option<f64>, duration: Option<f64>) -> CoreResult<()> {
    let mut card = media_file::read(dir).ok_or_else(|| CoreError::Invalid(format!("{} has no card", dir.display())))?;
    card.position = position;
    if card.seconds.is_none() {
        card.seconds = duration.map(|d| d.round() as u64);
    }
    media_file::write(dir, &card, &[]).map_err(io)
}

/// Gives `id` the title `title`: in its card only, its folder keeps its name.
pub(crate) fn set_title(shelf: &Shelf, id: &str, title: &str) -> CoreResult<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(CoreError::Invalid("a title can't be empty".into()));
    }
    change(shelf.find(id)?, |card| card.title = title.to_owned()).map(drop)
}

/// Makes the picture `bytes` the cover or the background of `id`'s card.
pub(crate) fn set_art(shelf: &Shelf, id: &str, kind: crate::game_file::ArtKind, bytes: Vec<u8>) -> CoreResult<()> {
    use crate::game_file::ArtKind;
    if !matches!(kind, ArtKind::Cover | ArtKind::Background) {
        return Err(CoreError::Invalid("a video's card has a cover and a background only".into()));
    }
    let item = shelf.find(id)?;
    let path = crate::game_file::art_path(kind, &bytes)
        .ok_or_else(|| CoreError::Invalid("that file is not a picture: a PNG, JPEG or WebP".into()))?;
    let dir = change(item, |_| {})?;
    let mut card = media_file::read(&dir).unwrap_or_else(|| item.card.clone());
    let old = if kind == ArtKind::Cover {
        card.art.cover.replace(path.clone())
    } else {
        card.art.background.replace(path.clone())
    };
    media_file::write(&dir, &card, &[(path.clone(), bytes)]).map_err(io)?;
    // A picture of another type had another name: it goes.
    if let Some(old) = old.filter(|old| old != &path) {
        remove_ours(&dir.join(old));
    }
    Ok(())
}

/// Keeps in `id`'s card what the search for its art found ([`crate::media_art`]): `poster` as
/// its cover, `background` when it has none, and `matched`. A card that has a cover or a match
/// by now keeps them: the player's cover is never replaced. A loose file is not changed.
pub(crate) fn set_found(
    shelf: &Shelf,
    id: &str,
    matched: media_file::ArtMatch,
    poster: Option<Vec<u8>>,
    background: Option<Vec<u8>>,
) -> CoreResult<()> {
    use crate::game_file::{ArtKind, art_path};
    let item = shelf.find(id)?;
    if item.place == Place::Loose {
        return Err(CoreError::Invalid(format!("{} is a loose file", item.id)));
    }
    let read = media_file::read(&item.path);
    if read.is_none() && item.path.join(media_file::FILE).exists() {
        // A card of a later format, or one that doesn't read: it isn't written over.
        return Err(CoreError::Invalid(format!("{}'s card doesn't read", item.id)));
    }
    let mut card = read.unwrap_or_else(|| item.card.clone());
    if card.art.cover.is_some() || card.art_match.is_some() {
        return Ok(());
    }
    if card.title.trim().is_empty() {
        card.title = item.title();
    }
    let mut art = Vec::new();
    if let Some((path, bytes)) = poster.and_then(|b| Some((art_path(ArtKind::Cover, &b)?, b))) {
        card.art.cover = Some(path.clone());
        art.push((path, bytes));
    }
    if card.art.background.is_none()
        && let Some((path, bytes)) = background.and_then(|b| Some((art_path(ArtKind::Background, &b)?, b)))
    {
        card.art.background = Some(path.clone());
        art.push((path, bytes));
    }
    card.art_match = Some(matched);
    media_file::write(&item.path, &card, &art).map_err(io)
}

/// Moves the video `id` into the group `group`, or out of its group into its videos folder.
pub(crate) fn move_to(shelf: &Shelf, id: &str, group: Option<&str>) -> CoreResult<()> {
    let video = shelf.find(id)?;
    if video.card.kind != Kind::Video {
        return Err(CoreError::Invalid("a group can't go into a group".into()));
    }
    let into = match group {
        Some(group) => {
            let group = shelf.find_group(group)?;
            if group.root != video.root {
                return Err(CoreError::Invalid(format!(
                    "{} is in another videos folder: a video goes only into a group of its own folder",
                    group.title()
                )));
            }
            group.path.clone()
        }
        None => shelf.roots[video.root].path.clone(),
    };
    if video.group.as_deref() == group {
        return Ok(());
    }
    let dir = change(video, |_| {})?;
    let target = media_file::free_folder(&into, &dir.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
    std::fs::rename(&dir, &target).map_err(io)
}

/// Makes the group `title` in the videos folder of `video`, else in the first, and moves
/// `video` into it.
pub(crate) fn new_group(shelf: &Shelf, title: &str, video: Option<&str>) -> CoreResult<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(CoreError::Invalid("a group needs a title".into()));
    }
    let at = match video {
        Some(id) => shelf.find(id)?.root,
        None => 0,
    };
    let root = shelf.roots.get(at).ok_or_else(|| CoreError::Invalid("there is no videos folder".into()))?;
    let dir = media_file::new_folder(&root.path, title).map_err(io)?;
    if let Err(e) = media_file::write(&dir, &MediaFile::group(title), &[]) {
        // The new folder is empty: nothing of the player's goes with it.
        if let Err(left) = std::fs::remove_dir(&dir) {
            tracing::debug!(dir = %dir.display(), error = %left, "an empty group folder stays");
        }
        return Err(io(e));
    }
    let Some(video) = video else { return Ok(()) };
    let id = dir.to_string_lossy().into_owned();
    let mut with_group = shelf.clone();
    with_group.groups.push(Item {
        id: id.clone(),
        path: dir,
        root: at,
        card: MediaFile::group(title),
        place: Place::Card,
        group: None,
        size: None,
        modified: None,
    });
    move_to(&with_group, video, Some(&id))
}

/// Moves the videos of the group `id` out into its videos folder, then takes away its card and
/// its art. Its folder goes when nothing else is in it.
pub(crate) fn delete_group(shelf: &Shelf, id: &str) -> CoreResult<()> {
    let group = shelf.find_group(id)?;
    for video in shelf.members(id) {
        move_to(shelf, &video.id, None)?;
    }
    take_away(group)
}

/// Deletes the videos of the group `id` from the disk ([`delete_video`]), then takes away the
/// group as [`delete_group`] does.
pub(crate) fn delete_group_with_videos(shelf: &Shelf, id: &str) -> CoreResult<()> {
    let group = shelf.find_group(id)?;
    for video in shelf.members(id) {
        delete_video(shelf, &video.id)?;
    }
    take_away(group)
}

/// Takes away the group's card and its art. Its folder goes when nothing else is in it.
fn take_away(group: &Item) -> CoreResult<()> {
    for art in [&group.card.art.cover, &group.card.art.background].into_iter().flatten() {
        remove_ours(&group.path.join(art));
    }
    // Not `remove_dir_all`: a file the player put there stays, and its folder with it. A folder
    // that isn't empty failing to go is that case.
    if let Err(e) = std::fs::remove_dir(group.path.join(ART_DIR))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(group = %group.id, error = %e, "the group's art folder stays");
    }
    std::fs::remove_file(group.path.join(media_file::FILE)).map_err(io)?;
    if let Err(e) = std::fs::remove_dir(&group.path) {
        tracing::debug!(group = %group.id, error = %e, "the group's folder stays, with the player's files");
    }
    Ok(())
}

/// Deletes the video `id` from the disk: its file, its card and the card's pictures. Its folder
/// goes when nothing else is in it: a file the player put there stays, and its folder with it.
pub(crate) fn delete_video(shelf: &Shelf, id: &str) -> CoreResult<()> {
    let video = shelf.find(id)?;
    if video.place == Place::Loose {
        return std::fs::remove_file(&video.path).map_err(io);
    }
    // The card names its file: a name in the video's folder, never a path out of it.
    let name = video.card.file.as_deref().unwrap_or_default();
    if name.is_empty() || Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
        return Err(CoreError::Invalid(format!(
            "{} names no video file in its folder",
            crate::display::part(&video.title())
        )));
    }
    std::fs::remove_file(video.path.join(name)).map_err(io)?;
    for art in [&video.card.art.cover, &video.card.art.background].into_iter().flatten() {
        remove_ours(&video.path.join(art));
    }
    if let Err(e) = std::fs::remove_dir(video.path.join(ART_DIR))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(video = %video.id, error = %e, "the video's art folder stays");
    }
    remove_ours(&video.path.join(media_file::FILE));
    if let Err(e) = std::fs::remove_dir(&video.path) {
        tracing::debug!(video = %video.id, error = %e, "the video's folder stays, with the player's files");
    }
    Ok(())
}

/// The folder of the item `id`, to open: a group's or a video's own, else the folder a loose
/// video file is in.
pub(crate) fn folder_of(shelf: &Shelf, id: &str) -> CoreResult<PathBuf> {
    let item = shelf.find(id)?;
    if item.place != Place::Loose {
        return Ok(item.path.clone());
    }
    Ok(item.path.parent().map_or_else(|| shelf.roots[item.root].path.clone(), Path::to_path_buf))
}

/// The file of the video `id`, to play.
pub(crate) fn file_of(shelf: &Shelf, id: &str) -> CoreResult<PathBuf> {
    let video = shelf.find(id)?;
    if video.place == Place::Loose {
        return Ok(video.path.clone());
    }
    let file = video.card.file.as_deref().filter(|f| !f.is_empty());
    let file = file
        .ok_or_else(|| CoreError::Invalid(format!("{} names no video file", crate::display::part(&video.title()))))?;
    Ok(video.path.join(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(path: &Path) -> Vec<Root> {
        vec![Root { plugin: PluginId::new("shelf").unwrap(), index: 0, path: path.to_path_buf() }]
    }

    #[test]
    fn a_folder_of_a_download_on_its_way_shows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let coming = dir.path().join("Coming");
        std::fs::create_dir(&coming).unwrap();
        std::fs::write(coming.join("coming.mp4"), b"v").unwrap();
        assert_eq!(scan(root(dir.path()), &[]).videos.len(), 1, "a folder with one video");
        assert!(scan(root(dir.path()), std::slice::from_ref(&coming)).is_empty(), "a download's");
        std::fs::write(coming.join("other.mp4.part"), b"v").unwrap();
        assert!(scan(root(dir.path()), &[]).is_empty(), "a part file");
    }

    #[test]
    fn the_saved_links_include_a_group_s_videos_one_level_deep() {
        let dir = tempfile::tempdir().unwrap();
        let video = |at: &Path, link: &str| {
            std::fs::create_dir_all(at).unwrap();
            let mut card = MediaFile::video("x", "x.mp4");
            card.source = Some(media_file::Source { link: link.into(), ..media_file::Source::default() });
            media_file::write(at, &card, &[]).unwrap();
        };
        video(&dir.path().join("A"), "https://t.me/a/1");
        let group = dir.path().join("G");
        std::fs::create_dir(&group).unwrap();
        media_file::write(&group, &MediaFile::group("G"), &[]).unwrap();
        video(&group.join("B"), "https://t.me/b/2");
        video(&group.join("B").join("Deeper"), "https://t.me/c/3");
        let links: Vec<String> = scan(root(dir.path()), &[]).links().into_iter().collect();
        assert_eq!(links, ["https://t.me/a/1", "https://t.me/b/2"]);
    }

    #[test]
    fn found_art_fills_a_card_once_and_never_replaces_the_player_s_cover() {
        let dir = tempfile::tempdir().unwrap();
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1];
        let (a, b) = (dir.path().join("A"), dir.path().join("B"));
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("show.s01e01.mkv"), b"v").unwrap();
        std::fs::create_dir(&b).unwrap();
        let mut own = MediaFile::video("B", "b.mp4");
        own.art.cover = Some("launcher_art/cover.png".into());
        media_file::write(&b, &own, &[]).unwrap();
        let shelf = scan(root(dir.path()), &[]);
        let found = media_file::ArtMatch { tvmaze: Some(5), ..Default::default() };
        let (a_id, b_id) = (a.to_string_lossy(), b.to_string_lossy());
        set_found(&shelf, &a_id, found.clone(), Some(jpeg.clone()), Some(jpeg.clone())).unwrap();
        let card = media_file::read(&a).unwrap();
        assert_eq!(card.art.cover.as_deref(), Some("launcher_art/cover.jpg"), "a folder with no card gets one");
        assert_eq!(card.art.background.as_deref(), Some("launcher_art/background.jpg"));
        assert_eq!(card.art_match, Some(found.clone()));
        assert_eq!(card.file.as_deref(), Some("show.s01e01.mkv"));
        set_found(&shelf, &b_id, found, Some(jpeg), None).unwrap();
        let card = media_file::read(&b).unwrap();
        assert_eq!(card.art.cover.as_deref(), Some("launcher_art/cover.png"), "the player's cover stays");
        assert_eq!(card.art_match, None);
    }

    #[test]
    fn a_deleted_video_takes_its_file_card_and_pictures_and_leaves_the_player_s_files() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("A"), dir.path().join("B"), dir.path().join("C"));
        for (folder, name) in [(&a, "a.mp4"), (&b, "b.mp4")] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join(name), b"v").unwrap();
            let mut card = MediaFile::video(name, name);
            card.art.cover = Some("launcher_art/cover.jpg".into());
            media_file::write(folder, &card, &[("launcher_art/cover.jpg".into(), vec![1])]).unwrap();
        }
        std::fs::write(b.join("notes.txt"), b"mine").unwrap();
        std::fs::create_dir(&c).unwrap();
        std::fs::write(dir.path().join("x.mp4"), b"v").unwrap();
        media_file::write(&c, &MediaFile::video("C", "../x.mp4"), &[]).unwrap();
        std::fs::write(dir.path().join("loose.mkv"), b"v").unwrap();
        let shelf = scan(root(dir.path()), &[]);
        delete_video(&shelf, &a.to_string_lossy()).unwrap();
        assert!(!a.exists(), "nothing else was in its folder");
        delete_video(&shelf, &b.to_string_lossy()).unwrap();
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1, "the player's file stays");
        assert!(b.join("notes.txt").is_file());
        assert!(delete_video(&shelf, &c.to_string_lossy()).is_err(), "a path out of its folder");
        assert!(dir.path().join("x.mp4").is_file());
        delete_video(&shelf, &dir.path().join("loose.mkv").to_string_lossy()).unwrap();
        assert!(!dir.path().join("loose.mkv").exists());
    }

    #[test]
    fn a_move_into_the_same_place_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        std::fs::create_dir(&a).unwrap();
        media_file::write(&a, &MediaFile::video("A", "a.mp4"), &[]).unwrap();
        let shelf = scan(root(dir.path()), &[]);
        move_to(&shelf, &a.to_string_lossy(), None).unwrap();
        assert!(a.join(media_file::FILE).is_file());
    }
}
