//! Game installs from Switch game files: a download's `.nsp`, `.nsz`, `.xci`, `.xcz` and `.nup`
//! files, or one such file. Each game goes in a folder of its own, `Switch/<title>`, with
//! the game's update and DLC files beside it. A download with several games installs each one,
//! with the update and DLC files whose title id is that game's ([`by_game`]). The files are copied as they are, Lichii reads
//! them with the player's keys, but for a solid NSZ: Lichii plays only NSZs compressed in
//! blocks, so a solid one is made back into its NSP ([`crate::nsz`]).

use std::sync::Arc;

use emulator_kit::fail::{Context, Result};
use emulator_kit::game_install::{self, Part};
use emulator_kit::games::{is_switch_file, switch_file};
use emulator_kit::installs::{self, DownloadFile, Entry, HostTree, Tree};
use emulator_kit::read_at::HostFile;
use launcher_api::*;

use crate::nsz::Plan;
use crate::{FOLDER, Lichii};

/// The files to install, with each solid NSZ made back into its NSP.
struct SwitchFiles {
    files: HostTree,
    /// Each file that is an NSZ, by index: where its NCZs are read from.
    nsz: Vec<Option<HostFile>>,
    /// Each NSZ's NSP, from the last [`Tree::entries`]; `None` for a file copied as it is.
    plans: Vec<Option<Plan>>,
}

impl SwitchFiles {
    /// Call it from async code: the NSZs are read later, from blocking code.
    fn new(folders: Arc<dyn Folders>, files: Vec<DownloadFile>) -> Self {
        let nsz = files
            .iter()
            .map(|f| {
                let is_nsz = f.rel.to_ascii_lowercase().ends_with(".nsz");
                is_nsz.then(|| HostFile::new(folders.clone(), f.path.clone(), f.size))
            })
            .collect();
        Self { files: HostTree::of(folders, files), nsz, plans: Vec::new() }
    }
}

impl Tree for SwitchFiles {
    fn entries(&mut self, cancel: &dyn Fn() -> Result<()>) -> Result<Vec<Entry>> {
        let mut entries = self.files.entries(cancel)?;
        self.plans.clear();
        for (entry, nsz) in entries.iter_mut().zip(&self.nsz) {
            let plan = match nsz {
                Some(file) => Plan::of(file).with_context(|| format!("Read {}", entry.path))?,
                None => None,
            };
            if let Some(plan) = &plan {
                entry.size = plan.size();
                if plan.all_nca()
                    && let Some(stem) = entry.path.get(..entry.path.len() - 4)
                {
                    entry.path = format!("{stem}.nsp");
                }
            }
            self.plans.push(plan);
        }
        Ok(entries)
    }

    fn copy(&mut self, index: usize, sink: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        match (self.plans.get(index), self.nsz.get(index)) {
            (Some(Some(plan)), Some(Some(file))) => plan.write(file, sink, &|| Ok(())),
            _ => self.files.copy(index, sink),
        }
    }
}

/// The file name of `path`.
fn file_name(path: &HostPath) -> String {
    path.path.file_name().unwrap_or_default().to_owned()
}

/// The Switch files to install from `source`, each named by its own file name, by game: the
/// game's title and its files. A download with no game, or with two files of one name in
/// different folders, is refused.
async fn files(folders: &dyn Folders, source: &HostPath) -> PluginResult<Vec<(String, Vec<DownloadFile>)>> {
    let files: Vec<DownloadFile> = match installs::Download::scan(folders, source).await? {
        Some(download) => download
            .files
            .into_iter()
            .filter(|f| is_switch_file(&f.rel))
            .map(|f| DownloadFile { rel: file_name(&f.path), ..f })
            .collect(),
        None => {
            let size = installs::file_size(folders, source).await?;
            vec![DownloadFile { path: source.clone(), rel: file_name(source), size }]
        }
    };
    let mut names = std::collections::HashSet::new();
    if let Some(twice) = files.iter().find(|f| !names.insert(f.rel.to_ascii_lowercase())) {
        return Err(PluginError::InvalidInput(format!(
            "Two files are named {} in {}; choose a single release folder",
            twice.rel, source.path
        )));
    }
    let games: Vec<String> = files.iter().filter_map(|f| switch_file(&f.rel).map(|(title, ..)| title)).collect();
    match games.as_slice() {
        [] => Err(PluginError::InvalidInput(format!(
            "{} holds no Switch game file (.nsp, .nsz, .xci, .xcz or .nup) to install",
            source.path
        ))),
        [title] => Ok(vec![(title.clone(), files)]),
        _ => by_game(files),
    }
}

/// The base game's title id of a Switch file, from the `[0100ABCDEF012000]` tag in its name:
/// a game's own, an update's (the game's with `800` at the end), or a DLC's (the game's plus
/// `1000`, with its own number in the last three digits). `None` without such a tag.
fn base_title_id(name: &str) -> Option<u64> {
    let id = name
        .split('[')
        .skip(1)
        .filter_map(|g| g.split_once(']').map(|(g, _)| g.trim()))
        .find(|g| g.len() == 16 && g.chars().all(|c| c.is_ascii_hexdigit()))?;
    let id = u64::from_str_radix(id, 16).ok()?;
    Some(match id & 0xFFF {
        0 | 0x800 => id & !0xFFF,
        _ => (id & !0xFFF).checked_sub(0x1000)?,
    })
}

