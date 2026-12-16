//! An `App` on a temp dir with a scripted `sbx`, for the daemon's tests.

use crate::app::{App, AppBuilder};
use crate::hostsys;
use crate::store::Paths;
use sbxw_core::config::Config;
use sbxw_sbx::runner::{Fake, Output};
use sbxw_sbx::Sbx;
use std::path::Path;
use std::sync::Arc;

/// What a well-behaved sbx answers when the test does not care.
pub fn sbx_answer(a: &[String]) -> Output {
    match a.first().map(String::as_str) {
        Some("--version") => Output::ok("sbx version 0.51.0\n"),
        Some("ls") => ls(&[]),
        Some("exec") if a.iter().any(|x| x == "node") => Output::ok("SBXW-TOOLING []\n"),
        _ => Output::ok(""),
    }
}

/// [`sbx_answer`], whose `ls` lists every sandbox it was asked to `create`
/// as running, as sbx does once one boots. A bring-up then ends its boot
/// wait at once instead of waiting out its 30 s timeout (`provision.rs`).
pub fn sbx_answer_booting() -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
    let made = std::sync::Mutex::new(Vec::<String>::new());
    move |a: &[String]| match a.first().map(String::as_str) {
        Some("create") => {
            if let Some(n) = a.iter().position(|x| x == "--name").and_then(|i| a.get(i + 1)) {
                made.lock().unwrap().push(n.clone());
            }
            sbx_answer(a)
        }
        Some("ls") => ls(&made.lock().unwrap().iter().map(|n| (n.as_str(), "running")).collect::<Vec<_>>()),
        _ => sbx_answer(a),
    }
}

/// An sbx that says `version` (`None`: its `--version` fails), lists as
/// running the sandboxes of `existing` (`(name, agent)`) and every one it
/// was asked to `create`, each with the agent it was created with, and
/// forgets one it removes. For the rest, [`sbx_answer`].
pub fn agent_sbx(version: Option<&'static str>, existing: &[(&str, &str)]) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
    let made = std::sync::Mutex::new(existing.iter().map(|(n, a)| (n.to_string(), a.to_string())).collect::<Vec<_>>());
    move |a: &[String]| match a.first().map(String::as_str) {
        Some("--version") => match version {
            Some(v) => Output::ok(&format!("sbx version {v}\n")),
            None => Output::fail(1, "no version"),
        },
        Some("create") => {
            if let Some(n) = a.iter().position(|x| x == "--name").and_then(|i| a.get(i + 1)) {
                made.lock().unwrap().push((n.clone(), a[1].clone()));
            }
            Output::ok("")
        }
        Some("rm") => {
            made.lock().unwrap().retain(|(n, _)| !a.contains(n));
            Output::ok("")
        }
        Some("ls") => {
            let rows: Vec<_> = made.lock().unwrap().iter().map(|(n, agent)| serde_json::json!({ "name": n, "agent": agent, "status": "running" })).collect();
            Output::ok(&serde_json::Value::Array(rows).to_string())
        }
        _ => sbx_answer(a),
    }
}

/// `sbx ls --format json` listing `(name, status)` Claude sandboxes.
pub fn ls(rows: &[(&str, &str)]) -> Output {
    let rows: Vec<_> = rows.iter().map(|(n, st)| serde_json::json!({ "name": n, "agent": "claude", "status": st })).collect();
    Output::ok(&serde_json::Value::Array(rows).to_string())
}

pub fn app_in(dir: &Path) -> Arc<App> {
    build(dir, Fake::new(sbx_answer))
}

fn build(dir: &Path, fake: Arc<Fake>) -> Arc<App> {
    build_with(dir, fake, Config::default())
}

/// An `App` on `dir` with its own daemon config.
pub fn app_with_config(dir: &Path, cfg: Config) -> Arc<App> {
    build_with(dir, Fake::new(sbx_answer), cfg)
}

fn build_with(dir: &Path, fake: Arc<Fake>, cfg: Config) -> Arc<App> {
    AppBuilder {
        paths: Paths::under(dir),
        cfg,
        sbx: Sbx::new(fake),
        hosts: hostsys::for_tests(&dir.join("hosts")),
        use_api_key: true,
        sbx_version: Some("0.51.0".into()),
    }
    .build()
}

/// [`app_with`] on a directory the test owns: a second `App` on the same
/// directory is the daemon after a restart.
pub fn app_in_with(dir: &Path, answer: impl Fn(&[String]) -> Output + Send + Sync + 'static) -> (Arc<App>, Arc<Fake>) {
    let fake = Fake::new(answer);
    (build(dir, fake.clone()), fake)
}

