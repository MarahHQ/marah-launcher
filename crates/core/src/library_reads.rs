//! The core's side of the library: it asks the plugins for the games, their badges, details and
//! metadata, and hands the answers to the library subsystem ([`crate::library`]). A read
//! crosses areas (the emulators' builds, notices, the selection), so it is a flow: a free
//! function over the core. The catalogs' reads are in [`crate::catalog_reads`].

use std::collections::HashMap;

use launcher_api::{Capability, ConfigScope, Event, GameKey, PageRequest, PluginId, Provided, SlotId, SlotRequest};
use serde_json::Value;

use crate::CoreResult;
use crate::app::{Core, Route};
use crate::changes::Area;
use crate::error::require;
use crate::library::{Detail, Entry, GameSettings, InstalledOffer};
use crate::releases::Offer;

/// How many games the store is asked about at once.
const DESCRIBE_AT_ONCE: usize = 6;
/// The longest the boot waits for the store's descriptions.
const BOOT_DESCRIBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The offer each of the `library`'s installed games is, with the offer's cover.
pub(crate) fn installed_offers<'a>(
    core: &Core,
    library: impl IntoIterator<Item = &'a Entry>,
    offers: &[Offer],
) -> Vec<InstalledOffer> {
    // Collected first: the games outlive the snapshots read here.
    let library: Vec<&Entry> = library.into_iter().collect();
    let (snapshot, torrents, installs) =
        (core.library().snapshot(), core.torrents().snapshot(), core.installs().snapshot());
    crate::ownership::Ownership::over(library, &snapshot, &torrents.jobs, &installs).installed_offers(offers)
}

/// The library's scans, one at a time: a scan asked for while one runs waits, and the scans
/// asked for meanwhile all wait for one pass, which starts after them.
#[derive(Default)]
pub(crate) struct Scans {
    one: tokio::sync::Mutex<()>,
    /// How many scans were asked for, and how many of those a pass that ended covered.
    asked: std::sync::atomic::AtomicU64,
    covered: std::sync::atomic::AtomicU64,
}

/// Reads the library again: every game folder, with the stores. A scan asked for while another
/// runs waits for one more pass, shared with every scan asked for meanwhile: two quick adds make
/// at most one more pass, not two at once.
pub(crate) async fn refresh_library(core: &Core) -> CoreResult<()> {
    use std::sync::atomic::Ordering::SeqCst;
    let scans = &core.inner.scans;
    let mine = scans.asked.fetch_add(1, SeqCst) + 1;
    let _one = scans.one.lock().await;
    if scans.covered.load(SeqCst) >= mine {
        return Ok(());
    }
    let covers = scans.asked.load(SeqCst);
    let read = read_library(core).await;
    scans.covered.fetch_max(covers, SeqCst);
    read
}

/// [`scan`] in the background.
pub(crate) fn scan_soon(core: &Core, folders: Vec<std::path::PathBuf>) {
    let core = core.clone();
    tokio::spawn(async move { scan(&core, folders).await });
}

/// Scans (see [`refresh_library`]) for the game folders `folders` that came (added, or their
/// drive back), or for every folder when it is empty. Each of `folders` says "Scanning…" until
/// the scan ends; then a notice says how many games came. A command that waits for it holds no
/// input: the app runs each command on its own.
pub(crate) async fn scan(core: &Core, folders: Vec<std::path::PathBuf>) {
    if !folders.is_empty() {
        core.state().scanning.extend(folders.iter().cloned());
        core.changed(Area::Settings);
    }
    let before: std::collections::HashSet<GameKey> =
        core.library().snapshot().library().map(|e| e.key.clone()).collect();
    if let Err(e) = refresh_library(core).await {
        tracing::warn!(error = %e, "the game folders weren't scanned");
    }
    if folders.is_empty() {
        return;
    }
    {
        let mut state = core.state();
        for folder in &folders {
            state.scanning.remove(folder);
        }
    }
    let came = core.library().snapshot().library().filter(|e| !before.contains(&e.key)).count();
    if came > 0 {
        let s = if came == 1 { "" } else { "s" };
        core.notices().info(format!("{came} game{s} found"));
        core.changed(Area::Notices);
    }
    core.changed(Area::Settings);
}

