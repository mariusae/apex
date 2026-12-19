# Interface audit

November 2026. An audit of apex as it is used: where input goes, what
the overlays do, what the user is told and can lose, and what can be
seen. This file tracks what it found, what was fixed, and what is left.

It read the client, the core and the daemon, computed contrast and
colour-blind separations from the themes' values, and looked at two
screenshots of the running app. **Nothing here was exercised in a
running window**, neither the findings nor the fixes: the fixes build
and their tests pass, and that is all that is known of them. File and
line references are as of the audit; they will drift.

The interaction model held up. What did not: saving and reconnecting
could lose work; the interface sometimes showed one thing and did
another; and much of the chrome was too faint to read.

The Acme palette is left exactly as it was, by request. Its known
faults are listed at the end.

---

## Fixed

Four commits: `a6a8b77` (the client: keys, palettes, editing),
`b24b6e8` (the daemon: saving), `1cb4c74` (ink and colour), and this
file's.

### Work that could be lost

- **Put asks the disk, not a flag.** A file changed on disk in the
  moment before a Put was overwritten silently, and once warned of, a
  second Put overwrote whatever was there, however much later. The
  disk is read just before writing; what is there that the buffer was
  not read from is refused once, for that content. A Put to another
  name that is already a file warns too.
- **A file that is not UTF-8 is never put back damaged.** It is shown
  as before, says so once in its directory's errors, and Put to its
  own name is refused. Under another name it is allowed.
- **A file is written whole or not at all**: beside itself, synced,
  renamed over the old one, mode kept, a link written through. In
  place, as before, where that cannot be done.
- **Putall tries every file** and says each it could not write.
- **A file deleted under its window** is flagged, keeps its text, and
  Put asks before writing it back.
- **⌘P and Return no longer close the window.** Del was the first row
  and chosen; its verbs come after the tag's words and tools, and no
  row is chosen until something is typed or the cursor moved.
- *(Taken back.)* A click on Del within half a second of the pointer
  being put there after a close was ignored, so that a double click
  closed one window. But the pointer is put there so that click after
  click closes window after window, and that is what it does again.
- **A paste cannot end its own bracket** and run what follows.
- **A terminal's shell is hung up before it is killed.**

### What was shown and what was done

- **Over a page, no text keeps the caret.** It stayed blinking in the
  window the pointer came from.
- **⌘↩ sends wherever the caret is in a strip**, not only with the
  pointer on the strip.
- **On a toast, ⌘W is the ringed window's**, as typing is.
- **On no window, ⌘W, ⌘M, ⌘S, ⌘R, cut, paste and undo beep.** They
  acted on the last text selected in, which nothing marked. Look, the
  palette, copy and select all still go there: they lose nothing.
- **⌘P is for the window with the keys**, else the last selected in.
- **A page's header and scrollbar ring their window**, and a key typed
  there goes nowhere; ⌘W closed the window from there with no ring,
  and on the scrollbar the keys went to a window beside it.
- **Under a warp the keys go where the caret went**: where it is
  headed.
- **A terminal the pointer is warped onto is told it has the keys.**
- **Nothing left up outlives a change of session**: a palette, a field
  being typed, the hints' questions.
- **⌘W and the wheel do not reach under ⌘P.**
- **⌥ held and let go arms no compose sequence**; only a tap does.
- **⌘O's Return waits for the query's answer.**
- **Modifiers are taken as they are when apex is back in front**: a
  control let go elsewhere no longer leaves the ctrl-tab walk up, or
  ⌥ alone looking under a window's face.

### What was not said

- **What the daemon refuses is in the errors**, not only its log.
- **A session that will not restore, and one that cannot be saved**,
  are said in the errors of a session a UI is on.
- **With no daemon to be had the app opens its window and says why.**
- **Ending a session from the shell** counts unsaved text with no file
  and says what is running.

### What could not be read

Every palette but Acme's; ratios are WCAG, worst case before → after.

| What | Before | After |
|---|---|---|
| Column tags' and the top row's words, at rest | 1.8–2.6 | 4.5–7.4 |
| Tag verb icons, at rest | 1.8–2.6 | 3.2–5.2 |
| Secondary ink on panels | 2.8–4.7 | 5.1–5.3 |
| A chosen row's second words | 2.8–4.1 | 4.5–5.5 |
| Secondary ink on tag, ground, sidebar | from 3.9 | ≥ 4.5 |
| Host crumb; process pill; label chip | 2.0–4.4 | ≥ 4.5 |
| Avatar initials | 2.0–2.4 | ≥ 4.8 |
| Empty column's hints | 2.1–4.3 | ≥ 4.5 |
| Stale gold; dark dirty dot (marks, 3:1) | 2.2–2.4 | 3.0–3.5 |
| The ring round the window with the keys | 1.9–3.0 | accent at 0.9 |
| An input strip's border with the keys | 1.5–2.0 | the accent |

