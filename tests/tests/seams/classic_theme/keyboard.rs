//! The on-screen keyboard and the physical one.

use super::*;

// The on-screen keyboard: ten keys a row, a numbers row and three letter rows (or the symbols
// layer), then the action row. Its keys are `osk-key`, valued with what they show; the
// highlighted one is selected, and its item index is row * 10 + column (the action row is 4).

const OSK_LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,.-"];

const OSK_SYMBOLS: [&str; 4] = ["!@#$%^&*()", "-_=+[]{}\\|", ";:\"<>/?~`€", "£¥§°•«»¿¡ "];

/// The highlighted key: its row and column.
fn osk_at(host: &Composed) -> (usize, usize) {
    let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(host.instance(), "osk-key");
    let lit: Vec<_> = found.filter(|e| e.accessible_item_selected() == Some(true)).collect();
    let [key] = lit.as_slice() else { panic!("one highlighted key, got {}", lit.len()) };
    let index = key.accessible_item_index().expect("a key has its place");
    (index / 10, index % 10)
}

/// The d-pad to the key at `row`, `column`, one step at a time.
fn osk_go(host: &mut Composed, row: usize, column: usize) {
    use launcher_ui_host::PadButton;
    for _ in 0..40 {
        let (r, c) = osk_at(host);
        if (r, c) == (row, column) {
            return;
        }
        let button = if r < row {
            PadButton::Down
        } else if r > row {
            PadButton::Up
        } else if c < column {
            PadButton::Right
        } else {
            PadButton::Left
        };
        host.pad(button);
    }
    panic!("the highlight never reached {row}, {column}");
}

/// Types `text` with the controller alone: R1 for the layer, L1 for a capital, the d-pad to the
/// key and Cross.
fn osk_type(host: &mut Composed, text: &str) {
    use launcher_ui_host::PadButton;
    let find = |rows: [&str; 4], ch: char| {
        rows.iter().enumerate().find_map(|(r, row)| row.chars().position(|c| c == ch).map(|c| (r, c)))
    };
    for ch in text.chars() {
        let (symbols, (row, column)) = match find(OSK_LETTERS, ch.to_ascii_lowercase()) {
            Some(at) => (false, at),
            None => (true, find(OSK_SYMBOLS, ch).unwrap_or_else(|| panic!("no key for {ch:?}"))),
        };
        let layer = if symbols { "symbols" } else { "letters" };
        if !host.values("osk")[0].starts_with(layer) {
            host.pad(PadButton::RightShoulder);
        }
        if ch.is_ascii_uppercase() && !host.values("osk")[0].ends_with("shift") {
            host.pad(PadButton::LeftShoulder);
        }
        osk_go(host, row, column);
        host.pad(PadButton::South);
    }
}

/// The d-pad to the action key that shows `label`, and Cross.
fn osk_action(host: &mut Composed, label: &str) {
    let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(host.instance(), "osk-key");
    let key = found
        .into_iter()
        .find(|e| e.accessible_value().as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no {label} key"));
    let index = key.accessible_item_index().unwrap();
    osk_go(host, index / 10, index % 10);
    host.pad(launcher_ui_host::PadButton::South);
}

/// The Library, opened with the controller, the theme's way (`LIBRARY_BY_PAD`).
fn library_by_pad() -> Composed {
    let mut host = classic_theme();
    for button in LIBRARY_BY_PAD {
        host.pad(*button);
    }
    assert_eq!(host.count("default-game"), 3, "in the Library");
    host
}

#[test]
fn the_controller_alone_types_a_library_search_on_the_on_screen_keyboard() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    assert_eq!(host.count("osk"), 0);

    // Triangle focuses the search: the keyboard opens on q.
    host.pad(PadButton::North);
    assert_eq!(host.values("osk"), ["letters"]);
    assert_eq!(osk_at(&host), (1, 0), "on q");
    let first: Vec<String> = host.values("osk-key").into_iter().take(10).collect();
    assert_eq!(first.concat(), "1234567890", "a numbers row of ten keys");
    let actions: Vec<String> = host.values("osk-key").into_iter().skip(40).collect();
    assert_eq!(actions, ["Shift", "Symbols", "عربي", "Space", "Delete", "Done"], "no Show: not a password");

    osk_type(&mut host, "gam");
    assert_eq!(host.values("osk-text"), ["gam"]);
    assert_eq!(host.values("library-search"), ["gam"], "the field has it");

    // R2 is Done: the keyboard closes and the search runs.
    host.pad(PadButton::RightTrigger);
    assert_eq!(host.count("osk"), 0);
    assert_eq!(host.core().view().home.library.query, "gam");
    assert_eq!(host.values("default-game"), ["Gamma"]);
}

