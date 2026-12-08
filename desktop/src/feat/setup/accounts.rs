//! Setup's Accounts card (T-37, increment I2a), at parity with the web
//! UI's (`assets/js/accounts.js`): the model accounts in the person's order,
//! the global claude.ai sign-in first; added, edited, moved and removed.
//! Sandboxes do not use them yet.
//!
//! **The secret.** A screen never sees one (an API key, a Bedrock API key, a
//! gateway's token): adding an account kept in the macOS Keychain, or giving
//! an account a new secret, asks for it in the core's own dialog (a secret
//! field labelled as the daemon's kinds say), which puts it in the request
//! body on Confirm and drops it. The daemon hands it to the Keychain on stdin
//! and only ever answers "stored in Keychain". A Google Vertex AI account
//! asks for none: the token will come from gcloud on the Mac.
//!
//! **The kinds.** The screen draws each kind's form from the daemon's
//! `kinds` (its fields with their notes, its secret's label, its mark); the
//! parameters (base URL, region, project) are checked here as the daemon
//! checks them, on the shared table.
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
pub const KINDS: &[&str] = &["api_key", "bedrock", "vertex", "gateway", "second_claude_ai", "openai_api_key", "gemini_api_key"];
/// Where the secret is kept; `gcloud` for a kind that keeps none (Vertex).
pub const AT: &[&str] = &["keychain", "reference", "gcloud"];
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

/// A gateway's base URL, as the daemon's `BaseUrl`.
pub fn base_url_ok(raw: &str) -> bool {
    let t = raw.trim();
    let (https, rest) = match (t.strip_prefix("https://"), t.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (None, Some(r)) => (false, r),
        _ => return false,
    };
    let (hp, path) = rest.find('/').map_or((rest, ""), |i| (&rest[..i], &rest[i..]));
    let (host, port) = hp.split_once(':').map_or((hp, None), |(h, p)| (h, Some(p)));
    let labels: Vec<&str> = host.split('.').collect();
    t.len() <= 200
        && labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        && port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && !p.starts_with('0') && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535))
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b))
        && (https || host == "host.docker.internal")
}

/// An AWS region (`eu-west-1`, `us-gov-west-1`).
pub fn aws_region_ok(raw: &str) -> bool {
    let r = raw.trim();
    let w: Vec<&str> = r.split('-').collect();
    r.len() <= 32
        && w.len() >= 3
        && w[0].len() == 2
        && w[..w.len() - 1].iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_lowercase()))
        && (1..=2).contains(&w[w.len() - 1].len())
        && w[w.len() - 1].bytes().all(|b| b.is_ascii_digit())
}

/// A Vertex AI region: `global`, or a Google Cloud one (`europe-west1`).
pub fn vertex_region_ok(raw: &str) -> bool {
    let r = raw.trim();
    if r == "global" {
        return true;
    }
    let Some((area, place)) = r.split_once('-') else { return false };
    let digits = place.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
    let word = &place[..place.len() - digits];
    r.len() <= 32 && area.len() >= 2 && area.bytes().all(|b| b.is_ascii_lowercase()) && !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()) && (1..=2).contains(&digits)
}

/// A Google Cloud project id.
pub fn project_ok(raw: &str) -> bool {
    let b = raw.trim().as_bytes();
    (6..=30).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && b[b.len() - 1] != b'-'
}

/// A parameter of `kind` against its shape: `None` when it fits, else the
/// daemon's sentence (never the value).
pub fn param_error(kind: &str, name: &str, raw: &str) -> Option<&'static str> {
    let (ok, words) = match name {
        "base_url" => (base_url_ok(raw), "a base URL is https://host[:port][/path] with a lower-case host (or http://host.docker.internal[:port][/path] for a gateway on this Mac): ASCII, at most 200 characters, no user, query or fragment"),
        "region" if kind == "bedrock" => (aws_region_ok(raw), "an AWS region is two letters, words and a number, as eu-west-1 or us-gov-west-1"),
        "region" => (vertex_region_ok(raw), "a Vertex AI region is global, or a Google Cloud region as europe-west1 or us-east5"),
        "project" => (project_ok(raw), "a Google Cloud project ID is 6 to 30 lower-case letters, digits and dashes, starting with a letter and not ending with a dash"),
        _ => (true, ""),
    };
    (!ok).then_some(words)
}

/// The parameters an intent gives, as the daemon's kind row names them:
/// each checked, an empty one left out, one the kind has not refused.
fn params(kind_row: Option<&J>, kind: &str, q: &Asked, old: Option<&J>, body: &mut serde_json::Map<String, J>, lines: &mut Vec<String>) -> Result<(), String> {
    let fields: Vec<&J> = kind_row.map(|k| list(k, "fields").iter().collect()).unwrap_or_default();
    for name in PARAMS {
        let Some(v) = q.s(name).map(str::trim).filter(|v| !v.is_empty()) else {
            if old.is_none() {
                if let Some(f) = fields.iter().find(|f| f["name"] == *name) {
                    return Err(format!("give its {}", str_of(f, "label").unwrap_or(name)));
                }
            }
            continue;
        };
        let Some(f) = fields.iter().find(|f| f["name"] == *name) else {
            return Err(format!("{}: this kind takes no {}", str_of(kind_row.unwrap_or(&J::Null), "label").unwrap_or(kind), name.replace('_', " ")));
        };
        if let Some(e) = param_error(kind, name, v) {
            return Err(e.to_string());
        }
        if old.is_some_and(|o| o[*name] == v) {
            continue;
        }
        body.insert(name.to_string(), json!(v));
        lines.push(format!("{}: {v}.", str_of(f, "label").unwrap_or(name)));
    }
    Ok(())
}

