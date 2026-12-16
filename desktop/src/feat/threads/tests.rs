use super::*;
use crate::feat::answer_from;

fn fixture(name: &str) -> J {
    let p = crate::fixture::dir().join("threads").join(format!("{name}.json"));
    let f: J = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let mut d = f["daemon"].clone();
    // What the core adds: `app` (two panes, the first on web-app's main session).
    d["app"] = json!({ "selected": "web-app", "layout": { "panes": 2, "split": "columns" }, "modal": null,
        "panes": [ { "index": 1, "sandbox": "web-app", "mode": "agent", "thread": null, "focused": true, "status": "connected" },
                   { "index": 2, "sandbox": null, "mode": "agent", "thread": null, "focused": false, "status": "empty" } ] });
    d
}

use crate::test_support::asked_checked as asked;

fn run(data: &J, name: &'static str, args: J) -> Result<Vec<Action>, String> {
    act(&Ctx { data }, &asked(name, args))
}

/// Applies the `Set`s of a batch of actions to `data`, as the core does.
fn apply(data: &mut J, acts: &[Action]) {
    for a in acts {
        if let Action::Set { key, value } = a {
            data[key.as_str()] = value.clone();
        }
    }
}

fn prepare(v: Vec<Action>) -> Prepare {
    assert_eq!(v.len(), 1, "{v:?}");
    match v.into_iter().next().unwrap() {
        Action::Prepare(p) => *p,
        a => panic!("not a prepare: {a:?}"),
    }
}

fn confirm(v: Vec<Action>) -> Confirm {
    assert_eq!(v.len(), 1, "{v:?}");
    match v.into_iter().next().unwrap() {
        Action::Confirm(c) => *c,
        a => panic!("not a confirm: {a:?}"),
    }
}

fn spec(name: &str) -> &'static Spec {
    INTENTS.iter().find(|s| s.name == name).unwrap()
}

#[test]
fn approving_merging_and_closing_only_ever_open_the_core_dialog() {
    let pending = fixture("plan-pending");
    let merge = fixture("merge-proposed");
    let basic = fixture("basic");
    for (data, name, args) in [
        (&pending, "plan_approve", json!({ "id": "p-1" })),
        (&merge, "plan_merge", json!({ "id": "p-1" })),
        (&basic, "thread_close", json!({ "sandbox": "web-app", "thread": "t1" })),
        (&basic, "remote_login", json!({ "sandbox": "web-app" })),
    ] {
        assert!(matches!(spec(name).risk, Risk::Approval(_)), "{name} must be risk Approval");
        let v = run(data, name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.len(), 1, "{name}: {v:?}");
        assert!(matches!(v[0], Action::Confirm(_) | Action::Prepare(_)), "{name}: {v:?}");
    }
    // Nothing else reaches those routes: no Direct intent of this feature
    // calls approve or merge, whatever its arguments.
    for s in INTENTS.iter().filter(|s| matches!(s.risk, Risk::Direct)) {
        for args in [json!({ "id": "p-1", "sandbox": "web-app", "thread": "t1", "index": 1, "field": "goal", "value": "x", "variant": "split", "on": true, "name": "t9", "kind": "thread", "tab": "board" })] {
            let mut a = Map::new();
            for (k, _, _) in s.args {
                if let Some(v) = args.get(*k) {
                    a.insert(k.to_string(), v.clone());
                }
            }
            for x in act(&Ctx { data: &pending }, &Asked { name: s.name, args: a }).unwrap_or_default() {
                if let Action::Call(c) = x {
                    assert!(!c.path.contains("/approve") && !c.path.contains("/merge") && !c.path.ends_with("/close"), "{} calls {}", s.name, c.path);
                }
            }
        }
    }
}

#[test]
fn the_plan_screen_asks_and_never_approves_by_itself() {
    // Every action the plan screen has, pressed: what it returns is intents
    // the core checks; Approve and Merge are only the Approval rows.
    // A pending plan is answered in the review (`plan-review`).
    let mut data = fixture("plan-pending");
    data["app"]["modal"] = json!({ "screen": "plan-review", "arg": "p-1" });
    let dir = std::env::temp_dir().join("sbxw-threads-test-no-overrides");
    let mut s = crate::screen::ScreenState::new("plan-review", &dir, data.clone());
    let got = s.act("approve", &json!("p-1"), &J::Null).expect("intents");
    assert_eq!(got.len(), 1);
    match &got[0] {
        crate::intent::Intent::Feature(a) => assert_eq!(a.name, "plan_approve"),
        i => panic!("{i:?}"),
    }
    data["app"]["modal"] = json!({ "screen": "plans", "arg": "p-1" });
    let mut s = crate::screen::ScreenState::new("plans", &dir, data);
    let got = s.act("merge", &json!("p-1"), &J::Null).expect("intents");
    assert!(matches!(&got[0], crate::intent::Intent::Feature(a) if a.name == "plan_merge"));
}

#[test]
fn the_approval_dialog_lists_the_draft_and_the_sessions_it_starts() {
    let mut data = fixture("plan-pending");
    // The person removes web-orders, edits the docs goal, picks Haiku and a
    // low effort, shares. An effort the daemon does not list is refused.
    assert!(run(&data, "plan_edit", json!({ "id": "p-1", "index": 3, "field": "effort", "value": "turbo" })).unwrap_err().contains("not one of the levels"));
    for (name, args) in [
        ("plan_remove", json!({ "id": "p-1", "index": 2 })),
        ("plan_edit", json!({ "id": "p-1", "index": 2, "field": "goal", "value": "Document the v2 orders API, with curl examples." })),
        ("plan_edit", json!({ "id": "p-1", "index": 2, "field": "model", "value": "claude-haiku-5-5" })),
        ("plan_edit", json!({ "id": "p-1", "index": 2, "field": "effort", "value": "low" })),
        ("plan_variant", json!({ "id": "p-1", "variant": "shared" })),
    ] {
        let acts = run(&data, name, args).unwrap();
        apply(&mut data, &acts);
    }
    let p = prepare(run(&data, "plan_approve", json!({ "id": "p-1" })).unwrap());
    assert_eq!(p.call.path, "/api/sandboxes/web-app/threads", "the core reads the sessions itself");
    let view = json!({ "ok": true, "open": 2, "max": 5, "threads": [ { "name": "t1", "open": true } ] });
    let c = (p.build)(&Ctx { data: &data }, &p.asked, &view).unwrap();
    assert_eq!(c.call.path, "/api/plans/p-1/approve");
    assert_eq!(c.call.body["variant"], "shared");
    let names: Vec<&str> = c.call.body["threads"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["api-routes", "docs"]);
    assert_eq!(c.call.body["threads"][1]["model"], "claude-haiku-5-5");
    assert_eq!((c.call.body["threads"][0]["effort"].as_str(), c.call.body["threads"][1]["effort"].as_str()), (Some("high"), Some("low")), "the lead's, kept, and the person's");
    assert_eq!(c.call.body["threads"][1]["goal"], "Document the v2 orders API, with curl examples.");
    let preview = &c.preview.as_ref().unwrap().text;
    assert!(preview.contains("1. api-routes (Sonnet 5.5, high effort, in api)") && preview.contains("2. docs (Haiku 5.5, low effort)"), "{preview}");
    let all = c.lines.join("\n");
    assert!(all.contains("Removed: web-orders"), "{all}");
    assert!(all.contains("docs: goal edited, model claude-haiku-5-5, effort low"), "{all}");
    assert!(all.contains("Variant: shared instead of split"), "{all}");
    assert!(all.contains("Starts 2 new Claude sessions: web-app has 2 of 5 open now (main, t1), 3 free."), "{all}");
}

#[test]
fn over_the_ceiling_the_dialog_says_how_many_which_and_how_to_free_one() {
    let data = fixture("plan-pending");
    let p = prepare(run(&data, "plan_approve", json!({ "id": "p-1" })).unwrap());
    let view = json!({ "ok": true, "open": 4, "max": 5, "threads": [ { "name": "t1", "open": true }, { "name": "t2", "open": true }, { "name": "s1", "open": true } ] });
    let e = (p.build)(&Ctx { data: &data }, &p.asked, &view).unwrap_err();
    assert!(e.contains("needs 3 new Claude sessions"), "{e}");
    assert!(e.contains("4 sessions are open now (main, t1, t2, s1)"), "{e}");
    assert!(e.contains("1 place is free"), "{e}");
    assert!(e.contains("remove 2 threads from the plan"), "{e}");
    assert!(e.contains("max_agent_sessions"), "{e}");
}

#[test]
fn the_daemon_refusing_the_plan_is_said_in_plain_words_in_the_dialog() {
    let data = fixture("plan-ceiling");
    let call = Call::post("/api/plans/p-1/approve", json!({}), "approve").tag("approve:p-1");
    let msg = "3 new thread(s) and 4 session(s) already open is more than max_agent_sessions = 5. Remove threads, or raise the ceiling in sbxw.toml.";
    let acts = on_answer(&Ctx { data: &data }, &call, Ok((400, json!({ "ok": false, "error": msg }))));
    let mut d = data.clone();
    apply(&mut d, &acts);
    let t = d[UI]["plan_error"]["p-1"].as_str().unwrap();
    assert!(t.contains("4 sessions are open now (main, t1, t2, s1)") && t.contains("1 place is free") && t.contains("close a thread"), "{t}");
    assert!(acts.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == "plan-review")), "back to the review it was approved from");
}

#[test]
fn a_draft_needs_a_named_thread_with_a_goal() {
    let mut data = fixture("plan-pending");
    for _ in 0..3 {
        let acts = run(&data, "plan_remove", json!({ "id": "p-1", "index": 1 })).unwrap();
        apply(&mut data, &acts);
    }
    assert!(run(&data, "plan_approve", json!({ "id": "p-1" })).unwrap_err().contains("at least one thread"));
    let acts = run(&data, "plan_add", json!({ "id": "p-1" })).unwrap();
    apply(&mut data, &acts);
    assert!(run(&data, "plan_approve", json!({ "id": "p-1" })).unwrap_err().contains("Unnamed thread"));
    let acts = run(&data, "plan_edit", json!({ "id": "p-1", "index": 1, "field": "name", "value": "Bad Name" })).unwrap();
    apply(&mut data, &acts);
    assert!(run(&data, "plan_approve", json!({ "id": "p-1" })).unwrap_err().contains("lower-case"));
    // Reset puts it back as proposed.
    let acts = run(&data, "plan_reset", json!({ "id": "p-1" })).unwrap();
    apply(&mut data, &acts);
    assert_eq!(data[UI]["drafts"]["p-1"]["threads"].as_array().unwrap().len(), 3);
}

#[test]
fn closing_a_dirty_thread_needs_its_files_discarded_and_a_refusal_shows_the_daemons_reason() {
    let data = fixture("basic");
    let p = prepare(run(&data, "thread_close", json!({ "sandbox": "web-app", "thread": "t2" })).unwrap());
    assert_eq!(p.call.path, "/api/sandboxes/web-app/threads/t2");
    let st = json!({ "ok": true, "status": { "worktree": "/work/.sbxw-worktrees/t2", "branch": "sbxw/t2", "base": "main", "has_branch": true, "dirty": 2, "ahead": 3 } });
    let c = (p.build)(&Ctx { data: &data }, &p.asked, &st).unwrap();
    assert!(c.danger);
    assert_eq!(c.ack.as_deref(), Some("Discard 2 uncommitted files in it"));
    assert_eq!(c.call.body, json!({ "discard": true, "delete_branch": false }), "commits not in main keep the branch");
    assert!(c.lines.iter().any(|l| l.contains("Branch sbxw/t2 is kept: its 3 commits are not in main")));
    let clean = json!({ "ok": true, "status": { "worktree": "/w/t1", "branch": "sbxw/t1", "base": "main", "has_branch": true, "dirty": 0, "ahead": 0 } });
    let c = (p.build)(&Ctx { data: &data }, &p.asked, &clean).unwrap();
    assert!(c.ack.is_none());
    assert_eq!(c.call.body, json!({ "discard": false, "delete_branch": true }));
    let same = json!({ "ok": true, "status": { "worktree": "/work", "same_worktree": true } });
    assert_eq!((p.build)(&Ctx { data: &data }, &p.asked, &same).unwrap().title, "Close session t2?");
    // The stand-in refuses a dirty close without discard, in the daemon's words, and the notice says them.
    let mut d = fixture("basic");
    d["thread_status_of"] = json!({ "web-app": { "t2": { "dirty": 2 } } });
    let (code, body) = answer_from(&mut d, "POST", "/api/sandboxes/web-app/threads/t2/close", &json!({ "discard": false }), &mut |_, _| {});
    assert_eq!(code, 500);
    let call = Call::post("/x", json!({}), "close t2").tag("close:web-app\nt2");
    let acts = on_answer(&Ctx { data: &d }, &call, Ok((code, body)));
    assert!(matches!(&acts[0], Action::Notice { text, error: true, .. } if text == "t2 of web-app was not closed: /work/.sbxw-worktrees/t2 has 2 uncommitted file(s)"), "{acts:?}");
    let (code, body) = answer_from(&mut d, "POST", "/api/sandboxes/web-app/threads/t2/close", &json!({ "discard": true }), &mut |_, _| {});
    assert_eq!(code, 200);
    let acts = on_answer(&Ctx { data: &d }, &call, Ok((code, body)));
    assert!(acts.contains(&Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": "web-app", "thread": "t2" }) }), "its panes go: {acts:?}");
    assert!(!d["threads"]["web-app"]["threads"].as_array().unwrap().iter().any(|t| t["name"] == "t2"));
}

#[test]
fn a_new_thread_opens_with_its_repo_model_and_kind_and_no_place_is_said() {
    let data = fixture("basic");
    let v = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "t3", "repo": "=api", "model": "claude-haiku-5-5" })).unwrap();
    assert!(v.contains(&Action::Intent { name: "open_terminal".into(), args: json!({ "sandbox": "web-app", "thread": "t3", "pane": "spare", "repo": "api", "model": "claude-haiku-5-5" }) }), "{v:?}");
    // The workspace itself, and the default model left unsaid.
    let v = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "t3", "repo": "=", "model": "claude-opus-5-5" })).unwrap();
    assert!(v.contains(&Action::Intent { name: "open_terminal".into(), args: json!({ "sandbox": "web-app", "thread": "t3", "pane": "spare", "repo": "" }) }), "{v:?}");
    let v = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "s2", "checkout": true })).unwrap();
    assert!(v.contains(&Action::Intent { name: "open_terminal".into(), args: json!({ "sandbox": "web-app", "thread": "s2", "pane": "spare", "checkout": true }) }), "{v:?}");
    // An existing one reopens without them; one of the other kind is refused.
    let v = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "old-fix", "repo": "=api" })).unwrap();
    assert!(v.contains(&Action::Intent { name: "open_terminal".into(), args: json!({ "sandbox": "web-app", "thread": "old-fix", "pane": "spare" }) }), "{v:?}");
    assert!(run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "s1", "checkout": false })).unwrap_err().contains("session on the main checkout"));
    assert!(run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "Bad" })).is_err());
    let full = fixture("new-full");
    let e = run(&full, "thread_open", json!({ "sandbox": "web-app", "name": "t5" })).unwrap_err();
    assert!(e.contains("5 of its 5 Claude sessions open (main, t1, t2, t3, t4), no place is free"), "{e}");
}

