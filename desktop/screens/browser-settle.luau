-- The question asked when a sandbox's browser closed (the web UI's
-- browser-settle dialog): the hosts allowed from the Browser panel, for that
-- sandbox only, are kept or removed. `data.browser_settle` = { sandbox, hosts }.
-- "Keep them" comes first: the answer that removes nothing.
-- On the dialogs' one rhythm: the head at the heading size, the question at
-- the reading size, the hosts on a quiet card, the foot with one primary;
-- the dialog's frame gives the inset (no padding of its own).

return {
  render = function(_, data)
    local q = data.browser_settle or {}
    -- The hosts on one quiet card, one per line (no list frame inside it).
    local hosts = { gap = 4, w = "full", px = 12, py = 8, radius = "card", fill = "surface-alt", key = "browser-settle-hosts" }
    for _, h in ipairs(q.hosts or {}) do
      table.insert(hosts, text{ h, mono = true, color = "text-bright", truncate = true, help = h })
    end
    return column{ gap = 16, w = "full",
      text{ "The browser of " .. (q.sandbox or "?") .. " closed", size = "heading", weight = "semibold", color = "text-bright", wrap = true },
      text{ "These hosts were allowed from the browser, for this sandbox only. Keep them, or remove their network rules?", size = "read", color = "text-muted", wrap = true },
      #hosts > 0 and column(hosts) or false,
      row{ gap = 8, w = "full", justify = "end",
        button{ "Remove them", on = "settle", arg = false, variant = "danger", key = "browser-settle-remove", large = true },
        button{ "Keep them", on = "settle", arg = true, variant = "primary", key = "browser-settle-keep", large = true },
      },
      text{ "Escape leaves the question for the next close: the hosts stay allowed meanwhile.", size = "caption", color = "text-muted", wrap = true },
    }
  end,
  actions = {
    settle = function(_, keep) return intent("browser_settle", { keep = keep }) end,
  },
}
