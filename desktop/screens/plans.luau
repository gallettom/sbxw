-- The plan dialog (modal, `data.app.modal.arg` = the plan's id), the web
-- UI's plans.js: a plan once approved, its threads' state and reports (its
-- review before that is `plan-review.luau`, which fills the window);
-- then the merge the lead proposes, with its order and note, and how it went;
-- a CI merge (`merge.ci`) with its CI branch, build, tests and failure, its
-- status in the daemon's words (`merge_status`).
--
-- Merge only opens the core's own dialog, which lists what this file
-- cannot change.
--
-- The person's diff review (`threads_view[sb].reviews[id]`, built by
-- threads::model::review_view from what the daemon says of it): Review the
-- diff only asks for the intent `review_open {sandbox, plan, source}`, the
-- source as the model gives it; the round line and the remarks waiting are
-- the daemon's words, drawn as text. Nothing here reads or sends a remark.

local hues = { "group-1", "group-2", "group-3", "group-4" }
local state_marks = { starting = "…", working = "●", blocked = "?", done = "✓", failed = "✕" }
local state_tones = { starting = "blue", working = "green", blocked = "amber", done = "blue", failed = "red" }
local state_words = { starting = "starting", working = "working", blocked = "wants you", done = "done", failed = "failed" }

local function note(t, color)
  return text{ t, size = "sm", color = color or "text-muted", wrap = true }
end

local function plural(n, one, many) return tostring(n) .. " " .. (n == 1 and one or (many or one .. "s")) end

local function find_plan(data, id)
  for _, p in ipairs(data.plans or {}) do if p.id == id then return p end end
  return nil
end