#[test]
fn done_on_the_keyboard_and_options_end_the_typing_too() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    osk_type(&mut host, "al");
    osk_action(&mut host, "Done");
    assert_eq!(host.count("osk"), 0);
    assert_eq!(host.core().view().home.library.query, "al");
    assert_eq!(host.values("default-game"), ["Alpha"]);

    host.pad(PadButton::North);
    assert_eq!(host.values("osk-text"), ["al"], "it opens with the field's text");
    osk_type(&mut host, "x");
    host.pad(PadButton::Start);
    assert_eq!(host.count("osk"), 0, "Options is Done");
    assert_eq!(host.core().view().home.library.query, "alx");
}

#[test]
fn a_physical_keyboard_types_straight_in_and_the_on_screen_keyboard_stays_shut() {
    let mut host = library_by_pad();
    // The controller came first; now the keyboard: / focuses the search.
    host.type_text("/");
    assert_eq!(host.count("osk"), 0, "a key focused it");
    host.type_text("gam");
    assert_eq!(host.values("library-search"), ["gam"]);
    host.navigate(slint::platform::Key::Return);
    assert_eq!(host.core().view().home.library.query, "gam");
    assert_eq!(host.values("default-game"), ["Gamma"]);
    assert_eq!(host.count("osk"), 0);
}

#[test]
fn typing_on_a_physical_keyboard_goes_in_while_the_on_screen_one_is_open_and_enter_is_done() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    host.pad(PadButton::Right);
    assert_eq!(osk_at(&host), (1, 1), "on w");

    host.type_text("be");
    assert_eq!(host.values("osk-text"), ["be"], "straight in");
    assert_eq!(osk_at(&host), (1, 1), "the highlight stays");
    host.navigate(slint::platform::Key::Return);
    assert_eq!(host.count("osk"), 0, "Enter right after typing is Done");
    assert_eq!(host.core().view().home.library.query, "be");
    assert_eq!(host.values("default-game"), ["Beta"]);
}

#[test]
fn the_keyboard_s_shift_is_for_one_letter_and_r1_switches_to_the_symbols() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);

    // L1: Shift, for one letter.
    host.pad(PadButton::LeftShoulder);
    assert_eq!(host.values("osk"), ["letters shift"]);
    assert!(host.values("osk-key").contains(&"Q".to_string()), "capitals on the keys");
    host.pad(PadButton::South);
    assert_eq!(host.values("osk"), ["letters"], "off after one letter");
    host.pad(PadButton::South);
    assert_eq!(host.values("osk-text"), ["Qq"]);

    // R1: the symbols, and back.
    host.pad(PadButton::RightShoulder);
    assert_eq!(host.values("osk"), ["symbols"]);
    let first: Vec<String> = host.values("osk-key").into_iter().take(10).collect();
    assert_eq!(first.concat(), "!@#$%^&*()");
    assert!(host.values("osk-key").contains(&"ABC".to_string()), "the layer key goes back");
    host.pad(PadButton::South);
    osk_type(&mut host, "€?");
    host.pad(PadButton::RightShoulder);
    assert_eq!(host.values("osk"), ["letters"]);
    osk_type(&mut host, "Z");
    assert_eq!(host.values("osk-text"), ["Qq-€?Z"]);

    // Shift on the keyboard is a key too.
    osk_action(&mut host, "Shift");
    assert_eq!(host.values("osk"), ["letters shift"]);
}

