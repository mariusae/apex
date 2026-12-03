# Interface: five proposals

November 2026. Five changes to how apex shows what it can do and what
it is about to do. None adds a concept: each makes something the system
already has easier to find, to read or to name.

1. The command palette knows the common names for apex's commands, says
   what each does, and always offers to run what was typed.
2. Everything waiting for the user, in every session, is one list.
3. A place in any session on any host has an address that can be
   written down (`apex://SESSION/…`), and B3 on it goes there.
4. The pill under ⌘ and ⌥ says what the click will do, not only what
   text it takes.
5. A lens says what it is over, can be looked under, and is told when
   a jump lands on what is under it.

Each section says what happened before, what was proposed, where it
lives in the code, how large it is, and -- under *As built* -- what of
it is done and what is not. All five are built, to the extent each
says; none has yet been tried in a running window. File references are
as of writing; they will drift.

Sizes: small (one file, a day or less), medium (several files, or new
state), large (the protocol, and the tools that speak it).

---

## 1. The command palette

### Today

⌘P opens a palette for the window under the pointer
(`apex-client/src/commands.rs`). It gathers, in this order:

- the window's verbs and the words in its tag,
- the verbs tools offer for it (the B4 menu's),
- the forty commands run most recently anywhere in the session,
- apex's own commands (`plumb::BUILTINS`; since, the table of apex's
  words: "As built", below).

What is typed is matched against each as a subsequence. Return runs
the chosen match as B2 would. Each row shows the command and where it
came from ("in its tag", "tool", "run lately", "apex").

Three things get in a newcomer's way, and one in everyone's:

- **The names are acme's.** Typing `save` finds nothing; the command
  is `Put`. Likewise `close` and `Del`, `copy` and `Snarf`.
- **A row does not say what the command does.**
- **A tag's multiword commands come apart.** The tag is split on
  whitespace, so `git diff` is offered as `git` and as `diff`.
- **What was typed runs only when nothing matches.** With any match on
  screen, Return runs the match. Typing `make test` while `make` is in
  the list runs `make`.

### Proposed

**Aliases and descriptions for apex's own commands.** A table in the
client, one row per builtin: its name, a line saying what it does, and
the words people look for it by.

| Command | Says | Also found by |
|---|---|---|
| `Put` | Save this window's file | save, write |
| `Putall` | Save every changed file | save all |
| `Get` | Read the file again from disk | reload, revert |
| `Del` | Close this window | close |
| `Delete` | Close this window, changed or not | force close |
| `Delcol` | Close this column | close column |
| `Snarf` | Copy the selection | copy |
| `Cut`, `Paste`, `Undo`, `Redo` | as they say | |
| `Look` | Find the selection, or the word given | find, search |
| `Edit` | Run an Edit command | sam, replace, substitute |
| `New` | A new window | open, create |
| `Newcol` | A new column | split |
| `Newterm`, `Win` | A new terminal | shell, terminal |
| `Zerox` | Another window on this text | duplicate, clone |
| `Stash` | Put this window in the stash | minimize, hide |
| `Kill` | Stop a running command | stop, cancel |
| `Sort` | Sort the column's windows by name | |
| `Font` | Switch between the proportional and fixed faces | monospace |
| `Indent`, `Tab` | Autoindent on or off; the tab's width | |
| `ID` | Say this window's number | window id |
| `Dump`, `Load` | Write the session's layout to a file; read one | |
| `View` | Show this window another way, where a tool offers one | preview |
| `Send` | Send what is in the input strip | submit |
| `Exit` | Close apex's window; the session stays | quit |

Matching scores the name first, then each alias, then the description
at a lower weight, and keeps the best. So `save` puts `Put` first, and
`changed` still finds `Putall`. The row shows the description where
the origin word is now; the origin stays as the row's glyph.

A match by alias shows which word matched, so the acme name is taught,
not hidden: `Put` — save this window's file.

**A row that runs what was typed.** Whenever the typed text is not
exactly one of the matches, the list ends with a row that reads

    Run “make test” as typed

