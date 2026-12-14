//! The plan review (`screens/plan-review.luau`, T-57 slice 1): the dialog,
//! its remarks through the feature's intents, Ask for changes, the note
//! with an approval, the versions and their changes. The fixtures are
//! `fixtures/threads/plan-review-*.json` and `plan-changes-asked.json`.

use super::*;
use crate::feat::Method;
use crate::luau::{Limits, LuauHost, Node};

fn in_modal(d: &J, screen: &str) -> J {
    let mut d = d.clone();
    d["app"]["modal"] = json!({ "screen": screen, "arg": "p-1" });
    d
}

/// The review as the core draws it, on plan p-1, its window 1440 pt wide
/// unless `data.app.window` says otherwise.
fn review_screen(data: &J) -> (LuauHost, Node) {
    let mut d = in_modal(data, "plan-review");
    d[VIEW] = view(&Ctx { data: &d });
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load("plan-review", include_str!("../../../screens/plan-review.luau")).unwrap();
    let tree = h.render(&d).unwrap();
    (h, tree)
}

fn redraw(h: &LuauHost, data: &J) -> Node {
    let mut d = in_modal(data, "plan-review");
    d[VIEW] = view(&Ctx { data: &d });
    h.render(&d).unwrap()
}

/// What a screen's action asks: an intent's name (one the feature declares) and its args.
fn asks(h: &LuauHost, on: &str, arg: &J, value: J) -> (&'static str, J) {
    let a = h.act(on, arg, &value).unwrap();
    let name = a["name"].as_str().unwrap_or_else(|| panic!("{on}: no intent: {a}"));
    let s = INTENTS.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name}: not one of the feature's intents"));
    (s.name, a["args"].clone())
}

/// A press on the element keyed `key` (its `on` and `arg`), with `value`.
fn press(h: &LuauHost, tree: &Node, key: &str, value: J) -> (&'static str, J) {
    let n = find_key(tree, key).unwrap_or_else(|| panic!("no {key}"));
    asks(h, n.on.as_deref().unwrap_or_else(|| panic!("{key} has no action")), &n.arg, value)
}

/// The intent run by the feature, as the core runs a screen's intent.
fn intent(data: &J, (name, args): (&'static str, J)) -> Result<Vec<Action>, String> {
    act(&Ctx { data: &in_modal(data, "plan-review") }, &asked(name, args))
}

fn calls(acts: &[Action]) -> Vec<&Call> {
    acts.iter().filter_map(|a| if let Action::Call(c) = a { Some(c) } else { None }).collect()
}

fn one_call(acts: &[Action]) -> &Call {
    let c = calls(acts);
    assert_eq!(c.len(), 1, "{acts:?}");
    c[0]
}

/// What the core does with the actions: `Set`s applied, every call and
/// fetch answered by the stand-in daemon, each answer handed to the
/// feature and its own actions run in turn. Returns every action seen.
fn run_all(d: &mut J, acts: Vec<Action>) -> Vec<Action> {
    let mut seen = vec![];
    for a in acts {
        match &a {
            Action::Set { .. } => apply(d, std::slice::from_ref(&a)),
            Action::Fetch { key, path } => {
                let (code, v) = answer_from(d, "GET", path, &J::Null, &mut |_, _| {});
                assert_eq!(code, 200, "{path}: {v}");
                d[key.as_str()] = v;
            }
            Action::Refresh("plans") => {
                let (_, v) = answer_from(d, "GET", "/api/plans", &J::Null, &mut |_, _| {});
                let old = d["plans"].clone();
                d["plans"] = v.clone();
                let more = on_data(&Ctx { data: d }, "plans", &old, &v);
                seen.extend(run_all(d, more));
            }
            Action::Call(c) => {
                let m = if c.method == Method::Get { "GET" } else { "POST" };
                let r = answer_from(d, m, &c.path, &c.body, &mut |_, _| {});
                let back = on_answer(&Ctx { data: d }, c, Ok(r));
                seen.extend(run_all(d, back));
            }
            _ => {}
        }
        seen.push(a);
    }
    seen
}

fn all_keys(n: &Node) -> Vec<String> {
    let mut out: Vec<String> = n.key.iter().cloned().collect();
    n.children.iter().for_each(|c| out.extend(all_keys(c)));
    out
}

fn all_text(n: &Node) -> String {
    let mut out = vec![];
    texts(n, &mut out);
    out.join("\n")
}

/// Rule: a pending plan (and one whose changes were asked) opens in the
/// review filling the window; Review plan in the plan dialog opens it
/// too. It draws the plan as one document: the summary and the lead's
/// note as Markdown, the variant and its why, each thread's goal in full
/// with its scope, model and effort; the remarks column with the general
/// comment; the four answers. The fixtures hold the review the stand-in
/// (the daemon's `review_json`) gives for them.
#[test]
fn a_pending_plan_opens_in_the_review_filling_the_window_with_the_whole_plan() {
    let decl = FEATURE.screens.iter().find(|s| s.name == "plan-review").unwrap();
    assert!(matches!(decl.slot, Slot::Modal { width, light_dismiss: false } if width == MODAL_FILL), "fills the window");
    for name in ["plan-review-note", "plan-review-drafts", "plan-changes-asked", "plan-review-v2"] {
        let d = fixture(name);
        assert_eq!(standin::review_json(&d, "p-1").as_ref(), Some(&d["plan_review"]["review"]), "{name}: the review the daemon gives");
    }
    let d = fixture("plan-review-note");
    let p = d["plans"][0].clone();
    // Review plan, from the plan dialog: the review is read, then opens.
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load("plans", include_str!("../../../screens/plans.luau")).unwrap();
    let tree = h.render(&in_modal(&d, "plans")).unwrap();
    let got = press(&h, &tree, "plan-review-open", J::Null);
    assert_eq!(got.0, "plan_review");
    let acts = intent(&d, got).unwrap();
    assert!(acts.contains(&Action::Fetch { key: REVIEW.into(), path: "/api/plans/p-1/review".into() }), "{acts:?}");
    assert!(acts.contains(&Action::OpenModal { screen: "plan-review".into(), arg: json!("p-1") }), "{acts:?}");
    assert!(find_key(&tree, "plan-approve").is_none(), "the plan dialog no longer approves a pending plan");
    // The document, its thread cards unfolded (Expand all).
    let (h, tree) = review_screen(&d);
    assert!(find_key(&tree, "pt-1-summary").is_some() && find_key(&tree, "pt-1-goal").is_none(), "cards start collapsed");
    let mut d = d.clone();
    let acts = intent(&d, press(&h, &tree, "plan-expand-all", J::Null)).unwrap();
    run_all(&mut d, acts);
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "rv-split").is_some(), "the plan beside the remarks");
    let s = find_key(&tree, "rv-summary").expect("the summary");
    assert_eq!((s.kind, s.text.as_str()), (crate::luau::Kind::Markdown, p["summary"].as_str().unwrap()));
    let n = find_key(&tree, "rv-note").expect("the lead's note");
    assert_eq!((n.kind, n.text.as_str()), (crate::luau::Kind::Markdown, p["note_md"].as_str().unwrap()));
    assert_eq!(find_key(&tree, "plan-variant").unwrap().value, json!("split"));
    assert_eq!(find_key(&tree, "rv-why").unwrap().text, p["justification"].as_str().unwrap());
    let all = all_text(&tree);
    for (i, t) in p["threads"].as_array().unwrap().iter().enumerate() {
        let k = format!("pt-{}", i + 1);
        assert_eq!(find_key(&tree, &format!("{k}-name")).unwrap().text, t["name"].as_str().unwrap());
        assert_eq!(find_key(&tree, &format!("{k}-goal")).unwrap().text, t["goal"].as_str().unwrap(), "the goal in full");
        assert_eq!(find_key(&tree, &format!("{k}-scope")).unwrap().text, t["scope"].as_str().unwrap());
        assert!(find_key(&tree, &format!("{k}-model")).is_some() && find_key(&tree, &format!("{k}-effort")).is_some(), "{k}: model and effort");
        assert!(find_key(&tree, &format!("{k}-remark")).is_some(), "{k}: its own Remark");
    }
    assert!(all.contains("Remarks") && all.contains("General comment"), "{all}");
    assert!(find_key(&tree, "rv-comment").is_some() && find_key(&tree, "rv-none").is_some());
    let doc = find_key(&tree, "rv-doc").unwrap();
    let menu = doc.selection_menu.as_ref().expect("a selection opens the remark menu");
    let ids: Vec<&str> = menu.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!((ids, menu.on.as_str()), (vec!["comment", "remove", "replace", "unclear", "split"], "pick"));
    // The four answers; Ask for changes waits for a remark.
    for k in ["plan-refuse", "plan-later", "plan-approve", "rv-ask"] {
        assert!(find_key(&tree, k).is_some(), "{k}");
    }
    let ask = find_key(&tree, "rv-ask").unwrap();
    assert!(ask.disabled && ask.variant.as_deref() != Some("primary"), "no remark: nothing to ask");
    assert_eq!(find_key(&tree, "plan-approve").unwrap().variant.as_deref(), Some("primary"));
    // A plan arriving opens it, the review read first.
    let acts = on_data(&Ctx { data: &fixture("basic") }, "plans", &json!([]), &d["plans"]);
    let open = acts.iter().position(|a| matches!(a, Action::OpenModal { screen, .. } if screen == "plan-review")).expect("opens the review");
    let read = acts.iter().position(|a| matches!(a, Action::Fetch { key, .. } if key == REVIEW)).expect("reads the review");
    assert!(read < open, "{acts:?}");
}

