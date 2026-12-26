//! The core's side of the catalogs: it asks the plugins that give release catalogs for each
//! console's releases and their Catalog buttons, groups the releases into offers
//! ([`crate::releases`]), and hands them to the library subsystem. It reads the stores' installs
//! (Steam's) too, and describes the games on the Catalog's shown pages. These are flows: free
//! functions over the core, since a read crosses areas (the library, the downloads, the
//! notices).

use std::sync::Arc;

use launcher_api::{
    Capability, Console, FactKind, GameDetails, GameFact, GameKey, PluginId, PluginKind, Release, ReleaseList,
};

use crate::app::Core;
use crate::changes::Area;
use crate::library::Detail;
use crate::releases::{CatalogCopy, Offer, date_words, days_of};

/// Each turned-on emulator with each console it plays that is on, in load order: its single
/// `console`, or each of its `[[consoles]]` the player has on. Only the first emulator for a
/// console is in the list: it gets that console's catalog. An emulator that names no console
/// gets no catalog.
fn consoles(kernel: &crate::Kernel) -> Vec<(PluginId, Console)> {
    let mut out: Vec<(PluginId, Console)> = Vec::new();
    for emulator in kernel.of_kind(PluginKind::Emulator) {
        for console in kernel.consoles_on(&emulator).iter().filter_map(|p| p.console.cloned()) {
            if !out.iter().any(|(_, c)| *c == console) {
                out.push((emulator.clone(), console));
            }
        }
    }
    out
}

/// Reads the catalogs again each time a catalog plugin says they changed
/// ([`launcher_api::RELEASES_CHANGED`]), and a plugin's emulator panel each time it says that
/// changed ([`launcher_api::SLOTS_CHANGED`]), with a videos plugin's Media Catalog buttons:
/// for example after work in the background.
pub(crate) fn watch_catalogs(core: &Core) {
    use futures::StreamExt;
    let weak = std::sync::Arc::downgrade(&core.inner);
    let mut events = core.events();
    tokio::spawn(async move {
        while let Some(event) = events.next().await {
            let launcher_api::Event::Custom { plugin, topic, .. } = event else { continue };
            if topic != launcher_api::RELEASES_CHANGED && topic != launcher_api::SLOTS_CHANGED {
                continue;
            }
            let Some(inner) = weak.upgrade() else { return };
            let core = Core { inner };
            if topic == launcher_api::SLOTS_CHANGED {
                let videos =
                    core.kernel().manifest(&plugin).is_ok_and(|m| m.capabilities.contains(&Capability::Videos));
                tokio::spawn(async move {
                    crate::emulator_builds::refresh_emulator(&core, &plugin).await;
                    // A videos plugin's Media Catalog buttons, such as what its refresh does.
                    if videos {
                        crate::media::refresh_buttons(&core).await;
                    }
                    core.changed(Area::Plugins);
                });
                continue;
            }
            let lists = core.kernel().manifest(&plugin).is_ok_and(|m| m.capabilities.contains(&Capability::Releases));
            if lists {
                // Not in this loop: the reads publish events of their own.
                tokio::spawn(async move { refresh_releases(&core).await });
            }
        }
    });
}

/// Puts `releases` in the release store as the copy `name` of `catalog`, off the async threads,
/// and gives their heads: of two with one id, the first. A store that can't keep them on disk
/// keeps them in memory, and says so.
async fn keep_releases(core: &Core, catalog: &Arc<str>, name: &str, releases: Vec<Release>) -> Vec<crate::ReleaseHead> {
    let heads = crate::standing(&releases).map(crate::ReleaseHead::of).collect();
    let store = core.kernel().ports().releases.clone();
    let (at, name) = (catalog.clone(), name.to_owned());
    match tokio::task::spawn_blocking(move || store.put(&at, &name, &releases)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => core.notices().problem(format!("The catalog {catalog} is kept in memory: {e}")),
        Err(e) => core.notices().problem(format!("The catalog {catalog} can't be kept: {e}")),
    }
    heads
}

