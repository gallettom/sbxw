use crate::http::{agent_router, ui_router};
use crate::testing::{app, signed_in};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

const HOST: &str = "127.0.0.1:7681";

async fn call(router: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = router.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 64 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn post(path: &str, token: Option<&str>, body: Value) -> Request<Body> {
    let mut b = Request::builder().method("POST").uri(path).header("host", HOST).header("content-type", "application/json");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    b.body(Body::from(body.to_string())).unwrap()
}

fn get(path: &str) -> Request<Body> {
    Request::builder().uri(path).header("host", HOST).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn the_ui_writes_tickets_with_its_token_and_agents_only_read_their_own() {
    let (_d, app) = app();
    // No UI token: refused.
    assert_eq!(call(ui_router(app.clone()), get("/api/tickets")).await.0, StatusCode::UNAUTHORIZED);
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha", None, json!({ "title": "Export as PDF", "description": "With the logo", "priority": "p1" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ticket"]["num"], "T-1");
    // A file as raw bytes, its name only shown.
    let req = Request::builder().method("POST").uri("/api/tickets/alpha/1/files?name=..%2F..%2F%3Cscript%3E.html").header("host", HOST).body(Body::from("<script>alert(1)</script>")).unwrap();
    let (s, v) = call(signed_in(app.clone()), req).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ticket"]["files"][0]["name"], "<script>.html");
    let fid = v["ticket"]["files"][0]["id"].as_str().unwrap().to_string();
    // Served as plain text, never as a page.
    let res = signed_in(app.clone()).oneshot(get(&format!("/api/tickets/alpha/1/files/{fid}"))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/plain; charset=utf-8");
    assert_eq!(res.headers()["x-content-type-options"], "nosniff");
    assert!(res.headers()["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    assert!(res.headers()["content-security-policy"].to_str().unwrap().contains("sandbox"));
    assert_eq!(call(signed_in(app.clone()), get("/api/tickets/alpha/1/files/..%2Ftickets.json")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(signed_in(app.clone()), get("/api/tickets/..%2F..%2Fetc/1")).await.0, StatusCode::BAD_REQUEST);
    // The board: every column, counts, labels, the card ready to draw.
    let (_, b) = call(signed_in(app.clone()), get("/api/tickets?sandbox=alpha")).await;
    let cols = b["board"]["columns"].as_array().unwrap();
    assert_eq!(cols.iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["backlog", "planned", "progress", "test", "ready", "merged"]);
    let card = &cols[1]["cards"][0];
    assert_eq!((card["num"].as_str(), card["column"].as_str(), card["can"]["reorder"].as_bool()), (Some("T-1"), Some("planned"), Some(true)));
    assert_eq!(card["marks"][0]["label"], "P1");
    assert!(b["board"]["counts_line"].as_str().unwrap().starts_with("1 planned"));
    // Agents: their own sandbox's list, never another's; no agent route writes.
    let alpha = app.store.token(sbxw_core::SandboxRef::parse("alpha").unwrap()).unwrap();
    let beta = app.store.token(sbxw_core::SandboxRef::parse("beta").unwrap()).unwrap();
    assert_eq!(call(agent_router(app.clone()), post("/api/tickets/list", None, json!({}))).await.0, StatusCode::UNAUTHORIZED);
    let (_, v) = call(agent_router(app.clone()), post("/api/tickets/list", Some(&alpha), json!({ "sandbox": "beta" }))).await;
    assert!(v["text"].as_str().unwrap().contains("Export as PDF"));
    let (_, v) = call(agent_router(app.clone()), post("/api/tickets/list", Some(&beta), json!({ "sandbox": "alpha" }))).await;
    assert!(!v["text"].as_str().unwrap().contains("Export"), "{v}");
    let (s, _) = call(agent_router(app.clone()), post("/api/tickets/read", Some(&beta), json!({ "id": "T-1", "sandbox": "alpha" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "beta has no T-1");
    for path in ["/api/tickets/alpha/1/plan", "/api/tickets/alpha/1/unplan", "/api/tickets/alpha/source", "/api/tickets/alpha/source/remove", "/api/tickets/alpha/source/refresh", "/api/tickets/alpha", "/api/tickets/alpha/1/edit", "/api/tickets/alpha/1/delete", "/api/tickets/alpha/1/move", "/api/tickets/alpha/1/send", "/api/tickets/alpha/1/files", "/api/tickets/alpha/1/summary", "/api/tickets/alpha/1/summary/decline", "/api/relay/r-1/publish"] {
        let (s, _) = call(agent_router(app.clone()), post(path, Some(&alpha), json!({ "title": "x", "to": "up" }))).await;
        assert!(s == StatusCode::NOT_FOUND || s == StatusCode::METHOD_NOT_ALLOWED, "{path}: {s}");
    }
    assert_eq!(app.ticket_view(&sbxw_core::SandboxRef::parse("alpha").unwrap(), 1).unwrap()["title"], "Export as PDF");
    // Edit, move, delete from the UI.
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha/1/edit", None, json!({ "title": "Export as PDF, A4" }))).await;
    assert_eq!((s, v["ticket"]["title"].as_str()), (StatusCode::OK, Some("Export as PDF, A4")));
    assert_eq!(call(signed_in(app.clone()), post("/api/tickets/alpha/1/move", None, json!({ "to": "top" }))).await.0, StatusCode::OK);
    // A placed move: just before or after another Planned ticket of its priority.
    call(signed_in(app.clone()), post("/api/tickets/alpha", None, json!({ "title": "Second", "priority": "p1" }))).await;
    call(signed_in(app.clone()), post("/api/tickets/alpha", None, json!({ "title": "Third" }))).await;
    let order = || async {
        let (_, b) = call(signed_in(app.clone()), get("/api/tickets?sandbox=alpha")).await;
        b["board"]["columns"][1]["cards"].as_array().unwrap().iter().map(|c| c["num"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(order().await, ["T-1", "T-2", "T-3"]);
    assert_eq!(call(signed_in(app.clone()), post("/api/tickets/alpha/2/move", None, json!({ "to": "before", "ref": 1 }))).await.0, StatusCode::OK);
    assert_eq!(order().await, ["T-2", "T-1", "T-3"]);
    assert_eq!(call(signed_in(app.clone()), post("/api/tickets/alpha/2/move", None, json!({ "to": "after", "ref": "T-1" }))).await.0, StatusCode::OK);
    assert_eq!(order().await, ["T-1", "T-2", "T-3"]);
    for (body, why) in [
        (json!({ "to": "after", "ref": 3 }), "another priority"),
        (json!({ "to": "after", "ref": 2 }), "beside itself"),
        (json!({ "to": "before", "ref": 9 }), "no ticket T-9"),
        (json!({ "to": "before" }), "needs ref"),
        (json!({ "to": "before", "ref": [1] }), "ref is a ticket number"),
        (json!({ "to": "sideways" }), "to is up, down"),
    ] {
        let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha/2/move", None, body.clone())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{body}: {v}");
        assert!(v["error"].as_str().unwrap().contains(why), "{body}: {v}");
    }
    assert_eq!(order().await, ["T-1", "T-2", "T-3"], "refused: nothing moved");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha/2/unplan", None, json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "the person's own ticket has no Backlog: {v}");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha/1/send", None, json!({ "text": "rm -rf /" }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "no session open: {v}");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/alpha/1/delete", None, json!({}))).await;
    assert_eq!((s, v["files"].as_u64()), (StatusCode::OK, Some(1)));
}

#[tokio::test]
async fn the_source_routes_and_the_person_s_plan_route() {
    let (_d, app) = app();
    let (s, v) = call(signed_in(app.clone()), get("/api/tickets/web/source")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["configured"].as_bool(), v["status"]["state"].as_str(), v["label"].as_str()), (Some(false), Some("off"), Some("sbxw")));
    assert!(v["detected"].is_null());
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/source", None, json!({ "tracker": "github", "repo": "nope" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/source", None, json!({ "tracker": "github", "repo": "acme/web", "label": "todo", "auto_close": true }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["configured"].as_bool(), v["repo"].as_str(), v["label"].as_str(), v["auto_close"].as_bool()), (Some(true), Some("acme/web"), Some("todo"), Some(true)));
    let (s, _) = call(signed_in(app.clone()), post("/api/tickets/web/source/refresh", None, json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/source/remove", None, json!({}))).await;
    assert_eq!((s, v["configured"].as_bool()), (StatusCode::OK, Some(false)));
    let (s, _) = call(signed_in(app.clone()), post("/api/tickets/web/source/refresh", None, json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "nothing to refresh");
    // Plan: only a Backlog ticket; a ticket the person wrote is in Planned already.
    call(signed_in(app.clone()), post("/api/tickets/web", None, json!({ "title": "Mine" }))).await;
    let (s, _) = call(signed_in(app.clone()), post("/api/tickets/web/1/plan", None, json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let issue = sbxw_core::tracker::Issue { key: "acme/web#4".into(), number: 4, title: "Imported".into(), ..Default::default() };
    app.tickets_update("web", None, "synced", |b| b.import(sbxw_core::tracker::Tracker::Github, &issue, 1).map(|_| ())).unwrap();
    let (_, b) = call(signed_in(app.clone()), get("/api/tickets?sandbox=web")).await;
    let backlog = &b["board"]["columns"][0];
    assert_eq!((backlog["id"].as_str(), backlog["cards"][0]["can_plan"].as_bool()), (Some("backlog"), Some(true)));
    assert_eq!(backlog["cards"][0]["origin"]["key"], "acme/web#4");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/2/plan", None, json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["ticket"]["card"]["column"].as_str(), v["ticket"]["card"]["can_unplan"].as_bool()), (Some("planned"), Some(true)));
    // Unplan: back to Backlog, the person's route only; once there, refused.
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/2/unplan", None, json!({}))).await;
    assert_eq!((s, v["ticket"]["card"]["column"].as_str(), v["ticket"]["card"]["can_plan"].as_bool()), (StatusCode::OK, Some("backlog"), Some(true)), "{v}");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/2/unplan", None, json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(v["error"].as_str().unwrap().contains("T-2 is already in Backlog"), "{v}");
    let (s, _) = call(signed_in(app.clone()), post("/api/tickets/web/1/unplan", None, json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "the person's own ticket");
    let (s, v) = call(signed_in(app.clone()), post("/api/tickets/web/2/plan", None, json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    // "Agents may ask questions on the issue": kept with the source, off by default.
    assert_eq!(v["ticket"]["summary"], Value::Null);
    let (_, v) = call(signed_in(app.clone()), post("/api/tickets/web/source", None, json!({ "tracker": "github", "repo": "acme/web", "ask_on_issue": true }))).await;
    assert_eq!(v["ask_on_issue"], true);
    // The lead's round about T-2, opened through the agent route, then
    // published by the person through the UI's.
    let web = app.store.token(sbxw_core::SandboxRef::parse("web").unwrap()).unwrap();
    let (s, r) = call(agent_router(app.clone()), post("/api/relay/open", Some(&web), json!({ "kind": "ask", "question": "❓ **Q1 - A** : which?\n\n➡️ this", "ticket": "T-2", "questions": [{ "title": "A", "question": "which?" }] }))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert!(r["ticket_note"].is_null(), "{r}");
    let id = r["id"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    let (_, l) = call(signed_in(app.clone()), get("/api/relay")).await;
    let t = &l["requests"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).unwrap()["ticket"];
    assert_eq!((t["offered"].as_bool(), t["draft"].as_str(), t["head"].as_str()), (Some(true), Some("1. A\nwhich?"), Some("[sbxw agent] Question from the lead of web:")));
    let (s, r2) = call(agent_router(app.clone()), post("/api/relay/open", Some(&web), json!({ "kind": "ask", "question": "q", "ticket": "T-9" }))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(r2["ticket_note"].as_str().unwrap().contains("The ticket was ignored"), "{r2}");
    // A ticket the person wrote has no issue: the round is about it, not offered.
    let (_, r3) = call(agent_router(app.clone()), post("/api/relay/open", Some(&web), json!({ "kind": "ask", "question": "q2", "ticket": 1 }))).await;
    let mine = app.relay_list().into_iter().find(|x| x.id == r3["id"].as_str().unwrap()).unwrap().ticket.unwrap();
    assert!(!mine.offered && mine.why_not.unwrap().contains("no tracker issue"));
    let (s, _) = call(signed_in(app.clone()), post(&format!("/api/relay/{id}/publish"), None, json!({ "text": "which?" }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, t) = call(signed_in(app.clone()), get("/api/tickets/web/2")).await;
    assert_eq!((t["ticket"]["card"]["column"].as_str(), t["ticket"]["card"]["marks"][0]["label"].as_str()), (Some("backlog"), Some("needs clarification")));
    assert_eq!(t["ticket"]["rounds"][0]["question"], "[sbxw agent] Question from the lead of web:\n\nwhich?");
    let (s, _) = call(signed_in(app.clone()), post(&format!("/api/relay/{id}/publish"), None, json!({ "text": "again" }))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _) = call(signed_in(app.clone()), post("/api/tickets/web/2/summary", None, json!({ "text": "x" }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "no summary offer");
}
