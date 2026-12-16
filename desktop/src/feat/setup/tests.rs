use super::*;
use crate::feat::Standin;
use serde_json::Map;

pub(crate) fn fixture(name: &str) -> J {
    let p = crate::fixture::dir().join("setup").join(format!("{name}.json"));
    let f: J = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    f["daemon"].clone()
}

pub(crate) fn asked(name: &'static str, args: J) -> Asked {
    let args: Map<String, J> = args.as_object().cloned().unwrap_or_default();
    // Checked as the core checks it, against the row of the feature it belongs to.
    let spec = crate::feat::intent(name).unwrap_or_else(|| panic!("no row {name}")).1;
    let checked = crate::intent::parse(&json!({ "kind": "intent", "name": name, "args": args })).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(checked.len(), 1);
    let _ = spec;
    Asked { name, args }
}

pub(crate) fn one_confirm(r: Result<Vec<Action>, String>) -> Confirm {
    let mut v = r.unwrap();
    assert_eq!(v.len(), 1, "{v:?}");
    match v.remove(0) {
        Action::Confirm(c) => *c,
        a => panic!("not a confirm: {a:?}"),
    }
}

fn run(data: &J, name: &'static str, args: J) -> Result<Vec<Action>, String> {
    act(&Ctx { data }, &asked(name, args))
}

#[test]
fn every_approval_intent_answers_one_confirm_or_prepare() {
    let data = fixture("full");
    let cases: Vec<(&'static str, J)> = vec![
        ("github_token_set", json!({})),
        ("github_token_gh", json!({})),
        ("github_token_rm", json!({})),
        ("secret_custom_set", json!({ "hosts": "api.example.com, *.example.io", "env": "EXAMPLE_KEY" })),
        ("secret_rm", json!({ "placeholder": "sbx-cs-Op3nOp3nOp3nOp3n" })),
        ("host_rm", json!({ "name": "build-box" })),
        ("host_save", json!({ "name": "gpu", "host": "10.0.0.9" })),
        ("voice_install", json!({})),
        ("voice_rm", json!({})),
        ("account_add", json!({ "label": "New key", "kind": "api_key", "at": "keychain" })),
        ("account_add", json!({ "label": "Ref key", "kind": "api_key", "at": "reference", "reference": "op://vault/item/field" })),
        ("account_edit", json!({ "id": "a-00000000c0de", "new_key": true })),
        ("account_rm", json!({ "id": "a-00000000c0de" })),
        ("account_add", json!({ "label": "Gw", "kind": "gateway", "at": "keychain", "base_url": "https://gateway.example.com" })),
        ("account_add", json!({ "label": "Br", "kind": "bedrock", "at": "reference", "reference": "op://vault/item/field", "region": "eu-west-1" })),
        ("account_add", json!({ "label": "Vx", "kind": "vertex", "at": "gcloud", "project": "example-project", "region": "global" })),
        ("account_add", json!({ "label": "Oa", "kind": "openai_api_key", "at": "keychain" })),
        ("account_add", json!({ "label": "Ge", "kind": "gemini_api_key", "at": "keychain" })),
        ("account_edit", json!({ "id": "a-00000000face", "region": "us-east5" })),
    ];
    for (name, args) in cases {
        let spec = INTENTS.iter().find(|s| s.name == name).unwrap();
        assert!(matches!(spec.risk, Risk::Approval(_)), "{name} must be risk Approval");
        let v = run(&data, name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.len(), 1, "{name}: {v:?}");
        assert!(matches!(v[0], Action::Confirm(_) | Action::Prepare(_)), "{name}: {v:?}");
    }
    // Moving an account and its may-be-proposed switch hold no secret: the
    // person's own press on Setup, no dialog.
    for name in ["account_move", "account_propose"] {
        assert_eq!(INTENTS.iter().find(|s| s.name == name).unwrap().risk, Risk::Press, "{name}");
    }
    let v = run(&data, "account_move", json!({ "id": "a-00000000beef", "dir": "up" })).unwrap();
    assert!(matches!(&v[0], Action::Call(c) if c.path == "/api/accounts/a-00000000beef/edit" && c.body == json!({ "position": 0 })), "{v:?}");
    assert!(run(&data, "account_move", json!({ "id": "a-00000000c0de", "dir": "up" })).unwrap().is_empty(), "the first goes no higher");
    let v = run(&data, "account_propose", json!({ "id": "a-00000000c0de", "on": true })).unwrap();
    assert!(matches!(&v[0], Action::Call(c) if c.body == json!({ "may_propose": true })), "{v:?}");
}

#[test]
fn every_intent_row_is_documented_and_unique() {
    for s in INTENTS {
        assert!(!s.doc.is_empty(), "{}", s.name);
        assert_eq!(INTENTS.iter().filter(|x| x.name == s.name).count(), 1, "{}", s.name);
        assert!(crate::intent::REGISTRY.iter().all(|x| x.name != s.name), "{} is a core intent", s.name);
    }
}