#[test]
fn sessions_say_where_each_stands() {
    let data = fixture("basic");
    let s = model::sessions(&data, "web-app");
    let got: Vec<(Option<&str>, &str, &str)> = s.iter().map(|x| (x.thread.as_deref(), x.kind.as_str(), x.state)).collect();
    assert_eq!(got, [(None, "same", "working"), (Some("s1"), "same", "idle"), (Some("old-fix"), "own", "stopped"), (Some("t1"), "own", "working"), (Some("t2"), "own", "wants")]);
    assert_eq!(s[4].word(), "wants you");
    // Stopped sandbox: everything stopped.
    assert!(model::sessions(&data, "docs").iter().all(|x| x.state == "stopped"));
}

#[test]
fn extras_put_rows_under_the_sandbox_and_controls_on_each_sessions_pane() {
    let data = fixture("basic");
    let x = extras(&Ctx { data: &data });
    let rows: Vec<&str> = x.iter().filter(|e| e.place == Place::SandboxRow("web-app".into())).map(|e| e.label.as_str()).collect();
    assert_eq!(rows, ["✦ main · working", "✦ s1", "⑂ old-fix · stopped", "⑂ t1 · working", "⑂ t2 · wants you"]);
    let t2 = Place::Session { sandbox: "web-app".into(), thread: Some("t2".into()) };
    let ids: Vec<&str> = x.iter().filter(|e| e.place == t2).map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["state", "interrupt", "remote", "close"]);
    let main = Place::Session { sandbox: "web-app".into(), thread: None };
    assert!(x.iter().any(|e| e.place == main && e.id == "lead"));
    // No rows for a sandbox with only its main session.
    assert!(!x.iter().any(|e| e.place == Place::SandboxRow("api".into())));
    let x = extras(&Ctx { data: &fixture("plan-pending") });
    assert!(x.iter().any(|e| e.place == Place::Topbar && e.id == "plan" && e.tone == "amber"));
    assert!(x.iter().any(|e| e.place == main && e.id == "plan"));

    // What the sandbox's agent does not have is not emitted (the row's
    // `unsupported`, GET /api/sandboxes). The fixture's rows have neither
    // new field (an older daemon): everything, as above.
    let of = |row: J| {
        let mut d = fixture("basic");
        for (k, v) in row.as_object().unwrap() {
            d["sandboxes"][0][k] = v.clone();
        }
        let all: Vec<(Place, String)> = extras(&Ctx { data: &d }).into_iter().filter(|e| matches!(&e.place, Place::Session { sandbox, .. } | Place::Sandbox(sandbox) | Place::SandboxRow(sandbox) if sandbox == "web-app")).map(|e| (e.place, e.id)).collect();
        all
    };
    let main_ids = |all: &[(Place, String)]| all.iter().filter(|(p, _)| *p == main).map(|(_, id)| id.clone()).collect::<Vec<_>>();
    let old = of(json!({}));
    assert_eq!(main_ids(&old), ["lead", "interrupt", "remote", "threads"]);
    // A Claude Code row: its label, an empty list. The same extras.
    assert_eq!(of(json!({ "agent_label": "Claude Code", "unsupported": [] })), old);
    // A Codex row: no Threads, no Team control, no Remote; Esc stays. No row
    // under the sandbox and no count on its card, though the data lists the
    // threads of the workspace it shares (the fixture's four).
    let un = |features: &[&str]| J::Array(features.iter().map(|f| json!({ "feature": f, "reason": "<b>not here</b>" })).collect());
    let codex = of(json!({ "agent": "codex", "agent_label": "Codex", "unsupported": un(&["remote_control", "chrome", "threads", "lead", "api_key", "template"]) }));
    assert_eq!(main_ids(&codex), ["interrupt"]);
    assert_eq!(codex.len(), 1, "nothing on its card, no session row, no thread's pane: {codex:?}");
    // An agent sbxw does not run lists every feature: the same.
    let other = of(json!({ "agent": "copilot", "agent_label": "copilot", "unsupported": un(&["remote_control", "chrome", "threads", "lead", "api_key", "claude_tooling", "template"]) }));
    assert_eq!(other, codex);
    // The Esc chip's tooltip names the pane's agent by the row's label, as
    // text; a row with none (an older daemon) keeps today's words.
    let esc = |row: J| {
        let mut d = fixture("basic");
        for (k, v) in row.as_object().unwrap() {
            d["sandboxes"][0][k] = v.clone();
        }
        extras(&Ctx { data: &d }).into_iter().find(|e| e.place == main && e.id == "interrupt").unwrap().help
    };
    assert_eq!(esc(json!({})), "Interrupt: sends Escape, Claude Code stops what it is doing");
    assert_eq!(esc(json!({ "agent_label": "Claude Code" })), esc(json!({})));
    assert_eq!(esc(json!({ "agent": "codex", "agent_label": "Codex" })), "Interrupt: sends Escape, Codex stops what it is doing");
    assert_eq!(esc(json!({ "agent_label": "  " })), esc(json!({})));
    assert_eq!(esc(json!({ "agent_label": "<b>x</b>" })), "Interrupt: sends Escape, <b>x</b> stops what it is doing");
    // One feature at a time: only its own control goes.
    assert_eq!(main_ids(&of(json!({ "unsupported": un(&["lead"]) }))), ["interrupt", "remote", "threads"]);
    assert_eq!(main_ids(&of(json!({ "unsupported": un(&["remote_control"]) }))), ["lead", "interrupt", "threads"]);
    let no_threads = of(json!({ "unsupported": un(&["threads"]) }));
    assert_eq!(main_ids(&no_threads), ["lead", "interrupt", "remote"]);
    assert!(!no_threads.iter().any(|(p, id)| id == "threads" || matches!(p, Place::SandboxRow(_))), "{no_threads:?}");
    // A list that is not one (a string, null) leaves nothing out.
    assert_eq!(of(json!({ "unsupported": "threads" })), old);
}

#[test]
fn a_plan_arriving_opens_its_dialog_and_an_approval_opens_no_pane() {
    let data = fixture("basic");
    let old = json!([]);
    let p = fixture("plan-pending")["plans"].clone();
    let acts = on_data(&Ctx { data: &data }, "plans", &old, &p);
    assert!(acts.iter().any(|a| matches!(a, Action::OpenModal { screen, arg } if screen == "plan-review" && arg == "p-1")), "{acts:?}");
    let mut d = data.clone();
    apply(&mut d, &acts);
    assert!(d[UI]["drafts"]["p-1"].is_object());
    // Approved elsewhere: no pane opens, no page shows, the focus stays.
    let mut approved = p.clone();
    approved[0]["state"] = json!("approved");
    let acts = on_data(&Ctx { data: &d }, "plans", &p, &approved);
    assert!(!acts.iter().any(|a| matches!(a, Action::Intent { .. })), "{acts:?}");
    // Approved here: the dialog closes, a notice says the threads start, no pane.
    let call = Call::post("/api/plans/p-1/approve", json!({}), "approve").tag("approve:p-1");
    let acts = on_answer(&Ctx { data: &d }, &call, Ok((200, json!({ "ok": true, "plan": approved[0] }))));
    assert!(acts.contains(&Action::CloseModal), "{acts:?}");
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, .. } if text == "Plan approved: 3 threads starting")), "{acts:?}");
    assert!(!acts.iter().any(|a| matches!(a, Action::Intent { .. })), "{acts:?}");
    // The lead's v2 of a plan whose changes were asked: the person's edits
    // were on v1, so the draft starts again from v2; the review opens on it
    // when no dialog is up, and is announced when one is.
    let asked_for = fixture("plan-changes-asked");
    let v2 = fixture("plan-review-v2")["plans"].clone();
    let mut d = asked_for.clone();
    d[UI]["drafts"]["p-1"] = json!({ "variant": "shared", "threads": [] });
    let acts = on_data(&Ctx { data: &d }, "plans", &asked_for["plans"], &v2);
    assert!(acts.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == "plan-review")), "{acts:?}");
    assert!(acts.iter().any(|a| matches!(a, Action::Fetch { key, .. } if key == "plan_review")), "{acts:?}");
    apply(&mut d, &acts);
    assert_eq!(d[UI]["drafts"]["p-1"], model::draft_of(&v2[0]));
    let mut d = asked_for.clone();
    d["app"]["modal"] = json!({ "screen": "setup", "arg": "secrets" });
    let acts = on_data(&Ctx { data: &d }, "plans", &asked_for["plans"], &v2);
    assert!(!acts.iter().any(|a| matches!(a, Action::OpenModal { .. })), "{acts:?}");
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, then: Some((n, _)), .. } if text == "The lead of web-app proposes v2 of its plan" && n == "plan_review")), "{acts:?}");
}

/// Rule (T-57 slice 2, the one approval path change the person agreed to):
/// remarks of the person's diff review sent and not answered ADD one line to
/// a Merge confirmation, the daemon's words, drawn as a warning, and the
/// daemon's label on its confirm button; everything else of it is what it
/// was, and Merge is never refused or off because of a remark. Review the
/// diff in the plan dialog only asks for `review_open`.
#[test]
fn the_merge_dialog_shows_the_leads_order_and_note_a_claimed_file_holds_it_and_remarks_waiting_warn_and_never_stop_it() {
    let data = fixture("merge-proposed");
    let c = confirm(run(&data, "plan_merge", json!({ "id": "p-1" })).unwrap());
    assert_eq!(c.preview.unwrap().text, "1. api-routes\n2. web-orders\n3. docs");
    assert!(c.lines.iter().any(|l| l == "The lead's note: api first: the web page depends on its routes."));
    assert!(c.lines.iter().any(|l| l.starts_with("Then each merged thread is closed")));
    assert_eq!(c.call.body, json!({ "close_threads": true }));
    let mut d = data.clone();
    apply(&mut d, &run(&data, "merge_close_set", json!({ "id": "p-1", "on": false })).unwrap());
    assert_eq!(confirm(run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap()).call.body, json!({ "close_threads": false }));
    let e = run(&fixture("merge-shared"), "plan_merge", json!({ "id": "p-2" })).unwrap_err();
    assert!(e.contains("2 files are still claimed") && e.contains("web/src/api/orders.ts (web-orders)"), "{e}");
    // A failed merge is retried; a merged one is over.
    assert_eq!(confirm(run(&fixture("merge-failed"), "plan_merge", json!({ "id": "p-1" })).unwrap()).confirm, "Retry merge");
    assert!(run(&fixture("merge-merged"), "plan_merge", json!({ "id": "p-1" })).is_err());

    // The confirmation of a plan and of a batch, without and with remarks
    // waiting: (case, fixture without, with, intent, id, the line, the label before).
    for (case, without, with, intent, id, line, was) in [
        ("plan", "ci-merged", "ci-merged-remarks", "plan_merge", "p-1", "2 remarks sent, not answered yet", "Merge"),
        ("batch", "batch-passed", "batch-passed-remarks", "batch_merge", BATCH, "3 remarks sent, not answered yet", "Merge batch"),
    ] {
        let plain = confirm(run(&fixture(without), intent, json!({ "id": id })).unwrap());
        assert!(plain.warn.is_empty() && plain.confirm == was && !plain.lines.iter().any(|l| l.contains("not answered")), "{case}: no remark, the confirmation as it was: {plain:?}");
        let d = fixture(with);
        let mut c = confirm(run(&d, intent, json!({ "id": id })).unwrap());
        assert_eq!(c.lines.last().map(String::as_str), Some(line), "{case}: the line, last (a batch's count summed over its plans)");
        assert_eq!(c.warn, [c.lines.len() - 1], "{case}: that line alone is a warning");
        assert_eq!(c.confirm, "Merge anyway", "{case}: the daemon's label");
        // Take the line and the label away: the rest is the confirmation without remarks.
        c.lines.pop();
        c.warn.clear();
        c.confirm = was.into();
        assert_eq!(c, plain, "{case}: every other line, the preview, the call and what must be ticked are unchanged");
        // Every remark answered (the daemon sends no line): as without remarks.
        let mut answered = d.clone();
        for p in answered["plans"].as_array_mut().unwrap() {
            p["review_unanswered_line"] = J::Null;
            p["merge_label"] = J::Null;
        }
        assert_eq!(confirm(run(&answered, intent, json!({ "id": id })).unwrap()), plain, "{case}: remarks all answered");
    }
    // A batch with one member's remarks waiting says that member's line as the daemon sent it.
    let mut one = fixture("batch-passed-remarks");
    one["plans"][1]["review_unanswered_line"] = J::Null;
    assert_eq!(confirm(run(&one, "batch_merge", json!({ "id": BATCH })).unwrap()).lines.last().unwrap(), "2 remarks sent, not answered yet", "batch: one member's line");
    // The line and the label are current at the click: the plans are read
    // again from the list (which carries them) on every `plan` event, never
    // taken from the event (which does not).
    assert!(DATA.iter().any(|x| x.key == "plans" && x.path == "/api/plans" && x.on.contains(&"plan")), "the plans are read again on a plan event");

    // The plan dialog. Each Review the diff drawn asks for `review_open` with
    // its source, and no other is drawn: (fixture, plan, [(key, source)]).
    let rows: [(&str, &str, &[(&str, &str)]); 9] = [
        ("plan-approved", "p-1", &[("ps-docs-review-open", "thread:docs")]), // before a merge: a done thread
        ("merge-proposed", "p-1", &[("ps-api-routes-review-open", "thread:api-routes"), ("ps-web-orders-review-open", "thread:web-orders"), ("ps-docs-review-open", "thread:docs")]), // a merge without CI
        ("ci-building", "p-1", &[("ps-api-routes-review-open", "thread:api-routes"), ("ps-web-orders-review-open", "thread:web-orders"), ("ps-docs-review-open", "thread:docs")]), // no CI tip yet
        ("ci-merged", "p-1", &[("review-open", "ci")]), // a CI tip of its own
        ("ci-merged-remarks", "p-1", &[("review-open", "ci"), ("ps-api-routes-review-open", "thread:api-routes")]), // and a thread reviewed before it
        ("merge-shared", "p-2", &[("review-open", "thread:docs")]), // one branch for every thread: one button
        ("batch-passed-remarks", "p-1", &[("ps-api-routes-review-open", "thread:api-routes"), ("ps-web-orders-review-open", "thread:web-orders"), ("ps-docs-review-open", "thread:docs")]), // a batch's member has no CI source
        ("batch-passed-remarks", "p-2", &[("ps-billing-csv-review-open", "thread:billing-csv"), ("ps-billing-ui-review-open", "thread:billing-ui")]),
        ("ci-merged-main", "p-1", &[]), // merged: nothing left to review here
    ];
    // A batch's member never offers `ci`, whatever its merge carries: the batch holds the CI branch.
    let mut member = fixture("batch-passed-remarks");
    member["plans"][0]["merge"]["ci"] = json!({ "tip": "b7c0001f00d00000000000000000000000000001" });
    assert!(find_key(&plan_screen(&member, "p-1").1, "review-open").is_none() && find_key(&plan_screen(&member, "p-1").1, "ps-docs-review-open").is_some(), "a batch's member: its threads, never ci");
    let line = |tree: &crate::luau::Node, k: &str| find_key(tree, k).map(|n| n.text.clone());
    for (name, pid, want) in rows {
        let (h, tree) = plan_screen(&fixture(name), pid);
        let mut ks = vec![];
        all_keys(&tree, &mut ks);
        let drawn: Vec<&str> = ks.iter().map(String::as_str).filter(|k| k.ends_with("review-open")).collect();
        assert_eq!(drawn, want.iter().map(|w| w.0).collect::<Vec<_>>(), "{name} {pid}: the Review the diff buttons");
        for (key, source) in want {
            let b = find_key(&tree, key).unwrap();
            assert_eq!((b.text.as_str(), b.disabled), ("Review the diff", false), "{name} {pid}: {key}");
            let asks = h.act(b.on.as_deref().unwrap(), &b.arg, &J::Null).unwrap();
            assert_eq!((asks["name"].as_str(), &asks["args"]), (Some("review_open"), &json!({ "sandbox": "web-app", "plan": pid, "source": source })), "{name} {pid}: {key} asks the intent only");
        }
        // The round line and the remarks waiting: the daemon's words, where a round was sent.
        let (round, waiting, thread_round) = match (name, pid) {
            ("ci-merged-remarks", _) => (Some("Round 1 sent: 3 of 5 remarks answered"), Some("2 remarks sent, not answered yet"), Some(("ps-api-routes-round", "Round 1 sent: 1 of 1 remark answered"))),
            ("batch-passed-remarks", "p-1") => (None, Some("3 remarks sent, not answered yet"), Some(("ps-api-routes-round", "Round 1 sent: 0 of 2 remarks answered"))),
            ("batch-passed-remarks", _) => (None, Some("3 remarks sent, not answered yet"), Some(("ps-billing-ui-round", "Round 2 sent: 0 of 1 remark answered"))),
            _ => (None, None, None),
        };
        assert_eq!(line(&tree, "review-round").as_deref(), round, "{name} {pid}: the merge's round line");
        assert_eq!(line(&tree, "review-unanswered").as_deref(), waiting, "{name} {pid}: the remarks waiting (a batch's summed)");
        assert_eq!(ks.iter().filter(|k| k.ends_with("-round")).count(), usize::from(round.is_some()) + usize::from(thread_round.is_some()), "{name} {pid}: no other round line");
        if let Some((k, t)) = thread_round {
            assert_eq!(line(&tree, k).as_deref(), Some(t), "{name} {pid}: the thread's round line");
        }
        // Remarks never turn Merge off, and its word in the dialog stays the model's.
        if waiting.is_some() {
            let m = find_key(&tree, "merge-all").or(find_key(&tree, "batch-merge")).unwrap();
            assert!(!m.disabled && ["Merge to main", "Merge batch"].contains(&m.text.as_str()), "{name} {pid}: Merge stays on: {} {}", m.text, m.disabled);
        }
    }
}

