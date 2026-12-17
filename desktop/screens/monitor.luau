-- Sessions (the feature `monitor`): every agent session in one view, who
-- needs you first (left), the selected one's conversation with its question
-- and a composer (middle). With the Sandboxes sidebar shown and room enough,
-- the sidebar is the list and the conversation is drawn alone (`alone`
-- below). A base view of the pane area. Built by
-- src/feat/monitor/: `data.monitor` is its view, kept from the daemon's
-- `session` events one card at a time.
--
-- The conversation reads like a page: one centred column (`READ_W` at most)
-- holds the session's head, the messages and the composer, so their edges
-- line up at any width. The person's messages are bubbles on the right;
-- Claude's replies are prose on the ground, on the left.
--
-- Agent text (prompts, replies, questions, options) is data: drawn as text
-- and Markdown with keyword pills, never as a control. An option's press
-- sends its index; typed words go through the core's dialog.

local TONE = { you = "amber", working = "blue", idle = "neutral", ended = "neutral" }

-- Rows already built, by key, with what they were built from: an event about
-- one session builds that one row again, not the list (`rev` moves only
-- when its report changed).
local memo = {}
local built = 0

local function ago(ms, now)
  local m = math.floor(math.max(0, (now or 0) - (ms or now or 0)) / 60000)
  if m < 1 then return "now" end
  if m < 60 then return m .. " min" end
  if m < 1440 then return math.floor(m / 60) .. " h" end
  return math.floor(m / 1440) .. " d"
end

local function square(data, sb)
  local c = ((data.app or {}).groups or {})[sb]
  return c and column{ w = 8, h = 8, radius = "mark", fill = c } or column{ w = 8, h = 8, radius = "mark", border = "text-muted" }
end

-- One line a row: the status dot, the names, a chip and the time. Nested
-- under its leader (Leads only), a thread row names the thread alone. Each
-- name clips on its own (the thread keeps about 8 characters); the whole
-- activity line is the row's tooltip, and why a session needs the person
-- stays on the row, under it.
-- The list's width beside the detail (the names, not the activity).
local LIST_W = 280
-- GUI with the sidebar shown: the sidebar is the list of sessions, and
-- from this width of the pane area the conversation is drawn alone, the
-- whole width (no list column; src/feat/monitor/mod.rs `ALONE_MIN`, the same
-- number). Under it, or with the sidebar hidden, the list as before: beside
-- the conversation from 760 pt (`overlay_wide`), else alone, a row opening
-- its session with the way back.
local ALONE_MIN = 440

local function alone(data)
  local app = data.app or {}
  return (app.sidebar or {}).shown == true and ((app.overlay or {}).w or 1000) >= ALONE_MIN
end

local function list_row(r, sel, now, color)
  local when = ago(r.ts, now)
  local sig = tostring(r.rev) .. "|" .. when .. "|" .. tostring(sel) .. "|" .. tostring(color) .. "|" .. tostring(r.indent)
  local m = memo[r.key]
  if m and m.sig == sig then return m.el end
  built = built + 1
  local nested = r.indent
  local el = row{ key = "monitor-row-" .. r.key, on = "pick", arg = r.key, selected = sel, help = r.help,
    fill = sel and "active-bg" or nil, hover = "hover-subtle", radius = "sm", px = 8, py = 4, gap = 8, w = "full", align = "start",
    -- Team leads on: a leader's thread, one step in under its leader.
    nested and column{ w = 16, h = 1 } or false,
    column{ py = 4, dot{ tone = r.tone } },
    column{ grow = 1, gap = 2, min_w = 0,
      row{ gap = 4, w = "full", min_w = 0,
        (not nested and color) and column{ py = 4, column{ w = 8, h = 8, radius = "mark", fill = color } } or false,
        (not nested) and text{ r.sandbox, key = "monitor-row-sb-" .. r.key, weight = "medium", color = "text-bright", truncate = true, min_w = r.chip and 56 or 72, max_w = 150, help = r.sandbox } or false,
        text{ r.name, key = "monitor-row-name-" .. r.key, size = "sm", color = nested and "text-bright" or "text-muted",
          weight = nested and "medium" or nil, truncate = true, grow = 1, min_w = r.chip and 48 or 56, help = r.name },
        r.chip and text{ r.chip, size = "sm", pills = r.sandbox, key = "monitor-row-chip-" .. r.key } or false,
        text{ when, size = "sm", color = "text-muted", tabular = true, key = "monitor-row-when-" .. r.key } },
      r.ask and text{ r.ask, size = "sm", weight = "medium", color = "amber", truncate = true } or false } }
  memo[r.key] = { sig = sig, el = el }
  return el
end

local function heading(t, n)
  return row{ px = 8, py = 4, gap = 4, text{ t, size = "sm", weight = "semibold", color = "text-muted" }, text{ tostring(n), size = "sm", color = "text-muted" } }
end

-- The reading column: its greatest width, and its side margin (32 pt, 24
-- on a narrow pane), set by `render` from the window. The person's bubble
-- is at most 80 percent of the column (`BW`); the rows are built with it,
-- so it is part of their signature.
local READ_W = 720
local M = 32
local BW = 576
-- A short pane (under 560 pt high) gives the head, the feed and the
-- composer 8 pt of air instead of 12 and 16, so the conversation keeps
-- its room.
local TIGHT = false