/// Rule: a selection's menu drafts a remark through `plan_remark`: the
/// screen hands the passage's key, range and quote; the feature names
/// the plan element (a thread's goal, the Markdown note's block), checks
/// a plain range against the text drawn, and calls the daemon. One press
/// for Remove, unclear, split; Comment and Replace with open a small field
/// first, then save with its words. The draft comes back in the review
/// and its passage is painted, numbered.
#[test]
fn a_selection_drafts_a_remark_through_its_intent_with_target_quote_and_range() {
    let mut d = fixture("plan-review-note");
    let goal = d["plans"][0]["threads"][1]["goal"].as_str().unwrap().to_string();
    let (a, b) = (goal.find("cents").unwrap(), goal.find("cents").unwrap() + 5);
    let (h, _) = review_screen(&d);
    // Remove: one press.
    let sel = json!({ "item": "remove", "texts": [{ "key": "pt-2-goal", "from": a, "to": b, "quote": "cents" }] });
    let got = asks(&h, "pick", &json!("remove"), sel);
    assert_eq!(got, ("plan_remark", json!({ "kind": "remove", "key": "pt-2-goal", "from": a, "to": b, "quote": "cents" })));
    let acts = intent(&d, got).unwrap();
    let c = one_call(&acts);
    assert_eq!((c.method == Method::Post, c.path.as_str()), (true, "/api/plans/p-1/remarks"));
    assert_eq!(c.body, json!({ "kind": "remove", "target": "thread:web-page:goal", "quote": "cents", "range": { "start": a, "end": b } }));
    let seen = run_all(&mut d, acts);
    assert!(!seen.iter().any(|a| matches!(a, Action::Notice { error: true, .. })), "{seen:?}");
    let rv = &d[REVIEW]["review"];
    assert_eq!(rv["drafts"].as_array().unwrap().len(), 1, "{rv}");
    assert_eq!(rv["drafts"][0]["target"], "thread:web-page:goal");
    // Drawn: a numbered badge on the thread, its card (unfolded by the
    // remark), the passage painted.
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-2-goal").is_some(), "the remarked card unfolded");
    let doc = find_key(&tree, "rv-doc").unwrap();
    assert!(doc.marks.iter().any(|m| m.key == "pt-2-goal" && (m.from, m.to) == (a, b) && m.quote == "cents" && m.tone == "amber"), "{:?}", doc.marks);
    let card = find_key(&tree, "rv-r-r1").expect("the draft's card");
    assert!(all_text(card).contains("Remove") && all_text(card).contains("web-page · goal"), "{}", all_text(card));
    assert_eq!(find_key(&tree, "rv-to-send").unwrap().text, "1 to send");
    // A range that is not the text drawn is not kept: the quote is.
    let acts = intent(&d, ("plan_remark", json!({ "kind": "unclear", "key": "pt-2-goal", "from": 0, "to": 5, "quote": "cents" }))).unwrap();
    assert_eq!(one_call(&acts).body, json!({ "kind": "unclear", "target": "thread:web-page:goal", "quote": "cents" }));
    // Comment on a block of the Markdown note: the field opens first.
    let got = asks(&h, "pick", &json!("comment"), json!({ "item": "comment", "texts": [{ "key": "rv-note-b3", "from": 4, "to": 9, "quote": "split" }] }));
    let acts = intent(&d, got).unwrap();
    assert!(calls(&acts).is_empty() && acts.contains(&Action::Focus("rv-new-text".into())), "{acts:?}");
    run_all(&mut d, acts);
    let tree = redraw(&h, &d);
    assert_eq!(find_key(&tree, "rv-new-quote").unwrap().text, "split");
    h.act("new_text", &json!("p-1"), &json!("Say why three and not two.")).unwrap();
    let tree = redraw(&h, &d);
    let got = press(&h, &tree, "rv-new-save", J::Null);
    assert_eq!(got, ("plan_remark_save", json!({ "id": "p-1", "text": "Say why three and not two." })));
    let acts = intent(&d, got).unwrap();
    assert_eq!(one_call(&acts).body, json!({ "kind": "comment", "target": "note", "quote": "split", "range": { "start": 4, "end": 9 }, "text": "Say why three and not two." }));
    run_all(&mut d, acts);
    assert!(d[UI]["remark_new"]["p-1"].is_null(), "the field closes");
    let rid = d[REVIEW]["review"]["drafts"][1]["id"].as_str().unwrap().to_string();
    assert_eq!(d[UI]["mark_keys"]["p-1"][&rid], "rv-note-b3", "the block it was made on, to paint it");
    let tree = redraw(&h, &d);
    let doc = find_key(&tree, "rv-doc").unwrap();
    assert!(doc.marks.iter().any(|m| m.key == "rv-note-b3" && (m.from, m.to) == (4, 9)), "{:?}", doc.marks);
    // A selection outside the plan's text names no element.
    assert!(intent(&d, ("plan_remark", json!({ "kind": "remove", "key": "rv-none", "quote": "" }))).unwrap_err().contains("Select words of the plan"));
}