#[test]
fn square_deletes_and_triangle_adds_a_space_as_their_keys_do() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    osk_type(&mut host, "ab");
    host.pad(PadButton::North);
    assert_eq!(host.values("osk-text"), ["ab "], "Triangle: a space");
    host.pad(PadButton::West);
    host.pad(PadButton::West);
    assert_eq!(host.values("osk-text"), ["a"], "Square: delete");

    osk_action(&mut host, "Space");
    osk_type(&mut host, "€");
    assert_eq!(host.values("osk-text"), ["a €"]);
    osk_action(&mut host, "Delete");
    assert_eq!(host.values("osk-text"), ["a "], "a symbol deletes whole");
    osk_action(&mut host, "Delete");
    osk_action(&mut host, "Delete");
    osk_action(&mut host, "Delete");
    assert_eq!(host.values("osk-text"), [""], "nothing left to delete");
}

#[test]
fn circle_closes_the_keyboard_and_keeps_the_text() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    osk_type(&mut host, "ga");
    host.pad(PadButton::East);
    assert_eq!(host.count("osk"), 0, "Circle closes it");
    assert_eq!(host.values("library-search"), ["ga"], "the text stays");
    assert_eq!(host.core().view().home.library.query, "ga", "and searches");

    // Cross on the field opens it again, with the text.
    host.pad(PadButton::South);
    assert_eq!(host.values("osk-text"), ["ga"]);
}

/// The highlighted pick over the keys, if one is.
fn lit_pick(host: &Composed) -> Option<String> {
    i_slint_backend_testing::ElementHandle::find_by_accessible_label(host.instance(), "osk-pick")
        .find(|e| e.accessible_item_selected() == Some(true))
        .and_then(|e| e.accessible_value())
        .map(|v| v.to_string())
}

#[test]
fn the_search_keyboard_shows_the_best_matches_then_the_last_searches_over_its_keys() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    assert_eq!(host.values("osk-picks"), ["Your last searches show here"], "none yet");
    assert!(host.values("osk-pick").is_empty());

    // The best matches come as the search runs.
    osk_type(&mut host, "gma");
    rest(&mut host);
    assert_eq!(host.values("osk-picks"), ["No games match"]);
    osk_action(&mut host, "Delete");
    osk_action(&mut host, "Delete");
    osk_type(&mut host, "am");
    rest(&mut host);
    assert_eq!(host.values("osk-pick"), ["Gamma"]);

    // Up from the numbers row is the picks; Cross on a match opens its Game Hub.
    osk_go(&mut host, 0, 3);
    host.pad(PadButton::Up);
    assert_eq!(lit_pick(&host).as_deref(), Some("Gamma"));
    host.pad(PadButton::Down);
    assert_eq!(osk_at(&host), (0, 1), "down again, under the pick");
    host.pad(PadButton::Up);
    host.pad(PadButton::South);
    assert_eq!(host.count("osk"), 0);
    assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::GameDetail);
    assert_eq!(host.core().view().home.library.recent, ["gam"], "the search is kept");

    // With no search, the last searches, and Clear.
    host.pad(PadButton::East);
    host.dispatch(Command::LibrarySearch(String::new()));
    host.settle();
    host.pad(PadButton::North);
    assert_eq!(host.values("osk-pick"), ["gam", "Clear"]);
    host.pad(PadButton::Up);
    host.pad(PadButton::Up);
    assert_eq!(lit_pick(&host).as_deref(), Some("gam"));
    host.pad(PadButton::South);
    assert_eq!(host.count("osk"), 0, "a last search runs again");
    assert_eq!(host.core().view().home.library.query, "gam");
    assert_eq!(host.values("default-game"), ["Gamma"]);

    host.dispatch(Command::LibrarySearch(String::new()));
    host.settle();
    host.pad(PadButton::North);
    host.pad(PadButton::Up);
    host.pad(PadButton::Up);
    host.pad(PadButton::Right);
    assert_eq!(lit_pick(&host).as_deref(), Some("Clear"));
    host.pad(PadButton::South);
    host.pump();
    host.settle();
    assert!(host.core().view().home.library.recent.is_empty(), "Clear forgets them");
    assert_eq!(host.values("osk-picks"), ["Your last searches show here"]);
    assert_eq!(osk_at(&host), (0, 0), "the highlight goes back to the keys");
}

