//! C-PICK-MIGRATE (KEYS.md "Help", T250-T259; issue #806): `:help` in a floating window of its own, and the
//! built-in pickers drawn by the floating windows. Each test names its row.

use smithay::input::keyboard::Keysym;

use crate::config::{PICKER_MAX_ROWS, PICKER_ROW_H};
use crate::float::Look;
use crate::help::{parse, wrap, Doc, Para};
use crate::keys::*;
use crate::layout::Layout;
use crate::picker::overlay_rect;
use crate::protocol::Command;

use super::c_script_tests::{press, sent, shell, type_line};

const PAGE: &str = "https://a.test/";

/// (windows, buffers, focused).
fn floats(k: &Keys) -> (usize, usize, Option<u64>) {
    let f = k.floats.borrow();
    (f.window_count(), f.buffer_count(), f.focused())
}

fn ctrl(c: char) -> KeyInput {
    KeyInput::ch(c).ctrl()
}

/// What a page could see: a command to the host, or a key or scroll given to the page.
fn page_effects(k: &mut Keys) -> Vec<Effect> {
    std::mem::take(&mut k.effects)
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                Effect::Send(_)
                    | Effect::SendTo(..)
                    | Effect::KeyDown(_)
                    | Effect::KeyUp(_)
                    | Effect::KeyDownMods(..)
                    | Effect::Wheel(_)
                    | Effect::Quit
            )
        })
        .collect()
}

