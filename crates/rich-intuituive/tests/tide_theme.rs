//! The design language's themes ("Tide"): the roles' contrast in every
//! colour depth, the forms an app picks, the selection's ground and bar,
//! lifted boxes, and the guard that keeps colours out of component code.
//!
//! These set their theme in code: the rest of the suite draws in the
//! 16-colour preset the cargo configuration pins for a headless driver.

use intuituive::design::{Elevation, Role, contrast, space};
use intuituive::prelude::*;
use intuituive::testing::styled;
use intuituive::{ButtonVariant, ModalOptions, button};
use rich::{Color, ColorSystem, Console, Style};

const DEPTHS: [Option<ColorSystem>; 2] =
    [Some(ColorSystem::Truecolor), Some(ColorSystem::EightBit)];

fn themes() -> [(&'static str, Theme); 2] {
    [("dark", Theme::tide_dark()), ("light", Theme::tide_light())]
}

fn ink(theme: &Theme, role: Role) -> Color {
    theme
        .role(role)
        .color()
        .cloned()
        .unwrap_or_else(|| panic!("{role} has an ink"))
}

fn ground(theme: &Theme, role: Role) -> Color {
    theme
        .role(role)
        .bgcolor()
        .cloned()
        .unwrap_or_else(|| panic!("{role} has a ground"))
}

fn ratio(theme: &Theme, text: Role, on: Role) -> f64 {
    contrast(&ink(theme, text), &ground(theme, on)).expect("colours with values")
}

#[test]
fn text_muted_and_primary_read_on_every_ground_in_true_colour_and_256() {
    let stepped = [Role::Background, Role::Surface, Role::Panel];
    for (name, theme) in themes() {
        for depth in DEPTHS {
            let theme = theme.for_colors(depth);
            let at = |what: &str| format!("{name} {depth:?}: {what}");
            for on in stepped.into_iter().chain([Role::Boost, Role::Selection]) {
                let text = ratio(&theme, Role::Text, on);
                assert!(text >= 7.0, "{}", at(&format!("text on {on} is {text:.2}")));
            }
            for on in stepped {
                let muted = ratio(&theme, Role::Muted, on);
                assert!(
                    muted >= 4.5,
                    "{}",
                    at(&format!("muted on {on} is {muted:.2}"))
                );
                let primary = ratio(&theme, Role::Primary, on);
                assert!(
                    primary >= 4.5,
                    "{}",
                    at(&format!("primary on {on} is {primary:.2}"))
                );
            }
            // The steps a hover or a selection sits on: secondary text
            // stays legible, the focus colour stays a clear graphic.
            for on in [Role::Boost, Role::Selection] {
                let muted = ratio(&theme, Role::Muted, on);
                assert!(
                    muted >= 4.0,
                    "{}",
                    at(&format!("muted on {on} is {muted:.2}"))
                );
            }
            let primary = ratio(&theme, Role::Primary, Role::Selection);
            assert!(
                primary >= 4.5,
                "{}",
                at(&format!("primary on selection is {primary:.2}"))
            );
            let primary = ratio(&theme, Role::Primary, Role::Boost);
            assert!(
                primary >= 3.0,
                "{}",
                at(&format!("primary on boost is {primary:.2}"))
            );
            // States and the accent, where text is read: the page and
            // a surface.
            for role in [
                Role::Accent,
                Role::Success,
                Role::Warning,
                Role::Error,
                Role::Link,
            ] {
                for on in [Role::Background, Role::Surface] {
                    let r = ratio(&theme, role, on);
                    assert!(r >= 4.5, "{}", at(&format!("{role} on {on} is {r:.2}")));
                }
            }
            // The main action's label on its solid ground.
            let solid = theme.role(Role::Solid);
            let label = contrast(solid.color().unwrap(), solid.bgcolor().unwrap()).unwrap();
            assert!(
                label >= 4.5,
                "{}",
                at(&format!("the solid face is {label:.2}"))
            );
        }
    }
}

#[test]
fn the_grounds_step_and_the_roles_stay_apart_in_every_form() {
    for (name, theme) in themes() {
        for depth in DEPTHS {
            let theme = theme.for_colors(depth);
            // Four grounds, each its own colour, and the selection another.
            let mut grounds: Vec<String> = [
                Role::Background,
                Role::Surface,
                Role::Panel,
                Role::Boost,
                Role::Selection,
            ]
            .iter()
            .map(|role| ground(&theme, *role).name.to_string())
            .collect();
            grounds.sort();
            grounds.dedup();
            assert_eq!(grounds.len(), 5, "{name} {depth:?}: {grounds:?}");
        }
        // The inks that mean different things are different styles in
        // every form, the 16-colour one included.
        for depth in [
            Some(ColorSystem::Truecolor),
            Some(ColorSystem::EightBit),
            Some(ColorSystem::Standard),
        ] {
            let theme = theme.for_colors(depth);
            let roles = [
                Role::Text,
                Role::Muted,
                Role::Faint,
                Role::Primary,
                Role::Accent,
                Role::Success,
                Role::Warning,
                Role::Error,
            ];
            for (i, a) in roles.iter().enumerate() {
                for b in &roles[i + 1..] {
                    assert_ne!(
                        theme.role(*a),
                        theme.role(*b),
                        "{name} {depth:?}: {a} and {b}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_256_form_is_palette_entries_and_the_16_form_terminal_colours() {
    use rich::color::ColorType;
    for (name, theme) in themes() {
        let low = theme.for_colors(Some(ColorSystem::EightBit));
        for (style_name, style) in &low.styles {
            for color in [style.color(), style.bgcolor()].into_iter().flatten() {
                assert_ne!(
                    color.kind,
                    ColorType::Truecolor,
                    "{name}: {style_name} is {}",
                    color.name
                );
            }
        }
        let sixteen = theme.for_colors(Some(ColorSystem::Standard));
        for role in Role::ALL {
            let style = sixteen.role(role);
            for color in [style.color(), style.bgcolor()].into_iter().flatten() {
                assert!(
                    matches!(color.kind, ColorType::Standard | ColorType::Default),
                    "{name}: {role} is {}",
                    color.name
                );
            }
        }
        // Sixteen colours have no step to give: the page is the
        // terminal's own, and the selection is still a ground.
        assert!(sixteen.role(Role::Background).bgcolor().is_none(), "{name}");
        assert!(sixteen.role(Role::Selection).bgcolor().is_some(), "{name}");
        // The selected row reads in the usual 16 colours.
        let selection = sixteen.role(Role::Selection);
        let bar = sixteen
            .styles
            .iter()
            .find(|(n, _)| n == "selection.bar")
            .map(|(_, style)| style.clone())
            .expect("a bar");
        let r = contrast(bar.color().unwrap(), selection.bgcolor().unwrap()).unwrap();
        assert!(r >= 3.0, "{name}: the bar on the selection is {r:.2}");
        // Without colour: the mono preset.
        let none = theme.for_colors(None);
        // (Its shadow is the presets' grey, which a console without
        // colour does not show.)
        for role in Role::ALL.into_iter().filter(|role| *role != Role::Shadow) {
            let style = none.role(role);
            assert!(
                style.color().is_none() && style.bgcolor().is_none(),
                "{name}: {role}"
            );
        }
    }
}

#[test]
fn no_tide_component_style_is_reverse_video() {
    for (name, theme) in themes() {
        for depth in DEPTHS {
            let theme = theme.for_colors(depth);
            for (style_name, style) in &theme.styles {
                assert_ne!(
                    style.reverse(),
                    Some(true),
                    "{name} {depth:?}: {style_name}"
                );
            }
        }
        // In 16 colours a face that must show as a block may be reverse
        // (there is no ground to put it on); a selected row never is.
        let sixteen = theme.for_colors(Some(ColorSystem::Standard));
        for style_name in [
            "selection",
            "selected",
            "selection.bar",
            "control.focus",
            "tabs.selected",
        ] {
            let style = sixteen
                .styles
                .iter()
                .find(|(n, _)| n == style_name)
                .unwrap();
            assert_ne!(style.1.reverse(), Some(true), "{name}: {style_name}");
        }
    }
}

#[test]
fn every_built_in_theme_names_every_role() {
    for (name, theme) in Theme::builtin() {
        for depth in [
            Some(ColorSystem::Truecolor),
            Some(ColorSystem::EightBit),
            Some(ColorSystem::Standard),
            None,
        ] {
            let theme = theme.for_colors(depth);
            for role in Role::ALL {
                // (A preset leaves `shadow` to each panel's own shadow
                // kind; its role is the presets' last resort.)
                assert!(
                    matches!(role, Role::Border | Role::Shadow)
                        || theme.styles.iter().any(|(n, _)| n == role.name()),
                    "{name} {depth:?} has no {role}"
                );
                assert!(!theme.role(Role::Shadow).is_null(), "{name} {depth:?}");
            }
            // The older names are the roles.
            let get = |n: &str| {
                theme
                    .styles
                    .iter()
                    .find(|(s, _)| s == n)
                    .map(|(_, s)| s.clone())
            };
            assert_eq!(get("selected"), get("selection"), "{name} {depth:?}");
        }
    }
    assert_eq!(Theme::default().styles, Theme::tide_dark().styles);
}

#[test]
fn an_app_draws_in_the_form_its_console_shows() {
    let app = |colors: Option<ColorSystem>| {
        let console = Console::builder()
            .width(12)
            .color_system(colors)
            .force_terminal(true)
            .build();
        let mut driver = App::new(|| label("[primary]hi[/]"))
            .theme(Theme::tide_dark())
            .console(console)
            .driver(12, 1);
        driver.settle();
        (styled(&driver), driver.render().unwrap_or_default(), driver)
    };
    let (true_colour, _, mut driver) = app(Some(ColorSystem::Truecolor));
    assert_eq!(true_colour, "[#5cb6ff]hi[/]\n");
    // The page is painted under every cell, not written into the screen.
    driver.press("x");
    let (low, _, _) = app(Some(ColorSystem::EightBit));
    assert_eq!(low, "[color(75)]hi[/]\n");
    let (sixteen, _, _) = app(Some(ColorSystem::Standard));
    assert_eq!(sixteen, "[bright_cyan]hi[/]\n");
    let (none, _, _) = app(None);
    assert_eq!(none, "[bold]hi[/]\n");
}

#[test]
fn the_page_is_painted_under_every_cell_of_a_full_screen_app_only() {
    let frame = |app: App| {
        let mut driver = app.driver(6, 2);
        driver.update(std::time::Duration::ZERO);
        let out = driver.render().unwrap_or_default();
        // The screen holds what the app drew; the ground is how it is shown.
        assert_eq!(styled(&driver), "hi\n\n");
        out
    };
    let painted = frame(App::new(|| label("hi")).theme(Theme::tide_dark()));
    assert!(
        painted.contains("38;2;219;225;236;48;2;15;19;26m"),
        "{painted:?}"
    );
    let plain = frame(App::new(|| label("hi")).theme(Theme::tide_dark().ground(false)));
    assert!(!plain.contains("48;2;15;19;26"), "{plain:?}");
    let preset = frame(App::new(|| label("hi")).theme(Theme::dark()));
    assert!(!preset.contains("48;2"), "{preset:?}");
    let inline = frame(App::new(|| label("hi")).theme(Theme::tide_dark()).inline(2));
    assert!(!inline.contains("48;2;15;19;26"), "{inline:?}");
}

/// The styled rows of `node` in the dark theme, `keys` pressed.
fn shown(node: impl Fn() -> Node + 'static, keys: &str, width: u16, height: u16) -> String {
    let mut driver = App::new(node)
        .theme(Theme::tide_dark())
        .driver(width, height);
    driver.settle();
    if !keys.is_empty() {
        driver.press(keys);
    }
    styled(&driver)
}

const SELECTED: &str = "bold #dbe1ec on #1c3250";
const BAR: &str = "[#5cb6ff on #1c3250]▌[/]";

#[test]
fn a_selected_row_is_the_selection_ground_under_a_bar() {
    // A list: every row keeps the bar's column, so nothing shifts.
    let list_rows = shown(
        || {
            let selected = signal(1usize);
            list(
                || vec!["Inbox".into(), "Drafts".into(), "Sent".into()],
                selected,
            )
        },
        "",
        12,
        3,
    );
    let rows: Vec<&str> = list_rows.lines().collect();
    assert_eq!(rows[0], "  Inbox");
    assert_eq!(rows[1], format!("{BAR}[{SELECTED}] Drafts    [/]"));
    // A tree, with the focus.
    let tree_rows = shown(
        || {
            use intuituive::widgets::{TreeItem, tree};
            let selected = signal(vec![0usize]);
            tree(|| vec![TreeItem::new("a"), TreeItem::new("b")], selected)
        },
        "",
        10,
        2,
    );
    assert!(tree_rows.starts_with(BAR), "{tree_rows}");
    assert!(tree_rows.contains(SELECTED), "{tree_rows}");
    assert!(!list_rows.contains("reverse") && !tree_rows.contains("reverse"));
}

#[test]
fn a_table_and_a_menu_mark_their_selected_row_the_same_way() {
    use intuituive::widgets::{Column, table};
    let table_rows = shown(
        || {
            let selected = signal(0usize);
            table(
                vec![Column::new("Name", Size::Flex(1))],
                || vec![vec!["ada".to_string()], vec!["ben".to_string()]],
                selected,
            )
        },
        "",
        12,
        3,
    );
    assert!(table_rows.contains(BAR), "{table_rows}");
    assert!(table_rows.contains(SELECTED), "{table_rows}");
    let menu_rows = shown(
        || {
            use intuituive::menu::{MenuItem, context_menu};
            label("m").on_key("m", |cx| {
                context_menu(
                    cx,
                    vec![
                        MenuItem::new("Copy", |_| {}),
                        MenuItem::new("Paste", |_| {}),
                    ],
                );
            })
        },
        "m",
        20,
        6,
    );
    assert!(menu_rows.contains(BAR), "{menu_rows}");
    assert!(!menu_rows.contains("reverse"), "{menu_rows}");
}

#[test]
fn the_focused_panel_takes_the_focus_colour_on_its_border_and_title() {
    let rows = shown(
        || {
            column([
                label("one").focusable().panel("One"),
                label("two").focusable().panel("Two"),
            ])
        },
        "",
        12,
        6,
    );
    // Focused: border and title in primary. Unfocused: a quiet border, the
    // title in text. Both pad their content one cell.
    assert!(
        rows.contains("[#5cb6ff]╭─[/][bold #5cb6ff] One [/]"),
        "{rows}"
    );
    assert!(
        rows.contains("[#36425c]╭─[/][bold #dbe1ec] Two [/]"),
        "{rows}"
    );
    assert!(rows.contains("[#5cb6ff]│[/] one"), "{rows}");
}

#[test]
fn a_modal_is_lifted_and_dims_what_is_behind_it_unless_told_not_to() {
    let open = |options: Option<ModalOptions>| {
        shown(
            move || {
                let options = options.clone();
                label("below").on_key("o", move |cx| {
                    let build = || label("hi").panel("Box");
                    match options.clone() {
                        Some(options) => {
                            cx.modal_with(Size::Fixed(10), Size::Fixed(3), options, build)
                        }
                        None => cx.modal(Size::Fixed(10), Size::Fixed(3), build),
                    }
                })
            },
            "o",
            24,
            7,
        )
    };
    let lifted = open(None);
    // The backdrop over the page, the panel's ground under the box, and the
    // shadow one cell right and one row down.
    assert!(lifted.contains("[#566176 on #090c11]below"), "{lifted}");
    assert!(lifted.contains("on #1f2735"), "{lifted}");
    assert!(lifted.contains("on #050709"), "{lifted}");
    let plain = open(Some(ModalOptions::plain()));
    assert!(
        !plain.contains("#090c11") && !plain.contains("#050709"),
        "{plain}"
    );
    assert!(plain.starts_with("below"), "{plain}");
    let no_backdrop = open(Some(ModalOptions::new().no_backdrop()));
    // On the page itself the shadow is the page a step darker.
    assert!(no_backdrop.contains("on #080a0e") && !no_backdrop.contains("#090c11"));
    assert_eq!(Elevation::Modal.ground(), Role::Panel);
    assert!(Elevation::Modal.backdrop() && !Elevation::Popup.backdrop());
}

#[test]
fn buttons_are_one_row_and_only_the_main_action_is_solid() {
    let rows = shown(
        || {
            row([
                button("Save", |_| {})
                    .variant(ButtonVariant::Primary)
                    .no_focus(),
                button("Cancel", |_| {}).no_focus(),
                button("Delete", |_| {})
                    .variant(ButtonVariant::Danger)
                    .no_focus(),
            ])
            .gap(1)
        },
        "",
        30,
        3,
    );
    let lines: Vec<&str> = rows.lines().collect();
    // Three rows of room: the faces are on the middle one only.
    assert_eq!(lines[0], "");
    assert_eq!(lines[2], "");
    assert!(
        lines[1].contains("[bold #ffffff on #2874ca] Save [/]"),
        "{rows}"
    );
    assert!(
        lines[1].contains("[#dbe1ec on #2b364a] Cancel [/]"),
        "{rows}"
    );
    assert!(
        lines[1].contains("[#f2777a on #1f2735] Delete [/]"),
        "{rows}"
    );
}

#[test]
fn a_focused_field_shows_it_on_its_underline() {
    let rows = shown(
        || {
            let text = signal("ada".to_string());
            column([input(text).name("field"), label("x").focusable()])
        },
        "",
        8,
        2,
    );
    // Text on the field's ground, underlined; the rest of the line in the
    // focus colour.
    assert!(
        rows.contains("[underline #dbe1ec on #171d28]ada[/]"),
        "{rows}"
    );
    assert!(rows.contains("[underline #5cb6ff on #171d28]"), "{rows}");
    let blurred = shown(
        || {
            let text = signal("ada".to_string());
            column([label("x").focusable(), input(text)])
        },
        "",
        8,
        2,
    );
    assert!(blurred.contains("on #171d28]ada"), "{blurred}");
    assert!(!blurred.contains("underline"), "{blurred}");
}

#[test]
fn the_spacing_scale_is_named_in_code_and_in_stylesheets() {
    assert_eq!(
        (space::NONE, space::SMALL, space::MEDIUM, space::LARGE),
        (0, 1, 2, 4)
    );
    assert_eq!(space::PANEL, (0, 1));
    assert_eq!(space::SURFACE, (1, 2));
    let app = App::new(|| column([label("a").name("card")]))
        .theme(Theme::tide_dark())
        .stylesheet("#card { padding: $pad-surface; background: $surface; }");
    let mut driver = app.driver(8, 3);
    driver.settle();
    let rows = driver.screen().plain();
    assert_eq!(rows[1].trim_end(), "  a");
}

#[test]
fn a_role_in_a_theme_without_it_falls_back_to_the_presets() {
    // An app that replaced every style still gets its states.
    let bare = Theme::dark().styles(Vec::new());
    let mut driver =
        App::new(|| intuituive::steps(|| vec!["a".to_string()], |_| intuituive::StepState::Failed))
            .theme(bare)
            .driver(8, 1);
    driver.settle();
    assert!(styled(&driver).contains("bold red"), "{}", styled(&driver));
    // A role the theme does not name is the presets' last resort.
    assert_eq!(
        Style::parse("dim").unwrap(),
        Theme::dark().styles(Vec::new()).role(Role::Muted)
    );
}

/// Component code names roles, never colours: no string in the crate's
/// sources holds a colour, outside the files that are tables of them and
/// the lines marked with why.
#[test]
fn component_code_holds_no_colour() {
    use std::path::{Path, PathBuf};
    // Tables of colours, by design.
    const TABLES: [&str; 8] = [
        // The themes and the roles' last resorts.
        "design.rs",
        "palette.rs",
        // CSS colour names and their tests.
        "sheet.rs",
        // A colour picker's swatches and names.
        "color_picker.rs",
        // The editor's syntax themes.
        "editor_theme.rs",
        // The `files` plugin's file-type colours, git signs and markers:
        // Yazi's scheme, a plugin's own data.
        "files/filetype",
        "files/git.rs",
        "files/row.rs",
    ];
    const NAMES: [&str; 14] = [
        "red", "green", "blue", "yellow", "cyan", "magenta", "white", "black", "grey", "gray",
        "orange", "purple", "pink", "gold",
    ];
    fn colour_in(text: &str) -> bool {
        let lower = text.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let word = |at: usize, len: usize| {
            let before = at == 0
                || !(bytes[at - 1].is_ascii_alphanumeric()
                    || bytes[at - 1] == b'.'
                    || bytes[at - 1] == b'-');
            let mut end = at + len;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let after = end == bytes.len()
                || !(bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b'.'
                    || bytes[end] == b'-');
            before && after
        };
        for name in NAMES {
            let mut from = 0;
            while let Some(found) = lower[from..].find(name) {
                let at = from + found;
                if word(at, name.len()) {
                    return true;
                }
                from = at + name.len();
            }
        }
        if lower.contains("bright_") || lower.contains("dark_") || lower.contains("color(") {
            return true;
        }
        // `#rrggbb`.
        bytes
            .windows(7)
            .any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit))
    }
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("a source directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    files(&src, &mut sources);
    sources.sort();
    let mut found = Vec::new();
    for path in sources {
        let rel = path
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if TABLES.iter().any(|table| rel.starts_with(table)) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a source file");
        let (mut allowed, mut region) = (0usize, false);
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            // Unit tests sit at the end of a file.
            if code.starts_with("#[cfg(test)]") {
                break;
            }
            if code.starts_with("// roles-guard: begin") {
                region = true;
            } else if code.starts_with("// roles-guard: end") {
                region = false;
            } else if code.starts_with("// roles-guard: allow") {
                allowed = 6;
            }
            if code.starts_with("//") {
                continue;
            }
            let was_allowed = allowed > 0;
            allowed = allowed.saturating_sub(1);
            if region || was_allowed {
                continue;
            }
            // The string literals of the line.
            let mut rest = code;
            while let Some(start) = rest.find('"') {
                let after = &rest[start + 1..];
                let mut end = None;
                let mut escaped = false;
                for (i, c) in after.char_indices() {
                    match c {
                        '\\' if !escaped => escaped = true,
                        '"' if !escaped => {
                            end = Some(i);
                            break;
                        }
                        _ => escaped = false,
                    }
                }
                let Some(end) = end else { break };
                if colour_in(&after[..end]) {
                    found.push(format!("src/{rel}:{}: {}", n + 1, code));
                    break;
                }
                rest = &after[end + 1..];
            }
        }
    }
    assert!(
        found.is_empty(),
        "component code names a colour; name a role (intuituive::design::Role) instead, or mark \
         the line `// roles-guard: allow (why)`:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_second_toast_stacks_clear_of_the_first() {
    let mut driver = App::new(|| {
        label("page")
            .on_key("a", |cx| cx.toast("first saved"))
            .on_key("b", |cx| cx.toast("second saved"))
    })
    .theme(Theme::tide_dark())
    .driver(40, 14);
    driver.settle();
    driver.press("a");
    let first = driver.screen().plain();
    assert!(
        first.iter().any(|row| row.contains("first saved")),
        "{first:?}"
    );
    // The second comes on a later event, once the first is drawn: the
    // first moves up for it, and both show.
    driver.press("b");
    let rows = driver.screen().plain();
    let row_of = |text: &str| rows.iter().position(|row| row.contains(text));
    let (older, newer) = (row_of("first saved"), row_of("second saved"));
    assert!(older.is_some() && newer.is_some(), "{rows:?}");
    assert!(
        older < newer,
        "the newer toast is nearest the corner: {rows:?}"
    );
    // And they stay put on the frames after.
    driver.press("x");
    assert_eq!(driver.screen().plain(), rows);
}

#[test]
fn an_apps_own_styles_go_over_every_colour_form() {
    let brand = Style::parse("bold magenta").unwrap();
    let theme = Theme::tide_dark()
        .style("brand", brand.clone())
        .border(Style::parse("green").unwrap())
        .with_config("[styles]\nmuted = italic\n")
        .unwrap();
    for depth in [
        Some(ColorSystem::Truecolor),
        Some(ColorSystem::EightBit),
        Some(ColorSystem::Standard),
        None,
    ] {
        let form = theme.for_colors(depth);
        let get = |name: &str| {
            form.styles
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, s)| s.clone())
        };
        assert_eq!(get("brand"), Some(brand.clone()), "{depth:?}");
        assert_eq!(get("muted"), Style::parse("italic").ok(), "{depth:?}");
        assert_eq!(form.border, Style::parse("green").unwrap(), "{depth:?}");
    }
    // What the app left alone is still the form's own.
    let low = theme.for_colors(Some(ColorSystem::EightBit));
    assert_eq!(low.role(Role::Primary).color().unwrap().name, "color(75)");
    // And an app on a 256-colour console draws its style.
    let console = Console::builder()
        .width(8)
        .color_system(Some(ColorSystem::EightBit))
        .force_terminal(true)
        .build();
    let mut driver = App::new(|| label("[brand]hi[/]"))
        .theme(theme)
        .console(console)
        .driver(8, 1);
    driver.settle();
    assert_eq!(styled(&driver), "[bold magenta]hi[/]\n");
}