#[test]
fn a_secret_is_asked_by_the_core_and_never_in_the_request_built_from_the_screen() {
    let data = fixture("full");
    let c = one_confirm(run(&data, "github_token_set", json!({})));
    assert_eq!(c.secrets.len(), 1);
    assert_eq!(c.secrets[0].field, "token");
    assert_eq!(c.call.path, "/api/github-token");
    assert_eq!(c.call.body, json!({}), "the body holds no token until the core's field is confirmed");

    let c = one_confirm(run(&data, "secret_custom_set", json!({ "hosts": "api.example.com *.example.io", "env": "EXAMPLE_KEY" })));
    assert_eq!(c.secrets[0].field, "value");
    assert_eq!(c.call.body, json!({ "hosts": ["api.example.com", "*.example.io"], "env": "EXAMPLE_KEY" }));

    // A screen cannot slip a value in: the rows have no argument for one.
    let e = crate::intent::parse(&json!({ "kind": "intent", "name": "github_token_set", "args": { "token": "ghp_x" } })).unwrap_err();
    assert!(e.contains("unknown argument 'token'"), "{e}");
    let e = crate::intent::parse(&json!({ "kind": "intent", "name": "secret_custom_set", "args": { "hosts": "a.b", "env": "X", "value": "v" } })).unwrap_err();
    assert!(e.contains("unknown argument 'value'"), "{e}");

    // An account's API key (T-37): asked by the core, sent once, never an argument.
    let c = one_confirm(run(&data, "account_add", json!({ "label": "New key", "kind": "api_key", "at": "keychain" })));
    assert_eq!((c.secrets.len(), c.secrets[0].field.as_str()), (1, "key"));
    assert_eq!(c.call.path, "/api/accounts/add");
    assert_eq!(c.call.body, json!({ "label": "New key", "kind": "api_key", "at": "keychain", "may_propose": false }), "no key in the body before Confirm; an API key is not proposed by default");
    assert!(c.lines.iter().any(|l| l.contains("comes next")), "{:?}", c.lines);
    let c = one_confirm(run(&data, "account_edit", json!({ "id": "a-00000000c0de", "new_key": true })));
    assert_eq!(c.secrets[0].field, "key");
    assert_eq!(c.call.body, json!({}));
    let c = one_confirm(run(&data, "account_add", json!({ "label": "Ref key", "kind": "api_key", "at": "reference", "reference": "op://vault/item/field" })));
    assert!(c.secrets.is_empty(), "a reference asks for no key");
    for args in [json!({ "label": "x", "kind": "api_key", "at": "keychain", "key": "sk-ant-api03-not-a-real-key" }), json!({ "label": "x", "kind": "api_key", "at": "keychain", "value": "v" })] {
        let e = crate::intent::parse(&json!({ "kind": "intent", "name": "account_add", "args": args })).unwrap_err();
        assert!(e.contains("unknown argument"), "{e}");
    }
    // The other kinds: the secret's label is the daemon's, the parameters
    // go in the body, Vertex asks for nothing.
    let c = one_confirm(run(&data, "account_add", json!({ "label": "Br", "kind": "bedrock", "at": "keychain", "region": "eu-west-1" })));
    assert_eq!((c.secrets.len(), c.secrets[0].label.as_str(), c.secrets[0].field.as_str()), (1, "Bedrock API key", "key"));
    assert_eq!(c.call.body, json!({ "label": "Br", "kind": "bedrock", "at": "keychain", "may_propose": false, "region": "eu-west-1" }));
    assert!(c.lines.iter().any(|l| l == "AWS region: eu-west-1."), "{:?}", c.lines);
    let c = one_confirm(run(&data, "account_add", json!({ "label": "Gw", "kind": "gateway", "at": "keychain", "base_url": "https://gateway.example.com" })));
    assert_eq!((c.secrets[0].label.as_str(), c.call.body["base_url"].as_str()), ("Gateway token", Some("https://gateway.example.com")));
    let c = one_confirm(run(&data, "account_add", json!({ "label": "Vx", "kind": "vertex", "at": "keychain", "project": "example-project", "region": "europe-west1" })));
    assert!(c.secrets.is_empty(), "Vertex asks for no secret");
    assert_eq!(c.call.body, json!({ "label": "Vx", "kind": "vertex", "at": "gcloud", "may_propose": false, "project": "example-project", "region": "europe-west1" }));
    assert!(c.lines.iter().any(|l| l == "No secret stored: the token will come from gcloud on this Mac."), "{:?}", c.lines);
    let c = one_confirm(run(&data, "account_add", json!({ "label": "Oa", "kind": "openai_api_key", "at": "keychain" })));
    assert_eq!((c.secrets[0].label.as_str(), c.call.body["kind"].as_str()), ("API key", Some("openai_api_key")));
    let c = one_confirm(run(&data, "account_edit", json!({ "id": "a-0000000bed00", "new_key": true, "at": "keychain" })));
    assert_eq!(c.secrets[0].label, "New Bedrock API key");
    assert!(run(&data, "account_edit", json!({ "id": "a-00000000face", "new_key": true })).unwrap_err().contains("nothing to change"), "Vertex has no secret to replace");
}

