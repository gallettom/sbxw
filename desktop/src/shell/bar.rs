//! What fits in a bar: the pane bars' extras and the top bar's.
//!
//! A bar keeps its fixed parts (a pane's state dot, name, session kind and
//! close button; the top bar's layout switch, Jarvis and the daemon state),
//! and the features' extras take the room left, in priority order: what needs
//! the person first (an amber tone: sbx holding something, a session that
//! wants you, a plan waiting), then what carries a number or is ready to act
//! on (a count, a green tone), then the rest, each group in its own order.
//! What does not fit goes into one overflow menu ("…" with how many), which
//! lists them with their label, icon, tone and count and runs the same
//! intents. Widths are measured with Rune's own text measure, so the fit is
//! the one the runtime lays out.

use crate::feat::Extra;
use serde_json::Value as J;

/// How urgent an extra is: 0 needs the person, 1 has a number or is ready, 2 the rest.
pub fn rank(tone: &str, count: Option<u64>) -> u8 {
    match tone {
        "amber" => 0,
        _ if count.is_some() || tone == "green" => 1,
        _ => 2,
    }
}

/// The colour an extra means when it is quiet, by its id: what it goes to
/// (network, requests, threads, the project, the browser) blue, the team
/// (a lead, Jarvis) purple, an interrupt red, anything else neutral.
pub fn meaning(id: &str) -> &'static str {
    match id {
        "approvals" | "relay" | "threads" | "project" | "browser" | "network" | "plan" | "codemap" | "remote" | "envfile" | "folders" => "blue",
        "lead" | "jarvis" | "team" => "purple",
        "interrupt" => "red",
        _ => "neutral",
    }
}

/// The group of a pane bar an extra sits in, left to right, so the eye
/// finds a group before a button (a hairline between two):
///
/// 0. identity: the grip, the state dot and the name pill (drawn by the
///    core, never an extra; the name pill carries the team toggle, see
///    [`take_team`]);
/// 1. the session: the Claude / Bash switch (drawn by the core), then Esc,
///    Redraw terminal, the microphone, then what only describes it (model, state word,
///    connection): what acts on this session's agent;
/// 2. the team: Threads, a plan to review, Merge / Retry merge;
/// 3. attention: a session that wants you, a question, sbx's requests
///    (the shield and its count);
/// 4. tools: Browser, Project, Folders, and any other extra;
/// 5. the session's remote control, then closing a thread, last.
pub fn zone(id: &str) -> u8 {
    match id {
        "interrupt" | REDRAW | DICTATE | "model" | "state" | "status" => 1,
        "threads" | "plan" | "merge" | "lead" => 2,
        "attention" | "relay" | "approvals" => 3,
        "remote" | "close" => 5,
        _ => 4,
    }
}

/// The order inside a group (an id not listed comes after the listed ones of its group).
pub const ORDER: &[&str] = &["interrupt", REDRAW, DICTATE, "model", "state", "status", "threads", "plan", "merge", "attention", "relay", "approvals", "browser", "project", "codemap", "folders", "remote", "close"];

/// Where `id` is drawn: its group, then its place in [`ORDER`].
pub fn place(id: &str) -> (u8, usize) {
    (zone(id), ORDER.iter().position(|o| *o == id).unwrap_or(ORDER.len()))
}

/// The hairline between two zones: drawn in the gap before a zone's first
/// chip, so it takes no room of its own.
pub const SEP_W: f32 = 1.0;

/// The panel an extra opens, when it opens one (its chip is drawn active
/// while that panel shows for this pane).
pub fn panel_of(id: &str) -> Option<&'static str> {
    match id {
        "browser" => Some("browser"),
        "project" => Some("files"),
        "codemap" => Some("codemap"),
        "threads" => Some("threads"),
        "relay" => Some("relay"),
        "approvals" => Some("network"),
        _ => None,
    }
}

/// `items` in the order the bar draws them: by group, then [`ORDER`], stable.
pub fn by_zone(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(|i| place(&i.id));
    items
}

/// How wide `items` are drawn in a bar, each after a `gap`.
pub fn chips_w(items: &[Item], gap: f32) -> f32 {
    items.iter().map(|i| gap + chip_w(i)).sum::<f32>()
}

/// The tone an item's menu row takes: its own when it has one, else the
/// colour its chip's icon has by meaning, so it looks the same inline and in
/// the overflow menu.
pub fn menu_tone(it: &Item) -> &str {
    match it.tone.as_str() {
        "" | "muted" => meaning(&it.id),
        t => t,
    }
}

/// One thing a bar may show inline or in its overflow menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The key's suffix: an extra's id, or the core's `attention` / `status`.
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub tone: String,
    pub help: String,
    pub count: Option<u64>,
    pub intent: Option<(String, J)>,
    /// The core's own (attention, status): keyed `pane-<n>-<id>`, not `pane-<n>-x-<id>`.
    pub core: bool,
    /// The left rail or the sidebar already offers its action for this
    /// pane's sandbox ([`same_view`]): it may show inline for what it says
    /// (a count, a tone), never in the overflow menu.
    pub elsewhere: bool,
}

impl Item {
    pub fn from_extra(e: &Extra) -> Item {
        Item { id: e.id.clone(), label: e.label.clone(), icon: e.icon.clone(), tone: e.tone.clone(), help: e.help.clone(), count: e.count, intent: e.intent.clone(), core: false, elsewhere: false }
    }

    pub fn rank(&self) -> u8 {
        rank(&self.tone, self.count)
    }

    /// The text its chip shows inline: the count alone for an extra whose
    /// icon says what it counts ([`COUNT_ONLY`]), else [`Self::text`]. Its
    /// tooltip says the whole thing; the overflow menu keeps the words.
    pub fn chip_text(&self) -> String {
        if ICON_ONLY.contains(&self.id.as_str()) {
            return String::new();
        }
        match self.count {
            Some(n) if self.icon.is_some() && COUNT_ONLY.contains(&self.id.as_str()) => n.to_string(),
            _ => self.text(),
        }
    }

    /// The text shown: the label with its count.
    pub fn text(&self) -> String {
        match self.count {
            Some(n) if self.label.is_empty() => n.to_string(),
            Some(n) => format!("{} {n}", self.label),
            None => self.label.clone(),
        }
    }

    /// Its element key in pane `n`'s bar (the same inline and in the menu).
    pub fn key(&self, n: usize) -> String {
        if self.core { format!("pane-{n}-{}", self.id) } else { format!("pane-{n}-x-{}", self.id) }
    }
}

/// Extras whose chip is their icon and their number, no words (the shield
/// and how many requests sbx made): the icon is the label, the tooltip
/// the sentence.
pub const COUNT_ONLY: &[&str] = &["approvals"];

/// Chips drawn as their icon alone (their word is the accessible name, the
/// tooltip and the menu row's label): the microphone.
pub const ICON_ONLY: &[&str] = &[REDRAW, DICTATE];

/// Extras that always sit in the "⋯" menu, never inline: a view setting
/// of the pane (keyword pills), or a card opened now and then (the
/// environment file), not something to act on at a glance. (Commits, MCP,
/// Skills and Kits on a pane are the rail's: [`same_view`] leaves them out.)
pub const MENU_ONLY: &[&str] = &["pills", "envfile", "commits", "mcp-view", "skills-view", "kits-view"];

/// The core's dictation button (`pane-<n>-dictate`): it stands where Env
/// stood in the fit order, Env having moved into the "⋯" menu.
pub const DICTATE: &str = "dictate";

/// The core's "Redraw terminal" button (`pane-<n>-redraw-button`), right
/// after Esc: the same action as the "⋯" menu's row (`pane-<n>-redraw`) and
/// the palette, so only a pane with a terminal has it, and it never goes
/// into the overflow menu (the menu's own row stays).
pub const REDRAW: &str = "redraw-button";