/// The parameters an account may carry (the daemon's `Param`).
pub const PARAMS: &[&str] = &["base_url", "region", "project"];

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
const IN_KEYCHAIN: &str = "The secret goes to the macOS login Keychain (an item of sbxw-account). sbxw never stores it and never shows it again.";
/// Said for a kind that keeps no secret, when the daemon does not say it.
const NO_SECRET: &str = "No secret stored: the token will come from gcloud on this Mac.";

/// The kind's row in the daemon's answer.
fn kind_row<'a>(ctx: &Ctx<'a>, kind: &str) -> Option<&'a J> {
    list(&ctx.data["accounts"], "kinds").iter().find(|k| k["kind"] == kind)
}

/// The label of the kind's secret ("Bedrock API key"), or `None`: it keeps none.
fn secret_label<'a>(row: Option<&'a J>, kind: &str) -> Option<&'a str> {
    match row {
        Some(k) if k["secret"].is_null() && k.get("secret").is_some() => None,
        Some(k) => Some(str_of(&k["secret"], "label").unwrap_or("API key")),
        None if kind == "vertex" => None,
        None => Some("API key"),
    }
}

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
            let row = kind_row(ctx, kind);
            if let Some(k) = row.filter(|k| k["enabled"] != true) {
                return Err(format!("{}: {}", str_of(k, "label").unwrap_or(kind), str_of(k, "reason").unwrap_or("not available")));
            }
            let may = q.b("may_propose").unwrap_or_else(|| row.is_some_and(|k| k["may_propose"] == true));
            let mut map = serde_json::Map::new();
            let mut lines = Vec::new();
            params(row, kind, q, None, &mut map, &mut lines)?;
            let secret = secret_label(row, kind);
            let at = match (secret, q.req("at")) {
                (None, _) => "gcloud",
                (Some(_), "gcloud") => return Err(format!("{}: say where its {} is kept, the Keychain or a reference", str_of(row.unwrap_or(&J::Null), "label").unwrap_or(kind), secret.unwrap_or("secret"))),
                (Some(_), at) => at,
            };
            let mut body = json!({ "label": label, "kind": kind, "at": at, "may_propose": may });
            for (k, v) in map {
                body[k] = v;
            }
            let call = |body: J| Call::post("/api/accounts/add", body, format!("add the account {label}")).then(&["accounts"]);
            let mut c = match (secret, at) {
                (None, _) => Confirm::new(format!("Add the account {label}"), call(body)).line(row.and_then(|k| str_of(k, "no_secret")).unwrap_or(NO_SECRET)),
                (Some(s), "keychain") => {
                    keychain_ok(ctx)?;
                    Confirm::new(format!("Add the account {label}"), call(body)).line(IN_KEYCHAIN).secret(s, "key")
                }
                _ => {
                    let r = reference(q)?;
                    body["reference"] = json!(r);
                    Confirm::new(format!("Add the account {label}"), call(body)).line(format!("sbxw keeps only the reference {r}; the secret stays where it is."))
                }
            };
            for l in lines {
                c = c.line(l);
            }
            confirm(c.line(NOT_YET).labels("Add", "Cancel"))
        }
        "account_edit" => {
            let id = q.req("id");
            let (_, old) = find(ctx, id)?;
            let name = str_of(old, "label").unwrap_or(id).to_string();
            let was_ref = old["secret"]["at"] == "reference";
            let kind = str_of(old, "kind").unwrap_or("api_key");
            let row = kind_row(ctx, kind);
            let secret = secret_label(row, kind);
            let mut body = serde_json::Map::new();
            let mut lines = Vec::new();
            params(row, kind, q, Some(old), &mut body, &mut lines)?;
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
            match q.s("at").filter(|_| secret.is_some()) {
                Some("reference") => {
                    let r = reference(q)?;
                    if !was_ref || old["secret"]["reference"] != r.as_str() {
                        body.insert("at".into(), json!("reference"));
                        body.insert("reference".into(), json!(r));
                        lines.push(if was_ref { format!("Its reference becomes {r}.") } else { format!("Its key is named by {r}; the Keychain item is deleted.") });
                    }
                }
                Some("keychain") if was_ref || q.b("new_key") == Some(true) => {
                    keychain_ok(ctx)?;
                    body.insert("at".into(), json!("keychain"));
                    ask_key = true;
                    lines.push(IN_KEYCHAIN.to_string());
                }
                None if secret.is_some() && q.b("new_key") == Some(true) => {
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
                c = c.secret(&format!("New {}", secret.unwrap_or("API key")), "key");
            }
            confirm(c)
        }
        "account_rm" => {
            let id = q.req("id");
            let (_, old) = find(ctx, id)?;
            let name = str_of(old, "label").unwrap_or(id).to_string();
            let what = match old["secret"]["at"].as_str() {
                Some("keychain") => "Its secret is deleted from the macOS Keychain.",
                Some("gcloud") => "sbxw stored no secret for it.",
                _ => "sbxw forgets the reference; the secret itself stays where it is.",
            };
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
