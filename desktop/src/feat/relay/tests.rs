use super::*;
use crate::feat::Standin;
use crate::test_support::{asked as ask, intent as press, settle};

fn fixture(name: &str) -> J {
    let raw = match name {
        "basic" => include_str!("../../../fixtures/relay/basic.json"),
        // Written by the daemon from a live run (sbxw-daemon's clarify fixture test).
        "clarify" => include_str!("../../../fixtures/kanban/clarify.json"),
        _ => include_str!("../../../fixtures/relay/answered.json"),
    };
    let v: J = serde_json::from_str(raw).unwrap();
    v["daemon"].clone()
}

fn run(st: &mut State, d: &J, name: &'static str, args: J) -> Result<Vec<Action>, String> {
    st.act(&Ctx { data: d }, &ask(name, args))
}

/// The core's rule (`shell::features::admit`): an approval answers with its dialog only.
fn admit(risk: Risk, name: &str, a: Vec<Action>) -> Result<(), String> {
    match (risk, a.as_slice()) {
        (Risk::Direct, _) | (Risk::Approval(_), [Action::Confirm(_)] | [Action::Prepare(_)]) => Ok(()),
        _ => Err(format!("{name}: not the core's dialog")),
    }
}

fn spec(name: &str) -> &'static Spec {
    INTENTS.iter().find(|s| s.name == name).unwrap()
}

/// What the screen sees, after the actions ran.
fn ui(acts: &[Action]) -> J {
    acts.iter().rev().find_map(|a| match a {
        Action::Set { key, value } if key == UI => Some(value.clone()),
        _ => None,
    }).expect("relay_ui set")
}

#[test]
fn routing_and_releasing_are_approvals_and_refusing_is_direct() {
    for s in INTENTS {
        let gated = matches!(s.name, "relay_route" | "relay_send" | "relay_publish" | "follow_send" | "follow_choose");
        assert_eq!(matches!(s.risk, Risk::Approval(_)), gated, "{}", s.name);
        // No intent takes a file or an image.
        assert!(s.args.iter().all(|(k, _, _)| !matches!(*k, "path" | "paths" | "file" | "files" | "data" | "url")), "{}", s.name);
    }
}

#[test]
fn routing_shows_the_question_and_where_it_goes_and_checks_the_target() {
    let d = fixture("basic");
    let mut st = State::default();
    let a = run(&mut st, &d, "relay_route", json!({ "id": "r-1", "to": "api" })).unwrap();
    admit(spec("relay_route").risk, "relay_route", a.clone()).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!(c.title, "Send web-app's question to api?");
    assert_eq!(c.call.path, "/api/relay/r-1/route");
    assert_eq!(c.call.body, json!({ "to": "api" }));
    assert!(c.preview.as_ref().unwrap().text.contains("GET /v1/orders"));
    assert!(c.lines.iter().any(|l| l.contains("nothing reaches web-app until you release it")), "{:?}", c.lines);
    // The asker, a stopped sandbox, an unknown one, an unknown request, a screenshot: refused.
    assert!(run(&mut st, &d, "relay_route", json!({ "id": "r-1", "to": "web-app" })).unwrap_err().contains("asked"));
    assert!(run(&mut st, &d, "relay_route", json!({ "id": "r-1", "to": "data-pipeline" })).unwrap_err().contains("not running"));
    assert!(run(&mut st, &d, "relay_route", json!({ "id": "r-1", "to": "nowhere" })).is_err());
    assert!(run(&mut st, &d, "relay_route", json!({ "id": "r-99", "to": "api" })).unwrap_err().contains("not in the daemon's list"));
    assert!(run(&mut st, &d, "relay_route", json!({ "id": "r-2", "to": "api" })).unwrap_err().contains("screenshot"));
    // A round goes for a draft.
    let a = run(&mut st, &d, "relay_route", json!({ "id": "r-3", "to": "api" })).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert!(c.title.starts_with("Ask api to draft"), "{}", c.title);
    // Refusing: direct.
    let a = run(&mut st, &d, "relay_deny", json!({ "id": "r-1" })).unwrap();
    assert!(matches!(&a[0], Action::Call(c) if c.path == "/api/relay/r-1/deny"));
}