#[test]
fn custom_secret_rules_are_the_daemons() {
    let data = fixture("full");
    assert!(run(&data, "secret_custom_set", json!({ "hosts": "https://api.x.com/v1", "env": "K" })).unwrap_err().contains("not a host"));
    assert!(run(&data, "secret_custom_set", json!({ "hosts": "api.x.com", "env": "1BAD" })).unwrap_err().contains("variable name"));
    assert!(run(&data, "secret_rm", json!({ "name": "NOPE" })).unwrap_err().contains("no secret named"));
    assert!(run(&data, "secret_rm", json!({ "name": "SCOPED_KEY" })).unwrap_err().contains("one sandbox"));
    // T-15: sbx 0.54 removes a custom secret only by its placeholder, also when the screen names it.
    for args in [json!({ "placeholder": "sbx-cs-Op3nOp3nOp3nOp3n" }), json!({ "name": "OPENAI_KEY" })] {
        let c = one_confirm(run(&data, "secret_rm", args));
        assert_eq!(c.call.body, json!({ "placeholder": "sbx-cs-Op3nOp3nOp3nOp3n" }));
        assert_eq!(c.title, "Remove the secret $OPENAI_KEY (api.openai.com)");
        assert!(c.danger);
    }
    assert!(run(&data, "secret_rm", json!({ "placeholder": "sbx-cs-Sc0pSc0pSc0pSc0p" })).unwrap_err().contains("one sandbox"));
    assert!(run(&data, "secret_rm", json!({ "placeholder": "sbx-cs-gone" })).unwrap_err().contains("no longer lists"));
    assert_eq!(one_confirm(run(&data, "secret_rm", json!({ "name": "github" }))).call.body, json!({ "name": "github" }));

    // Accounts (T-37): the daemon's shapes, on the table it is tested on too.
    let cases: J = serde_json::from_str(include_str!("../../../../tests/js/account-cases.json")).unwrap();
    let strs = |g: &str, w: &str| cases[g][w].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>();
    for r in strs("references", "ok") {
        assert!(accounts::reference_ok(&r), "{r}");
    }
    for r in strs("references", "refused") {
        assert!(!accounts::reference_ok(&r), "{r:?}");
        if !r.trim().is_empty() {
            let e = run(&data, "account_add", json!({ "label": "x", "kind": "api_key", "at": "reference", "reference": r })).unwrap_err();
            assert_eq!(e, accounts::REF_WORDS);
        }
    }
    for l in strs("labels", "ok") {
        assert!(accounts::label_ok(&l), "{l}");
    }
    for l in strs("labels", "refused") {
        assert!(!accounts::label_ok(&l), "{l:?}");
    }
    let core = include_str!("../../../../crates/core/src/accounts.rs");
    assert!(core.contains(&accounts::REF_WORDS.replace("not a reference sbxw takes: give ", "")), "the daemon's words for a reference");
    // The parameters' shapes, on the same table; each refusal is the core's sentence.
    for (group, kind, name) in [("base_urls", "gateway", "base_url"), ("aws_regions", "bedrock", "region"), ("vertex_regions", "vertex", "region"), ("projects", "vertex", "project")] {
        for v in strs(group, "ok") {
            assert_eq!(accounts::param_error(kind, name, &v), None, "{group}: {v}");
        }
        for v in strs(group, "refused") {
            let e = accounts::param_error(kind, name, &v).unwrap_or_else(|| panic!("{group}: {v:?}"));
            assert!(core.contains(e), "{group}: not the core's words: {e}");
        }
    }
    // A parameter the kind does not take, or one missing, is refused before the dialog.
    assert!(run(&data, "account_add", json!({ "label": "x", "kind": "gateway", "at": "keychain" })).unwrap_err().contains("give its Base URL"));
    assert!(run(&data, "account_add", json!({ "label": "x", "kind": "api_key", "at": "keychain", "region": "eu-west-1" })).unwrap_err().contains("takes no region"));
    assert!(run(&data, "account_add", json!({ "label": "x", "kind": "bedrock", "at": "keychain", "region": "europe-west1" })).unwrap_err().starts_with("an AWS region is"));
    assert!(run(&data, "account_edit", json!({ "id": "a-00000000ca7e", "base_url": "http://gateway.example.com" })).unwrap_err().starts_with("a base URL is"));
    // The global sign-in stays; a greyed kind says why; no Keychain, no storage A.
    for name in ["account_rm", "account_edit"] {
        assert!(run(&data, name, json!({ "id": "claude-ai" })).unwrap_err().contains("cannot be edited or removed"), "{name}");
    }
    assert!(run(&data, "account_add", json!({ "label": "x", "kind": "second_claude_ai", "at": "reference", "reference": "op://vault/item/field" })).unwrap_err().contains("sbx 0.54"));
    let mut no_kc = data.clone();
    no_kc["accounts"]["keychain"] = json!({ "available": false, "reason": "The macOS Keychain is not available on this machine: keep the key in 1Password or AWS Secrets Manager and give its reference." });
    assert!(run(&no_kc, "account_add", json!({ "label": "x", "kind": "api_key", "at": "keychain" })).unwrap_err().contains("Keychain is not available"));
    assert!(run(&no_kc, "account_add", json!({ "label": "x", "kind": "api_key", "at": "reference", "reference": "op://vault/item/field" })).is_ok());
    let c = one_confirm(run(&data, "account_rm", json!({ "id": "a-00000000c0de" })));
    assert!(c.danger && c.lines.iter().any(|l| l.contains("deleted from the macOS Keychain")), "{:?}", c.lines);
    assert_eq!(c.call.path, "/api/accounts/a-00000000c0de/rm");
}

#[test]
fn a_new_host_is_confirmed_on_fingerprints_the_core_read() {
    let data = fixture("full");
    let v = run(&data, "host_save", json!({ "name": "gpu", "host": "10.0.0.9", "port": 2222, "user": "ana", "trust_secrets": true })).unwrap();
    let Action::Prepare(p) = &v[0] else { panic!("{v:?}") };
    assert_eq!(p.call.path, "/api/remote-hosts/key");
    assert_eq!(p.call.body["port"], 2222);
    let key = json!({ "ok": true, "known_as": "[10.0.0.9]:2222", "known": false, "fingerprints": ["256 SHA256:abc 10.0.0.9 (ED25519)"] });
    let c = (p.build)(&Ctx { data: &data }, &p.asked, &key).unwrap();
    assert_eq!(c.call.path, "/api/remote-hosts/add");
    assert_eq!(c.call.body["fingerprints"], json!(["256 SHA256:abc 10.0.0.9 (ED25519)"]));
    assert_eq!(c.preview.unwrap().text, "256 SHA256:abc 10.0.0.9 (ED25519)");
    assert!(c.ack.is_some());
    assert!(c.danger, "trusting a host with secrets is shown in red");
    // Already known: no fingerprints sent, nothing to tick.
    let c = (p.build)(&Ctx { data: &data }, &p.asked, &json!({ "ok": true, "known_as": "x", "known": true, "fingerprints": [] })).unwrap();
    assert_eq!(c.call.body["fingerprints"], J::Null);
    assert!(c.ack.is_none());
    // keyscan failed.
    assert!((p.build)(&Ctx { data: &data }, &p.asked, &json!({ "ok": false, "error": "timed out" })).unwrap_err().contains("timed out"));
    // An edit that keeps the address asks no key.
    let c = one_confirm(run(&data, "host_save", json!({ "name": "build-box", "ssh": "build-box", "editing": "build-box" })));
    assert_eq!(c.call.path, "/api/remote-hosts/build-box/edit");
    assert!(c.lines.iter().any(|l| l.contains("No longer trusted")));
    assert!(run(&data, "host_save", json!({ "name": "build-box", "ssh": "x" })).unwrap_err().contains("already registered"));
}

