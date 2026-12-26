# Glossary

Terms used in the code and the docs, in alphabetical order.

**App shell** (`AppShell`, launcher-ui-host): what the launcher does on the UI thread around the
theme host: it carries out the theme's requests, coalesces renders, loads images and runs the
tick. It reaches the system only through its platform. The app and the seam tests run the same
shell.
_Avoid_: event loop, main loop

**Archive error** (`ArchiveError`): why an archive didn't unpack, typed: `Password`, `Escapes`,
`NoRoom`, `Unsupported`, `Missing`, `Corrupt`, `Io` or `Cancelled`. The core shows its text;
an adapter picks a fallback reader by its kind, never by its text.

**Archive plan** (`Plan`): what an unpack may write, decided from an archive's listing before
anything is written. `plan_unpack` in launcher-core makes it, and every `Archives` adapter writes
only what it holds.

**Archives contract** (`contract::archives`): the refusals every `Archives` adapter must make,
checked by the test kit against the app's `HostArchives` and the fake `FakeArchives`.

**Area**: A part of the core's state that a change names: the torrents, the catalogs, the installs, the
library and so on.
_Avoid_: section, domain

**Backup**: one file in the backup folder that holds the app's settings and the backup items:
`marah-backup-<date>-<time>.tar.gz`, with `backup.json` (its manifest, naming the computer that made
it), `config.json` and `items/…` (`backup/archive.rs`). `BackupCmd::BackUp` makes one. A backup
made by a newer version of the launcher is listed but not restored.

**Backup folder** (`Pref::BackupFolder`): the folder Settings → Backup writes backups to and
lists them from: `app.backup_folder`, else `~/Marah Launcher Backups`.

**Backup item** (`BackupItem`, launcher-api): one thing of a plugin's data that a backup holds,
such as its saves or its keys. The plugin names it through the `backup` capability, with a
name that is the same on every computer and a place on this one. The host reads and writes it.

**Base copy**: the copy of a console's catalog without a refresh: the copy fetched from the
catalog address, else the bundled one. A refresh is always of one base copy.

