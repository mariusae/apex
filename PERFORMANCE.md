# Performance

The goal: no latency or lag on any user operation. This file tracks the
work toward it: what was measured, what was done, and what is left.

It comes from an audit in November 2026 that read the client, the core
and the daemon, and took one CPU sample of the running app. File and line
references are as of the audit; they will drift.

---

## How it was measured

One 5-second `sample` of a release `apex-ui` on a 60 Hz display, while an
agent was working (its handle's spinner asking for every frame).

- The main thread spent 47% of its time drawing: about 3.7 ms a frame,
  if every refresh drew. That is an estimate from proportions, not a
  measured frame time.
- Of a frame: the terminal's paint 53% (gpui's `BoundsTree::insert`,
  from a `paint_glyph` per cell, 44% of the whole frame), prepaint 10%,
  the scene's sort 6%, `render` 6%, presenting 5%, layout 4%, the texts'
  paint 4%.
- The 100 ms tick, the socket and `sync()` together: under 1%.

Everything marked "est." below is an estimate from reading the code.
Nothing else was measured.

**To do first: a frame-time counter.** Behind `APEX_DEBUG`, the time of
each `render` to the end of its paint, and what asked for the frame.
gpui already wraps a draw in `measure("frame duration", …)`
(`ZED_MEASUREMENTS`). Until there is one, each item's gain is a guess.

To sample the running app without disturbing it:

```
sample $(pgrep -f 'Apex.app/Contents/MacOS/apex-ui') 5 1 -file /tmp/apex-ui.sample
```

---

## Done

November 2026. Built and the client's tests pass; not yet measured
against the numbers above, and not yet watched in a running window.

- **The ring and the keys onto and off a page** follow the pointer as it
  crosses, not at the next 100 ms tick. The mouse monitor in `web.rs`
  (`hit`) now sees the pointer's moves too and tells the tick loop when
  the page under the pointer changes (`web::crossings`). The tick stays,
  for what no event says.
- **A page's cursor** (the hand over a link) is set in the frame the
  page's message woke (`Acme::page_cursor`), not at the next tick.
- **⌘O's matches from the host** are taken in `sync()`, in the frame
  their message woke, not on the 40 ms timer. The timer stays for the
  in-process finder and the caret.
- **A terminal's rows are painted in one layer** (`paint_layer`), as a
  text's lines are: no `BoundsTree` insert per glyph.
- **The spinner asks for thirty frames a second**, not every refresh
  (`text_element::draw_again_at`, `SPIN_FRAME`).
- **A scrollbar asks for no frames**: its bar is always drawn and has
  no fade. One draw 0.4 s after its text stops, to put the bar back in
  its rest ink (`lane::in_use`); at rest, nothing.
- **A Look's ticks are made once a word, a version and a lane**
  (`Acme::look_ticks`), from the places the body's marks already have,
  and those are found only while a look goes on: a window with a word
  in its tag's Look is not searched at each key typed in its body.
- **`term_resize` returns early at the same size**: no `sync()` per
  terminal per frame.

---

## Left to do

Sizes: small (a few lines to a function, one file), medium (several
files, or state to invalidate), large (a change of structure).

### Latency: polling and blocking

