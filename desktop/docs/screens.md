# Writing screens

A screen is one Luau file that describes what part of the window shows,
from data the core hands it. It cannot reach the daemon, the disk, the
network or the clipboard. It draws with the elements below and asks the core
for things by returning **intents** from its actions. The core checks every
element, every prop and every intent, and refuses anything it does not know.

This document is the whole contract: write a screen against it without
reading the Rust. The element set is **frozen** (wave 1): elements may be
added, existing ones never change (`markdown` was added in phase 2). Asking
for a new element or intent goes through the core's owner.

Contents: [The file](#the-file) · [Data](#data) · [Elements](#elements) ·
[Events and actions](#events-and-actions) · [Intents](#intents) ·
[Theme](#theme) · [Icons](#icons) · [Where screens live](#where-screens-live) ·
[Limits](#limits) · [Checking your screen](#checking-your-screen)

Beside it: [daemon-api.md](daemon-api.md) (the routes behind `data`) and
[testing.md](testing.md) (running screens and the app headless).

## The file

```lua
return {
  -- Optional. Called once, the first time the screen loads; returns `state`.
  init = function() return { filter = "" } end,

  -- Required. Called whenever the data or the state changes. Returns ONE element.
  render = function(state, data)
    return column{ text{ "Hello" }, text{ #data.sandboxes .. " sandboxes" } }
  end,

  -- Optional. Called by events (see "Events and actions").
  actions = {
    pick = function(state, arg, value) state.picked = arg end,
  },
}
```

- `state` is a table that lives in the VM. **It is kept across reloads**, and
  also when an override file replaces the built-in or the other way round. A
  new version of the file may find fields the old one set, or miss fields it
  expects: default every field you read (`state.n or 0`).
- `render` must not change `state` (it may run at any time, many times).
- A file that fails to load or render keeps the **last good view**, with the
  error in a red banner above it. Fix the file and save: the banner goes.

## Data

`render(state, data)` receives:

| Key | What |
|---|---|
| `data.sandboxes` | `GET /api/sandboxes`, an array of sandboxes (below) |
| `data.app` | The core's own state (below) |
| `data.jarvis` | Jarvis: the conversation, its sandbox's state, waiting proposals, the voice (below) |
| other keys | Later waves add their daemon data here (`threads`, `plans`, ...), by the key their fixture uses |

**When a screen renders.** Only while it is drawn (the top bar, the list,
an open panel, overlay or dialog, Jarvis's panel when open), and only when
something it read in its last render changed: the core notes which fields of
`data` (and of `data.app`) a render reads, and turns each into Lua only then.
A closed screen keeps its data and renders when it is next shown. So
`render` must be a function of `state` and `data` only (it is: nothing else
reaches it), and iterating `data` or `data.app` with `pairs` reads all of
that level.

A sandbox: `name` (string), `agent` (`claude`, `codex`, ...), `agent_label`
(`Claude Code`, `Codex`, or `agent` as it is for an agent sbxw does not run),
`unsupported` (a list of `{feature, reason}`: the features its agent does not
have, empty for Claude Code; a screen leaves their controls out), `status`
(`running`, `stopped`, `stopping…`, or another word sbx uses), `workspace`
(string or nil), `chat` (bool), `created_at` (ISO time or nil), `detached`,
`remote_control`, `old_sbx` (bools), `approvals`, `kits_waiting` (numbers),
`unreachable_since` (unix seconds or nil), `kits_pending` (a list of kit
names its configuration names that are not in it, as of its last bring-up;
absent when empty), `unusable` (true when sbx lists it as unusable) with
`unusable_why` (the daemon's sentence). Fields the daemon adds later appear
unchanged.

`data.app`:

| Key | What |
|---|---|
| `connection.state` | `connecting`, `up` or `down` |
| `connection.text` | One readable line: where it is connected, or why not (`No sbxw daemon at 127.0.0.1:7681. Start it with \`sbxw up\`; retrying.`) |
| `selected` | The selected sandbox's name, or nil |
| `focused` | The focused pane's number, from 1 |
| `layout.panes`, `layout.split` | How many panes are open, on every page; `columns`, or `rows` when the current page's first split is stacked |
| `pages` | The pages of terminals: `current` (from 1), `count`, `per` (terminals per page, 1 to 6), `view` (`tabs` when `per` is 1, else `grid`), `panes` (each page's pane numbers, in reading order) |
| `panes` | One entry per pane, page by page (a pane on another page is open, not shown): `index` (from 1), `sandbox` (or nil), `mode` (`agent`, `bash`, `kit-add`), `thread` (the thread whose session it shows, or nil: the sandbox's own), `focused` (bool), `status` (`empty`, `connecting`, `connected`, `reconnecting`, `closed`, `error`) |
| `overrides` | Screens running an override file, by name: `path`, `stale` (made for an older built-in; see "Where screens live") |
| `kept` | What features asked the app to keep across runs (`Action::Remember`), by feature then key |
| `surface.release`, `surface.focused` | The key that gives the keyboard back from a picture surface (`⌘Esc`, `Ctrl+Esc`); the id of the surface that has the keyboard, or nil |
| `platform` | `macos`, `linux`, `windows` |
| `window` | `w`, `h`: the window's size in points (the plan dialog moves its header into the scrolling part on a short window) |
| `groups` | Each sandbox's group colour (`#rrggbb`), by name; absent for a sandbox in no group (a sandbox in no group and no workspace takes a hue of its own while the list draws a session block for it, several sessions: `App::own_hues`). The web UI's hue first (chats share one, a workspace folder's from its path), then made distinct: a group within 40° of a hue already taken (chats first, then workspaces by path) moves to the nearest free hue, so two groups never share a background; it can then differ from the web UI's (`theme::group_colors`) |
| `group_look` | By group colour (as `groups` gives it): `{ tint, hover, label }`, the list's block, its header hovered and the group's label, in the theme drawn now (`theme::group_tints`) |
| `theme` | The theme drawn: `dark` or `graphite` |
| `sidebar` | `w` (its width in points, which the person drags, 200 to 420) and `shown` (Cmd/Ctrl+B hides it) |
| `hover_zone` | The [hover zone](#hover-zones) the pointer rests in (this screen's), or nil |
| `drag` | A drag of this screen under way ([Dragging](#dragging)): `drag` (what the dragged element carries), `over` (the name of the `drop` target under the pointer, or nil), `at` (`before` or `after`: the half of that target the pointer is in, or nil); nil when nothing is dragged |
| `sidebar_menu` | A menu of the sandbox list (a row's ⋯) is open: the list holds its order until it shuts |
| `covered` | Something sits over the view drawn in the pane area: the core's dialog, a modal, Jarvis's proposal, the palette, or an overlay drawn over the base view (read only, `App::covered`). What the BASE view reads: Sessions draws its send controls disabled then, and its Rust refuses to send whatever the screen draws |
| `covered_top` | Something sits over whatever view is on top: the core's dialog, a modal, Jarvis's proposal or the palette, never an overlay (read only, `App::covered_top`). What an OVERLAY reads for its own actions: Canvas (Ask, Send, its files) is drawn over the Sessions base in GUI and must not take the base's `covered` for its own. The core's dictation uses the same split: `covered` for the Sessions composer, `covered_top` for a field of an overlay or a panel (Requests, Jarvis) |
| `shortcuts` | Every keyboard shortcut of the app, in order: `keys` (keycaps, `{ "⌘", "K" }`) and `what` (what it does). Help draws this list |

`data.jarvis` (every screen gets it; the `jarvis` screen draws it):

| Key | What |
|---|---|
| `open` | The panel is open |
| `status` | Jarvis's sandbox: `unknown` (not asked yet), `absent`, `creating`, `starting`, `running`, `stopped`, `failed` |
| `error` | Why it failed, or nil |
| `working` | Jarvis is on a turn (thinking) |
| `sending` | A message is on its way |
| `log` | The conversation, oldest first: `id` (number), `who` (`me`, `jarvis`, `note`, `error`), `text` (Jarvis's answers are Markdown: draw them with `markdown`), `reading` (bool: being read aloud) |
| `pending` | Proposals waiting for the person: `id`, `summary`, `risk` (`low`: a typed or spoken yes approves it; `high`: only a click on the core's dialog). No diffs: the dialog is the core's |
| `voice.installed` | The daemon has the voice |
| `voice.hears`, `voice.speaks` | This machine can record and transcribe; can read aloud |
| `voice.recording`, `voice.level` | Push-to-talk is recording; its loudness, 0 to 1 |
| `voice.reading` | Something is being read aloud |
| `voice.key`, `voice.key_note` | The push-to-talk key's name (`F8`), and why there is none, when there is none |

## Elements

Every element is a function that takes a table: positional entries are its
text or its children, named entries are its props. `text "hi"` is `text{ "hi" }`.

- An unknown element, an unknown prop or a value of the wrong type is an
  error naming the element and the prop (`text: unknown prop 'colour'`).
- In a list of children, `false` means "nothing here", so
  `cond and badge{ "x" } or false` works. A plain string child is a `text`.
- Sizes are in points. Where a prop says *space*, *radius*, *size* or
  *colour*, it also takes a [theme](#theme) name.

### Common props

Every element takes these.

| Prop | Value | Effect |
|---|---|---|
| `key` | string | Names the element for scripts and tests (`tap` by key, `--tree`). Keep keys unique: the first match wins |
| `help` | string | Tooltip after the pointer rests on the element |
| `w`, `h` | number or `"full"` | Width, height (`"full"`: the parent's) |
| `min_w`, `max_w`, `min_h`, `max_h` | number | Bounds |
| `grow` | number | Takes that share of the free space along the parent's direction (CSS `flex: g 1 0`) |
| `pad`, `px`, `py` | number or space | Padding all round, left and right, top and bottom |
| `fill` | colour | Background |
| `border` | colour | 1 pt border. A field's edge or a state's (a toned card); containers (cards, menus, dialogs) stand apart by lightness and `lift`, not by a border |
| `radius` | number or radius | Rounded corners |
| `opacity` | 0 to 1 | |
| `pin` | `{ left =, top =, right =, bottom = }` (any of them; numbers or space) | Out of the parent's flow, pinned to those edges of its padding box: a toolbar over the end of a row |
| `lift` | `"card"`, `"raised"`, `"float"` or `"overlay"` | The theme's elevation (`theme::elevation`), drawn as soft layered shadows and a faint light hairline: `card` the hairline alone (a card or a tile on its panel, in place of a border), `float` for a card that floats over a screen (the explorer's saved toast), `overlay` as menus and dialogs. Any other word: none |
| `reveal` | bool | Drawn only while the nearest `hover_group` above it is hovered or holds the keyboard focus. It stays pressable and reachable with Tab (reaching it lights the group). Use it for a row's secondary actions, and keep them in the row's menu too: a touch or trackpad user who never hovers reaches them there |
| `conceal` | bool | `reveal`'s opposite: drawn at rest, gone while the nearest `hover_group` is hovered or holds the keyboard focus, with the same motion (at once as the pointer comes, a fade as it goes). Gone, it takes no pointer, so its `help` would never show: say what it says in the row's. For what rests in the room a row's revealed actions take (an agent's mark). Not with `reveal` |

A key you do not set is made for you on elements that react: `<on>-<arg>`
(`stop-docs` for `button{ on = "stop", arg = "docs" }`), or the `id` for
`input`, `menu`, `select`, `split`.

### `text`

Text. Positional: the string (a number is shown as its digits).

| Prop | Value | Default |
|---|---|---|
| `color` | colour | `text` |
| `size` | number or text size | 13 (`body`). `read` (15) for what is read at length: the conversation, a dialog's or a card's sentences |
| `weight` | `normal`, `medium`, `semibold`, `bold`, or 100 to 900 | `normal` |
| `mono` | bool | false. The terminal's font, for what is code: a path, a command, an id, a key, a hash. Everything else is Inter, the app's face (bundled by Rune); `mono` also keeps a wrapped text monospace. On a line that also holds Inter text (a text, a badge, a label), one line of it draws on Inter's baseline; beside icons or dots alone it keeps its own |
| `tabular` | bool | false. Figures of one width (Inter's tabular numbers): counts, sizes and times that line up in a column, without the monospace face |
| `wrap` | bool | false: one line. A wrapped text is a sentence or more: Inter at the reading line height (1.5, `theme.line_height_read`), as Markdown and the core dialogs' sentences are; `SBXW_DESKTOP_PROSE=mono` keeps everything monospace, the old look |
| `truncate` | bool | false. One line cut with an ellipsis when it does not fit (give it `grow = 1` in a row) |
| `pills` | `true` or a sandbox name | none. Keyword pills: each `[[Word]]` or `[[Word: detail]]` in the string is drawn as a calm capsule (the brackets dropped, regular weight, the word in the body text tinted toward its tone, the detail in the body text, on a faint tint of the tone), wrapping with the text, when the daemon's `[emphasis]` switch is on (`true`: the global switch; a sandbox's name: that sandbox's, and the app's own preference for it). Use it for words an agent wrote. See [Keyword pills](#keyword-pills) |
| `selectable` | bool | Unset: the core's default, below. The person can select the text and copy it (drag, double or triple click, Cmd+C; Ctrl+C off macOS), as read-only text: an I-beam, no Tab stop, a press elsewhere clears it. `false` opts out; `true` opts in where the default is off (inside a pressable row a click still presses the row, a drag selects without pressing: Sessions' step lines). Never on an input (a secure field cannot be selected). Also on `markdown` |

Sizes under 12 are drawn at 12 (nothing a person reads is smaller); a
`weight` of `bold` is drawn semibold (600).

```lua
text{ "Sandboxes", size = "sm", weight = "semibold", color = "text-muted" }
```

### `row`

Children side by side. Children are centred vertically.

| Prop | Value | Effect |
|---|---|---|
| `gap` | number or space | Between children |
| `align` | `start`, `center`, `end`, `stretch` | Cross axis (vertical); default `center` |
| `justify` | `start`, `center`, `end`, `between` | Main axis |
| `hover` | colour | Background under the pointer |
| `on`, `arg` | action name, any value | The whole row is pressable (a button for screen readers, named by its `help`); `hover` defaults to `surface`. Enter presses it when it has the keyboard |
| `on_space` | action name | With `on`: called with the same `arg` when Space is pressed while it has the keyboard (the sandbox list: start or stop) |
| `wrap` | bool | `row`: its children go onto as many lines as they need (a line of chips) |
| `on_left`, `on_right` | action name | With `on`: called with the same `arg` when Left or Right is pressed while it has the keyboard (a tree: fold, open in place; the explorer's folders) |
| `hover_group` | bool | Its `reveal` children show, and its `conceal` children give way, while it is hovered or the keyboard focus is in it |
| `hover_zone` | string | `row`/`column`: one hover zone with every element of this screen that names the same zone, even apart in the tree (a row and the block under it). The core tells the screen where the pointer rests in `data.app.hover_zone` ([Hover zones](#hover-zones)) |
| `group` | `list` | Its pressable children (with `on`) are one list: Up and Down move the keyboard between them |
| `drag` | string (1 to 200 bytes) | `row`/`column`: the pointer can drag it, carrying this string ([Dragging](#dragging)). A press without movement is still its press (`on`) |
| `drop`, `on_drop` | string, action name | `row`/`column`: a drop target named `drop`; a dragged element released over it calls `on_drop` with the name as `arg` and `{ drag, at }` as `value`. Always together |
| `selected` | bool | With `on`: the selected item (screen readers say so) |
| `keep_focus` | bool | With `on`: a press leaves the keyboard focus where it is (the rows of a completion list, under a field that keeps the keyboard) |
| `selection_group` | bool | false. The `selectable` texts inside are one selection of their own, in order: a drag crosses from one into the next, Cmd+C copies them joined by new lines (Sessions' conversation). Every screen is already one (below); a group inside it keeps its own selection |
| `selection_menu` | `{ items = { ... }, on = "<action>" }` | With `selection_group` and a `key`: a small menu over the last line of a selection made inside it, once the button is released. `items` as a `menu`'s (1 to 12). A pick calls `on` with the item's id and what was selected (below) |
| `marks` | list of `{ key, from, to, quote, tone }` | With `selection_group`: ranges painted on its texts in a tone's tint (default `amber`). A mark paints only while its text still holds `quote` at `from`..`to` (below) |
| `clip` | bool | What overflows it is cut at its edges (a line of badges that may not fit) |
| `shortcuts` | list of `{ what, key, ... }` | Lines under its `help` in the tooltip, each what a key does with its keycaps: `shortcuts = { { "Open its terminal", "Enter" }, { "Start or stop", "Space" } }` |
| `paint` | `{ strokes = { { points = { x1, y1, x2, y2, ... }, width = 2, color = "blue" } }, dots = { { x =, y =, r =, color =, hollow = } } }` | Vector drawing in the element's own points from its top-left, under its children (Rune's `Shape`: round-capped polylines, dots as filled discs or rings). At most 400 strokes, 600 dots, 8000 points. Give the element its `w` and `h`; put pressable parts over it as `pin`ned children. The Worktrees graph draws with it |
| `folds` | bool | `column`: its children fold open and shut smoothly. A child that grows or shrinks (a block that expands) glides to its new height over about 0.18 s, ease-out, and what it gains or loses fades; only in answer to the person's press or key, never for data that arrives; off under the system's reduced motion |
| `frame` | `compose` or `plain` | The box is one field with what sits beside it: a chat input with its Send (`compose`: the composer's ground, edge and `composer` corner), or a search with its button (`plain`). The field inside (an `input` or `textarea`) draws bare, no ground, edge, padding or ring of its own; the frame shows the focus ring while anything in it has the keyboard, and looks closed when its field is disabled. Give the frame its padding. Dictation still finds a `tone = "compose"` field inside |

```lua
row{ gap = 8, w = "full", dot{ tone = "green" }, text{ "running" }, spacer{}, text{ "2" } }
```

**Selecting text, by default.** A `text` or `markdown` with no
`selectable` of its own can be selected and copied (`screen.rs`,
`selectable_default`), except:

- inside a pressable `row` or `column` (one with `on`), at any depth: a
  click there presses it, as before (a list row, a card, a tab);
- in the window's chrome, the `topbar` and `sandboxes` screens
  (`screen::chrome`, the one place that names them): labels beside controls.

Never selectable, whatever a screen says: the text of an `input` or
`textarea` (they have their own selection), a secure field, a terminal's
grid (its own selection), a canvas, and the labels of a `button`, `menu`,
`select`, `checkbox` or `badge`. What is copied is the text as drawn: a
value the screen masks copies as its mask (the core never has the value
behind it), a pill as its word. A truncated text is selected whole and
copies its whole string, not the part drawn: right for a path or a title,
which is what a cut text holds. Each screen is one selection: a drag crosses
from one text into the next (joined by a new line, by a tab side by side);
Cmd+A, once a text of the screen was clicked, selects that screen's texts,
never the whole window; an app shortcut on Cmd+A or Cmd+C wins over it. A
press on a text takes the keyboard from a terminal as a press on any text
does (it always did); typing goes back with a click on the terminal. The
core's screen-error banner can be selected in every screen.
The core's own dialogs follow the same rule: the Confirm's title, lines,
grants, preview and error, Jarvis's proposal (its summary, changes, diff,
results) and the notice's message can be selected, each dialog one
selection; their buttons, boxes and secret fields cannot, and a click
answers or runs nothing more than before (a click on the notice still runs
it; a drag selects it, and Cmd+C copies its whole message).

**A menu on a selection, and marks.** A `row` or `column` with
`selection_group = true` and a `key` (no `/`, not starting with `#`) may
offer a `selection_menu`. When a selection inside it is released (never
while the button is held), the core draws a small menu over the
selection's last line, as the app's other menus are drawn: Escape or a
press elsewhere closes it, a press on it leaves the selection alone. On the
keyboard, Cmd+Shift+R (Ctrl+Shift+R off the Mac) opens it, its first item
focused; the arrows move along it, Enter picks. The chord is the
selection's only while a selection lies in such a box and no terminal grid
has the keyboard; otherwise it goes on untouched (a terminal keeps it). A
pick calls the screen's action `on` with the item's id as `arg` and as
`value`:

```lua
{ item = "comment", texts = { { key = "t1", from = 6, to = 10, quote = "beta" } } }
```

One entry per text the selection touches, in reading order. `from` and
`to` are byte offsets (0-based, `to` excluded) in the text as drawn, and
`quote` is that part of it, so the screen gets nothing it did not draw. A
`text` gives its `key`. A `markdown` gives one entry per block, keyed
`<its key>-b<n>` (a list item `-i<n>` after it, a table cell `-r<n>-c<i>`),
with offsets in the block as drawn (no `**` or backticks); a code block has
no key (`key` is nil). A text without a key gives `key = nil`.

`marks` paint ranges on the texts of the same box, keyed as above:
`{ key, from, to, quote, tone }`, where `to - from` is `#quote` (1 to 16000
bytes), `tone` one of `neutral`, `blue`, `green`, `amber`, `red`, `purple`
(the theme's tints; default `amber`). A mark paints only while its text
still holds `quote` at `from`..`to`: when the text changes under it, it
stops painting, and the screen decides what to do with it. At most 1000.

```lua
column{ key = "doc", selection_group = true,
  selection_menu = { on = "remark", items = { { id = "comment", label = "Comment", icon = "chat" } } },
  marks = state.marks,
  markdown{ key = "body", data.text } }
```

A field on a row (an `input` or `select` without its own `w`, `grow` or
`min_w`) takes the room its neighbours leave, down to 160 pt, so a button
beside it never leaves the row: `row{ gap = 8, w = "full", input{...},
button{...} }` needs nothing more. A row holding a control (a button, a
checkbox, a field, a menu) wraps onto a second line when its parts do not fit
side by side, unless it holds a `truncate` text without `grow` (that text is
meant to give way instead); the top bar and the sidebar keep their own fit. A
modal whose screen has no `scroll`, `split` or grown part is as tall as its
content, up to the window's room, then scrolls.

### `column`

Children one under the other. Same props as `row`; `align` is the horizontal
axis and defaults to `stretch`.

```lua
column{ key = "row-docs", on = "open", arg = "docs", on_space = "toggle", hover_group = true, gap = 2, px = 8, py = 8, radius = "sm",
  text{ "docs", weight = "medium" }, text{ "running", size = "sm", color = "text-muted" },
  button{ icon = "terminal", variant = "ghost", on = "bash", arg = "docs", help = "Open a shell", reveal = true } }
```

### `list`

A list on a card (`surface`, the `card` corner and hairline, no border):
each child padded (12 pt left and right, `gap` above and below, default 8),
with a 1 pt line between children.

| Prop | Value |
|---|---|
| `gap` | number or space: vertical padding of each item |

```lua
list{ text"web-app", text"docs" }
```

### `scroll`

A vertical scroll area (wheel, trackpad, Page Up/Down). It fills the space
its parent leaves unless it has `h` or `grow`. **Its parent needs a bounded
height**: give the columns above it `h = "full"`.

| Prop | Value | Effect |
|---|---|---|
| `gap` | number or space | Between children |
| `stick_bottom` | bool | Opens at the end and follows it while scrolled to the end (logs, chats) |
| `fade` | number | Its top and bottom edges fade over that many points where content is hidden under them, so a cut list shows it scrolls (the plan dialog's threads) |

```lua
column{ h = "full", text"Log", scroll{ gap = 2, stick_bottom = true, text"line 1", text"line 2" } }
```

### `button`

Positional: the label (may be left out when there is an `icon`; then give it
a `help`, which is also its name for screen readers). A button is at least
28 pt square (24 with `dense`, 32 with `large`), its icon centred; it is a
Tab stop and shows the focus ring (2 pt in `focus`, 2 pt outside) when the
keyboard reaches it. It has no border of its own: its face is a step
lighter under the pointer, and a press darkens it and shrinks it a little
(0.97; the shrink is off under reduced motion). The common `border` prop
gives it a 1 pt edge (`border = "border"`) where a few buttons sit on the
ground with nothing around them and must read as buttons at rest: the
sidebar's header (New, Hide sandboxes), the top bar's Leads only and Dashboard. That edge is decorative, a hairline
in `border`, not the 3:1 edge a field takes (`control-border`): the
button's label and icon say what it is. An icon alone on the `primary` face is round
(the composer's Send).

| Prop | Value | Effect |
|---|---|---|
| `on` | action name | Required unless `disabled`. Called on press |
| `arg` | any value | Passed to the action |
| `variant` | `neutral`, `primary`, `danger`, `ghost` | `neutral` (default): a grey face; `primary`: the filled `primary` face (green in Dark, orange in Graphite), for the one thing a dialog is for; `danger`: red label, red tint under the pointer; `ghost`: no face until hovered |
| `icon` | icon name | Before the label |
| `color` | colour | The label's and icon's colour |
| `disabled` | bool | Greyed, not pressable |
| `busy` | bool | Its action is running: keeps its colours, a small spinner takes the icon's place (or leads the label), presses are ignored; reads as busy to screen readers; Reduce Motion: the ring rests. Use it, not `disabled`, while a request to the daemon runs; `disabled` wins if both are set |
| `dense` | bool | 24 pt instead of 28, 12 pt label: for bars that are dense on purpose |
| `keys` | list of strings | Its shortcut, drawn as keycaps in its tooltip after the `help` text: `keys = { "⌘", "K" }` |
| `tab_stop` | bool | `false`: left out of the Tab order, still pressable (a row's secondary actions, which its own keys and its menu reach) |
| `hover` | colour | The fill under the pointer, in place of the variant's (a stop button that turns `red-tint`) |
| `tone` | `green`, `red`, `amber`, `blue`, `purple`, `neutral` | Its colour by meaning ([Colour by meaning](#colour-by-meaning)): the icon (and a ghost button's label) in that colour, its tint under it on hover and keyboard focus |
| `compact` | bool | One text line tall: a 20 pt face inside a 24 pt target (a row's start, stop and +) |
| `large` | bool | 32 pt, a 16 pt inset: a control in content (a dialog's or a form's buttons, the composer's Send). The chrome (bars, rows) keeps 28 and 24 |
| `label` | string | The name screen readers read, in place of its text (an icon alone reads its `help`): where the visible word is only a state (the top bar's Leads only shows "off", reads "Leads only: off") |

```lua
button{ icon = "stop", on = "stop", arg = sb.name, color = "red", help = "Stop", keys = { "Space" } }
```

### `input`

A one-line text field. The core holds the text while it is typed; the
screen hears it through its actions.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. Names the field (also its key) |
| `value` | string | The text. Applied when it differs from the last `value` the screen gave, so a screen can clear the field after a submit by rendering `value = ""` |
| `placeholder` | string | Shown while empty |
| `on` | action name | Called on every edit, `value` = the text |
| `on_submit` | action name | Called on Enter, `value` = the text |
| `arg` | any value | Passed to both |
| `secure` | bool | Bullets instead of characters (no copy, no undo) |
| `size` | number or text size | 13 (`body`); `read` (15) for what a person writes to an agent |
| `large` | bool | 32 pt tall, as `button`'s: a field in a form or a dialog |
| `disabled` | bool | Read only |
| `tone` | `compose` or `plain` | `compose`: a chat input, where the person writes to an agent (the Sessions composer, Jarvis's input, Canvas's ask and remarks, a request's answer). It gets the `compose` ground, raised above the panel, and dictation (F9 held, or the `dictate` intent) writes there. Filters, searches and forms stay `plain` (the default) |

```lua
input{ id = "filter", value = state.filter, placeholder = "Filter", on = "filter" }
-- actions.filter = function(state, _, text) state.filter = text end
```

### `textarea`

A text field of several lines: Return is a new line, Cmd+Return (Ctrl+Return
off macOS) submits. With `enter = "send"`, Return submits too and
Shift+Return is the new line. Either way a held Return submits once, and a
Return that confirms an input method's composition (IME, dead keys) never
submits. The core holds the text, as for `input`.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. Names the field (also its key) |
| `value` | string | The text, applied as `input`'s |
| `placeholder` | string | Shown while empty |
| `rows` | number | Visible lines, 1 to 40 (default 4); more text scrolls. Lines are 1.5 times the size apart (`theme.line_height_read`) |
| `size` | number or text size | 13 (`body`); `read` (15) for the composer |
| `on` | action name | Called on every edit, `value` = the text |
| `on_submit` | action name | Called on Cmd/Ctrl+Return (and Return with `enter = "send"`), `value` = the text |
| `enter` | `newline` or `send` | What a plain Return does: a new line (the default), or `on_submit` (Shift+Return is then the new line). Only the Sessions composer sends on Return: a chat box where one message is the norm. Every other field keeps the default |
| `on_list_key` | action name | Set while the screen shows a completion list for this field: plain Up, Down, Tab, Return and Escape call it with `"up"`, `"down"`, `"tab"`, `"enter"`, `"escape"` (and the same `arg`) instead of editing or submitting; the keyboard stays in the field. Leave it unset when no list shows |
| `arg` | any value | Passed to both |
| `disabled` | bool | Read only |
| `tone` | `compose` or `plain` | `compose`: a chat input, where the person writes to an agent (the Sessions composer, Jarvis's input, Canvas's ask and remarks, a request's answer). It gets the `compose` ground, raised above the panel, and dictation (F9 held, or the `dictate` intent) writes there. Filters, searches and forms stay `plain` (the default) |

```lua
textarea{ id = "answer", value = state.answer, rows = 5, placeholder = "Your answer", on = "typed", on_submit = "send" }
```

### `image`

A picture a feature gave the core (`Action::Image { key, bytes }`): the core
decoded it, with its limits, so a screen never touches the bytes. Drawn at its
own size, scaled down to fit `max_w` and `max_h`. A key nothing registered
draws "picture not loaded".

| Prop | Value | Effect |
|---|---|---|
| `key` | string | Required. The picture's key, as the feature registered it |
| `max_w`, `max_h` | number | The largest size it is drawn at |
| `fit` | `fit` or `fill` | Letterboxed (default) or cropped to the box |

```lua
image{ key = "shot-web-app-1", max_w = 320, max_h = 200 }
```

### `surface`

A feature's live picture (a sandbox's browser): drawn and fed by the core
(`src/surface.rs`), it takes the space its parent leaves (put it last in a
`column` that fills the panel). The picture is scaled to fit, aspect kept,
letterboxed. A press gives it the keyboard; the person's pointer, keys,
input-method text and paste go to the owning feature's Rust in the picture's
own pixels, never to the screen. The app keeps its own keys: the global
shortcuts, push-to-talk, F6 (the feature may move the focus to its own
field), ⌘ or Ctrl with + - = 0, and the release key, ⌘Esc on macOS and
Ctrl+Esc elsewhere, which gives the keyboard back: say it in the chrome
(`data.app.surface.release`). The screen draws only the chrome around it; an
`id` no feature owns draws a grey line saying so.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. The surface's id, as its feature declares it in `surfaces` |

```lua
surface{ id = "browser" }
```

### `canvas`

A feature's canvas (Canvas's review surface): pictures, numbered pins and
note cards on an infinite surface, drawn by the core
(`src/surface_canvas.rs`). The person pans (drag the ground, the wheel, two
fingers, the middle button) and zooms (pinch, ⌘ or Ctrl with the wheel)
without the screen running; presses that mean something (select, move,
resize, place a pin, a note, an example picture) go to the owning feature's Rust as
`SurfaceEvent::Canvas`, never to the screen. It takes the space its parent
leaves. An `id` no feature declares in `surfaces` draws nothing and hears
nothing. Each picture sits on a mat (`canvas-mat`, a `canvas-mat-edge`
hairline); a selected item has an accent ring outside it, and a resize
handle on its corner only when it is drawn large enough (8 % of its smaller
side, 6 to 12 pt). Fit leaves room for the round bands above and the
captions below.

**The ground** is the scene's choice (Canvas's bar: `canvas_ground`, kept as
`features.canvas.ground`): White (the default), Dark (the theme's `bg`), or
Follow theme (Dark for the dark themes; a light theme, if one comes, picks
White). Everything on it is drawn in the canvas's own tokens (`canvas-*` in
`theme.rs`): a fixed light palette on white, the active theme's tokens on
dark, so the dark ground looks as the canvas always did. Their contrast is
`theme::tests::canvas_pairs_reach_the_level_on_both_grounds`.

**The dot grid** sits inside the world, under every item, so a live pan or
pinch moves it without a build. Dots are 24 world points apart at 100 %;
the spacing doubles as you zoom out and halves as you zoom in, so it stays
16 to 32 pt on screen. A dot is 1 pt in radius on screen (1.25 on dark,
`border` at 70 %). One build draws only the dots of the view and a 50 %
margin, as one shape (a zero-length round line per dot, one small GPU quad
each), at most 16,000: the margin shrinks first, and a view too large even
without it gets a coarser spacing. A 2560 x 1440 pt full-screen view at
16 pt is about 14,600 dots. With `SBXW_DESKTOP_PERF=1` each build logs
`perf: canvas dots: <n> at <step> pt <ms> ms`. The outgoing spacing does not
fade yet when the level changes.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. The canvas's id, as its feature declares it in `surfaces` |

```lua
canvas{ id = "canvas" }
```

**Its own window.** The Canvas view can open in a second window
(`canvas_window {to = "window"}`: its bar's "Open in a window", ⌃⌥O on
macOS and Alt+O elsewhere, the palette), which goes full screen with ⌃⌘F
on macOS (F11 elsewhere), the green button, or its "Full screen" button.
Asking again brings that window to the front: there is one canvas window.
The view is in one place at a time: while it has its window, the main
window's Canvas overlay says so ("Open in its window", "Bring it back
here"), and closing the window, or `canvas_window {to = "main"}`, shows it
over the panes again. The screen itself is the same file: its Luau state
moves to the window for the window's turns (`src/windows.rs`), so nothing
here changes. `canvas_ui.windowed` is true there, and `canvas_ui.win_w`
is the window's width (the screen lays out by it instead of
`app.overlay.w`). A confirmation asked for in that window (Send, Ask,
Delete) is the core's, drawn and answered in that window; one that rises
in the main window (or Jarvis's proposal, the copy offer, the palette)
holds the canvas window behind a scrim that says where to answer.

**Diagrams.** A diagram an agent added (`canvas_add_diagram`, sbxw's
schema: `crates/core/src/diagram.rs`) is one item of the world, at its
place, moved like a shot (its origin goes through the edit route's
`layout`). The core draws it (`src/surface_diagram.rs`): nodes by shape
(process a rounded box, decision a diamond, start and end round, store,
external, actor, note), their label and second line, edges routed at draw
time as orthogonal elbows with an arrowhead (solid, dashed, emphasis,
error), lanes as bands, groups as frames, a sequence as lifelines with its
messages in rows. Every text is the agent's, cleaned and cut as the core
does, drawn as text. Below 30 % zoom the labels are left out. Each node is
a button named by its label; each edge is named "A to B: label". With the
Select tool: drag a node (its edges follow; a lifeline moves sideways
only); drag from the selected node's handle to another node (a new edge)
or to empty ground (a new node, linked); drag a message up or down (a new
row); double click a node or an edge to rename it in place (Enter keeps,
Escape drops); double click the diagram's ground for a new node. A press
gives the surface the keyboard: Enter renames, Tab adds a linked successor,
Delete or Backspace removes (a node takes its edges), ⌘Z and ⇧⌘Z undo and
redo (100 steps a diagram, kept by the feature). Each edit is checked
against the core's limits before anything is sent, then the whole diagram
is saved (`POST /api/canvas/:id/diagrams/:did`, one save in flight, edits
made meanwhile going in the next); a 409 shows "Reload" and "Reapply my
change". "Lay out again" sends every node without a place, so the
daemon's own layout places them: one undo step. The screen's bar for the
diagram (`canvas_ui.diagram`, the `canvas_diagram` intent) stays while the
canvas holds diagrams, so the surface never moves when one is selected.

### `icon`

Positional: an [icon](#icons) name.

| Prop | Value | Default |
|---|---|---|
| `color` | colour | `text` |
| `size` | number | 14 |

```lua
icon{ "folder", size = 11, color = "text-muted" }
```

### `badge`

A small label on its tone's tint, in its tone's colour (no frame, the `xs`
corner). Positional: its text.

| Prop | Value | Default |
|---|---|---|
| `tone` | `neutral`, `blue`, `green`, `amber`, `red`, `purple` | `neutral` |
| `pill` | bool | A round bubble holding a count alone: the tone's colour filled, the number in the page's dark (the list's network count) |

The web UI's meaning: blue is focus or "a pane", amber "needs you", green
"done" or running, red an error.

```lua
badge{ "⚑ 2", tone = "blue", help = "sbx waits for you to decide something" }
```

### `dot`

A status dot, 8 pt (`theme::dot::SIZE`), a mark only (screen readers skip
it: say the state in a word or a `help` beside it). Its shape tells the
states apart without colour.

| Prop | Value | Default |
|---|---|---|
| `tone` | as `badge` | `neutral` (grey) |
| `shape` | `solid` (a disc), `ring` (a 1.5 pt circle), `target` (a 12 pt ring around a disc, `theme::dot::TARGET`), `broken` (an open ring, a quarter gone) | `solid` |
| `pulse` | `true`: its opacity breathes from 1 down to `theme::pulse::LOW` and back every `theme::pulse::PERIOD` (1.8 s). The one motion at rest: see the motion rule (Theme) | `false` |

```lua
row{ gap = 8,
  dot{ tone = sb.status == "running" and "green" or "neutral" },
  dot{ tone = "blue", pulse = true },       -- the sidebar's working session
  dot{ tone = "amber", shape = "target" },  -- wants you
}
```

### `split`

Two children, the first taking `ratio` of the length, with a 6 pt handle
between them that the person drags. The core keeps the ratio from then on.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. The handle's key is `<id>-handle` |
| `vertical` | bool | true: side by side (a vertical handle); false (default): one above the other |
| `ratio` | 0.1 to 0.9 | The first child's share when the split first shows (default 0.5) |
| `min_a`, `min_b` | points | The least length the first, the second child keeps (default 0: only the 0.1 to 0.9 range). The handle stops there, a ratio stored before (or in a larger window) shows inside it, and the layout never gives less. When both cannot be kept, the first keeps its minimum and the second takes what is left |

```lua
split{ id = "detail", vertical = true, ratio = 0.35, column{ text"list" }, column{ text"detail" } }
```

### `spacer`

Empty. With no `w`, `h` or `grow` it grows (pushes the next children to the
end of a row); with `w` or `h` it is a fixed gap.

```lua
row{ text"left", spacer{}, text"right" }
```

### `divider`

A 1 pt line across the parent.

| Prop | Value | Default |
|---|---|---|
| `vertical` | bool | false: horizontal, full width; true: vertical, full height |
| `color` | colour | `elevated` |

```lua
column{ text"above", divider{}, text"below" }
```

### `menu`

A button that opens a list of choices drawn by the core, above everything.
Positional: the button's label.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required. The button's key (unless `key`); the list is `<id>-list`, each item `<id>-<item id>` |
| `items` | list of items | Each a string (id and label) or `{ id = "...", label = "...", icon = "...", disabled = bool, help = "...", tone = "red", keys = { "Space" } }`, or `{ divider = true }`: a line between two groups |
| `on` | action name | Required unless `disabled`. Called with `value` = the picked item's id |
| `arg` | any value | Passed too |
| `icon` | icon name | On the button |
| `variant` | `ghost` | No face until hovered (and, with no label, no chevron: an actions menu); anything else: a neutral button's face |
| `disabled` | bool | |
| `dense`, `large`, `keys`, `tab_stop` | as `button` | 24 pt, 32 pt; the shortcut in its tooltip (its `help`); out of the Tab order |

The core draws every menu the same way (the row menus, selects, the pane
bars' overflow, the layout picker): a float on the translucent `popover`
ground over a blur, no border, the `menu` corner (12) and a soft shadow;
6 pt padding, 28 pt rows with the corner less that padding (6), the icons in
one column 12 pt before the labels, as wide as its longest row (measured in
the face it is drawn in) up to 320 pt (a longer label truncates; its tooltip
has it whole). Write labels short,
verb first ("Open shell", "Network", "Requests (3)", "Manage…", "Stop") and
put the explanation in the item's `help`, its tooltip. A `tone` colours the
item's icon by meaning; `red` (destructive) colours its label too. `keys`
are drawn as keycaps at the row's right end. It fades in and grows from 0.97
toward its button over 0.16 s and goes over 0.1 s (at once under reduced
motion).

The list closes on a pick, on Escape, on a second press of the button, or
on a press anywhere outside it (light dismiss, below). Up and Down move
between its items, Enter picks.

**Light dismiss, one rule.** A press outside closes, and does nothing else
(as a native menu does: it never reaches a terminal, a row or a button
under it): every menu and select, the pane bars' overflow, the command
palette, and a modal that holds nothing the person may have typed or
changed (Help; its feature declares `Slot::Modal { light_dismiss: true }`).
A modal with fields (New sandbox, the env file, templates, Setup, a plan,
New thread, the sandbox actions) does not close on a press outside: only its
cross, its Cancel and Escape close it, so a stray click loses nothing; that
is the default (`light_dismiss: false`). The core's approval dialogs keep
their own behaviour.

```lua
menu{ "Actions", id = "acts", icon = "more", on = "act", arg = sb.name,
  items = { { id = "bash", label = "Open a shell", icon = "terminal" }, { id = "stop", label = "Stop", icon = "stop" } } }
```

### `select`

A picker showing the current choice. Same list as `menu`.

| Prop | Value | Effect |
|---|---|---|
| `id` | string | Required (keys as `menu`) |
| `items` | list of items | As `menu` |
| `value` | string | The current item's id; its label shows, with a check in the list |
| `placeholder` | string | Shown when `value` matches no item |
| `on` | action name | Required unless `disabled`; `value` = the picked id |
| `arg` | any value | Passed too |
| `disabled` | bool | |
| `large` | bool | 32 pt tall, as `button`'s |
| `scope` | `"sandbox"` or a table | A scope picker, drawn by the core (below) |
| `switch` | bool | With exactly two items: a two-position switch drawn by the core (`src/switch.rs`): one track, both labels, a thumb that slides under the chosen one (the top bar's GUI \| TUI). A press on a label picks it, Space or Enter flips, Left and Right move, the thumb drags; `on` gets the picked id. Any other number of items: the plain select |

```lua
select{ id = "layout", value = "2c", on = "layout",
  items = { { id = "1", label = "1 terminal", icon = "single" }, { id = "2c", label = "2 side by side", icon = "columns" } } }
```

#### Scope pickers (`scope`)

Which sandbox a screen shows is its most important fact, so every scoped
screen draws it the same way, with one component the core draws
(`src/scope.rs`): `select{ ..., scope = "sandbox" }`.

```lua
-- In an overlay's title row ("Files in [web-app v] > thread-a x"):
row{ key = "title-slot", gap = 8,
  select{ id = "files-sandbox", value = ui.sandbox, items = ui.sandboxes, on = "sandbox",
    scope = { kind = "sandbox", narrow = thread, narrow_icon = "branch", clear = "branch_clear" } } }
```

- **The data shape**: `items` only says which sandboxes the screen offers
  (`{ id = <sandbox name> }`; labels are ignored); an item with `id = ""`
  is **All sandboxes** (its label, if any, is the text), listed first, and
  only a screen that has it offers it. Everything a row shows comes from
  the core's own data: status, group, group colour (the sidebar's), agent,
  open sessions. A name the core does not know is left out. `on` gets the
  picked id (`""` for All), as a `select`.
- **`scope` table**: `kind` (`"sandbox"`; another kind draws the plain
  select), `narrow` (a second level drawn after the capsule: a thread's
  worktree, a branch), `narrow_icon` (an icon name, default `branch`),
  `clear` (the screen's action its cross calls; no cross without it).
- **Counts and order** (Worktrees: `scope = { kind = "sandbox", all = true,
  counts = ui.counts, noun = "worktree", only = "counted", order = "count",
  counting = ui.loading }`): `counts` (`{ [sandbox] = n }`, the screen's
  number; the row's chip shows it in place of the open sessions, its
  tooltip "4 worktrees" from `noun`), `only = "counted"` (only the
  sandboxes counted above 0; the current one stays, its chip "no worktree"),
  `order = "count"` (the largest first, ties by tier, then by name; no group headings,
  each row keeps its group bar and names its group in dim text), `counting`
  (while the counts are read, an empty list says "Counting the worktrees…"
  instead of "No sandbox has a worktree"). `only` and `order` need `counts`.
  The filter field shows above 8 listed sandboxes.
- **Order** (every screen, by default): the Sandboxes sidebar's. Each
  sandbox's tier is the core's `scope::tier` (1 running with a live
  session, a session busy on background work included; 2 running without
  one, or starting; 3 stopped, stopping, failed, unreachable), the one rule
  the sidebar reads too (as `data.app.tiers`, `{ [sandbox] = 1 | 2 | 3 }`).
  A heading per sidebar block (Chats, a workspace of two or more), the block
  ranked by its best member and before an ungrouped sandbox of the same
  tier; a workspace of one is ungrouped, and ungrouped sandboxes after a
  group get a hairline (`<id>-ungrouped-<n>`). Inside a tier, the daemon's
  order (by name). The order is taken when the list opens and holds while it
  is open (a state change updates the word, never the row's
  place); the filter keeps it. `order = "name"` asks for the daemon's order
  grouped by workspace instead (no built-in screen does).
- **Closed**: a capsule in the sandbox's group colour (its fill the colour
  at 32% over `surface`, its edge the colour itself), the status dot (a
  ring when stopped), the name (clipped at 220 pt, whole in the tooltip),
  a chevron. All is neutral with a grid glyph; an empty value with no All
  shows the `placeholder`. A change of value plays one short pop of the
  name (none under reduced motion). It is a Tab stop (`combobox`).
- **In an overlay's title** (a `title-slot` row): the title reads "Files in
  [web-app]" ("in" dropped under 560 pt) and the overlay's frame takes the
  scope's colour: a 3 pt strip on its top edge (the group colour), the title
  band in a focused pane header's tint (`theme::bar_ground`), its edge.
  All, or a sandbox in no group: today's neutral frame.
- **Open**: the list under the capsule (`<id>-list`, 300 to 420 pt, never
  wider than the window; at most 420 pt tall and never past the window: its
  rows, `<id>-rows`, scroll inside under the pinned filter and All, the
  current row in view on open): All first, then each group under a heading in
  the sidebar's tint and label colour, a row per sandbox (`<id>-<name>`,
  All `<id>-`; a script's `wait:` knows `<id>-list`, then taps a row): the group's bar, name, open sessions, state
  (a word, no dot: the capsule keeps its dot, its only visible sign of the
  state), agent, a check on the current one. Above 8 sandboxes a filter field
  (`<id>-filter`) that matches names and group names. The keyboard starts
  in the field, else on the current row; Up and Down move, Enter picks
  (in the field: the first match), Escape closes only the list and gives
  the keyboard back to the capsule; a press outside closes it and reaches
  nothing else.
- **The sidebar**: while an overlay is scoped to a sandbox, that
  sandbox's row shows an eye before its buttons ("Shown in Files",
  `in-view-<name>`), from `data.app.overlay.scope` (`{sandbox, title}`,
  null for All or no scope). It follows a pick at once (the core pushes
  again when the overlay's scope moved) and goes when the overlay closes.
- **The status bar's versions** (`status-versions`, with `status-version-sbx` and
  `status-version-sbxw`): at the very left, "sbx 0.54.0" and "sbxw 4.1.3" from
  `data.daemon_state.versions`, caption size, muted, set apart by a gap. One the
  daemon does not send is left out, no placeholder. They are the first thing a
  narrow bar drops (before the bring-up's step label).

- **The status bar**: its git item (`status-git`, `src/shell/statusbar/git.rs`)
  names the repository and branch of the scope's sandbox, as
  `<repository>/<branch>` (its main checkout's branch, from the daemon's
  worktrees read). With scope All, or a screen about no sandbox, it is
  absent. Read only; no press.
- **Names are data**: text only, clipped, never a pill or a control.
- A picker a screen must draw itself (the Dashboard's two-line team rows) takes
  the same colours from `scope::look_json` (`fill`, `border`, `text`,
  `muted`, as `#rrggbb`) in its view model.

### `checkbox`

Positional: its label.

| Prop | Value | Effect |
|---|---|---|
| `value` | bool | Checked or not |
| `on` | action name | Required unless `disabled`; `value` = the new state (the opposite of `value`) |
| `arg` | any value | Passed too |
| `disabled` | bool | |

```lua
checkbox{ "Read only", value = state.ro, on = "toggle_ro" }
-- actions.toggle_ro = function(state, _, on) state.ro = on end
```

### `progress`

A 4 pt bar.

| Prop | Value | Default |
|---|---|---|
| `value` | 0 to 1 | 0 |
| `tone` | as `badge` | `blue` |

```lua
progress{ value = step / steps, tone = "green" }
```

### `markdown`

Text written in Markdown, drawn as it reads: paragraphs (blank lines between,
line breaks kept), `#` headings, `-` / `*` / `1.` lists, fenced code blocks
(```` ``` ````, monospace, wrapped), and inline `code`, `**bold**`,
`*italics*`, `[links](https://...)` and bare `https://` URLs. Code spans are
read first, so bold can hold code (`**run `ls`**`). Nothing else is
interpreted: no HTML, no images, no tables, and only `http` and `https` are
links (any other link shows its label as text). Positional: the string.

| Prop | Value | Effect |
|---|---|---|
| `color` | colour | Text colour (default `text`; headings are `text-bright`) |
| `size` | number or text size | Text size (default 13) |
| `on` | action name | Called when a link is pressed; `value` = its URL. Without `on`, links are drawn but do nothing |
| `arg` | any value | Passed too |
| `pills` | `true` or a sandbox name | Keyword pills in its prose (not in code, links, bold or italics), as `text`'s `pills` |
| `selectable` | bool | As `text`'s, the same default. Its paragraphs, headings, list items, table cells and code blocks can be selected and copied (the list markers cannot); no selection group of its own, so the screen's selection, or a `selection_group` around it, crosses it. A link still opens on a click |

```lua
markdown{ "Run **`sbxw up`** first, then see [the docs](https://example.org/sbxw).", on = "link" }
-- actions.link = function(_, _, url) return intent("open_link", { url = url }) end
```

### Keyword pills

Agents write a short label in double brackets beside what it describes
(`[[Done]]`, `[[Failed: 3 tests]]`, `[[Needs you]]`); `text` and `markdown`
with `pills` draw each as a pill. The rule is emphasis-core's, the same in
the terminal, the web UI and here (`desktop/src/emphasis.rs`): a word of 1 to
32 letters, digits, spaces or hyphens (a letter first, a letter or digit
last), an optional detail after `:` of 1 to 48 characters with no bracket,
one line. The vocabulary is the daemon's (`data.emphasis.words`); a word it
does not know is a pill in the neutral blue only when it starts with a
capital (`[[summary]]`, a code map's link, stays text). Tones: green settled,
red wrong, amber needs you, blue context, purple Jarvis and the team, cyan the
kind of work, and `danger` a filled red for what cannot be undone.

**Look** (views2, the same in the terminal and here): a capsule (radius half
its height; square where a soft wrap cuts it), 1.5 pt of air above and below
in the terminal so pills on consecutive lines never touch; the fill is the
tone at 10% over whatever is under it (the terminal's ground, or a coloured
line's own background, a diff's band); the word is the body text moved 45%
toward the tone, the detail the body text, both regular weight, each moved
until it reads at 4.5:1 on the fill; `danger` stays a filled red with white
text. `emphasis::TINT`, `WORD_MIX`, `AIR`, `span_radius`.

```lua
text{ r.question, wrap = true, pills = r.from }   -- the sandbox that wrote it
markdown{ m.text, on = "link", pills = true }
```

**Text, never anything else.** A screen gets a pill only as part of one
text element: the core turns the string into characters and styles (colour,
a rounded background) of that element. No marker can make a
control, a link, a key or an intent appear, whatever it holds (markup, an
intent's spelling, a URL): the parts stay characters
(`shell::layout_tests::pills_in_a_screen_never_make_a_control`). Pills are
never drawn in tooltips (`help`): they show the marker as written.

## Events and actions

Every event calls an action of the screen: **`action(state, arg, value)`**.

| Element | Event | `arg` | `value` |
|---|---|---|---|
| `button`, `row` / `column` with `on` | press | its `arg` | nil |
| `input` | `on`: each edit; `on_submit`: Enter | its `arg` | the text |
| `menu`, `select` | pick | its `arg` | the item's id |
| `checkbox` | press | its `arg` | the new bool |
| `markdown` with `on` | a link pressed | its `arg` | the link's URL |
| `row` / `column` with `drop` | `on_drop`: a dragged element released over it | its `drop` name | `{ drag = <the dragged element's string>, at = "before" or "after" }` |
| `row` / `column` with `selection_menu` | an item picked | the item's id | `{ item = <id>, texts = { { key, from, to, quote } } }` |

An action may change `state` (the screen renders again) and may **return**:
nothing, one intent, or a list of intents. Anything else is an error. A
button inside a pressable row calls only the button's action.

## Intents

`intent(name, args)` makes one. The list is closed: the core knows each
intent's arguments and their types, checks them, and refuses the **whole
batch** an action returned if one is wrong (unknown intent, unknown argument,
missing or mistyped one). The error shows in the screen's banner; nothing runs.

| Intent | Arguments | What the core does |
|---|---|---|
| `open_terminal` | `sandbox` (string, required), `mode` (`agent` default, `bash`, or `kit-add`: the pane where sbx's prompt for a waiting kit is answered), `thread` (string), `pane` | Opens that terminal in a pane and focuses it. The agent of a stopped sandbox starts it (the daemon runs `sbx run`); the list then shows it running |
| `start_sandbox` | `sandbox` (required), `pane` | Starts a stopped sandbox by opening its agent, as the web UI's Connect does |
| `stop_sandbox` | `sandbox` (required) | Closes its terminals, shows it `stopping…`, asks the daemon to stop it; the list follows |
| `select` | `sandbox` (string; none: nothing selected) | Sets `data.app.selected` |
| `sidebar` | `show`: `show`, `hide` or `toggle` | The sandboxes sidebar shown or hidden, remembered across launches (`data.app.sidebar.shown`); the pane area, terminals or Sessions, takes its width (each terminal resized once). Its header's `sidebar-hide` runs it; while it is hidden the rail's first entry `rail-sidebar` ("Show sandboxes") brings it back, its badge the sessions that want the person (amber). A `select` of a sandbox pressed elsewhere (the palette, Worktrees, the create jobs; not one a feature runs from its data) shows it first. No focus moves |
| `team_leads` | `show`: `show`, `hide` or `toggle` | Leads only on or off, the top bar's `top-lead` (`data.app.leads`: `on`, `can` (a team runs), `leaders` while on). On: the terminals show only the team leaders' panes (the layout before comes back when it goes off) and Sessions only the leaders' sessions, each followed by its threads'. One state for both base views, kept in the state file (`lead_mode`) and restored at start when a team still runs. Nothing happens while no team runs |
| `set_theme` | `theme`: `dark`, `graphite` or `toggle` (the next one) | The app's theme, remembered across launches; every surface switches at once (`data.app.theme` and `theme.mode` say which palette is drawn) |
| `set_layout` | `panes` (1 to 4, default 1), `split` (`columns` default, `rows`) | The old layout picker's: that many terminals per page, and the current page that many panes (empty ones added) in the old arrangement |
| `page_show` | `page` (from 1, required) | Shows that page of terminals |
| `page_step` | `back` (bool) | Shows the next page (`back`: the previous one), round |
| `page_new` | none | Adds an empty page at the end and shows it |
| `page_close` | `page` (from 1; none: the current one) | Closes the page: its panes' views close, the sessions go on; the only page is emptied instead |
| `pages_per` | `per` (1 to 6, required) | Terminals per page (1 is the tabbed view). Lowering it moves the overflowing terminals onto the following pages, in order; raising it moves nothing |
| `pages_view` | `view` (`tabs` or `grid`, required) | Tabs: one terminal per page; grid: the last count above one |
| `pages_gather` | none | Puts the open terminals back on as few pages as the count allows, in order; empty panes go |
| `pane_move` | `pane` (from 1; none: the focused one), `to` (`left`, `right`, `up`, `down`, required) | The pane trades places with its neighbour on that side, or, at the page's edge, docks along that whole side |
| `pane_rotate` | `pane` (as above) | The pane and its sibling switch between side by side and stacked (portrait and landscape) |
| `pane_to_page` | `pane` (as above), `page` (from 1; none: a new page) | Moves the pane to that page, which then shows; refused when the page is full |
| `panes_equalise` | none | The current page's splits share their room equally |

These rearrange views only: nothing is started, stopped or created, and a
terminal keeps its socket, history and size owner wherever its pane goes
(it fits once to its new place).
| `copy_text` | `text` (string, up to 100 KB) | Puts it on the clipboard; a notice says how much |
| `close_panes` | `sandbox` (string), `thread` (string; none: the sandbox's own session) | Empties the panes showing that session, terminals closed; with several panes shown, such a pane goes and the layout shrinks (after a thread is closed) |
| `toggle_jarvis_panel` | `open` (bool; none: toggles) | Opens or closes the Jarvis panel docked on the right; it narrows the terminals |
| `start_jarvis` | none | Creates Jarvis's sandbox the first time (a minute or two), or starts it, and opens its session; `data.jarvis.status` follows |
| `send_to_jarvis` | `input` (the `id` of this screen's input, required) | Sends what the person typed there to Jarvis, masked first. **The core reads the text itself**, from its own copy of the input: a screen cannot pass words of its own. Emptied once sent; kept, with the reason in the log, when it could not leave. A `yes` / `oui` or `no` / `non` typed and submitted with Enter answers the waiting proposal instead: a yes approves only a low-risk one, else the log says a click is needed |
| `talk_start`, `talk_stop` | none | Push-to-talk from a button: start recording; stop, transcribe, send to Jarvis (as `send_to_jarvis`, spoken) |
| `dictate` | `input` (the `id` of this screen's chat input, `tone = "compose"`, required) | The microphone beside a chat input: starts dictating into it, or stops. The words are transcribed and masked by the daemon, then put in the field at its caret as if typed (its `on` action fires): never sent. Refused in Rust under a dialog, a modal, Jarvis's proposal or the palette, while Jarvis listens, without voice, or into a disabled field; Escape cancels. The screen reads `data.app.dictation` (`recording`, `transcribing`, `notice`, each with `screen` and `input`; `key`, `available`) |
| `read_aloud` | `id` (a `log` entry's id) | Reads that message aloud |
| `stop_reading` | none | Stops reading aloud |
| `approve_proposal` | `id` (string) | **Risk: approval.** Opens the core's dialog for that proposal. It approves nothing: only the person's click on the dialog does |
| `refuse_proposal` | `id` (string), `reason` (string) | Refuses that proposal; Jarvis is told the reason |
| `open_link` | `url` (an `http://` or `https://` URL) | Opens it in the browser. Any other scheme is refused |
| `open_modal` | `screen` (required), `arg` (string) | Shows a feature's dialog screen over the window, one at a time; Escape or a press outside closes it. The screen reads `data.app.modal.screen` and `data.app.modal.arg` |
| `close_modal` | none | Closes the dialog screen |
| `open_panel` | `screen` (required) | Opens a feature's panel docked on the right, beside Jarvis's; several open show as tabs, one shown at a time |
| `close_panel` | `screen` (none: the one shown) | Closes that panel |

Features (`src/feat/`, see [Adding a feature](#adding-a-feature)) add
their own rows: each is listed, with its arguments, risk and what it does,
in `intents.json` next to the built-in screens, and in its feature's
section below.

`pane` is `"focused"` (default), `"spare"` (the first pane with nothing in
it, or a new pane while there are fewer than 4) or a number 1 to 4.

```lua
actions = {
  open = function(_, name)
    return { intent("select", { sandbox = name }), intent("open_terminal", { sandbox = name }) }
  end,
  stop = function(_, name) return intent("stop_sandbox", { sandbox = name }) end,
}
```

Each intent has a declared risk in the core. All of the above run when a
screen asks, except `approve_proposal`: an intent of risk *approval* is held,
and **the core** draws the question above every screen (for a Jarvis
proposal: its summary, risk, every change with its diff, Approve and
Refuse). A screen can neither draw that dialog, nor see it, nor press it.

The push-to-talk key (F8 by default, the daemon's `[voice]
push_to_talk_key`) and the panel's key (⌘J on macOS, F7 elsewhere) are the
core's: a terminal with the focus does not receive them.

## Keyboard

The core owns the app's chords (`src/shell/palette.rs`), and screens never
see them: Cmd/Ctrl+K the command palette (every sandbox, every top bar extra
and feature shortcut, the core's actions; a pick runs the same intents your
buttons run, through the same checks), Cmd/Ctrl+B the sandboxes sidebar
(the left rail stays and shows "Show sandboxes"; its header's button hides it too), Cmd/Ctrl+1 to 9 a pane of the current page, Ctrl+Tab and
Ctrl+Shift+Tab the next and previous page (also Cmd+Option+Right/Left on
macOS; in a terminal Ctrl+Tab was a plain Tab, so nothing is lost), Cmd/Ctrl+Shift+W closes the focused pane, Cmd/Ctrl with + − 0 zooms the
app (in a terminal: its text), Cmd+Shift+R (Ctrl+Shift+R elsewhere) opens
the menu of a selection in a box with a `selection_menu` (otherwise the key
goes on: a terminal keeps it), Escape closes the top-most menu, palette,
dialog or modal. While a terminal's grid has the keyboard only Cmd chords
(macOS) or Ctrl+Shift chords (elsewhere) are the app's. `data.app.shortcuts`
lists them all (Help draws it). What a screen does for the keyboard:

- every `button`, `menu` and pressable `row`/`column` is a Tab stop in
  reading order, with the focus ring; leave a row's secondary actions out
  with `tab_stop = false` when the row's own keys and its menu reach them;
- a list of rows: `group = "list"` on the container (Up and Down), `on` on
  each row (Enter), `on_space` for its second action (Space);
- name every icon-only control with `help`, and give its shortcut in `keys`.

### Hover zones

Elements with the same `hover_zone` name are one zone: moving the pointer
from one to another is not leaving it. `data.app.hover_zone` names the zone
the pointer rests in, with delays the core keeps, so a screen only reads it:

- a zone becomes the one **180 ms** after the pointer *moved* inside it
  (`screen::ZONE_OPEN`). An element that slides under a still pointer,
  because something above it opened, does not count: no chain of blocks
  opening each other. A pointer sweeping down a list opens nothing;
- it stops **280 ms** after the pointer left every element of the zone
  (`screen::ZONE_CLOSE`);
- one zone at a time: resting on another makes that one the zone.

The screen draws again when it changes, and what opens or shuts on it glides
like a press (at once under reduced motion). Hover is never the only way in:
keep a press (a disclosure line) and the keyboard (the selected row) doing
the same. The sandbox list opens a sandbox's sessions on its zone (its row,
the sessions line and block, `sb:<name>`).

### Dragging

A `row` or `column` with `drag = "<payload>"` can be dragged by the pointer;
one with `drop = "<name>", on_drop = "<action>"` takes a drop. The core does
the pointer's part; the screen only says what can be dragged, what takes it,
and draws the marks from `data.app.drag` (`screen.rs`, "Dragging").

- **A press stays a press** until the pointer travels
  `theme.drag.threshold` (4 pt): released before, the element's `on` runs as
  always. Past it the drag starts: the press is not sent, a copy of the
  element (the ghost: opaque, lifted as a menu, hidden from screen readers)
  hangs `theme.drag.offset` below and right of the pointer, as the pane
  bars' chip does, so what the pointer points at stays in view, and the
  screen renders again with `data.app.drag`. A press on a button inside a
  draggable element is the button's: it never drags.
- **The target under the pointer** is the innermost `drop` whose box holds it,
  inside the scroll viewport it sits in (a card scrolled out of its column
  takes nothing); `at` is the half of it the pointer is in. The screen renders
  again only when the target or the half changes, not on every move.
- **A release over a target** calls its `on_drop(state, name, { drag, at })`.
  The action returns intents as a press's does, through the same checks.
  Released anywhere else, Escape while held, or something opened over the
  view meanwhile (`data.app.covered_top`): nothing is called, and the ghost
  goes.
- **Refused where a press is.** A drag cannot start under a dialog, a modal,
  Jarvis's proposal or a panel's scrim (they take the press), nor while
  `covered_top` is true.
- **Nothing animates.** The ghost goes the frame the drag ends, under reduced
  motion as always; what moved shows when the screen renders the new data.
- **Draw the marks from tokens.** The built-in Kanban marks a target that
  takes the dragged element with a `focus` border, the one under the pointer
  with an `accent-tint` fill, an insertion place by parting the cards
  there with an `accent` line `theme.drag.mark` thick across the column,
  and the dragged element where it was at `theme.drag.source` opacity
  (`focus` reads at 3:1 on `floor` and on `accent-tint`, `accent` on
  `floor`: `theme::tests::contrast_of_every_pair_used`). To keep the
  pointer on the target while the cards part, the target wraps the card
  and the slot that opens beside it. The cursor
  is a grab hand over a draggable element (the Mac only).
- **Every drag needs a button.** A drag is the pointer's way; the same move
  must be a button or a key (the keyboard and screen readers never drag).

## Theme

The global `theme` (read only) is the app's design tokens (the dark
theme's are the web UI's, `assets/app.css`). Any colour prop takes these
names; `theme.color[name]` gives the `#rrggbb` of the theme drawn now.

**Themes.** The app has named themes, each one palette behind the same
token names: `dark` (the default, the web UI's blue-black) and `graphite`
(neutral dark greys, an orange accent). The person switches them in the
status bar; `theme.mode` (and `data.app.theme`) says which is drawn, and on a
switch every screen is loaded again and renders with the new values. So:

- **Use token names, never literal colours.** `color = "text-muted"`,
  `fill = "surface"`, `border = "accent"`. A `#rrggbb` written in a screen is
  the same in every theme and will look wrong in all but one (a dark grey
  that was a surface in Dark is a hole in Graphite). The built-in screens
  have none (a test scans them).
- Mixing your own tints from `theme.color` values is fine: they are read
  again on a switch. The core hands the list's group tints ready made
  (`data.app.group_look[colour]`: `tint`, `hover`, `label`).
- For "the current one", a focus or a link, use `accent` (`link` for link
  text); for meaning, the tones (below). `accent` is blue in Dark, orange in
  Graphite; never use it for a state.
- A customised copy of a screen (the override folder) made before themes
  existed may carry literal colours: it then looks wrong in Graphite. Ask
  Jarvis to replace them by tokens, or restore the built-in.

| Table | Names |
|---|---|
| `theme.color` | `bg`, `surface`, `surface-alt`, `elevated`, `border`, `dim`, `text`, `text-bright`, `text-muted`, `text-soft`, `blue`, `blue-tint`, `green`, `green-strong`, `green-deep`, `green-tint`, `red`, `red-border`, `red-tint`, `amber`, `amber-strong`, `amber-tint`, `purple`, `purple-strong`, `purple-alt`, `purple-tint`, `group-1` to `group-4`, `hover-subtle`, `active-bg`, `white`, `floor`, `pane-bar`, `focus`, `control-border`, `primary` (the one filled button's fill), `on-primary` (its label), `primary-hover`, `on-author` (an author's initials on their colour: the conversation's avatars), `red-text` (red words on a group's tint), `status-bar`, `status-line`, `vendor-anthropic`, `vendor-openai`, `vendor-google`, `cyan`, `pill-danger`, `accent`, `accent-tint`, `link`, `tab-current`, `scrim`, `shadow`, `popover` (the ground of what floats: menus and popovers; the core draws it at 95% over a blur of what is behind), `media` (behind a picture), `file-doc`, `file-code`, `file-image`, `file-data`, `file-archive` (the explorer's file kinds) |
| `theme.mode` | `dark` or `graphite` |
| `theme.icon` | `sm` 12 (inline with text), `md` 14 (every control), `lg` 20 (the rail), `mark` 24 (the top bar's mark) |
| `theme.radius` | By role: `control` 8 (buttons, fields, rows), `card` 12 (cards, tiles), `menu` 12, `bubble` 16 (a message), `dialog` 16, `composer` 20 (the chat input's frame), `avatar` 999 (round: an author's avatar); and `mark` 2 (8 pt squares, thin bars), `box` 4 (a checkbox, a keycap), `pill` 999 (dots, pill chips). By size: `xs` 6 (a chip, a dense control), `sm` 8, `md` 12, `lg` 16, `xl` 20 |
| `theme.text` | `caption` 12, `body` 13, `read` 15 (what is read at length), `title` 15, `heading` 17, `display` 20 (a headline); older names `xxs`, `xs`, `sm` 12, `md` 13, `lg` 15, `xl` 17, `xxl` 20 |
| `theme.space` | `xxs` 2, `xs` 4, `sm` 8, `md` 12, `lg` 16, `xl` 24, `xxl` 32, `xxxl` 40 |
| `theme.line_height` | 1.4 (a multiple of the size): one-line text and lists |
| `theme.line_height_read` | 1.5: wrapped text, Markdown, a textarea |
| `theme.drag` | `threshold` 4 (points the pointer travels before a press becomes a drag), `offset` 14 (the ghost below and right of the pointer), `source` 0.4 (the dragged element where it was), `mark` 2 (an insertion bar's thickness) |
| `theme.stroke` | `hairline` 1 (a field's edge), `focused` 1.5 (the pane that has the keyboard), `state` 3 (a state's edge, as the top bar's notice has) |
| `theme.tree` | The sidebar's tree: `line` 1.5 (its width), `elbow` 6 (the radius of the corner closing it), `lead` 16 (the column before a child that holds the line: a grouped sandbox's, a sandbox's sessions'; an ungrouped sandbox has none), `inset` 4 (what an ungrouped sandbox keeps instead: the focus ring's room outside its row) |
| `theme.layout` | `top_bar_h` 44, `gutter` 8, `sidebar_w` 264 (`sidebar_min` 200, `sidebar_max` 420), `sidebar_pad` 12 (the sidebar's padding each side: the list's inset), `pane_bar_h` 32, `rail_w` 44, `pager_h` 28, `control_h` 28, `dense_h` 24, `large_h` 32 (a control in content), `traffic_lights_w`, `short_h` 600 (a window under this height is short: compare `data.app.window.h`; a dialog's body goes compact there, so what it is for stays above the fold), `avatar` 28 (an author's avatar beside their author line) |

**Measuring text.** The app's face is Inter, whose letters differ in
width, so a count of characters does not tell what fits. `measure(text,
size, weight, mono)` gives the width in points `text` takes on one line as
the core draws it: `size` a number or a `theme.text` name (default 13),
`weight` a number or `normal`, `medium`, `semibold` (default 400), `mono`
true for the monospace face. Only the first 400 characters are measured.
For a screen that decides what fits beside a name, not for laying out
what the core lays out already (a row shares its width by itself).

### Colour by meaning

Actions carry a colour by what they mean, the same everywhere, so a glance
reads the window before the words do. Give a `button` (or a menu item) a
`tone` and the core draws its icon (and a ghost or neutral button's label)
in it, with its tint under the pointer and the keyboard focus.

| Tone | Means | Examples |
|---|---|---|
| `green` | start, open, allow, confirm | Start, + (open in a new pane), Open shell, Allow, Add rule, Publish, New |
| `red` | stop, remove, refuse, anything destructive | Stop, Remove, Refuse, Unpublish, Close thread |
| `amber` | needs you | a request waiting, sbx holding something, a session that wants you |
| `blue` | go to, informative | Network, Requests, Threads and plans, Folders, Project, Browser, Remote, the network count |
| `purple` | Jarvis and the team | Jarvis, a lead |
| `neutral` | everything else | Manage…, Setup, Help, Later, layout |

- The words and the icon's shape always say it too: colour is never the
  only signal.
- **One filled button per view**: the `primary` (green, filled) is the one
  thing a dialog is for (Create, Save, Send my answer, Approve). Everything
  else is tinted, not filled: in the Network panel each card's Allow is a
  green-toned button, not a filled one, so a list of ten requests is not ten
  primaries.
- Every coloured label or icon meets the contrast test on what it sits on
  (its surface, its tint, a group's tint): `theme::tests`.

**The focused pane and its row.** One record of focus (`App.focused`,
`focused` on one entry of `data.app.panes`), two marks: the pane's border
and its row in the list. The border's colour is the pane's sandbox's group
colour (`app.groups`, `App::pane_focus_color`), else `accent`. The focused
pane's border is of it on its sides and foot (`pane-N-focus`, pinned over
the bar and the terminal, out of the flow, so no row or column changes; it
lands at once): `stroke::FOCUSED` (1.5 pt) while typing goes to its
terminal, `stroke::HAIRLINE` (1 pt) while the keyboard is elsewhere
(below), and its
top is the pane's 2 pt top line, which takes the same colour while the pane
has the focus (`App::pane_line`) and still opens under the current tab. In the Sandboxes list
(`sandboxes.luau`, `lit_of`), the row of that pane's sandbox rests on
`hover-subtle` (`elevated` under the pointer, as every row lights), and
with several sessions so does the line of the session that pane shows
(main or a thread). No bar and no colour: the
ground is the mark, which nothing else has at rest (the selected row and
the line shown in GUI mode are on `elevated`, a step brighter and
`selected`), so nothing moves and every state dot keeps its place. When
that row is the selected one too (a press on it selects it), it is on the
selected ground, which says both. A pane with no sandbox marks no row. A press on a row, a session line or the palette's "Open <sandbox>"
whose session (same sandbox, mode and thread) already has a terminal in a
pane of this window focuses that pane, showing its page, and opens nothing
(`run_intent`, `open_terminal` with the focused pane as target); anything
else opens in the focused pane as before. No flash: the border is the mark.
These two marks mean the last focused pane: they stay while the keyboard is
elsewhere (a field, a dialog, another window), so the pane typing would go
back to is still marked.

**Where typing goes: the border at full strength.** The pane whose terminal
receives what the person types now draws its border at full strength:
`stroke::FOCUSED` (1.5 pt) on its sides and foot, in the same colour
(`App::pane_focus_color`; a page window: the group colour, else `accent`),
pinned to the pane's edges over the quiet hairline border (`pane-N-keys`).
The last focused pane with the keyboard elsewhere keeps the hairline alone,
so both states tell the focused pane from the others, in the same colour,
and the change between them lands at once. There is no line on the bottom
edge any more (the border goes all around). The terminal's grid draws no
focus ring of its own (`terminal::view`, `no_focus_ring`): the border says
where typing goes, also when an overlay closes and gives the keyboard back.
It is out of the flow, so the terminal's rows and columns never change with
it. It is derived from one fact, the keyboard gate's: `App::keyboard_pane`
(`PageWin::keyboard_pane` in a page window) is the focused pane when the
window is the active one, `terminal_may_take_keys` lets keys through (nothing
covers the panes: no dialog, Confirm, modal, overlay, Jarvis's proposal or
palette; no picture surface holds the keys), Rune's focus is on that pane's
grid, the pane is on the page shown and its terminal is live (connecting or
connected, not closed, not disconnected). Rune's focus can only be read in a
poll, so the poll keeps its finding (`keys_line`, never set elsewhere) and the
view checks it against the gate again, so a dialog hides it in its first
frame. So no pane has the full border while a list's filter, the Sessions composer,
a panel's input, a menu or any dialog has the keyboard, or while another
window is active; each window is judged on its own. Tests:
`focus_mark_tests` (moves, gaps, size), `pagewin_tests` (windows),
`dividers_keep_the_least_size_and_double_press_equalises` (least width).

**Pane bars and page tabs** (drawn by the core). A pane's bar takes its
sandbox's group colour, the sidebar's own (`App::group_colors`, one function
for both), as a 20% tint (16% unfocused) under a 2 pt line of the colour; a
sandbox with no workspace is on the neutral bar. A bar's actions are its
icon in its colour by meaning and its label in `text-bright`, grouped
left to right with a hairline between two groups (`bar::zone`,
`bar::ORDER`): identity (the grip, the state dot, the name) | the session
(the Claude / Bash switch, Esc, Redraw terminal as the reload icon alone, the microphone) | the team (Threads, a plan
to review, Merge or Retry merge) | attention (wants you, a question, the sbx
shield and its count) | tools (Browser, Project, Folders) | Remote (and Close thread)
last. The name carries team mode: on the main session of a running sandbox
it is a pill that turns it on and off (the `lead_start` / `lead_end`
intents, ending it through the same dialog); on, it is purple with the
leader icon before the name, off a quiet outlined pill with no icon. A
thread's pane or a stopped sandbox has no toggle: its name is plain text.
There is no separate Team chip. A narrow pane moves chips into the "⋯"
menu by urgency first (amber, then a count or green: the shield, Merge),
then from the bar's right end (Remote, Project, Browser, Threads, the
microphone, Esc last); the Claude / Bash switch goes only when nothing
else fits, and the name never does. Hover and focus put the meaning's tint
under it, a press sinks it a little (`theme::Press`); an action whose panel
shows for the focused pane is a tinted chip.
A page tab takes the group colour of its first terminal as a 14% tint of
the floor, detached from the pane area, and sinks a little under a press;
the current one is one shape with the pane under it (below: that pane's bar
tint, its top and sides that pane's 2 pt line), other groups on the page as small dots, the state dot
(amber wants you, blue working) ringed so it shows on any tint. Secondary
words on a tint are lifted until they read (`theme::muted_on`), icons until
they mark at 3:1 (`theme::mark_on`): `theme::tests::contrast_on_every_group_tint`
checks every hue a group can take.

**Vendor colours** (a separate axis, not colour by meaning). The sidebar's
model words (a row's line 2, a session line's model) take the colour of
whoever makes the model, so "opus 5.5" and "gpt-5-codex" are told apart at a
glance. Text colour only, regular weight, never a fill or a badge, so the
state dot (and a failure's word) stays the strongest thing on the line.

| Token | Value | Who | Matched by (id, display name, any case; else the agent) |
|---|---|---|---|
| `vendor-anthropic` | `#e2875a` terracotta | Anthropic | claude, anthropic, opus, sonnet, haiku, fable, mythos |
| `vendor-openai` | `#e6edf3` (as `text-bright`) | OpenAI | openai, chatgpt, gpt, codex, the o-series (o3, o4-mini) |
| `vendor-google` | `#9aa8ff` periwinkle | Google | gemini, google |

Anything else stays `text-muted`. One function decides (`vendor_of` in
sandboxes.luau); the tooltip keeps the full id and adds "by <vendor>". The
terracotta's hue sits between `red-text` ("unreachable") and `amber`
("wants you"); Gemini's periwinkle (hue 232) is told from the `blue`
"working" word (hue 212) by hue, not only by lightness.
Both rules and the contrast on every ground are tested (`screen::tests`).

**The rules the built-in screens follow** (write yours the same way):

- **Spacing** on the 4 pt grid: 4, 8, 12, 16, 24, 32, 40 (2 only between
  stacked lines of one thing). Chrome (bars, rows, the rail) stays compact,
  4 to 12; content breathes: 16 to 24 inside a card or a dialog, 32 and 40
  between a view's sections or around an empty state. A test fails a
  built-in screen that writes another number for `gap`, `pad`, `px` or `py`.
- **Type**: Inter for everything a person reads; the monospace face
  (`mono`) only for code: a path, a command, an id, a key, a terminal.
  12 pt for second lines, labels and badges (`caption`), 13 for chrome,
  lists and controls (`body`), 15 for what is read at length (`read`: the
  conversation, a dialog's or a card's sentences) and for row and panel
  titles (`title`), 17 for dialog titles (`heading`), 20 for a view's
  headline (`display`). Headings above 15 are set a little closer (Inter's
  own tracking). Nothing under 12. Weights 400, 500, 600. **No capitals**
  for labels: sentence case; weight and colour make the hierarchy. Numbers
  that line up in a column are `tabular`.
- **Colour**: every text and surface pair meets WCAG AA (4.5:1; 3:1 for
  icons, marks and focus rings): `theme::tests::contrast_of_every_pair_used`
  lists them, a translucent float's on the worst ground it can sit on
  (white and black behind it) and a pressed button's under its press. One secondary grey, `text-muted`, for labels, hints and
  second lines (an age, a label beside a name): it reads at 4.5:1 on every
  ground, a selected row included. `text-dim`, its former twin, still
  resolves to it for screens written against it; do not write it in a new
  screen. A state is never colour alone: say it in a word too.
- **Radii**: always a name, never a number (a test fails a built-in screen
  that writes one), by role: `control` 8 for buttons, fields and rows,
  `xs` 6 for a chip or a dense control, `card` 12 for cards, tiles and
  menus, `bubble` 16 for a message, `dialog` 16, `composer` 20, `pill` for
  a dot or a pill chip, `mark` for an 8 pt square or a thin bar. Nested
  shapes keep one curve: the inner radius is the outer one less the
  padding between them (a menu's rows: 12 less 6, so 6).
- **Surfaces**: a container stands apart by lightness (`surface` on `bg`,
  `elevated` on `surface`) and by `lift`, not by a border. Borders are
  for what takes input (a field's edge), for a state (a toned card's edge,
  `theme.stroke.state`) and for the focus ring.
- **Motion and elevation** live in the core (`theme::motion`,
  `theme::elevation`): a hover lights at once and fades out over 0.15 s;
  a press darkens what is pressed (a button also shrinks to 0.97); a menu
  or a popover fades in and grows from 0.97 toward where it came from over
  0.16 s and goes over 0.1 s, a dialog the same about its centre over 0.2 s
  and 0.14 s; a fold or a move takes 0.18 s. Everything lands at once under the
  system's reduced motion, and nothing moves at rest but one thing: the
  working dot's pulse (`dot{ pulse = true }`, the sidebar's working
  sessions). It is an opacity, never a move, on Rune's wall-clock cycle
  (`screen::pulse_cycle`): the window wakes for it `theme::pulse::FPS` (10)
  times a second while a working dot is drawn, and not at all when none is,
  when the window is hidden or when the dot is scrolled out of view. Under
  reduced motion the dot is drawn whole and still, and nothing wakes
  (`busy_tests`). Cost: on macOS each pulse frame redraws the whole window
  (Rune draws only what changed on Windows alone), at that one token's
  rate; no view, layout or Luau runs for it (`SBXW_DESKTOP_PERF=counts`
  shows none). What it costs is measured on the Mac, not here: Activity
  Monitor's GPU History and the app's CPU, 2 minutes with one working
  session visible against 2 minutes with none. Four lifts, each
  soft layered shadows and a faint light hairline: `card` (the hairline
  alone), `raised` (a switch's thumb), `float` (the top bar's notice, a
  toast) and `overlay` (menus, popovers, the palette, dialogs).

- **Dialogs** share one rhythm: the title (`heading`), its lead sentence
  (`read`), then the sections; each field under its label (`body`, medium),
  its note under it (`caption`), on one column; fields, selects and the
  foot's buttons `large`; one primary, at the foot's right. The core's
  dialog frame gives the 24 pt inset, so a dialog screen adds no padding of
  its own. A section is a `surface-alt` card (the `card` corner, 16 pt in)
  without a border; an error is a `red-tint` card with its red edge.
- **Panels**: a card on a panel stands apart by `surface-alt` or the `card`
  lift, not an outline (a state keeps its toned edge, a drop zone its
  edge); every pressable row lights under the pointer
  (`hover-subtle`); an agent's quoted words are prose at the reading size
  on a quiet ground; a panel with nothing to list says it once, centred,
  with 40 pt of air.
- **Targets**: anything pressable is at least 28 pt (24 in a dense bar,
  32 with `large` for a control in content: a dialog's or a form's
  buttons and fields), icon-only buttons have a `help` (their name for screen readers and their
  tooltip) and, when there is one, their shortcut in `keys`.

### Vocabulary

One word for one thing, everywhere (labels, tooltips, notices):

| Say | Not | Meaning |
|---|---|---|
| sandbox | box, sbx (sbx is the tool) | A Docker sandbox sbxw runs an agent in |
| terminal | tty, console, pane (for its content) | What a pane shows: the agent's session or a shell |
| pane | tile, slot | One of the 1 to 4 places a terminal shows in |
| session | conversation, chat (for an agent's) | An agent's run in a sandbox: the main one or a thread's |
| thread | branch, worker | A session working in its own worktree, planned by a lead |
| shell | bash | A plain shell in a sandbox (`Open a shell`) |
| request | approval, ask (for sbx's) | Something sbx or an agent waits on you for |
| wants you | needs attention, blocked | An agent waits for your answer |
| start, stop | run, kill, halt | A sandbox's state change |
| panel | drawer, sidebar (for the right side) | A docked view on the right (Jarvis, Network, Requests, Project, Browser) |
| sidebar | list (for the left) | The sandbox list on the left |

## Icons

`icon{ name }`, and the `icon` prop of `button`, `menu` and items:
`play`, `stop`, `reload`, `plus`, `close`, `terminal`, `chevron-down`,
`chevron-right`, `check`, `warning`, `info`, `gear`, `search`, `folder`,
`file`, `flag`, `ports`, `copy`, `trash`, `more`, `columns`, `rows`, `grid`, `eye`,
`single`, `chat`, `link`, `mic`, `speaker`, `send`, `sparkle`, `cpu`,
`coin`, `help`, `moon`, `appearance`, `branch`, `globe`, `remote`, `key`, `people`, `leader`, `threads`,
`shield`, `prompt`, `ask`, `jarvis`, `tag`, `kanban`, `detach` (a window, an arrow leaving its corner), `download` (an arrow down onto a tray), `monitor` (the virtual Mac: a desktop screen on its stand), `inbox` (Sessions: a list of sessions, the first dot filled), `history` (commits), `logo-prompt`, `logo-mark` (the sbxw mark's
">", for the top bar's logo).

The provider marks of Setup's Accounts (the platform an account goes
through, its name always written beside it; bodies and their source note in
`src/icons.rs`): `mark-claude`, `mark-anthropic`, `mark-aws`,
`mark-google-cloud`, `mark-openai`, `mark-google-gemini` (the official marks,
24-unit view box, colour variants where one exists), and `mark-gateway`
(sbxw's own glyph: an arch with a way through it).

One mark per meaning, everywhere (rail, pane bars, menus, panels, palette):

| Icon | Means |
|---|---|
| `sparkle` | the agent (Claude, or another vendor's); on a pane's mode switch, only an agent with no mark of its own |
| `people` | the team (a session in team mode: the pane bar's Team) |
| `leader` | the team leads (a crown over one person: the rail's Team leads, the pager's mark, the palette) |
| `board` | the Dashboard, a team's conversation: two bubbles answering each other (the rail's Dashboard, its overlays, a sandbox's row menu) |
| `kanban` | the Kanban: three columns of cards hung from one line, each shorter than the one before (the top bar's Kanban button) |
| `jarvis` | Jarvis |
| `threads` | a sandbox's sessions and threads (`branch` is one worktree) |
| `globe` | the sandbox's browser |
| `shield` | network: hosts sbx asks about, rules |
| `ask` | an agent's question waiting for you (Requests): a ring and an upright question mark, outline only (the ground shows through), heavier than `help`'s ring |
| `key` | the environment file (sbxenv.yaml) |
| `remote` | remote control from claude.ai |
| `prompt` | a shell (Bash) |
| `stop` | interrupt or stop |
| `tag` | keyword pills |
| `monitor` | the virtual Mac (rail, its panel, the palette) |
| `inbox` | Sessions: every session, who needs you first (the top bar's GUI) |
| `history` | commits (the Commits view, its rail entry, a pane's menu) |
| `canvas` | Canvas: shots of an agent's screens to review (rail, its overlay) |
| `pointer`, `pin`, `note`, `image` | Canvas's tools: select, a numbered pin, a note card, Add example (a picture of the person's) |
| `minus`, `fit` | zoom out; show everything (Canvas) |
| `detach` | move this page to a new window (the pager's button after its tabs) |
| `download` | download (the Files explorer: a folder's row, the listed folder, Download folder, Download) |

## Where screens live

Built-in screens are compiled into the app (`desktop/screens/<name>.luau`).
A file with the same name in the **override folder** replaces it and reloads
on every save (within about 150 ms); deleting the file brings the built-in
back. The folder is `~/.sbxw/desktop/screens/`, or `$SBXW_DESKTOP_SCREENS`.

Screens: `topbar` (the bar at the top, right of macOS's window buttons),
`sandboxes` (the side panel) and `jarvis` (the panel docked on the right,
shown while `data.jarvis.open`). The terminals, their pane bars, the
pager above them (pages of terminals: `src/shell/pager.rs`), the left rail
(Requests, Network, Team leads, Jarvis, Setup: `src/shell/rail.rs`; the
view switch, Tabs | Grid, is the pager's; Team leads shows only the team
leaders' terminals and, pressed again, the layout before: `src/shell/leads.rs`), the
panel's resize handle, the status bar at the window's foot (bring-ups,
total CPU, the sessions' cost, Help: `src/shell/statusbar.rs`) and every
approval dialog are drawn by the core. The window is one floor (`floor`):
the top bar, the rail and the status bar are bands of it, with no box and
no line; the sidebar, the panes, the docked panels and the Jarvis panel are
tiles on it, a gutter apart (the page's dark, a tile's corners and the card
lift's faint edge, no border). A divider between two tiles is bare until the
pointer is on it, then a line down its middle. What floats over them (the
palette, popovers, menus, tooltips, notices, the dragged pane's chip) is
lifted and grows in from what it came from; at once under reduced motion.
A pane, a docked panel, an overlay, the Jarvis panel and a dialog's scrim
come and go with a short fade, whole the frame they open under reduced
motion (`shell::calm`); the focused pane's border and a drop's mark always
land at once.

**A page in its own window** (`src/shell/pagewin.rs`). "Move Page to New
Window" (the pager's "terminals per page" menu and its hidden tabs' menu,
the pager's button after the tabs (`pager-to-window-now`: a quiet 24 pt
square as "+", the `detach` mark in muted text, tooltip "Move this page to
a new window" with the chord; disabled at the app's disabled opacity, the
reason as its tooltip, where the menus' row is disabled: Leads only, a page
with no terminal; its room is reserved in the pager's fit, so on a narrow
pager the tabs go compact, then into the hidden tabs' menu, and the button
stays), the palette, ⌘⇧M on macOS and Ctrl+Shift+M elsewhere) moves the current
page and its terminals to a window of their own: the same terminals (no
socket reopens), each shown in one window only, its PTY size the tile that
shows it. That window has the page's tiling and pane bars (the core's
same bar: keys `pane-<n>-…` numbered within the window), a header with
"Full screen" and "Move page back", its own focus and keyboard, and no
pager, sidebar, rail or Jarvis. Its close button, ⌘W, its Window menu's
"Move Page Back to Main Window", the button or the same chord put the
page back as the main window's last page (the main window keeps its own
page and focus); a window close never closes a terminal. Its bars' presses
run in the main window's model through the window hub (`src/windows.rs`),
inside that page. A confirmation or copy offer raised by what was done in
the window is drawn and answered there; everything else stays in the main
window, and the page window then shows a scrim saying where. Its
microphone is disabled ("Dictation works in the main window"). The state
file keeps the page among the main window's pages; the window itself is
not restored at the next start.

**Terminal colours** (`src/shell/term_colors.rs`), the web UI's picker
(`assets/js/term-color.js`). The pager's button right of the "terminals per
page" switch (`pager-colors`: a tiny pane, its bar over its background, and
the `appearance` mark) and the palette's "Terminal colours" open a popover
(`term-colors`) with three slots: Background, Top bar (the pane bar) and
Text. Each has the web UI's eight presets as swatches
(`term-colors-<slot>-<n>`, radios, the current one checked, its name as
tooltip and label), a custom field (`term-colors-<slot>-custom`: `#rrggbb`,
the text also `auto`; anything else is refused with a red line, nothing
applied) with Apply, and Reset (to sbxw.toml's value, else the built-in).
Per slot the first source set wins: the pick (the state file's
`terminal_colors`), sbxw.toml's (`GET /api/state` `terminal_colors`), the
app theme's own. sbxw.toml is never written. A choice applies at once to
every terminal (its ground, text, ANSI white and bright white for a picked
text, the selection, the cursor and the keyword pills; a light background
such as Paper takes the light rules, the same `Theme::from_settings` path
as sbxw.toml's light value) and every pane bar, in the main window and in
page windows. A picked bar is the surface under the group tint: a grouped
pane's bar is the group's colour at the theme's bar tint over the picked
colour. Text or bar labels under 4.5:1 are allowed, with a quiet warning
line in the popover.

A pick (a background, or a text colour other than Auto) also reaches the
neutral colours a program draws explicitly, 24-bit or from the 256-colour
cube and greyscale ramp, which otherwise ignore the theme: Claude Code
draws its text white and its prompt and message bands grey that way
(`Remap` in `terminal/theme.rs`, applied in `render::resolve`). A grey's
lightness is read as its place between black and white and drawn at that
place between the picked ground and the picked text: a light grey (mean
channel 128 and up) is text, white the pick at full strength and a mid grey
a dimmer tone; a dark grey (96 and below) is a ground or a band, black the
ground itself and a band the ground moved the same step toward the text
(lighter on a dark ground, a light grey band on Paper), held where the text
at full strength still reads at 4.5:1. Only colours whose channels lie
within 24 of each other move: syntax highlighting, diffs, red and green stay
as the program chose. With nothing picked every colour is drawn as before.
The answer is cached per colour. Cream text on Night: Claude Code's text is
cream (`#e6d5b8`) and its band `#464345` over the `#1a1b26` ground; on Paper
with Auto text, dark text (`#24292f`) on a `#cecabc` band. The web UI does
not do this: xterm.js draws 24-bit colours as given.

The current page's tab and the pane under its left side are one shape: the
tab stands on the pane's top edge, its outline (2 pt, `JOIN_W`) in that
pane's line colour (its group's colour, else `border`; the focus colour
while that pane has the focus, `App::pane_line`) and its fill that pane's
bar tint (a picked terminal bar colour included); the pane's top line opens under the tab and carries on
from its sides. On the first tab the pane's top-left corner is square and
the two left edges are one line; further right (a later tab, the leads
view's mark or the hidden tabs' menu before it) the pane keeps its rounded
corner and the tab's sides meet its top line at a square foot. In Grid view
the tab takes the look of the pane under its left side; a pane of another
group further under it keeps its own line (test
`the_current_tab_and_its_pane_are_one_shape`).

Jarvis can propose changes to these screens (the daemon writes the file in
`~/.sbxw/desktop/screens/` once the person approves). With
`$SBXW_DESKTOP_SCREENS` set (tests), the app reads that folder instead and
says so: Jarvis's changes do not reach it.

**An override made for an older version.** The app keeps, in its state
file (`~/.sbxw/desktop/state.json`), the hash of the built-in screen that was
current when each override appeared or last changed. When a new version of
the app changes that built-in, the override is *stale*: the app says so once
("Your sandboxes screen is a customised copy made for an older version; new
features may be missing. Ask Jarvis to update it, or restore the built-in.")
and draws a small amber marker at the top of that screen for as long as it
lasts. A press on either opens the app's own dialog, which names the file;
**Delete and restore** removes it (intent `screen_restore`, risk Approval)
and the built-in comes back. An override saved again (by Jarvis, or by hand)
counts as made for the version running. An override the app has no record
of (made before this check existed) is stale when the file is older than the
app itself.

**Extras.** A screen that is the place of extras (`topbar`: `data.app.extras.topbar`;
`sandboxes`: `data.app.extras.sandboxes[name]` and `data.app.extras.rows[name]`)
must draw them, with their keys (`extra-topbar-<id>`, `extra-sandbox-<sandbox>-<id>`,
`extra-row-<sandbox>-<id>`): that is how features (network, threads, ...) reach
the person. Whatever extra a screen does not draw (an old copy that predates
it), the core draws itself in a strip under the screen (beside it for the top
bar), so an override cannot hide a feature; one it draws is never drawn twice.
An item of a `menu` counts as drawn (`<menu id>-<item id>`): the built-in top
bar puts the extras that do not fit into its menu `extra-topbar`, whose items
are then `extra-topbar-<id>`, the same keys as when they show inline.
A sandbox's extras are looked for only when its row is drawn (a row key
`row-<name>`, or its name as a text), so a filter does not bring them back.
A sandbox's session rows are accounted for by its sessions disclosure (an
element keyed `sessions-<name>`, the built-in list's "4 sessions" line),
whether the block is open or shut. In GUI mode the built-in list is the list
of Sessions' conversations (its presses, marks and lines: "monitor
(Sessions)", "The sidebar as the list").

**The sessions fold.** The disclosure line `sessions-<name>` folds that
sandbox's block (`sessions-block-<name>`), and only that one: its state is
kept per sandbox name, and every line under it is keyed by its sandbox
(`extra-row-<sandbox>-<session>`), so two sandboxes on one workspace that
list the same threads never share a key. Open, in this order: as the person
pinned it (a press always answers and a second press puts back what was
there; the tooltip says what a press does, "Keep shut" or "Keep open"); else
open by default while one of its sessions is in a pane, until the person
shuts it; else while a session wants you, its row is selected or the pointer
rests on its zone; else shut.

At every start the app writes what it has built in to
`~/.sbxw/desktop/builtin/` (`screens/<name>.luau`, this document as
`screens.md`, and `intents.json`), for the daemon to show Jarvis. The app
never reads that folder.

## Limits

The VM has `string`, `table`, `math`, `utf8` and `bit32`, and nothing else:
no `io`, `os`, `require`, `load`, `loadstring`, `dofile`, `getfenv`,
`setfenv`, `collectgarbage`. Libraries and `theme` are read only. Each call
into the screen (`init`, `render`, an action) gets 200,000 interrupt checks
(calls and loop turns), the hard limit, which does not depend on how busy the machine is, and 1 s of wall clock, which only catches a call that blocks; memory is capped at 16 MB; one render may
return 5,000 elements, nested 32 deep. Going over is an error in the banner
over the last good view, retried on the next change; the app keeps running.

### Long lists

A render returns 5,000 elements at most, so a long list draws its first rows
and a **Show N more** block, the filter having run over every row before the
cut. Two helpers, the same block everywhere:

- A list the feature builds in Rust: `crate::screen::paged(rows, page,
  pages, what)` returns the rows to draw and a count `{total, shown, more,
  label}`; the screen draws the block with `more_rows(count, { key = "x-more",
  on = "more", what = "commits", hint = "Filter to find one" })` (false when
  nothing is left; the box is `<key>-box`).
- A list the screen filters itself: `local rows, more = paged(items, { page
  = 200, pages = state.pages, key = "x-more", on = "more" })`, then draw
  `rows` and `more`; the action adds a page.

Used by Commits, Worktrees and Files. The screens that can still grow past
the cap with many sessions, threads or requests are listed in VIEWS.md.

### Overlay helpers

- A sandbox picker is a `select` with `scope = "sandbox"` (see `select`,
  "Scope pickers"). `sandbox_picker(data, opts)` (a colour square and a
  plain select) is kept for overrides written before it; no built-in
  screen uses it.
- A row keyed `title-slot` in an overlay's screen (its scope picker) is
  drawn by the core in the overlay's header, right after its title
  ("Files in [web-app v]"), not where it sits in the tree; in a panel or a
  modal it stays in place. Its keys and actions are the screen's as usual.
- `overlay_wide(data)`: true when the overlay over the pane area is 760 pt
  wide or more (`data.app.overlay.w`; a screen drawn alone counts as wide).
  Two columns from there (a `split` keyed `<screen>-split`), one under it.

## Checking your screen

```sh
desktop/scripts/screen.sh <screen> [fixture] [--file my.luau] [--script s.json]
```

draws the screen alone from `desktop/fixtures/<screen>/<fixture>.json` and
writes a PNG and the element tree. `.sbxw-artifacts/desktop/testing.md` (the repository root's artifacts folder, outside git) has the rest:
fixtures, scripts that press elements by key, the whole window.

## Adding a feature

A feature is one area of the web UI ported to the app (network, create,
settings, and later threads, relay, files...). Its Rust lives in
`desktop/src/feat/<area>.rs` (or `feat/<area>/`), its screens in
`desktop/screens/`, its fixtures in `desktop/fixtures/<area>/`. It is
declared in **one** place, a `pub const FEATURE: Feature`, and registered by
**one** line, `<area>,`, in the `features! { }` list at the bottom of
`src/feat/mod.rs` (the core's owner adds that line). The core does the rest:
reading its data, loading its screens, checking and running its intents,
drawing its dialog and slots.

What a feature declares:

| Field | What |
|---|---|
| `name` | Short name, the notices' prefix |
| `data` | `Data { key, path, on, every, lazy }`: a `GET` route read into `data.<key>` at connection, again 300 ms after a stream event in `on`, every `every` seconds, or when an action asks (`lazy`: only then). `{sandbox}` in the path: read for each running sandbox, `data.<key>` is then an object by sandbox name. A fixture holds the same key in its `daemon` object |
| `events` | Stream events handed to `on_event`, which answers actions |
| `screens` | `ScreenDecl { name, src: include_str!(..), slot }`; `Slot::Modal { width }` (a dialog over the window; `width: feat::MODAL_FILL` fills it, 48 pt from its sides and 24 pt from its bottom, under the top bar, following the window as it is resized, at least 560 pt wide while the window has room) or `Slot::Panel { title, icon, width }` (docked on the right, beside Jarvis; several open show as tabs; the shell draws the one header, alone its icon on the body's left edge at the panel's inset, so the screen draws no title of its own) or `Slot::Overlay { title, icon }` (a full view over the pane area, below) or `Slot::Base { title, icon, open }` (a base view of the pane area instead of the terminals, below) |
| `intents` | Rows of the closed list (`intent::Spec`: name, typed arguments, risk, doc). Exported to `intents.json` |
| `<screen>_key` and `<screen>_ui.popup` | By name, for an overlay or base view: its `<screen>_key` intent gets Up, Down, Enter (and what its `key` list takes) while none of its controls has the keyboard; while the feature's data `<screen>_ui.popup` is true and that list takes `escape`, Escape goes to it (`{key: "escape"}`) before the view is closed (below) |
| `act` | `fn(&Ctx, &Asked) -> Result<Vec<Action>, String>`: runs one of its intents, already checked |
| `on_answer` | Optional: gets every answer of its calls, status and JSON body, non-2xx included; then the core says nothing itself |
| `extras` | Buttons and badges in others' slots: `Extra { place, id, label, icon, tone, help, count, intent }`; `place`: `Topbar`, `Sandbox(name)` (on its row), `SandboxRow(name)` (a sub-row under it: one per session), `Pane(sandbox)` (every pane bar of that sandbox), `Session { sandbox, thread }` (the pane bars of that session only; `thread: None` is the main one), `Rail { zone, order }` (an entry of the left rail, see below) |
| `standin` | Its routes for the stand-in daemon and fixture daemons: `fn(&mut Standin { data, publish }, method, path, body) -> Option<(status, body)>`; `publish_after(ms, event, data)` for events sent before the answer |
| `core_only` | Body fields only the core sets, after the person's Confirm (`Confirm::grant`); any other call carrying one is refused |
| `shortcuts` | `&[Shortcut { key, intent, args, help }]`: global keys, taken by the window before any pane, as the web UI's: Alt+<key> off macOS, Ctrl+Option+<key> on macOS (Option alone types characters). `key` is the letter by its place on the keyboard; `args` a JSON object. Create declares N (New) and M (chat) |
| `on_files` | `fn(&Ctx, Incoming) -> Vec<Action>`: what the person handed it, `Incoming::Files(paths)` or `Incoming::Png(bytes)`. Files dropped on its shown panel or dialog; a picture pasted (⌘V) while its panel is shown and no terminal has the keyboard (a paste into a terminal stays the terminal's); the answers of `PickFiles` and `ReadClipboard`. The only ways a feature gets a path to read: never from a screen or a sandbox. Decode pictures with `crate::picture::prepare` (limits, no animation, scaling, PNG or JPEG out), then apply the feature's own policy |
| `surfaces`, `on_surface` | Picture surfaces it owns, by id (`src/surface.rs`), placed by a screen with `surface{ id }`. Frames from its Rust on any thread: `surface::set_encoded(id, bytes)` (PNG, JPEG, WebP decoded with `surface::frame_limits()`) or `surface::set_rgba(id, w, h, rgba)`; Rune redraws without running Luau. `on_surface: fn(&SurfaceEvent) -> Vec<Action>` on the UI thread: `Move`, `Press`, `Release`, `Wheel` in picture pixels, `Key` (DOM key name, physical code, text), `Text` (input method), `Paste` (text; the core shows a notice with its size), `Focus`, `F6`, `Resized` (logical points, debounced). The app keeps its own keys (see the `surface` element) |
| `on_socket`, `standin_ws` | `Action::OpenSocket { id, path, opts }` opens a `/ws/...` route of the daemon with the app's auth (`src/socket.rs`); `on_socket: fn(&str, SocketEvent) -> Vec<Action>` runs on the socket's own thread (`Open`, `Text`, `Binary`, `Reconnecting`, `Closed`), its actions on the UI thread at the next poll; `socket::send(id, text)` from anywhere. `Opts { reconnect, droppable, max_in, max_out, one_line }`: reconnect is off by default; `droppable` messages (frames) keep only the newest when the handler is behind. `standin_ws: fn(target, &mut dyn WsPeer) -> bool` serves the route in the stand-in |
| `on_bytes` | `fn(&Ctx, &Call, Result<(status, bytes, content type), String>)`: the answer of a `Call::get(path).raw(max)` (at most `max + 1` bytes). Fixture and stand-in routes answer raw with `{"$raw": text, "$type": ...}` or `{"$raw_hex": ...}` |
| `on_pane_drop` | `fn(&Ctx, &PaneDrop { paths, skip_dialog, sandbox, thread, picture })`: files dropped on a terminal pane (the first feature declaring it); the paths are handed in, so an upload may read them. `skip_dialog`: the person ticked "Do not ask again for files I drop"; the core then lets ONE unconfirmed `core:uploads` through, from this drop's own actions only, of these paths only, into this pane's sandbox, when the guardrails (`feat::files::drops`) find nothing. `picture`: a PNG pasted into the pane with no text on the clipboard (⌘V on macOS, Ctrl+Shift+V or Shift+Insert elsewhere; text always wins when both are there), already checked by `crate::picture::check` (32 MB, 16384 px a side, 40 megapixels, not animated); then `paths` is empty and `skip_dialog` false (it is about dropped files). A paste is not asked: the core passes it on only for the focused pane that may take keys, never while the panes are covered (Files: uploaded at once to `paste-image`, the name `pasted-<UTC date>-<hhmmss>.png`, its path typed into the pane's session, not submitted, then the notice "Pasted <name> into <sandbox>: its path is in the prompt" or the error; a second paste while one uploads is refused with a notice). While files are dragged over a pane, that pane alone shows a 2 pt border and a line: where they would go, or why not (the panes covered, no sandbox, a sandbox not running); a docked panel or the modal does the same |
| `on_dismiss` | `fn(&Ctx, tag)`: one of its core dialogs closed without its call going out (Cancel, close, Escape, a press outside, replaced, a failed `Prepare` closed); `tag` is the dialog's call tag |

Actions (`feat::Action`): `Call(Call)` (a daemon request off the UI thread:
`Call::post(path, body, what)` / `Call::get` / `Call::delete`, `.then(&[keys])`,
`.store(key)`, `.timeout(secs)`, `.tag(t)`, `.quiet()`; a `DELETE` is a
removal: sent directly only for what undoes nothing the person made,
today Sessions' own history subscription; any other DELETE from a feature
goes through `Confirm`, like every destructive call), `Confirm`,
`Prepare`, `Refresh(key)`, `Fetch { key, path }`, `Set { key, value }`,
`OpenModal { screen, arg }`, `CloseModal`, `OpenPanel(screen)`,
`ClosePanel(screen)`, `Notice { text, error, then }` (`then`: an intent a
click on the notice runs), `OpenLink(url)`, `Intent { name, args }` (checked
exactly as from a screen), `Remember { key, value }` (kept across runs in the
app's state file, read back as `data.app.kept.<feature>.<key>`; null forgets).
`OpenSocket`, `CloseSocket(id)`, `Focus(element key)`, `ScrollIntoView(element key)`
(scrolls the nearest viewport so that element shows, once the change is
drawn; it never moves the keyboard focus, and a key not drawn does nothing:
the Dashboard's Show less on a bubble taller than its view). A `Call` of method
`Core` is one of the core's own operations: restoring a screen (from the
core's dialog only), and the file operations of `src/files.rs` built with
`feat::core_call(op, body, what, tag)`: `inspect {path}` and `reveal {path}`
(direct, files the core wrote this run), `open {path}` and `upload {route,
file, content_type, tag}` (from a `Confirm` only; `open` follows `safe.rs`'s
verdict, a `warn` file needs the dialog's ack box; `upload` reads only a file
the person handed in this run, 128 MB at most, progress in
`data.app.uploads[tag]`). `Download(feat::Download { get, name, to, after,
tag })` writes a daemon route's bytes under a sanitised new name: direct only
to the Downloads folder without opening, else as the call of a `Confirm`
(`Download::call`); `to: Dest::Ask` opens the native save dialog. `Reveal(path)`,
`ForgetFiles(paths)`. `Call::post_bytes(path, content_type, bytes, what)` posts
a raw body. `PickFiles { title, extensions, multiple }` opens the native open
dialog (Rune's `native-file-dialog` feature: one file per dialog, `multiple`
says so in a notice; where no dialog can open, headless or Linux without a
desktop portal, a notice says "Drop the file on this panel, or paste an image."),
`ReadClipboard` reads the clipboard for a picture, both answering through
`on_files` (both run only from the person's own press on a screen, never from
a feature's data, events or answers; a screen never gets the clipboard's
content, only the feature's Rust does); `Image { key, bytes }` registers a picture for `image{ key }`
(decoded by the core; empty bytes forget it). Headless scripts drive them with
Rune's `drop_files`, `paste` (`{"paste": {"png": "file.png"}}`) and
`file-dialog` events.

**Approval.** An intent of risk `Approval` may only answer one `Confirm` or
one `Prepare`; anything else is refused and nothing runs. `Confirm` is the
core's own dialog, built in Rust from the daemon's data: `Confirm::new(title,
call).line(..).preview(text, diff).ack(text).secret(label, "secrets.KEY")
.optional_secret(label, field, placeholder).grant("approved").labels(yes,
no).danger()`. Secret fields are Rune secure inputs drawn by the core:
masked, no copy, no accessibility text, absent from the tree and from
screen data; their values go into the call's body (a dotted path, never over
a field already there) on Confirm, and the inputs are wiped. `Prepare {
title, call, asked, build }` shows the dialog loading, reads `call` itself,
and `build` makes the `Confirm` from the answer (a host key's fingerprints),
so a screen cannot forge what is shown. A Direct intent may also answer a
`Confirm` (more confirmation, never less). Screens never see the dialog.
While its call runs the dialog stays open, its Confirm busy (a spinner),
until the answer closes it or shows why not. `.own_progress()` is the
opt-in exception, for a call whose progress the app already shows
elsewhere (create's job in the status bar): the dialog closes as soon as
the call is sent, the feature hears it (`Feature::on_sent`, with the call's
tag), and a call that could not go out reaches its `on_answer` as an error
with the words the dialog would have shown. Lines, labels, ticks, secret
fields, grants, focus and keys are the same; only the closing differs, in
the main window and in a page window alike.

**Press.** An intent of risk `Press` runs like a Direct one, but the core
first checks where it came from: only the person's own press on its
feature's own screen (a button, a row, an input's submit or Return), never
an input's per-keystroke action, a feature's chain (`Action::Intent`), a
notice's follow-up, a shortcut, the palette, Jarvis or another screen.
Anything else is refused with a notice before any of the feature's code
runs. It is for a step the person decided needs no dialog but that must
never start by itself (Sessions' `monitor_say`: words alone to an agent).
The intent list labels it `press`.

**What screens get.** The feature's keys under `data`, and in `data.app`:
`modal` (`{screen, arg}` or nil), `panels` (`{open = {...}, shown, split}`: `split` when the person shows the open panels side by side, each in its own column, with the switch at the right of the tabs),
`extras` (`topbar`, a list; `sandboxes` and `rows`, lists by sandbox name; each `{id,
label, icon, tone, help, count, intent = {name, args}}`; a top bar extra that
does not fit has `more = true`; one the core draws elsewhere has `in_sidebar`
(New, in the sidebar's header) or `in_rail` (Requests, Network, Setup, in the
left rail): the top bar skips those, and the core does not draw them for it), `topbar` (how the top bar fits: `w`, its
column's width in points; `compact`, under 720 pt or when its parts do not
fit: no title; `more`, how many extras go into its menu; `gauges`, the usage
gauges by extra id, each `{name, bars, windows = {{label, pct, text}}}`, and
`usage_bars`, true while a gauge has its bars: "The usage gauges" below), and `errors`: by
data key, why its last read failed (the daemon's words), until a read works;
the key keeps its last good value meanwhile. For a plain key the reason is a
string; for a per-sandbox key (`{sandbox}` in its path) it is an object by
sandbox name (`{ "web-app" = "..." }`), each entry gone once that sandbox's
read works, each sandbox keeping its own last good value.

The built-in screens draw extras with these element keys (scripts press
them): `extra-topbar-<id>` (top bar), `extra-sandbox-<sandbox>-<id>` (a
sandbox's row; a feature extra there replaces the plain approvals flag),
`extra-row-<sandbox>-<id>` (a session sub-row: a dot of `tone`, or `icon`,
the label, a badge of `count` or else `help` in dim text, the whole row
pressable; a live session no pane shows, starting, working, wanting you or
idle, or a thread that reported done or failed while its session still
runs, has instead of the count a green "+" `session-add-<sandbox>-<id>`
that runs the row's own `open_terminal` with `pane: "spare"`, which
attaches to the running session), and `pane-<n>-x-<id>` (pane bars, drawn by the core). An extra with an
`intent` is a button, without one a badge.

**What fits in a bar** (`src/shell/bar.rs`). A pane bar always shows its
state dot, the sandbox's name (and the thread's, `web-app · t2`; at least
about eight characters, its tooltip whole; key `pane-<n>-name`), the session
kind and the close button (`pane-<n>-close`) at its right end. The extras
take the room left, by priority: an amber tone first (sbx holding something,
"wants you", a plan waiting, an agent's request), then those with a count or
a green tone, then the rest, each group in its features' order. What does not
fit goes into one menu, `pane-<n>-more` ("…" and how many; a dot in amber
when it hides something amber, in blue when it hides a count), whose list is
`pane-<n>-more-list` and whose items keep the chip's key, label, icon, tone,
count and intent. So a script taps `pane-<n>-x-<id>` directly while it shows,
and `pane-<n>-more` first when it does not; `wait:pane-<n>-x-<id>` returns
for either (an item counts while its menu is open). The core's "wants you"
(`pane-<n>-attention`) and connection word (`pane-<n>-status`) go through
the same fit. Escape closes the menu. The fit follows each bar's laid-out
width, at every resize. The top bar's extras get the same order; the core
marks those that do not fit `more` (above).

**The usage gauges.** The top bar's right group starts with one gauge per
agent whose plan has windows (`src/shell/bar.rs`, `Gauge`; data: `GET
/api/usage`, read every 30 s by `feat/shell_extras.rs`):

- `extra-topbar-usage`, Claude Code's: `mark-claude`, the words "Claude
  Code", then its two windows ("5h", "7d") from `five_hour_pct` and
  `seven_day_pct`. Hidden until the daemon has read them (`updated_ms`).
- `extra-topbar-usage-codex`, Codex's, right after it: `mark-openai`,
  "Codex", then one window per entry of `codex.windows`, with the daemon's
  `label` ("Weekly", "5-hour"). It exists only while `codex` is an object
  (the daemon says a Codex sandbox exists): with `codex` null or absent (an
  older daemon) nothing is drawn, no greyed box and no empty slot. It does
  not depend on Claude Code's gauge: it is drawn when that one is hidden.
  With no window yet (`windows` empty, before a first reading) it reads
  "Codex not reported yet". A window whose reset has passed is drawn as
  read, as Claude Code's is (its tooltip says "resets now").

A window is its label, a 40 by 4 pt bar filled to its share (blue under 70%,
amber from 70%, red from 90%) and its percentage; when it resets is in the
gauge's tooltip, one line per window. Claude Code's tooltip starts "Claude
Code: share of the subscription windows used"; Codex's "Codex: the ChatGPT
plan's limit as Codex reports it, for the whole account" (every Codex
sandbox signed in to that account draws from it). From 80% a gauge is amber
and ranks with what needs the person.

What gives way in a narrowing window, in this order: (1) the bars, of both
gauges at once: each becomes its mark and its words ("Claude Code 5h 11% ·
7d 78%", "Codex Weekly 15%"); the bars are drawn only while they cost
nothing else (the same extras inline as with the words, and the bar not
compact); (2) the gauges go into the "…" menu like any extra of their rank,
Codex's before Claude Code's (a menu row is the same label and mark); an
amber gauge stays inline longest. Measured in 40 pt steps of the window's
width, sidebar shown: with both gauges (`fixtures/shell/usage-codex.json`)
the bars hold down to about 1040 pt, the words to about 680 pt, Codex's
gauge is in the menu at 640 pt and Claude Code's at 600 pt; with Claude
Code's alone (`usage-a.json`) the bars hold to about 840 pt and the words
to about 520 pt. `the_usage_bars_go_first_and_the_words_stay` holds the
order, down and back up, not the widths.

The core prepares what the screen draws (`data.app.topbar.gauges[id]`), so
`topbar.luau` measures nothing. Daemon text stays text: a window's label is
drawn as a string (control characters become spaces, at most 16 characters,
then "…"; a missing label falls back to the window's length, "7d"), and is
never an element key or an icon name. The two marks come from the closed
table by the extra's id (`gauge_marks` in the screen, `bar::AGENT_MARKS` in
the core). The gauges are plain facts: no intent, nothing to press.

**The cost entry.** The status bar's `status-cost` (`src/shell/statusbar.rs`
draws it and its popover `status-cost-pop`; `statusbar/numbers.rs` computes
it) is the sum of the sandboxes' `cost_usd` from `GET /api/sandboxes`:

- A Claude Code sandbox's figure is Claude Code's own estimate. Its line of
  the popover is its name and figure, then its live sessions (name, model,
  cost) and "ended sessions" for what the listed ones do not explain.
- A Codex sandbox reports tokens, not a cost: its row has `cost_by: "sbxw"`,
  `tokens` (`input`, `cached_input`, `output`, `reasoning_output`, each a
  number or null) and `cost_usd`, sbxw's estimate from the person's prices
  (`~/.sbxw/prices.toml`), or null. It is one line (`status-cost-sb-<i>`):
  its name, its tokens compact ("13.9k in, 14 out"; `input` is taken to hold
  the cached part; a null count is left out, never drawn as 0) and its
  figure marked "est." ("$0.04 est."). With tokens and no price the figure
  reads "no price set", the models without a price are listed under it as
  text (`status-cost-sb-<i>-unpriced`: "no price for gpt-5.2-codex", from
  `unpriced`), and the sandbox stays out of the sum. No session lines: Codex
  sessions report no cost of their own. A Codex sandbox with nothing read
  yet (`tokens` and `cost_usd` null) is not a line.

A priced estimate is added to the total. While the total holds one, the
entry's tooltip and the popover's note say whose figures they are (Claude
Code's sessions as Claude Code estimates them, Codex's as sbxw estimates
them from the tokens Codex reports) instead of calling the whole figure
Claude Code's estimate; a sandbox left out for want of a price is said too,
with the prices file. Model names are the daemon's text: drawn as one line
of text, never a key or an icon name. The web UI draws no cost, so this is
the one place Codex's cost shows.

**The mode switch and the agent's mark.** Right after the name, the switch
(`pane-<n>-mode-switch`) has two segments: the agent's
(`pane-<n>-mode-agent`) and "Bash" (`pane-<n>-mode-bash`). The agent's
segment says the agent by its word, as before ("Claude", "Codex", an
unknown agent's own word capitalised; "Thread" with the branch icon on a
thread's pane), with the agent's own mark before it
(`pane-<n>-mode-agent-icon`): `mark-claude` for Claude Code, `mark-openai`
for Codex, `mark-google-gemini` for Gemini, and the `sparkle` glyph in the
vendor's colour for an agent with no mark. The mark is chosen from the
row's `agent` word through one closed table, `bar::AGENT_MARKS` (the same
pairs as the sidebar's `AGENT_MARKS` in `sandboxes.luau`); the word is never
used as an icon name. Every mark is drawn `bar::SEG_ICON` wide, so
`bar::switch_w(word)` is the switch's real width for every agent. Too narrow
for the switch, the menu's first row ("Switch to Codex") carries the same
mark.

**What an agent does not have is not drawn.** Each row of
`GET /api/sandboxes` lists what its agent lacks: `unsupported`, a list of
`{ feature, reason }` (empty for Claude Code; `agent_label` is the agent's
name). `feat::lacks(row, feature)` reads it, and the threads feature emits no
extra for such a feature, so nothing is drawn: no chip, no menu row, no
greyed control, no reason line.

| `feature` | Left out |
|---|---|
| `threads` | the pane's Threads chip (`pane-<n>-x-threads`); on the sidebar: the card's thread count and its "Threads and plans" entry (`extra-sandbox-<name>-threads`), and every session line under the sandbox (`extra-row-<name>-*`), whatever threads the data lists for it (two sandboxes on one workspace are listed the same worktrees) |
| `lead` | the Team control: the name pill is a plain name (`PaneFit.team` is `None`) |
| `remote_control` | the Remote chip (`pane-<n>-x-remote`) |
| `session_input` | the person's own words typed from a composer. In Sessions (GUI mode): the composer and a question's option buttons; one quiet line says why, the only reason that is shown ("monitor (Sessions)", "A Codex session"). A Codex row lists it only from an older daemon: Codex now takes the person's words |
| `session_commands` | "Skills and commands in a message". In Sessions (GUI mode): the composer's completion list behind "/" (`monitor-cmds`) and the placeholder's ", / lists the skills"; `monitor_commands` is not sent and is refused. A text that starts with "/" still goes as the person's words. For Codex "sbxw's skills and commands are not installed for Codex", not shown ("monitor (Sessions)", "A Codex session") |
| `session_files` | "Attaching files to a message". In Sessions (GUI mode): the composer's Attach (`monitor-attach`); a dropped file, a pasted picture and `monitor_attach` are refused with the reason, for Codex "Attaching files to a Codex message from sbxw is not built yet" ("monitor (Sessions)", "A Codex session") |

Esc, the microphone, Bash and every other extra stay; the card's "+"
(`add-<name>`, the agent's terminal in a new pane) stays too. A row from an
older daemon has neither field: every control is drawn as before. The
reasons are data for the daemon's refusals and are not shown (but
`session_input`'s, in Sessions' quiet line, and `session_files`'s, in the
notice that refuses a file there); an intent
that still arrives for such a feature is refused by the daemon, as before.
Fixtures: `fixtures/shell/agents-2` (a Claude Code and a Codex sandbox on one
workspace, two panes), `agents-claude` and `agents-codex` (one pane each).

**What the "⋯" menu leaves out** (`bar::same_view`). The pane's menu lists
only what the left rail and the sidebar do not already offer for that
sandbox, read from the intents' declarations, not from a list of ids. An
item is the rail's when a rail entry (drawn, or folded into the rail's
"More") runs the same intent with a part of its arguments, or shows a screen
of the feature that owns the item's intent, and the item's intent takes only
optional arguments (a view opened on any sandbox and moved to this one
there). It is the sidebar's, while the sidebar shows, when that sandbox's
row has an extra with the same intent and arguments (the row's menu lists
every one). Such an item is never a menu row; it stays inline while it fits
only when it says something there (a count, an amber or green tone), else
it leaves the pane. An action on this sandbox (Esc, Remote, Close thread,
Team, Browser, Project, Env) needs its sandbox and stays the pane's. Today:
sbx's requests (`approvals`, the rail's Network) and an agent's request
(`relay`, Requests) show inline while they fit; Commits, MCP servers…,
Skills… and Kits… (the rail's entries) are gone from the pane; Threads is
gone while the sidebar shows (its row's "threads"), back in the bar or menu
when it is hidden. `shell::tests::every_pane_action_is_reachable` walks every
pane extra and checks each has a visible entry point.

**Env and the microphone.** Env (`pane-<n>-x-envfile`, the environment file
card) is always a row of the "⋯" menu (`bar::MENU_ONLY`). In its place in the
fit order the core draws the microphone, `pane-<n>-dictate` (icon alone,
named "Dictate", its tooltip the action and the dictate key): a press gives
the pane the keyboard and starts the dictation into its terminal, the same
path as the dictate key held there (`dictate.rs`, masked by the daemon,
typed as a paste with no Enter, only while that pane keeps the keyboard and
the gate is open); a second press stops it, Escape cancels. It never takes
the keyboard from the terminal (`preserve_focus_on_press`). Recording, it is
red with `aria-pressed`; while the words are transcribed and masked, the
busy spinner; when it cannot dictate (no audio, voice not installed or not
reachable, Jarvis listening, no terminal in the pane, something over the
panes, a dictation elsewhere) it is disabled with the reason as its tooltip.
Folded into the menu, its row does the same.

### A rail entry

A feature puts an entry in the left rail with `Place::Rail { zone, order }`.
`zone` is a `feat::Zone`: `Activity` (what happens now: Requests 10,
Network 20, Team leads 30), `Browse` (views to read: Commits 10,
Worktrees 20, Files 30) or `Configure` (what is set up: MCP 10, Skills 20,
Kits 30, Templates and disk 40; Settings is always its last). `order` sorts within the zone, lower
first. The rail draws the activity and browse zones at its top, the
configure zone at its bottom, Jarvis apart under it, and a hairline between
two zones (`rail-zone-<zone>`). It is a column on the window's own ground,
with no box or border, as the top bar and the status bar are; an entry
fills under the pointer and sinks a little under a press.

```rust
Extra {
    place: Place::Rail { zone: Zone::Configure, order: 10 },
    id: "mcp".into(),                 // key `rail-mcp`
    label: "MCP".into(),              // the tooltip's first line
    icon: Some("plug".into()),        // its one mark (icons.rs)
    tone: "blue".into(),              // colour by meaning
    help: "MCP servers the sandboxes reach".into(), // the tooltip's second line
    count: None,                      // a badge (amber with tone amber or red)
    intent: Some(("open_panel".into(), json!({ "screen": "mcp" }))),
}
```

A status dot on an entry (live state, such as the virtual Mac's): a second
extra, `Place::RailStatus("<the entry's id>")`, whose `tone` is the dot
(`green`, `blue`, `amber`, `red`; `muted` a hollow grey ring; none, no dot),
drawn at the icon's lower right with a dark ring, key `rail-<id>-dot`. Say
the state in the entry's `help` too: colour is never the only signal.

An entry whose intent is `open_panel {screen}` or `open_modal {screen}`, or
a feature's own opening intent whose screen is named as the entry's `id`
(Templates and disk: `templates_show`, screen `templates`), is marked on
while that screen shows (a tile of its tint and a 2 pt bar of its
colour on the rail's edge, `rail-<id>-on`), and a second press closes a
panel or an overlay it opened. When the rail is too short for every entry (it holds 18
at a 720 pt window), the configure zone's entries fold first into one
**More** entry (`rail-more`, its menu `rail-more-list` opens right of it,
the folded entries keep their keys), then the browse zone's; the activity
zone, Settings and Jarvis never fold.

### Worked example

```rust
// src/feat/hello.rs
use super::*;
use crate::intent::{Arg, Risk, Spec};

pub const FEATURE: Feature = Feature {
    name: "hello",
    data: &[Data { key: "hello_rules", path: "/api/hello", on: &["hello"], every: 0, lazy: false }],
    screens: &[ScreenDecl { name: "hello", src: include_str!("../../screens/hello.luau"), slot: Slot::Panel { title: "Hello", icon: "info", width: 320.0 } }],
    intents: &[
        Spec { name: "hello_allow", risk: Risk::Approval("Allow a host"), args: &[("host", Arg::Str, true)], doc: "Asks the core's dialog to allow a host." },
        Spec { name: "hello_remove", risk: Risk::Direct, args: &[("host", Arg::Str, true)], doc: "Removes a rule." },
    ],
    act,
    ..Feature::EMPTY
};

fn act(_cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    let host = a.req("host");
    Ok(match a.name {
        "hello_allow" => vec![Confirm::new(format!("Allow {host}?"), Call::post("/api/hello/allow", serde_json::json!({ "host": host }), format!("allow {host}")).then(&["hello_rules"]))
            .line(format!("Every sandbox may reach {host}, until you remove the rule."))
            .labels("Allow", "Cancel")
            .into_action()],
        _ => vec![Action::Call(Call::post("/api/hello/rm", serde_json::json!({ "host": host }), format!("remove {host}")).then(&["hello_rules"]))],
    })
}
```

```lua
-- screens/hello.luau: a button in a list row
button{ "Allow", action = "allow", arg = row.host }
-- actions
allow = function(_, host) return intent("hello_allow", { host = host }) end,
```

Then `hello,` in `features! { }`, a fixture `fixtures/hello/basic.json`
with `daemon.hello_rules`, and `scripts/screen.sh hello basic`.

## Features

Each feature's own section: its data keys, screens, intents and extras.
Each thread owns the text under its heading.

### network

**The counts.** `GET /api/approvals` is `sbx policy approval ls --format
json`: the whole machine's requests, unfiltered (sbx lists a refused host
again at each retry; a `network` request is a host sbx already refused,
nothing waits on it; a `port` request holds a kit and lapses after 45 s).
Only listed sandboxes' requests count. A sandbox's row (`⚑ N`) and its pane
bars (`pane-<n>-x-approvals`, "sbx asks N") count every request of it, as
the web UI's row does (it has no total). The top bar's `extra-topbar-approvals`
counts one per sandbox and host; its tooltip says the requests, the distinct
hosts and the sandboxes. Amber when a request holds something, else quiet.

**Panel.** Requests grouped by sandbox and host (`×N`), the newest's options
(`answer-<id>-<option>`; answering goes through the core's dialog); a group's
Dismiss takes all its copies; `approvals-dismiss-all` dismisses every refused
host listed. At most 25 cards are drawn; `net-req-more` ("Show 25 more")
draws the next ones, and the summary line says "Showing 25 of N".

**The filter.** A sandbox's own entries (its row's bubble and menu item
"Network requests (N)", its pane bars' "sbx asks N", its Network item, the
one-request notice) open the panel on that sandbox's requests only; the top
bar and the many-requests notice open it on every sandbox's. Under a filter
the header reads "Waiting for you N in" with the chip `net-filter-chip`
(the sandbox's name and an x) and `net-filter-all` ("Show all M"); the
summary line, the badge and the bulk button count only what is shown, and
the bulk button reads "Dismiss these N" (or "Dismiss all N of <sandbox>"
when some cards are not drawn). With nothing left: "Nothing waits in
<sandbox>." and the way back. The sandbox picker keeps the filter on (it
moves to the picked sandbox) or off. The filter is view state in data key
`network_view` (`{filter}`, or null): changing it reads and sends nothing,
and closing the panel drops it.

**`<screen>_view`.** A panel's view state that must not outlive it lives
in the data key `<screen>_view`; the core drops that key when the panel
closes (`close_panel`, the tab's x), so the next opening starts clean.

**Intents** (beside the policy and port ones): `network_show {sandbox?,
filter?}`: opens the panel on that sandbox's policy and ports, filtered to
its requests unless `filter` is false; without a sandbox, unfiltered.
`network_filter {sandbox?}`: sets or clears the filter only.
`approvals_dismiss {sandbox?, title?, expect?}`: direct; sbx's own `dismiss`
option on each `network` request of the listed sandboxes (narrowed to one
sandbox and host when given), one `POST /api/approvals/respond` after the
other, a notice at the end. `expect` is the number on the button the person
pressed: if the list now holds another number, nothing is sent and an error
says the list changed. A request that holds something is never dismissed
this way.

**sbx 0.54: an automatic host port.** Publish with the host port empty
sends no `host_port`: sbx picks a free one, and the answer says which
(`data.network_publish`: `{sandbox, sandbox_port, host_ip, host_port,
assigned, note, forwarded_port}`, or `{error}`; `{busy}` while it runs,
the Publish button `port-publish` busy). The row of that port carries
`port-picked-<spec>` ("sbx picked"), and `port-published` under the form
says "Published 5173 on 127.0.0.1:49153, the port sbx picked." An older sbx
publishes on the sandbox port and its `note` shows in amber ("automatic host
port needs sbx 0.54: ..."). A fixed host port is unchanged (the core's
dialog).

**sbx 0.54: Why?** Each allowed host of Recent egress has `why-<host>`
("Why?"): `network_why {sandbox, target}` reads `GET
/api/sandboxes/:name/policy/check?target=` and the answer shows under the
host (`why-answer`, closed by `why-close`): allowed or not, `why-rule`
("Rule: r-12ab", or "No rule named") and sbx's own words `why-raw`, all set
as text. When sbx names a rule id the panel's rules list has, `why-rm` is
that list's own remove (`network_rule_rm` for an allow rule, else
`network_unblock` and its dialog). An older sbx, or a daemon without the
route: "needs sbx 0.54", muted. `data.network_why`: `{sandbox, target,
busy, supported, allowed, rule, rule_id, raw, note, removable, error}`.
`network_why_close` hides it. Both are direct and read only.

### create

New sandbox (the web UI's `create.js`, and the bring-up cards of
`sandboxes.js`). The form is the core's: the screens show it and change it
one intent at a time, so what is sent and what the core's dialogs list is
never text from a screen.

**Screens.** `create` (modal, 640 pt): the chooser, the workspace form and
the chat form, by `data.create.dialog`. Bring-ups have no screen and no
panel: the core's status bar shows them (key `status-jobs`), and its press
lists each one in a read-only popover (`status-jobs-pop`; per sandbox
`job-<name>`, its steps `job-<name>-step-<i>`, `job-<name>-error`, and the
two actions `job-retry-<name>`, `job-dismiss-<name>`). Escape, a press
outside, or nothing left to list close it. A failure stays in the bar, red,
until retried or dismissed, and says so in an error notice. The palette's
"Show the sandboxes being created" and `open_panel {screen: "create-jobs"}`
(kept as an alias) open the same popover; with nothing listed, a notice
says "Nothing is being created."

**Corner cards** (key `corner-jobs`, the web UI's corner stack): while
anything is listed, one card per sandbox (`corner-job-<name>`), newest on
top, pinned to the pane area's bottom right (12 pt in): above the status
bar, left of the Jarvis panel and any docked panel, so the Jarvis input is
never covered; only the cards take a press. Each is the popover's card,
compact: the name, the step that runs (`corner-job-<name>-step-<i>`, with
what sbx prints under it) beside a busy ring (`corner-job-<name>-busy`); a
failure stays with sbx's words (`corner-job-<name>-error`), the denied
hosts with the same allow (`corner-job-allow-<name>-<host>`: network's
`network_allow`, the core's dialog), `corner-job-retry-<name>` and
`corner-job-dismiss-<name>`. Three at most, then `corner-jobs-more` ("and N
more: open the status bar", the popover). A ready one leaves the list and
its card fades out (the status bar says "created"). The cards give way
while the popover is open; menus, popovers, modals and the core's dialogs
draw above them. Main window only: a page window shows its page's panes,
no status bar and no cards.

**Its confirmation.** When the sandbox reaches more of this machine than
its workspace, `create_submit` first lists what in the core's dialog
("Create <name>?", Create and Cancel), and the job waits in the bar as
`asking` ("Waiting for you"). The dialog is a `Confirm::own_progress` one:
Create sends the call once and closes it at once, and the job runs in the
bar from that moment (`on_sent`), so the person can go on working. A call
that could not go out (not connected) closes it too: the job fails with the
dialog's words ("Not connected: ..."), with Retry and Dismiss; a refusal or
an error of the daemon fails it the same way through its answer. Cancel, the
x or Escape send nothing and leave the job `asking`, with Retry (asks again)
and Dismiss. The daemon's later "Allow host access?" for the same job is
the same kind of dialog: Allow sends the lines shown and closes it, the job
runs; Cancel leaves it `asking`.

**The agent.** The workspace form has a control "Agent" (`create-agent`,
one button per agent: `create-agent-<id>`, the chosen one primary) under
Host and above Name, drawn from `data.create.agents`. The list is the
daemon's: the `agents` key of `GET /api/template/status`, the call the
dialog already makes when it opens (`[{id, label, unsupported: [{feature,
reason}]}]`; read in one place, `model::agents_from`). With no `agents` (an
older daemon) or a single entry the control is not drawn, `agents` is
empty, and the request carries no `agent`: the dialog is the one from
before. With two or more, the first is chosen when the dialog opens, and
`create_submit` always sends the chosen id as `agent`, Claude Code's too
(without the field the daemon takes the workspace file's agent). Choosing
an agent (`create_agent`) turns off each box whose feature it lists as
unsupported, here Remote control (`remote_control`), Claude in Chrome
(`chrome`) and Rebuild the starting template (feature word `template`,
box `rebuild`): its row is not drawn at all, no box (`create-rc`,
`create-chrome`, `create-rebuild`), no greyed row and no reason line.
Rebuild is drawn only when its own rule holds too (a template offer, a
local host), and off sends `template: "default"`. Off means off in what
is sent and in the confirmation's lines too. The person's ticks are kept
in the form: choosing an agent that has the feature draws the rows again,
ticked as they were. A `create_toggle` that ticks a feature with no box
(an intent can arrive without one) is refused with the daemon's reason,
as text. Labels are the daemon's words, drawn as text. The chat form has
no Agent control.

**Extras.** `create` ("New", opens the chooser): drawn in the sidebar's
header (`sidebar-new`), on the rail under Files while the sidebar is hidden
(`rail-new`), and in the palette (⌃⌥N / Alt+N).

**Data.** `data.create` (set by the core, not read from a route):

| Key | What |
|---|---|
| `dialog` | `chooser`, `workspace`, `chat`, or nil |
| `hosts`, `host`, `remote` | Host items (`id`, `label`; empty with no remote host), the chosen one, whether it is remote |
| `name`, `name_note`, `name_problem` | The name as cleaned, the rule when a character was dropped, why it cannot be used (taken, rule) |
| `chat_name`, `chat_suggestion`, `chat_note`, `chat_problem` | The same for a chat; empty uses the suggestion |
| `path`, `path_tag` | The folder shown; `Selected` (it is the workspace) or `Browsing` (extra folders are added) |
| `listing` | `path`, `parent`, `can_up`, `entries` (`name`, `path`, `starred`, `added`); `listing_error` when it failed |
| `favourites` | `path`, `name`, `missing` |
| `repos`, `repo_hint`, `repo_hint_error`, `can_add_repo` | The sandbox's folders (`path`, `readonly`; the first is the workspace) |
| `carve_parents`, `carves`, `carve_pick`, `preview` | Restricted sub-folders: where one can go, each (`rel`, `access`, `enforce`, `note`, `hidden_count`, `error`), the pick in progress (`root`, `cur`, `can_use`, `typed`, `error`), the daemon's preview (`summary`, `bad`, `warnings`, `files`, `more`, `stub`) |
| `ports`, `kit_mounts` | Port rows (`sandbox`, `host`, `alias`, as typed); kit folders (`kit`, `target`, `host`) |
| `template`, `rebuild`, `remote_control`, `chrome`, `git_url` | The template offer (`note`, `help`) when `template = "auto"`; the boxes (`rebuild`, `remote_control` and `chrome` as drawn and sent: false while the chosen agent does not have the feature); the git URL (remote host only) |
| `agents`, `agent`, `unsupported` | The agents the daemon offers (`id`, `label`, `chosen`; empty with fewer than two: no control); the chosen id (nil with no control); the chosen agent's missing features, `{feature = reason}` (`remote_control`, `chrome`, `template`, and others no box of this dialog shows) |
| `can_create`, `create_problem`, `error` | Create is pressable; why not; the last refusal of the picker or the favourites |
| `jobs` | `sandbox`, `state` (`running`, `asking`, `ready`, `failed`), `headline`, `steps` (`label`, `state`: `done`, `running`, `failed`, `waiting`; `detail`), `error`, `warnings`, `can_retry` |

**Intents** (all Direct; indexes count from 1):

| Intent | Arguments | What the core does |
|---|---|---|
| `create_open` | `dialog` (`chooser` default, `workspace`, `chat`) | Opens the dialog; the workspace form starts empty and reads the folders, favourites, remote hosts, kit folders and template state |
| `create_host` | `host` (`local` or a remote host) | The folder list, kit folders and git field follow |
| `create_browse` | `path` (none: home) | Lists that folder; while picking a restricted sub-folder, a folder outside it is refused |
| `create_pick` | `kit` (number) | The system's folder picker (`POST /api/fs/pick`); browses to the folder, or fills kit folder `kit` |
| `create_star` | `path` | Stars or unstars it (`POST /api/fs/favourites`; the daemon's refusal shows in `error`) |
| `create_repo` | `action` (`toggle` with `path`, `add`, or `main`, `rw`, `ro`, `remove` with `index`) | The sandbox's folders |
| `create_carve` | `action` (`pick` with `path`; `use`, `typed`, `cancel`; `none`, `ro`, `strict`, `soft`, `remove` with `index`) | Restricted sub-folders; the preview is asked again (`POST /api/carve/preview`) |
| `create_port` | `action` (`add`, `remove` with `index`) | Port rows |
| `create_set` | `field` (`name`, `chat_name`, `git_url`, `port_sandbox`, `port_host`, `port_alias`, `kit_mount`, `carve_typed`), `value` (none: empty), `index` | A text field; give it on every edit |
| `create_toggle` | `field` (`remote_control`, `chrome`, `rebuild`), `on` | A box. Ticking a feature the chosen agent does not have (`rebuild`: the feature `template`) is refused with the daemon's reason |
| `create_agent` | `agent` (an id of `data.create.agents`) | The agent the sandbox runs; refused for an id the daemon does not list, or while there is no control |
| `create_submit` | none | Creates (`POST /api/sandboxes/create`). When the sandbox reaches more of this machine than its workspace (extra folders, kit folders, ports, Chrome) the core lists what in its own dialog first |
| `create_chat` | none | Creates the chat sandbox (`POST /api/sandboxes/chat`) |
| `create_retry` | `sandbox` | Sends a failed creation again, as first sent |
| `create_dismiss` | `sandbox` | Forgets a finished or failed one |

When the daemon refuses a bring-up for want of host access its `sbxw.toml`
asks for (409 with `consent`), the core shows the daemon's lines in its own
dialog and sends them back as `approved` only on Allow (`core_only`). Once
ready, the core selects the sandbox and opens its agent in a spare pane.

### templates and a sandbox's lifecycle

Two features: `templates` (`src/feat/templates.rs`, the Templates dialog)
and `shell` (`src/feat/shell_extras.rs`: the Manage dialog
`sandbox-actions`, the Recreate with kits dialog `recreate-kits`).

**Its direct entry**: **Templates and disk** (`rail-templates`, icon `copy`,
help "Templates, disk usage and volumes"), in the rail's configure zone
after Kits (order 40), declared by the feature's `extras`. It raises
`templates_show` with no argument: no sandbox preselected (the save form's
select starts on its usual default), and the templates, disk usage and
volumes are read as by any other way in. The dialog's content (the volumes
of a removed sandbox, disk usage, the saved templates) belongs to no
sandbox, so it is not reached only through one. The palette finds it by its
label and help (templates, disk, volumes). The other ways in stay: a
sandbox's menu "Save as template…", Manage's "Save as a template…" and an
unusable row, each passing its sandbox. A modal: its backdrop covers the
rail, so Escape or its Close button closes it.

**Templates dialog** (`templates`, `data.templates`, `data.disk_usage`,
`data.volumes`): the saved templates, saving a sandbox as one, `sbx df`, and
the **Volumes** section under Disk usage (sbx 0.56). `data.volumes` is `GET
/api/volumes`: `ok`, `supported`, `why`, `sandboxes` (each `sandbox`,
`exists`, `declared` paths, `volumes` names, `error` when listing that name
failed). One card per name (`vol-<sandbox>`). A name whose sandbox is gone
and that has volumes gets Remove (`vol-rm-<sandbox>`); an existing one gets
one quiet line (`vol-keep-<sandbox>`) and no Remove; a failed listing says
sbx's words (`vol-error-<sandbox>`). `supported` false: the daemon's sentence
(`vol-unsupported`). Nothing to list, or no answer yet: the section is not
drawn.

| Intent | Arguments | What the core does |
|---|---|---|
| `templates_show` | `sandbox` (the one preselected; none from the rail's entry) | Opens the dialog and reads templates, disk usage and volumes again |
| `template_save` | `sandbox`, `tag` (required) | Saves the sandbox as that template; can take minutes |
| `template_rm` | `tag` (required) | **Risk: approval.** Removes a listed template, after the core's dialog |
| `disk_usage` | `verbose` (bool) | Reads `sbx df` again |
| `volume_rm` | `sandbox` (required) | **Risk: approval.** Removes the volumes of a listed name whose sandbox is gone (`POST /api/volumes/rm`, 50 names a request). The core's dialog names the sandbox and every volume **as the daemon listed them**: the screen sends the name only. Refused while the sandbox exists, when sbx has no volumes, and for a name holding a control character. A removal that left a volume says which |

**The row's lifecycle** (`shell`):

| Intent | Arguments | What the core does |
|---|---|---|
| `sandbox_remove` | `sandbox` (required) | **Risk: approval.** Removes it for good, after the core's dialog |
| `sandbox_recreate` | `sandbox` (required) | **Risk: approval.** Recreates a sandbox an older sbx made |
| `sandbox_recreate_kits_show` | `sandbox` (required) | Opens the Recreate with kits dialog and sets `data.recreate_kits` (`sandbox`, `kits`, `about`, `lost`: the core's sentences; `can_save`: false for a Codex sandbox, which sbx cannot save as a template). Refused for a chat, a row without `kits_pending`, an unusable row |
| `sandbox_recreate_kits` | `sandbox` (required), `snapshot` (a template tag to save first) | **Risk: approval.** The core's dialog names the sandbox, the kits, the tag and what is lost; then `POST /api/sandboxes/:name/recreate` with `{snapshot}` or `{}`. Same refusals; a Codex sandbox's `snapshot` is dropped. The answer's `warnings` are all shown |
| `sandbox_duplicate`, `sandbox_detach` | `sandbox`, `new_name` | A new sandbox on the same workspace; close its terminals |

**Recreate with kits.** sbx 0.57 no longer adds a kit to a sandbox that
exists. A row with `kits_pending` (never a chat) has "Recreate with kits…" in
its ⋯ menu (the extra `recreate-kits`) and in its Manage dialog
(`sa-recreate-kits`). The dialog (`recreate-kits`) shows the kits, what is
lost, "Save a template first" (`rk-save-box`, ticked) with its tag (`rk-tag`,
`<name>-before-kits`), and "Recreate…" (`rk-confirm`), which only raises the
intent: the core's dialog asks before anything runs.

**An unusable row** (`unusable`): its state word is "unusable", red, with the
daemon's sentence as its tooltip (`unusable-<name>`; the row's help says it
too). Its ⋯ menu holds only "Save as template…" (`save-template`:
`templates_show`) and "Remove…" (`remove`: `sandbox_remove`); its one button
is Remove; a press selects it and opens nothing. The core refuses to open or
start it whoever asks (`App::open_with`), with a notice carrying the
sentence. The daemon refuses the rest (typing, bring-up, and for now saving
it as a template, with the command to run by hand): its sentence is shown.

### setup

The web UI's Setup dialog (`assets/js/setup.js` and its tabs): secrets and
the GitHub token (tab "Secrets and sign-in", with the dropped files
setting), remote hosts ("Remote hosts"), the voice models ("Voice"). A
modal, opened by Settings at the bottom of the rail
(`open_modal { screen = "setup", arg = <tab> }`, the tab shown last; a tab
kept from before MCP, Kits and Skills left opens on the first tab). MCP
servers, Kits and Skills were tabs here: each is now a docked panel with
its own rail entry ([mcp](#mcp), [skills](#skills), [kits](#kits)), with the
same intents, arguments and dialogs.

Files: `src/feat/setup/` (rules, stand-in, tests), `screens/setup.luau`,
`fixtures/setup/`. The stand-in still answers every route of the former
tabs too (`setup/standin.rs`, one fixture object), and `fixtures/setup/`
serves the three panels' tests. Data, each key one route's answer as the
daemon gives it (why a read failed: `data.app.errors[key]`, shown as a red
line in its tab): `data.accounts` (`GET /api/accounts`: the model accounts
in the person's order, the global claude.ai sign-in first; for each, its
mark, its parameters (base URL, region, project) and where its secret is,
never the secret; the kinds the add form offers, each with its fields and
their notes, its secret's label (none for Vertex, with what is said
instead) and its mark, greyed ones with their reason; whether the macOS
Keychain is here), `data.secrets` (`GET /api/secrets`: names, scopes and
kinds, never a value; and `sign_ins`, each agent's sign-in as sbx holds
it, see "Sign-in and services" below), `data.github_token` (`{set, gh}`),
`data.remote_hosts`, `data.voice` (`GET /api/voice`, then each `voice`
event). Set by its intents: `data.provision` (`{host, command}`,
`host_provision`).

`data.plaintext_http` (`GET /api/settings/plaintext-http`:
`{ ok, supported, why, value, raw }`, sbx's `secret.allowPlaintextHTTP`).
Set by a call's answer: `data.secret_headers_run` and
`data.plaintext_http_run` (the last answer of the headers route and of the
setting's `POST`; only their `note` is drawn).

**Custom secrets' headers** (sbx 0.55, the "Other services" card of
"Secrets and sign-in"). The add form has an optional Headers field
(`secret-headers`) under Variable, with one line (`secret-headers-help`):
"Leave empty for sbx's default auth headers: <`data.secrets.default_headers`>.
A secret sent in any other header must name it here, or sbx refuses the
request." (no list from an older daemon: the sentence without it). A
stored secret the list gives as global, with a placeholder, has "Set
headers…" (`secret-headers-open-<variable>`): it opens a field under the
row (`secret-headers-edit`: the names, Cancel, and "Set headers…",
`secret-headers-set`, which raises `secret_headers_set` with the variable
and the names). sbx does not say which headers a stored secret has, so
none is shown per secret, and nothing here says the names replace the
current ones: the line under the field and the dialog say sbx "is asked to
send this secret in these headers", and that whether they replace or add
is not known. After a change, sbx's words when the daemon
gives any (`secret-headers-note`). Header names are checked in the handler
by the daemon's rules, in its order and words: 8 at most, 64 characters at
most, letters, digits, `-` and `_` starting with a letter, none twice
whatever its case.

**Credentials over plain HTTP** (sbx 0.57, the card under "Other
services", `plain-http`): where sbx's proxy may put credentials in
requests that are not HTTPS, for every sandbox.

| The answer | Drawn as | Offered |
|---|---|---|
| `value` `none` | "HTTPS only" (`plain-http-value`) | "Allow localhost…" (`plain-http-localhost`) |
| `value` `localhost` | "also http://localhost" | "Set to none…" (`plain-http-none`) |
| `value` `all` | "every plain-HTTP host, set outside sbxw" | "Set to none…" only: sbxw never sets `all` |
| any other `value` | `raw`, as text ("not known" when empty) | "Set to none…" only |
| `supported` false | the daemon's `why` (`plain-http-why`) | nothing |
| `{ ok: false }`, no `supported`, no answer, the route's error | "sbxw could not read this sbx setting." and the error (`plain-http-unread`) | nothing |

Toward localhost the core's dialog asks, in red: "Let sbx put credentials
in plain-HTTP requests to localhost? Anything listening on localhost in a
sandbox's reach can then receive them. This is an sbx setting for every
sandbox." The handler takes `localhost` from `none` only, and refuses any
word but `none` and `localhost` whatever the screen sends. After a change
the setting is read again and drawn as it then says (the answer's own
`value` may still be the old one for a few seconds), with the daemon's
`note` under it (`plain-http-note`). Every word of the daemon's here
(`why`, `raw`, `note`, the header names) is drawn as text.

**No intent carries a secret value.** The value of a token, a custom secret
or an MCP header placeholder is typed in the core's dialog, sent once and
forgotten; a screen only sees names and whether a value is set.

**Accounts** (T-37, first card of "Secrets and sign-in", `src/feat/setup/accounts.rs`):
one row per account, in order, with its number, its platform's mark
(`mark-*`, 20 pt, its kind's name written beside it), label, kind, its
parameters and where its secret is ("stored in Keychain", "not found in the
Keychain" in amber, the reference text, or for Vertex "No secret stored:
the token will come from gcloud on this Mac."), a "may be proposed" box, ↑
and ↓, Edit and a bin. The global sign-in has no control and says "always
first". Below, the add (or edit) form, drawn from the daemon's `kinds`:
label; kind (an API key named with its provider, "OpenAI: API key", any
other kind by its own name, "Amazon Bedrock"; each item with its mark, a line between providers; the chosen kind's mark and name beside
the control); the kind's parameters only (a gateway's base URL, Bedrock's
AWS region, Vertex's project ID and region), each with a note saying what
to put there and its refusal beside it in red while it does not fit (the
daemon's shapes, on the shared table `tests/js/account-cases.json`; Add
waits until each fits); where the secret is kept (macOS Keychain,
unavailable with its reason on a host without one, or a reference; none for
Vertex, which says why instead); the may-be-proposed box (off by default:
every addable kind is billed per use). The secret itself is asked in the
core's dialog, labelled as the kind's ("Bedrock API key", "Gateway token",
"API key"). Kinds: Anthropic's API key, Amazon Bedrock, Google Vertex AI,
an Anthropic-compatible gateway, OpenAI's and Google Gemini's API keys; a
second claude.ai subscription stays greyed (not possible with sbx 0.54).
The card says "Choosing an account for a sandbox comes next.": sandboxes do
not use accounts yet.

**Sign-in and services** (the card under SSH access in "Secrets and
sign-in"): what sbx holds for the services it knows, names only. First,
one row per entry of `data.secrets.sign_ins`, in the daemon's order (one
per agent sbxw runs): `{ agent, label, provider, service, state, line,
command }`.

| Part of the row | From | Drawn as |
|---|---|---|
| The mark (`sign-in-N-mark`) | `agent`, by the closed pairs the sidebar and the pane bar use: `claude` is `mark-claude`, `codex` is `mark-openai` | any other word: the neutral `sparkle`, never a wrong mark |
| The label (`sign-in-N-label`) | `label` (`Claude Code`, `Codex`) | text |
| The line (`sign-in-N-line`) | `line`, the daemon's one sentence: what sbx lists, and for a command where it is run | text; the screen adds no words of its own about where |
| The state (`sign-in-N-state`) | `state` | `present`: "Every sandbox" (green). `absent` with a `command`: "Not signed in" (amber). `absent` with none (Claude Code: a `/login` in the sandbox needs no entry here): "No entry" (neutral). `unknown`, or any other word: "Not known" (neutral) |
| The command (`sign-in-N-command`, `sign-in-N-copy`) | `command`, when it is a string (`sbx secret set openai --oauth`) | code, with Copy: `copy_text` with that text, the clipboard and nothing else |

Read only: the rows start nothing and run nothing; there is no control
that runs the command, and no intent of theirs reaches the daemon. sbxw
never runs the sign-in and never sees a token. `N` is the row's place (the
agent word is the daemon's text, so it is not a key). An entry that is not
an object, or has no `label`, is not drawn. Under the rows, sbx's service
entries as before (`service-<name>`, "every sandbox" or "only <sandbox>"),
except a global entry of a service a sign-in row speaks for (its
`service`): the row already says it, so it is not listed twice. One kept
for a single sandbox still is. The title's count is every service entry
sbx lists. Without `sign_ins` (an older daemon, or the route's error): the
card as it was, service rows only, and "No service credential stored..."
when there is none.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `setup_load` | `section` (`secrets`, `hosts`, `voice`) | direct | Reads that tab's data again |
| `github_token_set` | none | approval | Asks for the token in its dialog, stores it as sbx's `github` secret |
| `github_token_gh` | none | approval | Makes sbx use this machine's `gh auth token` |
| `github_token_rm` | none | approval | Removes the `github` secret |
| `secret_custom_set` | `hosts` (comma or space separated), `env`, `headers` (optional, comma or space separated) | approval | Asks for the value in its dialog; the proxy puts it in requests to those hosts, in the named request headers (none named: sbx's default auth headers, listed in the dialog) |
| `secret_headers_set` | `env` (the secret's variable, as sbx lists it), `headers` (comma or space separated) | approval | Asks sbx to send a stored global custom secret in the named request headers (whether they replace or add to its current ones is not known). The placeholder is read from the daemon's list by the handler, never taken from the screen; the dialog names the variable, its hosts and the headers. Never a value |
| `plaintext_http_set` | `value` (`none` or `localhost`; anything else is refused in the handler) | approval | Sets sbx's `secret.allowPlaintextHTTP` for every sandbox, then reads it again. `localhost` from `none` only |
| `secret_rm` | `name` | approval | Removes a global secret |
| `account_add` | `label`, `kind` (`api_key`, `bedrock`, `vertex`, `gateway`, `openai_api_key`, `gemini_api_key`; `second_claude_ai` is refused with its reason), `at` (`keychain`, `reference`; `gcloud` for Vertex), `reference`, `may_propose`, `base_url`, `region`, `project` (the kind's own, checked against its shape; another kind's is refused) | approval | Kept in the Keychain: asks for the secret in its dialog (labelled as the kind's), which the daemon hands to the Keychain on stdin. A reference: checked against the closed shapes (`op://`, an AWS Secrets Manager ARN) and stored as text. Vertex: asks for nothing |
| `account_edit` | `id`, `label`, `may_propose`, `at`, `reference`, `new_key`, `base_url`, `region`, `project` | approval | Changes what is given (the kind never changes); a new secret (`new_key`, or a reference account moved to the Keychain) is asked in its dialog; a move to a reference deletes the Keychain item |
| `account_rm` | `id` | approval | Removes the account and its Keychain item (a reference is forgotten). The claude.ai sign-in is refused |
| `account_move` | `id`, `dir` (`up`, `down`) | press | Moves it one place in the order |
| `account_propose` | `id`, `on` | press | Sets its may-be-proposed flag (stored only: nothing proposes yet) |
| `host_save` | `name`, `ssh` or `host`/`user`/`port`/`key`, `agent_port`, `sbx_path`, `trust_secrets`, `editing` | approval | For a new address, reads the host key first and shows its fingerprints; adds or edits the host |
| `host_rm` | `name` | approval | Unregisters a host (with records there: an acknowledgement, then forced) |
| `host_test` | `name` | direct | `sbx version` over the link |
| `host_provision`, `host_provision_close` | `name` / none | direct | Shows or hides the command that installs sbx there |
| `hosts_reload` | none | direct | Reads hosts.toml again |
| `voice_install` | none | approval | Downloads the voice models; progress in `data.voice.job` |
| `voice_cancel` | none | direct | Stops the download |
| `voice_rm` | none | approval | Deletes the models |
| `voice_warm` | none | direct | Loads the models now |

**SSH access to sandboxes** (`src/feat/ssh.rs`, its own small feature so
that its busy state and failure stay out of the other dialogs): the card
under Accounts in "Secrets and sign-in", from `data.ssh` (`GET /api/ssh`:
`{configured, refresh_due, sbx, refreshed_at}`). While sbx 0.54 asks for
it (`refresh_due`), the card says "sbx 0.54 asks to rewrite the SSH
configuration" with `ssh-setup` ("Rewrite SSH configuration"), and
Settings in the rail is amber. The press is `ssh_setup` (direct, `POST
/api/ssh/setup`, `sbx setup ssh`): busy while it runs (`data.ssh_run.busy`),
then "Rewritten with sbx 0.54.0." and the reminder is gone; a failure shows
sbx's words in red (`ssh-error`, "Not rewritten: ...") and the button
stays. An older sbx: "The one-click rewrite needs sbx 0.54.", no button; a
daemon without the route: no card.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `ssh_setup` | none | direct | Rewrites the `*.sbx` block of `~/.ssh/config` with the running sbx |

### mcp, skills, kits

Three overlays over the pane area (`Slot::Overlay`, as Commits and
Worktrees: the core's header with the icon, the title, "Esc closes" and the
cross; one overlay at a time; the terminals under it untouched), each its own feature
(`src/feat/mcp.rs`, `skills.rs`, `kits.rs`, tests beside them) and its own
rail entry in the configure zone above Settings: MCP (order 10), Skills
(20), Kits (30). Their icons, one mark each wherever the view appears (rail,
panel header, palette, Manage dialog, pane menu): `plug` MCP servers (a
connector, not the network's `shield`), `book` skills (not the agent's
`sparkle`, the team's `people` or Jarvis's ring), `box` kits. Each declares its entry in one
function, `rail_entry`, an extra whose intent is `open_panel {screen}`
(the rail marks it on while the panel shows; a second press closes it).
The palette lists the same extras. They were docked panels until the
person asked for them over the panes, as Commits and Worktrees: a docked
panel was one narrow column with most of the room empty. Over the pane area
they use the width (MCP: one column at every width, the add form on top,
the registered servers under it, a server's details under its row; Skills:
one column, the picked sandbox's skills with Look and Keep on top, your kept
skills under it; Kits: from 760 pt two columns, the picker, what waits for you and the kits line | the
selected kit's description, `kits-about`, one column under it).
The `<screen>_view` convention (view state dropped on close) holds for
overlays too: closing one drops its `<screen>_view`.

Each opens for a sandbox from that sandbox's Manage dialog (`sa-mcp`,
`sa-skills`, `sa-kits`), with `<name>_show { sandbox }` (the pane extras
`mcp-view`, `skills-view`, `kits-view` are declared but left out of the pane:
the rail offers the same panel, see "What the ⋯ menu leaves out"); from the rail, on the last sandbox (or file) used, kept in the app's state
file (`data.app.kept.<feature>`). Each panel: a sentence saying what the
thing is, state by colour (green kept or listed, amber a local command or
something waiting for you, red a failed read), one filled button (Add…,
Look, Save…), at most 25 rows of a list then **Show 25 more** (a local cap;
the shared paging helper replaces it when it lands), and an empty state
saying what to do.

#### mcp

`screens/mcp.luau`. Data: `data.mcp` (`GET /api/mcp`), `data.mcp_view`
(`{sandbox}`), `data.mcp_inspect_for` and `data.mcp_inspect`. Keys:
`mcp-sandbox` (the sandbox Load and Unload act on), per server
`mcp-<name>`, `mcp-load-<name>`, `mcp-unload-<name>`, `mcp-auth-<name>`
(remote only), `mcp-edit-<name>`, `mcp-inspect-<name>`, `mcp-rm-<name>`; `mcp-more`, the form
`mcp-name`, `mcp-kind`, `mcp-url`, `mcp-headers` (the header rows), `mcp-client`
(the OAuth client ID: `mcp-client-id` and its help `mcp-client-help`), `mcp-command`,
`mcp-args`, `mcp-dir`, `mcp-save`, `mcp-clear`; `mcp-error`; `mcp-about`
(the quiet line under the title, its full text in the tooltip), `mcp-form`,
`mcp-sel-<name>` (the row's name: opens its details, `mcp-inspect`, under
the row). One column: the form on top (Name and Kind on one row when each
keeps 240 pt, the fields that depend on Kind under them two by two, the
hint and Add… on the last row), the servers under it, each a full-width
row with Load, Unload, Sign in (remote), Edit, Inspect and the bin. The daemon
lists no load state per sandbox (`sbx mcp ls` gives name and type), so a
row shows its kind (remote blue, local command amber), not whether it is
loaded, and the list keeps this machine's order; the list's heading says so.

**Headers** (a Remote server): one row each (`mcp-h-<n>`, `n` a number
the form gives the row), a `select` for the name (`mcp-h-name-<n>`:
Authorization, X-API-Key, Api-Key, Cookie, or Custom…, which adds a name
input `mcp-h-custom-<n>`), the value (`mcp-h-value-<n>`; its placeholder
follows the name: `Bearer ${TOKEN}`, `${API_KEY}`, else `value, or
${SECRET}`) and a remove button (`mcp-h-rm-<n>`); the rows wrap when narrow.
No row is the default (OAuth servers need none): only **Add header**
(`mcp-h-add`) shows; with a row, a note (`mcp-h-note`) says a secret goes in
a value as `${NAME}` and is asked in the next dialog. The screen sends
`headers` as one string, the rows as `Name: value` lines, rows with an empty
name or value left out; the hint lists every `${KEY}` of all rows. A row
that cannot be sent as typed shows its reason under it (`mcp-h-why-<n>`)
and Add… is disabled: a `;` in a value (the intent splits on `;`), a name
that is not an HTTP token, a name set twice, or a credential header without
a `${KEY}` ("Authorization carries a credential: write its value with a
placeholder, such as `Bearer ${token}`, and sbxw asks for the secret
separately"). That is the core's rule (`crates/core/src/mcp.rs`,
`header_refusal`), decided on the name's whole words (split at every
character not a letter or a digit): `authorization`, `auth`,
`authentication`, `token`, `secret`, `password`, `passwd`, `credential`,
`credentials`, `cookie`, `apikey`, or `key` beside `api`, `access`,
`secret`, `private`, `auth`, `subscription`, `license`, `signing` or
`session` (`Mcp-Session-Id`, `Idempotency-Key`, `X-Author` stay free);
picked names and Custom ones alike. `mcp_save` refuses the same before it builds
its Confirm, so a literal credential is never drawn in it. An edit of a
server registered before the rule with a literal credential pre-fills it
as listed, with the reason under the row and Save off until the value is a
placeholder: it is never sent back.

**OAuth client ID** (a Remote server, under the header rows): one optional
input, `mcp-client-id`, with one line of help ("Only for a server that
needs a pre-registered OAuth client, such as GitHub"). A server with no
dynamic client registration (GitHub's) refuses to be added without one; the
daemon's error then says to fill this field, ahead of sbx's words. Filled,
`mcp_save` gets `client_id` (sbx `--client-id`), the hint adds "the OAuth
client secret (optional)", and the core's dialog names the client ID and
asks the client secret as one more optional secret (`secrets.client_secret`,
stored as `mcp:<name>:client_secret` before the add; empty for a public
client, or unchanged on an edit). A header placeholder named
`${client_secret}` is refused: that key is the client secret's.

**Edit** (`mcp-edit-<name>`) fills the form with a listed server's
settings, as the web UI's `mcpStartEdit`: the form says "Edit <name>", Add…
becomes Save…, and the save is the same `mcp_save` with `replace` (its
dialog says the server is removed and added again, which drops its OAuth
token; a secret left empty is unchanged). sbx documents only `name` and
`type`, so the rest is read from the row's `detail` (`url`, `endpoint`,
`remote.url`, `config.url`; `headers` or `config.headers`, a list of
`Name: value` or a map; `command`, `args`, `dir` or `cwd`, each also under
`config`; the client ID from `client_id`, `clientId`, or either under
`oauth` or `auth`, or `config.client_id`: guesses, sbx documents none).
Each header becomes a row, split at the first colon; a name out
of the list is a Custom row; a value that is only a mask (`****`) is left
empty, never sent back, and such a row (or one listed with no value) is not
dropped unsaid: its reason says sbx did not show the value, and Save… stays
off until the value is typed again or the row is removed. When sbx listed no URL (or command), an amber line
says to fill the settings in again. Clear leaves edit mode. Listed text is
a field's value, never markup.

**sbx 0.54: MCP mode.** `mcp-modes` ("Connected now") lists each running
sandbox (`mcp-mode-<sandbox>`): its mode badge (`mcp-mode-word-<sandbox>`:
static, dynamic, or unknown) and the servers connected now, or "no server
connected". Data: `data.mcp_mode`, by sandbox (`GET
/api/sandboxes/:name/mcp`, one `sbx inspect` each), read when the panel
opens, when it moves to a sandbox not read yet, and after a load or an
unload; never on a timer. A server connected in the sandbox picked carries
`mcp-on-<name>` ("connected in <sandbox>"). An older sbx, a remote sandbox
or a failed read: "unknown" in a neutral badge and the daemon's note
("needs sbx 0.54"), never red.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `mcp_show` | `sandbox` (optional) | direct | Opens the panel and reads the servers again, on that sandbox (else the last one used) |
| `mcp_pick` | `sandbox` | direct | Puts the panel on that sandbox (view state) |
| `mcp_load` | `server`, `sandbox` | direct | Loads a server into a running sandbox |
| `mcp_unload` | `server`, `sandbox` | approval | Unloads it |
| `mcp_auth` | `server` | direct | `sbx mcp auth`, in this machine's browser |
| `mcp_inspect`, `mcp_inspect_close` | `server` / none | direct | Shows or hides `sbx mcp inspect` |
| `mcp_rm` | `server` | approval | Unregisters a server |
| `mcp_save` | `name`, `kind` (`remote`, `stdio`), `url`, `headers` (`;` or new lines), `command`, `args`, `dir`, `replace` | approval | Registers (or replaces) a server; one secret field per `${KEY}`; a credential header without a `${KEY}` is refused before its Confirm; a `stdio` one shows its host command and needs "I have read this command" |

#### skills

`screens/skills.luau`. Data: `data.my_skills` (`GET /api/my-skills`),
`data.skills_view` (`{sandbox}`), `data.skills_for` and
`data.sandbox_skills` and `data.sandbox_commands` (`skills_look`). Keys: `kept-<name>`,
`forget-<name>`, `skills-sandbox`, `skills-look`, `found-<name>`,
`keep-<name>`, `skills-more-kept`, `skills-more-found`, `skills-installed`,
`skills-installed-count`, `skills-installed-reason`, `installed-group-<id>`,
`installed-<name>`, `skills-more-inst-<id>`. Looking stays a press: it
starts a stopped sandbox.

After Look, **Installed in <sandbox>** lists every skill and command of
`GET /api/sandboxes/:name/commands`, read only (no Keep: kits and built-ins
come back with every sandbox), with a count, grouped by origin in plain
words: `Kit <name>` (an origin `kit:<name>`), `Kits` (a home command),
`Your kept skills` (a home command named as one you keep), `sbx shared
skills` (a home skill), `Written in this sandbox` (a home skill the keepable
listing also found), `Project` (`workspace`), `Built-in`. A partial answer
(`complete: false`, a stopped sandbox) shows its `reason` as a quiet line;
nothing is started for it. A failed read or a daemon without the route
(404) leaves the panel as before. With the installed list there, an empty
keepable list says "Nothing to keep: …" instead of "No skill in …". Names
are cut to 64 characters, descriptions to 160, the reason to 200.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `skills_show` | `sandbox` (optional) | direct | Opens the panel and reads the kept skills again; its picker on that sandbox (else the last one used) |
| `skills_pick` | `sandbox` | direct | Puts the picker on that sandbox (view state) |
| `skills_look` | `sandbox` | direct | Lists that sandbox's skills (`data.sandbox_skills`) and what it has installed (`data.sandbox_commands`) |
| `skill_keep` | `sandbox`, `name` | approval | Keeps a skill found by `skills_look` for every new sandbox |
| `skill_forget` | `name` | approval | Stops keeping it |

#### kits

`screens/kits.luau`. Data: `data.kits` (`GET /api/kits`), `data.kits_view`
(`{sandbox, path}`), each sandbox's `kits_waiting`. Its rail entry turns
amber with the number of kits waiting (summed over sandboxes); a sandbox
with a kit waiting keeps its amber ✓ on its row (`kit-add`,
`open_terminal` with `mode = "kit-add"`): the answer is sbx's prompt, in a
pane, never this panel. Keys: `kits-waiting`, `kit-answer-<sandbox>`,
`kits-file`, `kit-<name>` (a bundled kit's box), `kit-rm-<ref>`,
`kits-add`, `kit-push`, `kits-defaults`, `kits-discard`, `kits-save`,
`kits-more`, `kits-error`.

**sbx 0.54: a kit install that sbx denied hosts for.** The `denied`
progress event (`{sandbox, step, kit, hosts, source, exists, allow_scope,
message}`) is kept by create (`data.create.denied`, one per sandbox, until
Retry or Dismiss; a notice opens this panel). Each shows here as
`kits-denied-<sandbox>`: what failed, sbx's words (`kits-denied-msg-...`,
as text), each host with `denied-allow-<sandbox>-<host>` (network's own
`network_allow`, the core's dialog) or "allowed" once a rule was added,
`kits-denied-retry-<sandbox>` (`create_retry`: the same bring-up again; the
daemon adopts the sandbox and adds the kits not applied yet) and
`kits-denied-dismiss-<sandbox>` (`create_dismiss`). The button reads "Allow
for this sandbox" only when the rule is the sandbox's (`allow_scope`
`sandbox`); for a sandbox that does not exist it reads "Allow for all
sandboxes", and its tooltip and dialog say the rule is every sandbox's. The
status bar's bring-ups popover lists the first 3 hosts of a failed one with
the same buttons (`job-allow-<sandbox>-<host>`), then `job-denied-more-<sandbox>`
("and N more: open Kits").

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `kits_show` | `sandbox` (optional) | direct | Opens the panel and reads the kits lines again, on the file that sandbox uses (else the last one used) |
| `kits_pick` | `path` or `sandbox` | direct | Puts the view on one of the files, or on the file a sandbox uses (the picker at its top; view state) |
| `kits_save` | `path`, `kits` (one reference per line) or `defaults = true` | approval | Rewrites that file's `kits` line (or removes it); the dialog lists what is added and removed and asks for an acknowledgement for kits that reach outside the sandbox |

### threads

Threads, plans and the lead (the web UI's thread parts of `panes.js`,
`plans.js`, `board.js`, `worktrees.js`). Files: `src/feat/threads/`,
`screens/threads.luau`, `plans.luau`, `plan-review.luau`, `threads-new.luau`,
`fixtures/threads/`. Report: `.sbxw-artifacts/desktop/THREADS.md` in the main checkout.

**Screens.** `threads` (panel "Threads"): one sandbox's sessions, Team
mode, its plans, and the Worktrees and Board tabs (the Board tab is the shared plan's claims board, not the Dashboard). `plans` (modal, `arg` =
a plan id): its threads' state once approved, the merge once proposed;
a plan still waiting shows a line and Review plan, which opens the review.
`plan-review` (modal filling the window, `arg` = a plan id): a plan waiting
for the person (`pending`) or for the lead's next version after they asked
for changes (`changes_asked`); below. `threads-new` (modal, `arg` = the
sandbox): New thread, or a session on the main checkout.

**The plan review** (T-57, `screens/plan-review.luau`). Left, the plan as
one document: the summary and the lead's plan note (the lead's Markdown,
no link opens from it), the variant and its why, the test command, each
thread as a card; right, the
remarks in plan order: the general comment at the top, the drafts not
sent, and the rounds sent with the lead's outcome and answer for each.
Under 900 pt of room the two are one column. The whole document is one
selection group (`rv-doc`): a selection opens a menu (Comment, Remove,
Replace with, unclear, split; the chord opens it too); each element has its
own Remark menu (`rv-summary-remark`, `rv-note-remark`, `rv-variant-remark`,
`rv-tests-remark`, `pt-<i>-remark`). Comment and Replace with open a small
field first (`rv-new`); the others draft at once. A remark names its
passage by the key of the text it was made on (`rv-summary`, `rv-note`
with `-b<n>` per Markdown block, `rv-why`, `plan-test-command`,
`pt-<i>-name|goal|scope`, `-d` when drawn with its changes); the Rust turns
that into the daemon's target and range (`threads::model::text_field`).
Drafts are the daemon's (`POST /api/plans/:id/remarks`), painted with marks
(amber not sent, blue sent) and numbered; Edit and delete on a draft's card
until it is sent. The footer: Refuse (with its reason), Later, Approve and
start with an optional note to the lead beside it, and Ask for changes,
primary once a remark is written. Approve with remarks not sent says how
many will be dropped and asks to tick it. Once changes are asked the dialog
says "Changes asked, waiting for v<n+1>" and offers Refuse and Close only.
From v2, the version switch (`rv-version-<n>`, the last five, then
`rv-earlier`), the change line (`rv-changes-line`), each changed field drawn
with its runs (added tinted green, removed tinted red), grouped to read:
within a run of changed words separated only by whitespace, the removed
words first, then the added ones, with one space (a `gap` run, not part of
the new text) wherever a removed run would touch the added one or changed
text unchanged text (`threads::model::group_changes`, and its twin `grouped`
in the screen; `new_range` maps a selection on it to the new text), threads added
(`new in v<n>`) and removed (`pt-removed-<name>`), Hide changes
(`rv-changes-toggle`). An older version is read only.

**Thread cards fold** (T-57, the person's: "the plan cannot be read at a
glance"). A card starts collapsed to one line (`pt-<i>-head`): a chevron,
the name, its summary (`pt-<i>-summary`: the goal's first sentence, up to a
`.`, `!` or `?` followed by a space, a line break or the end, where a `.`
after a number alone or an abbreviation such as `e.g.` does not end it;
longer than 160 characters it is cut at the last space before that, with an
ellipsis, never inside a word; plain text, white space made single spaces),
the model and the effort as the card names them (`pt-<i>-facts`, `Default`
for none, the repository first when the workspace has several), the scope's
count (`pt-<i>-owns`, "Owns 3"), the count of its remarks drafted or sent
(`pt-<i>-remarks`, amber while one is not sent, blue once all are), the
change badges, Remark and Edit. Where the plan's column is under 640 pt (a
narrow window) the line is two: the name and summary, then the rest
wrapping under them, Remark and Edit last. A press on the header (Enter or Space with
the keyboard on it) unfolds it to the whole card: the goal in full, scope,
repository, model and effort, Remark, Edit, remove; again folds it. Expand
all and Collapse all (`plan-expand-all`, `plan-collapse-all`) stand beside
the threads' count. A card unfolds by itself on Edit, on one of its Remark
items (`plan_remark` on a thread unfolds it), and when its remark's target
is pressed in the remarks column (`rv-r-<id>-at`: unfolded and scrolled into
view); on a version with changes, a thread changed, added or removed starts
unfolded (`pt-removed-<name>` folds the same way), the unchanged ones
collapsed. The state is the person's, by plan, version and thread
(`threads_ui.review_open`, intent `plan_review_fold`): it lasts while the
app runs, across closing and opening the dialog, and is forgotten when the
plan is settled or its next version arrives; nothing of it reaches the
daemon.

`threads-new` normalizes the name instead of refusing it (ticket T-37). The
rule is `threads::model::clean_name` in Rust (the same as the web UI's
`normalizeName`, on the shared table `tests/js/name-cases.json`); the screen
calls nothing heavy: each change of the field returns the `thread_name`
intent, which keeps `{raw, typing, full}` in `data.threads_ui.draft`. Typing
shows `typing` (lower case, a trailing hyphen stands); a paste (the text grew by
more than one character) shows `full`; until the answer is back the screen
shows a light guess. A line *Will be created as `<full>`* appears when `full`
is not what the field shows, and the worktree and branch lines use it. Open
sends `thread_open` with `normalize = true`; without that flag (chips, scripts,
the plan dialog's draft check) the name stays strictly checked. The one error
left is the name taken by the other kind of session; a name that normalizes to
nothing only disables Open.

**Data** (each a route's answer; a per-sandbox read that failed is in
`data.app.errors[key][sandbox]`):

| Key | What |
|---|---|
| `sessions` | `GET /api/sessions`: every hook report (`sandbox`, `thread`, `state`: `working`, `idle`, `attention`, `exited`, ...) |
| `threads` | By sandbox, `GET /api/sandboxes/:name/threads`: `{ok, threads: [{name, open, repo, model, worktree: same\|own\|team}], open, max}` |
| `plans` | `GET /api/plans`: every plan (`id`, `sandbox`, `summary`, `threads` with `state` and `summary`, `state`, `variant`, `justification`, `proposed_tests` (`{command, timeout_minutes}`, drawn as Tests in the review), `approved_tests`, `closed`, `merge`: `{order, note, state, base, results, distillate, ci}`, `merge_status` (below), and, once the person reviewed its diff, `reviews`, `review_unanswered_line` and `merge_label` (below, "The diff review and Merge")) |
| `leads`, `models` | `GET /api/leads` (the sandboxes that really lead), `GET /api/models` (`{ok, default, models: [{id, label}]}`) |
| `lead_states` | `GET /api/lead-states`: `{ "<sandbox>": {state: waiting, activating or leading, since_ms, reason} }`, absent: off. Read again on `lead`, `lead-end`, `session` and at every connection. Before it is read (or from a daemon without the route), `leads` stands in |
| `board` | By sandbox, `GET /api/sandboxes/:name/board`: `{plan, claims, entries}` |
| `batches` | By sandbox, `GET /api/sandboxes/:name/batches`: `{batches: [...]}`, the open batches (building, testing, passed, stale, failed, merging), each the core's `Batch` with `status` (`{word, detail, can_merge, why_not, ci, batch}`), `plans` (`[{id, summary, threads}]`), `tests` (`{ran, reused}`) and `jobs`. Read again on every `plan` event (a batch's change is its members') |
| `threads_view` | Set by the core: by sandbox, `{sessions: [{thread, kind, running, state, word, tone, label, summary, repo, model}], open, max, leading, lead, pending, merge, merge_line, merges}`. `merge`: the plan whose merge the bar offers (proposed, merging, failed, or Merged to CI; never a batch's member); `merge_line`: the pane banner's line (below); `merges`: by plan id, the dialog's merge view (below); `batches`: by batch id, the batch card's view; `batch_line`: the panel's line on the latest open batch (below); `reviews`: by plan id, what the dialog draws of the person's diff review (below). `leading`: the lead state is `leading`; `lead`: `leading`, `waiting`, `activating`, `unled` (off with a plan pending or a thread at work) or `off` |
| `threads_ui` | Set by the core: `sandbox`, `tab`, `batch_error` (by batch id: the daemon's refusal of its Merge or Abandon), `new` (`{sandbox, kind, suggest}`), `drafts` (by plan id: `{threads, variant}`), `plan_error`, `merge_close`, `merge_note` (by plan id), `repos_for`, `worktrees_for`, `remote`; for the review, by plan id: `remark_new` (the remark whose words are being written), `mark_keys` (by remark id, the Markdown block it was made on), `review_version` (an older version shown), `review_error`, `review_open` (the cards folded or unfolded: `"<version>:<thread>"`, and `"<version>:*"` for Expand all or Collapse all, to true or false) |
| `plan_review` | Read on demand: `GET /api/plans/:id/review` (`{ok, review}`: versions, drafts, rounds with outcomes, the diff from the version before), for the plan the review shows; read again whenever that plan changes |
| `plan_diff` | Read on demand: `GET /api/plans/:id/diff?from=&to=`, for an older version shown |
| `thread_repos`, `worktrees` | Read on demand: `GET .../repos` (for `threads_ui.repos_for`), `GET .../worktrees` (for `worktrees_for`) |

**Merge status and CI merges.** A split plan with an approved test
command is merged through a CI branch (`sbxw/ci-<plan>`): `merge.state` is
then `ci_building`, `ci_testing`, `merged_ci` ("Merged to CI"), `ci_stale`
(main or a thread moved: the rebuild waits its turn), `ci_failed`, and
`merging`, `merged` ("Merged to main") after the click. The daemon adds
`merge_status` to every plan with a merge, `{word, detail, can_merge,
why_not, ci, no_ci_because}` (`crates/core/src/plans/ci.rs`,
`merge_status`), and `merge.ci` holds the run: `branch`, `base_branch`,
`base`, `tip`, `builds`, `rebuilt_because`, `stale_because`, `merged`
(`[{thread, tip, commit}]`), `skipped` (`[{thread, why}]`), `job`, `tests`
(`{outcome, reused, commit, attempts: [{outcome, duration_ms, tail}]}`),
`failure` (`{kind: conflict|tests|error, thread, files, text}`),
`click_refused`. Nothing on screen works the status out from the state:
the words are the daemon's.

`threads::model::merge_view` makes `threads_view[sb].merges[id]` of it:
`{state, word, detail, can_merge, why_not, ci, no_ci_because, tone, button}`,
and for a CI merge `facts` (`[{k, label, text, mono}]`: CI branch, built on
(base, short), tip (short), builds and why it was rebuilt, why it waits),
`threads` (merged at a commit, or skipped and why), `tests` and
`attempts` (`[{line, tail, tone}]`, a tail only for an attempt that did not
pass, or every attempt in `ci_failed`; its last 30 lines), `failure`
(`{kind, line, thread, files, text}`), `click_refused`, and in `merged_ci`
`ff` (Merge fast-forwards the base to the short tip of the CI branch). A
daemon that sends no `merge_status` gets no entry, and the dialog draws as
before. `model::merge_line` makes the banner's `{plan, state, word, detail,
can_merge, tone, button}` for the latest plan with a merge still to do (CI
states included); from an older daemon, the banner's earlier words.

The plan dialog draws `merge-status` (`merge-word`, `merge-detail`, and
`merge-why-not` while it cannot merge, `merge-no-ci` when the daemon says
why the merge has no CI branch). A CI merge then draws `ci-facts`
(`ci-branch`, `ci-base`, `ci-tip`, `ci-builds`, `ci-stale`), `ci-thread-<n>`,
`ci-failure` (`ci-conflict-thread`, `ci-file-<n>`), `ci-tests`,
`ci-attempt-<n>` and `ci-tail-<n>`, `ci-click-refused` and `merge-ff`, in
place of the per-thread rows; a merge without CI keeps the per-thread rows
(`mr-<thread>`) and outcome. Merge (`merge-all`, "Merge to main" for a CI
merge) is off while `can_merge` is false, its help `why_not`. Abandon merge
is offered in the states the daemon abandons (proposed, failed,
`ci_testing`, `merged_ci`, `ci_stale`, `ci_failed`). The Threads panel's
banner (`plan-merge-line`: `plan-merge-word`, `plan-merge-detail`) has
Merge (`plan-merge`) only when `can_merge`, else Details
(`plan-merge-details`), both opening the dialog. Every string of it is
drawn as text: the daemon's words, a branch name, a test's tail.

Notices: a CI start ("CI started for <sandbox>: sbxw builds the CI branch
and runs the plan's tests; Merge is offered when they pass"), news with no
follow-up, so drawn as information and not as something to do; a merge
reaching `merged_ci` (the invitation to merge) or `ci_failed` ("<word> for
<sandbox>: <detail>", the second as an error), each opening the dialog. A
proposal without CI keeps "The lead of <sandbox> proposes merging its
threads", opening the dialog.

While the merge cannot run (`can_merge` false, not merging), the dialog's
title is the daemon's word, "<word> for <sandbox>" ("Building the CI branch
for web-app"), not "Merge the threads of <sandbox>", and Merge is off with
its reason. Without `merge_status` (an older daemon), `plan_merge` refuses
every CI state with what the state alone says, never merges.

`fixtures/threads/route-ci-building.json` is not written by hand: it is
`GET /api/plans` as the daemon answers it for a CI plan being built,
written and checked by sbxw-daemon's
`the_desktops_route_ci_building_fixture_is_this_routes_answer`
(`SBXW_WRITE_PLANS_FIXTURE=1` rewrites it); the desktop's
`the_routes_answer_for_a_ci_plan_being_built_draws_its_status_and_no_merge`
draws the dialog from it.

**Batches** (Batch CI): the done threads of several approved split plans of
one sandbox merged into ONE CI branch (`sbxw/ci-b-<hex>`), tested once,
merged to main by ONE click, all or nothing. The lead proposes it; the
person only merges or abandons it. A member plan's merge carries
`merge.batch`, and its `merge_status` is the core's member status
(`can_merge` false, `why_not` naming the batch, `batch`, plus the daemon's
`batch_state` and `batch_plans`).

- A member is never a merge waiting for a click: `model::merge_plan` (the
  bar's Merge, the notices' counts) and `model::live_merge_plan` (the
  banner) skip it; its merge view has `batch` and is not `abandonable`; its
  dialog draws no `merge-all`, `merge-abandon` or `merge-close`; its row in
  the Threads panel (`plan-<id>`) says "In a batch: " and the daemon's
  `why_not`, which names the batch (`plan-batch-<id>`), with Status as its
  only button; `plan_merge` and `plan_merge_abandon` refuse it with the
  daemon's words. Its own news (CI started, Merged to CI, CI failed) is not
  said: the batch's is.
- `model::batch_view` makes `threads_view[sb].batches[id]` of a listed
  batch: what `merge_view` makes of a CI run (facts, tests, attempts with
  tails, failure, `click_refused`, `ff`), and the batch's own: `plans`
  (`[{n, id, summary, threads}]`), `threads` in merge order (`[{n, plan,
  name, text, tone, mark}]`), `counts` (the test runs), each attempt's
  `failing` tests (the last attempt's from `failed_tests`: `alone` in the
  core's words, "passed alone: possibly flaky", "failed alone: a real
  failure", "not run alone", and `who`, "attributed to <thread> (plan <p>)"
  or "not attributed: <why>"; an earlier attempt's by name), `note`,
  `abandonable` (testing, passed, stale, failed: as the daemon), `button`.
  Every string is clipped there (a test's name to 300 characters) and drawn
  as plain text.
- The plan dialog of any member draws the batch card (`batch-card`) where a
  CI merge is drawn (its header without the plan's summary: the card names
  each plan with its own). First the status, `batch-status` (`batch-word`,
  `batch-detail`, `batch-why-not`), then what the run came to:
  `batch-failure` (`batch-conflict-thread`, `batch-conflict-plan`,
  `batch-file-<n>`), `batch-tests`, `batch-counts`, `batch-attempt-<n>`,
  `batch-test-<n>-<m>` (`-name`, `-alone`, `-who`), `batch-tail-<n>`,
  `batch-click-refused`, `batch-ff`; then `batch-plan-<n>` (this plan
  marked), `batch-thread-<n>` (merge order), `batch-facts`
  (`batch-branch`, `batch-base`, `batch-tip`, `batch-builds`,
  `batch-stale`), `batch-note`, `batch-error`. Its footer: Close each thread once merged
  (`batch-close`, `merge_close_set` with the batch's id), Abandon batch
  (`batch-abandon`), Not now, and ONE Merge batch (`batch-merge`), off while
  `can_merge` is false with `why_not` as its help. A member whose batch is
  no longer listed (merged, abandoned) draws its own status (`merge-word`,
  `merge-batch`, `merge-why-not`) and Close.
- The Threads panel draws `batch-merge-line` (`batch-merge-word`,
  `batch-merge-detail`) with Merge batch… (`batch-merge-open`) when it can,
  else Details (`batch-merge-details`), both opening the first plan's
  dialog. The main session's `merge` extra says "Merge batch" for a batch
  Merged to CI (opening that dialog), when no plan of its own waits.
- Notices (`batches` read again): a new batch building is news ("Batch CI
  started for <sandbox>: plans <ids> in one CI branch, tested once; its one
  Merge is offered when the tests pass"); passed and failed are said once,
  "<word> for <sandbox>: <detail>", opening the first plan's dialog. After
  the Merge: "Merged to main: <base> fast-forwarded to the tested tip of
  <branch>, for plans <ids>", then the threads are read again and each
  member's dialog says what was closed (`merge_note`). A refusal is
  "Merge refused: <the daemon's words>" (or "Abandon batch refused: ..."),
  in a notice and in the card (`batch-error`), and the batches are read again.
- Where a click reaches the batch merge: only `batch-merge` in the plan
  dialog (the banner's Merge batch… and the bar's Merge batch open that
  dialog); it asks for the `batch_merge` intent, whose core dialog
  (Approval) is the only thing that posts `POST /api/batches/:id/merge`.
  No screen and no other intent calls it.

Fixtures: `fixtures/threads/batch-building`, `batch-testing`, `batch-passed`,
`batch-stale`, `batch-failed` (two attempts, three failing tests: a real
failure attributed, a possibly flaky one, one not run alone),
`batch-failed-conflict`, `batch-merged` (no batch listed, the members
Merged to main), each with the dialog of p-1 open, and `batch-member` (the
Threads panel on a batch being tested). The stand-in runs a batch as the
daemon (`standin.rs`: building, testing, passed or failed with
`standin_batch_fail`, the click refused once with `standin_batch_refuse`,
the Merge, Abandon), its status and its members' ported word for word.

Fixtures: `fixtures/threads/ci-building`, `ci-testing`, `ci-merged`,
`ci-refused` (a click refused), `ci-stale`, `ci-failed-conflict`,
`ci-failed-tests`, `ci-merged-main`, and `merge-no-ci` (a merge with no CI
branch and the daemon's reason). The stand-in runs a CI plan as the daemon
(`standin.rs`: proposal, build, tests, Merged to CI, the click; the key
`standin_ci_fail` makes a run fail by a conflict or by its tests).

**The diff review and Merge** (T-57 slice 2). The person may review a
plan's diff before Merge, in the Review overlay (the `review` feature). The
daemon says what came of it on each plan of `GET /api/plans`: `reviews`, one
per source (`ci`: the plan's CI branch; `thread:<name>`: a thread's branch),
`[{source, label, head, sent, answered, unanswered, outdated, round_line,
unanswered_line}]`, and plan-wide `review_unanswered_line` ("2 remarks sent,
not answered yet", null when none waits) and `merge_label` ("Merge anyway",
or null). Counts and the daemon's lines, never a remark's words; every
string is data, clipped by the model and drawn as text. The plans are read
again from that route on every `plan` event (the event itself carries none
of this), so the lines are current when the person clicks Merge.

- **The Merge confirmations** (`plan_merge`, `batch_merge`, the core's
  dialog). With remarks sent and not answered, the confirmation gains ONE
  line, last, the daemon's words, drawn as a warning (amber:
  `Confirm::warn_line`, the line's colour and nothing else), and its confirm
  button reads the daemon's label ("Merge anyway"). Every other line, the
  preview, the checks before it and the call are what they were; with no
  such remark the confirmation is exactly as before. A batch says its
  member plans' remarks together: one member with remarks, that member's
  line as sent; several, the count summed over them, in the same words.
  **Merge is never refused or off because of a remark**
  (`model::review_waiting`, `model::batch_review_waiting`).
- **The plan dialog** (`threads_view[sb].reviews[<plan>]`,
  `model::review_view`, for an approved plan not merged yet): `{main,
  threads, unanswered_line}`. `main` (`{source, round_line}`) is the merge's
  one Review the diff, drawn under the merge (`review-block`: the button
  `review-open`, with the daemon's line on the last round sent,
  `review-round`, "Round 1 sent: 2 of 5 remarks answered", or, before any
  round, `review-hint`, that it is optional): source `ci` when the plan's
  merge has a CI tip of its own (`merge.ci.tip`; never a batch's member,
  which has no CI branch of its own); for a shared plan, whose threads
  commit to one branch, one thread's source (the one reviewed already, else
  the first done thread). `threads` (by name, `{source: "thread:<name>",
  round_line}`) are the threads whose card ends with their own Review the
  diff (`ps-<thread>-review-open`, round line `ps-<thread>-round`): each
  done thread while the merge has no CI tip (before a merge is proposed, a
  merge without CI, a CI branch being built, a batch's member), and any
  thread a review exists of, so its remarks stay in reach once the CI
  branch is there. `unanswered_line` is drawn in amber above the buttons
  (`review-unanswered`); in a batch member's dialog it is the batch's
  (`threads_view[sb].batches[<id>].review_unanswered_line`, summed as the
  confirmation's). The dialog's Merge button keeps its word and stays on.
- Review the diff asks for the intent `review_open` (the `review` feature's)
  with `sandbox` (the sandbox's name), `plan` (the plan's id) and `source`
  (`ci` or `thread:<name>`, as the model gives it). The screen calls
  nothing else and reads no remark.

Fixtures: `fixtures/threads/ci-merged-remarks` (`ci-merged` with a round on
the CI branch, 2 remarks of 5 not answered, and an earlier, answered round
on a thread's branch) and `batch-passed-remarks` (`batch-passed` with
remarks waiting on a thread of each member plan).

**Extras.** Rows under a sandbox (`extra-row-<sandbox>-<main|thread>`)
once it has a second session; `extra-sandbox-<name>-threads` (opens the
panel; amber when a session waits); on each session's pane bar
(`pane-<n>-x-<id>`): `model`, `state`, `interrupt`, `remote`, `close`; on
the main session's: `lead`, `plan`, `merge`, `threads`; in the top bar
`extra-topbar-plan` while a plan waits. A sandbox whose row lists
`threads`, `lead` or `remote_control` in `unsupported` gets none of the
matching extras ("What an agent does not have is not drawn", above).

**The lead state.** The `lead` extra is carried by the main session's
name pill (shell/bar.rs `take_team`), one look per state
(`model::team_state`):

| State | Pill | A press |
|---|---|---|
| `leading` | purple, the leader mark ("Team on") | `lead_end` (the core's dialog) |
| `waiting` | blue outline, "waits for idle" after the name: the agent is busy, lead mode starts when it is idle | `lead_cancel` |
| `activating` | blue outline, "starting": `/lead` typed, the session has not confirmed | `lead_cancel` |
| `unled` | amber outline, "Plan without lead": a plan pending or a thread at work, no lead | `lead_start` (Resume lead: the daemon gives the open plans back to the session) |
| `off` | quiet outline ("Team") | `lead_start` |

The word shows under `pane-<n>-team-word`. "Team on" never comes from a
plan alone. A state that falls back to off with a `reason` says it once
as a notice ("Team mode for X did not start: ...").

**One lead.** A leading sandbox's state lists in `others` its main
sessions that are not the lead's process (`model::old_copies`: those with
no terminal). Each draws an amber `lead_copy` extra ("Old copy") on the
main session, whose press is `session_end_copy`; the first read that lists
one says it once as a notice ("Two Claude sessions run in X's main
checkout. ..."), whose click opens the same dialog. The terminal's session
is never offered. The Threads panel
draws the same states (`lead-end`, `lead-cancel`, `lead-resume`,
`lead-start`).

**Intents** (indexes from 1):

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `threads_show` | `sandbox`, `tab` (`sessions`, `worktrees`, `board`) | direct | Opens the panel on that sandbox and tab |
| `thread_new` | `sandbox`, `kind` (`thread`, `session`) | direct | Opens New thread and reads the repositories |
| `thread_open` | `sandbox`, `name`, `repo` (`=` then its path; `=` is the workspace), `model`, `checkout`, `pane` | direct | Opens that session (spare pane): a thread the person starts from New thread opens its pane, as they asked for it now; repo, model and checkout only for a new one. Refused: a bad name, one of the other kind, no place free under `max_agent_sessions` (said with the names) |
| `thread_bash` | `sandbox`, `thread` | direct | A shell in its worktree |
| `session_interrupt` | `sandbox`, `thread` | direct | Escape into that Claude session (`POST /api/input`) |
| `remote_control` | `sandbox`, `thread` | direct | Reads the login, then turns Remote Control on, or says why not |
| `remote_login` | `sandbox`, `thread` | approval | Stops injecting the setup token, types /login |
| `worktrees_load` | `sandbox` | direct | Reads `data.worktrees` |
| `lead_start`, `lead_end` | `sandbox` | direct | Asks for Team mode (also Resume lead); off after the core's dialog says what it leaves |
| `lead_cancel` | `sandbox` | direct | `POST /api/sandboxes/{sandbox}/lead/cancel`: a lead mode waiting or starting does not start |
| `plan_review` | `id` | direct | Opens the plan's dialog (and its draft): the review (`plan-review`, its review read first) while the plan waits for the person or for the lead's next version, `plans` otherwise |
| `plan_review_version` | `id`, `version` | direct | The version the review shows (an older one: its diff read) |
| `plan_review_fold` | `id`, `version`, `thread`, `open`, `reveal` | direct | Folds or unfolds a thread's card in that version's review (no `thread`: every card, Expand all and Collapse all); `reveal` scrolls the card into view. Kept in `threads_ui.review_open`, never sent |
| `plan_remark` | `id` (none: the review shown), `kind` (`comment`, `remove`, `replace`, `unclear`, `split`), `key`, `from`, `to`, `quote` (a passage) or `target` (an element), `text` | direct | Drafts a remark (`POST /api/plans/:id/remarks`); Comment and Replace with without words open the review's field first. Refused once changes are asked or the plan is settled |
| `plan_remark_save`, `plan_remark_cancel` | `id`, `text` | direct | Saves the remark being written with its words, or drops it |
| `plan_remark_edit`, `plan_remark_drop` | `id`, `remark`, `text` | direct | A draft's words changed, or the draft deleted (`POST .../remarks/:rid`, `.../remarks/:rid/drop`) |
| `plan_comment` | `id`, `text` | direct | The general comment saved (empty: deleted) |
| `plan_ask_changes` | `id`, `comment` | direct | Sends the drafts as a round (`POST .../ask_changes`), the comment as typed saved first; refused with nothing to send |
| `plans_reload` | none | direct | Reads plans and boards again |
| `plan_edit` | `id`, `index`, `field` (`name`, `goal`, `scope`, `repo`, `model`), `value` (none: empty, default repo, default model) | direct | Edits the draft |
| `plan_remove`, `plan_add`, `plan_reset` | `id` (`index`) | direct | Removes, adds, resets |
| `plan_variant` | `id`, `variant` (`split`, `shared`) | direct | The draft's variant |
| `plan_no_tests` | `id`, `on` | direct | Approve the plan without the test command the lead proposed (`clear_tests` in the approval) |
| `plan_refuse` | `id`, `note` | direct | Refuses; the lead reads the note |
| `merge_close_set` | `id` (a plan's or a batch's), `on` | direct | Close the threads once merged (default on) |
| `plan_approve` | `id`, `note`, `comment` | approval | The core reads the sessions, its dialog lists the draft, the changes and the sessions it starts; `note` (the person's note to the lead, 2000 characters at most, refused over it) goes with the approval and the dialog says it; remarks not sent (the drafts, and `comment` when typed and not saved) are said as dropped and must be ticked; refused while changes are asked; over the ceiling it says how many are open, which, how many are free, how to free one. Approved (here or elsewhere), its threads open no pane on their own and the focus stays: the daemon starts them, the sidebar (under the leader), the Board and the Threads view list them at once, and a click on a row opens its pane (unlike the web UI's `openPlanPanes`) |
| `plan_merge` | `id` | approval | The core's dialog: order, note, base, distillate, whether threads close; refused while a shared plan's files are claimed, and while `merge_status.can_merge` is false, with its `why_not`. In `merged_ci` it says the click is a fast-forward to the tested tip of the CI branch; it posts the same route and body |
| `plan_merge_abandon` | `id` | approval | The core's dialog, then the merge is withdrawn: nothing merged, closed or deleted. Refused while merging, while a CI branch is being built, once merged or abandoned, and for a batch's member |
| `batch_merge` | `id` (a batch's) | approval | Refused with the daemon's `why_not` while its `can_merge` is false. The core's dialog: a fast-forward of the base to the batch's tested tip for every plan at once, all or nothing; the threads in merge order with their plans; the plans; the lead's note; whether the threads close (`merge_close_set` with the batch's id). Merge batch posts `POST /api/batches/:id/merge {close_threads}`; a refusal is shown in the daemon's words |
| `batch_abandon` | `id` (a batch's) | approval | The core's dialog, then `POST /api/batches/:id/abandon`: nothing merged, closed or deleted; the daemon refuses it while the batch builds or merges, said as it comes |
| `thread_close` | `sandbox`, `thread` | approval | Reads what closing loses; the dialog needs uncommitted files discarded explicitly; its panes go once closed |
| `session_end_copy` | `sandbox`, `proc` | approval | The core's dialog names the old copy (its name, since when, no terminal) and says its turn under way is lost; End session posts `POST /api/sandboxes/{sandbox}/sessions/end`: TERM, a 5 s wait, never a forced kill, and the answer says whether it ended |

### relay

What agents ask the person through the relay (`assets/js/relay.js`,
`docs/relay.md`), the multiple-choice questions agents wait on
(`AskUserQuestion`), and following a sandbox other than Jarvis from the
Jarvis panel (the non-Jarvis parts of `concierge.js`). Files:
`src/feat/relay/` (`mod.rs` rules, `round.rs` rounds, `shots.rs` pictures,
`follow.rs` following, `standin.rs`, `tests.rs`), `screens/relay.luau`,
`fixtures/relay/`, `scripts/demo-relay.sh`.

**Screen.** `relay` (panel "Requests"): the requests waiting, the one shown
(a question, a screenshot request, a round of questions, a virtual Mac
request, each in its state), those out with another sandbox, and agents
waiting on a choice. It opens by itself when a request arrives. A
request the daemon reminded the person of (it waited 10 minutes for them,
`reminded_ms`) shows "10+ min" in the list (`relay-req-<id>`) and "Waiting for
you for over 10 minutes" on its card (`relay-waited-<id>`). Its one title
is the panel's header (the shell's icon and "Requests"); the screen draws
none of its own. When something waits for the person, a small amber line
at the top (`relay-waiting`) gives the count ("2 wait for you").

**Notices and the Mac's notification** (D17 of the reliability audit). A
request that starts to wait for the person (pending, or answered for review)
is a notice offering `relay_open {id}`; several at once are one notice on the
oldest. Such a notice does not go after 4 seconds: it stays while that
request waits (`relay::notice_due`, `App::notice_sticky`), until the person
opens it or closes it. A newer notice puts it aside (`held_notice`) and it
comes back when that one goes, if the request still waits. The daemon's
reminder is a notice once more ("web-app has waited 10 minutes for you: a
question"). Requests are announced once, by id AND creation time: an id a
restarted daemon gives again is a new request, announced, and nothing typed
for the old one carries over. The system notification on the Mac is the
island's (`macos/SbxwIsland`, `RelayNotifier.swift`), not this app's: no new
crate. The phone's push is the daemon's (`svc/remote_push.rs`).

**Data.** `data.relay` (`GET /api/relay`, read again on each `relay` event:
`{requests}`, each `{id, from, from_thread?, kind: question|screenshot|ask|mac,
question, to?, answer?, shot_count, state: pending|routed|answered|approved|denied,
note?, created_ms, reminded_ms?, ticket?}`, `ticket` on a round about a ticket:
`{num, key, url, offered, why_not, draft, head, published}`); `data.sessions` (threads' key) for `AskUserQuestion`;
`data.relay_ui`, set by the core: `current`, `closed`, `rounds` (by id:
`{intro, questions: [{id, title, body, rec}]}`), `forms` (by id: answers),
`own`, `review`, `caption` (by id: what was typed), `shots` (by id: `{n,
source, w, h, kb, label, image}`, `image` a key for `image{}`; never the
bytes), `max_shots`, `picks` and `sending` (by session key
`sandbox::thread`), `local` (rounds found in a followed session, shown as
requests with `local = true`), `follow` (`{target, follow, choosing}`),
`voice` (`{id, index}`: the round answered by voice), `waited` (ids of the
requests waiting whose reminder came), `issue` (by id, a round about a
ticket: `{num, key, offered, why_not, head, editing, text}`).

**Ask on the issue.** A round the lead asked about a ticket (`ticket` from
the daemon) shows one line under who asks (`relay-issue-<id>`): "About
ticket T-n, issue owner/repo#12" and **Ask on the issue**
(`relay-issue-open-<id>`) when the daemon offers it, else the daemon's
reason (no tracker issue, ticket sync off, the source's checkbox off) and no
button. Ask on the issue replaces the answer fields with the text to
publish (`relay-issue-edit-<id>`): its fixed first line apart
(`relay-issue-head-<id>`, not in the field), the field
(`relay-issue-text-<id>`) starting from the daemon's `draft` (the questions,
never the recommendations), "Back to answering" (`relay-issue-back-<id>`)
and "Publish on the issue…" (`relay-publish-<id>`). Publishing masks the
text first, then ONE Confirm shows the comment as it will be posted (first
line included), where, and that the ticket goes back to Backlog and the lead
is told; Confirm posts `/api/relay/:id/publish`. A published round reads
"Published on issue …" once settled. Fixture:
`fixtures/kanban/clarify.json`, written by the daemon (see Kanban).

**Pictures.** Dropped on the panel, pasted (⌘V on macOS while the panel is
shown and no terminal has the keyboard), or read with "Paste from
clipboard" (`Action::ReadClipboard`). Decoded by `crate::picture` (limits
before decoding), scaled to 1600 px, PNG else JPEG; six at most, 6 MB each,
16 MB together, as the daemon checks. No intent takes a path.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `relay_open` | `id` | direct | Opens the panel on that request |
| `relay_later` | `id` | direct | Puts it aside (it stays in the list), or closes a settled one |
| `relay_route` | `id`, `to` | approval | The dialog shows the question and the target; sends it to that running sandbox (a round: for a draft). Never a screenshot, a Mac request, the asker, or a stopped sandbox |
| `relay_deny` | `id` | direct | Refuses; a round from a followed session is set aside |
| `relay_set` | `id`, `field` (`own`, `review`, `caption`, `answer`, `issue`), `value`, `index` | direct | What the person typed; give it on every edit (`issue`: only once Ask on the issue is open) |
| `relay_issue` | `id`, `on` | direct | Opens the text to publish on the round's ticket's issue (only when the daemon offers it), or goes back to answering |
| `relay_publish` | `id` | approval | Masks the text (`/api/voice/anonymise`, nothing sent if it fails), then the dialog shows the comment with its fixed first line, the issue, and what follows; `POST /api/relay/:id/publish` |
| `relay_use_rec`, `relay_clear` | `id`, `index` / `id` | direct | A recommendation into an answer; a round's answers emptied |
| `relay_send` | `id` | approval | The dialog shows exactly what leaves (the text; the pictures' count, sizes and weight) and to whom; a round is masked first (`/api/voice/anonymise`, nothing sent if it fails). A round from a followed session is typed into it (`/api/chat/push`) |
| `relay_shot_paste`, `relay_shot_choose` | `id` | direct | Reads the clipboard's picture; the file dialog (not in this build: a notice says to drop or paste) |
| `relay_shot_remove` | `id`, `index` | direct | Removes a picture (none: all) |
| `relay_voice` | `id`, `on`, `index` | direct | Answers a round by voice: each question read, the next words spoken fill it (repeat, skip, back) |
| `relay_heard` | `text` | direct | The transcript for that round (the core sends it) |
| `relay_read` | `id` | direct | Reads a round aloud |
| `agent_pick` | `sandbox`, `thread`, `step`, `option` | direct | Picks an option of an `AskUserQuestion`; once every step has one, `POST /api/answer` |
| `follow_target` | `sandbox` | direct | Where the Jarvis panel's words go (none: Jarvis); kept across runs |
| `follow_toggle` | `on` | direct | Follow: every turn of the target's agents shown and read (off: rounds and `/grill-me` only) |
| `follow_send` | `text` | approval | Words for the target: masked, then a draft in the dialog; sent on Confirm only |
| `follow_choose` | `text` | approval | Words naming an option of the target's question: the dialog says which |

**Jarvis panel.** With a sandbox running, the panel's title is a picker
(`jarvis-target`): Jarvis, or a running sandbox. With a sandbox picked, a
Follow box (`jarvis-follow`) shows; typed or spoken words become
`follow_send` (or `follow_choose`) and never answer a Jarvis proposal; the
target's turns show in the log as `who = "agent"` with `from`.

**Extras.** `extra-topbar-relay` ("Requests" with the count waiting on the
person, or "Relay" while only a sandbox is answering),
`extra-sandbox-<asker>-relay` (`?` and a count), and on the asker's pane
bars, "asks you".

### files

A sandbox's Project panel and its code map (the web UI's `files.js`,
`upload.js`, `codemap.js`; `docs/web-ui.md`, "The Project panel"). Files:
`src/feat/files/` (`mod.rs` rules, `view.rs` rows and previews, `codemap.rs`
the map's parser, `standin.rs`, `tests.rs`), `screens/files.luau`,
`screens/codemap.luau`, `fixtures/files/`, `scripts/demo-files.sh`. Report:
`.sbxw-artifacts/desktop/FILES.md` in the main checkout.

**The explorer** (thread desktop-views, `VIEWS.md`): `files` is an
**overlay** over the pane area (`Slot::Overlay`, title "Files"), opened by
the rail's Files (`files_show`: the sandbox used last, else the focused
pane's, else the selected one), a pane bar's Project (`files_open
{sandbox}`, and for a thread's pane `{sandbox, worktree}`: at that
worktree, its path from the daemon's listing) or the Worktrees view.

Its layout (views2, `VIEWS2.md`): **across the top** where the list is, as
pressable segments (`files-crumb-<i>`, the agent's home shown as `~`, a
long path folding in the middle into `files-crumbs-more`, never cut at its
end), back `files-back`, up `files-up`, copy the folder `files-copy-folder`,
pin it `files-star`, **Go to…** `files-goto` (the typed path `files-path`),
then **Upload** `files-upload` and the "…" menu `files-actions`
(read again, the code map), read again `files-refresh`. **In the title**:
the scope picker `files-sandbox` (its second level the worktree the list is
in). **Left**: the **Locations** (`files_ui.locations`, `view::locations`:
"This sandbox": Home (the agent's home, `/home/agent`), Workspace (the
project, this computer's folder mounted at the same path; Code map
`files-codemap` beside it), Temporary files (`/tmp`), File system root,
the mounts, Kit logs; "Shared with sbxw": Artifacts, Recent; "Worktrees":
`files-worktree-<thread>`; "Pinned"; keys `files-loc-<id>`, the current one
`files_ui.location` marked; under 760 pt a menu `files-locations`). **At
the foot of the Locations** (from 900 pt; they scroll above it), the
upload block `files-drop`: "Upload" with its plus, "Drop files here or on
a terminal" (wrapping), Choose… `files-upload-pick` and Paste
`files-upload-paste` as small buttons, then the files waiting, stacked
(`files-staged-<n>`: the name and its close, the size and where it goes,
the progress, Upload). It is always there; the header's Upload marks it
(an accent border). While files are dragged over the explorer
(`data.app.overlay.drop_over`) it is blue, as the explorer is. Under 900 pt
(no left column) Upload opens it at the top of the list's column (narrow:
inside the scrolled tree), as it does while files wait or are dragged.
**The toast** `files-toast`: after a download, a folder download or a
reveal, "Saved <name>" (the check, the name cut, Show in folder
`files-show-saved`) floats at the bottom centre of the explorer (12 pt
above its foot, 420 pt wide at most, pinned at its own width so it takes
no click outside it), with the surface fill, a 1 pt `border`, radius `md`
and the FLOAT shadow (`lift = "float"`). It goes after
`view::TOAST_SECS` (6 s: the feature posts `files_toast_expire` from a
timer thread, as a socket thread posts, the core having no feature timer)
unless the pointer rests on it (hover zone `files-toast`): then when it
leaves. A download that failed shows its words in red with a close
`files-toast-close` and stays until closed. Then
the list: the filter `files-filter` with **Hidden** `files-hidden` and the
sort `files-sort` (`files_sort`), and the rows as a tree (`files-rows`, one
keyboard list): a folder opens in place (`files_expand`, read from the
sandbox, its count once read; `files-into-<id>` lists it), Up and Down
move, Right opens, Left folds, Enter presses, typing filters
(`files_key` when nothing of the explorer has the keyboard, the rows'
`on_left`/`on_right` when a row has it). Empty and failed lists say what to
do. Right the reader: Markdown at about 70
characters in the prose face, paragraphs reflowed, its outline beside it
(`files-outline-<i>`, `files_outline`: that section, Whole file),
relative links and `[[wiki links]]` rewritten to
`https://files.sbxw.invalid/<path>` and followed inside (`files_link`:
its folder listed, the file selected), other links through `open_link`;
text and code with line numbers. Under 760 pt wide (`data.app.overlay.w`)
one pane at a time (`files-to-tree`). `src/feat/files/explorer.rs`.

**Screens (before the explorer, kept as written).** `files` (panel "Project", 460 pt): tabs Artifacts
(`.sbxw-artifacts`, newest first, each folder one folded row with its file
count until pressed), Files (a folder of the sandbox, the
places, Hidden files, the typed path) and Recent (written lately anywhere,
by age, Show in folder); an upload card; a filter; a preview under the list
(text, Markdown through `markdown`, a picture through `image`, HTML as its
source) with Download, Show in folder, Open, Save as, Copy path, Delete.

**A whole folder.** A folder row's ⌄ button (on hover), or the one beside the
path for the folder listed, shows that folder in the reader: "Folder", its
file count and size (`GET .../fs/folder/size`, counted in the sandbox without
reading the files), and **Download folder**, Show in folder, Save as….
Download folder saves `<name>.tar.gz` into Downloads through the core, as a
file download (the core's clean name, never over a file), with "Packing…"
until the answer, the daemon's refusal as text, then Show in folder. **The
cap here is 128 MB** (`view::FOLDER_MAX`, the core's own download limit,
under the daemon's 256 MB): a folder whose files hold more says so ("152.0 MB:
over the 128.0 MB a folder download allows here") and its buttons are off.
There is no byte-by-byte progress: the daemon packs the folder whole before
it answers (see `docs/web-ui.md`, "Downloading a folder").
`codemap` (panel "Code map", 520 pt): the map or a lens, a file or one of
its sections drawn through `markdown` (a `[[wiki link]]` is a link to
`https://sbxw-codemap.invalid/<file>#<section>`, followed in the panel; a
broken one is marked; a source reference is code, copied from the side
list), Referenced by, Outline, Code referenced, search, Generate, Write a
lens, Diagram.

**Long lists.** A list draws its first 200 rows (`PAGE` in `mod.rs`), and
200 more on each **Show N more**, under a count line ("1,240 files, showing
200. Filter by name to find one."); the filter runs over every entry before
the page is cut, and the selected row is always drawn (after the page when it is further down). The core refuses a
render past 5000 elements (`luau.rs`, a safety cap on what a screen may
build per frame), so a screen that lists the daemon's data must bound it:
this panel at about 1,700 elements for a full page.

**Extras.** On every pane bar of a sandbox, `pane-<n>-x-project` ("Project",
opens the panel); on a sandbox's row, `extra-sandbox-<name>-codemap` ("map…",
amber) while its map or a lens is being written.

**Keys** (scripts press them): rows `files-row-<id>` (`id`: an artifact's
path under `.sbxw-artifacts`, else the file's absolute path), Recent's
`files-show-<id>`, Locations `files-loc-<id>` (the tabs `files-tab-<tab>` before views2), actions `files-download`,
`files-reveal`, `files-open-with`, `files-save-as`, `files-copy-path`,
`files-delete`, a folder's `files-folder-<path>` (on its row), `files-download-listed` (beside the path), and in the reader
`files-download-folder`, `files-reveal-folder`, `files-save-as-folder`, the preview's body `files-preview-<state>` (`loading`, `text` (HTML too), `markdown`, `image`, `note`, `error`, `folder`), uploads `files-drop` (the drop target), `files-upload-send-<n>`
and `files-unstage-<n>` (by position), `files-more` (Show N more), a folder row
`files-row-<folder path>`; the map's `codemap-docs` (picker,
items by file key), `codemap-outline-<section id>`, `codemap-hit-<file key>`,
`codemap-diagram`.

**Data** (each a route's whole answer, read for the sandbox the panel shows;
a failed read is in `data.app.errors[key]`, a string):

| Key | What |
|---|---|
| `artifacts` | `GET /api/sandboxes/:name/artifacts`: `{dir, entries: [{path, name, size, modified}], codemap, lenses, run}` |
| `files_dir` | `GET /api/sandboxes/:name/fs?path=`: `{path, parent, entries: [{name, kind, link, size, modified}], offline, workspace, artifacts, home, mounts, worktrees}` |
| `files_recent` | `GET /api/sandboxes/:name/fs/recent`: `{files: [{path, size, modified}], days, workspace, home, roots}` |
| `codemap` | `GET /api/codemap`, read again on each `codemap` event: every run `{sandbox, kind: map\|lens, phase: writing\|done\|failed, note}` |
| `files_ui` | Set by the core: `sandbox`, `tab`, `rows` (`id`, `name`, `kind` (`folder` for a folded artifact folder, with `count` and `open`), `icon`, `dir`, `depth`, `size`, `when`, `fresh`, `group`, `can_delete`, `selected`), `count` (`total`, `shown`, `more`, `label`), `places`, `path`, `can_up`, `can_back`, `offline`, `selected`, `preview` (`state`: `loading`, `text`, `markdown`, `html`, `image` with `key`, `note`, `error`, `folder` with `counting`, `files`, `bytes`, `line`, `over`, `error`), `selected.packing` (a folder download under way), `staged` (`index`, `name`, `size`, `to`, `problem`, `state`, `progress`), `saved`, `toast` (`seq`, `name`, `path`, `error`, `expired`), `run`, `has_map`, `errors`, `loading` |
| `codemap_ui` | Set by the core: `sandbox`, `maps`, `root`, `loading`, `error`, `map` (`docs`, `count`, `broken`, `doc`: `{key, title, path, section, markdown, outline, backlinks, code}`), `diagram`, `run`, `writing`, `running`, `lens`, `lens_left` |

**Rules.** File content is read raw (`Call::raw`): text and Markdown are
drawn by the core's elements, pictures decoded by `crate::picture` (24 MB
before decoding, scaled to 1600 px), HTML never drawn. Nothing a sandbox
names is written on this computer by the feature: downloads, opens, reveals
and uploads are the core's (`src/files.rs`, names and verdicts by
`src/safe.rs`). No intent takes a local path: files come from a drop on the
panel or a pane, a paste, or the file dialog.

**Dropped files.** A drop on a terminal pane asks once for the whole drop.
Once the person ticked "Do not ask again for files I drop" (kept in the
app's state file, `uploads.skip_drop_dialog`; Setup, Secrets, "Dropped
files" turns it off), a plain drop uploads at once and a notice says
"Uploading brief.md to web-app…", then "Uploaded …". The dialog still asks,
saying why, for a name that looks like a secret (`.env*`, `*.pem`, `*.key`,
`id_rsa*`, `id_ed25519*`, `*.p12`, `*.pfx`, `credentials*`, `.npmrc`,
`.netrc`, `*.kdbx`), a file in a `.ssh`, `.aws` or `.gnupg` folder, more
than 10 files, more than 25 MB in all, or a file that cannot be checked
(`src/feat/files/drops.rs`, one list read by the feature and the core).
The refusals stay: empty, over 128 MB, a folder, a stopped sandbox. A drop
on the panel, Choose… and Paste are unchanged: each file waits on the
panel and its Upload button opens its own dialog.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `files_open` | `sandbox`, `tab` (`artifacts`, `files`, `recent`) | direct | Opens the panel on that sandbox (the last tab, else Artifacts) and reads its lists |
| `files_open_path` | `sandbox` / `path` / `thread?` | direct | A path read from a terminal pane (⌘ or Ctrl + click): that sandbox's Files. A file: its folder listed (the breadcrumb ends on it), the file's row selected and brought into view; in a dot folder too, and a dotfile's own row is drawn while it is selected, Hidden left as it is. Only that folder is asked for, and a listing of another folder that comes back late is answered by asking the folder again (once). A folder (trailing `/`): listed, no row selected (not even its README). An anchored path with no extension: its folder's listing decides (a folder is listed, a file selected). Re-checks the terminal-link rule (`filelink.rs`, 300 characters); relative paths resolve in the thread's worktree, else the workspace; a path not there says so. Only opens the explorer. |
| `files_tab`, `files_place`, `files_browse`, `files_up`, `files_back` | `tab` / `id` / `path` (`~` is home) / none | direct | Tabs, places, folders |
| `files_filter`, `files_hidden` | `text` / `on` | direct | The filter, dotfiles |
| `files_more` | | direct | 200 more rows of a long list |
| `files_fold` | `id` (a folder row's) | direct | Opens or folds an artifact folder |
| `files_select` | `id` (a row's) | direct | A folder is listed, a file previewed; a row not listed is refused |
| `files_show_in_folder` | `id` | direct | Recent: lists its folder, on it |
| `files_copy_path` | none | direct | The path as the agent sees it, through `copy_text` |
| `files_folder` | `id?` (a folder row's; none: the folder listed) | direct | Shows the folder in the reader, with its file count and size as the daemon counts them, to download it whole |
| `files_download`, `files_reveal` | none | direct | Into Downloads (never over a file); and shown in its folder. A folder in the reader goes whole, as `<name>.tar.gz` |
| `files_show_saved` | none | direct | Shows the last file saved in its folder |
| `files_toast_close` | none | direct | Closes the toast |
| `files_toast_expire` | `seq` | direct | The saved toast's time is up (sent by the feature's own timer); a failure, or another toast's number, is left as it is |
| `files_save_as` | none | approval | The save dialog, after the core's dialog names the file (or the folder, its count and size) and its size |
| `files_open_with` | none | approval | The core downloads it and judges it (its name and first bytes); its dialog says what it is; a program, script, installer or shortcut is never opened; a file it warns about needs the box ticked |
| `files_delete` | none | approval | The dialog shows the path and size (a folder: everything in it); only under the workspace, a read-write mount, home or /tmp, never those folders, `.sbxw-artifacts` or `.git` |
| `files_star` | `path` | direct | Pins a folder among the places (kept across runs) |
| `files_refresh` | none | direct | Reads the lists again |
| `files_upload_pick`, `files_upload_paste` | none | direct | The file dialog; the clipboard's picture |
| `files_upload_remove` | `index` (none: all) | direct | Drops a waiting file |
| `files_upload_send` | `index` | approval | Waiting file `index`: the dialog shows its local path, size, the sandbox and session; the core streams it (128 MB at most), then the daemon's path is typed into that prompt, not submitted |
| `files_upload_dropped` | none | approval | The files dropped together on a terminal pane: ONE dialog lists them (local paths, sizes, total, the sandbox and session) and says what happens; until the person chose otherwise it carries the box "Do not ask again for files I drop" (core-drawn, unticked; only it sets that choice). The core then uploads them one after the other (`core:uploads`); a failure stops the rest and the notice says what was sent and what was not; the paths the daemon made are typed together, not submitted |
| `files_upload_ask_again` | none | direct | Setup's "Ask before uploading dropped files": the dialog comes back for every drop. The only direction an intent can take |
| `codemap_open` | `sandbox`, `map` (a lens's folder) | direct | Opens the panel and reads the map's files |
| `codemap_doc` | `doc`, `anchor` (a section id) | direct | A file, or one section |
| `codemap_link` | `url` | direct | A link pressed in a map file: a wiki link followed in the panel, any other in the browser |
| `codemap_filter` | `text` | direct | Searches the map's files |
| `codemap_generate` | `sandbox` | direct | `/codemap` in a background session (the daemon refuses a stopped sandbox, no codemap kit, one already running) |
| `codemap_lens_set`, `codemap_lens` | `text` / `sandbox` | direct | The reader (400 characters at most); `/codemap-lens` in the background |
| `codemap_diagram` | none | approval | The map's Archify diagram is HTML the app does not draw: saved into Downloads, judged by the core, opened in the browser after its dialog |

#### Terminal links (file and folder paths in a pane)

Holding ⌘ (macOS) or Ctrl over a terminal pane, a file or folder path in its
text is underlined, the cursor is the pointer, and a tooltip names the path;
⌘ or Ctrl + click opens the Files screen on it in that pane's sandbox
(`files_open_path`). Rule: `src/terminal/filelink.rs`, the web's
`chatFilePath`: ASCII path characters, a slash or a leading `./` `~/` `/`, no
`..`, no scheme, 300 characters, and one of: a file name with an extension from
the web's list (an optional `:line`, ignored); a folder ending in `/`
(`src/app/`, `~/projects/`); an anchored path (`/`, `~/`, `./`) two segments
deep with no extension (`/tmp/x/y`, `~/dev/sbxw/Makefile`), a folder or a file
as the daemon's listing says. `and/or`, `TCP/IP` and URLs never link; trailing
punctuation is not part of a path. Both clients are tested on one table,
`tests/js/file-link-cases.json`, and a test reads the web's allow-list and cap
from `assets/js/chat-core.js`, so the two cannot drift silently. Detection runs only
for the row under the pointer (and the rows a soft wrap joins, 3 each way) and
only while the modifier is held. An OSC 8 link keeps priority; its text is
never a file link. With mouse reports on, ⌘ + click goes to the program as
before; ⌘ + Shift + click opens the path. Relative paths resolve in the
thread's worktree (a thread pane) or the workspace: the shell's real current
folder is unknown. The one standing rule that changed: a path read from
terminal text may reach the Files screen, only after that gesture, only as a
request to open the Files screen; nothing is executed, typed, downloaded or
opened outside the app. Demo: `scripts/demo-ttylinks.sh`.

### browser

The sandbox's own Chromium, watched and driven from a docked panel (the web
UI's `browser.js`; `docs/chat.md`, "The browser side panel"). Files:
`src/feat/browser/` (`mod.rs` the session and rules, `proto.rs` the
`/ws/browser` line protocol, `standin.rs`, `tests.rs`), `screens/browser.luau`,
`screens/browser-settle.luau`, `fixtures/browser/`, `fixtures/browser-settle/`,
`scripts/demo-browser.sh`. Report: `.sbxw-artifacts/desktop/BROWSER-MAC.md`
in the main checkout.

**Screens.** `browser` (panel "Browser", 720 pt): the sandbox's name, Hide,
Close browser; back, forward, reload, the address bar (input
`browser-url`), the device select (`browser-viewport`); the hosts the
sandbox's network policy refused (`browser-allow-<host>`,
`browser-ignore-<host>`; an organisation or deny-rule host says why it cannot
be allowed); how many hosts were allowed from here; the error; the picture,
`surface{ id = "browser" }`, last; a line with the keyboard hint and the
measured frames per second and input-to-picture latency. When the browser
could not start (an error before its first picture) or has ended: no
picture and no hint, the controls off, the error kept, and the next steps
`browser-kits` (the Kits panel on this sandbox's sbxw.toml, `kits_show`) and `browser-recreate`
(the sandbox's actions, where Recreate goes through the core's dialog).
`browser-settle`
(dialog, 440 pt): on close, the hosts allowed from the panel, Keep them
(first) or Remove them.

**Extras.** On every pane bar of a running sandbox, `pane-<n>-x-browser`
("Browser"): blue while its agent uses its browser (`browser_active`), a
press opens the panel on it, or hides it when it shows that sandbox.

**Data.** `browser_active`: `GET /api/browser/active` (`{ok, sandboxes}`),
read again on the `browser` event. `browser_ui`, set by the feature:
`sandbox`, `status` (`idle`, `starting`, `live`, `closing`, `ended`), `url`,
`title`, `viewport`, `viewports` (`{id, label, disabled}`), `blocked`
(`{host, kind, fixed}`), `allowed`, `error`, `focused`, `release_key`,
`frame` (`{w, h}`), `stats` (`frames`, `refused`, `fps`, `latency_ms`).
`browser_settle`: `{sandbox, hosts}` while the close question is open.

**Intents.** `browser_open {sandbox}`, `browser_hide`, `browser_close`,
`browser_nav {url}`, `browser_back`, `browser_forward`, `browser_reload`,
`browser_viewport {value}`, `browser_ignore {host}`, `browser_settle
{keep}`, `browser_page` (the keyboard to the picture): direct.
`browser_allow {host}`: **Approval**, the core's dialog, only for a host the
bridge reported and that is not an organisation or deny-rule host; it posts
to `POST /api/sandboxes/:name/browser/allow` (the rule for that sandbox only,
remembered as the panel's so closing can remove it).

**Rules.** Frames go from the socket's thread to the core's surface
(`surface::set_encoded`, JPEG only, base64 checked strictly): Luau never sees
a pixel or an input event, and is not re-rendered per frame (the chrome's
state is set on a change, and at most once a second for the numbers).
Everything else the sandbox sends is cleaned, bounded one-line text. An
address typed in the bar is sent to the sandbox's browser (`nav`) and never
opened on the person's machine; nothing from the sandbox reaches the
clipboard or `open_link`. A paste is the person's own ⌘V / Ctrl+V on the
picture, text only. Hiding the panel leaves the browser running; no
automatic reconnect (a new socket runs a new bridge in the sandbox).

### folders

A sandbox's host folders, in a dialog (the web UI's `folders.js`;
`docs/web-ui.md`, "Folders of a sandbox"). Files: `src/feat/folders.rs`,
`screens/folders.luau`, `fixtures/folders/`. Opened, for a sandbox with a
workspace, from three places, all by `folders_show {sandbox}`:

- the Manage dialog (`sandbox-actions`, **Folders…**, `sa-folders`);
- the sandbox's "..." menu in the sidebar: **Folders**, with the folder
  icon, in the group of Network and Threads and plans (item `folders` of
  `extra-sandbox-<name>`);
- the bar of a pane showing the sandbox (its agent, a thread or its shell):
  the **Folders** chip (`pane-<n>-x-folders`) in the tools group, inline
  when the bar has room, else a row of the bar's overflow menu.

The last two are the `folders` extras (`Place::Sandbox` and `Place::Pane`)
that `src/feat/shell_extras.rs` emits beside Manage's, on the same condition
as Manage's button. Opening the dialog is a plain navigation; adding and
removing stay the person's press inside it.

**Screen.** `folders` (dialog, 600 pt): the list, one row per folder, its
host path, `at <target>` when it is mounted elsewhere inside, its origin
(`workspace`, `at creation`, `added`) and its mode (RW or RO, with the create
dialog's words), and **Remove** (`folders-rm-<n>`) on an added one; the note
that folders mounted outside sbxw are not listed; **Add a folder**: why none
can be added now (`cannot_add`), the host path (input `folders-path`;
**Choose…**, `folders-pick`, for a sandbox on this machine), the path inside
(input `folders-target`, optional), the RW / RO switch (`folders-mode-a`,
`folders-mode-b`), read-only by default, its words under it (RW in amber:
*The agent may change it*), the error, **Close** and **Add folder**
(`folders-add`).

**Data.** `folders`, set by the feature: `{sandbox, loading, busy, folders,
running, local, cannot_add, error, picked: {seq, path}, done}`, the daemon's
`GET /api/sandboxes/:name/folders` answer plus the dialog's state (`picked`:
the folder the system's picker gave; `done` counts the folders added, so the
screen empties its fields). An answer for another sandbox than the one shown
is dropped.

**Intents.** `folders_show {sandbox}` and `folders_pick {sandbox}`: direct.
`folders_add {sandbox, path, target?, readonly?}` and `folders_remove
{sandbox, path, target?}`: **Press**, run only from the person's own press on
the `folders` screen (the core refuses them from a feature's chain, a notice,
the palette, a shortcut, another screen or Jarvis), with no dialog after it:
the press is the decision, as in the web UI. They post to `POST
.../folders/add` (`sbx mount`) and `POST .../folders/rm` (`sbx umount`); the
daemon's refusal, or sbx's, lands in `error` as it came.

### commits

The Commits view: an **overlay** over the pane area (`Slot::Overlay`), from
the rail's Commits entry (browse zone; a pane's `commits` extra is left out
of the pane as the rail's, see "What the ⋯ menu leaves out") or the Worktrees view (filtered to a thread's branch). Read only.

Data: `GET /api/sandboxes/:name/commits?limit=50&before=&ref=` per sandbox
(six at a time), `.../commits/:hash` for a row opened; nothing in the
background. `data.commits_ui`: `sandbox` (nil: every one), `branch`,
`filter`, `unmerged`, `sandboxes` (`{id, label, color}`), `rows` (`id`
`<sandbox>:<hash>`, `hash`, `short`, `subject`, `author`, `when`, `at`,
`sandbox`, `color`, `branch`, `branch_label` (a thread's name for
`sbxw/<thread>`), `thread`, `merged`, `files`, `expanded`, `selected`),
`count` (`more_rows`), `detail` (`loading`, `error`, `body`, `files`: `path`,
`added`, `removed`, `binary`, `open`, `groups` (`{kind, text}`: `add`, `del`,
`hunk`, `ctx`, 600 lines drawn at most), `note`; `files_more`, `truncated`),
`notes` (a sandbox not available, an error).

| Intent | Args | Effect |
|---|---|---|
| `commits_show` | `sandbox?`, `branch?`, `hash?` | Opens the view (every sandbox, one, one branch) and reads; with `hash` (and `sandbox`) that commit opened, as a dot pressed in the Worktrees graph |
| `commits_sandbox` | `sandbox?` | All, or one |
| `commits_filter` | `text` | Subject and author |
| `commits_unmerged` | `on` | Only what the main checkout's branch does not hold |
| `commits_branch_clear` | | Every branch again |
| `commits_expand` | `id` | Opens a row in place (its body, its files), or folds it |
| `commits_file` | `path` | A file's diff under it, or hides it (only a path the commit lists) |
| `commits_more` | | 50 more (the next page where needed) |
| `commits_copy` | `id` | The full hash on the clipboard |
| `commits_refresh` | | Reads again |
| `commits_key` | `key` (`up`, `down`, `enter`) | The view's keys when none of its controls has the keyboard |

The scope picker `commits-sandbox` is in the title ("Commits in [All
sandboxes v]"), a branch as its second level (`commits-sandbox-narrow`, its
cross `commits-sandbox-narrow-clear` runs `commits_branch_clear`).

Commit messages are drawn as plain text: no pills, no Markdown, no links.

### review

The Review view: an **overlay** over the pane area (`Slot::Overlay`, title
"Review"), opened by `review_open` on the diff of a plan's work: its CI
branch (`source` `ci`) or one thread's branch (`thread:<name>`). The person
reads the diff one file at a time, writes remarks on lines, hunks and files,
sends them as a round to the lead or to one thread, sees each remark's
outcome, and marks files viewed. Nothing here approves or merges: sending a
round tells an agent what the person thinks and changes nothing else, and
the overlay has no approval path and no input gate.

Data: the daemon's review routes, all under
`/api/sandboxes/:name/plans/:id/review/:source`, called by the feature
(`feat/review`), never by the screen:

| Call | When | Answer |
|---|---|---|
| `GET` (the prefix itself) | `review_open`, `review_reload`, a `plan` event for the open plan while the overlay shows (quiet), a refusal saying the diff moved | `{review}` whole: the remarks, the rounds, the files of the range with `viewed`, `files_more`, `progress`, `chapters`, `reanchored`, `unavailable` |
| `GET .../file?path=` | A file opened; the open file again when the head moved | `{patch: {head, file, hunks, too_large}, viewed}` |
| `POST .../remarks` | `review_remark_save` (a new remark), `review_comment`, `review_send` with a comment typed and not saved | `{remark, review}` |
| `POST .../remarks/:remark` | `review_remark_save` (a draft edited: `{text}`), `review_to` (`{to}`, one call per draft) | `{review}` |
| `POST .../remarks/:remark/drop` | `review_remark_drop`, `review_comment` with no words | `{review}` |
| `POST .../send` | Confirm in the core's dialog (`review_send`): `{to}` | `{round, review}` |
| `POST .../viewed` | `review_viewed`: `{path, head, viewed}` | `{review}` with `progress` |

An answer after the first is laid over the review held: it replaces what it
carries; the files, the chapters and the progress stay, each file's viewed
mark read again from the answer's `viewed`. A refusal is shown as the
daemon's words (a red line at the top, and a notice). A `409` (the head is
not the review's any more) also reads the review again, and the open file
when the head moved.

`data.review_ui` (nothing while no review is open):

| Key | Holds |
|---|---|
| `at` | `{sandbox, plan, source}` |
| `label`, `plan_title`, `head` | The daemon's label ("the CI branch at 9f3c2ab"), the plan's title, the head's first 8 digits |
| `loading`, `loaded`, `error`, `busy` | A first read under way; a review held; the last refusal; a save or a send under way |
| `notice` | The moved head's line as the daemon gives it (`reanchored.line`: "The CI branch was rebuilt; 2 remarks outdated"), kept until a reload or another open |
| `unavailable` | Why the diff cannot be read (the daemon's reason); no file then, the stored remarks still listed |
| `empty` | The range holds no file |
| `filter`, `groups`, `files_count`, `chapters`, `files_more` | The left column: `groups` (`{title, sentence, rest, files}`; one group with a nil `title` without chapters), each file `{path, label, name, dir, status, added, removed, binary, viewed, open, remarks, drafts, part, fallback}`; 120 files a page (`more_rows`); `files_more`: the line said when the daemon left files out |
| `progress` | The daemon's `{viewed, total, line}` ("7 of 12 files viewed") |
| `file` | The open file: the row's keys, `loading`, `error`, `stale` (drawn from another head: being read again), `words` (too large, binary, no line changed: said in words), `hunks`, `cards` (remarks on the file), `compose`, `apart` (outdated remarks, with their quote), `lines_count`, `capped` |
| `file.hunks[]` | `{i, header, cards, compose, groups}`; a group is one run of lines: `{kind (add, del, ctx), first, key, code, gutter, tones, cards, compose, note}`: `code` the lines as drawn, `gutter` the old number, the new number and the sign beside each, `tones` the tone of each line a remark is on (`amber` a draft, `blue` a sent one whatever its answer, `neutral` the remark being written: never green or red, which are the diff's), `cards` the remarks under its last line |
| `compose` | The field: `{seq, kind, kind_label, file, where, lines, dropped, edit, at, initial, needs_words, stale, to_label}` |
| `round` | The round being written: `{n, key, to, to_label, drafts, general, count, count_label, send_label, others, moving}`; `others`: the drafts to other addressees, listed apart |
| `to_items` | The lead and the plan's threads |
| `rounds`, `rounds_count`, `round_line`, `unanswered_line`, `counts` | The rounds sent, newest first (`{n, to_label, line, when, head, cards}`), 30 remarks a page; the daemon's lines |

A card is a remark: `{id, n, kind, kind_label, tone, where, lines, file,
quote, text, state (draft, sent, answered), state_label, to, to_label,
outdated, passed_to, outcome: {label, tone, answer, by}}`. The outcome's
words are the plan review's: Done, Partly, Not done, Question back.

| Intent | Args | Effect |
|---|---|---|
| `review_open` | `sandbox`, `plan`, `source` (`ci` or `thread:<name>`) | Opens the overlay on that review and reads it; its first file opens. What another screen's button dispatches |
| `review_reload` | | Reads the review and the open file again |
| `review_file` | `path` | Opens one file (one at a time); only a path of the range |
| `review_filter` | `text` | Filters the left column by a part of a path |
| `review_more` | `what` (`files`, `lines`, `rounds`) | One more page |
| `review_remark` | `kind` (`comment`, `unclear`, `split`, `hunk`, `file`), `key`, `from`, `end_key`, `to`, `hunk` | Starts a remark and opens the field: on the selected lines, on a hunk (`hunk`: its index), on the file. Nothing is saved yet |
| `review_remark_edit` | `remark`, `at` (`file`, `round`) | Opens a draft's words in the field, where its card was pressed |
| `review_remark_save` | `text` | Saves the remark being written, or the draft edited |
| `review_remark_cancel` | | Closes the field |
| `review_remark_drop` | `remark` | Drops a draft |
| `review_comment` | `text` | Saves the round's general comment (no words: drops it) |
| `review_to` | `to` (`lead`, `thread:<name>`) | Whom the round is for; its drafts are readdressed |
| `review_send` | `comment` | The core's confirmation listing every remark of the round, then the send |
| `review_viewed` | `path`, `on` | Marks a file viewed or not |

All are direct. `review_send` answers with the core's `Confirm` (more
confirmation than its risk asks, never less): the dialog lists every remark
the round sends, each with its place, the lines it quotes and its words, and
its Confirm runs the one call.

**A selection becomes a remark.** The diff is one `selection_group`
(`rv-diff`) with a `selection_menu` (Comment, unclear, split). Each run of
lines is a row of two texts: the gutter (the numbers and the sign,
`selectable = false`) and the code, keyed `rv-l-<hunk>-<first line>`, both
wrapped, monospace and of one size so they stay line for line. A line longer
than the column, or one holding characters that are not one cell wide, is
alone in its text, so its wrapping moves no number after it. The screen
hands the menu's pick on as the first and the last such text touched and
the bytes in each; the feature walks the lines as drawn to find the lines
selected (`model::anchor`). The side is `new` when an added line is selected
(its added and context lines), else `old` when a removed line is (removed
and context), else `new`; the lines are that side's numbers, and the quote
is the exact text of those lines as the patch has them, one per line (a tab
is drawn as spaces and a control character as its picture, never quoted
so). A selection across two hunks is refused in words. Lines of the other
side are left out, and the field says how many, with the side and lines the
remark is really on ("lines 14-16", "line 46, old side"); the card says
them too.

**Words are never lost.** The words typed in the field live in the screen's
state, named by `compose.seq`: the same while the person picks other lines
for the remark they are writing, a new one after a save. The general
comment's typed words are named by `round.key`. A quiet re-read (a `plan`
event) keeps the open file, the field and both. When the head moves under a
remark being written, the field stays with its words, says to select the
lines again, and saves nothing until they are.

**One round, one addressee.** The round being written is the drafts
addressed to `round.to` (the lead by default). Changing To readdresses
them one call at a time; if one is refused, the round stays the old
addressee's, and the overlay says which remarks stayed and which went, with
the daemon's words. Drafts to another addressee are listed apart, under the
round, and are not sent with it.

**No review open** (the overlay restored, or opened from the palette): the
screen lists the reviews the plans already hold (`data.plans[].reviews`),
each row running `review_open`.

Everything drawn is data: the person's words, the quoted lines, paths, hunk
headers, chapter titles and the agents' answers are plain text, with no
pills, no Markdown and no links made from them.

Limits: 120 files a page, 600 lines of the open file a page, a run of 200
lines a text, 800 runs drawn at most (then the rest is said, with `git
diff`), 30 remarks of sent rounds a page; a file the daemon finds too large
(256 KiB, 6000 lines) and a binary file are said in words.

Fixtures: `fixtures/review/` (`gen.py` writes them): `chapters`, `files`,
`remarks`, `outdated`, `too-large`, `binary`, `moved`, `unavailable`,
`empty`. Each holds the daemon's answers (`daemon.review["<sandbox>/<plan>/
<source>"] = {review, patches}`), which the feature's stand-in serves as the
seven routes, refusing in the daemon's words.

### board

Shown to the person as the **Dashboard** (`board::TITLE`): the rail entry,
the overlay's title (both screens: the conversation and the Kanban), the
sandbox row's menu, the palette. The feature, its intents (`board_*`), its
element keys (`rail-board`, `board-*`) and its files keep the name `board`,
so scripts and a stored state keep working. Not the shared plan's claims
board (the Threads panel's Board tab, `read_board`), another thing.

An overlay (`src/feat/board/`, `screens/board.luau`), the rail's activity
zone (order 35, icon `board`, purple: the team; the entry "Dashboard" always
opens the conversation, the top bar's Kanban button the Kanban) and each
sandbox's row menu (opened on that sandbox's team). A **team** is a plan with its sandbox, lead
and threads, and is named by its threads' names ("api-routes + web-page",
past three "+ n more"; its sandbox when it has none), in the mono face with
its sandbox's colour mark. The title's **picker** shows those names, then the
summary when there is room; its list (drawn by the screen, not the core's
320 pt menu) gives each team its names, its summary under them on up to two
lines, its state chip and age at the right, "All teams" first, 20 teams a
page ("Show n more"). The list is at least as wide as the button, up to
560 pt, never wider than the overlay; a press outside closes it (and does
nothing else), a pick closes it, its rows are one keyboard list (Up, Down,
Enter; the keyboard lands on the team shown), Escape closes it through
`board_key` (`board_ui.popup` is true while it is open). One column. Under
the title, a **summary** (`board-summary`): the lead as a chip, each thread
as a chip (status dot, name, and its state at the chip's right end, in a
slot as wide as the longest state word, so a change of state moves nothing;
a press filters the conversation to it, pressed again every thread; its
terminal and its session in Sessions as icons that lie over the state when
shown, on hover and keyboard focus, the state giving way), then counters
that are the filters below (standing decisions, standing warnings,
questions waiting in Requests, commits with their +/- totals: a press
applies that filter and marks the counter, pressed again All), the Plan
dialog, Threads and Worktrees, and Details (each thread's worktree and
model, in place). The team's state is beside the picker only. Under 760 pt
the summary is one wrapping line: counters without their words (tooltips
keep them), the links as icons, a thread's terminal and session in Details.
Under it the conversation, the overlay's whole width: the team's timeline (`GET /api/teams/:id/timeline`) as a **conversation**,
oldest at the top, opening at the newest: the person's acts on the right,
the lead and threads on the left, sbxw's own events as centred lines. An
approval sent with a note to the lead (`plan_approved`, `data.note`) draws
the note under it as plain text (`board-note-<id>`): no Markdown, no pill, no
link. Each
message has its **author line above its bubble**. From 760 pt each author's
group starts with their **avatar** (`board-avatar-<id>`: the first character
of the name's first two words, two at most, in `on-author` on the author's
colour, `theme.layout.avatar`, round), the author line beside it and the
group's bubbles under the name; the avatar's column is kept on every message
of the group, and a bare change of state has its dot in it. The author
line: the dot under 760 pt (the avatar takes its place) and the name (mono,
the thread's colour; the lead by its name when the daemon has one, purple),
the role chip "lead" only when the name does not already say it, "to" the
addressee ("the team", "you", a thread, the lead's name), the time; the
person's on the right with "You". The same author to the same addressee
within 5 minutes shares one author line, the bubbles stacked under it. A
bubble is the Sessions view's: the `bubble` corner, no outline, the person's
on `bubble-you`, the others' on `elevated`, 12 x 8 pt in (the inset the fold
counts); 16 pt between two authors' groups, 4 within one. A
bubble hugs its content up to a width that follows the conversation column
(62 percent of it, at least 520 pt, at most 720 pt, about 112 characters of
prose; under 760 pt, one column, 520 pt: `model::bubble_max`, mirrored in
`board.luau`; cards, notes and tinted reports share it) and holds
only the content: a small quiet kind line ("direct message", "Decision team
note", "status report" with the state chip at the bubble's top right: keys `board-kind-<id>` and `board-state-<id>`, a gap of at least 12 pt between them), the words (prose face, pills),
Show more. A run of more than 32 characters without a space gets a break
every 24 (zero-width spaces, drawing only), so a path, a hash or 200
characters without a space wrap inside the bubble. A status report with
words is tinted by its state: done green (`green-tint`, as a
Decision), blocked amber, failed red, others neutral; one with no words (or
only spaces) is **one quiet line**, no bubble: dot, name, an arrow
(`chevron-right`), the new state's chip, the time; one agent's consecutive
bare changes fold into the last with "×n" and the trail in its tooltip. "All
teams" tags each row with its team's names (its summary in the tooltip). A
plan is a card (why, its threads as chips, Show goals); the board's decisions
(green), warnings (amber), questions (blue) and handoffs labelled notes; a
round of questions with each answer marked; a team note (`team_note`) as a
note labelled Info, Warning or Decision with "team note"; a direct message
(the agents' own `SendMessage`, as sbxw's hook saw it) as a bubble labelled
"direct message"; a thread's consecutive commits one row ("api-routes made
4 commits") that opens. A text drawn on more than 8 lines at the bubble's width folds (Show more,
6 lines shown: `model::FOLD_DRAWN`), decided by the screen at the width it
draws now (the data holds the whole text); on a wide window a few lines are not folded; day separators; relative times, the exact UTC time in the tooltip.
A filter row (All, Decisions and warnings, Questions, Messages, Commits, Status) and
words, applied by the daemon before paging (the thread: its chip). A decision
or warning is drawn once, in the conversation; one that still stands has a
"standing" mark on its bubble. On a team, the **Commits** filter shows, at
the conversation's width, a lane graph (drawn with `paint`, 260 to 960 pt),
each thread's totals and commits, a commit opened in place with the Commits
view's diff groups (`commits::diff_groups`); in All, commits stay folded rows.
**Folds hold the page**: once a fold is pressed (a long text, goals, a
thread's commits, a commit, a file's diff, Details) the conversation stops
following its end until the next team, filter or search, so the pressed
bubble's top and the rows above it stay put; folding a bubble whose top is
above the view scrolls it back into view (`ScrollIntoView`). At the very end
of the conversation a fold removes content under the view: the rows come
down together by that much.

**Merge states.** A team whose plan has a merge says its status with the
daemon's own word (`merge_status.word`, from the plans the app reads; its
`detail`, and why Merge is not offered, in the tooltip), beside the picker
and in each row of the picker's list, instead of the team's state:
"Testing the CI branch" and "Building the CI branch" blue (work under way,
as a running team), "Merged to CI" and "Merge proposed" purple (waiting for
the person's Merge, as the Merge proposed chip), "CI rebuild waits" and
"Main moved: CI rebuild waits" amber (waiting, as a blocked thread), "CI
failed" and "Merge failed" red, "Merged to main" green (`model::merge_tone`,
`model::merge_badge`). A team with no merge, or an older daemon with no
`merge_status`, shows its state as before. A long word narrows the picker
down to its least width (104 pt); past that the word is drawn first in the
summary, under the title (`board-chip-state`), never outside the overlay.
A plan in any CI state is at work (the rail's count, a sandbox's current
team: `model::plan_at_work`); Merged to main is not. The **CI run** is part
of the test rows: each `ci_step` event (built, passed, failed, stale,
rebuild, closed) is a centred tinted line like a test job, labelled with
the merge status the step led to in the daemon's words ("Merged to CI",
"Main moved: CI rebuild waits"; a rebuild "Rebuilding the CI branch"), the
daemon's line after it ("main moved from 7e83ca2 to 32f28ea: rebuilding
sbxw/ci-p"); the battery sbxw asks on the CI branch (`test_job` with asker
`sbxw`) reads "CI tests passed after a retry", "on the CI branch, asked by
sbxw · 2 attempts" (no attempt for a reused result); `merge_finished` says
the daemon's word and the CI branch ("Merged to main from sbxw/ci-p: a,
b"). All of it is data, drawn as text. Fixtures: `fixtures/board/ci.json`
(opened on the team testing after a rebuild) and its views `ci-building`,
`ci-merged-ci`, `ci-failed`, `ci-stale`, `ci-main`, one team per state,
written by `gen.py` beside `basic.json`.

Read only: every intent is Direct and reads; links go to the plan dialog,
the Requests panel, a terminal, Commits, Worktrees, the Threads panel, the
Sessions. Agent text is drawn in the prose face with pills, never as a
control. 80 rows a page drawn (Show earlier, then an older page of 100
events). Data only while it shows; the `team` event reads the newest page
again.

| Intent | Args | Effect |
|---|---|---|
| `board_show` | `sandbox?`, `team?` | Opens it on that team (`all`: every team), else on that sandbox's team, else the last shown or the selected sandbox's |
| `board_team` | `id` | Another team, or `all` |
| `board_filter` | `group?`, `thread?`, `text?` | Filters (applied by the daemon) |
| `board_more` | | Earlier rows, then an older page |
| `board_expand` | `id` | Opens or folds a row (long text, goals, commits; `summary`: the summary's details) |
| `board_commit`, `board_file` | `hash`; `path` | A team commit opened in the Commits filter; a file's diff |
| `board_open` | `what`, `thread?`, `relay?` | Where one acts: terminal, monitor, commits, worktrees, plan, requests, threads |
| `board_refresh` | | Reads again |
| `board_picker` | `open?`, `more?` | Opens or closes the team picker's list (none: toggles), or lists 20 more teams in it |
| `board_key` | `key` (`up`, `down`, `enter`, `escape`) | The picker's keys while its list is open; Escape closes the list only |

The filter row starts with the **Conversation | Kanban** switch
(`board-view`, a two-position `select`): Kanban runs `kanban_show`.

### kanban

The Dashboard's second view (`src/feat/kanban/`, `screens/kanban.luau`, the
form `screens/kanban-form.luau`, the source dialog `screens/kanban-source.luau`): an overlay titled "Dashboard" (icon `board`),
opened by the switch or by the top bar's Kanban button (`kanban_toggle`),
with the same switch (`kanban-view`) and the sandbox's scope capsule in its
title (`kanban-sandbox`, All sandboxes first). Five columns side by side
(`kanban-lane-<id>`: planned, progress, test, ready, merged), each with its
count and its cards scrolling inside it (`kanban-scroll-<id>`); each
column's title and help are the daemon's (`columns[].title`, `help`:
"Merged to main"), never the desktop's, 30 cards a
page (`kanban-more-<id>`, four pages at most), Merged's older ones behind
`kanban-older`. Under 900 pt one column at a time, picked with
`kanban-colpick`. A card (`kanban-row-<key>`, the daemon's key made safe):
its T-number (or "thread", dim, for a thread with no ticket), its age, its
title on two lines (the daemon's `title_short` under 300 pt a column, else
`title_long`: one comparison, no string work), its marks on a wrapping line
under the title, exactly as the daemon sends them (`marks[]`: its label on
the card, its help line in the tooltip, its tone; priority, proposed,
blocked, failed, merging, merge failed, plan refused, team ended, files,
validated, and the CI marks "CI testing", "CI rebuild waits", "CI failed",
"Merged to CI"; the desktop never derives a mark from a plan's state), its
thread's dot and name, the sandbox's colour square in All; a red edge for
failed or refused work and CI failed. A
press opens the ticket as a panel over the board (`kanban-panel`, at most
640 pt, pinned right): its column (the board's title for it), its marks
with the same help lines, title, description (prose face,
pills), pictures previewed in place (up to 10, their bytes read by the
feature and decoded within 360 px, as the Monitor's previews: `Action::Image`),
files as chips (a press saves it to Downloads and shows it), an imported
ticket's issue files that are not files of it (`kanban-not-fetched`: each
row `kanban-nf-<i>` with its name, "Not fetched:" and the daemon's reason in
plain words, and "Open link" when its link is http or https), priority and Move up / Move down / To the top for a
planned ticket with no thread (else the reason it does not move),
"Validated on my machine" on a merged one, the thread with Terminal,
Sessions, Commits, Worktrees and Plan, the history, Send to the lead
(disabled with its reason). Escape (`kanban_key`, `kanban_ui.popup`), its
cross or a press outside (`kanban-panel-dismiss`) closes it and gives the
keyboard back to its card. Keys while no control has the keyboard: arrows
between cards and columns, Enter opens, N a new ticket. The form is a modal
(no light dismiss): sandbox (new tickets), title, description (`tone =
"compose"`), priority, files (Attach… opens the file dialog, Paste picture
reads the clipboard, a drop on the dialog; each checked by
`drops::guardrails`, a secret-looking one marked "Look first" and asked
about once, with the ack box, at Save), Save (Cmd+Return).

**Ticket sources.** A daemon with ticket sources puts a **Backlog** column
first (`kanban-lane-backlog`): the issues of a tracker (GitHub for now)
imported as tickets. The columns then share the width six ways; under
1,080 pt (180 pt a column) one column at a time. An imported card (`origin`
from the daemon: tracker, key, url, upstream) shows its issue's key
(`acme/web-app#12`) as a link button (`kanban-row-<key>-issue`) that opens
the issue in the browser through `kanban_issue`: the url stays in Rust and
opens only when it is http or https (`markdown::safe_url`); any other is
shown as the key alone, disabled. A Backlog card with `can_plan` has one
action, "Move to Planned" (`kanban-row-<key>-plan`, `kanban_plan`, posts
`/plan`): the one way out of Backlog, the person's (a button or a drag,
below); there is no automatic move. The mark `closed-upstream` is a quiet "closed upstream"
(text, not a pill): its issue was closed, or lost the sync label, in the
tracker, and the work here goes on. An imported ticket's title,
description and files are read-only (no edit, delete or file removal, each
refused in Rust too); its priority (in Planned) and its validation (in
Merged) stay the person's. Its panel has one line
(`kanban-imported`) saying its words are edited in the tracker, and "Open in
GitHub" (`kanban-issue`); a Backlog ticket's panel also has "Move to
Planned" (`kanban-plan`). A ticket the person creates goes to Planned.
An imported Planned ticket with no thread that the daemon marks
`can_unplan` has "Move to Backlog" (`kanban-unplan`, `kanban_unplan`, posts
`/unplan`) beside its Planned controls; `can_unplan` absent is false: no
button, no drag to Backlog.

**Drag and drop.** A card moves by the pointer where a button already moves
it ([Dragging](#dragging)); the card view says whether it drags (`drag`, its
payload `<column>|<key>`, nil for a card with a thread, one in In progress
or later, or a Backlog card without `can_plan`), which columns take it
(`to`: `planned`, `progress`, `backlog`, from the daemon's `can_plan`,
`can.send` and `can_unplan`) and its order group in Planned (`order`: its
sandbox and priority, for a card with no thread that may be reordered).
The drops run the buttons' intents:

- a Backlog card on Planned: `kanban_plan {id}`;
- a Backlog card on In progress: `kanban_plan {id, send = true}`, then, once
  the board shows it in Planned, `kanban_send {id}` as its own intent (one
  Confirm); Cancel leaves it in Planned;
- a Planned card on In progress: `kanban_send {id}`, the same Confirm as the
  panel's Send to the lead, with the same refusals; Cancel calls nothing. Sent,
  the card stays in Planned with the daemon's mark "sent to the lead" (blue,
  `marks[]` id `sent`, drawn as any mark); In progress holds only threads at
  work;
- a Planned card with `can_unplan` on Backlog: `kanban_unplan {id}`;
- a Planned card before or after another of its order group:
  `kanban_move {id, to = "before"|"after", ref}`, posting `/move`
  `{"to", "ref": <n>}`; there the cards part and the insertion line
  (`kanban-insert`, `accent`, across the column) shows, never at its own
  place.

Mid-drag the columns that take the card have a `focus` border, the one
under the pointer an `accent-tint` fill, the others stay as they are; the
card stays where it was, faded, and its opaque copy hangs below and right
of the pointer. A drag that starts on a card's buttons (Move to Planned,
the issue's key) is the button's press. A drop anywhere else does nothing; a
refusal of the daemon (another priority, a thread, an older daemon that
does not know `before`/`after` or `/unplan`: a 400 or 409 with its
reason) shows that reason in the top bar's error notice, as the Kanban's
other refusals (`Action::error`), and the board is read again, the card
where it was. The drag is
refused where a press is (a dialog, a modal, Jarvis's proposal, the panel's
scrim, `covered_top`). Narrow (one column at a time: under 900 pt, 1,080 pt
with Backlog) a drag only reorders inside Planned; the panel's buttons move
a card between columns. A column does not scroll by itself while a card is
dragged near its edge. Fixture: `fixtures/kanban/drag.json` (written by
`backlog.py`): T-24 an imported Planned ticket with `can_unplan`, T-25 a
Planned ticket already sent to the lead.

**A ticket's picture opened large.** A preview is pressable
(`kanban-pic-<file>`, a hover, "Show the picture"). The press is
`kanban_picture {file}` (direct: it only opens a view), a file the open
ticket's view marks a picture; any other id opens nothing. Refused under
`data.app.covered_top` or a Jarvis proposal. It opens the modal
`kanban-picture`, the shared screen `screens/picture.luau` declared by the
Kanban (see the Monitor's sent picture below: the same layout, its keys
`kanban-picture-*`), reads the file again (`GET
/api/tickets/:sb/:n/files/:file`), decoded within 1600 px into
`data.kanban_picture` (the shape of `data.monitor_picture`). Close is
`kanban_picture_close`; Escape closes it too, and the large copy is
forgotten at the Kanban's next call. Fixture: `fixtures/kanban/clarify.json`
(T-5, written by the daemon).

With one sandbox shown, a line under the summary (`kanban-source`) says its
source (`GET /api/tickets/:sb/source`): "No ticket source" and Connect
(`kanban-source-open`); or the tracker, the repository, the filter label
and the state (synced so long ago, syncing, or "sync failed:" and the
daemon's hint, the tracker's own error in the tooltip), with Refresh
(`kanban-source-refresh`, posts `/source/refresh`) and "Source…". The
dialog `screens/kanban-source.luau` (a modal, 560 pt, no light dismiss, its
fields scrolling above Cancel and Save): tracker (`kanban-source-tracker`,
GitHub only, shown so the choice is visible), repository
(`kanban-source-repo`, `owner/name`, filled from `detected` when the daemon
found one), filter label (`kanban-source-label`, `sbxw` by default),
"Close the issue when its ticket is merged" (`kanban-source-close`, off by
default), "Agents may ask questions on the issue" (`kanban-source-ask`, off
by default, with a note), one line saying what sbxw writes to the tracker
(one state label per issue and one comment kept up to date, a second one at
the merge where the server cannot edit a comment, under the person's own account;
with the checkbox on, also the lead's questions and a summary, each only on
the person's Send, masked, as a new comment starting `[sbxw agent]`), Disconnect
(`kanban-source-remove`, only when a source is set), Cancel and Save
(Connect the first time). Save and Disconnect are Approvals: one Confirm
each, saying what is written outward; Disconnect's, in red, says the
imported tickets still in Backlog are removed. The `tickets` event with
`what` `source` or `synced` reads the source again. An older daemon (no
Backlog column, a 404 on the source route) leaves the Kanban as it was: no
line, five columns. Fixtures: `fixtures/kanban/backlog.json` (source on),
`source-off`, `source-syncing`, `source-failed`, written by
`fixtures/kanban/backlog.py` from `basic.json` (which stays the older
daemon's). `fixtures/kanban/ci.json`, written by `ci.py` from `basic.json`:
today's column words ("Merged to main") and a card with each CI mark (T-6
CI testing, T-13 CI failed, T-14 CI rebuild waits in In test, T-7 and T-8
Merged to CI in Ready to merge), the daemon's label and help copied from
`crates/core/src/tickets.rs`.

**Questions on the issue.** Marks `needs clarification` (amber) and
`waiting for plan` (blue) come from the daemon on a Backlog card whose
question was published on its issue; it keeps "Move to Planned". Its panel
lists the rounds (`kanban-rounds`, `kanban-round-<i>`, newest first): the
round's state, the question as published, and each comment read on the
issue with its author and time, all as text. A merged ticket of such a
source shows, once, the summary offer in its panel (`kanban-summary-offer`):
the fixed first line apart (`kanban-summary-head`), a field
(`kanban-summary-text`) starting from the thread's report, "Not now"
(`kanban-summary-no`, `kanban_summary_decline`, remembered by the daemon)
and "Post on the issue…" (`kanban-summary-post`, `kanban_summary_post`, an
Approval: masked first, then ONE Confirm showing the comment, then
`POST /api/tickets/:sb/:n/summary`). The ticket's panel is where the person
already looks at a merged ticket, so the offer adds no notice, badge or
dialog of its own. Fixture: `fixtures/kanban/clarify.json`, written by
sbxw-daemon's `the_desktops_clarify_fixture_is_the_daemons_answer` from a
live run with a fake tracker (times fixed): T-1 waiting for plan with a
comment, T-2 merged with its summary offered, T-3 Planned with a round
offered for its issue, T-4 the person's own with a round that is not.

| Intent | Args | Effect |
|---|---|---|
| `kanban_show` | `sandbox?` | Opens it (empty: every sandbox; none: the last scope, else the selected sandbox) |
| `kanban_toggle` | | The top bar's button, ⌃⌥K / Alt+K, the palette's "Show the Kanban": opens it on the sandbox in context (TUI: the focused pane's; else the selected one; else the last scope; else every sandbox), or closes it while it shows |
| `kanban_scope` | `sandbox` | Another sandbox, or every one (`""`) |
| `kanban_open` | `id` | Opens a card's ticket (`""`: closes it) |
| `kanban_column`, `kanban_more`, `kanban_older` | `column`; `column`; | The narrow column; more cards of a column; Merged in full |
| `kanban_key` | `key` (`up`, `down`, `left`, `right`, `enter`, `escape`, `type`), `text?` | The view's keys |
| `kanban_new`, `kanban_edit`, `kanban_form`, `kanban_attach`, `kanban_paste`, `kanban_unattach`, `kanban_save`, `kanban_cancel` | | The form |
| `kanban_delete` | | **Approval**: one Confirm naming the ticket and its files' count and size |
| `kanban_remove_file` | `file` | **Approval**: one Confirm naming the file |
| `kanban_move`, `kanban_priority`, `kanban_validate` | `to`, `id?`, `ref?`; `priority`; `on` | Planned's order (refused for a card with a thread; `to` `up`, `down`, `top`, `bottom`, or `before`/`after` the card `ref` of the same priority, a drop), the priority, validated on your machine (merged only). `id`: the card moved (empty: the open ticket's) |
| `kanban_send` | `id?` | **Approval**: one Confirm naming the sandbox's lead, the fixed line in full; refused under a dialog or a menu, a Jarvis proposal, or with no session open; a session asked something gets it once answered. `id`: the card sent (a drop; empty: the open ticket) |
| `kanban_file` | `file`, `open?` | Saves a file to Downloads and shows it (`open`: opens it, after a Confirm and the core's check) |
| `kanban_link` | `what` | terminal, monitor, commits, worktrees, plan |
| `kanban_refresh` | | Reads again |
| `kanban_issue` | `id?` | Opens an imported card's issue in the browser (http or https only; empty: the open ticket's) |
| `kanban_picture`, `kanban_picture_close` | `file`; | Opens a picture of the open ticket large in `kanban-picture`, read again; closes it (direct: only a view) |
| `kanban_not_fetched` | `index` | Opens the link of an issue's file that was not fetched (http or https only) |
| `kanban_plan` | `id?`, `send?` | Moves a Backlog ticket with `can_plan` to Planned (posts `/plan`); `send`: then asks `kanban_send` for it (a drop on In progress) |
| `kanban_unplan` | `id?` | Moves an imported Planned ticket with `can_unplan` and no thread back to Backlog (posts `/unplan`) |
| `kanban_source_open`, `kanban_source_field`, `kanban_source_cancel` | ; `tracker?`, `repo?`, `label?`, `auto_close?`; | The source dialog |
| `kanban_source_refresh` | | Syncs the sandbox shown now (posts `/source/refresh`) |
| `kanban_source_save` | | **Approval**: one Confirm saying what sbxw imports and writes to the tracker; posts `/source` |
| `kanban_source_remove` | | **Approval**: one Confirm, in red, saying imported Backlog tickets are removed; posts `/source/remove` |

### worktrees

An overlay (`src/feat/worktrees.rs`, `screens/worktrees.luau`): one block
per sandbox (the scope picker `worktrees-sandbox` in the title: All
sandboxes from the rail, one sandbox with `worktrees_show {sandbox}` or a
pick, `worktrees_sandbox {sandbox?}`), one row per worktree (path, thread and its state, ahead,
behind, uncommitted changes, merged or no commits yet, the last commit;
Terminal, Commits, Files). A branch with nothing ahead of its base is
"merged" (green chip) only when its plan says it merged that thread (the
plan's `merge.state` is `merged`, the thread in its order and no failed
result for it), or, when no open plan owns it, when no session is at work
in it (starting, working or wanting the person); a thread at work or in an
open plan with nothing ahead reads "no commits yet" (neutral chip): git
alone cannot tell a merged branch from one just cut from main once main has
moved (`worktrees::branch_word`, from `plans` and the sessions). Above a block's rows, the **branch graph** of its unmerged
worktrees, one per repository (`src/feat/worktrees_graph.rs`, the web UI's
`wtLayout` mapping): the base branch as the top lane, each unmerged thread
(a tip with commits of its own) forking from its merge-base and running to
its tip, a dot per commit; a branch with nothing ahead, merged or with no
commit yet, is not drawn (its row keeps its chip), and a branch with
commits ahead is never called merged. Lanes go by
fork, the newest first (no link crosses a lane above it), then by name;
each lane's colour comes from the thread's name (`lane_color`, a stable
palette; the row's branch icon wears it), its label from the thread's
state. Ahead is the lane's dots, behind the base's dots after the fork.
Caps: 24 base commits and 10 per thread from 760 pt, 10 and 4 under it (a
"+N" chip for a thread's older commits, a faint "earlier" edge for the
base's); the same lanes at both widths. The layout is in columns and rows,
deterministic and tested (`the_branch_graph_lays_out_unmerged_lanes_by_fork_with_caps`);
the screen turns it into points and draws it with the `paint` prop
(Rune's `Shape`). A lane's label (`worktrees-lane-<id>`) selects its row
(`worktrees_select`); a dot (`worktrees-dot-<sandbox>-<short>`) opens that
commit in Commits (`commits_show {sandbox, branch, hash}`).

| Intent | Args | Effect |
|---|---|---|
| `worktrees_show` | | Opens the view and reads every sandbox's worktrees |
| `worktrees_refresh` | | Reads again |
| `worktrees_filter` | `text` | By sandbox, thread, branch or path |
| `worktrees_more` | | The next page of rows |
| `worktrees_terminal`, `worktrees_commits`, `worktrees_files` | `id` | The row's thread terminal, its branch in Commits, the explorer at it |
| `worktrees_select` | `id?` | Marks a row (a lane pressed), or none; view state |

### monitor (Sessions)

**Sessions**, the feature `monitor`: every agent session of every
sandbox in one view (a Claude Code session, and a Codex session, which
takes the person's words and no file: "A Codex session" below), who needs the person first, the selected one's
conversation as the terminal shows it, and a composer (the "Inbox and
detail" concept of `.sbxw-artifacts/desktop/MONITOR.md`; SESSIONS.md there
for the conversation). Files: `src/feat/monitor/` (`mod.rs` intents, the
gate and the history reads, `model.rs` the cards and the view, `conv.rs`
the conversation, `attach.rs`, `tests.rs`), `screens/monitor.luau`,
`fixtures/monitor/` (`basic` with `history` and `history_events`, `empty`,
`idle`, `busy`, `gate`, `folding`, `codex`), `scripts/demo-monitor.sh`. The names
code, tests and the state file use stay `monitor` (`monitor_*` intents,
`monitor-*` keys, `base_view: "monitor"`).

**Screen.** `monitor` (a base view, `Slot::Base` "Sessions": the pane
area shows it instead of the terminals, see "Base views" below; the top
bar's GUI | TUI switch, `top-view-gui` and `top-view-tui`; shortcut
Ctrl+Option+I on macOS, Alt+I elsewhere, `monitor_toggle`, "Switch between
GUI and TUI"; no rail entry). Left: the count ("8 sessions"), then the
sessions, grouped Needs you (the longest waiting first), Working, Idle,
Ended (the latest first), rows `monitor-row-<key>`, 50 a page
(`monitor-more`), `monitor-next` ("2 need you", N). With Leads only on
(`data.app.leads.on`, the top bar's `top-lead`): no group headings; each
leader's main session, then its threads' sessions one step in
(`indent`), "Team leaders and their threads" for the count, and
`monitor-leads-empty` ("No team leader is running") when none is listed.
An empty state says one thing, centred: its title at the display size and
one quiet line under it ("No session yet", `monitor-empty`).
Middle (from 760 pt;
under it, the list, and a row pressed opens its session with
`monitor-back`): the header (`monitor-head`: colour square, sandbox,
session, state; model, cost; worktree, lines, time;
`monitor-terminal`, `-commits`, `-files`, `-worktrees`), the conversation
(below), then the composer. The three read as one page: a centred reading
column, 720 pt at most (`READ_W`), 32 pt from the pane's edges (24 under a
600 pt pane), holds the header, the messages and the composer, with no
divider between them; a pane under 560 pt high gives them 8 pt of air
instead of 12 and 16. The composer is one rounded frame (`monitor-box`,
`frame = "compose"`: the composer's ground, edge and 20 pt corner, its
focus ring while the field has the keyboard): the attached files' chips
(`monitor-attached`, `monitor-file-<id>` and its cross
`monitor-file-remove-<id>`), the field (`monitor-compose`, at the reading
size), then inside the same frame `monitor-attach` ("Attach", the icon
alone under 640 pt), `monitor-target` "To ■ sandbox · session", the
microphone and `monitor-send` (the one filled button). Why it is closed,
when it is, is one quiet line under the frame. Keys: the
view opens with the keyboard on the shown session's row; Up and Down move
along the rows, Enter shows one, N goes to the next session that needs you;
Escape does not leave it (a base view). With nothing of the view focused, Up and Down move the
selection and Enter gives the keyboard to the list.

**The layouts** (by the sidebar and the pane area's width, `data.app.overlay.w`; its height, `data.app.overlay.h`, sets only the air):

| Sidebar | Pane area | Sessions draws |
|---|---|---|
| shown | 440 pt and up (`ALONE_MIN`, in `monitor.luau` and `mod.rs`) | the conversation alone, the whole width (`monitor-alone`: the header, the conversation, the composer); the sidebar is the list (below) |
| shown | under 440 pt (a narrow window, Jarvis open beside) | the list alone, as with the sidebar hidden under 760 pt |
| hidden | 760 pt and up (`overlay_wide`) | the list (280 pt, `monitor-list-col`) beside the conversation |
| hidden | under 760 pt | the list alone; a row pressed opens its session with `monitor-back` |

Measured (`nothing_leaves_its_column_at_any_width_in_every_layout`): with
the sidebar shown the pane area is 1660 pt in a 2000 pt window, 944 pt at
1284 and 456 pt at 760 (the conversation alone in all three); at the app's
least window, 720 pt, it is 428 pt: Sessions keeps its list. Hidden, the pane
area is the window less 68 pt (the rail and the gutters), so the list sits
beside the conversation from a window of about 830 pt.

**The sidebar as the list** (GUI mode: `data.app.base == "monitor"`,
`screens/sandboxes.luau`). Nothing is listed twice: the sidebar's rows and
session lines are the conversations.

- A sandbox's row pressed (or Enter on it) selects the sandbox as in TUI and
  shows its most urgent session (`monitor_select {sandbox}`, `first_of`); a
  session line (`extra-row-<sandbox>-<id>`) shows that session
  (`monitor_select {key}`). A line whose session Sessions does not list (a
  thread stopped before sbxw last started) opens its terminal in TUI as its
  TUI press does (`monitor_toggle`, then its own intent). Their help says
  "Show its conversation"; the row's Enter hint too. In TUI the same presses
  open terminals as before. The row's ⋯ menu, +, start, stop, remove and
  Space are the same in both modes.
- At rest a row says its name and state. Its +, start or stop and remove
  show, as its ⋯ does, under the pointer and while the keyboard is on the
  row, and always on the selected row. They keep their room at rest, so
  nothing moves when they show (`reveal`); Space and the ⋯ menu reach them
  from the keyboard. A session line's + or × shows likewise (always on the
  line shown) but takes no room from its text: one rule for every line, with
  or without a title, it lies over the line's end on the line's face
  (`line-act-<sandbox>-<id>`), so a worktree's name shows whole at rest.
  Only on the line shown, where it is drawn at rest, does it keep its room,
  so it covers nothing there.
- A sandbox shown in a pane carries its pane chip (`pane-of-<name>`, "P1";
  the shell's glyph before it when that pane shows a shell, where it fits)
  at the end of line 2, before the buttons' room, as a session line carries
  its own: drawn at rest, hovered and selected, never given way to a button
  or a badge. Where the chip and the model do not both fit (the least
  width), the model gives way; the row's help still says it. A pane's chip
  is drawn once: on the line of the session that pane shows while that
  line is drawn, and on the sandbox's row only when no line stands for it
  (one session, its lines folded, Leads only); never on both. The line's
  help says it too ("Shown in pane 1").
- **The tree.** No card and no tint: groups, sandboxes and sessions sit on
  the sidebar's ground, and what belongs together hangs from one thin line
  (`theme.tree`: 1.5 pt, a 6 pt elbow to each child, a rounded corner
  closing it at the last). A group's head is its chevron, its label in its
  colour as text (`group_look.label`, 4.5:1 on every ground) and its count;
  its sandboxes hang from a line in the group's colour. A sandbox's
  sessions hang from a line in its own colour (its group's, its
  workspace's, else the accent), and its name takes that colour's label
  when it is in a group or has several sessions. The line is a mark, 3:1 on
  every ground for every hue (`theme::tests`), out of the flow: nothing
  moves. A sandbox in a group has the tree's 16 pt lead column before it
  (the group's line hangs in it, under the group's chevron); one out of a
  group hangs from nothing and has none, only the room the keyboard's focus
  ring takes outside its row (`theme.tree.inset`, 4 pt, so the list's
  scroll does not cut it): its ground starts at the x of the title's word,
  its ring on the filter field's edge (the list's inset,
  `theme.layout.sidebar_pad`). Rows of one kind start at one x, their
  names at one x (a grouped name 12 pt further in). A sandbox's sessions hang from a line under its
  sessions' chevron, 6 pt in from the row's edge, in a lead column of
  their own; a session's dot sits in a 12 pt column after the line's
  elbow, its name after it. A thread on its
  own worktree shows its path in monospace (the branch glyph before it),
  its name before the path when the path does not end with it; ages have
  tabular figures.
- **The dots** (`state_dot`, one per session line; `dot` in Elements). The
  shape says the state as well as the colour, so no state is colour alone:
  working, a blue disc that pulses (starting too); wants you, an amber
  target (a ring around a disc); failed, a red broken ring; stopped, a grey
  ring; done, a muted check; idle, a green disc. Every dot is 3:1 on every
  ground the line can have, the working one at its pulse's faintest. The
  state's word is in the line's help ("<name>: working"); on the line
  itself only a failure keeps it (red, what the dot cannot say alone), so
  the name has the word's room in every other state (about 50 pt at
  264). A sandbox's row has no dot: its line 2 says its state in words, and
  while one of its sessions wants you an amber target rests at the row's
  right end, where its ⋯ rests (`wants-mark-<name>`): it gives way to the
  ⋯ under the pointer and with the keyboard (`conceal`), and is not drawn
  on the selected row, where the ⋯ shows.
- What a session is about: its `title` (`GET /api/sessions`, what Claude
  Code lists in `/resume`), else the person's last input (`last_input` when
  `last_input_from` is `"person"`, never what another session sent). Both
  are agent-made words: one line of plain text (a newline or a tab is a
  space, 120 characters at most), never markup. A session line with one
  gives it line 1 alone (`line-text-<sandbox>-<id>`; its + or × lies over
  the end when shown, as on every line); line 2, in caption size
  (`line-b-<sandbox>-<id>`), says the name or the worktree's path cut in
  its middle, a failure's word in red, the model, the age and the pane
  chip. A line with neither stays one line (28 pt; 44 with one). A sandbox
  that shows one session has three lines: its name, the title
  (`row-title-<name>`), then the state and the model (70 pt; 52 without).
- The agent's mark (`agent-mark-<name>`, 14 pt: `mark-claude` for claude,
  `mark-openai` for codex, `mark-google-gemini` for gemini; with no agent
  named, the model's maker's; none for an agent the list cannot place)
  rests on the last button's place at the end of line 2 and gives way to
  the buttons under the pointer and with the keyboard on the row
  (`conceal`): never both at once, nothing moves. None on the selected
  row, where the buttons show. The words still say the agent or model, and
  the row's help names the agent and its maker (under the pointer the mark
  is gone, so it has no help of its own).
- A thread with no live session (its sandbox stopped, or neither the
  daemon's list nor a session report holds it open) has a red × on its
  line, shown as the + is: it sends `thread_close { sandbox, thread }` and
  nothing else (the core reads what closing would lose and asks in its
  Confirm); its help is the Threads panel's words. None on the main
  session or a live thread.
- A thread that reported done or failed but whose session still runs (the
  same test as the ×'s, `thread_live`), with no pane showing it, has the
  green + instead (`session-add-<sandbox>-<id>`, `session_spare`, help
  "Open <name> in a new pane"): it opens that session in a new pane, as a
  working line's + does. With its session ended it has the × and no +;
  shown in a pane, its P chip and neither.
- At the least width (200 pt) every session line keeps the head of its
  title or name, never "…" alone or two letters. What gives way first: on
  the line shown, the room its + or × keeps (it then lies over the text's
  end, as on the other lines), then a failure's word (the dot still says
  the state; the help has the word).
- The conversation shown is marked: its session line (`selected`, on the
  selected row's ground, `elevated`; `side-line-<card key>` on another
  line), or its sandbox's row when no line stands for it (a sandbox with
  one session: `selected`, the same ground). No bar: the ground is the
  mark, and the line's dot keeps its place. Its sandbox's sessions stay
  open. The focused pane's mark (the `hover-subtle` ground) is not drawn in
  GUI mode (no terminal shows).
- A line adds what a Sessions row says and the line does not: the last
  status pill of an idle reply (`line-pill-<sandbox>-<id>`, `[[Passed]]`;
  not when the line's word says it) and its age (`line-age-<sandbox>-<id>`,
  "12 min"), each only where it fits whole after about eight characters of
  the name, before the model. The line's dot stays its state.
- A session no line stands for (a background session, a second live
  session in the main checkout) gets a line of its own,
  `side-line-<card key>`, named as its Sessions row is (`background ·
  1a2b`, `main · 3f2a`), after the sandbox's lines.
- Ended lines (stopped, done or failed, and no live session in Sessions)
  fold into one line, `sessions-ended-<sandbox>` "Ended (n)": shut at first,
  opened by a press (kept by sandbox until the screen reloads), open while
  the conversation shown is one of them.
- "Needs you N" (`sidebar-next`, amber, the N hint) under the filter, only
  while N > 0 (the sessions listed that need the person): `monitor_next`,
  the keyboard then on that session's line. A sandbox with a session that
  wants the person keeps its sessions open, as in TUI. The order of the
  sandboxes stays the sidebar's tiers.
- Leads only on: a sandbox that leads no team lists no session line (its
  disclosure says "N sessions, not shown"); a leader keeps its main session
  and its threads. No leader at all: Sessions says "No team leader is
  running" (`monitor-leads-empty`) in the pane area.
- Keys: the view opens with the keyboard on the sidebar's line of the
  session shown (its row when it has no line); Up and Down move along the
  sidebar's rows and lines (its `group = "list"`), Enter shows one. With
  nothing focused, Up, Down or Enter put the keyboard there. N works with
  the keyboard on a sidebar row or line too (the core hands a typed letter
  to `monitor_key` while Sessions is the base view).
- Its data, `data.monitor_side` (a key of its own, handed over only when it
  changed, so the conversation's reads never draw the sidebar again):
  `shown {key, sandbox, id}` (`id` the line's: a thread's name, `main`, or
  the card key of one of the others), `you`, `lines[sandbox][id]` and
  `others[sandbox]` (each `{key, group, tone, word, chip, age}`, the others
  with `name`), every card whatever Leads only keeps (`model.rs` `side`).

**The conversation** (`detail.conv`, `conv.rs`), from the daemon's
history (`GET /api/sessions/:sandbox/:session_id/history`, newest page of
100 first; docs/session-history.md), in the scroll `monitor-conv-<key>`
(`stick_bottom`: it opens at the newest and follows it while scrolled to
the end). Oldest at the top: a day separator (`monitor-day-<n>`, Today,
Yesterday, a date), the person's prompts (`monitor-you-<seq>`, "You": a
bubble on the right, `bubble-you` with the `bubble` corner, at most 80
percent of the column, at the reading size), what another session or the
harness typed in (`injected`, `monitor-from-<seq>`, "From <sender>", a
quiet `bubble-agent` bubble, folded past 360 characters or 5 lines with
`monitor-fold-<seq>`; never "You", never the raw tag), the agent's text
(`monitor-claude-<seq>`, the key whoever the agent is: prose on the ground,
no bubble, the column's width at the reading size, with pills, under the
agent's label and mark, `detail.agent`), a tool
call and its result as one step (`monitor-step-s<seq>`: its family's icon,
the one-line summary in mono, the result's size, a status mark; pressed,
its result's head in mono, `monitor-out-s<seq>`), consecutive steps folded
into a group (`monitor-steps-g<seq>`: "12 steps", the last one's summary,
its status, failed ones counted; pressed, its steps), a compaction, a
notice, a past question or permission as a centred quiet line
(`monitor-sys-<seq>`). Then "Now" (`monitor-now`) while it works, and the
question or permission card, the only rows with controls (amber, the
`card` corner; an option is a large button with its description beside
it). Labels, times and steps are captions; times have tabular figures. A tool call of
`AskUserQuestion` is left out when the log has the question. Only the
newest 60 rows are drawn; `monitor-earlier` ("Show earlier") draws 60 more,
then reads the page before (`before`). At the start of the log:
`monitor-truncated` ("Earlier conversation is not kept") when the daemon
dropped older items, `monitor-continues` when the session continues an
earlier one (its log is not merged in). States: `loading`, `ready`,
`missing` (404: the summary, "sbxw has no conversation for this session"),
`partial` (an old hook, no transcript, catching up: the summary of the last
prompt, now and reply, and `monitor-conv-note` saying why and what to do,
"Run sbxw up <sandbox> to get it"), `error` (what is shown stays, a quiet
`monitor-retry`). Rows are built in Rust once per change of the log or of
what is open, each with a `sig`; the screen memoises a row by session, id
and sig.

**A Codex session** (and any session of an agent that is not Claude Code).
The daemon serves it through the same routes and shapes; five things
differ, and each is read from the data, never from a fixed word.

- **Who it is.** A report's `agent` word names the agent: `detail.agent`
  (`{label, mark, color}`, `model.rs` `agent_look`) is "Claude",
  `mark-claude`, `vendor-anthropic` for `claude`; "Codex", `mark-openai`,
  `vendor-openai` for `codex`; "Gemini", `mark-google-gemini`,
  `vendor-google` for `gemini`: the closed pairs of the pane bar
  (`bar::AGENT_MARKS`), the word never used as an icon's name. A report
  with no `agent` (an older daemon) draws as before: "Claude" and the
  sparkle. A word the pairs do not hold is drawn as text (40 characters,
  no control character) with the sparkle, muted. The label and the mark
  sign a reply (the summary's `monitor-reply`, each `monitor-claude-<seq>`),
  the colour is the header's model's (`monitor-model`, the model then
  `· <effort>` when the report has `effort`), and the label is in the
  sentences that name the agent ("Codex needs your permission.", the
  compaction line; in the Requests panel, "Codex is waiting for you.").
- **Its state.** A report with `reports: "turns"` is working during a turn
  and idle otherwise (`Group::of_report`): its `activity`, `steps` and
  `question` are not read, and a state it cannot have (`attention`) reads
  idle. Working, the row's line and `monitor-now` say "Working", in prose:
  no tool name, nothing invented. It never counts in "Needs you", has no
  question card and no permission card. On the sidebar its sandbox's row
  says "working" during a turn and "running" otherwise, as a Claude Code
  row does, and never "wants you" for it.
- **Words only.** A Codex session's report says `answerable: false` with
  `unanswerable.reason: "no_question"`: it has no question to answer, and
  that is all it says. For a session that reports turns it does not close
  the composer (`model.rs` `unreachable_line`): the field, the microphone
  and Send are drawn, idle and during a turn alike (Codex takes the line
  when its turn ends; the app says nothing of a queue), and the person's
  words go as a Claude Code session's do (`monitor_say`: masked, then
  `POST /api/chat/push` with the sandbox's name and no thread; the target,
  `monitor-target`, is "<sandbox> · main", and nothing offers a thread).
  When the sandbox's row lists `session_files` in `unsupported`, no file
  goes with a message: Attach (`monitor-attach`) is not drawn, not greyed
  (`detail.compose.no_files`, the row's sentence), and `monitor_attach`, a
  dropped file, a pasted picture (`on_files`) and a send with files that
  wait all the same are refused before anything is uploaded, with
  "Nothing attached: <sandbox> · main takes your words only. " and the
  row's sentence (the entry's `reason`, as text; ours when it has none),
  such as "Attaching files to a Codex message from sbxw is not built yet."
  (`mod.rs` `no_files`). The daemon types the words only while the
  sandbox's terminal session is live; else it answers a refusal ("Open
  <name>'s terminal first ..."), shown as it comes, as text, where any
  failed send is: the error notice "send your words to <session>:
  <the daemon's sentence>. Your words are still in the box."
- **No list of skills.** When the sandbox's row lists `session_commands`
  in `unsupported`, the agent has no skills and slash commands of sbxw's:
  `detail.compose.no_commands` is true and `detail.commands` stays null.
  The placeholder ends at "Shift+Enter starts a new line" (no ", / lists
  the skills"), typing "/" opens no list (`monitor-cmds`) and sends no
  `monitor_commands`, and the handler refuses that intent ("<sandbox>'s
  agent has no skills or commands to list"). A text that starts with "/"
  is sent as the person's words, like any other.
- **No option to press.** A session that reports turns has no question:
  no card is drawn, and `monitor_pick` refuses it ("... reports its turns
  only and has no question to answer."), whatever its row or the daemon's
  list says.
- **Read only (an older daemon).** When the sandbox's row lists
  `session_input` in `unsupported` (`feat::lacks`), or the report says so
  (`unanswerable.reason: "session_input"`, for a row from a daemon that
  lists nothing), nothing that types into the session is drawn: no
  composer (`monitor-box`, its field, Attach, the target, the microphone,
  Send), no option button on a question. Not greyed: not there. Where the
  composer would be, one quiet line (`monitor-readonly`): "Read only. "
  and the daemon's sentence (the entry's `reason`, as text; ours when it
  has none), such as "Read only. Typing into a Codex session from sbxw is
  not built yet." `detail.compose` is then `{can = false, read_only = true,
  why, target}`. The handlers refuse too, whatever asks: `monitor_say`,
  `monitor_send`, `monitor_attach`, a dropped file or pasted picture
  (`on_files`) and `monitor_pick` answer with that sentence and send
  nothing (`mod.rs` `reachable`, the one gate of every typing path). Its
  terminal (`monitor-terminal`, TUI mode) and the pane bar's Esc stay.

Fixture: `fixtures/monitor/codex.json` (a Codex sandbox in a turn, one
idle with a conversation: a prompt, a text, a command with its result, a
final text; a Claude Code sandbox beside them with its composer).

**Reads and the subscription.** Only the selected session is read, and
only while Sessions is drawn or the base under an overlay: selecting a
session reads its newest page (which subscribes it for 120 s); the
`history` event (`{sandbox, session_id, seq}`, a nudge without text) for
it reads the newest page again (merged by `seq`: a provisional reply is
replaced, a reset restarts the log); a `session` event for it renews the
subscription when the last read is over 90 s old. Another session
selected, the view left (TUI, its terminal link) or an event while it is
not drawn: `DELETE .../history/subscription` of the one followed (quiet).
On quit the subscription expires by itself. A nudge for any other session
reads nothing. The selected log and three recently viewed ones stay in
memory (`conv::LRU`); nothing is logged or written to disk.

**Data.** `data.monitor`, built in Rust: `now`, `rows` (`{key, rev,
sandbox, name, thread, group, tone, line, mono, ts, ask}`), `count` (the
paging block), `counts` (`you`, `working`, `idle`, `ended`, `total`),
`sel`, `leads` (`{on, leaders, running}`), `detail` (the selected session: `agent` (`{label, mark, color}`), `model`, `effort`, `strip`, `last_input`, `now`,
`reply`, `conv` (above: `state`, `rows`, `hidden`, `total`, `earlier`,
`older_loading`, `truncated`, `continues`, `partial`, `error`, `rev`),
`question {answerable, steps: [{text, options: [{label, desc}]}]}`,
`permission`, `compose {can, why, target, read_only}`, `sent`, `pane`, `files`
(`[{id, name, size, state: ok|look|refused|uploaded, why, sending,
progress, img}]`, the name already cut by the Rust; `img`: a pasted
picture's thumbnail key), `sending`, `attach_max`). A `conv` row of the
person's (`t = "you"`) may carry `pics` (`[{key, w, h} | {note}]`, below). Started from
`data.sessions` when the view opens (`monitor_open`), then kept from each
`session` event, one card per place (a sandbox's thread, or its main
checkout, as the sidebar folds them: a new session there takes the card and
its key over, a late report or the end of an older session changes nothing,
two live sessions in one main checkout make two cards named `main · <end of
session id>`; the daemon's `continues` and `ended` are followed when it
serves them). A `last_input` the harness typed (a cross-session message, a
task notification) is `detail.from {name, text}`, never `last_input`: a card's `rev` moves only when its
report changed, the screen memoises a row by key and rev, and the view is
handed over while it shows or is the base under an overlay (`data.app.base`;
a `Set` renders only drawn screens). Also read: `data.relay_ui.picks` and
`sending` (the same picks as the Requests panel), `data.app.groups`,
`data.app.covered`.

| Intent | Arguments | Risk | What the core does |
|---|---|---|---|
| `monitor_open` | none | direct | Reads the list again and makes Sessions the base view (the sidebar's sandbox's most urgent session selected, its conversation read); an overlay over it closes. The top bar's GUI |
| `monitor_toggle` | none | direct | GUI (Sessions) or TUI (the terminals), whichever is not the base now; leaving deletes the history subscription |
| `monitor_refresh` | none | direct | Draws Sessions again (the core runs it when Leads only changes) |
| `monitor_expand` | `key` (the session shown), `id` | direct | Unfolds or folds a row of its conversation: a group of steps, a step's output, a long message |
| `monitor_earlier` | `key` | direct | 60 more rows, then the page before (`GET ...history?before=`) |
| `monitor_retry` | `key` | direct | Reads its newest page again after a failed read |
| `monitor_select`, `monitor_next`, `monitor_more` | `key` or `sandbox` / none / none | direct | View state: a session shown (by its key, or a sandbox's most urgent one: the sidebar's row in GUI mode; none, or one Leads only hides, is said in a notice), the next that needs you, the next page |
| `monitor_key` | `key` (`up`, `down`, `enter`, `type`), `text` | direct | The view's keys when none of its rows has the keyboard; N (`type`) from anywhere in it, and from the sidebar's rows while it is the base. The sidebar as the list: Up, Down and Enter give the keyboard to the sidebar's line of the session shown |
| `monitor_terminal`, `monitor_commits`, `monitor_files`, `monitor_worktrees` | `key` | direct | `thread_open` or `open_terminal` (spare pane; the pane that shows it, when one does), `commits_show` on its branch, `files_open` at its worktree, `worktrees_show` scoped to its sandbox (a thread: filtered to it) |
| `monitor_pick` | `key`, `step`, `option` | direct | The relay's `agent_pick`, only for a session the daemon lists as waiting and answerable |
| `monitor_attach` | `key` (the session shown) | direct | The core's file dialog (`Action::PickFiles`, from a press only); the file comes back through `on_files` and waits as a chip of that session |
| `monitor_commands` | `key` (the session shown) | direct | The composer's completion list: `GET /api/sandboxes/:name/commands` for that session's sandbox, once (the screen asks when the draft first starts with `/` and a partial name). One sandbox's list is held; the shown session in another sandbox reads that one's. Never on a timer, never from Luau. The answer's names are checked (`^[a-z0-9][a-z0-9:_-]{0,63}$`) and its descriptions cleaned (controls and invisible characters dropped, one line, 100 characters) before `detail.commands` (`{state = "loading" \| "ready" \| "none", items = { {name, desc} }}`); a 404 (a daemon without the route) or any failure is `none`: no list, nothing said |
| `monitor_attach_remove` | `key`, `id` | direct | Takes that file off the session's chips; the core forgets its path |
| `monitor_picture` | `key` (a ready preview's key) | direct | Opens that sent picture large in the `monitor-picture` dialog, read again from the sandbox (below). A key not among the previews of the session shown opens nothing |
| `monitor_picture_close` | none | direct | Closes the picture dialog; the large picture is forgotten |
| `monitor_say` | `key` (the session shown), `text` | press | Words alone, from Send or Return in the composer only (the core refuses any other origin): masked (`/api/voice/anonymise`), then `/api/chat/push {text, name, thread}` at once, no dialog. Refused with files attached, empty words, a session not shown, on a menu, ended or unreachable, under `data.app.covered` or a Jarvis proposal, or while its last words are on their way. A failure keeps the words in the box and says why (never the words) |
| `monitor_send` | `key`, `text?` | approval | The screen raises it when files are attached. Masked (`/api/voice/anonymise`), then ONE core dialog: the words in full, each attached file (local path, size, "look" reasons), the total, the session; a "look" file needs its box ticked. Send there: without files, `/api/chat/push {text, name, thread}`; with files, `core:uploads` (then each pasted picture's `paste-image`), then the push of the words followed by the daemon's paths. A failure pushes nothing |

**The composer's keys.** Return sends (the Send press: the same intent and
the same checks in Rust; words alone go at once, with files the dialog shows first); Shift+Return starts a new line; Cmd+Return
(Ctrl+Return) sends too. A closed composer, or no words and no file, sends
nothing. While the draft is `/` and a partial name (no space yet), the
skills and commands of the session's sandbox whose name starts with it,
then those that hold it, show above the box (8 rows at a time, the window
following the selection): Up and Down move, Tab or Return completes the
name followed by a space (and sends nothing), Escape closes the list for
that draft and keeps it, a click picks one; the keyboard stays in the box.
No match shows nothing.

**The rules.** Only a press (or Return in the composer) sends. The
target is always drawn next to Send. The composer is disabled while the
session waits on a question or a permission (typed words would land in its
menu). `monitor_pick` and `monitor_send` refuse while `data.app.covered` is
not false (which includes another view, such as Files, drawn over
Sessions) or a Jarvis proposal waits (`data.jarvis.pending`). Agent text is
drawn as text and Markdown, never as a control; an option sends its index.
Everything from the history is data too: a step row's press only folds
it, by its own id.
A permission prompt is answered in its terminal: sbxw does not see the
command.

**Attach.** A local path only comes from the core: the file dialog, files
dropped on Sessions (any part of it, while it is drawn), a picture pasted
while it shows (`on_files`); never from Luau or agent text. Files belong to
the session they were attached to; another session shows its own, a send
takes only its own. Attaching refuses in Rust in the composer's states
(`data.app.covered`, a Jarvis proposal waiting, a session waiting on a
menu, ended, or a sandbox not running). The guardrails are
`feat::files::drops`' (a secret-looking name, a `.ssh`/`.aws`/`.gnupg`
folder, more than 25 MB in all: "look", the dialog's box), an empty file or
one over 128 MB is refused (Send off and refused). "Do not ask again for
files I drop" never applies: words with files always get the dialog (the
core grants it to the files feature's pane drops only); words alone go
without one, from the press only (`monitor_say`). A file uploaded by a
send that stopped keeps its daemon path and goes with the next Send (the core
forgets a local path once uploaded). Names: cut in a chip, control and
direction characters as `?`; whole in the dialog, those characters written
out; the log gets counts and `what` lines without names.

**Pictures sent.** A prompt of the person's whose text holds the path of a
picture sbxw uploaded shows it small under the text (`image`, 180 x 120 pt
at most, inside the bubble at every width, with the small corner). Only
paths under `/tmp/sbxw-pastes/<name>` and `/tmp/sbxw-uploads/<n>/<name>`, a
plain name (no `/`, no `..`, not hidden, no control or invisible character)
ending in `.png`, `.jpg`, `.jpeg`, `.gif` or `.webp`, and only in the
person's prompts: a path in a reply, a step, a result, a question or another
session's message is never read (`monitor/pics.rs`). Read with the Files
view's route (`GET /api/sandboxes/:name/fs/file?path=..&max=..`, its 24 MB
cap), only for the session shown and the rows drawn, its newest 12 paths,
two reads at a time, each once; decoded by `crate::picture` and kept at 360
px. Another session selected, or the view left: every preview is forgotten
(`Action::Image` with no bytes). A picture gone, too large, not decodable or
a GIF (not decoded here) is one muted line ("Picture no longer in the
sandbox", "Picture too large to preview", "Picture cannot be previewed",
"GIF pictures are not previewed"), never a notice. A pasted picture's chip
shows its thumbnail (from the bytes in memory) until it is removed or sent;
a file attached by its path keeps the plain chip (the feature reads no
local path). Fixture: `fixtures/monitor/pictures.json`.

**A sent picture opened large.** A ready preview is pressable (a pointer
cursor, a hover, "Show the picture"); a muted line is not. The press is
`monitor_picture {key}`, the preview's own key: the path is looked up in
the previews' map (only paths found in the person's prompts of the
session shown), so a key not there, or any path, opens nothing. Refused
under `data.app.covered` or a Jarvis proposal. It opens the modal
`monitor-picture` (`screens/picture.luau`, shared with the Kanban's
`kanban-picture`, 1080 wide at most) and
reads the file again by the same route, decoded within 1600 px (the Files
view's preview bound) into `data.monitor_picture` (`{state = "loading" |
"ready" | "note", name, small = {key, w, h}, key?, w?, h?, note?}`). While
it loads, the small preview and "Loading the full picture…"; a failure,
the same muted lines as the previews, never a notice. Drawn: the picture
fitted to `data.app.window` inside the card, never larger than its
pixels; under it the file's name (cut and made safe as a chip's), its size
in pixels, and Close. Nothing else: no download, no copy, no other app.
The shared screen is told whose it is by one line its feature puts before
it (`local FEAT = "monitor"`, `PICTURE_SRC` in each feature): it reads only
that feature's view (`data.monitor_picture` or `data.kanban_picture`), and
its Close names only that feature's close intent; any other `FEAT` draws
one line and no control. An override goes by screen name
(`monitor-picture.luau`, `kanban-picture.luau`), as the export writes them.
One large picture at a time: forgotten on Close, when another opens,
another session is selected (the dialog closes) or the view is left.
Escape (and any close by the core) tells no feature: the feature forgets
it at its next call (a session report, an intent, an answer), which comes
within seconds while Sessions shows. A press on a preview selects no text;
a drag across the prompt over its previews still selects the texts.
Fixture: `fixtures/monitor/picture-note.json` (the dialog open on a failed
read, a long name).

### Overlays

`Slot::Overlay { title, icon }`: a full view over the pane area (the
pager and the panes); the rail, the sidebar, the top and status bars stay.
`open_panel` opens it, one at a time (another overlay replaces it);
`close_panel`, Escape (after any menu, dialog or modal), its × or its rail
entry pressed again close it. The core draws its header (icon, title,
"Esc closes", ×, key `overlay-close`); the element is `overlay-<screen>`.
It lies on a square, opaque ground of the window's floor, as big as it
(`overlay-ground`, one key for every overlay, no handler, no focus). The
ground fades in at the first open over the panes and out at the last close
(at once under reduced motion, `shell::calm`); the tile lands at once on it.
When an overlay replaces another (the Dashboard's conversation and Kanban,
Commits to Files) the ground stays and only the tile swaps, so no frame
shows the panes or the pager under it.
The terminals keep running underneath and are not resized (it is drawn
absolute over them; while an overlay or a base view is drawn, `App::panes_held`,
a terminal's room has no layout handler, `terminal::pane_held`). When the
panes show again, each shown terminal is fitted to its rect then: one resize
for each one whose room changed meanwhile (Leads only, pages, Tabs or Grid,
the sidebar, the window), none for the others; one sized by another window
whose room did not change stays scaled, unsent. None takes a key, a paste, a press, a drag or the wheel
while it shows (`App::terminal_may_take_keys` and the panes' handlers);
files dropped on it go to its feature's `on_files`. Up, Down and Enter, when
none of its controls has the keyboard, run its feature's `<screen>_key`
intent if it declares one. A popup of its own (a menu, a picker drawn by
the screen) gets Escape first: while its feature's `<screen>_ui.popup` is
true and its `<screen>_key` takes `escape`, Escape runs `<screen>_key {key:
"escape"}` and the view stays (the core's dialog, a modal, Jarvis's
proposal and the palette still come before it; a base view too). Opened while a base view is current, it goes
over that view, and closing it (Escape, its ×, its rail entry) comes back
to it.

### Base views

`Slot::Base { title, icon, open }`: a view of the pane area equal to the
terminals (Sessions is the one). One base is current: TUI, the terminals
(the pages, in Tabs or Grid), or GUI, it. The switch is the top bar's
(`topbar.luau`): `top-view-gui` runs the base's `open` (also from under an
overlay over it), `top-view-tui` its `<name>_toggle` while it is the base;
icons alone under the compact width, the words and the shortcut in the
tooltips. The pager keeps Tabs | Grid (`pager-view-tabs`, `-grid`), the
terminals' layouts, and is not drawn under the base; the base's header has
its title only (no switch, no ×). The base never changes the pages' layout
nor any terminal's size (drawn absolute, as an overlay). `open` is the
feature's intent (it reads its data, then `open_panel`); `close_panel` of
it goes back to the terminals; Escape never leaves it. The choice is kept
in the app's state file (`base_view`) and comes back at start, its `open`
run once the first lists and `data.sessions` are in.

Leads only, beside the switch (`top-lead`: the `leader` mark and its
state, "on" purple on its tint, "off" in `text` on the button's face; the
name "Leads only" is its tooltip's, `bar::LEAD_ON`, `LEAD_OFF`; disabled
while no session leads, with the same look dimmed and its help), is the `team_leads` intent, a view filter only (it never calls the
daemon; "lead mode" is a session's own state, the pane bar's name pill):
one state for both views (TUI: only the leaders' panes, the layout before
back when it goes off; GUI: only their sessions). A leader is a session
whose lead state is `leading` (`model::leading`). Kept in the state file
under its old key (`lead_mode`, so older files still load), restored at
start when a session still leads. `data.app.leads`: `on`, `can`, `leaders`.

The Kanban, after Leads only (`top-kanban`, the same pill: height, radius,
8 pt gap; the word "Dashboard" with no mark, `bar::KANBAN`; the `kanban`
mark alone in a compact bar, the words in its tooltip, which begins
"Dashboard"), is `kanban_toggle` (also ⌃⌥K / Alt+K and the palette's "Show
the Kanban"). Both buttons have a face at rest and a 1 pt edge in `border`,
as the sidebar header's New and Hide sandboxes (no `ghost`): they sit on the
bar's ground with nothing around them, beside the GUI | TUI switch's track.
At rest, the label in `text` on the face; lit (purple on its tint) only
while the Kanban is the screen drawn (`data.app.overlay.screen ==
"kanban"`), not while the Dashboard's conversation shows. A press opens the
Kanban overlay on the sandbox in context: in TUI the focused pane's
sandbox, else the selected sandbox (in GUI, the selected one), else the
last sandbox the Kanban showed, else All sandboxes. A press while it shows
closes it as Escape does: in TUI the focused terminal gets the keyboard
back, in GUI Sessions shows again. The width is `bar::modes_w`'s.

The gate: while it is the base, `App::panes_covered()` is true, so no
terminal takes a key, a paste, a press, a drop or the focus. `data.app.base`
is its screen name (null: the terminals). `data.app.covered` is computed in
one place (`App::covered`): the core's dialog, a modal, Jarvis's proposal,
the palette, or an overlay drawn over the base. An overlay drawn over it
reads `data.app.covered_top` instead (the same without its own overlay). Drops and pasted pictures on
it go to its feature's `on_files`, as an overlay's.

### mac

The virtual Mac (the web UI's Setup, Mac: `mac.js`;
`assets/terminal-mac/README.md`). Files: `src/feat/mac/` (`mod.rs`,
`tests.rs`), `screens/mac.luau`, `fixtures/mac/`, `scripts/demo-mac.sh`.
Report: `.sbxw-artifacts/desktop/BROWSER-MAC.md` in the main checkout.

**Screen.** `mac` (panel "Virtual Mac", 440 pt): not available on a host
that is not an Apple silicon Mac; else Install, or the VM's card (state,
guest ready, who holds the lease, release, ports) with Start / Resume /
Create and start, Open its window, Pause, Take it back, Shut down, Force off
(while stopping), Refresh (keys `mac-<action>`); the busy banner, the last
error; the requests waiting on the person, each with sbxw's sentence and, in
a block of its own labelled as the sandbox's words, its reason, and a button
to the Requests panel (`relay_open`); the guest's one-time setup while it is
not ready; the idle timers.

**Extras.** `extra-topbar-mac` ("Mac", on a host that can run it): green
running, amber when requests wait (with their count) or the guest setup is
unfinished, red after a failure, blue while busy.

**Data.** `mac`: `GET /api/mac`, the whole answer `{ok, mac}`, read again on
the `mac` event and every 10 s (the VM's state and the guest's readiness
change without an event).

**Intents.** `mac_open`, `mac_refresh`, `mac_up` (direct; creating a missing
VM goes through the core's dialog first: macOS is downloaded, several GB),
`mac_pause`, `mac_window` (terminal-mac shows the VM's own window: the live
view): direct. `mac_install`, `mac_stop`, `mac_force_off`, `mac_take_back`:
**Approval**, the core's dialog built from `data.mac`. The in-app live screen
is not ported: the daemon has no person-facing route for the guest's screen
and input (BROWSER-MAC.md says which it would need).
