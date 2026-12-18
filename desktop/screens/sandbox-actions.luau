-- A sandbox's actions (the web UI's row buttons and its remove and
-- duplicate dialogs), as a dialog: data.app.modal.arg is the sandbox.
-- Remove and recreate are confirmed again in the core's own dialog.

local function suggest(name)
  local base, n = string.match(name, "^(.*)%-copy%-(%d+)$")
  if base then return base .. "-copy-" .. (tonumber(n) + 1) end
  if string.match(name, "%-copy$") then return name .. "-2" end
  return name .. "-copy"
end

local current = nil

return {
  init = function() return { dup = nil, for_ = nil } end,
  render = function(state, data)
    local name = (data.app.modal or {}).arg
    current = name
    local sb
    for _, s in ipairs(data.sandboxes or {}) do if s.name == name then sb = s end end
    if not sb then
      return column{ gap = 16, text{ "No sandbox named " .. tostring(name) .. ".", size = "read", color = "text-muted" },
        button{ "Close", on = "close", key = "sa-close", large = true } }
    end
    local dup = (state.for_ == name and state.dup) or suggest(name)
    local running = sb.status == "running"
    -- The dialogs' one rhythm: the head (name, state, close), what it is,
    -- the Duplicate card (its field under its title), the panels it opens
    -- (8 pt between their rows), then Remove at the foot, 16 pt apart.
    return column{ gap = 16, w = "full", h = "full",
      row{ w = "full", gap = 8,
        text{ name, size = "heading", weight = "semibold", color = "text-bright", truncate = true },
        badge{ sb.status, tone = running and "green" or "neutral" },
        spacer{},
        button{ icon = "close", variant = "ghost", on = "close", key = "sa-close", help = "Close" },
      },
      text{ (sb.workspace and ("Workspace: " .. sb.workspace)) or (sb.chat and "A chat sandbox" or "No workspace folder"), size = "read", color = "text-muted", wrap = true },
      column{ gap = 8, w = "full", pad = 16, radius = "card", fill = "surface-alt",
        text{ "Duplicate", size = "title", weight = "semibold", color = "text-bright" },
        text{ "A new sandbox on the same workspace.", size = "caption", color = "text-muted" },
        row{ gap = 8, w = "full",
          column{ grow = 1, min_w = 0, input{ id = "sa-dup-name", value = dup, placeholder = "new-name", on = "dup", on_submit = "duplicate", large = true } },
          button{ "Duplicate", icon = "copy", on = "duplicate", key = "sa-duplicate", large = true },
        },
      },
      column{ gap = 8, w = "full",
        row{ gap = 8, w = "full",
          button{ "Network", icon = "ports", on = "network", disabled = not running, key = "sa-network", large = true },
          button{ "Close its terminals", icon = "terminal", on = "detach", key = "sa-detach", large = true },
        },
        row{ gap = 8, w = "full",
          button{ "MCP servers", icon = "plug", on = "mcp", key = "sa-mcp", help = "The MCP servers panel, on " .. name .. ": load or unload a server", large = true },
          button{ "Skills", icon = "book", on = "skills", key = "sa-skills", help = "The Skills panel, on " .. name .. ": keep a skill it wrote", large = true },
          button{ "Kits", icon = "box", on = "kits", key = "sa-kits", help = "The Kits panel, on the sbxw.toml " .. name .. " uses", large = true },
        },
        row{ gap = 8, w = "full",
          button{ "Save as a template…", icon = "copy", on = "template", key = "sa-template", large = true },
          (sb.workspace and sb.workspace ~= "") and button{ "Environment file…", icon = "file", on = "envfile", key = "sa-envfile", large = true } or false,
          (sb.workspace and sb.workspace ~= "") and button{ "Folders…", icon = "folder", on = "folders", key = "sa-folders",
            help = "The host folders " .. name .. " mounts: add one, read-only or read-write", large = true } or false,
        },
      },
      row{ gap = 8, w = "full",
        sb.old_sbx and button{ "Recreate…", icon = "reload", on = "recreate", key = "sa-recreate", large = true } or false,
        (type(sb.kits_pending) == "table" and #sb.kits_pending > 0 and not sb.chat and not sb.unusable) and button{ "Recreate with kits…", icon = "reload", on = "recreate_kits", key = "sa-recreate-kits", large = true,
          help = "Kits its configuration names that are not in it yet: recreating it adds them" } or false,
        spacer{},
        button{ "Remove…", icon = "trash", variant = "danger", on = "remove", key = "sa-remove", large = true },
      },
    }
  end,
  actions = {
    close = function() return intent("close_modal") end,
    dup = function(state, _, t) state.dup = t; state.for_ = current end,
    duplicate = function(state)
      local n = (state.for_ == current and state.dup) or suggest(current)
      return intent("sandbox_duplicate", { sandbox = current, new_name = n })
    end,
    network = function() return { intent("close_modal"), intent("network_show", { sandbox = current }) } end,
    mcp = function() return { intent("close_modal"), intent("mcp_show", { sandbox = current }) } end,
    skills = function() return { intent("close_modal"), intent("skills_show", { sandbox = current }) } end,
    kits = function() return { intent("close_modal"), intent("kits_show", { sandbox = current }) } end,
    detach = function() return intent("sandbox_detach", { sandbox = current }) end,
    template = function() return intent("templates_show", { sandbox = current }) end,
    envfile = function() return intent("envfile_show", { sandbox = current }) end,
    folders = function() return intent("folders_show", { sandbox = current }) end,
    recreate = function() return intent("sandbox_recreate", { sandbox = current }) end,
    recreate_kits = function() return intent("sandbox_recreate_kits_show", { sandbox = current }) end,
    remove = function() return intent("sandbox_remove", { sandbox = current }) end,
  },
}