- ~~**Socket writes block the UI thread.** `Outbound::send` and
  `Link::flush` (`apex-server/src/remote.rs:25`, `:327`) write and flush
  under a mutex with no timeout.~~ Done: the app's links queue what
  they send for a thread of their own to write (`remote::Outbound`,
  `Queued`), as the daemon's connections do, so a pipe that is full
  holds that thread and not the one that draws. Order kept, protocol
  untouched. A link being closed, and the app quitting, wait up to half
  a second for what was sent to be written (`settle`), and not at all
  for a link that has stood still that long. A tool's and a command's
  links write where they send, as before: they may end the moment
  after. Left: a frame is still made into its bytes on the thread that
  sends it (a 5 MB entry's cost, not its wait), and the queue has no
  bound.
- **A session switch destroys every page.** `park` and `adopt_parked`
  make a new `Webs` (`app.rs:931`, `:1217`), so each ctrl-tab back
  rebuilds and reloads each web view.
  - Fix: park the `Webs` with its views hidden. Medium: the wake and the
    I/O plane the handlers hold must stay valid, and parked pages keep
    their memory.
- **The daemon's save stalls every session.** `Event::Save`
  (`daemon.rs:600`), every 5 s while anything changes, on the daemon's
  one thread: every terminal's whole scrollback read to keep 2000
  lines, then encoded and written.
  - Cost: tens of ms with ten terminals (est.).
  - Fix: read only the tail rows (small); or build and write on a
    thread (medium).
- ~~**A remote attach is four ssh connections**, each try: `deploy`
  (uname, two hashes) before every attach, then the bridge
  (`app.rs:1926`); and one more per host per minute for the sidebar's
  listing.~~ Done: deploy once per host per run of the app
  (`providers::deploy_once`), and the built-in ssh shares one
  connection per host (`ssh_options`: ControlMaster), so an attach is
  one ssh and usually no new connection; a host that does not answer
  is given up on in ten seconds and asked for its sessions less and
  less often.
- **A terminal's flood is not coalesced.** One wakeup per pty read, a
  full grid diff for each, one UI wake per message (`main.rs:1222`), and
  every parked session tended per wake (`pool.rs:597`).
  - Cost: under `yes` the daemon's thread saturates and other sessions'
    keys wait behind it. Whether the UI starves is not verified.
  - Fix, each small: a wakeup-pending flag per terminal; drain the wake
    channel before polling; tend only the session that woke; cap
    publishing near 120 Hz.
- **The finder (⌘P) ranks on the UI thread, per keystroke**
  (`finder.rs:174`, `:357`). Its own test bounds 20k sections at 250 ms.
  `open_finder` outlines every open window before its first frame.
  - Fix: reuse the scorer for entries; cache outlines by buffer version.
    Small to medium.
- **`Edit` runs on the UI thread, a rune at a time.** The regex reads
  the rope through `char_at` (`regx.rs:510`), O(log n) each; each change
  is its own entry (`node.rs:1965`).
  - Cost: 0.3–0.5 s over 5 MB (est.); 100k substitutions, 100k entries.
  - Fix: a chunk cursor in `Text` (small to medium); a batched edit op
    (medium, the protocol's); off the thread with a version check
    (medium).
- **Starting up.** `$SHELL -l -i -c env` runs before gpui starts
  (`shell.rs:291`); `ensure_daemon` runs twice; `fonts::install` reads
  the font files.
  - Fix: the shell's environment on a thread, joined before anything is
    spawned. Medium: the order of `set_var` matters.
- **The ssh bridge's delayed ACKs.** Not verified: whether a non-tty ssh
  runs without `TCP_NODELAY`.

### Per-frame work

- **`diagnostic_news` copies every diagnostic window's text on every
  `sync()`** (`toasts.rs:59`), at least twice a frame.
  - Cost: 1–2 ms a frame at 1 MB of +Errors (est.).
  - Fix: key on the buffer's version. Small.
- **Look marks scan the whole buffer on every edit** once a tag holds a
  Look argument (`look.rs:274`; `text.rs:234` collects a `Vec<char>`),
  before checking whether the marks will show.
  - Cost: 5–15 ms a keystroke at 50k lines (est.).
  - Fix: check live first (small); search the rope's chunks (small);
    only the visible lines (medium).
- **`Buffer::dirty()` hashes the whole text once per version**
  (`buffer.rs:165`), asked from paint.
  - Cost: 3–5 ms a keystroke in a dirty 5 MB file (est.).
  - Fix: compare lengths before hashing. Small; derived state.
- **A buffer's page copies its HTML every frame** (`app.rs:4798`),
  before `place_html` looks at the version. And the input strip's text,
  twice (`main.rs:464`, `:492`).
  - Fix: compare versions first. Small.
- **A tag's head compiles regexes each frame.** `tag_words`
  (`plumb.rs:279`) sorts the rules and calls `Regex::new` per tag rule
  (`plumb.rs:95`, `:106`).
  - Cost: depends on the tag rules tools bring; not verified.
  - Fix: keep the compiled regexes (small); memoize the head per window
    (medium, invalidation).
- **A body's lines allocate before gpui's cache is asked.** Per line: a
  slice, the spaced copy and its map (`text_element.rs:1281`), a
  `font_for` (4 Strings, 2 Arcs). A line with tabs misses the cache
  (`retab`, `:1297`). A screen above the top is shaped for row starts.
  - Cost: 1.5–3 ms a frame at 8 windows (est.); one very long line is
    O(its length).
  - Fix: hoist `font_for` and `tab_width` (small); a line cache per view
    keyed on version, start, wrap and font (medium, invalidation).
- **A terminal's grid is rebuilt every frame**
  (`term_element.rs:193`), blank cells shaped and painted too.
  - Cost: 0.5–1.5 ms a terminal (est.), less now the rows are a layer.
  - Fix: skip spaces and trailing blanks (small); keep each row's draw
    by its generation (medium).
- **A status pill is cut a character at a time**
  (`text_element.rs:1636`), a `shape_line` each.
  - Fix: shape once and cut at the width. Small.
- **`locate` and `run_dot_near` run several times per mouse move**
  (`app.rs:3964`, `runs.rs:197`). Small each; keep the last answer.
- ~~**Words at work have the window drawn at every refresh**: the
  band over a status ("Running") and over a working window's row in
  the sidebar asked for the next frame always
  (`shimmer::paint_work`).~~ Done: only while the band is on the
  words; off them, nearly half of its three seconds, it asks for the
  frame it is next on them (`work_rest`). Left: a working window's
  handle still turns forty times a second where it is drawn
  (`paint_spinner`), each frame the whole window's.
- **Idle frames at 10 a second**: while a toast is up (`app.rs:1882`),
  and for 30 s after a page's load that never reports (`web.rs:1453`).
- **One root view.** Any `cx.notify()` builds and paints every window.
  Windows as cached gpui views would let a ring's move or a spinner's
  turn paint only what changed. Large; less pressing while a whole
  frame is a few ms.

### Memory, not latency

- **The daemon's log may never compact** buffer, window, layout or meta
  shards (`daemon.rs:1989`). Read from the code only: check with
  `Log::len` first. Small if so.
- **Undo is capped by groups (1000), not bytes.** A reload is one edit
  holding the old and the new text (`buffer.rs:197`), so a file
  rewritten often can pin gigabytes, in every replica and snapshot.
  - Fix: a cap in bytes. Small, but deterministic across replicas.
- **Exec records are never pruned** (`state.rs:741`), and all are
  scanned on every append (`lib.rs:1234`).
  - Fix: skip the finished (small); prune them (medium, a state change).
- **Opening a file copies its text about fifteen times**, entries
  holding a `String`.
  - Cost: a 20–40 ms hitch at 5 MB (est.).
  - Fix: `Arc<str>` in entries. Medium; the wire is unchanged.
- **A reload does whole-file work on the daemon's thread**
  (`lib.rs:1111`): reads, two ropes, two or three hashes.
  - Fix: stat first, hash the bytes (small); reload by diff (medium).
- **Every attach serializes the whole session** on the daemon's thread
  (`daemon.rs:848`), a one-shot CLI command's too.
  - Fix: an attach with no replica for one-shots. Medium, the
    protocol's.

### Smaller

- The 2 s rescan stats on the daemon's thread (`lib.rs:1064`): a hung
  network filesystem stalls it.
- `Put` writes synchronously (`lib.rs:454`).
- A terminal's Look rebuilds its whole scrollback's text
  (`term.rs:471`).
- A session switch reads and writes the recents file (`shell.rs:1361`).
- The overview's cards snapshot every session's text each frame
  (`switcher.rs:282`).
- `attention::tick` runs once per window's loop, not once per app.
- `WebEvent::Key` and `page_keys` are dead: nothing sends them.

---

## Checked, and fine

- The text is a rope: insert, delete and line lookup O(log n); a key is
  two small entries.
- A body's drawing copies no whole buffer; its first line and its
  scrollbar's bar are O(1).
- The socket wakes the UI by event; there is no poll timer on it.
- `theme::theme()`, `fonts::ui()` and the like are atomics and statics.
- SVG icons are cached in gpui's atlas.
- Every `evaluate_script` is async and fires on a change, none per
  frame.
- A page's requests (`apexfile://`, `apextool://`) each run on their
  own thread.
- The animations all end: the caret's glide (90 ms), the ping (1.45 s),
  what B2 ran.
- Tiling is O(windows) and runs on a change.

## Not looked at

`standing.rs`, `procs.rs`, `shelf.rs`, `webbar.rs`, and how the toasts'
elements are built.
