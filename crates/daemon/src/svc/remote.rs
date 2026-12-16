//! The Remote Control button: shows whether Remote Control is on in a Claude
//! session, and turns it on once the login is one Remote Control accepts (a
//! sandbox signed in with a token is switched to a claude.ai login first).
//! Turning it off is left to the session or claude.ai: the button is then only
//! an indicator.

use crate::app::App;
use anyhow::{bail, Context, Result};
use sbxw_core::remote::{self, Login};
use sbxw_core::session::SessionKind;
use sbxw_core::SandboxRef;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a probe answers for. Every open pane of a sandbox asks at once
/// (each polls every 15 s), and a probe is an `sbx ls` plus an `sbx exec node`,
/// seconds apiece: they share one; a press reads afresh.
const PROBE_TTL: Duration = Duration::from_secs(5);

/// A sandbox's last probe: its output or why it failed, and when. The lock is
/// held while probing, so panes asking meanwhile wait for that answer.
pub(crate) type ProbeSlot = Arc<tokio::sync::Mutex<Option<(Instant, Result<String, String>)>>>;

/// What the button shows: how Claude is signed in, and whether Remote Control is
/// on in the session asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteState {
    pub login: Login,
    pub active: bool,
}

impl App {
    /// What the panes poll: a probe at most `PROBE_TTL` old.
    pub async fn remote_state(&self, sandbox: &SandboxRef, kind: &SessionKind) -> Result<RemoteState> {
        self.remote_state_read(sandbox, kind, false).await
    }

    /// The probe's output, shared between the panes of a sandbox. `fresh`
    /// ignores an earlier answer, for a decision a person just asked for.
    async fn remote_probe(&self, sandbox: &SandboxRef, fresh: bool) -> Result<String> {
        let slot = self.remote_probes.lock().unwrap().entry(sandbox.clone()).or_default().clone();
        let mut held = slot.lock().await;
        if !fresh {
            if let Some((at, answer)) = held.as_ref() {
                if at.elapsed() < PROBE_TTL {
                    return answer.clone().map_err(anyhow::Error::msg);
                }
            }
        }
        let answer = self.remote_probe_run(sandbox).await.map_err(|e| format!("{e:#}"));
        *held = Some((Instant::now(), answer.clone()));
        answer.map_err(anyhow::Error::msg)
    }

    /// Read inside the sandbox, so only scopes and session flags come out,
    /// never the token.
    async fn remote_probe_run(&self, sandbox: &SandboxRef) -> Result<String> {
        if !self.sbx_for(sandbox).await?.is_running(&sandbox.name).await {
            bail!("'{sandbox}' is not running — open its Claude pane first");
        }
        let out = self.sbx_for(sandbox).await?.exec(&sandbox.name, &["node", "-e", remote::PROBE_SCRIPT], None).await?;
        Ok(out.stdout_str())
    }

    async fn remote_state_read(&self, sandbox: &SandboxRef, kind: &SessionKind, fresh: bool) -> Result<RemoteState> {
        // Every way in reads the state first (the panes' poll, the Remote
        // button, the switch to a login): an agent without Remote Control is
        // refused here, before the sandbox is asked or typed into.
        if let Some(why) = self.unsupported(sandbox, sbxw_core::agent_kind::Feature::RemoteControl) {
            bail!("{why}");
        }
        let probe = self.remote_probe(sandbox, fresh).await?;
        let active = match self.session_dir(sandbox, kind).await {
            Some(dir) => remote::active_in(&probe, &dir, kind.thread().map(|t| t.as_str())),
            None => false,
        };
        Ok(RemoteState { login: remote::login_state(&probe), active })
    }

    /// The directory Claude Code was started in for `kind`: the workspace (sbx
    /// mounts it at the same path) for the main agent and a session in its
    /// checkout, else the thread's worktree (its own, or its shared plan's).
    async fn session_dir(&self, sandbox: &SandboxRef, kind: &SessionKind) -> Option<String> {
        match kind {
            SessionKind::Thread(t) if self.is_same_worktree(sandbox, t) => {
                self.store.workspace(sandbox).map(|w| w.to_string_lossy().into_owned())
            }
            SessionKind::Thread(t) => {
                let repo = self.settle_thread_repo(sandbox, t, None).await.ok().filter(|d| !d.is_empty())?;
                let folder = self.team_for(sandbox, t).map_or_else(|| t.to_string(), |team| team.worktree.to_string());
                Some(std::path::Path::new(&repo).join(".sbxw-worktrees").join(folder).to_string_lossy().into_owned())
            }
            _ => self.store.workspace(sandbox).map(|w| w.to_string_lossy().into_owned()),
        }
    }

