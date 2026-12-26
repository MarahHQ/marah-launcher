//! Where the player is and what they look at: the navigation stack with each screen's
//! selection ([`crate::stack::Stack`]), and the Library's and the Catalog's grids. The state
//! lives in [`crate::app_state::AppState`]; these flows change it and load what a screen needs
//! before it opens.

use launcher_api::{Capability, GameKey, PluginKind};

use crate::app::{Core, Grid, Route};
use crate::changes::Area;
use crate::grid_query::{GRID_PAGE, GridQuery};
use crate::library::DetailState;
use crate::{CoreError, CoreResult, Kernel};

/// How long a selection must stay before its details load.
const SELECT_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

/// The Catalog shows its "Hidden" filter: unless a plugin that gives catalogs turned it off
/// (its `show_hidden_filter` setting).
pub(crate) fn hidden_filter_on(kernel: &Kernel) -> bool {
    kernel.providers(Capability::Releases).iter().all(|plugin| {
        kernel.config().get(&["plugins", plugin.as_str(), "emulator", "show_hidden_filter"]).as_bool() != Some(false)
    })
}

/// A turned-on plugin gives release catalogs, so there is a Catalog.
pub(crate) fn catalog_available(kernel: &Kernel) -> bool {
    !kernel.providers(Capability::Releases).is_empty()
}

pub(crate) async fn navigate(core: &Core, route: Route) -> CoreResult<()> {
    if route == Route::Catalog && !catalog_available(core.kernel()) {
        return Err(CoreError::Invalid("no game catalog is turned on".into()));
    }
    if crate::media::is_media(&route) && !core.media().snapshot().available() {
        return Err(CoreError::Invalid("no video source is set: add a channel in a videos plugin's settings".into()));
    }
    match &route {
        Route::GameDetail(game) => return open_game(core, game.clone()).await,
        Route::Emulators => crate::emulator_builds::refresh_emulators(core).await,
        // A download's sheet shows the free space where it goes and where it installs.
        Route::Downloads => crate::disks::refresh(core).await,
        Route::Plugin(plugin) => {
            let manifest = core.kernel().manifest(plugin)?;
            // A service's blocks show on its page too.
            if manifest.kind != PluginKind::Theme {
                crate::emulator_builds::refresh_emulator(core, plugin).await;
            }
            crate::plugin_settings::refresh_settings(core).await;
        }
        Route::Settings => {
            core.vpn().refresh().await;
            crate::plugin_settings::refresh_settings(core).await;
        }
        // Read once; a new catalog address reads them again. The Catalog opens at once and
        // says it is loading until the read ends.
        Route::Catalog if !core.library().has_catalogs() => {
            open(core, route);
            crate::catalog_reads::refresh_releases(core).await;
            return Ok(());
        }
        Route::MediaLibrary => crate::media::rescan(core).await,
        Route::MediaHub(video) => crate::media_hub::check(core, video).await?,
        Route::MediaGroup(group) => {
            crate::media::rescan(core).await;
            if core.media().snapshot().shelf.group(group).is_none() {
                return Err(CoreError::Invalid(format!("the Media Library has no group {group}")));
            }
        }
        Route::GameSettings(game) if core.library().snapshot().detail(game).is_none() => {
            crate::library_reads::load_detail(core, game).await?
        }
        _ => {}
    }
    open(core, route);
    Ok(())
}

/// Opens `route` on the stack (see [`crate::stack::Stack::open`]).
pub(crate) fn open(core: &Core, route: Route) {
    core.move_stack(|stack| stack.open(route));
    core.changed(Area::Navigation);
}

/// Changes the Library's or the Catalog's view, and goes back to its first page.
pub(crate) fn set_grid(core: &Core, grid: Grid, change: impl FnOnce(&mut GridQuery)) -> CoreResult<()> {
    {
        let mut state = core.state();
        let view = state.grid_view(grid);
        change(view);
        view.shown = GRID_PAGE;
        // The first page shows anew, from the top: the window the grid said goes with it.
        state.grid_windows.remove(&grid);
    }
    core.changed(Area::Navigation);
    if grid == Grid::Catalog {
        crate::catalog_reads::describe_catalog_page(core);
    }
    Ok(())
}

/// The next page of the Library or the Catalog.
pub(crate) fn more(core: &Core, grid: Grid) -> CoreResult<()> {
    core.state().grid_view(grid).shown += GRID_PAGE;
    core.changed(Area::Navigation);
    if grid == Grid::Catalog {
        crate::catalog_reads::describe_catalog_page(core);
    }
    Ok(())
}

pub(crate) async fn open_game(core: &Core, game: GameKey) -> CoreResult<()> {
    // A game a catalog offers: its download sheet names the VPN in use.
    if core.vpn().only() && core.library().snapshot().offer(&game).is_some() {
        core.vpn().refresh().await;
    }
    crate::library_reads::load_detail(core, &game).await?;
    crate::disks::refresh(core).await;
    open(core, Route::GameDetail(game));
    Ok(())
}

/// Back to the screen before, unless this is the first.
pub(crate) fn back(core: &Core) -> CoreResult<()> {
    core.move_stack(|stack| {
        stack.back();
    });
    core.changed(Area::Navigation);
    Ok(())
}

/// Selects a game on the screen on top, fetches the art around it, and once the selection
/// rests, loads its details.
pub(crate) async fn select_game(core: &Core, game: GameKey) -> CoreResult<()> {
    core.state().stack.select(game.clone());
    core.changed(Area::Selection);
    crate::prefetch::prefetch_around(core, &game);
    // Themes show the selected game's details on the home screen, so load them once. Wait
    // first: a player who scrolls past a game doesn't need its details. A plugin that fails
    // here leaves one notice; the selection stands.
    let wanted = matches!(core.library().snapshot().detail_state(&game), DetailState::Unread);
    if !wanted {
        return Ok(());
    }
    core.ports().clock.sleep(SELECT_SETTLE).await;
    let still = core.state().stack.selected() == Some(&game);
    if !still {
        return Ok(());
    }
    // The details say they changed: the library tells the app.
    if let Err(e) = crate::library_reads::load_detail(core, &game).await {
        core.library().detail_failed(&game);
        core.notices().problem(e.to_string());
    }
    Ok(())
}

/// Opens a game's page, with no download error left from before.
pub(crate) async fn open_game_anew(core: &Core, game: GameKey) -> CoreResult<()> {
    core.torrents().set_download_error(None);
    open_game(core, game).await
}

/// How many columns a grid shows.
pub(crate) fn set_columns(core: &Core, grid: Grid, columns: usize) -> CoreResult<()> {
    core.state().grid_columns.insert(grid, columns);
    Ok(())
}

/// The cards near a grid's screen. Says so only when they changed: the grid says them each
/// time its rows move.
pub(crate) fn set_window(core: &Core, grid: Grid, first: usize, count: usize) -> CoreResult<()> {
    let changed = core.state().grid_windows.insert(grid, (first, count)) != Some((first, count));
    if changed {
        core.changed(Area::Navigation);
    }
    Ok(())
}

/// Closes the notice `id`, and opens what it is about.
pub(crate) async fn open_notice(core: &Core, id: u64) -> CoreResult<()> {
    match core.notices().take(id).and_then(|n| n.route) {
        Some(route) => navigate(core, route).await,
        None => Ok(()),
    }
}