Nothing is drawn smaller than 11 px.

For a red-green colour-blind reader (ΔE after simulation):

| What | Before | After |
|---|---|---|
| Terminal: closest pair of the six colours | 0 (green was blue) | ≥ 15 |
| A Look's marks against the paper | 4–12 | 16–24 |
| B3's wash against the selection, Spectrum dark | 2 | 10.6 |
| A diff's added and removed lines | tint only | `+` and `−` in a gutter |

A test in `theme.rs` asserts these for every palette but Acme's, and
another pins Acme's colours.

### Typing

- **In a text**: ⌥← ⌥→ by the word, ⌘← ⌘→ to the line's ends, ⇧ with
  any arrow selecting, ⌥⌫ a word, ⌘⌫ the line.
- **^K, ^D and ^B** are what the hand means by them, as the palettes'
  fields have them. Only a body a program keeps takes control
  characters as themselves.

### What was built the day before, unseen

- **⌘⇧J** (gone since, the list and its key: the sidebar shows what
  waits): its cursor is the row it is on, not a number into a list
  that changes under it; page keys; a count; a foot.
- **⌘P**: says how many more match and what its keys do.
- **A hint's label** stays in the window, and its questions are
  forgotten with the session they were asked of.

---

## Left to do

Sizes: small, medium, large, as in PERFORMANCE.md.

### Work that can still be lost

- ~~**Typing during an outage is dropped on reattach.** Keys are taken
  while the link is stalled; when it closes and comes back the replica
  is replaced, and a banner says the edits "were dropped". DESIGN.md
  §4.4 promises them in `+Recovered`; nothing writes it
  (`standing.rs:182`).~~ Done, both halves: a session whose link is
  not up is read-only (its log held, `Log::hold`: a beep, hollow
  carets, the banner saying so; terminals too), and what was typed in
  the moment before the loss was noticed and never confirmed is put in
  the session's `+Recovered` window when it is attached again
  (`Link::unsent`, `Proposal::Recovered`). Left: what was unconfirmed
  when the app quits is not kept; and a session that is offline cannot
  be scrolled, its view being the session's.
- ~~**A UI attaching takes the lead at once**, an automatic one too: a
  laptop waking fences the desktop mid-word (`daemon.rs:828`).~~ Done:
  the hello says whether the client means to lead (`Hello{lead}`), and
  nothing the app does by itself means to: a tab brought back, a link
  made again, the window's own at launch all watch where another
  client leads. The lead is taken by Take over, or by acting in a
  session that stepped aside (`standing.rs`). And the sessions not on
  screen are no longer blind after a drop: every tab's link is
  watched, shown or parked (`watch.rs`); a parked one that is stalled
  or down says so on its row, shows no marks until it is back, and is
  attached again by itself; a wake or a change of network asks every
  link at once.
- ~~**A closed dirty window is gone.** `track_closed` keeps paths, not
  text~~; that Del is armed is a line in errors, never times out, and
  shows nowhere on the window (`node.rs:1884`). Done, the first: a
  window closed with text that was nowhere else has it kept for a day,
  and ⌘⇧T or the sidebar's menu's Recently closed brings it back
  (`finder.rs`, `Closings`). Left: nothing on the window says Del is
  armed.
- ~~**Put trims trailing blanks in every window** (`autoindent` is the
  default): markdown's hard breaks change on disk. acme's rule, kept;
  to decide whether it is opt-in.~~ Done: only the lines made or
  changed since the file was read or last put are trimmed
  (`text::trim_trailing_blanks_since`); a line that is the file's own
  keeps its blanks. Left: a break typed new (two blanks at a line's
  end) is trimmed as autoindent's would be; Undo brings it back, and
  `Indent off` keeps it.
- **`End` in a window says nothing of running terminals**: it asks
  `session_clean` and then forces, so the daemon's fuller message is
  never shown; and unnamed text under 100 runes goes without a word.
  Small.
- ~~**A file deleted on disk shows `Get` in its tag and not `Put`**,
  being stale but clean; Put typed by hand does work. Small.~~ Done:
  a file gone from under its text offers Put, changed or not, and no
  Get (`Node::window_verbs`).
- **A dump restored after its clean file vanished** makes an empty
  buffer (`dump.rs` ~304). Small.
