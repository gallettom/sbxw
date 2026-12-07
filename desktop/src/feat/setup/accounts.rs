//! Setup's Accounts card (T-37, increment I2a), at parity with the web
//! UI's (`assets/js/accounts.js`): the model accounts in the person's order,
//! the global claude.ai sign-in first; added, edited, moved and removed.
//! Sandboxes do not use them yet.
//!
//! **The key.** A screen never sees one: adding an account kept in the
//! macOS Keychain, or giving an account a new key, asks for it in the
//! core's own dialog (a secret field), which puts it in the request body on
//! Confirm and drops it. The daemon hands it to the Keychain on stdin and
//! only ever answers "stored in Keychain".
//!
//! **Risk.** Adding, changing the label, key or reference of, and removing
//! an account are of risk `Approval`, like Setup's other secret intents.
//! Moving one up or down and its may-be-proposed switch change no secret:
//! [`Risk::Press`], the person's own press on this screen only.
//!
//! The shapes are the daemon's (`crates/core/src/accounts.rs`), checked here
//! first so a typo is said before the dialog; the shared table is
//! `tests/js/account-cases.json`.

use super::{confirm, list, str_of};
use crate::feat::{Action, Asked, Call, Confirm, Ctx};
use serde_json::{json, Value as J};

/// The kinds a person may name (the global sign-in is not one: it exists).
pub const KINDS: &[&str] = &["api_key", "bedrock", "vertex", "gateway", "second_claude_ai"];
pub const AT: &[&str] = &["keychain", "reference"];
pub const DIRS: &[&str] = &["up", "down"];
pub const LABEL_MAX: usize = 40;
const LABEL_MARKS: &str = " -_.,'()&+@#/:";
/// The daemon's words for a reference it does not take (`REF_WORDS`).
pub const REF_WORDS: &str = "not a reference sbxw takes: give a 1Password reference (op://vault/item/field, op://vault/item/section/field) or an AWS Secrets Manager ARN (arn:aws:secretsmanager:region:account:secret:name)";

// ---------------------------------------------------------------------------
// Shapes (the daemon's)

pub fn label_ok(raw: &str) -> bool {
    let t = raw.trim();
    let n = t.chars().count();
    n > 0 && n <= LABEL_MAX && t.chars().all(|c| c.is_alphanumeric() || LABEL_MARKS.contains(c))
}

pub fn reference_ok(raw: &str) -> bool {
    let t = raw.trim();
    if t.len() > 1024 {
        return false;
    }
    if let Some(rest) = t.strip_prefix("op://") {
        let segs: Vec<&str> = rest.split('/').collect();
        return (3..=4).contains(&segs.len())
            && segs.iter().all(|s| {
                !s.is_empty() && s.len() <= 64 && *s != "." && *s != ".." && !s.starts_with(' ') && !s.ends_with(' ') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
            });
    }
    let p: Vec<&str> = t.splitn(7, ':').collect();
    let [arn, partition, service, region, account, secret, name] = p.as_slice() else { return false };
    let r: Vec<&str> = region.split('-').collect();
    let region_ok = r.len() >= 3
        && r[0].len() == 2
        && r[..r.len() - 1].iter().all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
        && !r[r.len() - 1].is_empty()
        && r[r.len() - 1].bytes().all(|b| b.is_ascii_digit());
    *arn == "arn"
        && ["aws", "aws-cn", "aws-us-gov"].contains(partition)
        && *service == "secretsmanager"
        && region_ok
        && account.len() == 12
        && account.bytes().all(|b| b.is_ascii_digit())
        && *secret == "secret"
        && !name.is_empty()
        && name.len() <= 512
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+=.@-".contains(&b))
}

// ---------------------------------------------------------------------------
// The daemon's answer

fn stored<'a>(ctx: &Ctx<'a>) -> Vec<&'a J> {
    list(&ctx.data["accounts"], "accounts").iter().filter(|a| a["global"] != true).collect()
}

fn find<'a>(ctx: &Ctx<'a>, id: &str) -> Result<(usize, &'a J), String> {
    if id == "claude-ai" {
        return Err("the claude.ai sign-in is sbx's own: it cannot be edited or removed here".into());
    }
    stored(ctx).into_iter().enumerate().find(|(_, a)| a["id"] == id).ok_or_else(|| "no account has this id: it was removed, or the list is out of date".into())
}

fn keychain_ok(ctx: &Ctx) -> Result<(), String> {
    let kc = &ctx.get("accounts")["keychain"];
    if kc["available"] == true {
        return Ok(());
    }
    Err(str_of(kc, "reason").unwrap_or("The macOS Keychain is not available on this machine: give a reference instead.").to_string())
}

fn edit_path(id: &str) -> String {
    format!("/api/accounts/{}/edit", crate::client::enc(id))
}

fn reference(q: &Asked) -> Result<String, String> {
    let r = q.s("reference").map(str::trim).unwrap_or("");
    if !reference_ok(r) {
        return Err(REF_WORDS.into());
    }
    Ok(r.to_string())
}

const NOT_YET: &str = "Sandboxes do not use accounts yet: choosing an account for a sandbox comes next.";
const IN_KEYCHAIN: &str = "The key goes to the macOS login Keychain (an item of sbxw-account). sbxw never stores it and never shows it again.";

// ---------------------------------------------------------------------------
// The intents

