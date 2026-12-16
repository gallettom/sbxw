-- Review (an overlay over the pane area, feat/review): the diff of a plan's
-- work, one file at a time. Left: the files (the lead's chapters when the
-- plan has them), each with its counts and a viewed check. Centre: the open
-- file's diff, with the remarks under their lines. Right: the round being
-- written, whom it is for, Send round, and the rounds already sent.
--
-- This screen calls nothing: every action returns an intent, and the calls
-- to the daemon are made by the feature. Sending a round approves nothing.
--
-- Everything drawn here is data: paths, hunk headers and lines come from a
-- repository agents wrote, remarks are the person's words, answers the
-- agents'. All of it is plain text (no pills, no Markdown, no links).

-- The side columns' widths for an overlay `w` points wide: the diff in the
-- centre keeps the most room.
local function side_widths(data)
  local w = (((data or {}).app or {}).overlay or {}).w or 1280
  return math.floor(math.max(220, math.min(300, w * 0.22))), math.floor(math.max(260, math.min(360, w * 0.26)))
end
-- Pieces of diff a render draws at most (three elements each).
local PIECES_MAX = 900
local MARKS_MAX = 900

local function nz(s) return s ~= nil and s ~= "" end
local function trim(s) return (string.gsub(s or "", "^%s*(.-)%s*$", "%1")) end

local function note(t, color, key)
  return text{ t, size = "sm", color = color or "text-muted", wrap = true, key = key }
end

local function banner(t, tone, key)
  return row{ w = "full", px = 12, py = 8, radius = "sm", fill = tone .. "-tint", key = key, gap = 8, align = "start",
    icon{ tone == "red" and "warning" or "info", size = 14, color = tone },
    text{ t, size = "sm", wrap = true, grow = 1 } }
end

-- ---------------------------------------------------------------------------
-- No review open: the reviews the plans already hold.

local function empty(data)
  local kids = { gap = 4, w = "full", max_w = 720, key = "rv-reviews" }
  for _, p in ipairs(data.plans or {}) do
    for _, rv in ipairs(p.reviews or {}) do
      local line = rv.round_line or rv.unanswered_line or "No round sent yet"
      kids[#kids + 1] = row{ gap = 8, w = "full", px = 12, py = 8, radius = "sm", hover = "hover-subtle",
        key = "rv-open-" .. tostring(p.id) .. "-" .. tostring(rv.source),
        on = "open", arg = { sandbox = p.sandbox, plan = p.id, source = rv.source }, help = "Open this review",
        icon{ "eye", size = 14, color = "blue" },
        column{ gap = 2, grow = 1,
          text{ nz(p.title) and p.title or tostring(p.id), size = "sm", color = "text-bright", truncate = true },
          text{ tostring(p.sandbox) .. " · " .. tostring(rv.label or rv.source), size = "xs", color = "text-muted", truncate = true } },
        text{ line, size = "xs", color = "text-muted" } }
    end
  end
  if #kids == 0 then
    return column{ h = "full", w = "full", align = "center", justify = "center", gap = 8, key = "rv-none",
      text{ "No review to show", size = "title", color = "text-bright" },
      note("A review opens from a plan: its Review the diff button, once its work is merged to the CI branch or a thread has commits.") }
  end
  return column{ h = "full", w = "full", gap = 12, align = "center", py = 24,
    text{ "Reviews under way", size = "title", color = "text-bright" },
    scroll{ key = "rv-reviews-scroll", column(kids) } }
end

-- ---------------------------------------------------------------------------
-- A remark as a card, and the field a remark is written in.