#[test]
fn the_answer_sent_is_the_one_typed_and_shown() {
    let d = fixture("basic");
    let mut st = State::default();
    assert!(run(&mut st, &d, "relay_send", json!({ "id": "r-1" })).unwrap_err().contains("Nothing to send"));
    run(&mut st, &d, "relay_set", json!({ "id": "r-1", "field": "own", "value": "It returns {orders, next}." })).unwrap();
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-1" })).unwrap();
    admit(spec("relay_send").risk, "relay_send", a.clone()).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert_eq!(c.call.body, json!({ "answer": "It returns {orders, next}." }));
    assert_eq!(c.preview.as_ref().unwrap().text, "It returns {orders, next}.");
    assert!(c.lines.iter().any(|l| l == "Written by: you."));

    // A routed answer: as the other agent wrote it, or as edited.
    let d = fixture("answered");
    let mut st = State::default();
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-1" })).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert!(c.call.body["answer"].as_str().unwrap().starts_with("It returns"));
    assert!(c.lines.iter().any(|l| l == "Written by: api."), "{:?}", c.lines);
    run(&mut st, &d, "relay_set", json!({ "id": "r-1", "field": "review", "value": "Trimmed: {orders, next}." })).unwrap();
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-1" })).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert_eq!(c.call.body["answer"], "Trimmed: {orders, next}.");
    assert!(c.lines.iter().any(|l| l == "Written by: api, as you edited it."));
}