/// The plan's dialog as the core draws it, on plan `id`: the review while
/// the plan waits for the person (`plan-review`), the plan dialog after.
fn plan_screen(data: &J, id: &str) -> (crate::luau::LuauHost, crate::luau::Node) {
    let mut d = data.clone();
    let review = model::plan(data, id).is_some_and(model::in_review);
    let (name, src) = if review { ("plan-review", include_str!("../../../screens/plan-review.luau")) } else { ("plans", include_str!("../../../screens/plans.luau")) };
    d["app"]["modal"] = json!({ "screen": name, "arg": id });
    // What the core sets beside the daemon's answers.
    d[VIEW] = view(&Ctx { data: &d });
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(name, src).unwrap();
    let tree = h.render(&d).unwrap();
    (h, tree)
}

use crate::test_support::find_by_key_of as find_key;

/// What the Close box shows is what Merge sends: checked and true by
/// default; pressed, unchecked and false; pressed again, checked and true.
/// The press goes through the screen, as a click does.
#[test]
fn the_close_box_shows_what_merge_sends() {
    let mut d = fixture("merge-proposed");
    for want in [true, false, true] {
        let (h, tree) = plan_screen(&d, "p-1");
        let b = find_key(&tree, "merge-close").expect("the Close box");
        assert_eq!(b.value, json!(want), "shown");
        assert_eq!(confirm(run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap()).call.body, json!({ "close_threads": want }), "sent");
        let asks = h.act(b.on.as_deref().unwrap(), &b.arg, &J::Bool(!want)).unwrap();
        assert_eq!(asks["name"], "merge_close_set");
        let args = asks["args"].clone();
        let acts = act(&Ctx { data: &d }, &asked("merge_close_set", args)).unwrap();
        apply(&mut d, &acts);
    }
}

/// A shared plan's Merge sends the distillate its dialog lists, as the web
/// UI sends the one its person kept.
#[test]
fn a_shared_merge_sends_the_distillate_it_shows() {
    let mut d = fixture("merge-shared");
    d["board"]["web-app"]["claims"] = json!([]);
    let c = confirm(run(&d, "plan_merge", json!({ "id": "p-2" })).unwrap());
    assert_eq!(c.call.body["close_threads"], true);
    assert_eq!(c.call.body["distillate"], d["plans"][0]["merge"]["distillate"]);
    assert!(c.lines.iter().any(|l| l.contains("Orders v2 routes live under /v2")));
    // A split plan sends none: the daemon keeps what was proposed.
    let c = confirm(run(&fixture("merge-proposed"), "plan_merge", json!({ "id": "p-1" })).unwrap());
    assert!(c.call.body.get("distillate").is_none());
}

/// The lead replaces its proposal (another order), or proposes a late merge
/// once the first is merged: the person is told, the dialog offers Merge
/// with the new order, and the words of the merge before (its refusal,
/// what was closed) are gone.
#[test]
fn a_re_proposed_or_late_merge_is_announced_and_merged_afresh() {
    let base = fixture("merge-proposed");
    let first = base["plans"].clone();
    let mut d = base.clone();
    d[UI] = json!({ "plan_error": { "p-1": "Merge refused: there is no branch sbxw/docs" } });
    let mut again = first.clone();
    again[0]["merge"]["order"] = json!(["api-routes", "web-orders"]);
    let acts = on_data(&Ctx { data: &d }, "plans", &first, &again);
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, .. } if text.contains("proposes merging"))), "{acts:?}");
    apply(&mut d, &acts);
    assert!(d[UI]["plan_error"]["p-1"].is_null(), "the old refusal is not this proposal's");
    d["plans"] = again.clone();
    let c = confirm(run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap());
    assert_eq!(c.preview.unwrap().text, "1. api-routes\n2. web-orders");
    assert_eq!(c.call.body, json!({ "close_threads": true }));

    // Merged, then a late merge of docs.
    let merged = fixture("merge-merged")["plans"].clone();
    let mut d = fixture("merge-merged");
    d[UI] = json!({ "merge_note": { "p-1": "Every merged thread was closed." } });
    assert!(run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap_err().contains("merged already"));
    let mut late = merged.clone();
    late[0]["merge"] = json!({ "order": ["docs"], "note": "docs late", "state": "proposed", "base": null, "results": [] });
    let acts = on_data(&Ctx { data: &d }, "plans", &merged, &late);
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, .. } if text.contains("proposes merging"))), "{acts:?}");
    apply(&mut d, &acts);
    assert!(d[UI]["merge_note"]["p-1"].is_null());
    d["plans"] = late;
    let c = confirm(run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap());
    assert_eq!(c.preview.unwrap().text, "1. docs");
    assert_eq!(c.confirm, "Merge");
    let (_, tree) = plan_screen(&d, "p-1");
    assert_eq!(find_key(&tree, "merge-close").expect("the Close box").value, json!(true));
    // Nothing changed: no second notice.
    let same = d["plans"].clone();
    assert!(!on_data(&Ctx { data: &d }, "plans", &same, &same).iter().any(|a| matches!(a, Action::Notice { .. })));
}

/// A thread with nothing to merge says so in the outcome, in the dialog and
/// in the rows' words, as the web UI does.
#[test]
fn a_merge_with_nothing_for_a_thread_says_why() {
    let mut d = fixture("merge-merged");
    d["plans"][0]["merge"]["results"][2] = json!({ "thread": "docs", "ok": true, "note": "nothing to merge, sbxw/docs is gone" });
    let (rows, out) = model::merge_rows(&d["plans"][0]);
    assert_eq!(rows[2]["text"], "merged");
    assert_eq!(out, "Merged into main. docs: nothing to merge, sbxw/docs is gone.");
    let (_, tree) = plan_screen(&d, "p-1");
    assert_eq!(find_key(&tree, "merge-outcome").unwrap().text, out);
}

#[test]
fn merge_rows_say_merged_stopped_and_not_merged() {
    let (rows, out) = model::merge_rows(&fixture("merge-failed")["plans"][0]);
    let st: Vec<&str> = rows.iter().map(|r| r["state"].as_str().unwrap()).collect();
    assert_eq!(st, ["ok", "failed", "skipped"]);
    assert!(out.starts_with("Stopped at web-orders: CONFLICT") && out.ends_with("Not merged: docs."), "{out}");
    let (_, out) = model::merge_rows(&fixture("merge-merged")["plans"][0]);
    assert_eq!(out, "Merged into main.");
}

/// The scripted run against the stand-in's routes: Team mode, a plan
/// arrives, is refused over the ceiling then approved, its threads start and
/// report, the lead proposes the merge, it stops at a conflict, a retry
/// merges, and a thread the merge could not close is said.
#[test]
fn a_whole_plan_against_the_standin() {
    let mut d = fixture("standin");
    d["standin_plan_step_ms"] = json!(0);
    let mut events: Vec<(String, J)> = vec![];
    let r = answer_from(&mut d, "POST", "/api/sandboxes/web-app/lead", &json!({}), &mut |n, v| events.push((n.to_string(), v)));
    assert_eq!(r.0, 200);
    assert!(events.iter().any(|(n, v)| n == "plan" && v["state"] == "pending"));
    let call = |d: &mut J, m: &str, p: &str, b: J| answer_from(d, m, p, &b, &mut |_, _| {});
    let id = d["plans"][0]["id"].as_str().unwrap().to_string();
    // Over the ceiling: refused in the daemon's words.
    d["threads"]["web-app"]["open"] = json!(4);
    let body = model::approve_body(&model::draft_of(&d["plans"][0]));
    let (code, v) = call(&mut d, "POST", &format!("/api/plans/{id}/approve"), body.clone());
    assert_eq!(code, 400);
    assert_eq!(model::parse_ceiling(v["error"].as_str().unwrap()), Some((3, 4, 5)));
    d["threads"]["web-app"]["open"] = json!(1);
    // The first thread approved with an effort: its session carries it.
    let mut body = body;
    body["threads"][0]["effort"] = json!("high");
    let first = body["threads"][0]["name"].as_str().unwrap().to_string();
    let (code, v) = call(&mut d, "POST", &format!("/api/plans/{id}/approve"), body);
    assert_eq!((code, v["plan"]["state"].as_str()), (200, Some("approved")));
    assert_eq!(d["threads"]["web-app"]["open"], 4);
    let s = model::sessions(&d, "web-app");
    let one = s.iter().find(|x| x.thread.as_deref() == Some(first.as_str())).expect("its session");
    assert_eq!((one.effort.as_deref(), one.to_json()["effort"].as_str()), (Some("high"), Some("high")));
    // Each read moves it on: working, done, then the merge proposed.
    for _ in 0..3 {
        call(&mut d, "GET", "/api/plans", J::Null);
    }
    let p = &d["plans"][0];
    assert!(p["threads"].as_array().unwrap().iter().all(|t| t["state"] == "done"));
    assert_eq!(p["merge"]["state"], "proposed");
    // The merge stops at web-orders, then a retry merges the rest.
    let (_, v) = call(&mut d, "POST", &format!("/api/plans/{id}/merge"), json!({ "close_threads": true }));
    assert_eq!(v["merge"]["state"], "failed");
    let (_, out) = model::merge_rows(&d["plans"][0]);
    assert!(out.contains("Stopped at web-orders") && out.contains("Not merged: docs"), "{out}");
    d["standin_close_refuse"] = json!(["docs"]);
    let (_, v) = call(&mut d, "POST", &format!("/api/plans/{id}/merge"), json!({ "close_threads": true }));
    assert_eq!(v["merge"]["state"], "merged");
    let left: Vec<&str> = d["threads"]["web-app"]["threads"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(left, ["docs"]);
    // The feature checks who was not closed and says so.
    let mut ui = json!({ "merge_check": { &id: { "sandbox": "web-app", "threads": ["api-routes", "web-orders", "docs"] } } });
    let mut data = d.clone();
    data[UI] = ui.take();
    let acts = on_answer(&Ctx { data: &data }, &Call::get("/x", "x").tag(&format!("merge-check:{id}")), Ok((200, d["threads"]["web-app"].clone())));
    assert!(acts.contains(&Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": "web-app", "thread": "api-routes" }) }), "closed threads leave the screen");
    assert!(!acts.contains(&Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": "web-app", "thread": "docs" }) }), "one still there keeps its pane");
    apply(&mut data, &acts);
    assert!(data[UI]["merge_note"][&id].as_str().unwrap().starts_with("Not closed: docs."));
}

#[test]
fn a_thread_opened_on_the_standins_ws_is_recorded_as_the_daemon_does() {
    let mut d = fixture("basic");
    let mut ev = vec![];
    answer_from(&mut d, "OPEN", "/ws?sandbox=web-app&mode=thread&thread=t9&repo=api&model=claude-haiku-5-5", &J::Null, &mut |n, v| ev.push((n.to_string(), v)));
    let t = d["threads"]["web-app"]["threads"].as_array().unwrap().iter().find(|t| t["name"] == "t9").cloned().unwrap();
    assert_eq!((t["open"].clone(), t["repo"].clone(), t["model"].clone(), t["worktree"].clone()), (json!(true), json!("api"), json!("claude-haiku-5-5"), json!("own")));
    assert_eq!(d["threads"]["web-app"]["open"], 5);
    assert!(ev.iter().any(|(n, v)| n == "session" && v["thread"] == "t9"));
    answer_from(&mut d, "OPEN", "/ws?sandbox=web-app&mode=thread&thread=s9&checkout=1", &J::Null, &mut |_, _| {});
    assert!(model::sessions(&d, "web-app").iter().any(|s| s.thread.as_deref() == Some("s9") && s.kind == "same"));
}

/// Pages (the desktop's layout): a five-thread plan at three per page opens
/// every thread (no cap of four), spilling onto following pages through the
/// core's spare rule, then shows the page of the first one.
#[test]
fn the_worktrees_tab_is_kept_while_it_reads_the_worktrees() {
    let mut data = fixture("basic");
    let acts = run(&data, "threads_show", json!({ "sandbox": "web-app", "tab": "worktrees" })).unwrap();
    let sets = acts.iter().filter(|a| matches!(a, Action::Set { key, .. } if key == UI)).count();
    assert_eq!(sets, 1, "{acts:?}");
    apply(&mut data, &acts);
    assert_eq!(data[UI]["tab"], "worktrees");
    assert_eq!(data[UI]["worktrees_for"], "web-app");
    assert!(acts.iter().any(|a| matches!(a, Action::Fetch { key, .. } if key == "worktrees")));
}

#[test]
fn the_dialog_normalizes_its_name_and_every_other_caller_stays_strict() {
    let data = fixture("basic");
    // The dialog (`normalize`): a fixable name opens, as its normalized self.
    let v = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "  Fix Login/Bug ", "normalize": true })).unwrap();
    let open = v.iter().find_map(|a| if let Action::Intent { name, args } = a { (name == "open_terminal").then(|| args.clone()) } else { None }).unwrap();
    assert_eq!(open["thread"], "fix-login-bug");
    // Nothing left after the rule: asked for a name, not refused for its letters.
    let e = run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "!!!", "normalize": true })).unwrap_err();
    assert!(e.contains("Give it a name"), "{e}");
    // A name taken by the other kind is still said.
    assert!(run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "S1", "checkout": false, "normalize": true })).unwrap_err().contains("session on the main checkout"));
    // Without `normalize` (chips, scripts, plans) the strict rule holds.
    assert!(run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "Fix Login" })).unwrap_err().contains("inner hyphens"));
    assert!(run(&data, "thread_open", json!({ "sandbox": "web-app", "name": "fix-" })).is_err());
}

