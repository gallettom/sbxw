//! Subscription usage: what sandboxes report, and what the daemon asks for
//! through a sandbox, whose proxy adds the account's credentials (a Mac reliably
//! has no host token with the needed scope).

use crate::app::{now_ms, App};
use sbxw_core::agent_kind::AgentKind;
use sbxw_core::codex_usage;
use sbxw_core::usage::{self, Reading, Usage};
use sbxw_core::{SandboxName, SandboxRef};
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

    /// The answer of `GET /api/usage`: Claude Code's reading as it always
    /// was, and `codex`: Codex's limits, `null` when no sandbox the daemon
    /// knows runs Codex.
    pub fn usage_answer(&self) -> serde_json::Value {
        let mut answer = serde_json::json!(self.usage());
        answer["codex"] = match self.knows_codex() {
            true => self.codex.lock().unwrap().answer(),
            false => serde_json::Value::Null,
        };
        answer
    }

    /// Whether a sandbox the daemon knows, on any host, runs Codex: one it
    /// has a record of, or one a listing named. Asks sbx nothing.
    fn knows_codex(&self) -> bool {
        let mut names = self.store.names();
        names.extend(self.sbx_agents.lock().unwrap().keys().cloned());
        names.iter().any(|sb| self.kind_of(sb) == Some(AgentKind::Codex))
    }

    /// Whether the row of a sandbox named `name`, whose agent sbx names
    /// `sbx_agent`, is a Codex sandbox's. Never Jarvis's, the ticket sync's
    /// or a scratch one.
    fn is_codex_row(&self, name: &str, sbx_agent: &str) -> Option<SandboxRef> {
        let sb = SandboxRef::parse(name).ok()?;
        let daemons = crate::svc::jarvis_sandbox::is_jarvis_name(&sb) || crate::svc::tracker_sandbox::is_sync_name(&sb) || self.scratches.lock().unwrap().contains(&sb);
        (!daemons && crate::provision::existing_kind(&self.store.get(&sb), sbx_agent) == Some(AgentKind::Codex)).then_some(sb)
    }

    /// The person's price table, read from `prices.toml` each time. No
    /// file: no price. A file that does not parse gives no price either,
    /// and one line in the log naming the file, never its content.
    pub fn codex_prices(&self) -> codex_usage::Prices {
        let path = self.store.paths.prices();
        let read = match std::fs::read_to_string(&path) {
            Ok(text) => codex_usage::Prices::parse(&text).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Default::default()),
            Err(_) => None,
        };
        let was = std::mem::replace(&mut self.codex.lock().unwrap().prices_unreadable, read.is_none());
        if read.is_none() && !was {
            tracing::warn!("{} cannot be read as a price table: no Codex cost is estimated", path.display());
        }
        read.unwrap_or_default()
    }

    /// What each Codex sandbox's row gains: its tokens as last read and the
    /// estimate from the person's prices. Another agent's row is untouched,
    /// and the price table is not read when no row is Codex's.
    pub(crate) fn codex_rows(&self, items: &mut [crate::svc::sandboxes::SandboxItem]) {
        let mut prices: Option<codex_usage::Prices> = None;
        for item in items {
            if self.is_codex_row(&item.name, &item.agent).is_none() {
                continue;
            }
            let prices = prices.get_or_insert_with(|| self.codex_prices());
            // The figure of a Codex row is sbxw's estimate, under the same key.
            item.cost_usd = None;
            item.codex = Some(codex_usage::row(self.codex.lock().unwrap().conversations(&item.name), prices));
        }
    }

    /// One read of every running Codex sandbox, on this machine and on each
    /// remote host that answers: the command of `codex_usage::read_script`,
    /// read-only, through `sbx exec`. A sandbox that fails or is slow keeps
    /// what it had; a stopped one is not asked. How many answered.
    pub(crate) async fn read_codex_usage(&self) -> usize {
        let local = self.sbx.ls().await.into_iter().filter(|s| s.is_running()).map(|s| (s.name, s.agent));
        let remote = self.remote_sandboxes().await.into_iter().filter(|i| {
            let row = sbxw_sbx::SandboxInfo { name: i.name.clone(), agent: i.agent.clone(), status: i.status.clone(), created_at: None, detached: false, working_dir: None };
            i.unreachable_since.is_none() && row.is_running()
        });
        let asked: Vec<SandboxRef> = local
            .chain(remote.map(|i| (i.name, i.agent)))
            .filter_map(|(name, agent)| {
                let sb = self.is_codex_row(&name, &agent)?;
                // Known as Codex's from here on, as after a listing: the
                // usage answer has its `codex` object before any screen lists.
                self.sbx_agents.lock().unwrap().insert(sb.clone(), agent);
                Some(sb)
            })
            .collect();
        let script = codex_usage::read_script();
        let mut answered = 0;
        for sb in asked {
            let Ok(sbx) = self.sbx_for(&sb).await else { continue };
            let out = match tokio::time::timeout(CODEX_READ_WAIT, sbx.exec(&sb.name, &["sh", "-c", &script], None)).await {
                Ok(Ok(out)) if out.success() => out,
                _ => continue,
            };
            let read = codex_usage::parse_read(&out.stdout_str());
            tracing::debug!("codex usage: {} conversations read in sandbox {sb}", read.conversations.len());
            self.codex.lock().unwrap().apply(&sb.to_string(), read);
            answered += 1;
        }
        answered
    }

    /// Every five minutes, the cadence of Claude Code's poll and never
    /// faster. Logged when the count changes: a count and nothing read.
    pub(crate) async fn poll_codex_usage(&self) {
        let mut last = 0;
        loop {
            let answered = self.read_codex_usage().await;
            if answered != last {
                tracing::info!("codex usage: read in {answered} sandboxes");
                last = answered;
            }
            tokio::time::sleep(Duration::from_secs(usage::POLL_SECS)).await;
        }
    }
}