- ~~**Pressing ⌘ or ⌥ with B1 still down pastes or cuts at once**
  (`modifiers_changed`, 4544–4582): the laptop's chord. A sweep and
  then ⌘C, the finger not lifted, replaces the selection with the
  clipboard; in a terminal it is typed into the shell. To decide: act
  when the modifier comes up with no key between.~~ Done (MODEL.md,
  decision 2; `Trackpad::step`): in a text the chord is made as the
  modifier goes down and taken back, selection and clipboard as they
  were, by a key that comes while it is held; in a terminal it waits
  for the modifier or the button to come up, and a key first is no
  chord.
- **Programs on any host read and write the Mac's clipboard**, with no
  prompt and no mark (`clipboard.rs:82`, OSC 52). A setting by host,
  and something seen. Medium. Narrower than it reads: it is read only
  within five seconds of a key in one of the session's terminals
  (`clip::FRESH`), never what a password manager marked, and OSC 52
  only writes. And each read and write is in the app's log now, with
  its session (Help ▸ Show Logs). Left: the setting, and a mark on
  the window.

### Failures still unseen

- **A refused rename leaves the new name on the tab**: the errors say
  so now, but the name is not put back (`app.rs`, `rename_session`).
  Small.
- **B3 to a tool that is slow or dead**: one second, then nothing. No
  mark that it is pending. Small.
- ~~**A page that will not load** stops pulsing after 30 s; there is no
  error page (`web.rs`). Small.~~ Done: WebKit's word that a load
  failed is heard (`web.rs`, `fail`), the pulse stops at once, and the
  window says in the page's place what was asked for, why it did not
  come, and Get to try again. Only a load that hangs with nothing said
  still waits the 30 s, and WebKit's own minute to be called timed out.
- **A settings or profile file that will not parse** is defaults,
  silently. Small.
- **Keys typed into an exited terminal** are dropped. Small.
- **Scrollback is cut at 10 000 lines** (2 000 after a restore) with
  nothing said. Small.

### Still shown and done differently

- ~~**One function for where the keys go.** `key_view`, `key_window`,
  `key_term`, `key_down`, `menu_edit`, `window_at_pointer`,
  `view_key`, `command_target` and `scroll_wheel` each decide it.~~
  Done: `subject::decide` is the one they ask, the ring and the carets
  are drawn from what it said, and a table tests that what is ringed
  is what a click, a key and a command act on for each kind of place
  (MODEL.md). Left: the test is of the decision, not of a window
  drawn; nothing drives the app to see the ring where the test says.
- **Keys and clicks swallowed without a sign**: any key during the ctrl-tab walk
  that is not its own (Esc; the arrows and return once its cards are
  up); every key and click while looking under a face (a lens);
  the click that dismisses a palette; keys on a held window. A beep,
  at least. Small each.
- ~~**The palettes do not behave alike.** ⌘⇧O, the windows' menu (⌘⇧A,
  ⌘P) and ^F wrap at the ends, the rest stop; three matchers; page
  keys in two; ⌘⇧O and ⌘T open again where the others close. One palette type owning cursor,
  scroll, keys and wheel. Medium.~~ Done: one list (`list.rs`) under
  the windows' menu, ⌘⇧O, ⌘O, ⌘P and ⌘T. The cursor stops at the
  ends in all of them (⌘↑ ⌘↓, Home and End are the first and last);
  ↑ ↓, ^P ^N, ⇧Tab Tab and the page keys move it; the wheel moves the
  rows; the pointer chooses a row once it has moved; each one's key
  again closes it; one matcher (`apex_core::fuzzy`); twelve rows in a
  palette; and ⌘P's matches past the twelfth, which were counted and
  could not be come to, are listed. A test holds the four palettes to
  one script. Left: ^F's list and the folder pickers under a path and
  the directory, which are not on it (^F wraps, and matches by
  prefix).
- ~~**The finder (⌘⇧O) and the windows' menu (⌘⇧A) with nothing
  matching do nothing on Return.** (The finder's comment said a path
  could be opened as typed; it never was.) A typed row, as ⌘P has.
  Small.~~ Done: "Open “x”", always the last row, plumbed as B3 on
  the text would be; ⇧↩ from any row; and in the menu "New session
  “x”" for a name ⌘T would make.
- **The host form opens on the provider**, its hint saying to type the
  host; ⌘T never shows that a host failed. Small.
- **The standing banner covers tags and cannot be put away.** Small.
- **A press acts at once and cannot be taken back**: a process's ×, a
  host's ×, B2 on a command's dot (runs it again), a sidebar window's
  ×. Arm, then confirm. Small each. (A window closed so is now in the
  sidebar's menu's Recently closed, and ⌘⇧T brings the last back, with
  what was typed and not saved, for a day.)