#[test]
fn the_name_intent_keeps_what_the_field_becomes() {
    let data = fixture("basic");
    let mut d = data.clone();
    apply(&mut d, &run(&data, "thread_name", json!({ "name": "Fix_Login " })).unwrap());
    let draft = &d[UI]["draft"];
    assert_eq!((draft["raw"].as_str(), draft["typing"].as_str(), draft["full"].as_str()), (Some("Fix_Login "), Some("fix-login-"), Some("fix-login")));
}

#[test]
fn a_thread_closed_elsewhere_drops_its_panes_and_says_so_once_and_one_never_shown_is_ignored() {
    let mut data = fixture("basic");
    data["app"]["panes"][1] = json!({ "index": 2, "sandbox": "web-app", "mode": "agent", "thread": "t2", "focused": false, "status": "connected" });
    let ev = json!({ "sandbox": "web-app", "thread": "t2" });
    let acts = on_event(&Ctx { data: &data }, "thread-closed", &ev);
    assert!(acts.contains(&Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": "web-app", "thread": "t2" }) }), "{acts:?}");
    assert!(acts.contains(&Action::Refresh("threads")) && acts.contains(&Action::Refresh("sessions")), "the rows leave: {acts:?}");
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, error: false, .. } if text == "Thread t2 of web-app was closed")), "quiet notice: {acts:?}");
    // Not a thread this app showed (no pane, not listed): nothing, and not an event of another name.
    assert!(on_event(&Ctx { data: &data }, "thread-closed", &json!({ "sandbox": "web-app", "thread": "ghost" })).is_empty());
    assert!(on_event(&Ctx { data: &data }, "thread-closed", &json!({ "sandbox": "other", "thread": "t2" })).is_empty());
    assert!(on_event(&Ctx { data: &data }, "thread-closed", &json!({ "sandbox": "web-app" })).is_empty());
    assert!(on_event(&Ctx { data: &data }, "thread-closed", &json!({ "sandbox": "web-app", "thread": "../x" })).is_empty());
    assert!(on_event(&Ctx { data: &data }, "plan", &ev).is_empty());
    // An event only drops views and reads lists: it never asks the daemon to close anything,
    // so a client never closes a thread because another one closed a pane.
    assert!(acts.iter().all(|a| !matches!(a, Action::Call(_) | Action::Confirm(_) | Action::Prepare(_))), "{acts:?}");
}

#[test]
fn the_close_this_app_asked_for_hears_the_event_without_a_notice_and_its_answer_still_closes_once() {
    let data = fixture("basic");
    let p = prepare(run(&data, "thread_close", json!({ "sandbox": "web-app", "thread": "t1" })).unwrap());
    let st = json!({ "ok": true, "status": { "worktree": "/w/t1", "branch": "sbxw/t1", "base": "main", "has_branch": true, "dirty": 0, "ahead": 0 } });
    (p.build)(&Ctx { data: &data }, &p.asked, &st).unwrap();
    // The daemon's event comes before the answer: panes go, no "closed elsewhere".
    let acts = on_event(&Ctx { data: &data }, "thread-closed", &json!({ "sandbox": "web-app", "thread": "t1" }));
    assert!(acts.contains(&Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": "web-app", "thread": "t1" }) }));
    assert!(!acts.iter().any(|a| matches!(a, Action::Notice { .. })), "{acts:?}");
    // A second event of that close is not ours any more, and nobody showed it: ignored.
    let mut d = data.clone();
    d["threads"]["web-app"]["threads"] = json!([]);
    d["sessions"] = json!([]);
    assert!(on_event(&Ctx { data: &d }, "thread-closed", &json!({ "sandbox": "web-app", "thread": "t1" })).is_empty());
}

/// `fixture` with plan p-1's merge in `state`.
fn merge_in(state: &str) -> J {
    let mut d = fixture(if state == "failed" { "merge-failed" } else { "merge-proposed" });
    d["plans"][0]["merge"]["state"] = json!(state);
    d
}

/// A CI merge waits for the person's click once Merged to CI: the bar's
/// merge offer finds it then, never while its CI branch builds, tests,
/// waits for a rebuild or failed (the daemon refuses that click anyway).
#[test]
fn a_ci_merge_is_offered_to_the_bar_once_merged_to_ci() {
    for (state, offered) in [("merged_ci", true), ("ci_building", false), ("ci_testing", false), ("ci_stale", false), ("ci_failed", false)] {
        assert_eq!(model::merge_plan(&merge_in(state), "web-app").is_some(), offered, "{state}");
    }
}

/// Abandon merge: a quiet button beside Not now while the merge is
/// proposed or failed, never while it runs or once merged or abandoned.
/// Pressed, the screen only asks for the intent; the intent only opens the
/// core's dialog (an Approval row), whose call is the abandon route.
#[test]
fn abandon_merge_is_offered_when_proposed_or_failed_and_asks_the_core_dialog() {
    for (state, shown) in [("proposed", true), ("failed", true), ("merging", false), ("merged", false), ("abandoned", false)] {
        let (_, tree) = plan_screen(&merge_in(state), "p-1");
        let b = find_key(&tree, "merge-abandon");
        assert_eq!(b.is_some(), shown, "{state}");
        if let Some(b) = b {
            assert_eq!(b.text, "Abandon merge");
            assert_ne!(b.variant.as_deref(), Some("primary"), "quiet, not the primary");
            assert!(find_key(&tree, "merge-later").is_some(), "beside Not now");
        }
    }
    // With the daemon's merge_status: the button follows the merge view's
    // `abandonable` (the model's), CI states included; the screen keeps no list.
    let mut cases: Vec<J> = ["proposed", "failed", "merging", "merged", "abandoned"]
        .iter()
        .map(|s| {
            let mut d = merge_in(s);
            d["plans"][0]["merge_status"] = standin::merge_status(&d["plans"][0]["merge"]);
            d
        })
        .collect();
    cases.extend(CI_FIXTURES.iter().map(|(n, _)| fixture(n)));
    for d in &cases {
        let state = d["plans"][0]["merge"]["state"].as_str().unwrap().to_string();
        let flag = view(&Ctx { data: d })["web-app"]["merges"]["p-1"]["abandonable"].clone();
        assert_eq!(flag, json!(model::abandonable(&state)), "{state}: the view carries the model's word");
        let (_, tree) = plan_screen(d, "p-1");
        let todo = !matches!(state.as_str(), "merged" | "abandoned");
        assert_eq!(find_key(&tree, "merge-abandon").is_some(), todo && flag == true, "{state}: drawn from the flag");
    }
    assert!(matches!(spec("plan_merge_abandon").risk, Risk::Approval(_)));
    let mut data = merge_in("failed");
    data["app"]["modal"] = json!({ "screen": "plans", "arg": "p-1" });
    let dir = std::env::temp_dir().join("sbxw-threads-test-no-overrides");
    let mut s = crate::screen::ScreenState::new("plans", &dir, data.clone());
    let got = s.act("abandon", &json!("p-1"), &J::Null).expect("intents");
    assert!(matches!(&got[0], crate::intent::Intent::Feature(a) if a.name == "plan_merge_abandon" && a.args["id"] == "p-1"), "{got:?}");
    for state in ["proposed", "failed"] {
        let c = confirm(run(&merge_in(state), "plan_merge_abandon", json!({ "id": "p-1" })).unwrap());
        assert_eq!(c.title, "Abandon the proposed merge?");
        assert_eq!(c.lines[0], "Nothing is merged, and the threads, their branches and worktrees stay as they are. The lead is told.");
        assert_eq!((c.confirm.as_str(), c.cancel.as_str()), ("Abandon merge", "Cancel"));
        assert!(matches!(c.call.method, crate::feat::Method::Post));
        assert_eq!(c.call.path, "/api/plans/p-1/merge/abandon");
        assert!(c.lines.iter().all(|l| !l.contains('\u{2014}')));
    }
    for (state, why) in [("merging", "being merged"), ("merged", "merged already"), ("abandoned", "abandoned already")] {
        assert!(run(&merge_in(state), "plan_merge_abandon", json!({ "id": "p-1" })).unwrap_err().contains(why), "{state}");
    }
}

/// The answer: a refusal is said in the dialog as text; done, the notice
/// says nothing was merged, the dialog shows the plan with no merge to do
/// (no Merge, no Abandon, Close), and the pane bar's and Threads view's
/// merge offer goes: `merge_plan`, what the bar reads, no longer finds it.
#[test]
fn an_abandoned_merge_leaves_no_merge_to_do_in_the_dialog_bar_and_threads_view() {
    let d = merge_in("failed");
    let call = Call::post("/api/plans/p-1/merge/abandon", json!({}), "x").tag("abandon:p-1");
    let acts = on_answer(&Ctx { data: &d }, &call, Err("plan p-1 is merging: wait for the merge to end".into()));
    let mut e = d.clone();
    apply(&mut e, &acts);
    let text = e[UI]["plan_error"]["p-1"].as_str().unwrap().to_string();
    assert!(text.starts_with("Abandon merge refused:") && text.contains("is merging"), "{text}");
    let (_, tree) = plan_screen(&e, "p-1");
    assert_eq!(find_key(&tree, "plan-error").unwrap().text, text);

    let mut after = e.clone();
    after["plans"][0]["merge"]["state"] = json!("abandoned");
    after["plans"][0]["merge"]["abandoned_ms"] = json!(5);
    let body = json!({ "ok": true, "plan": after["plans"][0] });
    let acts = on_answer(&Ctx { data: &after }, &call, Ok((200, body)));
    assert!(acts.contains(&Action::notice("Abandoned the proposed merge of web-app: nothing was merged")), "{acts:?}");
    apply(&mut after, &acts);
    assert!(after[UI]["plan_error"]["p-1"].is_null());
    let (_, tree) = plan_screen(&after, "p-1");
    for k in ["merge-all", "merge-abandon", "merge-close", "merge-later"] {
        assert!(find_key(&tree, k).is_none(), "{k} is gone");
    }
    assert!(find_key(&tree, "plan-close").is_some());
    let out = find_key(&tree, "merge-outcome").unwrap().text.clone();
    assert!(out.starts_with("You abandoned this merge"), "{out}");
    assert_eq!(out, model::merge_rows(&after["plans"][0]).1);
    // The bar's data: no plan with a merge to do, so no Merge or Retry merge.
    assert!(model::merge_plan(&d, "web-app").is_some(), "failed: Retry merge was offered");
    assert!(model::merge_plan(&after, "web-app").is_none());
    assert!(view(&Ctx { data: &after })["web-app"]["merge"].is_null());
}

/// The stand-in answers as the daemon: a proposed merge abandoned, then a
/// second abandon refused, as is Merge on it.
#[test]
fn the_standin_abandons_as_the_daemon_does() {
    let mut d = merge_in("proposed");
    let mut ev = vec![];
    let (code, v) = answer_from(&mut d, "POST", "/api/plans/p-1/merge/abandon", &json!({}), &mut |n, v| ev.push((n.to_string(), v)));
    assert_eq!((code, v["plan"]["merge"]["state"].as_str()), (200, Some("abandoned")));
    assert!(ev.iter().any(|(n, v)| n == "plan" && v["merge"]["state"] == "abandoned"));
    let (code, v) = answer_from(&mut d, "POST", "/api/plans/p-1/merge/abandon", &json!({}), &mut |_, _| {});
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("already abandoned"));
    assert!(run(&d, "plan_merge", json!({ "id": "p-1" })).is_err(), "Merge is not offered on it");
}

// ---------------------------------------------------------------------------
// The lead state: "Team on" only for a session that really leads

/// The main session's `lead` extra on web-app.
fn lead_pill(data: &J) -> Extra {
    let main = Place::Session { sandbox: "web-app".into(), thread: None };
    extras(&Ctx { data }).into_iter().find(|e| e.place == main && e.id == "lead").expect("a lead extra")
}

#[test]
fn each_lead_state_draws_its_own_pill_and_a_plan_with_no_lead_is_not_team_on() {
    let mut d = fixture("basic");
    let mut seen = vec![];
    for (state, label, tone, intent) in [
        ("leading", TEAM_ON, "purple", "lead_end"),
        ("waiting", TEAM_WAITING, "blue", "lead_cancel"),
        ("activating", TEAM_STARTING, "blue", "lead_cancel"),
        ("off", TEAM_OFF, "muted", "lead_start"),
    ] {
        d["lead_states"] = if state == "off" { json!({}) } else { json!({ "web-app": { "state": state, "since_ms": 1 } }) };
        let e = lead_pill(&d);
        assert_eq!((e.label.as_str(), e.tone.as_str(), e.intent.as_ref().map(|i| i.0.as_str())), (label, tone, Some(intent)), "{state}");
        assert_eq!(view(&Ctx { data: &d })["web-app"]["lead"], state);
        seen.push((e.label, e.help));
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 4, "four looks, four texts");
    // A fallback kept for two minutes (state off, its reason) draws as off.
    d["lead_states"] = json!({ "web-app": { "state": "off", "since_ms": 2, "reason": "no confirmation in time" } });
    assert_eq!((lead_pill(&d).label.as_str(), model::lead_state(&d, "web-app")), (TEAM_OFF, "off"));
    // The in-between states say what they wait for.
    d["lead_states"] = json!({ "web-app": { "state": "waiting" } });
    assert!(lead_pill(&d).help.contains("busy: lead mode starts when it is idle"));
    d["lead_states"] = json!({ "web-app": { "state": "activating" } });
    assert!(lead_pill(&d).help.contains("Lead mode is starting"));
    // The lead states decide over the leads list once read.
    d["leads"] = json!(["web-app"]);
    assert_eq!(lead_pill(&d).label, TEAM_STARTING);
    // Not read yet (an older daemon): the leads list stands in.
    d.as_object_mut().unwrap().remove("lead_states");
    assert_eq!(lead_pill(&d).label, TEAM_ON);
    // Not team on: an approved plan with threads at work, the daemon lists no lead.
    let mut d = fixture("plan-approved");
    d["leads"] = json!([]);
    d["lead_states"] = json!({});
    assert!(model::plan_under_way(&d, "web-app"), "unled: the plan is under way");
    assert!(!model::leading(&d, "web-app"), "unled: not leading");
    let e = lead_pill(&d);
    assert_eq!((e.label.as_str(), e.tone.as_str()), (TEAM_UNLED, "amber"), "{e:?}");
    assert_eq!(e.intent, Some(("lead_start".into(), json!({ "sandbox": "web-app" }))), "Resume lead posts what Team posts");
    assert_eq!(view(&Ctx { data: &d })["web-app"]["lead"], "unled", "unled: the view");
    assert_eq!(view(&Ctx { data: &d })["web-app"]["leading"], false, "unled: the view not leading");
    // A pending plan, no lead: the same.
    let mut d = fixture("plan-pending");
    d["leads"] = json!([]);
    assert_eq!(lead_pill(&d).label, TEAM_UNLED, "unled: a pending plan too");
    // Resume lead is the Team button's very call.
    let acts = run(&d, "lead_start", json!({ "sandbox": "web-app" })).unwrap();
    assert!(matches!(&acts[..], [Action::Call(c)] if c.path == "/api/sandboxes/web-app/lead" && c.then.contains(&"lead_states".to_string())), "{acts:?}");
    // One lead: an old copy of the lead's session, with no terminal, shows
    // on the main session with the dialog that ends it; the terminal's
    // session never does.
    // The daemon's own answer (lead-copy.json, written by its lead_tests).
    let mut d = fixture("basic");
    d["lead_states"] = fixture("lead-copy")["lead_states"].clone();
    // A session a terminal shows, as the daemon would list it beside.
    let term = json!({ "proc": "200:2", "name": "main-b", "session_id": "s1", "since_ms": 1, "event_ms": 1, "terminal": true });
    d["lead_states"]["web-app"]["others"].as_array_mut().unwrap().push(term);
    let main = Place::Session { sandbox: "web-app".into(), thread: None };
    let copies: Vec<Extra> = extras(&Ctx { data: &d }).into_iter().filter(|e| e.place == main && e.id == "lead_copy").collect();
    assert_eq!(copies.len(), 1, "the terminal's session is no copy: {copies:?}");
    assert_eq!(copies[0].intent, Some(("session_end_copy".into(), json!({ "sandbox": "web-app", "proc": "100:1" }))));
    assert!(matches!(spec("session_end_copy").risk, Risk::Approval(_)), "ending a session needs the person's approval");
    let c = confirm(run(&d, "session_end_copy", json!({ "sandbox": "web-app", "proc": "100:1" })).unwrap());
    assert!(c.danger && c.title.contains("\"main-a\"") && c.title.contains("web-app"), "{}", c.title);
    assert_eq!((c.call.path.as_str(), &c.call.body), ("/api/sandboxes/web-app/sessions/end", &json!({ "proc": "100:1" })));
    let text = c.lines.join(" ");
    assert!(text.contains("no terminal") && text.contains("01:00 UTC") && text.contains("process 100:1"), "{text}");
    assert!(text.contains("Nothing else is lost: only that copy's unsaved turn"), "{text}");
    assert!(text.contains("never killed by force"), "{text}");
    assert!(run(&d, "session_end_copy", json!({ "sandbox": "web-app", "proc": "200:2" })).is_err(), "never the terminal's session");
    let said = |r: Result<(u16, J), String>| on_answer(&Ctx { data: &d }, &c.call, r).into_iter().find_map(|a| if let Action::Notice { text, error, .. } = a { Some((text, error)) } else { None });
    assert_eq!(said(Ok((200, json!({ "ok": true, "ended": "ended" })))), Some(("The old session of web-app ended".to_string(), false)));
    assert!(said(Ok((200, json!({ "ok": true, "ended": "still_running" })))).is_some_and(|(t, e)| e && t.contains("still runs 5 seconds later")));
    // Off: no copy is offered.
    d["lead_states"] = json!({});
    assert!(!extras(&Ctx { data: &d }).iter().any(|e| e.id == "lead_copy"));
}

#[test]
fn a_dropped_lead_clears_team_on_and_a_fallback_says_its_reason_once() {
    // Both reads follow the drop events and the session event.
    for key in ["leads", "lead_states"] {
        let d = DATA.iter().find(|d| d.key == key).unwrap();
        for ev in ["lead", "lead-end", "session"] {
            assert!(d.on.contains(&ev), "{key} is read again on {ev}");
        }
        assert!(!d.lazy, "{key} is read at every connection");
    }
    // On, then the daemon drops the lead (its terminal died): the next read
    // has no entry, and the pill says Team, not Team on.
    let mut d = fixture("basic");
    let r = answer_from(&mut d, "POST", "/api/sandboxes/web-app/lead", &json!({}), &mut |_, _| {});
    assert_eq!(r.0, 200);
    let (_, states) = answer_from(&mut d, "GET", "/api/lead-states", &J::Null, &mut |_, _| {});
    assert_eq!(states["web-app"]["state"], "leading");
    d["lead_states"] = states;
    assert_eq!(lead_pill(&d).label, TEAM_ON);
    let old = d["lead_states"].clone();
    d["lead_states"] = json!({});
    d["leads"] = json!([]);
    assert_eq!(lead_pill(&d).label, TEAM_OFF);
    // Dropped without a reason: no notice (the person may have ended it).
    let acts = on_data(&Ctx { data: &d }, "lead_states", &old, &d["lead_states"]);
    assert!(!acts.iter().any(|a| matches!(a, Action::Notice { .. })), "{acts:?}");
    // A lead that falls back to off says its reason, once.
    let d = fixture("basic");
    let old = json!({ "web-app": { "state": "activating", "since_ms": 1 } });
    let new = json!({ "web-app": { "state": "off", "reason": "the session did not confirm in time" } });
    let acts = on_data(&Ctx { data: &d }, "lead_states", &old, &new);
    let said: Vec<&str> = acts.iter().filter_map(|a| if let Action::Notice { text, .. } = a { Some(text.as_str()) } else { None }).collect();
    assert_eq!(said, ["Team mode for web-app did not start: the session did not confirm in time"], "fallback: said once");
    // The next read finds it off already: nothing again.
    assert!(!on_data(&Ctx { data: &d }, "lead_states", &new, &new).iter().any(|a| matches!(a, Action::Notice { .. })), "fallback: not again");
    // The first read: nothing either.
    assert!(!on_data(&Ctx { data: &d }, "lead_states", &J::Null, &new).iter().any(|a| matches!(a, Action::Notice { .. })), "fallback: not on the first read");
    // A lead that ended with a reason.
    let acts = on_data(&Ctx { data: &d }, "lead_states", &json!({ "web-app": { "state": "leading" } }), &json!({ "web-app": { "reason": "its terminal closed" } }));
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, .. } if text == "Team mode for web-app ended: its terminal closed")), "{acts:?}");
    // A second interactive main session of a leading sandbox is said once,
    // with what to do (the notice opens the End session dialog).
    let two = fixture("lead-copy")["lead_states"].clone();
    let one = json!({ "web-app": { "state": "leading" } });
    let notices = |old: &J, new: &J| on_data(&Ctx { data: &d }, "lead_states", old, new).into_iter().filter_map(|a| if let Action::Notice { text, then, .. } = a { Some((text, then)) } else { None }).collect::<Vec<_>>();
    let n = notices(&one, &two);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(n[0].0.starts_with("Two Claude sessions run in web-app's main checkout. The one in sbxw's terminal leads"), "{}", n[0].0);
    assert_eq!(n[0].1, Some(("session_end_copy".into(), json!({ "sandbox": "web-app", "proc": "100:1" }))));
    assert!(notices(&two, &two).is_empty(), "once");
}