/// Whether a press on the rail (or a sidebar row) that runs `other` (its
/// intent and arguments; `screen`: the screen that entry shows, when it
/// says) does what a pane item running `own` does, for that pane's
/// sandbox. Read from the intents' declarations, not from a list of ids:
///
/// * `own` takes only optional arguments: the view it opens can be opened
///   on any sandbox and moved to this one there (a picker, a filter). An
///   action on this sandbox (Esc, Remote, Close, Team, the browser, the
///   project's files) needs its sandbox and is never someone else's.
/// * `other` runs the same intent with a part of `own`'s arguments (none:
///   the view on every sandbox, or the last one used), or shows a screen
///   that the feature owning `own`'s intent declares (the rail's Skills
///   opens the Skills panel, a pane's "Skills…" too, on its sandbox).
pub fn same_view(own: &(String, J), other: &(String, J), screen: Option<&str>) -> bool {
    let Some((feature, spec)) = crate::feat::intent(&own.0) else { return false };
    if spec.args.iter().any(|(_, _, required)| *required) {
        return false;
    }
    let empty = serde_json::Map::new();
    let mine = own.1.as_object().unwrap_or(&empty);
    let theirs = other.1.as_object().unwrap_or(&empty);
    if own.0 == other.0 {
        return theirs.iter().all(|(k, v)| mine.get(k) == Some(v));
    }
    screen.and_then(crate::feat::screen).is_some_and(|(f, _)| f.name == feature.name)
}

/// Sorted by [`rank`], then by where the bar draws them: the order the bar
/// fills in. What collapses into the menu first is the last of that order:
/// the quiet chips from the bar's right end (Close thread, Remote, the
/// tools, Threads, the microphone, Esc last), while anything amber or with
/// a count or a green tone (the shield's count, Merge) stays longest.
pub fn by_priority(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(|i| (i.rank(), place(&i.id)));
    items
}

/// How wide `t` is drawn at `size` and `weight` in the chrome's face: the
/// same style the bars draw it with (screen::body), so a fit made from it
/// holds whatever the UI face is.
pub fn measure(t: &str, size: f32, weight: f32) -> f32 {
    if t.is_empty() {
        return 0.0;
    }
    rune::text::measure(t, &[], crate::screen::body(size, weight), None).0
}

/// A pane bar chip (shell.rs, `bar_chip`): 24 pt high, px 8, icon 14, gap 6, text 12/500.
pub const CHIP_PX: f32 = 8.0;
pub const CHIP_GAP: f32 = 6.0;
pub const CHIP_ICON: f32 = crate::theme::icon::MEDIUM;
pub const CHIP_TEXT: f32 = crate::theme::font_size::CAPTION;
/// The pane's name in its bar.
pub const NAME_TEXT: f32 = crate::theme::font_size::BODY;
/// The overflow button's gap and tone dot.
pub const MORE_GAP: f32 = 4.0;
pub const MORE_DOT: f32 = 6.0;

/// A pane bar chip's width, as laid out (at least 24 pt square).
pub fn chip_w(it: &Item) -> f32 {
    let t = it.chip_text();
    let icon = it.icon.is_some() as u8 as f32 * CHIP_ICON;
    let gap = if it.icon.is_some() && !t.is_empty() { CHIP_GAP } else { 0.0 };
    (CHIP_PX * 2.0 + icon + gap + measure(&t, CHIP_TEXT, 500.0)).max(crate::theme::layout::DENSE_H)
}

/// How many of `widths` (in priority order) show inline in `avail` points,
/// after `fixed`, each preceded by `gap`, keeping room for the overflow
/// button (`more`, plus its gap) whenever one is left out.
#[cfg(test)]
pub fn fit(avail: f32, fixed: f32, widths: &[f32], gap: f32, more: f32) -> usize {
    let n = widths.len();
    let mut used = fixed;
    for (k, w) in widths.iter().enumerate() {
        let tail = if k + 1 < n { gap + more } else { 0.0 };
        if used + gap + w + tail > avail + 0.5 {
            return k;
        }
        used += gap + w;
    }
    n
}

/// A pane bar's parts, measured.
#[derive(Debug)]
pub struct PaneFit {
    /// The mode switch shows inline (else it is the menu's "Switch to ...",
    /// a core item `mode` in `hidden`: one of the last things to go).
    pub switch: bool,
    /// Shown inline, in priority order.
    pub shown: Vec<Item>,
    /// In the overflow menu, in priority order.
    pub hidden: Vec<Item>,
    /// The name's least width (points): it never goes under it.
    pub name_min: f32,
    /// The team toggle the name pill carries, when this session may lead.
    pub team: Option<TeamToggle>,
}

impl PaneFit {
    /// How many extras did not fit (the menu-only ones are not counted:
    /// they live in the menu whatever the width).
    pub fn overflowed(&self) -> usize {
        self.hidden.iter().filter(|i| !MENU_ONLY.contains(&i.id.as_str())).count()
    }
}

/// The pane bar's paddings and fixed parts (see `shell::pane_view`).
pub const PANE_PAD: f32 = 8.0;
pub const PANE_GAP: f32 = 8.0;
pub const DOT_W: f32 = 8.0;
/// The grip a pane is dragged by (its bar's empty part drags it too).
pub const GRIP_W: f32 = 10.0;
pub const CLOSE_W: f32 = 24.0;
/// Room the name keeps before any extra: up to this much of it shows.
pub const NAME_WANT: f32 = 120.0;
/// The name's floor: about eight characters, then an ellipsis (its tooltip has it whole).
pub const NAME_MIN: f32 = 56.0;

/// The overflow button: the `more` icon, the count, maybe a dot.
pub fn more_w(hidden: usize) -> f32 {
    CHIP_PX * 2.0 + CHIP_ICON + MORE_GAP + measure(&hidden.max(1).to_string(), CHIP_TEXT, 500.0) + MORE_GAP + MORE_DOT
}

/// The mode switch's segments: px, icon, gap; the switch's padding and gap.
pub const SEG_PX: f32 = 6.0;
pub const SEG_ICON: f32 = 12.0;
pub const SEG_GAP: f32 = 4.0;
pub const SWITCH_PAD: f32 = 1.0;
pub const SWITCH_GAP: f32 = 2.0;
/// The shell's segment.
pub const BASH: &str = "Bash";

/// The agents with a mark of their own (icons.rs), by the word of the row's
/// `agent`: the same pairs as the sidebar's `AGENT_MARKS` (sandboxes.luau).
/// Closed: an agent it does not list gets [`AGENT_GLYPH`], never a wrong mark.
pub const AGENT_MARKS: &[(&str, &str)] = &[("claude", "mark-claude"), ("codex", "mark-openai"), ("gemini", "mark-google-gemini")];
/// The agent segment's icon for an agent with no mark.
pub const AGENT_GLYPH: &str = "sparkle";

/// The mark of the agent `agent` names (the row's word or the segment's:
/// "codex", "Codex"), `None` for one with no mark. Matched as the sidebar
/// does: the word contains the agent's.
pub fn agent_mark(agent: &str) -> Option<&'static str> {
    let a = agent.to_ascii_lowercase();
    AGENT_MARKS.iter().find(|(word, _)| a.contains(word)).map(|(_, mark)| *mark)
}

/// The agent segment's icon: the agent's own mark, else the glyph. Every
/// one is drawn [`SEG_ICON`] wide, so [`seg_w`] holds for all of them.
pub fn agent_icon(agent: &str) -> &'static str {
    agent_mark(agent).unwrap_or(AGENT_GLYPH)
}

/// One segment's width (its icon and word).
pub fn seg_w(label: &str) -> f32 {
    SEG_PX * 2.0 + SEG_ICON + SEG_GAP + measure(label, CHIP_TEXT, 500.0)
}

/// The mode switch right after the name: the agent's segment (`agent`:
/// "Claude", "Codex", "Thread") and "Bash".
pub fn switch_w(agent: &str) -> f32 {
    SWITCH_PAD * 2.0 + seg_w(agent) + SWITCH_GAP + seg_w(BASH)
}

/// The team mode toggle, carried by the pane's name pill: the threads
/// feature's `lead` extra (`lead_start` / `lead_end`, the same intents, the
/// same dialog), never a chip of its own. A session that may not lead (a
/// thread, a stopped sandbox: the feature emits no `lead` for it) has none,
/// and its name is plain text.
#[derive(Clone, Debug, PartialEq)]
pub struct TeamToggle {
    /// Team mode is on: the purple pill with the leader icon; pressing it ends it.
    pub on: bool,
    pub intent: (String, J),
    /// An in-between state, said after the name in its tone: "waits for
    /// idle" or "starting" (a press cancels), "Plan without lead" (a press
    /// resumes the lead). None: plainly on or off.
    pub word: Option<String>,
    pub tone: String,
    /// The feature's words for it (the tooltip, after the name).
    pub help: String,
}