async fn read_library(core: &Core) -> CoreResult<()> {
    core.library().start_loading();
    // The first read of a run: the game folders' drives mount before the games are read.
    if !core.library().booted() {
        crate::drives::mount_game_drives(core).await;
    }
    let kernel = core.kernel();
    move_old_names(core).await;
    let mut library = Vec::new();
    let mut badges = HashMap::new();
    for (plugin, provided) in core.providers(Capability::Catalog).await {
        let catalog = provided.catalog.expect("declared and checked at init");
        let listed = {
            // The plugin goes through its game folders.
            let _turn = core.disk_turn().await;
            kernel.guard(&plugin, "catalog.list", catalog.list(PageRequest::ALL)).await
        };
        let page = match listed {
            Ok(page) => page,
            Err(e) => {
                core.notices().problem(e.to_string());
                continue;
            }
        };
        for summary in page.items {
            // A console the player turned off: its games stay on disk, out of the app.
            if !kernel.shows(&plugin, &summary.platform) {
                continue;
            }
            let key = GameKey::new(plugin.clone(), summary.id.clone());
            if let Some(slots) = &provided.slots {
                let request = SlotRequest { slot: SlotId::GameBadge, game: Some(summary.id.clone()) };
                match kernel.guard(&plugin, "slots.items", slots.items(&request)).await {
                    Ok(items) => {
                        badges.insert(key.clone(), items);
                    }
                    Err(e) => core.notices().problem(e.to_string()),
                }
            }
            library.push(Entry { key, summary });
        }
    }
    let away = crate::drives::away_games(core, &library).await;
    library.extend(away);
    crate::library::sort_by_title(&mut library);
    // The home screen shows the selected game with its details. With no selection, or one
    // that is gone, the first game is selected, so the first screen is a whole one. The
    // selection changes before the games do, so a reader that sees the new games sees it.
    let first = {
        let mut state = core.state();
        let selected = state.stack.selected_on(&Route::Home);
        let kept = selected.is_some_and(|s| library.iter().any(|e| &e.key == s));
        if kept {
            None
        } else {
            let first = library.first().map(|e| e.key.clone());
            state.stack.select_on(&Route::Home, first.clone());
            first
        }
    };
    let installed = installed_offers(core, &library, &core.library().snapshot().offers);
    core.library().set_library(library, badges, installed);
    kernel.events().publish(Event::LibraryChanged);
    // The games' own files first: a game with one needs no store.
    crate::game_files::read_files(core).await;
    core.changed(Area::Library);
    if let Some(game) = first
        && core.library().snapshot().detail(&game).is_none()
    {
        if let Err(e) = load_detail(core, &game).await {
            core.library().detail_failed(&game);
            core.notices().problem(e.to_string());
        }
        core.changed(Area::Library);
    }
    if core.library().booted() {
        // Later loads: the store's art and the details, all in the background.
        let core = core.clone();
        tokio::spawn(async move {
            describe_library(&core).await;
            read_all_details(&core).await;
            crate::game_files::write_missing(&core).await;
        });
        return Ok(());
    }
    // The first load of a run is the boot: the emulators' builds for the boot
    // checklist, and the store's art and details, so Home opens whole. A slow network
    // doesn't hold it for more than BOOT_DESCRIBE_LIMIT.
    crate::emulator_builds::refresh_emulators(core).await;
    // The emulators' installs and the plugins' work at the start, which the boot screen shows.
    crate::startup::start(core).await;
    if core.ports().clock.timeout(BOOT_DESCRIBE_LIMIT, describe_library(core)).await.is_none() {
        tracing::info!("the store's descriptions are slow: Home opens without the rest");
        let core = core.clone();
        tokio::spawn(async move { describe_library(&core).await });
    }
    core.library().set_booted();
    let core = core.clone();
    tokio::spawn(async move {
        // The catalogs, read once a run, after Home is up.
        if !core.library().has_catalogs() {
            crate::catalog_reads::refresh_releases(&core).await;
        }
        read_all_details(&core).await;
        crate::game_files::write_missing(&core).await;
    });
    Ok(())
}

