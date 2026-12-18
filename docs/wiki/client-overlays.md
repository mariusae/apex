# Pickers and Overlays

Besides acme's tiled windows, the apex client draws a set of short-lived overlays. They are list pickers and one-line fields that take the keyboard for a moment and then go away. There are seven of them: the windows' menu (⌘⇧A, ⌘P), the finder across all tabs (⌘⇧O), ⌘O quick open, the ⌘P command palette, ^F inline file-name completion, the editing and folder picker on a window tag's head, and the folder picker under the title bar's working-directory crumbs. The session selector (⌘T) is built from the same parts but belongs on [Sessions, Tabs and Window Chrome](client-chrome.md).

None of these overlays is replicated state. Each is an `Option<…>` field on the `Acme` app (see [The UI Client](client.md)), and none of them shows up in the log until the user picks something. A pick then goes through the normal paths: a `Proposal::Goto`, `Acme::goto`, `Acme::execute` (B2), `apex_server::perform` with `SetPath`/`Set` (the key `label`), or a `cd`. Some overlays get their contents from the host. Quick open streams results from a find job, and the folder pickers and ^F use the server's `candidates` listing. That way a remote session's file system is listed where it lives (see [The Server](server.md) and [The Attach Protocol](attach-protocol.md)). Mouse and keyboard handling outside the overlays is covered on [Mouse, Keyboard and Look](client-input.md).

## The overlays at a glance

| Overlay | Opened by | State field / type | Items come from | Matcher | A pick does |
|---|---|---|---|---|---|
| Windows' menu | ⌘⇧A (`Windows`), the sidebar foot's chevron | `finder: Option<Finder>`, `menu: Some(Menu)` | this session's open windows, latest used first; the other sessions, one row each by name; this session's recently closed windows; when typed in, the sections of the window with the keys | `apex_core::fuzzy` (via `finder::score`) | goes to an open window; switches to a session (`switch_to`, or `switch_to_url` for one not open); opens a closed window again (`Acme::reopen`); or leads on to ⌘⇧O or ⌘O |
| Finder, all tabs | ⌘⇧O (`GotoAll`) | same field, `menu: None` | every tab's replica (the current one and parked ones): open windows in layout order, plus windows closed lately; this session's windows' sections | same | `Proposal::Goto` by window id or path, switching tab first if needed |
| Quick open | ⌘O (`OpenPath`) | `quick: Option<QuickOpen>` | host-side `find::Job` walk of the session's cwd | `apex_core::fuzzy`, run on the host | `Acme::goto` on the file, or the folder with its slash |
| Command palette | ⌘P (`Commands`) | `commands: Option<Commands>` | `Acme::rows_for`: tag words, rule verbs, the window's own words, recent execs, apex's words that apply (`words::WORDS`) | `apex_core::fuzzy` (through `commands::rows`) | `Acme::execute` as B2 in the target window |
| ^F completion | ^F or Insert in text | `completion: Option<Completion>` | `Server::candidates` for the fragment | prefix (`starts_with`) | replaces the name, adding `/` after a folder or a space after a file |
| Tag field | double-click on path or label | `tag_edit: Option<TagEdit>` | none | none | `Proposal::SetPath` / `Set` (the key `label`) |
| Tag path picker | click on a folder or name in the tag | `picker: Option<tagedit::Picker>` | associated windows plus `candidates` folder listing | `apex_core::fuzzy` | goto window or entry; ⌥↩ replaces in place |
| cwd picker | click on a title-bar crumb | `cwd_picker: Option<CwdPicker>` | `candidates` listing, folders only | `apex_core::fuzzy` | `Acme::cd` |