#[test]
fn cancel_calls_the_cancel_route() {
    let d = fixture("basic");
    let acts = run(&d, "lead_cancel", json!({ "sandbox": "web-app" })).unwrap();
    let [Action::Call(c)] = &acts[..] else { panic!("{acts:?}") };
    assert_eq!((c.method.clone(), c.path.as_str()), (crate::feat::Method::Post, "/api/sandboxes/web-app/lead/cancel"));
    assert!(c.then.contains(&"lead_states".to_string()) && c.then.contains(&"leads".to_string()));
    let ok = on_answer(&Ctx { data: &d }, c, Ok((200, json!({ "ok": true }))));
    assert!(ok.iter().any(|a| matches!(a, Action::Notice { text, .. } if text == "Team mode for web-app cancelled")), "{ok:?}");
    // The stand-in, as the daemon: waiting, cancelled, off.
    let mut s = fixture("basic");
    s["standin_lead_state"] = json!("waiting");
    let mut ev = vec![];
    answer_from(&mut s, "POST", "/api/sandboxes/web-app/lead", &json!({}), &mut |n, _| ev.push(n.to_string()));
    assert_eq!(s["lead_states"]["web-app"]["state"], "waiting");
    let mut d2 = d.clone();
    d2["lead_states"] = s["lead_states"].clone();
    assert_eq!(lead_pill(&d2).label, TEAM_WAITING);
    let (code, _) = answer_from(&mut s, "POST", "/api/sandboxes/web-app/lead/cancel", &json!({}), &mut |n, _| ev.push(n.to_string()));
    assert_eq!(code, 200);
    assert!(s["lead_states"]["web-app"].is_null());
    assert_eq!(ev, ["lead", "lead-end"]);
    // Nothing to cancel: refused.
    let (code, _) = answer_from(&mut s, "POST", "/api/sandboxes/web-app/lead/cancel", &json!({}), &mut |_, _| {});
    assert_eq!(code, 409);
}

/// The pending plan of the fixture, with a test command the lead proposed.
fn with_tests(command: &str) -> J {
    let mut d = fixture("plan-pending");
    d["plans"][0]["proposed_tests"] = json!({ "command": command, "timeout_minutes": 45 });
    d
}

/// The review draws the proposed command, labelled, in monospace, with its
/// time limit, as plain text however it reads; the box clears it, and what
/// the box shows is what Approve sends.
#[test]
fn the_review_draws_the_test_command_and_may_approve_without_it() {
    let cmd = "npm test -- --ci && echo \"<b>done</b>\" [[Done]]";
    let mut d = with_tests(cmd);
    for want_cleared in [false, true, false] {
        let (h, tree) = plan_screen(&d, "p-1");
        let row = find_key(&tree, "plan-tests").expect("the Tests row");
        assert_eq!(row.children[0].text, "Tests");
        let c = find_key(&tree, "plan-test-command").expect("the command");
        assert_eq!((c.text.as_str(), c.style.mono, c.style.pills.is_none()), (cmd, true, true), "the command as given, monospace, no pills");
        let all = format!("{:?}", row);
        assert!(all.contains("Time limit 45 min"), "{all}");
        let b = find_key(&tree, "plan-no-tests").expect("the box");
        assert_eq!(b.value, json!(want_cleared), "shown");
        let p = prepare(run(&d, "plan_approve", json!({ "id": "p-1" })).unwrap());
        let view = json!({ "ok": true, "open": 0, "max": 9, "threads": [] });
        let conf = (p.build)(&Ctx { data: &d }, &p.asked, &view).unwrap();
        assert_eq!(conf.call.body.get("clear_tests").is_some(), want_cleared, "sent: {}", conf.call.body);
        assert!(conf.call.body.get("proposed_tests").is_none() && !conf.call.body.to_string().contains("npm test"), "the command is never sent back");
        let line = conf.lines.iter().find(|l| l.starts_with("Tests:")).expect("the dialog says what happens to it");
        assert!(line.contains(cmd), "{line}");
        assert_eq!(line.contains("without"), want_cleared, "{line}");
        let asks = h.act(b.on.as_deref().unwrap(), &b.arg, &J::Bool(!want_cleared)).unwrap();
        assert_eq!(asks["name"], "plan_no_tests");
        let acts = act(&Ctx { data: &d }, &asked("plan_no_tests", asks["args"].clone())).unwrap();
        apply(&mut d, &acts);
    }
}

/// No proposed command: no Tests row, nothing sent, no line.
#[test]
fn a_plan_without_a_test_command_draws_no_tests_row() {
    let d = fixture("plan-pending");
    let (_, tree) = plan_screen(&d, "p-1");
    assert!(find_key(&tree, "plan-tests").is_none());
    let p = prepare(run(&d, "plan_approve", json!({ "id": "p-1" })).unwrap());
    let conf = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "open": 0, "max": 9, "threads": [] })).unwrap();
    assert!(conf.call.body.get("clear_tests").is_none());
    assert!(!conf.lines.iter().any(|l| l.starts_with("Tests:")));
}

// ---------------------------------------------------------------------------
// CI merges: the daemon's `merge_status` and `merge.ci`, drawn as they are

/// Every CI fixture, and the state its merge is in.
const CI_FIXTURES: [(&str, &str); 8] = [
    ("ci-building", "ci_building"),
    ("ci-testing", "ci_testing"),
    ("ci-merged", "merged_ci"),
    ("ci-refused", "merged_ci"),
    ("ci-stale", "ci_stale"),
    ("ci-failed-conflict", "ci_failed"),
    ("ci-failed-tests", "ci_failed"),
    ("ci-merged-main", "merged"),
];

fn texts(n: &crate::luau::Node, out: &mut Vec<String>) {
    if !n.text.is_empty() {
        out.push(n.text.clone());
    }
    if let Some(h) = &n.help {
        out.push(h.clone());
    }
    n.children.iter().for_each(|c| texts(c, out));
}

fn controls(n: &crate::luau::Node) -> usize {
    use crate::luau::Kind::*;
    let me = matches!(n.kind, Button | Input | Select | Checkbox | Menu | Textarea) as usize;
    me + n.children.iter().map(controls).sum::<usize>()
}