Return on it runs the text as B2 would. It is the only row when
nothing matches, which replaces today's special case. The best match
stays first and stays the default; the row is one ↑ from the bottom,
and ⇧↩ runs it from anywhere in the list.

**Whole commands from the tag.** The user's part of the tag is offered
both as words, as now, and as whole commands: the runs between `|`
characters and between runs of two or more spaces. A tag reading
`git diff  |  cargo test` offers `git diff` and `cargo test` whole,
ahead of `git`, `diff`, `cargo` and `test`.

### Where, and how large

`commands.rs` only: the table, three more scoring passes, one row, and
the tag's split. `Commands::items` grows a description and aliases per
item. Small. Matching and the tag's split are pure and get tests.

### As built

All of the above, in `commands.rs`, with tests for the matching, the
typed row and the tag's split. The typed row is found by ⇧↩ from any
row.

*Since:* the table is not the client's. It is the one table of apex's
words in the core (`apex_core::words::WORDS`; MODEL.md, "Words that
say what they are, once"), which the builtins, the menus, the keys and
the icons read too, and the rows above have changed with it:

- `End` has a row, and is found: it was in no list, so the palette had
  it only when it had been run lately. So have the client's own words
  (`Addr`, `Reopen`, `Seen`, `Open`, `Inspect`).
- `Send` says it is three things, by where it is run, and what each
  is. `Win` says it is a shell in a window of text, where it said what
  `Newterm` says.
- No two rows share a name or another name: `New` is no longer found
  by "open", which is a word, nor `View` by "preview", which is
  another, nor `Win` by `Newterm`'s "shell" and "terminal". `Stash`
  is found by "hide", "put away" and "shelve", and not by "minimize",
  which is the Mac's word for a window gone to the Dock.
- The palette lists apex's words that apply where it was opened:
  `Put` in a window of text and not in a terminal, and with no window
  the words that need none.
- A word that destroys something says what, after what it does, and
  Return does not run it by default: typed in part, it is listed after
  every match that destroys nothing (`e` no longer has `End` or `Exit`
  first); typed whole, by its name or another of its names, it is
  where it was (`close` is `Del`). Where it is the first row all the
  same, no row is chosen until the cursor goes to one.

### Not in this change

A tool saying what its verbs do. That needs a description on a plumb
rule, which is a change to the protocol and to every tool that brings
rules. The palette would show it in the same place when it comes.

*Since, short of that:* a tool's verb's row says what its rule does
say (`plumb::says`): whose it is ("the agent tool's") or what it runs
("runs make test"), where it said only "tool". The bundled tools'
verbs that stand in apex's tags and menus (`Web`, `Newweb`, `Outline`,
`Preview`, `Clear`, `Snarfout`, `Snarfcmd`) have rows in the table of
words, and say what they do.

---

## 2. Everything waiting, in one list

### Today

A tool raises a notification on a window (`MetaOp::Notify`) and says a
status for it: idle, working, done, blocked (on a permission, a
question, or a sign-in) or failed (`apex-core/src/status.rs`). The
client shows this in several places:

- the window's handle and its tag's pill,
- the sidebar's rows, and a badge on the sidebar's button for other
  sessions,
- the Dock icon's mark,
- ⌘J, which goes to the oldest notification in any session
  (`apex-client/src/attention.rs` keeps the order the app first saw
  them in).

Doing anything in a window attends to it (`Acme::attend`): its
notification is lowered, and a Done status is cleared. A blocked or
failed status stays, but no longer asks.

What is missing:

- **No one place shows all of it.** ⌘J gives the oldest and nothing
  about what is behind it. The sidebar shows one session's windows at
  a time in full.
- **Seen and settled are the same thing.** A permission request that
  was looked at and not answered leaves every list. The agent is still
  stopped.
- **A stashed window that asks is out of sight.**

### Proposed

**A panel listing what waits.** ⌘⇧J opens it over the window, built as
the other palettes are. One row per window that wants the user, from
every session the app has open or parked:

- the status's icon (the same ones the handles and the Dock use),
- the window's name and its session,
- what it says ("Permission: run integration tests", "2 errors",
  "Done"),
- how long it has waited.

Return, or a click, goes there as ⌘J does: the session comes forward
if it is another, the window is shown, the pointer lands on it. Typing
filters. ⌘J itself is unchanged.

**Order.** By how pressing, then oldest first: blocked, then failed,
then done, then notifications that carry no status. `status::State`
already ranks them this way.

**Seen is not settled.** A window is in the list while either holds:

- it carries a notification, or
- its status is blocked or failed.

So a blocked agent stays listed until it is unblocked or its tool goes,
whether or not its window was visited. Once visited it is drawn
quieter (the dim ink, no gold) and sorts after the unvisited within
its group. Done still clears on a visit, as now: there is nothing left
to do about it.

Visited is the client's own state, a set of (session, window, the
status's sequence), kept beside the queue in `attention.rs`. A status
said again is a new sequence and is unvisited.

**The count.** The sidebar button's badge and the Dock's mark go on
showing the latest notification. The panel's key is also in the Go
menu with the count of what waits beside it.

**The stash.** A stashed window that is in the list shows its status's
icon on the stash's collapsed strip, in its row's place, so the strip
is not blank while something in it asks.

### Where, and how large

- `attention.rs`: the list's rows from each session's node (shown or
  parked), the ordering, the visited set.
- A new `waiting.rs` for the panel, on the pattern of `commands.rs`.
- `strips.rs`: the icon on the stash's strip.
- `shell.rs`: the action, its key, its menu item.

Client only. Medium. The ordering and the in-the-list rule are pure
and get tests.

### As built

- The list is `waiting.rs`; what waits, its order and what was visited
  are in `attention.rs` (`waits`, `order`, `visit`), the order tested.
- Visited is the app's own, not the session's: a second machine on the
  same session lists everything as not visited.
- A failure stays listed after a visit, as a block does; done clears.
- The stash's strip carries the most pressing status's icon.
- Not built: the count of what waits beside the menu's item.
- *Taken out again:* the panel, ⌘⇧J, its menu item, `waiting.rs`, and
  `attention.rs`'s `waits`, `order` and `visit` with the visited set
  (only the panel read it). The sidebar is the one place that shows
  what waits: a session's mark on its disc, and under a session not
  shown its windows that want the user, saying for what and since
  when. ⌘J, the Dock's mark, the sidebar button's badge and the
  stash's strip's icon stay.

---

## 3. Addresses

### Today

Two kinds of place can be written as text and followed with B3:

- a file, with a line or a character offset: `src/main.rs:42`,
  resolved against the window's directory on the session's host;
- a window in any session on the same daemon: `SESSION.N` or
  `SESSION.N:LINE`, the session by its id or a prefix of it
  (`apex-server/src/lib.rs`, `global_window`).

A place is a `Loc` (`apex-core/src/entry.rs`): an optional session, a
window's name or id, and a position. A `Loc` with a session makes the
UI switch to it. The client names a session on a host with a URL of
its own (`SessionUrl`: a provider, its argument, the session), which
is what the session picker and the recents file use: `sprite://devvm/x`.

What cannot be written down:

- a **file in another session** — only a window that is already open
  there, by a number that means nothing to a reader;
- anything on **another host**;
- and there is no way to **ask for the address** of where one is.

### Proposed

**One form: `apex://`, the session's id, and the place.**

    apex://SESSION/#N             window N
    apex://SESSION/#N:LINE
    apex://SESSION/abs/path       a file, by its path on the session's host
    apex://SESSION/abs/path:LINE

The session is named by its id, or a prefix of it of four or more, as
`SESSION.N` names it. An id is the session's for good, where a label
can change, and it is unique across hosts, so the address does not say
which host: the app finds the session among those it knows, on this
host first and then on any other it has listed.

**B3 on one goes there.** The plumber follows an address itself,
before any rule. The place becomes a `Loc`; the session part decides where it is looked
for:

- this session: an ordinary jump;
- another session the app has open or parked: the switch that
  `Loc::session` makes today;
- a session not attached yet: attached as a click on its row in the
  sidebar attaches it, and the jump made once it is up. The window
  shows the session coming, as it does for any attach.

A file that is not open in the target session is opened there, as B3
on a path opens it here.

**`Addr` copies the address of where the pointer is.** A builtin: in a
window, it snarfs the address of that window's file at the line of its
selection, or `#N` for a window with no file (a terminal, a page). In
the palette it is found by "address", "link" and "copy link".

**From outside apex.** `apex B ADDRESS` in a shell does what B3 does.
The app registers the `apex` scheme with macOS, so an address in a
note or a chat opens apex there.

### Where, and how large

- `apex-server`: the address's parser beside `global_window`, giving
  a session URL and a `Loc`; the default rule.
- `apex-client`: a jump to a session not attached (the pool's attach,
  then the pending jump that `pending_goto` already carries); `Addr`.
- `apex-cli`: `apex open` taking an address.
- `mac/Info.plist` and the app's open-URL handler, for the schemes.

No change to the protocol: a `Loc` already says all of it. Small to
medium; the scheme registration is the part that needs trying on a
real machine. The parser gets tests.

### As built

- The parser and the click's expansion are `address` and `address_at`
  in `apex-server/src/lib.rs`; the plumber follows an address before
  any rule, and says so in a dry run.
- `Acme::switch_for` looks for the session on every host the app has
  listed, and a file not open in the session come to is opened there.
- `Addr` is the client's own command; ⌘P finds it by "address" and
  "link".
- The app is registered with macOS for the `apex` scheme
  (`mac/Info.plist`), and takes what it is handed by gpui's open-URLs
  hook (`apex-client/src/opens.rs`): an address in another app goes
  where B3 on it goes, the session attached first when it is known
  and not open; one that arrives while the app is starting waits for a
  session to be up. Files and folders handed over the same way
  (`open -a Apex path`, Open With, the Dock) open in the session shown.
  `apex B ADDRESS` from a shell in any session follows one as before.
- Not built: `apex attach` handing over to an app already running. It
  starts `apex-ui` itself, a second app.

---

## 4. Hints that say what will happen

### Today

Holding ⌘ or ⌥ with the pointer over text draws a pill round what a
click would take: ⌘ for B3 (look, or open), ⌥ for B2 (run). The range
is found in the client, on each move of the pointer, from the text
alone (`Acme::update_hint`): an explicit range, the command's word, or
the run of file-name characters.

The pill shows what is taken. It does not show what becomes of it.
The same ⌘-click opens a file at a line, opens a URL in the browser,
switches session, hands the text to a language server for its
definition, or searches the window for the next occurrence — as the
session's rules decide, and a user's own rules change it.

### Proposed

**A short label beside the pill, saying what the click does.**

| Under ⌘ | Label |
|---|---|
| `src/main.rs:42` | Open at line 42 |
| `https://example.com/x` | Open in browser |
| `3f2a.7` | Go to window 7 in *work* |
| an identifier, a language server attached | Definition — lsp |
| an ordinary word | *(none: it is a Look, the default)* |

| Under ⌥ | Label |
|---|---|
| `cargo test` | Run in *devbox* |
| `Put` | Save |
| a tool's verb | → *tool's name* |

A label appears only when it says more than the default. A plain Look
has none, so most of a page of prose stays as quiet as it is now.

**How it is found.** The plumber can already walk its rules without
acting: a `Plumb` request with `dry` set returns a trace of what each
rule would do (`Server::plumb_trace`). The client asks for one when
the pill's range changes, and turns the trace's last line into the
label.

**It never slows the pointer.**

- The pill is drawn at once, from the client's own range, exactly as
  today. The label fills in when the answer comes, a frame or two
  later locally.
- One request per change of range, not per move. An answer for a
  range the pointer has left is dropped.