/// Asks the metadata plugins about every game they haven't described yet.
async fn describe_library(core: &Core) {
    core.library().set_describing(Some((0, 0)));
    let todo: Vec<(GameKey, launcher_api::GameRef)> = {
        let library = core.library().snapshot();
        library
            .library()
            .filter(|e| library.meta(&e.key).is_none())
            .filter_map(|e| {
                let title_id = e.summary.title_id.clone()?;
                Some((
                    e.key.clone(),
                    launcher_api::GameRef {
                        platform: e.summary.platform.clone(),
                        title_id,
                        content_id: e.summary.content_id.clone().unwrap_or_default(),
                        title: e.summary.title.clone(),
                        region: String::new(),
                    },
                ))
            })
            .collect()
    };
    let described = describe_with(core, todo, true).await;
    core.library().set_described(described);
}

/// Asks the metadata plugins about these games, and keeps what they say.
pub(crate) async fn describe(core: &Core, todo: Vec<(GameKey, launcher_api::GameRef)>) {
    describe_with(core, todo, false).await;
}

/// `false` when no plugin describes games. `boot` counts the answers for the boot screen.
async fn describe_with(core: &Core, todo: Vec<(GameKey, launcher_api::GameRef)>, boot: bool) -> bool {
    let providers: Vec<_> = core
        .providers(Capability::Metadata)
        .await
        .into_iter()
        .filter_map(|(plugin, provided)| provided.metadata.map(|m| (plugin, m)))
        .collect();
    if providers.is_empty() {
        return false;
    }
    // Six at a time.
    let total = todo.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let providers = &providers;
    let answers = futures::stream::iter(todo.into_iter().map(|(key, game)| async move {
        let mut failed = false;
        for (plugin, metadata) in providers {
            match core.kernel().guard(plugin, "metadata.describe", metadata.describe(&game)).await {
                Ok(Some(found)) => return (key, Some((plugin.clone(), found)), false),
                Ok(None) => {}
                Err(e) => {
                    failed = true;
                    tracing::info!(plugin_id = %plugin, error = %e, "could not describe a game");
                }
            }
        }
        (key, None, failed)
    }));
    let mut answers = futures::StreamExt::buffer_unordered(answers, DESCRIBE_AT_ONCE);
    while let Some((key, found, failed)) = futures::StreamExt::next(&mut answers).await {
        let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let library = core.library();
        library.described(&key, found, failed);
        if boot {
            library.set_describing(Some((n, total)));
        }
        library.set_task(Some(format!("Downloading game art {n}/{total}")));
    }
    core.library().set_task(None);
    true
}

/// Reads every game's details, for the Library's sizes.
async fn read_all_details(core: &Core) {
    let keys: Vec<GameKey> = {
        let library = core.library().snapshot();
        library.library().map(|e| e.key.clone()).filter(|k| library.detail(k).is_none()).collect()
    };
    for (n, key) in keys.iter().enumerate() {
        core.library().set_task(Some(format!("Reading game details {}/{}", n + 1, keys.len())));
        if load_detail(core, key).await.is_err() {
            core.library().detail_failed(key);
        }
    }
    core.library().set_task(None);
}

/// An offer's details, with its releases whole from the release store (ADR 0008).
async fn load_offer_detail(core: &Core, offer: crate::releases::Offer) -> CoreResult<()> {
    let store = core.kernel().ports().releases.clone();
    let ids: Vec<String> = offer.releases.iter().map(|r| r.id.clone()).collect();
    let catalog = offer.catalog.clone();
    let releases = tokio::task::spawn_blocking(move || {
        store.releases(&catalog, &ids.iter().map(String::as_str).collect::<Vec<_>>())
    })
    .await
    .map_err(|e| crate::CoreError::Invalid(e.to_string()))?;
    let detail = crate::catalog_reads::offer_detail(core, &offer, releases);
    core.library().set_detail(&offer.entry.key, detail, None);
    Ok(())
}

/// Loads the details of the offer `game` is, when it is one, with their releases whole: until
/// then, its releases' store data is only what a head keeps ([`crate::HeadArt`]).
pub(crate) async fn load_offer_of(core: &Core, game: &GameKey) {
    let offered = {
        let library = core.library().snapshot();
        let offer = library.offer_of(game).and_then(|key| library.offer(key));
        offer.filter(|o| library.detail(&o.entry.key).is_none_or(|d| d.releases.is_empty())).cloned()
    };
    if let Some(offer) = offered
        && let Err(e) = load_offer_detail(core, offer).await
    {
        tracing::warn!(%game, error = %e, "the details of the game's offer didn't load");
    }
}