/// Rule: an element's own Remark drafts a remark on the whole element
/// (no quote); a draft is edited and deleted through its intents until it
/// is sent; drafts are the daemon's, so closing the dialog and opening it
/// again shows them.
#[test]
fn an_elements_remark_and_a_drafts_edit_and_delete_go_through_the_daemon() {
    let mut d = fixture("plan-review-drafts");
    let (h, tree) = review_screen(&d);
    let got = press(&h, &tree, "pt-3-remark", json!("split"));
    assert_eq!(got, ("plan_remark", json!({ "id": "p-1", "kind": "split", "target": "thread:docs-update" })));
    let acts = intent(&d, got).unwrap();
    assert_eq!(one_call(&acts).body, json!({ "kind": "split", "target": "thread:docs-update" }));
    run_all(&mut d, acts);
    assert_eq!(d[REVIEW]["review"]["drafts"].as_array().unwrap().len(), 6);
    // An element of another plan, or none: refused.
    assert!(intent(&d, ("plan_remark", json!({ "id": "p-1", "kind": "split", "target": "thread:nope" }))).unwrap_err().contains("not an element"));
    // Edit r2's words.
    let tree = redraw(&h, &d);
    let e = find_key(&tree, "rv-r-r2-edit").expect("Edit on a draft");
    h.act(e.on.as_deref().unwrap(), &e.arg, &J::Null).unwrap();
    let tree = redraw(&h, &d);
    let field = find_key(&tree, "rv-r-r2-text").expect("its words in a field");
    assert_eq!(field.kind, crate::luau::Kind::Textarea);
    h.act("redit_text", &field.arg, &json!("keep it two releases")).unwrap();
    let tree = redraw(&h, &d);
    let got = press(&h, &tree, "rv-r-r2-save", J::Null);
    assert_eq!(got, ("plan_remark_edit", json!({ "id": "p-1", "remark": "r2", "text": "keep it two releases" })));
    let acts = intent(&d, got).unwrap();
    assert_eq!((one_call(&acts).path.as_str(), &one_call(&acts).body), ("/api/plans/p-1/remarks/r2", &json!({ "text": "keep it two releases" })));
    run_all(&mut d, acts);
    let r2 = d[REVIEW]["review"]["drafts"].as_array().unwrap().iter().find(|r| r["id"] == "r2").cloned().unwrap();
    assert_eq!(r2["text"], "keep it two releases");
    // Delete r3.
    let tree = redraw(&h, &d);
    let got = press(&h, &tree, "rv-r-r3-drop", J::Null);
    let acts = intent(&d, got).unwrap();
    assert_eq!(one_call(&acts).path, "/api/plans/p-1/remarks/r3/drop");
    run_all(&mut d, acts);
    assert!(!d[REVIEW]["review"]["drafts"].as_array().unwrap().iter().any(|r| r["id"] == "r3"));
    // Closed and opened again: the daemon's drafts, as left.
    let mut again = d.clone();
    again[REVIEW] = J::Null;
    let acts = run_all(&mut again, intent(&d, ("plan_review", json!({ "id": "p-1" }))).unwrap());
    assert!(acts.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == "plan-review")));
    assert_eq!(again[REVIEW]["review"]["drafts"], d[REVIEW]["review"]["drafts"]);
    let tree = redraw(&h, &again);
    for k in ["rv-r-r1", "rv-r-r2", "rv-r-r4", "rv-r-r6"] {
        assert!(find_key(&tree, k).is_some(), "{k} drawn again");
    }
}