/// Has the release store forget every catalog but `kept`: a console turned off, or with no
/// emulator now, and a plugin removed, also since the last run.
async fn forget_others(core: &Core, kept: std::collections::HashSet<String>) {
    let store = core.kernel().ports().releases.clone();
    let forget = move || {
        for catalog in store.catalogs().into_iter().filter(|c| !kept.contains(c)) {
            store.forget(&catalog);
        }
    };
    if let Err(e) = tokio::task::spawn_blocking(forget).await {
        tracing::warn!(error = %e, "the release store didn't forget the catalogs gone");
    }
}

/// The heads of the copy `name` of `catalog`, when the release store holds it.
async fn stored_heads(core: &Core, catalog: &Arc<str>, name: &str) -> Option<Vec<crate::ReleaseHead>> {
    if name.is_empty() {
        return None;
    }
    let store = core.kernel().ports().releases.clone();
    let (at, name) = (catalog.clone(), name.to_owned());
    tokio::task::spawn_blocking(move || store.heads(&at, &name)).await.ok().flatten()
}

/// `service`'s catalog of `console`: its list with no releases, and their heads. From the
/// release store when it holds the copy the plugin names; else the plugin's whole list, which
/// the store then keeps. `Ok(None)` when the plugin has no catalog of `console`, and an error
/// when the read failed (it raised a notice).
async fn read_catalog(
    core: &Core,
    service: &PluginId,
    releases: &Arc<dyn launcher_api::Releases>,
    console: &Console,
) -> Result<Option<(ReleaseList, Vec<crate::ReleaseHead>)>, ()> {
    let kernel = core.kernel();
    let catalog = CatalogCopy::name(service, console.as_str());
    let header = match kernel.guard(service, "releases.header", releases.header(console)).await {
        Ok(Some(header)) => header,
        Ok(None) => return Ok(None),
        Err(e) => {
            core.notices().problem(e.to_string());
            return Err(());
        }
    };
    if let Some(heads) = stored_heads(core, &catalog, &header.copy).await {
        return Ok(Some((header, heads)));
    }
    // A list with no name is the whole list.
    let mut list = if header.copy.is_empty() {
        header
    } else {
        match kernel.guard(service, "releases.releases", releases.releases(console)).await {
            Ok(Some(list)) => list,
            Ok(None) => return Ok(None),
            Err(e) => {
                core.notices().problem(e.to_string());
                return Err(());
            }
        }
    };
    let whole = std::mem::take(&mut list.releases);
    let heads = keep_releases(core, &catalog, &list.copy, whole).await;
    Ok(Some((list, heads)))
}

