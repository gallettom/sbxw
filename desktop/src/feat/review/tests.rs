//! The Review overlay (`screens/review.luau`, T-57 slice 2): the model (a
//! selection as a side, lines and a quote; a hunk as groups; a remark's
//! state and place), every action's call (method, path, body), and the
//! screen drawn from each fixture of `fixtures/review/`. The fixtures hold
//! the daemon's answers; the feature's stand-in serves them, so a test
//! plays the person's actions against the routes' answers.

use super::*;
use crate::feat::{Method, Standin};
use crate::luau::{Limits, LuauHost, Node};
use crate::test_support::{asked_checked, find_by_key, find_by_key_of, walk};

const PLAN: &str = "p-4c1d9e0a7b23";
const P: &str = "/api/sandboxes/web-app/plans/p-4c1d9e0a7b23/review/ci";
const ERRORS: &str = "src/checkout/errors.ts";

fn fixture(name: &str) -> J {
    let src = match name {
        "chapters" => include_str!("../../../fixtures/review/chapters.json"),
        "files" => include_str!("../../../fixtures/review/files.json"),
        "remarks" => include_str!("../../../fixtures/review/remarks.json"),
        "outdated" => include_str!("../../../fixtures/review/outdated.json"),
        "too-large" => include_str!("../../../fixtures/review/too-large.json"),
        "binary" => include_str!("../../../fixtures/review/binary.json"),
        "moved" => include_str!("../../../fixtures/review/moved.json"),
        "unavailable" => include_str!("../../../fixtures/review/unavailable.json"),
        "empty" => include_str!("../../../fixtures/review/empty.json"),
        other => panic!("no fixture {other}"),
    };
    serde_json::from_str::<J>(src).unwrap()["daemon"].clone()
}

/// A review played against a fixture: the person's intents in, the
/// stand-in's answers fed back as the daemon's, every call kept.
struct Run {
    daemon: J,
    st: State,
    ui: J,
    /// Every call sent, in order: method, path, body.
    sent: Vec<(Method, String, J)>,
    /// The confirmation showing, not answered yet.
    confirm: Option<Confirm>,
    notices: Vec<(String, bool)>,
    focus: Vec<String>,
    /// A call whose path ends so is refused with these words (400).
    refuse: Option<(String, String)>,
    shown: bool,
}

impl Run {
    fn new(name: &str) -> Run {
        Run { daemon: fixture(name), st: State::default(), ui: J::Null, sent: vec![], confirm: None, notices: vec![], focus: vec![], refuse: None, shown: true }
    }

    /// The fixture, with its review of the CI branch open.
    fn open(name: &str) -> Run {
        let mut r = Run::new(name);
        r.go("review_open", json!({ "sandbox": "web-app", "plan": PLAN, "source": "ci" })).unwrap();
        r
    }

    fn data(&self) -> J {
        json!({
            "sandboxes": self.daemon["sandboxes"], "plans": self.daemon["plans"],
            "app": { "overlay": if self.shown { json!({ "screen": SCREEN, "w": 1440, "h": 900 }) } else { J::Null } },
            UI: self.ui,
        })
    }

    fn go(&mut self, name: &'static str, args: J) -> Result<(), String> {
        let d = self.data();
        let out = self.st.act(&Ctx { data: &d }, &asked_checked(name, args))?;
        self.settle(out);
        Ok(())
    }

    fn event(&mut self, name: &str, data: J) {
        let d = self.data();
        let out = self.st.on_event(&Ctx { data: &d }, name, &data);
        self.settle(out);
    }

    /// The person's Confirm on the dialog showing.
    fn confirm(&mut self) {
        let c = self.confirm.take().expect("a confirmation showing");
        self.settle(vec![Action::Call(c.call)]);
    }

    fn settle(&mut self, mut acts: Vec<Action>) {
        while !acts.is_empty() {
            let mut next = vec![];
            for a in acts {
                match a {
                    Action::Call(c) => {
                        self.sent.push((c.method, c.path.clone(), c.body.clone()));
                        let method = if c.method == Method::Get { "GET" } else { "POST" };
                        let refused = self.refuse.as_ref().filter(|(end, _)| c.path.ends_with(end.as_str())).map(|(_, w)| w.clone());
                        let answer = match refused {
                            Some(w) => (400, json!({ "ok": false, "error": w })),
                            None => standin::standin(&mut Standin { data: &mut self.daemon, publish: &mut |_, _| {} }, method, &c.path, &c.body).expect("a review route"),
                        };
                        let d = self.data();
                        next.extend(self.st.on_answer(&Ctx { data: &d }, &c, Ok(answer)));
                    }
                    Action::Set { key, value } if key == UI => self.ui = value,
                    Action::Confirm(c) => self.confirm = Some(*c),
                    Action::Notice { text, error, .. } => self.notices.push((text, error)),
                    Action::Focus(k) => self.focus.push(k),
                    Action::OpenPanel(s) => assert_eq!(s, SCREEN),
                    other => panic!("an action the overlay does not use: {other:?}"),
                }
            }
            acts = next;
        }
    }

    /// The calls sent since `from`, as `METHOD path`.
    fn lines(&self, from: usize) -> Vec<String> {
        self.sent[from..].iter().map(|(m, p, _)| format!("{} {p}", if *m == Method::Get { "GET" } else { "POST" })).collect()
    }

    fn last(&self) -> &(Method, String, J) {
        self.sent.last().expect("a call")
    }

    fn hunks(&self) -> Vec<J> {
        self.daemon["review"][format!("web-app/{PLAN}/ci")]["patches"][self.ui["file"]["path"].as_str().unwrap()]["hunks"].as_array().cloned().unwrap()
    }

    /// The selection of lines `a..=b` (indexes in hunk `h`), whole, as the
    /// screen's `pick` hands it on: the first and last text drawn that
    /// holds them, and the bytes in each.
    fn select(&self, h: usize, a: usize, b: usize) -> J {
        let groups = self.ui["file"]["hunks"][h]["groups"].as_array().unwrap();
        let of = |i: usize| groups.iter().find(|g| (g["first"].as_u64().unwrap() as usize..=model::last_line(g)).contains(&i)).unwrap();
        let before = |g: &J, i: usize| g["code"].as_array().unwrap().iter().take(i - g["first"].as_u64().unwrap() as usize).map(|l| l.as_str().unwrap().len() + 1).sum::<usize>();
        let (ga, gb) = (of(a), of(b));
        let len_b = gb["code"][b - gb["first"].as_u64().unwrap() as usize].as_str().unwrap().len();
        json!({ "key": ga["key"], "from": before(ga, a), "end_key": gb["key"], "to": before(gb, b) + len_b })
    }

