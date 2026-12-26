# The core holds the catalog once, and reads details by key

Status: proposed.

## Context

The launcher must run on a 2 GB device: idle at most 250 MB, and flat while the player pages
through the Catalog. At an idle start with the bundled catalogs (13,208 games), the live heap is
388 MB (dhat, in process), with a peak of 490 MB. The catalog takes about 143 MB of it:

| Owner | Live |
|---|---|
| The Game Catalog plugin's parsed copy of each console (`parsed`) | 64 MB |
| The core's copy of the releases, which the plugin clones for it (`Catalogs::list`) | 44 MB |
| What the core builds from them: offers, names, groups, grid data | 35 MB |

Slint keeps about 245 MB after it compiles a theme: for each component it keeps the
compiler's type loaders, which only its live preview needs. That is a separate decision, made
apart from this ADR: the launcher builds a patched copy of `slint-interpreter`
(`third_party/slint-interpreter/`) that drops them, and a shown theme keeps 99 MB (dhat, the
memory test `a_shown_theme_keeps_none_of_slint_s_compile_state`). Without it, idle at 250 MB is
not reachable, whatever this ADR does.

Two copies of each catalog stay in memory: the plugin's, and the core's. The core holds every
field of every release, though the grid needs a few of them, and the rest only for the one game
the player opens. And each start parses about 60 MB of catalog files, which sets the peak.

## Decision

1. **One copy, named.** A `Releases` plugin gives the catalog of a console without its
   releases, and names its copy in it (`ReleaseList::copy`): `header(console)` (API 0.9.1). A
   list with no name is the whole list. The default is `releases()` with no name, so the core
   reads the whole list each time, as before, with one call. `header()` counts as an ask, as
   `releases()` does: the plugin marks the console asked and starts its fetch and refresh.
   The name covers every input that changes the list: the file's copy, the refreshed copy, and
   the settings that filter it (`hide_without_images`, the console's "Show" toggle). A plugin
   whose list changes for other reasons (a store's favorites) names no copy. `header()` reads no
   catalog file: it answers from the copy names the plugin already keeps, and each copy's
   version and time, read once a run from the top-level fields of its file with no topic
   built. The core asks for the list (`releases`) only when it holds no list of that name.
   The Game Catalog names a copy by its file (the bundled, fetched or refreshed copy) and its
   `hide_without_images` setting. A console whose "Show" toggle is off has no catalog.
2. **The plugin lets go.** Once it hands a list over, the plugin keeps no parsed list. Its own
   work reads the file again: a refresh merges the base file, so it parses that file then. No
   caller that runs for each player action parses a catalog file. A fetched copy read whole
   when it was fetched; a start checks it by its top-level fields only.
3. **Heads and bodies, both stored.** The core splits each release into a head and a body. The
   head holds what every card, filter, sort, disk check and ownership check reads. The body
   holds the rest: what only the Game Hub, the download sheet and an install read. The rule
   decides, not a list: the code changes `Offer.releases` to the head type, and the compiler
   names each use. The core stores the heads and the bodies under the copy's name. A start
   whose copies the store holds reads the heads from it, and parses no catalog file.
   As the compiler left it, a head holds the release's names and ids, its version, region,
   size, dates, seeders, whether it has a torrent, its first picture, its genre, publisher,
   release date and compatibility facts, and of its store data the publisher, genres, release
   date and the icon, cover, background and logo (`HeadArt`). The body is the whole release.
4. **Bodies are read into state, not in a view.** The view never reads the store. When the
   player opens a game, the details flow (ADR 0002) reads the bodies of its offer into its
   details (`Detail.releases`). The Game Hub's releases come from there, so they show once the
   details are in: the wait the Game Hub has for any game's details. Its store data (words,
   screenshots) fills in from the bodies then too, and so does a game's that its offer
   installed. After each catalog read, the details that hold bodies load again, so an open Game
   Hub lists the new copy's releases. A download reads its release by id from the store. The
   bodies stay with the details, as the details stay: about 4.5 KB for each release that a
   Game Hub opened in the run lists.
5. **The store is a cache, and never a must.** The app owns one file, `cache/releases.redb` in
   the data folder. Each catalog's copy has a stamp: the records' format, the app's version and
   the copy's name. A copy of another stamp, or a record that doesn't read, is no copy: the core
   fills it again from the plugins, with no migration. A file that doesn't open as a store is
   made again. A file that another launcher holds locked is left as it is, and the core uses an
   in-memory store for the run, as it held the catalog before. A write that fails keeps what
   the store had: a write is all of a copy, or none of it.
6. **One port.** The core reads and writes the store through a trait (`ReleaseStore`): put a
   copy's releases, get the heads of a copy, get releases whole by id, forget a catalog. A
   catalog is named by its plugin and its console. Of two releases with one id, the first
   stands; the real catalogs have none. The trait and the in-memory store are in the core. The
   redb store is in a crate of its own, `launcher-release-store`, not in the app crate: the
   tests crate can't link the app's binary, and the memory guard needs the redb store. Tests
   use the in-memory store, so the seam tests make no files. One contract suite
   (`launcher_testkit::contract::release_store`) runs on both stores.
7. **Encoding.** Records are encoded with `postcard`. It can't read the API's `ImageSource`,
   which is tagged for the plugins' JSON, so the store has its own record types. Each
   conversion takes the API type apart field by field: a field the API adds fails the build
   until the record has it. postcard is positional, so a test pins the bytes of one sample
   record: a change to the shape of a record fails it until the format goes up. The store's
   cache is 8 MB; redb holds at most half of it of a write's pages.
   `zstd` is not used. On the bundled catalogs (17,201 releases, a release build), the bodies'
   records are 31 MB, and 15 MB each packed with zstd at level 3. The store's file is 68 MB.
   Writing every catalog takes 0.8 s with their parse. zstd would save disk only, and the
   targets are memory.

## Consequences

- The plugin's 64 MB goes once the core holds the list. The core's 79 MB shrinks to the heads
  and what it builds from them. A warm start parses no catalog file, so the peak goes down too.
- Measured (dhat, 13,208 games of the bundled catalogs' mean size, a list of them 56 MB): with
  points 3 to 7 in, the heap a catalog adds to the core is 92 MB with the in-memory store and
  21 MB with the redb store, and the plugin keeps one more list. With points 1 and 2 in too,
  the plugin and the core together keep 20.5 MB. On the bundled catalogs, a release is 4.5 KB
  whole and 1.1 KB as a head.
- Opening a Game Hub reads the bodies of one offer from disk. How long that takes on a slow
  disk is not measured yet.
- A new field a view needs on every card goes in the head. A field only the Game Hub shows goes
  in the body.
- The store forgets the catalog of a console turned off or a plugin removed: each read of the
  catalogs forgets every catalog in the store that it didn't read.
- The cache file can be deleted at any time: the next start fills it again, at the cost of one
  read of each catalog.
- A launcher older than this one ignores the file.