#[test]
fn removing_a_host_with_sandboxes_needs_the_tick_and_forces() {
    let data = fixture("full");
    let c = one_confirm(run(&data, "host_rm", json!({ "name": "build-box" })));
    assert_eq!(c.call.body, json!({ "force": true }));
    assert!(c.ack.is_some());
    let c = one_confirm(run(&data, "host_rm", json!({ "name": "spare" })));
    assert_eq!(c.call.body, json!({ "force": false }));
    assert!(c.ack.is_none());
}

#[test]
fn voice_events_replace_the_status_and_settings_keeps_only_its_tabs() {
    let mut data = fixture("full");
    let v = on_event(&Ctx { data: &data }, "voice", &json!({ "ready": false, "job": { "state": "running" } }));
    assert!(matches!(&v[0], Action::Set { key, .. } if key == "voice"));
    let ex = extras(&Ctx { data: &data });
    assert_eq!(ex.len(), 1, "Settings' entry only: the kit-add badge is the Kits feature's now");
    assert!(ex[0].place == Place::Topbar && ex[0].icon.as_deref() == Some("gear"));
    assert!(!ex[0].help.contains("kits") && !ex[0].help.contains("MCP") && !ex[0].help.contains("skills"), "{}", ex[0].help);
    // A tab kept from before the move (kits) opens Setup on its first tab.
    data["app"] = json!({ "kept": { "setup": { "tab": "kits" } } });
    assert_eq!(extras(&Ctx { data: &data })[0].intent.as_ref().unwrap().1, json!({ "screen": "setup" }));
    data["app"] = json!({ "kept": { "setup": { "tab": "hosts" } } });
    assert_eq!(extras(&Ctx { data: &data })[0].intent.as_ref().unwrap().1, json!({ "screen": "setup", "arg": "hosts" }));
}

#[test]
fn setup_no_longer_has_the_tabs_that_moved() {
    assert_eq!(SECTIONS, &["secrets", "hosts", "voice"]);
    for gone in ["kits", "skills", "mcp"] {
        assert!(crate::intent::parse(&json!({ "kind": "intent", "name": "setup_load", "args": { "section": gone } })).is_err(), "{gone}");
    }
    let src = include_str!("../../../screens/setup.luau");
    for gone in ["id = \"kits\"", "id = \"skills\"", "id = \"mcp\"", "kits_save", "mcp_save", "skill_keep"] {
        assert!(!src.contains(gone), "setup.luau still has {gone}");
    }
    // Nothing points at the old tabs any more.
    for (name, src) in crate::feat::FEATURES.iter().flat_map(|f| f.screens.iter()).map(|s| (s.name, s.src)) {
        for old in ["arg = \"kits\"", "arg = \"mcp\"", "arg = \"skills\"", "Kits in Setup", "Setup > Kits"] {
            assert!(!src.contains(old), "{name}.luau still points at Setup's old tab: {old}");
        }
    }
}

#[test]
fn calls_go_where_the_web_ui_sends_them() {
    let data = fixture("full");
    let v = run(&data, "setup_load", json!({ "section": "secrets" })).unwrap();
    assert_eq!(v, vec![Action::Refresh("accounts"), Action::Refresh("secrets"), Action::Refresh("github_token"), Action::Remember { key: "tab".into(), value: J::String("secrets".into()) }], "the tab is kept for next time");
    let v = run(&data, "host_provision", json!({ "name": "build-box" })).unwrap();
    assert!(matches!(&v[0], Action::Set { value, .. } if value["command"] == "/usr/local/bin/sbxw host provision build-box"));
}

// ---------------------------------------------------------------------------
// The stand-in

fn standin(data: &mut J, method: &str, path: &str, body: J) -> (u16, J, Vec<(String, J)>) {
    let mut events = Vec::new();
    let mut publish = |n: &str, v: J| events.push((n.to_string(), v));
    let mut st = Standin { data, publish: &mut publish };
    let (code, answer) = standin::answer(&mut st, method, path, &body).unwrap_or_else(|| panic!("{method} {path} not answered"));
    (code, answer, events)
}

#[test]
fn the_standin_never_keeps_a_secret_value() {
    let mut data = fixture("full");
    let token = "ghp_SECRETVALUE0123456789";
    let (code, _, _) = standin(&mut data, "POST", "/api/github-token", json!({ "token": token }));
    assert_eq!(code, 200);
    let (code, _, _) = standin(&mut data, "POST", "/api/secrets/custom", json!({ "hosts": ["api.x.com"], "env": "X_KEY", "value": "sk-OTHERSECRET" }));
    assert_eq!(code, 200);
    let (code, _, _) = standin(&mut data, "POST", "/api/mcp", json!({ "spec": { "name": "n", "kind": "remote", "url": "https://x" }, "replace": null, "secrets": { "TOKEN": "tok-THIRDSECRET" } }));
    assert_eq!(code, 200);
    let (code, _, _) = standin(&mut data, "POST", "/api/accounts/add", json!({ "label": "Fourth", "kind": "api_key", "at": "keychain", "key": "sk-ant-api03-FOURTHSECRET" }));
    assert_eq!(code, 200);
    let (code, _, _) = standin(&mut data, "POST", "/api/accounts/a-00000000c0de/edit", json!({ "at": "keychain", "key": "sk-ant-api03-FIFTHSECRET" }));
    assert_eq!(code, 200);
    let all = data.to_string();
    for v in [token, "sk-OTHERSECRET", "tok-THIRDSECRET", "FOURTHSECRET", "FIFTHSECRET"] {
        assert!(!all.contains(v), "the stand-in kept {v}");
    }
    assert_eq!(data["github_token"]["set"], true);
    assert!(data["secrets"]["secrets"].as_array().unwrap().iter().any(|x| x["name"] == "X_KEY"));
    // As sbx 0.54: the same variable again is refused, not piled up.
    let (code, body, _) = standin(&mut data, "POST", "/api/secrets/custom", json!({ "hosts": ["api.x.com"], "env": "X_KEY", "value": "sk-OTHERSECRET" }));
    assert_eq!(code, 400);
    assert!(body["error"].as_str().unwrap().contains("already exists: remove it first"), "{body}");
    assert!(!data.to_string().contains("sk-OTHERSECRET"));
}