    fn remark_on(&mut self, kind: &str, h: usize, a: usize, b: usize, text: &str) {
        let mut args = self.select(h, a, b);
        args["kind"] = kind.into();
        self.go("review_remark", args).unwrap();
        self.go("review_remark_save", json!({ "text": text })).unwrap();
    }

    /// The card of remark `id` among the open file's (under lines, hunks,
    /// the file, or apart).
    fn file_card(&self, id: &str) -> (String, J) {
        let f = &self.ui["file"];
        let mut all: Vec<(String, J)> = vec![];
        for c in f["cards"].as_array().into_iter().flatten() {
            all.push(("file".into(), c.clone()));
        }
        for c in f["apart"].as_array().into_iter().flatten() {
            all.push(("apart".into(), c.clone()));
        }
        for h in f["hunks"].as_array().into_iter().flatten() {
            for c in h["cards"].as_array().into_iter().flatten() {
                all.push((format!("hunk {}", h["i"]), c.clone()));
            }
            for g in h["groups"].as_array().into_iter().flatten() {
                for c in g["cards"].as_array().into_iter().flatten() {
                    all.push((format!("line {}/{}", h["i"], model::last_line(g)), c.clone()));
                }
            }
        }
        all.into_iter().find(|(_, c)| c["id"] == id).unwrap_or_else(|| panic!("no card {id} in the file"))
    }
}

fn errors_hunks() -> Vec<J> {
    fixture("files")["review"][format!("web-app/{PLAN}/ci")]["patches"][ERRORS]["hunks"].as_array().cloned().unwrap()
}

/// Bytes of the lines `first..i` of a hunk as drawn in one text, each with
/// its new line.
fn offset(hunk: &J, first: usize, i: usize) -> usize {
    hunk["lines"].as_array().unwrap()[first..i].iter().map(|l| model::shown(l["text"].as_str().unwrap()).len() + 1).sum()
}

fn line_len(hunk: &J, i: usize) -> usize {
    model::shown(hunk["lines"][i]["text"].as_str().unwrap()).len()
}

#[test]
fn a_selection_is_a_side_its_lines_and_their_exact_text() {
    let hunks = errors_hunks();
    let (h0, h1) = (&hunks[0], &hunks[1]);
    // Hunk 0: 0-1 context (new 12-13), 2-3 removed (old 14-15), 4-7 added
    // (new 14-17), 8-9 context. One added line, whole: the new side.
    let a = model::anchor(&hunks, "rv-l-0-4", offset(h0, 4, 5), "rv-l-0-4", offset(h0, 4, 5) + line_len(h0, 5)).unwrap();
    assert_eq!((a.side, a.from, a.to, a.hunk, a.first, a.after, a.dropped), ("new", 15, 15, 0, 5, 5, 0));
    assert_eq!(a.quote, "      return 'Your card was declined. Try another card, or contact your bank.';");
    assert_eq!(a.header, h0["header"].as_str().unwrap());
    // Removed lines alone: the old side, their old numbers.
    let a = model::anchor(&hunks, "rv-l-0-2", 0, "rv-l-0-2", offset(h0, 2, 3) + line_len(h0, 3)).unwrap();
    assert_eq!((a.side, a.from, a.to), ("old", 14, 15));
    assert_eq!(a.quote.lines().count(), 2, "one quoted line per line of the range");
    // Context alone: the new side.
    let a = model::anchor(&hunks, "rv-l-0-0", 3, "rv-l-0-0", offset(h0, 0, 1) + 4).unwrap();
    assert_eq!((a.side, a.from, a.to), ("new", 12, 13));
    // From inside a removed line to inside an added one, across two texts:
    // anchored on the new side, the removed lines left out and counted.
    let a = model::anchor(&hunks, "rv-l-0-2", 5, "rv-l-0-4", offset(h0, 4, 6) + 2).unwrap();
    assert_eq!((a.side, a.from, a.to, a.dropped, a.first, a.after), ("new", 14, 16, 2, 4, 6));
    assert_eq!(model::lines_label(a.side, a.from, a.to), "lines 14-16");
    // A selection that starts at the very end of a line starts on the next.
    let a = model::anchor(&hunks, "rv-l-0-4", line_len(h0, 4), "rv-l-0-4", offset(h0, 4, 5) + 3).unwrap();
    assert_eq!((a.from, a.to), (15, 15), "nothing of line 14 was selected");
    // Hunk 1: 9 added (new 51), 10 removed (old 46), 11 context (47/52).
    // A removed line and the context after it: the old side, two lines.
    let a = model::anchor(&hunks, "rv-l-1-10", 0, "rv-l-1-11", line_len(h1, 11)).unwrap();
    assert_eq!((a.side, a.from, a.to), ("old", 46, 47));
    assert_eq!(model::lines_label(a.side, a.from, a.to), "lines 46-47, old side");
    assert_eq!(a.quote, "  return { code: error.code };\n}");
    // A line with a tab: drawn with spaces, quoted as the patch has it.
    assert_eq!(model::shown("\treturn 1;\u{1b}[0m"), "    return 1;\u{241b}[0m", "a tab to the next stop, a control character as its picture");
    let a = model::anchor(&hunks, "rv-l-1-2", offset(h1, 2, 5), "rv-l-1-2", offset(h1, 2, 5) + line_len(h1, 5)).unwrap();
    assert_eq!((a.from, a.to), (47, 47));
    assert!(a.quote.starts_with("\treturn error.status"), "the exact text, its tab kept: {:?}", a.quote);
    // Refused in words: two hunks, nothing selected, a text that is not the diff's.
    let e = model::anchor(&hunks, "rv-l-0-8", 0, "rv-l-1-0", 5).unwrap_err();
    assert!(e.contains("one hunk"), "{e}");
    assert!(model::anchor(&hunks, "rv-l-0-4", 7, "rv-l-0-4", 7).is_err(), "an empty selection");
    assert!(model::anchor(&hunks, "rv-card-r1", 0, "rv-card-r1", 5).is_err(), "a card's text is not a line of the diff");
    assert!(model::anchor(&hunks, "rv-l-7-0", 0, "rv-l-7-0", 5).is_err(), "no such hunk");
}

