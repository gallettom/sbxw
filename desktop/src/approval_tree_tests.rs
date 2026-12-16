//! The approval dialogs' element trees, held against a snapshot taken
//! before their styling moved onto the theme's tokens: the same elements,
//! in the same nesting, with the same keys, roles, names, texts, Tab stops
//! and pressable controls. Only sizes, spacing and corners may differ.
//!
//! `SBXW_WRITE_APPROVAL_TREE=1` writes the snapshot again (only on purpose:
//! a change to what the dialogs show is an approval-path change).

use crate::approval::{self, ConfirmAnswers, ConfirmState, CopyOffer, DialogState, ProposalAnswers};
use crate::feat::{Call, Confirm, Grant, Preview, Secret};
use rune::{Cx, El, TextEdit};
use serde_json::{json, Value as J};

#[derive(Default)]
struct S {
    which: usize,
    proposal: J,
    confirm: Option<Confirm>,
    reason: Option<TextEdit>,
    secrets: Vec<TextEdit>,
    acked: bool,
    offer: Option<CopyOffer>,
    /// Confirm and Cancel presses (the selection steps count them).
    answered: (u32, u32),
}

impl ProposalAnswers for S {
    fn approve_click(&mut self) {}
    fn refuse_click(&mut self) {}
    fn toggle_ack(&mut self) {}
    fn close_dialog(&mut self) {}
    fn next_dialog(&mut self) {}
    fn reason_edit(&mut self) -> &mut TextEdit {
        self.reason.get_or_insert_with(|| TextEdit::new(String::new()))
    }
}

impl ConfirmAnswers for S {
    fn confirm_click(&mut self) {
        self.answered.0 += 1;
    }
    fn cancel_click(&mut self) {
        self.answered.1 += 1;
    }
    fn toggle_confirm_ack(&mut self) {}
    fn toggle_confirm_dont_ask(&mut self) {}
    fn secret_edit(&mut self, i: usize) -> &mut TextEdit {
        &mut self.secrets[i]
    }
}

fn view(s: &S, _cx: &mut Cx<S>) -> El {
    let empty = TextEdit::new(String::new());
    match s.which {
        0 | 1 => approval::proposal_view::<S>(&DialogState {
            proposal: &s.proposal,
            waiting: s.which,
            acked: s.acked,
            error: (s.which == 1).then_some("Changed since it was proposed"),
            busy: false,
            reason: s.reason.as_ref().unwrap_or(&empty),
            left: 64.0,
            top: 48.0,
            right: 16.0,
            max_h: 700.0,
        }),
        2 | 3 => approval::confirm_view::<S>(&ConfirmState {
            confirm: s.confirm.as_ref(),
            title: "Allow the network",
            loading: false,
            error: (s.which == 3).then_some("The daemon answered 409"),
            busy: s.which == 3,
            acked: s.acked,
            dont_ask: false,
            secrets: &s.secrets,
            left: 64.0,
            top: 48.0,
            right: 16.0,
            max_h: 700.0,
        }),
        _ => approval::copy_offer_view::<S>(s.offer.as_ref().unwrap(), |_: &mut S, _| {}, |_: &mut S| {}),
    }
}

fn proposal(fixture: &str) -> J {
    let path = format!("{}/fixtures/jarvis/{fixture}.json", env!("CARGO_MANIFEST_DIR"));
    let v: J = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["daemon"]["jarvis_proposals"][0].clone()
}

fn confirm() -> Confirm {
    let mut c = Confirm::new("Allow api.github.com", Call::post("/api/network/allow", json!({ "host": "api.github.com" }), "allow api.github.com"))
        .line("web-app may reach api.github.com:443")
        .line("Until you remove it");
    c.preview = Some(Preview { text: "+allow api.github.com\n-deny *".into(), diff: true });
    c.ack = Some("I read what this allows".into());
    c.dont_ask = Some("Do not ask again for files I drop".into());
    c.secrets = vec![Secret { label: "API key".into(), placeholder: "sk-...".into(), field: "secrets.API_KEY".into(), multiline: false, optional: true }];
    c.grants = vec![Grant { field: "hosts".into(), lines: Some(vec!["api.github.com".into(), "uploads.github.com".into()]) }];
    c.danger = true;
    c
}

/// Each dialog's elements, one line each: nesting depth, key, role, name,
/// text, whether it is a Tab stop. No geometry, colour or size.
fn tree(s: S) -> String {
    let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(0.5);
    let els = rt.elements();
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = els[i].parent {
            d += 1;
            i = p;
        }
        d
    };
    let mut out = String::new();
    for (i, e) in els.iter().enumerate() {
        if e.exiting {
            continue;
        }
        let text = e.text.as_deref().unwrap_or("").replace('\n', "\\n");
        out.push_str(&format!("{} {} [{}] label={:?} text={:?} tab={}\n", "  ".repeat(depth(i)), e.key.as_deref().unwrap_or("-"), e.role, e.label.as_deref().unwrap_or(""), text, e.focusable));
    }
    out
}

