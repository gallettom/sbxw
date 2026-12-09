-- A picture opened large, shared by two features: a picture the person
-- sent (feat/monitor/pics.rs, the `monitor-picture` dialog) and a picture
-- of a ticket (feat/kanban, the `kanban-picture` dialog). Each declares
-- this file with one line put before it, `local FEAT = "monitor"` or
-- `local FEAT = "kanban"` (their `PICTURE_SRC`): the dialog reads only
-- that feature's view, and its Close names only that feature's intent.
-- Any other FEAT draws one line and no control.
--
-- The picture fitted to the window with a margin, never larger than its
-- own pixels; under it its file's name (cut, made safe by the Rust) and its
-- size in pixels, and Close. Escape closes it too (the core's). While the
-- large copy loads, the small preview and one line; a failure, its muted
-- line. Nothing else: no download, no copy, no other app.

local VIEWS = {
  monitor = { ui = "monitor_picture", key = "monitor-picture", on = "close_monitor" },
  kanban = { ui = "kanban_picture", key = "kanban-picture", on = "close_kanban" },
}
local F = VIEWS[FEAT]

-- The dialog's card (shell/features.rs `modal_view`): 1080 wide at most,
-- 16 of side margin, its top 76 down and 24 above the window's foot, 720
-- tall at most, 16 of padding. Below the picture: the dialogs' 16 pt gap
-- and the foot (a large control, 32 tall).
local CARD_W, PAD, FOOT = 1080, 16, 16 + 32 + 8

local function bounds(win)
  local w = math.min(CARD_W, (win.w or 800) - 32) - 2 * PAD
  local card_h = math.max(160, math.min(720, (win.h or 600) - 76 - 24))
  local h = card_h - 2 * PAD - FOOT
  return math.max(40, w), math.max(40, h)
end

local function note(t)
  return text{ t, size = "read", color = "text-muted", wrap = true }
end

return {
  render = function(_, data)
    if not F then return column{ key = "picture", note("This picture cannot be shown") } end
    local p = data[F.ui] or {}
    local mw, mh = bounds((data.app or {}).window or {})
    local body
    if p.state == "ready" and p.key then
      body = image{ key = p.key, max_w = mw, max_h = mh }
    elseif p.state == "note" then
      body = note(p.note or "Picture cannot be previewed")
    else
      local small = p.small or {}
      body = column{ gap = 8, align = "center",
        small.key and image{ key = small.key, max_w = mw, max_h = math.max(40, mh - 28) } or false,
        note("Loading the full picture…") }
    end
    local size = (p.w and p.h) and (p.w .. " × " .. p.h .. " px") or ""
    -- The dialogs' one rhythm: the picture, then the foot (its name, its
    -- size in caption with tabular figures, Close).
    return column{ gap = 16, w = "full", key = F.key,
      row{ w = "full", justify = "center", key = F.key .. "-frame", body },
      row{ gap = 8, w = "full", key = F.key .. "-foot",
        text{ p.name or "", truncate = true, grow = 1, color = "text-bright", key = F.key .. "-name", help = p.name },
        size ~= "" and text{ size, size = "caption", color = "text-muted", tabular = true, key = F.key .. "-size" } or false,
        button{ "Close", on = F.on, key = F.key .. "-close", help = "Close the picture (Escape)", large = true } } }
  end,
  actions = {
    close_monitor = function() return intent("monitor_picture_close", {}) end,
    close_kanban = function() return intent("kanban_picture_close", {}) end,
  },
}