local function field(state, ui)
  local c = ui.compose
  local words = (state.words or {})[tostring(c.seq)]
  if words == nil then words = c.initial or "" end
  local blank = trim(words) == ""
  return column{ key = "rv-compose-box", w = "full", gap = 8, pad = 8, radius = "sm", fill = "surface", border = "accent", selection_group = true,
    row{ gap = 8, w = "full",
      badge{ c.kind_label, tone = "blue" },
      text{ c.where or "", size = "xs", mono = true, color = "text-muted", truncate = true, grow = 1, key = "rv-compose-where" } },
    nz(c.dropped) and note(c.dropped, "amber", "rv-compose-dropped") or false,
    c.stale and note("The diff moved since these lines were selected: select them again. Your words are kept.", "amber", "rv-compose-stale") or false,
    textarea{ id = "rv-compose", value = words, rows = 3, on = "typed", arg = c.seq, on_submit = "save", tone = "compose",
      placeholder = c.needs_words and "Your remark" or "Optional: say more" },
    row{ gap = 8, w = "full",
      text{ c.edit and "A draft: not sent yet" or ("Goes to " .. (c.to_label or "the lead") .. " with the round"), size = "xs", color = "text-muted" },
      spacer{},
      button{ "Cancel", key = "rv-compose-cancel", on = "cancel", variant = "ghost" },
      button{ c.edit and "Save" or "Add to round", key = "rv-compose-save", on = "save", arg = { seq = c.seq, initial = c.initial or "" }, variant = "primary",
        disabled = c.stale or (c.needs_words and blank), busy = ui.busy == true } } }
end