#[test]
fn the_approval_dialogs_keep_their_elements() {
    let cases: Vec<(&str, S)> = vec![
        ("proposal, high risk", S { which: 0, proposal: proposal("proposal-high"), ..S::default() }),
        ("proposal, low risk, refused once", S { which: 1, proposal: proposal("proposal-low"), acked: true, ..S::default() }),
        ("confirm", S { which: 2, confirm: Some(confirm()), secrets: vec![TextEdit::new(String::new())], ..S::default() }),
        ("confirm, busy with an error", S { which: 3, confirm: Some(confirm()), secrets: vec![TextEdit::new(String::new())], acked: true, ..S::default() }),
        ("copy offer", S { which: 4, offer: Some(CopyOffer::new("web-app", "secret text\nline two".into(), std::time::Instant::now())), ..S::default() }),
    ];
    let mut got = String::new();
    for (name, s) in cases {
        got.push_str(&format!("== {name}\n{}", tree(s)));
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/approval/trees.txt");
    if std::env::var("SBXW_WRITE_APPROVAL_TREE").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
    }
    a_typed_secret_is_never_selected_nor_copied();
    the_dialogs_text_selects_and_copies_and_every_control_works_as_before();
    let want = std::fs::read_to_string(&path).expect("the snapshot (SBXW_WRITE_APPROVAL_TREE=1 writes it)");
    if got != want {
        let first = got.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(got.lines().count().min(want.lines().count()));
        panic!("the approval dialogs' elements changed at line {}:\n got: {:?}\nwant: {:?}", first + 1, got.lines().nth(first), want.lines().nth(first));
    }
    // A warning line (`Confirm::warn_line`) is drawn in amber, its colour
    // only: every other line keeps its own, and the dialog's elements are
    // those of the same line added plain.
    let with = |c: Confirm| S { which: 2, confirm: Some(c), secrets: vec![TextEdit::new(String::new())], ..S::default() };
    let inks = |c: Confirm| {
        let mut rt = rune::Runtime::new(with(c), view, (1280.0, 800.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(0.5);
        rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("cf-line-"))).map(|e| e.text_color).collect::<Vec<_>>()
    };
    let (bright, amber) = (Some(crate::theme::c("text-bright")), Some(crate::theme::c("amber")));
    assert_ne!(bright, amber);
    assert_eq!(inks(confirm()), [bright, bright], "no warning line: every line as before");
    assert_eq!(inks(confirm().warn_line("2 remarks sent, not answered yet")), [bright, bright, amber], "the warning line alone is amber");
    assert_eq!(inks(confirm().warn_line("first").line("then plain")), [bright, bright, amber, bright], "a line after it is plain");
    assert_eq!(tree(with(confirm().warn_line("2 remarks sent, not answered yet"))), tree(with(confirm().line("2 remarks sent, not answered yet"))), "a warning line changes no element");
}