/// Rule: each CI state of the plans reads the daemon's words everywhere, and
/// Merge is offered only when the daemon says it can be: the fixtures carry
/// the status the stand-in computes; the plan dialog draws its word, detail,
/// CI branch and Merge (on only when `can_merge`, its help `why_not`); a
/// merge asked is the confirmation or refused with `why_not`; the pane's
/// banner says it in one line. One row per fixture, every failing row
/// reported with its name.
#[test]
fn each_ci_state_reads_the_daemons_words_and_offers_merge_only_when_it_can() {
    let mut bad = vec![];
    for (name, state) in CI_FIXTURES.iter().chain(&[("merge-no-ci", "proposed")]) {
        bad.extend(crate::test_support::row(name, || {
            let p = &fixture(name)["plans"][0];
            assert_eq!(p["merge"]["state"], *state, "the merge state");
            let mut want = standin::merge_status(&p["merge"]);
            if let Some(n) = p["merge_status"]["no_ci_because"].as_str() {
                want["no_ci_because"] = json!(n);
            }
            assert_eq!(p["merge_status"], want, "the daemon's words, as the stand-in ports them");
        }));
    }
    for (name, state) in CI_FIXTURES {
        bad.extend(crate::test_support::row(name, || {
            let d = fixture(name);
            let st = &d["plans"][0]["merge_status"];
            // The plan dialog.
            let (_, tree) = plan_screen(&d, "p-1");
            assert_eq!(find_key(&tree, "merge-word").expect("dialog: no word").text, st["word"].as_str().unwrap(), "dialog: the word");
            assert_eq!(find_key(&tree, "merge-detail").unwrap().text, st["detail"].as_str().unwrap(), "dialog: the detail");
            assert_eq!(find_key(&tree, "ci-branch").unwrap().children.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["CI branch", "sbxw/ci-p-1"], "dialog: the CI branch");
            let button = find_key(&tree, "merge-all");
            let can = st["can_merge"] == true;
            if state == "merged" {
                assert!(button.is_none(), "dialog: merged to main, no Merge");
                assert_eq!(st["word"], "Merged to main", "dialog: merged to main");
            } else {
                let b = button.expect("dialog: no Merge");
                assert_eq!(!b.disabled, can, "dialog: Merge is on only when can_merge");
                assert_eq!(can, state == "merged_ci", "dialog: can_merge only once merged to CI");
                if can {
                    assert_eq!(b.text, "Merge to main", "dialog: the button's word");
                    let ff = find_key(&tree, "merge-ff").expect("dialog: says it is a fast-forward").text.clone();
                    assert!(ff.contains("71b0001") && ff.contains("sbxw/ci-p-1") && ff.contains("fast-forwards main"), "dialog: {ff}");
                    assert!(find_key(&tree, "merge-why-not").is_none(), "dialog: no why-not when it can");
                } else {
                    let why = st["why_not"].as_str().unwrap();
                    assert_eq!(b.help.as_deref(), Some(why), "dialog: its help is why_not");
                    assert!(find_key(&tree, "merge-why-not").unwrap().text.ends_with(why), "dialog: and it is visible");
                }
            }
            // A merge asked.
            let r = run(&d, "plan_merge", json!({ "id": "p-1" }));
            match state {
                "merged_ci" => {
                    let c = confirm(r.unwrap());
                    assert_eq!(c.call.path, "/api/plans/p-1/merge", "merge: the same route and body as any merge");
                    assert_eq!(c.call.body, json!({ "close_threads": true }), "merge: the body");
                    let all = c.lines.join("\n");
                    assert!(all.contains("A fast-forward: main moves to 71b0001, the tip of sbxw/ci-p-1"), "merge: {all}");
                    assert!(c.preview.unwrap().text.contains("docs: nothing to merge, sbxw/docs is already in main"), "merge: the preview");
                }
                "merged" => assert!(r.unwrap_err().contains("merged already"), "merge: merged already"),
                _ => {
                    let e = r.unwrap_err();
                    assert!(e.ends_with(d["plans"][0]["merge_status"]["why_not"].as_str().unwrap()), "merge: refused with why_not: {e}");
                }
            }
            // The pane's banner.
            let tree = threads_screen(&d);
            if state == "merged" {
                assert!(find_key(&tree, "plan-merge-line").is_none(), "banner: nothing to do");
            } else {
                assert_eq!(find_key(&tree, "plan-merge-word").expect("banner: no word").text, st["word"].as_str().unwrap(), "banner: the word");
                assert_eq!(find_key(&tree, "plan-merge-detail").unwrap().text, st["detail"].as_str().unwrap(), "banner: the detail");
                assert_eq!(find_key(&tree, "plan-merge").is_some(), can, "banner: Merge only when can_merge");
                assert_eq!(find_key(&tree, "plan-merge-details").is_some(), !can, "banner: Details when it cannot");
            }
        }));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // Abandon follows the daemon: not while it builds; tested, waiting or failed, yes.
    assert!(run(&fixture("ci-building"), "plan_merge_abandon", json!({ "id": "p-1" })).unwrap_err().contains("being built"), "abandon: not while it builds");
    for name in ["ci-testing", "ci-merged", "ci-stale", "ci-failed-tests"] {
        let c = confirm(run(&fixture(name), "plan_merge_abandon", json!({ "id": "p-1" })).unwrap());
        assert_eq!(c.call.path, "/api/plans/p-1/merge/abandon", "abandon: {name}");
        let (_, tree) = plan_screen(&fixture(name), "p-1");
        assert!(find_key(&tree, "merge-abandon").is_some(), "abandon: {name} offers it");
    }
    let (_, tree) = plan_screen(&fixture("ci-building"), "p-1");
    assert!(find_key(&tree, "merge-abandon").is_none(), "abandon: not offered while it builds");
    // An older daemon (no merge_status): the banner's words as they were.
    let tree = threads_screen(&fixture("merge-proposed"));
    assert_eq!(find_key(&tree, "plan-merge-detail").unwrap().text, "The lead proposes merging its threads", "older daemon: the banner as it was");
    assert!(find_key(&tree, "plan-merge").is_some(), "older daemon: Merge offered");
}

#[test]
fn the_failure_views_of_a_plan_or_a_batch_show_the_thread_the_files_each_tail_and_the_failing_tests() {
    let (_, tree) = plan_screen(&fixture("ci-failed-conflict"), "p-1");
    assert_eq!(find_key(&tree, "ci-conflict-thread").unwrap().text, "web-orders");
    assert_eq!(find_key(&tree, "ci-file-1").unwrap().children[0].text, "web/src/api/orders.ts");
    assert_eq!(find_key(&tree, "ci-file-2").unwrap().children[0].text, "api/src/routes/v2/mod.rs");
    assert!(find_key(&tree, "ci-tests").is_none(), "no tests ran");
    let d = fixture("ci-failed-tests");
    let (_, tree) = plan_screen(&d, "p-1");
    assert_eq!(find_key(&tree, "ci-tests").unwrap().text, "Tests failed on 71b0001, 2 attempts");
    assert_eq!(find_key(&tree, "ci-attempt-1").unwrap().text, "Attempt 1: failed, 3 min 3 s");
    assert_eq!(find_key(&tree, "ci-attempt-2").unwrap().text, "Attempt 2: failed, 2 min 59 s");
    for i in [1, 2] {
        let tail = d["plans"][0]["merge"]["ci"]["tests"]["attempts"][i - 1]["tail"].as_str().unwrap();
        assert_eq!(find_key(&tree, &format!("ci-tail-{i}")).unwrap().children[0].text, tail, "attempt {i}");
    }
    assert!(find_key(&tree, "ci-failure-line").unwrap().text.contains("The tests failed on sbxw/ci-p-1"));
    // Passed: one attempt, no tail; the facts of the run.
    let (_, tree) = plan_screen(&fixture("ci-merged"), "p-1");
    assert_eq!(find_key(&tree, "ci-tests").unwrap().text, "Tests passed on 71b0001, 1 attempt");
    assert!(find_key(&tree, "ci-tail-1").is_none());
    let mut all = vec![];
    texts(&tree, &mut all);
    for want in ["main at ba5e001", "71b0001", "1 build", "merged at c1c0010", "nothing to merge: sbxw/docs is already in main"] {
        assert!(all.iter().any(|t| t == want), "{want} in {all:?}");
    }
    // Rebuilt and waiting: why, both.
    let (_, tree) = plan_screen(&fixture("ci-stale"), "p-1");
    let mut all = vec![];
    texts(&tree, &mut all);
    assert!(all.iter().any(|t| t == "2 builds, rebuilt because main moved from ba5e001 to ba5e002"), "{all:?}");
    assert!(all.iter().any(|t| t == "sbxw/web-orders has 1 commit the CI branch did not test"), "{all:?}");
    // A refused click is said, and Merge is offered again.
    let (_, tree) = plan_screen(&fixture("ci-refused"), "p-1");
    assert!(find_key(&tree, "ci-click-refused").unwrap().text.starts_with("The last Merge was refused: web/src/api/orders.ts has an uncommitted edit"));
    assert!(!find_key(&tree, "merge-all").unwrap().disabled);
    // A failed batch: each attempt's failing tests, the last one's with
    // their rerun alone (possibly flaky said, never hidden) and attribution
    // as the daemon gave them; a conflict names its thread, plan and files.
    let (_, tree) = plan_screen(&fixture("batch-failed"), "p-1");
    assert_eq!(find_key(&tree, "batch-attempt-1").unwrap().text, "Attempt 1: failed, 3 min 31 s");
    assert_eq!(find_key(&tree, "batch-attempt-2").unwrap().text, "Attempt 2: failed, 3 min 28 s");
    assert_eq!(find_key(&tree, "batch-counts").unwrap().text, "Test runs for this batch: 1 ran, 0 answered from a stored result for the same tree");
    let t = |k: &str| find_key(&tree, k).unwrap_or_else(|| panic!("no {k}")).text.clone();
    // The first attempt: the names its command reported.
    assert_eq!(t("batch-test-1-2-name"), "orders::v2::lists_paginates");
    assert!(find_key(&tree, "batch-test-1-2-alone").is_none());
    // The last: rerun alone and attributed.
    assert_eq!((t("batch-test-2-1-name"), t("batch-test-2-1-alone"), t("batch-test-2-1-who")), ("billing::csv::totals".into(), "failed alone: a real failure".into(), "attributed to billing-csv (plan p-2)".into()));
    assert_eq!((t("batch-test-2-2-alone"), t("batch-test-2-2-who")), ("passed alone: possibly flaky".into(), "not attributed: the test command named no file for it".into()));
    assert_eq!(t("batch-test-2-3-alone"), "not run alone");
    for i in [1, 2] {
        assert!(find_key(&tree, &format!("batch-tail-{i}")).is_some(), "attempt {i}'s tail");
    }
    let (_, tree) = plan_screen(&fixture("batch-failed-conflict"), "p-2");
    assert_eq!(find_key(&tree, "batch-conflict-thread").unwrap().text, "billing-csv");
    assert_eq!(find_key(&tree, "batch-conflict-plan").unwrap().text, "plan p-2");
    assert_eq!(find_key(&tree, "batch-file-2").unwrap().children[0].text, "shared/src/money.rs");
    assert_eq!(find_key(&tree, "batch-thread-4").unwrap().children.last().unwrap().text, "conflicts: not merged");
    assert!(find_key(&tree, "batch-tests").is_none(), "no tests ran");
}

#[test]
fn a_merge_with_no_ci_keeps_the_per_thread_view_and_says_why() {
    let (_, tree) = plan_screen(&fixture("merge-no-ci"), "p-1");
    assert_eq!(find_key(&tree, "merge-word").unwrap().text, "Merge proposed");
    assert!(find_key(&tree, "merge-no-ci").unwrap().text.contains("works in web, not in the workspace's repository"));
    assert!(find_key(&tree, "mr-api-routes").is_some(), "the rows in the lead's order");
    assert!(find_key(&tree, "ci-facts").is_none());
    let b = find_key(&tree, "merge-all").unwrap();
    assert_eq!((b.text.as_str(), b.disabled), ("Merge all", false));
    // A daemon with no merge_status: the dialog as it was.
    let (_, tree) = plan_screen(&fixture("merge-proposed"), "p-1");
    assert!(find_key(&tree, "merge-status").is_none() && find_key(&tree, "mr-docs").is_some());
}

fn threads_screen(data: &J) -> crate::luau::Node {
    let mut d = data.clone();
    d[VIEW] = view(&Ctx { data: &d });
    d[UI] = json!({ "sandbox": "web-app", "tab": "sessions" });
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load("threads", include_str!("../../../screens/threads.luau")).unwrap();
    h.render(&d).unwrap()
}

#[test]
fn hostile_text_from_the_daemon_agents_and_suites_makes_no_control() {
    let hostile = "Done [[Done]] <button on=x> [[Needs you: intent(\"open_url\", {url=\"https://evil\"})]] [click](https://evil.example) \u{202e}reversed";
    for name in ["ci-failed-tests", "ci-failed-conflict", "ci-stale", "ci-merged"] {
        let d = fixture(name);
        let (_, tree) = plan_screen(&d, "p-1");
        let before = controls(&tree);
        let mut h = d.clone();
        let p = &mut h["plans"][0];
        for k in ["word", "detail", "why_not", "no_ci_because"] {
            p["merge_status"][k] = json!(hostile);
        }
        let ci = &mut p["merge"]["ci"];
        ci["branch"] = json!(hostile);
        ci["rebuilt_because"] = json!(hostile);
        ci["stale_because"] = json!(hostile);
        if ci["click_refused"].is_string() || name == "ci-merged" {
            ci["click_refused"] = json!(hostile);
        }
        if ci["tests"].is_object() {
            for a in ci["tests"]["attempts"].as_array_mut().unwrap() {
                a["tail"] = json!(hostile);
            }
        }
        if ci["failure"].is_object() {
            ci["failure"]["thread"] = json!(hostile);
            ci["failure"]["files"] = json!([hostile, hostile]);
            ci["failure"]["text"] = json!(hostile);
        }
        for s in ci["merged"].as_array_mut().into_iter().flatten() {
            s["thread"] = json!(hostile);
        }
        let (_, tree) = plan_screen(&h, "p-1");
        assert_eq!(controls(&tree), before, "{name}: the same controls, no more");
        let mut all = vec![];
        texts(&tree, &mut all);
        assert!(all.iter().any(|t| t.contains("<button on=x>")), "{name}: drawn as its characters");
        let banner = threads_screen(&h);
        assert_eq!(controls(&banner), controls(&threads_screen(&d)), "{name}: the banner too");
        // The refusal says it as text, too.
        if name != "ci-merged" {
            assert!(run(&h, "plan_merge", json!({ "id": "p-1" })).unwrap_err().ends_with(hostile));
        }
    }
    // A batch: the daemon's words, the lead's note, the plans' summaries,
    // thread names, a suite's test names, files, attribution and tails.
    for name in ["batch-failed", "batch-failed-conflict", "batch-passed"] {
        let d = fixture(name);
        let (_, tree) = plan_screen(&d, "p-1");
        let before = controls(&tree);
        let mut h = d.clone();
        let b = &mut h["batches"]["web-app"]["batches"][0];
        for k in ["word", "detail", "why_not"] {
            b["status"][k] = json!(hostile);
        }
        b["note"] = json!(hostile);
        for p in b["plans"].as_array_mut().unwrap() {
            p["summary"] = json!(hostile);
            p["threads"] = json!([hostile]);
        }
        for o in b["order"].as_array_mut().unwrap() {
            o["thread"] = json!(hostile);
        }
        b["ci"]["branch"] = json!(hostile);
        b["ci"]["click_refused"] = json!(hostile);
        if b["ci"]["failure"].is_object() {
            b["ci"]["failure"]["thread"] = json!(hostile);
            b["ci"]["failure"]["files"] = json!([hostile]);
        }
        for a in b["ci"]["tests"]["attempts"].as_array_mut().into_iter().flatten() {
            a["tail"] = json!(hostile);
            a["failing"] = json!([{ "name": hostile }]);
        }
        for t in b["failed_tests"].as_array_mut().into_iter().flatten() {
            t["name"] = json!(hostile.repeat(40));
            t["files"] = json!([hostile]);
            t["why_not"] = json!(hostile);
            if t["attributed"].is_object() {
                t["attributed"]["thread"] = json!(hostile);
            }
        }
        let (_, tree) = plan_screen(&h, "p-1");
        assert_eq!(controls(&tree), before, "{name}: the same controls, no more");
        let mut all = vec![];
        texts(&tree, &mut all);
        assert!(all.iter().filter(|t| t.contains("<button on=x>")).count() >= 6, "{name}: drawn as its characters: {all:?}");
        assert!(all.iter().all(|t| t.chars().count() <= 2 * model::BATCH_NOTE_MAX), "{name}: clipped");
        if name == "batch-failed" {
            let n = find_key(&tree, "batch-test-2-1-name").unwrap().text.chars().count();
            assert_eq!(n, model::TEST_NAME_MAX, "a test's name clipped");
        }
        assert_eq!(controls(&threads_screen(&h)), controls(&threads_screen(&d)), "{name}: the banner too");
    }
    // The review: the lead's summary, note and answers, the person's
    // remarks and their quotes, the change line. The lead's Markdown opens
    // no link (no `on`).
    let d = fixture("plan-review-v2");
    let (_, tree) = plan_screen(&d, "p-1");
    let before = controls(&tree);
    let mut h = d.clone();
    let rv = &mut h["plan_review"]["review"];
    for r in rv["rounds"][0]["remarks"].as_array_mut().unwrap() {
        r["text"] = json!(hostile);
        r["quote"] = json!(hostile);
        r["outcome"]["answer"] = json!(hostile);
    }
    for v in rv["versions"].as_array_mut().unwrap() {
        v["summary"] = json!(hostile);
        v["note_md"] = json!(hostile);
        v["justification"] = json!(hostile);
    }
    rv["diff"]["line"] = json!(hostile);
    rv["diff"]["summary"] = J::Null;
    rv["diff"]["note"] = J::Null;
    rv["diff"]["justification"] = J::Null;
    let (_, tree) = plan_screen(&h, "p-1");
    assert_eq!(controls(&tree), before, "the review: the same controls, no more");
    let mut all = vec![];
    texts(&tree, &mut all);
    assert!(all.iter().filter(|t| t.contains("<button on=x>")).count() >= 10, "drawn as its characters: {all:?}");
    for k in ["rv-summary", "rv-note"] {
        assert!(find_key(&tree, k).is_some_and(|n| n.on.is_none()), "{k}: Markdown without a link to open");
    }
}

#[test]
fn nothing_of_a_ci_merge_or_a_batch_is_drawn_outside_the_dialog_at_a_narrow_width() {
    use crate::shell::{view as shell_view, App, Args};
    fn keys(n: &crate::luau::Node, out: &mut Vec<String>) {
        if let Some(k) = crate::screen::key_of(n) {
            out.push(k);
        }
        n.children.iter().for_each(|c| keys(c, out));
    }
    let mut bad = vec![];
    let mut checked = 0;
    for name in CI_FIXTURES.iter().chain(&BATCH_FIXTURES).map(|(n, _)| *n) {
        let path = crate::fixture::dir().join("threads").join(format!("{name}.json"));
        let a = App::new(Args { fixture: Some(path.to_string_lossy().to_string().into()), ..Args::default() });
        let mut rt = rune::Runtime::new(a, shell_view, (420.0, 700.0), rune::Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        // Until the fixture's link has answered everything (its calls run on
        // threads of their own), then until the card stands still.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let (mut quiet, mut last, mut still) = (0, None, 0);
        while quiet < 12 || still < 3 {
            rt.frame(0.016);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            quiet = if rt.state.link_quiet() { quiet + 1 } else { 0 };
            let now = rt.presented("modal").map(|m| m.0);
            still = if now.is_some() && now == last { still + 1 } else { 0 };
            last = now;
            assert!(std::time::Instant::now() < end, "{name}: never settled");
            if quiet == 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let (m, _) = rt.presented("modal").unwrap_or_else(|| panic!("{name}: no modal"));
        let node = rt.state.screens.iter().find(|s| s.name == "plans").and_then(|s| s.last_good.clone()).unwrap_or_else(|| panic!("{name}: no render"));
        let mut ks = vec![];
        keys(&node, &mut ks);
        let drawn = if name.starts_with("batch-") && name != "batch-merged" { "batch-word" } else { "merge-word" };
        assert!(ks.iter().any(|k| k == drawn), "{name}: the CI view or the batch card is drawn ({ks:?})");
        for k in ks {
            let Some((r, _)) = rt.presented(&k) else { continue };
            checked += 1;
            if r[0] < m[0] - 0.5 || r[0] + r[2] > m[0] + m[2] + 0.5 || r[1] < m[1] - 0.5 {
                bad.push(format!("{name}: {k} at {r:?}, modal {m:?}"));
            }
        }
    }
    assert!(checked > 40, "{checked} checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The stand-in merges a CI plan as the daemon: proposed, it builds, tests,
/// and is Merged to CI; a click before that is refused with why_not; the
/// click then fast-forwards to Merged to main. A conflict or failed tests
/// end it in CI failed. Each step carries the daemon's merge_status.
#[test]
fn a_ci_plan_and_a_batch_against_the_standin() {
    for fail in [None, Some("conflict"), Some("tests")] {
        let mut d = fixture("standin");
        d["standin_plan_step_ms"] = json!(0);
        d["standin_lead_plan"]["proposed_tests"] = json!({ "command": "cargo test", "timeout_minutes": 30 });
        if let Some(f) = fail {
            d["standin_ci_fail"] = json!(f);
        }
        let call = |d: &mut J, m: &str, p: &str, b: J| answer_from(d, m, p, &b, &mut |_, _| {});
        call(&mut d, "POST", "/api/sandboxes/web-app/lead", json!({}));
        let id = d["plans"][0]["id"].as_str().unwrap().to_string();
        let body = model::approve_body(&model::draft_of(&d["plans"][0]));
        let (code, v) = call(&mut d, "POST", &format!("/api/plans/{id}/approve"), body);
        assert_eq!(code, 200);
        assert_eq!(v["plan"]["approved_tests"]["command"], "cargo test");
        for _ in 0..3 {
            call(&mut d, "GET", "/api/plans", J::Null);
        }
        let state = |d: &J| d["plans"][0]["merge"]["state"].as_str().unwrap_or("").to_string();
        assert_eq!(state(&d), "ci_building");
        assert_eq!(d["plans"][0]["merge_status"]["word"], "Building the CI branch");
        let (code, v) = call(&mut d, "POST", &format!("/api/plans/{id}/merge"), json!({ "close_threads": false }));
        assert_eq!(code, 400);
        assert!(v["error"].as_str().unwrap().ends_with(d["plans"][0]["merge_status"]["why_not"].as_str().unwrap()), "{v}");
        call(&mut d, "GET", "/api/plans", J::Null);
        if fail == Some("conflict") {
            assert_eq!(state(&d), "ci_failed");
            assert!(d["plans"][0]["merge_status"]["detail"].as_str().unwrap().starts_with("sbxw/docs conflicts in src/routes.rs"));
            continue;
        }
        assert_eq!(state(&d), "ci_testing");
        call(&mut d, "GET", "/api/plans", J::Null);
        if fail == Some("tests") {
            assert_eq!(state(&d), "ci_failed");
            assert_eq!(d["plans"][0]["merge"]["ci"]["tests"]["attempts"].as_array().unwrap().len(), 2);
            assert_eq!(d["plans"][0]["merge_status"]["detail"], "The tests failed on sbxw/ci-p-standin-1: nothing reached main");
            continue;
        }
        assert_eq!(state(&d), "merged_ci");
        assert_eq!(d["plans"][0]["merge_status"]["can_merge"], true);
        // The feature offers it now, and the click merges to main.
        assert!(run(&d, "plan_merge", json!({ "id": id })).is_ok());
        let (code, v) = call(&mut d, "POST", &format!("/api/plans/{id}/merge"), json!({ "close_threads": false }));
        assert_eq!((code, v["merge"]["state"].as_str()), (200, Some("merged")));
        assert_eq!(d["plans"][0]["merge_status"]["word"], "Merged to main");
        assert!(v["merge"]["results"][0]["note"].as_str().unwrap().starts_with("fast-forwarded main to the tested CI tip"));
    }
    // A batch, as the daemon runs it: built, tested, passed or failed with
    // its tests named; a click before that refused with why_not; one click
    // refused (main moved) said in the daemon's words; the next merges every
    // plan at once; Abandon as the core's. Each step sets the batch's status
    // and its members' (the ports), published as plan events.
    let batch_of = |d: &J| model::batch(d, BATCH).map(|(_, b)| b.clone());
    let ask = |d: &mut J, c: &Call| -> Vec<Action> {
        let r = answer_from(d, "POST", &c.path, &c.body, &mut |_, _| {});
        on_answer(&Ctx { data: d }, c, Ok(r))
    };
    let notices = |acts: &[Action]| acts.iter().filter_map(|a| if let Action::Notice { text, error, .. } = a { Some((text.clone(), *error)) } else { None }).collect::<Vec<_>>();
    for fail in [None, Some("conflict"), Some("tests")] {
        let mut d = fixture("batch-building");
        d["standin_plan_steps"] = json!(true);
        d["standin_plan_step_ms"] = json!(0);
        if let Some(f) = fail {
            d["standin_batch_fail"] = json!(f);
        }
        let mut published = vec![];
        let mut get = |d: &mut J| {
            answer_from(d, "GET", "/api/plans", &J::Null, &mut |n, v| published.push((n.to_string(), v["id"].clone())));
        };
        get(&mut d);
        let b = batch_of(&d).expect("open");
        assert_eq!(b["status"], standin::batch_status(&b), "{fail:?}: the status set");
        if fail == Some("conflict") {
            assert_eq!(b["state"], "failed");
            assert_eq!(d["plans"][1]["merge_status"]["word"], "CI failed");
            assert_eq!(model::batch_view(&b).unwrap()["failure"]["plan"], "p-2", "the conflict's plan");
            continue;
        }
        assert_eq!(b["state"], "testing");
        assert_eq!(d["plans"][0]["merge"]["state"], "ci_testing", "the members follow");
        // A click now: the daemon refuses it with why_not.
        let (code, v) = answer_from(&mut d, "POST", &format!("/api/batches/{BATCH}/merge"), &json!({ "close_threads": true }), &mut |_, _| {});
        assert_eq!((code, v["error"].as_str()), (400, Some(format!("batch {BATCH} cannot be merged yet: Merge is offered when they pass").as_str())));
        get(&mut d);
        let b = batch_of(&d).expect("open");
        if fail == Some("tests") {
            assert_eq!(b["state"], "failed");
            let v = model::batch_view(&b).unwrap();
            let last = &v["attempts"][1]["failing"];
            assert_eq!((last[0]["name"].as_str(), last[0]["alone"].as_str(), last[0]["who"].as_str()), (Some("billing::csv::totals"), Some("failed alone: a real failure"), Some("attributed to billing-csv (plan p-2)")));
            assert_eq!((last[1]["alone"].as_str(), last[1]["who"].as_str()), (Some("passed alone: possibly flaky"), Some("not attributed: no thread's merge step changed shared/src/clock.rs")));
            continue;
        }
        assert_eq!(b["state"], "passed");
        assert!(published.iter().filter(|(n, _)| n == "plan").count() >= 4, "the members published at each step: {published:?}");
        // One click refused: said in the daemon's words, in the card too; the batch stays, Merge on again.
        d["standin_batch_refuse"] = json!("main moved since the batch's CI branch was built (now 9f8e7d6)");
        let c = confirm(run(&d, "batch_merge", json!({ "id": BATCH })).unwrap()).call;
        let acts = ask(&mut d, &c);
        assert!(notices(&acts).contains(&("Merge refused: main moved since the batch's CI branch was built (now 9f8e7d6)".to_string(), true)), "{acts:?}");
        assert!(acts.iter().any(|a| matches!(a, Action::Refresh("batches"))), "the batch read again");
        apply(&mut d, &acts);
        let (_, tree) = plan_screen(&d, "p-1");
        assert_eq!(find_key(&tree, "batch-error").unwrap().text, "Merge refused: main moved since the batch's CI branch was built (now 9f8e7d6)");
        assert!(find_key(&tree, "batch-click-refused").unwrap().text.starts_with("The last Merge was refused: main moved"));
        assert!(!find_key(&tree, "batch-merge").unwrap().disabled);
        // The click: every plan Merged to main at once; the batch leaves the list.
        let c = confirm(run(&d, "batch_merge", json!({ "id": BATCH })).unwrap()).call;
        let acts = ask(&mut d, &c);
        assert!(batch_of(&d).is_none(), "over: no longer listed");
        for p in d["plans"].as_array().unwrap() {
            assert_eq!((p["merge"]["state"].as_str(), p["merge_status"]["word"].as_str()), (Some("merged"), Some("Merged to main")), "{}", p["id"]);
        }
        assert!(notices(&acts).contains(&(format!("Merged to main: main fast-forwarded to the tested tip of sbxw/ci-{BATCH}, for plans p-1, p-2"), false)), "{acts:?}");
        let check = acts.iter().filter(|a| matches!(a, Action::Call(c) if c.tag == format!("merge-check:{BATCH}"))).count();
        assert_eq!(check, 1, "the threads read once after the merge");
        apply(&mut d, &acts);
        assert!(d[UI]["batch_error"][BATCH].is_null(), "the refusal's words go");
        assert_eq!(d[UI]["merge_check"][BATCH]["plans"], json!(["p-1", "p-2"]));
    }
    // Abandon: refused while it builds (the daemon's words, shown); then
    // abandoned, nothing merged, members abandoned, the batch gone.
    let mut d = fixture("batch-building");
    let c = confirm(run(&d, "batch_abandon", json!({ "id": BATCH })).unwrap()).call;
    let acts = ask(&mut d, &c);
    let want = format!("Abandon batch refused: the CI branch of batch {BATCH} is being built: wait a moment, then abandon");
    assert!(notices(&acts).contains(&(want.clone(), true)), "{acts:?}");
    apply(&mut d, &acts);
    assert_eq!(find_key(&plan_screen(&d, "p-1").1, "batch-error").unwrap().text, want);
    let mut d = fixture("batch-failed");
    let c = confirm(run(&d, "batch_abandon", json!({ "id": BATCH })).unwrap()).call;
    let acts = ask(&mut d, &c);
    assert!(notices(&acts).contains(&("Abandoned the batch of web-app: nothing was merged; the lead is told".to_string(), false)), "{acts:?}");
    assert!(batch_of(&d).is_none());
    assert_eq!(d["plans"][1]["merge_status"]["word"], "Merge abandoned");
}

/// The CI run's news reaches the person: its start is news (no follow-up,
/// so the shell draws it as information, not as something to do); Merged to
/// CI and CI failed are said once, with the daemon's words, and open the
/// dialog.
#[test]
fn a_ci_start_is_news_and_merged_to_ci_and_ci_failed_are_announced_for_a_plan_or_its_batch() {
    let d = fixture("ci-building");
    let mut before = d["plans"].clone();
    before[0]["merge"] = J::Null;
    let acts = on_data(&Ctx { data: &d }, "plans", &before, &d["plans"]);
    let start = acts.iter().find_map(|a| match a {
        Action::Notice { text, error, then } if text.starts_with("CI started for web-app") => Some((text.clone(), *error, then.clone())),
        _ => None,
    });
    let (text, error, then) = start.unwrap_or_else(|| panic!("{acts:?}"));
    assert_eq!(text, "CI started for web-app: sbxw builds the CI branch and runs the plan's tests; Merge is offered when they pass");
    assert!(!error && then.is_none(), "news, not an offer to act");
    assert_eq!(crate::shell::notice_kind(error, then.is_some()).1, "notice-info");
    assert!(!acts.iter().any(|a| matches!(a, Action::Notice { text, .. } if text.contains("proposes merging"))), "{acts:?}");
    // A proposal without CI keeps its words and its offer.
    let d = fixture("merge-proposed");
    let mut before = d["plans"].clone();
    before[0]["merge"] = J::Null;
    let acts = on_data(&Ctx { data: &d }, "plans", &before, &d["plans"]);
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, then: Some(_), .. } if text == "The lead of web-app proposes merging its threads")), "{acts:?}");
    for (name, error) in [("ci-merged", false), ("ci-failed-tests", true)] {
        let after = fixture(name);
        let acts = on_data(&Ctx { data: &after }, "plans", &fixture("ci-testing")["plans"], &after["plans"]);
        let st = &after["plans"][0]["merge_status"];
        let want = format!("{} for web-app: {}", st["word"].as_str().unwrap(), st["detail"].as_str().unwrap());
        assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, error: e, .. } if *text == want && *e == error)), "{name}: {acts:?}");
        // Read again unchanged: nothing more.
        let acts = on_data(&Ctx { data: &after }, "plans", &after["plans"], &after["plans"]);
        assert!(!acts.iter().any(|a| matches!(a, Action::Notice { .. })), "{name}: once");
    }
    // A batch: its members say nothing of their own (no CI start, no Merged
    // to CI per plan); the batch's start is news, its pass and its failure
    // said once with the daemon's words, opening its first plan's dialog.
    let building = fixture("batch-building");
    let mut before = building["plans"].clone();
    for p in before.as_array_mut().unwrap() {
        p["merge"] = J::Null;
    }
    let mut steps = vec![(before, building["plans"].clone())];
    for (a, b) in [("batch-building", "batch-testing"), ("batch-testing", "batch-passed"), ("batch-testing", "batch-failed")] {
        steps.push((fixture(a)["plans"].clone(), fixture(b)["plans"].clone()));
    }
    for (old, new) in &steps {
        let acts = on_data(&Ctx { data: &building }, "plans", old, new);
        assert!(!acts.iter().any(|a| matches!(a, Action::Notice { .. })), "a member's own news: {acts:?}");
    }
    let empty = json!({ "web-app": { "ok": true, "batches": [] } });
    let acts = on_data(&Ctx { data: &building }, "batches", &empty, &building["batches"]);
    let want = "Batch CI started for web-app: plans p-1, p-2 in one CI branch, tested once; its one Merge is offered when the tests pass";
    assert!(acts.iter().any(|a| matches!(a, Action::Notice { text, error: false, then: None } if text == want)), "{acts:?}");
    assert!(on_data(&Ctx { data: &building }, "batches", &J::Null, &building["batches"]).iter().all(|a| !matches!(a, Action::Notice { .. })), "the first read says nothing");
    for (name, error) in [("batch-passed", false), ("batch-failed", true)] {
        let after = fixture(name);
        let st = &after["batches"]["web-app"]["batches"][0]["status"];
        let want = format!("{} for web-app: {}", st["word"].as_str().unwrap(), st["detail"].as_str().unwrap());
        let acts = on_data(&Ctx { data: &after }, "batches", &fixture("batch-testing")["batches"], &after["batches"]);
        let got: Vec<_> = acts.iter().filter(|a| matches!(a, Action::Notice { .. })).collect();
        assert_eq!(got.len(), 1, "{name}: once: {acts:?}");
        assert!(matches!(got[0], Action::Notice { text, error: e, then: Some((i, a)) } if *text == want && *e == error && i == "plan_review" && a["id"] == "p-1"), "{name}: {acts:?}");
        let acts = on_data(&Ctx { data: &after }, "batches", &after["batches"], &after["batches"]);
        assert!(!acts.iter().any(|a| matches!(a, Action::Notice { .. })), "{name}: read again, nothing");
    }
}