-- A goal's first lines and the rest: the first sentence, or (a long one, or
-- none) the first ~160 characters cut at a space (a thread's row shows the first).
local GOAL_SHOWN = 160
local function first_sentence(goal)
  goal = goal or ""
  local s, e = string.find(goal, "[%.!%?]%s+[A-Z%(\"'`]")
  if s and s <= GOAL_SHOWN + 40 then return string.sub(goal, 1, s), string.sub(goal, e) end
  if #goal <= GOAL_SHOWN + 40 then return goal, "" end
  local cut = GOAL_SHOWN
  while cut > 80 and string.sub(goal, cut, cut) ~= " " do cut = cut - 1 end
  return string.sub(goal, 1, cut - 1) .. "…", string.sub(goal, cut + 1)
end

-- A chip's text: whole when short; a long one cut in its middle.
local CHIP_MAX = 44
local function chip_text(s)
  if utf8.len(s) == nil or utf8.len(s) <= CHIP_MAX then return s end
  local head = string.sub(s, 1, utf8.offset(s, 21) - 1)
  local tail = string.sub(s, utf8.offset(s, -20))
  return head .. "…" .. tail
end

local function header(title, sub)
  return column{ gap = 4, w = "full",
    row{ gap = 8, w = "full", text{ title, size = "xl", weight = "semibold", color = "text-bright", truncate = true, grow = 1 },
      button{ icon = "close", variant = "ghost", on = "later", help = "Close", key = "plan-x" } },
    (sub and sub ~= "") and markdown{ sub, color = "text-soft" } or false,
  }
end

-- The review of a plan waiting for the person (or for the lead's next
-- version) is `plan-review.luau`, filling the window: this dialog hands it
-- over, should it be opened on such a plan.
local function handover(p)
  local asked = p.state == "changes_asked"
  return column{ gap = 12, w = "full",
    header("Plan from the lead of " .. p.sandbox, p.summary),
    note(asked and "You asked for changes: the plan waits for the lead's next version." or "This plan waits for your review."),
    row{ gap = 8, spacer{}, button{ "Later", on = "later", key = "plan-later" },
      button{ "Review plan", variant = "primary", on = "review", arg = p.id, key = "plan-review-open" } } }
end

-- ── The diff review ─────────────────────────────────────────────────────

local function review_of(data, p)
  local v = (data.threads_view or {})[p.sandbox] or {}
  return (v.reviews or {})[p.id]
end

-- Review the diff, on `source` (`ci`, `thread:<name>`): the intent only.
local function review_button(p, source, key, help)
  return button{ "Review the diff", on = "review_diff", arg = { sandbox = p.sandbox, plan = p.id, source = source }, key = key, help = help }
end

-- The merge's own Review the diff, with the daemon's line on the last round
-- sent (before any round, that it is optional).
local function review_block(p, rv)
  local main = rv and rv.main
  if not main then return false end
  return row{ gap = 8, w = "full", key = "review-block",
    text{ main.round_line or "Optional: read the diff and send your remarks before you merge.", size = "sm", color = "text-muted", wrap = true, grow = 1, key = main.round_line and "review-round" or "review-hint" },
    review_button(p, main.source, "review-open", "Read what this merge brings and write remarks on it") }
end

-- ── Status and merge ────────────────────────────────────────────────────

local function status(data, p)
  local items = { gap = 8, w = "full" }
  local rv = review_of(data, p)
  for i, t in ipairs(p.threads or {}) do
    -- This thread's own Review the diff (its branch), with its round line.
    local tr = rv and (rv.threads or {})[t.name]
    local st = t.state or "starting"
    local running = false
    local v = (data.threads_view or {})[p.sandbox] or {}
    for _, s in ipairs(v.sessions or {}) do if s.thread == t.name and s.running then running = true end end
    table.insert(items, column{ gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = hues[((i - 1) % 4) + 1], key = "ps-" .. t.name,
      row{ gap = 8, w = "full",
        text{ state_marks[st] or "•", color = state_tones[st] or "text-muted" },
        text{ t.name, weight = "medium", color = "text-bright", truncate = true, grow = 1 },
        badge{ state_words[st] or st, tone = state_tones[st] or "neutral" },
        not running and badge{ "session stopped", tone = "neutral" } or false,
        button{ icon = "terminal", variant = "ghost", on = "open", arg = { sandbox = p.sandbox, thread = t.name }, help = "Show " .. t.name, key = "ps-" .. t.name .. "-open" } },
      text{ first_sentence(t.goal), size = "sm", color = "text-soft", wrap = true },
      (t.summary and t.summary ~= "") and text{ "Report: " .. t.summary, size = "sm", wrap = true } or false,
      tr and row{ gap = 8, w = "full", key = "ps-" .. t.name .. "-review",
        tr.round_line and text{ tr.round_line, size = "sm", color = "text-muted", wrap = true, grow = 1, key = "ps-" .. t.name .. "-round" } or spacer{},
        review_button(p, tr.source, "ps-" .. t.name .. "-review-open", "Read the diff of " .. t.name .. "'s branch and write remarks on it") } or false,
    })
  end
  return column(items)
end

local merge_marks = { ok = { "✓", "green" }, failed = { "✕", "red" }, pending = { "…", "blue" }, skipped = { "–", "text-muted" } }

local function merge_view(data, p)
  local ui = data.threads_ui or {}
  local m = p.merge
  local out = { gap = 8, w = "full" }
  local order = m.order or {}
  if #order == 0 then for _, t in ipairs(p.threads or {}) do table.insert(order, t.name) end end
  local results = {}
  for _, r in ipairs(m.results or {}) do results[r.thread] = r end
  local shared = p.variant == "shared"
  local abandoned = m.state == "abandoned"
  table.insert(out, text{ abandoned and "Merge abandoned" or (shared and ("Merge the shared branch sbxw/team-" .. p.id) or "Merge, in the lead's order"), weight = "semibold", color = "text-bright" })
  if m.note and m.note ~= "" then table.insert(out, row{ gap = 8, w = "full", text{ "Lead's note", size = "sm", color = "text-muted" }, text{ m.note, size = "sm", wrap = true, grow = 1 } }) end
  local rows = { gap = 4, w = "full" }
  local team_r = nil
  for _, r in ipairs(m.results or {}) do if string.sub(r.thread or "", 1, 5) == "team-" then team_r = r end end
  for i, name in ipairs(order) do
    local r = results[name] or (shared and team_r) or nil
    local st, txt = "", ""
    if r and r.ok then st = "ok"; txt = r.commit and string.sub(r.commit, 1, 7) or "merged"
    elseif r then st = "failed"; txt = r.error or "failed"
    elseif m.state == "merging" then st = "pending"; txt = "pending"
    elseif m.state == "failed" or m.state == "merged" or abandoned then st = "skipped"; txt = "not merged" end
    local mk = merge_marks[st]
    table.insert(rows, row{ gap = 8, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = hues[((i - 1) % 4) + 1], key = "mr-" .. name,
      text{ i .. ".", size = "sm", color = "text-muted" },
      text{ name, weight = "medium", truncate = true },
      spacer{},
      mk and text{ mk[1], color = mk[2] } or false,
      txt ~= "" and text{ txt, size = "sm", mono = st == "ok", color = st == "failed" and "red" or "text-muted", wrap = st == "failed", max_w = 420 } or false,
    })
  end
  table.insert(out, column(rows))
  -- The outcome in words.
  if m.state == "merged" then
    -- What each thread's result says (nothing to merge, files left alone), as the web UI's outcome.
    local s = m.base and ("Merged into " .. m.base .. ".") or "Merged."
    for _, r in ipairs(m.results or {}) do if r.ok and r.note and r.note ~= "" then s = s .. " " .. r.thread .. ": " .. r.note .. "." end end
    table.insert(out, text{ s, color = "green", wrap = true, key = "merge-outcome" })
  elseif m.state == "failed" then
    local bad, done = nil, {}
    for _, r in ipairs(m.results or {}) do if r.ok then done[r.thread] = true elseif not bad then bad = r end end
    local rest = {}
    for _, n in ipairs(order) do if not done[n] and (not bad or bad.thread ~= n) then table.insert(rest, n) end end
    local s = bad and ("Stopped at " .. bad.thread .. ": " .. (bad.error or "no reason given") .. ".") or "The merge failed."
    if #rest > 0 then s = s .. " Not merged: " .. table.concat(rest, ", ") .. "." end
    table.insert(out, text{ s, color = "red", wrap = true, key = "merge-outcome" })
  elseif abandoned then
    -- The person gave it up: what merged before that stays merged, nothing was touched.
    local done = {}
    for _, r in ipairs(m.results or {}) do if r.ok then table.insert(done, r.thread) end end
    local s = #done == 0 and "You abandoned this merge: nothing was merged. The lead may propose it again."
      or ("You abandoned this merge. Merged before that: " .. table.concat(done, ", ") .. ". The rest was not merged; the lead may propose it again.")
    table.insert(out, text{ s, color = "text-muted", wrap = true, key = "merge-outcome" })
  end
  local mn = (ui.merge_note or {})[p.id]
  if mn then table.insert(out, text{ mn, color = string.sub(mn, 1, 4) == "Not " and "amber" or "text-muted", wrap = true, key = "merge-note" }) end
  -- A shared plan: what the board says (claims hold Merge; commits by thread; the distillate).
  if shared then
    local b = (data.board or {})[p.sandbox] or {}
    local claims = b.claims or {}
    if #claims > 0 and m.state ~= "merged" and not abandoned then
      local files = {}
      for _, c in ipairs(claims) do table.insert(files, c.file .. " (" .. c.owner .. ")") end
      table.insert(out, note(plural(#claims, "file") .. " still claimed: Merge waits until they are released. " .. table.concat(files, ", "), "amber"))
    end
    local commits = {}
    for _, e in ipairs(b.entries or {}) do if e.kind == "commit" then commits[e.by] = (commits[e.by] or 0) + 1 end end
    local cl = {}
    for who, k in pairs(commits) do table.insert(cl, who .. " " .. plural(k, "commit")) end
    table.sort(cl)
    table.insert(out, note(#cl > 0 and ("Commits by thread: " .. table.concat(cl, ", ")) or "No commit on the board."))
    local dist = m.distillate or {}
    if #dist > 0 then
      table.insert(out, text{ "Kept in auto memory with the merge", size = "sm", color = "text-muted" })
      for k, d in ipairs(dist) do
        table.insert(out, row{ gap = 8, w = "full", key = "dist-" .. k, text{ d.kind == "warning" and "▲" or "◆", color = d.kind == "warning" and "amber" or "blue" }, text{ d.text, size = "sm", wrap = true, grow = 1 } })
      end
    end
  end
  return column(out)
end

-- The merge's status as the daemon words it (`threads_view[sb].merges[id]`,
-- built by threads::model::merge_view from `merge_status` and `merge.ci`):
-- drawn as it is, never worked out here from the state. Every string in it is
-- data (the daemon's, an agent's branch name, a test's output): text only.
local function merge_of(data, p)
  local v = (data.threads_view or {})[p.sandbox] or {}
  return (v.merges or {})[p.id]
end

local function status_block(mv)
  local out = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = mv.tone ~= "neutral" and mv.tone or nil, lift = "card", key = "merge-status",
    row{ gap = 8, w = "full", badge{ mv.word, tone = mv.tone, key = "merge-word" }, spacer{} },
    (mv.detail ~= "") and text{ mv.detail, size = "sm", wrap = true, key = "merge-detail" } or false,
  }
  if not mv.can_merge and mv.why_not then
    table.insert(out, text{ "Why Merge waits: " .. mv.why_not, size = "sm", color = "text-muted", wrap = true, key = "merge-why-not" })
  end
  if mv.no_ci_because then
    table.insert(out, text{ "No CI branch for this merge: " .. mv.no_ci_because, size = "sm", color = "text-muted", wrap = true, key = "merge-no-ci" })
  end
  return column(out)
end

local function ci_view(mv)
  local out = { gap = 8, w = "full" }
  table.insert(out, status_block(mv))
  local facts = { gap = 4, w = "full", key = "ci-facts" }
  for _, f in ipairs(mv.facts or {}) do
    table.insert(facts, row{ gap = 8, w = "full", align = "start", key = "ci-" .. f.k,
      text{ f.label, size = "sm", color = "text-muted", w = 96 },
      text{ f.text, size = "sm", mono = f.mono, wrap = true, grow = 1 } })
  end
  table.insert(out, column(facts))
  if #(mv.threads or {}) > 0 then
    local rows = { gap = 4, w = "full", key = "ci-threads" }
    for i, t in ipairs(mv.threads) do
      table.insert(rows, row{ gap = 8, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = hues[((i - 1) % 4) + 1], key = "ci-thread-" .. i,
        text{ t.mark, color = t.tone },
        text{ t.name, weight = "medium", truncate = true },
        text{ t.text, size = "sm", color = "text-muted", wrap = true, grow = 1 } })
    end
    table.insert(out, column(rows))
  end
  local f = mv.failure
  if f then
    local box = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "red-tint", border = "red", key = "ci-failure",
      text{ f.line, color = "red", wrap = true, key = "ci-failure-line" } }
    if f.kind == "conflict" then
      table.insert(box, row{ gap = 8, w = "full", text{ "Thread", size = "sm", color = "text-muted" }, text{ f.thread or "?", size = "sm", weight = "medium", truncate = true, key = "ci-conflict-thread" } })
      local files = { gap = 4, w = "full", wrap = true, key = "ci-files", text{ "Files", size = "sm", color = "text-muted" } }
      for i, x in ipairs(f.files or {}) do table.insert(files, row{ key = "ci-file-" .. i, badge{ chip_text(x), tone = "neutral" } }) end
      table.insert(box, row(files))
    elseif f.kind ~= "tests" and f.text ~= "" then
      table.insert(box, text{ f.text, size = "sm", mono = true, wrap = true, key = "ci-failure-text" })
    end
    table.insert(out, column(box))
  end
  if mv.tests then
    table.insert(out, text{ mv.tests, size = "sm", color = mv.tests_tone or "text-muted", wrap = true, key = "ci-tests" })
    for i, a in ipairs(mv.attempts or {}) do
      table.insert(out, text{ a.line, size = "sm", color = a.tone, key = "ci-attempt-" .. i })
      if a.tail and a.tail ~= "" then
        table.insert(out, column{ w = "full", pad = 8, radius = "sm", fill = "surface-alt", key = "ci-tail-" .. i,
          text{ a.tail, size = "sm", mono = true, wrap = true, color = "text-soft", w = "full" } })
      end
    end
  end
  if mv.click_refused then table.insert(out, text{ mv.click_refused, color = "amber", wrap = true, key = "ci-click-refused" }) end
  if mv.ff then table.insert(out, text{ mv.ff, size = "sm", wrap = true, key = "merge-ff" }) end
  return column(out)
end

-- ── A batch: several plans in one CI branch, one Merge ──────────────────
-- `threads_view[sb].batches[id]` (threads::model::batch_view): the
-- daemon's status; what the run came to (a failure, the tests, each
-- attempt's failing tests with their rerun alone and attribution, a refused
-- click, the fast-forward), first, as what the person reads first; then its
-- plans, their threads in merge order, the CI branch's facts.
-- Every string is data (the daemon's, the lead's note, a suite's names and
-- output): plain text, clipped by the model, never Markdown or a link.

local function batch_of(data, p, id)
  local v = (data.threads_view or {})[p.sandbox] or {}
  return (v.batches or {})[id]
end

local function batch_card(data, p, b)
  local ui = data.threads_ui or {}
  local out = { gap = 8, w = "full", key = "batch-card" }
  local head = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = b.tone ~= "neutral" and b.tone or nil, lift = "card", key = "batch-status",
    row{ gap = 8, w = "full", badge{ b.word, tone = b.tone, key = "batch-word" }, text{ "Batch of " .. plural(#(b.plans or {}), "plan"), size = "sm", color = "text-muted", truncate = true, grow = 1, key = "batch-size" } },
    (b.detail ~= "") and text{ b.detail, size = "sm", wrap = true, key = "batch-detail" } or false,
  }
  if not b.can_merge and b.why_not then
    table.insert(head, text{ "Why Merge waits: " .. b.why_not, size = "sm", color = "text-muted", wrap = true, key = "batch-why-not" })
  end
  table.insert(out, column(head))
  local f = b.failure
  if f then
    local box = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "red-tint", border = "red", key = "batch-failure",
      text{ f.line, color = "red", wrap = true, key = "batch-failure-line" } }
    if f.kind == "conflict" then
      table.insert(box, row{ gap = 8, w = "full", text{ "Thread", size = "sm", color = "text-muted" }, text{ f.thread or "?", size = "sm", weight = "medium", truncate = true, key = "batch-conflict-thread" },
        text{ "plan " .. (f.plan or "?"), size = "sm", color = "text-muted", truncate = true, key = "batch-conflict-plan" } })
      local files = { gap = 4, w = "full", wrap = true, key = "batch-files", text{ "Files", size = "sm", color = "text-muted" } }
      for i, x in ipairs(f.files or {}) do table.insert(files, row{ key = "batch-file-" .. i, badge{ chip_text(x), tone = "neutral" } }) end
      table.insert(box, row(files))
    elseif f.kind ~= "tests" and f.text ~= "" then
      table.insert(box, text{ f.text, size = "sm", mono = true, wrap = true, key = "batch-failure-text" })
    end
    table.insert(out, column(box))
  end
  if b.tests then table.insert(out, text{ b.tests, size = "sm", color = b.tests_tone or "text-muted", wrap = true, key = "batch-tests" }) end
  if b.counts then table.insert(out, text{ b.counts, size = "sm", color = "text-muted", wrap = true, key = "batch-counts" }) end
  for i, a in ipairs(b.attempts or {}) do
    table.insert(out, text{ a.line, size = "sm", color = a.tone, key = "batch-attempt-" .. i })
    if #(a.failing or {}) > 0 then
      local list = { gap = 4, w = "full", key = "batch-failing-" .. i }
      for j, t in ipairs(a.failing) do
        local item = { gap = 2, w = "full", pad = 8, radius = "sm", fill = "surface-alt", key = "batch-test-" .. i .. "-" .. j,
          text{ t.name, size = "sm", mono = true, wrap = true, w = "full", key = "batch-test-" .. i .. "-" .. j .. "-name" } }
        if t.alone ~= "" then table.insert(item, text{ t.alone, size = "sm", color = t.alone_tone, wrap = true, key = "batch-test-" .. i .. "-" .. j .. "-alone" }) end
        if t.who ~= "" then table.insert(item, text{ t.who, size = "sm", color = "text-soft", wrap = true, key = "batch-test-" .. i .. "-" .. j .. "-who" }) end
        if #(t.files or {}) > 0 then
          local files = { gap = 4, w = "full", wrap = true }
          for _, x in ipairs(t.files) do table.insert(files, badge{ chip_text(x), tone = "neutral" }) end
          table.insert(item, row(files))
        end
        table.insert(list, column(item))
      end
      table.insert(out, column(list))
    end
  end
  -- The output of each attempt after every attempt's tests: the tests are
  -- what the person reads first, the output what they read to dig in.
  for i, a in ipairs(b.attempts or {}) do
    if a.tail and a.tail ~= "" then
      table.insert(out, column{ gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", key = "batch-tail-" .. i,
        text{ "Attempt " .. i .. "'s output, its last lines", size = "sm", color = "text-muted" },
        text{ a.tail, size = "sm", mono = true, wrap = true, color = "text-soft", w = "full" } })
    end
  end
  if b.click_refused then table.insert(out, text{ b.click_refused, color = "amber", wrap = true, key = "batch-click-refused" }) end
  if b.ff then table.insert(out, text{ b.ff, size = "sm", wrap = true, key = "batch-ff" }) end
  -- Its plans, this one marked.
  local plans = { gap = 4, w = "full", key = "batch-plans" }
  for _, bp in ipairs(b.plans or {}) do
    local mine = bp.id == p.id
    table.insert(plans, column{ gap = 2, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = hues[((bp.n - 1) % 4) + 1], key = "batch-plan-" .. bp.n,
      row{ gap = 8, w = "full",
        text{ "Plan " .. bp.id, size = "sm", weight = "medium", color = "text-bright", truncate = true, grow = 1 },
        mine and badge{ "this plan", tone = "blue" } or false },
      (bp.summary ~= "") and text{ bp.summary, size = "sm", color = "text-soft", wrap = true } or false })
  end
  table.insert(out, column(plans))
  -- The threads in merge order, each with its plan.
  if #(b.threads or {}) > 0 then
    local rows = { gap = 4, w = "full", key = "batch-threads" }
    table.insert(rows, text{ "Merge order", size = "sm", weight = "semibold", color = "text-muted" })
    for _, t in ipairs(b.threads) do
      table.insert(rows, row{ gap = 8, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = hues[(((t.plan_n or 1) - 1) % 4) + 1], key = "batch-thread-" .. t.n,
        text{ t.n .. ".", size = "sm", color = "text-muted" },
        text{ t.mark, color = t.tone },
        text{ t.name, weight = "medium", truncate = true },
        text{ "plan " .. t.plan, size = "sm", color = "text-muted", truncate = true },
        text{ t.text, size = "sm", color = t.tone == "red" and "red" or "text-muted", wrap = true, grow = 1 } })
    end
    table.insert(out, column(rows))
  end
  local facts = { gap = 4, w = "full", key = "batch-facts" }
  for _, f in ipairs(b.facts or {}) do
    table.insert(facts, row{ gap = 8, w = "full", align = "start", key = "batch-" .. f.k,
      text{ f.label, size = "sm", color = "text-muted", w = 96 },
      text{ f.text, size = "sm", mono = f.mono, wrap = true, grow = 1 } })
  end
  table.insert(out, column(facts))
  if b.note then
    table.insert(out, row{ gap = 8, w = "full", align = "start", key = "batch-note", text{ "Lead's note", size = "sm", color = "text-muted", w = 96 }, text{ b.note, size = "sm", wrap = true, grow = 1 } })
  end
  local err = (ui.batch_error or {})[b.id]
  if err then table.insert(out, text{ err, color = "red", wrap = true, key = "batch-error" }) end
  return column(out)
end

-- A member whose batch is not (or no longer) listed: its own status in the
-- daemon's words, never a Merge or Abandon of its own.
local function member_block(mv)
  local out = { gap = 4, w = "full", pad = 8, radius = "sm", fill = "surface-alt", border = mv.tone ~= "neutral" and mv.tone or nil, lift = "card", key = "merge-status",
    row{ gap = 8, w = "full", badge{ mv.word, tone = mv.tone, key = "merge-word" }, text{ "In batch " .. mv.batch, size = "sm", color = "text-muted", truncate = true, grow = 1, key = "merge-batch" } },
    (mv.detail ~= "") and text{ mv.detail, size = "sm", wrap = true, key = "merge-detail" } or false,
  }
  if mv.why_not then table.insert(out, text{ "Why this plan has no Merge of its own: " .. mv.why_not, size = "sm", color = "text-muted", wrap = true, key = "merge-why-not" }) end
  return column(out)
end

local function approved(state, data, p)
  local ui = data.threads_ui or {}
  local out = { gap = 12, w = "full", h = "full" }
  local over = p.merge and p.merge.state == "merged"
  -- An abandoned merge is no merge to do: the plan, its record kept below.
  local todo = p.merge and not over and p.merge.state ~= "abandoned"
  local mv = p.merge and merge_of(data, p)
  -- While the merge cannot run (a CI branch building, testing, waiting or
  -- failed), the title is the daemon's word for what is going on, not an
  -- invitation to merge.
  local title = (todo and "Merge the threads of " or "Plan of ") .. p.sandbox
  if todo and mv and not mv.can_merge and p.merge.state ~= "merging" then title = mv.word .. " for " .. p.sandbox end
  -- A batch's member: the batch's one Merge, drawn here, is its merge.
  local batch = mv and mv.batch and batch_of(data, p, mv.batch)
  if batch then
    title = (batch.can_merge and "Merge the batch of " or (batch.word .. " for ")) .. p.sandbox
  elseif mv and mv.batch then
    title = "Plan of " .. p.sandbox
  end
  -- A batch's card names each plan with its summary: the header does not repeat one.
  table.insert(out, header(title, not batch and p.summary or nil))
  if p.closed then table.insert(out, note("Team mode was ended: the threads run on, their reports no longer reach the lead.")) end
  local body = { gap = 12, w = "full" }
  if batch then
    table.insert(body, batch_card(data, p, batch))
  elseif mv and mv.batch then
    table.insert(body, member_block(mv))
  elseif mv and mv.ci then
    table.insert(body, ci_view(mv))
    if p.merge.note and p.merge.note ~= "" then table.insert(body, row{ gap = 8, w = "full", text{ "Lead's note", size = "sm", color = "text-muted" }, text{ p.merge.note, size = "sm", wrap = true, grow = 1 } }) end
    local mn = (ui.merge_note or {})[p.id]
    if mn then table.insert(body, text{ mn, color = string.sub(mn, 1, 4) == "Not " and "amber" or "text-muted", wrap = true, key = "merge-note" }) end
  elseif p.merge then
    if mv then table.insert(body, status_block(mv)) end
    table.insert(body, merge_view(data, p))
  end
  -- The diff review: the merge's Review the diff and its round line.
  local rv = review_of(data, p)
  local rb = review_block(p, rv)
  if rb then table.insert(body, rb) end
  table.insert(body, text{ "Threads", size = "sm", weight = "semibold", color = "text-muted" })
  table.insert(body, status(data, p))
  table.insert(out, scroll{ gap = 8, grow = 1, fade = 24, key = "plan-body", column(body) })
  local err = (ui.plan_error or {})[p.id]
  if err then table.insert(out, text{ err, color = "red", wrap = true, key = "plan-error" }) end
  -- Remarks sent and not answered, above the buttons (a batch's summed over
  -- its plans: its one Merge takes them all). Said, never a reason Merge is
  -- off: its confirmation then asks with "Merge anyway".
  local waiting = rv and rv.unanswered_line
  if batch then waiting = batch.review_unanswered_line end
  if waiting then table.insert(out, text{ waiting, size = "sm", color = "amber", wrap = true, key = "review-unanswered" }) end
  local buttons = { gap = 8, w = "full" }
  table.insert(buttons, button{ icon = "reload", on = "reload", help = "Read the plan again", key = "plan-reload" })
  table.insert(buttons, spacer{})
  if batch then
    -- The batch's one Merge and Abandon: a member has none of its own.
    local running = batch.batch_state == "merging"
    local close = (ui.merge_close or {})[batch.id]
    if close == nil then close = true end
    table.insert(buttons, checkbox{ "Close each thread once merged", value = close, on = "close_set", arg = batch.id, disabled = running, key = "batch-close" })
    if batch.abandonable then table.insert(buttons, button{ "Abandon batch", variant = "ghost", on = "batch_abandon", arg = batch.id, key = "batch-abandon", help = "Give the batch up: nothing is merged, closed or deleted" }) end
    table.insert(buttons, button{ "Not now", on = "later", key = "merge-later" })
    local waits = not batch.can_merge and not running
    table.insert(buttons, button{ batch.button, variant = waits and "neutral" or "primary", on = "batch_merge", arg = batch.id, busy = running, disabled = waits, key = "batch-merge",
      help = waits and (batch.why_not or batch.detail) or batch.ff })
  elseif todo and not (mv and mv.batch) then
    local running = p.merge.state == "merging"
    local close = (ui.merge_close or {})[p.id]
    if close == nil then close = true end
    table.insert(buttons, checkbox{ "Close each thread once merged", value = close, on = "close_set", arg = p.id, disabled = running, key = "merge-close" })
    -- Quiet, beside Not now: gives the merge up (the core's dialog says what that leaves).
    -- Whether the daemon lets the person abandon it: the model's word
    -- (`threads::model::abandonable`); an older daemon, proposed or failed.
    local st = p.merge.state
    local abandonable
    if mv then abandonable = mv.abandonable == true else abandonable = st == "proposed" or st == "failed" end
    if abandonable then table.insert(buttons, button{ "Abandon merge", variant = "ghost", on = "abandon", arg = p.id, key = "merge-abandon", help = "Withdraw this merge: nothing is merged, closed or deleted" }) end
    table.insert(buttons, button{ "Not now", on = "later", key = "merge-later" })
    -- A shared plan's claims hold Merge until released (the daemon refuses it anyway).
    local held = p.variant == "shared" and #((((data.board or {})[p.sandbox]) or {}).claims or {}) > 0
    -- While the daemon says it cannot merge, Merge is off with its reason.
    local waits = mv and not mv.can_merge and not running
    local label = (mv and mv.button) or (running and "Merging…" or (st == "failed" and "Retry merge" or "Merge all"))
    local help = (held and "Files are still claimed: release them first") or (waits and (mv.why_not or mv.detail)) or (mv and mv.ff) or nil
    -- While it waits, not drawn as the primary action: off and neutral, its reason as help.
    table.insert(buttons, button{ label, variant = (waits and not running) and "neutral" or "primary", on = "merge", arg = p.id, busy = running, disabled = (held or waits) and not running, key = "merge-all", help = help })
  else
    table.insert(buttons, button{ "Close", on = "later", key = "plan-close" })
  end
  table.insert(out, row(buttons))
  return column(out)
end

return {
  init = function() return {} end,

  render = function(state, data)
    local id = data.app.modal and data.app.modal.arg
    local p = id and find_plan(data, id)
    if not p then
      return column{ gap = 12, pad = 16, w = "full", header("Plan"), note(((data.app.errors or {}).plans and ("Could not read the plans: " .. data.app.errors.plans)) or "This plan is gone: its lead may have been replaced."),
        row{ spacer{}, button{ "Close", on = "later", key = "plan-close" } } }
    end
    local body
    if (p.state == "pending" or p.state == "changes_asked") and not p.closed then body = handover(p)
    elseif p.state == "approved" then body = approved(state, data, p)
    else
      body = column{ gap = 12, w = "full", header("Plan of " .. p.sandbox, p.summary),
        note("Refused" .. ((p.note and p.note ~= "") and (": " .. p.note) or ".") .. (p.closed and " Team mode was ended." or "")),
        row{ spacer{}, button{ "Close", on = "later", key = "plan-close" } } }
    end
    -- As tall as the dialog the core gives it: the footer at its bottom edge.
    return column{ pad = 16, gap = 12, w = "full", h = "full", body }
  end,

  actions = {
    later = function() return intent("close_modal", {}) end,
    reload = function() return intent("plans_reload", {}) end,
    review = function(_, id) return intent("plan_review", { id = id }) end,
    merge = function(_, id) return intent("plan_merge", { id = id }) end,
    abandon = function(_, id) return intent("plan_merge_abandon", { id = id }) end,
    batch_merge = function(_, id) return intent("batch_merge", { id = id }) end,
    batch_abandon = function(_, id) return intent("batch_abandon", { id = id }) end,
    close_set = function(_, id, on) return intent("merge_close_set", { id = id, on = on }) end,
    -- Registered by the review feature (the Review overlay); `source` is `ci` or `thread:<name>`.
    review_diff = function(_, a) return intent("review_open", { sandbox = a.sandbox, plan = a.plan, source = a.source }) end,
    open = function(_, a) return intent("open_terminal", { sandbox = a.sandbox, thread = a.thread, pane = "spare" }) end,
  },
}