/// The intent that ends team mode: the toggle is on while it is the one offered.
pub const LEAD_END: &str = "lead_end";

/// Takes the team control out of `items`, for the name pill.
pub fn take_team(items: &mut Vec<Item>) -> Option<TeamToggle> {
    let at = items.iter().position(|i| i.id == "lead")?;
    let it = items.remove(at);
    // One toggle per name, whatever a feature emitted.
    items.retain(|i| i.id != "lead");
    let intent = it.intent?;
    let word = (it.label != crate::feat::threads::TEAM_ON && it.label != crate::feat::threads::TEAM_OFF).then(|| it.label.clone());
    Some(TeamToggle { on: intent.0 == LEAD_END && word.is_none(), intent, word, tone: it.tone, help: it.help })
}

/// The in-between word's width in the pill, with its gap (none: 0).
pub fn team_word_w(team: &TeamToggle) -> f32 {
    team.word.as_deref().map_or(0.0, |w| CHIP_GAP + measure(w, CHIP_TEXT, 500.0))
}

/// What the name pill adds around the name: its padding, and the leader
/// icon and its gap (purple when team mode is on, muted when off). Plain text (no toggle): the
/// leader mark and its gap when `leads`, else nothing.
pub fn name_pad(team: Option<&TeamToggle>, leads: bool) -> f32 {
    match team {
        Some(t) => CHIP_PX * 2.0 + CHIP_ICON + CHIP_GAP + team_word_w(t),
        None if leads => CHIP_ICON + PANE_GAP,
        None => 0.0,
    }
}

/// The name pill's accessible name: the sandbox and the team state.
pub fn name_label(name: &str, team: &TeamToggle) -> String {
    match &team.word {
        Some(w) => format!("{name}, team mode: {w}"),
        None => format!("{name}, team mode {}", if team.on { "on" } else { "off" }),
    }
}

/// The name pill's tooltip: the whole name (it may be cut), then what a press does.
pub fn name_help(name: &str, team: &TeamToggle) -> String {
    if team.word.is_some() {
        format!("{name}. {}", team.help)
    } else if team.on {
        format!("{name}. Team mode is on: press to turn it off")
    } else {
        format!("{name}. Team mode is off: press to turn it on (this session plans the work into threads, you approve the plan, it follows them)")
    }
}

/// What shows in a pane bar `width` points wide. `agent`: the mode
/// switch's agent segment ("Claude", "Thread"...), `None` for a pane with no
/// switch (a kit's prompt: its kind word instead). `menu`: the "⋯" button is
/// always there (it also holds the pane's moves), so its room is kept.
/// `leads`: the session leads a team (`App::pane_leads`): the leader icon
/// shows before its name. The `lead` extra becomes the name pill's toggle
/// ([`take_team`]), never a chip or a menu row.
pub fn pane_fit(width: f32, name: &str, agent: Option<&str>, mut items: Vec<Item>, menu: bool, leads: bool) -> PaneFit {
    let team = take_team(&mut items);
    let pad = name_pad(team.as_ref(), leads);
    let (only_menu, items): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| menu && MENU_ONLY.contains(&i.id.as_str()));
    let items = by_priority(items);
    let name_w = measure(name, NAME_TEXT, 500.0);
    let name_min = name_w.min(NAME_MIN);
    let name_keep = name_w.min(NAME_WANT);
    // grip, dot | name, switch, extras…, more | close
    let base = PANE_PAD * 2.0 + GRIP_W + PANE_GAP + DOT_W + PANE_GAP + pad + name_keep + PANE_GAP + CLOSE_W + if menu { PANE_GAP + more_w(items.len()) } else { 0.0 };
    let sw = agent.map_or(0.0, |a| switch_w(a) + PANE_GAP);
    // The switch goes into the menu only when even it alone does not fit.
    let switch = agent.is_some() && base + sw <= width + 0.5;
    let fixed = base + if switch { sw } else { 0.0 };
    // The most items, in priority order, whose chips (drawn by zone) fit
    // after the fixed parts.
    let more = if menu { 0.0 } else { more_w(items.len()) };
    let n = items.len();
    let k = if agent.is_some() && !switch { 0 } else { (0..=n).rev().find(|&k| fixed + chips_w(&items[..k], PANE_GAP) + if k < n { PANE_GAP + more } else { 0.0 } <= width + 0.5).unwrap_or(0) };
    let mut shown = items;
    let mut hidden = shown.split_off(k);
    // What the rail or the sidebar offers is not listed again in the menu.
    hidden.retain(|i| !i.elsewhere);
    hidden.extend(only_menu);
    PaneFit { switch, shown: by_zone(shown), hidden, name_min, team }
}

