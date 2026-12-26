# slint-interpreter (vendored)

This is a copy of the `slint-interpreter` crate, version 1.19.1, by SixtyFPS GmbH
(<https://github.com/slint-ui/slint>, <https://crates.io/crates/slint-interpreter>). The launcher
uses Slint under its GPL-3.0 option; the crate's licenses are in `LICENSES/`.

Why: a built theme kept all of Slint's compile state for as long as the theme ran: the tree as
written (the raw type loader), and the object tree and syntax nodes after the passes (the type
loader). Only the live preview, highlighting and the LSP read them, and the launcher uses none.
They held 145 MB of a shown theme's heap (`tests/tests/memory.rs`), and no setting turns
them off.

Changes made here, each marked "Marah Launcher" in `component.rs`:

- The build loads with `load_root_file`, not `load_root_file_with_raw_type_loader`: no raw type
  loader.
- A definition keeps an empty `TypeLoaders`: no type loader and no object-tree components. So
  `ComponentDefinition::type_loader()`, `raw_type_loader()` and `root_component()` have nothing
  to give, and highlighting finds nothing. The debug info stays: the tests find elements by it.
- `Cargo.toml` has an empty `[workspace]` table, so the crate is its own workspace root. The
  launcher's workspace excludes it and patches `slint-interpreter` with it.

To update Slint: copy the new version's crate here, apply these changes again, and set the same
version in the workspace's `slint` and `slint-interpreter` lines.