- **The B4 menu opens with the last choice under the pointer**, so a
  bare click repeats it, whatever it was. (But never a word that
  destroys something: then it opens on its first item, or with the
  pointer above its rows. And on a window no tool offers a verb in it
  shows the window's own words, where it showed nothing.)

### Nothing says it is there

- **No tooltips anywhere**, and 26 places cut text short with no way
  to see the rest.
- **No first run.** INTERFACE.md's tutorial workspace is the proposal.
  ~~No Help menu.~~ Done: Help has the user's guide (a page in the
  session, or the Mac's browser), Keys (`+Keys`, every key and what it
  does) and Show Logs; About Apex is `+About`.
- ~~**Bound and in no menu**: ctrl-tab, ^F, the B4 menu, ⌃⌥.~~ Done as
  far as it can be: every key that is a binding is beside a menu's
  item (a test holds it), and those that are not bindings -- ctrl-tab,
  ^F, ⌃⌥, a terminal's ⌘↑ ⌘↓ ⌘⌥C -- are in Help ▸ Keys, which is made
  from the one list of keys (`keys::KEYS`). The B4 menu is a button's
  and is in no list of keys; the guide has it.
- **Feet with their keys** on ~~⌘⇧O, the windows' menu, ⌘T and~~ the
  overview, as ⌘P and ⌘O have. Done for the pickers: each foot says
  what Return does to the row chosen, and escape. The overview has
  none still.
- ~~**Words.** "Tab" and "session" for one thing; Find and Look, Copy
  and Snarf, Close and Del, in different menus; "Close Window" is the
  Mac's and "Close this window" is Del's~~; server and daemon. Done,
  but for the last: the menus say session; a menu's item is the Mac's
  name for the word it runs (Copy runs `Snarf`, Find… `Look`, Close
  Window `Del`), one item each, and the palette finds the word by
  either; File ▸ Close Window is apex's window and Window ▸ Exit the
  Mac's. And one noun each for a window put away: stashed (out of the
  tiling), folded (down to its tag).
- **The guide and MODERN.md disagree with the code** in a dozen small
  places: ⌘, is Settings, not Profile; four palettes, not six; ⌘\`
  is not bound; ~~Enter Full Screen is under File; ⌃⌥ is in
  neither.~~ (Full screen is under View; the guide's tables of keys
  and of built-in commands are written from `keys::KEYS` and the
  table of words, and a test fails when one is missing from them.)

### Larger

- **No input method.** Nothing registers gpui's input handler: no IME
  composition, no emoji picker, no dictation. Large.
- **No accessibility.** No VoiceOver roles or labels; Reduce Motion,
  Increase Contrast and the system's text size are not asked;
  handles, the stash and the sidebar have no keys (but its menu's:
  ⌘⇧A). Large.
- **apex moves the pointer in seven cases** (a new window, a grow or
  move, a close, a Look, a scrollbar click, the B4 menu, each frame
  of a glide) and there is no setting against it. Focus follows the
  pointer, so each moves the keys too. A setting, at least. Small.
- **Interface text does not scale** (⌘+ is the texts' only), and is
  eleven sizes from 11 to 16 px with no scale behind them. Medium.
- **No undo for the layout**: a move, a column deleted. (A close has
  one: ⌘⇧T, the window closed last opened again where the last column
  is, not where it stood.)
- **Hit targets** are under 24 pt but for the sidebar's button: the
  handle 12×23, verb icons about 13×17, Del first and hard against
  Snarf. Several appear only under the pointer.
- **No least size for the window**; the stash's fan runs off the edge
  past a dozen cards; the sidebar is not virtualized.

### Seen, in the screenshots

- **An input strip has no placeholder**: nothing says what typing
  there does.
- **A conversation ends above a tall blank band** before its strip.

---

## Acme, left as it is

By request. For the record:

- **Under a dark system appearance Acme is drawn with the dark
  formulas on its light colours** (`theme::is_dark` does not ask the
  palette): swept text and a preview's links at 1.0:1, code blocks at
  1.5, the sidebar's current row at 1.9. One line would mend it.
- **Dirty and "dirty and live" handles** differ only by 1.25 px.
- **B2's and B3's washes** are 1 apart for a deuteranope; the buttons
  and the inks tell them apart.

---

## Checked, and sound

- A clean buffer reloading from disk never overwrites typing.
- A tool's write is checked against the version and refused, never
  interleaved.
- Closing a tab, the red button, ⌘Q and Exit lose nothing: the session
  stays.
- The daemon restarted loses at most five seconds, and says what it
  keeps.
- A stalled link with unconfirmed edits is waited for; a Reconnect by
  hand asks first.
- Body, tag and panel text pass in every palette.
- States that matter differ by shape: clean, dirty and stale handles;
  working, done, blocked and failed.
- CRLF, a BOM and the last newline go round unchanged.