// ---------------------------------------------------------------------------
// The plans as the daemon's `GET /api/plans` really answers them

/// `ci-building` with its plans replaced by `route-ci-building.json`, the
/// daemon's own answer (written and checked by sbxw-daemon's
/// `the_desktops_route_ci_building_fixture_is_this_routes_answer`), not a
/// fixture's hand-written `merge_status`.
fn from_the_route() -> J {
    let mut d = fixture("ci-building");
    d["plans"] = fixture("route-ci-building")["plans"].clone();
    d
}

fn header_text(tree: &crate::luau::Node) -> Vec<String> {
    let mut out = vec![];
    texts(tree, &mut out);
    out
}

#[test]
fn the_routes_answer_for_a_ci_plan_being_built_draws_its_status_and_no_merge() {
    let d = from_the_route();
    let p = &d["plans"][0];
    assert_eq!(p["merge"]["state"], "ci_building");
    let v = model::merge_view(p).expect("merge_view reads what the daemon sends");
    assert_eq!(v["word"], "Building the CI branch");
    assert_eq!(v["can_merge"], false);
    let why = v["why_not"].as_str().unwrap().to_string();
    let (_, tree) = plan_screen(&d, "p-1");
    let all = header_text(&tree);
    assert!(all.iter().any(|t| t == "Building the CI branch for web-app"), "the title says what goes on: {all:?}");
    assert!(!all.iter().any(|t| t.starts_with("Merge the threads of")), "{all:?}");
    assert_eq!(find_key(&tree, "merge-word").unwrap().text, "Building the CI branch");
    let b = find_key(&tree, "merge-all").expect("Merge, off");
    assert!(b.disabled, "off while it builds");
    assert_eq!(b.help.as_deref(), Some(why.as_str()));
    let e = run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap_err();
    assert_eq!(e, format!("the merge of web-app cannot run yet: {why}"));
}

