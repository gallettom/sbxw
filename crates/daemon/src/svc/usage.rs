//! Subscription usage: what sandboxes report, and what the daemon asks for
//! through a sandbox, whose proxy adds the account's credentials (a Mac reliably
//! has no host token with the needed scope).

use crate::app::{now_ms, App};
use sbxw_core::usage::{self, Reading, Usage};
use sbxw_core::SandboxName;
use std::time::Duration;

impl App {
    pub fn usage(&self) -> Usage {
        self.usage.lock().unwrap().clone()
    }

    pub fn report_usage(&self, r: Reading) {
        self.usage.lock().unwrap().apply(r, now_ms());
    }

    /// Whether a question for Anthropic's API can be asked through the
    /// sandbox of this `sbx ls` row: its proxy adds the account's credentials
    /// for the agent it runs, so only one whose agent signs in to Anthropic.
    /// A sandbox of another agent, or of one sbxw does not run, is skipped.
    pub(crate) fn asks_anthropic(&self, row: &sbxw_sbx::SandboxInfo) -> bool {
        let rec = SandboxName::parse(&row.name).map(|n| self.store.get(&n)).unwrap_or_default();
        crate::provision::existing_kind(&rec, &row.agent).is_some_and(|k| k.provider() == sbxw_core::accounts::Provider::Anthropic)
    }

    /// One reading through whichever running sandbox answers first.
    async fn fetch_usage(&self) -> Result<(Reading, String), String> {
        let running: Vec<String> = self.sbx.ls().await.into_iter().filter(|s| s.is_running() && self.asks_anthropic(s)).map(|s| s.name).collect();
        if running.is_empty() {
            return Err("no sandbox is running to ask through".into());
        }
        let mut last = String::new();
        for name in running {
            let Ok(sb) = SandboxName::parse(&name) else { continue };
            match self.sbx.curl(&sb, usage::USAGE_URL).await {
                Ok(body) => match usage::from_api(&body) {
                    Ok(r) => return Ok((r, name)),
                    Err(e) => last = format!("{name}: {e}"),
                },
                Err(e) => last = format!("{name}: {e:#}"),
            }
        }
        Err(last)
    }

    /// Every five minutes, backing off (doubling to half an hour) on failure:
    /// the endpoint rate-limits. Logged when what it says changes.
    pub(crate) async fn poll_usage(&self) {
        let mut delay = Duration::from_secs(usage::POLL_SECS);
        let mut last: Option<String> = None;
        loop {
            let report = match self.fetch_usage().await {
                Ok((r, via)) => {
                    delay = Duration::from_secs(usage::POLL_SECS);
                    let show = |p: Option<f64>| p.map_or("—".to_string(), |p| format!("{}%", p.round()));
                    let line = format!("subscription usage: 5h {}, 7d {} (asked from sandbox {via})", show(r.five_hour_pct), show(r.seven_day_pct));
                    self.report_usage(r);
                    line
                }
                Err(why) => {
                    delay = (delay * 2).min(Duration::from_secs(usage::POLL_MAX_SECS));
                    format!("could not read subscription usage: {why} — retrying in {}s", delay.as_secs())
                }
            };
            if last.as_deref() != Some(&report) {
                tracing::info!("{report}");
                last = Some(report);
            }
            tokio::time::sleep(delay).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{agent_sbx, app_with};
    use sbxw_core::agent_kind::AgentKind;
    use sbxw_core::SandboxRef;

    /// Rule (the Codex plan, S1): the usage and model polls ask Anthropic
    /// through a running sandbox, whose proxy adds the credentials of the
    /// agent it runs. A sandbox of another agent, or of one sbxw does not
    /// run, is skipped; Claude Code's are asked as before.
    #[tokio::test]
    async fn the_polls_ask_only_through_a_claude_code_sandbox() {
        let (_d, app, fake) = app_with(agent_sbx(Some("0.55.0"), &[("cx", "codex"), ("theirs", "copilot"), ("made", "claude"), ("cl", "claude")]));
        // Created by sbxw with Codex: its record says so.
        app.store.update(SandboxRef::parse("made").unwrap(), |r| r.agent = AgentKind::Codex).unwrap();
        // The fake answers nothing Anthropic would: each sandbox asked is tried and named.
        let usage = app.fetch_usage().await.unwrap_err();
        let models = app.fetch_models().await.err().unwrap();
        assert!(usage.starts_with("cl:") && models.starts_with("via cl:"), "{usage} / {models}");
        let asked: Vec<String> = fake.log().into_iter().filter(|c| c.starts_with("exec")).collect();
        assert!(!asked.is_empty() && asked.iter().all(|c| c.starts_with("exec cl ")), "{asked:?}");

        // With no Claude Code sandbox running there is nobody to ask through.
        let (_d, app, fake) = app_with(agent_sbx(Some("0.55.0"), &[("cx", "codex"), ("theirs", "copilot")]));
        assert_eq!(app.fetch_usage().await.unwrap_err(), "no sandbox is running to ask through");
        assert_eq!(app.fetch_models().await.err().as_deref(), Some("no sandbox is running to ask through"));
        assert!(fake.log().iter().all(|c| !c.starts_with("exec")), "{:?}", fake.log());
    }
}