/// Asks every catalog plugin for the catalog of each console an emulator plays, and
/// groups the releases. Then asks each for its Catalog buttons (`catalog.action`): after the
/// catalogs, so the plugin knows which consoles they are for.
pub(crate) async fn refresh_releases(core: &Core) {
    // One read at a time. Two at once could end in the wrong order: a read that began
    // before a catalog changed would then put its old copies over the new ones.
    let _reading = core.inner.reading_catalogs.lock().await;
    let kernel = core.kernel();
    let emulators = consoles(kernel);
    let mut copies = Vec::new();
    let mut offers: Vec<Offer> = Vec::new();
    let mut buttons = Vec::new();
    // The catalogs the release store keeps: those read now, and those whose read failed.
    let mut kept = std::collections::HashSet::new();
    for (service, provided) in core.providers(Capability::Releases).await {
        let Some(releases) = provided.releases else { continue };
        for (emulator, console) in &emulators {
            // An emulator that lists its own console's releases (Steam's library) gets no
            // other catalog for it.
            let own_list = kernel.manifest(emulator).is_ok_and(|m| m.capabilities.contains(&Capability::Releases));
            if own_list && emulator != &service {
                continue;
            }
            // The store keeps the releases whole and the offers their heads; the copy keeps
            // what the view and the next read need of them.
            let read = read_catalog(core, &service, &releases, console).await;
            if !matches!(read, Ok(None)) {
                kept.insert(CatalogCopy::name(&service, console.as_str()).to_string());
            }
            if let Ok(Some((list, heads))) = read {
                let copy = CatalogCopy::of(service.clone(), emulator.clone(), console.as_str(), list, &heads);
                offers.extend(crate::releases::offers(&copy, heads));
                copies.push(copy);
            }
        }
        if let Some(slots) = &provided.slots {
            let request = launcher_api::SlotRequest { slot: launcher_api::SlotId::CatalogAction, game: None };
            match kernel.guard(&service, "slots.items", slots.items(&request)).await {
                Ok(items) => buttons.push((service.clone(), items)),
                Err(e) => core.notices().problem(e.to_string()),
            }
        }
    }
    forget_others(core, kept).await;
    let installed = crate::library_reads::installed_offers(core, core.library().snapshot().library(), &offers);
    // Off the Catalog, a render while the grid over the new offers is built shows the grid kept:
    // with none kept yet, the one over the offers before, which costs little to build.
    let off_catalog = {
        let state = core.state();
        state.stack.route() != &crate::app::Route::Catalog && !state.catalog_grid.kept()
    };
    if off_catalog {
        core.keep_catalog_grid();
    }
    let added = core.library().set_catalogs(copies, buttons, offers, installed);
    // An offer's details hold its releases from the copy before: read them again from this one.
    let read: Vec<GameKey> = {
        let library = core.library().snapshot();
        library.records().filter(|(_, d)| d.is_some_and(|d| !d.releases.is_empty())).map(|(k, _)| k.clone()).collect()
    };
    for key in read {
        if let Err(e) = crate::library_reads::load_detail(core, &key).await {
            tracing::warn!(game = %key, error = %e, "an offer's details didn't load again");
        }
    }
    // Off the Catalog its grid stands, kept: kept before the app hears of the new catalogs, a
    // render in between doesn't build the whole grid on the UI thread.
    if core.state().stack.route() != &crate::app::Route::Catalog {
        core.keep_catalog_grid();
    }
    if added > 0 {
        let s = if added == 1 { "" } else { "s" };
        core.notices().opening(
            launcher_ui_api::NoticeKind::Info,
            crate::app::Route::Catalog,
            format!("{added} new release{s} in the Catalog"),
        );
    }
    crate::disks::refresh_soon(core);
    core.changed(Area::Catalogs);
    describe_catalog_page(core);
    // A catalog refresh waits for the VPN: the VPN check reads the catalogs again when it is back.
    if core.torrents().plugin_waits_for_vpn() {
        core.torrents().watch();
    }
    read_community(core).await;
    // Off the Catalog, its grid stands: keep it again over the catalogs and the community's
    // results just read. The read counts first (see `Core::keep_catalog_grid`).
    let on_catalog = {
        let mut state = core.state();
        state.catalog_reads += 1;
        state.stack.route() == &crate::app::Route::Catalog
    };
    if !on_catalog {
        core.keep_catalog_grid();
        core.changed(Area::Catalogs);
    }
}