/// The overflow button's mark for what it hides: the most urgent tone among
/// them that asks for the eye (amber, then any with a count), or none.
pub fn more_tone(hidden: &[Item]) -> Option<&'static str> {
    if hidden.iter().any(|i| i.tone == "amber") {
        Some("amber")
    } else if hidden.iter().any(|i| i.tone == "red" && i.count.is_some()) {
        Some("red")
    } else if hidden.iter().any(|i| i.count.is_some()) {
        Some("blue")
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// The top bar (screens/topbar.luau draws it; the core says what fits).

/// Under this width the top bar goes compact: no sbxw mark.
pub const TOP_COMPACT: f32 = 720.0;
/// Between the bar's groups (left, centre, right, and the spacers between them).
pub const TOP_GAP: f32 = 16.0;
/// Inside the centre group and the right one.
pub const TOP_CENTRE_GAP: f32 = 8.0;
pub const TOP_RIGHT_GAP: f32 = 4.0;

/// A built-in `button`'s width, as screen.rs lays it out: 28 pt square at
/// least; a label pads 12 each side, an icon is 16 with a gap of 6, the
/// label the body size at 500.
pub fn button_w(label: &str, icon: bool) -> f32 {
    use crate::theme::{font_size, layout, spacing};
    if label.is_empty() {
        return layout::CONTROL_H;
    }
    (2.0 * spacing::MD + if icon { 16.0 + spacing::INLINE } else { 0.0 } + measure(label, font_size::BODY, 500.0)).max(layout::CONTROL_H)
}

/// A built-in `badge`: the chip's inset each side, the caption at 500.
pub fn badge_w(label: &str) -> f32 {
    use crate::theme::{font_size, spacing};
    2.0 * spacing::CHIP_X + measure(label, font_size::CAPTION, 500.0)
}


/// A built-in `menu`/`select` trigger: px 8, icon 16, gaps 6, label 13/400,
/// a 12 pt chevron (none on a ghost menu with no label), 28 pt at least.
pub fn menu_w(label: &str, icon: bool, chevron: bool) -> f32 {
    let mut w = 16.0;
    let mut parts = 0;
    if icon {
        w += 16.0;
        parts += 1;
    }
    if !label.is_empty() {
        w += measure(label, crate::theme::font_size::BODY, 400.0);
        parts += 1;
    }
    if chevron {
        w += 12.0;
        parts += 1;
    }
    (w + 6.0 * (parts.max(1) - 1) as f32).max(28.0)
}

/// The daemon's state at the bar's right end: px 8, dot 8, gap 8, a word 12/400.
pub fn state_w(word: &str) -> f32 {
    16.0 + 8.0 + 8.0 + measure(word, crate::theme::font_size::CAPTION, 400.0)
}

/// The modes at the top bar's left (topbar.luau `modes`): the GUI | TUI
/// switch (switch.rs: one track, two equal slots), 8, the Leads only
/// button, 8, the Kanban button. Compact (a narrow window): icons alone,
/// their words in the tooltips. The Kanban's width is the same lit or not.
pub fn modes_w(compact: bool, lead_on: bool) -> f32 {
    let (gui, tui, lead, kanban) = if compact { ("", "", "", "") } else { ("GUI", "TUI", if lead_on { LEAD_ON } else { LEAD_OFF }, KANBAN) };
    // The switch (switch.rs): two equal slots on one track.
    let items = [crate::luau::Item::plain("gui", gui, Some("inbox")), crate::luau::Item::plain("tui", tui, Some("terminal"))];
    let switch = crate::switch::width(&items.iter().collect::<Vec<_>>());
    // The pills' icons are the medium size (14), where `button_w` counts 16.
    // Leads only: its mark and its state word; the Dashboard: its word alone
    // (its mark alone when compact).
    let b = |l: &str, icon: bool| if l.is_empty() || !icon { button_w(l, icon) } else { button_w(l, true) - 2.0 };
    switch + 8.0 + b(lead, true) + 8.0 + b(kanban, false)
}

/// Leads only's state words beside its mark (topbar.luau draws the same; the
/// name "Leads only" is its tooltip's).
pub const LEAD_ON: &str = "on";
pub const LEAD_OFF: &str = "off";
/// The Kanban button's word, with no mark (topbar.luau draws the same).
pub const KANBAN: &str = "Dashboard";

/// One top bar extra, as the core sees it before the screen draws it.
#[derive(Clone, Debug)]
pub struct TopExtra {
    /// The label with its count.
    pub label: String,
    pub icon: bool,
    /// Drawn as a button (it has an intent), else as a badge.
    pub button: bool,
    /// In the right group (usage, Setup, Help, Mac), else the centre.
    pub tool: bool,
    /// Drawn some other way, this wide (the usage chip with its bars).
    pub drawn_w: Option<f32>,
}

impl TopExtra {
    pub fn width(&self) -> f32 {
        if let Some(w) = self.drawn_w {
            return w;
        }
        if self.button { button_w(&self.label, self.icon) } else { badge_w(&self.label) }
    }
    fn gap(&self) -> f32 {
        if self.tool { TOP_RIGHT_GAP } else { TOP_CENTRE_GAP }
    }
}

/// How the top bar is drawn at `width` (the screen's own column), as
/// topbar.luau lays it out: `[sbxw] · [centre extras] · [tools, …,
/// Jarvis, state]` (`jarvis`: its button's label, when the bar draws it).
/// Compact or not, and how many of `extras` (in priority order) show
/// inline; the rest go into its menu. Exact: every part is measured the way
/// the element draws it (tested against the laid out bar).
pub fn top_fit(width: f32, jarvis: Option<&str>, state_word: &str, lead_on: bool, extras: &[TopExtra]) -> (bool, usize) {
    // The sbxw mark (topbar.luau, `app-mark`): the prompt (15) and the cursor (11), 2 apart;
    // then, 12 after it, the modes (the GUI | TUI switch, Leads only and the Kanban).
    let left = |compact: bool| if compact { modes_w(true, lead_on) } else { 28.0 + 12.0 + modes_w(false, lead_on) };
    // left, spacer, centre, spacer, right: four gaps; inside the right group
    // Jarvis and the state, and the gap before Jarvis when a tool precedes it.
    let fixed = |compact: bool| left(compact) + TOP_GAP * 4.0 + jarvis.map_or(0.0, |j| button_w(j, true) + TOP_RIGHT_GAP) + state_w(state_word);
    let need = |compact: bool, k: usize| -> f32 {
        let shown = &extras[..k];
        let mut w = fixed(compact);
        let (c, t): (Vec<&TopExtra>, Vec<&TopExtra>) = shown.iter().partition(|e| !e.tool);
        w += c.iter().map(|e| e.width()).sum::<f32>() + TOP_CENTRE_GAP * c.len().saturating_sub(1) as f32;
        w += t.iter().map(|e| e.width() + e.gap()).sum::<f32>();
        if k < extras.len() {
            // The "…" menu (its count, a dot) in the right group.
            w += menu_w(&(extras.len() - k).to_string(), true, true) + TOP_RIGHT_GAP + 4.0 + 8.0 + TOP_RIGHT_GAP;
        }
        w
    };
    let compact = width < TOP_COMPACT || need(false, extras.len()) > width;
    let k = (0..=extras.len()).rev().find(|&k| need(compact, k) <= width + 0.5).unwrap_or(0);
    (compact, k)
}

// ---------------------------------------------------------------------------
// The usage gauges (topbar.luau `gauge_chip`): one per agent whose plan
// has windows, Claude Code's (`usage`) and Codex's (`usage-codex`). Each is
// the agent's mark, its name, then each window's label, a small bar filled
// to its share and its number; narrower, the mark and the words alone.

/// The top bar extras' ids of the two gauges.
pub const USAGE: &str = "usage";
pub const USAGE_CODEX: &str = "usage-codex";
/// Every gauge, in the order the bar draws them.
pub const GAUGES: &[&str] = &[USAGE, USAGE_CODEX];
/// The top bar's right group, in its order (topbar.luau `tools`).
pub const TOP_TOOLS: &[&str] = &[USAGE, USAGE_CODEX, "setup", "help", "mac"];

/// A usage bar: 40 by 4 pt.
pub const USAGE_BAR_W: f32 = 40.0;
/// Inside a window (label, bar, number) and between two windows (and
/// between the name and the first).
pub const USAGE_GAP: f32 = 4.0;
pub const USAGE_WINDOW_GAP: f32 = 12.0;
/// The agent's mark in a gauge, and the chip's side padding.
pub const USAGE_MARK: f32 = 12.0;
pub const USAGE_PX: f32 = 8.0;
/// A window's label is the daemon's word: at most this many characters are drawn.
pub const USAGE_LABEL_MAX: usize = 16;
/// From this share a gauge is amber in its words (and ranks as needing the person).
pub const USAGE_HIGH: f64 = 80.0;
/// A gauge whose agent has reported no window yet.
pub const USAGE_NONE: &str = "not reported yet";

/// The bars' colour by meaning: blue under 70%, amber from 70%, red from 90%
/// (topbar.luau `usage_tone` draws it; this is the rule its test holds).
#[cfg(test)]
pub fn usage_tone(pct: f64) -> &'static str {
    if pct >= 90.0 {
        "red"
    } else if pct >= 70.0 {
        "amber"
    } else {
        "blue"
    }
}

/// One window of a gauge.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageWindow {
    /// "5h", "7d" for Claude Code; the daemon's word for Codex ("Weekly"),
    /// as text: one line, at most [`USAGE_LABEL_MAX`] characters.
    pub label: String,
    /// 0 to 100.
    pub pct: f64,
    /// When it starts again, as the daemon gave it (null: unknown).
    pub resets_at: J,
}

impl UsageWindow {
    /// "15%".
    pub fn number(&self) -> String {
        format!("{}%", self.pct.round())
    }
}

/// One agent's gauge, from GET /api/usage.
#[derive(Clone, Debug, PartialEq)]
pub struct Gauge {
    pub id: &'static str,
    /// "Claude Code", "Codex".
    pub name: &'static str,
    /// The agent's mark, from the closed [`AGENT_MARKS`].
    pub mark: &'static str,
    pub windows: Vec<UsageWindow>,
}

/// A window's label as it is drawn: the daemon's word with control
/// characters as spaces, trimmed, cut to [`USAGE_LABEL_MAX`] characters
/// (then "…"). Empty: the window's length ("7d", "5h", "30m"), else none.
pub fn usage_label(w: &J) -> Option<String> {
    let clean: String = w["label"].as_str().unwrap_or("").chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim();
    if !clean.is_empty() {
        let mut t: String = clean.chars().take(USAGE_LABEL_MAX).collect();
        if clean.chars().count() > USAGE_LABEL_MAX {
            t.push('…');
        }
        return Some(t);
    }
    let m = w["minutes"].as_u64().filter(|m| *m > 0)?;
    Some(if m % 1440 == 0 { format!("{}d", m / 1440) } else if m % 60 == 0 { format!("{}h", m / 60) } else { format!("{m}m") })
}

