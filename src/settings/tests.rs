use super::*;
use crate::config::{Options, SHOWABLE};

/// `show-settings -J` as a server with these options answers it.
fn json_of(opts: &Options, file: Option<&str>) -> String {
    let d = Options::default();
    let options: Vec<serde_json::Value> = SHOWABLE
        .iter()
        .map(|n| {
            serde_json::json!({
                "name": n,
                "value": opts.get(n).unwrap_or_default(),
                "default": d.get(n).unwrap_or_default(),
                "source": if opts.get(n) == d.get(n) { "default" } else { "set" },
            })
        })
        .collect();
    serde_json::json!({ "file": file, "options": options }).to_string()
}

/// Some of the prefix table as `show-bindings -J` gives it: three keys where
/// the config left them, one bound since, one the config bound that no key
/// runs now.
const BINDINGS: &str = r#"[
  {"key":"c","command":"new-window","repeat":false,"base":"c"},
  {"key":"v","command":"dashboard","repeat":false,"base":"v"},
  {"key":"x","command":"kill-pane","repeat":false,"base":"x"},
  {"key":"C-n","command":"next-window","repeat":true,"base":null},
  {"key":"","command":"display-panes","repeat":false,"base":"q"}
]"#;

fn board(cols: u16, rows: u16) -> Board {
    let mut b = Board::new(cols, rows);
    b.set_settings(&json_of(&Options::default(), Some("~/.keepane/settings.conf")));
    b.set_bindings(BINDINGS);
    b
}

/// Walk the keys to the line of the prefix table running `command`.
fn go_key(b: &mut Board, command: &str) {
    b.key(k(char::from(b'1' + KEYS_GROUP as u8)));
    b.key(k('g'));
    while !matches!(b.picked_item(), Some(Item::Bind(i)) if b.binds[i].command == command) {
        assert_eq!(b.key(k('j')), Action::Redraw);
        assert!(
            b.pick(KEYS_GROUP) + 1 < b.items(KEYS_GROUP).len()
                || matches!(b.picked_item(), Some(Item::Bind(i)) if b.binds[i].command == command),
            "no {command}"
        );
    }
}

