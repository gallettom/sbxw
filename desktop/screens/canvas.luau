-- Canvas: the shots an agent added of the screens it works on, to review.
-- The surface (`canvas{ id = "canvas" }`) is drawn by the core: pan, zoom,
-- pins, notes and pictures never run this file. Everything here comes from
-- data.canvas_ui, built by the feature (src/feat/canvas/). Texts from an
-- agent are drawn as text only.
-- The chrome is on the new scale (the head, the toolbars, the banners above
-- the surface, the remarks' list and the empty state); the surface is not.

local function note(t, color)
  return text{ t, size = "caption", color = color or "text-muted", wrap = true }
end

-- The view's width: its own window's when it has one (ui.win_w), else the
-- overlay's over the panes.
local function view_w(data)
  local ui = data.canvas_ui or {}
  if ui.windowed and ui.win_w then return ui.win_w end
  return (((data.app or {}).overlay or {}).w) or 1000
end

-- The storage line sits in the title band only on a wide overlay (1100 pt
-- and more); else beside Rename and Delete. It never wraps.
local function storage_in_title(data)
  return view_w(data) >= 1100
end

-- A title cut to `n` characters with an ellipsis (the menu keeps a sane width).
local function clip(t, n)
  local len = utf8.len(t)
  if not len or len <= n then return t end
  return string.sub(t, 1, utf8.offset(t, n) - 1) .. "…"
end

-- The pickers beside the overlay's title, in ONE function so a shared
-- scope picker can replace them: the sandbox, then the canvas.
local function pickers(data, ui)
  local cur = ui.current or {}
  local w = view_w(data)
  local label = "No canvas"
  if cur.title then label = (w >= 600) and clip(cur.title, w >= 1100 and 40 or 24) or "Canvas" end
  return row{ key = "title-slot", gap = 8,
    select{ id = "canvas-sandbox", value = ui.sandbox or "", on = "sandbox", scope = "sandbox", placeholder = "Pick a sandbox" },
    menu{ label, id = "canvas-pick", items = ui.canvases or {}, on = "pick", icon = "canvas", help = cur.title },
    storage_in_title(data) and text{ ui.storage or "", size = "caption", color = "text-muted", tabular = true, key = "canvas-storage", truncate = true } or false,
  }
end

-- id, icon, label, tooltip (one line: what it does), key.
local TOOLS = {
  { "select", "pointer", "Select", "Select, move and resize shots, notes and examples; edit diagrams; drag the ground to pan", "V" },
  { "pin", "pin", "Pin", "Pin: a numbered remark on a point of a shot (press the point)", "P" },
  { "note", "note", "Note", "Note: a remark placed anywhere on the canvas (press where it goes)", "N" },
  { "asset", "image", "Add example", "Add a picture of yours as an example for the agent: pick a file, drop one, or paste", "A" },
}

-- While Add example is chosen: what it does and how, above the surface.
local function example_hint()
  return row{ gap = 8, w = "full", key = "canvas-asset-hint", px = 12, py = 8, radius = "sm", fill = "elevated", align = "center",
    icon{ "image", size = 14, color = "blue" },
    text{ "Add a picture of yours (a mock-up, a reference) as an example for the agent: press where it goes, then pick the file. Or drop one here, or paste it (⌘V). It is numbered (Example 1) and sent with your remarks.",
      color = "text", wrap = true, grow = 1 },
    button{ "Pick a file…", icon = "image", key = "canvas-asset-pick", on = "asset", dense = true, help = "Opens the file dialog (PNG, JPEG or WebP)" } }
end

local function toolbar(ui, wide)
  local out = { gap = 4, w = "full", key = "canvas-tools" }
  for _, t in ipairs(TOOLS) do
    local on_it = ui.tool == t[1]
    out[#out + 1] = button{ wide and t[3] or nil, icon = t[2], key = "canvas-tool-" .. t[1], on = "tool", arg = t[1], dense = true,
      variant = on_it and "neutral" or "ghost", color = on_it and "text-bright" or "text-muted", help = t[4], keys = { t[5] } }
  end
  out[#out + 1] = spacer{}
  out[#out + 1] = text{ ui.zoom or "", size = "caption", color = "text-muted", tabular = true, key = "canvas-zoom-readout", help = "The zoom: 100% shows one CSS pixel of a shot per point" }
  out[#out + 1] = button{ icon = "minus", key = "canvas-zoom-out", on = "zoom", arg = "out", variant = "ghost", dense = true, help = "Zoom out (pinch, or ⌘ and scroll)" }
  out[#out + 1] = button{ icon = "plus", key = "canvas-zoom-in", on = "zoom", arg = "in", variant = "ghost", dense = true, help = "Zoom in" }
  out[#out + 1] = button{ icon = "fit", key = "canvas-zoom-fit", on = "zoom", arg = "fit", variant = "ghost", dense = true, help = "Every shot in view" }
  out[#out + 1] = button{ "100%", key = "canvas-zoom-actual", on = "zoom", arg = "actual", variant = "ghost", dense = true, help = "One CSS pixel of the shot per point" }
  -- The ground: White (the default), Dark, or Follow theme; the current one checked.
  -- Dense like the bar's buttons; its name shows on a wide overlay only.
  out[#out + 1] = menu{ wide and (ui.ground_label or "White") or nil, id = "canvas-ground", icon = "appearance", items = ui.grounds or {},
    on = "ground", variant = "ghost", dense = true, help = "Ground: " .. (ui.ground_label or "White") .. ". White, dark, or the theme's" }
  -- Its own window (full screen there); not shown in that window, whose bar has the way back.
  if not ui.windowed then
    out[#out + 1] = button{ wide and "Open in a window" or nil, icon = "single", key = "canvas-open-window", on = "window", variant = "ghost", dense = true,
      help = "Open in a window: the Canvas in its own window, which can go full screen" }
  end
  return row(out)
end

-- The diagram selected (or one whose save was refused): what it is, its
-- tools, its save's state, and the refused save's choice. Every text here
-- is data from the feature; diagram labels are never keys or arguments.
local function diagram_bar(ui, wide)
  local d = ui.diagram
  if not d then return false end
  local out = { gap = 4, w = "full", key = "canvas-diagram-bar", px = 12, py = 4, radius = "sm", fill = "elevated" }
  local off = d.idle or d.busy
  out[#out + 1] = row{ gap = 4, w = "full", align = "center",
    icon{ "canvas", size = 14, color = "purple" },
    text{ d.idle and "Diagrams" or (d.selected or ("Diagram · " .. (d.title or ""))), color = "text-bright", truncate = true, grow = 1, key = "canvas-diagram-name" },
    button{ wide and "Add node" or nil, icon = "plus", key = "canvas-diagram-add", on = "diagram", arg = "add", dense = true, variant = "ghost", disabled = off,
      help = "Add a node to this diagram (or double click its ground where it goes)" },
    button{ wide and "Lay out again" or nil, icon = "grid", key = "canvas-diagram-relayout", on = "diagram", arg = "relayout", dense = true, variant = "ghost",
      disabled = off or (d.relayout_why ~= nil),
      help = d.relayout_why or "Lay out again: rearranges the whole diagram (every node, your places too), as the agent's was laid out. One step: Undo puts every node back" },
    button{ "Undo", key = "canvas-diagram-undo", on = "diagram", arg = "undo", dense = true, variant = "ghost", disabled = not d.undo, help = "Undo the last change to this diagram (⌘Z)" },
    button{ "Redo", key = "canvas-diagram-redo", on = "diagram", arg = "redo", dense = true, variant = "ghost", disabled = not d.redo, help = "Redo (⇧⌘Z)" } }
  out[#out + 1] = row{ gap = 8, w = "full",
    -- One line whatever is selected: the surface below never moves.
    text{ d.hint or "", size = "caption", color = "text-muted", truncate = true, grow = 1, help = d.hint },
    text{ d.status or "", size = "caption", color = "text-muted", key = "canvas-diagram-status" } }
  if d.conflict then
    out[#out + 1] = column{ gap = 8, w = "full", key = "canvas-diagram-conflict",
      text{ d.conflict, color = "amber", wrap = true },
      row{ gap = 8,
        button{ "Reload", key = "canvas-diagram-reload", on = "diagram", arg = "reload", dense = true, help = "Take the newer version; undo brings your change back" },
        button{ "Reapply my change", key = "canvas-diagram-reapply", on = "diagram", arg = "reapply", dense = true, variant = "primary", help = "Save your version over the newer one" } } }
  end
  return column(out)
end

-- `pick`: offer the session picker here (the empty view has no send bar).
local function ask_block(ui, data, pick)
  local s = ui.send or {}
  local sessions = s.sessions or {}
  return column{ gap = 8, w = "full", key = "canvas-ask",
    note("Shots come from the agent: it takes screenshots of the app it works on and adds them with its canvas_add_shots tool. You can ask it here; the prompt goes only after you press Ask and confirm."),
    textarea{ id = "canvas-ask-text", value = (ui.ask or {}).text or "", rows = 4, on = "ask_text", tone = "compose" },
    (pick and #sessions > 1) and select{ id = "canvas-ask-session", value = s.session or "", items = sessions, on = "session", large = true } or false,
    row{ gap = 8, w = "full",
      button{ "Ask the agent for screenshots", icon = "send", key = "canvas-ask-go", on = "ask", variant = "primary", disabled = not s.ask_ok, large = true,
        help = s.ask_ok and ("Types this prompt into " .. (s.to or "the session") .. " after one confirmation") or (s.ask_why or "") },
      text{ s.to or "", size = "caption", color = "text-muted", truncate = true, grow = 1 } },
    -- A disabled Ask says why, on screen (a tooltip alone is not seen).
    (not s.ask_ok and s.ask_why) and text{ s.ask_why, size = "caption", color = "text-muted", wrap = true, key = "canvas-ask-why" } or false }
end

-- A request sent from this canvas: it waits for the agent's shots (the
-- first one to land ends it), with a way to stop waiting.
local function asked_block(ui)
  return row{ gap = 8, w = "full", key = "canvas-asked", px = 12, py = 8, radius = "sm", fill = "elevated", align = "center",
    icon{ "history", size = 14, color = "blue" },
    text{ ui.asked.line, color = "text-bright", wrap = true, grow = 1, key = "canvas-asked-line" },
    button{ "Stop waiting", key = "canvas-asked-cancel", on = "ask_cancel", dense = true, variant = "ghost",
      help = "The agent's shots then go where they used to: its latest canvas, or a new one" } }
end

local function remark(d)
  local head = row{ gap = 8, w = "full", key = "canvas-row-" .. d.key, on = "select", arg = d.key, hover = "hover-subtle", radius = "sm", px = 8, py = 2,
    fill = d.selected and "active-bg" or nil, help = "Show it on the canvas",
    icon{ d.kind == "pin" and "pin" or (d.kind == "note" and "note" or "image"), size = 12, color = d.kind == "pin" and "green" or (d.kind == "note" and "amber" or "blue") },
    text{ d.label, color = "text-bright", truncate = true, grow = 1 },
    d.look and badge{ "look", tone = "amber", help = "Its name or folder looks like a secret: the send asks you to look first" } or false,
    button{ icon = "trash", key = "canvas-remove-" .. d.key, on = "remove", arg = d.key, variant = "ghost", dense = true, tab_stop = false, help = "Remove it (it was not sent)" } }
  if d.kind == "asset" then return head end
  return column{ gap = 4, w = "full", key = "canvas-remark-" .. d.key, head,
    textarea{ id = "canvas-text-" .. d.key, value = d.text or "", rows = d.selected and 4 or 2, on = "text", arg = d.key, tone = "compose",
      placeholder = d.kind == "pin" and "What should change here?" or "A remark about the screens" } }
end

local function side(ui, data)
  local out = { gap = 12, w = "full" }
  local draft = ui.draft or {}
  out[#out + 1] = row{ gap = 8, w = "full", text{ "New remarks", weight = "semibold", color = "text-bright", grow = 1 },
    badge{ tostring(#draft), tone = #draft > 0 and "green" or "neutral" } }
  if #draft == 0 then
    out[#out + 1] = note("Pin (P): press a point of a shot. Note (N): press anywhere. Add example (A): a picture of yours for the agent. Your remarks are saved as you go and sent together.")
  end
  for _, d in ipairs(draft) do out[#out + 1] = remark(d) end
  local hist = ui.history or {}
  if #hist == 0 then return column(out) end
  -- The sent rounds: a section of their own, 24 pt under the new remarks
  -- (air and its title set it apart, no line).
  local sent = { gap = 12, w = "full", text{ "Sent rounds", weight = "semibold", color = "text-bright" } }
  for _, h in ipairs(hist) do
    local items = { gap = 4, w = "full", key = "canvas-review-" .. h.n, text{ h.line, size = "caption", color = "text-muted", wrap = true } }
    for _, it in ipairs(h.items or {}) do
      items[#items + 1] = column{ gap = 2, w = "full", px = 12, py = 8, radius = "sm", fill = "elevated", hover = "hover-subtle", key = "canvas-row-sent-" .. it.key, on = "select", arg = it.key, help = "Show it on the canvas",
        text{ it.label, size = "caption", color = "text-muted", truncate = true },
        it.text ~= "" and text{ it.text, color = "text", wrap = true } or false }
    end
    sent[#sent + 1] = column(items)
  end
  return column{ gap = 24, w = "full", column(out), column(sent) }
end

local function sendbar(ui)
  local s = ui.send or {}
  local sessions = s.sessions or {}
  return column{ gap = 8, w = "full", key = "canvas-sendbar",
    #sessions > 1 and select{ id = "canvas-session", value = s.session or "", items = sessions, on = "session" } or false,
    button{ s.label or "Send remarks", icon = "send", key = "canvas-send", on = "send", variant = "primary", disabled = not s.ok, large = true,
      help = s.ok and ("Sends " .. tostring(s.new or 0) .. " new remark(s) after one confirmation") or (s.why or "") },
    (not s.ok and s.why) and text{ s.why, size = "caption", color = "text-muted", wrap = true } or false }
end

return {
  render = function(_, data)
    local ui = data.canvas_ui or {}
    local wide = view_w(data) >= 760
    local top = pickers(data, ui)
    local head = { gap = 8, w = "full", top }
    if ui.error then head[#head + 1] = note(ui.error, "red") end
    if ui.removed then head[#head + 1] = note("This sandbox was removed: its canvases stay here until you delete them.", "amber") end
    if ui.renaming then
      head[#head + 1] = row{ gap = 8, w = "full", key = "canvas-rename",
        input{ id = "canvas-title", value = (ui.current or {}).title or "", on_submit = "rename" },
        button{ "Cancel", key = "canvas-rename-cancel", on = "rename_close", variant = "ghost" } }
    end
    if not ui.current then
      -- The empty state, a centred column with air as the panels' are: its
      -- title, what a canvas is at the reading size, New canvas, then the
      -- ask, aligned on one left edge (the ask is a form).
      head[#head + 1] = scroll{ key = "canvas-empty-scroll", column{ px = 24, py = 40, w = "full", align = "center", key = "canvas-empty",
        column{ gap = 16, w = "full", max_w = 560,
          text{ ui.empty == "loading" and "Reading the canvas…" or "No canvas for this sandbox yet", size = "title", weight = "semibold", color = "text-bright" },
          text{ "A canvas collects screenshots of the app an agent works on. Zoom and move over them, pin remarks on a point, add notes and example pictures, then send your remarks: the agent reads them with its canvas_read tool.", size = "read", color = "text-muted", wrap = true },
          row{ gap = 8, button{ "New canvas", icon = "plus", key = "canvas-new", on = "pick", arg = "new", disabled = (ui.sandbox or "") == "", large = true },
            (ui.sandbox or "") == "" and text{ "Pick a sandbox first, in the title", size = "caption", color = "text-muted", key = "canvas-new-why" } or false },
          ask_block(ui, data, true) } } }
      head.h = "full"
      return column(head)
    end
    local actions = row{ gap = 4,
      button{ "Rename", key = "canvas-rename-open", on = "rename_open", variant = "ghost", dense = true },
      menu{ "Delete", id = "canvas-delete", variant = "ghost", on = "delete", icon = "trash", items = {
        { id = "this", label = "Delete this canvas…", icon = "trash", tone = "red" },
        { divider = true },
        { id = "7", label = "Delete canvases older than 7 days…" },
        { id = "30", label = "Delete canvases older than 30 days…" },
        { id = "90", label = "Delete canvases older than 90 days…" } } },
      (not storage_in_title(data)) and text{ ui.storage or "", size = "caption", color = "text-muted", tabular = true, truncate = true, key = "canvas-storage-line" } or false }
    local surface = column{ grow = 1, h = "full", min_w = 0, min_h = 0, gap = 8, key = "canvas-surface-col",
      toolbar(ui, wide),
      ui.asked and asked_block(ui) or (ui.empty == "shots" and ask_block(ui, data, false)) or false,
      ui.tool == "asset" and example_hint() or false,
      diagram_bar(ui, wide),
      canvas{ id = "canvas" } }
    local panel = column{ w = wide and 320 or "full", h = "full", gap = 8,
      column{ grow = 1, min_h = 0, w = "full", scroll{ key = "canvas-side", side(ui, data) } }, sendbar(ui) }
    head[#head + 1] = actions
    if wide then
      head[#head + 1] = row{ grow = 1, min_h = 0, w = "full", gap = 12, align = "stretch", surface, panel }
      head.h = "full"
      return column(head)
    end
    local tabs = row{ gap = 4, w = "full",
      button{ "Canvas", key = "canvas-tab-canvas", on = "tab", arg = "canvas", dense = true, variant = ui.tab == "canvas" and "neutral" or "ghost" },
      button{ "Remarks (" .. tostring(#(ui.draft or {})) .. ")", key = "canvas-tab-remarks", on = "tab", arg = "remarks", dense = true, variant = ui.tab == "remarks" and "neutral" or "ghost" } }
    head[#head + 1] = tabs
    head[#head + 1] = column{ grow = 1, min_h = 0, w = "full", ui.tab == "remarks" and panel or surface }
    head.h = "full"
    return column(head)
  end,
  actions = {
    sandbox = function(_, _, v) return intent("canvas_sandbox", { name = v }) end,
    pick = function(_, a, v)
      local id = v or a
      -- A removed sandbox's canvases (the scope picker lists only the
      -- sandboxes that exist): offered in the canvas menu.
      if type(id) == "string" and string.sub(id, 1, 3) == "sb:" then return intent("canvas_sandbox", { name = string.sub(id, 4) }) end
      return intent("canvas_pick", { id = id })
    end,
    rename_open = function() return intent("canvas_rename", { open = true }) end,
    rename_close = function() return intent("canvas_rename", { open = false }) end,
    rename = function(_, _, v) return intent("canvas_rename", { title = v or "" }) end,
    delete = function(_, _, v)
      if v == "this" then return intent("canvas_delete", {}) end
      return intent("canvas_delete", { older = v })
    end,
    tool = function(_, t) return intent("canvas_tool", { tool = t }) end,
    asset = function() return intent("canvas_asset", {}) end,
    zoom = function(_, c) return intent("canvas_zoom", { cmd = c }) end,
    select = function(_, k) return intent("canvas_select", { target = k }) end,
    text = function(_, k, v) return intent("canvas_text", { target = k, text = v or "" }) end,
    remove = function(_, k) return intent("canvas_remove", { target = k }) end,
    session = function(_, _, v) return intent("canvas_session", { key = v }) end,
    send = function() return intent("canvas_send", {}) end,
    ask = function() return intent("canvas_ask", {}) end,
    ask_text = function(_, _, v) return intent("canvas_ask_text", { text = v or "" }) end,
    ask_cancel = function() return intent("canvas_ask_cancel", {}) end,
    tab = function(_, t) return intent("canvas_tab", { tab = t }) end,
    ground = function(_, _, v) return intent("canvas_ground", { ground = v or "white" }) end,
    window = function() return intent("canvas_window", { to = "window" }) end,
    diagram = function(_, op) return intent("canvas_diagram", { op = op }) end,
  },
}