/// Asks each offer's emulator for its community list's result, by the offer's title ids in
/// the offer's order: the first one the list knows. An emulator without the look-up
/// (`Compatibility::result_for_title`, API 0.3.4) answers none. A failed look-up ends that
/// emulator's: its list is out of reach, and asking again for each offer would fail as well.
async fn read_community(core: &Core) {
    // Each offer's emulator, key and title ids: read before the awaits, as owned data.
    let offers: Vec<(PluginId, GameKey, Vec<String>)> = core
        .library()
        .snapshot()
        .offers
        .iter()
        .map(|offer| {
            let mut ids: Vec<String> = Vec::new();
            for id in offer.releases.iter().flat_map(|r| std::iter::once(&r.title_id).chain(&r.title_ids)) {
                if !id.is_empty() && !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            (offer.emulator.clone(), offer.entry.key.clone(), ids)
        })
        .collect();
    let kernel = core.kernel();
    // Each emulator's list, or `None` for none to ask: no look-up, or a failed one.
    let mut lists = std::collections::HashMap::new();
    let mut found = std::collections::HashMap::new();
    for (emulator, key, ids) in offers {
        if !lists.contains_key(&emulator) {
            let compat = kernel.provided(&emulator).await.ok().and_then(|p| p.compatibility);
            lists.insert(emulator.clone(), compat);
        }
        let Some(compat) = lists[&emulator].clone() else { continue };
        for id in &ids {
            match kernel.guard(&emulator, "compatibility.result_for_title", compat.result_for_title(id)).await {
                Ok(Some(info)) => {
                    found.insert(key, info);
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::info!(plugin_id = %emulator, error = %e, "could not read the community list");
                    lists.insert(emulator.clone(), None);
                    break;
                }
            }
        }
    }
    core.library().set_community(found);
}

/// Reads the stores' installs (Steam's) in the background: often while one runs or right
/// after Marah Launcher asked a store to install, rarely otherwise.
pub(crate) fn watch_store_installs(core: &Core) {
    let weak = std::sync::Arc::downgrade(&core.inner);
    let every = core.kernel().host().store_poll;
    let clock = core.ports().clock.clone();
    tokio::spawn(async move {
        loop {
            let Some(inner) = weak.upgrade() else { return };
            let core = Core { inner };
            refresh_store_installs(&core).await;
            let busy = {
                let state = core.state();
                !state.store_installs.is_empty() || state.store_watch_until.is_some_and(|until| clock.now() < until)
            };
            drop(core);
            clock.sleep(if busy { every } else { every * 10 }).await;
        }
    });
}

/// Asks each catalog plugin for its store's installs. One that is gone has ended: the
/// Library and the catalogs are read again, and an install that left its game installed
/// says so.
async fn refresh_store_installs(core: &Core) {
    let kernel = core.kernel();
    let mut now = Vec::new();
    for (plugin, provided) in core.providers(Capability::Releases).await {
        let Some(releases) = provided.releases else { continue };
        match kernel.guard(&plugin, "releases.store_installs", releases.store_installs()).await {
            Ok(installs) => now.extend(installs.into_iter().map(|i| (plugin.clone(), i))),
            Err(e) => tracing::warn!(error = %e, "could not read a store's installs"),
        }
    }
    let ended: Vec<(PluginId, launcher_api::StoreInstall)> = {
        let state = core.state();
        if state.store_installs == now {
            return;
        }
        let still =
            |p: &PluginId, i: &launcher_api::StoreInstall| now.iter().any(|(q, j)| q == p && j.release == i.release);
        state.store_installs.iter().filter(|(p, i)| !still(p, i)).cloned().collect()
    };
    // The game is in the Library before its card leaves Downloads.
    if !ended.is_empty() {
        if let Err(e) = Box::pin(crate::library_reads::refresh_library(core)).await {
            tracing::warn!(error = %e, "could not read the Library again");
        }
        refresh_releases(core).await;
    }
    core.state().store_installs = now;
    if !ended.is_empty() {
        for (plugin, install) in &ended {
            let installed = {
                let library = core.library().snapshot();
                let (torrents, installs) = (core.torrents().snapshot(), core.installs().snapshot());
                let owned = crate::ownership::Ownership::new(&library, &torrents.jobs, &installs);
                library.offers.iter().any(|o| {
                    &o.entry.key.plugin == plugin
                        && o.releases.iter().any(|r| r.id == install.release)
                        && owned.installed_game(o).is_some()
                })
            };
            if installed {
                core.notices().info(format!("{} is installed", install.title));
            }
        }
    }
    core.changed(Area::Downloads);
}

/// An offer's Game Hub: the words and facts of its best release (see
/// [`crate::ownership::Ownership::best_release`]), with how many share it and when the catalog counted them.
pub(crate) fn offer_detail(core: &Core, offer: &Offer, releases: Vec<launcher_api::Release>) -> Detail {
    let best = {
        let library = core.library().snapshot();
        let (torrents, installs) = (core.torrents().snapshot(), core.installs().snapshot());
        crate::ownership::Ownership::new(&library, &torrents.jobs, &installs).best_release(offer).clone()
    };
    // The rest of the best release, whole: none when the store lost it.
    let body = releases.iter().find(|r| r.id == best.id);
    let no_facts = Vec::new();
    let mut facts = Vec::new();
    let mut fact = |id: &str, label: &str, value: &str| {
        if !value.is_empty() {
            facts.push(GameFact::new(id, label, value));
        }
    };
    fact("region", "Region", &best.region);
    fact("version", "Version", &best.version);
    if let Some(t) = &offer.entry.summary.title_id {
        fact("title-id", "Title ID", t);
    }
    // The catalog's facts, in its order. The genre words and the compatibility tier show
    // elsewhere.
    for f in body
        .map_or(&no_facts, |b| &b.facts)
        .iter()
        .filter(|f| !matches!(f.kind, FactKind::Genre | FactKind::Compatibility))
    {
        let value = if f.kind == FactKind::ReleaseDate { date_words(&f.value) } else { f.value.clone() };
        fact(f.kind.id(), &f.label, &value);
    }
    // The catalog's counts, not live ones.
    let count = |n: Option<u64>| n.map_or_else(|| "Unknown".to_owned(), |n| n.to_string());
    fact("seeders", "Sharing it (seeders)", &count(best.seeders));
    fact("leechers", "Getting it (leechers)", &count(body.and_then(|b| b.leechers)));
    let counted = match best.counted_at.get(..10).filter(|d| days_of(d).is_some()) {
        Some(day) => format!("{} · not live", date_words(day)),
        None => "Date unknown".to_owned(),
    };
    fact("counted", "Counted", &counted);
    let developer = body.map(|b| b.fact_text(FactKind::Developer).to_owned()).filter(|d| !d.is_empty());
    let description = body.map(|b| b.description.clone()).unwrap_or_default();
    let mut detail = Detail::of(GameDetails {
        summary: offer.entry.summary.clone(),
        description,
        developer,
        genres: Vec::new(),
        size_bytes: best.size_bytes,
        background: None,
        facts,
        folder: None,
        also: Vec::new(),
        uninstall_link: None,
    });
    detail.releases = releases;
    detail
}

/// Asks the stores about the games on the Catalog's shown pages that they haven't
/// described yet, by title id and the newest release's region. In the background.
pub(crate) fn describe_catalog_page(core: &Core) {
    let snapshot = core.snapshot();
    let page = snapshot.catalog_page();
    let library = snapshot.library;
    let refs: Vec<(GameKey, launcher_api::GameRef)> = page
        .iter()
        .filter_map(|key| library.offer(key))
        .filter_map(|o| {
            Some((
                o.entry.key.clone(),
                launcher_api::GameRef {
                    platform: o.entry.summary.platform.clone(),
                    title_id: o.entry.summary.title_id.clone()?,
                    content_id: String::new(),
                    title: o.entry.summary.title.clone(),
                    region: o.releases[0].region.clone(),
                },
            ))
        })
        .collect();
    let keys: Vec<GameKey> = refs.iter().map(|(key, _)| key.clone()).collect();
    let asking = core.library().to_ask(&keys);
    let todo: Vec<_> = refs.into_iter().filter(|(key, _)| asking.contains(key)).collect();
    if todo.is_empty() {
        return;
    }
    let core = core.clone();
    tokio::spawn(async move { crate::library_reads::describe(&core, todo).await });
}