/// The gauge `id` of the usage the daemon reports, or none: no such gauge
/// is drawn at all.
///
/// * [`USAGE`], Claude Code's: its two windows from `five_hour_pct` and
///   `seven_day_pct`, once the daemon has read them (`updated_ms`).
/// * [`USAGE_CODEX`]: whenever `codex` is an object (a Codex sandbox
///   exists), with one window per entry of its `windows` that has a
///   percentage; none yet reads [`USAGE_NONE`]. `codex` null or absent (an
///   older daemon): no gauge.
pub fn gauge(id: &str, u: &J) -> Option<Gauge> {
    let pct = |v: &J| v.as_f64().filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 100.0));
    match id {
        USAGE => {
            let windows: Vec<UsageWindow> = [("5h", "five_hour"), ("7d", "seven_day")]
                .into_iter()
                .filter_map(|(l, k)| pct(&u[format!("{k}_pct")]).map(|p| UsageWindow { label: l.into(), pct: p, resets_at: u[format!("{k}_resets_at")].clone() }))
                .collect();
            (u["updated_ms"].as_u64().unwrap_or(0) > 0 && !windows.is_empty()).then(|| Gauge { id: USAGE, name: "Claude Code", mark: agent_icon("claude"), windows })
        }
        USAGE_CODEX => {
            let c = u["codex"].as_object()?;
            let windows = c.get("windows").and_then(J::as_array).map(|l| l.iter().filter_map(|w| Some(UsageWindow { label: usage_label(w)?, pct: pct(&w["pct"])?, resets_at: w["resets_at"].clone() })).collect()).unwrap_or_default();
            Some(Gauge { id: USAGE_CODEX, name: "Codex", mark: agent_icon("codex"), windows })
        }
        _ => None,
    }
}

/// The gauges drawn for this usage, in the bar's order.
pub fn gauges(u: &J) -> Vec<Gauge> {
    GAUGES.iter().filter_map(|id| gauge(id, u)).collect()
}

impl Gauge {
    /// Its words: "5h 11% · 7d 78%", or [`USAGE_NONE`].
    pub fn words(&self) -> String {
        if self.windows.is_empty() {
            return USAGE_NONE.into();
        }
        self.windows.iter().map(|w| format!("{} {}", w.label, w.number())).collect::<Vec<_>>().join(" · ")
    }

    /// The extra's label: the name and the words (the chip without bars,
    /// the overflow menu's row, the name read aloud).
    pub fn label(&self) -> String {
        format!("{} {}", self.name, self.words())
    }

    /// A window is at [`USAGE_HIGH`] or over.
    pub fn high(&self) -> bool {
        self.windows.iter().any(|w| w.pct >= USAGE_HIGH)
    }

    /// The chip without bars, as wide as topbar.luau draws it: the mark,
    /// then the label (12/500).
    pub fn words_w(&self) -> f32 {
        USAGE_PX * 2.0 + USAGE_MARK + USAGE_GAP + measure(&self.label(), crate::theme::font_size::CAPTION, 500.0)
    }

    /// The chip with its bars: the mark, the name, then per window a 12 pt
    /// gap, the label, the bar and the number, 4 pt apart. None: no window
    /// to draw a bar for (the words are all there is).
    pub fn bars_w(&self) -> Option<f32> {
        if self.windows.is_empty() {
            return None;
        }
        let m = |t: &str| measure(t, crate::theme::font_size::CAPTION, 500.0);
        let parts: f32 = self.windows.iter().map(|w| USAGE_WINDOW_GAP + m(&w.label) + USAGE_GAP + USAGE_BAR_W + USAGE_GAP + m(&w.number())).sum();
        Some(USAGE_PX * 2.0 + USAGE_MARK + USAGE_GAP + m(self.name) + parts)
    }