#[test]
fn a_hunk_is_groups_of_lines_with_their_numbers_beside() {
    let hunks = errors_hunks();
    let w = model::number_width(&hunks);
    assert_eq!(w, 3, "three digits at least");
    // One text per run of lines of one kind.
    let g = model::groups(&hunks[0], &BTreeSet::new(), w);
    let shape: Vec<(String, u64, usize)> = g.iter().map(|g| (g["kind"].as_str().unwrap().to_string(), g["first"].as_u64().unwrap(), g["code"].as_array().unwrap().len())).collect();
    assert_eq!(shape, [("ctx".to_string(), 0, 2), ("del".to_string(), 2, 2), ("add".to_string(), 4, 4), ("ctx".to_string(), 8, 2)]);
    // Old and new numbers and the sign beside each line, line for line.
    assert_eq!(g[0]["gutter"][0], " 12  12  ");
    assert_eq!(g[1]["gutter"][1], " 15     -");
    assert_eq!(g[2]["gutter"][0], "     14 +");
    assert!(g.iter().all(|g| g["code"].as_array().unwrap().len() == g["gutter"].as_array().unwrap().len()));
    // A remark under a line cuts the run there: its card goes between.
    let g = model::groups(&hunks[0], &BTreeSet::from([5]), w);
    let firsts: Vec<u64> = g.iter().map(|g| g["first"].as_u64().unwrap()).collect();
    assert_eq!(firsts, [0, 2, 4, 6, 8]);
    assert_eq!(model::last_line(&g[2]), 5);
    assert_eq!(model::parse_key(&model::line_key(1, 6)), Some((1, 6)));
    // The lines are drawn as text: a tab as spaces, nothing else changed.
    let g = model::groups(&hunks[1], &BTreeSet::new(), w);
    assert_eq!(g[2]["code"][3], "    return error.status >= 500 || error.code === 'network';");
    // A file that ends without a new line says so under that line.
    let h = json!({ "lines": [{ "kind": "added", "new": 1, "text": "a" }, { "kind": "added", "new": 2, "text": "b", "no_newline": true }] });
    let g = model::groups(&h, &BTreeSet::new(), 3);
    assert_eq!(g[0]["note"], "No newline at the end of the file");
    // What has no line to show is said in words.
    let big = model::no_hunks_words(&json!({ "file": {}, "hunks": [], "too_large": { "bytes": 1482230, "lines": 17894 } })).unwrap();
    assert!(big.starts_with("Too large to review here: 17894 changed lines, "), "{big}");
    assert!(model::no_hunks_words(&json!({ "file": { "binary": true }, "hunks": [] })).unwrap().starts_with("Binary file"));
    assert!(model::no_hunks_words(&json!({ "file": { "old_mode": "100644", "new_mode": "100755" }, "hunks": [] })).unwrap().contains("from 100644 to 100755"));
    assert_eq!(model::no_hunks_words(&json!({ "file": {}, "hunks": [{ "lines": [] }] })), None);
}

#[test]
fn a_remark_shows_under_its_lines_with_its_state() {
    let r = Run::open("remarks");
    assert_eq!(r.ui["file"]["path"], ERRORS, "the first file of the first chapter opens");
    // Answered, each outcome in slice 1's words, with the agent's answer.
    let (at, c) = r.file_card("r1");
    assert_eq!(at, "line 0/5", "under the last line it is on");
    assert_eq!((c["state"].as_str(), c["outcome"]["label"].as_str(), c["outcome"]["tone"].as_str()), (Some("answered"), Some("Done"), Some("green")));
    assert_eq!(c["outcome"]["answer"], "The message now ends with the card's last four digits.");
    assert_eq!(c["outcome"]["by"], "checkout-copy");
    assert_eq!(c["passed_to"], "checkout-copy");
    assert_eq!(c["lines"], "line 15");
    let (at, c) = r.file_card("r2");
    assert_eq!((at.as_str(), c["outcome"]["label"].as_str(), c["kind_label"].as_str()), ("line 0/7", Some("Not done"), Some("split")));
    let (at, c) = r.file_card("r3");
    assert_eq!((at.as_str(), c["outcome"]["label"].as_str(), c["outcome"]["tone"].as_str()), ("line 1/4", Some("Question back"), Some("purple")));
    assert_eq!(c["outcome"]["by"], "The lead");
    // On a hunk: under its header. On the file: under the file's.
    let (at, c) = r.file_card("r4");
    assert_eq!((at.as_str(), c["outcome"]["label"].as_str()), ("hunk 1", Some("Partly")));
    let (at, c) = r.file_card("r5");
    assert_eq!((at.as_str(), c["state"].as_str(), c["state_label"].as_str()), ("file", Some("sent"), Some("Sent to the lead, round 1")));
    // A draft on a removed line: the old side, said.
    let (at, c) = r.file_card("r7");
    assert_eq!((at.as_str(), c["state"].as_str(), c["lines"].as_str()), ("line 1/10", Some("draft"), Some("line 46, old side")));
    // The lines remarked on are toned by state: a sent remark blue, a draft amber.
    let groups = r.ui["file"]["hunks"][0]["groups"].as_array().unwrap();
    let g = groups.iter().find(|g| model::last_line(g) == 5).unwrap();
    assert_eq!(g["tones"], json!(["", "blue"]), "line 14 unmarked, line 15 sent: blue whatever its answer");
    let g = r.ui["file"]["hunks"][1]["groups"].as_array().unwrap().iter().find(|g| model::last_line(g) == 10).unwrap();
    assert_eq!(g["tones"], json!(["amber"]));
    // The round being written is the third: one draft and the general
    // comment; the two sent rounds below, the newest first.
    assert_eq!((r.ui["round"]["n"].as_u64(), r.ui["round"]["count"].as_u64(), r.ui["round"]["general"]["text"].as_str()), (Some(3), Some(2), Some("Round 3: one privacy point left.")));
    assert_eq!(r.ui["round"]["drafts"][0]["where"], "src/checkout/errors.ts · line 46, old side");
    let rounds = r.ui["rounds"].as_array().unwrap();
    assert_eq!((rounds[0]["n"].as_u64(), rounds[0]["to_label"].as_str(), rounds[0]["line"].as_str()), (Some(2), Some("api-errors"), Some("1 remark · 0 answered")));
    assert_eq!((rounds[1]["n"].as_u64(), rounds[1]["line"].as_str()), (Some(1), Some("5 remarks · 4 answered")));
    assert_eq!(r.ui["round_line"], "Round 2 sent: 0 of 1 remark answered");
    assert_eq!(r.ui["unanswered_line"], "2 remarks sent, not answered yet");
    // An outdated remark: apart from the lines, with the lines it quoted.
    let r = Run::open("outdated");
    let (at, c) = r.file_card("r1");
    assert_eq!((at.as_str(), c["outdated"].as_bool(), c["quote"].as_str()), ("apart", Some(true), Some("      return 'Payment could not be completed.';")));
    assert_eq!(r.file_card("r2").0, "line 1/4", "the one still placed stays under its lines");
}