#[test]
fn the_standin_downloads_the_voice_in_steps() {
    let mut data = fixture("full");
    let (_, _, ev) = standin(&mut data, "POST", "/api/voice/install", json!({}));
    assert_eq!(ev[0].1["job"]["state"], "running");
    for _ in 0..4 {
        standin(&mut data, "GET", "/api/voice", J::Null);
    }
    assert_eq!(data["voice"]["ready"], true);
    assert_eq!(data["voice"]["job"]["state"], "done");
}

/// Each element's texts, keys and helps, depth first.
pub(crate) fn texts(n: &crate::luau::Node, out: &mut Vec<String>) {
    out.push(n.text.clone());
    out.extend(n.key.clone());
    out.extend(n.help.clone());
    for c in &n.children {
        texts(c, out);
    }
}

pub fn render_tab(fixture: &str, tab: &str) -> Vec<String> {
    let p = crate::fixture::dir().join("setup").join(format!("{fixture}.json"));
    let fx = crate::fixture::Fixture::load(&p).unwrap();
    let data = fx.screen_data(&crate::fixture::AppView::default());
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load("setup", include_str!("../../../screens/setup.luau")).unwrap();
    let asks = h.act("tab", &json!(tab), &J::Null).unwrap();
    assert_eq!(crate::intent::parse(&asks).unwrap().len(), 1);
    let tree = h.render(&data).unwrap_or_else(|e| panic!("{fixture}: {tab}: {e}"));
    let mut out = Vec::new();
    texts(&tree, &mut out);
    out
}

#[test]
fn every_fixture_renders_every_tab_without_a_value() {
    let dir = crate::fixture::dir().join("setup");
    for f in std::fs::read_dir(&dir).unwrap() {
        let name = f.unwrap().path().file_stem().unwrap().to_string_lossy().into_owned();
        for tab in SECTIONS {
            let all = render_tab(&name, tab).join("\n");
            assert!(!all.contains("ghp_") && !all.contains("sk-"), "{name}/{tab}: a value reached the screen");
        }
    }
}

#[test]
fn the_tabs_show_what_the_daemon_said() {
    let s = render_tab("full", "secrets").join("\n");
    assert!(s.contains("anthropic") && s.contains("OPENAI_KEY") && s.contains("token set"), "{s}");
    // Accounts: in order, where each key is, never a key; what comes next.
    let (a, b, c) = (s.find("claude.ai sign-in").unwrap(), s.find("Work key").unwrap(), s.find("Team key").unwrap());
    assert!(a < b && b < c, "the global sign-in first, then the person's order");
    assert!(s.contains("stored in Keychain") && s.contains("op://vault/item/field") && s.contains("always first"), "{s}");
    assert!(s.contains("Choosing an account for a sandbox comes next."), "{s}");
    assert!(s.contains("Not possible with sbx 0.54"), "a greyed kind says why: {s}");
    // One account of each kind: its mark before the label, its parameters,
    // Vertex's sentence; only the greyed kind is listed greyed.
    for (id, what) in [("a-00000000ca7e", "https://gateway.example.com · stored in Keychain"), ("a-0000000bed00", "eu-west-1 · op://vault/item/field"), ("a-00000000face", "example-project · europe-west1 · No secret stored: the token will come from gcloud on this Mac."), ("a-000000000a1a", "stored in Keychain"), ("a-00000000feed", "stored in Keychain")] {
        assert!(s.contains(&format!("account-mark-{id}")) && s.contains(what), "{id}: {what}: {s}");
    }
    assert!(s.contains("account-mark-claude-ai"), "the global sign-in's mark");
    let greyed: Vec<&str> = s.lines().filter(|l| l.starts_with("account-greyed-")).collect();
    assert_eq!(greyed, ["account-greyed-second_claude_ai"]);

    // The form on each kind draws its fields and only those, a note under
    // each and the refusal beside it, the kind's mark beside its control.
    let src = include_str!("../../../screens/setup.luau");
    let fx = crate::fixture::Fixture::load(&crate::fixture::dir().join("setup/full.json")).unwrap();
    let data = fx.screen_data(&crate::fixture::AppView::default());
    let cases: J = serde_json::from_str(include_str!("../../../../tests/js/account-cases.json")).unwrap();
    for (kind, fields, secret, mark) in [
        ("api_key", vec![], Some("API key kept in"), "anthropic"),
        ("gateway", vec!["base_url"], Some("Gateway token kept in"), "gateway"),
        ("bedrock", vec!["region"], Some("Bedrock API key kept in"), "aws"),
        ("vertex", vec!["project", "region"], None, "google-cloud"),
        ("openai_api_key", vec![], Some("API key kept in"), "openai"),
        ("gemini_api_key", vec![], Some("API key kept in"), "google-gemini"),
    ] {
        let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
        h.load("setup", src).unwrap();
        h.act("tab", &json!("secrets"), &J::Null).unwrap();
        h.act("acct_kind", &J::Null, &json!(kind)).unwrap();
        let tree = h.render(&data).unwrap();
        let mut t = Vec::new();
        texts(&tree, &mut t);
        for p in accounts::PARAMS {
            assert_eq!(t.iter().any(|x| x == &format!("account-param-{p}")), fields.contains(p), "{kind}: {p}");
            assert_eq!(t.iter().any(|x| x == &format!("account-param-{p}-note")), fields.contains(p), "{kind}: the note of {p}");
        }
        use crate::test_support::find_by_key_of as find_of;
        assert_eq!(find_of(&tree, "account-at").is_some(), secret.is_some(), "{kind}: where the secret is kept");
        if let Some(s) = secret {
            assert!(t.iter().any(|x| x == s), "{kind}: {s}: {t:?}");
        } else {
            assert!(t.iter().any(|x| x == "No secret stored: the token will come from gcloud on this Mac."), "{kind}");
        }
        use crate::test_support::find_by_key as find;
        assert_eq!(find(&tree, "account-kind-mark").map(|n| n.text.clone()), Some(format!("mark-{mark}")), "{kind}: the mark beside the control");
        let items = &find_of(&tree, "account-kind").unwrap().items;
        assert!(items.iter().any(|i| i.label == "OpenAI: API key" && i.icon.as_deref() == Some("mark-openai")), "{kind}: {items:?}");
        // The shared table, beside each field: a refused value is said, an ok one is not.
        for p in &fields {
            let group = match (*p, kind) {
                ("base_url", _) => "base_urls",
                ("region", "bedrock") => "aws_regions",
                ("region", _) => "vertex_regions",
                _ => "projects",
            };
            for (which, said) in [("ok", false), ("refused", true)] {
                for v in cases[group][which].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).filter(|v| !v.trim().is_empty()) {
                    h.act("acct_field", &json!({ "k": p }), &json!(v)).unwrap();
                    let tree = h.render(&data).unwrap();
                    assert_eq!(find(&tree, &format!("account-param-{p}-error")).is_some(), said, "{kind}: {group} {which}: {v:?}");
                    let save = find(&tree, "account-save").unwrap().disabled;
                    if said {
                        assert!(save, "{kind}: {v:?}: Add waits for a value that fits");
                    }
                }
            }
        }
    }
    sign_in_cases();
    let h = render_tab("full", "hosts").join("\n");
    assert!(h.contains("build-box") && h.contains("trusted with secrets"), "{h}");
    let v = render_tab("voice-downloading", "voice").join("\n");
    assert!(v.contains("Downloading") && v.contains("Cancel"), "{v}");
}

