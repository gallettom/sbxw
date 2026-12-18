-- The sandbox list. Built in; a copy at
-- ~/.sbxw/desktop/screens/sandboxes.luau replaces it and reloads on save.
--
-- A row says its sandbox's state in a word, first on its second line, in
-- the state's colour (the colour is never alone):
--   wants you  amber, semibold, and an amber target where the ⋯ rests
--              (the only state that draws the eye)
--   working    blue
--   running    grey                           (running and idle; a stop button)
--   starting…  grey                           (any state in progress; no button)
--   stopped    grey                           (a start button and a remove)
--   failed     red                            (unreachable, or a state sbx calls an error)
--   usage limit, rate limited, API error, limit reset
--              red, semibold                  (its agent's last turn ended on an
--              API error; the reset in the model's place, the reason in the tooltip)
-- The dot that stood before the name said the same as the word, and went;
-- so did the rail the rows had (a 3 pt bar per state) and the notch. The
-- name and the word start at one x. A session line says its state by one
-- dot (state_dot), not a word.
-- Line 1: the name (it truncates; nothing is drawn over it), the network
-- count as a bubble (blue: hosts sbx refused; amber: sbx holds something for
-- you), the pane chip (P1), the ⋯ menu (shown on hover, keyboard focus and
-- the selected row; it keeps its room). Line 2: the state word (or, when a
-- request wants you, its own words: "asks you 1"), the model the session
-- runs ("opus 5.5"; the agent's name when none is reported), the text badges
-- that fit whole, and two buttons one text line tall: + (the agent's terminal
-- in a new pane; a stopped sandbox starts) and start or stop. The buttons,
-- like the ⋯, show on hover, keyboard focus and the selected row, and keep
-- their room at rest (nothing moves when they show); Space and the ⋯ menu
-- do the same from the keyboard.
--
-- The tree (branch): no ground around a group or a sandbox. A group's
-- sandboxes hang from a thin line in its colour under its chevron, a
-- sandbox's sessions from a line in its own colour (the accent with no
-- group) under its sessions' chevron; an elbow to each, a rounded corner at
-- the last. A sandbox in a group keeps the tree's lead column
-- (theme.tree.lead) for its group's line; one out of a group hangs from
-- nothing and keeps no tree column, only the focus ring's room
-- (theme.tree.inset): its row's ground starts where the title's word does,
-- its ring on the filter field's edge. Rows of one kind start at one x; a
-- session line: its elbow, its dot, its text.
--
-- Keys: row-<name>, start-<name>, stop-<name>, remove-<name> (stopped only), add-<name>, model-<name>,
-- pane-of-<name>; the row's menu extra-sandbox-<name> (its list
-- extra-sandbox-<name>-list), whose items are keyed as the inline extras
-- were: extra-sandbox-<name>-<id> (network, threads, more, ...), plus
-- extra-sandbox-<name>-bash (open a shell), -spare (open in a new pane),
-- -start, -stop; a badge or the bubble keeps its extra's key when it shows
-- inline; more-<name> is the "+N" of badges that did not fit.
-- Sessions: sessions-<name> (the disclosure line), sessions-block-<name>,
-- extra-row-<name>-<id> (a line), session-add-<name>-<id> (its "+": a new
-- pane), line-dot-<name>-<id> (a line's state dot), wants-mark-<name> (the
-- row's amber target). The focused pane's sandbox row and session line rest
-- on the hover ground with their pane chip.
-- Groups: block-<label> (the group), group-<label> (its head); block-ungrouped (the rest). All on the sidebar's ground.
-- What opens and shuts (a group, a sandbox's sessions) folds: its height
-- glides over 0.18 s and its lines fade (docs/screens.md, `folds`).
--
-- Keyboard: Up and Down move between rows, Enter opens the terminal, Space
-- starts or stops.
--
-- GUI mode (Sessions is the base view, data.app.base == "monitor"): the list
-- is the list of conversations. A row's press (and Enter) shows its sandbox's
-- most urgent session (monitor_select {sandbox}), a session line's shows that
-- session (monitor_select {key}); the row or line of the conversation shown
-- is marked selected; each line adds its last status pill and its age; the
-- ended ones fold into "Ended (n)" (sessions-ended-<name>); "Needs you N"
-- (sidebar-next) under the filter goes to the next that needs you; Leads only
-- keeps the lines of the team leaders. From data.monitor_side (the monitor
-- feature's, model.rs `side`). In TUI mode the presses open terminals as
-- above. The other controls (⋯, +, start, stop, remove) are the same in both.
-- Its keys: sidebar-next, sessions-ended-<name>, line-pill-<name>-<id>,
-- line-age-<name>-<id>, side-line-<card key> (a session no line stands for).
-- The conversation shown is its line's (or row's) selected ground.

local function basename(path)
  return (path:gsub("/+$", ""):match("([^/]+)$")) or path
end

local function groups(list)
  local chats, by_ws, order, other = {}, {}, {}, {}
  for _, sb in ipairs(list) do
    if sb.chat then
      table.insert(chats, sb)
    elseif sb.workspace and sb.workspace ~= "" then
      if not by_ws[sb.workspace] then
        by_ws[sb.workspace] = {}
        table.insert(order, sb.workspace)
      end
      table.insert(by_ws[sb.workspace], sb)
    else
      table.insert(other, sb)
    end
  end
  table.sort(order, function(a, b) return basename(a) < basename(b) end)
  local out = {}
  if #chats > 0 then table.insert(out, { label = "Chats", items = chats, color = chats[1].name }) end
  for _, ws in ipairs(order) do
    -- A workspace with one sandbox is not a group in the web UI either.
    if #by_ws[ws] > 1 then
      table.insert(out, { label = basename(ws), help = ws, items = by_ws[ws], color = by_ws[ws][1].name })
    else
      table.insert(other, by_ws[ws][1])
    end
  end
  if #other > 0 then table.insert(out, { label = nil, items = other }) end
  return out
end

-- The panes whose chip a drawn session line carries, by sandbox (filled
-- by session_line, before the sandbox's row is built).
local line_chips = {}

-- The pane a sandbox's row names with its chip: the first that shows it
-- and whose session no drawn line stands for (a chip is drawn once, on the
-- line of the session its pane shows; on the row only when no line is
-- drawn for it: one session, its lines folded, or Leads only).
local function in_pane(app, name)
  local on_lines = line_chips[name] or {}
  for _, p in ipairs(app.panes) do
    if p.sandbox == name and not on_lines[p.index] then return p.index end
  end
  return nil
end

-- Whether pane `index` shows a shell rather than the agent (a prompt glyph
-- beside its "P<n>", so two panes of one sandbox are told apart).
local function pane_is_bash(app, index)
  for _, p in ipairs(app.panes or {}) do
    if p.index == index then return p.mode == "bash" end
  end
  return false
end

-- The focused pane, as the list marks it: its sandbox's row and, under it,
-- the session line it shows, in the pane's own colour (its sandbox's group
-- colour, `app.groups`, as the pane's border and top line take it; else the
-- accent, the focused pane's border without a group). Read from
-- data.app.panes (the core's one record of focus, `focused` on one pane),
-- never kept here. A pane with no sandbox lights no row.
local function lit_of(app)
  for _, p in ipairs(app.panes or {}) do
    if p.focused and p.sandbox then
      return { sandbox = p.sandbox, thread = p.thread, color = (app.groups or {})[p.sandbox] or "accent" }
    end
  end
  return nil
end
-- Filled by render: the focused pane's (lit_of), for the rows and lines.
-- None in GUI mode: no terminal shows there.
local lit = nil

-- Filled by render: GUI mode (Sessions is the base view), and then what the
-- monitor feature hands the list (data.monitor_side: the session shown, the
-- cards by line, how many need you); Leads only's leaders while it is on.
local gui = false
local side = nil
local leaders = nil
-- Filled by render: the sandboxes' group colours (data.app.groups).
local colors_now = {}

-- The card a session line stands for in GUI mode, or nil.
local function card_of(sb, id)
  return side and ((side.lines or {})[sb] or {})[id] or nil
end

-- The conversation shown: its sandbox, and the id of the line that stands
-- for it (a thread's name, `main`, or a card key for the others).
local function shown_of()
  local s = side and side.shown
  if type(s) ~= "table" then return nil, nil end
  return s.sandbox, s.id
end

-- Leads only in GUI mode: this sandbox's session lines are hidden (it leads no team).
local function led_out(name)
  if not leaders then return false end
  for _, l in ipairs(leaders) do
    if l == name then return false end
  end
  return true
end

-- Features' extras on a row (data.app.extras.sandboxes[name]): the intent of
-- each by "<sandbox>\n<id>", for the actions (filled by render).
local extra_intents = {}
-- The threads a session line offers to close (a thread with no live
-- session), by "<sandbox>\n<thread>": only these can raise thread_close
-- (filled by render).
local closable = {}
-- Each row's status (for Space, which starts or stops it) and the create
-- feature's "New" intent (the empty list's action), filled by render.
local statuses = {}
-- The rows sbx lists as unusable (filled by render): Space and the menu's
-- other entries do nothing on them.
local unusable_rows = {}
local new_intent = nil

local function extras(sb, app)
  return ((app.extras or {}).sandboxes or {})[sb.name] or {}
end

-- What a counted extra says as a text badge (the words the pane bars use).
local function badge_text(e)
  local n = e.count
  if e.id == "approvals" then return "sbx asks " .. (n or "") end
  if e.id == "relay" then return "asks you " .. (n or "") end
  if e.id == "threads" then return n and (n .. (n == 1 and " thread" or " threads")) or "threads" end
  if e.id == "kit-add" and n then return n .. (n == 1 and " kit waits" or " kits wait") end
  local label = e.label or ""
  if n then label = (label ~= "" and (label .. " ") or "") .. tostring(n) end
  return label
end

-- The row's state: its word, the rail's tone and shape.
local function state_of(sb, data)
  -- sbx lists it as unusable: the daemon's sentence is the word's tooltip.
  if sb.unusable then return { word = "unusable", tone = "red", shape = "broken", why = type(sb.unusable_why) == "string" and sb.unusable_why or "sbx lists it as unusable" } end
  if sb.unreachable_since then return { word = "unreachable", tone = "red", shape = "broken" } end
  local st = sb.status
  if st == "stopped" then return { word = "stopped", tone = "muted", shape = "hollow" } end
  if st ~= "running" then
    if string.find(st, "…$") or string.find(st, "%.%.%.$") or string.find(st, "ing$") then
      return { word = st, tone = "muted", shape = "dashed" }
    end
    return { word = st, tone = "red", shape = "broken" }
  end
  local wants, working = false, false
  for _, s in ipairs(data.sessions or {}) do
    if s.sandbox == sb.name then
      -- A session that reports turns only (`reports` "turns", a Codex
      -- session) is working or idle: it has no question to want you for.
      if s.state == "attention" and s.reports ~= "turns" then wants = true elseif s.state == "working" then working = true end
    end
  end
  for _, e in ipairs(extras(sb, data.app)) do
    if e.tone == "amber" and e.id ~= "codemap" then wants = true end
  end
  if wants then return { word = "wants you", tone = "amber", shape = "notch" } end
  if working then return { word = "working", tone = "blue", shape = "dashed" } end
  -- Its main session's last turn ended on a usage limit or another API
  -- error: said in place of "running", the reset in the model's place, the
  -- rest in the tooltip (the core's `app.stops`, scope.rs `stops_json`).
  local stop = (data.app.stops or {})[sb.name]
  if stop then return { word = stop.word, tone = "red", shape = "broken", help = stop.help, left = stop.left } end
  return { word = "running", tone = "green", shape = "solid" }
end

-- A session's state, one mark (docs/screens.md, the sidebar's session
-- lines): a dot whose colour AND shape say it, so it reads without colour.
--   working, starting  blue, filled, pulsing slowly (the one motion at rest;
--                      whole under reduced motion)
--   wants you          amber, a ring around a disc, larger: the one that
--                      must catch the eye; steady
--   idle (running)     green, filled, steady
--   stopped            grey, a ring
--   failed             red, a ring with a quarter cut away (its word stays)
--   done               a grey check
-- The word is not drawn beside it (but failed's): it is in the line's help.
local function state_dot(word, tone, key)
  if word == "done" then return icon{ "check", size = 12, color = "text-muted", key = key } end
  if tone == "amber" or word == "wants you" then return dot{ tone = "amber", shape = "target", key = key } end
  if word == "working" or word == "starting" then return dot{ tone = "blue", pulse = true, key = key } end
  if tone == "red" or word == "failed" then return dot{ tone = "red", shape = "broken", key = key } end
  if word == "stopped" then return dot{ tone = "neutral", shape = "ring", key = key } end
  return dot{ tone = "green", key = key }
end

-- The tree: what belongs together hangs from one thin line in its colour
-- (the group's; a sandbox with no group, the accent), down the left of its
-- children, a short elbow to each, a rounded corner closing it at the last
-- (theme.tree). Two levels: a group's sandboxes, a sandbox's sessions.
-- `child` is drawn after a lead column `theme.tree.lead` wide, the line at
-- `x` in it, the elbow at `y` from the child's top (its first line's
-- middle). The lines are marks, out of the flow: nothing moves.
local TREE = theme.tree or { line = 1.5, elbow = 6, lead = 16, inset = 4 }
-- The sidebar's padding, each side (theme.layout.sidebar_pad).
local PAD = (theme.layout or {}).sidebar_pad or 12
-- The column before the sandbox being drawn: the tree's lead in a group,
-- out of one only the focus ring's room (theme.tree.inset; sandbox_rows
-- sets it before its row and its sessions).
local hang = 0
-- The amber target is 4 pt wider than a dot (12 against 8, both centred
-- in the 12 pt mark column): its elbow ends 2 pt sooner.
local TARGET_SHORT = 2
local function branch(child, color, last, y, x, key, short)
  -- `short`: the elbow stops that much sooner, so a larger mark after it
  -- (the amber target) keeps the same clear gap from it as a dot does.
  local lw, r = TREE.line, TREE.elbow
  local lead = TREE.lead - (short or 0)
  local parts = { w = TREE.lead, h = "full" }
  if last then
    local pts = { x, 0, x, y - r }
    for i = 1, 6 do
      local a = math.pi - (math.pi / 2) * i / 6
      table.insert(pts, x + r + r * math.cos(a))
      table.insert(pts, y - r + r * math.sin(a))
    end
    table.insert(pts, lead)
    table.insert(pts, y)
    table.insert(parts, column{ pin = { left = 0, top = 0 }, w = TREE.lead, h = y + lw, paint = { strokes = { { points = pts, width = lw, color = color } } } })
  else
    table.insert(parts, column{ pin = { left = x - lw / 2, top = 0, bottom = 0 }, w = lw, fill = color })
    table.insert(parts, column{ pin = { left = x, top = y - lw / 2 }, w = lead - x, h = lw, fill = color })
  end
  return row{ key = key, w = "full", gap = 0, align = "stretch", column(parts), column{ grow = 1, min_w = 0, child } }
end

-- About how wide a text is at 12 pt: 0.6 em a character. Inter's average is
-- narrower, so this counts high and what is judged to fit does (a name's
-- `truncate` is the net under the rest).
local function est(t)
  return (utf8.len(t) or #t) * 7.2
end

local word_color = { amber = "amber", blue = "blue", red = "red-text", green = "text-muted", muted = "text-muted" }

-- The model a session runs, short and lower case like the state word beside
-- it: "opus 5.5" from `model_name` "Opus 5.5" or from the id
-- "claude-opus-5-5" (vendor and "claude-" dropped, the family, then the
-- version's numbers joined by dots; a date suffix dropped). Another vendor's
-- id is shown as it is, less its vendor prefix. Nil when nothing is known.
local function short_model(id)
  if not id or id == "" then return nil end
  local m = string.lower(id)
  m = m:gsub("%[.-%]$", ""):gsub("^.*/", ""):gsub("^[%a]+%.anthropic%.", ""):gsub("^anthropic%.", "")
  m = m:gsub("%-v%d+:%d+$", ""):gsub("%-%d%d%d%d%d%d%d%d$", "")
  if string.sub(m, 1, 7) == "claude-" then
    local family, nums = nil, {}
    for part in string.gmatch(string.sub(m, 8), "[^%-]+") do
      if string.match(part, "^%d+$") then table.insert(nums, part)
      elseif not family then family = part end
    end
    if family then
      return #nums > 0 and (family .. " " .. table.concat(nums, ".")) or family
    end
  end
  return m
end

-- Who makes a model, as a text colour token: a separate axis from the
-- colour by meaning (docs/screens.md, "Vendor colours"), never a fill, never
-- bold. From the model's id or name (any case), else the agent's name.
-- Unknown: nil (the line's muted text, as before).
local VENDORS = {
  { "vendor-anthropic", { "claude", "anthropic", "opus", "sonnet", "haiku", "fable", "mythos" } },
  { "vendor-openai", { "openai", "chatgpt", "gpt", "codex" } },
  { "vendor-google", { "gemini", "google" } },
}
local VENDOR_NAMES = { ["vendor-anthropic"] = "Anthropic", ["vendor-openai"] = "OpenAI", ["vendor-google"] = "Google" }

local function vendor_of(model, agent)
  for _, v in ipairs({ model or "", agent or "" }) do
    local m = string.lower(v)
    if m ~= "" then
      for _, row in ipairs(VENDORS) do
        for _, w in ipairs(row[2]) do
          if string.find(m, w, 1, true) then return row[1] end
        end
      end
      -- OpenAI's o-series: "o3", "o4-mini", "openai/o1".
      if string.match(m, "^o%d") or string.match(m, "[/%s]o%d") then return "vendor-openai" end
    end
  end
  return nil
end

-- What the row says runs in the sandbox: its model (the sandbox's main
-- session's, from GET /api/sandboxes or the session), else the agent's name.
-- Returns the words, the tooltip (the full id, and its maker) and the
-- vendor's colour token (nil when unknown).
local function model_of(sb, data)
  local name, id = sb.model_name, sb.model
  if not name and not id then
    for _, s in ipairs(data.sessions or {}) do
      if s.sandbox == sb.name and not s.thread then name, id = s.model_name, s.model end
    end
  end
  local words = (name and name ~= "" and string.lower(name)) or short_model(id)
  local vendor = vendor_of(id or name, sb.agent)
  local by = vendor and (", by " .. VENDOR_NAMES[vendor]) or ""
  -- The agent's word: the row's label when it has one ("Codex" rather than
  -- "codex"), as text; sbx's word otherwise (an older daemon).
  local agent = (type(sb.agent_label) == "string" and sb.agent_label ~= "") and sb.agent_label or sb.agent
  if not words then return agent or "", (agent or "") .. " (model not reported)" .. by, vendor end
  return words, (agent or "agent") .. ": " .. (id or name) .. by, vendor
end

-- The thread a session report stands for: its `thread`, else the worktree
-- its cwd is in (/.sbxw-worktrees/<name>, a team's own excluded); nil for
-- the main checkout's.
local function thread_name(s)
  local th = s.thread
  if th == nil or th == "" then
    th = s.cwd and string.match(s.cwd, "/%.sbxw%-worktrees/([^/]+)") or nil
    if th and string.sub(th, 1, 5) == "team-" then th = nil end
  end
  return th
end

-- The session report a line stands for (GET /api/sessions): of that
-- sandbox and thread ("main": the main checkout's), a live one before an
-- exited one, then the latest.
local function session_of(data, sandbox, id)
  local best, best_live, best_ts = nil, false, -1
  for _, s in ipairs(data.sessions or {}) do
    if s.sandbox == sandbox and (thread_name(s) or "main") == id then
      local live, ts = s.state ~= "exited", tonumber(s.ts) or 0
      if best == nil or (live and not best_live) or (live == best_live and ts > best_ts) then
        best, best_live, best_ts = s, live, ts
      end
    end
  end
  return best
end

-- Agent-made text, as data, on one line: control characters (a newline, a
-- tab) become spaces, runs of spaces one; at most `max` characters. Nil
-- when nothing is left. Drawn as plain text: never markup, never pills.
local function one_line(t, max)
  if type(t) ~= "string" then return nil end
  t = (string.gsub(t, "%c", " "))
  t = (string.gsub(t, "%s+", " "))
  t = (string.gsub(t, "^ ", ""))
  t = (string.gsub(t, " $", ""))
  if t == "" then return nil end
  local n = utf8.len(t)
  if not n then return string.sub(t, 1, max) end
  if n > max then t = string.sub(t, 1, utf8.offset(t, max + 1) - 1) .. "…" end
  return t
end

-- What a session is about: its title (what Claude Code lists in /resume,
-- one line, 120 characters at most), else the last thing the person typed
-- in it (never what another session sent it); nil with neither. Second:
-- true when the words are the person's input, not a title.
local function title_of(s)
  if not s then return nil, false end
  local t = one_line(s.title, 120)
  if t then return t, false end
  if s.last_input_from == "person" then
    local typed = one_line(s.last_input, 120)
    if typed then return typed, true end
  end
  return nil, false
end

-- The head a session line always shows of its main text (its title, else
-- its name or path): about six characters, or the whole text when shorter.
-- What gives way first, in a narrow sidebar: the room a "+" or × keeps at
-- rest (it then lies over the end of the text, on the line's face, only
-- when shown: nothing moves), then the state word (the mark and its colour
-- still say the state, the help has the word).
local HEAD = 48

-- The mark of the agent a sandbox runs (icons.rs), with who makes it: from
-- the agent's name, else, when none is named, from the model's maker. An
-- agent this list cannot place gets none, never a wrong one.
local AGENT_MARKS = {
  { "claude", "mark-claude", "Claude Code, by Anthropic" },
  { "codex", "mark-openai", "Codex, by OpenAI" },
  { "gemini", "mark-google-gemini", "Gemini CLI, by Google" },
}
local VENDOR_MARKS = {
  ["vendor-anthropic"] = { "mark-claude", "A Claude model, by Anthropic" },
  ["vendor-openai"] = { "mark-openai", "A model by OpenAI" },
  ["vendor-google"] = { "mark-google-gemini", "A Gemini model, by Google" },
}
local function agent_mark(sb, vendor)
  local a = string.lower(sb.agent or "")
  if a == "" then
    local v = vendor and VENDOR_MARKS[vendor]
    if v then return v[1], v[2] end
    return nil, nil
  end
  for _, k in ipairs(AGENT_MARKS) do
    if string.find(a, k[1], 1, true) then return k[2], k[3] end
  end
  return nil, nil
end

-- The sandbox's network count as a bubble on the name's line: blue while
-- sbx only reports hosts it refused, amber when it holds something until
-- the person decides. Its tooltip says which.
local function bubble_help(name, e)
  local n = e.count or 0
  local what = n == 1 and "1 network request" or (n .. " network requests")
  if e.tone == "amber" then
    return what .. " for " .. name .. ": sbx holds something until you decide. Opens the Network panel on " .. name .. "'s requests"
  end
  return what .. " sbx refused for " .. name .. " (nothing waits on them). Opens the Network panel on " .. name .. "'s requests"
end

-- Short menu labels, verb first; the feature's long sentence is the tooltip.
local SHORT = { approvals = "Network requests", network = "Network", relay = "Requests",
  more = "Manage…", threads = "Threads and plans", ["kit-add"] = "Approve kits", codemap = "Code map" }

-- An extra's name in the row's menu: a short label, its count in brackets.
local function menu_label(e)
  local l = SHORT[e.id]
  if not l then
    l = e.label or ""
    if l == "" or utf8.len(l) == 1 or l == "⑂" then
      l = string.match(e.help or "", "^([^:]+)") or e.id
    end
  end
  if e.count then l = l .. " (" .. e.count .. ")" end
  return l
end

local function item(sb, app, data, ncolor)
  local name = sb.name
  local selected = app.selected == name
  if gui and side and side.shown then
    -- The conversation shown marks its row, unless one of its session lines stands for it.
    local ssb, sid = shown_of()
    local line = false
    for _, e in ipairs(((app.extras or {}).rows or {})[name] or {}) do
      if e.id == sid then line = true end
    end
    for _, o in ipairs(((side.others or {})[name]) or {}) do
      if o.key == sid then line = true end
    end
    selected = ssb == name and not line
  end
  local pane = in_pane(app, name)
  local running = sb.status == "running"
  local busy = sb.status ~= "running" and sb.status ~= "stopped"
  local st = state_of(sb, data)
  statuses[name] = sb.status
  unusable_rows[name] = sb.unusable == true or nil
  local model, model_help, model_vendor = model_of(sb, data)
  -- The agent's mark, at rest in the room the row's buttons keep.
  local mark, mark_help = agent_mark(sb, model_vendor)
  -- One session shown (no session lines under the row): its title, else
  -- what the person last typed in it. Agent-made words: data.
  local solo, solo_typed = nil, false
  if #(((app.extras or {}).rows or {})[name] or {}) == 0 and #((gui and side and (side.others or {})[name]) or {}) == 0 then
    solo, solo_typed = title_of(session_of(data, name, "main"))
  end

  -- Unusable (sbx 0.57 lists it so): nothing opens or starts it. Its row
  -- offers a rescue (save it as a template) and Remove, nothing else; the
  -- core refuses to open or start it whatever a screen asks.
  local unusable = sb.unusable == true
  local menu_items = {}
  if running and not unusable then
    table.insert(menu_items, { id = "bash", label = "Open shell", icon = "terminal", tone = "green", help = "A bash shell in " .. name .. ", in a new pane" })
  end
  if not unusable then
    table.insert(menu_items, { id = "spare", label = "Open in new pane", icon = "plus", tone = "green", help = "The agent's terminal in a new pane" .. (running and "" or " (starts " .. name .. ")") })
  end
  -- Line 2's text badges: what needs reading (amber first, then counts).
  -- The network count is the name line's bubble instead.
  local wants, counts, approvals = {}, {}, nil
  local go, manage = {}, {}
  for _, e in ipairs(unusable and {} or extras(sb, app)) do
    if e.intent then extra_intents[name .. "\n" .. e.id] = e.intent end
    if e.id == "approvals" then approvals = e
    elseif e.tone == "amber" then table.insert(wants, e) elseif e.count then table.insert(counts, e) end
    if e.intent then
      -- Colour by meaning: what it goes to is blue, what waits for you amber.
      local tone = (e.tone == "amber" and e.id ~= "codemap") and "amber" or (e.id ~= "more" and "blue" or nil)
      local it = { id = e.id, label = menu_label(e), help = e.help, tone = tone, icon = e.icon or (e.id == "threads" and "threads") or (e.id == "approvals" and "shield") or (e.id == "relay" and "ask") or nil }
      if e.id == "more" then table.insert(manage, it) else table.insert(go, it) end
    end
  end
  -- Three groups, a line between: open things, go to what it has (network,
  -- requests, threads), manage it; then start or stop on its own.
  for _, group in ipairs({ go, manage }) do
    if #group > 0 then
      table.insert(menu_items, { divider = true })
      for _, it in ipairs(group) do table.insert(menu_items, it) end
    end
  end
  if unusable then
    table.insert(menu_items, { id = "save-template", label = "Save as template…", icon = "copy", help = "Keep what is in " .. name .. " as a template, before removing it" })
    table.insert(menu_items, { id = "remove", label = "Remove…", icon = "trash", tone = "red", help = "Remove " .. name .. " (asks first)" })
  elseif running then
    table.insert(menu_items, { divider = true })
    table.insert(menu_items, { id = "stop", label = "Stop", icon = "stop", tone = "red", help = "Stop " .. name .. " (its sessions end)", keys = { "Space" } })
  elseif not busy then
    table.insert(menu_items, { divider = true })
    table.insert(menu_items, { id = "start", label = "Start", icon = "play", tone = "green", help = "Start " .. name, keys = { "Space" } })
  end

  -- Line 2: the state word and the model, never cut while they fit the
  -- line; then the badges that fit whole (the rest are "+N", whose tooltip
  -- names them); the row's two buttons at its right end.
  -- The text column: the sidebar less its padding (2 PAD), the column
  -- the sandbox keeps (`hang`: the tree's lead in a group, the ring's room
  -- out of one), the
  -- row's own empty columns and gaps (24).
  local col_w = ((app.sidebar or {}).w or 264) - 2 * PAD - hang - 24
  -- Under 240 pt of sidebar the + goes (it is the menu's "Open in new
  -- pane"), so the state and the model keep their room.
  local with_add = ((app.sidebar or {}).w or 264) >= 240
  local stopped = sb.status == "stopped"
  -- Start or stop, "+", and on a stopped sandbox a Remove (last).
  local buttons_w = (busy and 0 or 28) + (with_add and not busy and 28 or 0) + (stopped and 28 or 0)
  if unusable then buttons_w = 28 end
  -- Starting or stopping, with no button: the mark keeps a button's room.
  if busy and mark then buttons_w = 28 end
  -- When what wants you is a request with words of its own ("asks you 1",
  -- "2 kits wait"), it takes the state word's place, as an amber badge that
  -- opens it: the same meaning, said precisely, in the same room.
  local lead = nil
  if st.tone == "amber" and #wants > 0 then lead = table.remove(wants, 1) end
  local first
  if lead then
    local label = badge_text(lead)
    st.word = label
    first = row{ key = "extra-sandbox-" .. name .. "-" .. lead.id, on = lead.intent and "extra" or nil, arg = name .. "\n" .. lead.id,
      help = lead.help, hover = "active-bg", radius = "xs", h = 24, badge{ label, tone = "amber" } }
  elseif unusable then
    first = text{ st.word, size = "caption", weight = "semibold", color = word_color[st.tone], help = st.why, key = "unusable-" .. name }
  else
    first = text{ st.word, size = "caption", weight = (st.tone == "amber" or st.help) and "semibold" or "normal", color = word_color[st.tone], help = st.help, key = st.help and ("stop-" .. name) or nil }
  end
  -- A stop's reset takes the model's place: the model goes to its tooltip.
  if st.left then
    model_help = (st.help or "") .. "\n" .. model_help
    model, model_vendor = st.left, nil
  end
  -- What is left after the state word, the model and the buttons, measured,
  -- with every gap of the line (4 each) counted: the model is never cut for
  -- a badge; a badge that does not fit goes to the "+N" or the ⋯ menu.
  -- "In view": the overlay over the panes is scoped to this sandbox (its
  -- scope picker, scope.rs): an eye before the buttons, its room kept first.
  local scope = (app.overlay or {}).scope
  local in_view = type(scope) == "table" and scope.sandbox == name
  -- A badge: its caption text in medium, 6 pt each side, and its gap.
  local function badge_w(label) return 4 + measure(label, "caption", "medium") + 12 end
  local word_w = lead and (badge_w(st.word) - 4) or measure(st.word, "caption", (st.tone == "amber" or st.help) and "semibold" or "normal")
  local model_w = measure(model, "caption")
  local room = col_w - word_w - 4 - model_w - 4 - buttons_w - (in_view and 16 or 0)
  -- The pane it is shown in: its chip (the shell's glyph before it, where
  -- that fits too) at the line's end before the buttons' room, as on a
  -- session line. It says which pane shows the sandbox (⌘N or Ctrl+N
  -- focuses it), so it is drawn at rest, hovered and selected, and nothing
  -- else takes its room: where the chip and the model do not both fit, the
  -- model gives way (the row's help still says it).
  local chip = nil
  if pane then
    local cw = badge_w("P" .. pane)
    local show_model = room >= cw
    if not show_model then room = room + 4 + model_w end
    room = room - cw
    local bash = pane_is_bash(app, pane) and room >= 16
    if bash then room = room - 16 end
    chip = { show_model = show_model,
      bash and icon{ "prompt", size = 12, color = "text-muted", help = "Pane " .. pane .. " shows a shell", key = "pane-bash-of-" .. name } or false,
      badge{ "P" .. pane, tone = "blue", help = "Shown in pane " .. pane .. " (" .. (data.app.platform == "macos" and "⌘" or "Ctrl+") .. pane .. " focuses it)", key = "pane-of-" .. name } }
  end
  local line2 = { gap = 4, w = "full", first,
    (not chip or chip.show_model) and text{ model, size = "caption", color = model_vendor or "text-muted", truncate = true, help = model_help, key = "model-" .. name } or false,
  }
  local all = {}
  for _, e in ipairs(wants) do table.insert(all, e) end
  for _, e in ipairs(counts) do table.insert(all, e) end
  local rest = {}
  for i, e in ipairs(all) do
    local label = badge_text(e)
    local w = badge_w(label)
    -- Keep room for a "+N" while something else follows.
    local tail = (i < #all) and badge_w("+" .. (#all - i)) or 0
    if #rest == 0 and w + tail <= room then
      room = room - w
      local tone = e.tone == "amber" and "amber" or (e.tone == "red" and "red" or "neutral")
      local key = "extra-sandbox-" .. name .. "-" .. e.id
      if e.intent then
        table.insert(line2, row{ key = key, on = "extra", arg = name .. "\n" .. e.id, help = e.help, hover = "active-bg", radius = "xs", h = 24, badge{ label, tone = tone } })
      else
        table.insert(line2, badge{ label, tone = tone, help = e.help, key = key })
      end
    else
      table.insert(rest, label)
    end
  end
  -- "+N" only where it fits whole: the state word and the model come first
  -- (every one of them is in the ⋯ menu anyway).
  if #rest > 0 and badge_w("+" .. #rest) <= room then
    table.insert(line2, badge{ "+" .. #rest, tone = #wants > 0 and "amber" or "neutral", help = table.concat(rest, ", ") .. " (all in the ⋯ menu)", key = "more-" .. name })
  end
  table.insert(line2, spacer{})
  if in_view then
    table.insert(line2, row{ key = "in-view-" .. name, h = 24, justify = "center", help = "Shown in " .. (scope.title or "the view over the panes"),
      icon{ "eye", size = 12, color = "blue" } })
  end
  if chip then
    if chip[1] then table.insert(line2, chip[1]) end
    table.insert(line2, chip[2])
  end

  -- The agent's mark, at rest, in the room the buttons keep (on the last
  -- one's place); it gives way to them under the pointer and with the
  -- keyboard in the row (`conceal`, the hover's motion; nothing moves), and
  -- is left out on the selected row, where they show. Its words are in the
  -- row's help: under the pointer it is gone. Before the buttons, so they
  -- take the presses.
  if mark and not selected then
    table.insert(line2, row{ key = "agent-mark-" .. name, pin = { right = 5, top = 5 }, conceal = not busy or nil,
      icon{ mark, size = 14 } })
  end
  -- The row's two buttons, one text line tall: start or stop, and "+" (the
  -- agent's terminal in a new pane; a stopped sandbox starts first).
  if unusable then
    table.insert(line2, button{ icon = "trash", compact = true, tone = "red", on = "remove", arg = name, help = "Remove this sandbox", key = "remove-" .. name, tab_stop = false, reveal = not selected })
  elseif with_add and not busy and sb.unreachable_since == nil then
    table.insert(line2, button{ icon = "plus", compact = true, tone = "green", on = "spare", arg = name, key = "add-" .. name, tab_stop = false, reveal = not selected,
      help = running and ("Open " .. name .. " in a new pane") or ("Start " .. name .. " and open it in a new pane") })
  end
  if unusable then
    -- Its one button is above.
  elseif running then
    table.insert(line2, button{ icon = "stop", compact = true, tone = "red", on = "stop", arg = name, help = "Stop " .. name, keys = { "Space" }, key = "stop-" .. name, tab_stop = false, reveal = not selected })
  elseif not busy then
    table.insert(line2, button{ icon = "play", compact = true, tone = "green", on = "start", arg = name, help = "Start " .. name, keys = { "Space" }, key = "start-" .. name, tab_stop = false, reveal = not selected })
  end
  -- Remove: only on a stopped sandbox, after start. It raises the same
  -- intent as the actions dialog; the core draws the Confirm.
  if stopped and not unusable then
    table.insert(line2, button{ icon = "trash", compact = true, tone = "red", on = "remove", arg = name, help = "Remove this sandbox", key = "remove-" .. name, tab_stop = false, reveal = not selected })
  end

  -- Line 1: the name (it truncates, nothing is drawn over it), the network
  -- bubble, then the ⋯ menu that holds every action, shown
  -- on hover, on keyboard focus and on the selected row; it keeps its room.
  -- The bubble sits right after the name (6 pt: 2 of gap, 4 of its own
  -- padding, which keeps a 24 pt target), and moves with the name's length;
  -- a long name truncates before the bubble is pushed out.
  local line1 = { w = "full", gap = 2,
    -- In a group (or as a sandbox with several sessions), the name in its
    -- colour as text (the group's label colour: 4.5:1 on every ground).
    text{ name, key = "name-" .. name, size = "title", weight = "medium", color = ncolor or "text-bright", truncate = true, help = name },
  }
  if approvals then
    table.insert(line1, row{ key = "extra-sandbox-" .. name .. "-approvals", on = approvals.intent and "extra" or nil, arg = name .. "\napprovals",
      help = bubble_help(name, approvals), h = 24, min_w = 24, px = 4, justify = "center", radius = "xs", hover = "active-bg",
      badge{ tostring(approvals.count or ""), tone = approvals.tone == "amber" and "amber" or "blue", pill = true } })
  end
  table.insert(line1, spacer{})
  -- The ⋯ takes its room beside the name when the whole name still fits;
  -- a name too long for the line keeps all of it at rest, and the ⋯ shows
  -- over its end only on hover or focus, on the row's own fill.
  local name_w = (utf8.len(name) or #name) * 9 + (approvals and 30 or 0) + 14
  -- With a bubble the ⋯ always keeps its room, so it never covers the bubble.
  local fits = approvals ~= nil or name_w + 28 <= col_w
  -- Wants you: an amber target where the ⋯ rests (the session's dot), at
  -- rest; it gives way to the ⋯ under the pointer and with the keyboard
  -- (`conceal`), and the state word says it too, amber and semibold.
  if st.tone == "amber" and not selected then
    table.insert(line1, row{ key = "wants-mark-" .. name, pin = { right = 6, top = 6 }, conceal = true, dot{ tone = "amber", shape = "target" } })
  end
  table.insert(line1, row{ gap = 0, reveal = not selected,
    pin = (not fits) and { right = 0, top = 0 } or nil, fill = (not fits) and (selected and "elevated" or "hover-subtle") or nil, radius = "xs",
    menu{ "", id = "extra-sandbox-" .. name, icon = "more", variant = "ghost", dense = true, items = menu_items, on = "row_menu", arg = name, help = "Every action of " .. name },
  })

  return row{
    key = "row-" .. name, on = unusable and "pick" or "open", arg = name, on_space = (not unusable) and "toggle" or nil, selected = selected, hover_group = true,
    -- The row, its sessions line and block are one hover zone (sessions_block).
    hover_zone = "sb:" .. name,
    help = unusable and (name .. ": unusable. " .. st.why .. "\nSave it as a template or remove it (the ⋯ menu).")
      or ((gui and "Show its conversation. " or "") .. name .. ": " .. st.word .. ", " .. model
      .. (mark_help and (". " .. mark_help) or "")
      .. (solo and ("\n" .. (solo_typed and "Last typed: " or "") .. solo) or "")),
    shortcuts = (not unusable) and { { gui and "Show its conversation" or "Open its terminal", "Enter" }, { "Start or stop", "Space" } } or nil,
    h = solo and 70 or 52, w = "full", gap = 8, align = "stretch", radius = "sm",
    -- The focused pane's sandbox rests on the hover ground (stronger under
    -- the pointer): its mark, nothing else's at rest.
    fill = selected and "elevated" or ((lit and lit.sandbox == name) and "hover-subtle" or nil),
    hover = (selected or (lit and lit.sandbox == name)) and "elevated" or "hover-subtle",
    -- No mark at the edge: the tree's line is there. The focused pane's
    -- sandbox rests on the hover ground and carries its pane chip.
    column{ w = 0 },
    column{ grow = 1, gap = 0, justify = "center",
      row(line1),
      -- The session's title on a line of its own, between the name and the
      -- state (the row 70 pt tall; 52 without one).
      solo and row{ h = 20, w = "full",
        text{ solo, key = "row-title-" .. name, size = "body", color = "text", truncate = true } } or false,
      row(line2),
    },
    column{ w = 0 },
  }
end

-- Features' rows under a sandbox (data.app.extras.rows[name]): one per
-- session (its main agent, each thread). The list draws them as the web UI's
-- "Sessions" block, improved: a disclosure line ("4 sessions · 1 wants you",
-- key sessions-<name>) that folds open a block grouped by where each session
-- works: "Shared checkout" (main, and threads in the same checkout), then "Own
-- worktree" (a thread each). A line: its mark (the small rail; a check when
-- done), its name, its state word, its model when it differs from the
-- sandbox's, the pane it is in (P1). Pressing a line runs its extra (opens or
-- shows its terminal). Open as the person pinned it (the line's press, kept
-- per sandbox: it always folds or unfolds that sandbox's block, and a second
-- press puts back what was there); else while one of its sessions is in a
-- pane (open by default, until the person shuts it); else while one
-- wants you, the row is selected, or the pointer rests on the sandbox's
-- hover zone (row, line and block: data.app.hover_zone); else shut. A line
-- on its own worktree shows the worktree's path after a branch glyph; one
-- in the shared checkout, its session's name.
local sub_tones = { green = "green", amber = "amber", red = "red", blue = "blue", purple = "blue" }

local function parse_row(e)
  local label = e.label or ""
  -- The threads feature marks the main checkout ✦ and a worktree ⑂ (3 bytes each).
  local glyph = string.sub(label, 1, 3)
  local own = glyph == "⑂"
  local rest = (glyph == "⑂" or glyph == "✦") and string.gsub(string.sub(label, 4), "^%s+", "") or label
  local name, word = string.match(rest, "^(.-) · (.*)$")
  return own, name or rest, word or ""
end

local function thread_model(data, sb, thread)
  local v = ((data.threads or {})[sb] or {}).threads or {}
  for _, t in ipairs(v) do
    if t.name == thread then return t.model end
  end
  for _, s in ipairs(data.sessions or {}) do
    if s.sandbox == sb and s.thread == thread then return s.model_name or s.model end
  end
end

-- Whether a thread has a live session, as the threads feature decides it
-- (model.rs `sessions`): its sandbox runs, and the daemon's list holds it
-- open or a session report of it has not exited.
local function thread_live(data, sb, thread)
  if sb.status ~= "running" then return false end
  for _, t in ipairs((((data.threads or {})[sb.name] or {}).threads) or {}) do
    if t.name == thread and t.open == true then return true end
  end
  for _, s in ipairs(data.sessions or {}) do
    if s.sandbox == sb.name and s.state ~= "exited" and thread_name(s) == thread then return true end
  end
  return false
end

-- Where a thread's own worktree is, short: relative to the sandbox's
-- workspace when under it, else with the home folder as "~". From its
-- session's cwd (GET /api/sessions), else sbxw's own place for it.
local function worktree_path(sb, thread, data)
  local p
  for _, s in ipairs(data.sessions or {}) do
    if s.sandbox == sb.name and s.thread == thread and s.cwd and s.cwd ~= "" then p = s.cwd end
  end
  local ws = sb.workspace
  if not p then
    if not ws then return ".sbxw-worktrees/" .. thread, nil end
    p = ws .. "/.sbxw-worktrees/" .. thread
  end
  local full = p
  if ws and string.sub(p, 1, #ws + 1) == ws .. "/" then
    p = string.sub(p, #ws + 2)
  else
    p = string.gsub(p, "^/Users/[^/]+", "~")
    p = string.gsub(p, "^/home/[^/]+", "~")
  end
  return p, full
end

-- A path in about `room` points, its end (the worktree's own name) kept:
-- whole when it fits, else "…/<last part>", else the last part cut in its
-- middle. `cw`: a character's width (the line's 13 pt monospace: 7.8).
local function middle(t, room, cw)
  local fit = math.floor(room / (cw or 7.8))
  local n = utf8.len(t) or #t
  if n <= fit then return t end
  local last = string.match(t, "([^/]+)$") or t
  local m = utf8.len(last) or #last
  if m + 2 <= fit then return "…/" .. last end
  -- The worktree's own name whole when it fits (the branch glyph before it
  -- already says it is a worktree's path); in a narrow room, its head:
  -- `truncate` cuts its end ("old-f…"), never down to "…" alone.
  if m <= fit or fit < 7 then return last end
  -- Else one middle cut, both ends kept, never cut again by `truncate`.
  local tail = math.ceil((fit - 1) * 0.5)
  return string.sub(last, 1, fit - 1 - tail) .. "…" .. string.sub(last, m - tail + 1)
end

-- A session line: its mark, then the session's title (what it is about)
-- with its name or worktree path in caption size on a line below; with no
-- title, the name or path on the one line, as before. Returns the line and
-- its height.
local function session_line(sb, e, data, base_model)
  local key = "extra-row-" .. sb.name .. "-" .. e.id
  if e.intent then extra_intents[sb.name .. "\n" .. e.id] = e.intent end
  if e.count then
    line_chips[sb.name] = line_chips[sb.name] or {}
    line_chips[sb.name][e.count] = true
  end
  local own, name, word = parse_row(e)
  local tone = sub_tones[e.tone] or "muted"
  if word == "working" then tone = "blue" end
  local done = word == "done"
  local wants = e.tone == "amber"
  -- A live session no pane shows (starting, working, wants you, idle, and
  -- a done or failed thread whose session still runs): a green "+" where
  -- the P chip would be opens it in a new pane (its own open_terminal,
  -- which attaches to the running session). Stopped ones, and done or
  -- failed ones with no live session, get none (the line's press starts
  -- them again).
  local ended = word == "done" or word == "failed"
  local plus = not e.count and e.intent ~= nil and (word == "" or word == "starting" or word == "working" or word == "wants you"
    or (ended and e.id ~= "main" and thread_live(data, sb, e.id)))
  -- A thread with no live session (stopped; done or failed and not
  -- running): a red × closes it (thread_close: the core reads what closing
  -- would lose and asks in its Confirm). Never on the main session or a
  -- live thread.
  local close = e.id ~= "main" and not plus and not thread_live(data, sb, e.id)
  if close then closable[sb.name .. "\n" .. e.id] = { sandbox = sb.name, thread = e.id } end
  local m = e.id ~= "main" and thread_model(data, sb.name, e.id) or nil
  local mw = m and (string.find(m, " ") and string.lower(m) or short_model(m)) or nil
  if mw == base_model then mw = nil end
  -- What the session is about. Agent-made words: data, drawn as plain text.
  local title, typed = title_of(session_of(data, sb.name, e.id))
  -- A thread on its own worktree reads as the worktree's path (a branch
  -- glyph before it); its name too when the path does not end with it.
  local path, full = nil, nil
  if own then path, full = worktree_path(sb, name, data) end
  local both = own and string.match(path, "([^/]+)$") ~= name
  local main_weight = wants and "medium" or "normal"
  local word_weight = wants and "semibold" or "normal"
  local color = done and "text-muted" or (wants and "amber" or "text")
  local word_c = done and "text-muted" or (word_color[tone] or "text-muted")
  -- The line's text: the sidebar less its padding (2 PAD), the sandbox's
  -- column (`hang`) and the sessions' lead (the tree's),
  -- the dot's column and its gap (16), and the 8 before the row's right
  -- edge (where the sandbox row's buttons end).
  local text_w = ((data.app.sidebar or {}).w or 264) - 2 * PAD - hang - TREE.lead - 24
  local ssb, sid = shown_of()
  local shown = gui and ssb == sb.name and sid == e.id
  local card = gui and card_of(sb.name, e.id) or nil
  local bash = e.count and pane_is_bash(data.app, e.count)
  local tip = (title and ((typed and "Last typed: " or "") .. title .. "\n") or "")
    .. name .. ": " .. (word ~= "" and word or "idle") .. (m and (", " .. m) or "") .. (full and (", in " .. full) or "") .. (e.count and (". Shown in pane " .. e.count) or "")
  -- The "+" or ×: shown as the row's buttons are (under the pointer, with
  -- the keyboard on it, on the line shown). One rule for every line: it
  -- takes no room from the text and lies over the line's end, on the
  -- line's face (`line-act-`); only where it is drawn at rest (the line
  -- shown) does it keep its own room (`hold`), so nothing is covered at
  -- rest. Nothing moves.
  local function action(b, hold)
    if hold then
      b.reveal = not shown
      return button(b)
    end
    return row{ key = "line-act-" .. sb.name .. "-" .. e.id, pin = { right = 0, top = title and 0 or 2 }, reveal = not shown, gap = 0, radius = "xs",
      fill = shown and "elevated" or "hover-subtle", column{ w = 4 }, button(b) }
  end
  local function actions(hold)
    return plus and action({ icon = "plus", compact = true, tone = "green", on = "session_spare", arg = sb.name .. "\n" .. e.id,
        key = "session-add-" .. sb.name .. "-" .. e.id, tab_stop = false, help = "Open " .. name .. " in a new pane" }, hold) or false,
      -- A Tab stop, so the keyboard reaches it (reaching it lights the
      -- line). The words are the Threads panel's and the pane bar's.
      close and action({ icon = "close", compact = true, tone = "red", on = "close_thread", arg = sb.name .. "\n" .. e.id,
        key = "thread-close-" .. sb.name .. "-" .. e.id,
        help = own and "Close this thread: stop it, remove its worktree, and its branch" or "Close this session: stop it; the main checkout stays as it is" }, hold) or false
  end
  -- GUI mode: the card it stands for adds its last status pill (not when
  -- the word says the same) and its age, each only where it fits whole in
  -- `left`; returns them and what is left.
  local function card_bits(left)
    local pill, age = nil, nil
    if card then
      local cw = card.chip and string.match(card.chip, "^%[%[(.-)%]%]$")
      if cw and string.lower(cw) ~= word and est(cw) + 20 <= left then
        pill = card.chip
        left = left - est(cw) - 20
      end
      if card.age and est(card.age) + 8 <= left then
        age = card.age
        left = left - est(card.age) - 8
      end
    end
    return pill, age, left
  end
  -- One state mark, the dot (state_dot); the word stays on the line only
  -- for a failure (what the dot cannot say), and in the help for all.
  local mark = state_dot(word, e.tone == "amber" and "amber" or tone, "line-dot-" .. sb.name .. "-" .. e.id)
  local said = tone == "red" and word or ""
  local h, content
  if title then
    -- Two lines. The first: the title alone, the whole width (its "+" or ×
    -- lies over its end when shown; on the line shown, it keeps its room).
    -- The second, in caption size: the name
    -- or the worktree's path cut in its middle, then the state word in its
    -- colour, the model, the age and the pane chip. The state word gives
    -- way before the head of the name does (the mark still says it).
    h = 44
    local cw = measure("0", "caption", "normal", true)
    local chip_w = e.count and (measure("P" .. e.count, "caption", "medium") + 18) or 0
    local left = text_w - (own and 16 or 0) - (both and (measure(name .. " ·", "caption") + 4) or 0) - chip_w - (bash and 16 or 0) - 4
    local wb = said ~= "" and (measure(said, "caption", word_weight) + 4) or 0
    local nhead = math.min(HEAD, own and measure(string.match(path, "([^/]+)$") or path, "caption", "normal", true) or measure(name, "caption"))
    local show_word = said ~= "" and left - wb >= nhead
    left = left - (show_word and wb or 0)
    local label = own and middle(path, left, cw) or name
    -- After the whole name: the pill and the age (GUI), then the model,
    -- each only where it fits whole.
    local pill, age, rest = card_bits(left - measure(label, "caption", "normal", own or nil))
    if mw and measure(mw, "caption") + 4 > rest then mw = nil end
    content = column{ grow = 1, gap = 2,
      row{ key = "line-a-" .. sb.name .. "-" .. e.id, gap = 8, w = "full", h = 24,
        text{ title, key = "line-text-" .. sb.name .. "-" .. e.id, size = "body", weight = main_weight, color = color, truncate = true },
        spacer{},
        actions(shown),
      },
      row{ key = "line-b-" .. sb.name .. "-" .. e.id, gap = 4, w = "full", h = 18,
        own and icon{ "branch", size = 12, color = "text-muted" } or false,
        both and text{ name .. " ·", size = "caption", color = "text-muted" } or false,
        text{ label, key = "line-name-" .. sb.name .. "-" .. e.id, size = "caption", mono = own or nil, color = "text-muted", truncate = true },
        show_word and text{ said, size = "caption", weight = word_weight, color = word_c, key = "line-word-" .. sb.name .. "-" .. e.id } or false,
        pill and text{ pill, size = "caption", pills = sb.name, key = "line-pill-" .. sb.name .. "-" .. e.id } or false,
        mw and text{ mw, size = "caption", color = vendor_of(m, sb.agent) or "text-muted", truncate = true, key = "model-" .. sb.name .. "-" .. e.id } or false,
        spacer{},
        age and text{ age, size = "caption", color = "text-muted", tabular = true, key = "line-age-" .. sb.name .. "-" .. e.id } or false,
        bash and icon{ "prompt", size = 12, color = "text-muted", help = "Pane " .. e.count .. " shows a shell" } or false,
        e.count and badge{ "P" .. e.count, tone = "blue", help = "Shown in pane " .. e.count .. " (" .. (data.app.platform == "macos" and "⌘" or "Ctrl+") .. e.count .. " focuses it)" } or false,
      },
    }
  else
    -- One line, as before: the name, or the worktree's path after the
    -- branch glyph, then the state word.
    h = 28
    -- Before the text, on its own worktree: the glyph and its gap (20), the
    -- name before a path that does not end with it.
    local lead_w = own and (20 + (both and (measure(name .. " ·", "body", main_weight) + 8) or 0)) or 0
    local word_w = said ~= "" and (measure(said, "caption", word_weight) + 8) or 0
    local act_w = (plus or close) and 32 or 0
    -- The text's room: less the spacer's gap (8) and the P chip (32).
    local room = text_w - lead_w - 8 - (e.count and 32 or 0)
    local head = math.min(HEAD, own and measure(string.match(path, "([^/]+)$") or path, "body", main_weight, true) or measure(name, "body", main_weight))
    -- The "+" or × keeps its room only on the line shown (drawn at rest),
    -- while the head still fits beside it; elsewhere the text keeps the room
    -- and the "+" lies over the line's end when shown, as on a title's line.
    -- The word stays while the head fits beside it.
    local hold = shown and room - act_w >= head
    local show_word = said ~= "" and room - word_w - (hold and act_w or 0) >= head
    room = room - (show_word and word_w or 0) - (hold and act_w or 0)
    -- One cut at most: the path is made to fit its room (`middle`), so
    -- `truncate` never cuts it a second time while the room holds its head.
    local label = own and middle(path, room) or name
    local pill, age
    pill, age, room = card_bits(room - math.min(est(label), 58))
    room = room + math.min(est(label), 58)
    -- The model only where it fits whole beside the whole text.
    local label_w = measure(label, "body", main_weight, own or nil)
    if mw and label_w + measure(mw, "caption") + 8 > room then mw = nil end
    -- The "+" or × lies over the line's last 28 pt: what it would cover
    -- there gives way under the pointer and with the keyboard (`conceal`),
    -- as the agent's mark does on a row; the two are never drawn at once.
    -- The text itself stays (its end under the "+", as a title's is).
    local over = act_w > 0 and not hold
    local x, limit = lead_w + label_w, text_w - 28
    local function past(w)
      x = x + 8 + w
      return over and x > limit or nil
    end
    local word_gone = show_word and past(measure(said, "caption", word_weight)) or nil
    local pill_gone = pill and past(est(string.match(pill, "^%[%[(.-)%]%]$") or pill) + 20) or nil
    local mw_gone = mw and past(measure(mw, "caption")) or nil
    local end_gone = over or nil
    content = row{ gap = 8, grow = 1,
      own and icon{ "branch", size = 12, color = "text-muted" } or false,
      -- On its own worktree: the path in monospace, the name before it when
      -- the path does not end with it.
      both and text{ name .. " ·", size = "body", weight = main_weight, color = color } or false,
      text{ label, key = "line-text-" .. sb.name .. "-" .. e.id, size = "body", mono = own or nil, weight = main_weight, color = color, truncate = true },
      show_word and text{ said, size = "caption", weight = word_weight, color = word_c, key = "line-word-" .. sb.name .. "-" .. e.id, conceal = word_gone } or false,
      pill and text{ pill, size = "caption", pills = sb.name, key = "line-pill-" .. sb.name .. "-" .. e.id, conceal = pill_gone } or false,
      mw and text{ mw, size = "caption", color = vendor_of(m, sb.agent) or "text-muted", truncate = true, key = "model-" .. sb.name .. "-" .. e.id, conceal = mw_gone } or false,
      spacer{},
      age and text{ age, size = "caption", color = "text-muted", tabular = true, key = "line-age-" .. sb.name .. "-" .. e.id, conceal = end_gone } or false,
      bash and icon{ "prompt", size = 12, color = "text-muted", help = "Pane " .. e.count .. " shows a shell", conceal = end_gone } or false,
      e.count and badge{ "P" .. e.count, tone = "blue", help = "Shown in pane " .. e.count .. " (" .. (data.app.platform == "macos" and "⌘" or "Ctrl+") .. e.count .. " focuses it)", conceal = end_gone } or false,
      actions(hold),
    }
  end
  -- The press: in TUI its extra (opens or starts its terminal); in GUI its
  -- conversation, or, with none in Sessions, its terminal in TUI.
  local on, arg = e.intent and "extra" or nil, e.intent and (sb.name .. "\n" .. e.id) or nil
  if card then
    on, arg = "show", { sandbox = sb.name, key = card.key }
    tip = "Show its conversation. " .. tip
  elseif gui and e.intent then
    on = "to_terminal"
    tip = "No conversation in Sessions: opens its terminal (TUI). " .. tip
  end
  -- The session the focused pane shows (TUI) rests on the hover ground,
  -- its pane chip at its end; the conversation shown (GUI) on the selected
  -- one. No bar: beside the tree's line it would read as part of it.
  local lit_here = lit and lit.sandbox == sb.name and (lit.thread or "main") == e.id
  return row{ key = key, h = h, gap = 4, w = "full", align = "stretch", radius = "sm", hover = (shown or lit_here) and "elevated" or "hover-subtle",
    selected = shown or nil, fill = shown and "elevated" or (lit_here and "hover-subtle" or nil), hover_group = true,
    on = on, arg = arg,
    help = tip,
    hover_zone = "sb:" .. sb.name,
    -- The dot in the middle of the first line (24 pt with a title, else the line's 28).
    column{ w = 12, h = title and 24 or "full", align = "center", justify = "center", mark },
    content,
    column{ w = 4 },
  }, h, wants
end

-- GUI mode: a session no line of the threads feature stands for (a
-- background session, a second live one in the main checkout): its own
-- line, `side-line-<key>`, that shows its conversation.
local function other_line(sb, o)
  local ssb, sid = shown_of()
  local shown = ssb == sb.name and sid == o.key
  local tone = ({ amber = "amber", blue = "blue" })[o.tone] or "muted"
  return row{ key = "side-line-" .. o.key, h = 28, gap = 4, w = "full", align = "stretch", radius = "sm",
    hover = shown and "elevated" or "hover-subtle", selected = shown or nil, fill = shown and "elevated" or nil,
    on = "show", arg = { sandbox = sb.name, key = o.key }, hover_zone = "sb:" .. sb.name,
    help = "Show its conversation. " .. (o.name or "") .. ": " .. (o.word or ""),
    column{ w = 12, h = "full", align = "center", justify = "center",
      state_dot(tone == "blue" and "working" or (tone == "amber" and "wants you" or "stopped"), tone, "line-dot-" .. o.key) },
    row{ grow = 1, gap = 8,
      text{ o.name or "", size = "body", color = tone == "amber" and "amber" or "text", truncate = true },
      spacer{},
      o.age and text{ o.age, size = "caption", color = "text-muted", tabular = true } or false,
    },
    column{ w = 0 },
  }
end

-- GUI mode: a line whose session has ended (stopped, done or failed, and no
-- live card in Sessions); folded into "Ended (n)".
local function ended(sb, e)
  local _, _, word = parse_row(e)
  if word ~= "stopped" and word ~= "done" and word ~= "failed" then return false end
  local c = card_of(sb, e.id)
  return c == nil or c.group == "ended"
end

-- The sessions of one sandbox: the disclosure line, and the block when open.
local function sessions_block(sb, app, data, state, into, base_model)
  local rows = ((app.extras or {}).rows or {})[sb.name] or {}
  local others = (gui and not led_out(sb.name) and side and (side.others or {})[sb.name]) or {}
  if #rows == 0 then
    -- GUI mode, one session and others beside it: their lines, under the row.
    for _, o in ipairs(others) do table.insert(into, other_line(sb, o)) end
    return
  end
  if gui and led_out(sb.name) then
    -- Leads only: a sandbox that leads no team keeps its sessions out of the list.
    table.insert(into, row{ key = "sessions-" .. sb.name, h = 24, gap = 4, w = "full", hover_zone = "sb:" .. sb.name,
      help = "Leads only shows the sessions of the team leaders: turn it off in the top bar to list these",
      column{ w = 12 },
      text{ #rows .. " sessions, not shown", size = "caption", color = "text-muted", truncate = true } })
    return
  end
  local waiting, done = 0, 0
  for _, e in ipairs(rows) do
    if e.tone == "amber" then waiting = waiting + 1 end
    local _, _, w = parse_row(e)
    if w == "done" then done = done + 1 end
  end
  -- Open, in this order: as the person pinned it (the line's press, which
  -- always answers: it folds or unfolds this sandbox's own block); else
  -- while one of its sessions is in a pane; while one wants you or the
  -- row is selected (the arrows and Tab select rows: the keyboard's way
  -- in); while the pointer rests on its zone (the row, this line and the
  -- block: data.app.hover_zone, the core's delays). Else shut.
  local attached = false
  for _, p in ipairs(app.panes or {}) do
    if p.sandbox == sb.name and (p.index or 1) <= ((app.layout or {}).panes or 1) then attached = true end
  end
  local pinned = (state.sessions or {})[sb.name]
  local open
  -- GUI mode: the sandbox of the conversation shown keeps its lines open.
  if pinned ~= nil then open = pinned
  elseif attached or (gui and (shown_of()) == sb.name) then open = true
  else open = waiting > 0 or app.selected == sb.name or app.hover_zone == ("sb:" .. sb.name) end
  local zone = "sb:" .. sb.name
  table.insert(into, row{ key = "sessions-" .. sb.name, on = "toggle_sessions", arg = { name = sb.name, open = open }, h = 24, gap = 4, w = "full", radius = "xs",
    hover = "hover-subtle", hover_zone = zone,
    help = (open and "Keep shut" or "Keep open") .. ": the sessions of " .. sb.name,
    -- The chevron at the stack's edge: the sessions' line comes down from under it.
    icon{ open and "chevron-down" or "chevron-right", size = 12, color = "text-muted" },
    text{ (#rows + #others) .. " sessions", size = "caption", color = "text-muted" },
    waiting > 0 and text{ "· " .. waiting .. (waiting == 1 and " wants you" or " want you"), size = "caption", weight = "semibold", color = "amber", truncate = true } or false,
    (not open and waiting == 0 and done > 0) and text{ "· " .. done .. " done", size = "caption", color = "text-muted" } or false,
  })
  -- The block stays in the tree with its height set: shut it is 0 tall,
  -- open as tall as its lines, so the height is what changes (on the
  -- layout spring, in answer to the press) and it clips what it gains or
  -- loses while they fade.
  local block = { key = "sessions-block-" .. sb.name, gap = 0, w = "full", clip = true, h = 0, hover_zone = zone }
  if open then
    local main, own, gone = {}, {}, {}
    for _, e in ipairs(rows) do
      local is_own = parse_row(e)
      if gui and ended(sb.name, e) then table.insert(gone, e)
      else table.insert(is_own and own or main, e) end
    end
    local h = 0
    -- Each child of the sandbox's line, with where its elbow meets it.
    local kids = {}
    local function kid(el, lh, y, short)
      table.insert(kids, { el, y, short })
      h = h + lh
    end
    -- GUI mode, the ended lines: one folded line, opened by a press, or
    -- while the conversation shown is one of them.
    local gone_open = false
    if #gone > 0 then
      local _, sid = shown_of()
      gone_open = ((state.ended or {})[sb.name]) == true
      if not gone_open and (shown_of()) == sb.name then
        for _, e in ipairs(gone) do if e.id == sid then gone_open = true end end
      end
    end
    for _, g in ipairs({ { "Shared checkout", main }, { "Own worktree", own }, { "Ended", gone } }) do
      if g[1] == "Ended" and #g[2] > 0 then
        kid(row{ key = "sessions-ended-" .. sb.name, on = "toggle_ended", arg = { name = sb.name, open = gone_open }, h = 24, gap = 4, w = "full", radius = "xs",
          hover = "hover-subtle", hover_zone = "sb:" .. sb.name, help = (gone_open and "Hide" or "Show") .. " the ended sessions of " .. sb.name,
          icon{ gone_open and "chevron-down" or "chevron-right", size = 12, color = "text-muted" },
          text{ "Ended (" .. #gone .. ")", size = "caption", color = "text-muted" } }, 24, 12)
      end
      if #g[2] > 0 and (g[1] ~= "Ended" or gone_open) then
        -- No "Shared checkout" and "Own worktree" captions: a line on its
        -- own worktree says it by the branch glyph before its path, and the
        -- shared ones come first.
        -- A sandbox with very many sessions draws a page of them and
        -- "Show N more" (docs/screens.md, "Long lists": a render holds
        -- 5000 elements).
        local key = sb.name .. "/" .. g[1]
        local shown, more = paged(g[2], { page = 40, pages = ((state.line_pages or {})[key]) or 1, key = "sessions-more-" .. sb.name .. "-" .. (g[1] == "Own worktree" and "own" or (g[1] == "Ended" and "ended" or "main")), on = "more_lines", arg = key, what = "sessions" })
        for _, e in ipairs(shown) do
          local line, lh, big = session_line(sb, e, data, base_model)
          kid(line, lh, lh == 44 and 12 or 14, big and TARGET_SHORT or nil)
        end
        if more then kid(more, 72, 14) end
      end
    end
    for _, o in ipairs(others) do kid(other_line(sb, o), 28, 14, o.tone == "amber" and TARGET_SHORT or nil) end
    -- They hang from the sandbox's line: its colour (with no group, the accent).
    local c = colors_now[sb.name] or "accent"
    for i, k in ipairs(kids) do
      table.insert(block, branch(k[1], c, i == #kids, k[2], 6, nil, k[3]))
    end
    block.h = h + 4
  end
  table.insert(into, column(block))
end

local function matches(sb, filter)
  return filter == "" or string.find(string.lower(sb.name), string.lower(filter), 1, true) ~= nil
end

-- The order: sandboxes with a live agent session first. Three tiers, from
-- slow facts only (a sandbox starting or stopping, a session opening or
-- ending), never from working, idle or wants-you, which flicker:
--   1  running, with at least one live session (not ended; a session busy
--      on its own background work counts, whatever its state word)
--   2  running without one, or on its way up ("starting…")
--   3  stopped, stopping, failed, unreachable
-- The core computes them (scope.rs `tier`, the one rule, which the scope
-- picker's list orders by too) and hands them as `data.app.tiers`.
-- Inside a tier, the daemon's order (by name). A group ranks by its best
-- member; groups and ungrouped sandboxes are ordered together by rank, a
-- group before a sandbox of the same tier (groups first, as before).
local function tier_of(sb, data)
  return (data.app.tiers or {})[sb.name] or 3
end

-- The tiers the list last applied, by sandbox. Stability first: while the
-- pointer rests on the list (any hover zone of this screen: a sandbox's
-- rows, a group's header) or a row's menu is open (app.sidebar_menu, the
-- core's), a sandbox keeps the tier it was drawn with; the new order lands
-- when the pointer leaves (the zone's close delay) or the menu shuts. A
-- sandbox drawn for the first time takes its tier at once. Kept outside
-- `state` (render must not change it): a reload starts afresh, which is the
-- order anyway.
local applied = {}

local function tiers(list, data)
  local hold = data.app.hover_zone ~= nil or data.app.sidebar_menu == true
  local seen = {}
  for _, sb in ipairs(list) do
    seen[sb.name] = true
    if not hold or applied[sb.name] == nil then applied[sb.name] = tier_of(sb, data) end
  end
  if not hold then
    for n in pairs(applied) do
      if not seen[n] then applied[n] = nil end
    end
  end
  return applied
end

-- The top-level entries in order: each group (its members sorted too) and
-- each ungrouped sandbox, by (tier, group before sandbox, former order).
local function ordered(gs, rank, index)
  local function by_rank(a, b)
    local ra, rb = rank[a.name] or 3, rank[b.name] or 3
    if ra ~= rb then return ra < rb end
    return index[a.name] < index[b.name]
  end
  local out = {}
  for gi, g in ipairs(gs) do
    local items = {}
    for _, sb in ipairs(g.items) do table.insert(items, sb) end
    table.sort(items, by_rank)
    if g.label then
      local best = 3
      for _, sb in ipairs(items) do best = math.min(best, rank[sb.name] or 3) end
      table.insert(out, { rank = best, kind = 0, at = gi, group = g, items = items })
    else
      for _, sb in ipairs(items) do
        table.insert(out, { rank = rank[sb.name] or 3, kind = 1, at = index[sb.name], sb = sb })
      end
    end
  end
  table.sort(out, function(a, b)
    if a.rank ~= b.rank then return a.rank < b.rank end
    if a.kind ~= b.kind then return a.kind < b.kind end
    return a.at < b.at
  end)
  return out
end

-- How many session lines a sandbox shows under it (features' rows).
local function session_count(sb, app)
  return #(((app.extras or {}).rows or {})[sb.name] or {})
end

-- The create feature's "New" (a top bar extra), for the empty list's action.
local function new_extra(app)
  for _, e in ipairs((app.extras or {}).topbar or {}) do
    if e.id == "create" and e.intent then return e end
  end
end

return {
  init = function()
    return { filter = "", collapsed = {}, sessions = {} }
  end,

  render = function(state, data)
    closable = {}
    line_chips = {}
    local app = data.app
    gui = app.base == "monitor"
    side = gui and type(data.monitor_side) == "table" and data.monitor_side or nil
    leaders = gui and (app.leads or {}).on == true and ((app.leads or {}).leaders or {}) or nil
    lit = (not gui) and lit_of(app) or nil
    colors_now = app.groups or {}
    local collapsed = state.collapsed or {}
    local colors = app.groups or {}
    local shown = {}
    for _, sb in ipairs(data.sandboxes) do
      if matches(sb, state.filter or "") then table.insert(shown, sb) end
    end
    -- One stack per sandbox (its row, its sessions), one block per group,
    -- all in a folding column: what opens or shuts glides (docs/screens.md,
    -- `folds`).
    local body = { gap = 4, group = "list", w = "full" }
    -- Each sandbox is its own folding stack, `sb-<name>`: its row, then its
    -- sessions line and block (what changes height is a row of that stack,
    -- which glides it). No ground of its own: a group, a sandbox and its
    -- sessions sit on the sidebar's ground, tied by the tree's lines
    -- (branch): a group's sandboxes hang from the group's line, a sandbox's
    -- sessions from its own. A sandbox in a group keeps the tree's lead
    -- column for the group's line; one out of a group keeps no tree column
    -- (nothing to hang from), only the focus ring's room. Rows of one kind
    -- start at one x.
    local function sandbox_rows(sb, blk, look, gline, last)
      local multi = session_count(sb, app) >= 2
      local gc = colors[sb.name]
      local own = gc and (app.group_look or {})[gc]
      -- The sandbox's colour, as text: in a group, or a sandbox with
      -- several sessions (the label's colour: 4.5:1 on every ground).
      local ncolor = (look or multi) and own and own.label or nil
      local stack = { key = "sb-" .. sb.name, gap = 2, grow = 1, folds = true }
      hang = gline and TREE.lead or TREE.inset
      -- Its sessions first, so the row knows which pane chips its drawn
      -- lines carry (in_pane), then the row before them.
      sessions_block(sb, app, data, state, stack, (model_of(sb, data)))
      table.insert(stack, 1, item(sb, app, data, ncolor))
      if gline then
        table.insert(blk, branch(column(stack), gline, last, 14, 8, "sb-row-" .. sb.name))
      else
        table.insert(blk, row{ key = "sb-row-" .. sb.name, w = "full", gap = 0, column{ w = TREE.inset }, column(stack) })
      end
    end
    local index = {}
    for i, sb in ipairs(data.sandboxes) do index[sb.name] = i end
    local rank = tiers(data.sandboxes, data)
    -- Ungrouped sandboxes between two groups share a plain block (the
    -- first one keyed block-ungrouped, the next block-ungrouped-2, ...).
    local run, runs, run_at = nil, 0, {}
    for _, e in ipairs(ordered(groups(shown), rank, index)) do
      local g = e.group
      if not g then
        if not run then
          runs = runs + 1
          run = { key = runs == 1 and "block-ungrouped" or ("block-ungrouped-" .. runs), gap = 4, w = "full" }
          table.insert(body, run)
          table.insert(run_at, #body)
        end
        sandbox_rows(e.sb, run, nil)
      else
        run = nil
        g = { label = g.label, help = g.help, color = g.color, items = e.items }
      end
      local gk = g and g.label or ""
      if g then
        local closed = collapsed[gk] == true
        local waiting = 0
        for _, sb in ipairs(g.items) do
          if state_of(sb, data).tone == "amber" then waiting = waiting + 1 end
        end
        local gc = colors[g.color]
        -- The label's colour, from the active theme (theme.rs
        -- `group_tints`; the contrast test holds every hue on every ground).
        local look = gc and (app.group_look or {})[gc] or {}
        -- The group: its head (the chevron over its line, the label in
        -- its colour as text), then its sandboxes hanging from its line.
        local blk = { key = "block-" .. gk, gap = 0, w = "full", folds = true, clip = true,
          row{ key = "group-" .. gk, on = "toggle_group", arg = gk, h = 28, gap = 4, w = "full", px = 2, radius = "sm", hover_zone = "group:" .. gk,
            hover = "hover-subtle", help = (closed and "Show " or "Hide ") .. (g.help or g.label),
            icon{ closed and "chevron-right" or "chevron-down", size = 12, color = "text-muted" },
            row{ gap = 8, grow = 1, min_w = 0,
              text{ g.label, size = "body", weight = "semibold", color = gc and look.label or "text-muted", truncate = true },
              text{ tostring(#g.items), size = "caption", color = "text-muted" },
              spacer{},
              (closed and waiting > 0) and badge{ waiting .. " want" .. (waiting == 1 and "s" or "") .. " you", tone = "amber" } or false },
          },
        }
        if not closed then
          for i, sb in ipairs(g.items) do sandbox_rows(sb, blk, look, gc or "accent", i == #g.items) end
        end
        table.insert(body, column(blk))
      end
    end
    for _, i in ipairs(run_at) do body[i] = column(body[i]) end

    local header_extra = new_extra(app)
    local header_new = header_extra ~= nil
    if header_extra then new_intent = header_extra.intent end
    -- Empty and failed states: one sentence, one action.
    local empty = false
    if #data.sandboxes == 0 then
      if app.connection.state == "up" then
        local new = new_extra(app)
        new_intent = new and new.intent or nil
        empty = column{ gap = 12, py = 16, px = 4,
          text{ "No sandboxes yet.", size = "body", weight = "medium", color = "text-bright" },
          text{ "Create one to run an agent in it.", size = "caption", color = "text-muted", wrap = true },
          new and button{ "New sandbox", icon = "plus", variant = "primary", on = "new", key = "empty-new" } or false,
        }
      else
        empty = column{ gap = 8, py = 16, px = 4,
          text{ "Waiting for the daemon.", size = "body", weight = "medium", color = "text-bright" },
          text{ "Start it with sbxw up: the list fills in as soon as it answers.", size = "caption", color = "text-muted", wrap = true },
        }
      end
    elseif #shown == 0 then
      empty = column{ gap = 12, py = 16, px = 4,
        text{ "No sandbox matches “" .. state.filter .. "”.", size = "body", color = "text-bright", wrap = true },
        button{ "Clear the filter", icon = "close", on = "clear_filter", key = "filter-clear" },
      }
    end

    return column{ gap = 12, h = "full", w = "full",
      -- New's right edge lines up with the rows' stop buttons (4 of
      -- padding, then 8 of gap before an empty column).
      row{ gap = 8, w = "full", h = 28, px = 4,
        text{ "Sandboxes", size = "title", weight = "semibold", color = "text-bright" },
        text{ tostring(#data.sandboxes), size = "caption", color = "text-muted" },
        spacer{},
        -- New sandbox, at the header's right end (the create feature's extra;
        -- the top bar shows it only while the sidebar is hidden). The word
        -- goes under a narrow sidebar.
        header_new and button{ ((app.sidebar or {}).w or 264) >= 240 and "New" or "", icon = "plus", dense = true, tone = "green", border = "border",
          on = "new", key = "sidebar-new", help = "New sandbox",
          keys = app.platform == "macos" and { "⌃", "⌥", "N" } or { "Alt", "N" } } or false,
        header_new and column{ w = 0 } or false,
        -- Hide the sidebar (the rail's first entry brings it back; Cmd/Ctrl+B both ways).
        button{ icon = "columns", key = "sidebar-hide", dense = true, border = "border", on = "hide_sidebar", help = "Hide sandboxes",
          keys = app.platform == "macos" and { "⌘", "B" } or { "Ctrl", "B" } },
      },
      app.connection.state ~= "up" and row{ gap = 8, w = "full", pad = 8, radius = "sm", fill = "amber-tint",
        icon{ "warning", size = 14, color = "amber" },
        text{ app.connection.text, size = "caption", color = "text-bright", wrap = true, grow = 1 },
      } or false,
      input{ id = "filter", value = state.filter, placeholder = "Filter by name", on = "filter" },
      -- GUI mode: the next session that needs you (Sessions' N), only while one does.
      (side and (side.you or 0) > 0) and row{ w = "full", px = 4,
        button{ "Needs you " .. side.you, key = "sidebar-next", icon = "ask", tone = "amber", dense = true, on = "next", keys = { "N" },
          help = "Show the next session that needs you" } } or false,
      scroll{ gap = 0, column(body), empty },
    }
  end,

  actions = {
    hide_sidebar = function() return intent("sidebar", { show = "hide" }) end,
    more_lines = function(state, key) state.line_pages = state.line_pages or {}; state.line_pages[key] = (state.line_pages[key] or 1) + 1 end,
    filter = function(state, _, text) state.filter = text or "" end,
    clear_filter = function(state) state.filter = "" end,
    toggle_sessions = function(state, a)
      state.sessions = state.sessions or {}
      state.sessions[a.name] = not a.open
    end,
    toggle_group = function(state, key)
      state.collapsed = state.collapsed or {}
      state.collapsed[key] = not state.collapsed[key] or nil
    end,
    open = function(_, name)
      -- GUI mode: its most urgent session's conversation; TUI: its terminal.
      if gui then return { intent("select", { sandbox = name }), intent("monitor_select", { sandbox = name }) } end
      return { intent("select", { sandbox = name }), intent("open_terminal", { sandbox = name }) }
    end,
    -- GUI mode: a session line's conversation.
    show = function(_, a)
      return { intent("select", { sandbox = a.sandbox }), intent("monitor_select", { key = a.key }) }
    end,
    -- GUI mode, a line with no conversation in Sessions: its terminal, in TUI.
    to_terminal = function(_, key)
      local i = extra_intents[key]
      if i then return { intent("monitor_toggle", {}), intent(i.name, i.args) } end
    end,
    toggle_ended = function(state, a)
      state.ended = state.ended or {}
      state.ended[a.name] = not a.open
    end,
    next = function() return intent("monitor_next", {}) end,
    -- An unusable row: selected, nothing opened.
    pick = function(_, name) return intent("select", { sandbox = name }) end,
    spare = function(_, name)
      return { intent("select", { sandbox = name }), intent("open_terminal", { sandbox = name, pane = "spare" }) }
    end,
    bash = function(_, name)
      return intent("open_terminal", { sandbox = name, mode = "bash", pane = "spare" })
    end,
    start = function(_, name) return intent("start_sandbox", { sandbox = name }) end,
    stop = function(_, name) return intent("stop_sandbox", { sandbox = name }) end,
    -- Only raises the removal intent: the core's Confirm does the rest.
    remove = function(_, name) return intent("sandbox_remove", { sandbox = name }) end,
    -- Space on a row: stop a running sandbox, start a stopped one.
    toggle = function(_, name)
      if unusable_rows[name] then return nil end
      if statuses[name] == "running" then return intent("stop_sandbox", { sandbox = name }) end
      if statuses[name] == "stopped" then return intent("start_sandbox", { sandbox = name }) end
    end,
    extra = function(_, key)
      local i = extra_intents[key]
      if i then return intent(i.name, i.args) end
    end,
    -- A stopped thread's ×: only raises thread_close, for a line drawn as
    -- closable; the core reads what closing would lose and asks first.
    close_thread = function(_, key)
      local c = closable[key]
      if c then return intent("thread_close", { sandbox = c.sandbox, thread = c.thread }) end
    end,
    -- A session line's "+": the line's own open_terminal, in a new pane.
    session_spare = function(_, key)
      local i = extra_intents[key]
      if not i then return nil end
      local args = {}
      for k, v in pairs(i.args or {}) do args[k] = v end
      args.pane = "spare"
      return intent(i.name, args)
    end,
    row_menu = function(_, name, id)
      if id == "save-template" then return intent("templates_show", { sandbox = name }) end
      if id == "remove" then return intent("sandbox_remove", { sandbox = name }) end
      if unusable_rows[name] then return nil end
      if id == "bash" then return intent("open_terminal", { sandbox = name, mode = "bash", pane = "spare" }) end
      if id == "spare" then return { intent("select", { sandbox = name }), intent("open_terminal", { sandbox = name, pane = "spare" }) } end
      if id == "start" then return intent("start_sandbox", { sandbox = name }) end
      if id == "stop" then return intent("stop_sandbox", { sandbox = name }) end
      local i = extra_intents[name .. "\n" .. id]
      if i then return intent(i.name, i.args) end
    end,
    new = function()
      if new_intent then return intent(new_intent.name, new_intent.args) end
    end,
  },
}
