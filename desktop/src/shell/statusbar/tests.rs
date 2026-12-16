use super::*;

fn job(name: &str, state: BarState, step: Option<&str>, frac: f32, since: Instant) -> BarJob {
    BarJob { sandbox: name.into(), step: step.map(str::to_string), frac, state, since }
}

#[test]
fn several_bring_ups_show_the_latest_and_a_count() {
    let t = Instant::now();
    let one = vec![job("better-api", BarState::Running, Some("Pulling image 63%"), 0.4, t)];
    assert_eq!(more(&one), None);
    let three = vec![
        job("web", BarState::Running, Some("Start it"), 0.5, t),
        job("better-api", BarState::Running, None, 0.1, t),
        job("old", BarState::Failed("boom".into()), Some("Install kits failed"), 0.75, t),
    ];
    assert_eq!(more(&three), Some(("+2".into(), "red-text")), "a failure behind the count turns it red");
    let asking = vec![three[0].clone(), job("x", BarState::Asking, None, 0.0, t)];
    assert_eq!(more(&asking), Some(("+1".into(), "amber")));
    assert_eq!(job_words(&job("w", BarState::Created, None, 1.0, t)), "created");
    assert_eq!(job_words(&three[1]), "Starting", "before the plan");
}

#[test]
fn the_bar_drops_its_parts_in_order_and_never_wraps() {
    let t = Instant::now();
    let jobs = vec![job("better-api", BarState::Running, Some("Pulling image 63%"), 0.4, t), job("web", BarState::Running, None, 0.0, t)];
    let cpu = numbers::cpu(Some(&serde_json::json!({ "daemon_cpu_pct": 0.8, "sandboxes": [{ "name": "a", "cpu_pct": 1141.5 }], "total_cpu_pct": 1142.3 })), None, Some(2.0));
    let cost = numbers::Cost { total: Some(1240.5), sandboxes: vec![], unknown: 0, estimated: false, unpriced: 0 };
    let all = Fit { versions: true, step: true, cpu_word: true, help_word: true };
    assert_eq!(fit(1284.0, 0.0, &jobs, &cpu, &cost), all);
    assert_eq!(fit(720.0, 0.0, &jobs, &cpu, &cost), all);
    assert_eq!(fit(1284.0, 0.0, &[], &cpu, &cost), all, "nothing in progress");
    // Shrink: the step goes first, then the CPU word, then the Help word.
    let mut last = all;
    let mut order = vec![];
    for w in (60..720).rev() {
        let f = fit(w as f32, 0.0, &jobs, &cpu, &cost);
        if f != last {
            order.push(f);
            last = f;
        }
    }
    assert_eq!(
        order,
        [
            Fit { versions: false, step: false, cpu_word: true, help_word: true },
            Fit { versions: false, step: false, cpu_word: false, help_word: true },
            Fit { versions: false, step: false, cpu_word: false, help_word: false },
        ]
    );
}

fn sb(name: &str, cost: Option<f64>) -> crate::client::Sandbox {
    let mut s = crate::client::Sandbox::new(name, "claude", "running");
    if let Some(c) = cost {
        s.extra.insert("cost_usd".into(), serde_json::json!(c));
    }
    s
}

#[test]
fn cpu_sums_what_reports_and_says_when_partial_or_unknown() {
    use numbers::*;
    let full = serde_json::json!({ "daemon_cpu_pct": 0.8, "sandboxes": [{ "name": "myapp", "cpu_pct": 143.5, "mem_bytes": 2147483648u64, "mem_total_bytes": 8589934592u64 }], "total_cpu_pct": 144.3, "sandboxes_counted": 1, "sandboxes_unknown": 0, "ts": 1 });
    let c = cpu(Some(&full), None, Some(3.0));
    assert_eq!((c.total, c.partial), (Some(147.3), false), "the app's share on top");
    assert_eq!(cpu_text(&c, true), "CPU 147%");
    assert_eq!(cpu_text(&c, false), "147%");
    assert_eq!(c.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["myapp", "this app", "sbxw daemon"], "sorted by CPU");
    assert_eq!(mem_text(&c.rows[0]), "2.0 GB / 8.0 GB");

    let partial = serde_json::json!({ "daemon_cpu_pct": 0.8, "sandboxes": [{ "name": "myapp", "cpu_pct": 143.5 }, { "name": "cx", "cpu_pct": null, "mem_bytes": null }], "total_cpu_pct": 144.3, "sandboxes_counted": 1, "sandboxes_unknown": 1 });
    let c = cpu(Some(&partial), None, None);
    assert_eq!((c.total, c.partial, c.counted, c.sandboxes), (Some(144.3), true, 1, 2));
    assert_eq!(cpu_text(&c, true), "CPU 144%+");
    assert!(cpu_help(&c).contains("1 of 2 sandboxes report; the others have no recent report"), "{}", cpu_help(&c));
    assert_eq!(c.rows.last().unwrap().cpu, None, "unknown last, never 0");

    let none = serde_json::json!({ "daemon_cpu_pct": null, "sandboxes": [{ "name": "cx", "cpu_pct": null }], "total_cpu_pct": null, "sandboxes_counted": 0, "sandboxes_unknown": 1 });
    let c = cpu(Some(&none), None, Some(2.0));
    assert_eq!(cpu_text(&c, true), "CPU –", "the app alone is not a total");
    let c = cpu(None, Some("the daemon answered 404"), Some(2.0));
    assert_eq!(cpu_text(&c, true), "CPU –");
    assert!(cpu_help(&c).contains("404"));
    assert_eq!(pct(0.8), "0.8%");
    assert!(hot(Some(720.0), 8) && !hot(Some(700.0), 8));
}

