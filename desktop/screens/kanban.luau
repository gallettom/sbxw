-- The Kanban (feat/kanban/): the Dashboard's second view. Five columns side by
-- side (Planned, In progress, In test, Ready to merge, Merged; a daemon with
-- ticket sources puts Backlog first, the tracker's issues), each with its
-- count and its cards stacked and scrolling inside it; under 900 pt one
-- column at a time with a column picker. Pressing a card opens its ticket
-- as a panel over the board (not a second column); Escape, its cross or a
-- press outside closes it.
--
-- Everything here comes ready from Rust (model.rs): each card's column (the
-- daemon's), its texts already clipped, its marks, its element key, the
-- counts. The screen does no string work per card: it picks one of two
-- prepared titles by one comparison of the column's width, and lays out.
--
-- Ticket and agent words are data: drawn as text (the prose face, pills),
-- never as a control. A tracker's words (an issue's title, its key) too: the
-- issue's link opens only through Rust, which keeps the url.
--
-- Drag and drop: a card Rust marks `drag` (its payload, "<column>|<id>")
-- can be dragged. While one is, `data.app.drag` names it and the target
-- under the pointer: the columns Rust says take it (`to`) are marked, the
-- one under the pointer tinted, and inside Planned the cards of its order
-- group (`order`) take it before or after them, with an insertion mark. A
-- drop runs the intents the buttons run (Move to Planned, Move to Backlog,
-- Send to the lead, the moves); Rust does the call. Under 900 pt (one
-- column at a time) a drag only reorders inside Planned.

local function nz(s) return s ~= nil and s ~= "" end

local function note(t, color)
  return text{ t, size = "sm", color = color or "text-muted", wrap = true }
end

local VIEWS = { { id = "conversation", label = "Conversation" }, { id = "kanban", label = "Kanban" } }

-- The sandbox beside the overlay's title ("Dashboard in [web-app v]").
local function scope(ui)
  return row{ key = "title-slot", gap = 8,
    select{ id = "kanban-sandbox", value = ui.scope or "", items = ui.sandboxes or {}, on = "scope",
      scope = { kind = "sandbox", all = true } } }
end

local function mark(m)
  if m.quiet then return text{ m.label, size = "xs", color = "text-muted", help = m.help } end
  return badge{ m.label, tone = m.tone or "neutral", help = m.help }
end