-- `at`: `file` (in the centre, under its lines) or `round` (the remarks
-- column, where the quote and the place are shown too).
local function card(state, ui, c, at)
  local editing = ui.compose and ui.compose.edit == c.id and ui.compose.at == at
  local kids = { key = "rv-card-" .. at .. "-" .. tostring(c.id), w = "full", gap = 8, pad = 8, radius = "sm", fill = "surface", selection_group = true }
  local head = { gap = 8, w = "full",
    badge{ tostring(c.n), tone = "neutral", help = "Remark " .. tostring(c.id) },
    badge{ c.kind_label, tone = c.tone } }
  if at == "file" then
    head[#head + 1] = text{ c.lines or "", size = "xs", mono = true, color = "text-muted", truncate = true, grow = 1 }
  else
    head[#head + 1] = spacer{}
  end
  if c.outdated then head[#head + 1] = badge{ "Outdated", tone = "neutral", help = "Its lines are not in the diff any more" } end
  if c.state == "draft" then
    head[#head + 1] = badge{ "Draft", tone = "amber", help = "Written, not sent" }
  elseif c.state == "sent" then
    head[#head + 1] = badge{ "Sent", tone = "blue", help = c.state_label .. ", not answered yet" }
  end
  kids[#kids + 1] = row(head)
  -- In the remarks column: the file, the side and the lines it is on, whole
  -- (it wraps); a press opens the file.
  if at == "round" and nz(c.file) then
    kids[#kids + 1] = row{ w = "full", on = "file", arg = c.file, key = "rv-goto-" .. tostring(c.id), help = "Open this file", radius = "xs", hover = "hover-subtle",
      text{ c.where, size = "xs", mono = true, color = "text-muted", wrap = true, grow = 1 } }
  elseif at == "round" and nz(c.where) then
    kids[#kids + 1] = text{ c.where, size = "xs", color = "text-muted" }
  end
  if nz(c.quote) and (at == "round" or c.outdated) then
    kids[#kids + 1] = column{ w = "full", px = 8, py = 2, radius = "xs", fill = "floor",
      text{ c.quote, size = "xs", mono = true, wrap = true, color = "text-muted" } }
  end
  if editing then
    kids[#kids + 1] = field(state, ui)
  elseif nz(c.text) then
    kids[#kids + 1] = text{ c.text, size = "sm", wrap = true, key = "rv-text-" .. at .. "-" .. tostring(c.id) }
  end
  if nz(c.passed_to) then kids[#kids + 1] = note("Passed to " .. c.passed_to, "text-muted") end
  local o = c.outcome
  if o then
    kids[#kids + 1] = column{ w = "full", gap = 4, px = 8, py = 4, radius = "xs", fill = "floor", key = "rv-answer-" .. at .. "-" .. tostring(c.id),
      row{ gap = 8, badge{ o.label, tone = o.tone }, text{ (o.by or "The lead") .. " answered", size = "xs", color = "text-muted" } },
      nz(o.answer) and text{ o.answer, size = "sm", wrap = true } or false }
  end
  if c.state == "draft" and not editing then
    kids[#kids + 1] = row{ gap = 4, w = "full", spacer{},
      button{ "Edit", key = "rv-edit-" .. at .. "-" .. tostring(c.id), on = "edit", arg = { id = c.id, at = at }, variant = "ghost", dense = true },
      button{ "Drop", key = "rv-drop-" .. at .. "-" .. tostring(c.id), on = "drop", arg = c.id, variant = "ghost", dense = true, tone = "red", help = "Drop this draft" } }
  end
  return column(kids)
end

local function cards(state, ui, list, at, into)
  for _, c in ipairs(list or {}) do into[#into + 1] = card(state, ui, c, at) end
end

-- ---------------------------------------------------------------------------
-- Left: the files.

local function filerow(f, gi)
  local id = tostring(gi) .. "-" .. f.path
  local help = f.path
  if nz(f.status) then help = help .. " (" .. f.status .. ")" end
  if f.part then help = help .. ". Part of this file belongs to this chapter" end
  return row{ gap = 8, w = "full", px = 8, h = 28, radius = "xs", hover = "hover-subtle", key = "rv-f-" .. id,
    on = "file", arg = f.path, selected = f.open == true, fill = f.open and "active-bg" or nil, help = help,
    checkbox{ "", value = f.viewed == true, on = "viewed", arg = f.path, key = "rv-v-" .. id, help = f.viewed and "Viewed" or "Mark viewed" },
    -- The name first: it is never the part cut. Its folder after it, muted.
    text{ f.name or f.label, size = "xs", mono = true, truncate = true, max_w = 150, color = f.viewed and "text-muted" or "text-bright" },
    text{ f.dir or "", size = "xs", mono = true, truncate = true, grow = 1, min_w = 0, color = "text-muted" },
    f.binary and text{ "binary", size = "xs", color = "text-muted" } or false,
    (f.remarks or 0) > 0 and badge{ tostring(f.remarks), tone = (f.drafts or 0) > 0 and "amber" or "blue",
      help = tostring(f.remarks) .. " remarks, " .. tostring(f.drafts or 0) .. " not sent" } or false,
    text{ "+" .. tostring(f.added or 0), size = "xs", mono = true, color = "green" },
    text{ "-" .. tostring(f.removed or 0), size = "xs", mono = true, color = "red" } }
end

local function left(ui)
  local list = { gap = 2, w = "full", key = "rv-files", group = "list" }
  for gi, g in ipairs(ui.groups or {}) do
    if g.title ~= nil then
      list[#list + 1] = column{ gap = 2, w = "full", px = 8, py = 4, key = "rv-chapter-" .. tostring(gi),
        text{ tostring(g.title), size = "sm", weight = "semibold", color = "text-bright", wrap = true },
        nz(g.sentence) and text{ g.sentence, size = "xs", color = "text-muted", wrap = true } or false }
    end
    for _, f in ipairs(g.files or {}) do list[#list + 1] = filerow(f, gi) end
  end
  local more = more_rows(ui.files_count, { key = "rv-files-more", on = "more", arg = "files", what = "files", hint = "Filter to find one" })
  if more then list[#list + 1] = more end
  if #(ui.groups or {}) == 0 and ui.loaded and not ui.empty and not nz(ui.unavailable) then
    list[#list + 1] = note("No file matches the filter.", nil, "rv-files-none")
  end
  if nz(ui.files_more) then list[#list + 1] = note(ui.files_more, "amber", "rv-files-left-out") end
  local p = ui.progress
  return column{ w = "full", h = "full", gap = 8,
    input{ id = "rv-filter", value = ui.filter or "", placeholder = "Filter files", on = "filter" },
    p and column{ gap = 4, w = "full", key = "rv-progress",
      text{ p.line or "", size = "xs", color = "text-muted" },
      progress{ value = (p.total or 0) > 0 and (p.viewed or 0) / p.total or 0, tone = "green" } } or false,
    scroll{ key = "rv-files-scroll", column(list) } }
end

-- ---------------------------------------------------------------------------
-- Centre: the open file's diff.

-- A group of lines as pieces: the lines that fit on one line each go in
-- one piece (a gutter text beside a code text, line for line); a line longer
-- than the column, or one with characters that are not one cell wide, goes
-- alone in its piece, so its wrapping moves no number after it.
local function pieces(g, hi, cols, marks, into, budget)
  local fill, color = nil, "text"
  if g.kind == "add" then fill, color = "green-tint", "green"
  elseif g.kind == "del" then fill, color = "red-tint", "red-text" end
  local code, gut = g.code or {}, g.gutter or {}
  local i, n = 1, #code
  while i <= n do
    if budget.left <= 0 then budget.cut = true; return end
    local first = i
    local lines, nums, off = {}, {}, 0
    local key = "rv-l-" .. tostring(hi) .. "-" .. tostring(g.first + first - 1)
    local function add(j)
      local l = code[j]
      lines[#lines + 1] = l
      nums[#nums + 1] = gut[j] or ""
      local tone = g.tones and g.tones[j]
      if nz(tone) and #l > 0 and #marks < MARKS_MAX then
        marks[#marks + 1] = { key = key, from = off, to = off + #l, quote = l, tone = tone }
      end
      off = off + #l + 1
    end
    local l = code[i]
    local long = #l > cols or #l ~= utf8.len(l)
    add(i); i = i + 1
    if not long then
      while i <= n do
        local nl = code[i]
        if #nl > cols or #nl ~= utf8.len(nl) then break end
        add(i); i = i + 1
      end
    end
    budget.left = budget.left - 1
    into[#into + 1] = row{ w = "full", align = "start", gap = 8, px = 4, fill = fill,
      text{ table.concat(nums, "\n"), size = "xs", mono = true, wrap = true, selectable = false, color = "text-muted", w = budget.gutter_w },
      text{ table.concat(lines, "\n"), key = key, size = "xs", mono = true, wrap = true, color = color, grow = 1 } }
  end
end

local MENU = {
  { id = "comment", label = "Comment", icon = "chat", help = "Write a remark on these lines" },
  { id = "unclear", label = "unclear", icon = "help", help = "These lines are not clear: say why, or not" },
  { id = "split", label = "split", icon = "branch", help = "This change should be split" },
}

local function centre(state, ui, data)
  local f = ui.file
  if not f then
    local words = "Pick a file on the left to read its diff."
    if ui.loading then words = "Reading the review…"
    elseif nz(ui.unavailable) then words = "The diff is not shown for now. The remarks written so far are on the right."
    elseif ui.empty then words = "Nothing differs in this range: there is no file to review." end
    return column{ w = "full", h = "full", align = "center", justify = "center", key = "rv-centre-empty", note(words) }
  end
  local head = column{ w = "full", gap = 8, key = "rv-file-head",
    row{ gap = 8, w = "full",
      icon{ "file", size = 14, color = "text-muted" },
      text{ f.path, size = "sm", mono = true, color = "text-bright", truncate = true, grow = 1, help = f.path },
      nz(f.status) and text{ f.status, size = "xs", color = "text-muted", truncate = true, max_w = 260 } or false,
      text{ "+" .. tostring(f.added or 0), size = "xs", mono = true, color = "green" },
      text{ "-" .. tostring(f.removed or 0), size = "xs", mono = true, color = "red" },
      button{ "Remark on the file", key = "rv-remark-file", icon = "chat", on = "remark_file", variant = "ghost", dense = true, disabled = f.loading == true or f.listed == false },
      checkbox{ "Viewed", value = f.viewed == true, on = "viewed", arg = f.path, key = "rv-viewed", disabled = f.listed == false } } }
  local body = { gap = 8, w = "full", key = "rv-file-body" }
  if f.stale then body[#body + 1] = note("The diff moved: reading this file again…", "amber", "rv-file-stale") end
  if f.loading then body[#body + 1] = note("Reading the diff…", nil, "rv-file-loading") end
  if nz(f.error) then body[#body + 1] = banner(f.error, "red", "rv-file-error") end
  -- Remarks on the file, and the field of one being written.
  cards(state, ui, f.cards, "file", body)
  if f.compose and ui.compose and not ui.compose.edit then body[#body + 1] = field(state, ui) end
  if nz(f.words) then body[#body + 1] = banner(f.words, "blue", "rv-file-words") end

  local o = (data.app or {}).overlay or {}
  local cw = measure("0", 12, nil, true)
  local numw = 9
  local hunks = f.hunks or {}
  if hunks[1] and hunks[1].groups and hunks[1].groups[1] and hunks[1].groups[1].gutter[1] then
    numw = #hunks[1].groups[1].gutter[1]
  end
  local gutter_w = math.ceil(cw * numw) + 2
  local wide = overlay_wide(data)
  local lw, rw = side_widths(data)
  local room = (o.w or 1280) - (wide and (lw + rw + 32) or 0) - 48 - gutter_w
  local cols = math.max(20, math.floor(room / cw))
  local budget = { left = PIECES_MAX, gutter_w = gutter_w, cut = false }
  local marks = {}
  local diff = { gap = 12, w = "full", key = "rv-diff", selection_group = true, selection_menu = { items = MENU, on = "pick" } }
  for _, h in ipairs(hunks) do
    local box = { gap = 0, w = "full", radius = "sm", fill = "floor", clip = true, key = "rv-hunk-" .. tostring(h.i) }
    box[#box + 1] = row{ gap = 8, w = "full", px = 8, py = 2, fill = "surface-alt",
      text{ h.header, size = "xs", mono = true, color = "text-muted", truncate = true, grow = 1, selectable = false, help = h.header },
      button{ "Remark on this hunk", icon = "plus", key = "rv-remark-hunk-" .. tostring(h.i), on = "remark_hunk", arg = h.i, variant = "ghost", dense = true } }
    local under = { gap = 8, w = "full", pad = 8 }
    cards(state, ui, h.cards, "file", under)
    if h.compose and ui.compose and not ui.compose.edit then under[#under + 1] = field(state, ui) end
    if #under > 0 then box[#box + 1] = column(under) end
    for _, g in ipairs(h.groups or {}) do
      pieces(g, h.i, cols, marks, box, budget)
      if nz(g.note) then box[#box + 1] = row{ px = 8, text{ g.note, size = "xs", color = "text-muted", selectable = false } } end
      local below = { gap = 8, w = "full", pad = 8 }
      cards(state, ui, g.cards, "file", below)
      if g.compose and ui.compose and not ui.compose.edit then below[#below + 1] = field(state, ui) end
      if #below > 0 then box[#box + 1] = column(below) end
    end
    diff[#diff + 1] = column(box)
    if budget.cut then break end
  end
  diff.marks = marks
  if #hunks > 0 then body[#body + 1] = column(diff) end
  if budget.cut then
    body[#body + 1] = note("This file is drawn in part: the rest does not fit here. Read it in a terminal with git diff.", "amber", "rv-file-cut")
  elseif nz(f.capped) then
    body[#body + 1] = note(f.capped, "amber", "rv-file-capped")
  else
    local more = more_rows(f.lines_count, { key = "rv-lines-more", on = "more", arg = "lines", what = "lines" })
    if more then body[#body + 1] = more end
  end
  -- Outdated remarks: apart from the lines, each with the lines it quoted.
  if #(f.apart or {}) > 0 then
    local apart = { gap = 8, w = "full", key = "rv-apart" }
    apart[#apart + 1] = text{ "Outdated: their lines are not in the diff any more", size = "caption", weight = "semibold", color = "text-muted" }
    cards(state, ui, f.apart, "round", apart)
    body[#body + 1] = column(apart)
  end
  return column{ w = "full", h = "full", gap = 8, head, scroll{ key = "rv-file-scroll", column(body) } }
end

-- ---------------------------------------------------------------------------
-- Right: the round being written, and the rounds sent.

local function right(state, ui)
  local r = ui.round or {}
  local g = state.general
  local saved = (r.general and r.general.text) or ""
  local typed = saved
  if g and g.key == r.key then typed = g.text or "" end
  local changed = trim(typed) ~= trim(saved)
  local list = { gap = 8, w = "full", key = "rv-round" }
  list[#list + 1] = row{ gap = 8, w = "full",
    text{ "Round " .. tostring(r.n or 1), size = "sm", weight = "semibold", color = "text-bright" },
    text{ r.count_label or "", size = "xs", color = "text-muted", truncate = true, grow = 1 } }
  list[#list + 1] = row{ gap = 8, w = "full",
    text{ "To", size = "sm", color = "text-muted" },
    select{ id = "rv-to", value = r.to or "lead", items = ui.to_items or {}, on = "to", disabled = r.moving == true } }
  if r.moving then list[#list + 1] = note("Addressing the round's remarks again…", nil, "rv-moving") end
  list[#list + 1] = textarea{ id = "rv-general", value = typed, rows = 3, placeholder = "General comment (optional)", on = "general", arg = r.key, on_submit = "general_save", tone = "compose" }
  if changed then
    list[#list + 1] = row{ gap = 8, w = "full",
      text{ "Not saved yet: Send saves it too", size = "xs", color = "text-muted", truncate = true, grow = 1 },
      button{ "Save comment", key = "rv-general-save", on = "general_save", arg = r.key, variant = "ghost", dense = true } }
  end
  cards(state, ui, r.drafts, "round", list)
  local nothing = (r.count or 0) == 0 and trim(typed) == ""
  list[#list + 1] = button{ r.send_label or "Send round", key = "rv-send", icon = "send", on = "send", arg = typed, variant = "primary", large = true,
    disabled = nothing or r.moving == true, busy = ui.busy == true,
    help = nothing and "Write a remark first" or "Shows every remark of the round, then sends them" }
  list[#list + 1] = note("Sending never holds Merge and approves nothing. Each remark gets an answer, shown here.", nil, "rv-send-note")
  for _, other in ipairs(r.others or {}) do
    local box = { gap = 8, w = "full", opacity = 0.75, key = "rv-others-" .. tostring(other.to) }
    box[#box + 1] = text{ "Drafts to " .. tostring(other.to_label) .. ": not in this round. Pick it in To to send them.", size = "xs", color = "text-muted", wrap = true }
    cards(state, ui, other.cards, "round", box)
    list[#list + 1] = column(box)
  end
  if #(ui.rounds or {}) > 0 then
    list[#list + 1] = divider{}
    if nz(ui.round_line) then list[#list + 1] = text{ ui.round_line, size = "xs", color = "text-muted", wrap = true, key = "rv-round-line" } end
    if nz(ui.unanswered_line) then list[#list + 1] = text{ ui.unanswered_line, size = "xs", color = "amber", wrap = true, key = "rv-unanswered-line" } end
  end
  for _, s in ipairs(ui.rounds or {}) do
    list[#list + 1] = column{ gap = 2, w = "full", key = "rv-sent-" .. tostring(s.n),
      row{ gap = 8, w = "full",
        text{ "Round " .. tostring(s.n) .. " · to " .. tostring(s.to_label), size = "sm", weight = "semibold", color = "text-bright", truncate = true, grow = 1 },
        nz(s.when) and text{ s.when, size = "xs", color = "text-muted" } or false },
      text{ s.line or "", size = "xs", color = "text-muted" } }
    cards(state, ui, s.cards, "round", list)
  end
  local more = more_rows(ui.rounds_count, { key = "rv-rounds-more", on = "more", arg = "rounds", what = "remarks" })
  if more then list[#list + 1] = more end
  return scroll{ key = "rv-round-scroll", column(list) }
end

-- ---------------------------------------------------------------------------

return {
  init = function() return { words = {}, general = nil } end,
  render = function(state, data)
    local ui = data.review_ui or {}
    if not ui.at then return empty(data) end
    local top = { gap = 8, w = "full" }
    top[#top + 1] = row{ key = "title-slot", gap = 8,
      text{ tostring(ui.label or (ui.at.plan .. " · " .. ui.at.source)), size = "sm", color = "text-muted", truncate = true, max_w = 420, help = nz(ui.plan_title) and ui.plan_title or nil },
      button{ icon = "reload", key = "rv-reload", on = "reload", variant = "ghost", dense = true, help = "Read the review again" } }
    if nz(ui.error) then top[#top + 1] = banner(ui.error, "red", "rv-error") end
    if nz(ui.notice) then top[#top + 1] = banner(ui.notice, "amber", "rv-notice") end
    if nz(ui.unavailable) then top[#top + 1] = banner("Not available: " .. ui.unavailable, "amber", "rv-unavailable") end
    local l, c, r = left(ui), centre(state, ui, data), right(state, ui)
    if overlay_wide(data) then
      local lw, rw = side_widths(data)
      top[#top + 1] = row{ w = "full", grow = 1, gap = 16, align = "stretch", key = "rv-columns",
        column{ w = lw, h = "full", key = "rv-left", l },
        column{ grow = 1, h = "full", min_w = 0, key = "rv-centre", c },
        column{ w = rw, h = "full", key = "rv-right", r } }
      top.h = "full"
      return column(top)
    end
    -- A narrow overlay: the three parts one under the other.
    top[#top + 1] = column{ w = "full", h = 220, key = "rv-left", l }
    top[#top + 1] = column{ w = "full", h = 420, key = "rv-centre", c }
    top[#top + 1] = column{ w = "full", h = 420, key = "rv-right", r }
    return scroll{ key = "rv-narrow", column(top) }
  end,
  actions = {
    open = function(_, a) return intent("review_open", { sandbox = a.sandbox, plan = a.plan, source = a.source }) end,
    reload = function() return intent("review_reload", {}) end,
    file = function(_, p) return intent("review_file", { path = p }) end,
    filter = function(_, _, t) return intent("review_filter", { text = t or "" }) end,
    more = function(_, what) return intent("review_more", { what = what }) end,
    viewed = function(_, p, on) return intent("review_viewed", { path = p, on = on }) end,
    -- A selection's menu: the first and the last text of the diff it
    -- touches (the lines' texts are keyed `rv-l-<hunk>-<line>`), and where
    -- it starts and ends in them. The feature finds the lines.
    pick = function(_, item, v)
      local first, last
      for _, t in ipairs((v and v.texts) or {}) do
        if t.key and string.sub(t.key, 1, 5) == "rv-l-" then
          if not first then first = t end
          last = t
        end
      end
      if not first then return intent("review_remark", { kind = item }) end
      return intent("review_remark", { kind = item, key = first.key, from = first.from, end_key = last.key, to = last.to })
    end,
    remark_hunk = function(_, i) return intent("review_remark", { kind = "hunk", hunk = i }) end,
    remark_file = function() return intent("review_remark", { kind = "file" }) end,
    typed = function(state, seq, t)
      state.words = state.words or {}
      state.words[tostring(seq)] = t or ""
    end,
    save = function(state, a, t)
      -- The field's own submit gives the text; the button gives the field's
      -- name, and the words are the ones typed (or the draft's, untouched).
      local seq = type(a) == "table" and a.seq or a
      local words = t
      if words == nil then words = (state.words or {})[tostring(seq)] end
      if words == nil and type(a) == "table" then words = a.initial end
      return intent("review_remark_save", { text = words or "" })
    end,
    cancel = function() return intent("review_remark_cancel", {}) end,
    edit = function(_, a) return intent("review_remark_edit", { remark = a.id, at = a.at }) end,
    drop = function(_, id) return intent("review_remark_drop", { remark = id }) end,
    general = function(state, key, t) state.general = { key = key, text = t or "" } end,
    general_save = function(state, key, t)
      local words = t
      if words == nil then words = state.general and state.general.key == key and state.general.text or "" end
      return intent("review_comment", { text = words })
    end,
    to = function(_, _, id) return intent("review_to", { to = id }) end,
    send = function(_, typed) return intent("review_send", { comment = typed or "" }) end,
  },
}