    /// Turn Remote Control on in the main session or `thread`'s. Refused when
    /// it is on already — typed again, `/remote-control` opens a disconnect
    /// dialog — and, with the way out, when the login would make Claude refuse
    /// it: typing it then only leaves an error in the pane.
    pub async fn remote_control(self: &Arc<Self>, sandbox: &SandboxRef, kind: SessionKind) -> Result<()> {
        let state = self.remote_state_read(sandbox, &kind, true).await?;
        tracing::info!(
            "web UI: Remote Control in '{sandbox}' ({}) reads {}",
            self.session_dir(sandbox, &kind).await.unwrap_or_default(),
            if state.active { "on" } else { "off" },
        );
        if state.active {
            bail!("Remote Control is already on in this session");
        }
        // sbx 0.53 supplies the credentials itself, from the host, when its
        // setting is on: the login inside the sandbox no longer decides. Only
        // an API key still does (Remote Control refuses one whoever holds it).
        let native = self.sbx_for(sandbox).await?.setting_bool(remote::SETTING, remote::SINCE).await?;
        match (native, state.login) {
            (Some(false), _) => bail!("{}", remote::setting_advice()),
            (Some(true), Login::ApiKeyHelper) => bail!("{}", remote::helper_advice(&sandbox.to_string())),
            (Some(true), _) => {}
            (None, login) => remote_login_gate(sandbox, login)?,
        }
        self.watch_remote(sandbox);
        let typed = self.push_text(sandbox, kind, remote::COMMAND).await.map_err(anyhow::Error::msg);
        // The page looks again in seconds, to see it come on: not at the old answer.
        if let Some(slot) = self.remote_probes.lock().unwrap().get(sandbox).cloned() {
            if let Ok(mut held) = slot.try_lock() {
                *held = None;
            }
        }
        typed
    }

    /// Switch a sandbox signed in with the setup token to a claude.ai login:
    /// sbxw stops injecting the token, and `/login` is typed into the session
    /// for the person to finish.
    pub async fn switch_to_login(self: &Arc<Self>, sandbox: &SandboxRef, kind: SessionKind) -> Result<()> {
        if self.remote_state_read(sandbox, &kind, true).await?.login != Login::TokenOnly {
            bail!("Claude in '{sandbox}' is not signed in with a setup token — nothing to switch");
        }
        tracing::info!("web UI: switching '{sandbox}' to a claude.ai login for Remote Control");
        self.store.update(sandbox, |r| r.remote_control = true).context("recording the switch")?;
        if let Err(e) = self.sbx_for(sandbox).await?.policy("allow", Some(&sandbox.name), &remote::LOGIN_HOSTS.join(",")).await {
            tracing::warn!("could not allow the login hosts for '{sandbox}': {e:#}");
        }
        self.push_text(sandbox, kind, remote::LOGIN_COMMAND).await.map_err(anyhow::Error::msg)
    }
}

