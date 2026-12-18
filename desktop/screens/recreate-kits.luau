-- Recreate with kits: a sandbox whose row lists `kits_pending` (kits its
-- configuration names that sbx can no longer add to a sandbox that exists).
-- data.recreate_kits, set by the core when it opens this dialog: `sandbox`,
-- `kits`, `about` and `lost` (the core's sentences), `can_save` (false for
-- an agent sbx cannot save as a template). The button only raises
-- `sandbox_recreate_kits`: the core's own dialog asks before anything runs.
-- Every name here is the daemon's: text.

local current = nil
local can_save = false

local function default_tag(name)
  return name .. "-before-kits"
end

return {
  init = function() return { save = true, tag = nil, for_ = nil } end,
  render = function(state, data)
    local rk = data.recreate_kits or {}
    local name = (data.app.modal or {}).arg
    current = name
    if rk.sandbox ~= name or type(rk.kits) ~= "table" then
      return column{ gap = 16, text{ "Nothing to recreate " .. tostring(name) .. " for.", size = "read", color = "text-muted" },
        button{ "Close", on = "close", key = "rk-close", large = true } }
    end
    can_save = rk.can_save == true
    local tag = (state.for_ == name and state.tag) or default_tag(name)
    local kits = { gap = 4, w = "full" }
    for _, k in ipairs(rk.kits) do
      table.insert(kits, row{ gap = 8, w = "full", px = 12, py = 4, radius = "sm", fill = "surface-alt",
        icon{ "box", size = 12, color = "text-muted" },
        text{ tostring(k), mono = true, color = "text-bright", truncate = true } })
    end
    return column{ gap = 16, w = "full", h = "full",
      row{ w = "full", gap = 8,
        icon{ "reload", size = 14, color = "text-muted" },
        text{ "Recreate " .. name .. " with kits", size = "heading", weight = "semibold", color = "text-bright", truncate = true },
        spacer{},
        button{ icon = "close", variant = "ghost", on = "close", key = "rk-close", help = "Close" },
      },
      scroll{ gap = 16,
        column{ gap = 8, w = "full", key = "rk-kits",
          text{ tostring(rk.about or ""), size = "read", color = "text-muted", wrap = true },
          column(kits),
        },
        column{ gap = 8, w = "full", pad = 16, radius = "card", fill = "surface-alt", key = "rk-lost",
          text{ "What is lost", size = "title", weight = "semibold", color = "text-bright" },
          text{ tostring(rk.lost or ""), size = "read", color = "text", wrap = true },
        },
        can_save and column{ gap = 8, w = "full", key = "rk-save",
          checkbox{ "Save a template first", value = state.save, on = "save", key = "rk-save-box" },
          state.save and column{ w = "full", input{ id = "rk-tag", value = tag, placeholder = "tag, e.g. " .. default_tag(name), on = "tag", large = true } } or false,
          text{ state.save and "The sandbox is saved as this template before it is removed; its secrets are taken out first. It can take minutes."
            or "Nothing of the sandbox is kept beyond its workspace and the folders it mounts.", size = "caption", color = "text-muted", wrap = true },
        } or false,
      },
      row{ gap = 8, w = "full",
        spacer{},
        button{ "Cancel", on = "close", key = "rk-cancel", large = true },
        button{ "Recreate…", icon = "reload", variant = "danger", on = "confirm", key = "rk-confirm", large = true, help = "Asks once more before anything is removed" },
      },
    }
  end,
  actions = {
    close = function() return intent("close_modal") end,
    save = function(state, _, v) state.save = v and true or false end,
    tag = function(state, _, t) state.tag = t or ""; state.for_ = current end,
    confirm = function(state)
      if current == nil then return nil end
      if can_save and state.save then
        local tag = (state.for_ == current and state.tag) or default_tag(current)
        return intent("sandbox_recreate_kits", { sandbox = current, snapshot = tag })
      end
      return intent("sandbox_recreate_kits", { sandbox = current })
    end,
  },
}