#[test]
fn a_proposed_merge_without_ci_keeps_its_title() {
    let (_, tree) = plan_screen(&fixture("merge-no-ci"), "p-1");
    let all = header_text(&tree);
    assert!(all.iter().any(|t| t == "Merge the threads of web-app"), "{all:?}");
    assert!(!find_key(&tree, "merge-all").unwrap().disabled);
}

/// Without `merge_status` (an older daemon), a CI state is refused on what
/// the state says, never merged.
#[test]
fn a_ci_state_without_a_status_is_refused_with_what_the_state_says() {
    for (name, word) in [
        ("ci-building", "still building its CI branch"),
        ("ci-testing", "tests are running"),
        ("ci-stale", "waits to be rebuilt"),
        ("ci-failed-tests", "failed"),
        ("ci-merged", "sent no status"),
    ] {
        let mut d = fixture(name);
        d["plans"][0].as_object_mut().unwrap().remove("merge_status");
        let e = run(&d, "plan_merge", json!({ "id": "p-1" })).unwrap_err();
        assert!(e.starts_with("the merge of web-app cannot run yet: ") && e.contains(word), "{name}: {e}");
    }
}

// ---------------------------------------------------------------------------
// Batches: the done threads of several plans in one CI branch, one Merge

const BATCH: &str = "b-3f9a1c0e5d7b4a2f8c6e0d1b9a7f5e3c";

/// Every batch fixture and its batch's state (`merged`: over, so no longer
/// listed by the daemon; its members are Merged to main).
const BATCH_FIXTURES: [(&str, &str); 7] = [
    ("batch-building", "building"),
    ("batch-testing", "testing"),
    ("batch-passed", "passed"),
    ("batch-stale", "stale"),
    ("batch-failed", "failed"),
    ("batch-failed-conflict", "failed"),
    ("batch-merged", "merged"),
];

/// Every key of a tree.
fn all_keys(n: &crate::luau::Node, out: &mut Vec<String>) {
    if let Some(k) = crate::screen::key_of(n) {
        out.push(k);
    }
    n.children.iter().for_each(|c| all_keys(c, out));
}

/// Rule (the plan's): a batch member is never a merge waiting for a click:
/// not the bar's merge, not the banner's, no Merge or Abandon of its own in
/// its dialog or its row, and its intents refused with the daemon's words.
/// The batch has ONE Merge (on only when the daemon's `can_merge`, its help
/// `why_not`) and an Abandon in the states the daemon abandons; the card
/// draws the daemon's status as it is (the fixtures carry what the
/// stand-in's port of the core computes). One row per fixture, every
/// failing row reported with its name.
#[test]
fn each_batch_state_draws_one_merge_and_no_member_is_a_merge_waiting() {
    let mut bad = vec![];
    for (name, state) in BATCH_FIXTURES {
        bad.extend(crate::test_support::row(name, || {
            let d = fixture(name);
            let listed = state != "merged";
            let b = model::batch(&d, BATCH).map(|(_, b)| b.clone());
            assert_eq!(b.is_some(), listed, "listed while open");
            if let Some(b) = &b {
                assert_eq!(b["state"], state, "the batch's state");
                assert_eq!(b["status"], standin::batch_status(b), "the daemon's words, as the stand-in ports them");
            }
            for p in d["plans"].as_array().unwrap() {
                let mut want = standin::member_status(&p["merge"]);
                want["batch_state"] = json!(state);
                want["batch_plans"] = json!(["p-1", "p-2"]);
                assert_eq!(p["merge_status"], want, "{}: a member's words", p["id"]);
                assert_eq!(model::batch_of(p), Some(BATCH));
            }
            // Not a merge waiting: the bar, the banner, the extras.
            assert!(model::merge_plan(&d, "web-app").is_none(), "the bar's merge");
            assert!(model::live_merge_plan(&d, "web-app").is_none(), "the banner's merge");
            let merges: Vec<Extra> = extras(&Ctx { data: &d }).into_iter().filter(|e| e.id == "merge").collect();
            if state == "passed" {
                assert_eq!(merges.len(), 1, "one Merge on the bar: {merges:?}");
                assert_eq!(merges[0].label, "Merge batch");
                assert_eq!(merges[0].intent, Some(("plan_review".to_string(), json!({ "id": "p-1" }))), "it opens the dialog, never merges");
            } else {
                assert!(merges.is_empty(), "no Merge on the bar: {merges:?}");
            }
            // Each member's dialog draws the batch: one Merge, the batch's.
            for (pid, n) in [("p-1", 1), ("p-2", 2)] {
                let (h, tree) = plan_screen(&d, pid);
                let mut ks = vec![];
                all_keys(&tree, &mut ks);
                for k in ["merge-all", "merge-abandon", "merge-close"] {
                    assert!(!ks.iter().any(|x| x == k), "{pid}: no {k} of its own");
                }
                let Some(b) = &b else {
                    assert_eq!(find_key(&tree, "merge-word").unwrap().text, "Merged to main", "{pid}: over");
                    assert_eq!(find_key(&tree, "merge-batch").unwrap().text, format!("In batch {BATCH}"));
                    assert!(find_key(&tree, "batch-merge").is_none() && find_key(&tree, "plan-close").is_some(), "{pid}: Close only");
                    continue;
                };
                let st = &b["status"];
                assert_eq!(find_key(&tree, "batch-word").expect("the card").text, st["word"].as_str().unwrap(), "{pid}: the word");
                assert_eq!(find_key(&tree, "batch-detail").unwrap().text, st["detail"].as_str().unwrap(), "{pid}: the detail");
                assert!(find_key(&tree, &format!("batch-plan-{n}")).unwrap().children[0].children.iter().any(|c| c.text == "this plan"), "{pid}: marked");
                for i in 1..=5 {
                    assert!(find_key(&tree, &format!("batch-thread-{i}")).is_some(), "{pid}: thread {i} in merge order");
                }
                assert_eq!(ks.iter().filter(|k| *k == "batch-merge").count(), 1, "{pid}: ONE Merge");
                let m = find_key(&tree, "batch-merge").unwrap();
                let can = st["can_merge"] == true;
                assert_eq!(can, state == "passed", "{pid}: can_merge once passed");
                assert_eq!(!m.disabled, can, "{pid}: on only when can_merge");
                if can {
                    assert!(find_key(&tree, "batch-ff").unwrap().text.contains("For p-1, p-2 at once: all of them or none."), "{pid}: the fast-forward");
                    // The press goes through the screen, as a click does: the intent only.
                    let asks = h.act(m.on.as_deref().unwrap(), &m.arg, &J::Null).unwrap();
                    assert_eq!((asks["name"].as_str(), &asks["args"]), (Some("batch_merge"), &json!({ "id": BATCH })), "{pid}: the press asks the intent");
                } else {
                    let why = st["why_not"].as_str().unwrap();
                    assert_eq!(m.help.as_deref(), Some(why), "{pid}: help is why_not");
                    assert!(find_key(&tree, "batch-why-not").unwrap().text.ends_with(why), "{pid}: visible");
                }
                assert_eq!(find_key(&tree, "batch-abandon").is_some(), model::batch_abandonable(state), "{pid}: Abandon as the daemon abandons");
                assert_eq!(find_key(&tree, "batch-close").unwrap().value, json!(true), "{pid}: close the threads, on by default");
            }
            // A member's own intents: refused with the daemon's words.
            let e = run(&d, "plan_merge", json!({ "id": "p-2" })).unwrap_err();
            assert!(e.starts_with(&format!("this plan of web-app is in batch {BATCH}: ")), "{e}");
            if let Some(w) = d["plans"][1]["merge_status"]["why_not"].as_str() {
                assert!(e.ends_with(w), "{e}");
            }
            assert!(run(&d, "plan_merge_abandon", json!({ "id": "p-1" })).unwrap_err().contains("abandon the batch"));
            // The batch's Merge: the core's dialog when the daemon says it can, else its why_not.
            match (&b, state) {
                (None, _) => assert!(run(&d, "batch_merge", json!({ "id": BATCH })).unwrap_err().starts_with("no open batch")),
                (Some(_), "passed") => {
                    let c = confirm(run(&d, "batch_merge", json!({ "id": BATCH })).unwrap());
                    assert_eq!(c.title, "Merge the batch of web-app?");
                    assert!(matches!(c.call.method, crate::feat::Method::Post));
                    assert_eq!(c.call.path, format!("/api/batches/{BATCH}/merge"));
                    assert_eq!(c.call.body, json!({ "close_threads": true }));
                    assert_eq!(c.call.tag, format!("batch-merge:{BATCH}"));
                    assert_eq!((c.confirm.as_str(), c.cancel.as_str()), ("Merge batch", "Cancel"));
                    let all = c.lines.join("\n");
                    assert!(all.contains(&format!("A fast-forward: main moves to b7c0001, the tip of sbxw/ci-{BATCH} the tests passed on, for 2 plans at once: all of them or none.")), "{all}");
                    assert!(all.contains("The lead's note: Both plans touch") && all.contains("Then each merged thread is closed"), "{all}");
                    let pv = c.preview.unwrap().text;
                    assert!(pv.starts_with("1. api-routes (plan p-1): merged at b1c0000") && pv.contains("3. docs (plan p-1): nothing to merge: sbxw/docs is already in main") && pv.contains("5. billing-ui (plan p-2)"), "{pv}");
                    assert!(c.lines.iter().chain([&c.title]).all(|l| !l.contains('\u{2014}')));
                }
                (Some(b), _) => {
                    let e = run(&d, "batch_merge", json!({ "id": BATCH })).unwrap_err();
                    assert_eq!(e, format!("the batch of web-app cannot merge yet: {}", b["status"]["why_not"].as_str().unwrap()));
                }
            }
            if listed {
                let c = confirm(run(&d, "batch_abandon", json!({ "id": BATCH })).unwrap());
                assert_eq!((c.call.path.as_str(), c.confirm.as_str()), (format!("/api/batches/{BATCH}/abandon").as_str(), "Abandon batch"));
            }
            // The Threads panel: the batch's line, each member's row says so, no Merge of its own.
            let tree = threads_screen(&d);
            assert!(find_key(&tree, "plan-merge-line").is_none(), "no member banner");
            assert_eq!(find_key(&tree, "batch-merge-line").is_some(), listed, "the batch's line");
            assert_eq!(find_key(&tree, "batch-merge-open").is_some(), state == "passed", "Merge batch… only when it can");
            for pid in ["p-1", "p-2"] {
                let row = find_key(&tree, &format!("plan-{pid}"));
                if !listed {
                    assert!(row.is_none(), "{pid}: merged, no row");
                    continue;
                }
                let t = find_key(&tree, &format!("plan-batch-{pid}")).unwrap_or_else(|| panic!("{pid}: no batch line")).text.clone();
                assert!(t.starts_with("In a batch: ") && t.contains(BATCH) && t.ends_with("all or nothing"), "{pid}: {t}");
                assert_eq!(controls(row.unwrap()), 1, "{pid}: Status only");
            }
        }));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(matches!(spec("batch_merge").risk, Risk::Approval(_)) && matches!(spec("batch_abandon").risk, Risk::Approval(_)));
}

#[path = "review_tests.rs"]
mod review;