/// The agents' sign-ins in "Sign-in and services" (`sign_ins` of
/// `GET /api/secrets`), part of `the_tabs_show_what_the_daemon_said`.
fn sign_in_cases() {
    use crate::test_support::find_by_key as find;
    let src = include_str!("../../../screens/setup.luau");
    let text = |tree: &crate::luau::Node, key: &str| find(tree, key).map(|n| n.text.clone());
    let secrets = |rows: J, sign_ins: J| {
        let mut v = json!({ "ok": true, "secrets": rows, "unreadable": 0 });
        if !sign_ins.is_null() {
            v["sign_ins"] = sign_ins;
        }
        json!({ "secrets": v })
    };
    let service = |name: &str, scope: &str| json!({ "scope": scope, "kind": "service", "name": name });
    let entry = |agent: &str, label: &str, service: &str, state: &str, line: &str, command: J| json!({ "agent": agent, "label": label, "provider": "x", "service": service, "state": state, "line": line, "command": command });
    const CMD: &str = "sbx secret set openai --oauth";

    // No `sign_ins` (an older daemon): today's card, row for row.
    for sign_ins in [J::Null, json!([]), json!("codex"), json!({ "agent": "codex" })] {
        let (t, tree) = render_panel("setup", src, "full", secrets(json!([service("anthropic", "global"), service("github", "global")]), sign_ins.clone()));
        let all = t.join("\n");
        assert!(find(&tree, "sign-ins").is_none() && !all.contains("sign-in-1"), "{sign_ins}: {all}");
        assert!(all.contains("service-anthropic") && all.contains("service-github") && all.contains("2 stored") && all.contains("every sandbox"), "{sign_ins}: {all}");
    }
    let (t, tree) = render_panel("setup", src, "full", json!({}));
    assert!(find(&tree, "sign-ins").is_none() && t.iter().any(|x| x == "service-anthropic"), "the fixture as it was");
    let (t, _) = render_panel("setup", src, "empty", json!({}));
    assert!(t.iter().any(|x| x == "No service credential stored. Claude sandboxes then ask you to /login in their session."), "{t:?}");

    // Present (the fixture): each agent's mark, label, the daemon's line and
    // "Every sandbox"; no command, no Copy. The global services the rows
    // speak for are not listed a second time; the others are, and counted.
    let (t, tree) = render_panel("setup", src, "codex-present", json!({}));
    let all = t.join("\n");
    assert_eq!((text(&tree, "sign-in-1-mark").as_deref(), text(&tree, "sign-in-2-mark").as_deref()), (Some("mark-claude"), Some("mark-openai")));
    assert_eq!((text(&tree, "sign-in-1-label").as_deref(), text(&tree, "sign-in-2-label").as_deref()), (Some("Claude Code"), Some("Codex")));
    assert_eq!(text(&tree, "sign-in-2-line").as_deref(), Some("sbx holds an OpenAI entry for every sandbox"));
    assert_eq!((text(&tree, "sign-in-1-state").as_deref(), text(&tree, "sign-in-2-state").as_deref()), (Some("Every sandbox"), Some("Every sandbox")));
    assert!(find(&tree, "sign-in-2-copy").is_none() && find(&tree, "sign-in-2-command").is_none() && !all.contains("Not signed in"), "{all}");
    assert!(!all.contains("service-openai") && !all.contains("service-anthropic") && all.contains("service-github") && all.contains("3 stored"), "{all}");

    // Absent (the fixture): "Not signed in", the daemon's line, the command
    // as code and Copy, which only writes the clipboard. No words of the
    // screen's own about where it is run, and nothing that runs it.
    let (t, tree) = render_panel("setup", src, "codex-absent", json!({}));
    let all = t.join("\n");
    assert_eq!(text(&tree, "sign-in-2-state").as_deref(), Some("Not signed in"));
    assert_eq!(text(&tree, "sign-in-2-line").as_deref(), Some("Not signed in for every sandbox: run this command in a terminal on this Mac"));
    let cmd = find(&tree, "sign-in-2-command").unwrap();
    assert_eq!((cmd.text.as_str(), cmd.style.mono), (CMD, true), "the command, as code");
    assert_eq!(all.matches("terminal on this Mac").count(), 1, "said once, by the daemon's line: {all}");
    assert_eq!(press("setup", src, "codex-absent", json!({}), "sign-in-2-copy"), [json!({ "name": "copy_text", "args": { "text": CMD } })]);
    assert_eq!(text(&tree, "sign-in-1-state").as_deref(), Some("Every sandbox"));
    assert!(find(&tree, "sign-in-1-copy").is_none() && all.contains("service-github") && all.contains("2 stored"), "{all}");
    let section = &src[src.find("local function sign_in_rows").unwrap()..src.find("local function secrets_tab").unwrap()];
    assert_eq!(section.matches(" on = ").count(), 1, "one control in a sign-in row: Copy");
    assert!(src.contains("sign_in_copy = function(_, cmd) return intent(\"copy_text\", { text = cmd }) end"), "Copy is the clipboard intent, nothing reaches the daemon");

    // Absent with no command (Claude Code: a /login in the sandbox needs no
    // entry): a neutral word, not "Not signed in". A service kept for one
    // sandbox only is still listed. Unknown: "Not known". Any other state
    // word too.
    let rows = json!([service("openai", "web-app"), service("github", "global")]);
    let list = json!([
        entry("claude", "Claude Code", "anthropic", "absent", "sbx lists no Anthropic entry that covers every sandbox", J::Null),
        entry("codex", "Codex", "openai", "unknown", "sbx's list could not be read", J::Null),
        entry("codex", "Codex", "openai", "signed-in!", "x", J::Null),
    ]);
    let (t, tree) = render_panel("setup", src, "full", secrets(rows, list));
    let all = t.join("\n");
    assert_eq!(text(&tree, "sign-in-1-state").as_deref(), Some("No entry"));
    assert_eq!(text(&tree, "sign-in-1-line").as_deref(), Some("sbx lists no Anthropic entry that covers every sandbox"));
    assert_eq!((text(&tree, "sign-in-2-state").as_deref(), text(&tree, "sign-in-3-state").as_deref()), (Some("Not known"), Some("Not known")));
    assert!(!all.contains("Not signed in") && !all.contains("-copy") && all.contains("service-openai") && all.contains("only web-app"), "{all}");

    // Hostile text stays text: markup, an icon's or a handler's name, a
    // command with shell words. An agent word outside the closed pairs gets
    // the neutral glyph. What is not an entry, or has no label, is not drawn;
    // a command that is not a string draws no Copy.
    let evil = "<b onclick=x>mark-openai</b> $(rm -rf ~); github_token_rm";
    let list = json!([
        entry("mark-openai", evil, evil, "absent", evil, json!(evil)),
        "codex",
        { "agent": "codex", "label": 7 },
        entry("Codex", "Shouty", "openai", "absent", "x", json!({ "run": "x" })),
        { "agent": ["codex"], "label": "Listy", "state": ["present"], "line": 3 },
    ]);
    let (t, tree) = render_panel("setup", src, "full", secrets(json!([service(evil, "global")]), list.clone()));
    let all = t.join("\n");
    assert_eq!((text(&tree, "sign-in-1-mark").as_deref(), text(&tree, "sign-in-1-label").as_deref(), text(&tree, "sign-in-1-line").as_deref()), (Some("sparkle"), Some(evil), Some(evil)));
    assert_eq!(text(&tree, "sign-in-1-command").as_deref(), Some(evil));
    assert_eq!(press("setup", src, "full", secrets(json!([]), list), "sign-in-1-copy"), [json!({ "name": "copy_text", "args": { "text": evil } })]);
    assert_eq!((text(&tree, "sign-in-2-label").as_deref(), text(&tree, "sign-in-2-mark").as_deref(), text(&tree, "sign-in-2-state").as_deref()), (Some("Shouty"), Some("sparkle"), Some("No entry")), "\"Codex\" is not the pair's word");
    assert_eq!((text(&tree, "sign-in-3-label").as_deref(), text(&tree, "sign-in-3-state").as_deref()), (Some("Listy"), Some("Not known")));
    assert!(find(&tree, "sign-in-2-copy").is_none() && find(&tree, "sign-in-3-line").is_none() && find(&tree, "sign-in-4").is_none(), "{all}");
}

