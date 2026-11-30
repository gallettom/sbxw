//! Third pass of the remote access review (thread remote-review). Same convention: finding_* passes while the weakness exists.

use super::remote::remote_router;
use super::remote_review_tests::{call, pair, PHONE};
use super::remote_tests::{leader, on};
use axum::http::StatusCode;
use serde_json::json;
use std::time::Duration;

/// T1. Interrupt now waits for the session's typing lock: while a phone
/// message (or any sbxw line, up to 45 s for a cold agent) is being typed,
/// the phone's Escape is held back until that writer is done.
#[tokio::test]
async fn finding_t1_interrupt_waits_behind_a_message_being_typed() {
    let (d, app) = on();
    let router = remote_router(app.clone());
    let token = pair(&app, &router, "phone").await;
    let (_sb, _file) = leader(&app, d.path(), "lead1").await;
    let r2 = router.clone();
    let t2 = token.clone();
    let msg = tokio::spawn(async move { call(&r2, "POST", "/r/leaders/lead1/message", PHONE, Some(&t2), json!({"text": "hello"})).await.status });
    tokio::time::sleep(Duration::from_millis(150)).await;
    let t0 = std::time::Instant::now();
    let r = call(&router, "POST", "/r/leaders/lead1/interrupt", PHONE, Some(&token), json!({})).await;
    let waited = t0.elapsed();
    assert_eq!(r.status, StatusCode::OK);
    let _ = msg.await;
    assert!(waited >= Duration::from_millis(1500), "FIXED? the Escape went out after {waited:?}");
}
