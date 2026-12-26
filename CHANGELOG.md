# Changelog

## [0.27.2](https://github.com/MarahHQ/marah-launcher/compare/v0.27.1...v0.27.2) (2026-12-26)


### Bug Fixes

* **media:** show a cover replaced under the same file name after a restart ([#165](https://github.com/MarahHQ/marah-launcher/issues/165)) ([b77456c](https://github.com/MarahHQ/marah-launcher/commit/b77456ce4b90970dbb61990f5fea615f2b3873f8))

## [0.27.1](https://github.com/MarahHQ/marah-launcher/compare/v0.27.0...v0.27.1) (2026-12-26)


### Bug Fixes

* **release:** keep the version of the patched slint-interpreter in Cargo.lock ([#163](https://github.com/MarahHQ/marah-launcher/issues/163)) ([7b78179](https://github.com/MarahHQ/marah-launcher/commit/7b781794647f431c4d06e9a47278eda9dcd12de1))

## [0.27.0](https://github.com/MarahHQ/marah-launcher/compare/v0.26.1...v0.27.0) (2026-12-26)


### ⚠ BREAKING CHANGES

* UI API 0.10.0. Library.games holds only the grid's window: a theme reads a card with Games.card(n), and a grid of its own sends GridWindow. A theme on the kit's Grid and Games needs only ui_api = "^0.10".

### Bug Fixes

* **archives:** keep each file's run permission when libarchive unpacks it ([659c774](https://github.com/MarahHQ/marah-launcher/commit/659c7747948a6d9e02812c3b246606c6df9b77bd))
* **media:** show a cover whose file is over 16 MB ([#162](https://github.com/MarahHQ/marah-launcher/issues/162)) ([0630b82](https://github.com/MarahHQ/marah-launcher/commit/0630b825c98dbabaf3335ef826491d352b2b72cf))
* use far less memory for the catalog, themes and 7z archives ([#161](https://github.com/MarahHQ/marah-launcher/issues/161)) ([1cdd7ac](https://github.com/MarahHQ/marah-launcher/commit/1cdd7ac21142c7c91676a6f21d8ecdbe5fb77eaf))

## [0.26.1](https://github.com/MarahHQ/marah-launcher/compare/v0.26.0...v0.26.1) (2026-12-25)


### Bug Fixes

* downloads no longer share one torrent, and Switch packs install each game ([#158](https://github.com/MarahHQ/marah-launcher/issues/158)) ([2dd8911](https://github.com/MarahHQ/marah-launcher/commit/2dd89110d5a95c675d902474feeb123858578bc1))

## [0.26.0](https://github.com/MarahHQ/marah-launcher/compare/v0.25.1...v0.26.0) (2026-12-19)


### ⚠ BREAKING CHANGES

* **release:** no Intel Mac release after 0.25.0; the Mac files are named marah-launcher-macos-aarch64 instead of marah-launcher-macos-universal.

### Bug Fixes

* **tests:** wait for a download's own start before the engine is asked about it; serde_json 1.0.157 ([#153](https://github.com/MarahHQ/marah-launcher/issues/153)) ([160db0c](https://github.com/MarahHQ/marah-launcher/commit/160db0c79a418c4ae4602e62df7bce3812f73d89))


### Miscellaneous Chores

* **release:** ship the macOS app for Apple Silicon only ([#154](https://github.com/MarahHQ/marah-launcher/issues/154)) ([87efba9](https://github.com/MarahHQ/marah-launcher/commit/87efba9a4c21d7c6e58867766279551a158667f2))

## [0.25.1](https://github.com/MarahHQ/marah-launcher/compare/v0.25.0...v0.25.1) (2026-12-17)


### Bug Fixes

* fast Catalog scroll and search, searches that clear, and game downloads that start and resume ([#151](https://github.com/MarahHQ/marah-launcher/issues/151)) ([b66b735](https://github.com/MarahHQ/marah-launcher/commit/b66b735e37a59cbc6b8f0e8295f28acde3eb9eb9))

## [0.25.0](https://github.com/MarahHQ/marah-launcher/compare/v0.24.2...v0.25.0) (2026-12-08)


### Features

* **media:** open folder for media, and manage groups in one place ([#149](https://github.com/MarahHQ/marah-launcher/issues/149)) ([2402278](https://github.com/MarahHQ/marah-launcher/commit/24022785ee8293687f61db75899dce1c95bcc2ce))

## [0.24.2](https://github.com/MarahHQ/marah-launcher/compare/v0.24.1...v0.24.2) (2026-12-06)


### Bug Fixes

* **media:** read the videos folders, the sources and the badges one at a time ([24bdb3b](https://github.com/MarahHQ/marah-launcher/commit/24bdb3b14f08f2030b88141d6e1e0c7cf14aafc0))

## [0.24.1](https://github.com/MarahHQ/marah-launcher/compare/v0.24.0...v0.24.1) (2026-12-06)


### Bug Fixes

* **deps:** go back to rsa 0.9, which the PS4 package reader builds with ([2bbe74d](https://github.com/MarahHQ/marah-launcher/commit/2bbe74d7a43e571adf0ca78a5497b3bd918a171f))

## [0.24.0](https://github.com/MarahHQ/marah-launcher/compare/v0.23.1...v0.24.0) (2026-12-05)


### Features

* **api:** plugin API 0.9 for videos, popups and media actions ([cd71c9e](https://github.com/MarahHQ/marah-launcher/commit/cd71c9eea9f6c0a2f8ad3e21a455e8d72fde51f4))
* **kit:** the contract and kit components for the Media pages ([75fcc4a](https://github.com/MarahHQ/marah-launcher/commit/75fcc4a688563082a55a10b83b3ee3ddb3153977))
* **media:** Media mode in the core ([8bdc841](https://github.com/MarahHQ/marah-launcher/commit/8bdc84124481357e510e27a8ff6f9dbe67f088b2))
* **player:** play videos in the window with libmpv ([c29a897](https://github.com/MarahHQ/marah-launcher/commit/c29a89790104c75d1cbc75460638caa12278c994))
* **telegram:** a plugin that lists and downloads videos from Telegram channels ([cbeb89e](https://github.com/MarahHQ/marah-launcher/commit/cbeb89e43a8c887d5b8071602ddeeb5290fbb13e))
* **themes:** the Media pages in the Default and Classic themes ([25a22c7](https://github.com/MarahHQ/marah-launcher/commit/25a22c7b9822d94ea24895a98cd96f78adbcbebf))


### Bug Fixes

* **player:** clippy on Windows, where the keep-awake Screen is a unit struct ([1e3ac79](https://github.com/MarahHQ/marah-launcher/commit/1e3ac792adeeb4e5e4460428b92998c5b91c2c2a))
* **release-catalog:** read a PC title with a Cyrillic group without a panic ([b3756a9](https://github.com/MarahHQ/marah-launcher/commit/b3756a9bc7649d7c44670896e9a38c32b32d11d8))

## [0.23.1](https://github.com/MarahHQ/marah-launcher/compare/v0.23.0...v0.23.1) (2026-12-03)


### Bug Fixes

* **deps:** update curve25519-dalek to 5.1.0 for RUSTSEC-2026-0620 ([f511782](https://github.com/MarahHQ/marah-launcher/commit/f5117825ed381674a22cb2036874404aa4b1f720))

## [0.23.0](https://github.com/MarahHQ/marah-launcher/compare/v0.22.0...v0.23.0) (2026-12-03)


### Features

* Steam's launch-option dialog shows under Gamescope, and no "How far did it get?" question after a game closes ([ca094e2](https://github.com/MarahHQ/marah-launcher/commit/ca094e2b42c95b7e84d4fafa4cdfb854df78453d))

## [0.22.0](https://github.com/MarahHQ/marah-launcher/compare/v0.21.0...v0.22.0) (2026-11-27)


### Features

* Retro is one system on Home and in the Library's and Catalog's chips, while each game's badge names its console ([d9ff601](https://github.com/MarahHQ/marah-launcher/commit/d9ff6016b33845c67c5fb68c334bb794be3f1103))

## [0.21.0](https://github.com/MarahHQ/marah-launcher/compare/v0.20.0...v0.21.0) (2026-11-27)


### ⚠ BREAKING CHANGES

* an emulator can play several consoles, each turned on or off on its page (API 0.7.0)

### Features

* a RetroArch build that lacks a retro plugin's core installs again and gets it, without downloading RetroArch again ([8c64d26](https://github.com/MarahHQ/marah-launcher/commit/8c64d26ffd003d89616382f9695f16ccd3483eab))
* an emulator can play several consoles, each turned on or off on its page (API 0.7.0) ([f55013f](https://github.com/MarahHQ/marah-launcher/commit/f55013fd2b2b22a8dea1c8dc8c1a4a40a8cc16b5))
* one Retro plugin plays the NES, Genesis and Atari 2600, each turned on or off on its page, in place of the NES and Genesis plugins ([17872e6](https://github.com/MarahHQ/marah-launcher/commit/17872e657204df90c89d205ba2b426add9597ad0))
* the Retro plugin imports every console's BIOS files from one archive, retro-bios.zip ([a83e3c8](https://github.com/MarahHQ/marah-launcher/commit/a83e3c8f71e1f9de884e4d47ef54358d518f0650))


### Bug Fixes

* an install unpacks a 7z again when a path it keeps is missing, and leaves RetroArch's own archive alone ([5cd5ba0](https://github.com/MarahHQ/marah-launcher/commit/5cd5ba02348e1dace61ddc52b4ddeaf9cdd03b74))

## [0.20.0](https://github.com/MarahHQ/marah-launcher/compare/v0.19.0...v0.20.0) (2026-11-26)


### Features

* a Picture setting for the RetroArch consoles: smooth edges (hq2x) by default, sharp pixels or an old TV (CRT) ([ae34394](https://github.com/MarahHQ/marah-launcher/commit/ae343941b6410d0dc219e840d136da444b0a167b))

## [0.19.0](https://github.com/MarahHQ/marah-launcher/compare/v0.18.1...v0.19.0) (2026-11-23)


### ⚠ BREAKING CHANGES

* emulators import their system files from one archive on their page, in place of the PS4 and Switch downloads (API 0.6.0)

### Features

* emulators import their system files from one archive on their page, in place of the PS4 and Switch downloads (API 0.6.0) ([b150788](https://github.com/MarahHQ/marah-launcher/commit/b150788b7dad72f7c99db53a66c41ae05c8f41d5))

## [0.18.1](https://github.com/MarahHQ/marah-launcher/compare/v0.18.0...v0.18.1) (2026-11-23)


### Bug Fixes

* the third-party sources step makes dist/, which a fresh checkout no longer has ([65f6661](https://github.com/MarahHQ/marah-launcher/commit/65f66612b16b6c7a0008c98f386874e4d63ad98b))

## [0.18.0](https://github.com/MarahHQ/marah-launcher/compare/v0.17.3...v0.18.0) (2026-11-23)


### ⚠ BREAKING CHANGES

* plugins can share one data folder, and downloads unpack a 7z, or part of one (API 0.5.0)

### Features

* **catalog:** a forum of many consoles feeds a catalog by its title tags, and the PS1, NES and Genesis catalogs ([0653006](https://github.com/MarahHQ/marah-launcher/commit/0653006c7e8aa2c9bfe4d5c20e9188de1c0fbf3c))
* **catalog:** a refresh starts from the published catalogs, and git ignores the collector's work folder ([93e8a01](https://github.com/MarahHQ/marah-launcher/commit/93e8a017b10256d329a97b949d4a87ace8f20449))
* NES, Genesis and PS1 on one shared RetroArch, with their saves in backups ([e1592c2](https://github.com/MarahHQ/marah-launcher/commit/e1592c2e7c25a3f7cf7b25e7119c49cdf91c4b13))
* new system icons, All games icon and retro covers, drawn through librsvg ([1b380f6](https://github.com/MarahHQ/marah-launcher/commit/1b380f699e8e482f0e7eae05eaa81bee7a9b9730))
* plugins can share one data folder, and downloads unpack a 7z, or part of one (API 0.5.0) ([c26b778](https://github.com/MarahHQ/marah-launcher/commit/c26b778f33e2a5427e9390ea1838f7de71a81b40))
* **theme:** the Home list fades at its ends, marks the systems out of sight, and its focus ring follows the icons' corners ([2bb73b3](https://github.com/MarahHQ/marah-launcher/commit/2bb73b3e92e9d4cad502094a8600176df3b829e7))


### Bug Fixes

* a game's page shows no empty title id row ([3333f75](https://github.com/MarahHQ/marah-launcher/commit/3333f7591939f20d29790e2c785bd7e1029fbea3))

## [0.17.3](https://github.com/MarahHQ/marah-launcher/compare/v0.17.2...v0.17.3) (2026-11-22)


### Bug Fixes

* a game installed from a catalog download gets its game file and art from the catalog's details ([103fed3](https://github.com/MarahHQ/marah-launcher/commit/103fed3a0e0c1e2c6e6bc360cf358a9fd43ac569))
* **deps:** url 2.5.9 for RUSTSEC-2026-0592 ([4b7be8b](https://github.com/MarahHQ/marah-launcher/commit/4b7be8b6d38a7d093b8521c2dbb0295df5184a33))
* torrents take peers' connections on a port the router forwards, and a download that gets no bytes for 2 minutes starts again ([570ecb3](https://github.com/MarahHQ/marah-launcher/commit/570ecb33427ffd9942f6bfc1594facfa7d1366ff))

## [0.17.2](https://github.com/MarahHQ/marah-launcher/compare/v0.17.1...v0.17.2) (2026-11-21)


### Bug Fixes

* a download with no peer for 2 minutes starts again to find the swarm anew ([f30c3ca](https://github.com/MarahHQ/marah-launcher/commit/f30c3ca4f44e7a2447eef863bfe1016f44276dd0))

## [0.17.1](https://github.com/MarahHQ/marah-launcher/compare/v0.17.0...v0.17.1) (2026-11-20)


### Bug Fixes

* each pad press counts once while Steam runs, and the top bar's focus marks are right ([5f3f911](https://github.com/MarahHQ/marah-launcher/commit/5f3f911bee652f60b16af5ace3c8fcc66943aa56))

## [0.17.0](https://github.com/MarahHQ/marah-launcher/compare/v0.16.1...v0.17.0) (2026-11-20)


### Features

* Switch and Steam on macOS and Windows, and PS5 builds from upstream on macOS ([8048218](https://github.com/MarahHQ/marah-launcher/commit/8048218594fa4e08f4cbbd4a1b6b7348d339e021))

## [0.16.1](https://github.com/MarahHQ/marah-launcher/compare/v0.16.0...v0.16.1) (2026-11-20)


### Bug Fixes

* the Game Hub shows the card's cover while its own loads, and a livelier demo ([37e96d1](https://github.com/MarahHQ/marah-launcher/commit/37e96d1805c67d3c7598667324c64687392a77fb))

## [0.16.0](https://github.com/MarahHQ/marah-launcher/compare/v0.15.0...v0.16.0) (2026-11-20)


### ⚠ BREAKING CHANGES

* the top bar shows what matters, and a tray holds the rest ([#107](https://github.com/MarahHQ/marah-launcher/issues/107))
* the player manages the machine in every mode and on every OS ([#106](https://github.com/MarahHQ/marah-launcher/issues/106))
* drives, a folder browser, and a smoother Settings ([#103](https://github.com/MarahHQ/marah-launcher/issues/103))

### Features

* drives, a folder browser, and a smoother Settings ([#103](https://github.com/MarahHQ/marah-launcher/issues/103)) ([5e4e3b2](https://github.com/MarahHQ/marah-launcher/commit/5e4e3b264a35e3baf590f3d3818320866482e40e))
* the player manages the machine in every mode and on every OS ([#106](https://github.com/MarahHQ/marah-launcher/issues/106)) ([adebb04](https://github.com/MarahHQ/marah-launcher/commit/adebb048809727a509e47b188bbb0c0cad4b3898))
* the top bar shows what matters, and a tray holds the rest ([#107](https://github.com/MarahHQ/marah-launcher/issues/107)) ([8f7ea82](https://github.com/MarahHQ/marah-launcher/commit/8f7ea82aac9da0faaa83a4d54e726502a84b5267))


### Bug Fixes

* a cancel never claims to stop a program it can't stop, and asks the installer to stop ([#105](https://github.com/MarahHQ/marah-launcher/issues/105)) ([73774cc](https://github.com/MarahHQ/marah-launcher/commit/73774cc3d01d6863a565bf36aba4799d062adc6f))

## [0.15.0](https://github.com/MarahHQ/marah-launcher/compare/v0.14.0...v0.15.0) (2026-11-19)


### Features

* the follow-ups from the reviews of [#69](https://github.com/MarahHQ/marah-launcher/issues/69) to [#97](https://github.com/MarahHQ/marah-launcher/issues/97) ([#98](https://github.com/MarahHQ/marah-launcher/issues/98)) ([03ecec7](https://github.com/MarahHQ/marah-launcher/commit/03ecec79b1e98fe1ad91fe3809846c1b9ae7e96e))


### Bug Fixes

* **assets:** the logo's gamepad has the icon's dark body, as on the website ([#100](https://github.com/MarahHQ/marah-launcher/issues/100)) ([ee45286](https://github.com/MarahHQ/marah-launcher/commit/ee452862d86a498b4c2276206da40c3807885b26))
* **installs:** the follow-ups from the review of [#98](https://github.com/MarahHQ/marah-launcher/issues/98) ([#101](https://github.com/MarahHQ/marah-launcher/issues/101)) ([d192a22](https://github.com/MarahHQ/marah-launcher/commit/d192a22a70bff2a1e3d090482b33621f09fb30e3))

## [0.14.0](https://github.com/MarahHQ/marah-launcher/compare/v0.13.0...v0.14.0) (2026-11-19)


### ⚠ BREAKING CHANGES

* **themes:** the shell and game-list behaviour live in the kit, and the theme contract is 0.5.0 ([#81](https://github.com/MarahHQ/marah-launcher/issues/81))

### Features

* **themes:** the core words a download's state and a release's Download button, and the kit shows them ([#91](https://github.com/MarahHQ/marah-launcher/issues/91)) ([0a3c399](https://github.com/MarahHQ/marah-launcher/commit/0a3c399edaeb8c32c6f28aeea3ae77c0b91120dc))
* **themes:** the core words a release's title, its peers and its download sheet line, and the kit shows them ([#93](https://github.com/MarahHQ/marah-launcher/issues/93)) ([f358e59](https://github.com/MarahHQ/marah-launcher/commit/f358e59552cb391b8b0db0f6e3df613ab7f3334b))


### Bug Fixes

* **archives:** an archive whose links chain out of the folder, or with a file under a link, is refused before anything is written ([#69](https://github.com/MarahHQ/marah-launcher/issues/69)) ([d918b81](https://github.com/MarahHQ/marah-launcher/commit/d918b814f4df72aeff70b469cddcc1496bfc61fc))
* **build:** the vendored oozextract is its own workspace, so the check runs in a worktree inside the checkout ([#82](https://github.com/MarahHQ/marah-launcher/issues/82)) ([4326b7b](https://github.com/MarahHQ/marah-launcher/commit/4326b7b344560d742f45bd049b2825627f70294a))
* **catalog:** the catalog sources are fetched in the plugin's own task, and a failed fetch waits before it tries again ([#86](https://github.com/MarahHQ/marah-launcher/issues/86)) ([e716f09](https://github.com/MarahHQ/marah-launcher/commit/e716f0927557957a90e2ea612cba3836c25f3c62))
* **core:** a plugin's file is written whole, so a reader or a crash never finds it half written ([#95](https://github.com/MarahHQ/marah-launcher/issues/95)) ([7258267](https://github.com/MarahHQ/marah-launcher/commit/725826795e8bbd11e45ab9fef40a9dfb651ebff9))
* **core:** every plugin call at close down and in the system settings goes through the guard ([#84](https://github.com/MarahHQ/marah-launcher/issues/84)) ([46d065e](https://github.com/MarahHQ/marah-launcher/commit/46d065e2884825939e44d5d5aee03c47e15669c8))
* **core:** the Catalog's off-screen grid is kept by navigation and the catalog read, not by the view ([#89](https://github.com/MarahHQ/marah-launcher/issues/89)) ([7c3fd23](https://github.com/MarahHQ/marah-launcher/commit/7c3fd230ad307acab337d212892541ce222ee499))
* **emulators:** an emulator build doesn't install twice at once ([#71](https://github.com/MarahHQ/marah-launcher/issues/71)) ([c761e80](https://github.com/MarahHQ/marah-launcher/commit/c761e802c906d6b5417fcd70d8504d214d23b3e9))
* **hub:** the Game Hub lights a button only while the keys are on the button row ([#92](https://github.com/MarahHQ/marah-launcher/issues/92)) ([f32db9a](https://github.com/MarahHQ/marah-launcher/commit/f32db9a2fc0141f197f13b7a9a4192e05552cb89))
* **themes:** the shell and game-list behaviour live in the kit, and the theme contract is 0.5.0 ([#81](https://github.com/MarahHQ/marah-launcher/issues/81)) ([4f3f63f](https://github.com/MarahHQ/marah-launcher/commit/4f3f63faa42d44c740eb304a7f27abdc108352b2))

## [0.13.0](https://github.com/MarahHQ/marah-launcher/compare/v0.12.0...v0.13.0) (2026-11-18)


### Features

* **torrents:** a download with files left out shares the files it has ([#65](https://github.com/MarahHQ/marah-launcher/issues/65)) ([0c42b83](https://github.com/MarahHQ/marah-launcher/commit/0c42b83ccacfba82080bebbff0bdab78e9b2e0c9))


### Bug Fixes

* **hub:** a version's Game Hub shows the player's result for the installed game it is ([#63](https://github.com/MarahHQ/marah-launcher/issues/63)) ([48ac94d](https://github.com/MarahHQ/marah-launcher/commit/48ac94d678500d5e7f2795dd3268646ecc5e6f43))

## [0.12.0](https://github.com/MarahHQ/marah-launcher/compare/v0.11.1...v0.12.0) (2026-11-18)


### Features

* **catalog:** offers you don't have get their emulator's community result by title id ([#61](https://github.com/MarahHQ/marah-launcher/issues/61)) ([a744e40](https://github.com/MarahHQ/marah-launcher/commit/a744e40d8674bf87a4c84e6240c3a299208f2228))

## [0.11.1](https://github.com/MarahHQ/marah-launcher/compare/v0.11.0...v0.11.1) (2026-11-18)


### Bug Fixes

* **catalog:** counts match the cards, hide one version or every one, and versions read the installed game's community result ([#60](https://github.com/MarahHQ/marah-launcher/issues/60)) ([614d559](https://github.com/MarahHQ/marah-launcher/commit/614d559abaa67506aa9c8cce8d9b4de6014f8791))
* Send ratings on Windows, and download and install on one drive and after a restart ([#58](https://github.com/MarahHQ/marah-launcher/issues/58)) ([4649009](https://github.com/MarahHQ/marah-launcher/commit/4649009be360658bb761ce5a157c8e2f1c91bec0))

## [0.11.0](https://github.com/MarahHQ/marah-launcher/compare/v0.10.1...v0.11.0) (2026-11-18)


### Features

* a forgiving game search, with best matches and recent searches on the keyboard ([#54](https://github.com/MarahHQ/marah-launcher/issues/54)) ([de394ff](https://github.com/MarahHQ/marah-launcher/commit/de394ffee8f146a30379da0978bc8a100ac6b4ae))
* a notice tells the player when the battery falls to 20% and to 10% ([#51](https://github.com/MarahHQ/marah-launcher/issues/51)) ([8f60c68](https://github.com/MarahHQ/marah-launcher/commit/8f60c68a50a5bcd26a0f90a346345170b5e67072))
* **catalog:** one card per game across consoles, with the version best for this PC ([#56](https://github.com/MarahHQ/marah-launcher/issues/56)) ([bfb6b9e](https://github.com/MarahHQ/marah-launcher/commit/bfb6b9eb05902f3a9f87b7e8a0096c312a4d16cf))
* **core:** an AppImage update downloads only the blocks that changed ([#53](https://github.com/MarahHQ/marah-launcher/issues/53)) ([8df3592](https://github.com/MarahHQ/marah-launcher/commit/8df359293b1db0a1aa06e2aa2c8ec551e1c0796a))
* download and install in one step, with a choice of files and the drives' free space ([#57](https://github.com/MarahHQ/marah-launcher/issues/57)) ([e4403fa](https://github.com/MarahHQ/marah-launcher/commit/e4403fa3f57fc3049a5d363f956724b3de21d8ba))
* Send ratings sends the player's results to the community compatibility lists ([#55](https://github.com/MarahHQ/marah-launcher/issues/55)) ([17e3d3e](https://github.com/MarahHQ/marah-launcher/commit/17e3d3e239edd6f8e143f0e7c8536224776f32ed))

## [0.10.1](https://github.com/MarahHQ/marah-launcher/compare/v0.10.0...v0.10.1) (2026-11-18)


### Bug Fixes

* **shadps4:** in a PS1 game on PS4, the controller's Start is START ([#49](https://github.com/MarahHQ/marah-launcher/issues/49)) ([254935d](https://github.com/MarahHQ/marah-launcher/commit/254935df9b2d5a1acdf4eaf42015bcb6a5b201d7))

## [0.10.0](https://github.com/MarahHQ/marah-launcher/compare/v0.9.0...v0.10.0) (2026-11-18)


### Features

* **shadps4:** an Ask at start switch for the PS4 system files; backups leave them out ([#45](https://github.com/MarahHQ/marah-launcher/issues/45)) ([86993a4](https://github.com/MarahHQ/marah-launcher/commit/86993a4be78998f5703b278d148218fb15b73907))


### Bug Fixes

* **shadps4:** no Save Migration box at shadPS4's first start when there are no old saves ([#48](https://github.com/MarahHQ/marah-launcher/issues/48)) ([ad384e1](https://github.com/MarahHQ/marah-launcher/commit/ad384e13dd9f2bd6a38a5b876862a0cdda5eef8a))
* **shadps4:** the touchpad button clicks the right half, so PS1 games on PS4 start ([#47](https://github.com/MarahHQ/marah-launcher/issues/47)) ([60359ce](https://github.com/MarahHQ/marah-launcher/commit/60359ce9d75a0c3b2d60d5e96d5cb2ec0164d95e))

## [0.9.0](https://github.com/MarahHQ/marah-launcher/compare/v0.8.0...v0.9.0) (2026-11-17)


### Features

* **shadps4:** the start asks to install the missing PS4 system files ([#43](https://github.com/MarahHQ/marah-launcher/issues/43)) ([3a6c83a](https://github.com/MarahHQ/marah-launcher/commit/3a6c83a048cc294df0119d15eaab632ccc30cccf))

## [0.8.0](https://github.com/MarahHQ/marah-launcher/compare/v0.7.1...v0.8.0) (2026-11-17)


### Features

* the Switch firmware asks before it installs; consoles on the boot screen; parallel installs ([#40](https://github.com/MarahHQ/marah-launcher/issues/40)) ([5e2a4ec](https://github.com/MarahHQ/marah-launcher/commit/5e2a4ec94b64b164f29b1519f3a1233ecd4224fd))

## [0.7.1](https://github.com/MarahHQ/marah-launcher/compare/v0.7.0...v0.7.1) (2026-11-17)


### Bug Fixes

* the boot screen says when no own build is picked, and that a first firmware download could not install ([#38](https://github.com/MarahHQ/marah-launcher/issues/38)) ([fdd856e](https://github.com/MarahHQ/marah-launcher/commit/fdd856e0f46e781a394f80fd4fd9e6793589df45))

## [0.7.0](https://github.com/MarahHQ/marah-launcher/compare/v0.6.0...v0.7.0) (2026-11-17)


### Features

* the boot screen shows and waits for the start's installs; Switch firmware updates on its own ([#37](https://github.com/MarahHQ/marah-launcher/issues/37)) ([2d76d95](https://github.com/MarahHQ/marah-launcher/commit/2d76d95144e5fe80f3944caf7419524e979ddfbf))


### Bug Fixes

* **core:** Home's systems and the Emulators list go by name; services last ([#35](https://github.com/MarahHQ/marah-launcher/issues/35)) ([ceee1fc](https://github.com/MarahHQ/marah-launcher/commit/ceee1fc835ccab734ea7a49e725d779e1a0fb450))

## [0.6.0](https://github.com/MarahHQ/marah-launcher/compare/v0.5.2...v0.6.0) (2026-11-17)


### Features

* **core:** emulators with no build install a minute after the start ([#32](https://github.com/MarahHQ/marah-launcher/issues/32)) ([992479a](https://github.com/MarahHQ/marah-launcher/commit/992479ae680e0b7644f9e1911f3a54b594856b2c))


### Bug Fixes

* **core:** emulators install and update right after the start, not a minute later ([#34](https://github.com/MarahHQ/marah-launcher/issues/34)) ([ec1ad77](https://github.com/MarahHQ/marah-launcher/commit/ec1ad7789eb6cabe7c8c5f07f5718ee91247e0f3))

## [0.5.2](https://github.com/MarahHQ/marah-launcher/compare/v0.5.1...v0.5.2) (2026-11-17)


### Bug Fixes

* **deny:** accept the chrono unmaintained advisory that comes in through Slint ([#29](https://github.com/MarahHQ/marah-launcher/issues/29)) ([6a2d6ab](https://github.com/MarahHQ/marah-launcher/commit/6a2d6ab73f8f5073727482464f0b7746eee18db9))
* **packaging:** the AppImage takes libxkbcommon from the system; its own copy crashed at start on Fedora 45 ([#31](https://github.com/MarahHQ/marah-launcher/issues/31)) ([5e01eb8](https://github.com/MarahHQ/marah-launcher/commit/5e01eb87d1c34c35f9cc4a1e5897a556b9f5078f))

## [0.5.1](https://github.com/MarahHQ/marah-launcher/compare/v0.5.0...v0.5.1) (2026-11-17)


### Bug Fixes

* **kit:** a plugin's page ends with About (its blocks and facts), and another plugin's page opens at its top ([#27](https://github.com/MarahHQ/marah-launcher/issues/27)) ([b0ca42b](https://github.com/MarahHQ/marah-launcher/commit/b0ca42b0b80e23aaa2caebaaad821ebcb2036eca))

## [0.5.0](https://github.com/MarahHQ/marah-launcher/compare/v0.4.0...v0.5.0) (2026-11-17)


### Features

* **kit:** a plugin's page and a game's own settings are one page like Settings ([#25](https://github.com/MarahHQ/marah-launcher/issues/25)) ([1d87954](https://github.com/MarahHQ/marah-launcher/commit/1d87954ea47beb4184b98123616a41f8193c7db9))

## [0.4.0](https://github.com/MarahHQ/marah-launcher/compare/v0.3.0...v0.4.0) (2026-11-17)


### ⚠ BREAKING CHANGES

* game folders hold launcher_game.json and launcher_art/. The launcher renames the marah_game.json and marah_art/ that 0.2.0 and 0.3.0 wrote the first time it reads a folder; an older build no longer reads a renamed folder.

### Features

* a game folder's file and art folder are launcher_game.json and launcher_art, names without the product's ([#19](https://github.com/MarahHQ/marah-launcher/issues/19)) ([55a89d2](https://github.com/MarahHQ/marah-launcher/commit/55a89d21a14f7788c02044816591e66d41f9b381))
* **kit:** Settings' sections go in their order of use: System, Games, Downloads, Launcher, Updates, Backup, This PC, Power ([#21](https://github.com/MarahHQ/marah-launcher/issues/21)) ([4a8399d](https://github.com/MarahHQ/marah-launcher/commit/4a8399da397b00e6c6f2f18c16da8ff070cc08b2))
* **release-catalog:** hide games without images, on by default; pictures on ibb.co, radikal.ru and postimg.cc load ([#23](https://github.com/MarahHQ/marah-launcher/issues/23)) ([9f08d3d](https://github.com/MarahHQ/marah-launcher/commit/9f08d3d42971db571aaec206a440033a4c2f82b6))


### Bug Fixes

* **core:** an installed game links to its offer across a plural, a DLC tail, a bracketed short name, and the numbers of its dashed folder ([#24](https://github.com/MarahHQ/marah-launcher/issues/24)) ([b54a4cd](https://github.com/MarahHQ/marah-launcher/commit/b54a4cdf37601ef6c13f70ee7db4ccaa14a6e2a1))
* **kit:** Settings' rail lights the section the mouse wheel scrolls into view ([#14](https://github.com/MarahHQ/marah-launcher/issues/14)) ([63a5526](https://github.com/MarahHQ/marah-launcher/commit/63a5526b777cc6008b9dc97058fe44438c9d1dca))
* **pc:** a game copied in by hand is named by its gameinfo in data/noarch, or by its dashed folder name without the version ([#16](https://github.com/MarahHQ/marah-launcher/issues/16)) ([24a1fdc](https://github.com/MarahHQ/marah-launcher/commit/24a1fdc3604b6b200f299fa4c3091ccbb10b30bb))
* **themes:** Settings is the top bar's last item; the clock sits with the machine's icons before it ([#20](https://github.com/MarahHQ/marah-launcher/issues/20)) ([a4ac31b](https://github.com/MarahHQ/marah-launcher/commit/a4ac31b97a4f61a9994861db8d14da801103e891))
* **themes:** the clock is the top bar's last item again, after Settings ([#22](https://github.com/MarahHQ/marah-launcher/issues/22)) ([adeb053](https://github.com/MarahHQ/marah-launcher/commit/adeb05353d8e7c7c36cd6013c1c54286c5b87e27))

## [0.3.0](https://github.com/MarahHQ/marah-launcher/compare/v0.2.0...v0.3.0) (2026-11-17)


### Features

* **kit:** Settings is one page of every section; the rail, L1 and R1 jump to one ([#13](https://github.com/MarahHQ/marah-launcher/issues/13)) ([f0e612d](https://github.com/MarahHQ/marah-launcher/commit/f0e612ded8b81d7c1d2573273ed2a4a964975f62))
* the macOS icon is the Arctic Ice logo, made with png2icns away from a Mac ([#10](https://github.com/MarahHQ/marah-launcher/issues/10)) ([d074e9e](https://github.com/MarahHQ/marah-launcher/commit/d074e9ea38e8a76ac52458faac4d9bfcc954423d))

## [0.2.0](https://github.com/MarahHQ/marah-launcher/compare/v0.1.0...v0.2.0) (2026-11-16)


### Features

* the icons and theme logos are the Arctic Ice logo ([#8](https://github.com/MarahHQ/marah-launcher/issues/8)) ([f0185fd](https://github.com/MarahHQ/marah-launcher/commit/f0185fd4ce8e7b04458ceb6fb6282ad1092fe93d))


### Bug Fixes

* names with a space: the disk image's volume name, and the session's desktop name is Marah ([#7](https://github.com/MarahHQ/marah-launcher/issues/7)) ([d04ae33](https://github.com/MarahHQ/marah-launcher/commit/d04ae33b02c97693a82ff12ed73b64fdc2bdc5f3))

## 0.1.0 (2026-11-16)


### Features

* Marah Launcher 0.1.0 ([845baeb](https://github.com/MarahHQ/marah-launcher/commit/845baeb4dc6d956fe79b89a5b224ff476897c591))

## Changelog