/// The help's rows as text.
fn help_rows(k: &Keys) -> Vec<String> {
    let (_, buf) = k.help_win.expect("the help is open");
    let f = k.floats.borrow();
    f.buf(buf)
        .unwrap()
        .lines
        .iter()
        .map(|l| l.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

// ---------- :help ----------

#[test]
fn t250_help_opens_a_focused_floating_window_over_the_page() {
    let mut k = shell("");
    k.effects.clear();
    type_line(&mut k, "help");
    let win = k.help_window().expect("a help window");
    assert_eq!(floats(&k), (1, 1, Some(win)), "one window, focused");
    assert_eq!(k.bar_view().mode, "FLOAT");
    assert_eq!(k.url, PAGE, "the page is not navigated");
    assert!(page_effects(&mut k).is_empty(), "nothing goes to the host or the page");
    let w = k.floats.borrow().win(win).unwrap().clone();
    assert!(w.focusable && w.border && w.dock.is_none());
    assert!(w.title.starts_with("help"), "{}", w.title);
    let rows = help_rows(&k);
    assert_eq!(rows[0], "web", "the page's heading first");
    assert!(rows.iter().any(|r| r == "Normal mode keys"), "{rows:?}");
    assert!(rows.iter().any(|r| r.starts_with("• ")), "list items");
    assert!(!rows.iter().any(|r| r.contains('<') && r.contains("</")), "no markup");
    // `:help` again: the same window gets the keyboard, no second one.
    press(&mut k, KeyInput::ch(':'));
    for c in "help".chars() {
        press(&mut k, KeyInput::ch(c));
    }
    press(&mut k, KeyInput::sym(Keysym::Delete));
    press(&mut k, KeyInput::sym(Keysym::Return));
    assert_eq!(floats(&k), (1, 1, Some(win)));
}

#[test]
fn t251_help_scrolls_with_the_pager_keys_and_the_page_gets_none() {
    let mut k = shell("");
    type_line(&mut k, "help");
    k.effects.clear();
    let rows = help_rows(&k).len();
    // Before a render the window's room is unknown: one row a page.
    let l = Layout::new(1000, 824);
    let win = k.help_window().unwrap();
    let room = {
        let mut f = k.floats.borrow_mut();
        f.view(&l, win).unwrap();
        f.win(win).unwrap().room
    };
    assert!(room > 5, "{room}");
    assert_eq!(k.help_top(), Some(0));
    press(&mut k, KeyInput::ch('j'));
    press(&mut k, KeyInput::sym(Keysym::Down));
    assert_eq!(k.help_top(), Some(2));
    press(&mut k, KeyInput::ch('k'));
    assert_eq!(k.help_top(), Some(1));
    press(&mut k, ctrl('d'));
    assert_eq!(k.help_top(), Some(1 + room / 2));
    press(&mut k, ctrl('u'));
    assert_eq!(k.help_top(), Some(1));
    press(&mut k, KeyInput::sym(Keysym::Page_Down));
    assert_eq!(k.help_top(), Some(1 + room));
    press(&mut k, KeyInput::ch('G'));
    assert_eq!(k.help_top(), Some(rows - room), "the last row at the bottom");
    press(&mut k, KeyInput::ch('j'));
    assert_eq!(k.help_top(), Some(rows - room), "not past it");
    press(&mut k, KeyInput::ch('g'));
    press(&mut k, KeyInput::ch('g'));
    assert_eq!(k.help_top(), Some(0), "gg");
    press(&mut k, KeyInput::ch('k'));
    assert_eq!(k.help_top(), Some(0), "not above the first row");
    // Keys that are not the pager's do nothing at all.
    for c in ['i', '/', 'x', 'd'] {
        press(&mut k, KeyInput::ch(c));
    }
    press(&mut k, KeyInput::sym(Keysym::Return));
    assert_eq!(k.vim_mode, VimMode::Normal);
    assert_eq!(k.key_mode, KeyMode::Normal, "`i` did not enter INPUT");
    assert!(k.help_window().is_some());
    assert!(page_effects(&mut k).is_empty(), "no key or scroll reached the page");
}

#[test]
fn t252_q_closes_the_help_and_web_does_not_quit() {
    let mut k = shell("");
    type_line(&mut k, "help");
    press(&mut k, KeyInput::ch('j'));
    k.effects.clear();
    type_line(&mut k, "q");
    assert_eq!(floats(&k), (0, 0, None), "the window and its buffer are gone");
    assert!(k.help_window().is_none());
    let fx = page_effects(&mut k);
    assert!(fx.is_empty(), "no back, no quit: {fx:?}");
    assert_eq!(k.url, PAGE);
    assert_eq!(k.bar_view().mode, "NORMAL");
    // `:quit` too, and then `:q` quits.
    type_line(&mut k, "help");
    type_line(&mut k, "quit");
    assert!(k.help_window().is_none());
    assert!(page_effects(&mut k).is_empty());
    type_line(&mut k, "q");
    assert_eq!(page_effects(&mut k), vec![Effect::Quit]);
}

#[test]
fn t253_esc_closes_the_help() {
    let mut k = shell("");
    type_line(&mut k, "help");
    k.effects.clear();
    press(&mut k, KeyInput::sym(Keysym::Escape));
    assert_eq!(floats(&k), (0, 0, None));
    assert!(page_effects(&mut k).is_empty(), "the Esc never reached the page");
    // The `:` line opened from the help: Esc there goes back to the help, not closing it.
    type_line(&mut k, "help");
    press(&mut k, KeyInput::ch(':'));
    assert_eq!(k.vim_mode, VimMode::Command);
    press(&mut k, KeyInput::sym(Keysym::Escape));
    assert_eq!(k.vim_mode, VimMode::Normal);
    assert!(k.help_window().is_some(), "Esc closed the line only");
    // A click outside closes it as any floating window without onOutsideClick (T206).
    let l = Layout::new(1000, 824);
    assert!(
        k.float_click(&l, (500.0, 400.0).into()),
        "a click on the help is kept from the page"
    );
    assert!(k.help_window().is_some());
    assert!(!k.float_click(&l, (5.0, 5.0).into()), "outside: the page gets it");
    assert!(k.help_window().is_none());
}

#[test]
fn t254_the_page_underneath_is_unchanged() {
    let mut k = shell("");
    k.effects.clear();
    let (url, mode) = (k.url.clone(), k.key_mode);
    type_line(&mut k, "help");
    for key in [KeyInput::ch('j'), ctrl('d'), KeyInput::ch('G'), KeyInput::sym(Keysym::Escape)] {
        press(&mut k, key);
    }
    assert!(sent(&mut k).is_empty(), "no command to the host (no open, no back, no scroll)");
    assert_eq!((k.url.clone(), k.key_mode, k.vim_mode), (url, mode, VimMode::Normal));
    // After it closed, NORMAL's keys are the page's again.
    press(&mut k, KeyInput::ch('j'));
    assert!(!page_effects(&mut k).is_empty(), "j reached the page");
    // Opened from INPUT: the help takes the keyboard (NORMAL underneath), and gives it back on close.
    k.effects.clear();
    k.set_key_mode(KeyMode::Input);
    k.run_command_line("help");
    k.float_sync();
    assert_eq!(k.key_mode, KeyMode::Normal);
    assert!(k.help_window().is_some());
}

#[test]
fn t255_the_wheel_over_the_help_scrolls_it_not_the_page() {
    let mut k = shell("");
    type_line(&mut k, "help");
    let l = Layout::new(1000, 824);
    {
        let win = k.help_window().unwrap();
        k.floats.borrow_mut().view(&l, win).unwrap();
    }
    assert!(k.help_wheel(&l, (500.0, 400.0).into(), 15.0), "one notch over the help");
    assert_eq!(k.help_top(), Some(3), "three rows a notch");
    assert!(k.help_wheel(&l, (500.0, 400.0).into(), -15.0));
    assert_eq!(k.help_top(), Some(0));
    assert!(!k.help_wheel(&l, (5.0, 5.0).into(), 15.0), "outside it: the page's");
    type_line(&mut k, "q");
    assert!(!k.help_wheel(&l, (500.0, 400.0).into(), 15.0), "closed: the page's");
}

#[test]
fn t256_the_help_document_and_its_wrapping() {
    let html = "<!-- note --><html><head><title>x</title><style>p{}</style></head><body>\
        <h1>web</h1><p>Press <code>j</code> &amp; <b>k</b>\n   to   scroll.</p>\
        <ul><li>one</li><li>two &lt;3</li></ul>\
        <table><tr><th>Key</th><th>Effect</th></tr><tr><td><code>gg</code></td><td>Top</td></tr></table></body></html>";
    let paras = parse(html);
    let text: Vec<String> = paras.iter().map(|p| p.spans.iter().map(|s| s.text.as_str()).collect()).collect();
    assert_eq!(
        text,
        vec![
            "web",
            "",
            "Press j & k to scroll.",
            "",
            "• one",
            "• two <3",
            "",
            "Key   Effect",
            "gg   Top"
        ]
    );
    assert_eq!(paras[2].spans[1].fg, Some(crate::config::HELP_CODE_FG), "code is coloured");
    assert_eq!(paras[4].indent, 2, "a list item's rows hang");
    // Wrapping, one unit a character: breaks at spaces, continuation rows indented, spaces at the break gone.
    let p = Para {
        spans: crate::float::plain("aaa bbb ccc dddd"),
        indent: 2,
    };
    let rows: Vec<String> = wrap(&p, 8.0, &mut |t: &str| t.chars().count() as f32)
        .iter()
        .map(|l| l.iter().map(|s| s.text.as_str()).collect())
        .collect();
    assert_eq!(rows, vec!["aaa bbb", "  ccc", "  dddd"]);
    // A word wider than the window has a row of its own; no width: not wrapped.
    let long = Para {
        spans: crate::float::plain("abcdefghij x"),
        indent: 0,
    };
    assert_eq!(wrap(&long, 4.0, &mut |t: &str| t.chars().count() as f32).len(), 2);
    assert_eq!(wrap(&long, 0.0, &mut |_| 1.0).len(), 1);
    // Re-wrapping keeps the first paragraph shown at the top.
    let mut k = shell("");
    type_line(&mut k, "help");
    let (win, buf) = k.help_win.unwrap();
    let measure = |t: &str| t.chars().count() as f32;
    k.floats.borrow_mut().reflow(buf, 40.0, (1, 1), &mut |t| measure(t));
    let narrow = help_rows(&k).len();
    for _ in 0..30 {
        press(&mut k, KeyInput::ch('j'));
    }
    let top_text = help_rows(&k)[k.help_top().unwrap()].clone();
    k.floats.borrow_mut().reflow(buf, 400.0, (2, 1), &mut |t| measure(t));
    assert!(help_rows(&k).len() < narrow, "wider: fewer rows");
    let doc: Doc = k.floats.borrow().buf(buf).unwrap().doc.clone().unwrap();
    let top = k.help_top().unwrap();
    let first = doc.line_para[top];
    assert!(top == 0 || doc.line_para[top - 1] < first, "the top row starts a paragraph");
    assert!(
        doc.paras[first]
            .spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
            .contains(top_text.trim())
            || top_text.trim().is_empty(),
        "{top_text:?} is in the paragraph shown first"
    );
    let _ = win;
}

// ---------- the pickers on the floating windows ----------

#[test]
fn t257_the_picker_is_a_docked_floating_window_above_the_bar() {
    let mut k = shell("");
    let l = Layout::new(1000, 824);
    assert_eq!(k.pick_float_sync(&l), None, "no picker: no window");
    type_line(&mut k, "ls");
    assert_eq!(k.vim_mode, VimMode::Pick);
    let win = k.pick_float_sync(&l).expect("the picker's window");
    let (_, buf) = k.pick_win.unwrap();
    {
        let f = k.floats.borrow();
        let w = f.win(win).unwrap();
        assert_eq!(w.dock, Some(2), "the header plus its one row");
        assert!(!w.focusable && !w.border && w.z == i32::MAX && !w.script);
        assert_eq!(f.focused(), None, "it never takes the keyboard: the keys are PICK's");
        assert_eq!(f.rect(&l, win), overlay_rect(&l, 1), "where C-PICK drew its list");
        let b = f.buf(buf).unwrap();
        let Look::Picker { head } = &b.look else { panic!("{:?}", b.look) };
        let head: Vec<&str> = head.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(head, vec!["PICK", "buffers", "1/1"]);
        assert_eq!(b.lines.len(), 1);
        assert_eq!(b.selected, Some(0));
    }
    assert_eq!(k.float_log(), "", "the bar's log names it as `pick`, not among the floats");
    assert!(k.pick_log().starts_with(" pick buffers [1/1 of 1]"), "{}", k.pick_log());
    // Its rectangle is what a click is tested against (T66).
    let r = k.pick_rect(&l).unwrap();
    assert_eq!(r.loc.y + r.size.h, l.bar().unwrap().loc.y, "right above the bar");
    // Esc: the picker closes, and with it its window and buffer.
    press(&mut k, KeyInput::sym(Keysym::Escape));
    assert_eq!(k.pick_float_sync(&l), None);
    assert_eq!(floats(&k), (0, 0, None));
    assert!(k.pick_win.is_none());
}

/// A history file of `n` pages in a fresh directory.
struct Dir(std::path::PathBuf);

impl Dir {
    fn with_pages(tag: &str, n: usize) -> Dir {
        let d = std::env::temp_dir().join(format!("web-c-pick-migrate-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let text: String = (0..n).map(|i| format!("{}\thttps://p{i}.test/\tPage {i}\n", 1000 + i)).collect();
        std::fs::write(d.join("history"), text).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn t258_the_picker_window_follows_the_filter_selection_and_scroll() {
    let d = Dir::with_pages("follow", 30);
    let mut k = Keys::new(Some(d.0.clone()), String::new(), None);
    let l = Layout::new(1000, 824);
    type_line(&mut k, "historySearch");
    k.pick_float_sync(&l);
    let (win, buf) = k.pick_win.unwrap();
    let rows = |k: &Keys| -> (Vec<String>, Option<usize>, Option<usize>) {
        let f = k.floats.borrow();
        let b = f.buf(buf).unwrap();
        let labels = b.lines.iter().map(|l| l[0].text.clone()).collect();
        (labels, b.selected, f.win(win).unwrap().dock)
    };
    let (labels, sel, dock) = rows(&k);
    assert_eq!(labels.len(), PICKER_MAX_ROWS, "at most PICKER_MAX_ROWS rows are in the buffer");
    assert_eq!((sel, dock), (Some(0), Some(PICKER_MAX_ROWS + 1)));
    // Ctrl-n past the last row shown scrolls: the buffer holds the rows shown, the selection at the bottom.
    for _ in 0..PICKER_MAX_ROWS {
        press(&mut k, ctrl('n'));
    }
    k.pick_float_sync(&l);
    let (labels2, sel, _) = rows(&k);
    assert_eq!(sel, Some(PICKER_MAX_ROWS - 1));
    assert_eq!(labels2[0], labels[1], "scrolled by one");
    // The details are the URLs, dimmed by the picker's look (span 1).
    assert!(k.floats.borrow().buf(buf).unwrap().lines[0][1].text.starts_with("https://p"));
    // A filter: fewer rows, a shorter window, the best match selected.
    for c in "Page 7".chars() {
        press(&mut k, if c == ' ' { KeyInput::sym(Keysym::space) } else { KeyInput::ch(c) });
    }
    k.pick_float_sync(&l);
    let (labels3, sel, dock) = rows(&k);
    assert_eq!(labels3[0], "Page 7");
    assert_eq!(sel, Some(0));
    assert_eq!(dock, Some(labels3.len() + 1));
    let r = k.floats.borrow().rect(&l, win).unwrap();
    assert_eq!(r.size.h, (labels3.len() as i32 + 1) * PICKER_ROW_H);
    // A short page: fewer rows than PICKER_MAX_ROWS, as C-PICK's `room`.
    press(&mut k, ctrl('u'));
    let short = Layout::new(400, 24 + 5 * PICKER_ROW_H + 3);
    k.pick_float_sync(&short);
    assert_eq!(rows(&k).0.len(), 4);
    // Enter runs the row: the picker and its window go.
    press(&mut k, KeyInput::sym(Keysym::Return));
    assert!(sent(&mut k).iter().any(|c| matches!(c, Command::Open { .. })));
    assert_eq!(k.pick_float_sync(&l), None);
    assert_eq!(floats(&k), (0, 0, None));
}

#[test]
fn t259_the_pickers_window_is_the_shells_own() {
    // A script window is focused; `:ls` from its `:` line opens the picker over it, which takes the keys.
    let mut k = shell(
        r#"
        const b = web.buffers.create();
        web.command("Open", () => web.win.open(b, { zIndex: 1000000 }));
        web.command("Steal", (a) => { try { web.win.open({ id: Number(a[0]) }); web.cmd("echo opened"); } catch (e) { web.cmd("echo " + e.message); } });
        "#,
    );
    let l = Layout::new(1000, 824);
    type_line(&mut k, "Open");
    let script_win = k.floats.borrow().focused().unwrap();
    type_line(&mut k, "ls");
    assert_eq!(k.vim_mode, VimMode::Pick);
    let win = k.pick_float_sync(&l).unwrap();
    let order = k.floats.borrow().stacking();
    assert_eq!(order.last(), Some(&win), "the picker is on top of every script window");
    assert_eq!(
        k.floats.borrow().focused(),
        Some(script_win),
        "the script window keeps its focus underneath"
    );
    press(&mut k, ctrl('n'));
    assert_eq!(k.vim_mode, VimMode::Pick, "keys go to the picker");
    press(&mut k, KeyInput::sym(Keysym::Escape));
    k.pick_float_sync(&l);
    assert_eq!(k.floats.borrow().focused(), Some(script_win), "back to the script window");
    assert_eq!(k.floats.borrow().stacking(), vec![script_win], "the picker's window went with it");
    // A script cannot show the shell's own buffers (`:help`'s here).
    type_line(&mut k, "help");
    let (help, help_buf) = k.help_win.unwrap();
    type_line(&mut k, &format!("Steal {help_buf}"));
    assert!(k.message.contains("is closed"), "{}", k.message);
    assert_eq!(k.floats.borrow().window_count(), 2);
    // `:source` keeps the shell's windows (`:help`) and removes the script's.
    k.floats.borrow_mut().close_script_owned();
    assert_eq!(k.floats.borrow().stacking(), vec![help]);
}
