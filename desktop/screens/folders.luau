-- A sandbox's folders (the web UI's folders.js dialog): what it mounts, and
-- a host folder added to it (sbx mount, sbx 0.54) or removed (sbx umount).
-- data.app.modal.arg is the sandbox; data.folders is the daemon's last
-- answer: { sandbox, loading, busy, folders, running, local, cannot_add,
-- error, picked = { seq, path }, done }. Adding and removing run only from
-- the person's own press here: the core refuses them from anywhere else.

-- The create dialog's words for the two modes, the web UI's too.
local RO_WORDS = "The agent can only read it"
local RW_WORDS = "The agent may change it"
local ORIGIN = { workspace = "workspace", created = "at creation", added = "added" }

local current = nil
local listed = {}

local function switch(key, a, b, on_a, act, arg_a, arg_b, help_a, help_b)
  return row{ gap = 2,
    button{ a, key = key .. "-a", variant = on_a and "primary" or "ghost", on = act, arg = arg_a, help = help_a },
    button{ b, key = key .. "-b", variant = on_a and "ghost" or "primary", on = act, arg = arg_b, help = help_b },
  }
end

local function folder_row(i, f)
  local added = f.origin == "added"
  return row{ w = "full", gap = 8, px = 12, py = 4, radius = "sm", fill = "surface-alt", hover = "hover-subtle",
    text{ f.path, mono = true, size = "caption", truncate = true, grow = 1, help = f.line or f.path },
    f.target and text{ "at " .. f.target, mono = true, size = "caption", color = "text-muted", truncate = true, help = "Its path inside the sandbox" } or false,
    badge{ ORIGIN[f.origin] or tostring(f.origin), tone = added and "blue" or "neutral" },
    badge{ f.readonly and "RO" or "RW", tone = f.readonly and "green" or "amber", help = f.readonly and RO_WORDS or RW_WORDS },
    added and button{ "Remove", variant = "ghost", compact = true, on = "remove", arg = i, key = "folders-rm-" .. i,
      help = "Unmount it: the agent loses it, the folder stays on the host" } or false,
  }
end

return {
  init = function() return { for_ = nil, path = "", target = "", ro = true, picked = 0, done = 0 } end,

  render = function(state, data)
    local name = (data.app.modal or {}).arg
    current = name
    local e = data.folders or {}
    if e.sandbox ~= name then e = { loading = true } end
    local picked = (e.picked or {}).seq or 0
    if state.for_ ~= name then
      state.for_ = name
      state.path, state.target, state.ro = "", "", true
      state.picked, state.done = picked, e.done or 0
    end
    if picked ~= state.picked then
      state.picked = picked
      state.path = e.picked.path or state.path
    end
    if (e.done or 0) ~= state.done then
      state.done = e.done or 0
      state.path, state.target = "", ""
    end
    listed = e.folders or {}
    local rows = { w = "full", gap = 4 }
    for i, f in ipairs(listed) do rows[#rows + 1] = folder_row(i, f) end
    local can = not e.loading and e.cannot_add == nil and e.folders ~= nil
    -- The dialogs' one rhythm: the head, the list, then the form to add one
    -- (each field under its label), the foot with one primary.
    return column{ gap = 16, w = "full", h = "full",
      row{ w = "full", gap = 8,
        icon{ "folder", size = 14, color = "text-muted" },
        text{ "Folders of " .. tostring(name), size = "heading", weight = "semibold", color = "text-bright", truncate = true, grow = 1 },
        button{ icon = "close", variant = "ghost", on = "close", key = "folders-close", help = "Close" },
      },
      column{ gap = 8, w = "full",
        e.loading and text{ "Reading its folders…", color = "text-muted" } or column(rows),
        text{ "Folders mounted outside sbxw, with sbx mount by hand, are not listed.", size = "caption", color = "text-muted", wrap = true },
      },
      column{ gap = 8, w = "full",
        text{ "Add a folder", size = "title", weight = "semibold", color = "text-bright" },
        e.cannot_add and text{ e.cannot_add, color = "amber", wrap = true } or false,
        row{ gap = 8, w = "full",
          column{ grow = 1, min_w = 0,
            input{ id = "folders-path", value = state.path, placeholder = "Folder on the host, /data", on = "path", on_submit = "add", disabled = not can, large = true } },
          e["local"] and button{ "Choose…", icon = "folder", on = "pick", key = "folders-pick", disabled = not can, help = "This machine's folder picker", large = true } or false,
        },
        row{ gap = 8, w = "full",
          column{ grow = 1, min_w = 0,
            input{ id = "folders-target", value = state.target, placeholder = "Path inside the sandbox (optional: the same path)", on = "target", on_submit = "add", disabled = not can, large = true } },
          switch("folders-mode", "RW", "RO", not state.ro, "mode", "rw", "ro", RW_WORDS, RO_WORDS),
        },
        text{ state.ro and RO_WORDS or RW_WORDS, size = "caption", color = state.ro and "text-muted" or "amber", wrap = true },
      },
      e.error and row{ gap = 8, w = "full", pad = 12, radius = "card", fill = "red-tint", border = "red",
        icon{ "warning", size = 12, color = "red" },
        text{ e.error, color = "text-bright", wrap = true, grow = 1 },
      } or false,
      row{ gap = 8, w = "full",
        spacer{},
        button{ "Close", on = "close", key = "folders-done", large = true },
        button{ "Add folder", icon = "check", variant = "primary", on = "add", key = "folders-add", busy = e.busy == true,
          disabled = not can or state.path == "", large = true },
      },
    }
  end,

  actions = {
    close = function() return intent("close_modal") end,
    path = function(state, _, t) state.path = t or "" end,
    target = function(state, _, t) state.target = t or "" end,
    mode = function(state, m) state.ro = m ~= "rw" end,
    pick = function() return intent("folders_pick", { sandbox = current }) end,
    add = function(state)
      if state.path == "" then return nil end
      local args = { sandbox = current, path = state.path, readonly = state.ro }
      if state.target ~= "" then args.target = state.target end
      return intent("folders_add", args)
    end,
    remove = function(_, i)
      local f = listed[i]
      if not f then return nil end
      local args = { sandbox = current, path = f.path }
      if f.target then args.target = f.target end
      return intent("folders_remove", args)
    end,
  },
}