/// A secret typed in a Confirm's secret field: a drag over the whole dialog,
/// a click in the field then Cmd+A and Cmd+C, and a double click on it never
/// select it nor put it on the clipboard.
fn a_typed_secret_is_never_selected_nor_copied() {
    use rune::{Key, KeyEvent};
    let s = S { which: 2, confirm: Some(confirm()), secrets: vec![TextEdit::new("sk-TOPSECRET".to_string())], ..S::default() };
    let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 1.0));
    let clip = rune::clipboard::memory();
    rt.use_clipboard(&clip);
    rt.frame(0.0);
    rt.frame(0.5);
    let leaked = |rt: &rune::Runtime<S>| {
        let sel = rt.selected_text().unwrap_or_default();
        let copied = clip.text().map(|t| t.to_string()).unwrap_or_default();
        (sel.contains("TOPSECRET") || copied.contains("TOPSECRET")).then(|| format!("selected {sel:?}, copied {copied:?}"))
    };
    let cmd = |rt: &mut rune::Runtime<S>, c: char| {
        rt.key(KeyEvent { key: Key::Command(c), mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
    };
    let els = rt.elements();
    let field = els.iter().find(|e| e.text.is_none() && e.caret.is_some() || e.role == "textbox").map(|e| e.rect).expect("the secret field");
    let whole = els.iter().filter(|e| !e.exiting && e.rect[2] > 0.0).fold([f32::MAX, f32::MAX, 0.0f32, 0.0f32], |m, e| [m[0].min(e.rect[0]), m[1].min(e.rect[1]), m[2].max(e.rect[0] + e.rect[2]), m[3].max(e.rect[1] + e.rect[3])]);
    // A drag over the whole dialog, then Cmd+C.
    rt.pointer_move(whole[0] + 1.0, whole[1] + 1.0);
    rt.pointer_down(whole[0] + 1.0, whole[1] + 1.0);
    for k in 1..=8 {
        let f = k as f32 / 8.0;
        rt.pointer_move(whole[0] + (whole[2] - whole[0]) * f, whole[1] + (whole[3] - whole[1]) * f);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(whole[2] - 1.0, whole[3] - 1.0);
    rt.frame(1.0 / 60.0);
    cmd(&mut rt, 'c');
    assert_eq!(leaked(&rt), None, "a drag over the dialog");
    // In the field: a double click, Cmd+A, Cmd+C.
    let (x, y) = (field[0] + 8.0, field[1] + field[3] * 0.5);
    for _ in 0..2 {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    rt.frame(1.0 / 60.0);
    cmd(&mut rt, 'a');
    cmd(&mut rt, 'c');
    assert_eq!(leaked(&rt), None, "the field's own selection");
}

/// The Confirm's and the proposal's read-only texts select and copy as
/// drawn, one selection across the dialog's body; a click on a line answers
/// nothing; the keyboard is where it was when the dialog opens; the Tab
/// stops (the snapshot's `tab=`) are walked the same with a selection
/// present; the controls are not selectable.
fn the_dialogs_text_selects_and_copies_and_every_control_works_as_before() {
    use rune::{Key, KeyEvent};
    let open = || {
        let s = S { which: 2, confirm: Some(confirm()), secrets: vec![TextEdit::new("sk-TOPSECRET".to_string())], acked: true, ..S::default() };
        let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(0.5);
        rt
    };
    let rect = |rt: &rune::Runtime<S>, k: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting).map(|e| e.rect).unwrap_or_else(|| panic!("{k}"));
    let ibeam = |rt: &mut rune::Runtime<S>, k: &str| {
        let r = rect(rt, k);
        rt.pointer_move(r[0] + 3.0, r[1] + r[3] * 0.5);
        rt.frame(0.0);
        rt.cursor() == rune::Cursor::Text
    };
    let key = |rt: &mut rune::Runtime<S>, k: Key, cmd: bool| {
        rt.key(KeyEvent { key: k, mods: rune::Mods { cmd, ..Default::default() } });
        rt.frame(1.0 / 60.0);
    };
    let focused = |rt: &rune::Runtime<S>| rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
    let stops = |rt: &mut rune::Runtime<S>| {
        (0..8).map(|_| {
            rt.key(KeyEvent { key: Key::Tab, mods: rune::Mods::default() });
            rt.frame(1.0 / 60.0);
            rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key).unwrap_or_default()
        }).collect::<Vec<_>>()
    };
    // The Tab stops of a fresh dialog.
    let mut rt = open();
    let first = focused(&rt);
    let want = stops(&mut rt);
    assert!(want.iter().all(|k| !k.starts_with("cf-line") && k != "cf-title"), "{want:?}");
    let mut rt = open();
    assert_eq!(focused(&rt), first, "the same control has the keyboard when it opens");
    let clip = rune::clipboard::memory();
    rt.use_clipboard(&clip);
    for k in ["cf-title", "cf-line-0", "cf-line-1", "cf-grant-0"] {
        assert!(ibeam(&mut rt, k), "{k}: selectable");
    }
    for k in ["cf-confirm", "cf-cancel", "cf-close", "cf-ack"] {
        assert!(!ibeam(&mut rt, k), "{k}: a control, not selectable text");
    }
    // A click on a line answers nothing.
    let l0 = rect(&rt, "cf-line-0");
    rt.pointer_move(l0[0] + 3.0, l0[1] + l0[3] * 0.5);
    rt.pointer_down(l0[0] + 3.0, l0[1] + l0[3] * 0.5);
    rt.pointer_up(l0[0] + 3.0, l0[1] + l0[3] * 0.5);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.answered, (0, 0), "a click on a line");
    // A drag from the first line into the second: one selection; Cmd+C copies the lines as drawn.
    let l1 = rect(&rt, "cf-line-1");
    rt.pointer_down(l0[0] + 1.0, l0[1] + l0[3] * 0.5);
    for k in 1..=8 {
        let f = k as f32 / 8.0;
        rt.pointer_move(l0[0] + 1.0 + (l1[2] - 2.0) * f, l0[1] + l0[3] * 0.5 + (l1[1] - l0[1]) * f);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(l1[0] + l1[2] - 1.0, l1[1] + l1[3] * 0.5);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.answered, (0, 0), "a drag answers nothing");
    key(&mut rt, Key::Command('c'), true);
    assert_eq!(clip.text().map(|t| t.to_string()).as_deref(), Some("web-app may reach api.github.com:443\nUntil you remove it"));
    // With the selection present: the same Tab stops (Enter and Escape: the sidebar's Confirm test, in the app).
    assert!(rt.selected_text().is_some());
    let got = stops(&mut rt);
    assert_eq!(got, want, "the Tab stops with a selection present");
    // The proposal: its summary and change titles select; its buttons and badges do not.
    let s = S { which: 0, proposal: proposal("proposal-high"), ..S::default() };
    let mut rt = rune::Runtime::new(s, view, (1280.0, 800.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(0.5);
    assert!(ibeam(&mut rt, "jv-summary"), "the proposal's summary");
    for k in ["jv-approve", "jv-refuse", "jv-close", "jv-ack"] {
        if rt.find(k).is_some() {
            assert!(!ibeam(&mut rt, k), "{k}: a control");
        }
    }
}