The key bindings are rows of `keys::KEYS` (`shell::bindings` makes gpui's from it): `cmd-o` → `Act::OpenPath`, `cmd-shift-a` → `Act::Windows`, `cmd-shift-o` → `Act::GotoAll`, `cmd-p` → `Act::Commands`. None of the four is a word, so each is an action of its own (`shell::OpenPath` and so on), and `main.rs` connects them to `open_quick`, `open_windows_menu`, `open_finder` and `open_commands`. Their menu items are Go ▸ Windows…, Go ▸ All Sessions' Windows…, File ▸ Open… and Edit ▸ Run a Command…. ⌘P once opened a finder of its own over this session (`Goto`); that action and the key are both gone. There was also a list of what waits (⌘⇧J, `waiting.rs`); it is gone too, and the sidebar is where what waits is shown (see [Sessions, Tabs and Window Chrome](client-chrome.md)).

Sources: [shell.rs:270](crates/apex-client/src/shell.rs#L270), [shell.rs:307-309](crates/apex-client/src/shell.rs#L307-L309), [main.rs:167-176](crates/apex-client/src/main.rs#L167-L176), [finder.rs:1-18](crates/apex-client/src/finder.rs#L1-L18)

## Shared building blocks

```mermaid
flowchart TD
    LE["field::LineEdit"] --> FV["field::field_view"]
    FV --> F["Finder"]
    FV --> Q["QuickOpen"]
    FV --> C["Commands"]
    FV --> T["TagEdit"]
    FV --> CW["CwdPicker"]
    LE --> P["tagedit::Picker (typed into the tag)"]
    PAL["shell::palette_place / palette_panel / palette_field / palette_row"] --> F
    PAL --> Q
    PAL --> C
    CH["shell::chosen"] --> PAL
    CH --> P
    CH --> CW
    CH --> CO["Completion"]
    FZ["apex_core::fuzzy"] --> F
    FZ --> P
    FZ --> CW
    FZ --> HOST["find::Job on the host"]
    HOST --> Q
    CAND["Server::candidates"] --> P
    CAND --> CW
    CAND --> CO
```

### The one-line field: `LineEdit`

`field::LineEdit` is the text field used by every overlay. It holds a `String`, a `cursor` and an optional `anchor` (both counted in characters, not bytes), plus an undo stack of `(text, cursor)` pairs capped at 64 ([field.rs:10-18](crates/apex-client/src/field.rs#L10-L18), [field.rs:81-86](crates/apex-client/src/field.rs#L81-L86)). Because it implements `Deref<Target = str>`, callers can use `filter.trim()` and `filter.is_empty()` directly.

`LineEdit::key(key, ch, mods) -> Edited` is the editing state machine. It handles the keys a Mac text field answers:

- arrows: shift extends the selection, ⌥ moves by words, ⌘ moves to the ends;
- home and end;
- backspace (⌥ deletes a word, ⌘ deletes to the start) and forward delete;
- the emacs control keys ^A ^E ^B ^F ^D ^H ^U ^W ^K;
- any printable character, as long as ⌘ is not held.

It returns `Changed`, `Moved` or `No` ([field.rs:202-312](crates/apex-client/src/field.rs#L202-L312)). Each overlay's key handler relies on this result: `Changed` re-filters and usually resets the cursor to 0, `Moved` only redraws, and `No` lets the key fall through. Word boundaries are alphanumerics plus `_` ([field.rs:136-164](crates/apex-client/src/field.rs#L136-L164)).

`field_view(e, caret_on, hint, active)` draws the field. It splits the text at the cursor and the selection ends, gives the selected span the `field_sel` background, puts a 1.5 px caret at the cursor, and shows the dimmed hint when the field is empty ([field.rs:315-349](crates/apex-client/src/field.rs#L315-L349)).

### The palette look and the "chosen" row

Three overlays (the finder, quick open and the command palette) plus the session selector are drawn as the windows' menu is: one chrome, one width. `palette_place` puts the panel across a translucent scrim (`veil()`), 30% of the way down the window. `palette_panel` is a popover's card (`shell::popover`), `PICKER_W` (360 px) wide. `palette_field` is a 38 px search row with a magnifying glass. `palette_row` is a popover's row (`popover_row`, 26 px) ([shell.rs:708-790](crates/apex-client/src/shell.rs#L708-L790)).

The anchored pickers (tag path, cwd and ^F) build their own panels, but all of them use `shell::chosen` to mark the selected row. `chosen` colours the row by the mouse button whose action it stands for. `Act::Exec` uses B2's sweep colours and is used by the command palette and the B4 menu. `Act::Look` uses B3's and is used by the finder, quick open and the pickers. In both cases a small bar is drawn at the row's left ([shell.rs:765-790](crates/apex-client/src/shell.rs#L765-L790)).

Every panel also adds `self.overlay_mark()`. This is a zero-size canvas that records the panel's bounds, with a margin for its shadow, in `overlay_bounds` for the current frame (`overlay_mark_by` takes the margin; the default is 18 px; [app.rs:1144-1164](crates/apex-client/src/app.rs#L1144-L1164)). Those bounds are used for two things: cutting holes in the native web views so the overlay shows above a page, and `over_overlay`, which makes the pointer over a panel count as being on no text ([app.rs:3195](crates/apex-client/src/app.rs#L3195)). Keys then go to `kept_target` instead of to whatever is under the panel ([app.rs:5047-5053](crates/apex-client/src/app.rs#L5047-L5053)).

### Blinking

Each overlay runs its own blink. The finder and the selector spawn a loop on `shell::BLINK` (500 ms, [shell.rs:126](crates/apex-client/src/shell.rs#L126)). Quick open polls every 40 ms and redraws when the caret changes phase. The tag and cwd pickers loop at 530 ms. `Commands::caret_on` calculates a 530 ms phase but spawns no timer of its own, so its caret only blinks when something else causes a redraw ([finder.rs:234-257](crates/apex-client/src/finder.rs#L234-L257), [quickopen.rs:101-122](crates/apex-client/src/quickopen.rs#L101-L122), [tagedit.rs:116-118](crates/apex-client/src/tagedit.rs#L116-L118), [commands.rs:95-97](crates/apex-client/src/commands.rs#L95-L97)).

Sources: [field.rs:1-349](crates/apex-client/src/field.rs#L1-L349), [shell.rs:708-790](crates/apex-client/src/shell.rs#L708-L790), [app.rs:1144-1164](crates/apex-client/src/app.rs#L1144-L1164), [app.rs:3195](crates/apex-client/src/app.rs#L3195), [app.rs:5047-5053](crates/apex-client/src/app.rs#L5047-L5053)

## Routing keys, clicks and the Edit menu

The overlays have no common type. `Acme::key_down` first gives the key to the overview (if up) and the ctrl-tab switcher, and returns when either takes it. After that it checks the overlays one at a time, in a fixed order, and gives the key to the first one that is up ([app.rs:4961-5040](crates/apex-client/src/app.rs#L4961-L5040)):

1. `completion`, but only for keys without ⌘, and only if `completion_key` returns true;
2. `finder`;
3. `quick`, unless the key is ⌘O, which falls through so `OpenPath` can toggle the overlay closed;
4. `url_edit` (the page address bar, see [The I/O Plane and Pages](io-plane-and-pages.md));
5. `tag_edit`;
6. `picker` (the tag path picker);
7. `cwd_picker`;
8. `session_edit`, then `session_menu` (escape only);
9. `commands`;
10. `selector`.

A key that reaches no overlay is sent to the subject: the page under the pointer, or the text or terminal with the keys (on a toast or a panel, whichever had them before). Any key that reaches the text afterwards is followed by `completion_follow` ([app.rs:5113](crates/apex-client/src/app.rs#L5113)).

A mouse press anywhere closes them, again in a fixed order ([app.rs:3339-3387](crates/apex-client/src/app.rs#L3339-L3387)). `url_edit`, `session_edit`, `session_menu`, `tag_edit`, `picker`, `cwd_picker` and `completion` are dropped and the press goes on as usual. A press that closes `commands`, `finder`, `quick` or `selector` is used up by the close and does nothing else. Clicks on rows still work because each panel calls `stop_propagation` on its own mouse-down, so the press never reaches `mouse_down`.

The Edit menu's actions (⌘X ⌘C ⌘V ⌘A ⌘Z) arrive as actions before any key event. `menu_edit` sends them to `overlay_edit` when the selector, finder, url field, palette or quick open is up ([app.rs:5177-5183](crates/apex-client/src/app.rs#L5177-L5183)). `overlay_edit` asks `overlay_field()` for the field that has the keyboard. It checks the selector (or its new-host form), then `url_edit`, `commands`, `finder` and `quick`, and applies paste (first line of the clipboard, trimmed), select-all, copy, cut or undo to that field. If the text changed, it calls `overlay_changed`, which resets the list ([shell.rs:1420-1500](crates/apex-client/src/shell.rs#L1420-L1500)). The tag field and the two folder pickers are missing from both checks, which the review below points out. `overlay_up`, the test used to keep pages from taking keys while something is up, does list them (and `quick`), but not `completion` ([app.rs:4427-4431](crates/apex-client/src/app.rs#L4427-L4431)).

Sources: [app.rs:4961-5115](crates/apex-client/src/app.rs#L4961-L5115), [app.rs:3339-3387](crates/apex-client/src/app.rs#L3339-L3387), [app.rs:5177-5183](crates/apex-client/src/app.rs#L5177-L5183), [app.rs:4427-4431](crates/apex-client/src/app.rs#L4427-L4431), [shell.rs:1420-1500](crates/apex-client/src/shell.rs#L1420-L1500)

### The list under the pickers

The windows' menu, the finder, quick open, the command palette and the session selector go through their rows with one type, `list::List` ([list.rs](crates/apex-client/src/list.rs)). It holds the cursor, the first row in view, how many rows are in view, the wheel's fraction of a row and where the pointer was last heeded. It has no gpui in it: a picker passes how many rows it has (`n`) and a closure saying which rows the cursor may rest on (`can`), because its rows change as it is typed in.

| Rule | Where |
|---|---|
| The cursor stops at the ends; ⌘↑ ⌘↓, Home and End go to the first and last row | `List::go`, `Move::First`, `Move::Last` |
| ↑ ↓, ^P ^N and ⇧Tab Tab move by one; PageUp and PageDown by the rows in view | `Move::of` maps a key to a `Move` |
| A row that cannot be chosen (the menu's headings, the selector's note) is stepped over | the `can` closure |
| The keys keep the cursor in view; a heading directly over it comes into view with it | `List::show` |
| The wheel moves the rows and leaves the cursor | `List::wheel`, fed by `shell::wheel_rows` |
| The pointer chooses the row it is on only when it has moved two points since it was last heeded | `List::pointer`, `List::heeds`, `list::moved` (the ctrl-tab walk uses `moved` too) |
| A picker's own key closes it; another picker's key replaces it | `list::closes`, `Acme::again` in `shell.rs` |
| A palette shows 12 rows; the windows' menu, a popover, 18 | `list::ROWS`, `finder::MENU_ROWS` |

Each picker's state has a `list: List` and three small methods, `go(Move)`, `wheel(rows)` and `pointer(at, i)`, which its key handler and its panel call. Only the rows in `List::view(n)` are drawn. All five draw the same foot, `shell::foot` with `shell::foot_keys`: what Return does to the chosen row, a key of the picker's own if it has one (⇧↩), and `esc close`.

A test in `list.rs` builds the four palettes with thirty rows each and runs one script of moves, the wheel and the pointer through them, asserting the same cursor and first row after every step.

^F's list and the two folder pickers are not on `List`.

## ⌘⇧O: the finder, and ⌘⇧A: the windows' menu

`Finder` is one type with two forms. With `menu: None` it is the finder across the tabs, a palette. With `menu: Some(Menu)` it is the windows' menu, a popover. It holds a `LineEdit` filter, a cursor, its `entries`, the menu's `sessions`, its `sections`, and `here`, the tab the window shows.

### The finder across the tabs

Entries are gathered once, when the finder opens, by `finder_entries`, which calls `session_entries` for every tab in `Pool::tabs`. It uses this window's `node` for the current tab and the parked `Node` replica for each other tab.

- The open windows come in layout order. Within each column, `tiling::stash_order` puts stashed windows where they stood, and stashed windows whose column is gone ("orphans") follow. Each window is followed by the windows it covers, so picking a covered window brings it up.
- Each window gets a `label`: its own label, or `"Errors"` for an Errors window, or `"Preview"` for a page fed from a buffer. Windows with neither a name nor a label are skipped.
- Next come the session's recently closed windows (`Closed`, below). A closed file, directory or page that is open now is left out. For a tab other than the current one, only closed files and directories are kept, because a `Loc` can name those.
- Every entry gets `tab: Some((TabId, label))`, and `tab_label` appends ` @ host` for remote sessions.

`open_finder` also gathers the outline of each of this session's open windows as `Section`s (`sections_of`, `window_sections`), and notes which section the window with the keys is showing.

### Ranking

`Finder::rank`, in the finder across the tabs:

- With nothing typed, it shows only open windows, in gathered order. The window the keys were in has its sections listed under it, and the cursor starts on the section it is showing. Closed files are there to be found by name, not scrolled through.
- With a query, every entry is scored by `Entry::score`. That is the best of three scores: the path alone, the label alone, and `"path label"` together, so a query like `rust-analyzer` finds a window by its label. Sections are scored by title, or by `"file title"`. Results are sorted by score, then windows before sections, then open before closed, then this tab before others, then gathered order.

`finder::score` passes through to `apex_core::fuzzy::score`, the Zed-style scorer that the host's ⌘O listing also uses. Every query character must appear in order. Each scores 1.0 at the start of the file name or when it continues the previous match, 0.9 after `/`, 0.8 at a word start, and 0.55 otherwise. A case mismatch halves the score, and matches inside the file name get a bonus ([fuzzy.rs:1-14](crates/apex-core/src/fuzzy.rs#L1-L14)).

The cursor is `list::List`'s (see above): it stops at the ends. Typing resets it to the first row.

With a query, `Finder::rank` appends `Finder::typed(q)` to what was found: a `Pick::Typed(q)` row, drawn as "Open “q”", always last. Picking it (or ⇧↩ from any row) calls `Acme::look` with the text, from the window the keys were in when the finder opened (`Finder::from`), which is what B3 on that text does.

### Picking

`Acme::pick` asks an entry what picking it does (`Entry::goes`). A window closed in this session is opened again (`Goes::Reopen`, `Acme::reopen`). Anything else is a place (`Goes::Place { tab, name }`): an open window **by its id**, not its path, because a file and its preview share a path, or a file or directory closed in another tab by its path. `pick` builds a `Loc` and hands it to `go_in_tab`. If the entry is in another tab, `go_in_tab` calls `switch_to` first. If that tab is still attaching (not connected, or its session id is empty), the `Loc` is kept in `pending_goto` and used once the tab arrives. Otherwise it applies `Proposal::Goto { loc }` through `apex_server::proposal::apply`, which records the origin on the back stack, as a jump should (see [Proposals](proposals.md)). A section is gone to by `go_to_section`, which shows the window at the entry.

### Recently closed windows

`track_closed` runs on every `sync`, so it does as little as it can: it sums the replica's applied sequence numbers into a stamp and returns when the stamp has not changed (only refreshing page titles, which the client alone knows). When the session has changed, `Closings::look` makes a `Seen` of every window and compares the result with the last look. A `Seen` is what `closed_of(node, w, title)` says, and what there is to keep of the window's text (`Keep`, no copy: the replica's rope). Switching tabs does not count as closing: the windows of the session left are held, by its URL and attachment, and compared when that session is shown again, so a window closed there meanwhile is noticed.

What would be remembered if the window closed now:

| Window | `Closed` | `Closed::reopen()` |
|---|---|---|
| A named file (not scratch), as on disk | `File { path, line }`, the line at the top of its view | `Reopen::File { path, line }` |
| A directory | `Dir { path }` | `Reopen::Dir` |
| A page at an address | `Web { url, title }` | `Reopen::Web { url }` |
| A terminal whose program said how to resume it (OSC 7577) | `Term { dir, label, last, resume: Some(..) }` | `Reopen::Resume { dir, cmd }` |
| Any other terminal | `Term { dir, label, last, resume: None }` | `Reopen::Shell { dir }`; the last command is never run again |
| A `win` transcript | `Win { dir }` | `Reopen::Win { dir }` |
| A file with changes not saved, a window of no name, a scratch window, errors, output, a tool's window or page | `Kept { id, at, kind, path, title, what, line }`, its text in a file of its own | `Reopen::Kept { id }` |
| An empty window nobody named | nothing | |

A face taken away is not a window closing: a lens is a face of its window, with no id, and `track_closed` sees windows. When ⌘W closes a window that shows a face, the window is what gets recorded, as its own body is (the terminal, not its conversation).

A window that has gone is passed to `note_closed`, which keeps the 50 most recent per session, newest first, in `~/Library/Application Support/apex/recent-files`. Entries are de-duplicated by `Closed::key()`, which is what would be reopened (a file's line is ignored). Each line is `url<TAB>kind<TAB>fields…` with tabs and newlines escaped; a line whose second field is a path is read as a file from the older format. The list is per machine, not per replica. A `Kept` window's text is in `closed/ID.json` beside it (`dump::Kept`: the window and its buffer as a dump has them), mode 0600, `ID` the hash of it. Both are good for `KEPT_FOR`, a day: after it `Closed::by` turns a file's entry into a plain `File` and drops any other, and `sweep` removes the text. If another window still shows the buffer, nothing is kept. When a file, directory, page or resumed program appears that matches an entry, `forget_closed` drops the entry.

`Acme::reopen(closed)` opens one again in the active column (or the last). Files, directories and pages go through `Proposal::Goto`, with `Pos::Line` for a file. Terminals send `ClientMsg::TermAgain { col, dir, resume }` and transcripts `ClientMsg::WinAgain { dir }`; in process, the client calls `Server::term_again` and `Server::win_again` directly. A `Kept` window goes as `ClientMsg::WindowAgain { col, window }`, for `Node::window_again` to make with the code that loads a dump. `term_again` makes a shell in the directory and, when `resume` is given and the session's `Resume.programs` still names the program, starts it exactly as a restored terminal does: `apex resume TICKET` typed at the first prompt (MODERN.md, "Programs resumed through a server restart"). The terminal's resume record reaches the client through `TermOp::Resume`, which the daemon appends to the term shard whenever the record changes. ⌘⇧T (`ReopenClosed`), File ▸ Reopen Closed Window and the command `Reopen` call `reopen_last`.

### The windows' menu

`open_windows_menu` builds a `Finder` with `menu: Some(Menu)`, and closes it when it is already up.

- **This session's windows.** `session_entries` for this session only, a window once, whatever face it shows. `Acme::win_recent` records the window with the keys each frame, and `by_recency` sorts the open entries by it.
- **The other sessions.** `menu_sessions` calls the pure `session_rows` with the sidebar's own rows (`sidebar_entries`), `Pool::by_recency` and the looks the sidebar has cached (`other_sessions`). The result is one `SessionRow` per session: the app's other tabs, most recently settled first, then the sessions known on their hosts and not open. A row holds the name, the host when it is not this Mac, the session's look, and a `Switch` (`Tab(TabId)` or `Open(SessionUrl)`). No host is asked and no replica is walked. A session's windows are not gathered, listed or matched; ⌘⇧O does that.
- **Sections.** The outline of the window with the keys only (`window_sections`).

An open window's row is its kind's icon and its name. It says where the window is, at the right as a closed one's row says where it was, only when the name does not say which window it is: `sidebar::wheres`, the sidebar's rule (see [Window rows](client-chrome.md#window-rows)), over all the menu holds, open and closed, and not only the rows a query leaves, so a place does not come and go as one types. A place is cut at its start when long.

With nothing typed, `Finder::parts` lays out the rows: *Open windows*, *Sessions*, *Recently closed*, each with a `Pick::Head`, up to `FEW` (five) rows and a `Pick::More` row ("Show all", "Show more") that `show_all` expands in place, and then two `Pick::Lead` rows: all sessions' windows (⌘⇧O) and files (⌘O). A part with nothing in it is left out. The cursor skips headings. Sections are not listed.

With a query, `Finder::found` scores the entries and the sessions (a session by its name, or by `"name host"`) and sorts them by score, then open windows before sessions before closed windows, then gathered order. After them come the matching sections of the window with the keys, sorted by score. Last come the typed rows (`Finder::typed`): "Open “q”", as in the finder, and, when `providers::valid_label(q)` accepts the text and no session on the shown session's host has that name, a `Pick::Create(url)` row, "New session “q”". Picking that calls the selector's `choose(Row::Create(url, host))`, so it makes the session exactly as ⌘T does.

Picking a `Pick::Session` calls `switch_to(id)` for a tab, as a click on its sidebar row does, or `switch_to_url(url)` and `save_open` for a session not open.

Nothing is gathered on a keystroke. While the menu is up, `finder_blink` (the caret's half-second timer) calls `menu_sessions` again and `Finder::sessions_now` replaces the rows if they differ, keeping the query, the parts shown whole and the cursor's row.

The panel is a popover (`shell::popover`, 360 px wide) anchored above the sidebar's foot, with a full-window catcher behind it so a press anywhere else closes it. When the sidebar is hidden there is no foot, and the same panel is placed where the palettes are (`shell::palette_place`: centred, 30% down, over the veil). A window's row shows the kind's icon, the name and, for a closed entry, where it was at the right; a closed terminal also says "resumes" or "new shell". A session's row shows a small disc with its initial (a ring for one not open), the session's mark over the disc (`activity::corner`), its name and its host at the right. A section's row shows its title and its window's name at the right.

In the ⌘⇧O palette each row is marked: ▶ for an open terminal, ● for another open window, ○ for a closed one. It shows the label as a chip, the folder in the dim ink, "closed" for closed entries, and a badge naming the tab, with a ✓ for the current one.

Sources: [finder.rs](crates/apex-client/src/finder.rs), [fuzzy.rs:1-14](crates/apex-core/src/fuzzy.rs#L1-L14), [sidebar.rs](crates/apex-client/src/sidebar.rs), [lib.rs](crates/apex-server/src/lib.rs), [proto.rs](crates/apex-server/src/proto.rs)

## ⌘O: quick open, backed by the host's find job

Quick open lists everything under the session's directory (`meta.cwd`) and matches it as the user types. The matching runs on the host, where the files are. The client only receives the best page of results.

```mermaid
sequenceDiagram
    participant U as "User"
    participant A as "Acme (quickopen.rs)"
    participant L as "Link / in-process queue"
    participant J as "find::Job (host)"
    U->>A: "⌘O"
    A->>L: "FindStart {id, dir: cwd}"
    L->>J: "Job::start (walk thread)"
    A->>L: "FindQuery {id, gen 1, query '', limit 200}"
    loop "every 40 ms while open"
        J-->>L: "Found {id, gen, items, matched, indexed, done, capped}"
        A->>L: "quick_take: newest gen in [shown, gen]"
    end
    U->>A: "types a key"
    A->>L: "FindQuery {gen+1, query, limit 200}"
    U->>A: "cursor nears end of page"
    A->>L: "FindQuery {same query, limit += 200}"
    U->>A: "Return / Esc / click / ⌘O"
    A->>L: "FindStop {id}"
    L->>J: "job dropped, threads end"
```

`open_quick` toggles through `Acme::again`: if quick open is already up, it closes it, and any other picker that is up is closed. If `cwd` is empty it shows a notice and stops. Otherwise it assigns a new request id (`next_find`), and starts the listing:

- With `Backend::Remote`, it clears `link.found` and sends `ClientMsg::FindStart`.
- With `Backend::Local`, it starts `apex_server::find::Job` in-process, with a sink that pushes into an `Arc<Mutex<Vec<ServerMsg>>>`.

It then sends the first query and spawns a 40 ms poll that calls `quick_take` and redraws when something arrived or the caret blinked ([quickopen.rs:69-124](crates/apex-client/src/quickopen.rs#L69-L124)). The messages are `FindStart { id, dir }`, `FindQuery { id, gen, query, limit }` and `FindStop { id }` ([proto.rs:193-198](crates/apex-server/src/proto.rs#L193-L198)). The daemon handles `FindStart` by starting a job whose sink writes straight to the asking connection, `FindQuery` by calling `job.query`, and `FindStop` by dropping the job ([daemon.rs:885-902](crates/apex-server/src/daemon.rs#L885-L902)).

On the host, the job walks breadth-first. It skips dot-directories, `node_modules`, `__pycache__` and `buck-out`, and does not follow directory links. It stops at `CAP` = 1,000,000 entries and reports that it did. Queries are matched with `apex_core::fuzzy` across cores, rematched as the walk adds entries, and abandoned partway through when a newer query arrives ([find.rs:1-45](crates/apex-server/src/find.rs#L1-L45)).

### Generations and pages

Each query carries a generation, `gen`. `quick_query(fresh)` increments `gen`. A fresh query resets `limit` to `PAGE` (200) and the cursor to 0. A query that is not fresh asks again with a larger limit ([quickopen.rs:126-141](crates/apex-client/src/quickopen.rs#L126-L141)).

`quick_take` accepts a `Found` message only if its id matches and `shown <= gen <= q.gen`. An answer to an older query can therefore still be shown until the newest one arrives, but never after. A larger page of the same query keeps the cursor where it is, clamped to the new length ([quickopen.rs:143-171](crates/apex-client/src/quickopen.rs#L143-L171)).

`quick_moved` asks for another page when more matches exist than have arrived, the cursor is within `ROWS` (12) of the end, and the previous page came back full ([quickopen.rs:183-192](crates/apex-client/src/quickopen.rs#L183-L192)). The wheel counts too: the test is on the larger of the cursor and the first row in view. The cursor is `list::List`'s, and Tab moves down as it does in the other pickers.

`quick_pick` closes the overlay and calls `Acme::goto` with `root + rel`, adding a trailing `/` for a folder so it opens as a directory window ([quickopen.rs:231-240](crates/apex-client/src/quickopen.rs#L231-L240)). `close_quick` sends `FindStop` for a remote job; an in-process job ends when it is dropped. The footer shows "Indexing… N" or "N entries", the match count, and a note when the walk was capped ([quickopen.rs:283-306](crates/apex-client/src/quickopen.rs#L283-L306)).

Sources: [quickopen.rs:1-315](crates/apex-client/src/quickopen.rs#L1-L315), [proto.rs:193-198](crates/apex-server/src/proto.rs#L193-L198), [daemon.rs:885-902](crates/apex-server/src/daemon.rs#L885-L902), [find.rs:1-45](crates/apex-server/src/find.rs#L1-L45)

## ⌘P: the command palette

`open_commands` toggles. Its target window is the subject's (`self.subject.window`): the ringed window, or with none ringed the window of the last selected text. Its items are `Acme::rows_for(window)`: `(text, Origin)` pairs with no duplicates, skipping empty strings and `|`, in this order:

| Origin | Glyph | Items |
|---|---|---|
| `Tag` | › | the tag's commands of several words whole (`tag_commands`), then each whitespace-separated word of the window's tag |
| `Tool` | ⚙ | `plumb::verbs_for(rules, path, kind, window, owner)`, the verbs the B4 menu offers (see [Plumbing](plumbing.md)) |
| `Own` | › | `node.window_verbs(w)`: the words the tag draws as icons |
| `Recent` | ↺ | up to 40 exec texts from every window's `execs` and the layout's, newest first by `Seq` |
| `Apex` | ▸ | the rows of `apex_core::words::WORDS` that are apex's own (`Word::own`) and apply to a window of this kind (`Word::applies` of `Node::window_sort`), or to none |

The B4 menu lists from the same rows (`commands::menu_items`): the `Tool` rows, or, where a window has none, its `Own` rows, with what destroys last. See [Input](client-input.md).

What a row says beside its command is `Commands::says`: for a word of the table, its row's line (`words::says`, which adds what the word destroys: "Close this window · destroys the window (⌘⇧T opens it again)"), after the other name it was found by if it was found by one; for a tool's verb, what its rule says (`plumb::says`: "the agent tool's", "runs make test"), gathered into `Commands::said` when the palette opens; otherwise where the command came from.

`commands::rows(items, q)` matches with `apex_core::fuzzy`, the scorer the other pickers use. The scorer is written for paths and prefers a match after the last `/`, so `flat` replaces `/` with a space in both the command and the query before scoring. A command whose first word is a row of the table is scored three ways and the best is kept: by its name; by each of its row's other names (`Word::also`), less `BY_ANOTHER_NAME` (0.15); and, for queries of three characters or more, by what it says, less `BY_WHAT_IT_SAYS` (1.0), which puts it after every command found by a name. Ties keep gathering order. Every match is returned, followed by a `Row::Typed` for the text itself unless a command is exactly that text; the panel draws the twelve in `List::view`. Until something is typed or a move key is pressed no row is chosen (`Commands::chosen`), and the first move key only chooses the row the cursor is on.

A word that destroys something (`Word::destroys`: `Get`, `Del`, `Delete`, `Delcol`, `Kill`, `Exit`, `End`) is never what Return runs by default. `commands::held_back(command, q)` is true when the command's first word destroys and `q` is not the command whole, nor, for the bare word, another of its names whole (case aside). `rows` puts every held-back match after every other, so `e` and `en` list `Edit`, `Indent` and `Seen` before `End` and `Exit`, while `end`, `close` and `quit` still bring up `End`, `Del` and `Exit` first. Where a held-back row is first all the same, because nothing else matched, typing does not choose it (`Commands::typed_chooses`): Return does nothing until ↓ or the pointer chooses the row. Nothing is asked.

Return runs the selected item, or the typed text if nothing matches, through `Acme::execute(ctx, text)`, the same path B2 uses ([commands.rs:155-184](crates/apex-client/src/commands.rs#L155-L184)). `ctx` is `ExecCtx::Window(w)`, or `ExecCtx::Top` if there was no target. Rows are drawn with `Act::Exec` colours, and the panel has a higher deferred priority (2) than the finder's (1; [finder.rs:438](crates/apex-client/src/finder.rs#L438)).

Sources: [commands.rs](crates/apex-client/src/commands.rs), [words.rs](crates/apex-core/src/words.rs), [finder.rs:438](crates/apex-client/src/finder.rs#L438)

## ^F: inline completion

^F, or the Insert key, in a text view calls `Acme::complete(v, q0)` ([app.rs:5285-5286](crates/apex-client/src/app.rs#L5285-L5286)). This is acme's `textcomplete`. It walks back from the caret over file-name characters to find the fragment, then asks the server for candidates in the view's directory. A local backend calls `server.candidates` directly and queues the answer. A remote one sends `ClientMsg::Candidates { view, ctx, at: q0, prefix }`, and the daemon replies to that connection only ([app.rs:4831-4848](crates/apex-client/src/app.rs#L4831-L4848), [proto.rs:211](crates/apex-server/src/proto.rs#L211), [daemon.rs:925-929](crates/apex-server/src/daemon.rs#L925-L929)). `Server::candidates` splits the fragment at its last `/`, lists that directory, and returns the names that start with the last part, sorted, each with a flag saying whether it is a directory, or an error string. Dot files are listed only when the last part itself begins with a `.` ([lib.rs:1308-1324](crates/apex-server/src/lib.rs#L1308-L1324)).

### Routing listings by `at`

The folder pickers use the same `Candidates` request and reply. To tell the replies apart, they put a sentinel in the `at` field. On each `sync`, the client routes replies as follows ([app.rs:1920-1928](crates/apex-client/src/app.rs#L1920-L1928)):

```rust
if c.at == crate::tagedit::LISTING {          // usize::MAX
    self.got_listing(c);                      // tag path picker
} else if c.at == crate::cwdbar::CWD_LISTING { // usize::MAX - 1
    self.got_cwd_listing(c);                  // cwd picker
} else {
    self.got_candidates(c);                   // ^F at caret offset `at`
}
```

### What happens with the answer

`got_candidates` ignores the reply if the caret has moved since the request. Otherwise ([completion.rs:64-93](crates/apex-client/src/completion.rs#L64-L93)):

- **No names:** a `Completion` with `none` set is shown as "No matches" for 1.5 s.
- **One name:** `complete_with` replaces the typed part of the name with the full name, adding `/` after a directory or a space after a file, and leaves no selection ([completion.rs:95-108](crates/apex-client/src/completion.rs#L95-L108)).
- **Several names:** the longest common prefix (`common`) is inserted immediately, and the list stays open.

While the list is up, typing still goes into the text. `completion_follow` runs after each key and narrows the list by **prefix** match on what has been typed since `start`. It closes the list when that span contains a non-name character, when the caret moves away, or when a `/` is typed. A directory's contents only come with the next ^F ([completion.rs:168-194](crates/apex-client/src/completion.rs#L168-L194)).

`completion_key` handles ↑/↓ (wrapping), Return/Tab (take the selected name) and Escape. It refuses keys while the list has not been placed on screen yet, so that Return goes to the text and does not pick a name the user never saw ([completion.rs:123-166](crates/apex-client/src/completion.rs#L123-L166)).

The list is anchored at the screen position of the name's start, taken from the previous frame's layout. `completion_anchor` retries for up to `UNPLACED` (4) frames before giving up ([completion.rs:196-222](crates/apex-client/src/completion.rs#L196-L222)). The panel uses the window's own font (mono or proportional), shows at most 8 rows around the cursor, and draws the already-typed part of each name dimmed ([completion.rs:224-298](crates/apex-client/src/completion.rs#L224-L298)).

Sources: [completion.rs:1-299](crates/apex-client/src/completion.rs#L1-L299), [app.rs:1920-1928](crates/apex-client/src/app.rs#L1920-L1928), [app.rs:4831-4848](crates/apex-client/src/app.rs#L4831-L4848), [app.rs:5285-5286](crates/apex-client/src/app.rs#L5285-L5286), [daemon.rs:925-929](crates/apex-server/src/daemon.rs#L925-L929), [lib.rs:1308-1324](crates/apex-server/src/lib.rs#L1308-L1324), [proto.rs:211](crates/apex-server/src/proto.rs#L211)

## The tag head: path and label fields, and the path picker

A window tag's head is laid out as atoms (`text_element::Atom`): `Dir(k)` for each folder in the path, `Name`, `Untitled`, `Label`, `Verb(i)` and `Typed`. `press_atom` decides what a press on each one does ([tagedit.rs:166-199](crates/apex-client/src/tagedit.rs#L166-L199)):

```mermaid
flowchart LR
    A["press on tag atom"] --> B{"atom / button / clicks"}
    B -->|"B1 or B2 on Verb"| V["run on release (release_atom)"]
    B -->|"B1 x2 on Dir, Name, Untitled; B1 on Untitled"| E["tag_edit_start(Path)"]
    B -->|"B1 x2 on Label"| EL["tag_edit_start(Label)"]
    B -->|"B1 on Dir or Name"| P["open_path_picker"]
    B -->|"B3 on Dir(k) or Name"| L["look(path up to there)"]
    P -->|"second click within DOUBLE (500 ms)"| E
```

### The field

`tag_edit_start` places a `TagEdit` over the bounds of the path or label. For the path, it pre-selects the file name without its extension, since that is what a rename usually changes. For the label, it selects everything ([tagedit.rs:218-254](crates/apex-client/src/tagedit.rs#L218-L254)).

When Return is pressed, `tag_edit_key` calls `apex_server::perform` with either `Proposal::SetPath { path: absolute_for(w, text) }` (an empty path does nothing) or `Proposal::Set label` (an empty label clears it) ([tagedit.rs:256-281](crates/apex-client/src/tagedit.rs#L256-L281)). `absolute_for` resolves what was typed the way acme resolves names: absolute paths and URLs are kept, `~/` means home, and anything else is relative to the window's own folder (a directory window's parent) or to its error directory ([tagedit.rs:283-305](crates/apex-client/src/tagedit.rs#L283-L305)).

### The path picker

A single click on a folder or the name opens a picker under it, modelled on VS Code's breadcrumbs. `folder_of(path, atom)` gives the folder to list and the entry the path passes through, so the cursor starts on that entry ([tagedit.rs:148-164](crates/apex-client/src/tagedit.rs#L148-L164)). `open_path_picker` does nothing on URL pages. It works out how many rows fit below the tag (between 3 and 12), positions the panel so its names line up with the path text, and asks the host for the listing with `list_folder_as(ViewId::Tag(w), ExecCtx::Window(w), LISTING, dir)` ([tagedit.rs:307-363](crates/apex-client/src/tagedit.rs#L307-L363)).

The picker's query is typed into the tag itself. `Head::picking_in` draws the folder (after the session's directory's mark, a small solid folder and a slash, when the path is inside that directory or is it), followed by the typed text and its caret, and marks the typed text as the `Typed` atom; `Head::picking` is a test-only wrapper around it ([text_element.rs:1016-1044](crates/apex-client/src/text_element.rs#L1016-L1044)). `picker_anchor` moves the panel to follow the `Typed` atom as the user goes into or out of folders ([tagedit.rs:519-532](crates/apex-client/src/tagedit.rs#L519-L532)).

With nothing typed, `Picker::picks` begins with `Choice::Folder`, the folder listed itself, said as the tag says it (`folder_said`) and opening that folder's window when picked; a directory's own window has no such row (`Picker::folder`), and the keys start on the row after it (`Picker::home`). Then it lists `Choice::Window` rows, then `Choice::Entry` rows ([tagedit.rs:120-146](crates/apex-client/src/tagedit.rs#L120-L146)). The window rows come from `associated(dir, except)`: the windows open on that folder, or on a file directly in it, that are not a plain file or folder window. That means Errors, previews, terminals and tool panes, ranked Errors first, then previews, then the rest ([tagedit.rs:450-483](crates/apex-client/src/tagedit.rs#L450-L483)). With nothing typed, entries are sorted folders first and then case-insensitively. With a query, both groups are fuzzy-scored with `finder::score` and sorted best first.

Keys in `picker_key` ([tagedit.rs:376-406](crates/apex-client/src/tagedit.rs#L376-L406)):

- ↑/↓ move the cursor, clamped.
- → or Tab on a folder goes into it (`picker_into`).
- ← or Backspace with nothing typed goes up a folder (`picker_up`), with the cursor on the folder just left.
- Return picks. A window row is reached with `Proposal::Goto` by id. An entry is opened in a window of its own with `Acme::goto`. **⌥Return** replaces this window's contents instead: it applies `SetPath` and then `Get`, but only when the window shows the same kind of thing (a file for a file, a folder for a folder) and is not scratch or live. On an unsaved window, the first ⌥Return only sets `warned` and the footer asks for a second press ([tagedit.rs:408-448](crates/apex-client/src/tagedit.rs#L408-L448)).

Sources: [tagedit.rs:1-676](crates/apex-client/src/tagedit.rs#L1-L676), [app.rs:3363-3365](crates/apex-client/src/app.rs#L3363-L3365), [text_element.rs:1016-1044](crates/apex-client/src/text_element.rs#L1016-L1044)

## The cwd picker in the title bar

`cwd_bar` draws the session's `meta.host` (dimmed) and `meta.cwd` as crumbs. `crumbs("/a/bc/")` returns each part with its slash and the path up to and including it ([cwdbar.rs:68-83](crates/apex-client/src/cwdbar.rs#L68-L83)). `titlefit::first_crumb` shortens a long path to `…/` followed by the later crumbs ([cwdbar.rs:100-183](crates/apex-client/src/cwdbar.rs#L100-L183)). ⌘-click or B3 on a crumb plumbs the path up to that crumb, with `look(ExecCtx::Top, upto)`. A plain click opens the picker.

`CwdPicker` is close to a copy of the tag path picker, but simpler. It lists folders only (it filters `Candidates` on the directory flag), and its first row is `None`, shown as `./ this folder`, whenever nothing is typed ([cwdbar.rs:29-66](crates/apex-client/src/cwdbar.rs#L29-L66), [cwdbar.rs:211-221](crates/apex-client/src/cwdbar.rs#L211-L221)). It asks for listings with `list_folder_as(ViewId::Top, ExecCtx::Top, CWD_LISTING, dir)`. It has the same → / Tab / ← / Backspace navigation as the path picker ([cwdbar.rs:223-286](crates/apex-client/src/cwdbar.rs#L223-L286)). While it is open, the typed query appears after the crumbs.

Return calls `Acme::cd(dir)`, which works like `apex cd`. A local backend calls `server.cd` and appends the resulting meta op to the log. A remote one sends `ClientMsg::Cd` ([cwdbar.rs:86-98](crates/apex-client/src/cwdbar.rs#L86-L98), [cwdbar.rs:254-264](crates/apex-client/src/cwdbar.rs#L254-L264)).

Sources: [cwdbar.rs:1-392](crates/apex-client/src/cwdbar.rs#L1-L392)

## Edge cases and invariants

- **Stale answers are dropped.** ^F checks that the caret is still at `at`. The folder pickers check `p.dir == c.prefix` (and, for the tag picker, also the view). Quick open checks the request id and the generation window.
- **Goto by id.** The finder and the path picker go to open windows by `WindowId`, written as a string, because two windows can share a path (a file and its preview).
- **Two navigation paths.** The finder (through `go_in_tab`) and the window rows of the path picker use `Proposal::Goto`, which pushes onto the back stack. Quick open and the path picker's entries use `Acme::goto` → `node.land`, which does not ([app.rs:4296-4301](crates/apex-client/src/app.rs#L4296-L4301)). So ⌘[ cannot go back from a ⌘O pick. When the place belongs to another tab, `goto` parks it in `pending_switch` instead.
- **Cursor behaviour.** The five pickers on `list::List` stop at the ends. ^F still wraps, and both folder pickers clamp with code of their own. Most overlays reset the cursor to 0 on `Edited::Changed`.
- **Closing only some overlays.** `Acme::again` closes whichever of the five pickers is up before another opens. `open_cwd_picker` closes the tag picker and tag field. No single function closes all the overlays.

Sources: [completion.rs:67-71](crates/apex-client/src/completion.rs#L67-L71), [tagedit.rs:365-374](crates/apex-client/src/tagedit.rs#L365-L374), [quickopen.rs:153-157](crates/apex-client/src/quickopen.rs#L153-L157), [app.rs:4296-4323](crates/apex-client/src/app.rs#L4296-L4323), [finder.rs:311-329](crates/apex-client/src/finder.rs#L311-L329)

## The review: one ListPicker, one overlay state

The client section of ARCHITECTURE.md's review counts "about nine" list pickers. These are the six on this page plus the session selector, the title bar's session dropdown and the B4 menu. It notes:

- They use **four matchers**: `apex_core::fuzzy`, `commands::score`, substring (the session selector) and prefix (^F). Since then the palette and the selector have moved to `apex_core::fuzzy`, which leaves two: fuzzy and ^F's prefix.
- Cursor wrapping and clamping differ between them. Since then five of them share `list::List`; ^F and the folder pickers do not.
- The cwd picker is nearly a copy of the tag path picker.
- The `shell::palette_*` helpers are only a partial shared primitive.

Its proposal is a single `ListPicker` with:

- an item source: static, streamed from the host, or a folder walk;
- one matcher;
- a row renderer;
- a placement: centred, anchored, or at the caret.

The two folder pickers would then become one source with different pick actions ([ARCHITECTURE.md:279-301](ARCHITECTURE.md#L279-L301)).

The review also counts 14 separate `Option` overlay fields, each with hand-written "is one up?" checks that disagree with each other: `overlay_up`, the key routing, `menu_edit`, `menu_command` and `overlay_field`. It notes four or more copies of caret blinking at 500 or 530 ms, most of which ignore View ▸ Blink Cursor. A likely consequence, which the review did not confirm by running the app: ⌘C and ⌘V while the tag field, path picker or cwd picker is open go to the text under the pointer. The checks quoted above bear this out, since `menu_edit` and `overlay_field` do not list `tag_edit`, `picker` or `cwd_picker`.

The proposed fix is one `Option<Overlay>`, or a small stack of them, behind a trait with `key`, `field`, `edit`, `render` and `bounds`. Together with "one blink clock" and "one navigation path", this is part of the planned client cleanups ([ARCHITECTURE.md:303-324](ARCHITECTURE.md#L303-L324), [ARCHITECTURE.md:928-935](ARCHITECTURE.md#L928-L935)).

Sources: [ARCHITECTURE.md:279-324](ARCHITECTURE.md#L279-L324), [ARCHITECTURE.md:928-935](ARCHITECTURE.md#L928-L935), [shell.rs:1420-1445](crates/apex-client/src/shell.rs#L1420-L1445), [app.rs:5177-5183](crates/apex-client/src/app.rs#L5177-L5183)