/// Before sbx 0.53: Remote Control takes only a claude.ai login made
/// inside the sandbox.
fn remote_login_gate(sandbox: &SandboxRef, login: Login) -> Result<()> {
    match login {
        Login::Full => {}
        Login::Missing => bail!("Claude in '{sandbox}' is not logged in to claude.ai — run /login in its pane, then try again"),
        Login::TokenOnly => bail!(
            "Claude in '{sandbox}' is signed in with a setup token (CLAUDE_CODE_OAUTH_TOKEN), which Remote Control refuses — \
             switch it to a claude.ai login first"
        ),
        Login::ApiKeyHelper => bail!("{}", remote::helper_advice(&sandbox.to_string())),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testing::{app_with, sbx_answer};
    use sbxw_core::session::SessionKind;
    use sbxw_core::SandboxRef;
    use sbxw_sbx::runner::Output;

    fn signed_in_with(probe: &'static str) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
        move |a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            Some("exec") if a.iter().any(|x| x == "-e") => Output::ok(probe),
            _ => sbx_answer(a),
        }
    }

    #[tokio::test]
    async fn the_panes_of_a_sandbox_share_one_probe_and_a_press_reads_afresh() {
        let (_d, app, fake) = app_with(signed_in_with(r#"{"present":true,"scopes":["user:profile"],"sessions":[]}"#));
        let name = SandboxRef::parse("myapp").unwrap();
        let probes = |fake: &sbxw_sbx::runner::Fake| fake.log().iter().filter(|c| c.starts_with("exec")).count();
        let looks: Vec<_> = (0..4)
            .map(|_| {
                let (a, n) = (app.clone(), name.clone());
                tokio::spawn(async move { a.remote_state(&n, &SessionKind::Agent).await })
            })
            .collect();
        for l in looks {
            l.await.unwrap().unwrap();
        }
        assert_eq!(probes(&fake), 1, "four panes, one probe: {:?}", fake.log());
        app.remote_state(&name, &SessionKind::Agent).await.unwrap();
        assert_eq!(probes(&fake), 1, "still fresh");
        // The press decides on what is true now. Typing needs a live session,
        // which the fake has none of; the read comes first.
        let _ = app.remote_control(&name, SessionKind::Agent).await;
        assert_eq!(probes(&fake), 2, "{:?}", fake.log());
        app.remote_state(&name, &SessionKind::Agent).await.unwrap();
        assert_eq!(probes(&fake), 3, "after a press the next look is real");
    }

    #[tokio::test]
    async fn a_stopped_sandbox_is_refused_by_the_shared_probe_too() {
        let (_d, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "stopped")]),
            _ => sbx_answer(a),
        });
        let name = SandboxRef::parse("myapp").unwrap();
        for _ in 0..3 {
            let e = app.remote_state(&name, &SessionKind::Agent).await.unwrap_err();
            assert!(format!("{e:#}").contains("not running"), "{e:#}");
        }
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("ls")).count(), 1, "{:?}", fake.log());
    }

    /// sbx 0.53: the credentials are sbx's, on the host, behind its setting.
    /// The login inside the sandbox no longer decides; the setting does.
    #[tokio::test]
    async fn with_sbx_supplying_the_credentials_only_its_setting_decides() {
        let probe = r#"{"present":true,"scopes":["user:inference"],"sessions":[]}"#;
        let setting = |value: &'static str| {
            move |a: &[String]| match a.first().map(String::as_str) {
                Some("settings") if a.last().map(String::as_str) == Some("claude.remoteControl") => Output::ok(value),
                _ => signed_in_with(probe)(a),
            }
        };
        let name = SandboxRef::parse("myapp").unwrap();

        let (_d, app, _fake) = app_with(setting("false\n"));
        let e = app.remote_control(&name, SessionKind::Agent).await.unwrap_err();
        assert!(format!("{e:#}").contains("sbx settings set claude.remoteControl true"), "{e:#}");

        // On: a login Remote Control used to refuse is no reason to stop. What
        // fails here is only the typing, which needs a live session.
        let (_d, app, _fake) = app_with(setting("true\n"));
        let e = app.remote_control(&name, SessionKind::Agent).await.unwrap_err();
        let said = format!("{e:#}");
        assert!(!said.contains("switch") && !said.contains("settings set"), "{said}");
        assert!(!app.store.get(&name).remote_control, "nothing is switched: the sandbox keeps its sign-in");

        // An API key is still refused, whoever holds the rest.
        let (_d, app, _fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("settings") => Output::ok("true\n"),
            _ => signed_in_with(r#"{"present":false,"scopes":[],"helper":true,"sessions":[]}"#)(a),
        });
        let e = app.remote_control(&name, SessionKind::Agent).await.unwrap_err();
        assert!(format!("{e:#}").contains("apiKeyHelper"), "{e:#}");
    }

    #[tokio::test]
    async fn a_token_sandbox_is_switched_for_good() {
        let (_d, app, fake) = app_with(signed_in_with(r#"{"present":true,"scopes":["user:inference"]}"#));
        let name = SandboxRef::parse("myapp").unwrap();
        let e = app.remote_control(&name, SessionKind::Agent).await.unwrap_err();
        assert!(format!("{e:#}").contains("switch"), "{e:#}");

        // Typing /login needs a live session, which the fake has none of; what
        // must already hold by then is the record and the login hosts.
        let _ = app.switch_to_login(&name, SessionKind::Agent).await;
        assert!(app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap()).remote_control);
        assert!(fake.log().iter().any(|c| c.starts_with("policy allow") && c.contains("platform.claude.com")));
    }

    #[tokio::test]
    async fn the_state_is_the_session_of_this_pane() {
        let (_d, app, _fake) = app_with(signed_in_with(
            r#"{"present":true,"scopes":["user:profile"],"sessions":[{"cwd":"/w/myapp","rc":true}]}"#,
        ));
        let name = SandboxRef::parse("myapp").unwrap();
        app.store.update(sbxw_core::SandboxRef::parse("myapp").unwrap(), |r| r.workspace = Some("/w/myapp".into())).unwrap();
        let state = app.remote_state(&name, &SessionKind::Agent).await.unwrap();
        assert!(state.active && state.login == sbxw_core::remote::Login::Full);
        // On already, the button is an indicator: nothing is typed.
        let e = app.remote_control(&name, SessionKind::Agent).await.unwrap_err();
        assert!(format!("{e:#}").contains("already on"), "{e:#}");
        app.store.update(sbxw_core::SandboxRef::parse("myapp").unwrap(), |r| r.workspace = Some("/w/other".into())).unwrap();
        assert!(!app.remote_state(&name, &SessionKind::Agent).await.unwrap().active);
    }

    #[tokio::test]
    async fn only_a_token_login_is_switched() {
        let (_d, app, _fake) = app_with(signed_in_with(r#"{"present":false,"scopes":[]}"#));
        let name = SandboxRef::parse("myapp").unwrap();
        let e = app.switch_to_login(&name, SessionKind::Agent).await.unwrap_err();
        assert!(format!("{e:#}").contains("nothing to switch"));
        assert!(!app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap()).remote_control);
    }
}