/// A key of the prefix table is moved by pressing where it goes; a key
/// bound already is asked about (both lines red) and swapped on Enter;
/// `r` puts it back where the config left it; a command no key runs is
/// bound by pressing one; `w` writes the keys (`-k`); the filter and `m`
/// find keys too.
#[test]
fn keys_are_pressed_where_they_go() {
    let mut b = board(160, 45);
    go_key(&mut b, "new-window");
    assert!(read(&b).contains("C-b c"));
    b.key(special(KeyCode::Enter));
    assert!(foot(&b).contains("press the new key for new-window"));
    let moved = b.key(k('n'));
    assert_eq!(moved, Action::Run(owned(&["rebind-key", "c", "n"])));
    let Action::Run(argv) = moved else { unreachable!() };
    b.done(&argv, 0, "", "");
    assert!(b.keys_unsaved.contains("new-window"));
    assert!(foot(&b).contains("new-window now on C-b n"));
    assert!(strip(&b.lines()[0]).contains("1 not written"));
    // A key taken: asked first, the two lines red; Esc leaves it.
    b.key(special(KeyCode::Enter));
    assert_eq!(b.key(k('x')), Action::Redraw);
    assert!(foot(&b).contains("C-b x is bound to kill-pane") && foot(&b).contains("swap with new-window"));
    assert_eq!(b.lines().iter().filter(|l| l.contains("\x1b[31m")).count(), 2, "both keys in red");
    assert_eq!(b.key(special(KeyCode::Escape)), Action::Redraw);
    b.key(special(KeyCode::Enter));
    b.key(k('x'));
    assert_eq!(b.key(special(KeyCode::Enter)), Action::Run(owned(&["rebind-key", "-s", "c", "x"])));
    // Moved (the server says so on the next read): r puts it back.
    b.set_bindings(&BINDINGS.replace(r#""key":"c","command":"new-window""#, r#""key":"n","command":"new-window""#));
    go_key(&mut b, "new-window");
    assert!(read(&b).contains("◦"), "moved: marked");
    assert_eq!(b.key(k('r')), Action::Run(owned(&["rebind-key", "n", "c"])), "c is free: no swap");
    // Bound since the config ran: nowhere to go back to.
    go_key(&mut b, "next-window");
    assert_eq!(b.key(k('r')), Action::Redraw);
    assert!(foot(&b).contains("no key of its own"));
    // No key runs it: pressing one binds it there.
    go_key(&mut b, "display-panes");
    assert!(read(&b).contains("(no key)"));
    b.key(special(KeyCode::Enter));
    assert_eq!(b.key(k('q')), Action::Run(owned(&["bind-key", "q", "display-panes"])));
    // Written: the keys, with -k.
    assert_eq!(b.key(k('w')), Action::Run(owned(&["save-settings", "-k"])));
    b.done(&owned(&["save-settings", "-k"]), 0, "saved 2 key lines to ~/.keepane/settings.conf", "");
    assert!(b.keys_unsaved.is_empty());
    // The box's count: its options and its keys, all of them unfiltered.
    let all = 4 + b.binds.len();
    assert!(
        read(&b).contains("[3] Keys ─")
            && read(&b).lines().any(|l| l.contains("[3] Keys") && l.contains(&format!(" {all} "))),
        "{}",
        read(&b)
    );
    // Found by the filter, and by `m` when moved or new.
    b.key(k('/'));
    for c in "dashb".chars() {
        b.key(k(c));
    }
    b.key(special(KeyCode::Enter));
    let names: Vec<String> = b.items(KEYS_GROUP).iter().map(|it| b.cells(*it, false).1).collect();
    assert_eq!(names, vec!["C-b v"]);
    b.key(special(KeyCode::Escape));
    b.key(k('m'));
    let names: Vec<String> = b.items(KEYS_GROUP).iter().map(|it| b.cells(*it, false).1).collect();
    assert_eq!(names, vec!["C-b n", "C-b C-n", "(no key)"], "moved, bound since, and no key now");
}

/// The bottom line, as read.
fn foot(b: &Board) -> String {
    strip(b.lines().last().unwrap())
}

/// The whole screen, as read.
fn read(b: &Board) -> String {
    b.lines().iter().map(|l| strip(l)).collect::<Vec<_>>().join("\n")
}

fn k(c: char) -> Key {
    Key::ch(c)
}

fn special(code: KeyCode) -> Key {
    Key::plain(code)
}

fn set(name: &str, value: &str) -> Action {
    Action::Run(owned(&["set-option", "-g", name, value]))
}

/// Walk the keys to option `name`: its box by number, then down.
fn go(b: &mut Board, name: &str) {
    let o = optinfo::info(name).unwrap();
    b.key(k(char::from(b'1' + o.group as u8)));
    b.key(k('g'));
    while b.picked().map(|p| p.name) != Some(name) {
        assert_eq!(b.key(k('j')), Action::Redraw);
    }
}

/// Settings step 3: a format typed in a zoomed box is shown as it comes
/// out under it (`show-format -J`, asked again whenever the text changes),
/// in its colours; ` = …` until the server says; nothing asked for an
/// option that is no format.
#[test]
fn a_format_typed_is_shown_as_it_comes_out() {
    let mut b = board(160, 45);
    b.key(k('2'));
    go(&mut b, "status-left");
    b.key(k('z'));
    assert_eq!(b.wants_preview(), None, "nothing typed yet");
    b.key(special(KeyCode::Enter));
    let typed = b.wants_preview().expect("the value as it is, to expand");
    assert!(read(&b).contains(" = …"), "{}", read(&b));
    let json = r##"[{"text":" main ","fg":"#121212","bg":"#dd625e","bold":true},{"text":"x","fg":null,"bg":null}]"##;
    b.set_preview(&typed, json);
    assert_eq!(b.wants_preview(), None, "asked once for the same text");
    let lines = b.lines();
    let line = lines.iter().find(|l| strip(l).contains(" =  main x")).expect("the preview line");
    assert!(line.contains("\x1b[1;38;2;18;18;18;48;2;221;98;94m main "), "{line:?}");
    // Typed on: asked again, and `…` till then.
    b.key(k('!'));
    assert_eq!(b.wants_preview(), Some(format!("{typed}!")));
    assert!(read(&b).contains(" = …"));
    // An answer that does not read is shown as it came, faint.
    b.set_preview(&format!("{typed}!"), "show-format: bad");
    assert!(read(&b).contains(" = show-format: bad"), "{}", read(&b));
    // Not a format: nothing to ask.
    b.key(special(KeyCode::Escape));
    go(&mut b, "status-left-length");
    b.key(special(KeyCode::Enter));
    assert_eq!(b.wants_preview(), None);
}

/// A preview longer than the box is cut to it, `…` at the end: every line
/// of the board stays the board's width.
#[test]
fn a_long_preview_is_cut_to_the_box() {
    let mut b = board(60, 30);
    b.key(k('2'));
    go(&mut b, "status-left");
    b.key(k('z'));
    b.key(special(KeyCode::Enter));
    let typed = b.wants_preview().unwrap();
    let long = format!(
        r##"[{{"text":"{}","fg":"#dd625e","bg":null}},{{"text":"tail","fg":null,"bg":null}}]"##,
        "y".repeat(200)
    );
    b.set_preview(&typed, &long);
    let lines = b.lines();
    let line = lines.iter().find(|l| strip(l).contains(" = y")).expect("the preview line");
    assert!(strip(line).contains("…") && !strip(line).contains("tail"), "{}", strip(line));
    for l in &lines {
        assert!(
            crate::settings::width_of(&strip(l)) <= 60,
            "{} wide: {}",
            crate::settings::width_of(&strip(l)),
            strip(l)
        );
    }
}

/// `theme` steps through the themes the server names (`show-settings -J`'s
/// `themes`, the user's own too), and says them; a server that names none
/// (an older one) leaves the built-in ones (the test below).
#[test]
fn the_theme_steps_through_the_users_own_themes_too() {
    let mut b = Board::new(160, 45);
    let mut v: serde_json::Value = serde_json::from_str(&json_of(&Options::default(), None)).unwrap();
    let mut themes: Vec<String> = keepane_themes();
    themes.push("mine".into());
    v["themes"] = serde_json::json!(themes);
    b.set_settings(&v.to_string());
    assert_eq!(b.picked().unwrap().name, "theme");
    assert_eq!(b.key(special(KeyCode::Left)), set("theme", "mine"), "back from the first: the user's, last");
    b.key(k('z'));
    // The themes of the group of the one set, under its title: paper-dark's
    // three; the others, the user's too, left out.
    let text = read(&b);
    assert!(text.contains(" keepane's own: paper-dark · paper · terminal  (←/→; Enter types another)"), "{text}");
    assert!(!text.contains("terminal · tokyo-night") && !text.contains("· mine"), "the other groups left out: {text}");
    // Set to the user's own (the server says so): it and the ones before it.
    for o in v["options"].as_array_mut().unwrap() {
        if o["name"] == "theme" {
            o["value"] = serde_json::json!("mine");
        }
    }
    b.set_settings(&v.to_string());
    let text = read(&b);
    assert!(text.contains(" yours (theme-path): mine  (←/→"), "the user's, in its own group: {text}");
    assert!(
        !text.contains("y2k-netcafe · mine") && !text.contains("paper-dark · paper ·"),
        "the others left out: {text}"
    );
    // One in the middle of a group: the whole group.
    for o in v["options"].as_array_mut().unwrap() {
        if o["name"] == "theme" {
            o["value"] = serde_json::json!("y2k-goth");
        }
    }
    b.set_settings(&v.to_string());
    let text = read(&b);
    assert!(text.contains(" Y2K: y2k-sky · y2k-candy · y2k-goth · y2k-netcafe  (←/→"), "{text}");
}

/// A choice whose steps fit its line is shown whole, no `…`.
#[test]
fn a_short_choice_is_shown_whole() {
    let mut b = Board::new(160, 45);
    b.set_settings(&json_of(&Options::default(), None));
    let o = crate::optinfo::info("status-position").expect("status-position");
    let line = b.choices(o, 150);
    assert_eq!(line, "bottom · top  (←/→; Enter types another)");
    // The theme list at a narrow width: around the value, never wider.
    let t = crate::optinfo::info("theme").expect("theme");
    let narrow = b.choices(t, 60);
    assert!(crate::settings::width_of(&narrow) <= 60 && narrow.starts_with("keepane's own: paper-dark · "), "{narrow}");
    // `custom` (a look that is no theme's): the first group.
    let mut o = Options::default();
    o.set("status-style", "bg=red").unwrap();
    assert_eq!(o.get("theme").as_deref(), Some("custom"));
    b.set_settings(&json_of(&o, None));
    let line = b.choices(t, 150);
    assert!(line.starts_with("keepane's own: paper-dark · paper · terminal  ("), "{line}");
}

fn keepane_themes() -> Vec<String> {
    crate::config::THEME_NAMES.iter().map(|n| n.to_string()).collect()
}

/// ←/→ steps what can be picked: a choice to the next, on/off over, a
/// number by its step and never below 0.
#[test]
fn arrows_pick_what_can_be_picked() {
    let mut b = board(160, 45);
    assert_eq!(b.picked().unwrap().name, "theme");
    assert_eq!(b.key(k('l')), set("theme", "paper"));
    assert_eq!(
        b.key(special(KeyCode::Left)),
        set("theme", "y2k-netcafe"),
        "back from the first goes round to the last"
    );
    go(&mut b, "pane-frames");
    assert_eq!(b.key(k(' ')), set("pane-frames", "on"));
    assert_eq!(b.key(special(KeyCode::Enter)), set("pane-frames", "on"), "Enter flips on/off too");
    go(&mut b, "history-limit");
    assert_eq!(b.key(k('l')), set("history-limit", "6000"));
    assert_eq!(b.key(k('h')), set("history-limit", "4000"));
    go(&mut b, "base-index");
    assert_eq!(b.key(k('h')), set("base-index", "0"), "never below 0");
    go(&mut b, "clock-mode-colour");
    assert_eq!(b.key(k('l')), set("clock-mode-colour", "black"), "default is the first colour");
    // A value that is typed is not stepped: it says so.
    go(&mut b, "status-right");
    assert_eq!(b.key(k('l')), Action::Redraw);
    assert!(foot(&b).contains("Enter to type it"));
}

/// Enter types a value on the bottom line, the old one in it; Esc keeps
/// what was there.
#[test]
fn enter_types_a_value_on_the_bottom_line() {
    let mut b = board(160, 45);
    go(&mut b, "default-terminal");
    assert_eq!(b.key(special(KeyCode::Enter)), Action::Redraw);
    assert!(foot(&b).contains("default-terminal: xterm-256color"));
    for _ in 0.."256color".len() {
        b.key(special(KeyCode::BSpace));
    }
    for c in "direct".chars() {
        b.key(k(c));
    }
    assert_eq!(b.key(special(KeyCode::Enter)), set("default-terminal", "xterm-direct"));
    // Esc: nothing sent.
    b.key(special(KeyCode::Enter));
    b.key(k('x'));
    assert_eq!(b.key(special(KeyCode::Escape)), Action::Redraw);
    assert!(b.edit.is_none());
    // The cursor moves; a character goes where it is.
    go(&mut b, "window-status-separator");
    b.key(special(KeyCode::Enter));
    for c in "ac".chars() {
        b.key(k(c));
    }
    b.key(special(KeyCode::Left));
    b.key(k('b'));
    assert_eq!(b.key(special(KeyCode::Enter)), set("window-status-separator", "abc"));
}

/// A secret is never shown: not its value, not what is typed for it.
#[test]
fn a_secret_is_never_shown() {
    let mut opts = Options::default();
    opts.set("feishu-app-secret", "s3cret-value").unwrap();
    let mut b = Board::new(160, 45);
    b.set_settings(&json_of(&opts, Some("~/.keepane/settings.conf")));
    go(&mut b, "feishu-app-secret");
    b.key(special(KeyCode::Enter));
    for c in "typed-secret".chars() {
        b.key(k(c));
    }
    b.zoom = true;
    let screen = read(&b);
    assert!(!screen.contains("s3cret") && !screen.contains("typed-secret"), "{screen}");
    assert!(screen.contains("••••••••••••"), "typed as dots");
    let a = b.key(special(KeyCode::Enter));
    assert_eq!(a, set("feishu-app-secret", "typed-secret"));
    let Action::Run(argv) = a else { unreachable!() };
    b.done(&argv, 0, "", "");
    assert!(!read(&b).contains("typed-secret"), "nor said when set");
}

/// Enter on the prefix waits for the new key and sets it by its name.
#[test]
fn the_prefix_is_pressed_not_typed() {
    let mut b = board(160, 45);
    go(&mut b, "prefix");
    b.key(special(KeyCode::Enter));
    assert!(foot(&b).contains("press the new prefix key"));
    assert_eq!(b.key(Key::ctrl('a')), set("prefix", "C-a"));
    b.key(special(KeyCode::Enter));
    assert_eq!(b.key(special(KeyCode::Escape)), Action::Redraw, "Esc: no new prefix");
}

/// A change is marked until written; `w` writes the marked ones, and
/// quitting with some unwritten asks first.
#[test]
fn changes_are_marked_until_written() {
    let mut b = board(160, 45);
    go(&mut b, "mouse");
    let Action::Run(argv) = b.key(k(' ')) else { panic!() };
    b.done(&argv, 0, "", "");
    go(&mut b, "history-limit");
    let Action::Run(argv) = b.key(k('r')) else { panic!() };
    assert_eq!(argv, owned(&["set-option", "-gu", "history-limit"]));
    b.done(&argv, 0, "", "");
    assert_eq!(b.unsaved.iter().cloned().collect::<Vec<_>>(), owned(&["history-limit", "mouse"]));
    assert!(strip(&b.lines()[0]).contains("2 not written"));
    // A change refused is not marked, and the reason is said.
    let argv = owned(&["set-option", "-g", "agent-pane-limit", "999"]);
    b.done(&argv, 1, "", "bad agent-pane-limit '999' (panes, 0 to 256)");
    assert!(!b.unsaved.contains("agent-pane-limit"));
    assert!(foot(&b).contains("bad agent-pane-limit"));
    // q asks; Esc stays.
    assert_eq!(b.key(k('q')), Action::Redraw);
    assert!(foot(&b).contains("2 changes not written"));
    assert_eq!(b.key(special(KeyCode::Escape)), Action::Redraw);
    assert_eq!(b.key(k('q')), Action::Redraw);
    assert_eq!(b.key(k('w')), Action::RunThenQuit(owned(&["save-settings", "history-limit", "mouse"])));
    // w writes; written, nothing is marked and q quits at once.
    let save = owned(&["save-settings", "history-limit", "mouse"]);
    assert_eq!(b.key(k('w')), Action::Run(save.clone()));
    b.done(&save, 0, "saved 2 options to ~/.keepane/settings.conf", "");
    assert!(b.unsaved.is_empty());
    assert_eq!(b.key(k('w')), Action::Redraw, "nothing to write");
    assert_eq!(b.key(k('q')), Action::Quit);
}

/// No settings file (the config was named): `w` says so and sends nothing.
#[test]
fn no_file_nothing_written() {
    let mut b = Board::new(160, 45);
    b.set_settings(&json_of(&Options::default(), None));
    b.unsaved.insert("mouse".into());
    assert_eq!(b.key(k('w')), Action::Redraw);
    assert!(foot(&b).contains("no settings file"));
    assert!(strip(&b.lines()[0]).contains("no settings file"));
}

/// Reloading waits for a y, saying what is lost.
#[test]
fn reload_waits_for_a_yes() {
    let mut opts = Options::default();
    opts.set("mouse", "off").unwrap();
    let mut b = Board::new(160, 45);
    b.set_settings(&json_of(&opts, Some("~/.keepane/settings.conf")));
    assert_eq!(b.key(k('R')), Action::Redraw);
    assert!(foot(&b).contains("1 set by hand are lost"));
    assert_eq!(b.key(k('n')), Action::Redraw, "anything but y: nothing");
    b.key(k('R'));
    let reload = owned(&["reload-settings"]);
    assert_eq!(b.key(k('y')), Action::Run(reload.clone()));
    b.unsaved.insert("mouse".into());
    b.done(&reload, 0, "settings back to the defaults", "");
    assert!(b.unsaved.is_empty());
}

/// Whatever is pressed, on whichever option, the board sends only the
/// commands it may, and a reload only after a yes.
#[test]
fn only_its_own_commands_go_out() {
    let keys: Vec<Key> = "jkhlgGrzmwRq/ 0123456789xyn"
        .chars()
        .map(k)
        .chain([KeyCode::Enter, KeyCode::Escape, KeyCode::Tab, KeyCode::Left, KeyCode::Right].map(special))
        .collect();
    for o in OPTIONS {
        for key in &keys {
            let mut b = board(160, 45);
            go(&mut b, o.name);
            let mut sent = Vec::new();
            for press in [*key, *key, special(KeyCode::Enter)] {
                match b.key(press) {
                    Action::Run(argv) | Action::RunThenQuit(argv) => sent.push(argv),
                    _ => {}
                }
            }
            for argv in sent {
                assert!(ACTIONS.contains(&argv[0].as_str()), "{}: {key:?} sent {argv:?}", o.name);
                if argv[0] == "reload-settings" {
                    assert_eq!(*key, k('y'), "a reload without R then y");
                }
            }
        }
    }
    // And on every key of the prefix table.
    let commands: Vec<String> = board(160, 45).binds.iter().map(|b| b.command.clone()).collect();
    for c in commands {
        for key in &keys {
            let mut b = board(160, 45);
            go_key(&mut b, &c);
            for press in [*key, *key, special(KeyCode::Enter)] {
                if let Action::Run(argv) | Action::RunThenQuit(argv) = b.key(press) {
                    assert!(ACTIONS.contains(&argv[0].as_str()), "{c}: {key:?} sent {argv:?}");
                }
            }
        }
    }
}

/// The boxes stand where they stand: three, two or one abreast by width,
/// never overlapping, never reordered, all nine kept when a filter empties
/// some; zoomed, one fills the board and z puts it back.
#[test]
fn the_boxes_stay_where_they_are() {
    for (cols, across) in [(160u16, 3usize), (114, 3), (113, 2), (80, 2), (75, 1), (40, 1)] {
        let b = board(cols, 45);
        let grid = b.grid();
        let xs: std::collections::BTreeSet<usize> = grid.iter().map(|(_, r)| r.x).collect();
        assert_eq!(xs.len(), across, "{cols} columns");
        for (i, (g, r)) in grid.iter().enumerate() {
            assert!(r.x + r.w <= usize::from(cols) && r.h >= BOX_LEAST, "{cols}: box {g} {r:?}");
            for (h, s) in grid.iter().skip(i + 1) {
                let apart = r.x + r.w <= s.x || s.x + s.w <= r.x || r.y + r.h <= s.y || s.y + s.h <= r.y;
                assert!(apart, "{cols}: boxes {g} and {h} overlap");
            }
        }
        let order: Vec<usize> = grid.iter().map(|(g, _)| *g).collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    }
    let mut b = board(160, 45);
    assert_eq!(b.grid().len(), 9);
    let before = b.grid();
    b.key(k('/'));
    for c in "mouse".chars() {
        b.key(k(c));
    }
    b.key(special(KeyCode::Enter));
    assert_eq!(b.grid(), before, "a filter moves no box");
    let screen = read(&b);
    assert_eq!(screen.matches("no match").count(), 8, "{screen}");
    assert_eq!(b.items(3).iter().map(|it| b.cells(*it, false).1).collect::<Vec<_>>(), vec!["mouse", "copy-on-release"]);
    b.key(special(KeyCode::Escape));
    assert!(b.filter.is_empty(), "Esc clears the filter");
    // Zoom and back: the same option picked.
    go(&mut b, "keep-zoom");
    b.key(k('z'));
    assert_eq!(b.grid().len(), 1);
    assert!(read(&b).contains("set by"), "the table's heading");
    b.key(special(KeyCode::Escape));
    assert_eq!(b.grid(), before);
    assert_eq!(b.picked().unwrap().name, "keep-zoom");
    // A short window: the board scrolls by boxes and keeps the one in use in view.
    let mut b = board(80, 20);
    b.key(k('9'));
    assert!(b.grid().iter().any(|(g, _)| *g == 8));
    assert!(b.grid().len() < 9);
}

/// Every row is the window's width, whatever the window, the state, or
/// the text typed.
#[test]
fn every_row_fits_the_window() {
    for (cols, rows) in [(160u16, 45u16), (114, 30), (90, 24), (60, 20), (30, 10), (12, 4)] {
        for zoom in [false, true] {
            let mut b = board(cols, rows);
            b.zoom = zoom;
            go(&mut b, "status-right");
            b.key(special(KeyCode::Enter));
            for (i, l) in b.lines().iter().enumerate() {
                assert_eq!(width_of(l), usize::from(cols), "{cols}x{rows} zoom {zoom} row {i}: {l:?}");
            }
            assert_eq!(b.lines().len(), usize::from(rows));
            b.key(special(KeyCode::Escape));
            b.key(k('R'));
            for l in b.lines() {
                assert_eq!(width_of(&l), usize::from(cols));
            }
        }
    }
}

/// A click picks the option under it; a click on a box's top line zooms
/// it; the wheel moves in the box under it.
#[test]
fn the_mouse_picks_and_zooms() {
    let mut b = board(160, 45);
    let (_, r) = b.grid()[3];
    let click = |x: usize, y: usize| MouseRecord { x: x as i16, y: y as i16, buttons: 1, ctrl: 0, flags: 0 };
    b.mouse(&click(r.x + 3, r.y + 2));
    assert_eq!((b.group, b.picked().unwrap().name), (3, "copy-on-release"), "the second line of box 4");
    b.mouse(&MouseRecord {
        x: r.x as i16 + 3,
        y: r.y as i16 + 2,
        buttons: (-120i32 as u32) << 16,
        ctrl: 0,
        flags: 0x4,
    });
    assert_eq!(b.picked().unwrap().name, "history-limit", "a line down");
    b.mouse(&click(r.x + 3, r.y));
    assert!(b.zoom);
    b.mouse(&click(5, 1));
    assert!(!b.zoom, "the zoomed box's top line puts it back");
}

/// What the server answers that does not read is said, not shown as
/// options.
#[test]
fn an_answer_that_does_not_read_is_said() {
    let mut b = board(120, 30);
    b.set_settings("unknown command: show-settings");
    assert!(foot(&b).contains("unknown command"));
    assert!(b.picked().is_some(), "what was there stays");
}

/// The picked line in the box the keys are in is drawn as `mode-style`
/// says, as keepane's own lists draw it: paper-dark's by default, the
/// `terminal` theme's once it is set.
#[test]
fn the_picked_line_follows_the_themes_mode_style() {
    let mut b = board(120, 30);
    let paper_dark = crate::dashboard::pick_sgr(&Options::default().get("mode-style").unwrap());
    assert_eq!(paper_dark, "\x1b[0;1;38;2;206;202;190;48;2;63;38;36m");
    assert!(b.frame().contains(&paper_dark), "{:?}", b.frame());
    let mut o = Options::default();
    o.set("theme", "terminal").unwrap();
    b.set_settings(&json_of(&o, None));
    let frame = b.frame();
    assert!(frame.contains("\x1b[0;1;30;42m") && !frame.contains(&paper_dark), "{frame:?}");
}