#[test]
fn cost_sums_the_sandboxes_and_lists_sessions_and_what_ended() {
    use numbers::*;
    let sessions = serde_json::json!([
        { "sandbox": "web", "state": "idle", "cost_usd": 1.2, "model": "claude-opus-5-5" },
        { "sandbox": "web", "state": "working", "thread": "payments", "cost_usd": 0.4, "model_name": "Sonnet 5.5" },
        { "sandbox": "web", "state": "working", "thread": "docs" },
        { "sandbox": "web", "state": "exited", "thread": "old", "cost_usd": 9.0 },
        { "sandbox": "api", "state": "idle" },
    ]);
    let c = cost(&[sb("web", Some(2.0)), sb("api", None), sb("quiet", None), sb("chat", Some(10.4))], Some(&sessions));
    assert_eq!(c.total.map(|t| (t * 100.0).round()), Some(1240.0), "the sandboxes' figures, sessions not added again");
    assert_eq!(cost_text(&c), "$12.40");
    assert_eq!(c.sandboxes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["chat", "web", "api"], "quiet has neither cost nor session");
    let web = &c.sandboxes[1];
    assert_eq!(web.sessions.iter().map(|s| (s.name.as_str(), s.model.as_deref(), s.cost)).collect::<Vec<_>>(), [("main", Some("opus 5.5"), Some(1.2)), ("docs", None, None), ("payments", Some("sonnet 5.5"), Some(0.4))]);
    assert_eq!(web.ended.map(|e| (e * 100.0).round()), Some(40.0), "2.00 - 1.60 listed: ended sessions");
    assert_eq!(c.unknown, 2, "docs and api's main have none");
    assert!(cost_help(&c).contains("2 sessions have not reported"));
    let none = cost(&[sb("a", None)], None);
    assert_eq!((cost_text(&none), none.sandboxes.len()), ("$–".to_string(), 0));
    assert_eq!(usd(1240.5), "$1240");
    assert_eq!(short_model(None, Some("claude-sonnet-5-5-20261001")).as_deref(), Some("sonnet 5.5"));
    // Claude Code alone: nothing of Codex in the entry, its help or its lines.
    assert!(!c.estimated && c.unpriced == 0 && c.sandboxes.iter().all(|s| s.est.is_none()), "Claude Code alone");
    assert!(cost_help(&c).starts_with("What these sessions cost, as Claude Code estimates it (not an invoice)."), "Claude Code alone: {}", cost_help(&c));
    assert_eq!(c.sandboxes.iter().map(figure).collect::<Vec<_>>(), ["$10.40", "$2.00", "–"], "Claude Code alone: no mark on a figure");

    // A Codex sandbox (`cost_by: "sbxw"`), as GET /api/sandboxes gives it.
    let codex = |name: &str, tokens: J, cost: J, unpriced: J| {
        let mut s = crate::client::Sandbox::new(name, "codex", "running");
        for (k, v) in [("tokens", tokens), ("cost_usd", cost), ("cost_by", serde_json::json!("sbxw")), ("unpriced", unpriced)] {
            s.extra.insert(k.into(), v);
        }
        s
    };
    use serde_json::{json, Value as J};
    let tokens = json!({ "input": 13_912, "cached_input": 9_000, "output": 14, "reasoning_output": 0 });
    // Its sessions report no cost of their own: never a line, never "unknown".
    let live = json!([{ "sandbox": "cx", "state": "working" }, { "sandbox": "idle-cx", "state": "idle" }]);

    // Tokens and no price: a line, out of the sum.
    let un = cost(&[codex("cx", tokens.clone(), J::Null, json!(["gpt-5.2-codex"]))], Some(&live));
    assert_eq!((un.total, un.estimated, un.unpriced, un.unknown), (None, false, 1, 0), "unpriced: out of the sum");
    let line = &un.sandboxes[0];
    assert_eq!((line.name.as_str(), figure(line).as_str(), line.sessions.len(), line.ended), ("cx", "no price set", 0, None), "unpriced");
    let est = line.est.as_ref().unwrap();
    assert_eq!((tokens_text(est.tokens.as_ref().unwrap()).as_str(), unpriced_text(&est.unpriced).as_deref()), ("13.9k in, 14 out", Some("no price for gpt-5.2-codex")), "unpriced");
    assert_eq!(cost_text(&un), "$–", "unpriced: no figure in the bar");
    assert!(cost_help(&un).contains("as Claude Code estimates it") && cost_help(&un).contains("1 Codex sandbox has tokens and no price set (prices: ~/.sbxw/prices.toml): it is left out of the total."), "unpriced: {}", cost_help(&un));

    // Priced: the estimate is the total, and the help says whose it is.
    let pr = cost(&[codex("cx", tokens.clone(), json!(0.04), json!([]))], Some(&live));
    assert_eq!((cost_text(&pr).as_str(), pr.estimated, pr.unpriced, pr.unknown), ("$0.04", true, 0, 0), "priced");
    assert_eq!((figure(&pr.sandboxes[0]).as_str(), unpriced_text(&pr.sandboxes[0].est.as_ref().unwrap().unpriced)), ("$0.04 est.", None), "priced");
    assert!(cost_help(&pr).contains("Codex's as sbxw estimates them from the tokens Codex reports") && !cost_help(&pr).contains("as Claude Code estimates it (not an invoice)"), "priced: {}", cost_help(&pr));

    // Mixed with Claude Code rows: the exact total, each line's own figure;
    // a Codex sandbox with nothing read yet is not a line.
    let mixed = cost(
        &[sb("web", Some(2.0)), codex("cx", tokens.clone(), json!(0.04), json!([])), codex("cx-new", tokens.clone(), J::Null, json!(["o-new", "o-mini"])), codex("idle-cx", J::Null, J::Null, J::Null), sb("chat", Some(10.4))],
        Some(&sessions),
    );
    assert_eq!(cost_text(&mixed), "$12.44", "mixed: 10.40 + 2.00 + 0.04, the unpriced one left out");
    assert_eq!(mixed.total.map(|t| (t * 100.0).round()), Some(1244.0), "mixed");
    assert_eq!(mixed.sandboxes.iter().map(|s| (s.name.as_str(), figure(s))).collect::<Vec<_>>(), [("chat", "$10.40".to_string()), ("web", "$2.00".into()), ("cx", "$0.04 est.".into()), ("cx-new", "no price set".into())], "mixed: idle-cx is not a line");
    assert_eq!((mixed.estimated, mixed.unpriced, mixed.unknown), (true, 1, 1), "mixed: web's docs thread is the one session with no cost");
    assert_eq!(unpriced_text(&mixed.sandboxes[3].est.as_ref().unwrap().unpriced).as_deref(), Some("no price for o-new, o-mini"));

    // The daemon's model names are text: markup, an icon's name, a line
    // break stay characters of one line; a name that is not text is dropped.
    let hostile = cost(&[codex("cx", tokens, J::Null, json!(["<b>mark-openai</b>", "a\nb\u{1b}[31m", 7, "  "]))], None);
    assert_eq!(unpriced_text(&hostile.sandboxes[0].est.as_ref().unwrap().unpriced).as_deref(), Some("no price for <b>mark-openai</b>, a b [31m"), "hostile model names");
    // A count the daemon gives as null is not reported, never 0; "unknown" is a name like another.
    let part = cost(&[codex("cx", json!({ "input": null, "cached_input": null, "output": 14, "reasoning_output": null }), J::Null, json!(["unknown"])), codex("cy", json!({ "input": null, "output": null }), J::Null, json!([]))], None);
    let texts: Vec<String> = part.sandboxes.iter().map(|s| tokens_text(s.est.as_ref().unwrap().tokens.as_ref().unwrap())).collect();
    assert_eq!(texts, ["14 out", "tokens not reported"], "null counts");
    assert_eq!(unpriced_text(&part.sandboxes[0].est.as_ref().unwrap().unpriced).as_deref(), Some("no price for unknown"));
    // Tokens that are not an object, a negative figure: nothing read.
    assert!(cost(&[codex("cx", json!("many"), json!(-1), J::Null)], None).sandboxes.is_empty(), "tokens that are not an object");
    assert_eq!([0.0, 14.0, 999.0, 1000.0, 13_912.0, 14_000.0, 999_949.0, 999_950.0, 1_250_000.0].map(compact), ["0", "14", "999", "1k", "13.9k", "14k", "999.9k", "1M", "1.2M"]);
}