/// How long one sandbox's read may take.
const CODEX_READ_WAIT: Duration = Duration::from_secs(20);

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

    /// Rule (the Codex usage plan): Codex's limits and tokens are read from
    /// its own files, in each running Codex sandbox and no other, by one
    /// read-only command; the limits are the account's (the newest line
    /// wins) and go beside Claude Code's in the usage answer, whose own keys
    /// do not change; a Codex row gains its tokens and an estimate from the
    /// person's prices, and a Claude Code row gains nothing.
    #[tokio::test]
    async fn codex_s_usage_is_read_from_its_running_sandboxes_only() {
        use sbxw_sbx::runner::Output;
        use serde_json::{json, Value};
        use std::sync::{Arc, Mutex};
        let line = |at: i64, pct: f64| {
            format!(
                r#"{{"timestamp":{at},"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":1000000,"cached_input_tokens":400000,"output_tokens":100000,"reasoning_output_tokens":60000}}}},"rate_limits":{{"primary":{{"used_percent":{pct},"window_minutes":10080,"resets_at":1797960497}},"secondary":null}}}}}}"#
            )
        };

        // No Codex sandbox: `codex` is null, the rest is Claude Code's answer as it was, nobody is asked.
        let (_d, app, fake) = app_with(agent_sbx(Some("0.55.0"), &[("cl", "claude"), ("theirs", "copilot")]));
        app.sandboxes().await;
        let mut answer = app.usage_answer();
        assert_eq!(answer.as_object_mut().unwrap().remove("codex"), Some(Value::Null));
        assert_eq!(answer, json!(app.usage()));
        assert_eq!(app.read_codex_usage().await, 0);
        assert!(fake.log().iter().all(|c| !c.starts_with("exec")), "{:?}", fake.log());

        // (stopped sandboxes, whether a read fails)
        let state = Arc::new(Mutex::new((Vec::<&str>::new(), false)));
        let outputs = [("cx", format!("==\nm example-model\n{}\n==\nm example-other\n{}\n", line(200, 15.0), line(100, 99.0))), ("cy", format!("==\n{}\n", line(300, 30.0)))];
        let (_d, app, fake) = app_with({
            let state = state.clone();
            move |a: &[String]| match a.first().map(String::as_str) {
                Some("ls") => {
                    let stopped = state.lock().unwrap().0.clone();
                    let rows: Vec<_> = [("cl", "claude"), ("cx", "codex"), ("cy", "codex"), ("theirs", "copilot")]
                        .iter()
                        .map(|(n, agent)| json!({ "name": n, "agent": agent, "status": if stopped.contains(n) { "stopped" } else { "running" } }))
                        .collect();
                    Output::ok(&Value::Array(rows).to_string())
                }
                Some("exec") if a.iter().any(|x| x == "sh") => match state.lock().unwrap().1 {
                    true => Output::fail(1, "no such file"),
                    false => Output::ok(outputs.iter().find(|(n, _)| *n == a[1]).map_or("", |(_, o)| o.as_str())),
                },
                _ => crate::testing::sbx_answer(a),
            }
        });
        let rows = || async {
            let items = app.sandboxes().await;
            move |n: &str| serde_json::to_value(items.iter().find(|i| i.name == n).unwrap()).unwrap()
        };
        let row = rows().await;
        let claude_row = row("cl").to_string();
        // Known, not read yet: no window, and a row that says so.
        assert_eq!(app.usage_answer()["codex"], json!({ "windows": [], "read_at": null }));
        assert_eq!(row("cx")["tokens"], Value::Null);
        assert!(row("cx").as_object().unwrap().contains_key("cost_usd") && row("cx")["cost_usd"].is_null());
        assert_eq!((&row("cx")["cost_by"], &row("cx")["unpriced"]), (&json!("sbxw"), &json!([])));

        // The read: the two Codex sandboxes, one command each, nobody else.
        assert_eq!(app.read_codex_usage().await, 2);
        let script = sbxw_core::codex_usage::read_script();
        let execs = || fake.log().into_iter().filter(|c| c.starts_with("exec")).collect::<Vec<_>>();
        assert_eq!(execs(), [format!("exec cx -- sh -c {script}"), format!("exec cy -- sh -c {script}")]);
        // The account's limits: the newest line, whichever sandbox it came from.
        let codex = json!({ "windows": [{ "minutes": 10080, "label": "Weekly", "pct": 30.0, "resets_at": 1797960497 }], "read_at": 300 });
        assert_eq!(app.usage_answer()["codex"], codex);

        // No price: the tokens, no cost, the models named.
        let tokens = json!({ "input": 2000000, "cached_input": 800000, "output": 200000, "reasoning_output": 120000 });
        let row = rows().await;
        assert_eq!((&row("cx")["tokens"], &row("cx")["cost_usd"], &row("cx")["unpriced"]), (&tokens, &Value::Null, &json!(["example-model", "example-other"])));
        assert_eq!((&row("cy")["tokens"]["input"], &row("cy")["unpriced"]), (&json!(1000000), &json!(["unknown"])), "no model word found");
        // One of the two models priced: the exact figure, the other named.
        let prices = app.store.paths.prices();
        std::fs::create_dir_all(prices.parent().unwrap()).unwrap();
        std::fs::write(&prices, "[models.\"example-model\"]\ninput = 2.0\ncached_input = 0.5\noutput = 8.0\n").unwrap();
        let row = rows().await;
        assert_eq!((&row("cx")["cost_usd"], &row("cx")["unpriced"], &row("cx")["cost_by"]), (&json!(2.2), &json!(["example-other"]), &json!("sbxw")));
        assert_eq!(row("cy")["cost_usd"], Value::Null);
        // A default prices the rest, the unknown model too.
        std::fs::write(&prices, "[default]\ninput = 8.0\noutput = 8.0\n[models.\"example-model\"]\ninput = 2.0\ncached_input = 0.5\noutput = 8.0\n").unwrap();
        let row = rows().await;
        assert_eq!((&row("cx")["cost_usd"], &row("cx")["unpriced"]), (&json!(11.0), &json!([])));
        assert_eq!((&row("cy")["cost_usd"], &row("cy")["unpriced"]), (&json!(8.8), &json!([])));
        // A table that does not parse prices nothing.
        std::fs::write(&prices, "[models.\"example-model\"]\ninput = \"cheap\"\n").unwrap();
        let row = rows().await;
        assert_eq!((&row("cx")["cost_usd"], &row("cx")["tokens"]), (&Value::Null, &tokens));

        // A Claude Code row is what it was, and no row of another agent gains a key.
        assert_eq!(row("cl").to_string(), claude_row);
        for n in ["cl", "theirs"] {
            assert!(["tokens", "cost_usd", "cost_by", "unpriced"].iter().all(|k| !row(n).as_object().unwrap().contains_key(*k)), "{n}");
        }

        // A stopped sandbox is not asked and a failing read says nothing: both keep their figures.
        *state.lock().unwrap() = (vec!["cx"], true);
        assert_eq!(app.read_codex_usage().await, 0);
        assert_eq!(execs().len(), 3, "{:?}", execs());
        assert!(execs()[2].starts_with("exec cy "));
        let row = rows().await;
        assert_eq!((&row("cx")["tokens"], &row("cy")["tokens"]["input"]), (&tokens, &json!(1000000)));
        assert_eq!(app.usage_answer()["codex"], codex);
    }
}
