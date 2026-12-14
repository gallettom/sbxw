-- The plan review (modal filling the window, `data.app.modal.arg` = the
-- plan's id): a plan the lead proposes, while it waits for the person or
-- for the lead's next version after they asked for changes. Left, the plan
-- as one document (summary, the lead's plan note, the variant and its why,
-- the test command, each thread as a card, collapsed to one line until
-- pressed); right, the remarks: the general
-- comment, the drafts not sent, the rounds sent with the lead's outcome
-- for each. Approved, CI and merge states stay in `plans.luau`.
--
-- What is drawn is data: the summary and the plan note are the lead's
-- Markdown (no link opens from them), every other word (the lead's, the
-- person's remarks, the outcomes) plain text. Nothing here calls the
-- daemon: every remark, every answer is an intent the feature's Rust
-- checks (`feat/threads`), and Approve only opens the core's own dialog.
--
-- The review is the daemon's (`data.plan_review.review`, read again as the
-- plan changes); the person's edits are the core's draft
-- (`data.threads_ui.drafts[id]`), applied at approval as before. A passage
-- remark names the text it was made on by its key: `rv-summary`, `rv-note`
-- (Markdown, `-b<n>` per block), `rv-why`, `plan-test-command`,
-- `pt-<i>-name|goal|scope` (`-d` drawn with its changes); the Rust turns
-- that into the plan element (`threads::model::text_field`).

local hues = { "group-1", "group-2", "group-3", "group-4" }

local KINDS = {
  comment = { "Comment", "neutral" },
  remove = { "Remove", "red" },
  replace = { "Replace with", "purple" },
  unclear = { "unclear", "blue" },
  split = { "split", "amber" },
  global = { "General", "neutral" },
}

local OUTCOMES = {
  done = { "Done", "green" },
  partly = { "Partly", "amber" },
  not_done = { "Not done", "red" },
  question = { "Question back", "purple" },
}

-- The selection's menu, and an element's Remark menu: the same five.
local MENU_ITEMS = {
  { id = "comment", label = "Comment", help = "Your words on this passage" },
  { id = "remove", label = "Remove", help = "Ask the lead to take it out" },
  { id = "replace", label = "Replace with…", help = "The words to put instead" },
  { id = "unclear", label = "unclear", help = "Ask the lead to say it more clearly" },
  { id = "split", label = "split", help = "Ask the lead to split it in two" },
}

local QUOTE_SHOWN = 240

local function note(t, color, key)
  return text{ t, size = "sm", color = color or "text-muted", wrap = true, key = key }
end

local function plural(n, one, many) return tostring(n) .. " " .. (n == 1 and one or (many or one .. "s")) end

local function nz(s) return s ~= nil and s ~= "" end

local function clip(s, n)
  s = s or ""
  local len = utf8.len(s)
  if len == nil or len <= n then return s end
  return string.sub(s, 1, utf8.offset(s, n + 1) - 1) .. "…"
end

-- A collapsed card's summary: the goal's first sentence, plain text on one
-- line. The sentence ends at `.`, `!` or `?` followed by a space (a line
-- break is one here) or the end; a `.` after a number alone (a list's
-- `1.`) or an abbreviation (`e.g.`) does not end it. Longer than
-- SUMMARY_MAX characters, it is cut at the last space before, with an
-- ellipsis: never inside a word.
local SUMMARY_MAX = 160

local function summary_of(goal)
  local s = string.match(string.gsub(goal or "", "%s+", " "), "^ ?(.-) ?$")
  local cut, pos = nil, 1
  while true do
    local a, b = string.find(s, "[%.!%?]+", pos)
    if not a then break end
    local after = string.sub(s, b + 1, b + 1)
    if after == "" or after == " " then
      local word = string.match(string.sub(s, 1, a - 1), "(%S*)$")
      local abbrev = string.sub(s, a, b) == "." and (string.match(word, "^%d+$") or string.match(word, "^%a%.[%a%.]*$"))
      if not abbrev then cut = b; break end
    end
    pos = b + 1
  end
  local sent = cut and string.sub(s, 1, cut) or s
  local n = utf8.len(sent) or #sent
  if n <= SUMMARY_MAX then return sent end
  local head = string.sub(sent, 1, (utf8.offset(sent, SUMMARY_MAX + 1) or (SUMMARY_MAX + 1)) - 1)
  local sp = string.match(head, "^.*() ")
  if sp and sp > 1 then
    head = string.sub(head, 1, sp - 1)
  else
    -- One word longer than the limit: kept whole.
    local e = string.find(sent, " ", #head + 1, true)
    if not e then return sent end
    head = string.sub(sent, 1, e - 1)
  end
  return (string.gsub(head, "[%s,;:]+$", "")) .. "…"
end

-- Whether a thread's card is unfolded: the person's choice for it on the
-- version shown, else their Expand all or Collapse all, else unfolded only
-- when that version changed it (`threads_ui.review_open`, the Rust's).
local function is_open(m, name, changed)
  local o = (m.ui.review_open or {})[m.p.id] or {}
  local v = o[m.shown .. ":" .. name]
  if v == nil then v = o[m.shown .. ":*"] end
  if v == nil then v = changed end
  return v == true
end

local function find_plan(data, id)
  for _, p in ipairs(data.plans or {}) do if p.id == id then return p end end
  return nil
end

local function review_of(data, id)
  local r = data.plan_review and data.plan_review.review
  if r and r.id == id then return r end
  return nil
end

local function repo_label(path, ws)
  if path and path ~= "" then return path end
  return (ws or ""):match("([^/]+)/?$") or "workspace"
end

local function model_label(data, id)
  for _, m in ipairs(((data.models or {}).models) or {}) do if m.id == id then return m.label end end
  return id
end

local function default_repo(repos)
  if #repos == 1 then return repos[1].path end
  for _, r in ipairs(repos) do if r.path == "" then return "" end end
  return nil
end

-- How a remark's target reads, as the remarks column says it.
local function target_label(t)
  if t == "summary" then return "Summary" end
  if t == "note" then return "Plan note" end
  if t == "variant" then return "Variant" end
  if t == "tests" then return "Tests" end
  if t == "global" then return "General comment" end
  local name, part = string.match(t or "", "^thread:([^:]+):(%a+)$")
  if name then return name .. " · " .. part end
  name = string.match(t or "", "^thread:([^:]+)$")
  if name then return "thread " .. name end
  return t or ""
end

-- The element a target belongs to (a thread's parts are its thread's).
local function element_of(t)
  return string.match(t or "", "^(thread:[^:]+)") or t
end

-- Where a target stands in the plan, for "in plan order".
local function order_of(t, threads)
  if t == "global" then return 0 end
  if t == "summary" then return 1 end
  if t == "note" then return 2 end
  if t == "variant" then return 3 end
  if t == "tests" then return 4 end
  local name, part = string.match(t or "", "^thread:([^:]+):?(%a*)$")
  for i, th in ipairs(threads or {}) do
    if th.name == name then return 10 + i * 4 + ((part == "goal" and 1) or (part == "scope" and 2) or 0) end
  end
  return 999
end

local function rnum(r) return tonumber(string.match(r.id or "", "%d+")) or 0 end

local function sorted(list, threads)
  table.sort(list, function(a, b)
    local x, y = order_of(a.target, threads), order_of(b.target, threads)
    if x ~= y then return x < y end
    return rnum(a) < rnum(b)
  end)
  return list
end

-- A field's changes as drawn: within a run of changed words separated only
-- by whitespace, every removed word first, then every added one (the
-- whitespace kept on the added side: the new text is unchanged), and a
-- one-space `gap` run (drawn, not in the new text) wherever a removed run
-- would touch the added one or changed text would touch unchanged text.
-- The twin of model::group_changes (Rust), which maps remark ranges; a
-- test holds the two together.
local function grouped(words)
  local out = {}
  local function push(op, t)
    if t == "" then return end
    local last = out[#out]
    if last and string.match(last.text, "%S$") and string.match(t, "^%S") and (last.op ~= "same" or op ~= "same") then
      table.insert(out, { op = "gap", text = " " })
    end
    table.insert(out, { op = op, text = t })
  end
  local n, i = #(words or {}), 1
  while i <= n do
    local w = words[i]
    if (w.op or "same") == "same" then
      push("same", w.text or "")
      i = i + 1
    else
      local j, stop = i, i
      while j <= n do
        local x = words[j]
        if (x.op or "same") ~= "same" then
          j = j + 1
          stop = j
        elseif not string.match(x.text or "", "%S") then
          j = j + 1
        else
          break
        end
      end
      local old, new = {}, {}
      for k = i, stop - 1 do
        local x = words[k]
        local t = x.text or ""
        if x.op ~= "added" then table.insert(old, t) end
        if x.op ~= "removed" then table.insert(new, t) end
      end
      push("removed", string.match(table.concat(old), "^%s*(.-)%s*$"))
      push("added", table.concat(new))
      i = stop
    end
  end
  return out
end

-- A field drawn with its changes (grouped), the marks that tint its changed
-- words (added green, removed red), and the runs it was drawn from.
local function changed_text(words, key)
  local runs = grouped(words)
  local s, marks, pos = "", {}, 0
  for _, w in ipairs(runs) do
    local t = w.text
    if w.op == "added" or w.op == "removed" then
      -- The tint covers its words, not the whitespace around them.
      local a = string.find(t, "%S")
      if a then
        local b = #t - string.find(string.reverse(t), "%S") + 1
        table.insert(marks, { key = key, from = pos + a - 1, to = pos + b, quote = string.sub(t, a, b), tone = w.op == "added" and "green" or "red" })
      end
    end
    s = s .. t
    pos = pos + #t
  end
  return s, marks, runs
end

-- A range of the version's text as a range of the text drawn with its
-- changes (`runs` as changed_text drew them).
local function to_drawn(runs, a, b)
  local c, n = 0, 0
  local ca, cb
  for _, w in ipairs(runs or {}) do
    local len = #(w.text or "")
    if w.op == "same" or w.op == "added" then
      if ca == nil and a >= n and a < n + len then ca = c + (a - n) end
      if cb == nil and b > n and b <= n + len then cb = c + (b - n) end
      n = n + len
    end
    c = c + len
  end
  return ca, cb
end

-- ── What the screen shows ──────────────────────────────────────────────

-- The plan as the review sees it: its versions (the current one last),
-- which one is shown, its diff from the version before, its remarks.
local function model(state, data, p)
  local ui = data.threads_ui or {}
  local rv = review_of(data, p.id)
  local m = { p = p, rv = rv, ui = ui }
  m.cur = (rv and rv.version) or (#(p.versions or {}) + 1)
  m.versions = (rv and rv.versions) or { { n = m.cur, summary = p.summary, note_md = p.note_md, variant = p.variant,
    justification = p.justification, threads = p.threads, proposed_tests = p.proposed_tests } }
  m.shown = ((ui.review_version or {})[p.id]) or m.cur
  for _, v in ipairs(m.versions) do if v.n == m.shown then m.v = v end end
  if not m.v then m.shown = m.cur; m.v = m.versions[#m.versions] end
  m.pending = p.state == "pending" and not p.closed
  m.asked = p.state == "changes_asked"
  m.current = m.shown == m.cur
  m.editable = m.pending and m.current
  m.err = ((data.app or {}).errors or {}).plan_review
  -- Remarks need the review (an older daemon has none: answers work as before).
  m.remarkable = m.editable and rv ~= nil
  if m.current then
    m.diff = rv and rv.diff
  else
    local d = data.plan_diff and data.plan_diff.diff
    if d and d.to == m.shown then m.diff = d end
  end
  local hide = (state.hide or {})[p.id .. ":" .. m.shown]
  m.changes = m.diff ~= nil and not hide
  m.draft = (ui.drafts or {})[p.id]
  if not m.draft then
    -- No edit yet: the draft is the proposal, each thread at its own place.
    local th = {}
    for i, t in ipairs(p.threads or {}) do
      table.insert(th, { name = t.name, goal = t.goal, scope = t.scope or "", repo = t.repo, model = t.model, effort = t.effort, from = i - 1 })
    end
    m.draft = { threads = th, variant = p.variant }
  end
  m.marks_keys = (ui.mark_keys or {})[p.id] or {}
  -- The remarks column, in order: the rounds sent (newest first), then the
  -- drafts of the current version; numbered as they are listed.
  m.sections = {}
  local rounds = (rv and rv.rounds) or {}
  for k = #rounds, 1, -1 do
    local r = rounds[k]
    if m.current or r.version == m.shown then
      local list = {}
      for _, x in ipairs(r.remarks or {}) do table.insert(list, x) end
      local vth = m.versions[r.version] and m.versions[r.version].threads or p.threads
      table.insert(m.sections, { round = r, list = sorted(list, vth) })
    end
  end
  m.drafts = {}
  if m.current then
    for _, x in ipairs((rv and rv.drafts) or {}) do if x.kind ~= "global" then table.insert(m.drafts, x) end end
    sorted(m.drafts, m.v.threads)
    for _, x in ipairs((rv and rv.drafts) or {}) do if x.kind == "global" then m.global = x end end
  end
  m.num = {}
  local n = 0
  for _, s in ipairs(m.sections) do for _, x in ipairs(s.list) do n = n + 1; m.num[x.id] = n end end
  for _, x in ipairs(m.drafts) do n = n + 1; m.num[x.id] = n end
  if m.global then n = n + 1; m.num[m.global.id] = n end
  -- The remarks on the version shown, by element (their numbers on it).
  m.on = {}
  local function on_el(x)
    if x.version ~= m.shown or x.kind == "global" then return end
    local e = element_of(x.target)
    m.on[e] = m.on[e] or {}
    table.insert(m.on[e], x)
  end
  for _, s in ipairs(m.sections) do for _, x in ipairs(s.list) do on_el(x) end end
  for _, x in ipairs(m.drafts) do on_el(x) end
  -- Each thread's card on the version shown, by name (a remark's target
  -- pressed in the remarks column unfolds it and brings it into view).
  m.cards = {}
  for i, t in ipairs(m.v.threads or {}) do m.cards[t.name] = "pt-" .. i end
  if m.changes then
    for _, d in ipairs(m.diff.threads or {}) do
      if d.change == "removed" and not m.cards[d.name] then m.cards[d.name] = "pt-removed-" .. d.name end
    end
  end
  local unsent = #m.drafts + (m.global and 1 or 0)
  local typed = state.comment_for == p.id and state.comment or nil
  m.comment = typed ~= nil and typed or (m.global and m.global.text or "")
  m.comment_unsaved = typed ~= nil and typed ~= "" and typed ~= (m.global and m.global.text or "")
  m.unsent = unsent + ((m.comment_unsaved and not m.global) and 1 or 0)
  return m
end

-- The numbers of the remarks on an element, as small badges.
local function numbers(m, el)
  local out = { gap = 4 }
  for _, x in ipairs(m.on[el] or {}) do
    table.insert(out, badge{ tostring(m.num[x.id] or "?"), tone = x.draft and "amber" or "blue", help = (KINDS[x.kind] or { x.kind })[1] .. ": " .. clip(x.text ~= "" and x.text or x.quote or "", 80) })
  end
  if #out == 0 then return false end
  return row(out)
end

local function remark_menu(m, target, key)
  if not m.remarkable then return false end
  return menu{ id = key, "Remark", variant = "ghost", dense = true, items = MENU_ITEMS, on = "el_remark", arg = { id = m.p.id, target = target },
    help = "A remark on the whole element, without selecting" }
end

-- The marks: the changes of the fields drawn with them, and the remarks
-- on the version shown that hold a range (amber not sent, blue sent).
local function remark_marks(m, out, fields)
  for _, list in pairs(m.on) do
    for _, x in ipairs(list) do
      local r = x.range
      local q = x.quote or ""
      if r and q ~= "" and (r["end"] - r.start) == #q then
        local tone = x.draft and "amber" or "blue"
        local f = fields[x.target]
        local key = m.marks_keys[x.id]
        if f and f.words then
          local a, b = to_drawn(f.words, r.start, r["end"])
          if a and b and string.sub(f.drawn, a + 1, b) == q then
            table.insert(out, { key = f.key, from = a, to = b, quote = q, tone = tone })
          end
        elseif f and f.key then
          table.insert(out, { key = f.key, from = r.start, to = r["end"], quote = q, tone = tone })
        elseif key and key ~= "" and not (m.changes and (x.target == "summary" or x.target == "note") and m.diff[x.target]) then
          table.insert(out, { key = key, from = r.start, to = r["end"], quote = q, tone = tone })
        end
      end
      if #out >= 1000 then return out end
    end
  end
  return out
end

-- ── The document ───────────────────────────────────────────────────────

-- A plain field: drawn as it is, or with its changes; recorded in `fields`
-- (by target) so remark marks find its key.
local function field(m, fields, target, key, value, words, props)
  local t = props or {}
  if m.changes and words then
    local s, marks, runs = changed_text(words, key .. "-d")
    for _, mk in ipairs(marks) do table.insert(fields.marks, mk) end
    fields[target] = { key = key .. "-d", words = runs, drawn = s }
    t[1] = s
    t.key = key .. "-d"
  else
    fields[target] = { key = key }
    t[1] = value or ""
    t.key = key
  end
  if t.wrap == nil then t.wrap = true end
  return text(t)
end

local function thread_card(state, data, m, fields, i, t, repos)
  local p = m.p
  local key = "pt-" .. i
  local tgt = "thread:" .. t.name
  local hue = hues[((i - 1) % 4) + 1]
  local td = nil
  if m.diff then for _, d in ipairs(m.diff.threads or {}) do if d.name == t.name and d.change ~= "removed" then td = d end end end
  -- The draft's entry for this thread (the person's edits), when it can be edited.
  local di, dt = nil, nil
  if m.editable then
    for k, x in ipairs(m.draft.threads or {}) do if x.from == i - 1 then di, dt = k, x end end
  end
  local removed = m.editable and di == nil
  local editing = di and (state.editing or {})[p.id .. ":" .. di]
  local open = editing or is_open(m, t.name, td ~= nil)
  local ws = repos and repos.workspace
  local list = (repos and repos.ok ~= false and repos.repos) or {}
  -- The header folds and unfolds the card (Enter or Space with the
  -- keyboard on it); its buttons keep their own actions. The name stays
  -- selectable (a drag selects it) for a remark on it.
  local head = { gap = 8, w = "full", wrap = open, radius = "sm", key = key .. "-head",
    on = "fold", on_space = "fold", arg = { id = p.id, v = m.shown, name = t.name, open = not open },
    help = open and ("Fold " .. t.name) or ("Unfold " .. t.name .. ": its goal in full, scope, model and effort"),
    icon{ open and "chevron-down" or "chevron-right", size = 12, color = "text-muted" },
    text{ t.name, weight = "semibold", color = removed and "text-muted" or "text-bright", key = key .. "-name", selectable = true } }
  if not open then
    -- Collapsed: one line, plain text drawn as data.
    table.insert(head, text{ summary_of(t.goal), color = removed and "text-muted" or "text", truncate = true, grow = 1, selectable = false, key = key .. "-summary" })
  end
  if m.changes and td then
    if td.change == "added" then table.insert(head, badge{ "new in v" .. m.shown, tone = "green" })
    elseif td.was then table.insert(head, badge{ "was " .. td.was, tone = "blue" }) end
    local what = {}
    if td.goal then table.insert(what, "goal") end
    if td.scope then table.insert(what, "scope") end
    for _, f in ipairs(td.fields or {}) do table.insert(what, f.field) end
    if td.change == "changed" and #what > 0 then table.insert(head, badge{ table.concat(what, ", ") .. " changed", tone = "neutral" }) end
  end
  if removed then table.insert(head, badge{ "removed by you", tone = "neutral" }) end
  local border = hue
  if m.changes and td and td.change == "added" then border = "green" end
  if removed then border = "border" end
  local edit = di and button{ editing and "Done" or "Edit", variant = "ghost", dense = true, on = "edit_toggle", arg = { id = p.id, i = di, v = m.shown, name = t.name }, key = key .. "-edit" }
  if not open then
    -- What the person decides on, at a glance: model and effort (the
    -- draft's when it can be edited), the repository when there are
    -- several, how much it owns, and that it was remarked on.
    local src = dt or t
    local needs = dt ~= nil and dt.repo == nil and #list > 1 and default_repo(list) == nil
    if needs then table.insert(head, text{ "No repository yet", size = "sm", color = "amber", selectable = false, key = key .. "-norepo" }) end
    local facts = {}
    if #list > 1 then
      local r = src.repo
      if r == nil then r = default_repo(list) end
      if r ~= nil then table.insert(facts, repo_label(r, ws)) end
    end
    table.insert(facts, src.model and model_label(data, src.model) or "Default")
    table.insert(facts, "effort " .. (src.effort or "Default"))
    table.insert(head, text{ table.concat(facts, " · "), size = "sm", color = "text-muted", selectable = false, key = key .. "-facts" })
    local owns = 0
    for part in string.gmatch(src.scope or "", "[^,]+") do if string.match(part, "%S") then owns = owns + 1 end end
    if owns > 0 then table.insert(head, text{ "Owns " .. owns, size = "sm", color = "text-muted", selectable = false, key = key .. "-owns" }) end
    local rs, unsent = m.on[tgt] or {}, false
    for _, x in ipairs(rs) do if x.draft then unsent = true end end
    if #rs > 0 then
      table.insert(head, badge{ plural(#rs, "remark"), tone = unsent and "amber" or "blue", key = key .. "-remarks",
        help = unsent and "Remarks on this thread, some not sent yet" or "Remarks on this thread, sent" })
    end
    local remark = (not removed) and remark_menu(m, tgt, key .. "-remark") or false
    local line
    if m.narrow then
      -- Too narrow for one line: the name and summary, then the rest
      -- wrapping under them, Remark and Edit last; one press target still.
      local first = { gap = 8, w = "full", head[1], head[2], head[3] }
      local rest = { gap = 8, w = "full", wrap = true }
      for k = 4, #head do table.insert(rest, head[k]) end
      table.insert(rest, spacer{})
      table.insert(rest, remark)
      table.insert(rest, edit or false)
      line = column{ gap = 4, w = "full", radius = "sm", key = head.key, on = head.on, on_space = head.on_space, arg = head.arg, help = head.help, row(first), row(rest) }
    else
      table.insert(head, remark)
      table.insert(head, edit or false)
      line = row(head)
    end
    return column{ gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", border = border, key = key, line }, needs
  end
  table.insert(head, numbers(m, tgt))
  table.insert(head, spacer{})
  if not removed then table.insert(head, remark_menu(m, tgt, key .. "-remark")) end
  if di then
    table.insert(head, edit)
    table.insert(head, button{ icon = "close", variant = "ghost", dense = true, on = "remove", arg = { id = p.id, i = di }, help = "Remove this thread from the plan", key = key .. "-remove" })
  end
  local items = { gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", border = border, key = key, row(head) }
  if removed then
    table.insert(items, note("Removed from the plan you approve. Undo my changes puts it back.", "text-muted"))
  end
  table.insert(items, field(m, fields, tgt .. ":goal", key .. "-goal", t.goal, td and td.goal, { color = removed and "text-muted" or "text" }))
  if dt and not editing and (dt.goal or "") ~= (t.goal or "") then
    table.insert(items, note("Your edit, applied at approval: " .. (dt.goal or ""), "amber"))
  end
  table.insert(items, row{ gap = 8, w = "full", align = "start",
    text{ "Owns", size = "sm", color = "text-muted" },
    field(m, fields, tgt .. ":scope", key .. "-scope", nz(t.scope) and t.scope or "", td and td.scope, { size = "sm", mono = true, grow = 1 }) })
  if dt and not editing and ((dt.scope or "") ~= (t.scope or "") or (dt.name or "") ~= (t.name or "")) then
    local s = {}
    if (dt.name or "") ~= (t.name or "") then table.insert(s, "name " .. (dt.name or "")) end
    if (dt.scope or "") ~= (t.scope or "") then table.insert(s, "owns " .. (dt.scope or "")) end
    table.insert(items, note("Your edit, applied at approval: " .. table.concat(s, "; "), "amber"))
  end
  if m.changes and td then
    for _, f in ipairs(td.fields or {}) do
      table.insert(items, note(f.field .. ": " .. (f.old or "default") .. " → " .. (f.new or "default"), "blue"))
    end
  end
  if dt then
    local needs_repo = dt.repo == nil and #list > 1 and default_repo(list) == nil
    local function repo_select()
      local ritems = {}
      if dt.repo == nil then
        table.insert(ritems, { id = "", label = needs_repo and "Choose a repository…" or ("Default: " .. repo_label(default_repo(list), ws)) })
      end
      for _, r in ipairs(list) do
        table.insert(ritems, { id = "=" .. r.path, label = repo_label(r.path, ws) .. "  (" .. ((r.detached and "detached") or (r.branch or "")) .. ", " .. (((r.dirty or 0) > 0) and (r.dirty .. " uncommitted") or "clean") .. ")" })
      end
      return select{ id = key .. "-repo", items = ritems, value = dt.repo and ("=" .. dt.repo) or "", on = "set_repo", arg = { id = p.id, i = di } }
    end
    if editing then
      table.insert(items, text{ "Name", size = "sm", color = "text-muted" })
      table.insert(items, input{ id = key .. "-edit-name", value = dt.name or "", placeholder = "name", on = "set", arg = { id = p.id, i = di, field = "name" } })
      table.insert(items, text{ "Goal", size = "sm", color = "text-muted" })
      table.insert(items, textarea{ id = key .. "-edit-goal", value = dt.goal or "", rows = 4, placeholder = "What this thread must do", on = "set", arg = { id = p.id, i = di, field = "goal" } })
      table.insert(items, text{ "Owns", size = "sm", color = "text-muted" })
      table.insert(items, input{ id = key .. "-edit-scope", value = dt.scope or "", placeholder = "Files or areas only this thread edits, separated by commas", on = "set", arg = { id = p.id, i = di, field = "scope" } })
      if #list > 0 then
        table.insert(items, text{ "Repository", size = "sm", color = "text-muted" })
        table.insert(items, repo_select())
      end
    elseif dt.repo ~= nil then
      table.insert(items, row{ gap = 8, text{ "In", size = "sm", color = "text-muted" }, badge{ repo_label(dt.repo, ws), tone = "neutral" } })
    elseif needs_repo then
      table.insert(items, row{ gap = 8, w = "full", text{ "No repository yet:", size = "sm", color = "amber" }, repo_select() })
    end
    local models = data.models or {}
    local pick = { gap = 8, w = "full", wrap = true, key = key .. "-pick" }
    if models.ok and #(models.models or {}) > 0 then
      local mitems = { { id = "", label = "Default (" .. model_label(data, models.default) .. ")" } }
      local known = false
      for _, x in ipairs(models.models) do table.insert(mitems, { id = x.id, label = x.label }); if x.id == dt.model then known = true end end
      if dt.model and not known then table.insert(mitems, { id = dt.model, label = dt.model }) end
      table.insert(pick, text{ "Model", size = "sm", color = "text-muted" })
      table.insert(pick, select{ id = key .. "-model", items = mitems, value = dt.model or "", on = "set_model", arg = { id = p.id, i = di } })
    end
    if models.ok and #(models.efforts or {}) > 0 then
      local eitems = { { id = "", label = "Default" } }
      local known = false
      for _, e in ipairs(models.efforts) do table.insert(eitems, { id = e, label = e }); if e == dt.effort then known = true end end
      if dt.effort and not known then table.insert(eitems, { id = dt.effort, label = dt.effort }) end
      table.insert(pick, text{ "Effort", size = "sm", color = "text-muted" })
      table.insert(pick, select{ id = key .. "-effort", items = eitems, value = dt.effort or "", on = "set_effort", arg = { id = p.id, i = di } })
    end
    if #pick > 0 then table.insert(items, row(pick)) end
    return column(items), needs_repo
  end
  -- Read only: what the lead proposed for it.
  local facts = {}
  if t.repo ~= nil then table.insert(facts, "in " .. repo_label(t.repo, ws)) end
  table.insert(facts, "model " .. (t.model and model_label(data, t.model) or "default"))
  table.insert(facts, "effort " .. (t.effort or "default"))
  table.insert(items, note(table.concat(facts, " · "), "text-muted"))
  return column(items), false
end

local function document(state, data, m)
  local p, v = m.p, m.v
  local ui = m.ui
  local fields = { marks = {} }
  local out = { gap = 16, w = "full" }
  -- The summary: the lead's Markdown, or (changed) its source with its changes.
  local srow = { gap = 8, w = "full", align = "start" }
  if m.changes and m.diff.summary then
    local s, marks = changed_text(m.diff.summary, "rv-summary-d")
    for _, mk in ipairs(marks) do table.insert(fields.marks, mk) end
    table.insert(srow, text{ s, size = "read", color = "text-bright", wrap = true, grow = 1, key = "rv-summary-d" })
  else
    table.insert(srow, column{ grow = 1, markdown{ nz(v.summary) and v.summary or "No summary.", key = "rv-summary", size = "read", color = "text-bright" } })
  end
  table.insert(srow, numbers(m, "summary"))
  table.insert(srow, remark_menu(m, "summary", "rv-summary-remark"))
  table.insert(out, row(srow))
  -- The plan note.
  local nhead = { gap = 8, w = "full",
    text{ "Plan note", size = "sm", weight = "semibold", color = "text-muted" },
    text{ "from the lead, Markdown", size = "sm", color = "text-muted" } }
  if m.changes and m.diff.note then table.insert(nhead, badge{ "changed", tone = "blue" }) end
  table.insert(nhead, numbers(m, "note"))
  table.insert(nhead, spacer{})
  table.insert(nhead, remark_menu(m, "note", "rv-note-remark"))
  local nbox = { gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", lift = "card", key = "rv-note-box", row(nhead) }
  if m.changes and m.diff.note then
    local s, marks = changed_text(m.diff.note, "rv-note-d")
    for _, mk in ipairs(marks) do table.insert(fields.marks, mk) end
    table.insert(nbox, text{ s, wrap = true, key = "rv-note-d" })
  elseif nz(v.note_md) then
    table.insert(nbox, markdown{ v.note_md, key = "rv-note" })
  else
    table.insert(nbox, note("The lead wrote no plan note for this version.", "text-muted", "rv-note-none"))
  end
  table.insert(out, column(nbox))
  -- The variant (the choice here is what Approve sends) and its why.
  local variant = (m.editable and m.draft.variant) or v.variant or "split"
  local vrow = { gap = 8, w = "full", wrap = true, text{ "Variant", size = "sm", color = "text-muted" } }
  if m.editable then
    table.insert(vrow, select{ id = "plan-variant", value = variant, on = "variant", arg = p.id, items = {
      { id = "split", label = "Split: a worktree and a branch per thread" },
      { id = "shared", label = "Shared: one worktree, one branch, files claimed on a board" } } })
  else
    table.insert(vrow, text{ variant == "shared" and "Shared: one worktree, one branch, files claimed on a board" or "Split: a worktree and a branch per thread", size = "sm" })
  end
  if m.changes and m.diff.variant then table.insert(vrow, badge{ "was " .. (m.diff.variant.old or "?"), tone = "blue" }) end
  table.insert(vrow, numbers(m, "variant"))
  table.insert(vrow, spacer{})
  table.insert(vrow, remark_menu(m, "variant", "rv-variant-remark"))
  table.insert(out, row(vrow))
  if nz(v.justification) or (m.changes and m.diff.justification) then
    table.insert(out, row{ gap = 8, w = "full", align = "start", text{ "Why", size = "sm", color = "text-muted" },
      field(m, fields, "variant", "rv-why", v.justification, m.diff and m.diff.justification, { size = "sm", grow = 1 }) })
  end
  -- The test command the lead proposed: approving the plan approves it.
  local tests = v.proposed_tests
  if tests and nz(tests.command) then
    local cleared = m.editable and m.draft.no_tests == true
    fields.tests = { key = "plan-test-command" }
    local col = { gap = 4, grow = 1,
      text{ tests.command, size = "sm", mono = true, wrap = true, color = cleared and "text-muted" or "text", key = "plan-test-command" },
      text{ "Time limit " .. tostring(tests.timeout_minutes or 60) .. " min, run by sbxw on the threads' commits", size = "sm", color = "text-muted", wrap = true } }
    if m.changes and m.diff.tests then table.insert(col, note("Changed: was " .. (m.diff.tests.old or "none"), "blue")) end
    if m.editable then table.insert(col, checkbox{ "Approve without tests", value = cleared, on = "no_tests", arg = p.id, key = "plan-no-tests" }) end
    table.insert(out, row{ gap = 8, w = "full", align = "start", key = "plan-tests",
      text{ "Tests", size = "sm", color = "text-muted" }, column(col), numbers(m, "tests"), remark_menu(m, "tests", "rv-tests-remark") })
  elseif m.changes and m.diff.tests then
    table.insert(out, note("Tests: none in this version (was " .. (m.diff.tests.old or "?") .. ")", "blue"))
  end
  -- The threads, each in full.
  local repos = (ui.repos_for == p.sandbox) and data.thread_repos or nil
  local tv = (data.threads_view or {})[p.sandbox] or {}
  local threads = v.threads or {}
  local n = m.editable and #(m.draft.threads or {}) or #threads
  local line = plural(n, "thread")
  if m.editable and tv.max then line = line .. " · " .. tostring(tv.open or 0) .. " of " .. tostring(tv.max) .. " Claude sessions open now" end
  table.insert(out, row{ gap = 8, w = "full", wrap = true,
    text{ line, size = "sm", color = "text-muted", key = "plan-count" }, spacer{},
    #threads > 0 and button{ "Expand all", icon = "chevron-down", variant = "ghost", dense = true, on = "fold_all", arg = { id = p.id, v = m.shown, open = true }, key = "plan-expand-all" } or false,
    #threads > 0 and button{ "Collapse all", icon = "chevron-right", variant = "ghost", dense = true, on = "fold_all", arg = { id = p.id, v = m.shown, open = false }, key = "plan-collapse-all" } or false })
  if m.editable and tv.max then
    local running = {}
    for _, s in ipairs(tv.sessions or {}) do if s.running then running[s.thread or "main"] = true end end
    local new = 0
    for _, t in ipairs(m.draft.threads or {}) do if not running[t.name] then new = new + 1 end end
    if (tv.open or 0) + new > tv.max then
      local free = math.max(0, tv.max - (tv.open or 0))
      table.insert(out, note("Too many for now: these threads need " .. plural(new, "new session") .. " and " .. p.sandbox .. " has " ..
        (free == 1 and "1 place" or (free .. " places")) .. " free (max_agent_sessions = " .. tv.max .. "). Remove " .. plural(new - free, "thread") ..
        ", close a thread in the Threads panel, or raise max_agent_sessions in sbxw.toml.", "amber"))
    end
  end
  if m.editable and repos and repos.ok ~= false and #(repos.repos or {}) == 0 then
    table.insert(out, note(repo_label("", repos.workspace) .. " holds no git repository, and every thread needs one: run git init there, or clone one into it.", "amber"))
  end
  local missing = 0
  for i, t in ipairs(threads) do
    local c, needs = thread_card(state, data, m, fields, i, t, repos)
    if needs then missing = missing + 1 end
    table.insert(out, c)
  end
  -- Threads the version before had, and this one has not.
  if m.changes then
    for _, d in ipairs(m.diff.threads or {}) do
      if d.change == "removed" then
        local old = m.versions[m.diff.from] or {}
        local goal = ""
        for _, t in ipairs(old.threads or {}) do if t.name == d.name then goal = t.goal or "" end end
        local open = is_open(m, d.name, true)
        local box = { gap = 8, w = "full", pad = 12, radius = "md", border = "red", key = "pt-removed-" .. d.name,
          row{ gap = 8, w = "full", radius = "sm", on = "fold", on_space = "fold", arg = { id = p.id, v = m.shown, name = d.name, open = not open },
            help = open and ("Fold " .. d.name) or ("Unfold " .. d.name), key = "pt-removed-" .. d.name .. "-head",
            icon{ open and "chevron-down" or "chevron-right", size = 12, color = "text-muted" },
            text{ d.name, weight = "semibold", color = "text-muted" }, badge{ "removed in v" .. m.shown, tone = "red" },
            (not open) and text{ summary_of(goal), color = "text-muted", truncate = true, grow = 1, selectable = false } or false } }
        if open then table.insert(box, note(goal, "text-muted")) end
        table.insert(out, column(box))
      end
    end
  end
  -- Threads the person added to the draft.
  if m.editable then
    for k, x in ipairs(m.draft.threads or {}) do
      if x.from == nil then
        local key = "pt-new-" .. k
        table.insert(out, column{ gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", border = "green", key = key,
          row{ gap = 8, w = "full", text{ nz(x.name) and x.name or "Unnamed thread", weight = "semibold", color = nz(x.name) and "text-bright" or "text-muted", grow = 1, truncate = true },
            badge{ "added by you", tone = "green" },
            button{ icon = "close", variant = "ghost", dense = true, on = "remove", arg = { id = p.id, i = k }, help = "Remove this thread from the plan", key = key .. "-remove" } },
          text{ "Name", size = "sm", color = "text-muted" },
          input{ id = key .. "-edit-name", value = x.name or "", placeholder = "name", on = "set", arg = { id = p.id, i = k, field = "name" } },
          text{ "Goal", size = "sm", color = "text-muted" },
          textarea{ id = key .. "-edit-goal", value = x.goal or "", rows = 4, placeholder = "What this thread must do", on = "set", arg = { id = p.id, i = k, field = "goal" } },
          text{ "Owns", size = "sm", color = "text-muted" },
          input{ id = key .. "-edit-scope", value = x.scope or "", placeholder = "Files or areas only this thread edits, separated by commas", on = "set", arg = { id = p.id, i = k, field = "scope" } } })
      end
    end
    if n == 0 then table.insert(out, note("No thread left: add one, or refuse the plan.")) end
    table.insert(out, row{ gap = 8, button{ "Add thread", icon = "plus", on = "add", arg = p.id, key = "plan-add" },
      button{ "Undo my changes", variant = "ghost", on = "reset", arg = p.id, key = "plan-reset" } })
  end
  local marks = remark_marks(m, fields.marks, fields)
  local box = { gap = 16, w = "full", key = "rv-doc", selection_group = true, column(out) }
  if #marks > 0 then box.marks = marks end
  if m.remarkable then box.selection_menu = { items = MENU_ITEMS, on = "pick" } end
  return column(box), n, missing
end

-- ── The remarks ────────────────────────────────────────────────────────

local function remark_card(state, m, x, open)
  local k = KINDS[x.kind] or { x.kind or "", "neutral" }
  local key = "rv-r-" .. x.id
  local editing = (state.redit or {})[x.id]
  local head = { gap = 8, w = "full",
    badge{ tostring(m.num[x.id] or "?"), tone = x.draft and "amber" or "blue" },
    badge{ k[1], tone = k[2] } }
  -- A thread's remark names its card: a press unfolds it and brings it into view.
  local tname = string.match(x.target or "", "^thread:([^:]+)")
  local card = tname and m.cards[tname]
  if card then
    table.insert(head, row{ grow = 1, radius = "sm", on = "reveal", arg = { id = m.p.id, v = m.shown, name = tname, key = card }, key = key .. "-at",
      help = "Show " .. tname .. " in the plan",
      text{ target_label(x.target), size = "sm", color = "text-muted", truncate = true, grow = 1 } })
  else
    table.insert(head, text{ target_label(x.target), size = "sm", color = "text-muted", truncate = true, grow = 1 })
  end
  if x.outcome then
    local o = OUTCOMES[x.outcome.outcome] or { x.outcome.outcome or "", "neutral" }
    table.insert(head, badge{ o[1], tone = o[2], key = key .. "-outcome" })
  end
  if open and x.draft and not editing then
    table.insert(head, button{ "Edit", variant = "ghost", dense = true, on = "redit", arg = { id = m.p.id, rid = x.id, text = x.text or "" }, key = key .. "-edit" })
    table.insert(head, button{ icon = "close", variant = "ghost", dense = true, on = "rdrop", arg = { id = m.p.id, rid = x.id }, help = "Delete this remark", key = key .. "-drop" })
  end
  local items = { gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", border = x.draft and "amber" or nil, key = key, row(head) }
  if nz(x.quote) then
    table.insert(items, row{ gap = 8, w = "full", align = "stretch",
      column{ w = 2, fill = x.draft and "amber" or "blue" },
      text{ clip(x.quote, QUOTE_SHOWN), size = "sm", color = "text-muted", wrap = true, grow = 1, key = key .. "-quote" } })
  end
  if editing then
    table.insert(items, textarea{ id = key .. "-text", value = editing.text, rows = 3, on = "redit_text", on_submit = "redit_save", arg = { id = m.p.id, rid = x.id } })
    table.insert(items, row{ gap = 8, spacer{},
      button{ "Cancel", variant = "ghost", dense = true, on = "redit_cancel", arg = { rid = x.id }, key = key .. "-cancel" },
      button{ "Save", dense = true, on = "redit_save", arg = { id = m.p.id, rid = x.id }, key = key .. "-save" } })
  elseif nz(x.text) then
    table.insert(items, text{ (x.kind == "replace" and "→ " or "") .. x.text, wrap = true, key = key .. "-text" })
  end
  if x.outcome and nz(x.outcome.answer) then
    table.insert(items, text{ "Lead: " .. x.outcome.answer, size = "sm", wrap = true, key = key .. "-answer" })
  elseif x.round and not x.draft and not x.outcome and m.asked then
    table.insert(items, note("Waiting for the lead's answer with the next version.", "text-muted"))
  end
  return column(items)
end

local function remarks(state, m)
  local p = m.p
  local ui = m.ui
  local out = { gap = 8, w = "full", key = "rv-remarks-list" }
  -- The rounds sent.
  for _, s in ipairs(m.sections) do
    local r = s.round
    local answered = 0
    for _, x in ipairs(s.list) do if x.outcome then answered = answered + 1 end end
    local title = (m.asked and r.version == m.cur) and ("Sent to the lead, round " .. r.n) or ("Your remarks on v" .. r.version)
    table.insert(out, row{ gap = 8, w = "full", key = "rv-round-" .. r.n,
      text{ title, weight = "semibold", color = "text-bright", truncate = true },
      (r.version < m.cur) and badge{ answered .. " of " .. #s.list .. " answered", tone = answered == #s.list and "green" or "amber" } or false })
    for _, x in ipairs(s.list) do table.insert(out, remark_card(state, m, x, false)) end
  end
  if m.asked then
    if #m.sections == 0 then table.insert(out, note("Your remarks were sent to the lead.")) end
    return column(out)
  end
  if not m.current then
    if #m.sections == 0 then table.insert(out, note("No remark was sent on v" .. m.shown .. ".")) end
    return column(out)
  end
  -- The current version's own: the general comment, the open field, the drafts.
  local unsent = #m.drafts + (m.global and 1 or 0)
  table.insert(out, row{ gap = 8, w = "full", key = "rv-now",
    text{ (m.cur > 1) and ("Remarks on v" .. m.cur) or "Remarks", weight = "semibold", color = "text-bright" },
    unsent > 0 and badge{ unsent .. " to send", tone = "amber", key = "rv-to-send" } or false,
    spacer{},
    text{ "what you leave is agreed", size = "sm", color = "text-muted" } })
  if not m.remarkable then
    table.insert(out, note(m.err and ("Remarks are not available: could not read the review (" .. m.err .. "). Approve, Later and Refuse work as before.")
      or "Reading the review…", m.err and "amber" or "text-muted", "rv-unavailable"))
    return column(out)
  end
  table.insert(out, text{ "General comment", size = "sm", color = "text-muted" })
  table.insert(out, textarea{ id = "rv-comment", value = m.comment, rows = 3, placeholder = "Your comment on the whole plan (optional)", on = "comment_text", on_submit = "comment_save", arg = p.id })
  if m.comment_unsaved then
    table.insert(out, row{ gap = 8, w = "full", note("Not saved yet: Save keeps it with your remarks; Ask for changes sends it."), spacer{},
      button{ "Save", dense = true, on = "comment_save", arg = p.id, key = "rv-comment-save" } })
  elseif m.global then
    table.insert(out, note("Saved with your remarks, sent with them.", "text-muted", "rv-comment-saved"))
  end
  -- The remark whose words are being written (Comment, Replace with).
  local nw = (ui.remark_new or {})[p.id]
  if nw then
    local k = KINDS[nw.kind] or { nw.kind, "neutral" }
    local box = { gap = 8, w = "full", pad = 12, radius = "md", fill = "surface-alt", border = "blue", key = "rv-new",
      row{ gap = 8, w = "full", badge{ k[1], tone = k[2] }, text{ nw.label or target_label(nw.target), size = "sm", color = "text-muted", truncate = true, grow = 1 } } }
    if nz(nw.quote) then
      table.insert(box, row{ gap = 8, w = "full", align = "stretch", column{ w = 2, fill = "blue" },
        text{ clip(nw.quote, QUOTE_SHOWN), size = "sm", color = "text-muted", wrap = true, grow = 1, key = "rv-new-quote" } })
    end
    table.insert(box, textarea{ id = "rv-new-text", value = state.new_text or "", rows = 3,
      placeholder = nw.kind == "replace" and "The words to put instead" or "Your comment", on = "new_text", on_submit = "new_save", arg = p.id })
    table.insert(box, row{ gap = 8, w = "full", spacer{},
      button{ "Cancel", variant = "ghost", dense = true, on = "new_cancel", arg = p.id, key = "rv-new-cancel" },
      button{ "Save", dense = true, on = "new_save", arg = p.id, key = "rv-new-save" } })
    table.insert(out, column(box))
  end
  for _, x in ipairs(m.drafts) do table.insert(out, remark_card(state, m, x, true)) end
  if #m.drafts == 0 and not nw then
    table.insert(out, note("None yet. Select words of the plan to remark on them, or use an element's Remark.", "text-muted", "rv-none"))
  end
  return column(out)
end

-- ── The dialog ─────────────────────────────────────────────────────────

local function header(m, data, wide)
  local p = m.p
  local items = { gap = 8, w = "full", wrap = true,
    text{ "Plan from the lead of " .. p.sandbox, size = "xl", weight = "semibold", color = "text-bright", truncate = not wide } }
  -- The version switch: the last five, then the earlier ones in a menu.
  if #m.versions > 1 then
    local sw = { gap = 4, key = "rv-versions" }
    local first = math.max(1, #m.versions - 4)
    if first > 1 then
      local older = {}
      for k = 1, first - 1 do table.insert(older, { id = tostring(m.versions[k].n), label = "v" .. m.versions[k].n }) end
      table.insert(sw, menu{ id = "rv-earlier", "earlier", variant = "ghost", dense = true, items = older, on = "version_pick", arg = p.id })
    end
    for k = first, #m.versions do
      local n = m.versions[k].n
      table.insert(sw, button{ "v" .. n, dense = true, variant = n == m.shown and "neutral" or "ghost", on = "version", arg = { id = p.id, v = n },
        key = "rv-version-" .. n, help = n == m.shown and ("Showing v" .. n) or ("Show v" .. n) })
    end
    table.insert(items, row(sw))
  else
    table.insert(items, badge{ "v" .. m.cur, tone = "neutral" })
  end
  if m.asked then table.insert(items, badge{ "changes asked", tone = "blue", key = "rv-state" })
  elseif m.pending then table.insert(items, badge{ "waiting for you", tone = "amber", key = "rv-state" }) end
  local nth = #(m.v.threads or {})
  table.insert(items, text{ "v" .. m.shown .. " · " .. plural(nth, "thread") .. " · " .. (m.v.variant or "split"), size = "sm", color = "text-muted" })
  table.insert(items, spacer{})
  if wide and m.remarkable then table.insert(items, text{ "Select text to remark on it · Edit for a small fix", size = "sm", color = "text-muted" }) end
  table.insert(items, button{ icon = "close", variant = "ghost", on = "later", help = "Close", key = "plan-x" })
  return row(items)
end

local function banner(m)
  if not m.diff then return false end
  local d = m.diff
  if not m.changes then
    return row{ gap = 8, w = "full", key = "rv-changes",
      text{ "Changed since v" .. d.from .. ": " .. (d.line or ""), size = "sm", color = "text-muted" }, spacer{},
      button{ "Show changes", variant = "ghost", dense = true, on = "changes", arg = { id = m.p.id, v = m.shown, show = true }, key = "rv-changes-toggle" } }
  end
  local items = { gap = 8, w = "full", wrap = true, pad = 8, radius = "sm", fill = "blue-tint", key = "rv-changes",
    text{ "Changed since v" .. d.from, weight = "semibold", color = "text-bright" } }
  for _, t in ipairs(d.threads or {}) do
    if t.change == "added" then table.insert(items, badge{ "+ thread " .. t.name, tone = "green" }) end
    if t.change == "removed" then table.insert(items, badge{ "− thread " .. t.name, tone = "red" }) end
  end
  table.insert(items, text{ d.line or "", size = "sm", color = "text-bright", key = "rv-changes-line" })
  table.insert(items, spacer{})
  table.insert(items, button{ "Hide changes", variant = "ghost", dense = true, on = "changes", arg = { id = m.p.id, v = m.shown, show = false }, key = "rv-changes-toggle" })
  return row(items)
end

local function footer(state, m, n, missing)
  local p = m.p
  local out = { gap = 8, w = "full", key = "rv-footer" }
  if not m.current then
    table.insert(out, note("You are reading v" .. m.shown .. ": the answers below are about v" .. m.cur .. ".", "amber", "rv-older"))
  end
  if m.asked then
    table.insert(out, text{ "Changes asked, waiting for v" .. (m.cur + 1), weight = "semibold", color = "blue", key = "rv-waiting" })
    table.insert(out, note("Nothing starts. The lead answers each remark with its next version, which opens here. You can still refuse the plan."))
    table.insert(out, row{ gap = 8, w = "full",
      input{ id = "plan-note", value = state.note or "", placeholder = "Why you refuse (optional, the lead reads it)", on = "note_text", grow = 1 },
      button{ "Refuse", variant = "danger", on = "refuse", arg = p.id, key = "plan-refuse" },
      button{ "Close", on = "later", key = "plan-later" } })
    return column(out)
  end
  if missing > 0 then table.insert(out, note("Choose a repository for " .. plural(missing, "thread") .. " first.", "amber")) end
  local asks = m.unsent > 0
  table.insert(out, row{ gap = 8, w = "full",
    input{ id = "plan-note", value = state.note or "", placeholder = "Why you refuse (optional, the lead reads it)", on = "note_text", grow = 1 },
    button{ "Refuse", variant = "danger", on = "refuse", arg = p.id, key = "plan-refuse" },
    button{ "Later", on = "later", key = "plan-later" } })
  table.insert(out, row{ gap = 8, w = "full",
    input{ id = "rv-approval-note", value = state.approval_note or "", placeholder = "Note to the lead with your approval (optional)", on = "approval_note_text", grow = 1 },
    button{ "Approve and start", variant = asks and "neutral" or "primary", on = "approve", arg = p.id, key = "plan-approve", disabled = n == 0 or missing > 0 },
    m.remarkable and button{ "Ask for changes" .. (asks and (" (" .. m.unsent .. ")") or ""), variant = asks and "primary" or "neutral", on = "ask", arg = p.id,
      key = "rv-ask", disabled = not asks, help = asks and "Send your remarks to the lead, who proposes a next version; nothing starts" or "Write a remark first" } or false })
  return column(out)
end

return {
  init = function() return { editing = {}, redit = {}, hide = {}, note = "", approval_note = "" } end,

  render = function(state, data)
    local id = data.app.modal and data.app.modal.arg
    local p = id and find_plan(data, id)
    if not p then
      return column{ gap = 12, pad = 16, w = "full",
        row{ gap = 8, w = "full", text{ "Plan", size = "xl", weight = "semibold", color = "text-bright", grow = 1 }, button{ icon = "close", variant = "ghost", on = "later", help = "Close", key = "plan-x" } },
        note(((data.app.errors or {}).plans and ("Could not read the plans: " .. data.app.errors.plans)) or "This plan is gone: its lead may have been replaced."),
        row{ spacer{}, button{ "Close", on = "later", key = "plan-close" } } }
    end
    local m = model(state, data, p)
    local settled = not (m.pending or m.asked)
    local wide = (((data.app or {}).window or {}).w or 1440) - 96 >= 900
    -- The plan's column: under 640 pt a collapsed card takes two lines.
    local w = ((data.app or {}).window or {}).w or 1440
    m.narrow = (wide and (w - 96) * 0.64 or (w - 96)) < 640
    local doc, n, missing = document(state, data, m)
    local out = { gap = 12, w = "full", h = "full", pad = 16, header(m, data, wide) }
    table.insert(out, banner(m))
    if settled then
      table.insert(out, note("This plan is no longer waiting: it was " .. (p.state or "settled") .. ".", "amber", "rv-settled"))
    end
    local rcol = remarks(state, m)
    if wide then
      table.insert(out, split{ id = "rv-split", vertical = true, ratio = 0.64, min_a = 420, min_b = 320, grow = 1,
        column{ h = "full", w = "full", scroll{ key = "plan-cards", gap = 12, fade = 24, column{ w = "full", px = 4, doc } } },
        column{ h = "full", w = "full", px = 8, scroll{ key = "rv-remarks", gap = 8, fade = 24, rcol } } })
    else
      table.insert(out, scroll{ key = "plan-cards", gap = 16, grow = 1, fade = 24, column{ gap = 16, w = "full", doc, divider{}, rcol } })
    end
    local ui = m.ui
    local err = (ui.review_error or {})[p.id]
    if err then table.insert(out, text{ err, color = "red", wrap = true, key = "rv-error" }) end
    local perr = (ui.plan_error or {})[p.id]
    if perr then table.insert(out, text{ perr, color = "red", wrap = true, key = "plan-error" }) end
    if not settled then table.insert(out, footer(state, m, n, missing)) end
    return column(out)
  end,

  actions = {
    later = function() return intent("close_modal", {}) end,
    -- A selection's menu: the passage's first text, with the texts of the
    -- same element after it (a Markdown note's blocks); one text gives its range.
    pick = function(_, item, v)
      local first = nil
      for _, t in ipairs((v and v.texts) or {}) do if t.key then first = t; break end end
      if not first then return intent("plan_remark", { kind = item, key = "rv-none", quote = "" }) end
      local base = string.gsub(first.key, "%-b%d+.*$", "")
      local same, quotes = 0, {}
      for _, t in ipairs(v.texts) do
        if t.key and string.gsub(t.key, "%-b%d+.*$", "") == base then same = same + 1; table.insert(quotes, t.quote or "") end
      end
      if same == 1 then
        return intent("plan_remark", { kind = item, key = first.key, from = first.from, to = first.to, quote = first.quote or "" })
      end
      return intent("plan_remark", { kind = item, key = first.key, quote = table.concat(quotes, "\n") })
    end,
    el_remark = function(_, a, kind) return intent("plan_remark", { id = a.id, kind = kind, target = a.target }) end,
    new_text = function(state, _, v) state.new_text = v end,
    new_save = function(state, id)
      local t = state.new_text or ""
      state.new_text = ""
      return intent("plan_remark_save", { id = id, text = t })
    end,
    new_cancel = function(state, id) state.new_text = ""; return intent("plan_remark_cancel", { id = id }) end,
    redit = function(state, a) state.redit = state.redit or {}; state.redit[a.rid] = { text = a.text } end,
    redit_text = function(state, a, v) state.redit = state.redit or {}; state.redit[a.rid] = { text = v } end,
    redit_cancel = function(state, a) (state.redit or {})[a.rid] = nil end,
    redit_save = function(state, a)
      local e = (state.redit or {})[a.rid]
      state.redit[a.rid] = nil
      return intent("plan_remark_edit", { id = a.id, remark = a.rid, text = (e and e.text) or "" })
    end,
    rdrop = function(_, a) return intent("plan_remark_drop", { id = a.id, remark = a.rid }) end,
    comment_text = function(state, id, v) state.comment_for = id; state.comment = v end,
    comment_save = function(state, id)
      local t = state.comment_for == id and state.comment or nil
      state.comment, state.comment_for = nil, nil
      if t == nil then return nil end
      return intent("plan_comment", { id = id, text = t })
    end,
    ask = function(state, id)
      local t = state.comment_for == id and state.comment or nil
      state.comment, state.comment_for = nil, nil
      if t and t ~= "" then return intent("plan_ask_changes", { id = id, comment = t }) end
      return intent("plan_ask_changes", { id = id })
    end,
    version = function(_, a) return intent("plan_review_version", { id = a.id, version = a.v }) end,
    version_pick = function(_, id, v) return intent("plan_review_version", { id = id, version = tonumber(v) }) end,
    changes = function(state, a) state.hide = state.hide or {}; state.hide[a.id .. ":" .. a.v] = not a.show end,
    edit_toggle = function(state, a)
      state.editing = state.editing or {}
      local k = a.id .. ":" .. a.i
      state.editing[k] = not state.editing[k]
      -- Edit unfolds the card, and leaves it unfolded once done.
      if state.editing[k] and a.name then return intent("plan_review_fold", { id = a.id, version = a.v, thread = a.name, open = true }) end
    end,
    fold = function(_, a) return intent("plan_review_fold", { id = a.id, version = a.v, thread = a.name, open = a.open }) end,
    fold_all = function(_, a) return intent("plan_review_fold", { id = a.id, version = a.v, open = a.open }) end,
    reveal = function(_, a) return intent("plan_review_fold", { id = a.id, version = a.v, thread = a.name, open = true, reveal = a.key }) end,
    remove = function(state, a)
      state.editing = {}
      return intent("plan_remove", { id = a.id, index = a.i })
    end,
    add = function(_, id) return intent("plan_add", { id = id }) end,
    reset = function(state, id) state.editing = {}; return intent("plan_reset", { id = id }) end,
    set = function(_, a, v)
      if v == nil or v == "" then return intent("plan_edit", { id = a.id, index = a.i, field = a.field }) end
      return intent("plan_edit", { id = a.id, index = a.i, field = a.field, value = v })
    end,
    set_repo = function(_, a, v)
      if v == "" then return intent("plan_edit", { id = a.id, index = a.i, field = "repo" }) end
      return intent("plan_edit", { id = a.id, index = a.i, field = "repo", value = v })
    end,
    set_model = function(_, a, v)
      if v == "" then return intent("plan_edit", { id = a.id, index = a.i, field = "model" }) end
      return intent("plan_edit", { id = a.id, index = a.i, field = "model", value = v })
    end,
    set_effort = function(_, a, v)
      if v == "" then return intent("plan_edit", { id = a.id, index = a.i, field = "effort" }) end
      return intent("plan_edit", { id = a.id, index = a.i, field = "effort", value = v })
    end,
    variant = function(_, id, v) return intent("plan_variant", { id = id, variant = v }) end,
    no_tests = function(_, id, on) return intent("plan_no_tests", { id = id, on = on }) end,
    note_text = function(state, _, v) state.note = v end,
    approval_note_text = function(state, _, v) state.approval_note = v end,
    refuse = function(state, id)
      local n = state.note
      state.note = ""
      if n and n ~= "" then return intent("plan_refuse", { id = id, note = n }) end
      return intent("plan_refuse", { id = id })
    end,
    approve = function(state, id)
      local args = { id = id }
      if state.approval_note and state.approval_note ~= "" then args.note = state.approval_note end
      -- The general comment's field as typed: the Rust counts it when it is not the one saved.
      if state.comment_for == id and state.comment and state.comment ~= "" then args.comment = state.comment end
      return intent("plan_approve", args)
    end,
  },
}
