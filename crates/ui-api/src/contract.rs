//! What a theme ships and what it can rely on.
//!
//! A theme stands alone. Its folder holds `theme.toml`, `shell.slint`, every
//! `screens/<screen>.slint`, any other `.slint` files it wants, and asset files. The host serves these virtual
//! files to every theme; themes import them and must not ship files with these names:
//!
//! - `types.slint`: the `Vm` global (data) and `Host` global (callbacks).
//! - `tokens.slint`: the `Tokens` global, one property per design token.
//! - `assets.slint`: the `Assets` global, one `image` per name in `[theme.assets.images]`.
//!
//! The host also serves the kit ([`KIT`]) under `kit/`, beneath the theme's own files: a theme
//! that ships `kit/<name>.slint` replaces that kit file.
//!
//! Rules the host checks before compiling:
//! - No `@image-url`: images come from `Assets`, view models, or slot icons.
//! - No font imports: declare fonts in `[theme.assets.fonts]`.
//! - A theme ships every screen. Each screen file exports its component under the name in
//!   [`ScreenId::component`].
//! - Rendered slot items set `accessible-role: text; accessible-label: <slot>.label;`.

use std::fmt::Write;

use crate::ScreenId;
use crate::tokens::{TOKENS, TokenKind};

/// The root of every theme. It exports `Shell`, which inherits `Window`.
pub const SHELL_FILE: &str = "shell.slint";
pub const SHELL_COMPONENT: &str = "Shell";

pub const TYPES_FILE: &str = "types.slint";
pub const TOKENS_FILE: &str = "tokens.slint";
pub const ASSETS_FILE: &str = "assets.slint";
/// The `Options` global: one property per theme option, holding its value.
pub const OPTIONS_FILE: &str = "options.slint";
/// The `Brand` global: the product's names, from `brand.toml`.
pub const BRAND_FILE: &str = "brand.slint";

/// Files the host serves. A theme that ships one of these is refused.
pub const RESERVED_FILES: [&str; 5] = [TYPES_FILE, TOKENS_FILE, ASSETS_FILE, OPTIONS_FILE, BRAND_FILE];

/// The folder the kit is served under, beneath every theme's own files.
pub const KIT_DIR: &str = "kit";