- Answers are kept by (window, range, the buffer's version, the verb),
  so moving back over the same text asks nothing.
- For builtins (`Put`, `Del`) the client answers itself, from the
  palette's table in §1.

**A dry run reaches no tool.** For a rule a tool owns, the trace must
stop at "would go to *tool*" without sending the tool anything. This
is to be confirmed for each kind of rule before the label is built on
it, and made so where it is not.

### Where, and how large

- `apex-client`: the request and its cache in `app.rs` beside
  `update_hint`; the label drawn with the pill in `text_element.rs`;
  the trace's line turned into words, which is a pure function with
  tests.
- `apex-server`: only if a dry run is found to reach a tool.

Medium. The risk is in the wording: a trace line is written for
debugging rules, and some will need a clearer form to read well as a
label.

### As built

- The label is under the pill, at its first rune, on the panel's
  paper: `Acme::hint_ask`, `hint_answers`, `hint_says_element`; the
  wording is `hint_words`, tested.
- A dry run was confirmed to stop before any tool, for every kind of
  rule. It did say it would open a file that is not there; it tries
  the next rule now, as the click does.
- The host's answers carry no mark of which question they answer, so
  they are matched to the questions in order.
- ⌥ says what one of apex's own commands does, and nothing for
  anything else: "Run" on every word is no news.
- What a ⌘-click would open or go to is said by the pointer, not in
  words: the link's hand wears a small round badge at its lower right,
  as Manifold's does (`cursor::wear`, `Acme::hint_pointer`), and no
  label is drawn. The badge is chosen from the same line of the trace
  (`hint_badge`, tested beside `hint_words`):

  | The click would | Badge (SF Symbol) |
  |---|---|
  | open a file (code, text, anything not below), at a line or not | `doc.text` |
  | open Markdown | `doc.plaintext` |
  | open a picture | `photo` |
  | open a PDF | `doc.richtext` |
  | open a directory (a path ending in `/`) | `folder` |
  | go to a window or a place in another session | `square.on.square` |
  | open a page in the browser | `globe` |
  | open with whatever this Mac opens it with | `arrow.up.forward.app` |
  | run a command | `terminal`, and the label too: which command is the news |
  | ask a tool | none: the label says which |

  The label is still drawn for a command, a tool, ⌥'s own commands, and
  on a system that lacks a badge's symbol.
- Not built: labels in terminals, and in a session served in-process.

---

## 5. Lenses

### Today

A lens is another way to see a window: a rendered preview over its
markdown, an agent's conversation over its terminal, the file
`$EDITOR` edits over the shell that ran it. When this was written it
was a second window standing in the first one's place, its *base*,
and lenses on lenses were a *chain*; it is now a **face** of the one
window, a second body the window has, with no id of its own
(`%12%conversation`), and what was the chain is the window's faces,
stacked in the order put on, the top one showing (DESIGN.md,
*Lenses*). Below, "the base" is the body under a face -- the window's
own, or another face -- and "the chain" the window's bodies. ⌘↩ runs
`View`, which tools answer by putting their face on or taking it
away.

Four gaps:

- **What is underneath is not said.** The handle's icon hints at it
  (a Del that returns to a terminal is drawn differently). Nothing
  names what is under, and three bodies read as one.
- **The base cannot be looked at** without removing the lens, which
  loses the lens's place and any state its tool does not keep.
- **A jump to the base shows the lens as it was.** B3 on
  `notes.md:120` with the preview showing brings the window forward
  and leaves the page where it was scrolled. DESIGN.md marks the fix,
  telling the lens's owner, as not built.
- **`View` is not shown** where it would do something.

### Proposed

**The chain is named.** The pointer on a lensed window's handle shows
what it is over, top first: *Conversation over Terminal (claude)*. The
sidebar's row for the window says the same in its second line. For a
chain of three, each is listed.

**Hold to look under.** While ⌃⌥ is held with the pointer on a lensed
window, the client draws the base in the lens's place; letting go
draws the lens again. With a longer chain, each press of ↓ while held
goes one further down, ↑ back up.

- It is a way of drawing, in the client alone. The chain does not
  change, nothing is replicated, the lens's tool hears nothing.
- No keys reach the base while it is shown, and no clicks but B1's
  selection and B3: looking under cannot become typing into the wrong
  window. A terminal under a conversation can be read and copied from,
  and that is all.
- The window's ring is drawn dashed for as long, so it is plain that
  what shows is not what the keys would go to.

**`Revealed`: a lens is told when a jump lands under it.** When a
jump (B3, `Goto`, a notification taken) resolves to a window that has
a lens over it, the lens's owner is sent

    Revealed { lens, base, at: Pos }

and does as suits it:

- Preview scrolls its page to that line (it already maps lines to the
  page by `data-line`, for following the source's dot).
- The agent's conversation ignores it: a place in the terminal's
  scrollback has no counterpart in the conversation.
- A tool that would rather the base were seen removes its lens.

The window is brought forward as now, whatever the tool does. A tool
that does not handle `Revealed` behaves as today.

**`View` in the tag.** Where a rule offers `View` for a window, the
tag's row of verbs includes it, drawn as the others are, and its word
is what B2 runs. On a lens it reads as what removing it returns to
(*Terminal*, *Source*), as the Del icon does now.

### Where, and how large

- Naming the chain: `sidebar.rs`, the handle's hover in
  `text_element.rs`. Small.
- Looking under: `main.rs` (which window is drawn in a place),
  `app.rs` (the keys and clicks withheld). Medium; the care is in what
  input is allowed.
- `Revealed`: a message in `apex-server/src/proto.rs`, sent where a
  `Goto` lands (`proposal.rs`); handled in `apex-tool` (the SDK),
  `apex-tool-preview`, and the bridge for tools in other languages.
  Large, being the protocol's; and the only part of these five that
  is.
- `View` in the tag: `Node::window_verbs` already knows. Small.

### As built

- **What a face is over is named** on the card of the sidebar's row
  (the pointer resting on it), where the directory would be: "over
  terminal", "over notes.md over terminal" (`sidebar::over`; the row
  itself is the showing face's name and nothing else). Not on the
  handle's hover: handles have no hover text to put it in.
- **Looking under** is ⌃⌥ held, `Acme::peeked`: the body directly
  under the showing face -- the window's own, or the face beneath --
  drawn in its place with a dashed ring. Nothing is
  taken while it shows -- no key and no click at all, since on a
  laptop ⌥ and ⌃ held make every click another button's. So it is for
  reading, not for copying from. A terminal looked at keeps its size.
  One level only: no ↓ to go further down a taller stack.
- **`Revealed` is not built, and Preview does not need it.** Preview
  already follows its source's caret: a jump that lands on the file
  moves the caret there, and the page scrolls to that line
  (`apex-tool-preview`, `follow`). That was read in the code, not
  tried. A message of its own would still be the way for a tool whose
  page has no line marks, or one that would rather take its lens away;
  it is the protocol's to add, with the collapse of its ways to go to
  a place (ARCHITECTURE.md §1).
- **`View` is in the tag** of every file Preview converts: its rule is
  a tag word now (`apex-server`, the default rules). An agent's
  terminal's is its tool's to say.
- **A lens is a face** (protocol 80; DESIGN.md "Names", "Faces, in the
  model"). The window is one: one id, one tag (the showing face's
  label and words while it shows), one status (the most pressing of
  what its bodies say), one notification, one row. `Del` in a face
  takes it away, ⌘W closes the window whole. `Revealed`, when it is
  built, names a face: `Revealed { face, at }`.

---

## Still to do

- Everything here seen in a running app.
- The app registered for the `apex` scheme with macOS (§3).
- A tool saying what its verbs do, for the palette and the hints (§1).
- The count of what waits, in the menu (§2).
- Hints in terminals (§4).
- Copying from under a face, which wants a key that is no button's
  modifier; and going further down a stack of faces than one (§5).
- `Revealed`, with the protocol's collapse (§5).