pub fn act(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    match q.name {
        "account_add" => {
            let label = q.req("label").trim().to_string();
            if !label_ok(&label) {
                return Err(format!("a label is 1 to {LABEL_MAX} letters, digits, spaces and - _ . , ' ( ) & + @ # / :"));
            }
            let kind = q.req("kind");
            let row = list(ctx.get("accounts"), "kinds").iter().find(|k| k["kind"] == kind);
            if let Some(k) = row.filter(|k| k["enabled"] != true) {
                return Err(format!("{}: {}", str_of(k, "label").unwrap_or(kind), str_of(k, "reason").unwrap_or("not available")));
            }
            let may = q.b("may_propose").unwrap_or_else(|| row.is_some_and(|k| k["may_propose"] == true));
            let mut body = json!({ "label": label, "kind": kind, "at": q.req("at"), "may_propose": may });
            let call = |body: J| Call::post("/api/accounts/add", body, format!("add the account {label}")).then(&["accounts"]);
            match q.req("at") {
                "keychain" => {
                    keychain_ok(ctx)?;
                    confirm(
                        Confirm::new(format!("Add the account {label}"), call(body))
                            .line(IN_KEYCHAIN)
                            .line(NOT_YET)
                            .secret("API key", "key")
                            .labels("Add", "Cancel"),
                    )
                }
                _ => {
                    let r = reference(q)?;
                    body["reference"] = json!(r);
                    confirm(
                        Confirm::new(format!("Add the account {label}"), call(body))
                            .line(format!("sbxw keeps only the reference {r}; the secret stays where it is."))
                            .line(NOT_YET)
                            .labels("Add", "Cancel"),
                    )
                }
            }
        }
        "account_edit" => {
            let id = q.req("id");
            let (_, old) = find(ctx, id)?;
            let name = str_of(old, "label").unwrap_or(id).to_string();
            let was_ref = old["secret"]["at"] == "reference";
            let mut body = serde_json::Map::new();
            let mut lines = Vec::new();
            if let Some(l) = q.s("label").map(str::trim).filter(|l| *l != name) {
                if !label_ok(l) {
                    return Err(format!("a label is 1 to {LABEL_MAX} letters, digits, spaces and - _ . , ' ( ) & + @ # / :"));
                }
                body.insert("label".into(), json!(l));
                lines.push(format!("Renamed {l}."));
            }
            if let Some(m) = q.b("may_propose").filter(|m| old["may_propose"].as_bool() != Some(*m)) {
                body.insert("may_propose".into(), json!(m));
                lines.push(if m { "sbxw may propose it.".to_string() } else { "sbxw does not propose it.".to_string() });
            }
            let mut ask_key = false;
            match q.s("at") {
                Some("reference") => {
                    let r = reference(q)?;
                    if !was_ref || old["secret"]["reference"] != r.as_str() {
                        body.insert("at".into(), json!("reference"));
                        body.insert("reference".into(), json!(r));
                        lines.push(if was_ref { format!("Its reference becomes {r}.") } else { format!("Its key is named by {r}; the Keychain item is deleted.") });
                    }
                }
                Some(_) if was_ref || q.b("new_key") == Some(true) => {
                    keychain_ok(ctx)?;
                    body.insert("at".into(), json!("keychain"));
                    ask_key = true;
                    lines.push(IN_KEYCHAIN.to_string());
                }
                None if q.b("new_key") == Some(true) => {
                    keychain_ok(ctx)?;
                    ask_key = true;
                    lines.push(IN_KEYCHAIN.to_string());
                }
                _ => {}
            }
            if body.is_empty() && !ask_key {
                return Err("nothing to change".into());
            }
            let mut c = Confirm::new(format!("Change the account {name}"), Call::post(edit_path(id), J::Object(body), format!("change the account {name}")).then(&["accounts"])).labels("Save", "Cancel");
            for l in lines {
                c = c.line(l);
            }
            if ask_key {
                c = c.secret("New API key", "key");
            }
            confirm(c)
        }
        "account_rm" => {
            let id = q.req("id");
            let (_, old) = find(ctx, id)?;
            let name = str_of(old, "label").unwrap_or(id).to_string();
            let what = if old["secret"]["at"] == "keychain" { "Its key is deleted from the macOS Keychain." } else { "sbxw forgets the reference; the secret itself stays where it is." };
            confirm(
                Confirm::new(format!("Remove the account {name}"), Call::post(format!("/api/accounts/{}/rm", crate::client::enc(id)), json!({}), format!("remove the account {name}")).then(&["accounts"]))
                    .line(what)
                    .labels("Remove", "Cancel")
                    .danger(),
            )
        }
        "account_move" => {
            let id = q.req("id");
            let (i, old) = find(ctx, id)?;
            let n = stored(ctx).len();
            let to = match q.req("dir") {
                "up" if i > 0 => i - 1,
                "down" if i + 1 < n => i + 1,
                _ => return Ok(vec![]),
            };
            let name = str_of(old, "label").unwrap_or(id).to_string();
            Ok(vec![Action::Call(Call::post(edit_path(id), json!({ "position": to }), format!("move the account {name}")).then(&["accounts"]))])
        }
        "account_propose" => {
            let id = q.req("id");
            let (_, old) = find(ctx, id)?;
            let name = str_of(old, "label").unwrap_or(id).to_string();
            let on = q.b("on").unwrap_or(false);
            Ok(vec![Action::Call(Call::post(edit_path(id), json!({ "may_propose": on }), format!("change the account {name}")).then(&["accounts"]))])
        }
        n => Err(format!("{n}: not an account intent")),
    }
}