#[test]
fn the_row_of_picks_scrolls_to_the_last_of_eight_searches_and_clear() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    for i in 1..=10 {
        host.dispatch(Command::RememberSearch(format!("search {i}")));
    }
    host.settle();
    host.pad(PadButton::North);
    assert_eq!(host.values("osk-pick"), ["search 10", "search 9", "search 8", "search 7"], "four show at once");
    host.pad(PadButton::Up);
    host.pad(PadButton::Up);
    for _ in 0..10 {
        host.pad(PadButton::Right);
    }
    assert_eq!(lit_pick(&host).as_deref(), Some("Clear"), "Right reaches the last pick and stops there");
    assert_eq!(
        host.values("osk-pick"),
        ["search 5", "search 4", "search 3", "Clear"],
        "the row scrolled: the eight newest kept"
    );
    host.pad(PadButton::Down);
    assert_eq!(osk_at(&host).0, 0, "down to the numbers row");
}

/// A theme for tests: the default one with a password field on the Emulators screen. Its
/// `focus-password` button focuses the field.
fn with_a_password_field() -> (tempfile::TempDir, Composed) {
    let dir = tempfile::tempdir().unwrap();
    write_theme(
        dir.path(),
        "secrets",
        "",
        &[(
            "screens/emulators.slint",
            r#"import { TextField } from "../kit/keyboard.slint";
export component EmulatorsScreen inherits Rectangle {
    in property <bool> open;
    in property <bool> pushed;
    field := TextField { x: 100px; y: 100px; width: 400px; height: 50px; name: "test-password"; password: true; }
    Rectangle {
        accessible-role: button;
        accessible-label: "focus-password";
        accessible-value: "password";
        accessible-action-default => { field.focus(); }
    }
}
"#,
        )],
    );
    let mut host =
        composed(|h| h.discover(dir.path()).plugin(FakeCatalog::new("emu-a").system("PS4").games(["Alpha"]).build()));
    host.ui.switch(&id("secrets")).expect("the test theme loads");
    host.dispatch(Command::Library(launcher_core::LibraryCmd::Refresh));
    host.resize(1600.0, 900.0);
    host.settle();
    (dir, host)
}

#[test]
fn a_password_field_hides_its_text_and_the_show_key_shows_it() {
    use launcher_ui_host::PadButton;
    let (_dir, mut host) = with_a_password_field();
    host.dispatch(Command::Navigate(launcher_core::Route::Emulators));
    host.settle();
    host.pad(PadButton::Down);
    assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::Emulators);
    host.press("focus-password", "password");
    assert_eq!(host.count("osk"), 1, "the last input was the controller");
    let actions: Vec<String> = host.values("osk-key").into_iter().skip(40).collect();
    assert_eq!(actions, ["Shift", "Symbols", "عربي", "Space", "Delete", "Show", "Done"]);

    osk_type(&mut host, "pw1");
    assert_eq!(host.values("osk-text"), ["●●●"]);
    assert_eq!(host.values("test-password"), ["●●●"], "the field hides it too");
    osk_action(&mut host, "Show");
    assert_eq!(host.values("osk-text"), ["pw1"]);
    assert_eq!(host.values("test-password"), ["pw1"]);
    assert!(host.values("osk-key").contains(&"Hide".to_string()));
    osk_action(&mut host, "Hide");
    assert_eq!(host.values("osk-text"), ["●●●"]);
}

// The Arabic letters, and the same with Shift: the standard Arabic PC layout on rows of ten.
// A key of two letters (لإ, لأ, لآ) is "" here: `osk_type_arabic` types one letter a key.
const OSK_ARABIC: [[&str; 10]; 4] = [
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ["ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح"],
    ["ش", "س", "ي", "ب", "ل", "ا", "ت", "ن", "م", "ك"],
    ["ج", "د", "ذ", "ر", "ط", "ى", "ة", "و", "ز", "ظ"],
];
const OSK_ARABIC_SHIFTED: [[&str; 10]; 4] = [
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ["\u{64e}", "\u{64b}", "\u{64f}", "\u{64c}", "", "إ", "\u{651}", "÷", "×", "؛"],
    ["\u{650}", "\u{64d}", "]", "[", "", "أ", "ـ", "،", "/", ":"],
    ["ئ", "ء", "ؤ", "\u{652}", "", "آ", "'", ",", ".", "؟"],
];