/// Rule: Ask for changes sends the round (the general comment as typed
/// saved first); the dialog then says "Changes asked, waiting for v2" and
/// offers Refuse only: no Approve, no remark. Approving such a plan is
/// refused before any dialog, and by the daemon.
#[test]
fn asking_for_changes_sends_the_round_and_leaves_refuse_only() {
    let mut d = fixture("plan-review-drafts");
    let (h, tree) = review_screen(&d);
    let ask = find_key(&tree, "rv-ask").unwrap();
    assert!(!ask.disabled && ask.variant.as_deref() == Some("primary") && ask.text == "Ask for changes (5)", "{ask:?}");
    assert_eq!(find_key(&tree, "plan-approve").unwrap().variant.as_deref(), Some("neutral"), "Approve is no longer the primary");
    // A new general comment typed: saved, then the round.
    h.act("comment_text", &json!("p-1"), &json!("Smaller steps, please.")).unwrap();
    let got = press(&h, &tree, "rv-ask", J::Null);
    assert_eq!(got, ("plan_ask_changes", json!({ "id": "p-1", "comment": "Smaller steps, please." })));
    let acts = intent(&d, got).unwrap();
    assert_eq!(one_call(&acts).path, "/api/plans/p-1/remarks", "the comment first");
    let seen = run_all(&mut d, acts);
    let paths: Vec<&str> = seen.iter().filter_map(|a| if let Action::Call(c) = a { Some(c.path.as_str()) } else { None }).collect();
    assert_eq!(paths, ["/api/plans/p-1/ask_changes", "/api/plans/p-1/remarks"], "the round once the comment is saved");
    assert!(seen.iter().any(|a| matches!(a, Action::Notice { text, error: false, .. } if text.starts_with("Changes asked on v1: 5 remarks sent to the lead"))), "{seen:?}");
    assert_eq!(d["plans"][0]["state"], "changes_asked");
    let rv = &d[REVIEW]["review"];
    assert_eq!((rv["drafts"].as_array().unwrap().len(), rv["rounds"][0]["remarks"].as_array().unwrap().len()), (0, 5), "{rv}");
    let global = rv["rounds"][0]["remarks"].as_array().unwrap().iter().find(|r| r["kind"] == "global").cloned().unwrap();
    assert_eq!(global["text"], "Smaller steps, please.", "the comment as typed replaced the one saved");
    // The dialog now.
    let tree = redraw(&h, &d);
    assert_eq!(find_key(&tree, "rv-waiting").unwrap().text, "Changes asked, waiting for v2");
    assert!(find_key(&tree, "plan-refuse").is_some());
    for k in ["plan-approve", "rv-ask", "rv-comment", "plan-variant", "pt-1-remark", "pt-1-edit"] {
        assert!(find_key(&tree, k).is_none(), "{k} is gone");
    }
    assert!(find_key(&tree, "rv-doc").unwrap().selection_menu.is_none(), "no remark on a selection");
    assert!(find_key(&tree, "rv-round-1").is_some() && find_key(&tree, "rv-r-r1").is_some(), "the remarks sent");
    // Approve: refused here, and by the daemon.
    let e = run(&d, "plan_approve", json!({ "id": "p-1" })).unwrap_err();
    assert!(e.contains("waits for the lead's next version: you asked for changes"), "{e}");
    let body = model::approve_body(&model::draft_of(&d["plans"][0]));
    let (code, v) = answer_from(&mut d, "POST", "/api/plans/p-1/approve", &body, &mut |_, _| {});
    assert!(code >= 400 && v["error"].as_str().unwrap().contains("changes were asked"), "{code} {v}");
    assert!(intent(&d, ("plan_remark", json!({ "id": "p-1", "kind": "split", "target": "thread:docs-update" }))).unwrap_err().contains("you asked for changes"));
    // Nothing left to send: refused in words.
    let f = fixture("plan-review-note");
    assert!(intent(&f, ("plan_ask_changes", json!({ "id": "p-1" }))).unwrap_err().starts_with("No remark to send"));
    // Refuse stays: accepted on a plan waiting for its next version.
    let tree = redraw(&h, &d);
    let got = press(&h, &tree, "plan-refuse", J::Null);
    assert_eq!(got.0, "plan_refuse");
    let acts = intent(&d, got).unwrap();
    let seen = run_all(&mut d, acts);
    assert!(seen.contains(&Action::CloseModal), "{seen:?}");
    assert_eq!(d["plans"][0]["state"], "refused");
}

/// Rule: Approve and start keeps the core's confirmation and what it
/// lists; the note to the lead typed beside it goes with the approval and
/// the dialog says it; remarks not sent are said, and a box must be ticked
/// before Approve works ("N remarks not sent will be dropped"). A note
/// over the daemon's limit is refused, not cut.
#[test]
fn approving_with_a_note_says_it_and_unsent_remarks_are_confirmed_first() {
    let view = json!({ "ok": true, "open": 1, "max": 9, "threads": [] });
    let d = fixture("plan-review-drafts");
    let (h, tree) = review_screen(&d);
    h.act("approval_note_text", &J::Null, &json!("Go ahead; keep me posted on rounding.")).unwrap();
    let got = press(&h, &tree, "plan-approve", J::Null);
    assert_eq!(got, ("plan_approve", json!({ "id": "p-1", "note": "Go ahead; keep me posted on rounding." })));
    let p = prepare(intent(&d, got).unwrap());
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &view).unwrap();
    assert_eq!(c.title, "Approve the plan of web-app?");
    assert_eq!(c.call.body["note"], "Go ahead; keep me posted on rounding.");
    assert!(c.lines.iter().any(|l| l == "Your note to the lead, sent with the approval: Go ahead; keep me posted on rounding."), "{:?}", c.lines);
    let drop = c.lines.iter().find(|l| l.contains("not sent will be dropped")).expect("the drafts are said");
    assert!(drop.starts_with("5 remarks not sent will be dropped"), "{drop}");
    assert_eq!(c.ack.as_deref(), Some("Drop 5 remarks not sent"), "ticked before Approve works");
    assert!(c.preview.is_some() && c.lines.iter().any(|l| l.starts_with("Starts 3 new Claude sessions")), "the rest of the dialog as before");
    // No note, no draft: neither line, no box; the body as before.
    let f = fixture("plan-review-note");
    let p = prepare(run(&f, "plan_approve", json!({ "id": "p-1" })).unwrap());
    let c = (p.build)(&Ctx { data: &f }, &p.asked, &view).unwrap();
    assert!(c.call.body.get("note").is_none() && c.ack.is_none(), "{c:?}");
    assert!(!c.lines.iter().any(|l| l.contains("note to the lead") || l.contains("not sent")), "{:?}", c.lines);
    // A general comment typed and not saved counts as one.
    let p = prepare(run(&f, "plan_approve", json!({ "id": "p-1", "comment": "Fine by me." })).unwrap());
    let c = (p.build)(&Ctx { data: &f }, &p.asked, &view).unwrap();
    assert_eq!(c.ack.as_deref(), Some("Drop 1 remark not sent"));
    // Over the limit: refused before the dialog.
    let long = "a".repeat(model::NOTE_MAX + 1);
    let e = run(&f, "plan_approve", json!({ "id": "p-1", "note": long })).unwrap_err();
    assert!(e.contains("2001 characters, over the limit of 2000"), "{e}");
    // The stand-in keeps the note, as the daemon does.
    let mut s = f.clone();
    let mut body = model::approve_body(&model::draft_of(&s["plans"][0]));
    body["note"] = json!("Go ahead.");
    let (code, v) = answer_from(&mut s, "POST", "/api/plans/p-1/approve", &body, &mut |_, _| {});
    assert_eq!((code, v["plan"]["approval_note"].as_str()), (200, Some("Go ahead.")), "{v}");
}