#[test]
fn a_rounds_answers_are_masked_before_the_dialog_shows_them() {
    let d = fixture("basic");
    let mut st = State::default();
    assert!(run(&mut st, &d, "relay_send", json!({ "id": "r-3" })).unwrap_err().contains("No question answered"));
    run(&mut st, &d, "relay_set", json!({ "id": "r-3", "field": "answer", "index": 2, "value": "ask Jeanne Martin" })).unwrap();
    let a = run(&mut st, &d, "relay_use_rec", json!({ "id": "r-3", "index": 1 })).unwrap();
    assert_eq!(ui(&a)["forms"]["r-3"], json!(["8080, as in staging.", "ask Jeanne Martin"]));
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-3" })).unwrap();
    admit(spec("relay_send").risk, "relay_send", a.clone()).unwrap();
    let [Action::Prepare(p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!(p.call.path, "/api/voice/anonymise");
    assert_eq!(p.call.body["text"], "Q1 : 8080, as in staging.\nQ2 : ask Jeanne Martin");
    // The daemon's masking: the dialog shows and sends the masked text.
    let mut raw = d.clone();
    let (_, masked) = crate::feat::answer_from(&mut raw, "POST", "/api/voice/anonymise", &p.call.body, &mut |_, _| {});
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &masked).unwrap();
    assert_eq!(c.call.body["answer"], "Q1 : 8080, as in staging.\nQ2 : ask Personne A");
    assert_eq!(c.preview.as_ref().unwrap().text, "Q1 : 8080, as in staging.\nQ2 : ask Personne A");
    assert!(c.lines.iter().any(|l| l.contains("1 piece of personal data masked")));
    // A masking that failed sends nothing.
    assert!((p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": false, "error": "rules file" })).unwrap_err().contains("masking"));

    // A round about a ticket whose issue may be asked (the daemon's own
    // answer): "Ask on the issue" opens the questions only, editable, under
    // the fixed first line shown apart; publishing is masked first, then
    // ONE dialog shows exactly what is posted and where.
    let d = fixture("clarify");
    let mut st = State::default();
    let a = run(&mut st, &d, "relay_open", json!({ "id": "r-2" })).unwrap();
    let iss = &ui(&a)["issue"]["r-2"];
    assert_eq!((iss["offered"].as_bool(), iss["editing"].as_bool(), iss["key"].as_str()), (Some(true), Some(false), Some("acme/web#3")));
    assert!(run(&mut st, &d, "relay_set", json!({ "id": "r-2", "field": "issue", "value": "x" })).is_err(), "not before Ask on the issue");
    let a = run(&mut st, &d, "relay_issue", json!({ "id": "r-2", "on": true })).unwrap();
    let iss = &ui(&a)["issue"]["r-2"];
    assert_eq!((iss["editing"].as_bool(), iss["text"].as_str()), (Some(true), Some("1. Browsers\nWhich browsers?")), "the questions, no recommendation");
    assert_eq!(iss["head"], "[sbxw agent] Question from the lead of web:");
    run(&mut st, &d, "relay_set", json!({ "id": "r-2", "field": "issue", "value": "Which browsers? Ask Jeanne Martin." })).unwrap();
    let a = run(&mut st, &d, "relay_publish", json!({ "id": "r-2" })).unwrap();
    admit(spec("relay_publish").risk, "relay_publish", a.clone()).unwrap();
    let [Action::Prepare(p)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!((p.call.path.as_str(), p.call.body["text"].as_str()), ("/api/voice/anonymise", Some("Which browsers? Ask Jeanne Martin.")));
    let mut raw = d.clone();
    let (_, masked) = crate::feat::answer_from(&mut raw, "POST", "/api/voice/anonymise", &p.call.body, &mut |_, _| {});
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &masked).unwrap();
    assert_eq!(c.call.path, "/api/relay/r-2/publish");
    assert_eq!(c.call.body, json!({ "text": "Which browsers? Ask Personne A." }));
    assert_eq!(c.preview.as_ref().unwrap().text, "[sbxw agent] Question from the lead of web:\n\nWhich browsers? Ask Personne A.");
    assert!(c.title.contains("acme/web#3"));
    assert!(c.lines.iter().any(|l| l.contains("T-3 goes back to Backlog")) && c.lines.iter().any(|l| l.contains("leave T-3 out of the plan")), "{:?}", c.lines);
    assert!((p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": false, "error": "rules file" })).unwrap_err().contains("Not published"));
    // Published through the stand-in: settled, said so, the text forgotten.
    let mut raw = d.clone();
    let (code, _) = crate::feat::answer_from(&mut raw, "POST", "/api/relay/r-2/publish", &c.call.body, &mut |_, _| {});
    assert_eq!(code, 200);
    let r = raw["relay"]["requests"].as_array().unwrap().iter().find(|r| r["id"] == "r-2").unwrap().clone();
    assert_eq!((r["state"].as_str(), r["ticket"]["published"].as_bool()), (Some("approved"), Some(true)));
    // A round about a ticket with no issue: not offered, and why.
    let iss = &ui(&run(&mut st, &d, "relay_open", json!({ "id": "r-3" })).unwrap())["issue"]["r-3"];
    assert_eq!(iss["offered"], false);
    assert!(iss["why_not"].as_str().unwrap().contains("no tracker issue"));
    assert!(run(&mut st, &d, "relay_issue", json!({ "id": "r-3", "on": true })).unwrap_err().contains("no tracker issue"));
    assert!(run(&mut st, &d, "relay_publish", json!({ "id": "r-3" })).is_err());
    // The round already published: nothing more.
    assert!(run(&mut st, &d, "relay_publish", json!({ "id": "r-1" })).is_err());
}

#[test]
fn a_draft_fills_the_form_and_can_be_cleared() {
    let d = fixture("answered");
    let mut st = State::default();
    let a = run(&mut st, &d, "relay_open", json!({ "id": "r-3" })).unwrap();
    assert_eq!(ui(&a)["forms"]["r-3"], json!(["8081", "Keep the cookie"]));
    let a = run(&mut st, &d, "relay_clear", json!({ "id": "r-3" })).unwrap();
    assert_eq!(ui(&a)["forms"]["r-3"], json!(["", ""]));
}

#[test]
fn images_come_only_from_the_core_and_the_dialog_counts_them() {
    let d = fixture("basic");
    let mut st = State::default();
    // A path from a screen (or anyone else) is never read.
    for args in [json!({ "id": "r-2", "path": "/etc/passwd" }), json!({ "id": "r-2", "files": ["/home/me/.ssh/id_ed25519"] })] {
        assert!(run(&mut st, &d, "relay_shot_choose", args).unwrap_err().contains("never an argument"));
    }
    assert!(run(&mut st, &d, "relay_shot_paste", json!({ "id": "r-1" })).unwrap_err().contains("does not ask for a screenshot"));
    // The core hands images over; the screen sees labels only.
    let png = shots::tests::png(800, 600);
    let a = st.take_images(&Ctx { data: &d }, vec![(png.clone(), "from clipboard".into()), (png.clone(), "after.png".into()), (b"junk".to_vec(), "notes.txt".into())]);
    assert!(a.iter().any(|x| matches!(x, Action::Notice { error: true, text, .. } if text.contains("notes.txt"))));
    let u = ui(&a);
    assert_eq!(u["shots"]["r-2"].as_array().unwrap().len(), 2);
    assert!(!u.to_string().contains("iVBOR"), "no image bytes reach the screen");
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-2" })).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert_eq!(c.title, "Send 2 images to web-app?");
    assert!(c.lines.iter().any(|l| l.starts_with("1. from clipboard · 800×600")), "{:?}", c.lines);
    assert!(c.lines.iter().any(|l| l.starts_with("Total:")));
    assert_eq!(c.call.body["images"].as_array().unwrap().len(), 2);
    assert!(c.call.body["images"][0].as_str().unwrap().starts_with("data:image/png;base64,"));
    run(&mut st, &d, "relay_shot_remove", json!({ "id": "r-2", "index": 1 })).unwrap();
    run(&mut st, &d, "relay_set", json!({ "id": "r-2", "field": "caption", "value": "the 375px breakpoint" })).unwrap();
    let a = run(&mut st, &d, "relay_send", json!({ "id": "r-2" })).unwrap();
    let [Action::Confirm(c)] = a.as_slice() else { panic!() };
    assert_eq!(c.title, "Send 1 image and your words to web-app?");
    assert_eq!(c.call.body["answer"], "the 375px breakpoint");
}

#[test]
fn an_agents_choice_is_sent_once_every_question_has_a_pick() {
    let d = fixture("basic");
    let mut st = State::default();
    let a = run(&mut st, &d, "agent_pick", json!({ "sandbox": "shop", "step": 1, "option": 2 })).unwrap();
    let [Action::Call(c), _] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!(c.path, "/api/answer");
    assert_eq!(c.body, json!({ "sandbox": "shop", "mode": "claude", "index": 2, "indices": [2] }));
    // Two questions in a thread: nothing goes until both are picked.
    let a = run(&mut st, &d, "agent_pick", json!({ "sandbox": "api", "thread": "auth", "step": 1, "option": 1 })).unwrap();
    assert!(!a.iter().any(|x| matches!(x, Action::Call(_))));
    assert_eq!(ui(&a)["picks"]["api::auth"], json!([1, 0]));
    let a = run(&mut st, &d, "agent_pick", json!({ "sandbox": "api", "thread": "auth", "step": 2, "option": 2 })).unwrap();
    let Some(Action::Call(c)) = a.first() else { panic!() };
    assert_eq!(c.body, json!({ "sandbox": "api", "mode": "thread:auth", "index": 1, "indices": [1, 2] }));
    // Out of range, unknown session, Jarvis's own (its panel answers it): refused.
    assert!(run(&mut st, &d, "agent_pick", json!({ "sandbox": "shop", "step": 1, "option": 9 })).is_err());
    assert!(run(&mut st, &d, "agent_pick", json!({ "sandbox": "nowhere", "step": 1, "option": 1 })).is_err());
    assert!(run(&mut st, &d, "agent_pick", json!({ "sandbox": "sbxw-jarvis", "step": 1, "option": 1 })).is_err());
}

#[test]
fn a_new_request_is_a_notice_that_opens_the_panel() {
    let d = fixture("basic");
    let mut st = State::default();
    let one = json!({ "requests": [d["relay"]["requests"][0]] });
    let a = st.on_data(&Ctx { data: &d }, "relay", &json!({ "requests": [] }), &one);
    assert!(a.iter().any(|x| matches!(x, Action::Notice { text, then: Some((n, _)), .. } if text.starts_with("web-app asks: What shape") && n == "relay_open")), "{a:?}");
    assert!(a.contains(&Action::OpenPanel(SCREEN.into())));
    // Seen once only.
    assert!(!st.on_data(&Ctx { data: &d }, "relay", &one, &one).iter().any(|x| matches!(x, Action::Notice { .. })));
    // A session that starts waiting with no question and no activity line:
    // the notice names its agent by its report's word (today's with none),
    // and so does the panel's card.
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(SCREEN, include_str!("../../../screens/relay.luau")).unwrap();
    for (sb, agent, said) in [("web-app", J::Null, "Claude is waiting for you."), ("api", json!("claude"), "Claude is waiting for you."), ("docs", json!("codex"), "Codex is waiting for you."), ("ops", json!("<b>other</b>"), "<b>other</b> is waiting for you.")] {
        let mut info = json!({ "sandbox": sb, "state": "attention", "origin": "tty", "session_id": format!("w-{sb}"), "ts": 9 });
        if !agent.is_null() {
            info["agent"] = agent;
        }
        let a = st.on_event(&Ctx { data: &d }, "session", &info);
        assert!(a.iter().any(|x| matches!(x, Action::Notice { text, .. } if *text == format!("{sb} asks: {said}"))), "{sb}: {a:?}");
        let data = json!({ "relay": { "requests": [] }, "relay_ui": {}, "sandboxes": d["sandboxes"], "sessions": [info], "app": {} });
        let (mut k, mut t) = (vec![], vec![]);
        walk(&h.render(&data).unwrap(), &mut k, &mut t);
        assert!(t.iter().any(|x| x == said), "{sb}: the card says {said}: {t:?}");
    }
    let x = extras(&Ctx { data: &d });
    assert!(x.iter().any(|e| e.place == Place::Topbar && e.count == Some(5)), "{x:?}");
    assert!(x.iter().any(|e| e.place == Place::Sandbox("web-app".into()) && e.count == Some(3)));
}

#[test]
fn the_stand_in_follows_the_daemons_rules() {
    let mut d = fixture("basic");
    let mut events = vec![];
    let mut publish = |n: &str, v: J| events.push((n.to_string(), v));
    let mut st = Standin { data: &mut d, publish: &mut publish };
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-2/route", &json!({ "to": "api" })).unwrap().0, 400);
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-1/route", &json!({ "to": "web-app" })).unwrap().0, 400);
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-1/route", &json!({ "to": "api" })).unwrap().0, 200);
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-2/approve", &json!({})).unwrap().0, 400, "nothing to send");
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-2/approve", &json!({ "images": ["data:image/png;base64,AAAA"] })).unwrap().0, 200);
    assert_eq!(standin::route(&mut st, "POST", "/api/relay/r-2/deny", &json!({})).unwrap().0, 400, "settled");
    assert_eq!(d["relay"]["requests"][0]["state"], "answered");
    assert_eq!(d["relay"]["requests"][1]["shot_count"], 1);
    assert!(events.iter().any(|(n, v)| n == "relay" && v["state"] == "routed"));
}

fn relay_data(reqs: J) -> J {
    let mut d = fixture("basic");
    d["relay"] = json!({ "requests": reqs });
    d
}

fn req(id: &str, created: u64, extra: J) -> J {
    let mut r = json!({ "id": id, "from": "web-app", "kind": "question", "question": "Confidential: the Falcon budget?", "state": "pending", "created_ms": created, "updated_ms": created, "shot_count": 0 });
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn notices(a: &[Action]) -> Vec<(String, Option<(String, J)>)> {
    a.iter().filter_map(|a| match a {
        Action::Notice { text, then, .. } => Some((text.clone(), then.clone())),
        _ => None,
    }).collect()
}

/// A daemon that gives an id again (after a restart) gives a new request:
/// announced, and nothing typed for the old one carries over. Several new at
/// once: one notice, naming the oldest, so it stays while it waits.
#[test]
fn the_announced_set_is_keyed_by_id_and_creation_time_and_several_new_ones_are_one_notice() {
    let mut st = State::default();
    let empty = relay_data(json!([]));
    st.on_data(&Ctx { data: &empty }, "relay", &J::Null, &empty["relay"]);
    let one = relay_data(json!([req("r-1", 100, json!({}))]));
    let a = st.on_data(&Ctx { data: &one }, "relay", &empty["relay"], &one["relay"]);
    assert_eq!(notices(&a).len(), 1, "{a:?}");
    run(&mut st, &one, "relay_set", json!({ "id": "r-1", "field": "own", "value": "my draft" })).unwrap();
    // The same request again: quiet.
    assert!(notices(&st.on_data(&Ctx { data: &one }, "relay", &one["relay"], &one["relay"])).is_empty());
    // The same id, another creation time: a new request.
    let again = relay_data(json!([req("r-1", 900, json!({}))]));
    let a = st.on_data(&Ctx { data: &again }, "relay", &one["relay"], &again["relay"]);
    assert_eq!(notices(&a).len(), 1, "a reused id is announced: {a:?}");
    assert!(st.own.get("r-1").is_none(), "the old request's draft is not the new one's");
    // Settled and gone: forgotten.
    st.on_data(&Ctx { data: &empty }, "relay", &again["relay"], &empty["relay"]);
    assert!(st.announced.is_empty() && st.born.is_empty(), "{:?} {:?}", st.announced, st.born);
    // Several new at once (a fresh state, so none is known yet).
    let mut st = State::default();
    st.on_data(&Ctx { data: &empty }, "relay", &J::Null, &empty["relay"]);
    let two = relay_data(json!([req("r-2", 300, json!({})), req("r-1", 100, json!({}))]));
    let n = notices(&st.on_data(&Ctx { data: &two }, "relay", &empty["relay"], &two["relay"]));
    assert_eq!(n, vec![("2 requests from agents wait for you".to_string(), Some(("relay_open".to_string(), json!({ "id": "r-1" }))))], "several new requests: one notice on the oldest");
}

/// The daemon's reminder (`reminded_ms`): a notice once, offering the
/// request, and the panel reads it as waiting long.
#[test]
fn a_reminded_request_is_a_notice_once_and_reads_as_waiting_long() {
    let mut st = State::default();
    let one = relay_data(json!([req("r-1", 100, json!({}))]));
    st.on_data(&Ctx { data: &one }, "relay", &J::Null, &one["relay"]);
    let late = relay_data(json!([req("r-1", 100, json!({ "reminded_ms": 600_100 }))]));
    let a = st.on_data(&Ctx { data: &late }, "relay", &one["relay"], &late["relay"]);
    let n = notices(&a);
    assert_eq!(n.len(), 1, "{a:?}");
    assert_eq!(n[0].0, "web-app has waited 10 minutes for you: a question");
    assert_eq!(n[0].1, Some(("relay_open".into(), json!({ "id": "r-1" }))));
    assert_eq!(ui(&a)["waited"], json!(["r-1"]));
    assert!(notices(&st.on_data(&Ctx { data: &late }, "relay", &late["relay"], &late["relay"])).is_empty(), "once");
    // Already reminded when the app starts: no notice, still marked.
    let mut fresh = State::default();
    let a = fresh.on_data(&Ctx { data: &late }, "relay", &J::Null, &late["relay"]);
    assert!(notices(&a).iter().all(|(t, _)| !t.contains("10 minutes")), "{a:?}");
    assert_eq!(ui(&a)["waited"], json!(["r-1"]));
}

/// Which notices stay: a relay request's while it waits for the person.
#[test]
fn notice_due_is_a_waiting_relay_request() {
    let d = fixture("basic");
    let data = d.as_object().unwrap().clone();
    let open = |args: J| Some(("relay_open".to_string(), args));
    assert!(notice_due(open(json!({ "id": "r-1" })).as_ref(), &data), "r-1 waits");
    assert!(!notice_due(open(json!({})).as_ref(), &data), "no request named: an agent's question, goes after its time");
    assert!(!notice_due(open(json!({ "id": "r-99" })).as_ref(), &data), "gone");
    assert!(!notice_due(Some(&("network_show".to_string(), json!({ "id": "r-1" }))), &data));
    assert!(!notice_due(None, &data));
    let routed = relay_data(json!([req("r-1", 1, json!({ "state": "routed", "to": "api" }))]));
    assert!(!notice_due(open(json!({ "id": "r-1" })).as_ref(), routed.as_object().unwrap()), "out with a sandbox: not the person's");
}

// ── The screen ────────────────────────────────────────────────────────────

const CLARIFY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/clarify.json");

/// Every key and every text of a rendered tree.
fn walk(n: &crate::luau::Node, keys: &mut Vec<String>, texts: &mut Vec<String>) {
    if let Some(k) = crate::screen::key_of(n) {
        keys.push(k);
    }
    if !n.text.is_empty() {
        texts.push(n.text.clone());
    }
    n.children.iter().for_each(|c| walk(c, keys, texts));
}

/// New test a_round_about_a_ticket_is_drawn_with_ask_on_the_issue_or_why_not:
/// no relay test renders the Requests panel's screen; this one does, on the
/// daemon's own answer (fixtures/kanban/clarify.json), in each state.
#[test]
fn a_round_about_a_ticket_is_drawn_with_ask_on_the_issue_or_why_not() {
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(SCREEN, include_str!("../../../screens/relay.luau")).unwrap();
    let d = fixture("clarify");
    let draw = |st: &mut State, steps: &[(&'static str, J)]| {
        for (name, args) in steps {
            run(st, &d, name, args.clone()).unwrap();
        }
        let data = json!({ "relay": d["relay"], "relay_ui": st.ui(&Ctx { data: &d }), "sandboxes": d["sandboxes"], "app": {} });
        let node = h.render(&data).unwrap();
        let (mut k, mut t) = (vec![], vec![]);
        walk(&node, &mut k, &mut t);
        (k, t)
    };
    let mut st = State::default();
    // One title, the panel header's: the screen draws no "Requests" of its
    // own; what waits is a small line, only when something waits.
    let (k, t) = draw(&mut st, &[]);
    assert!(!t.iter().any(|x| x == "Requests"), "no second title: {t:?}");
    assert!(k.iter().any(|x| x == "relay-waiting"), "clarify holds pending requests: the waiting line: {k:?}");
    {
        let empty = json!({ "relay": { "requests": [] }, "relay_ui": {}, "sandboxes": d["sandboxes"], "app": {} });
        let node = h.render(&empty).unwrap();
        let (mut k, mut t) = (vec![], vec![]);
        walk(&node, &mut k, &mut t);
        assert!(!k.iter().any(|x| x == "relay-waiting") && !t.iter().any(|x| x == "Requests"), "empty: no count, no title: {k:?} {t:?}");
    }
    let (k, _) = draw(&mut st, &[("relay_open", json!({ "id": "r-2" }))]);
    assert!(k.iter().any(|x| x == "relay-issue-open-r-2"), "Ask on the issue is drawn: {k:?}");
    assert!(k.iter().any(|x| x == "relay-send-r-2"), "beside the answer form");
    let (k, t) = draw(&mut st, &[("relay_issue", json!({ "id": "r-2", "on": true }))]);
    for want in ["relay-issue-head-r-2", "relay-issue-text-r-2", "relay-publish-r-2", "relay-issue-back-r-2"] {
        assert!(k.iter().any(|x| x == want), "{want} drawn");
    }
    assert!(!k.iter().any(|x| x == "relay-send-r-2"), "the editor replaces the answer form");
    assert!(t.iter().any(|x| x == "[sbxw agent] Question from the lead of web:"), "the fixed first line, apart");
    let (k, _) = draw(&mut st, &[("relay_issue", json!({ "id": "r-2", "on": false }))]);
    assert!(k.iter().any(|x| x == "relay-issue-open-r-2") && !k.iter().any(|x| x == "relay-issue-head-r-2"), "back to answering");
    // Not offered: why, and no button.
    let (k, t) = draw(&mut st, &[("relay_open", json!({ "id": "r-3" }))]);
    assert!(!k.iter().any(|x| x == "relay-issue-open-r-3"));
    assert!(t.iter().any(|x| x.contains("About ticket T-4") && x.contains("no tracker issue")), "the reason is shown");
    // The round already published says so.
    let (_, t) = draw(&mut st, &[("relay_open", json!({ "id": "r-1" }))]);
    assert!(t.iter().any(|x| x.starts_with("Published on issue acme/web#1.")), "{t:?}");
    // A routed request its agent has not read yet says why under it, in the
    // daemon's words; once read (no `waiting`), nothing.
    let why = "Waiting for api's agent: it is working";
    for (waiting, want) in [(json!(why), true), (J::Null, false)] {
        let mut d2 = d.clone();
        d2["relay"]["requests"].as_array_mut().unwrap().push(json!({ "id": "r-9", "from": "web", "to": "api", "kind": "question", "question": "Which port?",
            "state": "routed", "shot_count": 0, "created_ms": 1_795_000_000_001u64, "updated_ms": 1_795_000_000_001u64, "waiting": waiting }));
        let mut st = State::default();
        run(&mut st, &d2, "relay_open", json!({ "id": "r-9" })).unwrap();
        let node = h.render(&json!({ "relay": d2["relay"], "relay_ui": st.ui(&Ctx { data: &d2 }), "sandboxes": d2["sandboxes"], "app": {} })).unwrap();
        let (mut k, mut t) = (vec![], vec![]);
        walk(&node, &mut k, &mut t);
        assert!(t.iter().any(|x| x.starts_with("Sent to api")), "the routed card is drawn: {t:?}");
        assert_eq!(t.iter().any(|x| x == why), want, "the waiting reason, only while unread: {t:?}");
    }

    // In the App, as a press on the panel runs them (the shared `intent`, by
    // `Host::intents`, which pushes the data to the screens after): open, Ask
    // on the issue, Back.
    let mut a = crate::shell::App::new(crate::shell::Args { fixture: Some(CLARIFY.into()), ..Default::default() });
    a.store = crate::shell::store::Store::memory();
    let mut rt = rune::Runtime::new(a, crate::shell::view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    settle(&mut rt);
    let drawn = |rt: &rune::Runtime<crate::shell::App>| {
        let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).expect("the panel drawn");
        let (mut k, mut t) = (vec![], vec![]);
        walk(&node, &mut k, &mut t);
        k
    };
    press(&mut rt, "relay_open", json!({ "id": "r-3" }));
    assert!(drawn(&rt).iter().any(|x| x == "relay-card-r-3"), "opened on r-3");
    // The panel's header starts on the body's left edge: its icon where the
    // screen's first element (the waiting line, or the card) starts, its
    // title one icon and one gap after (it was 4 pt further, XS, inside).
    settle(&mut rt);
    let head = rt.presented("panel-tab-relay").expect("the panel's header").0;
    let title = rt.presented("panel-title-relay").expect("the header's title").0;
    let first = rt.presented("relay-waiting").or_else(|| rt.presented("relay-card-r-3")).expect("the body's first element").0;
    assert!((head[0] - first[0]).abs() <= 0.5, "the header at {} pt, the body at {} pt", head[0], first[0]);
    let want = first[0] + crate::theme::icon::MEDIUM + crate::theme::spacing::SM;
    assert!((title[0] - want).abs() <= 0.5, "the title at {} pt, not {want} (icon on the body's edge)", title[0]);
    press(&mut rt, "relay_open", json!({ "id": "r-2" }));
    press(&mut rt, "relay_issue", json!({ "id": "r-2", "on": true }));
    assert!(drawn(&rt).iter().any(|x| x == "relay-issue-head-r-2"), "the editor drawn");
    press(&mut rt, "relay_issue", json!({ "id": "r-2", "on": false }));
    let k = drawn(&rt);
    assert!(k.iter().any(|x| x == "relay-issue-open-r-2") && !k.iter().any(|x| x == "relay-issue-head-r-2"), "Back redraws the answer form: {k:?}");
}
