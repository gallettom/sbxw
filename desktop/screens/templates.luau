-- Templates (the web UI's templates.js): what `sbx template ls` holds, disk
-- usage (`sbx df`), and saving a sandbox as a template. data.app.modal.arg:
-- the sandbox to preselect. Removing is confirmed in the core's own dialog.
-- Volumes (data.volumes, `sbx volume ls`): per sandbox name, its declared
-- paths and its volumes; Remove only for a name whose sandbox is gone, and
-- the core's dialog names every volume. Every name is the daemon's: text.

-- The sandbox the form shows (render knows the list; actions do not get data).
local chosen_now = nil

local function note(t, color)
  return text{ t, color = color or "text-muted", wrap = true }
end

local function list(data)
  local t = data.templates or {}
  local err = (data.app.errors or {}).templates
  local out = { gap = 4, w = "full" }
  if err or t.ok == false then
    table.insert(out, note("Could not list templates: " .. tostring(t.error or err), "red"))
    return column(out)
  end
  if t.templates == nil then
    table.insert(out, note("Loading…"))
    return column(out)
  end
  if #t.templates == 0 then
    table.insert(out, note("No template saved yet."))
  end
  for _, tp in ipairs(t.templates) do
    local meta = {}
    if tp.size and tp.size ~= "" then table.insert(meta, tp.size) end
    if tp.created and tp.created ~= "" then table.insert(meta, tp.created) end
    table.insert(out, row{ gap = 8, w = "full", px = 12, py = 4, radius = "sm", fill = "surface-alt", hover = "hover-subtle", key = "tpl-" .. tp.tag,
      text{ tp.tag, mono = true, color = "text-bright", truncate = true },
      tp.configured and badge{ "in use", tone = "green", help = "sbxw.toml's template: new sandboxes start from it" } or false,
      tp.auto and badge{ "automatic", tone = "blue", help = "Kept by sbxw for template = \"auto\"" } or false,
      text{ table.concat(meta, " · "), size = "caption", color = "text-muted", truncate = true, grow = 1 },
      button{ "Remove", icon = "trash", variant = "ghost", on = "remove", arg = tp.tag, key = "tpl-rm-" .. tp.tag, help = "Remove this template" },
    })
  end
  return column(out)
end

-- The Volumes section, or false when there is nothing to say: no answer yet,
-- an sbx with volumes and none listed.
local function volumes(data)
  local v = data.volumes
  if type(v) ~= "table" then return false end
  local out = { gap = 8, w = "full", key = "vol-section",
    text{ "Volumes", size = "title", weight = "semibold", color = "text-bright" },
  }
  if v.ok == false then
    table.insert(out, text{ "Could not list volumes: " .. tostring(v.error or "the daemon gave no reason"), key = "vol-failed", size = "read", color = "text-muted", wrap = true })
    return column(out)
  end
  if v.supported == false then
    table.insert(out, text{ tostring(v.why or "This sbx has no volume commands."), key = "vol-unsupported", size = "read", color = "text-muted", wrap = true })
    return column(out)
  end
  local list = v.sandboxes or {}
  if #list == 0 then return false end
  table.insert(out, note("A kit's volumes belong to a sandbox name and outlive the sandbox: a sandbox created again under that name gets them back. They are never removed automatically."))
  for _, e in ipairs(list) do
    local sb = tostring(e.sandbox or "")
    local gone = e.exists == false
    local card = { gap = 4, w = "full", pad = 12, radius = "card", fill = "surface-alt", key = "vol-" .. sb,
      row{ gap = 8, w = "full",
        text{ sb, mono = true, color = "text-bright", truncate = true },
        gone and badge{ "sandbox removed", tone = "amber", help = "No sandbox has this name any more: its volumes only take room" }
          or badge{ "in use", tone = "green", help = "A sandbox of this name exists and holds these volumes" },
        spacer{},
        (gone and #(e.volumes or {}) > 0) and button{ "Remove…", icon = "trash", variant = "ghost", on = "volume_rm", arg = sb, key = "vol-rm-" .. sb, help = "Remove every volume of this name: the data cannot be recovered" } or false,
      },
    }
    for _, p in ipairs(e.declared or {}) do
      table.insert(card, text{ "Declared: " .. tostring(p), size = "caption", color = "text-muted", mono = true, wrap = true })
    end
    for _, n in ipairs(e.volumes or {}) do
      table.insert(card, text{ tostring(n), size = "caption", color = "text", mono = true, wrap = true })
    end
    -- sbx's own words when listing this one name failed.
    if e.error then
      table.insert(card, text{ "Could not list its volumes: " .. tostring(e.error), key = "vol-error-" .. sb, size = "caption", color = "text-muted", wrap = true })
    end
    if not gone then
      table.insert(card, text{ "To remove these, remove the sandbox first.", key = "vol-keep-" .. sb, size = "caption", color = "text-muted", wrap = true })
    end
    table.insert(out, column(card))
  end
  return column(out)
end

return {
  init = function() return { sandbox = nil, tag = "", verbose = false } end,

  render = function(state, data)
    local arg = (data.app.modal or {}).arg
    local items = {}
    for _, sb in ipairs(data.sandboxes or {}) do table.insert(items, { id = sb.name, label = sb.name }) end
    local chosen = state.sandbox or arg or (items[1] and items[1].id)
    chosen_now = chosen
    local saving = data.templates_saving
    local du = data.disk_usage or {}
    local du_err = (data.app.errors or {}).disk_usage
    local du_text
    if du_err or du.ok == false then
      local e = tostring(du.error or du_err)
      du_text = (string.find(e, "unknown command") or string.find(e, "unknown flag")) and "Needs sbx 0.53 or newer." or ("Could not read disk usage: " .. e)
    else
      du_text = du.text or "Loading…"
    end
    -- The dialogs' one rhythm: the head, what it is for, its sections.
    return column{ gap = 16, w = "full", h = "full",
      row{ w = "full", gap = 8,
        icon{ "copy", size = 14, color = "text-muted" },
        text{ "Templates", size = "heading", weight = "semibold", color = "text-bright" },
        spacer{},
        button{ icon = "close", variant = "ghost", on = "close", key = "tpl-close", help = "Close" },
      },
      scroll{ gap = 16,
        text{ "A template is a saved sandbox: new sandboxes can start from it (sbxw.toml's `template`). Saving takes the sandbox's secrets out first and can take minutes.", size = "read", color = "text-muted", wrap = true },
        list(data),
        column{ gap = 12, w = "full", pad = 16, radius = "card", fill = "surface-alt",
          text{ "Save a sandbox as a template", size = "title", weight = "semibold", color = "text-bright" },
          row{ gap = 8, w = "full",
            select{ id = "tpl-sandbox", items = items, value = chosen, on = "pick", placeholder = "No sandbox", large = true },
            column{ grow = 1, min_w = 0, input{ id = "tpl-tag", value = state.tag, placeholder = "tag, e.g. web-base", on = "tag", on_submit = "save", large = true } },
            button{ saving and "Saving…" or "Save", icon = "check", variant = "primary", on = "save", busy = saving ~= nil, disabled = saving == nil and chosen == nil, key = "tpl-save", large = true },
          },
          saving and note("Saving " .. saving.sandbox .. " as " .. saving.tag .. ": this can take minutes.") or false,
        },
        column{ gap = 8, w = "full",
          row{ gap = 8, w = "full",
            text{ "Disk usage", size = "title", weight = "semibold", color = "text-bright" },
            spacer{},
            checkbox{ "Every item", value = state.verbose, on = "verbose", key = "tpl-verbose" },
            button{ icon = "reload", variant = "ghost", on = "df", key = "tpl-df", help = "Read again" },
          },
          column{ w = "full", pad = 12, radius = "card", fill = "bg",
            text{ du_text, mono = true, size = "caption", color = "text", wrap = true },
          },
        },
        volumes(data),
      },
    }
  end,

  actions = {
    close = function() return intent("close_modal") end,
    pick = function(state, _, id) state.sandbox = id end,
    tag = function(state, _, t) state.tag = t or "" end,
    save = function(state, _, _)
      local tag = state.tag
      local sb = state.sandbox or chosen_now
      if sb == nil then return nil end
      state.tag = ""
      return intent("template_save", { sandbox = sb, tag = tag })
    end,
    remove = function(_, tag) return intent("template_rm", { tag = tag }) end,
    -- Only the name: the core reads the volumes from the daemon's list.
    volume_rm = function(_, sb) return intent("volume_rm", { sandbox = sb }) end,
    verbose = function(state, _, v)
      state.verbose = v and true or false
      return intent("disk_usage", { verbose = state.verbose })
    end,
    df = function(state) return intent("disk_usage", { verbose = state.verbose }) end,
  },
}