-- A message's label row over its body. The person's body is a bubble
-- (`bubble-you`, on the right: label and bubble hug that edge); Claude's is
-- prose on the ground, on the left; another session's message is a quiet
-- `bubble-agent` bubble, on the left.
local function bubble(label, mark, ic, right, body, mine)
  local head = row{ gap = 4, w = "full", justify = mine and "end" or nil, icon{ mark, size = 12, color = ic }, text{ label, size = "caption", weight = "medium", color = "text-muted" }, right or false }
  return column{ gap = 4, w = "full", align = mine and "end" or nil, head, body }
end

-- Who answers in this session: its label, mark and colour, from the Rust
-- (model.rs `agent_look`: the closed pairs of the pane bar, by the report's
-- `agent` word); today's words for a view without them.
local function agent_of(d)
  local a = d.agent or {}
  return a.label or "Claude", a.mark or "sparkle", a.color or "vendor-anthropic"
end

local function when_of(t)
  return text{ t, size = "caption", color = "text-muted" }
end

local function question_card(d, data)
  local q = d.question
  local picks = (((data.relay_ui or {}).picks or {})[d.session]) or {}
  local sending = ((data.relay_ui or {}).sending or {})[d.session]
  local kids = { gap = 16, pad = 16, radius = "card", fill = "amber-tint", border = "amber", w = "full", key = "monitor-question",
    row{ gap = 8, w = "full", icon{ "ask", color = "amber" }, text{ "Asks you", weight = "semibold", color = "amber" }, spacer{},
      #q.steps > 1 and text{ #q.steps .. " questions", size = "caption", color = "text-muted" } or false } }
  for si, st in ipairs(q.steps) do
    local qk = { gap = 8, w = "full", text{ st.text, size = "read", wrap = true, color = "text-bright", pills = d.sandbox, selectable = true } }
    for i, o in ipairs(st.options) do
      local picked = picks[si] == i
      qk[#qk + 1] = row{ gap = 12, w = "full", align = "center",
        q.answerable and button{ o.label, key = "monitor-opt-" .. si .. "-" .. i, on = "choose", arg = { key = d.key, step = si, option = i },
          tone = "amber", variant = picked and "primary" or nil, icon = picked and "check" or nil, busy = picked and sending ~= nil, disabled = sending ~= nil and not picked,
          large = true, help = "Answers with this option, the Requests panel's way" }
          or text{ i .. ". " .. o.label, color = "text", wrap = true },
        o.desc and text{ o.desc, wrap = true, color = "text-muted", grow = 1, selectable = true } or false }
    end
    kids[#kids + 1] = column(qk)
  end
  if sending then
    kids[#kids + 1] = text{ "Sending: " .. sending, size = "caption", color = "text-muted", wrap = true }
  elseif q.answerable then
    kids[#kids + 1] = text{ #q.steps > 1 and "It is sent once each question has a pick." or "A press answers it.", size = "caption", color = "text-muted" }
  else
    kids[#kids + 1] = row{ gap = 12, w = "full",
      text{ "sbxw cannot answer this session from here.", color = "text-muted", grow = 1, wrap = true },
      button{ "Answer in its terminal", key = "monitor-answer-terminal", icon = "terminal", tone = "green", large = true, on = "link", arg = { name = "monitor_terminal", key = d.key } } }
  end
  return column(kids)
end

local function permission_card(d)
  return column{ gap = 12, pad = 16, radius = "card", fill = "amber-tint", border = "amber", w = "full", key = "monitor-permission",
    row{ gap = 8, icon{ "warning", color = "amber" }, text{ "Wants your permission", weight = "semibold", color = "amber" } },
    text{ d.permission, size = "read", wrap = true, color = "text-bright", selectable = true },
    text{ "sbxw does not see the command it asks about. Read it, and answer, in its terminal.", wrap = true, color = "text-muted" },
    row{ button{ "Open its terminal", key = "monitor-permission-terminal", icon = "terminal", tone = "green", large = true, on = "link", arg = { name = "monitor_terminal", key = d.key } } } }
end

-- The summary of a session the daemon has no conversation for (yet): the
-- last prompt, what it does now, its last reply.
local function summary(d, now, kids)
  if d.last_input then
    kids[#kids + 1] = bubble("You", "prompt", "text-muted", nil,
      column{ px = 16, py = 12, radius = "bubble", fill = "bubble-you", max_w = BW, text{ d.last_input, size = "read", wrap = true, color = "text-bright", selectable = true } }, true)
  end
  if d.from then
    -- Another session's message (or the harness's): its words as data, quietly; never "You".
    kids[#kids + 1] = bubble("From " .. d.from.name, "people", "text-muted", nil,
      column{ px = 16, py = 12, radius = "bubble", fill = "bubble-agent", max_w = BW, key = "monitor-from",
        text{ d.from.text ~= "" and d.from.text or "A message from another session.", wrap = true, color = "text-muted", selectable = true } })
  end
  if d.reply then
    local label, mark, color = agent_of(d)
    kids[#kids + 1] = bubble(label, mark, color, when_of("· last reply, " .. ago(d.ts, now)),
      column{ w = "full", key = "monitor-reply", markdown{ d.reply, size = "read", pills = d.sandbox, selectable = true } })
  end
end

-- The conversation's rows, built once per row (by session, id and what it
-- shows): an event about one step builds that row again, not the 400.
local cmemo = {}
local cbuilt = 0

local STATUS = { ok = { "check", "green", "done" }, error = { "warning", "red", "failed" }, running = { "sparkle", "blue", "running" } }

local function quiet_line(key, ic, t)
  return row{ key = key, gap = 8, w = "full", justify = "center", py = 4,
    icon{ ic, size = 12, color = "text-muted" }, text{ t, size = "caption", color = "text-muted", wrap = true, max_w = 560, selectable = true } }
end

-- One step: its tool's icon, the one-line summary, the result's size, a
-- status mark; pressed (when it has a result), the result's head below.
local function step_row(st, skey, nested)
  local m = STATUS[st.status] or STATUS.ok
  local head = row{ gap = 8, w = "full", px = 8, py = 4, radius = "sm", hover = st.has_head and "hover-subtle" or nil,
    key = "monitor-step-" .. st.id, on = st.has_head and "expand" or nil, arg = st.has_head and { key = skey, id = st.id } or nil,
    help = st.has_head and (st.open and "Hide its output" or "Show the start of its output") or nil,
    nested and column{ w = 16, h = 1 } or false,
    icon{ st.icon, size = 12, color = "text-muted" },
    text{ st.summary, size = "caption", mono = true, color = "text", truncate = true, grow = 1, selectable = true },
    st.size and text{ st.size, size = "caption", color = "text-muted", tabular = true } or false,
    icon{ m[1], size = 12, color = m[2], help = m[3] } }
  if not (st.open and st.head) then return head end
  return column{ gap = 4, w = "full", head,
    column{ key = "monitor-out-" .. st.id, px = 12, py = 8, radius = "md", fill = "floor", w = "full",
      text{ st.head, mono = true, size = "caption", color = "text-muted", wrap = true, selectable = true } } }
end

local function conv_row(r, d, now)
  if r.t == "day" then
    return row{ gap = 12, w = "full", py = 8, key = "monitor-" .. r.id, column{ grow = 1, h = 1, fill = "elevated" }, text{ r.label, size = "caption", color = "text-muted" }, column{ grow = 1, h = 1, fill = "elevated" } }
  elseif r.t == "you" then
    local body = { px = 16, py = 12, gap = 8, radius = "bubble", fill = "bubble-you", max_w = BW, key = "monitor-body-you-" .. r.id, text{ r.text, size = "read", wrap = true, color = "text-bright", selectable = true } }
    -- The pictures the person sent in it (the Rust reads only these): small;
    -- a press on one opens it large, named by its preview's key alone. A
    -- muted line (gone, a GIF) is not pressable.
    if r.pics and #r.pics > 0 then
      local pics = { gap = 8, wrap = true, key = "monitor-pics-" .. r.id }
      for i, p in ipairs(r.pics) do
        pics[#pics + 1] = p.key and column{ key = "monitor-pic-" .. r.id .. "-" .. i, radius = "sm", hover = "hover-subtle",
            on = "zoom", arg = { key = p.key }, help = "Show the picture",
            image{ key = p.key, max_w = math.min(180, BW - 32), max_h = 120 } }
          or text{ p.note, key = "monitor-pic-note-" .. r.id .. "-" .. i, size = "caption", color = "text-muted", wrap = true }
      end
      body[#body + 1] = row(pics)
    end
    return column{ key = "monitor-you-" .. r.id, w = "full",
      bubble("You", "prompt", "text-muted", when_of("· " .. ago(r.at, now)), column(body), true) }
  elseif r.t == "from" then
    -- Typed in by another session or the harness: quiet, never "You".
    local kids = { px = 16, py = 12, gap = 8, radius = "bubble", fill = "bubble-agent", max_w = BW,
      text{ r.text ~= "" and r.text or "A message from another session.", wrap = true, color = "text-muted", selectable = true } }
    if r.long then
      kids[#kids + 1] = row{ button{ r.open and "Show less" or "Show all", key = "monitor-fold-" .. r.id, variant = "ghost", dense = true, on = "expand", arg = { key = d.key, id = r.id } } }
    end
    return column{ key = "monitor-from-" .. r.id, w = "full",
      bubble("From " .. r.name, "people", "text-muted", when_of("· " .. ago(r.at, now)), column(kids)) }
  elseif r.t == "claude" then
    -- The agent's text, whoever the agent is (the row's kind keeps its name).
    local label, mark, color = agent_of(d)
    return column{ key = "monitor-claude-" .. r.id, w = "full",
      bubble(label, mark, color, when_of("· " .. ago(r.at, now)),
        column{ w = "full", key = "monitor-body-claude-" .. r.id, markdown{ r.text, size = "read", pills = d.sandbox, selectable = true } }) }
  elseif r.t == "step" then
    return step_row(r, d.key)
  elseif r.t == "group" then
    local m = STATUS[r.status] or STATUS.ok
    local label = r.n .. " steps" .. ((r.errors or 0) > 0 and (" · " .. r.errors .. " failed") or "")
    local kids = { gap = 2, w = "full", key = "monitor-group-" .. r.id,
      row{ gap = 8, w = "full", px = 8, py = 4, radius = "sm", hover = "hover-subtle", key = "monitor-steps-" .. r.id, on = "expand", arg = { key = d.key, id = r.id },
        help = r.open and "Fold the steps" or "Show each step",
        icon{ r.open and "chevron-down" or "chevron-right", size = 12, color = "text-muted" },
        text{ label, size = "caption", weight = "medium", color = "text" },
        icon{ r.icon, size = 12, color = "text-muted" },
        text{ r.summary, size = "caption", mono = true, color = "text-muted", truncate = true, grow = 1, selectable = true },
        icon{ m[1], size = 12, color = m[2], help = m[3] } } }
    if r.open then
      for _, st in ipairs(r.steps or {}) do kids[#kids + 1] = step_row(st, d.key, true) end
    end
    return column(kids)
  elseif r.t == "system" then
    local t = r.text
    if r.compact then t = "Conversation compacted: what came before is summarised for " .. agent_of(d) end
    return quiet_line("monitor-sys-" .. r.id, r.icon or "info", t)
  end
  return false
end

-- A block of the reading column: centred, `READ_W` at most, the side
-- margin around it. `py` its space above and below.
local function reading(py, child)
  return column{ w = "full", align = "center", px = M, py = py, column{ w = "full", max_w = READ_W, child } }
end

-- `stick`: the conversation follows its end (it opens there). Once a fold
-- is pressed it stops following until the next selection: opening a block
-- near the end would otherwise slide everything above it up.
local function feed(d, now, data, stick)
  -- One selection across the conversation's texts: a drag runs across rows.
  local kids = { gap = 16, py = TIGHT and 8 or 16, w = "full", selection_group = true }
  local c = d.conv
  local seen = {}
  if c and (c.state == "ready" or c.state == "missing") and c.rows then
    if c.earlier then
      kids[#kids + 1] = row{ w = "full", justify = "center",
        button{ c.older_loading and "Reading…" or "Show earlier", key = "monitor-earlier", icon = "history", variant = "ghost", dense = true,
          on = "earlier", arg = { key = d.key }, busy = c.older_loading and true or false, help = "The earlier part of the conversation" } }
    elseif c.truncated then
      kids[#kids + 1] = quiet_line("monitor-truncated", "info", "Earlier conversation is not kept")
    end
    if c.continues and not c.earlier then
      kids[#kids + 1] = quiet_line("monitor-continues", "history", "This session continues an earlier one, not shown here")
    end
    -- Who answers is part of a row's signature (its name and mark are drawn).
    local alabel, amark = agent_of(d)
    for _, r in ipairs(c.rows) do
      local mk = d.key .. "|" .. r.id
      local sig = r.sig .. "|" .. BW .. "|" .. (r.at and ago(r.at, now) or "") .. "|" .. alabel .. "|" .. amark
      local m = cmemo[mk]
      if not (m and m.sig == sig) then
        cbuilt = cbuilt + 1
        m = { sig = sig, el = conv_row(r, d, now) }
        cmemo[mk] = m
      end
      seen[mk] = true
      if m.el then kids[#kids + 1] = m.el end
    end
    if #c.rows == 0 then
      kids[#kids + 1] = row{ w = "full", justify = "center", py = 24,
        text{ "Nothing said yet in this session.", key = "monitor-conv-empty", color = "text-muted", wrap = true } }
    end
  else
    summary(d, now, kids)
    local why = c and (c.state == "partial" and c.partial
      or c.state == "loading" and "Reading the conversation…"
      or c.state == "error" and ("The conversation could not be read: " .. tostring(c.error)))
      or "sbxw has no conversation for this session: its last prompt, what it does now and its last reply."
    kids[#kids + 1] = text{ why, key = "monitor-conv-note", color = "text-muted", wrap = true }
  end
  for k in pairs(cmemo) do if not seen[k] then cmemo[k] = nil end end
  if c and c.error and c.state ~= "error" then
    kids[#kids + 1] = row{ gap = 8, w = "full", key = "monitor-conv-error",
      text{ "The last read failed; what is shown may be behind.", color = "text-muted", wrap = true, grow = 1 },
      button{ "Try again", key = "monitor-retry", variant = "ghost", dense = true, on = "retry", arg = { key = d.key } } }
  elseif c and c.state == "error" then
    kids[#kids + 1] = row{ button{ "Try again", key = "monitor-retry", variant = "ghost", dense = true, on = "retry", arg = { key = d.key } } }
  end
  -- What it does now, pinned under the conversation while it works, then the cards.
  if d.now then
    kids[#kids + 1] = row{ gap = 8, px = 12, py = 8, radius = "card", fill = "surface", w = "full", key = "monitor-now",
      icon{ "sparkle", size = 12, color = "blue" }, text{ "Now", size = "caption", weight = "medium", color = "blue" },
      text{ d.now, mono = d.now_mono ~= false, size = "caption", color = "text", truncate = true, grow = 1 }, when_of(ago(d.ts, now)) }
  end
  if d.question then
    kids[#kids + 1] = question_card(d, data)
  elseif d.permission then
    kids[#kids + 1] = permission_card(d)
  end
  if #kids == 0 then
    kids[#kids + 1] = text{ "Nothing to read yet: the session has not reported a prompt or a reply.", color = "text-muted", wrap = true }
  end
  -- The scroll spans the detail (its bar at the pane's edge, the wheel
  -- anywhere); the column inside it is the reading column.
  return scroll{ grow = 1, fade = 12, stick_bottom = stick ~= false, key = "monitor-conv-" .. d.key, reading(0, column(kids)) }
end

local function draft_of(state, d)
  local dr = (state.drafts or {})[d.key]
  -- A draft typed before the last send went with it.
  if dr and dr.gen == d.sent then return dr.text end
  return ""
end

-- The files attached to this session's next Send: name (cut by the core),
-- size, why it needs a look or cannot go, a remove cross.
local function chips(d)
  local files = d.files or {}
  if #files == 0 then return false end
  local kids = { gap = 8, w = "full", wrap = true, key = "monitor-attached" }
  for _, f in ipairs(files) do
    local tone = f.state == "refused" and "red" or f.state == "look" and "amber" or f.state == "uploaded" and "green" or "text-muted"
    local ic = f.state == "refused" and "close" or f.state == "look" and "shield" or f.state == "uploaded" and "check" or "file"
    kids[#kids + 1] = row{ gap = 4, px = 8, h = f.img and 40 or 24, radius = "sm", border = f.state == "ok" and "elevated" or tone, key = "monitor-file-" .. f.id, help = f.why,
      f.img and image{ key = f.img, max_w = 48, max_h = 32 } or icon{ ic, size = 12, color = tone },
      text{ f.name, size = "caption", color = "text", truncate = true, max_w = 260 },
      text{ f.sending and string.format("%d%%", math.floor((f.progress or 0) * 100)) or f.size, size = "caption", color = "text-muted", tabular = true },
      button{ icon = "close", key = "monitor-file-remove-" .. f.id, variant = "ghost", dense = true, on = "unattach", arg = { key = d.key, id = f.id },
        disabled = d.sending == true, help = "Remove it: it is not sent" } }
  end
  return row(kids)
end

-- The completion list (the phone's rcSkillMatches): while the draft is `/`
-- and a partial name with no space yet, the skills and commands whose name
-- starts with it, then those that hold it. Names and descriptions come
-- from the sandbox: data, checked and cleaned by the Rust (cmds.rs), drawn
-- as text. `nil` when the draft is not a partial name.
local function slash_query(draft)
  return string.match(draft, "^/([%w:_%-]*)$")
end

local function slash_matches(d, draft)
  local q = slash_query(draft)
  local items = ((d.commands or {}).items) or {}
  if not q then return {} end
  q = string.lower(q)
  local first, then_ = {}, {}
  for _, it in ipairs(items) do
    local n = it.name or ""
    if string.sub(n, 1, #q) == q then first[#first + 1] = it
    elseif string.find(n, q, 1, true) then then_[#then_ + 1] = it end
  end
  for _, it in ipairs(then_) do first[#first + 1] = it end
  return first
end

-- At most this many rows show; the window follows the selection.
local LIST_ROWS = 8

-- The open list's selection (1-based), kept while the draft stays the same.
local function list_sel(state, d, draft, n)
  local cl = state.cl
  local i = (cl and cl.key == d.key and cl.text == draft) and cl.i or 1
  return math.max(1, math.min(i, n))
end

local function slash_list(d, matches, i, gen, draft)
  local top = math.max(1, math.min(i - LIST_ROWS // 2, #matches - LIST_ROWS + 1))
  local kids = { gap = 0, w = "full", px = 4, py = 4, radius = "card", fill = "surface", key = "monitor-cmds" }
  for j = top, math.min(#matches, top + LIST_ROWS - 1) do
    local it = matches[j]
    kids[#kids + 1] = row{ key = "monitor-cmd-" .. it.name, gap = 8, w = "full", px = 8, py = 4, radius = "sm", selected = j == i,
      fill = j == i and "active-bg" or nil, hover = "hover-subtle", on = "pick_cmd", arg = { key = d.key, gen = gen, name = it.name }, keep_focus = true,
      help = "/" .. it.name,
      text{ "/" .. it.name, weight = "medium", mono = true, color = "text-bright", truncate = true, max_w = 240 },
      text{ it.desc or "", size = "caption", color = "text-muted", truncate = true, grow = 1 } }
  end
  local more = #matches > LIST_ROWS and string.format("%d of %d · ", i, #matches) or ""
  kids[#kids + 1] = text{ more .. "Up and Down move, Tab or Enter completes, Escape closes", size = "caption", color = "text-muted",
    truncate = true, px = 8, py = 4, key = "monitor-cmds-hint" }
  return column(kids)
end

-- The composer: one rounded frame (the core's `frame = "compose"`: its
-- ground, edge and focus ring) holding the files, the field and, on a line
-- inside it, Attach, where the words go, the microphone and Send.
local function composer(state, d, data)
  local c = d.compose
  -- Read only (its sandbox's agent takes no typed words from sbxw): no
  -- field, no Attach, no Send; one quiet line where they would be. The
  -- sentence is the daemon's or the Rust's: data, drawn as text.
  if c.read_only then
    return text{ c.why, key = "monitor-readonly", size = "caption", color = "text-muted", wrap = true, px = 16 }
  end
  local covered = (data.app or {}).covered == true
  local can = c.can and not covered and not d.sending
  local draft = draft_of(state, d)
  local files = d.files or {}
  local refused = false
  for _, f in ipairs(files) do if f.state == "refused" then refused = true end end
  local narrow = ((data.app or {}).overlay or {}).w or 1000
  -- Dictation (the core's, dictate.rs): what it does in this field now.
  local dict = (data.app or {}).dictation or {}
  local function here(x) return x and x.screen == "monitor" and x.input == "monitor-compose" end
  local rec = here(dict.recording) and dict.recording or nil
  local writing = here(dict.transcribing)
  local note = here(dict.notice) and dict.notice.text or nil
  local listening = false
  if rec then
    listening = row{ gap = 8, w = "full", key = "monitor-dictating",
      dot{ tone = "red" },
      text{ string.format("Listening %d:%02d", rec.secs // 60, rec.secs % 60), size = "caption", weight = "medium", color = "red-text", tabular = true },
      column{ w = 80, progress{ value = rec.level, tone = "red" } },
      text{ rec.held and ("Release " .. dict.key .. " to put the words in the field. Escape cancels.") or "Press the microphone again to put the words in the field. Escape cancels.",
        size = "caption", color = "text-muted", truncate = true, grow = 1 } }
  elseif writing then
    listening = text{ "Writing down your words, masked first…", size = "caption", color = "text-muted", key = "monitor-dictating" }
  elseif note then
    listening = text{ note, size = "caption", color = "text-muted", wrap = true, key = "monitor-dictate-note" }
  end
  -- The completion list: shown while the draft is a partial name with
  -- matches and Escape did not close it for this very draft.
  local matches = (c.can and not c.no_commands) and slash_matches(d, draft) or {}
  local esc = state.esc
  local open = #matches > 0 and not (esc and esc.key == d.key and esc.text == draft)
  local sel = open and list_sel(state, d, draft, #matches) or 1
  local names = {}
  if open then for j, it in ipairs(matches) do names[j] = it.name end end
  return column{ gap = 8, w = "full",
    open and slash_list(d, matches, sel, d.sent, draft) or false,
    column{ frame = "compose", gap = 8, px = 16, py = TIGHT and 8 or 12, w = "full", key = "monitor-box",
      chips(d),
      -- Enter sends (the Send press, its checks in the Rust), Shift+Enter is
      -- a new line; while the list is open its keys are the list's.
      textarea{ id = "monitor-compose", rows = 2, size = "read", value = draft, disabled = not c.can, tone = "compose", enter = "send",
        -- An agent with no skills of sbxw's (`compose.no_commands`): no word of a list.
        placeholder = c.can and ("Write to " .. c.target .. "… Enter sends, Shift+Enter starts a new line" .. (c.no_commands and "" or ", / lists the skills")) or "",
        on = "typed", on_submit = "submit", on_list_key = open and "list_key" or nil,
        arg = { key = d.key, gen = d.sent, can = c.can, files = #files, need = d.commands == nil and not c.no_commands, names = names, sel = sel, text = draft } },
      listening,
      row{ gap = 8, w = "full",
        -- A session that takes words only (`compose.no_files`, its row's
        -- `session_files`): no Attach, not a greyed one.
        not c.no_files and button{ narrow >= 640 and "Attach" or nil, key = "monitor-attach", icon = "plus", variant = "ghost", on = "attach", arg = { key = d.key },
          disabled = not can or d.attach_max == true,
          help = "Attach a file to what you send (the system's file dialog); you can also drop files here or paste a picture" } or false,
        row{ gap = 8, grow = 1, min_w = 0,
          text{ "To", color = "text-muted" }, square(data, d.sandbox),
          text{ c.target, weight = "medium", color = "text", truncate = true, grow = 1, key = "monitor-target" } },
        button{ key = "monitor-dictate", icon = "mic", variant = rec and "danger" or "ghost", on = "dictate",
          disabled = not rec and not can,
          keys = (not rec and can) and { dict.key or "F9" } or nil,
          help = rec and "Listening: press again to put the words in the field, Escape cancels"
            or (not c.can and c.why)
            or ("Dictate: press, speak, press again (or hold " .. (dict.key or "F9") .. "). The words are masked and put in the field; nothing is sent") },
        button{ #files > 0 and "Send…" or "Send", key = "monitor-send", icon = "send", variant = "primary", on = "send", arg = { key = d.key, gen = d.sent, files = #files },
          disabled = not can or refused or (draft == "" and #files == 0),
          help = #files > 0 and "Opens the core's dialog with your words in full, the files and the session they go to. Enter in the box does the same; Shift+Enter starts a new line"
            or "Sends your words to this session now (masked first). Enter in the box does the same; Shift+Enter starts a new line", keys = { "↩" } } } },
    (not c.can) and text{ c.why, size = "caption", color = "text-muted", wrap = true, px = 16 } or false }
end

-- The session's head: who it is and its state, then where it works, what
-- it cost and the ways to its terminal, commits, files and worktree.
local function header(d, data)
  local _, _, agent_color = agent_of(d)
  return column{ gap = 4, w = "full", key = "monitor-head",
    row{ gap = 8, w = "full", min_w = 0,
      square(data, d.sandbox),
      text{ d.sandbox, size = "title", weight = "semibold", color = "text-bright", truncate = true },
      text{ d.name, color = "text-muted" },
      badge{ d.word, tone = d.tone },
      spacer{},
      d.model and text{ d.effort and (d.model .. " · " .. d.effort) or d.model, key = "monitor-model", size = "caption", color = agent_color } or false,
      text{ d.cost or "–", size = "caption", color = "text-muted", help = d.cost_help } },
    row{ gap = 4, w = "full", min_w = 0,
      text{ d.strip, size = "caption", color = "text-muted", truncate = true, grow = 1 },
      button{ icon = "terminal", key = "monitor-terminal", tone = "green", variant = "ghost", dense = true, on = "link", arg = { name = "monitor_terminal", key = d.key },
        help = d.pane and ("Its terminal, in pane " .. d.pane .. " (the view closes)") or "Open its terminal (the view closes)" },
      button{ icon = "history", key = "monitor-commits", tone = "blue", variant = "ghost", dense = true, on = "link", arg = { name = "monitor_commits", key = d.key }, help = "Its commits" },
      button{ icon = "folder", key = "monitor-files", tone = "blue", variant = "ghost", dense = true, on = "link", arg = { name = "monitor_files", key = d.key }, help = "Its files" },
      button{ icon = "branch", key = "monitor-worktrees", tone = "blue", variant = "ghost", dense = true, on = "link", arg = { name = "monitor_worktrees", key = d.key }, help = "Its worktree" } } }
end

-- The selected session: its head, the conversation and the composer, each
-- in the reading column; `back` (a narrow pane) the way to the list above.
local function detail(state, d, data, now, back)
  return column{ h = "full", grow = 1, w = "full", key = "monitor-detail",
    reading(TIGHT and 8 or 12, column{ gap = 8, w = "full", back and row{ w = "full", back } or false, header(d, data) }),
    feed(d, now, data, state.unstuck ~= d.key),
    reading(TIGHT and 8 or 16, composer(state, d, data)) }
end

-- One thing said in the middle of the view: a headline, a sentence, at
-- most one action.
local function centred(key, title, line, action)
  return column{ key = key, gap = 8, pad = 24, w = "full", h = "full", align = "center", justify = "center",
    text{ title, size = "display", weight = "semibold", color = "text-bright" },
    line and text{ line, color = "text-muted", wrap = true, max_w = READ_W } or false,
    action and row{ py = 8, action } or false }
end

local function empty(view)
  if view then
    return centred("monitor-empty", "No session yet", "A session that starts in a sandbox shows here: who needs you first, then who works.")
  end
  return centred("monitor-empty", "Loading the sessions", nil, button{ "Show the sessions", key = "monitor-load", on = "load", tone = "blue", large = true })
end

local screen = {
  init = function() return { drafts = {} } end,
  render = function(state, data)
    local v = data.monitor
    local ow = ((data.app or {}).overlay or {}).w or 1000
    local solo = alone(data)
    -- The detail's width: the pane area less its 12 pt padding on each
    -- side (and less the list, beside it); the reading column inside it.
    local dw = ((overlay_wide(data) and not solo) and (ow - LIST_W - 1) or ow) - 24
    M = dw >= 600 and 32 or 24
    BW = math.max(120, math.floor(math.min(READ_W, dw - 2 * M) * 0.8))
    TIGHT = (((data.app or {}).overlay or {}).h or 800) < 560
    local leads = v and (v.leads or {}).on == true
    if not v or (#(v.rows or {}) == 0 and not leads) then
      memo = {}
      return empty(v)
    end
    local now, counts, d = v.now, v.counts or {}, v.detail
    if solo then
      -- The sidebar lists the sessions: the conversation alone, its header
      -- and its composer, the whole width. Leads only with no leader: said here.
      memo = {}
      if not d and not leads then return empty(v) end
      if not d then
        return column{ h = "full", w = "full", key = "monitor-alone",
          centred("monitor-leads-empty", "No team leader is running", "A sandbox whose lead runs a plan shows its sessions in the sidebar. Turn Leads only off, in the top bar, to show every session.") }
      end
      return column{ h = "full", w = "full", key = "monitor-alone", detail(state, d, data, now) }
    end
    local groups = (data.app or {}).groups or {}
    local rows = { gap = 2, px = 4, py = 4, w = "full", group = "list", key = "monitor-list" }
    local last
    local seen = {}
    for _, r in ipairs(v.rows) do
      -- Team leads on: each leader with its team, no state headings.
      if not leads and r.group ~= last then
        local title = r.group == "you" and "Needs you" or r.group == "working" and "Working" or r.group == "idle" and "Idle" or "Ended"
        rows[#rows + 1] = heading(title, counts[r.group] or 0)
        last = r.group
      end
      rows[#rows + 1] = list_row(r, r.key == v.sel, now, groups[r.sandbox])
      seen[r.key] = true
    end
    for k in pairs(memo) do if not seen[k] then memo[k] = nil end end
    if leads and #v.rows == 0 then
      rows[#rows + 1] = column{ key = "monitor-leads-empty", gap = 4, px = 8, py = 12, w = "full",
        text{ "No team leader is running", weight = "medium", color = "text-bright" },
        text{ "A sandbox whose lead runs a plan shows here with its threads. Turn Leads only off, in the top bar, to show every session.", size = "sm", color = "text-muted", wrap = true } }
    end
    local more = more_rows(v.count, { key = "monitor-more", on = "more", what = "sessions" })
    if more then rows[#rows + 1] = more end
    local you = counts.you or 0
    local head_text = leads and "Team leaders and their threads" or (counts.total or 0) .. " session" .. ((counts.total or 0) == 1 and "" or "s")
    local top = row{ px = 12, py = 8, gap = 8, w = "full", min_w = 0,
      -- The view's title says "Sessions" already: the list's head is its
      -- count. It clips (whole in its tooltip); what needs you never does.
      text{ head_text, key = "monitor-count", size = "sm", weight = "medium", color = "text-muted", truncate = true, grow = 1, help = head_text },
      you > 0 and button{ you .. " need" .. (you == 1 and "s" or "") .. " you", key = "monitor-next", tone = "amber", dense = true, on = "next",
        help = "The next session that needs you", keys = { "N" } }
        or text{ "Nothing needs you", key = "monitor-calm", size = "sm", color = "text-muted" } }
    -- Wide (beside the detail): a fixed width, enough for a sandbox and a
    -- thread name (each clips on its own); the detail takes the rest.
    local side = overlay_wide(data) and d
    local left = column{ gap = 0, w = side and LIST_W or "full", h = "full", min_w = 0, key = "monitor-list-col", top, scroll{ grow = 1, column(rows) } }
    if not overlay_wide(data) or not d then
      -- Narrow: the list, or the session a press opened, with the way back.
      if d and state.open == d.key then
        return column{ h = "full", w = "full",
          detail(state, d, data, now, button{ "All sessions", key = "monitor-back", icon = "threads", variant = "ghost", dense = true, on = "back" }) }
      end
      return column{ h = "full", w = "full", left }
    end
    return row{ h = "full", w = "full", gap = 0, align = "stretch", key = "monitor-columns",
      left, column{ w = 1, h = "full", fill = "border", key = "monitor-divider" }, column{ grow = 1, h = "full", min_w = 0, detail(state, d, data, now) } }
  end,
  actions = {
    load = function() return intent("monitor_open", {}) end,
    pick = function(state, key)
      state.open = key
      state.unstuck = nil
      return intent("monitor_select", { key = key })
    end,
    back = function(state) state.open = nil end,
    next = function() return intent("monitor_next", {}) end,
    more = function() return intent("monitor_more", {}) end,
    dictate = function() return intent("dictate", { input = "monitor-compose" }) end,
    link = function(_, a) return intent(a.name, { key = a.key }) end,
    choose = function(_, a) return intent("monitor_pick", { key = a.key, step = a.step, option = a.option }) end,
    -- Typing sends nothing: the draft is kept, by session.
    typed = function(state, a, text)
      state.drafts = state.drafts or {}
      state.drafts[a.key] = { text = text or "", gen = a.gen }
      -- The first `/` of a partial name: the Rust reads this sandbox's
      -- skills and commands (once; nothing is sent).
      if a.need and slash_query(text or "") then return intent("monitor_commands", { key = a.key }) end
    end,
    -- Words, files, or both: the core's Rust checks what may go.
    -- Words alone go at once (`monitor_say`, the core takes it only from this
    -- press); with files, the core's dialog shows them first (`monitor_send`).
    send = function(state, a)
      local dr = (state.drafts or {})[a.key]
      local text = (dr and dr.gen == a.gen) and dr.text or ""
      local words = string.find(text, "%S") ~= nil
      if words and (a.files or 0) == 0 then return intent("monitor_say", { key = a.key, text = text }) end
      -- No words: no `text` (files alone; the Rust says when nothing would go).
      return intent("monitor_send", { key = a.key, text = words and text or nil })
    end,
    -- Enter (Cmd or Ctrl+Enter too): the Send press. A closed composer, or
    -- no words and no file, sends nothing; the Rust checks the rest.
    submit = function(state, a, text)
      state.drafts = state.drafts or {}
      state.drafts[a.key] = { text = text or "", gen = a.gen }
      local words = string.find(text or "", "%S") ~= nil
      if not a.can or (not words and (a.files or 0) == 0) then return nil end
      if words and (a.files or 0) == 0 then return intent("monitor_say", { key = a.key, text = text }) end
      return intent("monitor_send", { key = a.key, text = words and text or nil })
    end,
    -- The completion list's keys, while it is open (the field keeps the keyboard).
    list_key = function(state, a, k)
      local n = #(a.names or {})
      if k == "up" or k == "down" then
        local i = math.max(1, math.min(n, (a.sel or 1) + (k == "up" and -1 or 1)))
        state.cl = { key = a.key, text = a.text, i = i }
      elseif (k == "tab" or k == "enter") and n > 0 then
        local name = a.names[math.max(1, math.min(n, a.sel or 1))]
        state.drafts = state.drafts or {}
        state.drafts[a.key] = { text = "/" .. name .. " ", gen = a.gen }
        state.cl = nil
      elseif k == "escape" then
        state.esc = { key = a.key, text = a.text }
      end
    end,
    pick_cmd = function(state, a)
      state.drafts = state.drafts or {}
      state.drafts[a.key] = { text = "/" .. a.name .. " ", gen = a.gen }
      state.cl = nil
    end,
    attach = function(_, a) return intent("monitor_attach", { key = a.key }) end,
    expand = function(state, a)
      state.unstuck = a.key
      return intent("monitor_expand", { key = a.key, id = a.id })
    end,
    earlier = function(_, a) return intent("monitor_earlier", { key = a.key }) end,
    retry = function(_, a) return intent("monitor_retry", { key = a.key }) end,
    zoom = function(_, a) return intent("monitor_picture", { key = a.key }) end,
    unattach = function(_, a) return intent("monitor_attach_remove", { key = a.key, id = a.id }) end,
  },
}

-- What the tests read: rows built since the screen loaded.
screen.built = function() return built end
screen.conv_built = function() return cbuilt end

return screen