#[test]
fn every_action_calls_its_route() {
    // Opening reads the review, then its first file.
    let mut r = Run::open("files");
    assert_eq!(r.lines(0), [format!("GET {P}"), format!("GET {P}/file?path=src%2Fcheckout%2Ferrors.ts")]);
    let head = r.ui["head"].as_str().unwrap().to_string();
    let full_head = "9f3c2ab17d54e6081f2a3b4c5d6e7f8091a2b3c4";
    assert_eq!(head, &full_head[..8]);
    // One file open at a time: another one takes the centre.
    r.go("review_file", json!({ "path": "src/checkout/total.ts" })).unwrap();
    assert_eq!(r.last().1, format!("{P}/file?path=src%2Fcheckout%2Ftotal.ts"));
    assert_eq!(r.ui["file"]["path"], "src/checkout/total.ts");
    assert!(r.go("review_file", json!({ "path": "../etc/passwd" })).unwrap_err().contains("not a file of this review"));
    r.go("review_file", json!({ "path": ERRORS })).unwrap();

    // A selection: the field opens on the side and lines it is anchored on; nothing is sent.
    let n = r.sent.len();
    let mut pick = r.select(0, 2, 6);
    pick["kind"] = "comment".into();
    r.go("review_remark", pick).unwrap();
    assert_eq!(r.sent.len(), n, "picking lines sends nothing");
    assert_eq!(r.focus.last().map(String::as_str), Some(FIELD));
    assert_eq!(r.ui["compose"]["where"], "src/checkout/errors.ts · lines 14-16");
    assert!(r.ui["compose"]["dropped"].as_str().unwrap().starts_with("2 removed lines of the selection left out"));
    assert!(r.go("review_remark_save", json!({ "text": "  " })).unwrap_err().contains("Write the remark first"), "a comment needs words");
    // Saved: a draft, with the exact text of its lines.
    r.go("review_remark_save", json!({ "text": "Say which card." })).unwrap();
    let hunks = r.hunks();
    assert_eq!(
        *r.last(),
        (
            Method::Post,
            format!("{P}/remarks"),
            json!({
                "kind": "comment", "file": ERRORS, "side": "new", "lines": [14, 16],
                "quote": "    case 'card_declined':\n      return 'Your card was declined. Try another card, or contact your bank.';\n    case 'card_expired':",
                "hunk": hunks[0]["header"], "text": "Say which card.", "to": "lead", "head": full_head,
            })
        )
    );
    assert!(r.ui["compose"].is_null(), "the field closes once the daemon has the draft");
    assert_eq!(r.file_card("r1").0, "line 0/6");
    // unclear needs no words.
    r.remark_on("unclear", 1, 2, 4, "");
    assert_eq!((r.last().2["kind"].as_str(), r.last().2["lines"].clone(), r.last().2["text"].as_str()), (Some("unclear"), json!([44, 46]), Some("")));
    // A + on a hunk header, and the file's header.
    r.go("review_remark", json!({ "kind": "hunk", "hunk": 1 })).unwrap();
    assert_eq!(r.ui["file"]["hunks"][1]["compose"], true, "the field shows under the hunk's header");
    r.go("review_remark_save", json!({ "text": "Check the log fields." })).unwrap();
    assert_eq!(r.last().2, json!({ "kind": "hunk", "file": ERRORS, "hunk": hunks[1]["header"], "text": "Check the log fields.", "to": "lead", "head": full_head }));
    r.go("review_remark", json!({ "kind": "file" })).unwrap();
    assert_eq!(r.ui["file"]["compose"], true);
    r.go("review_remark_save", json!({ "text": "This file is growing." })).unwrap();
    assert_eq!(r.last().2, json!({ "kind": "file", "file": ERRORS, "text": "This file is growing.", "to": "lead", "head": full_head }));
    assert_eq!(r.ui["round"]["count"], 4);

    // Edit a draft: its words open in the field, then one call.
    r.go("review_remark_edit", json!({ "remark": "r1", "at": "round" })).unwrap();
    assert_eq!((r.ui["compose"]["edit"].as_str(), r.ui["compose"]["initial"].as_str(), r.ui["compose"]["at"].as_str()), (Some("r1"), Some("Say which card."), Some("round")));
    r.go("review_remark_save", json!({ "text": "Say which card: its last four digits." })).unwrap();
    assert_eq!(*r.last(), (Method::Post, format!("{P}/remarks/r1"), json!({ "text": "Say which card: its last four digits." })));
    assert_eq!(r.file_card("r1").1["text"], "Say which card: its last four digits.");
    // Drop a draft.
    r.go("review_remark_drop", json!({ "remark": "r2" })).unwrap();
    assert_eq!(*r.last(), (Method::Post, format!("{P}/remarks/r2/drop"), json!({})));
    assert_eq!(r.ui["round"]["count"], 3);
    assert!(r.go("review_remark_drop", json!({ "remark": "r9" })).unwrap_err().contains("not a draft"));

    // Viewed, by hand: the daemon's progress line follows.
    r.go("review_viewed", json!({ "path": ERRORS, "on": true })).unwrap();
    assert_eq!(*r.last(), (Method::Post, format!("{P}/viewed"), json!({ "path": ERRORS, "head": full_head, "viewed": true })));
    assert_eq!(r.ui["progress"]["line"], "1 of 8 files viewed");
    assert_eq!(r.ui["file"]["viewed"], true);
    r.go("review_viewed", json!({ "path": ERRORS, "on": false })).unwrap();
    assert_eq!((r.last().2["viewed"].as_bool(), r.ui["progress"]["line"].as_str()), (Some(false), Some("0 of 8 files viewed")));

    // To: one thread of the plan. The round's drafts are readdressed, one call each.
    assert!(r.go("review_to", json!({ "to": "thread:nobody" })).unwrap_err().contains("not a thread of plan"));
    let n = r.sent.len();
    r.go("review_to", json!({ "to": "thread:api-errors" })).unwrap();
    assert_eq!(r.lines(n), [format!("POST {P}/remarks/r1"), format!("POST {P}/remarks/r3"), format!("POST {P}/remarks/r4")]);
    assert!(r.sent[n..].iter().all(|(_, _, b)| *b == json!({ "to": "thread:api-errors" })));
    assert_eq!((r.ui["round"]["to"].as_str(), r.ui["round"]["count"].as_u64()), (Some("thread:api-errors"), Some(3)));
    assert_eq!(r.ui["to_items"].as_array().unwrap().len(), 4, "the lead and the plan's three threads");

    // Send round: the general comment as typed is saved first, then the
    // core's confirmation lists every remark; nothing is sent before Confirm.
    let n = r.sent.len();
    r.go("review_send", json!({ "comment": "Two wording points." })).unwrap();
    assert_eq!(r.lines(n), [format!("POST {P}/remarks")]);
    assert_eq!(r.last().2, json!({ "kind": "global", "text": "Two wording points.", "to": "thread:api-errors", "head": full_head }));
    let c = r.confirm.clone().expect("the core's confirmation");
    assert_eq!((c.title.as_str(), c.confirm.as_str()), ("Send round 1 to api-errors?", "Send round 1"));
    assert!(c.lines.iter().any(|l| l.contains("not an approval")), "{:?}", c.lines);
    let listed = c.preview.as_ref().unwrap().text.clone();
    for words in ["Say which card: its last four digits.", "Check the log fields.", "This file is growing.", "Two wording points.", "   >     case 'card_expired':", "src/checkout/errors.ts · lines 14-16"] {
        assert!(listed.contains(words), "the confirmation lists {words:?}:\n{listed}");
    }
    assert_eq!((c.call.method, c.call.path.as_str(), c.call.body.clone()), (Method::Post, format!("{P}/send").as_str(), json!({ "to": "thread:api-errors" })));
    r.confirm();
    assert_eq!(r.ui["rounds"][0]["line"], "4 remarks · 0 answered");
    assert_eq!((r.ui["round"]["n"].as_u64(), r.ui["round"]["count"].as_u64()), (Some(2), Some(0)));
    assert_eq!(r.notices.last(), Some(&("Round 1 sent to api-errors".to_string(), false)));
    assert!(r.go("review_send", json!({})).unwrap_err().contains("No remark to send"), "an empty round is not sent");
    assert!(r.confirm.is_none());

    // The general comment alone: saved, replaced, dropped when emptied.
    r.go("review_comment", json!({ "text": "One more thing." })).unwrap();
    assert_eq!(r.last().2["kind"], "global");
    let id = r.ui["round"]["general"]["id"].as_str().unwrap().to_string();
    let n = r.sent.len();
    r.go("review_comment", json!({ "text": "One more thing." })).unwrap();
    assert_eq!(r.sent.len(), n, "the same words are not saved twice");
    r.go("review_comment", json!({ "text": "" })).unwrap();
    assert_eq!(r.last().1, format!("{P}/remarks/{id}/drop"));

    // A thread's branch: its own route. Anything else is refused before a call.
    let mut t = Run::new("remarks");
    t.go("review_open", json!({ "sandbox": "web-app", "plan": PLAN, "source": "thread:api-errors" })).unwrap();
    assert_eq!(t.sent[0].1, "/api/sandboxes/web-app/plans/p-4c1d9e0a7b23/review/thread%3Aapi-errors");
    assert_eq!(t.ui["label"], "sbxw/api-errors at 2b7e6d5");
    assert!(t.go("review_open", json!({ "sandbox": "web-app", "plan": PLAN, "source": "main" })).is_err());
    assert!(t.go("review_open", json!({ "sandbox": "nope", "plan": PLAN, "source": "ci" })).is_err());
    assert!(t.go("review_open", json!({ "sandbox": "web-app", "plan": "../x", "source": "ci" })).is_err());
    let mut none = Run::new("files");
    assert!(none.go("review_reload", json!({})).unwrap_err().contains("No review is open"));
}

