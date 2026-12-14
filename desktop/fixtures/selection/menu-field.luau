-- A fixture screen for the selection menu and marks (screen.rs, "Selection
-- menu and marks"; docs/screens.md): a selection_group box with a menu, the
-- marks its actions keep, and a line saying what the last press handed over.
-- `data.first` replaces the first text (a text that changed under a mark).
-- This one has a field under the box, which a modal gives the keyboard as
-- it opens (shell/features.rs, the selection menu's test).
return {
  init = function() return { got = "", marks = {} } end,
  render = function(state, data)
    return column{ gap = 8, w = 500,
      column{ key = "doc", selection_group = true, gap = 8,
        selection_menu = { on = "remark", items = {
          { id = "comment", label = "Comment", icon = "chat" },
          { id = "remove", label = "Remove", tone = "red" },
        } },
        marks = state.marks,
        text{ data.first or "alpha beta gamma", key = "t1", wrap = true },
        text{ "delta epsilon zeta", key = "t2", wrap = true },
        markdown{ "Para **one** here\n\nPara two here", key = "md" },
      },
      text{ "outside the box", key = "out" },
      input{ id = "field", value = "", placeholder = "A field", on = "typed" },
      text{ state.got, key = "got", selectable = false },
    }
  end,
  actions = {
    typed = function() end,
    remark = function(state, item, value)
      local parts = {}
      for _, t in ipairs(value.texts) do
        parts[#parts + 1] = (t.key or "-") .. ":" .. t.from .. "-" .. t.to .. "=" .. t.quote
        if t.key then
          state.marks[#state.marks + 1] = { key = t.key, from = t.from, to = t.to, quote = t.quote, tone = "amber" }
        end
      end
      state.got = item .. " " .. table.concat(parts, "|")
    end,
  },
}