/// The kit: behaviour and widgets drawn only from tokens, which every theme may import from
/// `kit/<name>.slint`. A theme that ships a file at the same path replaces the kit's. Kit files
/// import the host's files as `../types.slint` and each other by bare name.
pub const KIT: &[(&str, &str)] = &[
    ("ask.slint", include_str!("../kit/ask.slint")),
    ("button.slint", include_str!("../kit/button.slint")),
    ("closing.slint", include_str!("../kit/closing.slint")),
    ("commands.slint", include_str!("../kit/commands.slint")),
    ("cover-wall.slint", include_str!("../kit/cover-wall.slint")),
    ("downloads.slint", include_str!("../kit/downloads.slint")),
    ("folder-browser.slint", include_str!("../kit/folder-browser.slint")),
    ("folder-list.slint", include_str!("../kit/folder-list.slint")),
    ("game-detail.slint", include_str!("../kit/game-detail.slint")),
    ("game-menu.slint", include_str!("../kit/game-menu.slint")),
    ("game-settings.slint", include_str!("../kit/game-settings.slint")),
    ("game-stage.slint", include_str!("../kit/game-stage.slint")),
    ("games.slint", include_str!("../kit/games.slint")),
    ("grid-bar.slint", include_str!("../kit/grid-bar.slint")),
    ("grid.slint", include_str!("../kit/grid.slint")),
    ("hub-frame.slint", include_str!("../kit/hub-frame.slint")),
    ("icon.slint", include_str!("../kit/icon.slint")),
    ("install-os.slint", include_str!("../kit/install-os.slint")),
    ("install-prompt.slint", include_str!("../kit/install-prompt.slint")),
    ("keyboard.slint", include_str!("../kit/keyboard.slint")),
    ("lingering.slint", include_str!("../kit/lingering.slint")),
    ("list-item.slint", include_str!("../kit/list-item.slint")),
    ("loading.slint", include_str!("../kit/loading.slint")),
    ("look.slint", include_str!("../kit/look.slint")),
    ("media-catalog.slint", include_str!("../kit/media-catalog.slint")),
    ("media-find.slint", include_str!("../kit/media-find.slint")),
    ("media-groups.slint", include_str!("../kit/media-groups.slint")),
    ("media-hub.slint", include_str!("../kit/media-hub.slint")),
    ("media-library.slint", include_str!("../kit/media-library.slint")),
    ("motion.slint", include_str!("../kit/motion.slint")),
    ("notices.slint", include_str!("../kit/notices.slint")),
    ("origin.slint", include_str!("../kit/origin.slint")),
    ("pick-list.slint", include_str!("../kit/pick-list.slint")),
    ("plugin-dialog.slint", include_str!("../kit/plugin-dialog.slint")),
    ("plugin-list.slint", include_str!("../kit/plugin-list.slint")),
    ("plugin.slint", include_str!("../kit/plugin.slint")),
    ("pop.slint", include_str!("../kit/pop.slint")),
    ("power-ask.slint", include_str!("../kit/power-ask.slint")),
    ("power-menu.slint", include_str!("../kit/power-menu.slint")),
    ("progress-bar.slint", include_str!("../kit/progress-bar.slint")),
    ("question-prompt.slint", include_str!("../kit/question-prompt.slint")),
    ("result-prompt.slint", include_str!("../kit/result-prompt.slint")),
    ("reveal.slint", include_str!("../kit/reveal.slint")),
    ("send-ratings.slint", include_str!("../kit/send-ratings.slint")),
    ("settings-frame.slint", include_str!("../kit/settings-frame.slint")),
    ("settings-layout.slint", include_str!("../kit/settings-layout.slint")),
    ("settings-page.slint", include_str!("../kit/settings-page.slint")),
    ("settings-rows.slint", include_str!("../kit/settings-rows.slint")),
    ("settings-sections.slint", include_str!("../kit/settings-sections.slint")),
    ("sheet-frame.slint", include_str!("../kit/sheet-frame.slint")),
    ("shell.slint", include_str!("../kit/shell.slint")),
    ("shot-viewer.slint", include_str!("../kit/shot-viewer.slint")),
    ("slot-actions.slint", include_str!("../kit/slot-actions.slint")),
    ("slot-badges.slint", include_str!("../kit/slot-badges.slint")),
    ("slot-sections.slint", include_str!("../kit/slot-sections.slint")),
    ("status-bar.slint", include_str!("../kit/status-bar.slint")),
    ("system-panel.slint", include_str!("../kit/system-panel.slint")),
    ("trailer-player.slint", include_str!("../kit/trailer-player.slint")),
    ("tray.slint", include_str!("../kit/tray.slint")),
    ("video-player.slint", include_str!("../kit/video-player.slint")),
    ("widgets.slint", include_str!("../kit/widgets.slint")),
];

/// The fixed contract file. See `contract/types.slint`.
pub const TYPES_SLINT: &str = include_str!("../contract/types.slint");

impl ScreenId {
    pub fn file(self) -> String {
        format!("screens/{}.slint", self.as_str())
    }

    pub fn component(self) -> &'static str {
        match self {
            Self::Home => "HomeScreen",
            Self::Library => "LibraryScreen",
            Self::GameDetail => "GameDetailScreen",
            Self::Catalog => "CatalogScreen",
            Self::Downloads => "DownloadsScreen",
            Self::Settings => "SettingsScreen",
            Self::Emulators => "EmulatorsScreen",
            Self::Themes => "ThemesScreen",
            Self::Plugin => "PluginScreen",
            Self::GameSettings => "GameSettingsScreen",
            Self::MediaCatalog => "MediaCatalogScreen",
            Self::MediaLibrary => "MediaLibraryScreen",
            Self::MediaHub => "MediaHubScreen",
        }
    }
}