/// A download's files with several games, by game: each game's title, then its file, update and
/// DLC files, matched by title id. Two games of one title, a game without a title id, or an
/// update or DLC for no game in the download is refused: it can't tell where it goes.
fn by_game(files: Vec<DownloadFile>) -> PluginResult<Vec<(String, Vec<DownloadFile>)>> {
    let mut games: Vec<(u64, String, Vec<DownloadFile>)> = Vec::new();
    for file in &files {
        let Some((title, ..)) = switch_file(&file.rel) else { continue };
        let Some(id) = base_title_id(&file.rel) else {
            return Err(PluginError::InvalidInput(format!(
                "{} has no title id in its name, so its update and DLC files can't be told apart; \
                 install one game at a time",
                file.rel
            )));
        };
        if games.iter().any(|(_, t, _)| t.eq_ignore_ascii_case(&title)) {
            return Err(PluginError::InvalidInput(format!(
                "Two files hold the game {title}; choose a single release folder"
            )));
        }
        games.push((id, title, Vec::new()));
    }
    for file in files {
        let game = base_title_id(&file.rel).and_then(|id| games.iter_mut().find(|(g, ..)| *g == id));
        let Some((.., own)) = game else {
            return Err(PluginError::InvalidInput(format!(
                "{} is for no game in this download; install one game at a time",
                file.rel
            )));
        };
        own.push(file);
    }
    Ok(games.into_iter().map(|(_, title, files)| (title, files)).collect())
}

#[async_trait]
impl GameInstaller for Lichii {
    async fn candidates(&self) -> PluginResult<Vec<Installable>> {
        self.emu.candidates().await
    }

    async fn begin(&self, source: &HostPath, job: Arc<dyn InstallJob>) -> PluginResult<HostPath> {
        let folders = self.emu.host().folders.clone();
        let games = files(folders.as_ref(), source).await?;
        let base = installs::games_folder(folders.as_ref(), job.as_ref(), FOLDER).await?;
        let mut parts = Vec::with_capacity(games.len());
        for (title, files) in games {
            let dest = base.join(&title)?;
            let tree = SwitchFiles::new(folders.clone(), files);
            parts.push(Part::new(dest, title, Box::new(tree)));
        }
        game_install::install(folders, job, parts).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> DownloadFile {
        DownloadFile { path: HostPath::new("packages", 0, RelPath::new(name).unwrap()), rel: name.into(), size: 1 }
    }

    fn names(games: &[(String, Vec<DownloadFile>)]) -> Vec<(&str, Vec<&str>)> {
        games.iter().map(|(t, f)| (t.as_str(), f.iter().map(|f| f.rel.as_str()).collect())).collect()
    }

    #[test]
    fn an_update_and_a_dlc_have_their_game_s_title_id() {
        assert_eq!(base_title_id("A [01001DC025BC4000][v0].nsz"), Some(0x01001DC025BC4000));
        assert_eq!(base_title_id("A [01001DC025BC4800][v196608].nsz"), Some(0x01001DC025BC4000));
        assert_eq!(base_title_id("A DLC [01001DC025BC5003][v0].nsp"), Some(0x01001DC025BC4000));
        assert_eq!(base_title_id("A Update.nsp"), None);
    }

    /// The Toy Story pack: two games, each with its update.
    #[test]
    fn a_download_with_two_games_installs_each_with_its_own_update() {
        let games = by_game(vec![
            file("Toy Story 3 Complete edition [01001DC025BC4000][v0] (7.40 GB).nsz"),
            file("Toy Story 3 Complete edition [01001DC025BC4800][v196608] (0.15 GB).nsz"),
            file("Toy Story Retro Roundup [0100F98025BC0000][v0] (5.97 GB).nsz"),
            file("Toy Story Retro Roundup [0100F98025BC0800][v262144] (0.42 GB).nsz"),
        ])
        .unwrap();
        assert_eq!(
            names(&games),
            [
                (
                    "Toy Story 3 Complete edition",
                    vec![
                        "Toy Story 3 Complete edition [01001DC025BC4000][v0] (7.40 GB).nsz",
                        "Toy Story 3 Complete edition [01001DC025BC4800][v196608] (0.15 GB).nsz",
                    ]
                ),
                (
                    "Toy Story Retro Roundup",
                    vec![
                        "Toy Story Retro Roundup [0100F98025BC0000][v0] (5.97 GB).nsz",
                        "Toy Story Retro Roundup [0100F98025BC0800][v262144] (0.42 GB).nsz",
                    ]
                ),
            ]
        );
    }

    #[test]
    fn a_file_that_fits_no_game_of_several_is_refused() {
        let two = || vec![file("A [0100000000010000][v0].nsp"), file("B [0100000000020000][v0].nsp")];
        let mut stray = two();
        stray.push(file("C [0100000000030800][v65536].nsp"));
        assert!(by_game(stray).is_err(), "an update for a game not in the download");
        let mut untagged = two();
        untagged.push(file("A Update.nsp"));
        assert!(by_game(untagged).is_err(), "an update without a title id");
        assert!(by_game(vec![file("A.nsp"), file("B [0100000000020000][v0].nsp")]).is_err(), "a game without one");
    }
}