/// Labels are sentence case (docs/screens.md, "No capitals"): the voice
/// tab's runtime row says "Runtime", not "RUNTIME".
#[test]
fn the_runtime_badge_is_sentence_case() {
    let v = render_tab("full", "voice");
    assert!(v.iter().any(|t| t == "Runtime"), "{v:?}");
    assert!(!v.iter().any(|t| t == "RUNTIME"), "{v:?}");
}

#[test]
fn every_setup_intent_is_described_in_the_screen_doc() {
    let doc = include_str!("../../../docs/screens.md");
    let section = &doc[doc.find("### setup").expect("a ### setup section")..];
    for s in INTENTS {
        assert!(section.contains(&format!("`{}`", s.name)), "docs/screens.md, ### setup, does not describe {}", s.name);
    }
}

/// A panel screen moved out of Setup (mcp, skills, kits), rendered from one
/// of Setup's fixtures, with extra keys set in `data` (a view, the kept
/// state): its texts, keys and helps, and the tree.
pub(crate) fn render_panel(screen: &str, src: &str, fixture: &str, extra: J) -> (Vec<String>, crate::luau::Node) {
    let p = crate::fixture::dir().join("setup").join(format!("{fixture}.json"));
    let fx = crate::fixture::Fixture::load(&p).unwrap();
    let mut data = fx.screen_data(&crate::fixture::AppView::default());
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        if k == "kept" {
            data["app"]["kept"] = v;
        } else {
            data[k] = v;
        }
    }
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(screen, src).unwrap();
    let tree = h.render(&data).unwrap_or_else(|e| panic!("{screen} {fixture}: {e}"));
    let mut out = Vec::new();
    texts(&tree, &mut out);
    (out, tree)
}