**Best for this PC** (`game_groups::best_first`): of a game's versions, the one this PC runs
best: it can start here, then gets the furthest, then meets its emulator's recommended parts,
then needs the least of the PC. [Finding games](docs/players/finding-games.md#best-for-this-pc)
lists the rule.

**Build manager** (`BuildManager`, emulator-kit): runs an emulator's builds over its flavor. It
plans downloads, installs, updates, rolls back and removes builds, and picks the program a game
starts.

**Builds subsystem** (`BuildsSubsystem`): the subsystem of the emulators' builds. It holds each
emulator's builds and panels as its plugin last gave them, the install claims, the saved install
records (`app.installs.<plugin>`), the updates that wait for a game to close, and the install
prompt of a first play. The flow `emulator_builds.rs` makes the plugin calls.

**Calendar** (`Calendar`, launcher-api): the time in seconds since 1970 that the host gives a
plugin (`PluginContext::calendar`). It comes from the core's `Clock`, so a test that moves the
clock moves it, and a cache's age can be tested.
_Avoid_: clock (the core's `Clock` is the port it comes from)

**Capability**: one thing a plugin can do for the host, such as list games, offer releases or install builds.
A plugin's manifest declares its capabilities.
_Avoid_: feature, extension point

**Catalog sources**: the list of forums each console's catalog comes from:
`assets/catalog-sources.json`, or the file at the Game Catalog's Sources address. It is also the
one place that says what a forum's topics are for: the console, the system and Wine packing.

**Change**: the core's note that its state in one area changed. The core and its tests read changes; the
app renders on any of them, and builds again only the parts of the view the areas move.
_Avoid_: update, state event

**Clock**: the time the core runs on: what time it is, and its waits. The app's clock is real time.
_Avoid_: timer, time source

**Code plugin** (`CodePlugin`): a plugin with code and an `init`: an emulator, a service or a
system plugin. One trait for all three; the kind decides only the privileges.

**Console emulator** (`ConsoleEmulator`, emulator-kit): a console emulator's games, compatibility
list, settings and page, served from a console spec and a flavor, with the plugin's own panel
block when it gives one (`Panel`).

**Console spec** (`ConsoleSpec`, emulator-kit): what sets one console emulator apart besides its
builds: its games, how it knows a package to install (by format, or by file name), compatibility
list, keyboard keys and game page section.

**Copy store** (`CopyStore`): one folder of copies that the Game Catalog keeps: `fetched/`,
`refreshed/` or `sources/`. Each copy has a meta file that names it. The copy is written first,
then its meta file.

**Current build**: the downloaded build games start. The build before it stays for a rollback.
Both are saved in the plugin's `versions.json`.

**Disks** (`Disks`): each console's download folder and the room on the disk that holds it, and
for each download the room where its files go and where its game installs, read ahead so the
view doesn't ask the disk. The core reads them again when a Game Hub or Downloads
opens, the catalogs are read, a folder changes, and a download starts or ends.

**Drive** (`drives::Drive`): a USB stick, a disk, or a part of a disk with a file system, mounted
or not, as the drives module lists it. Its id is its file system's UUID when it has one. A drive
the player can take out is `usb`.
_Avoid_: disk (`Disks` is the download folders' room), volume, storage (a plugin's data folder)

**Drive adapter** (`drives::Adapter`): where the drives' list and actions come from: the mount
folders (`MountFolders`) on every system, or a system plugin's drives area
(`PluginDrives`, UDisks on Linux).

**Drive space** (`DriveSpace`): the port of the drives' quick system calls on a path: the free
space and the size of the drive that holds it, and which drive that is.

**Download and install** (`InstallAfter`, `TorrentCmd::Begin`): the download sheet's first
button. The checked files download, and the game installs by itself into the game folder once
the download finishes, through the same install as **Install**.

**Download sheet** (`FilesSheet`, kit `downloads.slint`): "Choose what to download", which
**Download** on a Ready download opens. It lists the files with a checkbox each, the free space
on both drives and the game folder.

**Display text**: the words a theme shows for a fact of the view, such as "7.6 GB" for a size
or "Mar 12, 2024" for a date. The core builds it when it builds the view (`display.rs`); the
view model keeps the fact too, for the core's tests.

**Ending** (`Ending`, `outcome`, launcher-core `sessions/ending.rs`): what a game's end means for the
player: the notice it earns, if any. One pure rule decides it. A game the player stopped is no
crash.

**Fact** (`Fact`): one thing a catalog says about a release: a kind, a label, a value and an
optional page. Its `FactKind` tells the host what it is about, such as the publisher, the
release date or a compatibility tier.
_Avoid_: attribute, property

**Fake catalog** (`FakeCatalog`, launcher-testkit): an emulator plugin a test builds from a few
choices: its games, its system, a launcher, a build to install, a game installer and more.
With games, slots, a launcher, a keymap and compatibility, and no build, it keeps
`contract::emulator`. `FakeStore` builds a store the same way, and
`FakeService` a service that fills slots.

**Fake clock**: the clock in tests. Its time moves only when a test moves it, or when every task waits for a
timer.
_Avoid_: mock time, test time

**Fake emulator** (`FakeEmulator`, launcher-testkit): an emulator a test scripts, from its catalog
to the download, install, launch and exit of its build. It keeps every capability contract.

**Fallback theme**: the one built-in theme whose `theme.toml` says `fallback = true`. The app
starts with it, falls back to it when the player's theme fails, and shows only it in safe mode.
`ThemeSet::fallback` requires exactly one. Default is the fallback theme.
_Avoid_: base theme, parent theme

**Flavor** (`Flavor`, emulator-kit): one emulator's description of its builds: release source,
matching asset, archive format, program, test run, own-build search paths, and the hooks that
run when the current build changes.

**Flow**: work that crosses the core's areas, as a free function over the core in its own
module: a plugin read whose answer goes to a subsystem, an install that downloads and then
posts a notice. The core routes a command to a flow when no one subsystem owns it.
_Avoid_: handler, service

**Folder browser** (`browser::Browser`, `kit/folder-browser.slint`): the sheet over every
screen that goes through the folders of this PC and its drives, for a purpose: "Restore from
another folder", or picking a folder for a host folder ("Add folder"). It shows the places, the
folders (and for a restore the backups) of one folder, and the details of the focused row. The
core holds its state; the kit draws it.
_Avoid_: backup browser (its old name), file picker, file dialog

**Folder list** (`kit/folder-list.slint`): a host folder's folders, as a folder row in Settings or
on a plugin's page opens them: each with the free space on its drive and Remove, then Add folder
and Type a path.

**Format reader**: the code that lists and streams one archive format's entries: `zip`, `tar`,
`sevenz-rust2`, libarchive, or `unar`. It decides nothing about safety; the archive plan does.

**Forum list**: a forum's list of topics with a torrent, from the tracker's API: the hash, size,
peers and upload time of each topic, with no titles.

**Game file** (`game_file::GameFile`): `launcher_game.json` in a game's own folder, with its art in
`launcher_art/`: what the launcher knows about the game, so the Library shows it whole without asking any
store, and the game takes its card with it to another computer.

**Game group** (`GameGroups`): the offers that are one game on several consoles, its versions.
Their titles without the edition are the same words, and their years, else their publishers,
agree. The Catalog's "All" shows one card per group.

**Game install**: a plugin's `GameInstaller` decoding a package or a finished download into a
game folder, in the background. The game installs subsystem owns the job; the plugin reports
through an `InstallJob`.

**Game record** (`GameRecord`): everything the core knows about one game, by its game key: the
game as its plugin lists it, its badges, its details, a store's metadata, and for an installed
game, the catalog's offer it is and that offer's cover. The library subsystem holds one per game.

**Game version** (`GameVersionVm`): one offer of a game group: the game on one console. Not the
version of a release ("Version 1.05"), which is the game's update.

**Game words** (`GameWords`, launcher-core `game_words.rs`): the description, developer and genres a
game's page says. The game's own words come first; the layers of store data fill in what they
leave out.

**Grid filter** (`GridFilter`): a filter the player turns on or off among a grid's systems:
"In-game" (`ingame`), "Installed" (`installed`) or "Hidden" (`hidden`).

**Grid query** (`GridQuery`): a Library or Catalog grid's search, filters, sort and pages, and
the games that answer it. Its sort is a `Sort`: `title`, `played`, `size`, `smallest`, `rating`,
`release`, `compat` or `added`.

**Hand-off** (`HandOff`): the fields of a download that another area writes: the unpack of its
archives and the install from it. They change only through the torrents subsystem's
`hand_off` call.

**Hold**: the wait of a fetch or a refresh that failed or waits for the VPN. The work doesn't
try again before the hold ends. Each hold is twice as long as the one before, at most the
fresh time.

**Host command**: a core `Command` a theme sends with `Host.command(name, args)`: the
variant's name and its payload as JSON. The host reads it with `serde`; nothing else names the
commands.

**Host facades** (`Host`, emulator-kit): the narrow parts of a `PluginContext` the kit takes:
storage, folders, programs, HTTP, settings and the log.

**Install claim** (`InstallClaim`): an install, update or uninstall of one emulator's build in
progress. The builds subsystem gives one emulator one claim at a time, so a second install of it
is refused, and no game of it starts while the claim lives. An automatic install or update that
finds the claim taken is skipped, with no notice.

**Install event** (`InstallEvent`): what the game installs subsystem asks of the core: refresh
the library for a new game, tell the player of a failure, or start the install of a download
whose archives just unpacked. The subsystem waits until the core is done with each.

**Install warning**: why a release may not install, shown beside it in the Game Hub. The
plugin that lists the release sets it; the release stays listed.

**Kind**: what sort of plugin a manifest says it is: emulator, service, theme or system. The kind decides
a plugin's privileges only: the system capabilities, long-running programs and polkit are for
system plugins. Any code plugin may provide the data capabilities.
_Avoid_: type, category

**Kit**: the shared Slint files the host serves under `kit/`, beneath every theme's own files:
behaviour and widgets drawn only from tokens. A theme imports what it needs from it. Listed in
`KIT` (launcher-ui-api `contract.rs`).
_Avoid_: base theme

**Kit file**: one file of the kit, such as `kit/button.slint`. A theme replaces it by shipping a
file at the same path. A kit file has no hex colours, and imports only the host's files and
other kit files.

**Library subsystem** (`LibrarySubsystem`): the subsystem that holds the game records, the
catalogs' copies and their offers, and the library's saved choices (hidden games, kept covers,
the player's results). It asks no plugin; the core hands it the plugins' answers.

**Lichii config** (`config.rs`, emu-lichii): what the launcher sets in Lichii's own settings. A
game the launcher starts with an official build runs in eden-cli with a settings file: Lichii's
`qt-config.ini` with the launcher's overrides (airplane mode) and the controllers over it. Your own
build and Lichii's window read `qt-config.ini` alone.

**List field** (`FieldKind::List`): a setting that holds a list of strings, such as Telegram
Channels' channels. A panel shows its items as chips, each with ✕, and an Add chip. The player
adds or removes one item at a time (`AddConfigItem`, `RemoveConfigItem`), and the plugin's
`validate` checks the whole list.

**Listed folders** (`ListedFolders`): more folders for a host folder grant (`listed_in`), from a
file in its default folder, while the player hasn't set the folder. The host reads the file
(`folders.rs`): Steam's `steamapps/libraryfolders.vdf` names its libraries on other drives. A
listed folder is read only, as the grant.

**Listing** (`ArchiveEntry`): an archive's entries as a format reader gives them, unchecked: each
name as the archive spells it, its size, its kind, and whether it needs a password.

**Login session** (`LoginSession`): the port for the player's login session: starting the
launcher at login, and installing the launcher's own package with the administrator prompt.
Not a play session.

**Mark** (`launcher_ui_api::mark`): the name a view model field goes to the theme under when its
contract form isn't its plain `serde` form: an image, a color, an optional part with its
`has-` flag, or a long list of cards kept in place.

**Media card** (`MediaFile`, `media_file.rs`, `launcher_media.json`): the card file of a video's
folder or a group's folder in the videos folder: its kind (`video` or `group`), title, caption,
file, source, art, favorite, where the player stopped (`position`) and when the video last
played (`watched`). The core keeps the keys it doesn't own, as with a game file.

**Media Catalog** (`Route::MediaCatalog`, kit `media-catalog.slint`): Media mode's screen of every
video source's videos, newest first, with a chip for each source.

**Media group** (`Route::MediaGroup`, a media card of kind `group`): a folder in the videos
folder that holds the folders of some videos, one level only. The Media Library shows it as one
card, which opens to a page of its own. Moving a video into a group or out of it moves its
folder.

**Media Hub** (`Route::MediaHub`, `media_hub.rs`, kit `media-hub.slint`): Media mode's page of
one video, as the Game Hub is of one game: a Media Library video (`HubVideo::Library`) or a Media
Catalog video (`HubVideo::Catalog`). A video's card opens it. It shows the video's art, facts and
caption, with Play or Download first. The page under it keeps its cards, so Back comes to the
same card. When a change moves a Media Library video's folder, the Hub follows it.

**Media Library** (`Route::MediaLibrary`, `media_library.rs`, kit `media-library.slint`): Media
mode's screen of the videos saved in the videos folder, the groups first, with All, Continue
watching, Favorites and Groups chips. The core reads the folders again when it opens, after each change, and every
few seconds while it shows. A video file the player put there shows too, and gets its folder and
card on its first change. A video plays in the window (`MediaCmd::Play`, kit
`video-player.slint`), and its card keeps where the player stopped (`position`).

**Media mode**: the launcher's videos, beside its games. Its first screen is the Media Catalog.
It shows only while a `videos` plugin lists a video source or a video is saved. The core keeps the last mode
(`Pref::MediaMode`), and the next start opens in it.

**Mem storage** (`MemStorage`, launcher-testkit): a plugin's data folder in memory, for the tests
of plugins and of the code they share.

**Notice**: a short message for the player, such as "Download complete", until they close it.
The notices subsystem keeps the newest three, each with its own id.

**Notifier**: how a subsystem says its state changed: it sends a change with its area to the
core's one change signal, and the app learns that something changed.

**Offer**: one game a catalog offers, grouped from its releases by title id or by title
without its edition words. An installed game can be an offer too: its record names the offer.

**Opener** (`Opener`): the port that opens a link or a file with the system's opener, as a click
on it would. The core opens plugins' store links with it; the app shell's platform opens pages
and folders with it.

**Own build**: an emulator build the player built or installed, used instead of a downloaded
one while the `own_build` setting is on. The host never updates it.

**Ownership** (`Ownership`): which installed game a Catalog offer is: the game a download of
it installed, else the game with one of its title ids, else the game of its name on the same
console. It also picks the release an offer's card shows.

**Phase rules** (`torrents::phase::next`): what the BitTorrent engine's stats mean for a
download, and what the core does next: unpause, stop, finished or stopped. They exist once, in
the core; the adapter and the fake decide nothing.

**Place** (`BrowsePlace`, `PlaceKind`): a folder the folder browser lists on its side to go to:
Home, Downloads, Desktop, Documents, the backup folder, a drive (mounted or not), or a recent
folder. Not `Place` in `system.rs`, which says where the launcher runs.

**Platform** (`Platform`, launcher-ui-host): the app shell's port: running work off the UI thread,
waking the shell, opening links and paths, quitting, the lines the launcher's login session reads, sounds,
trailers, the local time, and the window's monitors and focus. The test fake records each call.

**Plugin box** (`PluginBox`): a plugin as the host registers it: code or a theme.

**Port**: what the core needs from the outside world, as one interface. The app plugs in real ones and
the tests plug in fakes.
_Avoid_: adapter (that is the thing plugged in), driver

**Ports bundle** (`Ports`): every port the app plugged in, built once at boot. It makes the VPN
rule. The kernel hands it to the core, which splits it per subsystem.

**Precondition**: what must happen before a plugin call can work, such as installing a build.
A plugin says it in words, or with a typed precondition (`OwnBuildMissing`) that the host
words for the player.

**Pref** (`Pref`): one of the app's own one-value settings, such as sounds, the size or the
monitor, saved as `app.<key>`. Its spec says what values it takes and its default. The
preferences subsystem checks each value the player sets, and the core reads them typed.
_Avoid_: option (a theme's options are something else)

**Process tree contract** (`contract::process_tree`): what the sessions rely on from every
`ProcessTree` adapter: `find` gives each match not below another, `with_env` gives the matches
and every process below them, and `end` ends them. Checked against the app's `SystemProcesses`
and the fake `FakeProcessTree`.

**Purpose** (`Purpose`, launcher-core `folders.rs`): what a console's folder is for, `Download` or
`Install`. It picks the grant the folder lies in (`packages` or `games`), the key of the last
pick, and the words of an error. `HostFolders::place` takes it with a console.
Not the folder browser's purpose (`browser::Purpose`): `Restore`, or `Pick` a folder.
_Avoid_: place (a place is the folder browser's), kind (a plugin's kind is something else)

**Recent folder** (`PlaceKind::Recent`): a folder a restore came from, kept as a place in the
folder browser. The core keeps the last five in `app.backup_recent` (`Pref::BackupRecent`).

**Recent search** (`Pref::RecentSearches`): a search the player made, kept when they press
Done or Enter, or open a game from the keyboard's picks. The core keeps the last eight,
newest first, in `app.recent_searches` (`RECENT_SEARCHES`); the view gives them to the
Library and the Catalog as `recent`. `Command::ForgetSearches` clears them.

**Refreshed copy**: a base copy brought up to date from its forums' feeds and forum lists. The
Game Catalog keeps it in `refreshed/`.

**Release head** (`ReleaseHead`, launcher-core): what the core holds of a catalog's release:
what every card, filter, search, sort and group reads. The release store keeps the rest (ADR
0008).

**Release metadata**: a release's `GameMetadata`: its game's words and art from a store, such as
Steam's. The host fills in from it what the `metadata` plugins leave out.

**Release store** (`ReleaseStore`, launcher-core): where the core keeps the catalogs' releases
whole, by catalog and id, with each copy's heads. The app's is `DiskReleases`, a redb file in the
cache folder (launcher-release-store); the core's own, `MemoryReleases`, keeps them in memory.
The contract `contract::release_store` checks both (ADR 0008).

**Restore** (`BackupCmd::Restore`, `BackupCmd::RestoreFile`): putting a backup back on this
computer. A restore first backs up what is here of the items the backup holds, then writes each
backup item where the plugin names it now. The settings go back at the next start ("Restart
Marah Launcher to finish").

**Result**: how far a game got for the player, a `CompatLevel` (in-game, menus, boots or
nothing). The player gives it with "Rate how it runs" in the game's menu, and the library
subsystem saves it under `app.results`.

**Room** (`Room`, `Need`, launcher-core `room.rs`): the free space where a download's files go
and where its game installs, and whether they are on one drive. Each `Need` asks it one
question: a download, an install, or "Download and install", which on one drive needs room for
the checked bytes twice. The view asks the room that `Disks` keeps; a command reads a new one
on the click. Both get the same answer and the same words.
_Avoid_: free space check, disk space

**Route** (`Route`): a screen the player can go to: Home, the Library, a game's Game Hub, the
Catalog, Downloads, Settings, a video's Media Hub, and the rest. A running game is no route.
_Avoid_: page, view

**Sandbox** (`Sandbox`, launcher-api; `sandbox.rs`, launcher-core): what a game sees of the player's
files when it runs through bubblewrap on Linux: the system, the display and the sound, an empty
home folder, and only the folders the plugin names. The PC plugin asks for it for a Windows game.

**Schedule**: the Game Catalog's rules for when a fetch or a refresh runs and how long a hold
is (`schedule.rs`). They take the time as an input, so the tests need no clock.

**Search score**: how well a game answers a grid's search (`search::score`): a title that is
what was typed or starts with it first, then each word whole, its initials or its start, then
the other fields, a genre, and near spellings (typos) last. A search ranks the grid by it; the
sort orders the games that score the same. The view names the best five as `matches`.

**Seed-only start**: a start of a finished download after a restart. The torrent starts paused,
checks its files, and seeds only when every piece is there. It never downloads.

**Session**: one run of a game, from its spawn to the end of its last process. It has a number
(`SessionId`), and the game's log and play time come from it.
_Avoid_: process, run

**Sessions subsystem** (`SessionsSubsystem`): the subsystem of the running games. It starts the
game the core resolved, watches it, carries out Stop and the window focus calls, and saves play
time.

**Settings schema**: a plugin's JSON Schema for a settings scope, read as the fields a panel
shows and as the type of the text the player types (`settings_schema.rs`).

**Skipped file** (`TorrentJob::skip`): a file of a download the player unchecked on the download
sheet. The engine gives it skip priority and makes no file for it in the download folder. It
keeps the skipped file's bytes that a piece shares with a checked file in `torrents/kept/`, so
the download shares the pieces it has (`TorrentJob::parts_kept`); the core deletes stubs an older
version made once the download finishes. File kinds (game, update, DLC, extra) come from the
file's name (`torrents/picks.rs`); the game itself can't be skipped.

**Snapshot**: a subsystem's state read whole, in one lock. Reading it changes nothing. The
core's `Snapshot` (`Core::snapshot()`) holds one read of each subsystem, a copy of the state no
subsystem owns, and what the view needs from the plugins and the disk. The view builds from it
alone, with no lock and no I/O.

**Stack** (`stack::Stack`): the screens the player came through, each as a visit, Home at the
bottom. The core owns it whole; a theme shows the visit on top and sends what the player asked
for. Back pops one visit.
_Avoid_: history, nav

**Stream** (`MediaCmd::Stream`, `video_stream.rs`): a video of the Media Catalog that plays in
the window before it is downloaded: Play now. The core serves its file on 127.0.0.1 at an
address with a random token, and answers Range requests from the plugin's pieces or from the
video's address. One video streams at a time, and its server stops when the player closes it.
The core keeps where the player stopped in `app.stream_places`.

**Subsystem**: one area of the core's state with its own lock, saved records and ports. The core
sends it commands, reads its snapshot and turns its events into work. The torrents, the game
installs, the library, the preferences, the running games, the emulators' builds, the notices,
the VPN setting and the launcher's update and the backups are subsystems.

**System area** (`SystemArea`, launcher-api): one part of the machine a system plugin manages:
the network, VPNs, Bluetooth, sound, power, the OS's updates, its installer, or the drives. Every
area has the same interface (`AreaSettings`): its state is absent, unsupported with a reason, or
ready with its data, and it runs actions. The core's reader shows an area as loading until its
first read ends. Not an **Area**, which is a part of the core's state that a change names.
_Avoid_: system capability, system setting, part

**System choice** (`SystemChoice`): a press on a grid's system chip, as `LibrarySystem` and
`CatalogSystem` carry it: a system, such as `PS5`, or a grid filter. It reads as the chip's id.

**Test run**: a new build runs once with `--help` before it becomes current. A build that fails
it is removed.

**Theme driver** (`ThemeDriver`, launcher-testkit): how a test drives a shown theme: by
accessible labels and values, keys, clicks and Slint's clock, never by the `Vm` globals or the
theme's callbacks.

**Token default** (`TokenDef::default`): the value a design token has when a theme doesn't set
it. A theme sets in `[theme.tokens]` only the tokens it changes.

**Tray** (`kit/tray.slint`, launcher-core `tray.rs`): the top bar's list of everything the bar
can show, like a desktop's system tray. The bar shows the tray items that matter now; the tray, a
popover under the ⌃ after Settings, lists every one. The core builds the list; the kit draws it
and names no item.
_Avoid_: status menu, overflow

**Tray item** (`TrayItemVm`, `tray::Item`): one entry of the tray: a system area, the downloads,
or a shortcut to a page (Emulators, Themes). It says once its id, icon, name, state line, group
(Status or Shortcuts), its default visibility, when it is needed now and what opening it does.
The player chooses where it shows, saved by its id: Always (in the bar), When needed (in the bar
only while it matters) or Only here (only in the tray). An item whose area can't be used is never
in the bar.
_Avoid_: status icon (the old name, for the bar's fixed icons)

**Topic**: one release thread of a forum, as a catalog file lists it: the title, magnet link,
size, peers and game info. `topic.rs` has its typed model, which the refresh and the reader
share.

**Torrent stats** (`TorrentStats`): what the BitTorrent engine reports for a torrent: its
state (checking, live, paused or error), whether every piece is in, bytes, rates, peers and
the error. Raw numbers, with no decision.

**Video** (`Video`, launcher-api): one video a video source lists, such as a Telegram post with a
video: its id, title, caption, date, length, thumbnail and link.

**Video download** (`video_downloads.rs`, `MediaCmd::Download`): one video saved into a new
folder of its own in the videos folder. The download manager checks its size, and asks the
plugin for the file's address at each start. It stays saved under `app.video_downloads` until
it ends.

**Videos folder** (`VIDEOS_FOLDER`, `videos`): the player's folder for videos, which a `videos`
plugin asks for in `permissions.filesystem`. `~/Videos/Marah` by default, `~/Movies/Marah` on
macOS.

**Video source** (`VideoSource`, launcher-api): one place a `videos` plugin reads videos from,
such as one Telegram channel. The Media Catalog shows a chip for it.

**Visit** (`stack::Visit`): one screen on the stack, with the game the player selected on it.
Back shows the visit under it as the player left it.

**VPN rule** (`VpnRule`): "Download only through a VPN" as every area reads it: the setting,
the picked VPN, the VPNs' source and whether a plugin waits for the VPN. Plugins get it as
their VPN gate.

**Windows** (`Windows`): the port for the desktop's windows: which window is in front, bringing
a game's window or the launcher's to the front, and whether a game has a window.

**Windows contract** (`contract::windows`): what the sessions rely on from every `Windows`
adapter: `has_window` answers for the processes it is given, and `show_game` shows nothing for
processes without a window. Checked against the app's `SystemWindows` and the fake `FakeWindows`.