/// The fit is the one laid out: at every width the window allows, the
/// right entries are as wide as measured, side by side inside the bar, and
/// the bring-up's entry ends before them.
#[test]
fn the_status_bar_fit_measures_what_is_drawn() {
    use crate::shell::{view, Args};
    // Under 720 (the window's least width): what the app's zoom gives (720 at 200% is 360).
    for w in [360.0, 420.0, 480.0, 560.0, 720.0, 1284.0, 1800.0] {
        let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/statusbar-many.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
        let mut rt = rune::Runtime::new(a, view, (w, 480.0), rune::Env::new(true, 1.0));
        for _ in 0..60 {
            rt.update(|s, _| {
                let now = Instant::now();
                s.statusbar_poll(now);
            });
            rt.frame(0.016);
        }
        let (bar_r, _) = rt.presented("status-bar").unwrap();

        assert!((bar_r[3] - H).abs() < 0.5 && (bar_r[0] + bar_r[2] - w).abs() < 0.5, "{w}: {bar_r:?}");
        let (cpu, cost) = (rt.state.status.cpu.clone().unwrap(), rt.state.status.cost.clone().unwrap());
        let f = rt.state.statusbar_fit(&cpu, &cost);
        let mut x = None;
        for (key, t) in [("status-cpu", numbers::cpu_text(&cpu, f.cpu_word)), ("status-cost", numbers::cost_text(&cost)), ("status-help", if f.help_word { "Help".into() } else { String::new() })] {
            let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{w}: {key}"));
            assert!((r[2] - item_w(&t)).abs() < 1.0, "{w}: {key} drawn {} wide, measured {}", r[2], item_w(&t));
            assert!(r[0] + r[2] <= bar_r[0] + bar_r[2] + 0.5, "{w}: {key} past the bar");
            if let Some(px) = x {
                assert!(r[0] >= px - 0.5, "{w}: {key} overlaps the entry before it");
            }
            x = Some(r[0] + r[2]);
        }
        let (right, _) = rt.presented("status-right").unwrap();
        let (jobs, _) = rt.presented("status-jobs").expect("a bring-up in the fixture");
        assert!(jobs[0] + jobs[2] <= right[0] + 0.5, "{w}: the bring-up runs under the numbers");
        assert_eq!(rt.presented("status-jobs-step").is_some(), f.step, "{w}");
        eprintln!("status bar at {w}: {f:?}");
    }

    // The cost popover with Codex sandboxes (usage-codex: one priced by
    // sbxw, one with tokens and no price): each is one line inside the
    // popover, its tokens and its figure whole; the total holds the estimate.
    let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/usage-codex.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
    let mut rt = rune::Runtime::new(a, view, (1440.0, 816.0), rune::Env::new(true, 1.0));
    for _ in 0..12 {
        rt.update(|s, _| {
            s.statusbar_poll(Instant::now());
        });
        rt.frame(0.016);
    }
    let cost = rt.state.status.cost.clone().unwrap();
    assert_eq!((numbers::cost_text(&cost).as_str(), cost.estimated, cost.unpriced), ("$9.93", true, 1), "the fixture's total: Claude Code's 9.89 and Codex's 0.04");
    assert_eq!(rt.presented("status-cost").map(|(r, _)| (r[2] - item_w("$9.93")).abs() < 1.0), Some(true));
    rt.update(|s, _| s.statusbar_toggle(Pop::Cost));
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let (pop, _) = rt.presented("status-cost-pop").expect("the cost popover");
    let texts = |rt: &rune::Runtime<App>, key: &str| -> Vec<String> {
        let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key}"));
        assert!(r[0] >= pop[0] - 0.5 && r[0] + r[2] <= pop[0] + pop[2] + 0.5, "{key} {r:?} inside the popover {pop:?}");
        let mut t: Vec<([f32; 4], String)> = rt.elements().into_iter().filter(|e| !e.exiting && e.visible[1] >= r[1] - 0.5 && e.visible[1] + e.visible[3] <= r[1] + r[3] + 0.5 && e.visible[0] >= r[0] - 0.5 && e.visible[0] + e.visible[2] <= r[0] + r[2] + 0.5).filter_map(|e| e.text.map(|t| (e.visible, t))).filter(|(_, t)| !t.is_empty()).collect();
        t.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        t.into_iter().map(|(_, t)| t).collect()
    };
    let at = |name: &str| cost.sandboxes.iter().position(|s| s.name == name).unwrap_or_else(|| panic!("{name} is a line"));
    assert_eq!(texts(&rt, &format!("status-cost-sb-{}", at("codex-notes"))), ["codex-notes", "13.9k in, 14 out", "$0.04 est."], "priced by sbxw");
    assert_eq!(texts(&rt, &format!("status-cost-sb-{}", at("codex-spike"))), ["codex-spike", "2.1M in, 48.2k out", "no price set"], "tokens and no price");
    assert_eq!(texts(&rt, &format!("status-cost-sb-{}-unpriced", at("codex-spike"))), ["no price for gpt-5.2-codex"], "the unpriced models, as text");
    assert!(rt.presented(&format!("status-cost-sb-{}-0", at("codex-notes"))).is_none(), "no session line under a Codex sandbox");
    assert_eq!(texts(&rt, &format!("status-cost-sb-{}", at("better-checkout")))[1..], ["$4.12".to_string()], "a Claude Code line is as before");
    let all: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for want in ["Total $9.93", "Claude Code's estimate for its sessions; a figure marked \"est.\" is sbxw's estimate from the tokens Codex reports. Not an invoice.", "1 Codex sandbox has tokens and no price set (prices: ~/.sbxw/prices.toml): it is left out of the total."] {
        assert!(all.iter().any(|t| t == want), "the popover says: {want}");
    }
}