/// `tokens.slint`. `fonts` are absolute paths of font files to register; they are imported
/// here because every theme imports this file.
pub fn tokens_slint(fonts: &[String]) -> String {
    let mut out = String::from("// Served by the host. Values come from the theme's tokens and options.\n");
    for font in fonts {
        let _ = writeln!(out, "import {font:?};");
    }
    out.push_str("export global Tokens {\n");
    for t in TOKENS {
        let kind = match t.kind {
            TokenKind::Color => "color",
            TokenKind::Length => "length",
            TokenKind::Duration => "duration",
            TokenKind::Int => "int",
            TokenKind::Text => "string",
        };
        let _ = writeln!(out, "    in-out property <{kind}> {};", t.name);
    }
    out.push_str("}\n");
    out
}

/// `options.slint` for the merged theme's options: a choice is its name as a `string`, a color
/// option a `color`.
/// The `Brand` global, from `brand.toml`: what a theme writes where it names the product, as
/// `Brand.name` (the launcher), `Brand.os-name` (its operating system) and `Brand.name-caps`
/// (the launcher in capitals, for a wordmark).
pub fn brand_slint() -> String {
    use launcher_api::brand::{ENV_PREFIX, PRODUCT_NAME, PRODUCT_OS_NAME};
    format!(
        "// The product's names, from brand.toml. The host serves this file.\n\
         export global Brand {{\n\
         \x20   out property <string> name: {PRODUCT_NAME:?};\n\
         \x20   out property <string> os-name: {PRODUCT_OS_NAME:?};\n\
         \x20   out property <string> name-caps: {:?};\n\
         \x20   out property <string> env-prefix: {ENV_PREFIX:?};\n\
         }}\n",
        PRODUCT_NAME.to_uppercase()
    )
}

pub fn options_slint(options: &std::collections::BTreeMap<String, crate::ThemeOption>) -> String {
    let mut out = String::from("// Served by the host: the theme's option values.\nexport global Options {\n");
    for (name, option) in options {
        let kind = match option.kind {
            crate::OptionKind::Choice { .. } => "string",
            crate::OptionKind::Color { .. } => "color",
        };
        let _ = writeln!(out, "    in-out property <{kind}> {name};");
    }
    out.push_str("}\n");
    out
}

/// `assets.slint` for the merged theme's image names.
pub fn assets_slint<'a>(images: impl IntoIterator<Item = &'a String>) -> String {
    let mut out = String::from("// Served by the host: the theme's images.\nexport global Assets {\n");
    for name in images {
        let _ = writeln!(out, "    in-out property <image> {name};");
    }
    out.push_str("    in-out property <bool> loaded;\n}\n");
    out
}

/// Checks one theme `.slint` source against the rules above. `expected` is the component the
/// file must export, for screen and component files.
pub fn lint(source: &str, expected: Option<&str>) -> Result<(), String> {
    let code = strip_comments(source);
    if code.contains("@image-url") {
        return Err("uses @image-url; declare the image in [theme.assets.images] and use Assets.<name>".into());
    }
    // Statements end with `;`, so an import split over several lines is still one piece.
    for statement in code.split(';') {
        let statement = statement.trim_start();
        let is_import =
            statement.strip_prefix("import").is_some_and(|rest| rest.starts_with([' ', '\t', '\n', '\r', '{', '"']));
        let is_reexport = statement.starts_with("export {") || statement.starts_with("export *");
        if !(is_import || is_reexport) {
            continue;
        }
        let target = statement.rsplit('"').nth(1).unwrap_or_default();
        if !target.ends_with(".slint") {
            return Err(format!("imports {target:?}; only .slint files can be imported (declare fonts in theme.toml)"));
        }
    }
    if let Some(name) = expected {
        let exported = code.lines().any(|l| {
            let l = l.trim();
            l.starts_with(&format!("export component {name} ")) || l.starts_with(&format!("export component {name}{{"))
        });
        if !exported {
            return Err(format!("must export component {name}"));
        }
    }
    Ok(())
}