/// Asks the game's plugin for its details, compatibility and slots. A game a catalog's offer
/// installed gets the offer's details too: their releases' store data is the game's.
pub(crate) async fn load_detail(core: &Core, game: &GameKey) -> CoreResult<()> {
    let offer = core.library().snapshot().offer(game).cloned();
    if let Some(offer) = offer {
        return load_offer_detail(core, offer).await;
    }
    load_offer_of(core, game).await;
    let kernel = core.kernel();
    let plugin = game.plugin.clone();
    let provided = kernel.provided(&plugin).await?;
    let catalog = require(&plugin, Capability::Catalog, provided.catalog.clone())?;
    let details = kernel.guard(&plugin, "catalog.details", catalog.details(&game.local)).await?;
    let mut detail = Detail::of(details);
    let mut badges = None;
    if let Some(compat) = &provided.compatibility {
        match kernel.guard(&plugin, "compatibility.status", compat.status(&game.local)).await {
            Ok(info) => detail.compat = Some(info),
            Err(e) => core.notices().problem(e.to_string()),
        }
    }
    if let Some(slots) = &provided.slots {
        for slot in [SlotId::GameAction, SlotId::GameDetailSection, SlotId::GameBadge] {
            let request = SlotRequest { slot, game: Some(game.local.clone()) };
            match kernel.guard(&plugin, "slots.items", slots.items(&request)).await {
                Ok(items) => match slot {
                    SlotId::GameAction => detail.actions = items,
                    SlotId::GameDetailSection => detail.sections = items,
                    _ => badges = Some(items),
                },
                Err(e) => core.notices().problem(e.to_string()),
            }
        }
    }
    detail.settings = game_settings(core, &plugin, &provided, game).await;
    crate::emulator_builds::refresh_emulator(core, &plugin).await;
    let folder = detail.details.folder.clone();
    crate::snapshot::read_game_files(core, game, folder.clone()).await;
    core.library().set_detail(game, detail, badges);
    crate::snapshot::drop_older_reads(core);
    if let Some(folder) = folder {
        crate::game_files::found_folder(core, game, &folder).await;
    }
    Ok(())
}

/// A game's own settings, from its emulator's schema for it. `None` when it has none.
pub(crate) async fn game_settings(
    core: &Core,
    plugin: &PluginId,
    provided: &Provided,
    game: &GameKey,
) -> Option<GameSettings> {
    let configurator = provided.configurator.as_ref()?;
    let scope = ConfigScope::Game(game.local.clone());
    let schema = core.kernel().guard(plugin, "configurator.schema", configurator.schema(&scope)).await.ok()?;
    if schema["properties"].as_object().is_none_or(|p| p.is_empty()) {
        return None;
    }
    let values = core.config_value(plugin, &scope).await.unwrap_or(Value::Null);
    Some(GameSettings { schema, values })
}

/// Moves the game folders an older build wrote under the product's old names
/// ([`crate::game_file::move_old_names`]), in every folder a game plugin may write: before the
/// plugins list their games, so a plugin finds the file under its new name and doesn't take the
/// folder for a new game. Once for each folder in a run.
async fn move_old_names(core: &Core) {
    static DONE: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
    let kernel = core.kernel();
    let mut roots = Vec::new();
    for (plugin, _) in core.providers(Capability::Catalog).await {
        if let Some(folders) = kernel.host_folders(&plugin) {
            roots.extend(folders.writable_roots());
        }
    }
    let roots: Vec<_> = {
        let mut done = DONE.lock().unwrap_or_else(|p| p.into_inner());
        roots
            .into_iter()
            .filter(|root| {
                !done.contains(root) && {
                    done.push(root.clone());
                    true
                }
            })
            .collect()
    };
    if roots.is_empty() {
        return;
    }
    let moved = tokio::task::spawn_blocking(move || {
        roots.iter().map(|root| crate::game_file::move_old_names_under(root)).sum::<usize>()
    })
    .await
    .unwrap_or(0);
    if moved > 0 {
        tracing::info!(moved, "game folders moved to the game file's new name");
    }
}