/// The theme's switch: a press goes to the next theme at once and is
/// kept; its menu lists every theme by name; the screens get their data
/// again; an older state file's "light" falls back to Dark.
#[test]
fn the_theme_switch_switches_at_once_and_is_kept() {
    use crate::shell::{view, Args};
    use crate::theme::{self, Mode};
    let app = || App::new(Args { fixture: Some(format!("{}/fixtures/shell/design-2.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
    let mut rt = rune::Runtime::new(app(), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    for _ in 0..6 {
        rt.frame(0.016);
    }
    assert_eq!(rt.state.theme_choice, Mode::Dark, "a new install: Dark");
    assert_eq!(theme::mode(), Mode::Dark);
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        rt.frame(0.016);
    };
    tap(&mut rt, "status-theme");
    assert_eq!(theme::mode(), Mode::Graphite, "one press");
    assert_eq!(rt.state.theme_choice, Mode::Graphite);
    assert_eq!(rt.state.store.get("theme"), "graphite", "kept in the state file");
    assert_eq!(rt.state.screen_data()["app"]["theme"], "graphite", "the screens' data says so");
    // The menu: every theme by name.
    tap(&mut rt, "status-theme-more");
    for m in Mode::ALL {
        assert!(rt.find(&format!("status-theme-{}", m.name())).is_some(), "{m:?} listed");
    }
    tap(&mut rt, "status-theme-dark");
    assert_eq!(theme::mode(), Mode::Dark);
    assert!(rt.find("status-theme-pop").is_none(), "the menu closed");
    // A state file from the light-theme days: Dark.
    let mut a = app();
    a.store.set("theme", serde_json::json!("light"));
    assert_eq!(a.store.get("theme").as_str().and_then(Mode::parse), None);
}

/// After a theme switch, a screen that read a theme colour shows the new
/// one though no data it read changed: its colour props (`color = "text"`)
/// and `theme.color` reads are resolved when it renders, so a switch must
/// render every screen again. Fails if renders are skipped on a switch.
#[test]
fn a_theme_switch_renders_the_screens_again() {
    use crate::shell::{view, Args};
    use crate::theme::{self, Mode};
    let dir = std::env::temp_dir().join(format!("sbxw-theme-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let probe = dir.join("probe.luau");
    // Reads no data at all: only the theme.
    std::fs::write(&probe, r#"return { render = function() return column{ key = "probe", fill = "surface", text{ theme.color.bg, key = "probe-bg", color = "text" } } end }"#).unwrap();
    let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/design-2.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
    let mut rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::load_screen(&mut rt, "sandboxes", &probe);
    for _ in 0..4 {
        rt.frame(0.016);
    }
    let read = |rt: &rune::Runtime<App>| {
        let sc = rt.state.screens.iter().find(|x| x.name == "sandboxes").unwrap();
        let n = sc.last_good.as_ref().expect("the probe rendered");
        let t = &n.children[0];
        (t.text.clone(), t.style.color, n.style.fill)
    };
    let dark = read(&rt);
    assert_eq!(dark.0, format!("#{:06x}", theme::color_in(Mode::Dark, "bg").unwrap()));
    rt.update(|s, _| s.set_theme(Mode::Graphite));
    for _ in 0..4 {
        rt.frame(0.016);
    }
    let graphite = read(&rt);
    assert_eq!(graphite.0, format!("#{:06x}", theme::color_in(Mode::Graphite, "bg").unwrap()), "theme.color read again");
    assert_eq!(graphite.1, theme::color_in(Mode::Graphite, "text"), "a colour prop resolved again");
    assert_eq!(graphite.2, theme::color_in(Mode::Graphite, "surface"));
    std::fs::remove_dir_all(&dir).ok();
}

/// The "New sandboxes" panel is gone: a press on the bar's bring-up lists
/// them in a popover above it, inside the window at 1284 x 816 and 720 x
/// 480, bounded, with the failure's reason and its Dismiss; Escape and a
/// press outside close it; the old `open_panel create-jobs` opens the same
/// popover and docks nothing.
#[test]
fn the_bring_ups_popover_replaces_the_panel() {
    use crate::shell::{view, Args};
    assert!(crate::feat::screen("create-jobs").is_none(), "no jobs panel screen");
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/statusbar-many.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
        let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..8 {
                rt.update(|s, _| {
                    s.statusbar_poll(Instant::now());
                });
                rt.frame(0.016);
            }
        };
        settle(&mut rt);
        assert!(rt.state.feats.panel.is_none() && rt.state.feats.panels.is_empty(), "{w}: a bring-up opens no panel");
        assert!(rt.find("status-jobs-pop").is_none(), "{w}: closed until pressed");
        let tap = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        };
        tap(&mut rt, "status-jobs");
        settle(&mut rt);
        let (p, _) = rt.presented("status-jobs-pop").unwrap_or_else(|| panic!("{w}: the popover opens"));
        assert!(p[0] >= -0.5 && p[1] >= -0.5 && p[0] + p[2] <= w + 0.5 && p[1] + p[3] <= h + 0.5, "{w}x{h}: the popover {p:?} inside the window");
        let (bar, _) = rt.presented("status-bar").unwrap();
        assert!(p[1] + p[3] <= bar[1] + 0.5, "{w}: above the bar");
        for k in ["job-payments-v2", "job-payments-v2-error", "job-dismiss-payments-v2", "job-better-api"] {
            assert!(rt.find(k).is_some(), "{w}: {k} listed");
        }
        assert!(rt.find("job-retry-payments-v2").is_none(), "{w}: started elsewhere, no Retry (it was never offered)");
        assert!(rt.find("job-dismiss-better-api").is_none(), "{w}: a running one cannot be dismissed");
        // Escape closes it; a second Escape is not taken (it goes to the terminal).
        assert!(rt.state.statusbar_escape());
        assert!(!rt.state.statusbar_escape());
        settle(&mut rt);
        assert!(rt.find("status-jobs-pop").is_none());
        // A press outside closes it and does nothing else.
        tap(&mut rt, "status-jobs");
        settle(&mut rt);
        assert!(rt.find("status-jobs-pop").is_some());
        rt.pointer_down(w / 2.0, 60.0);
        rt.pointer_up(w / 2.0, 60.0);
        settle(&mut rt);
        assert!(rt.find("status-jobs-pop").is_none(), "{w}: light dismiss");
        // The old panel's intent: the same popover, nothing docked.
        for i in crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "open_panel", "args": { "screen": "create-jobs" } })).unwrap() {
            rt.update(|s, _| s.run_intent("test", i));
        }
        settle(&mut rt);
        assert_eq!(rt.state.status.pop, Some(Pop::Jobs));
        assert!(rt.state.feats.panel.is_none(), "{w}: nothing docked");
    }
}

fn versions_state(sbx: Option<&str>, sbxw: Option<&str>) -> serde_json::Value {
    let mut v = serde_json::Map::new();
    if let Some(x) = sbx {
        v.insert("sbx".into(), x.into());
    }
    if let Some(x) = sbxw {
        v.insert("sbxw".into(), x.into());
    }
    serde_json::json!({ "versions": v })
}

#[test]
fn versions_come_from_the_snapshot_and_unknown_ones_are_left_out() {
    let both = versions_state(Some("0.54.0"), Some("4.1.3"));
    let t = versions_texts(Some(&both));
    assert_eq!(t.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["sbx 0.54.0", "sbxw 4.1.3"]);
    let only = versions_texts(Some(&versions_state(None, Some("4.1.3"))));
    assert_eq!(only.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["sbxw 4.1.3"], "no placeholder for the missing one");
    assert!(versions_texts(Some(&versions_state(Some(""), None))).is_empty(), "empty is unknown");
    assert!(versions_texts(Some(&serde_json::json!({}))).is_empty());
    assert!(versions_texts(None).is_empty(), "daemon not reached");
    assert_eq!(versions_w(&[]), 0.0);
}

fn bar_rig(w: f32, state: Option<serde_json::Value>) -> rune::Runtime<App> {
    use crate::shell::{view, Args};
    let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/statusbar-many.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
    let mut rt = rune::Runtime::new(a, view, (w, 480.0), rune::Env::new(true, 1.0));
    rt.update(|s, _| {
        match state {
            Some(v) => s.feats.data.insert("daemon_state".into(), v),
            None => s.feats.data.remove("daemon_state"),
        };
    });
    for _ in 0..30 {
        rt.update(|s, _| {
            s.statusbar_poll(Instant::now());
        });
        rt.frame(0.016);
    }
    rt
}

#[test]
fn the_status_bar_holds_both_versions_at_the_left_and_hides_them_when_absent() {
    let rt = bar_rig(1284.0, Some(versions_state(Some("0.54.0"), Some("4.1.3"))));
    let (bar, _) = rt.presented("status-bar").unwrap();
    assert!((bar[3] - H).abs() < 0.5, "the bar keeps its height: {bar:?}");
    let (left, _) = rt.presented("status-left").unwrap();
    let (vs, _) = rt.presented("status-versions").expect("versions drawn");
    let (a, _) = rt.presented("status-version-sbx").expect("sbx");
    let (b, _) = rt.presented("status-version-sbxw").expect("sbxw");
    assert!((vs[0] - left[0]).abs() < 0.5, "first in the left group");
    assert!(a[0] + a[2] < b[0], "apart by a gap, in order");
    assert!(vs[3] <= H + 0.5 && b[0] + b[2] <= vs[0] + vs[2] + 0.5);
    let (jobs, _) = rt.presented("status-jobs").expect("a bring-up");
    assert!(vs[0] + vs[2] <= jobs[0] + 0.5, "the bring-up follows the versions");
    assert!(rt.state.statusbar_drawn("status-version-sbx") && rt.state.statusbar_drawn("status-version-sbxw"));

    let rt = bar_rig(1284.0, Some(versions_state(None, Some("4.1.3"))));
    assert!(rt.presented("status-version-sbx").is_none());
    assert!(rt.presented("status-version-sbxw").is_some());

    for state in [None, Some(serde_json::json!({}))] {
        let rt = bar_rig(1284.0, state);
        assert!(rt.presented("status-versions").is_none() && rt.presented("status-version-sbx").is_none() && rt.presented("status-version-sbxw").is_none());
        assert!(!rt.state.statusbar_drawn("status-versions"));
    }
}

#[test]
fn the_versions_are_the_first_thing_a_narrow_bar_drops() {
    let t = Instant::now();
    let jobs = vec![job("better-api", BarState::Running, Some("Pulling image 63%"), 0.4, t)];
    let cpu = numbers::cpu(Some(&serde_json::json!({ "daemon_cpu_pct": 0.8, "sandboxes": [], "total_cpu_pct": 0.8 })), None, Some(2.0));
    let cost = numbers::Cost { total: Some(1240.5), sandboxes: vec![], unknown: 0, estimated: false, unpriced: 0 };
    let ver = versions_w(&versions_texts(Some(&versions_state(Some("0.54.0"), Some("4.1.3")))));
    assert!(ver > 0.0);
    let mut last = fit(2000.0, ver, &jobs, &cpu, &cost);
    assert!(last.versions && last.step);
    let mut order = vec![];
    for w in (60..2000).rev() {
        let f = fit(w as f32, ver, &jobs, &cpu, &cost);
        if f != last {
            order.push(f);
            last = f;
        }
    }
    assert_eq!(order[0], Fit { versions: false, step: true, cpu_word: true, help_word: true }, "versions first, the step still shown");
    assert_eq!(order.len(), 4);
    // The width where they go is exactly what they take.
    let wide = fit(2000.0, 0.0, &jobs, &cpu, &cost);
    assert!(!wide.versions || wide.step);
}

/// The bring-ups' corner cards (jobs.rs, `corner`): one per sandbox being
/// created, newest on top, pinned to the pane area's bottom right, above the
/// status bar and left of the Jarvis panel (its input never covered); the
/// step that runs with a busy ring; a failure stays with sbx's words, the
/// denied hosts' allows (network's own intent, the core's dialog) and
/// Dismiss; a dialog draws above the cards; a ready one goes; past three,
/// "and N more" opens the status bar's popover, which the cards give way to.
#[test]
fn the_bring_ups_corner_cards() {
    use crate::shell::{view, Args};
    let (w, h) = (1284.0, 816.0);
    let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/statusbar-many.json", env!("CARGO_MANIFEST_DIR")).into()), ..Args::default() });
    let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..30 {
            rt.update(|s, _| {
                s.statusbar_poll(Instant::now());
            });
            rt.frame(0.016);
        }
    };
    let ev = |rt: &mut rune::Runtime<App>, v: serde_json::Value| {
        rt.update(|s, _| {
            s.feats_bus("provision", &v.to_string());
            s.push_data();
        });
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    };
    let inside = |r: [f32; 4], o: [f32; 4]| r[0] >= o[0] - 0.5 && r[1] >= o[1] - 0.5 && r[0] + r[2] <= o[0] + o[2] + 0.5 && r[1] + r[3] <= o[1] + o[3] + 0.5;
    let meet = |a: [f32; 4], b: [f32; 4]| a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
    rt.update(|s, _| s.jarvis.open = true);
    settle(&mut rt);

    // The fixture's three: payments-v2 failed, better-api and docs-site running.
    let (k, _) = rt.presented("corner-jobs").expect("the corner cards show while sandboxes are being created");
    assert!(k[2] > 100.0 && k[3] > 40.0, "not zero-sized: {k:?}");
    assert!(inside(k, [0.0, 0.0, w, h]), "inside the window: {k:?}");
    let (panes, _) = rt.presented("panes").unwrap();
    assert!(inside(k, panes), "in the pane area {panes:?}: {k:?}");
    assert!((panes[0] + panes[2] - (k[0] + k[2]) - super::jobs::CORNER_INSET).abs() < 1.0, "anchored right");
    assert!((panes[1] + panes[3] - (k[1] + k[3]) - super::jobs::CORNER_INSET).abs() < 1.0, "anchored bottom");
    let (bar, _) = rt.presented("status-bar").unwrap();
    assert!(!meet(k, bar) && k[1] + k[3] <= bar[1], "above the status bar");
    let (input, _) = rt.presented(crate::shell::jarvis::INPUT).expect("the Jarvis input drawn");
    assert!(!meet(k, input) && k[0] + k[2] <= input[0], "left of the Jarvis input {input:?}: {k:?}");
    let y = |rt: &rune::Runtime<App>, key: &str| rt.presented(key).unwrap_or_else(|| panic!("{key} drawn")).0[1];
    assert!(y(&rt, "corner-job-docs-site") < y(&rt, "corner-job-better-api") && y(&rt, "corner-job-better-api") < y(&rt, "corner-job-payments-v2"), "newest on top");
    // A running one: its step, as the daemon says it, and the busy ring; no Dismiss.
    for key in ["corner-job-better-api-step-2", "corner-job-better-api-busy", "corner-job-docs-site-step-1"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    assert!(rt.find("corner-job-better-api-step-1").is_none(), "compact: only the step that runs");
    assert!(rt.find("corner-job-better-api-dismiss-better-api").is_none() && rt.find("corner-job-dismiss-better-api").is_none());
    // The failed one stays, with sbx's message and Dismiss (no Retry: started elsewhere).
    assert!(rt.find("corner-job-payments-v2-error").is_some() && rt.find("corner-job-dismiss-payments-v2").is_some());
    assert!(rt.find("corner-job-retry-payments-v2").is_none());

    // A kit install sbx denied hosts in: failed, the hosts each with an allow.
    let plan = serde_json::json!([{ "id": "create", "label": "Create the sandbox" }, { "id": "kits", "label": "Install kits" }]);
    ev(&mut rt, serde_json::json!({ "sandbox": "kits-web", "kind": "plan", "steps": plan }));
    ev(&mut rt, serde_json::json!({ "sandbox": "kits-web", "kind": "started", "id": "kits" }));
    ev(&mut rt, serde_json::json!({ "sandbox": "kits-web", "kind": "denied", "step": "kits", "kit": "sbxw:agent-skills", "hosts": ["a.dev", "b.dev"], "exists": true, "allow_scope": "sandbox", "message": "network access denied" }));
    ev(&mut rt, serde_json::json!({ "sandbox": "kits-web", "kind": "done", "error": "sbx: kit failed: network access denied" }));
    settle(&mut rt);
    for key in ["corner-job-kits-web-error", "corner-job-kits-web-denied", "corner-job-allow-kits-web-a.dev", "corner-job-allow-kits-web-b.dev", "corner-job-dismiss-kits-web"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    // The host in monospace draws on its allow's (Inter's) baseline
    // (theme::on_ui_baseline moves its glyphs, not its box): the box keeps
    // its line's own height, centred on the row with the allow.
    let mono = crate::screen::body(super::TEXT, 400.0).mono();
    let line_h = crate::theme::on_ui_baseline(mono).map_or(mono.line_px(), |(_, h)| h);
    let (host, _) = rt.presented("corner-job-kits-web-denied-a.dev-host").expect("the host drawn");
    let (allow, _) = rt.presented("corner-job-allow-kits-web-a.dev").unwrap();
    assert!((host[3] - line_h).abs() < 0.5, "the host's box keeps its line's height ({line_h}): {host:?}");
    assert!((host[1] + host[3] / 2.0 - (allow[1] + allow[3] / 2.0)).abs() < 0.5, "centred on the row with its allow: {host:?} {allow:?}");
    // Four: three cards, the oldest behind "and 1 more".
    assert!(rt.find("corner-job-payments-v2").is_none(), "capped at {}", super::jobs::CORNER_MAX);
    assert!(rt.find("corner-jobs-more").is_some());
    let (k2, _) = rt.presented("corner-jobs").unwrap();
    assert!(!meet(k2, bar) && !meet(k2, rt.presented(crate::shell::jarvis::INPUT).unwrap().0) && inside(k2, panes), "still clear: {k2:?}");

    // An allow is network's, in the core's dialog, which draws above the cards:
    // a press where a card's Dismiss is reaches the dialog's scrim, not the card.
    tap(&mut rt, "corner-job-allow-kits-web-a.dev");
    settle(&mut rt);
    assert!(rt.state.feats.dialog.is_some(), "the core's dialog asks");
    assert!(rt.find("cf-scrim").is_some());
    tap(&mut rt, "corner-job-dismiss-kits-web");
    settle(&mut rt);
    assert!(rt.state.feats.dialog.is_none(), "the press outside cancelled the dialog");
    assert!(rt.find("corner-job-kits-web").is_some(), "and dismissed nothing");

    // Dismiss: the card goes, the oldest one comes back into view.
    tap(&mut rt, "corner-job-dismiss-kits-web");
    settle(&mut rt);
    assert!(rt.find("corner-job-kits-web").is_none());
    assert!(rt.find("corner-job-payments-v2").is_some() && rt.find("corner-jobs-more").is_none());

    // Ready: the card goes (the status bar says "created").
    ev(&mut rt, serde_json::json!({ "sandbox": "docs-site", "kind": "done" }));
    settle(&mut rt);
    assert!(rt.find("corner-job-docs-site").is_none(), "a ready one goes");
    assert!(rt.find("corner-job-better-api").is_some());

    // The popover lists the same jobs: the cards give way while it is open.
    tap(&mut rt, "status-jobs");
    settle(&mut rt);
    assert!(rt.find("status-jobs-pop").is_some() && rt.find("corner-jobs").is_none());
    assert!(rt.state.statusbar_escape());
    settle(&mut rt);
    assert!(rt.find("corner-jobs").is_some());

    // Nothing left: nothing drawn.
    ev(&mut rt, serde_json::json!({ "sandbox": "better-api", "kind": "done" }));
    rt.update(|s, _| ev_dismiss(s, "payments-v2"));
    settle(&mut rt);
    assert!(rt.find("corner-jobs").is_none(), "no bring-up, no card");
}

fn ev_dismiss(s: &mut App, sandbox: &str) {
    let args = serde_json::json!({ "sandbox": sandbox }).as_object().cloned().unwrap_or_default();
    s.run_intent("test", crate::intent::Intent::Feature(crate::feat::Asked { name: "create_dismiss", args }));
}