#[test]
fn the_left_column_is_the_chapters_or_the_files() {
    // The lead's chapters: title, sentence, their files; what no chapter took, last.
    let mut r = Run::open("chapters");
    let groups = r.ui["groups"].as_array().unwrap().clone();
    let titles: Vec<&str> = groups.iter().map(|g| g["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Error messages that say what to do", "The API hands the error's code on", "Totals in three parts", "Not in a chapter"]);
    assert_eq!(groups[0]["sentence"], "Each payment error names what happened and the next step.");
    let paths = |g: &J| g["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(paths(&groups[0]), [ERRORS, "test/checkout/errors.test.ts", "docs/checkout.md"]);
    assert_eq!(groups[3]["rest"], true);
    // Each file: its counts, its viewed check, its remarks.
    let f = &groups[0]["files"][0];
    assert_eq!((f["added"].as_u64(), f["removed"].as_u64(), f["viewed"].as_bool(), f["open"].as_bool(), f["remarks"].as_u64(), f["drafts"].as_u64()), (Some(9), Some(4), Some(false), Some(true), Some(2), Some(2)));
    assert_eq!(groups[1]["files"][0]["viewed"], true);
    assert_eq!(groups[2]["files"][1]["status"], "renamed from src/checkout/fmt.ts");
    assert_eq!(r.ui["progress"]["line"], "2 of 8 files viewed", "the daemon's line");
    // The filter: a part of a path, any case; a chapter left empty is not shown.
    r.go("review_filter", json!({ "text": "API/" })).unwrap();
    let groups = r.ui["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(paths(&groups[0]), ["src/api/errors.ts", "src/api/client.ts"]);
    assert_eq!(r.ui["file"]["path"], ERRORS, "filtering does not close the open file");
    r.go("review_filter", json!({ "text": "" })).unwrap();

    // No chapters: the files, in the range's order.
    let mut r = Run::open("files");
    let groups = r.ui["groups"].as_array().unwrap().clone();
    assert_eq!(groups.len(), 1);
    assert!(groups[0]["title"].is_null());
    assert_eq!(paths(&groups[0]), [ERRORS, "src/checkout/total.ts", "src/api/errors.ts", "src/api/client.ts", "src/checkout/format.ts", "src/legacy/price.js", "test/checkout/errors.test.ts", "docs/checkout.md"]);
    assert_eq!(r.ui["chapters"], false);
    assert_eq!(r.ui["files_more"], "", "nothing was left out");
    // Files left out of a long range are said.
    r.daemon["review"][format!("web-app/{PLAN}/ci")]["review"]["files_more"] = json!(3);
    r.go("review_reload", json!({})).unwrap();
    assert_eq!(r.ui["files_more"], "3 more files not listed: the range is too long to list whole.");
    // A long range is paged, the filter run over every file first.
    let many: Vec<J> = (0..300).map(|i| json!({ "path": format!("src/gen/f{i:03}.ts"), "status": "modified", "added": 1, "removed": 0, "blob": format!("{i:040x}") })).collect();
    r.daemon["review"][format!("web-app/{PLAN}/ci")]["review"]["files"] = many.into();
    r.go("review_reload", json!({})).unwrap();
    assert_eq!((r.ui["groups"][0]["files"].as_array().unwrap().len(), r.ui["files_count"]["more"].as_u64()), (FILES_PAGE, Some(120)));
    r.go("review_more", json!({ "what": "files" })).unwrap();
    assert_eq!(r.ui["groups"][0]["files"].as_array().unwrap().len(), 240);
    r.go("review_filter", json!({ "text": "f29" })).unwrap();
    assert_eq!(r.ui["groups"][0]["files"].as_array().unwrap().len(), 10, "f290 to f299, past the first page");

    // An empty range is said; nothing to open.
    let r = Run::open("empty");
    assert_eq!((r.ui["empty"].as_bool(), r.ui["file"].is_null(), r.sent.len()), (Some(true), true, 1));
}

#[test]
fn a_moved_head_and_refusals_are_said_and_no_words_are_lost() {
    let key = format!("web-app/{PLAN}/ci");
    // A full read that carries `reanchored`: its line shows, until a reload.
    let mut r = Run::open("moved");
    assert_eq!(r.ui["notice"], "The CI branch was rebuilt; 1 remark outdated");
    r.go("review_viewed", json!({ "path": ERRORS, "on": true })).unwrap();
    assert_eq!(r.ui["notice"], "The CI branch was rebuilt; 1 remark outdated", "a later answer does not erase it");
    r.go("review_reload", json!({})).unwrap();
    assert!(r.ui["notice"].is_null());

    // The head moves while a remark is being written: the daemon's refusal
    // is shown as its words, the review and the open file are read again,
    // the field stays and asks for the lines again.
    let mut r = Run::open("files");
    let mut pick = r.select(0, 5, 5);
    pick["kind"] = "comment".into();
    r.go("review_remark", pick.clone()).unwrap();
    let seq = r.ui["compose"]["seq"].clone();
    r.daemon["review"][key.as_str()]["review"]["head"] = json!("2b7e6d5c4f3a291807162534a1b0c9d8e7f60512");
    let n = r.sent.len();
    r.go("review_remark_save", json!({ "text": "Say which card." })).unwrap();
    assert_eq!(r.lines(n), [format!("POST {P}/remarks"), format!("GET {P}"), format!("GET {P}/file?path=src%2Fcheckout%2Ferrors.ts")]);
    assert_eq!(r.ui["error"], "the diff moved to 2b7e6d5c since this was drawn: read it again");
    assert!(r.notices.last().unwrap().1, "and as an error notice");
    assert_eq!((r.ui["compose"]["stale"].as_bool(), r.ui["compose"]["seq"].clone(), r.ui["file"]["path"].as_str()), (Some(true), seq.clone(), Some(ERRORS)));
    assert_eq!(r.ui["head"], "2b7e6d5c");
    assert!(r.go("review_remark_save", json!({ "text": "Say which card." })).unwrap_err().contains("select the lines again"));
    // The lines picked again: the same field (the words typed are its), and it saves.
    r.go("review_remark", pick).unwrap();
    assert_eq!((r.ui["compose"]["stale"].as_bool(), r.ui["compose"]["seq"].clone()), (Some(false), seq));
    r.go("review_remark_save", json!({ "text": "Say which card." })).unwrap();
    assert!(r.ui["error"].is_null() && r.ui["compose"].is_null());
    assert_eq!(r.last().2["head"], "2b7e6d5c4f3a291807162534a1b0c9d8e7f60512");
    // A viewed mark drawn on an old head: the same refusal, the same re-read.
    r.daemon["review"][key.as_str()]["review"]["head"] = json!("9f3c2ab17d54e6081f2a3b4c5d6e7f8091a2b3c4");
    let n = r.sent.len();
    r.go("review_viewed", json!({ "path": ERRORS, "on": true })).unwrap();
    assert_eq!(r.lines(n)[..2], [format!("POST {P}/viewed"), format!("GET {P}")]);
    assert!(r.ui["error"].as_str().unwrap().starts_with("the diff moved to 9f3c2ab1"));

    // A plan event: a quiet re-read of the open review. The open file,
    // the field and what it is on stay; another plan's event reads nothing.
    let mut r = Run::open("files");
    r.go("review_file", json!({ "path": "src/checkout/total.ts" })).unwrap();
    r.go("review_remark", json!({ "kind": "hunk", "hunk": 0 })).unwrap();
    let before = r.ui["compose"].clone();
    let n = r.sent.len();
    r.event("plan", json!({ "id": "p-other" }));
    r.event("sandboxes", json!({ "id": PLAN }));
    assert_eq!(r.sent.len(), n);
    // An agent answered meanwhile: the answer shows after the event.
    r.daemon["review"][key.as_str()]["review"]["remarks"] = json!([{ "id": "r1", "kind": "file", "file": "src/checkout/total.ts", "text": "Name the parts.", "to": "lead", "head": "x", "at": "x", "round": 1, "outcome": { "outcome": "done", "answer": "Named net, tax, gross.", "by": "lead", "at_ms": 1 } }]);
    r.event("plan", json!({ "id": PLAN }));
    assert_eq!(r.lines(n), [format!("GET {P}")], "one read, and the file is not read again: the head did not move");
    assert_eq!(r.ui["file"]["path"], "src/checkout/total.ts");
    assert_eq!(r.ui["compose"], before, "the field is untouched");
    assert_eq!(r.ui["file"]["cards"][0]["outcome"]["answer"], "Named net, tax, gross.");
    r.shown = false;
    let n = r.sent.len();
    r.event("plan", json!({ "id": PLAN }));
    assert_eq!(r.sent.len(), n, "nothing is read while the overlay is closed");

    // A round readdressed, the second draft refused: the round stays the
    // lead's, and the overlay says which remark stayed and which went.
    let mut r = Run::open("files");
    r.remark_on("comment", 0, 5, 5, "One.");
    r.remark_on("comment", 1, 2, 2, "Two.");
    r.refuse = Some(("/remarks/r2".into(), "r2 cannot go to totals".into()));
    let n = r.sent.len();
    r.go("review_to", json!({ "to": "thread:totals" })).unwrap();
    assert_eq!(r.lines(n), [format!("POST {P}/remarks/r1"), format!("POST {P}/remarks/r2"), format!("GET {P}")]);
    assert_eq!(r.ui["round"]["to"], "lead", "never shown as moved when half moved");
    assert_eq!(r.ui["error"], "r2 cannot go to totals. Still addressed to the lead: r2. Already addressed to totals: r1 (listed apart, below the round).");
    assert_eq!((r.ui["round"]["count"].as_u64(), r.ui["round"]["drafts"][0]["id"].as_str()), (Some(1), Some("r2")));
    assert_eq!((r.ui["round"]["others"][0]["to_label"].as_str(), r.ui["round"]["others"][0]["cards"][0]["id"].as_str()), (Some("totals"), Some("r1")));

    // Not available: the reason is shown, no file is read, the remarks stored still are.
    let r = Run::open("unavailable");
    assert_eq!(r.ui["unavailable"], "the CI branch is being built");
    assert_eq!((r.sent.len(), r.ui["file"].is_null(), r.ui["groups"].as_array().unwrap().len()), (1, true, 0));
    assert_eq!(r.ui["rounds"][0]["cards"].as_array().unwrap().len(), 5);
    assert_eq!(r.ui["rounds"][0]["cards"][0]["outcome"]["answer"], "The message now ends with the card's last four digits.");
    // A refusal on open is the daemon's words.
    let mut r = Run::new("files");
    r.go("review_open", json!({ "sandbox": "web-app", "plan": "p-none", "source": "ci" })).unwrap();
    assert_eq!(r.ui["error"], "no plan p-none in web-app with a review of ci");
}

fn all(tree: &Node) -> Vec<&Node> {
    let mut v = vec![];
    walk(tree, &mut v);
    v
}

fn texts(tree: &Node) -> String {
    all(tree).iter().map(|n| n.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
}

fn host() -> LuauHost {
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load(SCREEN, include_str!("../../../screens/review.luau")).unwrap();
    h
}

/// What a screen's action asks: one of the feature's intents, checked as
/// the core checks it.
fn asks(h: &LuauHost, on: &str, arg: &J, value: J) -> (&'static str, J) {
    let a = h.act(on, arg, &value).unwrap();
    let name = a["name"].as_str().unwrap_or_else(|| panic!("{on}: no intent: {a}"));
    let s = INTENTS.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name}: not one of the feature's intents"));
    asked_checked(s.name, a["args"].clone());
    (s.name, a["args"].clone())
}

#[test]
fn the_screen_draws_every_state_and_only_asks_intents() {
    // Every fixture's review, drawn: no error, and what each state says.
    for name in ["chapters", "files", "remarks", "outdated", "too-large", "binary", "moved", "unavailable", "empty"] {
        let r = Run::open(name);
        let h = host();
        let tree = h.render(&r.data()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let said = texts(&tree);
        let has = |k: &str| find_by_key(&tree, k).is_some();
        match name {
            "too-large" => assert!(said.contains("Too large to review here: 17894 changed lines, "), "{said}"),
            "binary" => assert!(said.contains("Binary file: named, not shown."), "{said}"),
            "moved" => assert!(has("rv-notice") && said.contains("The CI branch was rebuilt; 1 remark outdated")),
            "unavailable" => assert!(has("rv-unavailable") && said.contains("Not available: the CI branch is being built") && !has("rv-diff")),
            "empty" => assert!(said.contains("Nothing differs in this range")),
            "outdated" => assert!(has("rv-apart") && said.contains("return 'Payment could not be completed.';"), "the quote shows apart"),
            "chapters" => assert!(said.contains("Error messages that say what to do") && said.contains("2 of 8 files viewed")),
            _ => {}
        }
        assert!(all(&tree).len() < 2500, "{name}: {} elements", all(&tree).len());
    }

    // The diff: each run a text of code with its numbers beside it, which
    // cannot be selected; the selection's menu; the marks of the remarks.
    let mut r = Run::open("remarks");
    let h = host();
    let tree = h.render(&r.data()).unwrap();
    let diff = find_by_key(&tree, "rv-diff").unwrap();
    let menu: Vec<&str> = diff.selection_menu.as_ref().unwrap().items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(menu, ["Comment", "unclear", "split"]);
    let code = find_by_key(&tree, "rv-l-0-4").expect("the added lines' text");
    assert_eq!(code.text, "    case 'card_declined':\n      return 'Your card was declined. Try another card, or contact your bank.';");
    let m = diff.marks.iter().find(|m| m.key == "rv-l-0-4").expect("a mark on line 15");
    assert_eq!((m.quote.as_str(), m.tone.as_str(), m.from), ("      return 'Your card was declined. Try another card, or contact your bank.';", "blue", 26));
    // A line longer than the column is alone in its text: its wrapping moves no number.
    let long = find_by_key(&tree, "rv-l-1-9").expect("the long line, alone");
    assert!(long.text.starts_with("  return { code: error.code, status: error.status") && !long.text.contains('\n'));
    // Cards under their lines, each state in words; drafts can be edited and dropped.
    for k in ["rv-card-file-r1", "rv-card-file-r4", "rv-card-file-r5", "rv-card-file-r7", "rv-card-round-r7", "rv-card-round-r6", "rv-edit-file-r7", "rv-drop-round-r7"] {
        assert!(find_by_key(&tree, k).is_some(), "no {k}");
    }
    assert!(find_by_key(&tree, "rv-edit-file-r1").is_none(), "a sent remark is not edited");
    let said = texts(&tree);
    for words in ["Question back", "Not done", "Partly", "Done", "Draft", "Sent", "checkout-copy answered", "Send round 3 to the lead", "Round 2 · to api-errors", "line 46, old side"] {
        assert!(said.contains(words), "the screen says {words:?}");
    }

    // A pick on a selection: the first and last text of the diff it touches.
    let value = json!({ "item": "comment", "texts": [
        { "key": "rv-l-0-2", "from": 5, "to": 60, "quote": "x" }, { "key": "rv-l-0-4", "from": 0, "to": 30, "quote": "y" } ] });
    assert_eq!(asks(&h, "pick", &json!("comment"), value), ("review_remark", json!({ "kind": "comment", "key": "rv-l-0-2", "from": 5, "end_key": "rv-l-0-4", "to": 30 })));
    let hunk = find_by_key(&tree, "rv-remark-hunk-1").unwrap();
    assert_eq!(asks(&h, hunk.on.as_deref().unwrap(), &hunk.arg, J::Null), ("review_remark", json!({ "kind": "hunk", "hunk": 1 })));
    let file = find_by_key(&tree, "rv-remark-file").unwrap();
    assert_eq!(asks(&h, file.on.as_deref().unwrap(), &file.arg, J::Null), ("review_remark", json!({ "kind": "file" })));
    let viewed = find_by_key(&tree, "rv-viewed").unwrap();
    assert_eq!(asks(&h, viewed.on.as_deref().unwrap(), &viewed.arg, json!(true)), ("review_viewed", json!({ "path": ERRORS, "on": true })));
    let row = find_by_key(&tree, "rv-f-2-src/api/client.ts").unwrap();
    assert_eq!(asks(&h, row.on.as_deref().unwrap(), &row.arg, J::Null), ("review_file", json!({ "path": "src/api/client.ts" })));
    assert_eq!(asks(&h, "to", &J::Null, json!("thread:totals")), ("review_to", json!({ "to": "thread:totals" })));
    assert_eq!(asks(&h, "edit", &json!({ "id": "r7", "at": "file" }), J::Null), ("review_remark_edit", json!({ "remark": "r7", "at": "file" })));
    assert_eq!(asks(&h, "drop", &json!("r7"), J::Null), ("review_remark_drop", json!({ "remark": "r7" })));

    // The field: the words typed are the screen's, kept across renders
    // (a quiet re-read draws again), and Save hands them to the intent.
    r.go("review_remark", json!({ "kind": "hunk", "hunk": 0 })).unwrap();
    let tree = h.render(&r.data()).unwrap();
    let field = find_by_key_of(&tree, FIELD).expect("the field under the hunk's header");
    h.act(field.on.as_deref().unwrap(), &field.arg, &json!("Why two cases?")).unwrap();
    r.event("plan", json!({ "id": PLAN }));
    let tree = h.render(&r.data()).unwrap();
    assert_eq!(find_by_key_of(&tree, FIELD).unwrap().value, "Why two cases?");
    let save = find_by_key(&tree, "rv-compose-save").unwrap();
    assert!(!save.disabled);
    assert_eq!(asks(&h, save.on.as_deref().unwrap(), &save.arg, J::Null), ("review_remark_save", json!({ "text": "Why two cases?" })));
    // The general comment, typed and not saved: Send hands it on.
    let general = find_by_key_of(&tree, "rv-general").unwrap();
    assert_eq!(general.value, "Round 3: one privacy point left.", "the one saved");
    h.act(general.on.as_deref().unwrap(), &general.arg, &json!("Round 3: two points left.")).unwrap();
    let tree = h.render(&r.data()).unwrap();
    assert!(find_by_key(&tree, "rv-general-save").is_some(), "not saved yet: said, with Save comment");
    let send = find_by_key(&tree, "rv-send").unwrap();
    assert_eq!(asks(&h, send.on.as_deref().unwrap(), &send.arg, J::Null), ("review_send", json!({ "comment": "Round 3: two points left." })));

    // No review open: the reviews the plans hold, each row opening its own.
    let h = host();
    let d = json!({ "plans": fixture("remarks")["plans"], "app": { "overlay": { "screen": SCREEN, "w": 1440, "h": 900 } } });
    let tree = h.render(&d).unwrap();
    let row = find_by_key(&tree, "rv-open-p-4c1d9e0a7b23-thread:api-errors").expect("the thread's review");
    assert_eq!(asks(&h, row.on.as_deref().unwrap(), &row.arg, J::Null), ("review_open", json!({ "sandbox": "web-app", "plan": PLAN, "source": "thread:api-errors" })));
    assert!(find_by_key(&tree, "rv-open-p-4c1d9e0a7b23-ci").is_some());
    let tree = h.render(&json!({ "plans": [] })).unwrap();
    assert!(texts(&tree).contains("No review to show"));
    // A narrow overlay: the three parts one under the other, nothing lost.
    let mut d = r.data();
    d["app"]["overlay"]["w"] = json!(640);
    let tree = h.render(&d).unwrap();
    assert!(find_by_key(&tree, "rv-narrow").is_some() && find_by_key(&tree, "rv-diff").is_some() && find_by_key(&tree, "rv-send").is_some());
}