/// The keyboard's letters: "english" or "arabic".
fn osk_language(host: &Composed) -> String {
    host.first("osk").accessible_description().expect("the keyboard says its language").to_string()
}

/// Types `text` on the Arabic letters with the controller alone: L1 for a key on Shift, the
/// d-pad to the key and Cross.
fn osk_type_arabic(host: &mut Composed, text: &str) {
    use launcher_ui_host::PadButton;
    let find = |rows: &[[&str; 10]; 4], ch: char| {
        let ch = ch.to_string();
        rows.iter().enumerate().find_map(|(r, row)| row.iter().position(|k| *k == ch).map(|c| (r, c)))
    };
    assert_eq!(osk_language(host), "arabic");
    for ch in text.chars() {
        let (shift, (row, column)) = match find(&OSK_ARABIC, ch) {
            Some(at) => (false, at),
            None => (true, find(&OSK_ARABIC_SHIFTED, ch).unwrap_or_else(|| panic!("no key for {ch:?}"))),
        };
        if shift && !host.values("osk")[0].ends_with("shift") {
            host.pad(PadButton::LeftShoulder);
        }
        osk_go(host, row, column);
        host.pad(PadButton::South);
        assert_eq!(host.values("osk"), ["letters"], "Shift is for one key, and only on Shift");
    }
}

#[test]
fn the_globe_key_switches_to_arabic_and_back_and_the_keyboard_keeps_the_choice() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    assert_eq!(osk_language(&host), "english", "English first, in a left to right layout");
    assert!(host.values("hint-key").contains(&"L2".to_string()), "L2 has a hint");

    // The globe key: Arabic letters, and the key names the other language.
    osk_action(&mut host, "عربي");
    assert_eq!(osk_language(&host), "arabic");
    let keys = host.values("osk-key");
    assert_eq!(keys[..10].concat(), "1234567890", "the digits stay");
    assert_eq!(keys[10..20].concat(), "ضصثقفغعهخح");
    assert_eq!(keys[40..].to_vec(), ["Shift", "Symbols", "English", "Space", "Delete", "Done"]);
    osk_type_arabic(&mut host, "سلام");
    assert_eq!(host.values("osk-text"), ["سلام"]);
    assert_eq!(host.values("library-search"), ["سلام"], "the field has it");
    osk_action(&mut host, "Delete");
    assert_eq!(host.values("osk-text"), ["سلا"], "an Arabic letter deletes whole");

    // L2: English again.
    host.pad(PadButton::LeftTrigger);
    assert_eq!(osk_language(&host), "english");
    osk_type(&mut host, "ab");
    assert_eq!(host.values("osk-text"), ["سلاab"]);

    // Arabic again; the keyboard closes and opens on Arabic.
    host.pad(PadButton::LeftTrigger);
    host.pad(PadButton::East);
    assert_eq!(host.count("osk"), 0);
    host.pad(PadButton::South);
    assert_eq!(osk_language(&host), "arabic", "kept between openings");
    assert_eq!(host.core().prefs().keyboard_language.as_deref(), Some("ar"), "and saved for the next run");
}

#[test]
fn every_arabic_letter_types_from_the_letters_or_shift_and_deletes_whole() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.pad(PadButton::North);
    host.pad(PadButton::LeftTrigger);
    // The 28 letters, the other forms, and a haraka on a tatweel.
    let all = "ابتثجحخدذرزسشصضطظعغفقكلمنهوي".to_owned() + "ةىءئؤأإآ" + "ـ\u{64e}";
    osk_type_arabic(&mut host, &all);
    assert_eq!(host.values("osk-text"), std::slice::from_ref(&all));
    for _ in all.chars() {
        host.pad(PadButton::West);
    }
    assert_eq!(host.values("osk-text"), [""], "Square deletes each one");

    // Shift shows the harakat on a tatweel.
    host.pad(PadButton::LeftShoulder);
    assert_eq!(host.values("osk-key")[10], "ـ\u{64e}");
}