local function marks(c)
  local r = { gap = 4, wrap = true, w = "full" }
  for _, m in ipairs(c.marks or {}) do r[#r + 1] = mark(m) end
  return row(r)
end

-- An imported card's issue key, a link to it, and on a Backlog card the one
-- way out: "Move to Planned".
local function origin(c)
  local o = c.origin
  if not o then return false end
  return row{ gap = 4, w = "full", wrap = true,
    o.open and button{ o.key or "", icon = "link", variant = "ghost", dense = true, on = "issue", arg = c.id, key = o.el, help = o.open_help } or
      text{ o.key or "", size = "xs", mono = true, color = "text-muted", help = o.open_help },
    spacer{},
    c.plan and button{ "Move to Planned", variant = "ghost", tone = "blue", dense = true, on = "plan", arg = c.id, key = c.plan.el, help = "Planned is where a lead takes tickets from" } or false }
end

-- The place a card dropped here lands: the cards part, and a line in the
-- accent crosses the column there (theme.drag.mark thick, in an 8 pt gap of
-- its own: the column's gap on its other side).
local function insert_slot(at)
  return column{ key = "kanban-insert-slot", w = "full", h = theme.drag.mark + theme.space.sm,
    justify = at == "before" and "start" or "end",
    column{ key = "kanban-insert", w = "full", h = theme.drag.mark, radius = "pill", fill = "accent" } }
end

local card_body -- below: the card itself

-- `dd`: the drag under way (`data.app.drag` and the dragged card), if any;
-- `prev`, `next`: the cards around this one in its column (a drop next to
-- the dragged card's own place does nothing, so it draws no mark).
local function card(c, wide, dd, narrow, prev, next)
  local dragged = dd and dd.card and dd.card.id == c.id
  -- Takes the dragged card before or after it: same order group, not itself.
  local takes = dd and dd.card and dd.card.order and c.order == dd.card.order and not dragged
  local el = card_body(c, wide, narrow, dragged)
  if not takes then return el end
  -- The target wraps the card and the slot that opens beside it, so the
  -- pointer stays on it while the cards part.
  local at = nil
  if dd.over == c.id then
    local own = (dd.at == "before" and prev == dd.card.id) or (dd.at == "after" and next == dd.card.id)
    if not own then at = dd.at end
  end
  return column{ key = c.id .. "-drop", w = "full", drop = c.id, on_drop = "drop",
    at == "before" and insert_slot("before") or false,
    el,
    at == "after" and insert_slot("after") or false }
end

-- A card: its number, title, marks, thread; draggable when Rust says so.
card_body = function(c, wide, narrow, dragged)
  return column{ key = c.id, on = "open", arg = c.id, selected = c.selected,
    gap = 4, px = 12, py = 8, radius = "md", w = "full",
    fill = c.selected and "active-bg" or "surface", border = c.border, lift = "card", hover = "hover-subtle",
    help = c.help,
    drag = (c.drag and (not narrow or c.order)) and c.drag or nil,
    opacity = dragged and theme.drag.source or nil,
    row{ gap = 8, w = "full",
      c.team_color and column{ w = 8, h = 8, radius = "mark", fill = c.team_color, help = c.team_help } or false,
      text{ c.num or "", size = "xs", mono = true, color = "text-muted", help = c.thread_card and "A thread with no ticket: its plan's goal" or nil },
      c.sandbox_label and text{ c.sandbox_label, size = "xs", mono = true, color = "text-muted", truncate = true, max_w = 120 } or false,
      spacer{},
      text{ c.age or "", size = "xs", color = "text-muted" } },
    text{ wide and (c.title_long or "") or (c.title or ""), size = "sm", wrap = true, color = "text-bright" },
    #(c.marks or {}) > 0 and marks(c) or false,
    origin(c),
    c.thread and row{ gap = 8, w = "full",
      dot{ tone = c.thread_tone or "neutral" },
      text{ c.thread, size = "xs", mono = true, color = c.thread_color or "text-muted", truncate = true, grow = 1 } } or false,
  }
end

-- The sandbox's ticket source: its status line and its button. Absent with
-- every sandbox shown, and with a daemon that has no sources.
local function source(s)
  if not s then return false end
  return row{ gap = 8, w = "full", key = "kanban-source", px = 4,
    icon{ "link", size = 12, color = "text-muted" },
    dot{ tone = s.tone or "neutral" },
    text{ s.text or "", size = "xs", color = s.failed and "red" or "text-muted", truncate = true, grow = 1, help = s.help, key = "kanban-source-line" },
    s.on and button{ "Refresh", icon = "reload", variant = "ghost", dense = true, on = "source_refresh", key = "kanban-source-refresh", disabled = s.syncing == true, help = s.syncing and "Syncing now" or "Sync with the tracker now" } or false,
    button{ s.on and "Source…" or "Connect", variant = "ghost", tone = s.on and nil or "blue", dense = true, on = "source", key = "kanban-source-open", help = s.on and "The ticket source: its repository, its label, what sbxw writes there" or "Import a repository's issues as Backlog tickets" } }
end

local function head(col, ui)
  return row{ gap = 8, w = "full", px = 4, h = 28, key = col.el_head,
    dot{ tone = col.tone or "neutral" },
    text{ col.title or "", size = "sm", weight = "semibold", color = "text-bright", truncate = true },
    badge{ tostring(col.count or 0), tone = "neutral", help = col.count_help },
    spacer{},
    col.id == "planned" and button{ icon = "plus", variant = "ghost", dense = true, on = "new", key = "kanban-new-col", help = ui.new_why or "New ticket", disabled = ui.new_why ~= nil, keys = { "N" } } or false }
end

local function lane(col, col_w, ui, narrow, dd)
  local wide = col_w >= 300
  local kids = { gap = 8, w = "full", group = "list" }
  local cards = col.cards or {}
  for i, c in ipairs(cards) do
    kids[#kids + 1] = card(c, wide, dd, narrow, cards[i - 1] and cards[i - 1].id, cards[i + 1] and cards[i + 1].id)
  end
  if #(col.cards or {}) == 0 then
    kids[#kids + 1] = column{ px = 8, py = 12, gap = 8, key = "kanban-empty-" .. col.id, note(col.empty or "Nothing here.", "text-muted"),
      col.id == "planned" and not ui.new_why and button{ "Add a ticket", icon = "plus", variant = "ghost", tone = "blue", dense = true, on = "new", key = "kanban-new-empty" } or false }
  end
  if col.more then
    kids[#kids + 1] = button{ col.more.label, variant = "ghost", tone = "blue", dense = true, on = "more", arg = col.id, key = col.more.el }
  end
  if col.capped then
    kids[#kids + 1] = note("The first cards are drawn: a sandbox of its own shows fewer.", "text-muted")
  end
  if col.older then
    kids[#kids + 1] = button{ col.older.label, variant = "ghost", tone = "blue", dense = true, on = "older", key = col.older.el, help = "Merged cards past the recent ones" }
  end
  -- A column that takes the dragged card: marked; the one under the pointer tinted.
  local takes = dd and dd.card and not narrow and (dd.card.to or {})[col.id] == true
  return column{ gap = 8, h = "full", grow = narrow and 1 or nil, w = (not narrow) and col_w or "full", pad = 8, radius = "md", key = col.el_lane,
    fill = (takes and dd.over == col.id) and "accent-tint" or "floor", border = takes and "focus" or nil,
    drop = takes and col.id or nil, on_drop = takes and "drop" or nil,
    head(col, ui),
    scroll{ key = col.el_scroll, fade = 12, column(kids) } }
end

-- The ticket, as a panel over the board.
local function panel(t, ow)
  if not t then return false end
  local w = math.min(640, ow - 48)
  local kids = { gap = 12, w = "full", px = 4 }
  kids[#kids + 1] = row{ gap = 8, w = "full",
    text{ t.num or "", size = "sm", mono = true, color = "text-muted" },
    nz(t.column_label) and badge{ t.column_label, tone = t.column_tone or "neutral" } or false,
    spacer{},
    button{ icon = "note", variant = "ghost", dense = true, on = "edit", key = "kanban-edit", help = t.edit_why or "Edit the title, description and files", disabled = (not t.editable) or t.loading },
    button{ icon = "trash", variant = "ghost", tone = "red", dense = true, on = "delete", key = "kanban-delete", help = t.delete_why, disabled = (not t.deletable) or t.loading },
    button{ icon = "close", variant = "ghost", dense = true, on = "close", key = "kanban-close", help = "Close", keys = { "Esc" } } }
  if #(t.marks or {}) > 0 then
    local m = { gap = 4, wrap = true }
    for _, x in ipairs(t.marks) do m[#m + 1] = mark(x) end
    kids[#kids + 1] = row(m)
  end
  kids[#kids + 1] = text{ t.title or "", size = "lg", weight = "semibold", wrap = true, color = "text-bright", key = "kanban-panel-title" }
  if t.imported then
    local im = t.imported
    kids[#kids + 1] = row{ gap = 8, w = "full", wrap = true, key = "kanban-imported",
      text{ im.key or "", size = "xs", mono = true, color = "text-muted" },
      text{ im.line or "", size = "xs", color = "text-muted", wrap = true, grow = 1 },
      button{ im.open_label or "Open", icon = "link", variant = "ghost", dense = true, on = "issue", arg = "", key = "kanban-issue", disabled = not im.open, help = im.open_help } }
  end
  -- The writes to its issue: one that fails (red), or a comment kept as first written.
  if t.write then
    kids[#kids + 1] = text{ t.write.line or "", size = "xs", color = t.write.failed and "red" or "text-muted", wrap = true, key = "kanban-write" }
  end
  if t.comment_line then
    kids[#kids + 1] = text{ t.comment_line, size = "xs", color = "text-muted", wrap = true, key = "kanban-comment" }
  end
  if t.plan then
    kids[#kids + 1] = row{ gap = 8, w = "full",
      text{ "In Backlog until you move it: a lead takes tickets from Planned.", size = "xs", color = "text-muted", wrap = true, grow = 1 },
      button{ "Move to Planned", tone = "blue", dense = true, on = "plan", arg = "", key = "kanban-plan" } }
  end
  if t.loading then kids[#kids + 1] = note("Reading the ticket…") end
  if nz(t.description) then kids[#kids + 1] = text{ t.description, wrap = true, pills = t.sandbox or true, key = "kanban-panel-description" } end
  if #(t.files or {}) > 0 then
    local pics = { gap = 8, wrap = true }
    local chips = { gap = 8, wrap = true, w = "full" }
    for _, f in ipairs(t.files) do
      -- A press on a preview opens it large (kanban_picture: only a view).
      if f.img then pics[#pics + 1] = column{ key = f.el_pic, radius = "xs", hover = "hover-subtle", on = "picture", arg = f.id, help = "Show the picture",
        image{ key = f.img, max_w = 180, max_h = 120 } } end
      chips[#chips + 1] = row{ gap = 4, px = 8, h = 24, radius = "pill", fill = "elevated", hover = "active-bg", key = f.el, on = "file", arg = f.id, help = f.help,
        icon{ f.icon or "file", size = 12, color = "text-muted" },
        text{ f.name or "", size = "xs", truncate = true, max_w = 220 },
        text{ f.size or "", size = "xs", color = "text-muted" },
        t.editable and button{ icon = "close", variant = "ghost", compact = true, on = "remove_file", arg = f.id, key = f.el_remove, help = "Remove this file", tab_stop = false } or false }
    end
    kids[#kids + 1] = column{ gap = 8, w = "full", text{ t.files_label or "Files", size = "xs", color = "text-muted" }, #pics > 0 and row(pics) or false, row(chips),
      t.files_note and text{ t.files_note, size = "xs", color = "text-muted", wrap = true, key = "kanban-files-note" } or false }
  end
  -- The issue's files that are not files of the ticket: name, why, its link.
  if #(t.not_fetched or {}) > 0 then
    local rows = { gap = 4, w = "full", key = "kanban-not-fetched", text{ "Not fetched from the issue", size = "xs", color = "text-muted" } }
    for _, f in ipairs(t.not_fetched) do
      rows[#rows + 1] = row{ gap = 8, w = "full", key = f.el,
        icon{ "file", size = 12, color = "text-muted" },
        column{ gap = 2, grow = 1, text{ f.name or "", size = "xs", truncate = true }, text{ f.line or "", size = "xs", color = "text-muted", wrap = true } },
        f.open and button{ "Open link", icon = "link", variant = "ghost", dense = true, on = "not_fetched", arg = f.i, key = f.el .. "-open", help = "Open its link on the tracker in the browser" } or false }
    end
    kids[#kids + 1] = column(rows)
  end
  if t.priorities or t.movable or t.validate or t.unplan then
    local r = { gap = 8, w = "full", wrap = true }
    if t.priorities then r[#r + 1] = select{ id = "kanban-priority", value = t.priority or "none", items = t.priorities, on = "priority" } end
    if t.unplan then
      r[#r + 1] = button{ "Move to Backlog", variant = "ghost", dense = true, on = "unplan", arg = "", key = "kanban-unplan", help = "Back among its tracker's issues: no agent takes it until you move it to Planned again" }
    end
    if t.movable then
      r[#r + 1] = button{ "Move up", variant = "ghost", dense = true, on = "move", arg = "up", key = "kanban-move-up", help = "Earlier in Planned, among its priority" }
      r[#r + 1] = button{ "Move down", variant = "ghost", dense = true, on = "move", arg = "down", key = "kanban-move-down", help = "Later in Planned, among its priority" }
      r[#r + 1] = button{ "To the top", variant = "ghost", dense = true, on = "move", arg = "top", key = "kanban-move-top" }
    end
    if t.validate then r[#r + 1] = checkbox{ "Validated on my machine", value = t.validate.on == true, on = "validate", key = "kanban-validate" } end
    kids[#kids + 1] = row(r)
  elseif nz(t.move_why) and not t.thread_card then
    kids[#kids + 1] = text{ t.move_why, size = "xs", color = "text-muted", wrap = true }
  end
  if t.summary and t.summary.offered then
    local sm = t.summary
    kids[#kids + 1] = column{ gap = 8, w = "full", pad = 8, radius = "sm", border = "blue", key = "kanban-summary-offer",
      text{ sm.label or "Post a summary on the issue?", size = "sm", weight = "semibold", color = "text-bright" },
      text{ sm.note or "", size = "xs", color = "text-muted", wrap = true },
      text{ sm.head or "", size = "xs", mono = true, color = "text-muted", wrap = true, key = "kanban-summary-head", help = "Its first line, fixed" },
      textarea{ id = "kanban-summary-text", value = sm.text or "", rows = 6, on = "summary_text" },
      row{ gap = 8, w = "full",
        button{ "Not now", variant = "ghost", dense = true, on = "summary_no", key = "kanban-summary-no", help = "No summary on the issue; not asked again" },
        spacer{},
        button{ "Post on the issue…", icon = "send", tone = "blue", dense = true, on = "summary_post", key = "kanban-summary-post", disabled = sm.post_why ~= nil, help = sm.post_why or "Shown to you before it is posted" } } }
  elseif t.summary and nz(t.summary.label) then
    kids[#kids + 1] = text{ t.summary.label, size = "xs", color = "text-muted", key = "kanban-summary-done" }
  end
  if #(t.rounds or {}) > 0 then
    local q = { gap = 8, w = "full", key = "kanban-rounds", text{ "Questions on its issue", size = "xs", color = "text-muted" } }
    for _, r in ipairs(t.rounds) do
      local rk = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", key = r.el,
        row{ gap = 8, w = "full", dot{ tone = r.tone or "neutral" }, text{ r.state_label or "", size = "xs", grow = 1, wrap = true }, text{ r.when or "", size = "xs", color = "text-muted" } },
        text{ r.question or "", size = "sm", wrap = true, color = "text" },
        text{ r.comments_label or "", size = "xs", color = "text-muted" } }
      for _, c in ipairs(r.comments or {}) do
        rk[#rk + 1] = column{ gap = 2, w = "full", px = 8,
          row{ gap = 8, text{ c.author or "someone", size = "xs", weight = "semibold", mono = true }, text{ c.at or "", size = "xs", color = "text-muted" } },
          text{ c.text or "", size = "sm", wrap = true } }
      end
      q[#q + 1] = column(rk)
    end
    kids[#kids + 1] = column(q)
  end
  if t.thread then
    local th = t.thread
    kids[#kids + 1] = row{ gap = 8, w = "full", wrap = true, key = "kanban-thread",
      dot{ tone = th.tone or "neutral" },
      text{ th.name or "", size = "sm", mono = true, weight = "semibold", color = th.color or "text-bright" },
      text{ th.state or "", size = "xs", color = "text-muted" },
      spacer{},
      button{ "Terminal", icon = "terminal", variant = "ghost", dense = true, on = "link", arg = "terminal", key = "kanban-link-terminal" },
      button{ "Sessions", icon = "inbox", variant = "ghost", dense = true, on = "link", arg = "monitor", key = "kanban-link-monitor" },
      button{ "Commits", icon = "history", variant = "ghost", dense = true, on = "link", arg = "commits", key = "kanban-link-commits" },
      button{ "Worktrees", icon = "branch", variant = "ghost", dense = true, on = "link", arg = "worktrees", key = "kanban-link-worktrees" },
      button{ "Plan", icon = "threads", variant = "ghost", dense = true, on = "link", arg = "plan", key = "kanban-link-plan" } }
  end
  if #(t.history or {}) > 0 then
    local h = { gap = 2, w = "full", key = "kanban-history", text{ "History", size = "xs", color = "text-muted" } }
    for _, e in ipairs(t.history) do
      h[#h + 1] = row{ gap = 8, w = "full", dot{ tone = e.tone or "neutral" }, text{ e.text or "", size = "xs", grow = 1, truncate = true, help = e.text }, text{ e.when or "", size = "xs", color = "text-muted" } }
    end
    kids[#kids + 1] = column(h)
  end
  if not t.thread_card then
    kids[#kids + 1] = row{ gap = 8, w = "full",
      spacer{},
      t.send_why and text{ t.send_why, size = "xs", color = "text-muted", key = "kanban-send-why" } or false,
      button{ "Send to the lead", icon = "send", tone = "blue", on = "send", key = "kanban-send", disabled = t.send_why ~= nil,
        help = t.send_why or "Types one fixed line into the lead's session: the ticket's number and how to read it" } }
  end
  return column{ pin = { top = 0, right = 0, bottom = 0 }, w = w, pad = 16, fill = "surface", border = "elevated", radius = "lg", key = "kanban-panel",
    scroll{ key = "kanban-panel-scroll", column(kids) } }
end

return {
  render = function(_, data)
    local ui = data.kanban_ui or {}
    local ov = (data.app or {}).overlay or {}
    local ow = ov.w or 1200
    local cols = ui.columns or {}
    local n = math.max(1, #cols)
    -- A drag under way: what it carries, the card, the target under the pointer.
    local dd = nil
    local drag = (data.app or {}).drag
    if drag and drag.drag then
      dd = { over = drag.over, at = drag.at }
      for _, col in ipairs(cols) do
        for _, c in ipairs(col.cards or {}) do
          if c.drag == drag.drag then dd.card = c end
        end
      end
    end
    -- 180 pt a column at least, else one column at a time (900 pt for five).
    local narrow = ow < 180 * math.max(5, n)
    local gap = 8
    local col_w = math.floor((ow - 24 - gap * (n - 1)) / n)
    local body
    if ui.loading then
      body = column{ grow = 1, note("Reading the tickets…") }
    elseif narrow then
      local cur
      local items = {}
      for _, c in ipairs(cols) do
        items[#items + 1] = { id = c.id, label = c.picker_label }
        if c.id == ui.col then cur = c end
      end
      cur = cur or cols[1]
      body = column{ gap = 8, grow = 1, w = "full",
        select{ id = "kanban-colpick", value = cur and cur.id or "", items = items, on = "col" },
        cur and lane(cur, ow - 24, ui, true, dd) or false }
    else
      local r = { gap = gap, grow = 1, w = "full", align = "stretch", key = "kanban-board" }
      for _, c in ipairs(cols) do r[#r + 1] = lane(c, col_w, ui, false, dd) end
      body = row(r)
    end
    local dismiss = ui.ticket and column{ pin = { left = 0, top = 0, right = 0, bottom = 0 }, key = "kanban-panel-dismiss", on = "close", opacity = 0.01, help = "Close the ticket" } or false
    return column{ h = "full", gap = 8, w = "full", px = 4,
      scope(ui),
      row{ gap = 8, w = "full", key = "kanban-summary",
        select{ id = "kanban-view", value = "kanban", items = VIEWS, on = "view", switch = true,
          help = "The Dashboard's two views: the team's conversation, or the Kanban of its tickets" },
        text{ ui.counts_line or "", size = "xs", color = "text-muted", truncate = true, grow = 1 },
        button{ "New ticket", icon = "plus", variant = "primary", dense = true, on = "new", key = "kanban-new", keys = { "N" }, disabled = ui.new_why ~= nil, help = ui.new_why or "A ticket for the sandbox shown: a title, a description, files" } },
      source(ui.source),
      ui.error and note(ui.error, "red") or false,
      body,
      dismiss,
      panel(ui.ticket, ow) }
  end,
  actions = {
    scope = function(_, _, v) return intent("kanban_scope", { sandbox = v or "" }) end,
    view = function(_, _, v) if v == "conversation" then return intent("board_show", {}) end end,
    open = function(_, id) return intent("kanban_open", { id = id }) end,
    close = function() return intent("kanban_open", { id = "" }) end,
    new = function() return intent("kanban_new", {}) end,
    col = function(_, _, v) return intent("kanban_column", { column = v }) end,
    more = function(_, c) return intent("kanban_more", { column = c }) end,
    older = function() return intent("kanban_older", {}) end,
    edit = function() return intent("kanban_edit", {}) end,
    delete = function() return intent("kanban_delete", {}) end,
    send = function() return intent("kanban_send", {}) end,
    summary_text = function(_, _, t) return intent("kanban_summary_text", { text = t or "" }) end,
    summary_no = function() return intent("kanban_summary_decline", {}) end,
    summary_post = function() return intent("kanban_summary_post", {}) end,
    file = function(_, id) return intent("kanban_file", { file = id }) end,
    picture = function(_, id) return intent("kanban_picture", { file = id }) end,
    not_fetched = function(_, i) return intent("kanban_not_fetched", { index = i }) end,
    remove_file = function(_, id) return intent("kanban_remove_file", { file = id }) end,
    move = function(_, to) return intent("kanban_move", { to = to }) end,
    priority = function(_, _, v) return intent("kanban_priority", { priority = v }) end,
    validate = function(_, _, on) return intent("kanban_validate", { on = on == true }) end,
    link = function(_, what) return intent("kanban_link", { what = what }) end,
    issue = function(_, id) return intent("kanban_issue", { id = id or "" }) end,
    plan = function(_, id) return intent("kanban_plan", { id = id or "" }) end,
    unplan = function(_, id) return intent("kanban_unplan", { id = id or "" }) end,
    -- A card dropped (`v.drag` its payload, "<column>|<id>"; `target` a
    -- column, or a card it goes before or after): the buttons' intents.
    drop = function(_, target, v)
      local from, id = string.match((v and v.drag) or "", "^(%w+)|(.+)$")
      if not id then return end
      if target == "planned" then return intent("kanban_plan", { id = id }) end
      if target == "backlog" then return intent("kanban_unplan", { id = id }) end
      if target == "progress" then
        if from == "backlog" then return intent("kanban_plan", { id = id, send = true }) end
        return intent("kanban_send", { id = id })
      end
      return intent("kanban_move", { id = id, to = (v.at == "before") and "before" or "after", ref = target })
    end,
    source = function() return intent("kanban_source_open", {}) end,
    source_refresh = function() return intent("kanban_source_refresh", {}) end,
  },
}