/// Rule: a second version opens with the switch (v1, v2), the change
/// line, the fields changed drawn with their changes (added green,
/// removed red), the threads added and removed marked, each remark sent
/// with its outcome and the lead's answer; v1 reads as it was; Hide
/// changes draws the version plain. Past five versions the earlier ones
/// are in a menu.
#[test]
fn a_second_version_shows_its_changes_and_the_answers_and_v1_as_it_was() {
    let mut d = fixture("plan-review-v2");
    let (h, tree) = review_screen(&d);
    assert!(find_key(&tree, "rv-version-1").is_some() && find_key(&tree, "rv-version-2").is_some());
    assert!(find_key(&tree, "rv-earlier").is_none());
    assert_eq!(find_key(&tree, "rv-changes-line").unwrap().text, "1 thread added, 1 removed, 4 fields changed");
    // Changed, added and removed threads start unfolded; the unchanged one collapsed.
    for (k, open) in [("pt-1", true), ("pt-2", true), ("pt-3", true), ("pt-4", false)] {
        assert_eq!(find_key(&tree, &format!("{k}-summary")).is_none(), open, "{k} unfolded: {open}");
    }
    assert_eq!(find_key(&tree, "pt-4-name").unwrap().text, "web-copy");
    assert!(all_text(find_key(&tree, "pt-removed-docs-update").unwrap()).contains("Document the v2 routes"), "the removed thread unfolded");
    let doc = find_key(&tree, "rv-doc").unwrap();
    let goal = find_key(&tree, "pt-1-goal-d").expect("api-routes' goal with its changes");
    assert!(goal.text.contains("keep") && goal.text.contains("remove"), "both runs drawn: {}", goal.text);
    let tone = |q: &str| doc.marks.iter().find(|m| m.key == "pt-1-goal-d" && m.quote == q).map(|m| m.tone.as_str());
    assert_eq!((tone("keep"), tone("remove")), (Some("red"), Some("green")));
    for m in doc.marks.iter().filter(|m| m.key.ends_with("-d")) {
        let t = find_key(&tree, &m.key).unwrap_or_else(|| panic!("{}", m.key));
        assert_eq!(t.text.get(m.from..m.to), Some(m.quote.as_str()), "{m:?}");
    }
    // A changed passage reads: its removed words together, then its added
    // ones, a space between, nothing touching; a word changed only in
    // punctuation is one removed and one added.
    let summary = find_key(&tree, "rv-summary-d").expect("the summary with its changes");
    assert_eq!(
        summary.text,
        "Orders v2: the API returns totals in cents, cents and the page shows them, them; the guide documents the new routes. is updated after the merge."
    );
    let tone = |k: &str, q: &str| doc.marks.iter().find(|m| m.key == k && m.quote == q).map(|m| m.tone.as_str());
    assert_eq!(tone("rv-summary-d", "documents the new routes."), Some("red"));
    assert_eq!(tone("rv-summary-d", "is updated after the merge."), Some("green"));
    assert_eq!((tone("rv-summary-d", "them,"), tone("rv-summary-d", "them;")), (Some("red"), Some("green")));
    let runs = |w: J| model::group_changes(w.as_array().unwrap());
    assert_eq!(
        runs(json!([{ "op": "same", "text": "Ship the" }, { "op": "removed", "text": "API." }, { "op": "added", "text": "api;" }, { "op": "same", "text": "then" }])),
        [json!({ "op": "same", "text": "Ship the" }), json!({ "op": "gap", "text": " " }), json!({ "op": "removed", "text": "API." }), json!({ "op": "gap", "text": " " }), json!({ "op": "added", "text": "api;" }), json!({ "op": "gap", "text": " " }), json!({ "op": "same", "text": "then" })],
        "case and punctuation: one removed, one added, nothing touching"
    );
    // The screen draws what the model maps: every text drawn with its
    // changes is the model's runs, end to end.
    let rv = model::review(&d, "p-1").expect("the review");
    let p = model::plan(&d, "p-1").expect("the plan");
    let mut seen = 0;
    for key in all_keys(&tree).into_iter().filter(|k| k.ends_with("-d")) {
        let Some((f, true)) = model::text_field(&key) else { continue };
        let w = model::field_words(&rv["diff"], p, f).unwrap_or_else(|| panic!("{key}"));
        let drawn: String = w.iter().filter_map(|r| r["text"].as_str()).collect();
        assert_eq!(find_key(&tree, &key).unwrap().text, drawn, "{key}");
        seen += 1;
    }
    assert!(seen >= 3, "summary, a goal, a scope: {seen}");
    // A remark on words drawn with their changes takes the new version's
    // words and range: a selection over removed words keeps only the kept.
    let goal = find_key(&tree, "pt-1-goal-d").unwrap().text.clone();
    let new_goal = p["threads"][0]["goal"].as_str().unwrap();
    let (a, b) = (goal.find("remove the float").unwrap(), goal.len());
    let acts = intent(&d, ("plan_remark", json!({ "kind": "unclear", "key": "pt-1-goal-d", "from": a, "to": b, "quote": &goal[a..b] }))).unwrap();
    let start = new_goal.find("remove the float").unwrap();
    assert_eq!(&new_goal[start..], "remove the float field.");
    assert_eq!(
        one_call(&acts).body,
        json!({ "kind": "unclear", "target": "thread:api-routes:goal", "quote": "remove the float field.", "range": { "start": start, "end": new_goal.len() } })
    );
    let all = all_text(&tree);
    assert!(all.contains("+ thread api-tests") && all.contains("− thread docs-update") && all.contains("new in v2"), "{all}");
    assert!(find_key(&tree, "pt-removed-docs-update").is_some());
    let o = find_key(&tree, "rv-r-r3-outcome").unwrap();
    assert_eq!(o.text, "Partly");
    assert!(find_key(&tree, "rv-r-r4-answer").unwrap().text.starts_with("Lead: Not split"));
    assert!(find_key(&tree, "plan-approve").is_some() && find_key(&tree, "rv-comment").is_some(), "v2 is answered as v1 was");
    // Hide changes: the version as it reads.
    h.act("changes", &json!({ "id": "p-1", "v": 2, "show": false }), &J::Null).unwrap();
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-1-goal-d").is_none() && find_key(&tree, "pt-1-goal").is_some());
    h.act("changes", &json!({ "id": "p-1", "v": 2, "show": true }), &J::Null).unwrap();
    // v1: as it was, its remarks, no answer offered on it.
    let tree = redraw(&h, &d);
    let got = press(&h, &tree, "rv-version-1", J::Null);
    assert_eq!(got, ("plan_review_version", json!({ "id": "p-1", "version": 1 })));
    let acts = intent(&d, got).unwrap();
    run_all(&mut d, acts);
    let tree = redraw(&h, &d);
    let v1 = &d[REVIEW]["review"]["versions"][0];
    assert_eq!(find_key(&tree, "pt-3-name").unwrap().text, v1["threads"][2]["name"].as_str().unwrap());
    assert!(find_key(&tree, "rv-changes").is_none(), "v1 has no version before it");
    assert!(find_key(&tree, "rv-older").is_some() && find_key(&tree, "plan-variant").is_none());
    assert!(find_key(&tree, "rv-r-r1").is_some(), "the remarks made on v1");
    // Back to v2.
    let acts = intent(&d, ("plan_review_version", json!({ "id": "p-1", "version": 2 }))).unwrap();
    run_all(&mut d, acts);
    assert!(d[UI]["review_version"]["p-1"].is_null());
    assert!(intent(&d, ("plan_review_version", json!({ "id": "p-1", "version": 3 }))).unwrap_err().contains("no version 3"));
    // Seven versions: v3 to v7 shown, v1 and v2 in the menu.
    let mut many = fixture("plan-review-v2");
    let rv = &mut many[REVIEW]["review"];
    let last = rv["versions"][1].clone();
    let mut vs = vec![rv["versions"][0].clone()];
    for n in 2..=7 {
        let mut v = last.clone();
        v["n"] = json!(n);
        vs.push(v);
    }
    rv["versions"] = json!(vs);
    rv["version"] = json!(7);
    rv["diff"]["from"] = json!(6);
    rv["diff"]["to"] = json!(7);
    let (_, tree) = review_screen(&many);
    let menu = find_key(&tree, "rv-earlier").expect("earlier");
    let ids: Vec<&str> = menu.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["1", "2"]);
    assert!((3..=7).all(|n| find_key(&tree, &format!("rv-version-{n}")).is_some()));
    assert!(find_key(&tree, "rv-version-2").is_none());
}