/// The source without `//` and `/* */` comments. String literals are kept as they are.
fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_refuses_disk_access_and_wrong_exports() {
        assert!(lint("Image { source: @image-url(\"x.png\"); }", None).is_err());
        assert!(lint("import \"fonts/a.ttf\";", None).is_err());
        assert!(lint("import\n    \"/abs/a.ttf\";", None).is_err(), "an import split over lines");
        assert!(lint("import /* hidden */ \"/abs/a.ttf\";", None).is_err());
        assert!(lint("export * from \"/abs/a.ttf\";", None).is_err());
        assert!(lint("// import \"x.ttf\";\nexport component A inherits Rectangle {}", None).is_ok(), "a comment");
        assert!(
            lint("export component A inherits Rectangle { Text { text: \"import \\\"x.ttf\\\"\"; } }", None).is_ok()
        );
        assert!(lint("import { Card } from \"../components/card.slint\";", None).is_ok());
        assert!(lint("export component HomeScreen inherits Rectangle {}", Some("HomeScreen")).is_ok());
        assert!(lint("export component Home inherits Rectangle {}", Some("HomeScreen")).is_err());
    }

    #[test]
    fn kit_files_pass_the_theme_rules_and_draw_only_from_tokens() {
        let hex = |code: &str| {
            code.split('#').skip(1).any(|rest| {
                let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
                digits == 6 || digits == 8
            })
        };
        for (name, source) in KIT {
            assert!(name.ends_with(".slint"), "{name}");
            lint(source, None).unwrap_or_else(|m| panic!("kit/{name}: {m}"));
            assert!(!hex(&strip_comments(source)), "kit/{name} has a color that isn't a token");
        }
    }

    #[test]
    fn kit_files_import_only_the_host_s_files_slint_s_widgets_and_each_other() {
        for (name, source) in KIT {
            let code = strip_comments(source);
            for statement in
                code.split(';').map(str::trim_start).filter(|s| s.starts_with("import") || s.starts_with("export {"))
            {
                let Some(target) = statement.rsplit('"').nth(1) else { continue };
                let host_file = target.strip_prefix("../").is_some_and(|f| RESERVED_FILES.contains(&f));
                let kit_file = KIT.iter().any(|(n, _)| *n == target);
                // Slint's own widgets are built into the compiler: the About card shows AboutSlint.
                let slint_file = target == "std-widgets.slint";
                assert!(host_file || kit_file || slint_file, "kit/{name} imports {target:?}, which is a theme's file");
            }
        }
    }

    #[test]
    fn the_areas_global_places_each_area_where_the_view_lists_it() {
        let block = TYPES_SLINT.split("export global Areas {").nth(1).expect("types.slint has Areas");
        let block = &block[..block.find('}').expect("Areas ends")];
        let places: Vec<(String, usize)> = block
            .lines()
            .filter_map(|line| line.trim().strip_prefix("out property <int> "))
            .map(|line| {
                let (name, place) = line.trim_end_matches(';').split_once(": ").expect("name: place");
                (name.replace('-', "_"), place.parse().expect("a number"))
            })
            .collect();
        let expected: Vec<(String, usize)> =
            crate::AREAS.iter().enumerate().map(|(i, name)| ((*name).to_owned(), i)).collect();
        assert_eq!(places, expected);
    }

    #[test]
    fn every_kit_file_on_disk_is_served() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kit");
        let mut on_disk: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        on_disk.sort();
        let served: Vec<String> = KIT.iter().map(|(name, _)| (*name).to_owned()).collect();
        assert_eq!(on_disk, served);
    }

    #[test]
    fn generated_globals_list_every_token_and_image() {
        let tokens = tokens_slint(&["/t/font.ttf".into()]);
        assert!(tokens.starts_with("//") && tokens.contains("import \"/t/font.ttf\";"));
        assert!(tokens.contains("in-out property <color> color-accent;"));
        assert!(tokens.contains("in-out property <duration> motion-fast;"));
        let assets = assets_slint(&["logo".to_string()]);
        assert!(assets.contains("in-out property <image> logo;"));
    }
}