/// [`app_in_with`] with its own daemon config.
pub fn app_in_with_config(dir: &Path, cfg: Config, answer: impl Fn(&[String]) -> Output + Send + Sync + 'static) -> (Arc<App>, Arc<Fake>) {
    let fake = Fake::new(answer);
    (build_with(dir, fake.clone(), cfg), fake)
}

pub fn app() -> (tempfile::TempDir, Arc<App>) {
    let d = tempfile::tempdir().unwrap();
    let a = app_in(d.path());
    (d, a)
}

pub fn app_with(answer: impl Fn(&[String]) -> Output + Send + Sync + 'static) -> (tempfile::TempDir, Arc<App>, Arc<Fake>) {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::new(answer);
    let a = build(d.path(), fake.clone());
    (d, a, fake)
}

/// The two ways the daemon reaches a disk: this machine's filesystem, and
/// `ExecFs` over `LocalExec` (what an SSH host uses, minus the transport).
/// Tests of anything reading a host loop over both.
pub fn hosts() -> Vec<(&'static str, crate::host::Host)> {
    use crate::host::{exec_fs::ExecFs, Host};
    let exec: Arc<dyn sbxw_sbx::host::HostExec> = Arc::new(sbxw_sbx::host::LocalExec);
    let via_exec = Host { name: sbxw_core::names::HostName::local(), exec: exec.clone(), fs: Arc::new(ExecFs::new(exec)) };
    vec![("local", Host::local()), ("exec", via_exec)]
}

/// The UI router as a signed-in client calls it: every request carries the
/// UI token unless it already says something else.
pub fn signed_in(app: Arc<App>) -> axum::Router {
    use axum::http::{header, HeaderValue};
    let bearer = HeaderValue::from_str(&format!("Bearer {}", app.ui_token)).unwrap();
    crate::http::ui_router(app).layer(tower::util::MapRequestLayer::new(move |mut req: axum::http::Request<axum::body::Body>| {
        req.headers_mut().entry(header::AUTHORIZATION).or_insert(bearer.clone());
        req
    }))
}

/// Polls `what` every 25 ms until it holds, for at most 20 s of real time,
/// and says whether it held (desktop/docs/testing.md, "Waiting on real
/// time"). The bound only stops a hang: a loaded machine does not reach it.
pub async fn until(what: impl Fn() -> bool) -> bool {
    for _ in 0..800 {
        if what() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    what()
}

/// `git -C dir args`, as Ada with a throwaway address, no signing, `main` as
/// the first branch; panics with git's stderr on failure; stdout, trimmed.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=someone@example.invalid", "-c", "user.name=Ada", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The cases of a merged test, each run on its own: a failing case does not
/// hide the next, and the test fails once, naming every case that failed with
/// its message. Each case builds its own state (its `app()`, its directory),
/// as the test it came from did.
pub async fn cases(cases: Vec<(&str, std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>>)>) {
    use futures_util::FutureExt;
    let n = cases.len();
    let mut bad = vec![];
    for (name, case) in cases {
        if let Err(e) = std::panic::AssertUnwindSafe(case).catch_unwind().await {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            bad.push(format!("{name}: {msg}"));
        }
    }
    assert!(bad.is_empty(), "{} of {n} cases failed:\n{}", bad.len(), bad.join("\n"));
}

/// Hold this while a test captures logs with `tracing::subscriber::set_default`
/// (call it after the `set_default`). Cause it removes: tracing computes a log
/// site's interest, the first time any thread reaches it, from the dispatchers
/// registered then; with only one registered (the capture) it asks the
/// *registering thread's* default instead, which on another test's thread is
/// none, so the site is cached as "never" and the capture sees nothing
/// (`cargo test tracker_sync` failed 38 runs in 40). A second registered
/// dispatcher makes tracing ask every live one, and the rebuild fixes sites
/// cached before. The returned value must stay alive as long as the capture.
#[must_use]
pub fn log_capture_sites() -> tracing::Dispatch {
    let keep = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    tracing::callsite::rebuild_interest_cache();
    keep
}

/// [`cases`] for a test that is not async (one that builds its own runtime, or
/// none): each case runs on its own, every failure is reported together.
pub fn cases_sync(cases: &[(&str, &dyn Fn())]) {
    let mut bad = vec![];
    for (name, case) in cases {
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)) {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            bad.push(format!("{name}: {msg}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} cases failed:\n{}", bad.len(), cases.len(), bad.join("\n"));
}
