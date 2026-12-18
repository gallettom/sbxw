-- Setup (Settings in the rail): what sbxw holds for every sandbox, as tabs
-- of one dialog (assets/js/setup.js): Secrets, Hosts, Voice. MCP servers,
-- Kits and Skills have their own panels (mcp.luau, kits.luau, skills.luau)
-- and rail entries. The core reads the daemon and hands its answers; this
-- screen only shows them and asks for things with intents.
--
-- Secrets: this screen never sees a value. It shows names and whether a
-- value is set; "Set" asks the core, which draws its own dialog with a
-- secret field, sends the value once and forgets it. Everything that
-- changes what sandboxes get (a secret, a remote host, the voice models) is
-- confirmed in the core's dialog, not here.

local TABS = {
  { id = "secrets", label = "Secrets and sign-in" },
  { id = "hosts", label = "Remote hosts" },
  { id = "voice", label = "Voice" },
}

-- The daemon's answers (one key per route) as the tabs read them. Why a
-- key's last read failed is in `data.app.errors[key]` (the key keeps its
-- last good value); an answer `{ ok = false, error = ... }` says it too.
local function failed(v)
  if type(v) == "table" and v.ok == false then return v.error or "the daemon refused" end
  return nil
end

local function view(data)
  local d = { sandboxes = data.sandboxes or {}, errors = {} }
  local app_errors = (data.app and data.app.errors) or {}
  local function err(key) return app_errors[key] or failed(data[key]) end
  local sec = data.secrets
  local services, custom = {}, {}
  if type(sec) == "table" then
    for _, x in ipairs(sec.secrets or {}) do
      if x.kind == "service" then services[#services + 1] = x else custom[#custom + 1] = x end
    end
  end
  local gh = data.github_token
  local unreadable = (type(sec) == "table" and tonumber(sec.unreadable)) or 0
  -- Each agent's sign-in as sbx holds it (`sign_ins`); none from an older
  -- daemon. Only an entry that is a table with words is drawn.
  local sign_ins = {}
  if type(sec) == "table" and type(sec.sign_ins) == "table" then
    for _, x in ipairs(sec.sign_ins) do
      if type(x) == "table" and type(x.label) == "string" and x.label ~= "" then sign_ins[#sign_ins + 1] = x end
    end
  end
  -- sbx's default auth headers for a custom secret (`default_headers`):
  -- names as text; none from an older daemon.
  local default_headers = {}
  if type(sec) == "table" and type(sec.default_headers) == "table" then
    for _, h in ipairs(sec.default_headers) do
      if type(h) == "string" and h ~= "" then default_headers[#default_headers + 1] = h end
    end
  end
  d.secrets = { github = (type(gh) == "table" and gh.ok ~= false) and gh or nil, services = services, custom = custom, unreadable = unreadable, sign_ins = sign_ins, default_headers = default_headers }
  -- What the headers route answered last (`note`: sbx's words, when any).
  local hr = data.secret_headers_run
  d.secrets.headers_note = (type(hr) == "table" and type(hr.note) == "string" and hr.note ~= "") and hr.note or nil

  -- Credentials over plain HTTP (GET /api/settings/plaintext-http): only an
  -- answer that says `supported` is read; anything else is "could not read".
  local ph = data.plaintext_http
  if type(ph) == "table" and ph.ok ~= false and not app_errors.plaintext_http and type(ph.supported) == "boolean" then
    d.plain_http = ph
  else
    d.plain_http_error = app_errors.plaintext_http or failed(ph) or ""
  end
  local pr = data.plaintext_http_run
  d.plain_http_note = (type(pr) == "table" and type(pr.note) == "string" and pr.note ~= "") and pr.note or nil
  d.errors.secrets = err("secrets") or err("github_token") or err("accounts")
  local acc = data.accounts
  d.accounts = (type(acc) == "table" and acc.ok ~= false) and acc or nil

  -- SSH access to sandboxes (feat/ssh.rs): absent when the daemon has no
  -- GET /api/ssh (an older sbxw) or its answer is a failure.
  local ssh = data.ssh
  d.ssh = (type(ssh) == "table" and ssh.ok ~= false and not app_errors.ssh) and ssh or nil
  d.ssh_run = data.ssh_run or {}

  local rh = data.remote_hosts or {}
  d.hosts = { hosts = rh.hosts or {}, provision = data.provision }
  d.errors.hosts = err("remote_hosts")

  local v = data.voice
  if failed(v) or (v == nil and app_errors.voice) then
    d.voice = { unavailable = "This daemon has no voice: " .. (failed(v) or app_errors.voice) }
  elseif v == nil then
    d.voice = nil
  else
    d.voice = v
    local files = false
    for _, m in ipairs(v.models or {}) do
      local st = (m.installed or {}).state
      if st == "ready" or st == "partial" then files = true end
    end
    d.voice.has_files = files
    d.voice.key = v.push_to_talk_key
  end
  return d
end

local function trim(v) return (string.gsub(v or "", "^%s*(.-)%s*$", "%1")) end

-- A short window (under `theme.layout.short_h`): the cards go compact, so
-- the first account row stays above the fold: their sentences at the body
-- size, 12 pt in, 8 between their parts, 12 between the cards. Set by render.
local SHORT = false

-- A card's sentences, at the reading size (the body size when short).
local function note(t, color)
  return text{ t, wrap = true, size = SHORT and "body" or "read", color = color or "text-muted" }
end

-- A card's title (the dialogs' one rhythm: a section title over its
-- fields), and the card: a quiet ground on the dialog's, no outline.
local function title(t, extra)
  return row{ w = "full", gap = 8,
    text{ t, size = "title", weight = "semibold", color = "text-bright" },
    extra or false,
  }
end

local function card(children)
  children.w = "full"
  children.gap = children.gap or (SHORT and 8 or 12)
  children.pad = SHORT and 12 or 16
  children.radius = "card"
  children.fill = "surface-alt"
  return column(children)
end

local function pill(on, yes, no)
  return badge{ on and yes or no, tone = on and "green" or "neutral" }
end

-- A field: its label in one column at the left (every field of a form
-- starts at one x), the control beside it.
local function field(label, child)
  return row{ w = "full", gap = 12,
    text{ label, color = "text-muted", w = 96, wrap = true },
    column{ grow = 1, child },
  }
end

local function mb(n) return tostring(math.floor((tonumber(n) or 0) / 1e6 + 0.5)) .. " MB" end
local function gb(m) return string.format("%.1f GB", (tonumber(m) or 0) / 1000) end
-- data.app of the render under way (set by render, read by the tabs).
local data_app = nil

-- ── Secrets ─────────────────────────────────────────────────────────────
-- Older than 0.54 by its version words ("0.53.2"), or nil when unknown.
local function before_054(v)
  local a, b = string.match(v or "", "^(%d+)%.(%d+)")
  if not a then return nil end
  a, b = tonumber(a), tonumber(b)
  return a == 0 and b < 54
end

-- ── Accounts (T-37) ─────────────────────────────────────────────────────
-- The model accounts in the person's order, the global claude.ai sign-in
-- first (sbx's own: no button). A secret is never typed here: the core's
-- dialog asks for it. Sandboxes do not use accounts yet. The form draws
-- each kind from the daemon's `kinds` (fields, notes, the secret's label,
-- the mark); each account and kind shows its platform's mark, its name
-- written beside it.

-- A mark's colour: the vendor colour where the theme has one (a mono mark
-- draws in it; a colour mark keeps its own colours, its `currentColor`
-- parts in this one).
local MARK_COLOR = { anthropic = "vendor-anthropic", openai = "vendor-openai" }
local function mark(id, key)
  if not id or id == "" then return false end
  return icon{ "mark-" .. id, size = 20, color = MARK_COLOR[id] or "text-bright", key = key }
end

local function account_where(a)
  local s = a.secret or {}
  local where
  if s.at == "sbx" then where = "sbx's sign-in, used by every sandbox"
  elseif s.at == "gcloud" then where = s.words or "No secret stored: the token will come from gcloud on this Mac."
  elseif s.at == "reference" then where = s.reference or "a reference"
  elseif a.present == true then where = "stored in Keychain"
  elseif a.present == false then where = "not found in the Keychain"
  else where = "in the Keychain (not checked)" end
  local parts = {}
  for _, k in ipairs({ "base_url", "project", "region" }) do
    if type(a[k]) == "string" and a[k] ~= "" then parts[#parts + 1] = a[k] end
  end
  parts[#parts + 1] = where
  return table.concat(parts, " · ")
end

-- The parameters' shapes, the daemon's (crates/core/src/accounts.rs), so a
-- refusal is said beside its field while typing; the shared table
-- (tests/js/account-cases.json) checks them here too.
local function split(t, sep)
  local out, i = {}, 1
  while true do
    local j = string.find(t, sep, i, true)
    if not j then out[#out + 1] = string.sub(t, i); return out end
    out[#out + 1] = string.sub(t, i, j - 1)
    i = j + 1
  end
end

local function base_url_ok(t)
  if #t > 200 then return false end
  local scheme, rest = string.match(t, "^(https?)://(.*)$")
  if not scheme then return false end
  local hp, path = string.match(rest, "^([^/]*)(.*)$")
  local host, port = string.match(hp, "^([^:]*):(.*)$")
  if not host then host = hp end
  local labels = split(host, ".")
  if #labels < 2 then return false end
  for _, l in ipairs(labels) do
    if #l == 0 or #l > 63 or not string.match(l, "^[a-z0-9%-]+$") or string.sub(l, 1, 1) == "-" or string.sub(l, -1) == "-" then return false end
  end
  if port and not (string.match(port, "^[1-9]%d?%d?%d?%d?$") and tonumber(port) <= 65535) then return false end
  if not string.match(path, "^[A-Za-z0-9%-%._~/]*$") then return false end
  return scheme == "https" or host == "host.docker.internal"
end

local function aws_region_ok(t)
  local w = split(t, "-")
  if #t > 32 or #w < 3 or not string.match(w[1], "^[a-z][a-z]$") or not string.match(w[#w], "^%d%d?$") then return false end
  for i = 2, #w - 1 do if not string.match(w[i], "^[a-z]+$") then return false end end
  return true
end

local function vertex_region_ok(t)
  return t == "global" or (#t <= 32 and string.match(t, "^[a-z][a-z]+%-[a-z]+%d%d?$") ~= nil)
end

local function project_ok(t)
  return #t >= 6 and #t <= 30 and string.match(t, "^[a-z][a-z0-9%-]*[a-z0-9]$") ~= nil
end

-- A field's refusal (the daemon's words), or nil when it fits or is empty.
local function param_error(kind, name, v)
  v = trim(v)
  if v == "" then return nil end
  if name == "base_url" then
    return not base_url_ok(v) and "A base URL is https://host[:port][/path] with a lower-case host (or http://host.docker.internal[:port][/path] for a gateway on this Mac): ASCII, at most 200 characters, no user, query or fragment." or nil
  elseif name == "region" and kind == "bedrock" then
    return not aws_region_ok(v) and "An AWS region is two letters, words and a number, as eu-west-1 or us-gov-west-1." or nil
  elseif name == "region" then
    return not vertex_region_ok(v) and "A Vertex AI region is global, or a Google Cloud region as europe-west1 or us-east5." or nil
  elseif name == "project" then
    return not project_ok(v) and "A Google Cloud project ID is 6 to 30 lower-case letters, digits and dashes, starting with a letter and not ending with a dash." or nil
  end
  return nil
end

-- The form being typed; a new one when the last was sent and shown done.
local function acct_form(state, a)
  if (type(a) == "table" and a.reset) or not state.acct then state.acct = {} end
  return state.acct
end

-- A secret's label inside a sentence: "Gateway token" is a common noun,
-- "API key" and "Bedrock API key" keep their capitals.
local function mid(label)
  if label:match("^%u%l+ %l") then return label:sub(1, 1):lower() .. label:sub(2) end
  return label
end

local function accounts_card(state, acc)
  if not acc then
    return card{ key = "accounts", title("Accounts"), note("Asking the daemon for the accounts…") }
  end
  local all = acc.accounts or {}
  local stored = {}
  for _, a in ipairs(all) do if not a.global then stored[#stored + 1] = a end end
  local kc = (acc.keychain or {}).available == true

  -- A form whose account now shows as sent is done: drawn empty, and the
  -- next keystroke starts a new one (`reset`), as the host form does.
  local f = state.acct or {}
  local done = false
  if f.sent then
    for _, a in ipairs(stored) do
      local same_at = (f.sent_at or "keychain") == ((a.secret or {}).at or "keychain")
      if (f.editing == nil and a.label == f.sent) or (f.editing == a.id and a.label == f.sent and same_at and not f.new_key) then done = true end
    end
  end
  if done then f = {} end

  local rows = {}
  for i, a in ipairs(all) do
    local kind = a.global and (a.provider_label or "")
      or ((a.kind_label or a.kind or "") .. (a.provider_label and (" · " .. a.provider_label) or ""))
    -- The label over its kind, so where the key is keeps the room.
    local name = column{ gap = 2, w = 150,
      text{ a.label, weight = "medium", truncate = true },
      text{ kind, size = "caption", color = "text-muted", wrap = true },
    }
    local m = mark(a.mark, "account-mark-" .. a.id)
    if a.global then
      rows[#rows + 1] = row{ w = "full", gap = 8, key = "account-" .. a.id,
        text{ "1", size = "sm", color = "text-muted", w = 16 },
        m,
        name,
        text{ account_where(a), size = "sm", color = "text-muted", truncate = true, grow = 1 },
        text{ "always first", size = "sm", color = "text-muted" },
      }
    else
      local j = i - 1
      local missing = (a.secret or {}).at == "keychain" and a.present == false
      rows[#rows + 1] = row{ w = "full", gap = 8, key = "account-" .. a.id,
        text{ tostring(i), size = "sm", color = "text-muted", w = 16 },
        m,
        name,
        text{ account_where(a), size = "sm", color = missing and "amber" or "text-muted", truncate = true, grow = 1, mono = (a.secret or {}).at == "reference",
          help = account_where(a) },
        checkbox{ "may be proposed", key = "account-propose-" .. a.id, value = a.may_propose == true, on = "acct_propose", arg = a.id },
        button{ "↑", key = "account-up-" .. a.id, variant = "ghost", dense = true, on = "acct_move", arg = { id = a.id, dir = "up" },
          disabled = j <= 1, help = "Move up" },
        button{ "↓", key = "account-down-" .. a.id, variant = "ghost", dense = true, on = "acct_move", arg = { id = a.id, dir = "down" },
          disabled = j >= #stored, help = "Move down" },
        button{ "Edit", key = "account-edit-" .. a.id, variant = "ghost", on = "acct_edit", arg = a },
        button{ icon = "trash", key = "account-rm-" .. a.id, variant = "ghost", color = "red", on = "acct_rm", arg = a.id, help = "Remove this account" },
      }
    end
  end

  -- The kind control: each kind named with its provider ("OpenAI: API
  -- key") and its mark, a line between providers; greyed ones say why.
  local kinds, greyed, last = {}, {}, nil
  for _, k in ipairs(acc.kinds or {}) do
    if last and k.provider ~= last then kinds[#kinds + 1] = { divider = true } end
    last = k.provider
    kinds[#kinds + 1] = { id = k.kind, label = (k.full_label or k.label) .. (k.enabled and "" or " (not yet)"), icon = k.mark and ("mark-" .. k.mark) or nil,
      disabled = not k.enabled, help = k.reason }
    if not k.enabled then
      greyed[#greyed + 1] = text{ (k.full_label or k.label) .. ": " .. (k.reason or "not available"), size = "sm", color = "text-muted", wrap = true, key = "account-greyed-" .. k.kind }
    end
  end
  local first = nil
  for _, k in ipairs(acc.kinds or {}) do if k.enabled and not first then first = k end end
  local editing = nil
  for _, a in ipairs(stored) do if a.id == f.editing then editing = a end end
  local kind = editing and editing.kind or f.kind or (first and first.kind) or "api_key"
  local krow = {}
  for _, k in ipairs(acc.kinds or {}) do if k.kind == kind then krow = k end end
  local secret = krow.secret
  if secret == nil and krow.kind == nil then secret = { label = "API key" } end
  local at = secret and (f.at or (kc and "keychain" or "reference")) or "gcloud"
  local was_ref = editing and (editing.secret or {}).at == "reference"
  local propose = f.propose
  if propose == nil then
    if editing then propose = editing.may_propose == true else propose = krow.may_propose == true end
  end

  local form = {
    text{ editing and ("Edit " .. editing.label) or "Add an account", weight = "medium", color = "text-bright", key = "account-form-title" },
    field("Label", input{ id = "account-label", value = f.label or (editing and editing.label) or "", on = "acct_field", arg = { k = "label", reset = done }, placeholder = "Work key" }),
    field("Kind", row{ w = "full", gap = 8,
      select{ id = "account-kind", value = kind, on = "acct_kind", arg = { reset = done }, items = kinds, disabled = editing ~= nil, grow = 1, min_w = 240 },
      -- The mark and its provider's name move to the next line together.
      row{ gap = 8, align = "center",
        mark(krow.mark, "account-kind-mark"),
        krow.mark_label and text{ krow.mark_label, size = "sm", color = "text-muted", key = "account-kind-mark-label" } or false,
      },
    }),
  }
  -- The kind's parameters, each with what to put there and its refusal.
  local values, ready_params = {}, true
  for _, p in ipairs(krow.fields or {}) do
    local v = f[p.name]
    if v == nil and editing then v = editing[p.name] end
    v = v or ""
    values[p.name] = v
    local e = param_error(kind, p.name, v)
    if trim(v) == "" or e then ready_params = false end
    form[#form + 1] = field(p.label, column{ w = "full", gap = 4, key = "account-param-" .. p.name,
      input{ id = "account-param-" .. p.name .. "-input", value = v, on = "acct_field", arg = { k = p.name, reset = done }, placeholder = p.placeholder },
      text{ p.note or "", size = "caption", color = "text-muted", wrap = true, key = "account-param-" .. p.name .. "-note" },
      e and text{ e, size = "caption", color = "red", wrap = true, key = "account-param-" .. p.name .. "-error" } or false,
    })
  end
  if secret then
    form[#form + 1] = field(secret.label .. " kept in", select{ id = "account-at", value = at, on = "acct_at", arg = { reset = done }, items = {
      { id = "keychain", label = "macOS Keychain", disabled = not kc, help = not kc and (acc.keychain or {}).reason or nil },
      { id = "reference", label = "A reference (1Password, AWS)" } } })
    if at == "reference" then
      form[#form + 1] = field("Reference", input{ id = "account-ref", value = f.reference or (was_ref and editing.secret.reference) or "",
        on = "acct_field", arg = { k = "reference", reset = done }, placeholder = "op://vault/item/field or arn:aws:secretsmanager:..." })
    elseif editing and not was_ref then
      form[#form + 1] = checkbox{ "Replace the " .. mid(secret.label) .. " (asked in the next dialog)", key = "account-new-key", value = f.new_key == true, on = "acct_new_key", arg = { reset = done } }
    else
      form[#form + 1] = note("The " .. mid(secret.label) .. " is asked in the next dialog, drawn by sbxw, and goes to the macOS Keychain.")
    end
    if secret.note then form[#form + 1] = text{ secret.note, size = "caption", color = "text-muted", wrap = true, key = "account-secret-note" } end
  else
    form[#form + 1] = text{ krow.no_secret or "No secret stored: the token will come from gcloud on this Mac.", size = "sm", color = "text", wrap = true, key = "account-no-secret" }
  end
  form[#form + 1] = checkbox{ "May be proposed when another account reaches its limit",
    key = "account-form-propose", value = propose, on = "acct_form_propose", arg = { reset = done } }
  form[#form + 1] = note("Off by default: every kind here is billed per use. Stored only for now: nothing proposes a switch yet.")
  if not kc and secret then form[#form + 1] = note((acc.keychain or {}).reason or "The macOS Keychain is not available on this machine.", "amber") end
  for _, g in ipairs(greyed) do form[#form + 1] = g end
  local ready = trim(f.label or (editing and editing.label) or "") ~= "" and (at ~= "reference" or trim(f.reference or (was_ref and editing.secret.reference) or "") ~= "") and ready_params
  form.w, form.gap, form.key = "full", 8, "account-form"
  local save = { at = at, kind = kind, propose = propose, label = f.label or (editing and editing.label), reference = f.reference or (was_ref and editing.secret.reference) or nil }
  for k, v in pairs(values) do save[k] = v end
  form[#form + 1] = row{ w = "full", gap = 8, spacer{},
    editing and button{ "Cancel edit", key = "account-cancel", variant = "ghost", on = "acct_cancel" } or false,
    button{ editing and "Save…" or "Add…", key = "account-save", icon = editing and nil or "plus", variant = "primary", on = "acct_save", disabled = not ready, arg = save },
  }

  return card{ key = "accounts",
    title("Accounts", pill(#stored > 0, #all .. " accounts", "1 account")),
    note("The model accounts sbxw knows, in your order. The claude.ai sign-in is sbx's own and always first. An account's secret (an API key, a Bedrock API key, a gateway's token) is kept in the macOS Keychain, or named by a 1Password or AWS Secrets Manager reference: sbxw never stores it and never shows it again. A Google Vertex AI account keeps no secret here."),
    text{ "Sandboxes do not use these accounts yet. Choosing an account for a sandbox comes next.", wrap = true, size = SHORT and "body" or "read", color = "text", key = "accounts-next" },
    list(rows),
    column(form),
  }
end

-- ── SSH access to sandboxes (the *.sbx hosts in ~/.ssh/config) ─────────
local function ssh_card(s, run)
  local due = s.refresh_due == true and not run.done
  local kids = {
    title("SSH access to sandboxes", due and badge{ "rewrite asked", tone = "amber" }
      or (s.configured and pill(true, "set up", "") or badge{ "not set up", tone = "neutral" })),
    note("ssh <sandbox>.sbx reaches a sandbox through the block sbx writes in ~/.ssh/config (sbx setup ssh). Editors that connect over SSH use the same hosts."),
  }
  if due then
    kids[#kids + 1] = row{ w = "full", gap = 8, key = "ssh-due",
      icon{ "warning", size = 12, color = "amber" },
      text{ "sbx 0.54 asks to rewrite the SSH configuration", size = "sm", color = "text", wrap = true, grow = 1 },
      button{ run.busy and "Rewriting…" or "Rewrite SSH configuration", key = "ssh-setup", variant = "primary", on = "ssh_setup",
        busy = run.busy == true, help = "Runs sbx setup ssh: its block in ~/.ssh/config is written again for sbx " .. (s.sbx or "0.54") },
    }
    if (s.refreshed_at or "") ~= "" then
      kids[#kids + 1] = note("Last written with sbx " .. s.refreshed_at .. ".")
    end
  elseif run.done then
    kids[#kids + 1] = note("Rewritten" .. ((run.refreshed_at and (" with sbx " .. run.refreshed_at)) or "") .. ".", "green")
  elseif not s.configured then
    kids[#kids + 1] = note("Not set up on this machine. From a terminal: sbxw ssh --setup")
  elseif before_054(s.sbx) then
    kids[#kids + 1] = note("Written by sbx " .. s.sbx .. ". The one-click rewrite needs sbx 0.54.")
  elseif (s.refreshed_at or "") ~= "" then
    kids[#kids + 1] = note("Up to date: written with sbx " .. s.refreshed_at .. ".")
  end
  if run.error and not run.busy then
    kids[#kids + 1] = text{ "Not rewritten: " .. run.error, wrap = true, size = "sm", color = "red", key = "ssh-error" }
  end
  return card(kids)
end

-- Credentials over plain HTTP: sbx's `secret.allowPlaintextHTTP`, for every
-- sandbox. The value in words; the switch asks the core (its dialog), toward
-- localhost from "none" only. Every word of the daemon's is drawn as text.
local function plain_http_card(ph, err, said)
  local kids = { key = "plain-http" }
  if not ph then
    kids[#kids + 1] = title("Credentials over plain HTTP", badge{ "unknown", tone = "amber" })
    kids[#kids + 1] = text{ "sbxw could not read this sbx setting." .. ((type(err) == "string" and err ~= "") and (" " .. err) or ""),
      wrap = true, size = "sm", color = "text-muted", key = "plain-http-unread" }
    return card(kids)
  end
  local why = type(ph.why) == "string" and ph.why or ""
  if ph.supported ~= true then
    kids[#kids + 1] = title("Credentials over plain HTTP", badge{ "not available", tone = "neutral" })
    kids[#kids + 1] = text{ why ~= "" and why or "This sbx has no such setting.", wrap = true, size = "sm", color = "text-muted", key = "plain-http-why" }
    return card(kids)
  end
  local v = ph.value
  local words, tone
  if v == "none" then words, tone = "HTTPS only", "green"
  elseif v == "localhost" then words, tone = "also http://localhost", "amber"
  elseif v == "all" then words, tone = "every plain-HTTP host, set outside sbxw", "red"
  else words, tone = (type(ph.raw) == "string" and ph.raw ~= "") and ph.raw or "not known", "amber" end
  kids[#kids + 1] = title("Credentials over plain HTTP")
  kids[#kids + 1] = note("Where sbx's proxy may put credentials in requests that are not HTTPS. An sbx setting, for every sandbox.")
  kids[#kids + 1] = row{ w = "full", gap = 8,
    text{ "Now", color = "text-muted" },
    badge{ words, tone = tone, key = "plain-http-value" },
    spacer{},
    v == "none" and button{ "Allow localhost…", key = "plain-http-localhost", on = "plain_http", arg = "localhost",
      help = "The core asks first, in its own dialog" }
      or button{ "Set to none…", key = "plain-http-none", on = "plain_http", arg = "none",
        help = "Back to HTTPS only; the core asks first" },
  }
  if said then
    kids[#kids + 1] = text{ said, wrap = true, size = "sm", color = "text-muted", key = "plain-http-note" }
  end
  return card(kids)
end

-- ── The agents' sign-ins (GET /api/secrets, `sign_ins`) ────────────────
-- One row per agent sbxw runs: whether sbx holds its provider's sign-in for
-- every sandbox. Read only: nothing here starts or runs anything. A command
-- the daemon gives is shown as text with Copy; where it is run is said by
-- the daemon's line, not here. Every word of an entry is the daemon's:
-- drawn as text, never a key, an icon name or a handler.

-- The agent's mark, by the closed pairs the sidebar and the pane bar use;
-- any other agent word gets the neutral glyph, never a wrong mark.
local SIGN_IN_MARKS = {
  claude = { "mark-claude", "vendor-anthropic" },
  codex = { "mark-openai", "vendor-openai" },
}
-- The state's word and tone. "Not signed in" only where the daemon gives a
-- command to sign in: an agent with none (Claude Code, whose /login in the
-- sandbox needs no entry here) just has no entry. Any other state word
-- reads as not known.
local function sign_in_state(x, has_command)
  if x.state == "present" then return "Every sandbox", "green" end
  if x.state == "absent" then
    if has_command then return "Not signed in", "amber" end
    return "No entry", "neutral"
  end
  return "Not known", "neutral"
end

-- The rows, and the services they speak for (`said[service] = true`).
local function sign_in_rows(list_in)
  local rows, said = { w = "full", gap = SHORT and 8 or 12, key = "sign-ins" }, {}
  for i, x in ipairs(list_in) do
    -- Keys by position: the agent word is the daemon's text.
    local key = "sign-in-" .. i
    local m = SIGN_IN_MARKS[x.agent]
    local has_command = type(x.command) == "string" and x.command ~= ""
    local word, tone = sign_in_state(x, has_command)
    if type(x.service) == "string" then said[x.service] = true end
    local kids = { w = "full", gap = 8, key = key,
      row{ w = "full", gap = 8,
        m and icon{ m[1], size = 20, color = m[2], key = key .. "-mark" }
          or icon{ "sparkle", size = 20, color = "text-muted", key = key .. "-mark" },
        column{ gap = 2, grow = 1,
          text{ x.label, weight = "medium", truncate = true, key = key .. "-label" },
          type(x.line) == "string" and x.line ~= "" and text{ x.line, size = "sm", color = "text-muted", wrap = true, key = key .. "-line" } or false,
        },
        badge{ word, tone = tone, key = key .. "-state" },
      },
    }
    if has_command then
      kids[#kids + 1] = row{ w = "full", gap = 8, pad = 12, radius = "card", fill = "bg", key = key .. "-how",
        column{ grow = 1, text{ x.command, mono = true, wrap = true, size = "sm", key = key .. "-command" } },
        button{ "Copy", icon = "copy", key = key .. "-copy", on = "sign_in_copy", arg = x.command, help = "Copy the command" },
      }
    end
    rows[#rows + 1] = column(kids)
  end
  return rows, said
end

local function secrets_tab(state, d)
  local sec = d.secrets or {}
  local gh = sec.github
  local out = { gap = SHORT and 12 or 16 }
  -- Accounts first: the tab's main thing, its first row above the fold
  -- of the least window too; the SSH card under it.
  out[#out + 1] = accounts_card(state, d.accounts)
  if d.ssh then out[#out + 1] = ssh_card(d.ssh, d.ssh_run) end

  -- The agents' sign-ins first (`sign_ins`), then the other services. A
  -- global service a sign-in row already speaks for is not listed again;
  -- one kept for a single sandbox still is ("only <sandbox>").
  local signs, said = sign_in_rows(sec.sign_ins or {})
  local services, stored = {}, 0
  for _, x in ipairs(sec.services or {}) do
    stored = stored + 1
    if not (x.scope == "global" and said[x.name]) then
      services[#services + 1] = row{ w = "full", gap = 8, key = "service-" .. x.name,
        icon{ "check", size = 12, color = "green" },
        text{ x.name, mono = true },
        spacer{},
        text{ x.scope == "global" and "every sandbox" or ("only " .. x.scope), size = "sm", color = "text-muted" },
      }
    end
  end
  out[#out + 1] = card{
    title("Sign-in and services", pill(stored > 0, stored .. " stored", "none")),
    note("What sbx holds for the services it knows (Anthropic, GitHub, ...): the proxy presents them, no sandbox sees them. Names only; values are never read back."),
    #signs > 0 and column(signs) or false,
    #services > 0 and list(services)
      or (#signs == 0 and note("No service credential stored. Claude sandboxes then ask you to /login in their session.") or false),
  }

  local gh_children = {
    title("GitHub", gh and pill(gh.set, "token set", "no token") or badge{ "unknown", tone = "amber" }),
    note("sbx's proxy adds this token to every sandbox's requests to GitHub's hosts, whatever the program. It never enters a sandbox, but anything running in one can read what it can read on GitHub."),
  }
  if gh then
    gh_children[#gh_children + 1] = row{ w = "full", gap = 8,
      button{ gh.set and "Replace token…" or "Set token…", key = "github-set", icon = "plus", variant = "primary", on = "github_set",
        help = "The core asks for the token in its own dialog; this window never holds it" },
      gh.gh and button{ "Use my gh login", key = "github-gh", on = "github_gh",
        help = "sbx runs " .. gh.gh .. " auth token when it needs the token, and refreshes it" } or false,
      spacer{},
      gh.set and button{ "Remove", key = "github-rm", icon = "trash", variant = "danger", on = "github_rm" } or false,
    }
    gh_children[#gh_children + 1] = note(gh.gh and "sbx can ask gh for the token and keep it fresh."
      or "Install gh and run gh auth login to skip pasting.")
  end
  out[#out + 1] = card(gh_children)

  local custom = {}
  local hdr = state.hdr
  local hdr_shown = false
  for _, x in ipairs(sec.custom or {}) do
    local hosts = table.concat(x.hosts or {}, ", ")
    -- Its headers can be set when the list gives it as global, with a
    -- placeholder (the core reads it from the list) and a variable to name it by.
    local var = x.env or x.name
    local can_set = x.scope == "global" and x.placeholder and type(var) == "string" and var ~= ""
    local editing = can_set and hdr ~= nil and hdr.env == var and not hdr_shown
    custom[#custom + 1] = row{ w = "full", gap = 8, key = "secret-" .. (x.placeholder or x.name or ""),
      text{ x.env and ("$" .. x.env) or x.name or "", mono = true },
      text{ hosts, size = "sm", truncate = true, grow = 1 },
      x.placeholder and text{ x.placeholder, mono = true, size = "sm", color = "text-muted",
        help = "The placeholder: what the variable holds inside a sandbox" } or false,
      text{ x.scope == "global" and "every sandbox" or ("only " .. x.scope), size = "sm", color = "text-muted" },
      (can_set and not editing) and button{ "Set headers…", key = "secret-headers-open-" .. var, on = "hdr_open", arg = var,
        help = "Name the request headers sbx puts this secret in" } or false,
      (x.scope == "global" and x.placeholder) and button{ "Remove", variant = "danger", on = "secret_rm", arg = { placeholder = x.placeholder } } or false,
    }
    if editing then
      hdr_shown = true
      custom[#custom + 1] = column{ w = "full", gap = 8, key = "secret-headers-edit",
        row{ w = "full", gap = 8,
          text{ "Headers", color = "text-muted" },
          column{ grow = 1, input{ id = "secret-headers-new", value = hdr.value or "", on = "hdr_value", placeholder = "X-Example-Token, Authorization" } },
          button{ "Cancel", key = "secret-headers-cancel", variant = "ghost", on = "hdr_cancel" },
          button{ "Set headers…", key = "secret-headers-set", variant = "primary", on = "hdr_set", disabled = trim(hdr.value) == "",
            help = "The core asks first, in its own dialog" },
        },
        text{ "sbx then puts this secret in these headers only. sbx does not say which headers a stored secret has now.", wrap = true, size = "sm", color = "text-muted" },
      }
    end
  end
  local defaults = table.concat(sec.default_headers or {}, ", ")
  local unread = sec.unreadable or 0
  out[#out + 1] = card{
    title("Other services", pill(#custom > 0, #custom .. " stored", "none")),
    note("A key for a service sbx does not know: the sandbox sees a placeholder in the variable, the proxy swaps in the value on requests to these hosts only."),
    #custom > 0 and list(custom) or false,
    sec.headers_note and text{ sec.headers_note, wrap = true, size = "sm", color = "text-muted", key = "secret-headers-note" } or false,
    note("sbx applies it to running sandboxes at once; inside a sandbox that already exists, you may need to set the variable to its placeholder yourself."),
    note("One entry per variable: to change its value or hosts, remove it and add it again."),
    unread > 0 and note(unread .. (unread == 1 and " entry" or " entries") .. " of sbx's list could not be read; run sbx secret ls to see them.") or false,
    field("Hosts", input{ id = "secret-hosts", value = state.secret_hosts or "", on = "secret_hosts",
      placeholder = "api.example.com, *.example.io" }),
    field("Variable", input{ id = "secret-env", value = state.secret_env or "", on = "secret_env",
      placeholder = "EXAMPLE_API_KEY" }),
    field("Headers", column{ w = "full", gap = 4,
      input{ id = "secret-headers", value = state.secret_headers or "", on = "secret_headers", placeholder = "optional: X-Example-Token" },
      text{ "Leave empty for sbx's default auth headers" .. (defaults ~= "" and (": " .. defaults) or "")
        .. ". A secret sent in any other header must name it here, or sbx refuses the request.",
        wrap = true, size = "sm", color = "text-muted", key = "secret-headers-help" },
    }),
    row{ w = "full", gap = 8,
      note("The value is typed in the next dialog, drawn by sbxw."),
      spacer{},
      button{ "Add…", key = "secret-add", icon = "plus", on = "secret_add" },
    },
  }
  out[#out + 1] = plain_http_card(d.plain_http, d.plain_http_error, d.plain_http_note)
  -- Files dropped on a terminal: only the upload dialog's own box stops it
  -- asking; this screen can only turn the asking back on.
  local ask = not (data_app and data_app.ask_dropped_uploads == false)
  out[#out + 1] = card{ key = "setup-drops",
    title("Dropped files", pill(ask, "asked first", "not asked")),
    note(ask and "Files you drop on a terminal are uploaded into its sandbox after a dialog lists them."
      or "You chose not to be asked: files you drop on a terminal upload at once, and a notice says so. Files that look like secrets, come from ~/.ssh, ~/.aws or ~/.gnupg, or more than 10 files or 25 MB are asked about all the same."),
    not ask and row{ w = "full", spacer{},
      button{ "Ask before uploading dropped files", key = "setup-drops-ask", on = "drops_ask" } } or false,
  }
  return out
end

-- ── Hosts ───────────────────────────────────────────────────────────────
local function link_label(h)
  if h.link == "up" then return "green", h.latency_ms and (h.latency_ms .. " ms") or "up" end
  if h.link == "down" then return "red", "down" end
  return "neutral", "never"
end

local function hosts_tab(state, d)
  local hs = d.hosts or {}
  local out = { gap = SHORT and 12 or 16 }
  local rows = {}
  for _, h in ipairs(hs.hosts or {}) do
    local tone, word = link_label(h)
    local target = h.ssh and ("ssh " .. h.ssh) or ((h.user and (h.user .. "@") or "") .. (h.host or "") .. (h.port and (":" .. h.port) or ""))
    rows[#rows + 1] = row{ w = "full", gap = 8, key = "host-" .. h.name,
      dot{ tone = tone },
      text{ h.name, weight = "medium" },
      h.trust_secrets and badge{ "trusted with secrets", tone = "amber",
        help = "Sent the Anthropic token, the OAuth kit and your skills" } or false,
      text{ target .. " · " .. word .. " · " .. (h.sandboxes or 0) .. ((h.sandboxes == 1) and " sandbox" or " sandboxes"),
        size = "sm", color = "text-muted", truncate = true, grow = 1 },
      button{ "Test", key = "host-test-" .. h.name, variant = "ghost", on = "host_test", arg = h.name, help = "Run sbx version over the link, time a round trip" },
      button{ "Provision", key = "host-provision-" .. h.name, variant = "ghost", on = "host_provision", arg = h.name, help = "Install Docker's sbx on the host" },
      button{ "Edit", key = "host-edit-" .. h.name, variant = "ghost", on = "host_edit", arg = h },
      button{ icon = "trash", variant = "ghost", color = "red", on = "host_rm", arg = h.name, help = "Unregister this host" },
    }
  end
  out[#out + 1] = card{
    title("Remote hosts", badge{ "experimental", tone = "amber" }),
    note("Other machines sbxw runs sandboxes on, over SSH. Saved in ~/.sbxw/hosts.toml, the file sbxw host edits too."),
    #rows > 0 and list(rows) or note("No remote host yet. Add one below."),
    row{ w = "full", spacer{}, button{ "Read hosts.toml again", icon = "reload", variant = "ghost", on = "hosts_reload" } },
    hs.provision and column{ w = "full", gap = 8, pad = 12, radius = "card", fill = "bg", key = "provision",
      row{ w = "full", note("To install sbx on " .. hs.provision.host .. ", run this in a terminal on this machine (sudo is asked there, never here):"),
        spacer{}, button{ icon = "close", variant = "ghost", on = "provision_close", help = "Hide" } },
      text{ hs.provision.command, mono = true, wrap = true, size = "sm" },
      row{ w = "full", spacer{}, button{ "Copy the command", icon = "copy", key = "provision-copy", on = "provision_copy", arg = hs.provision.command } },
    } or false,
  }

  local f = state.host or {}
  local done = false
  if f.sent and not f.editing then
    for _, h in ipairs(hs.hosts or {}) do if h.name == f.sent then done = true end end
  end
  if done then f = {} end
  local alias = f.mode ~= "direct"
  local form = {
    title(f.editing and ("Edit " .. f.editing) or "Add a host"),
    field("Name", input{ id = "host-name", value = f.name or "", on = "host_field", arg = { k = "name", reset = done }, placeholder = "build-box",
      disabled = f.editing ~= nil }),
    field("Connect by", select{ id = "host-mode", value = alias and "alias" or "direct", on = "host_mode", arg = { reset = done }, items = {
      { id = "alias", label = "An alias from ~/.ssh/config" },
      { id = "direct", label = "Address, user, port, key" } } }),
  }
  if alias then
    form[#form + 1] = field("SSH alias", input{ id = "host-ssh", value = f.ssh or "", on = "host_field", arg = { k = "ssh", reset = done }, placeholder = "build-box" })
  else
    form[#form + 1] = field("Address", input{ id = "host-host", value = f.host or "", on = "host_field", arg = { k = "host", reset = done }, placeholder = "10.0.0.12" })
    form[#form + 1] = field("User", input{ id = "host-user", value = f.user or "", on = "host_field", arg = { k = "user", reset = done }, placeholder = "optional" })
    form[#form + 1] = field("Port", input{ id = "host-port", value = f.port or "", on = "host_field", arg = { k = "port", reset = done }, placeholder = "22" })
    form[#form + 1] = field("Key file", input{ id = "host-key", value = f.key or "", on = "host_field", arg = { k = "key", reset = done }, placeholder = "~/.ssh/id_ed25519" })
  end
  form[#form + 1] = field("Agent port", input{ id = "host-agent-port", value = f.agent_port or "", on = "host_field", arg = { k = "agent_port", reset = done }, placeholder = "7682" })
  form[#form + 1] = field("sbx path", input{ id = "host-sbx-path", value = f.sbx_path or "", on = "host_field", arg = { k = "sbx_path", reset = done }, placeholder = "optional" })
  form[#form + 1] = checkbox{ "Trust this host with secrets", value = f.trust == true, on = "host_trust", arg = { reset = done } }
  if f.trust then
    form[#form + 1] = note("sbxw then sends it your kept skills, and an OAuth kit if a sandbox file there still names one. Anyone with root on the host can read them. Your Anthropic API key is never sent to another host.", "amber")
  end
  form[#form + 1] = note("For a new address, sbxw first reads the host's SSH key; the next dialog shows its fingerprints. Trust them only if they are the host's.")
  local ready = trim(f.name) ~= "" and trim(f.mode == "direct" and f.host or f.ssh) ~= ""
  form[#form + 1] = row{ w = "full", gap = 8, spacer{},
    (f.editing or trim(f.name) ~= "") and button{ "Clear", variant = "ghost", on = "host_clear" } or false,
    button{ f.editing and "Save…" or "Add host…", key = "host-save", variant = "primary", on = "host_save", disabled = not ready },
  }
  out[#out + 1] = card(form)
  return out
end

-- ── Voice ───────────────────────────────────────────────────────────────
local function voice_tab(state, d)
  local v = d.voice
  local out = { gap = SHORT and 12 or 16 }
  if not v then
    out[#out + 1] = note("Asking the daemon about the voice…")
    return out
  end
  if v.unavailable then
    out[#out + 1] = card{ title("Voice", badge{ "not available", tone = "amber" }), note(v.unavailable) }
    return out
  end
  local children = {
    title("Voice models", v.ready and badge{ "ready", tone = "green" } or badge{ "not installed", tone = "neutral" }),
    note("Speech becomes text on this machine (and answers are read aloud on a Mac with Apple Silicon). The audio never leaves it and is never kept."),
  }
  if not v.compiled then
    children[#children + 1] = note("This sbxw was built without voice. Rebuild it with: cargo build --release --features voice", "amber")
  end
  local models = {}
  for _, m in ipairs(v.models or {}) do
    local st = m.installed or {}
    local word, tone
    if st.state == "ready" then word, tone = "installed", "green"
    elseif st.state == "partial" then word, tone = "partial, " .. mb(st.have), "amber"
    else word, tone = "~" .. (m.approx_mb or 0) .. " MB", "neutral" end
    models[#models + 1] = row{ w = "full", gap = 8, key = "model-" .. (m.id or m.label),
      badge{ m.role or "?" },
      text{ m.label or m.id, truncate = true, grow = 1 },
      text{ m.license or "", size = "sm", color = "text-muted" },
      badge{ word, tone = tone },
    }
  end
  if v.speech and v.speech.supported then
    models[#models + 1] = row{ w = "full", gap = 8, key = "model-runtime",
      badge{ "Runtime" },
      text{ (v.speech.runtime or "") .. ", fetched by uvx", truncate = true, grow = 1 },
      badge{ v.speech.runtime_ready and "ready" or "needs uv", tone = v.speech.runtime_ready and "green" or "amber" },
    }
  end
  if #models > 0 then children[#children + 1] = list(models) end

  local job = v.job
  local busy = job and (job.state == "running" or job.state == "verifying")
  if busy then
    local pct = (job.total and job.total > 0) and (job.done / job.total) or 0
    children[#children + 1] = progress{ value = pct, tone = "blue", key = "voice-progress" }
    children[#children + 1] = row{ w = "full", gap = 8,
      note((job.state == "verifying" and "Checking " or "Downloading ") .. (job.model or "") .. " · " .. (job.file or "")
        .. ": " .. math.floor(pct * 100) .. "% (" .. mb(job.done) .. " / " .. mb(job.total) .. ")"),
      spacer{},
      button{ "Cancel", key = "voice-cancel", on = "voice_cancel" },
    }
  else
    if job and job.state == "failed" then children[#children + 1] = note("Last download failed: " .. (job.error or "unknown error"), "red") end
    if job and job.state == "cancelled" then children[#children + 1] = note("Download cancelled: installing resumes where it stopped.") end
    if not v.ready and v.compiled then
      children[#children + 1] = note("About " .. gb(v.approx_mb) .. " of models, into " .. (v.dir or "the models folder") .. ". From a terminal: " .. (v.hint or "sbxw voice install"))
    end
    children[#children + 1] = row{ w = "full", gap = 8,
      (not v.ready and v.compiled) and button{ "Install voice (~" .. gb(v.approx_mb) .. ")…", key = "voice-install", icon = "plus", variant = "primary", on = "voice_install" } or false,
      v.ready and button{ "Load the models now", on = "voice_warm", help = "Loads the recogniser (and the voice) before the first word" } or false,
      spacer{},
      v.has_files and button{ "Remove models…", key = "voice-rm", icon = "trash", variant = "danger", on = "voice_rm" } or false,
    }
  end
  if v.key then
    children[#children + 1] = note("Push to talk: " .. v.key .. ". Set in sbxw.toml, [voice] push_to_talk_key.")
  end
  out[#out + 1] = card(children)
  return out
end

-- The form as intent arguments; nil fields are left out.
local function host_args(f)
  local args = { name = trim(f.name) }
  local function put(k, v) v = trim(v); if v ~= "" then args[k] = v end end
  local function num(k, v) local n = tonumber(trim(v)); if n then args[k] = math.floor(n) end end
  if f.mode == "direct" then put("host", f.host); put("user", f.user); put("key", f.key); num("port", f.port)
  else put("ssh", f.ssh) end
  num("agent_port", f.agent_port)
  put("sbx_path", f.sbx_path)
  args.trust_secrets = f.trust == true
  if f.editing then args.editing = f.editing end
  return args
end

local BODY = { secrets = secrets_tab, hosts = hosts_tab, voice = voice_tab }

return {
  -- No tab yet: the one the core passes (the last one shown, kept across runs).
  init = function() return { tab = nil } end,

  render = function(state, data)
    local d = view(data)
    local tab = state.tab or (data.app and data.app.modal and data.app.modal.arg) or "secrets"
    if not BODY[tab] then tab = "secrets" end
    local tabs = { w = "full", gap = 4 }
    for _, t in ipairs(TABS) do
      tabs[#tabs + 1] = button{ t.label, key = "tab-" .. t.id, on = "tab", arg = t.id,
        variant = t.id == tab and "neutral" or "ghost",
        color = t.id == tab and "text-bright" or "text-muted" }
    end
    tabs[#tabs + 1] = spacer{}
    tabs[#tabs + 1] = button{ icon = "reload", key = "setup-reload", variant = "ghost", on = "reload", arg = tab, help = "Read it again" }
    tabs[#tabs + 1] = button{ icon = "close", key = "setup-close", variant = "ghost", on = "close", help = "Close" }

    data_app = data.app
    SHORT = (tonumber(((data.app or {}).window or {}).h) or theme.layout.short_h) < theme.layout.short_h
    local body = BODY[tab](state, d)
    body.key = "setup-body"
    local err = (d.errors or {})[tab]
    return column{ w = "full", h = "full", gap = SHORT and 8 or 12,
      row(tabs),
      divider{},
      err and row{ w = "full", gap = 8, key = "setup-error",
        icon{ "warning", size = 12, color = "red" },
        column{ grow = 1, text{ err, wrap = true, size = "sm", color = "red" } },
      } or false,
      scroll(body),
    }
  end,

  actions = {
    tab = function(state, t) state.tab = t; return intent("setup_load", { section = t }) end,
    reload = function(_, t) return intent("setup_load", { section = t }) end,
    close = function() return intent("close_modal") end,

    -- Secrets
    github_set = function() return intent("github_token_set") end,
    drops_ask = function() return intent("files_upload_ask_again") end,
    github_gh = function() return intent("github_token_gh") end,
    github_rm = function() return intent("github_token_rm") end,
    -- A sign-in's command: to the clipboard, nothing else.
    sign_in_copy = function(_, cmd) return intent("copy_text", { text = cmd }) end,
    secret_hosts = function(state, _, v) state.secret_hosts = v end,
    secret_env = function(state, _, v) state.secret_env = v end,
    secret_headers = function(state, _, v) state.secret_headers = v end,
    secret_add = function(state)
      local headers = trim(state.secret_headers)
      return intent("secret_custom_set", { hosts = trim(state.secret_hosts), env = trim(state.secret_env), headers = headers ~= "" and headers or nil })
    end,
    -- A stored secret's headers: typed here, asked by the core. The secret
    -- is named by its variable; its placeholder never leaves the core.
    hdr_open = function(state, var) state.hdr = { env = var, value = "" } end,
    hdr_cancel = function(state) state.hdr = nil end,
    hdr_value = function(state, _, v) if state.hdr then state.hdr.value = v end end,
    hdr_set = function(state)
      if not state.hdr or trim(state.hdr.value) == "" then return end
      return intent("secret_headers_set", { env = state.hdr.env, headers = trim(state.hdr.value) })
    end,
    -- Credentials over plain HTTP: "none" or "localhost"; the core checks and asks.
    plain_http = function(_, v) return intent("plaintext_http_set", { value = v }) end,
    secret_rm = function(_, a)
      if type(a) == "table" then return intent("secret_rm", { placeholder = a.placeholder }) end
      return intent("secret_rm", { name = a })
    end,

    -- Accounts
    acct_field = function(state, a, v) acct_form(state, a)[a.k] = v end,
    acct_kind = function(state, a, v)
      local f = acct_form(state, a)
      f.kind, f.propose, f.base_url, f.region, f.project = v, nil, nil, nil, nil
    end,
    acct_at = function(state, a, v) acct_form(state, a).at = v end,
    acct_new_key = function(state, a, on) acct_form(state, a).new_key = on end,
    acct_form_propose = function(state, a, on) acct_form(state, a).propose = on end,
    acct_cancel = function(state) state.acct = {} end,
    acct_edit = function(state, a)
      local s = a.secret or {}
      state.acct = { editing = a.id, label = a.label, at = s.at == "reference" and "reference" or (s.at == "gcloud" and "gcloud" or "keychain"),
        reference = s.reference, propose = a.may_propose == true, base_url = a.base_url, region = a.region, project = a.project }
    end,
    -- What the form shows (`a`, from render: the defaults it drew) is what
    -- is sent.
    acct_save = function(state, a)
      local f = state.acct or {}
      state.acct = f
      local args = { label = trim(a.label), may_propose = a.propose == true }
      local at = a.at or "keychain"
      if at == "reference" then args.reference = trim(a.reference) end
      -- The kind's parameters, as the form drew them (none for other kinds).
      for _, k in ipairs({ "base_url", "region", "project" }) do
        if type(a[k]) == "string" and trim(a[k]) ~= "" then args[k] = trim(a[k]) end
      end
      f.sent, f.sent_at = args.label, at
      if f.editing then
        args.id = f.editing
        args.at = at
        if f.new_key then args.new_key = true end
        return intent("account_edit", args)
      end
      args.kind = a.kind or "api_key"
      args.at = at
      return intent("account_add", args)
    end,
    acct_rm = function(_, id) return intent("account_rm", { id = id }) end,
    acct_move = function(_, a) return intent("account_move", { id = a.id, dir = a.dir }) end,
    acct_propose = function(_, id, on) return intent("account_propose", { id = id, on = on == true }) end,

    -- Hosts
    host_field = function(state, a, v)
      if a.reset or not state.host then state.host = {} end
      state.host[a.k] = v
    end,
    host_mode = function(state, a, v)
      if a.reset or not state.host then state.host = {} end
      state.host.mode = v
    end,
    host_trust = function(state, a, on)
      if a.reset or not state.host then state.host = {} end
      state.host.trust = on
    end,
    host_clear = function(state) state.host = {} end,
    host_test = function(_, name) return intent("host_test", { name = name }) end,
    host_rm = function(_, name) return intent("host_rm", { name = name }) end,
    hosts_reload = function() return intent("hosts_reload") end,
    host_edit = function(state, h)
      state.host = { editing = h.name, name = h.name, mode = h.ssh and "alias" or "direct",
        ssh = h.ssh, host = h.host, user = h.user, port = h.port and tostring(h.port) or nil, key = h.key,
        agent_port = (h.agent_port and h.agent_port ~= 7682) and tostring(h.agent_port) or nil,
        sbx_path = h.sbx_path, trust = h.trust_secrets == true }
    end,
    host_provision = function(_, name) return intent("host_provision", { name = name }) end,
    provision_close = function() return intent("host_provision_close") end,
    provision_copy = function(_, cmd) return intent("copy_text", { text = cmd }) end,
    host_save = function(state)
      state.host = state.host or {}
      state.host.sent = trim(state.host.name)
      return intent("host_save", host_args(state.host))
    end,

    -- SSH access to sandboxes
    ssh_setup = function() return intent("ssh_setup") end,

    -- Voice
    voice_install = function() return intent("voice_install") end,
    voice_cancel = function() return intent("voice_cancel") end,
    voice_rm = function() return intent("voice_rm") end,
    voice_warm = function() return intent("voice_warm") end,
  },
}