#[test]
fn the_keyboard_is_arabic_in_a_right_to_left_layout_and_a_saved_choice_wins() {
    use launcher_ui_host::PadButton;
    let mut host = library_by_pad();
    host.dispatch(Command::SetThemeOption { key: "direction".into(), value: "rtl".into() });
    host.settle();
    host.pad(PadButton::North);
    assert_eq!(osk_language(&host), "arabic", "the layout is right to left");
    host.pad(PadButton::East);

    // A choice saved in a run before.
    host.dispatch(Command::Pref(launcher_core::Pref::KeyboardLanguage, "en".into()));
    host.settle();
    host.pad(PadButton::South);
    assert_eq!(osk_language(&host), "english");
}

#[test]
fn a_settings_text_box_opened_with_the_controller_types_on_the_keyboard_too() {
    use launcher_ui_host::PadButton;
    let mut host = composed(|h| h.built_in(launcher_api::PluginBox::code(emu_kyty::KytyPlugin)));
    host.ui.start().unwrap();
    host.resize(1600.0, 900.0);
    host.settle();
    // Settings, on its first tab. The Games tab, down to the game folders' row; Cross opens its
    // list, and Cross on "Type a path" opens the row for typing.
    host.dispatch(Command::Navigate(launcher_core::Route::Settings));
    host.settle();
    assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::Settings);
    host.settings_tab("Games");
    // Right, from the rail into the tab's rows.
    host.navigate(slint::platform::Key::RightArrow);
    assert_eq!(host.count("folder:games"), 1);
    host.pad(PadButton::South);
    let list = host.values("folder-path").len();
    for _ in 0..list + 1 {
        host.pad(PadButton::Down);
    }
    host.pad(PadButton::South);
    assert_eq!(host.count("osk"), 1, "the text box opened the keyboard");
    assert_eq!(host.values("osk-text")[0], "", "a new path starts empty");
    let before = host.values("folder:games")[0].clone();
    let typed = full_path("/x");
    osk_type(&mut host, &typed);
    assert_eq!(host.values("editor"), std::slice::from_ref(&typed));

    // R2: Done adds the folder to the list.
    host.pad(PadButton::RightTrigger);
    let after = if before.is_empty() { typed } else { format!("{before}; {typed}") };
    assert_eq!(host.values("folder:games"), [after]);
    assert_eq!(host.count("osk"), 0);
    assert_eq!(host.count("editor"), 0, "the row is closed");
}

/// The lit tab of Settings.
fn lit_settings_tab(host: &Composed) -> String {
    ["Launcher", "Games", "Updates", "Downloads", "This PC", "System", "Backup", "Power"]
        .into_iter()
        .find(|name| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                host.instance(),
                &format!("settings-tab:{name}"),
            )
            .any(|e| e.accessible_checked() == Some(true))
        })
        .expect("one tab is lit")
        .to_owned()
}

#[test]
fn l1_and_r1_go_round_every_tab_of_settings() {
    use launcher_ui_host::PadButton;
    let mut host = composed(|h| h.built_in(launcher_api::PluginBox::code(emu_kyty::KytyPlugin)));
    host.ui.start().unwrap();
    host.resize(1600.0, 900.0);
    host.settle();
    host.dispatch(Command::Navigate(launcher_core::Route::Settings));
    host.settle();
    assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::Settings);
    let mut back = vec![lit_settings_tab(&host)];
    for _ in 0..8 {
        host.pad(PadButton::LeftShoulder);
        back.push(lit_settings_tab(&host));
    }
    assert_eq!(
        back,
        ["Launcher", "Power", "This PC", "System", "Downloads", "Games", "Backup", "Updates", "Launcher"],
        "L1 reaches every tab and wraps"
    );
    assert_eq!(host.core().view().screen, launcher_ui_api::ScreenId::Settings, "and stays in Settings");
    host.pad(PadButton::RightShoulder);
    assert_eq!(lit_settings_tab(&host), "Updates", "and R1 goes forward");
}