/// Rule: the review answers the pointer and the keyboard. The general
/// comment has the keyboard as the dialog opens; a drag of the pointer on a
/// thread's goal selects it and opens the remark menu, the first drag;
/// Escape closes that menu first and the dialog last; the chord
/// (Cmd+Shift+R, Ctrl+Shift+R off the Mac) opens the menu again, its first
/// item focused. Tab walks the plan, the remarks and then the four answers,
/// in order (Refuse, Later, Approve and start, Ask for changes).
#[test]
fn the_review_answers_tab_escape_and_the_selection_chord() {
    use crate::shell::{view as shell_view, App, Args};
    let path = format!("{}/fixtures/threads/plan-review-drafts.json", env!("CARGO_MANIFEST_DIR"));
    let a = App::new(Args { fixture: Some(path.into()), ..Default::default() });
    let mut rt = rune::Runtime::new(a, shell_view, (1440.0, 1200.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.set_system_reduced_motion(true);
    crate::test_support::settle(&mut rt);
    assert_eq!(rt.state.feats.modal.as_ref().map(|m| m.0.as_str()), Some("plan-review"));
    let frames = |rt: &mut rune::Runtime<App>| (0..3).for_each(|_| { rt.frame(0.016); });
    let plain = |k: rune::Key| rune::KeyEvent { key: k, mods: rune::Mods::default() };
    let focused = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
    assert_eq!(focused(&rt).as_deref(), Some("rv-comment"), "the general comment has the keyboard");
    // A click on api-routes' collapsed header unfolds it.
    assert!(rt.presented("pt-1-goal").is_none(), "collapsed");
    let (r, _) = rt.presented("pt-1-summary").expect("its summary");
    rt.pointer_down(r[0] + 4.0, r[1] + r[3] / 2.0);
    rt.pointer_up(r[0] + 4.0, r[1] + r[3] / 2.0);
    crate::test_support::settle(&mut rt);
    // A drag on api-routes' goal: selected, its menu over it.
    let (r, _) = rt.presented("pt-1-goal").expect("api-routes' goal in view");
    let (x0, y0) = (r[0] + 1.0, r[1] + 8.0);
    rt.pointer_down(x0, y0);
    for i in 1..=8 {
        rt.pointer_move(x0 + 6.0 * i as f32, y0);
        rt.frame(0.016);
    }
    rt.pointer_up(x0 + 48.0, y0);
    frames(&mut rt);
    let sel = rt.selected_text().unwrap_or_default();
    assert!(!sel.is_empty() && "Return order".starts_with(sel.as_str()), "the drag selected the goal's first words: {sel:?}");
    assert!(rt.find("rv-doc-selmenu").is_some(), "the menu over the selection");
    // Escape closes the menu, not the dialog. (The keyboard goes back to the
    // comment, and Rune clears a selection when a field takes the keyboard.)
    rt.key(plain(rune::Key::Escape));
    frames(&mut rt);
    assert!(rt.find("rv-doc-selmenu").is_none() && rt.state.feats.modal.is_some(), "Escape closes the menu, not the dialog");
    // With a button holding the keyboard, the selection outlives its menu:
    // Escape leaves it, the chord opens the menu again.
    rt.key(plain(rune::Key::Tab));
    frames(&mut rt);
    assert_ne!(focused(&rt).as_deref(), Some("rv-comment"));
    rt.pointer_down(x0, y0);
    for i in 1..=8 {
        rt.pointer_move(x0 + 6.0 * i as f32, y0);
        rt.frame(0.016);
    }
    rt.pointer_up(x0 + 48.0, y0);
    frames(&mut rt);
    assert!(rt.find("rv-doc-selmenu").is_some());
    let sel = rt.selected_text().unwrap_or_default();
    assert!(sel.starts_with("Return"), "{sel:?}");
    rt.key(plain(rune::Key::Escape));
    frames(&mut rt);
    assert!(rt.find("rv-doc-selmenu").is_none());
    assert_eq!(rt.selected_text().as_deref(), Some(sel.as_str()), "the selection stays");
    let mac = cfg!(target_os = "macos");
    rt.key(rune::KeyEvent { key: rune::Key::Command('R'), mods: rune::Mods { cmd: true, logo: mac, ctrl: !mac, shift: true, alt: false } });
    frames(&mut rt);
    assert!(rt.find("rv-doc-selmenu").is_some(), "the chord opens the menu");
    assert_eq!(focused(&rt).as_deref(), Some("rv-doc-selmenu-comment"), "its first item has the keyboard");
    rt.key(plain(rune::Key::Escape)); // the keyboard back on rv-r-r1-edit, where Tab left it
    frames(&mut rt);
    assert!(rt.find("rv-doc-selmenu").is_none() && rt.state.feats.modal.is_some());
    // Tab: round the dialog, the four answers in order.
    let mut seen: Vec<String> = vec![];
    for _ in 0..200 {
        rt.key(plain(rune::Key::Tab));
        frames(&mut rt);
        if let Some(k) = focused(&rt) {
            if seen.last() != Some(&k) {
                seen.push(k);
            }
        }
        if seen.iter().any(|k| k == "rv-ask") && seen.iter().any(|k| k == "pt-1-remark") && seen.last().is_some_and(|k| k == "pt-1-remark") {
            break;
        }
    }
    let at = |k: &str| seen.iter().rposition(|x| x == k).unwrap_or_else(|| panic!("Tab never reached {k}: {seen:?}"));
    let order = ["rv-r-r1-drop", "plan-note", "plan-refuse", "plan-later", "rv-approval-note", "plan-approve", "rv-ask"];
    assert!(order.windows(2).all(|w| at(w[0]) < at(w[1])), "{seen:?}");
    assert!(seen.iter().any(|k| k == "plan-variant"), "round to the plan: {seen:?}");
    // Then Escape closes the dialog.
    rt.key(plain(rune::Key::Escape));
    frames(&mut rt);
    assert!(rt.state.feats.modal.is_none(), "then the dialog");
}

/// Rule (the person's, T-57: "the plan cannot be read at a glance"): each
/// thread's card starts collapsed to one line: the goal's first sentence
/// (cut at a word near 160 characters, never inside one), the model and
/// the effort ("Default" for none), the repository when the workspace has
/// several, how much it owns, and its remarks' count in their tone. A press
/// on its header, or Space, unfolds it to the whole card and folds it
/// again; Expand all and Collapse all do every card; Edit, a Remark item
/// and its remark pressed in the remarks column unfold it (the last brings
/// it into view). The state is the feature's, kept across closing and
/// opening the dialog, and never sent to the daemon.
#[test]
fn thread_cards_start_collapsed_and_unfold_by_press_key_remark_or_edit() {
    let mut d = fixture("plan-review-drafts");
    // Three goals: one short sentence (the lead's), a long first sentence,
    // none ending (with a list's number and an abbreviation, which do not end one).
    let short = d["plans"][0]["threads"][0]["goal"].as_str().unwrap().to_string();
    let long = "Return order totals as integer cents in every route of the orders API, including the list, the detail, the export and the webhook payloads sent to partners when an order changes. Then the rest.";
    let flat = "1. rewrite the docs, e.g. the v2 routes\nfor each route   with a request and its answer";
    for (i, g) in [(1, long), (2, flat)] {
        d["plans"][0]["threads"][i]["goal"] = json!(g);
        d[REVIEW]["review"]["versions"][0]["threads"][i]["goal"] = json!(g);
    }
    let (h, tree) = review_screen(&d);
    let text = |t: &Node, k: &str| find_key(t, k).unwrap_or_else(|| panic!("no {k}")).text.clone();
    assert_eq!(text(&tree, "pt-1-summary"), short, "one short sentence: whole");
    assert_eq!(
        text(&tree, "pt-2-summary"),
        "Return order totals as integer cents in every route of the orders API, including the list, the detail, the export and the webhook payloads sent to partners…",
        "a long first sentence: cut at a word"
    );
    assert_eq!(text(&tree, "pt-3-summary"), "1. rewrite the docs, e.g. the v2 routes for each route with a request and its answer", "no sentence end: the goal on one line");
    assert_eq!(text(&tree, "pt-1-facts"), "api · Sonnet 5.5 · effort high", "the repository (three in the workspace), the model, the effort");
    assert_eq!(text(&tree, "pt-3-facts"), "docs · Default · effort Default", "none chosen: Default");
    assert_eq!(text(&tree, "pt-1-owns"), "Owns 2");
    for i in 1..=3 {
        for part in ["goal", "scope", "model", "effort", "remove"] {
            assert!(find_key(&tree, &format!("pt-{i}-{part}")).is_none(), "pt-{i}: collapsed, no {part}");
        }
        for part in ["remark", "edit"] {
            assert!(find_key(&tree, &format!("pt-{i}-{part}")).is_some(), "pt-{i}: its {part} while collapsed");
        }
        // Remarks drafted on each thread (r2, r3, r4): counted, amber (not sent).
        let r = find_key(&tree, &format!("pt-{i}-remarks")).unwrap_or_else(|| panic!("pt-{i}: its remarks counted"));
        assert_eq!((r.text.as_str(), r.variant.as_deref()), ("1 remark", Some("amber")), "pt-{i}");
    }
    // Sent remarks: blue.
    let (_, sent) = review_screen(&fixture("plan-changes-asked"));
    assert_eq!(find_key(&sent, "pt-1-remarks").and_then(|r| r.variant.clone()).as_deref(), Some("blue"), "sent remarks in their tone");
    // A press on the header unfolds the card, nothing sent to the daemon.
    let fold = |d: &mut J, got: (&'static str, J)| {
        let acts = intent(d, got).unwrap();
        assert!(calls(&acts).is_empty(), "never sent: {acts:?}");
        run_all(d, acts)
    };
    let got = press(&h, &tree, "pt-2-head", J::Null);
    assert_eq!(got, ("plan_review_fold", json!({ "id": "p-1", "version": 1, "thread": "web-page", "open": true })));
    fold(&mut d, got);
    assert_eq!(d[UI]["review_open"]["p-1"], json!({ "1:web-page": true }));
    let tree = redraw(&h, &d);
    assert_eq!(text(&tree, "pt-2-goal"), long, "unfolded: the goal in full");
    for part in ["scope", "model", "effort", "remove", "remark", "edit"] {
        assert!(find_key(&tree, &format!("pt-2-{part}")).is_some(), "pt-2 unfolded: its {part}");
    }
    assert!(find_key(&tree, "pt-2-summary").is_none() && find_key(&tree, "pt-1-goal").is_none(), "only that card");
    // Space (with the keyboard on the header) folds it again.
    let head = find_key(&tree, "pt-2-head").unwrap();
    let got = asks(&h, head.on_space.as_deref().expect("Space folds it"), &head.arg, J::Null);
    assert_eq!(got.1["open"], false);
    fold(&mut d, got);
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-2-summary").is_some(), "folded again");
    // Expand all, then one folded, then Collapse all.
    let got = press(&h, &tree, "plan-expand-all", J::Null);
    assert_eq!(got, ("plan_review_fold", json!({ "id": "p-1", "version": 1, "open": true })));
    fold(&mut d, got);
    let tree = redraw(&h, &d);
    assert!((1..=3).all(|i| find_key(&tree, &format!("pt-{i}-goal")).is_some()), "every card unfolded");
    fold(&mut d, press(&h, &tree, "pt-1-head", J::Null));
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-1-summary").is_some() && find_key(&tree, "pt-2-goal").is_some(), "one folded among the unfolded");
    fold(&mut d, press(&h, &tree, "plan-collapse-all", J::Null));
    assert_eq!(d[UI]["review_open"]["p-1"], json!({ "1:*": false }), "the single choices replaced");
    let tree = redraw(&h, &d);
    assert!((1..=3).all(|i| find_key(&tree, &format!("pt-{i}-summary")).is_some()), "every card collapsed");
    // Edit unfolds the card, which stays unfolded once done.
    let got = press(&h, &tree, "pt-3-edit", J::Null);
    assert_eq!(got, ("plan_review_fold", json!({ "id": "p-1", "version": 1, "thread": "docs-update", "open": true })));
    fold(&mut d, got);
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-3-edit-goal").is_some(), "the goal in its field");
    let done = find_key(&tree, "pt-3-edit").unwrap();
    h.act(done.on.as_deref().unwrap(), &done.arg, &J::Null).unwrap();
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-3-goal").is_some(), "unfolded after Done");
    // A Remark item on a collapsed card unfolds it.
    fold(&mut d, press(&h, &tree, "plan-collapse-all", J::Null));
    let tree = redraw(&h, &d);
    let acts = intent(&d, press(&h, &tree, "pt-1-remark", json!("unclear"))).unwrap();
    assert_eq!(one_call(&acts).body, json!({ "kind": "unclear", "target": "thread:api-routes" }));
    run_all(&mut d, acts);
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-1-goal").is_some() && find_key(&tree, "pt-2-summary").is_some(), "its card unfolded, the others not");
    assert_eq!(text(&tree, "rv-to-send"), "6 to send");
    // A remark pressed in the column: its card unfolds and comes into view.
    fold(&mut d, press(&h, &tree, "plan-collapse-all", J::Null));
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "rv-r-r1-at").is_none(), "a remark on the note names no card");
    let got = press(&h, &tree, "rv-r-r3-at", J::Null);
    assert_eq!(got, ("plan_review_fold", json!({ "id": "p-1", "version": 1, "thread": "web-page", "open": true, "reveal": "pt-2" })));
    let seen = fold(&mut d, got);
    assert!(seen.contains(&Action::ScrollIntoView("pt-2".into())), "{seen:?}");
    let tree = redraw(&h, &d);
    assert!(find_key(&tree, "pt-2-goal").is_some(), "unfolded");
    assert!(intent(&d, ("plan_review_fold", json!({ "id": "p-1", "version": 1, "thread": "x", "open": true, "reveal": "rv-doc" }))).unwrap_err().contains("not a thread's card"));
    assert!(intent(&d, ("plan_review_fold", json!({ "id": "p-1", "version": 2, "open": true }))).unwrap_err().contains("no version 2"));
    // Closed and opened again (a new screen, the review read again): as left.
    let mut again = d.clone();
    again[REVIEW] = J::Null;
    run_all(&mut again, intent(&d, ("plan_review", json!({ "id": "p-1" }))).unwrap());
    let (_, tree) = review_screen(&again);
    assert!(find_key(&tree, "pt-2-goal").is_some() && find_key(&tree, "pt-1-summary").is_some(), "the person's folds kept");
    // Settled: forgotten.
    let call = Call::post("/api/plans/p-1/refuse", json!({}), "refuse").tag("refuse:p-1");
    let acts = on_answer(&Ctx { data: &d }, &call, Ok((200, json!({ "ok": true }))));
    apply(&mut d, &acts);
    assert!(d[UI]["review_open"]["p-1"].is_null(), "forgotten once refused");
}
