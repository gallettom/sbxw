//! The icons a screen may name: a closed set, drawn by Rune from these SVG
//! bodies (16-unit view box, stroked in the element's colour). Glyphs the web
//! UI uses as text (■ ▶ ↺ ✕ ＋ ⇌) are drawn here as icons so every platform
//! font shows them the same.

use rune::Icon;

macro_rules! icons {
    ($($id:ident $name:literal $body:expr;)* @marks $($mid:ident $mname:literal $mview:literal $mbody:expr;)*) => {
        $(static $id: Icon = Icon { name: $name, view: 16.0, body: $body };)*
        $(static $mid: Icon = Icon { name: $mname, view: $mview, body: $mbody };)*
        pub static ALL: &[&Icon] = &[$(&$id,)* $(&$mid),*];
    };
}

// Bodies are concatenated at compile time so the stroke attributes stay in one place.
macro_rules! st {
    ($tag:literal, $attrs:literal) => {
        concat!("<", $tag, " ", $attrs, " fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>")
    };
}

icons! {
    PLAY "play" r#"<path d="M5 3.5v9l7-4.5z" fill="currentColor"/>"#;
    STOP "stop" r#"<rect x="4" y="4" width="8" height="8" rx="1" fill="currentColor"/>"#;
    RELOAD "reload" concat!(st!("path", r#"d="M13 8a5 5 0 1 1-1.5-3.6""#), st!("path", r#"d="M13 2.5v3h-3""#));
    PLUS "plus" concat!(st!("line", r#"x1="8" y1="3" x2="8" y2="13""#), st!("line", r#"x1="3" y1="8" x2="13" y2="8""#));
    CLOSE "close" concat!(st!("line", r#"x1="4" y1="4" x2="12" y2="12""#), st!("line", r#"x1="12" y1="4" x2="4" y2="12""#));
    TERMINAL "terminal" concat!(st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="2""#), st!("polyline", r#"points="4.5,6 6.5,8 4.5,10""#), st!("line", r#"x1="8" y1="10.5" x2="11" y2="10.5""#));
    CHEVRON_DOWN "chevron-down" st!("polyline", r#"points="4,6 8,10 12,6""#);
    CHEVRON_RIGHT "chevron-right" st!("polyline", r#"points="6,4 10,8 6,12""#);
    CHECK "check" st!("polyline", r#"points="3,8.5 6.5,12 13,4.5""#);
    WARNING "warning" concat!(st!("path", r#"d="M8 2 14.5 13.5h-13z""#), st!("line", r#"x1="8" y1="6.5" x2="8" y2="9.5""#), r#"<circle cx="8" cy="11.6" r="0.9" fill="currentColor"/>"#);
    INFO "info" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), st!("line", r#"x1="8" y1="7.5" x2="8" y2="11""#), r#"<circle cx="8" cy="5.2" r="0.9" fill="currentColor"/>"#);
    // A cog: eight square teeth round a ring and a hole (phase 3's spokes read as a sun).
    GEAR "gear" concat!(st!("path", r#"d="M12.69 6.57 L14.50 6.85 L14.50 9.15 L12.69 9.43 L12.33 10.30 L13.41 11.79 L11.79 13.41 L10.30 12.33 L9.43 12.69 L9.15 14.50 L6.85 14.50 L6.57 12.69 L5.70 12.33 L4.21 13.41 L2.59 11.79 L3.67 10.30 L3.31 9.43 L1.50 9.15 L1.50 6.85 L3.31 6.57 L3.67 5.70 L2.59 4.21 L4.21 2.59 L5.70 3.67 L6.57 3.31 L6.85 1.50 L9.15 1.50 L9.43 3.31 L10.30 3.67 L11.79 2.59 L13.41 4.21 L12.33 5.70z""#), st!("circle", r#"cx="8" cy="8" r="2""#));
    SEARCH "search" concat!(st!("circle", r#"cx="7" cy="7" r="4.5""#), st!("line", r#"x1="10.5" y1="10.5" x2="14" y2="14""#));
    FOLDER "folder" st!("path", r#"d="M1.5 4.5a1 1 0 0 1 1-1h3.5l1.5 1.5h6a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z""#);
    FILE "file" concat!(st!("path", r#"d="M4 1.5h5l3.5 3.5v9.5h-8.5z""#), st!("polyline", r#"points="9,1.5 9,5 12.5,5""#));
    FLAG "flag" concat!(st!("line", r#"x1="3.5" y1="14.5" x2="3.5" y2="2""#), st!("path", r#"d="M3.5 2.5h8.5l-2 3 2 3h-8.5""#));
    PORTS "ports" concat!(st!("polyline", r#"points="10,2.5 13,5 10,7.5""#), st!("line", r#"x1="3" y1="5" x2="13" y2="5""#), st!("polyline", r#"points="6,8.5 3,11 6,13.5""#), st!("line", r#"x1="13" y1="11" x2="3" y2="11""#));
    COPY "copy" concat!(st!("rect", r#"x="5" y="5" width="9" height="9" rx="1.5""#), st!("path", r#"d="M11 5V3a1 1 0 0 0-1-1H3a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h2""#));
    TRASH "trash" concat!(st!("path", r#"d="M2.5 4h11M6 4V2.5h4V4M4 4l.7 9.5h6.6L12 4""#));
    MORE "more" r#"<circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/>"#;
    COLUMNS "columns" concat!(st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="1.5""#), st!("line", r#"x1="8" y1="2.5" x2="8" y2="13.5""#));
    ROWS "rows" concat!(st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="1.5""#), st!("line", r#"x1="1.5" y1="8" x2="14.5" y2="8""#));
    GRID "grid" concat!(st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="1.5""#), st!("line", r#"x1="8" y1="2.5" x2="8" y2="13.5""#), st!("line", r#"x1="1.5" y1="8" x2="14.5" y2="8""#));
    EYE "eye" concat!(st!("path", r#"d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8s-2.4 4.5-6.5 4.5S1.5 8 1.5 8z""#), st!("circle", r#"cx="8" cy="8" r="2""#));
    SINGLE "single" st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="1.5""#);
    CHAT "chat" st!("path", r#"d="M2 3.5a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1H7l-3 2.5v-2.5H3a1 1 0 0 1-1-1z""#);
    MIC "mic" concat!(st!("rect", r#"x="5.5" y="1.5" width="5" height="8" rx="2.5""#), st!("path", r#"d="M3 7.5a5 5 0 0 0 10 0M8 12.5v2""#));
    SPEAKER "speaker" concat!(st!("path", r#"d="M2.5 6h2.5l3.5-3v10l-3.5-3h-2.5z""#), st!("path", r#"d="M11 5.5a3.5 3.5 0 0 1 0 5""#));
    SEND "send" concat!(st!("path", r#"d="M2 8l12-5.5-4.5 12-2.5-5z""#), st!("line", r#"x1="7" y1="9.5" x2="14" y2="2.5""#));
    SPARKLE "sparkle" st!("path", r#"d="M8 1.5c.6 3.3 1.9 5.2 5.5 6.5-3.6 1.3-4.9 3.2-5.5 6.5-.6-3.3-1.9-5.2-5.5-6.5 3.6-1.3 4.9-3.2 5.5-6.5z""#);
    // The status bar's: a chip with its pins, a coin, a question in a ring.
    CPU "cpu" concat!(st!("rect", r#"x="4" y="4" width="8" height="8" rx="1.5""#), st!("path", r#"d="M6.5 1.5v2.5M9.5 1.5v2.5M6.5 12v2.5M9.5 12v2.5M1.5 6.5h2.5M1.5 9.5h2.5M12 6.5h2.5M12 9.5h2.5""#));
    COIN "coin" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), st!("path", r#"d="M10 5.8c-.4-.6-1.1-.9-2-.9-1.2 0-2 .6-2 1.5 0 2 4 1.1 4 3.2 0 .9-.9 1.5-2 1.5-.9 0-1.7-.4-2.1-1M8 3.8v1.1M8 11.1v1.1""#));
    HELP "help" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), st!("path", r#"d="M6.2 6.2a1.9 1.9 0 0 1 3.7.6c0 1.3-1.9 1.6-1.9 2.8""#), r#"<circle cx="8" cy="11.5" r="0.9" fill="currentColor"/>"#);
    // The theme switch's: a crescent (Dark), a disc half filled (Graphite).
    MOON "moon" st!("path", r#"d="M13.5 9.6A5.75 5.75 0 1 1 6.4 2.5a4.6 4.6 0 0 0 7.1 7.1z""#);
    APPEARANCE "appearance" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), r#"<path d="M8 1.75a6.25 6.25 0 0 1 0 12.5z" fill="currentColor"/>"#);
    // A worktree: a branch off the main line.
    BRANCH "branch" concat!(st!("circle", r#"cx="4.5" cy="3.5" r="1.5""#), st!("circle", r#"cx="4.5" cy="12.5" r="1.5""#), st!("circle", r#"cx="11.5" cy="5" r="1.5""#), st!("path", r#"d="M4.5 5v6M11.5 6.5c0 3-7 2.5-7 4.5""#));
    LINK "link" concat!(st!("path", r#"d="M6.5 9.5l3-3""#), st!("path", r#"d="M7.5 4.5l1-1a2.5 2.5 0 0 1 3.5 3.5l-1 1M8.5 11.5l-1 1a2.5 2.5 0 0 1-3.5-3.5l1-1""#));
    // One mark per meaning, the same in the rail, the pane bars, the menus,
    // the panels and the palette: the browser a globe; remote control a
    // screen casting; the environment file a key; the team people; a
    // sandbox's threads one session forking into several (the worktree's
    // `branch` is the same family); network requests a shield; a shell a
    // prompt; the agents' questions a bubble with a question mark; Jarvis a
    // voice in a ring (the agent keeps the sparkle).
    // Commit history: a clock face with the arrow going back round it.
    HISTORY "history" concat!(st!("path", r#"d="M2.5 8a5.5 5.5 0 1 0 1.6-3.9""#), st!("polyline", r#"points="2.5,2.5 2.5,5.5 5.5,5.5""#), st!("polyline", r#"points="8,5 8,8 10.25,9.5""#));
    // The virtual Mac: a desktop screen on its stand (not Remote's casting screen).
    MONITOR "monitor" concat!(st!("rect", r#"x="1.5" y="2" width="13" height="9" rx="1.5""#), st!("path", r#"d="M8 11v3M5 14.25h6""#));
    GLOBE "globe" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), st!("path", r#"d="M8 1.75c-2.6 2.6-2.6 9.9 0 12.5M8 1.75c2.6 2.6 2.6 9.9 0 12.5M1.75 8h12.5""#));
    REMOTE "remote" concat!(st!("path", r#"d="M1.75 5.5V3.75a1 1 0 0 1 1-1h10.5a1 1 0 0 1 1 1v8.5a1 1 0 0 1-1 1H10""#), st!("path", r#"d="M1.75 8.5a5 5 0 0 1 5 5M1.75 11a2.5 2.5 0 0 1 2.5 2.5""#), r#"<circle cx="2" cy="13.4" r="0.9" fill="currentColor"/>"#);
    KEY "key" concat!(st!("circle", r#"cx="4.75" cy="8" r="2.75""#), st!("path", r#"d="M7.5 8h7M12 8v2.5M14.25 8v2""#));
    PEOPLE "people" concat!(st!("circle", r#"cx="6" cy="5.25" r="2.25""#), st!("path", r#"d="M1.75 13.75c0-2.6 1.9-4.25 4.25-4.25s4.25 1.65 4.25 4.25""#), st!("path", r#"d="M10.25 3.25a2 2 0 0 1 0 4M11.75 9.6c1.5.5 2.5 1.9 2.5 4.15""#));
    THREADS "threads" concat!(st!("circle", r#"cx="8" cy="3" r="1.5""#), st!("circle", r#"cx="3.5" cy="13" r="1.5""#), st!("circle", r#"cx="8" cy="13" r="1.5""#), st!("circle", r#"cx="12.5" cy="13" r="1.5""#), st!("path", r#"d="M8 4.5v7M8 6.5c0 2.5-4.5 2.2-4.5 5M8 6.5c0 2.5 4.5 2.2 4.5 5""#));
    SHIELD "shield" st!("path", r#"d="M8 1.75l5.25 2v4c0 3.2-2.2 5.4-5.25 6.5-3.05-1.1-5.25-3.3-5.25-6.5v-4z""#);
    PROMPT "prompt" concat!(st!("polyline", r#"points="2.5,4 6.5,8 2.5,12""#), st!("line", r#"x1="8.5" y1="12.25" x2="13.5" y2="12.25""#));
    // A request: Help's ring and question mark, heavier (2.0 against the set's 1.7) and upright:
    // the hook a half circle on x = 8, the stem under it vertical on x = 8, the dot on x = 8 and
    // larger. Outline only, so the ground shows through; nothing is filled but the dot.
    ASK "ask" concat!(
        r#"<circle cx="8" cy="8" r="6.25" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
        r#"<path d="M6.4 6.1a1.6 1.6 0 0 1 3.2 0c0 1.05-1.6 1.15-1.6 2.1v0.4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
        r#"<circle cx="8" cy="11.3" r="1.05" fill="currentColor"/>"#
    );
    JARVIS "jarvis" concat!(st!("circle", r#"cx="8" cy="8" r="6.25""#), st!("path", r#"d="M5.25 7v2M8 5v6M10.75 6.25v3.5""#));
    // The sbxw mark's prompt (the app icon's green ">", packaging/make-icon.py),
    // heavier than the set so it holds at 14 pt; the top bar draws it on the
    // icon's dark tile with the blue cursor beside it (topbar.luau).
    LOGO_PROMPT "logo-prompt" r#"<polyline points="4.5,3.5 9,8 4.5,12.5" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    // The top bar's mark (topbar.luau): the same prompt flush left in its
    // box and heavier, drawn at 28 pt with the blue cursor beside it.
    LOGO_MARK "logo-mark" r#"<polyline points="1.6,3 7.4,8 1.6,13" fill="none" stroke="currentColor" stroke-width="2.0" stroke-linecap="round" stroke-linejoin="round"/>"#;
    // Team leads (the rail, the pager's mark, the palette): a crown over one
    // person, so it says "the one who leads", not the team's `people` that
    // the pane bar's Team uses. Filled crown, so it holds at 14 pt.
    LEADER "leader" concat!(r#"<path d="M4.25 5 3.75 1.25 6.25 3 8 0.75 9.75 3 12.25 1.25 11.75 5z" fill="currentColor"/>"#, st!("circle", r#"cx="8" cy="8" r="1.9""#), st!("path", r#"d="M3.25 15.25c0-2.2 2.1-3.5 4.75-3.5s4.75 1.3 4.75 3.5""#));
    // A keyword pill: a rounded label with a dot (keyword pills, emphasis.rs).
    TAG "tag" concat!(st!("rect", r#"x="1.75" y="4.75" width="12.5" height="6.5" rx="3.25""#), st!("line", r#"x1="5.5" y1="8" x2="10.5" y2="8""#));
    // The Board (the rail's activity zone, its overlay): two speech bubbles
    // answering each other, one from the left and one from the right (a
    // conversation, not the agents' single question bubble or the Monitor's list).
    BOARD "board" concat!(st!("path", r#"d="M1.75 3.25a1 1 0 0 1 1-1h6.5a1 1 0 0 1 1 1v3.5a1 1 0 0 1-1 1H4.5l-2.75 2z""#), st!("path", r#"d="M14.25 9.25a1 1 0 0 0-1-1h-6.5a1 1 0 0 0-1 1v3a1 1 0 0 0 1 1h4.75l2.75 2z""#));
    // The configure zone's views out of Setup, one mark each wherever it
    // shows: MCP servers a plug (a connector, not the network's shield);
    // Skills an open book (not the agent's sparkle, the team's people or
    // Jarvis's ring); Kits a packed box.
    PLUG "plug" concat!(st!("path", r#"d="M5.5 1.75v3M10.5 1.75v3""#), st!("path", r#"d="M3.5 4.75h9v2.5a4.5 4.5 0 0 1-9 0z""#), st!("path", r#"d="M8 11.75v2.5""#));
    BOOK "book" concat!(st!("path", r#"d="M8 4.25C6.5 3 4.5 2.75 1.75 2.75v9.5c2.75 0 4.75.25 6.25 1.5 1.5-1.25 3.5-1.5 6.25-1.5v-9.5C11.5 2.75 9.5 3 8 4.25z""#), st!("line", r#"x1="8" y1="4.25" x2="8" y2="13.75""#));
    BOX "box" concat!(st!("path", r#"d="M8 1.75l6 3v6.5l-6 3-6-3v-6.5z""#), st!("path", r#"d="M2 4.75l6 3 6-3M8 7.75v6.5""#));
    // The Monitor (the rail's activity zone, its overlay): a list of
    // sessions, the first one's dot filled (the one that needs you).
    INBOX "inbox" concat!(r#"<circle cx="3.25" cy="4" r="1.75" fill="currentColor"/>"#, st!("circle", r#"cx="3.25" cy="8.5" r="1""#), st!("circle", r#"cx="3.25" cy="12.5" r="1""#), st!("line", r#"x1="6.75" y1="4" x2="14.25" y2="4""#), st!("line", r#"x1="6.75" y1="8.5" x2="14.25" y2="8.5""#), st!("line", r#"x1="6.75" y1="12.5" x2="11.75" y2="12.5""#));
    // Canvas (the rail's browse zone, its overlay): a surface with two
    // pictures on it, one of them pinned. Its tools: a pointer (select), a
    // map pin, a sticky note with a folded corner, a picture; zoom out, fit.
    CANVAS "canvas" concat!(st!("rect", r#"x="1.5" y="2.5" width="13" height="11" rx="1.5""#), st!("rect", r#"x="3.75" y="5" width="4.5" height="3.5" rx="0.5""#), st!("rect", r#"x="9" y="7.5" width="3.5" height="3.75" rx="0.5""#), r#"<circle cx="6" cy="5" r="1.1" fill="currentColor"/>"#);
    POINTER "pointer" st!("path", r#"d="M4 2.5l8.5 5.75-3.75.75 2.25 4.25-1.75.9-2.25-4.25L4 12.5z""#);
    PIN "pin" concat!(st!("path", r#"d="M8 14.5s-4.25-4.5-4.25-7.5a4.25 4.25 0 0 1 8.5 0c0 3-4.25 7.5-4.25 7.5z""#), st!("circle", r#"cx="8" cy="7" r="1.5""#));
    NOTE "note" concat!(st!("path", r#"d="M2.5 2.5h11v7.5l-3.5 3.5h-7.5z""#), st!("path", r#"d="M13.5 10h-3.5v3.5""#));
    IMAGE "image" concat!(st!("rect", r#"x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5""#), st!("path", r#"d="M2 12l4-4 3 3 2-2 3 3""#), r#"<circle cx="10.75" cy="5.75" r="1.1" fill="currentColor"/>"#);
    MINUS "minus" st!("line", r#"x1="3" y1="8" x2="13" y2="8""#);
    FIT "fit" concat!(st!("polyline", r#"points="2,5.5 2,2 5.5,2""#), st!("polyline", r#"points="10.5,2 14,2 14,5.5""#), st!("polyline", r#"points="14,10.5 14,14 10.5,14""#), st!("polyline", r#"points="5.5,14 2,14 2,10.5""#));
    // The Kanban (the top bar's button): three columns of cards, hung from
    // one top line, each shorter than the one before (work moving right).
    // A window with an arrow leaving its corner: "move this page to a new window" (the pager).
    DETACH "detach" concat!(st!("path", r#"d="M7 2.5H3a1 1 0 0 0-1 1v9.5a1 1 0 0 0 1 1h9.5a1 1 0 0 0 1-1V9""#), st!("polyline", r#"points="9.5,2 14,2 14,6.5""#), st!("line", r#"x1="14" y1="2" x2="7.5" y2="8.5""#));
    KANBAN "kanban" concat!(st!("rect", r#"x="1.75" y="2.25" width="3.5" height="11.5" rx="1""#), st!("rect", r#"x="6.25" y="2.25" width="3.5" height="8" rx="1""#), st!("rect", r#"x="10.75" y="2.25" width="3.5" height="5" rx="1""#));
    // An arrow down onto an open tray: "download" (the Files explorer's buttons).
    DOWNLOAD "download" concat!(st!("line", r#"x1="8" y1="2" x2="8" y2="10""#), st!("polyline", r#"points="4.5,6.5 8,10 11.5,6.5""#), st!("path", r#"d="M2.5 10.5v2a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-2""#));
    @marks
    // The provider marks (Setup's Accounts, the platform each account goes
    // through): the one place their drawings live in the desktop app. Copied
    // unchanged (path data, colours, gradients; the root's paint moved onto a
    // group, the title dropped; 24-unit view box) from the npm package
    // @lobehub/icons-static-svg 1.107.0 (MIT licence for the package;
    // https://github.com/lobehub/lobe-icons). The marks themselves are
    // trademarks of their owners (Anthropic, Amazon Web Services, Google,
    // OpenAI); the package's licence does not grant trademark rights. Colour
    // variants where one exists (Rune draws a body with its own colours as
    // full SVG, its `currentColor` parts in the element's colour): claude,
    // aws, google-cloud, google-gemini; the plain one in the element's colour
    // for anthropic and openai. The gateway has no brand: sbxw's own glyph,
    // an arch with a way through it, in the set's style.
    MARK_CLAUDE "mark-claude" 24.0 r##"<path d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z" fill="#D97757" fill-rule="nonzero"/>"##;
    MARK_ANTHROPIC "mark-anthropic" 24.0 r##"<g fill="currentColor" fill-rule="evenodd"><path d="M13.827 3.52h3.603L24 20h-3.603l-6.57-16.48zm-7.258 0h3.767L16.906 20h-3.674l-1.343-3.461H5.017l-1.344 3.46H0L6.57 3.522zm4.132 9.959L8.453 7.687 6.205 13.48H10.7z"/></g>"##;
    MARK_AWS "mark-aws" 24.0 r##"<g fill="currentColor" fill-rule="evenodd"><path d="M6.763 11.212c0 .296.032.535.088.71.064.176.144.368.256.576.04.063.056.127.056.183 0 .08-.048.16-.152.24l-.503.335a.383.383 0 01-.208.072c-.08 0-.16-.04-.239-.112a2.47 2.47 0 01-.287-.375 6.18 6.18 0 01-.248-.471c-.622.734-1.405 1.101-2.347 1.101-.67 0-1.205-.191-1.596-.574-.39-.384-.59-.894-.59-1.533 0-.678.24-1.23.726-1.644.487-.415 1.133-.623 1.955-.623.272 0 .551.024.846.064.296.04.6.104.918.176v-.583c0-.607-.127-1.03-.375-1.277-.255-.248-.686-.367-1.3-.367-.28 0-.568.031-.863.103-.295.072-.583.16-.862.272a2.4 2.4 0 01-.28.104.488.488 0 01-.127.023c-.112 0-.168-.08-.168-.247v-.391c0-.128.016-.224.056-.28a.597.597 0 01.224-.167 4.577 4.577 0 011.005-.36 4.84 4.84 0 011.246-.151c.95 0 1.644.216 2.091.647.44.43.662 1.085.662 1.963v2.586h.016zm-3.24 1.214c.263 0 .534-.048.822-.144a1.78 1.78 0 00.758-.51 1.27 1.27 0 00.272-.512c.047-.191.08-.423.08-.694v-.335a6.66 6.66 0 00-.735-.136 6.02 6.02 0 00-.75-.048c-.535 0-.926.104-1.19.32-.263.215-.39.518-.39.917 0 .375.095.655.295.846.191.2.47.296.838.296zm6.41.862c-.144 0-.24-.024-.304-.08-.064-.048-.12-.16-.168-.311L7.586 6.726a1.398 1.398 0 01-.072-.32c0-.128.064-.2.191-.2h.783c.151 0 .255.025.31.08.065.048.113.16.16.312l1.342 5.284 1.245-5.284c.04-.16.088-.264.151-.312a.549.549 0 01.32-.08h.638c.152 0 .256.025.32.08.063.048.12.16.151.312l1.261 5.348 1.381-5.348c.048-.16.104-.264.16-.312a.52.52 0 01.311-.08h.743c.127 0 .2.065.2.2 0 .04-.009.08-.017.128a1.137 1.137 0 01-.056.2l-1.923 6.17c-.048.16-.104.263-.168.311a.51.51 0 01-.303.08h-.687c-.15 0-.255-.024-.32-.08-.063-.056-.119-.16-.15-.32L12.32 7.747l-1.23 5.14c-.04.16-.087.264-.15.32-.065.056-.177.08-.32.08l-.686.001zm10.256.215c-.415 0-.83-.048-1.229-.143-.399-.096-.71-.2-.918-.32-.128-.071-.215-.151-.247-.223a.563.563 0 01-.048-.224v-.407c0-.167.064-.247.183-.247.048 0 .096.008.144.024.048.016.12.048.2.08.271.12.566.215.878.279.32.064.63.096.95.096.502 0 .894-.088 1.165-.264a.86.86 0 00.415-.758.777.777 0 00-.215-.559c-.144-.151-.416-.287-.807-.415l-1.157-.36c-.583-.183-1.014-.454-1.277-.813a1.902 1.902 0 01-.4-1.158c0-.335.073-.63.216-.886.144-.255.335-.479.575-.654.24-.184.51-.32.83-.415.32-.096.655-.136 1.006-.136.175 0 .36.008.535.032.183.024.35.056.518.088.16.04.312.08.455.127.144.048.256.096.336.144a.69.69 0 01.24.2.43.43 0 01.071.263v.375c0 .168-.064.256-.184.256a.83.83 0 01-.303-.096 3.652 3.652 0 00-1.532-.311c-.455 0-.815.071-1.062.223-.248.152-.375.383-.375.71 0 .224.08.416.24.567.16.152.454.304.877.44l1.134.358c.574.184.99.44 1.237.767.247.327.367.702.367 1.117 0 .343-.072.655-.207.926a2.157 2.157 0 01-.583.703c-.248.2-.543.343-.886.447-.36.111-.734.167-1.142.167z"/><path d="M.378 15.475c3.384 1.963 7.56 3.153 11.877 3.153 2.914 0 6.114-.607 9.06-1.852.44-.2.814.287.383.607-2.626 1.94-6.442 2.969-9.722 2.969-4.598 0-8.74-1.7-11.87-4.526-.247-.223-.024-.527.272-.351zm23.531-.2c.287.36-.08 2.826-1.485 4.007-.215.184-.423.088-.327-.151l.175-.439c.343-.88.802-2.198.52-2.555-.336-.43-2.22-.207-3.074-.103-.255.032-.295-.192-.063-.36 1.5-1.053 3.967-.75 4.254-.399z" fill="#F90"/></g>"##;
    MARK_GOOGLE_CLOUD "mark-google-cloud" 24.0 r##"<path d="M15.961 7.327l2.086-2.086.14-.879C14.384.905 8.34 1.297 4.913 5.18A9.643 9.643 0 002.88 8.991l.747-.105 4.172-.688.322-.33c1.856-2.038 4.994-2.312 7.137-.578l.703.037z" fill="#EA4335"/><path d="M21.02 8.93a9.399 9.399 0 00-2.834-4.568L15.258 7.29a5.204 5.204 0 011.91 4.129v.52a2.606 2.606 0 012.607 2.605c0 1.44-1.167 2.577-2.606 2.577h-5.22l-.512.556v3.126l.513.49h5.219c3.743.03 6.802-2.952 6.83-6.695a6.778 6.778 0 00-2.98-5.668z" fill="#4285F4"/><path d="M6.738 21.293h5.212v-4.172H6.738c-.371 0-.731-.08-1.069-.234l-.74.227-2.1 2.086-.183.71a6.763 6.763 0 004.092 1.383z" fill="#34A853"/><path d="M6.738 7.759A6.778 6.778 0 002.646 19.91l3.023-3.023a2.606 2.606 0 113.448-3.448l3.023-3.023a6.771 6.771 0 00-5.402-2.657z" fill="#FBBC05"/>"##;
    MARK_OPENAI "mark-openai" 24.0 r##"<g fill="currentColor" fill-rule="evenodd"><path d="M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z"/></g>"##;
    MARK_GOOGLE_GEMINI "mark-google-gemini" 24.0 r##"<path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="#3186FF"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-0-_R_0_)"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-1-_R_0_)"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-2-_R_0_)"/><defs><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-0-_R_0_" x1="7" x2="11" y1="15.5" y2="12"><stop stop-color="#08B962"/><stop offset="1" stop-color="#08B962" stop-opacity="0"/></linearGradient><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-1-_R_0_" x1="8" x2="11.5" y1="5.5" y2="11"><stop stop-color="#F94543"/><stop offset="1" stop-color="#F94543" stop-opacity="0"/></linearGradient><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-2-_R_0_" x1="3.5" x2="17.5" y1="13.5" y2="12"><stop stop-color="#FABC12"/><stop offset=".46" stop-color="#FABC12" stop-opacity="0"/></linearGradient></defs>"##;
    MARK_GATEWAY "mark-gateway" 16.0 concat!(st!("path", r#"d="M2.5 14V7.5a5.5 5.5 0 0 1 11 0V14""#), st!("path", r#"d="M1.5 14h13M5 10.5h5.5M8.5 8.5l2 2-2 2""#));
}

pub fn get(name: &str) -> Option<&'static Icon> {
    ALL.iter().copied().find(|i| i.name == name)
}

pub fn exists(name: &str) -> bool {
    get(name).is_some()
}

pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|i| i.name).collect()
}

#[cfg(test)]
mod tests {
    /// The request sign (`ask`): an outline (a ring and a stroked mark,
    /// nothing filled but the dot), upright (the hook's extent, the stem's
    /// end and the dot on one x, the ring's centre), and told apart from
    /// Help's ring by a heavier stroke.
    #[test]
    fn ask_is_an_upright_outline_heavier_than_help() {
        let (ask, help) = (super::get("ask").unwrap().body, super::get("help").unwrap().body);
        let attr = |el: &str, a: &str| -> Option<f32> {
            let at = el.find(&format!(" {a}=\""))? + a.len() + 3;
            el[at..].split('"').next()?.parse().ok()
        };
        let els: Vec<&str> = ask.split('<').filter(|e| !e.trim().is_empty()).collect();
        let filled: Vec<&&str> = els.iter().filter(|e| e.contains(r#"fill="currentColor""#)).collect();
        assert_eq!(filled.len(), 1, "only the dot is filled: {ask}");
        assert!(filled[0].starts_with("circle"), "the filled part is the dot");
        let dot_x = attr(filled[0], "cx").unwrap();
        let ring = els.iter().find(|e| e.starts_with("circle") && e.contains(r#"fill="none""#)).expect("a ring");
        assert_eq!(attr(ring, "cx"), Some(8.0));
        // The hook: M x y, a r r 0 0 1 dx 0 (a half circle, flat ends), c ... dx dy, v dy.
        let path = els.iter().find(|e| e.starts_with("path")).expect("the mark");
        let d = path.split("d=\"").nth(1).unwrap().split('"').next().unwrap();
        let n: Vec<f32> = d.replace(['M', 'a', 'c', 'v'], " ").replace('-', " -").split([' ', ',']).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect();
        let (x0, r, dx, dy) = (n[0], n[2], n[7], n[8]);
        assert!(dy.abs() < 1e-3, "the hook's ends are level (it does not tilt): {d}");
        assert!((dx - 2.0 * r).abs() < 1e-3, "the hook is a half circle: {d}");
        let hook_x = x0 + dx / 2.0;
        let (c1x, c2x, ex) = (x0 + dx + n[9], x0 + dx + n[11], x0 + dx + n[13]);
        assert!((c2x - ex).abs() < 1e-3, "the stem leaves the curve vertically: {d}");
        assert!(c1x >= x0 + dx - 1e-3, "the curve starts down the hook's right side: {d}");
        for (what, x) in [("hook", hook_x), ("stem", ex), ("dot", dot_x)] {
            assert!((x - 8.0).abs() < 0.05, "the {what} sits at x {x}, not on the ring's centre 8: {d}");
        }
        let w = |b: &str| attr(b, "stroke-width").unwrap();
        assert!(w(ask) > w(help), "ask is heavier than help");
        assert_ne!(ask, help);
    }

    #[test]
    fn every_icon_is_documented() {
        let doc = include_str!("../docs/screens.md");
        for n in super::names() {
            assert!(doc.contains(&format!("`{n}`")), "docs/screens.md does not list the icon {n}");
        }
    }
}