/// What a press on the element of that key returns, each `{name, args}`
/// (checked as the core checks a screen's intents).
pub(crate) fn press(screen: &str, src: &str, fixture: &str, extra: J, key: &str) -> Vec<J> {
    let p = crate::fixture::dir().join("setup").join(format!("{fixture}.json"));
    let fx = crate::fixture::Fixture::load(&p).unwrap();
    let mut data = fx.screen_data(&crate::fixture::AppView::default());
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        if k == "kept" {
            data["app"]["kept"] = v;
        } else {
            data[k] = v;
        }
    }
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(screen, src).unwrap();
    let tree = h.render(&data).unwrap();
    use crate::test_support::find_by_key_of as find;
    let n = find(&tree, key).unwrap_or_else(|| panic!("{screen}: no element {key}"));
    let on = n.on.clone().unwrap_or_else(|| panic!("{key} has no handler"));
    let asks = h.act(&on, &n.arg, &n.value).unwrap();
    crate::intent::parse(&asks).unwrap_or_else(|e| panic!("{key}: {e}"));
    let list = if asks.is_array() { asks.as_array().cloned().unwrap() } else { vec![asks] };
    list.into_iter().map(|a| json!({ "name": a["name"], "args": if a["args"].is_null() { json!({}) } else { a["args"].clone() } })).collect()
}

#[test]
fn every_intent_of_the_three_panels_is_described_in_the_screen_doc() {
    let doc = include_str!("../../../docs/screens.md");
    let section = &doc[doc.find("### mcp, skills, kits").expect("a ### mcp, skills, kits section")..];
    for s in crate::feat::mcp::INTENTS.iter().chain(crate::feat::skills::INTENTS).chain(crate::feat::kits::INTENTS) {
        assert!(section.contains(&format!("`{}`", s.name)), "docs/screens.md does not describe {}", s.name);
        assert!(!s.doc.is_empty());
    }
}

// ---- sbx 0.54: the SSH card's reminder ----

#[test]
fn the_ssh_card_asks_for_the_rewrite_until_it_is_done() {
    let src = include_str!("../../../screens/setup.luau");
    let due = json!({ "ok": true, "configured": true, "refresh_due": true, "sbx": "0.54.0", "refreshed_at": "0.53.2" });
    // Shown: the sentence, the button, the setup entry amber.
    let (t, _) = render_panel("setup", src, "full", json!({ "ssh": due }));
    let all = t.join("\n");
    assert!(all.contains("SSH access to sandboxes") && all.contains("sbx 0.54 asks to rewrite the SSH configuration") && all.contains("ssh-setup"), "{all}");
    let mut d = fixture("full");
    d["ssh"] = due.clone();
    let x = extras(&Ctx { data: &d });
    assert_eq!(x[0].tone, "amber");
    // Pressed: the ssh feature's intent; busy while it runs.
    let asks = press("setup", src, "full", json!({ "ssh": due }), "ssh-setup");
    assert_eq!((asks.len(), asks[0]["name"].as_str()), (1, Some("ssh_setup")));
    let (_, tree) = render_panel("setup", src, "full", json!({ "ssh": due, "ssh_run": { "busy": true } }));
    use crate::test_support::find_by_key as find;
    assert!(find(&tree, "ssh-setup").is_some_and(|b| b.busy));
    // A failure: sbx's words, the button still there.
    let (t, _) = render_panel("setup", src, "full", json!({ "ssh": due, "ssh_run": { "error": "~/.ssh/config is not writable" } }));
    let all = t.join("\n");
    assert!(all.contains("Not rewritten: ~/.ssh/config is not writable") && all.contains("ssh-setup"), "{all}");
    // Done: gone.
    let done = json!({ "ok": true, "configured": true, "refresh_due": false, "sbx": "0.54.0", "refreshed_at": "0.54.0" });
    let (t, _) = render_panel("setup", src, "full", json!({ "ssh": done.clone(), "ssh_run": { "done": true, "refreshed_at": "0.54.0" } }));
    let all = t.join("\n");
    assert!(!all.contains("ssh-setup") && !all.contains("asks to rewrite") && all.contains("Rewritten with sbx 0.54.0"), "{all}");
    d["ssh"] = done;
    assert_eq!(extras(&Ctx { data: &d })[0].tone, "muted");
    // An older sbx: no button, "needs sbx 0.54"; an older daemon: no card.
    let (t, _) = render_panel("setup", src, "full", json!({ "ssh": { "ok": true, "configured": true, "refresh_due": false, "sbx": "0.53.2", "refreshed_at": J::Null } }));
    let all = t.join("\n");
    assert!(all.contains("needs sbx 0.54") && !all.contains("ssh-setup"), "{all}");
    let (t, _) = render_panel("setup", src, "full", json!({}));
    assert!(!t.join("\n").contains("SSH access to sandboxes"));
}