    /// What topbar.luau draws it from (`data.app.topbar.gauges[id]`):
    /// prepared here so the screen measures nothing and reads no daemon
    /// text as anything but a string. `bars`: draw the bars.
    pub fn json(&self, bars: bool) -> J {
        serde_json::json!({
            "name": self.name,
            "bars": bars && !self.windows.is_empty(),
            "windows": self.windows.iter().map(|w| serde_json::json!({ "label": w.label, "pct": w.pct, "text": w.number() })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feat::Place;

    fn ex(id: &str, label: &str, tone: &str, count: Option<u64>) -> Item {
        Item::from_extra(&Extra { place: Place::Pane("s".into()), id: id.into(), label: label.into(), icon: Some("flag".into()), tone: tone.into(), help: String::new(), count, intent: None })
    }

    /// What the user's screenshot had on one pane bar of test-sbx.
    fn many() -> Vec<Item> {
        vec![
            ex("browser", "Browser", "muted", None),
            ex("dictate", "Dictate", "muted", None),
            ex("project", "Project", "muted", None),
            ex("approvals", "sbx asks", "muted", Some(2)),
            ex("interrupt", "Esc", "muted", None),
            ex("remote", "Remote", "muted", None),
            ex("plan", "Review plan", "amber", None),
            ex("threads", "Threads", "muted", None),
        ]
    }

    fn ids(v: &[Item]) -> Vec<&str> {
        v.iter().map(|i| i.id.as_str()).collect()
    }

    /// A chip's colour by meaning is carried into its overflow menu row.
    #[test]
    fn a_chip_keeps_its_colour_in_the_overflow_menu() {
        let tones: Vec<(String, String)> = many().iter().map(|i| (i.id.clone(), menu_tone(i).to_string())).collect();
        let get = |id: &str| tones.iter().find(|(i, _)| *i == id).unwrap().1.clone();
        assert_eq!((get("interrupt"), get("remote"), get("threads"), get("browser"), get("project")), ("red".into(), "blue".into(), "blue".into(), "blue".into(), "blue".into()));
        assert_eq!(get("plan"), "amber", "a toned extra keeps its own tone");
        assert_eq!(get("dictate"), "neutral");
    }

    #[test]
    fn what_needs_the_person_goes_first() {
        let order = by_priority(many());
        assert_eq!(ids(&order), ["plan", "approvals", "interrupt", "dictate", "threads", "browser", "project", "remote"]);
        assert_eq!(rank("red", None), 2, "red is danger (Close thread), not attention");
        assert_eq!(rank("green", None), 1);
    }

    /// Env is a row of the "⋯" menu at every width; the microphone stands
    /// where it stood, drawn as its icon alone.
    #[test]
    fn env_is_in_the_menu_and_the_microphone_in_its_place() {
        let mut items = many();
        items.push(ex("envfile", "Env", "muted", None));
        for width in [1400.0, 700.0, 300.0] {
            let f = pane_fit(width, "test-sbx", Some("Claude"), items.clone(), true, false);
            assert!(f.hidden.iter().any(|i| i.id == "envfile") && f.shown.iter().all(|i| i.id != "envfile"), "{width}");
        }
        let wide = pane_fit(1400.0, "test-sbx", Some("Claude"), items, true, false);
        assert!(wide.shown.iter().any(|i| i.id == DICTATE));
        let mic = ex(DICTATE, "Dictate", "muted", None);
        assert_eq!(mic.chip_text(), "", "the icon alone; its word names it");
        assert_eq!(chip_w(&mic), CHIP_PX * 2.0 + CHIP_ICON);
    }

    /// An item the rail offers too may show inline (it says something
    /// there), never in the menu.
    #[test]
    fn what_the_rail_offers_never_goes_into_the_menu() {
        let mut items = many();
        for it in items.iter_mut().filter(|i| i.id == "approvals") {
            it.elsewhere = true;
        }
        let wide = pane_fit(1400.0, "test-sbx", Some("Claude"), items.clone(), true, false);
        assert!(wide.shown.iter().any(|i| i.id == "approvals"), "inline while it fits");
        let narrow = pane_fit(200.0, "test-sbx", Some("Claude"), items, true, false);
        assert!(narrow.shown.iter().chain(&narrow.hidden).all(|i| i.id != "approvals"), "not in the menu: {:?}", ids(&narrow.hidden));
    }

    /// The rule, from the intents' declarations.
    #[test]
    fn the_same_view_is_read_from_the_intents() {
        let i = |n: &str, a: J| (n.to_string(), a);
        let web = serde_json::json!({ "sandbox": "web" });
        // The same intent, the rail's on every sandbox, the pane's on its own.
        assert!(same_view(&i("network_show", web.clone()), &i("network_show", serde_json::json!({})), Some("network")));
        assert!(same_view(&i("commits_show", web.clone()), &i("commits_show", serde_json::json!({})), Some("commits")));
        assert!(!same_view(&i("network_show", web.clone()), &i("network_show", serde_json::json!({ "sandbox": "api" })), None), "another sandbox");
        // The screen of the feature that owns the pane's intent.
        assert!(same_view(&i("skills_show", web.clone()), &i("open_panel", serde_json::json!({ "screen": "skills" })), Some("skills")));
        assert!(same_view(&i("mcp_show", web.clone()), &i("open_panel", serde_json::json!({ "screen": "mcp" })), Some("mcp")));
        assert!(!same_view(&i("skills_show", web.clone()), &i("open_panel", serde_json::json!({ "screen": "mcp" })), Some("mcp")));
        // An action that needs its sandbox is the pane's own.
        assert!(!same_view(&i("files_open", web.clone()), &i("files_show", serde_json::json!({})), Some("files")), "Project: the files of this sandbox");
        assert!(!same_view(&i("envfile_show", web.clone()), &i("envfile_show", web.clone()), None));
        assert!(!same_view(&i("browser_open", web.clone()), &i("browser_open", web), None));
    }

    #[test]
    fn fit_keeps_room_for_the_overflow_button() {
        // 3 items of 10, each after a gap of 1, the button 5 (after its gap), nothing fixed.
        assert_eq!(fit(33.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 3, "all fit, no button needed");
        assert_eq!(fit(32.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 2, "two, then the button");
        assert_eq!(fit(28.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 2);
        assert_eq!(fit(27.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 1);
        assert_eq!(fit(17.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 1);
        assert_eq!(fit(16.0, 0.0, &[10.0, 10.0, 10.0], 1.0, 5.0), 0);
        assert_eq!(fit(100.0, 0.0, &[], 1.0, 5.0), 0);
    }

    /// The bar never holds more than its width, at every width the layouts
    /// give (1 pane at 1400 down to 4 panes at the 720 x 480 window), and
    /// everything is either inline or in the menu, once.
    #[test]
    fn pane_bars_fit_at_every_width() {
        for width in [1100.0, 700.0, 560.0, 450.0, 330.0, 230.0, 200.0, 160.0] {
            for n in [0, 1, 3, 8] {
                let items: Vec<Item> = many().into_iter().take(n).collect();
                let f = pane_fit(width, "test-sbx", Some("Claude"), items.clone(), true, false);
                assert_eq!(f.shown.len() + f.hidden.len(), n, "{width} {n}");
                let name = measure("test-sbx", crate::theme::font_size::CAPTION, 500.0).min(NAME_WANT);
                // The "⋯" menu is always there (it holds the pane's moves).
                let sw = if f.switch { switch_w("Claude") + PANE_GAP } else { 0.0 };
                let mut used = PANE_PAD * 2.0 + GRIP_W + PANE_GAP + DOT_W + PANE_GAP + name + sw + PANE_GAP + CLOSE_W + PANE_GAP + more_w(n);
                used += chips_w(&f.shown, PANE_GAP);
                let floor = PANE_PAD * 2.0 + GRIP_W + PANE_GAP + DOT_W + PANE_GAP + name + sw + PANE_GAP + CLOSE_W + PANE_GAP + more_w(n);
                // The switch is one of the last to go: shown whenever extras show.
                assert!(f.switch || f.shown.is_empty(), "{width} {n}");
                assert!(used <= width + 0.5 || f.shown.is_empty() && used <= floor + 0.5, "{width} {n}: {used}");
                // Priority: nothing hidden ranks before something shown.
                if let (Some(s), Some(h)) = (f.shown.iter().map(Item::rank).max(), f.hidden.first()) {
                    assert!(s <= h.rank(), "{width} {n}");
                }
                // Drawn by zone.
                assert!(f.shown.windows(2).all(|w| zone(&w[0].id) <= zone(&w[1].id)), "{width} {n}");
            }
        }
        // Folders (shell_extras): a quiet tool, inline on a wide bar, in the
        // overflow menu on a narrow one, never lost.
        let folders = ex("folders", "Folders", "muted", None);
        for (width, inline) in [(1100.0, true), (560.0, false), (230.0, false)] {
            let f = pane_fit(width, "test-sbx", Some("Claude"), [many(), vec![folders.clone()]].concat(), true, false);
            assert_eq!(f.shown.len() + f.hidden.len(), 9, "{width}: everything placed once");
            assert_eq!(f.shown.iter().any(|i| i.id == "folders"), inline, "{width}: Folders inline {inline}");
            assert_eq!(f.hidden.iter().any(|i| i.id == "folders"), !inline, "{width}: Folders in the menu {}", !inline);
        }
        assert_eq!((zone("folders"), menu_tone(&folders)), (4, "blue"), "the tools group, blue as a go-to");
    }

    #[test]
    fn widths_decide_what_overflows() {
        let wide = pane_fit(1100.0, "test-sbx", Some("Claude"), many(), true, false);
        assert!(wide.switch && wide.hidden.len() <= 1, "one pane at 1400: the switch and all but one inline: {:?}", ids(&wide.hidden));
        let two = pane_fit(560.0, "test-sbx", Some("Claude"), many(), true, false);
        assert_eq!(ids(&two.shown)[..2], ["plan", "approvals"], "two panes at 1400: what needs you stays inline");
        assert!(!two.hidden.is_empty());
        let narrow = pane_fit(210.0, "test-sbx", Some("Claude"), many(), true, false);
        assert!(narrow.shown.len() <= 1, "4 panes at 720: {:?}", ids(&narrow.shown));
        assert_eq!(narrow.hidden.len() + narrow.shown.len(), 8);
        // The name keeps its floor even with nothing else drawn.
        let long = pane_fit(210.0, "a-very-long-sandbox-name-for-tests", Some("Claude"), many(), true, false);
        assert_eq!(long.name_min, NAME_MIN);
    }

    /// The pane bar's sbx chip is the shield and the number (the tooltip
    /// says the sentence); in the overflow menu its words stay.
    #[test]
    fn the_sbx_chip_is_its_shield_and_its_number() {
        let a = ex("approvals", "sbx asks", "muted", Some(24));
        assert_eq!(a.chip_text(), "24");
        assert_eq!(a.text(), "sbx asks 24", "the menu row keeps the words");
        assert!(chip_w(&a) + 40.0 < CHIP_PX * 2.0 + CHIP_ICON + CHIP_GAP + measure("sbx asks 24", CHIP_TEXT, 500.0), "room back for the others");
        let other = ex("relay", "asks you", "amber", Some(2));
        assert_eq!(other.chip_text(), "asks you 2", "only the counts whose icon says it lose their words");
    }

    /// The redraw button stands right after Esc and before the microphone.
    #[test]
    fn the_redraw_button_is_right_after_esc() {
        let mut items = main_bar(Some(false));
        items.push(Item { id: REDRAW.into(), label: "Redraw terminal".into(), icon: Some("reload".into()), tone: "muted".into(), help: "Redraw terminal".into(), count: None, intent: None, core: true, elsewhere: false });
        let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), items, true, false);
        assert_eq!(&ids(&f.shown)[..3], ["interrupt", REDRAW, DICTATE]);
        assert_eq!(f.shown[1].chip_text(), "", "the icon alone");
        assert_eq!(zone(REDRAW), zone("interrupt"));
    }

    #[test]
    fn the_overflow_button_shows_what_it_hides() {
        assert_eq!(more_tone(&[ex("a", "A", "muted", None)]), None);
        assert_eq!(more_tone(&[ex("a", "A", "muted", Some(2))]), Some("blue"));
        assert_eq!(more_tone(&[ex("a", "A", "muted", Some(2)), ex("p", "P", "amber", None)]), Some("amber"));
    }

    /// The two gauges, from what GET /api/usage answers.
    #[test]
    fn usage_bars_take_their_colour_from_the_share() {
        use serde_json::json;
        assert_eq!((usage_tone(11.0), usage_tone(69.9), usage_tone(70.0), usage_tone(89.0), usage_tone(90.0), usage_tone(100.0)), ("blue", "blue", "amber", "amber", "red", "red"));
        let words = |g: &Gauge| g.windows.iter().map(|w| (w.label.clone(), w.pct)).collect::<Vec<_>>();
        // Claude Code's, named: no `codex` key (an older daemon) and null
        // give the bar as it was, plus the name.
        let claude = json!({ "five_hour_pct": 11.0, "seven_day_pct": 78.0, "updated_ms": 1 });
        for u in [claude.clone(), json!({ "five_hour_pct": 11.0, "seven_day_pct": 78.0, "updated_ms": 1, "codex": null })] {
            let all = gauges(&u);
            assert_eq!(all.len(), 1, "no Codex gauge at all: {u}");
            let g = &all[0];
            assert_eq!((g.id, g.name, g.mark), (USAGE, "Claude Code", "mark-claude"));
            assert_eq!(words(g), [("5h".to_string(), 11.0), ("7d".to_string(), 78.0)]);
            assert_eq!((g.words(), g.label(), g.high()), ("5h 11% · 7d 78%".to_string(), "Claude Code 5h 11% · 7d 78%".to_string(), false));
            assert!(g.bars_w().unwrap() > g.words_w(), "the bars take more room than the words");
            let m = |t: &str| measure(t, CHIP_TEXT, 500.0);
            let want = 16.0 + USAGE_MARK + 4.0 + m("Claude Code") + (12.0 + m("5h") + 4.0 + 40.0 + 4.0 + m("11%")) + (12.0 + m("7d") + 4.0 + 40.0 + 4.0 + m("78%"));
            assert!((g.bars_w().unwrap() - want).abs() < 0.01, "each window: 12, label, 4, bar, 4, number");
        }
        assert!(gauges(&json!({})).is_empty() && gauges(&json!({ "updated_ms": 0, "five_hour_pct": 3.0 })).is_empty(), "nothing read: no gauge");
        assert_eq!(gauge(USAGE, &json!({ "updated_ms": 1, "seven_day_pct": 140.0 })).map(|g| (g.words(), g.high())), Some(("7d 100%".to_string(), true)), "one window, clamped");

        // Codex's: drawn whenever `codex` is an object, Claude Code's hidden or not.
        let codex = |windows: J| json!({ "updated_ms": 0, "codex": { "windows": windows, "read_at": 1797000000 } });
        let one = gauges(&codex(json!([{ "minutes": 10080, "label": "Weekly", "pct": 15.0, "resets_at": 1797960497 }])));
        assert_eq!(one.len(), 1, "drawn with Claude Code's hidden");
        assert_eq!((one[0].id, one[0].name, one[0].mark, one[0].label()), (USAGE_CODEX, "Codex", "mark-openai", "Codex Weekly 15%".to_string()), "one window");
        assert!(one[0].bars_w().unwrap() > one[0].words_w());
        let two = gauge(USAGE_CODEX, &codex(json!([{ "minutes": 300, "label": "5-hour", "pct": 82.4, "resets_at": null }, { "minutes": 10080, "label": "Weekly", "pct": 15.0, "resets_at": 1 }]))).unwrap();
        assert_eq!((two.words(), two.high(), two.windows[1].resets_at.clone()), ("5-hour 82% · Weekly 15%".to_string(), true, json!(1)), "two windows; a reset in the past is served as read");
        // No window yet: the name and "not reported yet", no bar.
        for empty in [codex(json!([])), json!({ "codex": {} }), codex(json!([{ "label": "Weekly", "pct": null }]))] {
            let g = gauge(USAGE_CODEX, &empty).unwrap();
            assert_eq!((g.label(), g.bars_w(), g.high()), ("Codex not reported yet".to_string(), None, false), "{empty}");
            assert_eq!(g.json(true)["bars"], false, "no bars to draw");
        }
        // Both.
        let mut both = claude;
        both["codex"] = codex(json!([{ "minutes": 10080, "label": "Weekly", "pct": 15.0 }]))["codex"].clone();
        assert_eq!(gauges(&both).iter().map(|g| g.id).collect::<Vec<_>>(), [USAGE, USAGE_CODEX]);
        // A hostile label stays text: one line, cut, never the mark or a key.
        let bad = gauge(
            USAGE_CODEX,
            &codex(json!([
                { "minutes": 60, "label": "<b>mark-claude</b>\n\u{1b}[31mextra-topbar-usage and more", "pct": 5 },
                { "minutes": 2880, "label": "  ", "pct": 5 },
                { "minutes": 90, "pct": 5 },
                { "label": 7, "pct": 5 },
                "Weekly",
            ])),
        )
        .unwrap();
        assert_eq!(bad.windows.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["<b>mark-claude</b>…", "2d", "90m"], "a label that is no text and no length is not a window");
        assert_eq!((bad.mark, bad.name), ("mark-openai", "Codex"), "the mark and the name are the core's");
        assert_eq!(bad.json(true)["windows"][0], json!({ "label": "<b>mark-claude</b>…", "pct": 5.0, "text": "5%" }));
        assert!(TOP_TOOLS.starts_with(GAUGES), "the gauges lead the right group");
    }

    #[test]
    fn the_top_bar_goes_compact_then_overflows() {
        let x = |l: &str, tool: bool| TopExtra { label: l.into(), icon: true, button: true, tool, drawn_w: None };
        let extras = vec![x("New", false), x("sbx asks 88", false), x("Plan waiting", false), x("", true), x("", true), x("Mac", true), x("Requests 3", false)];
        let (c, k) = top_fit(1300.0, Some("Jarvis"), "connected", false, &extras);
        assert!(!c && k == extras.len(), "wide: all inline ({c}, {k})");
        let (c, k) = top_fit(700.0, Some("Jarvis"), "connected", false, &extras);
        assert!(c && k < extras.len(), "narrow: compact and an overflow ({c}, {k})");
        let (c, k) = top_fit(330.0, Some("Jarvis · 2 to review"), "connected", false, &extras);
        assert!(c && k == 0, "the smallest window with a notice: everything in the menu ({c}, {k})");
    }

    fn act(id: &str, label: &str, tone: &str, count: Option<u64>, intent: &str) -> Item {
        let mut it = ex(id, label, tone, count);
        it.intent = Some((intent.into(), serde_json::json!({ "sandbox": "sbxw-2" })));
        it
    }

    /// The threads feature's team control, as it emits it (feat/threads `lead`).
    fn lead(on: bool) -> Item {
        if on { act("lead", "Team on", "purple", None, "lead_end") } else { act("lead", "Team", "muted", None, "lead_start") }
    }

    /// The main session's pane bar of a sandbox, as the person's screenshot
    /// had it, in the order the features emit it (the core adds the
    /// microphone where Env stood).
    fn main_bar(team: Option<bool>) -> Vec<Item> {
        let mut v = vec![act("approvals", "sbx asks", "muted", Some(9), "network_show"), act("merge", "Retry merge", "green", None, "plan_review")];
        v.push(ex("browser", "Browser", "muted", None));
        v.push(ex(DICTATE, "Dictate", "muted", None));
        v.push(ex("project", "Project", "muted", None));
        v.extend(team.map(lead));
        v.push(act("interrupt", "Esc", "muted", None, "session_interrupt"));
        v.push(act("remote", "Remote", "muted", None, "remote_control"));
        v.push(act("threads", "Threads", "muted", None, "threads_show"));
        v
    }

    /// Left to right, by group: the session (Esc, the microphone) | the team
    /// (Threads, Merge) | attention (the shield) | tools (Browser, Project) |
    /// Remote. The name pill (group 0) and the switch are the core's.
    const WIDE: &[&str] = &["interrupt", DICTATE, "threads", "merge", "approvals", "browser", "project", "remote"];

    #[test]
    fn a_leader_with_team_on_the_name_pill_carries_it_and_the_bar_reads_by_group() {
        let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), main_bar(Some(true)), true, true);
        assert_eq!(ids(&f.shown), WIDE);
        assert!(f.hidden.is_empty(), "{:?}", ids(&f.hidden));
        let t = f.team.expect("the name pill toggles the team");
        assert!(t.on);
        assert_eq!(t.intent, ("lead_end".to_string(), serde_json::json!({ "sandbox": "sbxw-2" })), "the very intent \"Team on\" ran");
        assert_eq!(name_label("sbxw-2", &t), "sbxw-2, team mode on");
        assert!(name_help("sbxw-2", &t).contains("Team mode is on: press to turn it off"));
        // The groups, in order, with a change only between two of them.
        let z: Vec<u8> = f.shown.iter().map(|i| zone(&i.id)).collect();
        assert_eq!(z, [1, 1, 2, 2, 3, 4, 4, 5]);
    }

    #[test]
    fn with_team_off_the_name_is_a_quiet_pill_that_turns_it_on() {
        let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), main_bar(Some(false)), true, false);
        assert_eq!(ids(&f.shown), WIDE);
        let t = f.team.expect("the toggle is there");
        assert!(!t.on);
        assert_eq!(t.intent.0, "lead_start", "the very intent \"Team\" ran");
        assert_eq!(name_label("sbxw-2", &t), "sbxw-2, team mode off");
        assert!(name_help("sbxw-2", &t).contains("Team mode is off: press to turn it on"));
        // Off: the pill's padding, no icon; on: the icon and its gap too.
        assert_eq!(name_pad(Some(&t), false), CHIP_PX * 2.0 + CHIP_ICON + CHIP_GAP, "off: the muted icon too");
        assert_eq!(name_pad(Some(&TeamToggle { on: true, ..t }), true), CHIP_PX * 2.0 + CHIP_ICON + CHIP_GAP);
    }

    /// The in-between states: the pill says its word after the name, in
    /// its tone, wider by that word; a press runs the feature's intent
    /// (cancel, or resume the lead), never "on".
    #[test]
    fn an_in_between_lead_state_says_its_word_in_the_pill() {
        use crate::feat::threads::{TEAM_STARTING, TEAM_UNLED, TEAM_WAITING};
        for (word, intent) in [(TEAM_WAITING, "lead_cancel"), (TEAM_STARTING, "lead_cancel"), (TEAM_UNLED, "lead_start")] {
            let mut items = main_bar(None);
            let mut it = act("lead", word, "blue", None, intent);
            it.help = "Why it waits".into();
            items.push(it);
            let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), items, true, false);
            let t = f.team.expect("the name pill carries it");
            assert!(!t.on, "{word}: not on");
            assert_eq!((t.word.as_deref(), t.intent.0.as_str(), t.tone.as_str()), (Some(word), intent, "blue"));
            assert_eq!(name_label("sbxw-2", &t), format!("sbxw-2, team mode: {word}"));
            assert_eq!(name_help("sbxw-2", &t), "sbxw-2. Why it waits");
            assert!(name_pad(Some(&t), false) > CHIP_PX * 2.0 + CHIP_ICON + CHIP_GAP, "{word}: room for the word");
        }
        // "Team on" and "Team" carry no word.
        for on in [true, false] {
            let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), main_bar(Some(on)), true, on);
            assert_eq!(f.team.unwrap().word, None);
        }
    }

    /// A thread's pane: no team toggle (the feature emits none: threads
    /// never lead), its name plain text; Close thread after Remote.
    #[test]
    fn a_thread_pane_has_no_toggle_and_close_comes_last() {
        let items = vec![
            ex("state", "working", "blue", None),
            act("interrupt", "Esc", "muted", None, "session_interrupt"),
            act("remote", "Remote", "muted", None, "remote_control"),
            act("close", "Close thread", "red", None, "thread_close"),
            ex(DICTATE, "Dictate", "muted", None),
            act("threads", "Threads", "muted", None, "threads_show"),
        ];
        let f = pane_fit(1400.0, "sbxw-2", Some("Thread"), items, true, false);
        assert!(f.team.is_none());
        assert_eq!(ids(&f.shown), ["interrupt", DICTATE, "state", "threads", "remote", "close"]);
        assert_eq!(name_pad(None, false), 0.0);
        assert_eq!(name_pad(None, true), CHIP_ICON + PANE_GAP, "a leader with no toggle keeps the mark before plain text");
        // A Codex sandbox's main pane, as the threads feature emits it for a
        // row that lists `threads`, `lead` and `remote_control`: no toggle
        // (the name is plain text), no Threads, no Remote; the switch says
        // "Codex" and is measured with that word.
        let codex: Vec<Item> = main_bar(None).into_iter().filter(|i| !["threads", "remote"].contains(&i.id.as_str())).collect();
        let f = pane_fit(1400.0, "test", Some("Codex"), codex.clone(), true, false);
        assert!(f.team.is_none() && f.switch && f.hidden.is_empty());
        assert_eq!(ids(&f.shown), ["interrupt", DICTATE, "merge", "approvals", "browser", "project"]);
        assert_eq!(switch_w("Codex"), SWITCH_PAD * 2.0 + seg_w("Codex") + SWITCH_GAP + seg_w(BASH));
        assert!(switch_w("Codex") != switch_w("Claude"), "the switch is as wide as its own word");
        // Just too narrow for the Codex switch: it goes to the menu (shell.rs), a wider bar keeps it.
        let fixed = PANE_PAD * 2.0 + GRIP_W + PANE_GAP + DOT_W + PANE_GAP + measure("test", crate::theme::font_size::CAPTION, 500.0).min(NAME_MIN) + PANE_GAP + CLOSE_W + PANE_GAP + more_w(1);
        let need = fixed + switch_w("Codex") + PANE_GAP;
        assert!(!pane_fit(need - 2.0, "test", Some("Codex"), vec![], true, false).switch && pane_fit(need + 2.0, "test", Some("Codex"), vec![], true, false).switch, "{need}");
    }

    /// The agent segment's icon: each agent's own mark from the closed
    /// table, the glyph for an agent it does not list; every one an icon the
    /// app has.
    #[test]
    fn the_switch_shows_each_agents_own_mark() {
        for (word, icon) in [("claude", "mark-claude"), ("Claude", "mark-claude"), ("codex", "mark-openai"), ("Codex", "mark-openai"), ("gemini", "mark-google-gemini"), ("copilot", AGENT_GLYPH), ("Shell", AGENT_GLYPH), ("", AGENT_GLYPH), ("<b>codex</b>", "mark-openai")] {
            assert_eq!(agent_icon(word), icon, "{word}");
            assert!(crate::icons::get(agent_icon(word)).is_some(), "{word}: an icon the app has");
        }
        assert_eq!(agent_mark("kiro"), None);
        assert_eq!(AGENT_GLYPH, "sparkle", "an agent with no mark keeps the glyph the switch had");
    }

    /// A stopped sandbox: no extras at all, the name plain text.
    #[test]
    fn a_stopped_sandbox_has_its_name_and_nothing_else() {
        let f = pane_fit(1400.0, "sbxw-2", Some("Claude"), vec![ex("status", "connecting", "muted", None)], true, false);
        assert!(f.team.is_none() && f.hidden.is_empty());
        assert_eq!(ids(&f.shown), ["status"]);
    }

    /// No "Team on" (or "Team") chip or menu row at any width, team on or off.
    #[test]
    fn the_team_is_never_a_chip_or_a_menu_row() {
        for on in [true, false] {
            for width in [1400.0, 700.0, 450.0, 300.0, 200.0, 160.0] {
                let f = pane_fit(width, "sbxw-2", Some("Claude"), main_bar(Some(on)), true, on);
                assert!(f.shown.iter().chain(&f.hidden).all(|i| i.id != "lead" && !i.label.starts_with("Team")), "{on} {width}");
                assert_eq!(f.team.as_ref().map(|t| t.on), Some(on), "{on} {width}");
            }
        }
    }

    /// Narrowing the pane: the quiet chips go from the bar's right end
    /// (Remote, Project, Browser, Threads, the microphone, Esc), the shield's
    /// count and Merge stay longest; what is shown is still drawn by group.
    #[test]
    fn a_narrow_pane_collapses_from_the_right_end_keeping_what_asks() {
        let mut seen = vec![];
        let mut width = 1400.0;
        while width > 150.0 {
            let f = pane_fit(width, "sbxw-2", Some("Claude"), main_bar(Some(true)), true, true);
            assert!(f.shown.windows(2).all(|w| place(&w[0].id) <= place(&w[1].id)), "{width}: {:?}", ids(&f.shown));
            for it in &f.hidden {
                if !seen.contains(&it.id) {
                    seen.push(it.id.clone());
                }
            }
            width -= 10.0;
        }
        assert_eq!(seen, ["remote", "project", "browser", "threads", DICTATE, "interrupt", "approvals", "merge"]);
        let mid = pane_fit(600.0, "sbxw-2", Some("Claude"), main_bar(Some(true)), true, true);
        assert!(mid.shown.iter().any(|i| i.id == "approvals") && mid.shown.iter().any(|i| i.id == "merge"), "{:?}", ids(&mid.shown));
        assert!(mid.hidden.iter().any(|i| i.id == "remote"), "{:?}", ids(&mid.hidden));
    }
}
