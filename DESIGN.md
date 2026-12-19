# apex — design

`apex` is a modernised acme: text-first, mouse-oriented, plumbing everywhere,
fast and simple. It keeps acme's interaction model and adds what acme lacks
for today's work: a client–server split so the UI can detach and re-attach
locally or over ssh, embedded terminals for running coding agents, and an
extensibility API that does not depend on 9P or a mounted filesystem.

This document is the source of truth for the architecture. Sections marked
*v1* are in scope for the first milestone; everything else is design intent.
The current gpui prototype (`acme-gpui`) is the seed of the client.

---

## 1. Goals and non-goals

Goals:

- **The acme experience.** Three-button mouse, tags, columns, B2 executes,
  B3 looks, chords, everything is text. Colours, fonts and geometry follow
  plan9port. Speed is a feature: no perceptible latency for local editing.
- **All state on the server.** The UI is a renderer plus an input device. A
  client can detach at any time and re-attach with full fidelity; the
  server keeps scrollback and history and serves them on demand.
- **Remotable.** `apex attach host` over ssh is the remote story. Files stay
  where the server runs; nothing is synchronised.
- **Agents.** Terminal windows are first-class. An agent runs in one and
  drives the editor through the same CLI a shell script would use.
- **Extensibility at least as good as acme's**, with few concepts, exposed
  through the `apex` command (tmux-style) and a typed protocol for programs.
- **Modern extensions fit:** LSP, formatters, file watchers, agents.

Non-goals (for now): multiple simultaneous UI clients editing the same
session ("single player mode": one UI attachment per session at a time), a
plugin language, a configuration language, web windows, persistence of the
server's state across restarts (its logs; the sessions are kept, §12),
Windows.

### Terminology

- **Session**: what tmux calls a session — a whole workspace (its shards,
  layout, windows, terminals) living on one server. A server hosts many.
- **Attachment**: the fenced identity a client gets when it attaches to a
  session. Leases are granted to attachments. A client may hold several
  attachments at once, to sessions on local and remote servers.
- **Connection**: a socket. Connections drop and resume without affecting
  attachments or sessions.

### Principles

- **Nothing is ever lost.** Whenever the system must set something aside —
  unflushed edits from a fenced attachment, a buffer overwritten by `Get`,
  a disk change under a dirty buffer — every version is kept and shown,
  with provenance, in a `+Recovered` buffer or in the tag. Silent discard
  is a bug.
- **State on the server, rendering on the client.** The client is a
  renderer and input device with a replica; if it lacks data for an
  operation it hands the operation to the server (§5) rather than blocking.

---

## 2. Overview

```mermaid
flowchart TB
    subgraph server["server (one per host)"]
        direction LR
        logs["logs + snapshots<br/>fencing / attachments"]
        core["state machine (core crate)<br/>plumber, Edit language"]
        io["ptys / files / procs<br/>file watcher"]
    end
    ui["UI client (gpui)<br/>state machine<br/>(core crate, leader for its shards)"]
    cli["apex CLI / scripts<br/>win, Watch, ..."]
    tools["tools: lsp, agent<br/>formatter, ..."]
    server <-->|"attach protocol<br/>(unix socket / ssh stdio)"| ui
    server <-->|"control protocol<br/>(same frames)"| cli
    server <-->|"control protocol"| tools
```

Three kinds of process:

- **Server.** A daemon, one per host, hosting many sessions. Owns the logs
  (in memory), sequences or stores every change, runs ptys and external
  programs, watches files, hosts the plumber. Runs where the files are.
- **UI client.** Attaches to one or more sessions (one OS window each).
  Mirrors each session's state, renders it, and while attached *leads* the
  shards a user edits (buffers, windows, layout) so editing never waits on
  a round trip.
- **Tools.** Anything else: the `apex` CLI, shell scripts, `apex lsp`, an
  agent harness. Tools read state and *propose* changes through the server.

The **core crate** (`apex-core`) is shared by server and client: buffers,
selections, undo, plumbing rules, built-in commands, and the state machine
that applies log entries. The Edit language is its own crate (`apex-edit`,
§8a) that core depends on. Neither has UI, I/O or a dependency on gpui, so
both nodes run the identical code and hold the identical state, and the UI
is a separate layer that only reads state and emits entries.

---

## 3. Model

### 3.1 Nouns

Four nouns, mirroring acme's files:

| noun | acme equivalent | contents |
|---|---|---|
| **Buffer** | `File` | id, name, rope, version, undo history, the file as read and as it is now (dirty and stale are said of them) |
| **Window** | `Window`/`Text` | id, tag view, body view, kind (`text` \| `term` \| `web`), column slot |
| **Event** | `event` file | the log itself: edits, selections, layout changes, executions |
| **Command** | writing to `ctl`, B2 | "execute this string in the context of that window" |

A **view** is `(buffer id, q0, q1, origin)`: acme's `Text`. A window has a
tag view and, for text windows, a body view. Two windows may view one buffer
(Zerox) with independent selections and origins; an edit in either shows in
both, undo is per buffer, and only the last window on a dirty buffer warns
on Del. Every tag is its own buffer. `+Errors` is a buffer.

Terminal and web windows have no body buffer; their body state is a
server-owned emulator grid or page.

### 3.2 Shards

State is partitioned into **shards**, each an independent replicated state
machine with its own log and its own lease. A shard is either *leasable*
(its lease moves between attachments) or *pinned* (its leader is fixed and the
lease never moves):

| shard | one per | entries | default leader |
|---|---|---|---|
| `buffer` | buffer | `Create`, `Edit{version, q0, nd, text, group}`, `Undo/Redo{version}`, `Clean{version}`, `Disk{hash?}`, `Rename`, `ViewAdd/Del{view}`, `Select{view, q0, q1}`, `Origin{view, off}` | server |
| `window` | window | `Create{tag, body}`, `Font`, `Exec{text, handler, at}`, `Status{exec, Done\|Failed\|Unknown}`, `Delete`; *as built also* `Tab`, `Indent`, `TagExpand`, `Live{by}`, `Working{by}` | server |
| `layout` | session | `Init{top}`, `ColNew/Del/Resize`, `WinPlace{window, col, at}`, `WinRemove`, `WinResize`, `Snarf`, `Exec` from column tags and the top row; *as built also* `Arrange{r, cols}`, `Status`, `Visit{from, to}`, `NavPop{back, at}` (the navigation stacks, `Layout{nav_back, nav_forward}` of `Loc{name, pos}`) | server |
| `term` | terminal | `Rows{seq, rows: [cells]}`, `Cursor`, `Mode`, `Resize`, `Exit` | server, **pinned** |
| `metalog` | session | `ShardNew/Del`, `Attach/Detach`, `LeaseRequest/Release/Grant/Reclaim{shard, attachment, epoch, seq}`, `PlumbRuleInstall/Remove{attachment, priority, predicate, action}`; *as built also* `Set/Unset{owner, key, value}` (settings, the session's or an attachment's) | server, **pinned** |
| `registry` | server | `SessionNew/Del/Rename` | server, **pinned** |

The **metalog** is the session's authority on everything *about* shards
rather than in them: which shards exist, which attachment holds which lease
at which epoch, every transfer or reclaim, and the plumbing rule table
(§8), so a reader can tell what happened and why. Fencing is decided there
and enforced by the log store against its latest state. Layout
cross-references windows and buffers but, being leasable, cannot be the
source of truth for what exists. The server-wide **registry** lists
sessions.

**Views (selections and origins) live in the buffer shard**, not the
window shard: a buffer edit adjusts every view on the buffer, so `Select`
and `Edit` must share one sequence or replicas could interleave them
differently and disagree. Column tags and the top row have views too.

Cross-shard operations are several entries in several logs with no
atomicity between them. acme has none either. Zerox is a `layout.WinNew`
plus a `window.*` entry naming the buffer and version; the reader tolerates
seeing them in either order.

### 3.3 The state machine

```
state(shard) = apply*(snapshot(shard, N), entries N+1..)
```

Rules that keep both nodes identical:

1. `apply` is deterministic and pure: no clock, no randomness, no I/O.
2. Anything with an effect is an **exec entry** (§5) naming its handler.
   `apply` records it as state; the node matching the handler performs the
   effect and its outcome comes back as further entries referencing the
   exec's sequence. **Effects fire on live observation only, once**: a
   performer acts on an exec it sees arrive at the head of a live stream,
   never while replaying a tail on attach or restart, and appends
   `Done{exec_seq}` or `Failed{exec_seq, reason}` (or `Unknown` after a
   crash between the two — at-most-once, the right default for a shell
   command; `Put` is idempotent anyway).
3. An edit to a buffer adjusts every view on that buffer (selection and
   origin), in one place in the core crate, exactly as acme's `textinsert`
   walks `file->text[]`.
4. Snapshots are a pure function of the log prefix. Either node may take one.
5. Divergence is detectable: nodes hash shard state at attach and
   periodically; a mismatch is a bug in `apply`, surfaced immediately.
   Tests feed random entry sequences to two instances and compare.

Terminal grids are the one thing not reconstructible from their raw input
(the emulator has no serialisable state), so terminal entries are grid rows,
not pty bytes. The raw pty byte stream is still logged to disk for
`apex term log`, search and agent transcripts, but correctness never depends
on replaying it.

---

## 4. Leadership: attachments, leases, fencing

### 4.1 Attachments

An **attachment** is explicit and server-issued (`apex attach` creates one,
recorded in the session's metalog), with a monotonically increasing id.
Leases are granted to attachments, never to connections. A dropped
connection does not end an attachment: the client reconnects, presents its
attachment id, and both sides resume from the last acknowledged sequence,
keeping their tails. Nothing is lost on a network blip.

Resuming is decided per shard, and the two directions differ:

- Shards the attachment **leads** (buffers, windows, layout): the client is
  ahead of the server, not behind. It flushes its unflushed tail; there is
  nothing to replay.
- Shards the attachment **follows** (terminals, tool-led buffers): the
  server chooses, by size, between replaying the tail since the last
  acknowledged sequence and sending a fresh snapshot. If the tail is larger
  than the snapshot (or over a fixed threshold), it re-snapshots — an hour
  of agent output is a huge tail and a small grid. Time away is only a
  hint; bytes decide.

Proposals addressed to a leader whose attachment is disconnected are held
briefly, then rejected with "leader unreachable" so tools retry rather than
hang. Once the attachment is fenced, proposals go to the new leader.

*As built:* a client that has lost its leases (another UI attached and
took them) sees it in the metalog it follows, and shows it: the square
at the top-left of the top row fills red, the session's tab in the
title bar fades into the strip (its name greyed, "fenced" after it),
and the window title says another client leads.

*As built, notifications:* the same square is the session's, and is
otherwise inert, so it is where the session says a tool is asking for
the user: an agent ready for more, a build done. A notification is a
window's -- the one it is about, where taking it goes -- so notified is
a window state beside dirty, live and the rest, and the session is
notified while any of its windows is. It is kept in the metalog
(`MetaOp::Notify{attachment, window}`, `Unnotify{window}`), in
`Meta::notifications` oldest first: one a window, so a window notified
again keeps its place in the queue. Kept there and not in the window's
shard, the daemon orders it and no lease is involved; one whose window
has gone counts for nothing (`Node::notifications`,
`window_notified`). It goes when the tool retracts it, when the user
attends to it, when its window goes, and when the tool that raised it
detaches (the `Detach` entry takes it, as it takes the attachment's
settings), so a tool that dies leaves nothing waiting. On the wire,
`ClientMsg::Notify{window}` raises one and `Unnotify{window}` lowers
one: a tool only what it raised, a UI any, since attending is the
user's. The user attends to a window by taking its notification from
the square, by a click or a key in it (B4's menu too), or by already
being in it when the notification comes. Being in a window is the
client's own business, never the daemon's: the window is active while
the pointer, which the keyboard follows, is on it and apex is in front.
A client catching up dismisses a notification that has come to its
active window at once and never draws it, telling one that came from
one already there by the entry that raised it (`Notification::at`);
the tool still sees it raised and lowered, as it would any the user
attended to. Coming to a window that is already notified is not
attending to it: that one stays.

A notified window's handle says so, and nothing else of the window
does (its header was once tinted, and pjw's face once sat on the
handle): as the notification comes, a ring ripples out of the handle,
the disc it leaves behind a pale halo of the accent round it, there
until the notification goes. Dirty, live or working still shows in the
handle itself, and a halo is a shape apart from any of their colours.
Every handle shows it: a tag's, a folded column's, a stash card's.
(The sidebar's row for a window draws none: its glyph is the icon of
the status that waits, and its session's row carries the mark.)

A notification moves nothing. (It once did: `Node::notice`, proposed
as the daemon recorded one, undid a maximize that hid the window so its
haloed handle would show. A status that rearranged the columns under
the user was the louder thing, and so it went.) A window hidden behind
one grown to its column or the row is not on screen, and so its status
is said where windows not in sight are: the sidebar's row for it (the
only place a status is said in words but its tag: on a second line,
for one that waits for the user), the session's square
and ⌘G, which takes the user there.
A stashed window stays stashed: its card, if under the top one, is drawn
out of the bunch far enough to show its handle and the start of its
name (each further notified card as far again), keeping its place in
the order; a click on it brings it back, as on any card.

The session's square says
nothing of it -- it filled with an azure once, which the face in the
tab (below) made one signal too many -- but a click on it still takes
the oldest: the window is revealed and the pointer landed on it, as a
new window is, and its notification dismissed; the next click takes the
next. ⌘J goes across every tab the app has open, and by more than the
notifications: by what wants the user (`attention::wanting`), which is
every place whose look does (`activity`: blocked, or done or failed and
not seen) in every session the app holds a replica of -- what needs the
user first, then what failed, then what is done, the oldest of each
first -- and after them a tool's bare notification. It goes to the
place after the one with the keys, round again from the last (what is
blocked stays in the set though its notification has been taken, the
daemon raising one only as a status changes), the tab it is in brought
forward first when it is not this one, and a beep (`NSBeep`) when
nothing wants the user. The order of the bare ones across sessions is
the app's own, since the entry that raised each is a sequence in its
session's metalog and means nothing beside another's: the client keeps
a queue of what it has seen, in the order it saw it
(`attention::advance`), each session's own in the order the metalog has
them. The Dock icon carries the symbol of the set's first on a disc of
its tone -- no count -- and still bounces once for a notification that
comes while no window of the app's is in front; the sidebar button's
badge is the set's first in another session. What comes to want the
user out of sight is posted to the Mac besides (`notify.rs`: what needs
the user unless its window is in sight; what is done or failed only
while apex is not in front; once for each change, taken back when
attended to; a click goes there as ⌘J does). Mark All Seen (the File
menu's, the word `Seen`) takes the notification of everything done or
failed in every session, and leaves what is blocked. The session's row says it with the one mark at its avatar's
corner (`activity::corner`; Peter J. Weinberger's face said it once,
as Plan 9's faces(1) has, and is gone), and the row changes in no other
way: a row is a wide thing to colour, and the colour that suits a
handle galls across that much of it. So a
session wanting the user shows from any other tab; a parked session's entries arrive off the window, so each
window looks at its tabs' queues on its tick and draws the strip again
when that changes. With no window of the app's in front, a notification
coming to any session it has open, shown or parked, bounces the dock
icon once (`requestUserAttention`, informational): each tick compares
every session's notifications, by `at`, with the last tick's, and a
session seen for the first time brings no bounce for what it already
had. `apex notify [-win=WIN]` notifies a window, `$winid`
by default, from a script and waits until the user attends to it.

### 4.2 Leases

Every shard has exactly one **leader** at any time: the holder of its lease.
Only the leader appends to the shard's log; everyone else **proposes** to
the leader (§5). The lease carries a **fence epoch**, bumped on every
transfer and every reclaim.

- On attach, the UI attachment takes the leases for `layout`, every
  `window`, and every `buffer` it shows, in one bulk grant. It takes further buffer
  leases lazily as it opens them. Editing, selecting and rearranging then
  happen locally with no round trip; entries stream to the server
  asynchronously, batched per frame.
- `term` shards are **pinned** to the server: the lease never moves. The
  client is a follower that renders rows and proposes keystrokes. Terminals
  therefore never suffer lease loss.
- A tool may take a `buffer` lease for exclusive multi-step work (an agent
  rewriting a file). While it holds it, the UI's edits to that buffer become
  proposals routed through the tool, so human and agent edits are serialised
  without interleaving. Tool leases have a TTL so a crashed tool cannot lock
  a file forever. This is opt-in; the default for tools is to propose.

### 4.3 Fencing

Every append and every proposal — terminal keystrokes included — carries
`(attachment id, fence epoch)` for the shard. The server's log store, which
every attachment must go through, refuses anything stale. A client that still
believes it leads cannot append, cannot propose and cannot type into a
terminal.

### 4.4 Transfer and reclaim

Both are driven through the metalog, and a new UI attachment always
tries the first before the second:

- **Transfer** (cooperative): the server appends `LeaseRequest`; the holder,
  if connected, flushes and appends `LeaseRelease{seq}`; the server appends
  `LeaseGrant{new holder, epoch+1, seq}`. Lossless.
- **Reclaim**: the holder does not answer within a short deadline (it is
  disconnected or wedged). The server appends `LeaseReclaim{epoch+1, last
  flushed seq}` and grants from there; the old attachment is dead from that
  instant, whether or not it ever returns. The deadline is the one timeout
  that is not garbage collection, and it is safe because a reclaim is only
  ever lossy, never incorrect. Other timeouts only collect attachments
  nobody will resume and expire tool leases.
- **Recovery**: a fenced client re-attaches only as a *new* attachment,
  takes fresh snapshots, and re-submits its unflushed tail as
  base-versioned proposals. Where versions still match they apply and
  nothing is lost; where they don't, the text goes into `+Recovered` with
  provenance (attachment, time, base version) so work is un-sequenced
  rather than lost.

The UI flushes every frame, so the unflushed tail is milliseconds of typing.

*As built.* Transfer is not: a UI that is given the lead has the leases
reclaimed for it at once, with no request to the holder. What is built
is who is given it. A UI's hello says whether it means to lead
(`ClientMsg::Hello{lead, client}`); one that does not -- everything an
app does on its own account: tabs brought back, links made again -- is
given the lead only where that takes it from nobody (no UI leads, or
the one that does is the same client's own attachment, left on a link
that dropped), and else joins watching (`daemon::takes_lead`). The
lead is taken from another client only by the user.

Recovery is built as far as text goes, by another road than
re-submitted proposals. A client whose link is not up sequences
nothing (`Log::hold`): its session is read-only until the link is
back, so the tail that can be lost is what was typed before the loss
was noticed. That tail -- the text a link sequenced in buffers past
what its daemon confirmed (`Link::unsent`) -- is kept when the link is
let go, and the next link made for the session asks whoever leads it
to append it to a `+Recovered` scratch window (`Proposal::Recovered`,
`Node::recovered`): a line saying which client typed it, then a
section a buffer, its name and the text. A run the daemon proves to
have had after all (its buffer went that far and holds the text) is
left out. It is the text alone: not re-applied where it was typed, no
base version, and deletions are not recorded (the daemon's copy still
has what was deleted). What was unconfirmed when the app quits is not
kept.

Every entry records the attachment and epoch that wrote it. `apex log`
shows provenance: "this edit came from the agent's attachment".

---

## 5. Proposals and commands

Tools write through one verb:

```
propose(shard, base_version, ops) -> Accepted{seq} | Rejected{current_version}
```

The server routes a proposal to the shard's current leader (itself
included); the caller never learns who that was. A proposal is applied
atomically and in order within its shard, so a formatter's hundred edits
travel as one proposal and cannot interleave with typing. There are no
cross-shard proposals.

Commands are what B2 does, and they are **log entries**, exactly as acme
writes every B2 and B3 to its `event` file:

```
Exec{ text, window, at_seq, handler }      handler ∈ { leader, server, tool(name) }
```

The leader appends the exec like any entry (provenance, and `apex events`
shows what was executed). The node matching `handler` performs it and
appends the outcome. Resolution of the handler is recorded in the entry so
it replays as data:

| command | handler | outcome |
|---|---|---|
| `Cut Paste Snarf Undo Redo Look Edit Font Zerox`, layout commands | leader | concrete entries, no round trip |
| `Put Get`, `New` on a path, `Newterm`, `\|cmd <cmd >cmd`, unknown words (shell) | server | proposals the leader applies; terminal rows |
| words a tool registered for (`Definition`, `Format`, ...) | tool(name) | proposals |
| B3 text | server (plumber) | a further exec, or a window |

This is acme's model where a tool may consume an event and act instead of
acme, made explicit. Locally the split is invisible; remotely it is ssh's:
editing is instant, running things costs one round trip.

The `|cmd`, `<cmd`, `>cmd` forms are commands whose input is the selection.
The input text is not stored in the entry: the exec sits at a sequence and
any replica reconstructs the text from the state there. What the entry does
carry is the buffer id, its version and the range, because the exec lives in
the window log and the text in a buffer log; cross-shard ordering must never
be guessed. The output, being an effect, returns as a proposal against that
version.

**Handlers also give the client a fallback.** A command the client can
satisfy from mirrored state runs locally; one it cannot — `Look` past the
mirrored part of a huge buffer, `Edit` over paged text — it appends with
`handler: server`. The server evaluates it and proposes the resulting
selection and origin; the client's ordinary "not in view, page it" path
fetches the text. Full mirroring (§6.1) is therefore an optimisation, not an
invariant.

**Proposals may be intents; entries are always concrete.** A proposal is
either concrete ops against a base version (a formatter that diffed the
version it read) or an *intent* the leader evaluates against its exact
current state and lowers into concrete entries: `Reread{read}` (the
result of `Get` or a file-watch reload), an Edit program (`apex edit`), a
selection by address. Intents have no base-version race, because the leader
runs them on the live text.

The lease never moves for a server-side action. `Get` on a client-led buffer
is: leader appends `Exec{Get, handler: server}` → server sees it live, reads
the file → server `Propose{Reread}` → leader diffs, appends the edits
and `Clean{version}` → server appends `Done`.
`Put` is the mirror: server applies its replica to `at_seq` (the entries are
ahead of the exec on the same stream), writes the file, records the hash so
the watcher ignores the event, and proposes `Clean{version}`. Handing the
lease to the server instead would cost two transfers, stall typing while the
server held it, and open a fencing window on a buffer being edited.

`Clean{v}` means *clean as of version v*; dirty is derived as "current
version ≠ clean version", so typing during a slow `Put` leaves the buffer
correctly dirty afterwards. Between the exec and its `Done` the UI knows a
`Put` is in flight and shows it; a `Failed{exec, reason}` is shown in place
rather than as an `+Errors` line that scrolls away.

*As built (`apex-server/src/proposal.rs`).* The server never writes a
shard it does not lead. Every effect it has on buffers, windows or the
layout is a value of one `Proposal` enum — `OpenWindow`, `NewWindow`,
`TermWindow`, `Reread`, `Clean`, `Rename`, `ReplaceRange{version}`,
`Errors`, `Status`, `Look` — which the leader lowers into entries with
`proposal::apply`. In-process the client applies proposals the moment the
server returns them; over the socket they travel as `Propose` messages.
Only `ReplaceRange` and `Clean` carry a base version; the rest are intents
lowered against the leader's live state, as this section says. The
handler predicate is not a general predicate yet: `Handler::Server` is
resolved by the leader at exec time from the command table.

---

## 6. Protocols

One schema (protobuf), one framing (length-prefixed messages), two
"services" on it. Transport is a Unix socket locally. Remotely,
`apex attach host` runs `ssh host apex attach -stdio` and speaks the same
frames over the pipe — no socket forwarding, no daemon beyond sshd. gRPC is
not the transport (HTTP/2 over stdio is awkward and the attach path must be
the fastest thing in the system); it can be a later gateway.

### 6.1 Attach protocol (UI ⇄ server) — *v1*

Tuned for one thing: the client mirrors only what it can see.

```
client → server
  Hello{session, attachment?: id}            attach to a session, or resume an attachment
  Take{shards}                               bulk lease request (on attach)
  Append{shard, epoch, entries}              leader appends (incl. Exec), batched per frame
  Propose{shard, epoch, base, ops}           for shards it doesn't lead (term input)
  Page{term, rows: range}                    demand-page scrollback
  Ack{shard, seq}

server → client
  Welcome{attachment, fenced?: reason}
  Grant{shard, epoch, seq} | Deny
  Snapshot{shard, seq, state}                full buffer / window / layout / term grid
  Entries{shard, from, entries}              tail, or server-authored rows
  Propose{shard, base, ops}                  server asking the leader to apply
  Ack{shard, seq}
  Hash{shard, seq, hash}                     divergence check
```

- Buffers a window shows are mirrored in full by default (acme loads whole
  files; they are bounded by what a person opens), so `Look`, `Edit` and
  B2 built-ins run locally. Where a buffer is too large to mirror, the
  client pages it and hands those commands to the server (§5).
- Terminal scrollback and `+Errors`-like unbounded output are demand-paged
  by row range. Attach sends the visible grid (a 200×50 grid is ~50 KB).
- Frames coalesce per display refresh; nothing is sent per keystroke.
- Attach and re-attach are the same code path: snapshot plus tail per shard,
  lazily per shard as windows become visible.

*As built (`apex-server/src/{proto,daemon,remote}.rs`).* Framing is
postcard with a `u32` little-endian length prefix — the entries already
derive serde, so one schema serves the log, snapshots and the wire;
protobuf stays an option for a gateway. What differs from the sketch:

- **No `Take`/`Grant` round trip.** `Hello{session, name}` makes a new
  attachment, grants it every leasable shard, and answers `Welcome
  {attachment, snapshot}` with the *whole* state (§12 on its size). A
  client that attaches while another holds the leases reclaims them at
  once — single-player mode collapses transfer-then-reclaim to reclaim.
  The fenced client stays connected and sees its appends refused. Resuming
  an attachment by id, `Page`, and `Hash` are not implemented yet.
- **Mirror logs.** The client runs its `Node` over `Log::mirror`, a log
  store built from the snapshot that assigns the same sequence numbers
  the server will store. The client leads with no round trip at all;
  `flush` ships `Append{shard, entries}` for every led shard, the server
  answers `Ack{shard, seq}`. Leases are derived from the log store on both
  sides (`Log::held_by`); the metalog is streamed to the client like any
  followed shard.
- **Shard creation is a fire-and-forget request.** `CreateShard{shard}`
  (sent by the mirror's hook) is processed by the server before the
  `Append` that follows it on the same connection, and the grant it makes
  (creator, epoch 1) is the one the mirror assumed. `DeleteShard` likewise.
- **Terminal input** is not a `Propose` but its own messages (`TermKey`,
  `TermPaste`, `TermResize`, `TermScroll`); the server's log store still
  fences them by connection. `OpenFile` and `Plumb` ask the server to look
  at the file system and answer with a proposal.
- The daemon keeps a follower replica of the whole session (the "view")
  for execs and snapshots, and forwards the metalog before any other
  shard so a client learns of a shard before its entries.

*As built, the wire (`proto.rs`, `proposal.rs`; postcard frames, u32 LE
length):*

```
client → server
  Hello{session, name, kind, attach?}     attach; a UI ships its ~/.apex/attach
  NewSession{name}                        make a session labelled name (idempotent); its host's profile runs
                                          (Hello/EndSession/RenameSession name a session by its id, a
                                          unique prefix of it, or its label; Sessions lists {id, label};
                                          Ended{id, label})
  ListSessions · RenameSession{from, to} · Stop · Ping{t}
  Append{shard, entries}                  entries this client sequenced as leader
  CreateShard{shard} · DeleteShard{shard}
  TermKey{term, key} · TermPaste · TermResize · TermScroll{term, delta}
  TermText{term, p0, p1}                  snarf a terminal range (answer: a Snarf proposal)
  TermRead{term, from, to}                a terminal's lines, scrollback included → TermLines
  OpenFile{col, ctx, name}                the server reads the file and proposes OpenWindow
  TermAgain{col, dir, resume?}            a closed terminal again: a shell in dir, its program resumed
                                          as a restored one's is (the client's recently closed)
  WinAgain{dir}                           Win in dir, for a transcript closed there
  WindowAgain{col, window}                a window of text closed and kept, again: the server reads its
                                          file and proposes WindowAgain
  Plumb{ctx, text, dir?, edit_only, dry, at?, sel?, alt?, reverse, verb?}
                                          B3 / apex plumb / B; at: the pointer, sel: what was taken,
                                          reverse: shift-B3; verb: a rule's verb at the pointer
                                          instead of plumb (cmd-B3 is Def)
  PlumbAck{id, ok}                        a tool's answer to a Plumb it was handed (the Plumb names
                                          the rule that matched, so a tool with several can tell)
  RuleAdd{rule, priority, mine} · RuleRm{id}
  Propose{id, proposal} · Applied{id, result}
  Env{set} · EnvImport{vars} · Set{key, value, attachment?} · Kill{targets}
  EndSession{name, force}                 the session ended: killed, everyone cut off (Ended)
  Named{name, group, pid, cmd}            what a program is called: the entry of its process
                                          group (the shell the server started) takes the name in
                                          the top row, ps and Kill; a group the server did not
                                          start is adopted under pid until this connection goes
  Io{stream, frame}                       the I/O plane (WEB.md §1): Request opens a stream
                                          the client numbers; Body, End, Reset

server → client
  Build{protocol, id}                     first frame, frozen: refuse another protocol version
  Welcome{attachment, snapshot} · Entries{shard, entries} · Ack{shard, seq}
  Propose{id, proposal} · Applied{id, result}
  Sessions{names} · Error{text} · Pong{t} · Env{vars} · RuleAdded{id}
  PlumbTrace{lines}                       a dry run's report
  Plumbed{ok, why}                        a plumb asked here is over: taken, or why not
  Plumb{id, ctx, verb, text, dir, groups, at?, sel?}
                                          a rule named this tool; answer PlumbAck within a second
  Io{stream, frame}                       Response{status, headers}, Body, End, Reset
  Ended{session}                          the session this connection was on is gone
  TermLines{term, text}

proposals (tools and the server → the leader; applied by whoever leads)
  OpenWindow{col, from?, name, text, hash, select_line?} · NewWindow{col, name} · TermWindow{col, name, term}
  Reread{buffer, version?, read} · Clean · Rename{buffer, window, name} · Disk
  Switch{session, window?}                 show another session (by id, prefix or label), at a
                                           window there: the leading UI switches to it
  ReplaceRange{select, dir?, buffer, version, q0, q1, text}
                                                       select: pipe output, left selected as acme's |
                                                       does; else a tool's write, dot left alone as a
                                                       write to acme's data file leaves it
  Insert{buffer, version, at, text, follow}            at a point, the selection left alone (win);
                                                       follow: a dot at the point moves past the text
  Errors{dir?, text} · Snarf{text} · TermName{window, name}
  CommandStart{name} · CommandExit{name} · Status{ctx, exec, status}
                                          (the top row edited without moving seltext: a command
                                          ending never steals where keys and looks go)
  Look{ctx, text, reverse} · ClientDo{verb, args}     the last resort of a plumb; a UI's own verbs
  Exec{ctx, text} · Edit{window, program} · Select{view, q0, q1}
  Live{window, by?}                                    a process behind a window
  Working{window, by?}                                 work going on behind a window
  Builtin{ctx, text}                                   a word's own meaning, the rules already asked
  PutTrimmed{buffer, version, runs, hash}              Put's trim: blanks deleted as one undo step, then clean
  Goto{loc} · Nav{back}                                a jump; Back and Fwd along the stack
  OpenPage{col, page} · Navigate{window, url}          a page (ARCHITECTURE.md §5); one at an address moved
  Reload{window} · PageScroll{window, scroll}          a page loaded again everywhere; a buffer page scrolled
```

*As built, versions:* the daemon's first frame on every connection is
`ServerMsg::Build{protocol, id}`: `PROTOCOL`, a number in `proto.rs`
bumped by hand with every change to anything on the wire (messages,
proposals, entries, ops, state, since postcard is not self-describing),
and the build id, a hash of the workspace sources computed at build time
(the same on every target), which only says which binary it is. The
variant stays first and unchanged. A client of another protocol version
stops at that frame with an `Unsupported` error that says what to do:
`apex stop` on its machine (its sessions are kept, the programs in
their terminals end), then attach again (Reconnect, ⌘⇧R). Builds of the same protocol talk
to each other, so a rebuild for a bug fix in the client needs no
restart of the daemon. The daemon is
never restarted behind the user's back: its sessions may hold work. When
the local daemon refuses at startup, the app opens an in-process window
showing the error, pointed at the session so Reconnect tries it again.

### 6.2 Control protocol (tools ⇄ server) — *v1*

Same frames, request/response plus subscription:

```
Read{buffer, range|addr}                     text at the latest flushed version
Info{window|buffer|layout}
Propose{...}                                 §5
Exec{window, text}
Subscribe{shards?, since}                    stream of entries (the acme event file, generalised)
Lease{take|release, buffer, ttl}             opt-in exclusive editing
Term{new|send|read|log}
Plumb{text, context}
```

Reads answer from the server's replica, which lags the leader by
microseconds locally or by link latency remotely; every answer carries the
version it is valid at.

### 6.3 Schema sketch

```proto
message Entry   { uint64 seq = 1; uint64 attachment = 2; uint32 epoch = 3; oneof op { ... } }
message Edit    { uint64 version = 1; uint64 start = 2; uint64 end = 3; string text = 4; }
message Select  { Part part = 1; uint64 q0 = 2; uint64 q1 = 3; }
message Rows    { uint32 first = 1; repeated Row rows = 2; }        // Row = repeated Cell
message Cell    { uint32 ch = 1; uint32 fg = 2; uint32 bg = 3; uint32 flags = 4; }
message Propose { Shard shard = 1; uint64 base = 2; repeated Op ops = 3; }
message Exec    { uint64 window = 1; string text = 2; uint64 at_seq = 3; Handler handler = 4; }
message Done    { uint64 exec_seq = 1; }   // also Failed{reason}, Unknown
```

---

## 7. The `apex` command — *v1 subset marked ●*

The CLI is the stable public API. Scripts never see the wire.

```
● apex server [--socket P]           start the daemon (also auto-started by attach)
● apex ls [host]                     list sessions on a server
● apex new-session [host/]name       create a session
● apex attach [host/]session [--stdio]  attach a UI to a session (transfer, else fence, other UI attachments)
● apex detach                        drop the current attachment (leases return to the server)
● apex new <path>...                 open files (windows in the current column)
● apex win list|del|move|resize      layout
● apex text read <buf> [--addr A]    read a buffer or address range
● apex edit <buf> '<Edit program>'   run the Edit language (a proposal)
● apex sel <win> [q0 q1]             read/set a selection
● apex snarf [<win>[:<addr>]]        copy stdin, a selection, a reference's text
● apex paste [<win>[:<addr>]]        what ⌘V would paste, printed or put there
● apex show <win> [q | :line]        bring a place on screen, nothing else moved
● apex exec <win> '<command>'        as if B2
● apex events [--since N] [--shard S] stream entries as JSON lines
● apex term new|send|read|log        terminals
  apex plumb <text>
  apex lease take|release <buf>
  apex lsp ...                       LSP bridge (§8)
  apex log [<shard>]                 provenance
```

Configuration is a script of `apex` commands run at server start
(`~/.config/apex/init`): plumb rules, tools to launch, defaults. Client-side
settings (fonts, scale) are `apex` commands the client interprets. There is
no configuration language.

*As built (`apex-cli`).* `apex` is the command; the gpui client is
`apex-ui`, which `apex attach` launches. Every subcommand attaches to the
session as a **tool**: it receives the same snapshot a UI would, reads
from its own replica, and proposes to the leader — there is no separate
control protocol, only `Propose{id, proposal}` / `Applied{id, result}` on
the attach protocol, plus `NewSession` and `ListSessions`. A session with
no UI attached is led by the daemon itself, so scripts work headless and
a UI that attaches later takes over what they did. `apex attach` starts
the daemon if the socket does not answer. Implemented: `server ls
new-session attach [-stdio] new open win text edit sel show exec events term
plumb B env set cat lsp label awd version`; flags are Go's (`-flag=value`)
and `apex help` documents everything, `apex help <topic>` included;
`apex ps` and `apex kill` see and end what the server runs (the
`Running` list behind the top row's names: pid, name, origin, start
time, directory, command line). `apex end-session [-f] [NAME]` ends a
session: refused while a window there is unsaved unless forced; else
its commands and terminals are killed, everything attached gets
`Ended` and is cut off (a window on it goes offline saying so, a
parked one is dropped), and the daemon goes on for the others; the
picker's `end` on a session row does the same, on the host through
`apex end-session` there, and so does `End` in the top row, which then
closes the window. `End` asks as `Del` does, by `Del`'s rule
(`winclean`): each modified file warns in +Errors, once for what it
holds, and the session stays; `End` again with nothing changed ends it
whatever the daemon's own check would say. `End -f` ends it at once. A program says what it is
called with
`Named`, so `apex tool lsp` is `lsp` in the top row, not `apex`: the
server renames the entry of the announcer's process group (the exit
reports the new name too), or adopts an announcer it did not start for
as long as its connection lasts, ending it by pid. What a script
(`profile`, `attach`) leaves in the background, `apex tool lsp &`, is
adopted the same way, its own entry; and a command is over when it
exits, not when its pipes close, so the script is gone from `ps` and the
top row while the tool it started lives on.
`apex tool win` and `apex tool lsp` announce themselves once, after
attaching. `WIN` is an id or a unique substring of a window's name. Not yet:
`detach lease lsp log`, the init script.

Every session is a URL: `local:///name` on this machine's daemon
(`local` is the pseudo-provider that takes no argument),
`ssh://user@host/name`, `sprite://box/name` — scheme is the provider,
authority its argument, path the session. A daemon's first session is
`default`. The selector lists this window's session, the recent ones
(`~/Library/Application Support/apex/recent-sessions`, latest first),
this machine's, and for a remote window the destination's; what is typed
filters them, and typed as a name or URL and not listed, becomes
"Create …" — a bare name is `local:///name`, so making a session never
lands on the current window's provider by accident. "Rename this
session…" renames it on its daemon, attachments staying attached
(`RenameSession`; sessions have ids inside the daemon, names are labels).

Commands run as plan9port acme runs them: `rc -c command`, with `$winid`
set to the window's id (or the last selected window's), and `$%` and
`$samfile` naming the window's file; `$acmeshell` names another shell.
The `rc` is [mariusae/rustrc](https://github.com/mariusae/rustrc), a
drop-in port of plan9port's; the app carries it beside `apex` for this
machine and for each remote target, `deploy` puts both in `~/.apex/bin`
on a destination, and the daemon puts that directory and its own on the
session's PATH. Without an `rc`, commands fall back to `sh`.

`apex attach dest/session` (or a URL) goes through `providers.rs`. A *provider* is an executable `apex-remote-<provider>` on the
PATH, called as `apex-remote-<provider> DESTINATION COMMAND`: it runs COMMAND, a
single shell command line, on the destination with stdio connected —
ssh's own convention, and `ssh` is the built-in provider, so `user@host`
needs nothing. Other destinations are `provider:name` (`sprite:mybox`)
and need only that script (`providers/apex-remote-sprite` is one: `sprite exec
-s "$1" -- sh -c "$2"`). This keeps the rule that there is no
configuration file: the provider script is the whole configuration. The
destination needs nothing but the provider's access. We ask `uname -sm`,
pick the `apex` we carry for that OS and architecture (the Mac app
bundles `linux-amd64`, cross-compiled statically against musl with Zig
as the linker, and its own `darwin-arm64`), compare its sha256 with
`~/.apex/bin/apex` there, upload it over ssh's stdin if it differs, and
run `~/.apex/bin/apex -session=S attach -stdio`, which starts the
daemon on the host if it must and copies bytes between its stdio and
the daemon's socket. The bridge knows nothing of frames; the UI speaks
them to the child's stdin/stdout exactly as to a socket. A remote
window's selector lists the host's sessions (`apex --ensure-server ls`
there); "Local sessions" leads back. Remembered sessions are
`host/session`; one that cannot be reached at launch falls back to the
local `local` with the error in `+Errors`. `APEX_SSH` names the ssh
program, which the tests point at a script running the commands under a
scratch HOME.

---

*As built, session identity:* every session has an identity, a UUID
minted when it is made and recorded as the second entry of its metalog
(`MetaOp::Identity{id}`, so every replica knows it from its snapshot),
and a label for people (`MetaOp::Label{label}`, appended again on a
rename, so attached clients learn the new label from the log). The
daemon keys sessions by id and resolves whatever names one — the id,
a unique prefix of four characters or more, or the label. A label starts
with a letter, then lowercase letters, digits and `-`
(`providers::valid_label`, checked by the daemon, the CLI and the
picker alike). Commands
and terminals get `apexsession` = the id and `apexsessionlabel` = the
label; `apex ls` prints `label<TAB>id`; a window is nameable anywhere
as `id.N`: a bare id or name is the session at hand's, and the CLI
takes a `SESSION.N` argument as choosing that session for the command.
The socket names the daemon, not a session, and stays as it is.
*Places across sessions:* a `Loc` carries the session it is in (by
identity; `None` is the session at hand) and names a window by name or
by id as digits, so `<session>.<win>` is a place anywhere. A `Goto` or
`Nav` (Back, Fwd) whose place is in another session is not landed by
the node but handed to the UI as a switch (`Node::take_switches`);
the UI switches to that session (parking this one, taking or attaching
the other by its identity) and lands there once it is up. `current_loc`
records the session, so the navigation stack spans sessions and Back
returns across them. `Proposal::Switch{session, window?}` is the same
for a tool that only wants the session shown (`apex switch`, the tool
API's `switch`, the bridge's `switch`, Go's `Switch`); `apex B
session.N[:line]` makes the `Goto`. All of this is within one daemon:
a session id is meaningful anywhere but is acted on where its daemon
is. *Intended, not built:* places across daemons go through the client
UI, the one party that knows several — as a URL scheme the app
registers (`apex://<session>/<win>`), so a tool on any host emits a
URL the plumber already carries and the app resolves the session id
against its known hosts and switches, by the same path as `Switch`.
*Since:* what follows the session in that URL is a name and an address
as anywhere else (`apex://SESSION/%12%conversation:@3`): "Names".

*As built, profile and attach:* two scripts, named by what they
configure. The host's `~/.apex/profile` is the session's setup on the
daemon's machine; the client's `~/.apex/attach` is its own per
attachment, the UI's tweaks. On one machine both live in the same
`~/.apex` and each runs once in its role. (A third, the creator's
`~/.apex/session` shipped in `NewSession` to provision hosts with no
profile of their own, was built and then dropped, for now: a host
configures itself.) A new session runs one `rc` on its host that
sources the host's profile, as a
command named `profile` with output in `+Errors`, and `apexsession`,
`APEX_SOCKET` set, and `EDITOR` to `apex-editor`, a link
beside the binary the CLI knows by name as `apex editor` (editinacme:
the file plumbed to edit, exit when its window goes; one word, since
zsh and rc do not split `$EDITOR` into words). Beside it too, and
`$BROWSER`, is `xdg-open`, the same binary under the name programs
call to open a URL or a file (gh, cargo doc --open, git web--browse,
anything on a Linux host without a desktop): its one argument is
plumbed from the working directory, as B3 on it would be, and it
exits non-zero when no rule takes it (`ServerMsg::Plumbed`, which
`apex plumb` also reports; the daemon's own verbs have no asker). The
binary's directory leads the session's PATH, so the link shadows a
host's own xdg-open there. The profile's environment at its
end is the session's: the server prefixes the script with an exit hook
(rc's `fn sigexit`, sh's `trap ... EXIT`) that runs `apex env -import`,
which sends the shell's whole environment (`ClientMsg::EnvImport`);
against the environment the profile was given, variables set or changed
are set in the session's and dropped ones unset, the shell's own
bookkeeping (`pid`, `status`, `path`, `PWD`...) ignored. rc exports
lists (`\x01`-joined) and functions (`fn#name`) as variables, so a
profile's `fn g {...}` works in every terminal and B2 command. The rc is
run in its own process, not embedded: rust-rc forks for pipelines and
`&` with the interpreter running on in the child, no fit for the
threaded daemon. `apex env KEY=VALUE` (`ClientMsg::Env`) still sets
the session environment from anywhere at any time. A client's
`~/.apex/attach` runs the same way on every attach (`Hello` carries it),
with `apexattachment` set, so `apex set` there records the attachment's
own settings (`MetaOp::Set{owner}`, dropped on detach); `apex set` from
the profile records the session's. Clients resolve a key through their
own settings, then the session's. `Preview` is a live pipe through a
converter (WEB.md §3, built): `Preview.EXT` names a command that reads
the file on stdin and writes HTML (`apex md` for Markdown, `cat` for
HTML and SVG unless set), the server keeps one rule per such extension
running `apex tool preview $file`, and the tool renders the buffer into
an HTML window beside it as it changes: a preview (kind `Preview`) at
FILE's path. `Preview` alone
names the app a rule's `-client=preview` falls back to, else Quick
Look. The client moves a file's bytes on the I/O plane (WEB.md §1) one
way, `apex-blob:` ("Bytes"): its version, watched or not, the chunks it
lacks or a patch, a version written. A stream belongs to its
connection, so fencing changes nothing. A remote preview is a watch
feeding a local copy under a path mirroring the host's, ended with the
previewer's process, the file's window, or the lead. `CONNECT
host:port` tunnels bytes to the host's network and `http(s)://` is
fetched by the host (stage 2, built). `apex io` is the plane from a
shell; `apex cat` (with `-watch`) and `apex put` are a file's bytes.

## 8. Extensibility

acme's tools port directly because the event model is the same, generalised:

- `win` → `apex term new`.
- `Watch` → twenty lines over `apex events`.
- acme-lsp → `apex lsp`: subscribes to versioned buffer edits, feeds language
  servers incrementally (the log *is* an incremental sync protocol), writes
  diagnostics into a buffer, and installs plumb rules so B3 on an identifier
  goes to its definition. Formatting is one proposal.
- Agents run in a terminal window and **edit files directly**; the server
  detects the edits through the file watcher (§9): a clean buffer takes
  them as proposals, a dirty one is flagged stale with `Get` in the tag,
  and by the nothing-is-lost principle a person's unsaved edit and the
  agent's write both stay visible. The CLI is a second door for agents
  that want to read selections, open windows or write to `+Errors`; a
  harness that needs exclusivity may take a buffer lease.
- **Plumbing** is a rule table, as in acme, with two additions. Tools
  install and remove rules at runtime, with a priority, as **metalog
  entries**: the table is replicated state, the client can display it,
  `apex log` shows who installed what, and a tool's rules are tied to its
  attachment — when the tool detaches or is garbage-collected, a metalog
  entry removes them.
  A rule may target a tool, which may **NACK**, after which the server
  falls through to the next matching rule. Predicates are richer than
  acme's: file type, syntactic context ("in a comment"), selection shape.
  So "LSP handles identifiers in source files; paths in comments get the
  default" is two rules, and only the tool a rule names is consulted. The
  exec entry records the chain (rule matched, tool NACKed, next rule
  fired), and `apex plumb --dry-run` shows it. Bidding — every plumber
  voting on every B3 — is deliberately not the model: it makes each click
  wait for the slowest plumber and its outcome hard to predict; a rule
  that fans out to several tools in priority order emulates it if ever
  needed.

*As built (plumbing):* the rule is `PlumbRule{verb, unlisted, owner,
text, file, kind, isfile, isdir, action, to}` in the metalog (`PlumbRuleInstall{id,
attachment, priority}`), owned by the session (`SERVER`) or by an
attachment, whose rules go with it. A **verb** is the command a rule
answers: `plumb` is B3; any other verb is offered in the window's
**tools menu** on B4 (shift-click without a fourth button): libdraw's
`menuhit` as mariusae/plan9port's acme pops it up (`client/menu.rs`, the
numbers and colours menuhit's) — the verbs the rules offer this window,
opened so that the last one chosen sits under the pointer, which is
warped onto it, so a click alone repeats it; tracked while the button is
held, the item under the pointer highlighted in negative, none outside;
released on an item it runs as B2 would, released outside nothing runs;
more than 25 items scroll. A rule may be **unlisted**
(`Rule::unlisted`, `-unlisted`, the bridge's `unlisted`), which keeps
its verb out of that menu without taking it away: B2 still runs it
wherever it is written. It is for verbs that want a place or an
argument and would only crowd the menu -- a word a tool writes into its
window to be clicked where it stands (apex-acp's `Allow Always Deny
Never` on the line asking), or one that means nothing without what
follows it (`Mode plan`, `Resume ID`). Whether a verb is listed is the
rule's to say, not the window's, so the same word may be a menu item
for one tool and a thing to click for another. `exec` is unlisted by
its nature: it is every word, and so no word. Verbs are not written
into tags either: apex does not put a rule's word there. A tool may furnish its own window's tag
(`set_tag`, the text after `|`), as apex-acp does with `Send` — that is
the window saying what it is for, not the rule table leaking into tags.
B2 on a verb's word walks the rules with it, ahead of the shell.

*As built, claiming a word apex knows:* a word resolves the same way
wherever it is written -- typed in a tag and B2'd, picked from the tools
menu, `apex exec`, a tool's own exec -- and the order is one: a rule that
claims the word here, then apex's own meaning of it, then the shell.
Acme has this through the event file: a program holding a window's
`event` sees every command in it, built-ins included, with a flag bit
saying whether acme knows the word, and may write the event back for acme
to perform it (`exec.c`, the `nopen[QWevent]` test before `exectab` is
consulted). Apex has no event file, so the claim is a rule, and the bar
for claiming is that the rule says which windows it is about -- `-win`,
`-file` or a kind -- since a claim on `Put` is a claim to *be* Put, and a
rule that says nothing about where it applies would be making it
everywhere. `Node::claimed` answers this from the replicated rule table,
so every node agrees and it costs nothing when nothing is claimed; a
claimed word resolves to `Handler::Server` whatever it means, so the walk
runs where the rules are.

Three answers, and apex's own meaning is the last step of the walk, as
opening a file is for B3. A tool that **takes** the word has defined it:
nothing else happens. A tool that **declines** hands it back, and the
walk goes on to the next rule and at last to the built-in
(`Proposal::Builtin`, which performs a word's own meaning without
resolving it again, so a tool cannot loop by re-issuing the word). A tool
that **never answers** has decided nothing: the walk goes on, but the
built-in does not run, because silence is not a decision and `Get` would
reload a generated window over a tool that merely died
(`Server::plumb_failed`, beside `plumb_next`). The budget for an answer
is a second for B3, which is a search, and ten for a verb, which may be
the work the word names -- a formatter claims `Put`, reshapes the buffer,
then declines so the ordinary `Put` writes the tidy text. A `Plumb`
carries where it came from: `at`, the pointer or dot as a `Span`, and
`sel`, what was swept or the selection the pointer was in; a click
sends `at` alone. A verb B2 took from a window's body carries `word`
too, where that word was -- acme's event file says where a command
was -- so that a word written into a list acts on the item it is in,
wherever dot is (`ExecOp::from`, `Proposal::ExecFrom` for a client
that does not lead the window). The expansion is acme's, one for one (`look.c`'s
`expand`/`expandfile`, `apex_core::expand`), and runs on the server,
where the files are, at the start of the walk: from the pointer, the
text runs over `isfilec` characters to the first colon on the right (a
scheme's `http:`/`https:` colon excepted), back over file, address and
regexp characters, then over address characters after the colon; when
the name before the colon is a window's name or a file relative to the
window's directory (an empty name, `:12`, is the window's own), that is
what B3 took, with the address text up to white space (`123:1` gives
line 123, the rest ignored as acme's `address` stops there; `#12` a
character); a `http://` or `https://` run is taken whole; otherwise the
word (acme's `isalnum`). A sweep or selection is taken as it is, still
read for a name and address. (*Since:* a name is also `%N` and a face,
`%12%conversation:3`, taken whole and gone to by apex itself; and the
address after any name is any Edit address: "Names".) (*Since:* where
that finds no file or URL, a click's path is read again without what
stands around it -- `(src/x.rs:12)`, `**src/x.rs**`, `src/x.rs.` at a
sentence's end, all of which acme's regexp characters and full stop make
names no file has. Only what reads as a path, or has an address. And a
document's line is read as it is drawn, `expand::drawn`, its escapes
off: a prompt's `ref_.rs` is `ref\_.rs` in its conversation's text.) The rules see
that text; when none takes it, a file opens at its address (acme's `look3` after plumbing) and
anything else is looked for in the body of the window B3 was in, its
tag's included, as acme's look3 searches (`ct = &t->w->body`) -- not in
the text last selected with B1 (`seltext`), which a window never
selected in (one `apex new` made) is not, so its looks went off into
whichever window was; only outside a window (the top row, a column's
tag) does the look go to `seltext`. Not from a terminal's or a
page's own text (a B3 without `at`/`sel` spans from a window whose
body is not text): there is nothing there to look in, and a look must
not go and select in another window; that plumb is refused. `apex plumb -win=WIN`
plumbs as from a window, dry runs included. `alt` is no longer sent. Left out:
`<name>` as an include file. Actions: `Edit` (open in the session), `Run` (a host command,
the selection on stdin), `Client{verb,args}` (a `ClientDo` proposal to
the UI, which may refuse; a headless leader always does), `Tool(name)`
(`ServerMsg::Plumb` to the attachment of that name, `PlumbAck` within a
second or taken as NACK). *As built, the tool API:* `apex-tool` is the
Rust API for tools, a curated surface on `Remote` with nothing of the
wire or the replicated state showing through: `Tool::attach(name)`,
`next_event` (`Plumb`, `Edit`, `Renamed`, `Deleted`; `None` when the
session is over), `answer(plumb, taken)`, `offer(Rule)`/`withdraw`,
`new_window new_page open read replace append insert_following select
selection show show_line line rename tag set_tag set_clean set_owner
set_live set_working notify unnotify notified alive delete exec exec_in
errors watch unwatch set setting`. `notify(w)` asks for the user's
attention about a window (§4.1, notifications) and `notified(w)` says
whether the window still is, false once the user has attended to it; `alive` says whether the
session is, which is how a tool with no window of its own -- one that
only offers verbs on others' windows, or only raises notifications --
knows it is over. `tag`/`set_tag` are the
user's half of a window's tag, what follows `|`: the words before it
are apex's own and stay the leader's business. `new_page` makes a window whose body is
HTML, shown as a page: a tool with something to show that is not text
keeps one window and writes it again with `replace`, rather than opening
a window a turn. `set_working` is the pulsing handle (§11). A rule whose
verb is a word apex knows claims it where the rule applies, and
`answer(plumb, false)` hands it back to apex's own meaning of it
(§6.2). `open` is a jump (acme's plumbing a `file:line`: the origin
on the back stack, the line selected and shown, the mouse warped there);
`show` is acme's `show` after `addr=`: the place brought on screen if
it is off it, and nothing else moved. A tool that edits a window and
wants its change kept in sight uses `show`; `open` is for taking the
user somewhere. A window a tool writes to is written with
`insert_following` (`Proposal::Insert{follow}`, which win has always
used and the crate now offers): a dot sitting exactly at the point
written at is moved past the text by the leader in the same round trip,
so the typing point rides the output and nothing has to be clicked to
go on typing at the end, while a dot anywhere else -- in a draft
half-typed -- is left where it is and only shifted along by the text
going in before it. `replace` moves no dot at all, which is what
rewriting a status glyph or a block in place wants. Neither needs a
`show`: the window follows its own output by acme's rule (§8), so
having scrolled back to read something holds it still. `Edit` events are others' edits only: the leader applies
every proposal as itself, so an edit's entries do not say who asked for
it, and the crate recognises its own replacements in a watched window by
their shape (buffer, offset, length, text) and drops them as they come
back. Depending on
`apex-server` directly is the internals, not the API. The bundled
tools (win, lsp, preview) stay on the internals on purpose: they ship
with the daemon and are rebuilt with it, so the lockstep costs them
nothing, and win in particular needs what the crate hides. *Tools in other languages:* `apex tool bridge NAME` attaches as
the tool NAME and speaks JSON, one object a line, on stdin and stdout
(`apex-tool-bridge`, a client of `apex-tool`, its commands and events
the crate's methods and events one for one): commands in
(`windows new open read write select show line rename live delete
exec errors rule unrule ack watch unwatch set setting`), each answered in order by
id; events out (`hello`, `plumb` with the rule that matched, `edit`
for a watched window's body by others, `renamed`, `deleted`, `bye`).
The bridge is one `Remote` with the win-style `before` hook for edits;
nothing of the wire protocol or the replicated state shows through.
The Go package under `go/` (`github.com/mariusae/apex/go/apex`) is a
client of it: `Attach`, `Window` methods, `Offer(rule, handler)`,
`Watch`, `Serve`. The daemon drives a walk across those answers
(`Server::plumb_start`/`plumb_next`); an in-process client walks
synchronously. The trace of a walk is what `apex plumb --dry-run` prints;
recording it in the exec entry is still to do. Clients say what they can
do by installing rules on attach (macOS: URLs to `open`), so the server
holds no platform knowledge. `apex B` is plan 9's `B`, and rc's rcmain
defines `B` in apex terminals. The one-line rule form was chosen over
plan 9's rules file: each rule prints as the flags that made it.

*As built (`apex tool lsp`, crate `apex-tool-lsp`):* unprivileged, as intended: a
tool attachment named `lsp` that keeps a replica, reads `Entries` before
applying them to turn `BufferOp::Edit` into incremental `didChange`
(positions computed against the text as it still is), proposes
`Select`/`ReplaceRange`/`Errors`/`NewWindow`+`Reread` for what
servers answer, and installs rules owned by its attachment: B3 on an
identifier at priority 10, the verbs `Def Refs Type Hov Sig Fmt Rn` in
the tools menu. Servers from settings (`lsp.LANG`), one per workspace
root found by markers; diagnostics in `root/+lsp`. Not yet: completion,
format on Put (needs rules ahead of builtins), semantic predicates for
rules ("in a comment"). `apex tool win` (crate `apex-tool-win`) is acme's win
ported from win.c: the shell on a cooked, echoing pty, the output point
and typing run kept from the buffer's entry stream (our own inserts told
apart by a queue of what we proposed), echo cancelled, ^C/DEL/^D as win
reads them, raw mode when echo is off; `Win` in the top tag runs it as a
command named Win. Unbound control keys are inserted as acme inserts
them, which is what lets win see ^D. Fn-backspace is plan9port's DEL:
devdraw maps the Mac's forward delete (`NSDeleteFunctionKey`) to `Kdel`,
0x7F, which acme's `texttype` has no case for and so types into the
window like any key, and win reads a single typed 0x7F as the interrupt
(removed from the window, the pty's interrupt character written, the
typing dropped). The client does the same in the body of a live window,
the kind a process keeps; anywhere else fn-backspace stays the Mac's
forward delete, since a DEL typed into a file is only a hazard. The rules that make the window
win's are the window's own (`-win=ID`, an id never reused), so the
shell renaming it (`awd` on cd) changes nothing and two wins never
overlap; Home and End are acme's
`Khome`/`Kend` with `iq1`, the last insertion point (where typing or
erasing last left the cursor, moved along by output before it): Home
brings its line to the top when it has scrolled off above (a win's
output ran past the prompt typed at), else shows the top; End brings
it back when it is below, else shows the end; neither moves the
selection. The client keeps, per buffer, where the last `Insert` or
`ReplaceRange` proposal it applied as the lead ended, which is how
win's output arrives. The window follows that
output by acme's rule (`xfidwrite`'s `shouldscroll`): when the point
the text went in at was on screen, the end of it is shown, three
quarters of the window down as for a window with an event reader;
scrolled away from it, the window stays where it is. Win's `Select`
after its output moves dot only; a `Select` proposal names no window,
so it neither scrolls to nor focuses it.
B2 on any text in its window (win's
'x'/'X' events, `sende`) types it to the shell, appended after the typing
with a newline, dot after it: win holds a rule with the special verb
`exec`, which takes every B2 command in the windows it applies to that
no builtin and no other verb took, the whole line as its text, and is no
word in the tools menu.

*Win and the round trip:* every proposal from win is a round trip to
the leader, and with a UI attached the leader is the UI, across the
network when the daemon is far. Programs print a line per write (stdio
is line-buffered on a tty), so win reads a line or two at a time; it
proposes everything the shell has produced since its last proposal as
one `Insert` (the batch grows to fill the wait, so the RTT bounds the
latency of output, not its throughput), and the leader moves a dot
sitting at the output point past the text in the same proposal
(`Insert{follow}`), where a second `Select` round trip used to. Measured
locally: `seq 1 1000000` into a win went from 46s to under 2s; the
proposal count for 100k lines from 53k to 2. The daemon's watch sync,
run after every message, skips the disk when the set of open files is
the one it saw last.

Typed client libraries (Rust, Go) are generated from the schema for programs
that want more than the CLI.

---

## 8a. The Edit language — `apex-edit` — *v1*

The Edit language is an **independent crate**, a careful port of plan9port's
acme implementation rather than a reimplementation from the manual:

| source (plan9port `src/cmd/acme`, `src/libregexp`) | role |
|---|---|
| `edit.c` | parser: addresses, commands, text and regexp arguments, `{ }` blocks |
| `ecmd.c` | command semantics: `a c i d s m t x y g v p = u B D < \| >`, address evaluation |
| `elog.c` | the change log: a command's edits are collected against the original text and applied atomically at the end, with acme's ordering and overlap rules |
| `libregexp` | plan 9 regular expressions: **leftmost-longest** matching, `\n` in classes, no backreferences; Rust's `regex` crate is leftmost-first and is not a substitute |

Scope is acme's table exactly: sam's language minus `k n q ! cd`, plus acme's
`B` and `D`. Everything with an effect (`u e r w b B D < | >`) is not
performed by the crate; it is returned as an intent for the caller (core,
then the handler) to carry out, so the crate stays pure. Where acme and sam
disagree (dot after a change, changes out of sequence, `$` at the end of an
unterminated text, the bare newline command) the crate follows acme; the
crate's README lists them. `X`/`Y` are not supported (no file menu).

Interface: the crate takes a text (a trait over char-indexed, read-only
text, satisfied by a rope or a `&str`), a dot, and a program, and returns the
resulting change log (`Vec<Change{start, end, text}>` in original
coordinates, already validated non-overlapping and ordered), the new dot,
any output (`p`, `=`), and any intents. Core lowers the change log into
concrete `Edit` entries (§5).

*Since:* the language is to have a third unit, the section (`@`), and
a terminal's text is read with it as a buffer's is; "Names" has both.

**Acceptance tests** are the definition of "carefully ported":

1. *Golden tests* written from `sam(1)` and acme's documented semantics,
   one file per feature: each address form and combination, default
   addresses per command, `s` with `&` `\1`..`\9` and `g`, `x`/`y`/`g`/`v`
   nesting, empty matches (`x/^/`, `x/$/`), `{ }` blocks, `m`/`t` including
   moves into the moved range, `u` counts, error cases (overlapping changes,
   changes out of order, bad addresses) with acme's exact messages.
2. *Differential tests against plan9port.* `sam -d` runs the same language
   from stdin on a file. A test harness builds plan9port's `sam` from source
   (clang only, no dependencies) into the test directory, feeds it each
   program and input, and compares the resulting file and `p`/`=` output
   with the crate's. Skipped when plan9port cannot be built; run in CI.
   Programs come from the golden corpus and from a generator (random
   addresses and commands over random small texts), so the comparison covers
   cases nobody thought to write down.
3. *Regexp differential tests.* `,x/re/ =#` in `sam -d` prints the char
   address of every match, which makes sam itself the regexp oracle:
   generated patterns and texts, compared match by match, including the
   leftmost-longest cases and empty-match stepping.
4. *Performance:* `x/re/ c/.../` over multi-megabyte texts, thousands of
   matches, and deep nesting, with criterion, so regressions are visible
   before the UI exists.

## 9. Files

The server runs where the files are; that is the whole remote story.

- Two derived flags per buffer, each with its own signal: **dirty** =
  version differs from the version at last load or `Put` (acme's `Put`
  appears in the tag); **stale** = the disk changed underneath (`Get` in
  the tag).
- **Watching.** The server watches the parent directories of open files
  (editors and `git checkout` replace files by rename, which breaks per-file
  watches) with FSEvents/inotify via the `notify` crate, debounced. On an
  event it hashes the file; an unchanged hash (`touch`, the server's own Put)
  is ignored.
- **Clean buffer, disk changed:** the server diffs the new content against
  its replica at version V and proposes the edits with base V. Diffing rather
  than replacing lets every view's selection and origin adjust through the
  normal edit path. If the proposal is rejected because the user typed
  meanwhile, the buffer is now dirty and falls into the next case. The
  clean-buffer case works by version alone; no lease is taken.
- **Dirty buffer, disk changed:** the buffer is marked `stale` with the disk
  hash and `Get` appears in the tag — the word is the signal and the
  affordance, as with `Put`. `Put` refuses once with acme's "modified since
  last read" message and overwrites on the second `Put`. `Get` reloads. A
  later `Merge` may three-way merge base, buffer and disk.
- Directory windows refresh from the same watches. Deleted or renamed files
  are flagged the same way instead of failing at the next `Put`.
- A directory's names are laid out in columns to fit its window, as acme's
  `textcolumnate` lays them: down each column then across, each column the
  widest name and a '0' out to a tab stop, as many as fit. The daemon reads
  one name a line; the leader, which alone can measure the names in the
  window's font, lays them out as it applies the read (`OpenWindow`,
  `Reread`; `Node::columnate_dir`, `tiling::Info::columnate`). The
  disk's hash is the one-a-line listing's, and a directory's text is
  compared with it by its names (`listing::names`), so the columns are no
  change and leave the window clean. A window resized keeps its columns
  until `Get`, as in acme; a headless leader lists one name a line.

*As built (`apex-server/src/watch.rs`).* Parent directories are watched
with `notify`; the server hashes the file on every event and ignores it
if the hash equals what it last wrote there or the buffer's recorded disk
hash. A clean buffer gets `Reread{version}` — *base-versioned*, which
matters: the daemon's replica lags the UI by a round trip, so it can
judge a buffer clean that the user has just typed into. The leader
lowers a `Reread` whose version has moved on into `Disk` instead,
so typing is never overwritten by a reload; `Get` sends an unversioned
`Reread`. A dirty buffer gets `Disk{hash}`: what is on disk now,
each time it changes (none: the file gone). Stale is not a flag but
said of three hashes a buffer has, the three of a merge: what it was
made from (`clean_hash`, moved only by a load or a Put), what it is,
and what is on disk (`disk_hash`). It is stale while the disk's is
neither of the other two, so a file back as it was read is not stale,
and a second change under the same edits is the one known (a flag set
once named the first, and a merge was made with a file no longer
there).

*Put over a change on disk* (protocol 96) has one rule, for a text
and for a PDF: **a Put that loses nothing is made; one that would is
asked of, once.** The three hashes name three texts, and the daemon
has all of them: what the buffer was made from it kept in its store
when it read or wrote it (`Server::keep_base`; a text's hash is the id
of the version its bytes are, and the buffer's naming it pins it),
ours is the buffer, theirs the file as it is this moment. They are
merged by line (`merge::merge3`, diff3 over Myers' edit scripts): a
run of lines one side left alone is the other's, one both made the
same is that. Where that is all there is, the merge is written and
the buffer takes it (`Proposal::Merged`) as a PDF's does: first the
disk's, clean, as Get gives it, then the merge over it -- so Undo is
the file as it was there, and Undo again the text as it was here --
and a line in the errors window says it was done, since a merge of
lines that reads well can still be wrong. Where both changed the same
lines, or lines next to each other, nothing is written: `Put` refuses
once with "changed on disk since it was read" and writes on the
second, as acme does. A buffer typed in while the merge was written
is not given it: it is told the file is the merge now, is stale
against it, and merges again at its next Put.
Directory windows are watched too (the directory itself, for its
entries): a change under it lists the directory anew when the window
is clean, and flags it stale when edited, the same flow. A stale
window has its own handle colour, gold (`STALE`), a caution in one of
acme's yellows, chosen by simulating deuteranopia to stand clear of
every other handle colour and the tag's border (a dark cyan fell on
the raspberry live once was, an orange on the scrollbar's olive, a medium blue
on the border's purple-blue): dirty, and the disk has moved
on underneath, so `Get` would drop the edits. Diffing rather than
replacing and delete/rename flags are not done.

---

## 10. Terminals and web windows

**Terminals** are libghostty-vt on the server, with the pty apex's own
(`crate::pty`, `term_loop`): Ghostty's VT library parses the stream and
keeps the screen, and opens no pty and starts no program (it makes no
threads at all), so the pty, its loop and the keys are ours. The `term` shard is pinned to the server. The client renders rows from
its mirror and proposes keystrokes. Attach sends the visible grid; scrollback
is paged. Resizing is a proposal (`Resize{cols, rows}`) the server applies to
the pty. Selection inside a terminal (v2) is a `window` shard entry like any
other selection, computed over the mirrored rows, so B2/B3 on terminal text
work exactly as in text windows.

*As built:* terminal selection is client-side, not a shard entry. The
term shard carries `View{top}`, the history line in the viewport's first
row, and a selection is two `(column, history line)` positions, so it
stays on its text as the terminal scrolls. B1 drag selects (acme's
yellow), and a double-click selects as it does in a text window -- the
same `node::double_click`, over the rows on screen taken as lines
without the blanks after their text: the word, what brackets or quotes
enclose, and the whole line at either end of it (so a double-click
anywhere past the end of a row's text takes the row); cmd-c / Edit ▸ Copy, `Snarf` in the window's tag, or the B1+B2
chord send `TermText` to the server, which has the scrollback, and its
answer is a `Snarf` proposal (so Paste and Send have the text); the
clipboard follows the snarf buffer. Wrapped lines join, as a terminal's
own selection does.
cmd-a selects the viewport. B2 and B3 sweep too (acme's `textselect23`,
in but2col/but3col): what was swept is executed or plumbed, a plain click
takes the word under it, and the B1 selection is left alone. Keys and
pastes first scroll the terminal
back to the bottom, republishing the rows at once. History lines are
numbered from the oldest line kept, so a selection drifts once the
scrollback limit truncates; a selection does not outlive that.

*As built, a grid is drawn cell by cell:* a row is shaped as one line,
so the font system still does what it does -- ligatures, fallbacks, the
right glyph for a combining sequence -- but every glyph is then painted
at its own cell's x (`window.paint_glyph`, the row's byte-to-column map),
and the underlines with it. A glyph whose advance is not a cell's width
cannot push the rest of the row along: an icon from a Nerd Font is a
whole em wide where a cell is 0.6 of one, and a CJK ideograph is two
cells and a spacer. apex carries the symbols font itself
(`assets/SymbolsNerdFontMono-Regular.ttf`), registered with CoreText for
its own process at launch and named as the fallback behind whatever font
is asked for (behind Menlo, which is behind Apex Mono), so `exa --icons`, a powerline prompt and the rest draw
their private-use glyphs whether or not the user has installed a patched
font. Icons are drawn at their own size, overflowing into the cell after
them as they do in other terminals -- which is why the programs that
print them print a space after.

*As built, the VT library:* `ghostty-vt-sys` builds libghostty-vt from a
pinned Ghostty commit with Zig (its C API is on main alone; the tagged
releases carry the OSC and SGR parsers and no terminal), keeping the
source and the archive under `~/.cache/apex` so it is built once per
commit. `APEX_GHOSTTY_SRC` builds a checkout instead, `APEX_GHOSTTY_LIB`
takes a built one and builds nothing, and `ZIG` says which Zig. A C shim
(`shim.c`) walks the grid and hands back the cells of a term shard -- a
character, a foreground, a background, flags, a link -- so the library's
enums and sized structs, which are not stable yet, are read from its
headers by the compiler rather than copied into Rust by hand. Colours
come packed as the shard carries them: one of the sixteen by its index,
for the client's theme to colour, and anything else exactly. A cell with
no text but a colour of its own -- what an erase leaves behind while a
background is set, which is how a program paints the part of a row it
writes nothing on -- keeps that colour in the cell rather than in a
style, so the shim reads the cell's own content as well as its style; a
style alone leaves the colour showing under the text and nowhere else. What a
program asks for the library answers itself -- device attributes, the
cursor's position, the colours (OSC 4, 10, 11) -- writing the answer
through a callback that the loop puts on the pty; the colours it answers
with are the client's, given to every terminal as they change.

*As built, labels and environment:* the pty loop is ours, with `win`'s
label scan in front of the parser. A terminal's window is placed by one
rule (`term::place`): its path is the directory OSC 7
(`file://host/path`) reports, with its slash, and once it has reported,
nothing else ever is; its label is an xterm title (OSC 0/2) or
plan9port's `ESC ] ; text BEL` label (`apex label`), whole, blanks, bars
and all -- a coding agent writes its state into one over and over
(`renaming... ⠹ | proj`), and the label is state beside the path, not a
word in the tag, so nothing needs making into one word. `apex awd
[LABEL]` reports the directory and labels the window `LABEL` (the
host), as plan9port's awd names it. The reported directory is the
terminal's, where B2/B3 resolve relative names. The win tool places its
window by the same rule. A new terminal is at its directory, labelled
with the host; `Newterm cmd args` runs that through the login shell
instead of a shell, labelled with the command, as `win cmd` does. The
shell is a truecolor `xterm-256color` with `TERM_PROGRAM=apex`,
`apexsession` (the session's id), `apexsessionlabel`, `APEX_SOCKET` and
`winid` (the terminal's window, as acme's win has it) set, so `apex`
inside it addresses the session and the window it runs in; commands run
from tags get the same. The shell starts once its window exists (the
`TermWindow` proposal applied wherever the leader is), since the id is
only known then; a resize that arrives first sets its starting size. The shell
keeps `Newterm.scrollback` lines of history (`apex set
Newterm.scrollback 50000` in the profile; 10000 by default, read when
the terminal is made), and `Clear`, offered in a terminal's tools menu
by a server rule (`apex term clear $win`), drops the scrollback and
keeps the screen. A terminal's scrollbar is a text window's: its bar
the part the viewport takes of the whole screen -- the
history and the viewport together -- so how much of the
output is in view, and where, reads the same in a terminal as anywhere
else. `TermOp::View` carries both what it needs, the viewport's first
row and the screen's rows (`total`). A resize keeps the viewport where it was in the
history as far as it can (a taller screen takes its extra lines from
the history above, so a viewport scrolled back by fewer lines than the
growth ends at the bottom); and a size the window
takes while the terminal is scrolled back is held (`TermHost::held_size`),
neither the grid nor the pty resized, until the terminal is back at
the bottom (a key, a paste, a scroll), so the program hears of one
resize then and its redraw (a coding agent's, which clears the
scrollback) cannot take away what is being read. The shell
is the `Newterm.shell` setting (`apex set Newterm.shell zsh` in the
profile), else the daemon's `$SHELL`. Keys go xterm-style with option
as meta: ESC before the key itself (opt-b is `ESC b`, not `∫`),
opt-left/right as `ESC b`/`ESC f` (Terminal.app's defaults, what zsh
and bash bind for words), opt-backspace `ESC DEL`, and other modified
keys in xterm's `CSI 1;m` form (opt-up is `ESC [1;3A`). OSC 8
hyperlinks travel in the term shard (`Cell::link` into
`TermOp::Links`), draw underlined (bold cells in the font's bold
weight, italic ones in its italic, as `Cell::flags` says of each), and
B3 on one plumbs the link
rather than its text; B3 on a bare URL takes the whole of it (a file
word would stop at `?`), less the punctuation closing a sentence. OSC
52 (a program setting the clipboard: tmux, neovim) goes into the snarf buffer as a `Snarf` proposal and, as
`ServerMsg::Clipboard`, onto the clipboard of every UI on the session.
A tool's `snarf` (`Tool::snarf`, the bridge's `snarf {text}`) is the
same: a `Snarf` proposal, which the daemon, seeing it come from no UI,
also sends to the UIs as `ServerMsg::Clipboard`. `apex snarf` is such a
tool's.
Chords in a terminal: B1+B2 (or option while B1 is held) copies the
sweep, B1+B3 (or command) types the clipboard into the shell, which
the snarf buffer gets too. (The trackpad's -- option, command -- are
made when the modifier comes up, or the button, and a key first is no
chord: ⌘C pressed with the finger still down types nothing into the
shell. In a text they are made at once and a key takes them back:
`Trackpad` in the client, MODEL.md's decision 2.) A terminal's tag has `Send`, win's: the text
swept with B1, else the snarf buffer, typed into the shell with a
newline (the client sends a visible selection itself; the server sends
the snarf buffer). *Typed*, not pasted: newlines go as Return and
nothing is bracketed (`TermHost::type_in`, `ClientMsg::TermType`), so
what is sent runs. A shell that asked for bracketed paste holds a paste
on the line to be read, which is right for Paste and wrong for Send,
whose whole purpose is to hand the program its input. B2 in a terminal
is the same by another route: a word, or the selection when the click
lands inside one (acme's `execute`), goes to the program there rather
than to a shell of its own — win's rule for an old command line, and
the window already has a shell. Built-ins and the verbs of rules are
still taken first, so `Clear` and `Snarfout` mean what they say; only a
word nothing else took is typed. A terminal scrolled back stays on what it shows
while output goes on below, as win does, until a key or paste brings
it back to the live screen. The wheel over a terminal goes to the program
when it asked for the mouse (DECSET 1000/1002/1003: wheel buttons 64
and 65 at the cell, SGR or X10 form) or runs on the alternate screen
with alternate scroll (DECSET 1007, xterm's default: up and down
arrows); otherwise it scrolls the scrollback. So does the scrollbar,
except on the alternate screen, where a full-screen program keeps no
history for it to scroll: there B1 on the bar is Page Up to the program
and B3 Page Down, one a click (and repeating while held, as the bar
does), however far down the bar -- the program knows how far its page
is (`TermHost::page`). The scrollbar says it by sending no cell.

**Web windows** are out of v1. The prototype's headless-Chrome screencast
is a server-side renderer and fits the model, but it is bandwidth-heavy
over ssh, and the alternative (URL as server state, client-side rendering)
breaks "all state on the server" for page state. *Decided:* the URL is
the state, rendering is the client's, and network and file I/O go
through the server on an I/O plane beside the log; see WEB.md, which
also makes Preview a live pipe through a converter. *As built*
(ARCHITECTURE.md §5): a page is one window kind, `Body::Page(Source)`:
its document a buffer of HTML or at an address (the window's name, as a
terminal's directory is), fetched `via` the host, the client or a tool;
its navigation, a reload counter and a buffer page's scroll in the log
(`OpenPage`, `Navigate`, `Reload`, `PageScroll`); the client's `wry`
view over the body draws it from that state. Pages are tools': `apex
tool web` answers `Web` and `Newweb URL`, owns their pages, keeps their
history and answers Back, Fwd and Get; `apex tool preview` offers
Preview. A `Goto` to a URL nobody shows opens a page on it, which the
Web tool takes over. The view's traffic goes through the
host: a localhost `CONNECT` proxy per link whose tunnels are streams
on the I/O plane; `apexfile:///path` is a host file fetched on the
plane and watched, the page reloading when it changes (WEB.md §2.3,
§2.4). A buffer page (`cmd | apex web`, a preview) is patched in place
as it changes (WEB.md §2.5).

---

## 11. Client

The gpui prototype becomes the client. It holds one attachment per OS
window, each to a session on a local or remote server. The window title is
`host/session`; clicking it opens the **session selector**, listing sessions
on the servers the client knows, with "new local session" and "new remote
session" at the bottom. Switching is opening another window or re-pointing
this one (detach, attach).

- Holds a full replica of the shards it leads and a paged replica of
  terminals. Rendering reads only local state; the element code
  (`text_element`, `term_element`, `web_element`) already paints from its own
  records and needs no change.
- Input routing: B1/keys on a led buffer → local apply + append. B2 → §5
  split. B3 → plumb command to the server unless it is a plain `Look`, which
  runs locally. Keys over a terminal → proposal. Wheel/scroll → local
  `window.Origin` entry (leased) or a page request for terminals.
- Scroll origin is a `window` entry so re-attach lands where you were; it is
  cheap because it is coalesced per frame like everything else.
- The system clipboard is client-side, so Snarf/Paste work remotely with no
  protocol support. It is written only by what asks for it: Cut, Copy
  (Snarf), a chord. A selection typed over or erased goes to the
  session's snarf buffer, as acme's does, and the clipboard keeps what
  was copied.
- Fonts, geometry and colours are client-side. Colours follow plan9port
  exactly (`README.md`, Colours).
- *As built:* `+Errors` behaves as acme's `flushwarnings`: new text is
  appended, selected (`textshow(q0, end, 1)`), and when its start is off
  screen the origin is set so that it sits a quarter of the window down
  (`Node::errors` records the position; the client's element applies
  textshow's rule).
- *As built:* navigation is session state, so a session re-attached
  elsewhere keeps its headspace: `Layout{nav_back, nav_forward}` of
  `Loc{name, pos}` (`Pos::Keep|Chars|Line|LineCol`), moved by
  `LayoutOp::Visit{from, to}` and `NavPop{back, at}`. One proposal
  makes a jump, `Goto{loc}`: the leader records the origin (its
  `seltext` and dot), lands (select, reveal, warp) when the window is
  open, else leaves the place for whoever opens files (the app asks the
  server and lands when the window arrives; a headless daemon opens it
  itself). The lsp tool lands through `Goto`; plumbs to `file:line` and
  `apex B` are `Goto`s; ⌘P picks are too. `Back` and `Fwd` are words of
  apex's own, which the leader performs as `Nav{back}`, which pops
  (they were verbs of the lsp tool's, and so a shell command, or text
  typed at a terminal's program, wherever its rule did not reach or the
  tool was not running; a tool with a history of its own -- a web
  page's, a preview's -- still claims them in its windows, and a claim
  is asked first). With nowhere to go they do nothing and say nothing.
  ⌘[ and ⌘] are a UI hack that executes those words in the window under
  the pointer, on purpose: the keys are not the functionality.
- *As built* (and since: the windows' menu, ⌘⇧A, has this
  finder's place over one session, and ⌘P is the command palette's key; the finder is ⌘⇧O's, across the
  tabs, alone -- MODERN.md)*:* ⌘P (File ▸ Go to…) is Zed's file finder in acme's colours
  (`client/finder.rs`): every open window of the session (files,
  directories, terminals, win, +Errors, marked ● or ▶) and the windows
  closed lately (○, "closed": the last fifty per session, each once,
  kept in `recent-files` on this machine, noticed as windows go -- a
  file with the line it showed, a directory, a page, a terminal with
  how its program is resumed, win's transcript: `finder::Closed`, and
  `Reopen` for what opening each again does; any other window with its
  text, which is nowhere else, kept for a day; never a lens), ranked
  as Zed ranks: nothing typed, the open windows alone, in layout order
  (the closed are there to be found by name, not scrolled
  through -- the sidebar's menu, ⌘⇧A, lists them, and ⌘⇧T opens the
  last again); a query, a fuzzy score in the spirit of Zed's
  matcher (file name best, then after `/` and at word starts, runs of
  consecutive matches, a penalty for the wrong case and for long paths),
  open before closed at equal scores. Enter or a click shows the window
  or opens the file, and warps the pointer to it as acme's warps do.
  ⌘P (Go to in All Tabs…) is the same across the window's tabs: each
  tab's open windows, from its session's replica (this one's, and the
  parked ones' in the pool, `Pool::parked_nodes`), in the tabs' order,
  and each one's files closed lately; every row carries a badge naming
  its tab as the strip does (with the host for one elsewhere), this
  tab's in the accent colour and marked "here", and this tab's rows
  come first at equal scores. A pick in another tab switches to it and
  goes there as a pick in it would; a tab still attaching lands on the
  window once it is.
- *As built, tabs:* the title bar carries a tab per session the app has
  open, in the order first shown (`Pool::order`), the current one
  selected. A tab is the app's own: `TabId` is made by the client, never
  changes and means nothing to any host, and the session behind it is
  data the tab carries (`Tab::url`) -- the host and label always, the
  session's own identity once an attach has said what it is. Identity
  cannot be leaned on: end a session and attach to its label again and
  the host makes a new one with a new id, so two attaches disagree about
  what a name means. Every window, key, click and notification therefore
  means a tab by its id; `Pool::open` is the one place a url becomes a
  tab (the picker's pick, the launch target, a place in another
  session), and the one place two urls are weighed against each other --
  the same identity, or, while either side has none or holds one the
  session has left behind, the same label on the same host. What comes
  off a link names the tab's session (`Pool::named`); nothing else does.
  Before this the pool held sessions by url and identity churn showed as
  two tabs for one session -- one attaching, one offline -- with the
  window waiting on a link that had already landed under another name,
  and a failing attach could let go of a live tab that shared the label. A tab is the app's own state, not the link's: it is made
  when the user makes it and brought back at launch, and it goes only
  when the user closes it (or its session is gone). So a tab keeps its
  place while its link is being made, and keeps it when the link fails
  or ends, saying what it is doing after its name -- "connecting…",
  "restoring…", "fenced", "offline" (`Pool::Tab`, and the fuller
  sentence in its card). A tab whose session is not there any more is
  the one exception: nothing can bring it back, so it goes. Showing a
  tab with no link asks for one; the link is made off the UI thread, and
  moving to another tab meanwhile loses nothing -- what lands goes to
  the window if the window is still on that tab, and is parked
  otherwise. While a tab has nothing attached the window is not acme at
  all but a blank page with what it is waiting for in the middle of it,
  and the bar, the keys that reach the other tabs and the picker still
  work over it.
 The tabs share the bar between
  them, as ghostty's do: every one the same width, the row reaching the
  far right, with `+` after it. Each is a pill inset in the bar, its
  name centred in it. The colours are one rule, not a palette: the bar is acme's
  own paper, a tab lies a step off it, the pointer on one lifts it
  another step, and the one in front lies a step beyond that
  (`theme::step`, each step 4.5% toward the ink on light paper and
  toward the light on dark, so the same rule reads on either). A tab's
  × shows while the pointer is on it, at its left end, centred and a
  little larger than the name, over the tab's own paper; it takes no
  room of its own, so a tab is the same width whether the pointer is on
  it or not and no tab shifts as the pointer passes. `+` is a round
  chip at the far right. There is no chevron in the bar and no
  key of its own for searching the tabs: ⌘T opens the picker, which is
  that search and everything else besides. The bar is 34 high, the
  traffic lights sit on its centre line, and it keeps a margin on the
  right so the `+` is not flush with the edge. A session's host, dimmed
  after its name, sits on the name's baseline rather than centred in a
  line box of its own, where the smaller glyphs would ride high. Another tab switches to
  its × lets a parked one go, the current tab's × (and
  ⌘⇧W) lets this session go and shows the one parked last (the last
  tab's closes the window, as a browser's does), and `+` (⌘T) opens
  the picker. There is one picker, however it is opened -- `+` or ⌘T
  -- and it is every way into a session at once: the window goes
  quiet behind it and it sits in the middle, a field with the rows
  under it, each a name and, dimmed beside it, what picking it does.
  The rows are the tabs this window has open ("Go to session"), the
  sessions that are there to open -- what the hosts answer with and
  what was closed lately -- ("Open session"), then, for a name typed
  that no session on that host has, the making of it on each host
  ("Create on <host>"), and "Add a host…" at the very bottom. So
  typing `another` with a tab `anotherfoobaz` and a closed session
  `anotherfoobar` offers to go to the one, open the other, and make
  `another` on each host. A name that is no label says so and offers
  nothing to make. The card that tells a tab's state hangs from the
  strip's bottom edge, not from the tab's, and in a layer under it, so
  it can never cover the tab it belongs to; a tab
  right-clicked renames its session, this window's or another's (on
  its host, through the CLI's rename-session). The
  A tab hovered
  shows a card: the session, its host, the link's state (leading,
  fenced, disconnected; parked and when last heard from) and the round
  trips spelled out, the heartbeat's as "Ping" and a log append's
  acknowledgement as "Log" (the strip's "ms/ms" readout and the ⚡ are
  gone: a fenced or disconnected tab shows it by fading). A tab held
  shows no card, nor do tabs passed over while one is dragged; the card
  comes back only when the pointer comes to rest on a tab again. In full
  screen the strip stays, with View ▸ Always Show Tabs in Full Screen
  (on by default, kept in `fullscreen-tabs`); off, it hides, and the
  pointer at the top brings it over the top of the layout as the menu
  bar comes (the pointer is asked of the system each tick, since the
  menu bar takes its moves), going once the pointer is below it;
  AppKit's own title bar container, which would slide down empty with
  the menu bar, is hidden while full screen lasts.
  (⌘⇧[ and ⌘⇧], which went to the tab on either side in the strip's
  order, are no keys now: nothing shows that order any more, and ⌃Tab
  walks the sessions.) Tabs drag to reorder, as a browser's: a tab held
  with B1 is a click on release until it has moved a few pixels; after
  that the tab floats under the pointer (keeping the grip it was taken
  by, kept within the strip's tabs), its place in the row stays as an
  empty slot, and it passes a neighbour once it has come to occupy
  the neighbour's place: rightwards when its left edge is past the
  neighbour's left edge, leftwards when its right edge is past the
  neighbour's right, and a narrower tab (which can sit wholly inside a
  neighbour) by its centre passing the neighbour's; measured against
  the neighbours' places with it out of the row, the two tests
  excluding each other, so a swap cannot undo itself; the order is
  kept on release. The tab order is kept in `open-sessions` beside the
  other state files, and at launch every tab of last time is in the bar
  from the first frame, saying "restoring…" while its link is made in
  the background, by identity: one whose session is gone (ended, or a
  new daemon) is forgotten rather than made anew, and one that could
  not be reached for any other reason stays, offline, to be attached
  again by showing it. Sessions shown
  by other windows are theirs, not tabs here. A tab is compared against
  what the windows show as their links know it now, not the launch
  target: a window attached by label has the session's current id,
  where the target carried last time's, stale once the daemon has been
  restarted; the same label on the same host under another id is
  last time's, skipped. Nor is a link parked for a session a window
  shows: the daemon lets the latest UI attachment lead, so a second
  attachment of this client's own would fence the window it shows.
- *As built, one tab:* one tab is no tab. The strip is then a plain
  title bar with the session's name (its host and state dimmed after
  it) in the middle and the `+` at the right, as ghostty's and
  Terminal's are; the chips come back as soon as there is a second tab.
- *As built, the picker:* while it (or the finder, ⌘P) is up it has
  the keyboard. Its field is a one-line editor (`field.rs`) with a
  cursor and a selection and the keys a Mac field answers: arrows with
  shift, option and command, delete back and forward, ^A ^E ^B ^F ^D
  ^H ^U ^W ^K, and the Edit menu's ⌘A ⌘X ⌘C ⌘V ⌘Z on it; the window
  keys do nothing below it. As hosts answer, the cursor keeps the row
  it is on wherever that row moves to (`Selector::keeping`); untouched,
  it lands on the first row (the tabs' list on this window's tab). ⌃Tab tapped
  once switches to the session parked most recently (⌘⇧K, which did
  only that, is no key now), and ⌘⇧, opens (or makes) the host's
  `~/.apex/profile`. ⌃Tab walks the connected sessions,
  the title bar's tabs, as Manifold's ⌥⇥ walks its spaces
  (`switcher.rs`): most recently settled on first (this one, then the
  parked ones by when a window last stopped on them), ⌃⇧Tab the other
  way; the order is the one when control was pressed and holds while
  it is held, so the presses walk the list rather than bouncing
  between the last two. Nothing is shown or switched while the walk
  goes: control let go quickly, the window goes to the one chosen (a
  tap is the session before, two the one before that); held a fifth of
  a second, the sessions' cards come up over the window -- each its
  screen sketched, with what its windows say for themselves
  (`sketch.rs`, `card.rs`) -- the one chosen ringed, and letting go
  goes to it. ⎋ with control still held puts the cards away where the
  walk began. (⌘Tab is the system's; no app can take it.)
  The new tab's picker remembers hosts, not sessions
(`known-hosts` beside the other state files, seeded from the recent
sessions; `local` always first). It is a section per host, the host's
name with its provider in parentheses dimmed and a × to forget it,
holding the host's sessions and "+ new session", which asks for a
name and creates it there. A section opens with the sessions the host
had when last asked (`known-sessions` beside the other state files,
plus what the recent sessions say: they are mostly the same), and each
host is asked again in the background (the section says "asking…"
meanwhile, then shows the answer, or keeps what it had and says why
the host could not be reached), so a host that is down holds nothing
up; an answer for an earlier opening is dropped. "+ new host…" opens a form:
the providers as pills (`ssh` and every `apex-remote-NAME` on the
PATH; ←→ or a letter picks one) and the host; enter remembers it and
asks for its sessions; a host without apex yet gets ours first, as
attaching would, and is asked again. "+ new session" is offered on
every host, reachable or not (attaching tries again and says what is
wrong). The search narrows sessions and hosts, and a URL typed in
still creates directly.
- *As built, parked sessions:* switching a window to another session
(a tab, ⌃Tab, the pickers) or closing it (the red button, `Exit`) does not detach: the
session is parked, still attached and still leading, in an app-wide
pool (`client/pool.rs`, a gpui global), where a task tends every
parked link: entries applied, tools' proposals answered, tags
refreshed, gotos opened, the rules' asks answered as far as an unseen
session can (`open` yes; the rest declined). A window asked for a
parked session, by a tab or a picker or as a new window, takes it back at once with
its state as it was left (web views are made again). A link's wake goes
through a target that moves between the window and the pool. Eight stay
parked, the least recently parked let go beyond that; a parked link
that ends is let go too. Neither takes the tab with it: the tab stays,
offline, and showing it attaches again. Quitting closes them all, and
nothing is parked across a launch (a remembered window attaches
afresh). Every link the app makes -- a tab switched to, a tab of last
time, a Reconnect -- is made by the pool, off the UI thread, and lands
in the window if the window is still waiting on that tab (`Pool::start`,
`Pool::landed`).
- *As built:* Enter repeats the leading whitespace of the line it ends,
up to dot, in every body: acme's `-a`, always on. The title bar shows,
left of the connection mark, the heartbeat's round trip and the log's
(an entry flushed to its `Ack`), as `1ms/2ms`.
- *As built:* full screen (⌘⌃F, View ▸ Enter Full Screen) hides the
  title bar, acme's area is the whole screen, and a window's full-screen
  state is remembered with its frame. B3 is acme's look and shift-B3
  looks backwards (the mariusae/plan9port acme's `look3(..., reverse)`:
  `search` with reverse, the last occurrence ending before dot,
  wrapping), always: no rule changes what B3 does with an identifier.
  The lsp's `Def` is ⌘-B3 (`Plumb{verb: Def}` at the pointer, walked as
  a verb: the lsp's rule takes it in a source window, elsewhere "no rule
  takes it here") and `Back` is ⇧⌘-B3, exactly what ⌘[ issues -- and
  B5, a mouse's forward button (the fifth, past B4's back), issues it
  too, in the window under the pointer, on the press; ⇧-B5 issues
  `Fwd`, as ⌘] does, and each beeps with nowhere to go. On a
  laptop, where ⌘-click is B3, ⌃⌘-click is ⌘-B3 and ⇧⌃⌘-click is ⇧⌘-B3.
  The picker's recent sessions carry a × that forgets them.
- *As built:* a window is **live** when a process is behind it: a
  terminal whose program runs, or a text window a tool keeps so
  (`WindowOp::Live{by}`, the win tool's attachment; the state ends with
  the program, or with that attachment, so a crashed tool leaves nothing
  stuck). Not a colour of its own but a mark over one: the handle is
  stippled, ░, in the dirty colour -- dirty, but going on; on dark a
  paler one, since a dot a pixel wide shows only by how much lighter it
  is than what is under it (`Theme::live_ink`) -- or in the
  paper's over a dirty handle, where the dirty colour would not show
  (`text_element::handle`: a handle is its colour, clean, dirty or stale,
  and over it the marks, live's stipple, working's, and a
  notification's face, any of them with any other). Dirty there is what
  `Del` asks about (`Node::window_unsaved`), not the buffer's flag: a
  live, owned or scratch window's text is a transcript and never
  unsaved, so a terminal or a win is clean under its stipple however
  much it has printed. It was a raspberry
  of its own once, one colour more to tell from the rest. `Del` does not ask (the text is a transcript, not a file), and
  `apex win list` marks it `>`. The tag says the same: a live window is
  offered no `Put`, since there is no file of that name to write it to.
  A window's *scratch* flag says it too, and says it whether or not
  anything is behind it just now: a scratch window (an errors window, a
  terminal's, a tool's pane or transcript, a page) has no file behind
  its path -- no `Undo`, `Redo`, `Put` or `Get` for it, and `Del` asks
  nothing. The flag is the buffer's, set when the window is made
  (`BufferOp::Create{kind, scratch}`), where once a name's last part
  beginning with `-` or `+` said so; see *Windows are what they are*.
- *As built:* a window is **owned** when a tool says it made it and
  writes it (`WindowOp::Own{by}`, `Tool::set_owner`), which is a
  different thing from live and outlasts it: live comes and goes with
  the work, where a window is owned for as long as its tool is there.
  What it holds is the tool's doing and not a file's contents, so its
  tag has no file menu at all and `Del` asks nothing. This is acme's
  rule exactly: acme turns `w->filemenu` off the moment a program opens
  the window's `event` file and on again when it closes it (`xfid.c`),
  which is how win and every acme-integrated program has always worked;
  acme also lets a program say it outright, `nomenu` on `ctl`. The
  owner is *named* -- the name the tool attached under -- so a rule may
  say `-owner=RE` and be about one tool's windows and no others: the
  client's `Snarfout` is `-owner='win-.*' -kind=file` where it used to
  guess at `-file='/-[^/]+$'`. A window no tool owns is owned by nobody
  and its name is the empty one, so `-owner=''` is how a rule says it
  is about real files and not any tool's windows (the lsp's `Back` and
  `Fwd` were `-kind=file -owner=''` while they were its words; they are
  apex's own now, in every window). `Tool::set_clean`
  is acme's `ctl clean`: the writing dirties a window, and this says the
  writing was the point, leaving *dirty* to mean what it means
  everywhere else -- your text, not acted on -- so a tool can spend the
  three states on saying something better than that it has been written
  to.
  The app offers `Snarfout` in terminals and win windows: the last
  command as `$ cmd` (the prompt normalised) and its output, the lines
  between the last two prompts
  (`transcript::last_output`: the last line is the prompt, earlier
  prompts begin like it and carry its marker), read from the host for a
  terminal (`TermRead`), into the snarf buffer and clipboard.
- *As built:* **what a window says of itself is three things, each in
  a place of its own**, and none said twice. (This is how a tag draws
  them; where the items after this one say a handle turns, fills round
  or is ringed for work, a process or a notification, that is now only
  of a handle standing alone, below.)
  - *What it is:* the shape at the tag's left. A handle, the small
    circle, for every window; or, where the user asks for it (Settings
    ▸ Behaviour, an experiment), the window's **icon** in the handle's
    place -- a tool's, for what its window is (an agent's terminal has
    its agent's), and a folder for a directory. A file keeps its
    handle. An icon is a set someone gave the session, a name and two
    SVG drawings in one ink, in outline and filled (the settings
    `icon.NAME` and `icon.NAME.fill`; `Tool::offer_icon`, the bridge's
    `icon`, Go's `t.Icon`), which a window takes by name under the key
    `icon` (`Node::window_icon`). It is not a state: a tool says it
    when what the window is changes.
  - *Whether something in it is the user's and not yet where it is to
    go:* the shape's fill. Hollow, or in outline, when nothing is;
    filled when something is -- edits a file has not had, or what is
    typed in an input strip and not sent, in the window's own body or
    under any lens on it, shown or not (`Node::window_uncommitted`,
    `unsent_of`); gold when a file's has also changed on disk. An
    empty strip, or one of blanks, is nothing; a strip that is a query
    says so (the key `input`, `filter`) and holds nothing to lose. Del
    asks about all of it before the window goes, once for what it
    holds. An icon set with no filled drawing has a dot at its corner.
  - *How its work stands* (`activity.rs`: idle, at work, needing the
    user, done, failed -- one of them): on a **pill** at the right of
    the tag's first row, always there and always a pill, so there is
    one place to look and nothing in the head moves as it comes and
    goes. The pill's weight is what it says: faint, in the quiet ink,
    for work under way and for a status the user has seen; tinted,
    with a dot in its tone, for what wants the user -- needing them,
    done or failed and not yet seen, or a notification with no status
    behind it. At work the pill's words **shimmer**, as the Claude app's
    "Running" does (measured from a recording: `shimmer::work_band`):
    every three seconds a band of light crosses the letters alone,
    lifting their ink two thirds of the way to the pill and letting it
    fall -- its sides straight, a little under half the words' width
    each, its middle eased hard in and out from off their left to off
    their right (`cubic-bezier(0.78, 0, 0.22, 1)`), so that it waits
    off the words most of the time and crosses them in under 0.4 s. It
    is drawn as the words again, lifted a step at a time, a 2-point
    slice each. Lifted a little and still where the system asks for
    less motion; not while the tag is typed in. The
    name beside it is still. Work that says nothing of itself has a
    pill that says "Working"; work that says how far along it is has
    its pill filled that far, from the left.
  The head is what the window is called, a small `›` at the middle of
  the row (`Atom::Sep`), where it is and through what lens, and its
  verbs with nothing before them -- icons need no mark to be told
  from words. The lenses the window has are beside what it is called
  -- its label, or with none its path, whose name is that -- each its
  icon (or its name, where it has none): **a lens is a state of the
  window, not a thing on it to dismiss** -- its icon filled and in
  the full ink while it is on, in outline and quiet while it is not,
  as a window's own icon is hollow and filled (one with no filled
  drawing, or written by its name, is on a chip while on); and
  pressed to change that ("Lenses"). The mouse stays where it is: no
  window came or went. The tag is as wide either way,
  and that it is there before it is ever put on says the window has
  another way to be seen. Where the head
  ends, the lighter ground the user's words are on begins
  (`Theme::tag_head`): the head on the tag's own, the words on the
  lighter -- lighter is what is written on, as the body's paper and
  an input's box are. It begins as it ends, with the card's own
  corner at its top, and is square at its foot: a leaf of the paper
  under it come up into the bar. It is there only while what is typed would go
  to the tag's words (the keys' view is the tag), which is when where
  to write is asked: at rest the bar is one tone, its own, and the
  pointer merely on the tag changes nothing.
  A process behind a window is not said: a terminal is what it is.
  That a window has grown to its column, others hidden behind it, is
  not the window's to say, and its mark does not: what is behind it
  shows its edges under the window's foot, as the sheets under the top
  one of a pile do -- one edge for one hidden, two for two, three for
  more, each in from the one over it and fainter -- in six points the
  tiling keeps for them (`tiling::BEHIND`), and a click on them gives
  the hidden back, as B1 on the grown one's box does. And the window
  is the column for as long: it has the column's tag's row, its own
  tag where that was and the column's not drawn (nor its grip, nor its
  commands, until it gives the column back). It is a card still, the
  ground over it and its top round as any card's: flush and square,
  as it was first drawn, its tag was a band across the column, hard
  against the paper under it. A window alone in its column is taken into it the
  same way, by B3 on its box (and given back, under the column's tag,
  by B3 or B1 again): the column is the window's, with nothing behind
  it to show at its foot. A window merely alone in its column, not
  grown, stays a card below the column's tag. A column grown
  to the whole row has the same at its right, of the columns behind
  it (and its grip squared). A handle that stands alone, with no name beside
  it to move -- down a column put away, on a sketch's tile, a page's
  bar -- carries the work as it did: an arc turning round it, or
  filling, and a halo while a notification waits.
- *As built:* a window is **working** when a tool says so
  (`WindowOp::Working{by}`, `Tool::set_working`): its handle is
  stippled, ░, in a colour that breathes between the colour work is
  drawn in and the handle's own, a second and a half to the cycle, for
  as long as the work lasts -- on the other half of the ░ lattice from
  live's, so a live window working shows both. It is not a state but a
  mark over one: a clean, dirty, stale or live window can be working, and shows as it was the moment the work
  ends. It is for work with nothing to show while it runs, where a
  window would otherwise look idle: an agent thinking, a language
  server indexing, a build. Like `Live`, it holds only while the
  attachment that set it is there, so a tool that dies leaves no window
  pulsing for ever, and the client draws those windows again each tick
  while any of them is working. A loading web page, which pulsed before
  any of this existed, is the same thing said by the client itself. A
  program in a terminal says it too: OSC 9;4, ConEmu's progress report
  (`1;PERCENT` going, `3` going with no telling how far, `0` done, `2`
  failed, `4` waiting), which shells and build tools emit and other
  terminals draw as a bar, pulses the terminal's window while the work
  goes on and stops when it ends, fails, pauses -- or when the program
  does, whatever it last said. How far along it is is the terminal's own
  state (`TermOp::Progress{going, at}`), and its window's status. The
  session itself says this one (`SERVER`), which is in no attachment table and outlives every tool,
  so `window_working` takes it as always there. A tool may say how far
  along too (`WindowOp::Working{by, at}`, `Tool::set_progress`): busy is
  what progress is said of, and the handle says both -- its arc turning
  while the work does not say how far, the circle round it filled
  clockwise from the top as far as it does, over a faint whole one,
  wherever the handle is drawn (a tag, a stash card, a folded
  column, the sidebar). A terminal's program saying it (OSC 9;4) is
  said so too. (*Since:* in a tag it is the status's pill that fills, from
  its left, in the accent and ringed in it, its words in the full ink:
  `Theme::pill_fill`. The bar other terminals draw, across the top of the
  terminal's text, said the same thing in a second place, and is gone.)
- *As built:* a window may be **diagnostic** (`WindowOp::Set`, the key `diagnostic`,
  `Tool::new_diagnostic`, `apex new -diagnostic`): a tool's report on
  how things stand -- its errors, a language server's diagnostics and
  what it says, its state -- that is not the user's work and is not
  laid out over it. Every +Errors window is one. A diagnostic window is
  made in the stash, in the same layout entry that places it, so it is
  never seen in a column first; what is new in it is a toast
  (`toasts.rs`), whatever wrote it: added at its end (an errors window's
  appends), or, its text written anew (a server's diagnostics, replaced
  whole), the lines that were not there before -- never lines going,
  and not the lines about the file the user is typing in (the window
  the keys go to, unsaved), which are in front of them and come and go
  with each key. The windows already there when a client first sees the
  session say nothing of what they held. One the user has brought out
  and is showing lines is seen as it is written, and toasts nothing;
  one laid out but showing none goes back to the stash, as an errors
  window always has. Working, its card comes out of the stash's bunch
  as a notified one does, its handle turning (or filling), and goes back
  when the work ends.
- *As built (protocol 98):* a directory has an **output** window beside
  its errors window (kind `Output`, at the directory's path as the
  errors window is, labelled `Output`; `Node::output`,
  `Proposal::Output`). Acme puts all a command says in `+Errors`, and
  apex made that window a diagnostic one, kept out of the way and said
  in toasts -- right for what went wrong, and wrong for what was asked
  for: grep's lines, run from a tag to be gone through with B3, were
  six lines of a toast for eight seconds. So the two are told apart by
  the stream, as Unix tells them: what a command run by B2 prints on
  its standard output (and `>cmd`'s, and what an Edit program's `p` and
  `=` print) goes to the output window; what it says on its standard
  error, and how it ended if badly, go to the errors window still, with
  apex's own notes (`ID`, a refusal). A compiler's complaints are on
  its standard error and stay toasts unless it is run with the two
  joined. A tool says which it means: `Tool::output` beside
  `Tool::errors` (the bridge's `output`, Go's `Tool.Output`); `Refs`
  lists its references there, each with its line's text.

  The output window is no diagnostic: it is made in a column, on
  screen, and brought back from the stash by what is printed next. It
  is a transcript. Each run is put at its end under a line that says
  what it answers (`% ` and the command), its output selected and
  shown, and is an entry of the buffer's outline -- its title the
  command, its output what was printed, its `exit` how it ended, its id
  a number -- so a run has what any section has: a mark in the lane (in
  the failed tone, for one that failed), a reference, and its text
  taken whole from its mark. A run that printed nothing is no entry.
  The text is editable and never saved; a run cut out whole is an entry
  no more (`Buffer::adjust_views`). The chord on a run's mark copies
  and does not cut, as on a terminal's command: cut and put back, the
  text would return without its entry.

  **Hits** (protocol 101, `apex_core::hits`). A *hit* is a line that
  begins with a place, `path:line` or `path:line:col` (after rustc's
  `-->`, if that is there). A *hit list* is the hits of one run: what
  one command printed, in an output window, an errors window, win's, or
  a terminal whose shell marks its commands. The session has one
  *current* list, and that list the hit last gone to. Two things make a
  list current, and nothing else does: it was just printed, with a hit
  in it; or a hit in it was gone to, by B3. So `date` takes nobody's
  place in a list, and neither does selecting in one, to copy. (It was
  the client's to guess, from which output window had last grown and
  what was selected there: any print ended the walk.)

  The layout says which body the list is in (`Layout::hits`), so every
  client of the session, and `apex hits`, have the same. The body's
  buffer says the rest (`Buffer::hits`): the run's range and the hit's,
  moved by the edits as a mark is, so a list is pruned by deleting its
  lines as it is gone through. The hits are read of the text when they
  are wanted. In an errors window, which keeps no runs, a list is what
  was last put there, or, B3 on a hit before that, all the window has;
  in a tool's report (a diagnostic window), all of it, however it is
  written anew -- and that is made current by B3 only, or a language
  server would take the list with each key typed. A terminal's text is
  its host's, which reads a command's hits as it ends, or at the B3
  (`ClientMsg::TermHit`), into the terminal's state (`Term::hits`, the
  first 1000); which of them the list is at is in the layout, for the
  leader to step without asking.

  **`Next` and `Prev`** (⌥⌘] and ⌥⌘[; the client's, `walk.rs`) go to the
  hit after and the one before, from wherever the keys are, as B3 on it
  goes; from none yet, to the first and the last. **`Hits`** (⌥⌘\) goes
  to the list, back from the stash if it is there, at the hit last gone
  to. A diff's page answers the first two itself. With a list current,
  B4's menu has the three under its verbs and a hairline: the first two
  as the places they go to, behind a chevron each way and cut as a path
  is anywhere (`⋯/src/lane.rs:120`), and `Hits` with where it stands
  (`3/12`). These go, as B3 does, where a verb is run, as by B2; so they
  are in B3's blue under the pointer, and let go do not blink. As any item chosen there, `Next` is under
  the pointer the next time, and the pointer is where the hit is, so
  that pressing and letting go goes on through the list. At its end
  `Next` stays where it is, by that word and dimmed, and beeps: were it gone, the click
  that meant it would run the verb in its place. `Hits` is not
  remembered so, as what is wanted after a look at the list is the next
  hit; and with no list any more, the menu opens on the verb chosen
  last before it.
- *As built:* `apex tool lsp` gives each server it starts (one a
  language and a project root) a diagnostic window at the root,
  labelled with the server's name (its command's, or its script's when
  an interpreter runs one), made as the server starts: working from
  then until the server is ready, and while any of its `$/progress`
  goes on (indexing), as far along as the least far that says. Its text
  is the server's diagnostics, written once they have been still for a
  second and a half -- a line being typed has errors that go with the
  next key -- and below them what the server said for the user
  (`window/showMessage`), and that it exited, if it does. Lean is one
  of its languages (`lake serve`, a project's root where its
  `lean-toolchain` or lakefile is), and has a verb more, `Goal`
  (`lean.rs`): a window at the project's root labelled `Goal` -- a
  label, as the server's window has, and no `+Goal` in a name; one a
  project, laid out and not stashed, as it is asked for -- that is
  what Lean says of where the caret is, in whichever of the project's
  files it last moved: the place (`T.lean:2:14`), the goals there
  (`$/lean/plainGoal`), the expected type where no goal says it
  (`$/lean/plainTermGoal`), and that line's messages whole (an
  `#eval`'s answer). Asked again as the caret moves or the text
  changes, once still; `Del` ends it. Not yet: where Lean has got to
  in a file (`$/lean/fileProgress`), `\` abbreviations, what it
  suggests (`Try this`), its widgets. The preview
  tool says a converter's complaint in the file's directory's errors
  window, the page left as it was, rather than ending.
- *As built:* apex has one window. Everything else it has open is a tab
  in it, so two views of one session -- which could only fence each
  other -- cannot happen, and a session is where the user left it. The
  app remembers that window with its session URL and its frame
  (`last-sessions`), saved on every move or resize and on Quit, and
  opens it again at launch, on its session and where it was, with the
  sessions beside it back as its tabs (`Pool::restore`). A second
  `apex-ui` process, which `apex attach` starts for a host, is its own
  app with its own window; nothing inside one opens another. The name in a tag is editable, as acme's is:
  `winsettag` leaves a typed first word alone, a click in the tag or a
  command from the window commits it (`wincommit`: the buffer takes the
  name), and `Put` resolves a relative name where the window is and makes
  it absolute. The bar that divides apex's half of the tag from the
  user's is the first one *after* the name (`tag_bar`): a name may hold a
  bar of its own (a file called `a|b`), and it is not that one. `New` in
  a tag is an empty window; `apex new [LABEL]` is the same with stdin in
  it (acme's `cmd | New`); `apex open` opens files.
- Over a WAN, mosh-style predictive echo is unnecessary for editing (the
  client leads) and only relevant for terminals; it can come later.

*Tiling, as built (`apex-core/src/tiling.rs`).* Window and column
placement is plan9port acme's, ported function for function from
`cols.c`, `rows.c` and the geometry of `wind.c`: `coladd` (a new window
steals the lower half of the last one, or lands at the pointer), `colclose`
(the next window extends up, else the previous extends down), `colgrow`
(button 1 a few lines from the neighbours, 2 as big as can be, 3 the
whole column, leaving the others obscured until the column is "safe"
again), `colresize`, `colsort`, `coldragwin` (click, shuffle, move to
another column, flick right, resize against the window above), `rowadd`
(40% of the last column), `rowresize`, `rowclose`, `rowdragcol`, and
`makenewwindow`'s choice of where `New` and plumbed files go (the biggest
empty space, else the biggest window; `activecol` first). The layout shard
therefore stores pixel rectangles, like acme's `Dump`: each column's and
window's rectangle, the body rectangle, tag lines, lines shown, and
acme's `maxlines`. Every operation is computed by the leader against its
copy and appended as one `Arrange` entry, so replicas take geometry, not
recompute it; the client reacts to an OS window resize with `rowresize`.
What acme reads off its frames the tiling asks through an `Info` trait: tag
line counts and body lines measured in the client's last frame, or
one-line tags and full bodies for a headless leader. Mouse warps are
acme's too: into a new window's body near its box, onto `Del` of the
window that took a closed one's place (or back to where the mouse was
before the closed window was made), to the layout box after a grow or
drag, and to the selection when an already open file is plumbed. macOS
gives no mouse event for a warp, so the client remembers where it put the
pointer for keyboard routing until the mouse really moves.

*Columns grown as windows are (apex's, acme has none).* A click on a
column's box does to the row what a click on a window's box does to its
column: `rowgrow`, `colgrow` turned on its side, called by `rowdragcol`
for a press and release under five pixels apart, as `coldragwin` calls
`colgrow`. Button 1 widens the column by a step smaller than a window's:
a fifth of its width, or a twelfth of the row if that is more, taking
from the columns beside it, nearest first, right then left, each giving
at most a third of what it has beyond a strip. (Half again, as a window
grows, took most of a neighbour at a click; columns are few and wide,
and are adjusted by little.)
Button 2 makes it as wide as can be and every other column a **strip**:
`STRIP` wide, the box's width and a border's, which is a squeezed window's
tag turned on its side -- its box at the top and its windows' boxes down
it, each still showing dirty, live or working, and nothing else. A strip
has no room for text, so the tiling gives its windows one-line tags
whatever the text would wrap to, and the client draws no text, body,
terminal or page there: nothing is laid out in no width, a terminal is not
shrunk to one column, and what a view would scroll to waits until the
column is wide again. Button 3 gives the column the whole row and hides
the others, the row's `safe`: `Layout::full`, carried in `Arrange` like the
rest of the tiling, with the hidden columns' rectangles left stale as
acme leaves obscured windows'. Nothing draws, finds (`rowwhichcol`) or
places a window in a hidden column: a window meant for one lands in the
full column. A click on the full column's box lays the row out again with
the others back as strips -- acme's windows come back as tags after one
took the column.
Anything else that changes the row first lays a hidden row out so
(`rowadd`, `rowclose`, a drag), except a resize of the OS window, which
simply gives the full column the new row. `rowadd`'s 40% of the last
column comes from the widest column instead when the last is too narrow
to give, which a strip always is.

*Collapsing a column into its side.* B4 on a column's box (shift-click on
a laptop; a column has no tools menu for B4 to open) collapses the
outermost column that is not a strip, on either side, into that side's
strips. It is next to them already, so it becomes a strip where it
stands and nothing moves; its width goes to the next column in with
room. B4 on a column between two with room does nothing, nor on the last
column with room, since the row needs one. Strips therefore gather at
the two edges, which is also where B2 leaves them. B4 on a strip brings
it back, and so does B1, the one way back: a strip remembers the width
it had when it became one (`Column::restore`, a share of the row in parts
per million, so a resized window gives it the same part of the row) --
collapsed by B4, squeezed by B2, or hidden by B3 -- and returns to it,
taken from the columns with room nearest it, each keeping 80 pixels and a
box for its text. Bringing back an outer strip brings back every strip
between it and the columns with room too, so no strip is left stranded
between two columns that have it. They return innermost first, each
undoing the collapse that made it: a column that took a collapsed
neighbour's width and then collapsed itself remembers the sum, and hands
the neighbour's part back when the neighbour returns, so undoing a
stack of collapses returns the row to how it was, as far as the columns
beside it have the room to give. A click on the box of a window in a
strip is a click on the column's box: the column comes back and nothing
else happens, and the window grows from the next click, once it can be
seen (`coldragwin`, instead of its `colgrow`). Being taken to a window
in a strip, or in a column hidden behind one given the row, brings its
column back too (`Node::uncover`, `tiling::uncover`): every warp onto a
window -- a new one, a Goto landing, a notification taken -- passes
through the client's `take_warp`, which uncovers the column first and
lands the pointer on the frame that shows it. A new window is not taken
to a strip, though: one meant for a column down to its strip (the last
column, say, where acme puts what it opens) goes to the nearest column
with room instead -- the rightmost of those for a strip on the right,
the leftmost for one on the left (`tiling::nearest_open`, in
`Node::place`) -- so opening something does not undo a collapse.

A session starts as acme does: the top row and two columns (acme's
`-c` defaults to 2), files given at launch opening in the last column
(`init_session` returns it, as acme loads into `row.col[ncol-1]`).

*Resizing, as built:* acme's `colresize` scales each window's last
height by the column's new height over its old, and each window but
the last is then trimmed to whole lines; scaled again from the trimmed
height, every resize handed a window's remainder to the one below it,
and a window dragged back and forth gave the bottom windows the column
a few pixels a step. Each window keeps its share of the column's
window space (`Slot::share`, parts per million, `Slot::extra` the
pixels trimmed), read off the rectangles after any change the user
makes (a drag, a grow, an add, a close: every `winresize` but a
column resize's clears it) and left alone by a resize, which sizes the
windows by their shares; so a resize undone returns the layout it
started from.

The borders are acme's to the device pixel: acme's `Border` is
`scalesize(display, 2)`, 2 device pixels at 1x and `(2*dpi+66)/133`
above it (devdraw reports 110 dpi per unit of scale), 3 at 2x, and
the line between a tag and its body is 1 device pixel unscaled. The
tiling keeps its gaps at 2 logical pixels (integer layout, crisp
text); the client paints the device pixels beyond acme's in the
neighbour's colour (a tag reaching up, a column's contents reaching
left), so the black that shows is acme's width.

*Themes (Settings ▸ Appearance: Match System, Light, Dark; kept in the `theme` state
file):* acme's colours are the light theme; the dark one keeps its
make (`theme.rs`): two tinted papers, warm for bodies and cool for
tags, inverted to deep grounds; selections the tints lit; the mid tone
borders as they are; ink warm white; the handle colours kept where
they read on dark and lifted where they would not (the dirty blue, the
fenced red), each pair checked under a deuteranopia simulation as the
light ones were. System follows the window's appearance as macOS
reports it. Every colour the client paints comes from the theme,
the sixteen ANSI colours of terminals included: a cell whose colour
the program named by index (the palette entry not set by the program)
carries the index, and a program's inverse of the defaults carries
"the ink" and "the paper", for the client to colour by its theme
(`Cell` in entry.rs on the packing); a colour given as RGB, or a
palette entry the program set, is drawn as given. Web pages and
previews keep their own colours. What is not presentation alone
travels to the daemon as `ClientMsg::ClientConfig`, sent when a link
is made (an attach, a reattach) and again when the theme in effect
changes, a choice in the View menu or, under System, the appearance
macOS reports (which a window's first link is made before, so it is
told again once the window is up), to parked links too: the terminal colours (`TermColors`: ink, paper, the
sixteen) that programs asking with OSC 10, 11 and 4 are told, so one
deciding its palette by the background learns the paper it is drawn
on; a session with no UI answers acme's light ones, and with several
the latest to say. Focus: a terminal has the keyboard while the
pointer is over it and the app is in front (acme's model), and as
that changes the client sends `TermFocus`, which the daemon passes to
a program that asked (DECSET 1004, xterm's `CSI I`/`CSI O`); many ask
their colours again on gaining focus, and a theme change is followed
by focus lost and regained on the keyboard's terminal for that
reason. (DECSET 2031's dark/light notification is a possible
follow-on for the rest.)

*Automatic contrast correction (View ▸ Correct Terminal Contrast, on
by default; kept in the `contrast` state file):* programs choose their
colours for a dark terminal and name them outright -- a 256-colour
index, a truecolor triple, which the theme cannot touch -- so on light
paper `ls` comes out in pale yellow and `lazygit` in greys nobody can
read, and the few that choose for light paper do the reverse on dark.
As it paints, the client checks every cell's ink against the paper it
sits on, the cell's own background or the theme's, and where the two do
not read moves the ink -- only the ink, never a program's background --
in lightness toward the ink of the paper it is on (`contrast.rs`). Reads
is WCAG AA, 4.5:1, in the eye of a normal viewer and of a deuteranope
(Machado 2009's simulation) both: a red reads lighter to a deuteranope,
and one that passes for the first fails for the second. Hue and chroma
stay, so a yellow is a deeper yellow, the hue turned halfway toward the
nearest of the theme's own sixteen when one is within 40°, so the
corrected colours belong with the theme's; greys are not given a hue.
The ink is not set on the edge of reading but mirrored about it: one
that lay a little beyond the edge lands a little inside, one far beyond
lands deep, half as far in as it was out, so the shades a program tells
its things apart by stay apart -- to a deuteranope, who has lightness
where others have hue, two colours stay two where setting both on the
edge would make them one -- and a dark terminal's bright red is a light
one's deep red, which is what bright means on paper. Ink that reads is
not touched, the theme's own sixteen included: the light theme's bright
yellow on its paper does not, and is corrected like anything else. The
moves are in Oklab, where a step in lightness is the same size on any
hue, judged as drawn in eight bits (the edge found in floats can fall a
hair short once packed), and every answer is cached by the pair, so a
cell costs a lookup.

*Fidelity audit against plan9port acme (2026-09-05).* Read side by side
with `acme.c`, `text.c`, `exec.c`, `look.c`, `wind.c`, `cols.c`, `rows.c`
and `scrl.c`. Matching now: the three buttons and their chords, including
B1 while B2 is down passing the last selection as the command's argument;
a B1 sweep's chords (B2 cuts, B3 pastes) being the sweep's wherever the
pointer has gone -- another window, a page, off the window altogether
(`Acme::chord`, before anything is located, and `mouse_down_out`) -- as
`textselect` acts on its own text for as long as a button is held;
double-click selection of bracketed and quoted spans and lines
(`textdoubleclick`/`textclickmatch`); `Del`/`Delete`/`Delcol`/`Get` through
`winclean` (scratch windows such as `+Errors` and directories go at once;
a dirty window warns "name modified" once and goes the second time; a
small unnamed window never whines); the tag's words `Undo Redo Put Get`
coming and going as acme's `winsettag1`; `Newcol` making an empty window;
the last column being deletable, `New` making a column when there is none;
`Look` searching the window it runs in, wrapping, and moving
the mouse to the match; `Tab`, `Indent on|off` (autoindent, on in every
new window, as acme started with `-a`), `ID`; Put in an autoindent window
trimming the blanks at the ends of lines and at the end of the text
(plan9port 1617427, acme's `trimspaces`), since autoindent is the leading
cause of them: the file is written without them, and the buffer loses
them as an undo step of its own (`Proposal::PutTrimmed`, the runs deleted
from the end back under one group, then `Clean` at the version that
leaves), so the first Undo after Put brings them all back -- only spaces
and tabs before a newline or the end, so a CRLF file keeps its blanks and
`Indent off` keeps everything; and only on the lines made or changed
since the file was read or last put (apex's own: acme trims them all),
so a line that is the file's keeps the blanks it had, Markdown's two for
a break among them, and a Put changes on disk only what was changed in
the window (`text::trim_trailing_blanks_since`, against the text the
buffer was made from, which the server keeps for merging; where it is no
longer kept, nothing is trimmed); Up and
Down in a tag shrinking it to one line and expanding it; Up/Down scrolling
a third of the window and PageUp/PageDown two thirds; Home and End; the
erase keys; over web and preview bodies the page's own pointer: WebKit
never sets a cursor inside this window (hover reaches the page, its
cursor request does not reach the screen), so a script in every page
reports the CSS cursor under the pointer over wry's IPC (`auto` read
as WebKit reads it: a hand within a link, a beam in a field), the app
maps it to a system cursor and sets it itself, and while the pointer
is over a page gpui's cursor rect asks for a style behind which
`cursor.rs` puts a cursor whose `set` does nothing, so gpui cannot
undo it (`APEX_CURSOR_DEBUG=1` logs every cursor set and by whom);
double-click expansion with acme's
`isalnum` (`_` and any
rune above Latin-1 are word characters, ASCII punctuation is not);
scrolling as acme's is, by the rows of the frame and not the text's
lines: the origin is any rune, in the middle of a line as well as at its
start, and the view starts at the row the origin is on, the line
wrapped from its own start whatever row of it is at the top (so it
wraps the same wherever it is scrolled to). The wheel, the arrow and
page keys, and B1 and B3 on the scrollbar step across rows, so a line
that wraps to a screen of them scrolls through as any text does, and
the last row can come to the top; B2 on the scrollbar goes as far into
the text as the pointer is down the bar, by the rune (acme's
`textsetorigin`, not exact: on to the start of the next line when one
is within 256 runes, else in the middle of the line), and the bar is
acme's, the runes shown of all of them (drawn as a line and a bar:
MODERN.md "Scrollbars"). (Snapping the origin to a
line's start, as the client once did, left a window that is one long
line no place to scroll to but its start and past its end, and a long
last line no way to its bottom.) A wheel that clicks by lines has its
fractions carried over; a text body under the trackpad scrolling as a native view does
(`Acme::smooth_scroll`): by the pixel, carried on by the system's
momentum, which gpui passes on as more deltas once the finger has
lifted (its momentum phase is not given, so what follows a touch's
end is taken for it), and past either end -- the start, or the text's
end at the bottom of the view, as a native view's end is and not
acme's last line at the top (which the scrollbar still reaches, and
from which the trackpad only bounces) -- against AppKit's rubber band, which a
finger holds and which springs back once none does. The spring is
critically damped and runs on the time that passed, not on its ticks;
momentum that reaches an end is handed to it as its speed, so the text
goes out and back once, and what more momentum comes that way is spent
until a finger is down again. (Momentum pushing the pull out while the
spring pulled it in, each at its own rate -- scrolls at the display's
120 a second, the spring at 60 -- shook the text on some machines.)
Only whole rows crossed reach the session, as the view's origin (the
row's first rune); the pixels between them and the pull past an end are
this client's (`Smooth`), dropped whenever the origin moves by anything
else (the scrollbar, a key, a jump, another client), and the body is
laid out from them, with the rows a screen above measured every frame
(`TextLayout::rows`) so that scrolling up crosses them without a jump.
What brings a view to a place (a jump, `textshow`) puts it at a whole
row and drops the pixels; typing, which asks only that the selection be
in view, keeps them while it is, or each key would draw the body at its
row and the next frame back between rows. Where a view is brought to
(a quarter down for dot, three quarters for a win's output, half for
the selection) is measured in rows (`top_for`), and the row at the top
may be any row of a line: a long line of output is many rows, and
counting it as one left what was to be shown below the bottom. The rest
of the line is kept in view when it fits, and a line taller than the
view is brought to where the place was to go; and
the pointers: plan9port's big arrow always, the box while
a layout box is held. Also matching: the scrollbar scrolling
continuously while a button is held, the pointer kept on the bar
(`textscroll`: 200 ms, then every 80 ms, by the pointer's height in the
bar); `^F`/Insert filename completion (`textcomplete`, with the file
system on the server: a unique match completes with `/` or a space, a
common extension is inserted, otherwise the candidates are listed in
`+Errors`); B1 dragging past the top or bottom scrolling by the distance
(`framescroll`); the mouse pulled up as a tag closes under it and pushed
down as one expands over it (`winresize`); `Kill name` ending every
running command whose first word is `name` (the server tracks the
commands it starts); the session showing each running command while
it runs (a pill in its tag, *Processes are the session's*), "`name:
exit status`" in `+Errors` when one ends
badly (`waitthread`, `runproc`'s naming: the first word without its
directory, `|sort` for a pipe); `Zerox` refusing directories; newline ignored in
column and top tags; acme's `+Errors` an errors window (kind `Errors`,
scratch) at the directory of the window whose command produced the
output, made in the last column (`errorwin1`), with no `Undo` or `Put`
for it. Decided against
acme, by design: `Exit` detaches this window and the session lives on
(acme refuses while windows are dirty; nothing is lost here); sessions
are kept on disk by the daemon as they change (§12), and `Dump [file]`
writes one to a file of its own (`~/apex.dump` when none is named, as
acme's `$home/acme.dump`), which `Load [file]` makes a new session of --
its label made unique, the UI going to it -- rather than replacing the
session at hand, as acme's must; `Send` on a terminal
types the snarf buffer plus a newline into the shell and on a text window
appends it to the body; `Local`, `Incl` and `Abort` are not commands.

^H, ^U and ^W erase exactly as acme's `textbswidth`: ^W skips
non-alphanumerics, then erases the alphanumeric run, never past the start
of the line or the window's origin; with a selection, the selection is
cut first and then the width is erased, as acme does.

*As built (`apex-client/src/shell.rs`, `mac/`).* `mac/build-app.sh`
makes `Apex.app`: `apex-ui` as the executable, the `apex` command beside
it, and an icon of a space bunny (`mac/space-bunny.svg`, and drawn at
1024 in `mac/space-bunny-1024.png` -- the sticker's own outline filling
the height, on nothing). Since macOS 26 a bundle's icon is set in a
rounded square, so the bundle's is an Icon Composer icon,
`mac/apex.icon` -- the sticker on navy -- compiled by Xcode's `actool`
into `Assets.car` and `apex.icns` (without Xcode, the sticker alone,
scaled by `sips`). The icon is two layers, the sticker's shape in
white and the drawing's ink over it, and its navy is a deeper one in
the dark: the system's dark, clear and tinted icons are made of those,
a shape of glass with a drawing on it. While the app runs it sets the sticker alone as its
Dock icon: the outline, with no square round it. Launched with no arguments the app makes sure a daemon
answers on the default socket — starting one through the bundled `apex`
with the home directory as its working directory — and opens its window
on the session it had last time (`~/Library/Application
Support/apex/last-sessions`), else the first existing session, else a new
`local`. The title bar is the app's own: tabs for the connected
sessions and `+` (⌘T) opening the picker, which is every way into a
session: going to a tab, opening a session that is there, making one
by the name typed on any host, or adding a host. Choosing
re-points the window. The
menu bar carries Quit, Hide, Sessions, Close Window and the
Edit menu, whose items act on the text under the pointer, as acme's keys
do. Not yet: remote sessions in the selector, an About window.

*As built, since:* the menu bar is the Mac's -- Apex, File, Edit, View,
Go, Session, Window, Help -- each item a word of apex's with its key
beside it, or one of the app's own doings ("⌘↩ is a word", below, as
built). File ▸ Close Window is apex's window (`Del`); the Mac's is
Window ▸ Exit. About Apex is a scratch window, `+About`: the version,
the build and protocol, the daemon's, the credits. Help has the user's
guide, the keys (`+Keys`) and the logs.

---

## 12. Logs in memory; compaction; sessions on disk

Logs live in the server's memory; the server is a long-running daemon.
Snapshots are taken periodically (and on detach) by the node holding the
state, and compaction truncates a log below its snapshot, so logs stay
bounded. The logs are never written to disk; the sessions are, as acme's
`Dump` writes its windows: what each window is and what of it is nowhere
else, so a session outlives its server -- a restart, a crash, a reboot
(#40).

*As built (`apex-core/src/dump.rs`, `apex-server/src/persist.rs`):* a
dump is not a snapshot. It is versioned JSON saying what the windows are
-- a file at a path, a directory, a terminal in a directory, a page at
an address -- with the text that is nowhere else (unsaved changes, the
scratch windows', a terminal's last 2000 lines), each window's tag,
selection, font and tabs, the columns' tags, the tiling as it was, the
session's identity, label, directory and settings. A file or directory
as it was read is read again. Loading makes each window again with the
ordinary ops under new ids and lays the tiling out in one `Arrange`, so
a dump written by one build reads in the next; a tiling that does not
read is laid out anew. Unsaved text comes back over the file as it is
now -- dirty, stale if the file moved on, one Undo from the file -- and
a terminal comes back as Terminal.app restores one: its old output, a
faint line saying when it was restored, and a new shell in its
directory, never the command it ran. What belonged to the process goes
with it: attachments and leases, running commands, notifications, the
statuses programs said, undo.

The daemon (`Daemon::run`; not a test's, `run_with`) keeps its
sessions in `~/.apex/sessions/`, under its socket's path: each written
when it changed (every five seconds at most; a terminal's output alone
is no change), atomically, and all of them when it stops (`apex stop`,
a SIGTERM or SIGINT). Starting, it restores each, oldest first -- the
same identity, so a UI's tab finds it -- and runs its profile as for a
new one; a dump that will not load is set aside as `id.json.bad`.
Ending a session forgets it.

*As built:* the daemon compacts every shard's log after each round of
shipping, below what every connection has been sent and both its
replicas have applied, and a mirror compacts each shard as it applies
entries (a led shard once the server has acked them too), so a log
holds what is outstanding, not the session's history. A terminal
publishes only what changed since it last did (the rows that differ,
the top, the links, the cursor), nothing on a wakeup that changed
nothing, and the file watcher forwards writes, creations, removals and
renames, never opens or reads (on Linux every open of a watched file is
an event, the server's own reads included, which fed a loop). A daemon
and a win tool that had grown to gigabytes on a spewing terminal and a
watched file were what showed the need.

*Measured:* the attach snapshot carries each buffer's undo and redo
history, so a session that has absorbed 100k keystrokes ships a 770 KB
snapshot for 115 KB of text. Undo should be bounded (acme keeps it all,
but acme never ships it) or left out of the attach snapshot and paged on
demand; either brings attach down to the cost of the text.

---

## 13. Security

Local access is the Unix socket's file permissions. Remote access is ssh;
the server never listens on the network. Attachments are unforgeable
server-issued ids; fencing prevents a stale attachment from writing. Tools run with
the server's credentials, as acme's do.

---

## 14. Milestones

1. **`apex-edit`** — the Edit language and libregexp port with the
   acceptance suite of §8a, including the `sam -d` differential harness.
   *Done.*
2. **`apex-core`** — buffers, views, undo, shards, entries, `apply`,
   snapshots, hashing, built-in commands, lowering of Edit change logs.
   Property tests: two instances, random entries, equal hashes. Criterion
   benches for apply, view adjustment, snapshot/hash, and replay. No UI: a
   headless driver replays recorded logs for profiling. *Done.*
3. **Server + attach** — registry and metalogs, sessions, attachments,
   leases with transfer-then-reclaim, fencing, the attach protocol over a
   Unix socket, detach/re-attach, terminal rows paged, `+Recovered`.
   *Done except:* transfer (reclaim only), resume by attachment id, row
   paging, `+Recovered`.
4. **Client** — the gpui prototype re-layered as a pure renderer and input
   device over core state, first in-process, then over the socket. Zerox
   becomes two views on one buffer. Multiple sessions per client and the
   session selector. *Done except* the session selector.
5. **CLI + control protocol** — `apex` subcommands, `events`, proposals,
   `win`/`Watch` ports, plumbing rules as commands. *Done except* `Watch`,
   plumbing rules, `detach`/`lease`/`log`, the init script.
6. **Files** — watcher, stale/dirty flow, `Get` in the tag. *Done except*
   directory refresh and diff-based reload.
7. **Remote** — `apex attach host/session` over ssh stdio; hash checks.
   *Done except* hash checks; exercised with the bridge run locally, not
   yet over a real ssh session.
8. **Tools** — `apex lsp`, agent harness, tool leases.

---

## 15. Measurements

Release builds on an M-series laptop. Core (`apex-core/benches`): a
keystroke applies in ~260 ns, an edit adjusting 100 views in 0.7 µs, a
1 MB buffer hashes in 0.9 ms and snapshots round-trip in 0.3 ms, 20k
entries replay in 2.2 ms. Edit (`apex-edit/benches`): `x/fox/ c/cat/` over
1M runes in 3.2 ms.

Socket (`apex-bench`, daemon on a thread of the same process, one round
trip = client → kernel → daemon → kernel → client):

| what | p50 | p99 |
|---|---|---|
| ping round trip | 12–20 µs | 18–42 µs |
| one keystroke: local apply, flush, server ack | 14 µs | 20 µs |
| 100 000 keystrokes in one flush | 1.8 M entries/s | |
| attach: connect, snapshot, decode; 120 KB text, 770 KB snapshot | 4.2 ms | |
| attach; 1.2 M runes, 1.9 MB snapshot | 6.2 ms | |
| attach; 11.5 M runes, 11.9 MB snapshot | 32 ms | |
| terminal key → new rows on the client | 180 µs | 260–540 µs |

Through `apex attach --stdio` run locally (the ssh path minus the
network: two more processes and two pipes per direction): ping 26 µs,
keystroke → ack 21 µs, throughput unchanged, attach +4.5 ms flat (the
snapshot crosses two more pipes), terminal key → rows 195 µs.

The transport is nowhere near the budget of a frame; the attach cost is
the snapshot's undo history (§12), and terminal latency is the pty and
the parser, not the socket.

---

## 16. Open questions and exploration

### Exploration: tool-defined shards

Not for v1, but worth keeping in view. Today the shard kinds are fixed
(buffer, window, layout, term, metalog, registry) and tools reach the
system through proposals, execs and metalog entries. The generalisation is
to let a tool **register its own shard kind** with its own entry schema:
the shard is created through the metalog like any other, leased to the
tool (pinned to it while it lives), replicated to clients that subscribe,
snapshotted, hashed and paged by the same machinery. A plumber would then
be a shard whose entries are rules rather than a set of metalog entry
types; an LSP tool would keep diagnostics in a shard the client renders
in the gutter; an agent harness would keep its transcript in one. The
appeal is that "extension" would mean "another shard", with fencing,
provenance and re-attach for free. The cost is a schema-registration
story, clients that must render entries they do not understand, and a
harder question of what a client-led shard kind would even mean. Do it
only if a second or third concrete need for it appears beyond plumbing.

### Exploration: agents over ACP

`exp/acp` is a spike, outside the workspace's supported surface: an
Agent Client Protocol client (`apex-acp`) written against the public
tool API only, so it is also a test of that API's reach. An ACP agent
runs as its child; the session is a window `DIR/-claude`, named for the
agent after a `-` as win names its own, with `+run` and `+transcript`
beside it for what it puts out, in the acme manner of `+Errors`: a
program's window is the `-`, its auxiliary output the `+`. All of them
are live, so none is offered a `Put`. The agent's text streams
in at an output point, what the user types after it is the next prompt
(`Send`, which the window puts in its own tag; Enter is Enter, since a
prompt is as many lines as it wants, and a `Send` during a turn queues
behind it), the plan a block replaced in place, and a permission request
a line offering `Allow Always Deny Never` to B2, which then says what
was decided. `Interrupt` ends the turn the agent is in
(`session/cancel`), as Esc does in the Claude CLI, and takes anything
queued behind it with it: it is an end to the work and not to one turn
of it, and the window is told how many prompts went so that it knows it
is no longer busy. The handle says what the window is waiting for: it pulses
(`set_working`) and is live while the agent works, is clean when the
answer is whole and nothing of the user's is left in it, and is dirty
when a prompt is typed and not yet sent -- dirty meaning here what it
means of a file, your text and not acted on (`set_clean` after every
settle is what leaves it free to mean that). It rests while the agent
waits on an answer, so the window says whose turn it is, and `Preview` toggles a page beside it (`new_page`) holding
the last exchange the agent finished, rendered through the session's
markdown converter: what was asked, quoted as markdown quotes it, and
then the answer to it. The answer is the agent's *last* message of the
turn and not every message of it: the ones before are the commentary it
made on the way, which the window keeps a line of each and which read as
nothing at all run together on a page. It stands still until the next
answer is whole, where the transcript has the half-said. What was asked
is held against its turn (the agent takes prompts in order, so the
prompts wait in a queue and each comes off with its answer), so a
prompt queued during a turn is still shown with the reply it got.

*What the agent is doing* is one line at the end of the session's
window, written over as the work moves on and gone as soon as there is
anything else to say: the agent's own words for the call (ACP's `title`
-- what the agent would say it is doing), with the status glyph in
front. One line, and a short one: a title is often the command itself,
heredoc and all, and a window meant to hold the summary of the work
must not swell with the code in it while it is going on, so what runs
past the first line or past its width is cut with a `…`. That window
holds the conversation and the decisions in it and nothing else -- not
a log of every read and grep -- so it does not grow by a line a tool
call. The line lives at the end because the window's own output point
is there; anything else written takes its place, so a position
remembered across a write is taken after it is gone, not before.

*The left margin says who is speaking.* What is said in the session's
window is marked, so that a glance down the column tells one from
another without reading a word: `–` is apex itself (what the agent is,
what it is ready for, what was asked of it that could not be done, a
listing it was asked for -- marked once at the head of a block, as a
message is) and `•` is what the agent answered. Shapes rather than dots
-- a bar, a bullet -- since nothing in a window has a colour to be told
by, and a size is a poor difference; of a width, since a wide one would
stand out for no reason, so the bar is an en dash and not an em, which
is also not the hyphen a Markdown list begins with, a reply being full
of those. `?` on a question and `⋯▶✓✗` on the work are the other two
things the margin holds, and neither is a voice.

*`~` ends a turn,* and so begins the next thing said: what stands under
it is the user's, which is why a prompt wants no mark of its own -- it
is what lies between the `~` ending the last turn and the bullets
answering it. At the end of the window the marker is also where to
type: it is set off on both sides and the cursor is left on the line
below it, the output carrying the dot along (§ the tool API), so
nothing has to be clicked to answer. It is put down when the window
settles and taken away by anything written after it (with the action
line, in `out`, and the blank lines around it go with it, so that
taking it away leaves what was there and no more); a prompt sent under
one leaves it where it is, and it stays as the record of where that
exchange began. A prompt queued during a turn never waited for the
window to settle, and a replayed one never had a window to settle in,
so each is given a marker as it is written: a prompt is never without
one. The transcript beside the window is marked the same way, though
nothing is typed in it, since the record wants the boundaries the
conversation had.

*What the agent says* begins with a `•`, a message to a bullet. The
calls are taken away again as they finish and the messages are not, so
what the window keeps is a line a step of the work, which is what the
agent itself thought worth saying about it. Where one message ends and
the next begins is the agent's to say (ACP's `messageId` on each
chunk); an agent that does not say is taken to have ended one wherever
anything else is written. The bullet waits for the words it stands in
front of, since a message that opens with a blank line would else
leave it on a line of its own, and it is ours rather than the agent's:
the page `Preview` renders has what was said and not our mark on it.

*The transcript* is the whole of what the session said, machinery and
all: a line a tool call whose glyph is ticked off in place, the files
they work on plumbable `path:line`, their edits as diffs, the plans,
the questions and what was answered. `Transcript` (or `-transcript`)
opens a window on it, `DIR/-claude+transcript`, and closes it again, as
Del there does. It is kept whether or not a window is showing it -- the
text and the offsets it is written over at -- so a window opens on the
whole of the conversation rather than on the rest of it, and one closed
and opened again says the same. Nothing is shown at: it is written at
the end with `insert_following`, as the session's own window is, so it
follows its output by acme's rule (§8, win's) and carries the dot with
it: scrolling back to read a diff holds it still, and the run window
beside it does the same. Only a rewrite in place -- a status glyph, the
plan block -- goes through `replace`, which moves nothing. The two are written from the one update: what the conversation
says goes to both, and only the machinery differs. Decisions go to
both, and a question asked under a tool call's line in the transcript
has to name itself in the window, where no such line stands.

`Mode` reaches the agent's modes (Claude's manual, accept edits, plan,
auto, bypass), `Commands` its
slash commands, `Login` its authentication when it wants one. The agent
reads files through apex when a window has them (unsaved edits included)
and writes them back the same way, as an edit followed by a `Put`, so
the change is visible and undoable and on disk for whatever the agent
builds next; with no window open it writes to disk, where the watcher
(§9) brings it into clean windows. Anthropic's `claude-agent-acp` is the
default agent, run from an install or fetched with npx, on the Claude
Code CLI's own credentials.

*Taking a session up again.* Two things outlive the program and
disagree: the agent keeps the conversation, and the window keeps dead
text. The agent's record is the one still true, so a resume rebuilds the
window rather than adding to it. `Resume` lists what the agent has had
in this directory (`session/list`, filtered by `cwd`, newest first) a
line each: the id the agent knows it by, when it was last worked in,
and what it is about. Nothing of a session is kept on our side -- the
agent knows them all, and the id is the name we call one by. The time
is shown at the resolution that tells it apart, the clock today, the
weekday within the week and the date beyond it, in this machine's zone;
the column is as wide as the widest of them, as every other listing
here is sized. The listing is text like any other, so B3 on an id takes
that session up (`Rule::plumb`, scoped to the window). A click stops at
the hyphens -- they are not word characters, so what B3 hands us is one
part of a uuid and not the whole -- and a part that tells the sessions
apart is enough; a sweep gives the whole. A hex word naming no session
of ours is refused rather than left unanswered, so B3 falls through to
what it would have done: the plumber's hand-back (above) is what makes
a rule this broad safe to offer. `Resume ID` says the same in words,
and `-resume` starts on the newest without asking. `session/load` then
says the whole of it again as ordinary `session/update` notifications,
which is why the rest needs no special case: tool calls, plans and diffs
rebuild themselves through the code that shows them live. Three things
differ. What is replayed is gathered until the whole of it is here, so a
load that fails leaves the session we had standing. The window is not
scrolled to on every chunk of two hundred, but once, at the end. And
`user_message_chunk`, which is dropped live because the user's words are
in the window already -- they typed them there -- is on a replay the
only source of their half, and is written as the prompt it was. The one
line saying what the agent is doing earns its keep here: in brief the
tool calls collapse into it as they go, and a resumed window reads as
the conversation rather than as the machinery, while the transcript
takes the whole reconstruction whether or not a window was showing one
at the time. An agent that can continue a
session but not say it again (`session/resume` without `loadSession`)
hands back the session alone, and the window says so.

*Terminals* (the protocol's `terminal/*`, advertised as a client
capability) are how an agent runs commands: it asks us to start one, to
say what it has written, to wait for its end, to kill it, to let it go.
A terminal here is a child of ours with its output captured, not a pty
-- what the protocol asks for is a command run, its bytes kept and its
exit status reported, and nothing in it is interactive. Every command's
output goes to one window beside the session's, `DIR/-claude+run`,
acme's `+Errors` for what the agent runs: one window rather than one a
command, so a turn that builds and tests and greps does not bury the
column. Each command's output is headed by the command itself whenever
another wrote last, and followed by how it ended, and it arrives live,
so a build is watched as it runs and a compiler's `path:line` is
plumbable the moment it is printed; the window follows its output by
acme's rule (§8, win's), so scrolling back to read an error holds it
still. The handle pulses while anything is running. `Stop` in the
session's window ends every command going; Del on the run window clears
it, and what is still running goes on into a fresh one; deleting the
session's window, or releasing a terminal, ends the commands it holds.
A command is started in a process group of its own so that ending it
reaches what it started -- killing the shell alone would leave the
build running. What the agent reads is the command's own bytes, to the
byte limit it asked for (truncated from the front, at a character
boundary, as the protocol says); the heading and the exit line are the
window's, not the transcript's. Left out so far: images, several agents
in one window.

What the spike says, back to apex. Tools that write a window they also
watch need their own edits filtered out, which the crate now does. An
agent's transcript wants to be a shard (above), not a buffer the tool
patches: the tool keeps offsets for the output point, each tool call's
status glyph and the plan block, and shifts them through every edit by
hand. The prompt/output split wants a first-class mark. And agents
resend a tool call's whole content with each update, so a client that
appends must remember what it has already shown; a shard of entries
keyed by tool call would make that the model's problem, not the
renderer's. And the terminal capability wants a terminal: the tool API
has no way to make one (a `term` shard is the server's, §3.2), so the
spike captures a child's pipes instead and gets no pty, no `^C`, no
interactive command -- the one place where the public surface fell
short of what the experiment needed.

### Exploration: a pane of agents

`apex tool agent` began as a second spike on the same API (`exp/agent`,
`apex tool agent`) and now comes with apex. It says
what every agent in the session is doing, fed by the
hooks Claude Code and Codex offer rather than by a protocol of our own.
`apex tool agent install` puts the hooks in; each one is `apex tool
agent hook AGENT`, which appends a line to `~/.apex/agent/SESSION.jsonl` and
exits. It reads the logs and nothing else -- no socket, no
daemon -- so nothing need be running when an agent starts, one
started late sees what came before it, and two see the same; the logs'
directory and each open transcript's are watched with `notify` as §9
watches files, a slow pass every few seconds catches what a watch let
by, and an agent whose process is gone (found once, asked after with
`kill(pid, 0)` on that pass) goes the way of one that said
`SessionEnd`.

It has no window of its own by default: what it offers, it offers on
the windows the agents are already in, and what it says, it says with a
notification. An agent that wants the user -- its turn over and the
next prompt theirs, a permission to answer, a turn that failed -- has
the terminal it runs in notified, so the window's handle and the
session's square (§4.1) say so and a click on the square goes to that
agent, one agent a click; it is lowered as the agent goes back to work.
The notifications are the tool's, so it dying leaves none waiting.
One the user has attended to is not raised again until the agent has
been back to work and come to want something afresh. An agent with no
terminal in this session has no notification.  A tool
with no window of its own cannot tell it is over by its window going,
so `Tool::alive` says whether the session is.

`-a` adds the overview window, `DIR/-agent`, a block an agent, the
margin its state in the order they want attention -- `?` asking, `✗`
failed, `~` your turn, `▶` at work -- with what it was asked and what
it is doing about it under, the tool call in the agent's own words as
the action line of apex-acp has it; a block that changes is written
in place. B3 in a block (a plumb rule on the window, refused outside
any block so that B3 keeps its meaning there) opens the agent's
transcript, `AGENTDIR/-claude+ID`, named for the agent's directory so
its `path:line`s resolve from where the agent worked, and read from the
agent's own record as it grows, in the transcript window's idiom.
`Preview` is apex-acp's: the last exchange the agent finished as a
page, the prompt quoted and the answer under it through the session's
markdown converter, written afresh as each turn ends, since the `Stop`
hook carries the agent's last word whole.
`Goto` goes to the agent itself: the hook keeps the `apexsession` and
`winid` apex put in the environment of the command that started it,
and `Tool::switch` takes the pane's UI to that window, in that session,
so the pane is a way straight to any agent from anywhere. What the pane
says back to an agent goes the way apex already has: a permission is
answered where it stands (`Allow Deny Ask`, written into the block),
the answer is a `Decision` event in the agent's own log, and the hook
that asked, having seen a pane's presence file, waits on the log and
hands the decision to the agent; a prompt is `apex term send` into the
agent's terminal; an agent is `Newterm claude`; its changes since the
session began are its repository's own diff (git, sapling, mercurial),
in a window at the repository's root drawn as a diff (as `apex diff`
shows one, a line's number the way to that line); the directory's past sessions are listed as apex-acp's
`Resume` lists them, and an id B3'd anywhere opens a transcript by a
plumbing rule the tool offers. An agent in a terminal of the tool's own
session (the recorded `apexsession` is this one's, which
`Tool::session` says) has the verbs offered on its window, by
rules naming it -- `Transcript`, `Preview`, `Changes` while it runs,
`Allow Deny Ask` while it asks -- so the agent's own window answers it,
as apex-acp's does; that, and the notifications, are the whole of it
without `-a`. And `CopyContext`, a rule by window kind in every text window, copies
the window's selection, or the current line when there is none (`Tool::snarf`, so the clipboard too), headed by
`path:line:` and fenced, for the user to put into a prompt as they see
fit; it is copied rather than sent to an agent, so how it joins the
prompt stays the user's. Both are the session's agents, `-all` every agent on the
machine, whichever terminal or editor it was started from. The same logs read as text: `ls`,
`wait` (the agent's state as the exit status) and `events`, for
scripts to chain on. What the
spike says back: the hooks carry the call's id, so a call's status
can be written over in place in a transcript the agent itself keeps;
and the same offsets-by-hand that apex-acp keeps are kept here too, a
second vote for the transcript being a shard.

### Open questions

- Granularity of `layout` leasing when a tool wants to open windows while the
  UI leads layout: proposals suffice, but a burst of `apex new` from a script
  is many round trips; batch in the CLI.
- Whether `window` selections for terminals should be cell-based or
  offset-based over the paged rows.
- Web windows (deferred): server-side screencast vs client-side Chrome
  with server-side URL state.
- Multiple UI attachments to one session with independent layouts
  (multi-player) — explicitly out of scope; the per-shard design leaves
  the door open.
- Naming: keep acme's command vocabulary verbatim (`Newcol`, `Delcol`,
  `Zerox`, `Putall`) so muscle memory and existing scripts carry over.

## Windows are what they are

*As built (protocol 38):* a window's path, label, kind and scratch flag
are its state, not words in its tag. acme names a window by the first
word of its tag, and apex did too, which made the tag a little language
-- `name verbs | yours` -- that everything parsed: a name with a space
in it could not be one word, a terminal's title had its blanks turned
into `␣`, auxiliary windows were told by a `+` or `-` in their last
part (`+Errors`, `FILE+Preview`, `dir/-host`), apex rewrote the words
before the `|` as the window's state changed (`update_tags`), and a
name typed there was taken up when the pointer left (`commit_tag`).

- The **path** is a text window's buffer's name, and a terminal's or a
  page's own (`Window.path`, `WindowOp::Path`): the file, the
  directory (with its slash), the terminal's directory, the URL.
  `Node::set_window_path` sets it; `SetPath` proposes it.
- The **label** is words beside the path: a terminal's title or
  host, a tool's name for its pane (`agents`, `claude 0b1c1425`). It
  is one of the things said of the body, under the key `label`.
- **What is said of a body** is a table, a value under a key
  (`Pane.meta`, `apex_core::meta`, `WindowOp::Set{key, value}`;
  `Proposal::Set` proposes it, `apex win set`, `Tool::set_meta`). A
  key is a word of letters, digits, `.`, `-` and `_`. Apex's own:
  `label`; `tool`, the name of the tool that owns it (set by `Own`);
  `note` and `start`, that tool's words for taking the window back
  and for being started again; `diagnostic`; and `type`, what kind
  of text the body holds, as a file's suffix says it (`md`, `html`).
  Anything else is whoever said it's, a tool's keys best under its
  name (`agent.thread`). A body's type is what it says, else its
  name's suffix (`Node::type_of`): it is what View and Preview go by,
  so a tool's window is named by the directory it is about, labelled,
  and says `type=md`, with no file's name made up for it. A rule asks
  what a window says with `says` (`-says=KEY=RE`), `type` being that
  same reading; `apex win list -where KEY=VALUE` finds windows by it.
  The table is in a dump (version 2; the fields a dump before it had
  are read into it).
- The **kind** is stored (`Buffer.kind`): File, Dir, Term, Errors,
  Web, Preview; an errors window is one at its directory, a preview one
  at its file, found by path and kind (`Node::window_of`).
- **Scratch** is stored (`Buffer.scratch`): never saved, never dirty.
- The **verbs** apex offers (Del, Snarf, Undo, Redo, Put, Get, Back,
  Fwd, Send) follow from these and the buffer's state
  (`Node::window_verbs`), computed, not written anywhere.
- The **tag**'s text is the user's words alone (`Look ` to begin).

The client draws a tag's head from this state before the text: the path
(its folders dim, its name strong; Untitled for a new window), the
label on a chip, the verbs as icons, a hairline. B1 or B2 on a verb runs
it; B3 on a folder or the name plumbs the path to there; a double-click
on the path makes it a field, return renaming the window; one click on
a folder or the name brings down a picker of that folder's entries,
listed by the host as ^F's are, return opening one (a file or a
folder) in its own window and ⌥return in this one, → going into a
folder and ← back up. Tools and the CLI say the same things
explicitly: `WindowInfo{path, label, kind, scratch}`, `Tool::rename`,
`set_label`, `new_scratch(path, label)`; `apex win list` prints each,
and `apex win rename`, `label` and `tag` set them.

### Icons

*As built:* every icon the client draws is in one table
(`icons::ICONS`), under apex's name for what it means -- `Del`,
`status:done`, `kind:term`, `chevron` -- and is one of Pierre
Computer's (<https://github.com/pierrecomputer/icons>, Apache-2.0;
`assets/icons`, the ones apex uses and no others), or apex's own after
it where it has none (`assets/icons/apex`: Undo and Redo, the three
dots of work, a chevron pointing right, Del's two on a lens). They
replaced drawings after Lucide's, 24 units with a line of 2, scaled to
wherever they were drawn, and a dozen other means: letters (×, +, ✓,
›, →), shapes built of paths and of divs, SVGs of their own.

The rules are the library's, which were agreed with:

- *Each size is its own drawing.* An icon has one made for 12 points
  and one for 16 -- less in the smaller, a line of 1 against 1.25 --
  and `icons::icon(name, side)` gives the 16 from 14 points up and the
  12 under that. Nothing draws a 24 scaled down.
- *At its own size, on whole points.* What draws an icon gives it a
  box of 12 or of 16 wherever its place allows (`icons::fit`: 12
  beside text of 12 and 13, 16 beside 14 to 17), so a line of the
  drawing is a line of the screen's at 1x and at 2x: a tag's verbs, a
  status's icon and a web window's header 12; a row's kind in the
  sidebar and the windows' menu, the copy handle, the palettes' glass
  and the sidebar's button 16; a letter's stand-in (×, ›, ✓) 12. Only
  a sketch's bar squeezed under 12 points scales one.
- *Judged beside the text.* A verb's icon is centred on its em in the
  tag's line; the session's directory's folder stands on the baseline
  as a letter does.
- *One ink.* A drawing says where there is ink and gpui tints it
  (`paint_svg` takes its alpha alone): an icon is in the ink of its
  place, and none is told from another by colour. (`IconCopy` draws
  its back sheet at half strength; that is the library's.)
- *Outlines, without states.* No icon is filled to say something is
  on, or open, or chosen: the handle's dot and the marks of how work
  stands say states. The one exception is in the sidebar's rows, where
  the kind of a window with changes not written is its icon made solid,
  so a row says what its window is, modified or not.

Not icons, and as they were: those marks (`activity.rs`: the dots,
the hollow ring, the wave), the pointer's badges and the Dock's
symbols (SF Symbols, AppKit's), the bunny.

The drawings are filled paths, their insides cut out by winding or by
even-odd; the tests rasterise every one with gpui's renderer and look
for ink, and for none inside an outline. A drawing's name in gpui's
atlas is its file's, so the two sizes of an icon are never taken for
one another, and painting one allocates nothing.

## Processes are the session's

*As built (protocol 39):* what the server runs for a session is a
record in its metalog, not a word in its top row. acme's `waitthread`
put a running command's name at the front of the top row and took it
out when the command ended; apex did the same, editing the top row's
text on the side, so what ran was known only as a word in a buffer --
with no identity, no status once it ended, nothing of where it came
from or where its output went.

- `MetaOp::ProcStart` records a process as it starts: its pid, name
  (the command's first word, or what it calls itself), command line,
  directory, where it was run from (a window, a column, the top row),
  its kind (a command, a script of the session's, a program that
  announced itself) and where its output goes (a directory's errors
  window, a buffer's selection). `ProcRename` follows a program naming
  itself; `ProcExit` records its status (acme's wait message, empty for
  a clean exit) and when. `Meta::procs` keeps those running and the
  last few that ended (`PROCS_ENDED`).
- The server reports a shell command's start with its pid from the
  thread that runs it, before it can end, on the channel its end comes
  by; it appends the record as it pumps (`Server::flush_procs`).
- A terminal's shell is a process too (kind `Term`), started when its
  window's shell is, ended when it exits or is hung up with its window.
  `apex ps` lists the record (with -a, the last few that ended and how);
  the pills and the sidebar leave terminals to their windows.
- The top row is the user's text; the client draws the running
  processes before it as pills (`Head::procs`), each its name and a ×.
  The × ends it (`Kill` by its pid); B1 on it goes to its output (the
  errors window, made if its output has not come yet, or the window
  whose selection it replaces); B3 to the window it was run from. The
  sidebar lists them under the session's windows, a row each, the same
  three ways.
  The pointer on a pill brings a card under it: the whole command line,
  the pid, the directory, when it started (the clock's time, and how
  long ago) and where it was run from.

## The session's place

*As built (protocol 41):* a session has a current directory, and knows
the host it runs on: `MetaOp::Cwd { host, dir }` in its metalog, made
with the session and changed by `ClientMsg::Cd` (`apex cd DIR`, the
title bar's crumbs), which the daemon checks is a directory on the host
-- resolved lexically, as a shell's `cd`, not through links, so it
stays a prefix of the paths opened in it. The server's own directory
follows it: commands run from the session's tag or a column's, and
terminals made from them, run there.

The title bar shows the host, dim, and the directory as crumbs, left of
the session's tag. A crumb clicked lists the folders in it (folders
only), typed after the crumbs to narrow them; `./` first, the folder
itself: return cds there, → goes into a folder, ← up out of one.

A window's tag draws a path inside the directory from there on, after
the directory's mark: a small folder in outline, and no slash after it --
the folder is one -- so [folder]src/main.rs, and [folder]README.md for
a file in the directory itself. Any other path is whole, from `/`, so the two cannot
be taken for each other. The mark is a folder of the path as `src/` is
(`Atom::Dir`, of the directory's length): a click on it lists the
directory, B3 plumbs it -- which opens its window -- and the 1-2 chord
snarfs its path. So every path has the directory it is in as a part to
press; a file in the session's directory used to show its name alone,
with no way from its tag to the directory. The directory itself is the
mark alone, the window's name.

The mark is apex's own drawing (`icons/apex/Here`): a folder in
outline, one line of the weight of the handle's ring and the icons
beside it, with nothing inside it -- drawn for 10 points on whole
points. (Pierre's solid folder was tried first: the heaviest thing in
a tag, its stripe a smudge at 10.) A hair of room follows it. In the
sidebar the directory's own window is named by its last part
(`apex/`), not by the mark: alone in a row there was no path for it
to head. It is at the left of its cell, its middle the
middle of the capitals beside it -- half a capital over the baseline,
which is higher than the line's middle, where it looked to sit on the
baseline with the letters -- and two steps under the text's size (10
points beside text of 13: a folder as tall as the letters read larger
than they did), in the folders' dim ink. (It stood on the baseline at
12 with a slash after it, first.) Before it the directory was `./` set as one mark, a
middle dot a little apart from a slash, and paths inside it were
unmarked; the dot was faint, and a path at the directory's top had no
folder at all. (A chevron where the mark is, `//`, a slash on a chip,
a bookmark and a bolt were tried before that and let go.) The title
bar shows the directory itself, as crumbs, without the mark.

Only drawn so (`Head::build_in`): the state has the whole path, and
each part of it is still the whole path's, so a click on `src/` lists
where it really is and the path's picker goes up past the directory
into whole paths. The mark is a cell of the head and no character of
any text: the field a double-click makes of the path holds it from the
directory on (`tagedit::field_path`), a relative name typed there is
in the directory, and what is plumbed or snarfed from a part is the
whole path to it (`tagedit::path_to`). Where apex says a path in words
outside a tag (`sidebar::shown`: a row's name, a card's place, a
notification) the directory is still `./`, and a row or a card draws
those two letters as the mark (`text_element::said`). The tag is drawn
from the state every frame, so it follows a `cd` at once.

The list under a part of the path begins with the folder it lists,
said as the tag says it, which opens that folder's window: one click
on a file's name and one on that row is the file's directory. A
directory's own window has no such row.



## What a session says of itself

*Built (protocol 102).* A tool that keeps a session for each of
something -- a worktree, a review -- had one way to find it again: its
label, derived from the thing, by every tool after the same session in
the same way, in the few characters a label may have. A session
renamed was lost to them, and the next asking made a second, empty.
The id (`$apexsession`) does not help a tool that starts from the
thing and not from the session.

A session's own settings (`apex set`, the ones under `SERVER`) are
what it says of itself, `KEY=VALUE`, as a window says things of itself
(`apex win set`). There was nothing to add to a session for that: they
were there to set, are replicated in its meta log, and are kept with
it when the daemon writes it down. What is new is that sessions are
*found* by them, by the daemon, which has every session's:

- `apex new-session -key KEY=VALUE NAME [DIR]` (`ClientMsg::
  SessionFor`): the session that says it, whatever it is called now,
  and none made. With none, the one labelled NAME if it says nothing
  under KEY -- a session from before its tool keyed anything, or made
  by hand -- which says it from now on. Else one made, saying it. Two
  that say it, or NAME saying another thing under KEY, is an error:
  nothing is guessed, and nothing made.
- `-set KEY=VALUE` on a session being made: said before its profile
  runs, which can ask (`apex set KEY`).
- `apex ls -where KEY=VALUE` (`SessionsSaying`).
- `KEY=VALUE` wherever a session is named, when one session and no
  other says it: `-session`, `apex switch`, rename, end
  (`Daemon::resolve`). No id or label has an `=`.
- `apex set KEY` reads one; `apex set KEY=VALUE` as `win set` writes.

So a label is for people. Only the session's own settings count: one
an attach script set is its client's, and goes with it. A value is
matched whole, as written; a path is its tool's to write one way.

Not done: a session's title apart from its label, as a window has a
label apart from its name -- so one could show as `D133360117` while
its label keeps to what a label may be.

## Bytes

*Built, all five steps: the store, the transfer, every reader and
writer on it and `file://` gone, a buffer of bytes, a PDF's marks in
its bytes, a large text over its chunks; and an SVG text drawn as a
picture ("Files shown as themselves").* A file's bytes go between the session's
host and an app one way, whatever the file is and however it is shown:
a PDF drawn, an image, a page's resources, a document's pictures, a
diff's sides, a Quick Look preview, a text. How a window shows them is
the drawing's concern ("Files shown as themselves" is that); how they
are kept, moved and changed is this, and is the same for all.

- **Chunks named by their hash** (`apex-blob`): bytes are cut where
  their content says (FastCDC, `chunk.rs`: 16 KB to 256 KB, 64 KB on
  average, its gear table fixed for good), so an edit moves only the
  cuts near it and two versions of a file share most of their chunks.
  Each is named by its blake3 hash.
- **A version is a manifest**: its chunks in order with their lengths,
  named by its own hash -- the version's id, which says two copies are
  the same without either being whole.
- **Stores**, of chunks and manifests by name, on disk: the host's, of
  what it has read and been sent; an app's, a cache of what it has been
  sent, kept between sessions (`~/Library/Caches/apex/blobs`). Each is
  a cache under a cap, let go of oldest first, and checks what it reads
  against its name.
- **A patch** (zstd `--patch-from`, a window over both versions, with
  long-distance matching): a version as made from one the other side
  has whole. Most of a file rewritten as it was -- a PDF saved with a
  highlight more -- comes to little more than what is new.

**On the plane it is `apex-blob:`** (`blobs.rs`), its answers records
(`wire.rs`: a length, then a version said, a chunk, or hashes):
`GET apex-blob:file:PATH` is what the file is now (its id and
manifest), and with `Watch` again at each change (from `Have`, the one
the app has); `POST apex-blob:get` the chunks named; `POST
apex-blob:missing` which of those named the host lacks; `POST
apex-blob:put` chunks sent; `GET`/`PUT apex-blob:patch?from=A&to=B` a
version as a patch; `PUT apex-blob:file:PATH` with `Blob: ID` the file
written as that version. The host answers on threads (its store is
disk and hashing); an app reaches it through `blobs::Host`, over the
plane or, a session in its own process, straight to a store by the
host's own answers -- `read`, `fetch` (the chunks it lacks, or a patch
when much is missing and it has a version to patch from) and `push`,
`write` (a patch from the version both have, else the chunks the host
lacks).

Every reader and writer is on it (`hostfiles.rs` in the app, its
store `~/Library/Caches/apex/blobs` for every session and kept between
them; `Remote::read_file`, `write_file` for tools and the CLI): a PDF
or an image read (each version its buffer holds fetched against the
last shown, so a PDF rewritten on the host comes as a patch), a PDF
changed here (a patch from the version shown), a page's `apexfile://` resources
and the reload on their change, a document's pictures, the diff
view's file, Quick Look's copy, `apex cat` and `apex put`. A watch
says a version once: the host may say the file whenever it may have
moved, and a version not the last said is the change. The daemon
answers `file://` with a 501 (protocol 89): there is no other way.

**A file followed as it changes** -- a PDF made on the host, again and
again, in a window here -- is each change in its window as soon as it
is whole, and no part of one:

- **The host reads it when it is whole** (`settle.rs`), once, on a
  thread. What writes a PDF over another empties it and writes it for
  as long as that takes, and the watcher tells of every part: read at
  each, the window shows a file that does not draw, or one of fewer
  pages, and each is a version kept and sent. A PDF and a PNG say
  where they end, so one put in place whole is read at once, and one
  half written is waited for however it pauses; anything else is whole
  once it has been still for 80 ms (or has not been for two seconds). A
  file taken away is gone after a second. One that never comes to its
  end, ten seconds after it last changed, is not taken: the window
  keeps what it has and is stale, and Get takes it as it is. Every file
  watched on the plane is waited for the same way.
- **It comes in one asking**: the app asks for the version its buffer
  now holds as a patch from the one it has (`blobs::fetch_id`), and the
  manifest and the chunks only where it has none or the host cannot
  (or it is longer than 128 MB, where patching is slower than asking).
- **One is read at a time, then the latest** (`Medias::shown`): a file
  that changes faster than the link brings it is shown as often as it
  can be. One that could not be read -- the link down -- is tried
  again, what was shown standing.
- **Nothing blinks** (`PdfView::carry`): the view of the new document
  is as far down the same page, at the same size, and shows the old
  one's pages until it has drawn its own -- those in view first; what
  was selected still is, where its pages' words are the same.

**A buffer is bytes** (protocol 90). A buffer of a file that is not
text holds a version of its bytes (`Buffer::bytes`: its id and
length), not text, and no window's text is the file's as U+FFFD. The
version is said in the log -- the buffer made with it
(`BufferOp::Create`'s `bytes`), and each one after a step of its own
(`BufferOp::Bytes`, a `Rec` with the bytes before and after) -- and
is one the host's store holds whole: the daemon's when it reads the
file (`bytes_of`), a client's once it has pushed it (`push`). So what
a text has, bytes have, by the same means:

- **Dirty** is the version against the file's (`disk_hash` is the
  version's id for bytes: `disk_form_hash`); undone back to it, clean.
- **Undo, Redo** go from version to version, of those made here. The
  file changing on disk is nothing to undo (protocol 100;
  `BufferOp::Follow`, `Buffer::follow`): a PDF built again all day is
  no thousand steps back, nor a thousand PDFs held in the store. After
  a change made here -- a mark put, which what builds the file writes
  over -- it is one step, however often the file changes: Undo is the
  PDF as it was marked. A Get is a step, as a text's is.
- **Put** is the daemon's: the version, from its store, written as the
  file, asked about first as a text's write is (`files::at`,
  `may_write`).
- **Get** and **a change on disk** are the file's version now
  (`Proposal::Reread`): the buffer's when it is clean, else
  only told (`Proposal::Disk`, `disk_changed`), and the buffer stale.
- **A dump** writes the version held; read again, the file as it is
  and, a change unput the store still has, that over it, dirty (and
  stale if the file moved since). A dump of an older apex's file shown
  as itself (`WinKind::Media`, its text its marks) is the file's bytes.
- **One way for both.** A file read is one thing to the host, a text
  and its hash or its bytes' version (`proposal::Read`), judged one way
  when it changes on disk (`Server::disk_changed`) and asked of the
  leader by one proposal (`Reread`): a text and a file's bytes differ
  in how a buffer takes them, not in what happens to them.
- **The store holds what a buffer names.** It is a cache, letting go of
  what was used longest ago, and yet the only place a change not put
  is, and the steps Undo goes back over, and what a merge is made
  from. So the daemon pins them (`Daemon::pin`, `Store::pin`): every
  version its sessions' buffers name (`Buffer::versions`), in a file
  in the store's directory, which any process trimming it reads. A
  pin is restated daily and dropped after ninety days unsaid, so one
  left by a daemon that is no more does not hold for ever.

`Media` is no kind: such a window is a `File`'s, drawn as what its
bytes are by the client (`Node::is_bytes`), which fetches the version
the buffer holds by its id (`blobs::fetch_id`) -- not the file, which
it no longer watches: a change comes in the log.

**A PDF's marks are in its bytes**, once it is put. Highlight and
Note are changes made on the PDF (below), and the document is made
with them on it (`pdf::with_made`, by `apex_pdf::marks`), to show and, at Put, to
send to the host as a patch from the version held. `%notes` is a lens
both ways on the marks the PDF shown has (`pdf::marks`): written from
it and again whenever it changes, while it is as it was written; Put
in it makes what it says the PDF's marks, a change as a mark is, and
puts the PDF.

*A change made on bytes is the buffer's, as an edit of a text is*
(protocol 94; `Buffer::made`, `BufferOp::Made`). A text's log holds
what was done to it, and the file's bytes are made of that once, at
Put. A PDF's held results: every mark was made into a whole new PDF,
sent to the host, and only then named in the log -- and a queue
in one client, with its retries, its drawing ahead, its merge and its
gap for Undo, stood in for the round trip that cost (protocol 92).
Now the two are one. The buffer holds the version of the bytes and,
beside it, the changes made on them that are not in them: `Add` a mark
(Highlight, Note), `Set` the marks (`%notes` put).

- **There at once.** A change is an entry: dirty, undone and done
  again as any edit, every client's, written in the session's dump --
  no bytes made, nothing sent, nothing to wait for or to lose.
- **Shown by whoever draws it.** A client draws the bytes held with
  the changes made on them (`pdf::with_made`: one reading and one
  writing of the PDF however many), kept until either is another.
- **Made into bytes once, at Put** (`pdf_put`, `Node::bake`): the
  client makes them, sends them as what changed from the version held,
  and the buffer takes the new version with nothing made on it. That
  is no step of its own: Undo after a Put takes back the last change
  and its baking together. Then the session's Put, as any file's.
- **The host cannot make them**, so a Put that reaches it first
  (`Putall`, `apex`) asks a client to (`ClientDo pdfput`), which does
  the above and puts. A session with no client that can says so.
- **Put over a change on disk merges** (`pdf::merge`): the marks of
  the version the buffer was made from (`clean_hash`), of what is
  shown here, and of the disk's (`disk_hash`) are merged three ways --
  the disk's, less those taken away here, with those put on here; a
  note changed on both sides is there as each has it. The buffer takes
  the disk's version, clean (as Get gives it), and over it one change,
  `Set` to the merged marks, which is baked and put: nothing either
  side marked is lost, and an Undo is the disk's version alone. (No
  refusal first: nothing is overwritten. Get is the disk's, as ever.)
  The host no longer holding the version both came from -- it is
  pinned, so this is a dump from another machine -- the merge is of
  two: what here has that the disk has not.
- **Highlight, Note and Notes are the client's**, done where they are
  clicked (the rules that name them stay, for `apex` and B2 elsewhere).

**A large text over its chunks** (protocol 91). Every file is cut
one way (`chunk::line_cut`): where FastCDC cuts, then at the end of the
line that falls in, so a text's chunks are runs of its lines and no
rune is cut in two (a line longer than a chunk is cut where a rune
starts). A cut is decided a piece at a time: what follows can move it
or not, and a text held in pieces is cut as it would be whole.

A text (`apex_core::text::Text`) is a run of leaves, each a rope, and a
leaf may stand for a chunk -- its hash, its bytes, runes and line
breaks, and why it ends where it does (`Cut`: its own bytes say so,
the text ended, or a long line). So a text's length, its lines' count
and the leaf a line is in are known with none of its runes here.

- **The daemon holds every text whole** (`set_holder`): a text of 1 MB
  or more it reads (`Text::new`, `BIG`) is made of its chunks, kept in
  its store, and sent as their names -- in the proposal that opens it,
  Get, a change on disk, the log's `Create`, the snapshot. A chunk
  named to it is read from its store as it comes; one it sends is kept
  again if the store let it go.
- **A client has a chunk when something reads it** (`Source`,
  `blobs::Chunks`): from its store (the app's, kept between sessions),
  else from the host over the link's plane, and keeps it. Drawing never
  waits (`unwaited`, round `render`, the text element's layout and
  paint): a chunk not here draws as blanks of its runes and lines and
  is fetched on a thread, and the window drawn again when it comes.
  Anything else that reads it waits for it.
- **Its version is its manifest's id** (`Text::version`, the
  `content_hash` every text's dirty and Put are by): the chunks known
  where the whole would be cut there, the rest cut as it would be. A
  text as it was read is clean, and its version known, with none of it
  here; one edited has the chunks after an edit read until the cuts
  meet the old ones again.
- **An edit** reads the chunks it is in and makes them one leaf held
  here (never splitting a `\r\n`); the rest are as they were.
- **Read again** (Get, a change on disk), a text is changed where its
  chunks differ (`Text::same_ends`, `Node::set_content`): what is the
  same at either end, by the chunks' names, is not read.

What reads the whole text still has it all: Look's marks, a document's
or a diff's drawing, an Edit program over all of it. Read again after
an edit, the text is read from the edit to the change (its chunks
there are no longer the file's). A chunk the host no longer has reads
as blanks (said on the client's stderr): the daemon keeps a text's
chunks whenever it sends it.

## Files shown as themselves

*Built: the model, images, SVG as a picture of its text with its
`%source` lens, the rest of a file shown as what it is and Open, PDF in a view of its own with its pages addressed, B2 and B3
on its text, its outline from its own table of contents, the `%text`
lens, highlights and notes in the PDF (`%notes`, Put).*

A file that is not text -- a PDF, an image, anything with a NUL in its
first 8 KB -- is not opened as text full of U+FFFD. The daemon tells it
by its first bytes (`files::is_media`) and opens a window on it at once
whose buffer holds its bytes ("Bytes": `Buffer::bytes`). The
window is a file's window in every way the model has -- named by the
file's path, found again by it, dumped, Zerox'd, closed, dirty,
undone, Put, Got -- and Del asks before a change unput is lost.

The client draws the file in the text's place (`media.rs`). The window
is there from the first: what has come of the file shows in it -- its
name, a bar, "1.2 of 4.8 MB" -- read from the session's host over its
I/O plane (from this machine's disk when the session is here) on a
thread of its own, and decoded there; a read that fails says why in the
same place, with Get to try again. What is read is the version its
buffer holds (`apex-blob:`, "Bytes"), fetched as what this app has not
of it, and shown in its place once whole, the last one shown until
then; another version in the buffer (Undo, Get, a change on the host)
is read in its turn. One file is read once however many windows show
it, and let go when none does.

- **Images** (PNG, JPEG, GIF's first frame, WebP) at their own size or
  smaller, never larger, in the middle of the window.
- **An SVG is text**, and its window the picture the text draws
  (`Node::is_picture`: a file window's own body, named `.svg`), drawn
  by resvg at twice its size (no more than 4096 a side) of the text as
  the buffer has it, again at each version. Nothing it names is read:
  no file, no address; an image in it only as `data:`; fonts the
  system's. The text is a text's -- dirty, undone (⌘Z in the picture
  too), Put, Got, followed on disk -- and is read only in the picture.
  **`Source`** in its tag (the client's rule `svgsource`; the address
  `logo.svg%source`) puts on its own text again as a lens to write in
  (`FaceBody::Own`), and the picture follows what is typed there.
  Text that draws nothing says so in the picture's place.
- **Anything else** says what it is, by how it starts ("a ZIP archive",
  "a HEIC image"), and its size, with **Open**: the file handed to the
  app the Mac opens it with -- the file itself when the session is this
  machine's, else a copy of what was read. Open does the same in any
  of these windows.

Nothing typed goes into the window: it has no text to type in. ⌘Z
and ⌘⇧Z are its Undo and Redo.

**A PDF** is drawn by apex (`pdf.rs`, the crate `apex-pdf`): no
PDFKit, no native view. `apex-pdf` reads it with hayro, draws its
pages to bitmaps on threads of its own (a quick stand-in first, the
sharp page after; decoded images kept) and paints them as gpui paints
anything, so what is drawn over a PDF (the outline, a menu) is simply
over it. Its pages run one after another, fitted to the window's
width; ⌘+ ⌘− ⌘0 with the pointer over it zoom about the pointer. The
lane down its left is a page's (`web_bars`): its bar where the view is
scrolled to, B1 B2 B3 and the wheel there acme's
(`Pdfs::scroll_by`, `scroll_to_fraction`), its outline's lists out
beside it. A PDF that cannot be read (one locked with a password, one
too broken) is said to be so where it would be shown: there is no
other reader to fall back on.

**An image** is shown at its own size or smaller, fitted to its
window. ⌘+ ⌘− with the pointer over it make it a step (a quarter)
bigger or smaller, from the scale it is at, and it scrolls about in
its window when it is larger; ⌘0 fits it again (`zoom_image`). An SVG
is drawn at twice its size, so it is sharp up to that.

- **B1 selects** in the PDF's text: a drag, a double click a word, a
  triple a line. A click on a link goes where it goes: a place in the
  document, or an address, plumbed.
- **B2 and B3** answer for the word under the pointer, or the
  selection when the pointer is in it: B2 runs it, B3 looks for it and
  plumbs it, from this window, as in any text.
- **`paper.pdf:12` is page 12**, as a line is of text (`node::page_of`:
  `:12`, `:12:5`'s line, an address that is a number). The window's
  state says the page (`Pane::scroll`, `Scroll::Line`) and the view
  goes to it: B3 on the reference, Goto, a window opened at it.
  **⌘⇧C (Addr)** gives the name and the page the view shows the top
  of; the name is the path, as a file's is (`Node::name_of`).
- **Look** (⌘F, ⌘G) is a search of its text, case aside, from
  the last found, round from the end (`found_by_client`, as a page's
  and a terminal's are); with nothing given, the selection.
  **Snarf** (⌘C) copies what is selected.
- **Its outline is its own table of contents**, read as the
  document is made and said to the session as a page's headings are
  (`PageOutline`), kept on the pane as a page's is: each entry at the
  page it goes to (`outline::At::Sheet`), as deep as it is, its id its
  title's slug (`@results`, the second `@results-1`). So the lane has
  its marks, ⌘K lists it and goes there, ⌘↑ ⌘↓ go from entry to entry,
  `paper.pdf:@results` is that entry's page, and ⌘⇧C on a row of it
  gives that. A PDF with no table of contents has no outline: its pages
  are addressed by number. The text written on the window is no place
  its outline is: an Edit program's `@` finds no sections there.
- **`%text` is a lens on it**: its text as `apex-pdf` reads it, page after
  page with a form feed between, in a scratch buffer named as the PDF
  is (so what is relative in it is beside the PDF, and nothing in it is
  put over the PDF). Every PDF's window has the lens in its tag, as a
  file Preview converts has `preview`: the client brings the rule
  (`Text`, `RuleAction::Client` `pdftext`), and answers it from the
  bytes it shows. Here the text is text: Edit, finer addresses
  (`paper.pdf%text:/Theorem 3/`), ⌘⇧C and the rest are a text's.
- **Its marks are its own**: highlights and notes, annotations in the
  file, written after what it holds and changing none of it
  (`apex_pdf::marks`), each with its appearance so that any viewer
  draws it as apex does. An encrypted PDF is not written to. New ones are a pale yellow
  (seen by its lightness).
  - **`Highlight`** in its tag marks what is selected in it; **`Note`**
    does, and puts on `%notes` with the caret on a new indented line
    under the mark (on nothing selected, a note on the page shown).
    Both are the client's rules (`pdfhighlight`, `pdfnote`), as `Text`
    is, and each is a change to the PDF ("Bytes"): dirty until Put,
    undone with Undo.
  - **`%notes`** writes them out, a line each: the page, then the words
    marked (`12 every bounded sequence`), and under it, each line
    indented by a tab, what is noted of them; a page alone is a note on
    the page (`pdf::parse`, `write`). Any other line is no mark. A
    scratch lens, written from the PDF as it is and again as it
    changes, until it is typed in; **Put** in it makes the PDF's marks
    what it says -- each where its words are first found on its page,
    whatever breaks the page's text has between them (`pdf::locate`),
    a note with no words found a note at the page's top left -- and
    puts the PDF.
  - **Put** in the PDF's own window is any file's: the version held.

## Lenses

*As built (protocol 62; as faces, protocol 80), but for what is marked
otherwise.* A lens is another way to see a window: a file's preview,
an agent's conversation where its terminal is, the file `$EDITOR`
edits where the terminal that ran it is. It is no window of its own.
In the model it is a **face** of the window it is on: a second body
the window has, with a name (`conversation`, `preview`), shown in the
window's place for as long as it is there ("Names", "Faces, in the
model"). It replaced the window stacks (`Layout::covers`,
`cover_window`, `swap_window`, `raise_window`, the `Swap` builtin,
`ClientMsg::EditOver`, `OpenWindow{cover}`), and then the lens that
was a second window stacked on its base (`state::Lens`,
`Layout::lenses`). A stack could be reordered; a face can only be put
on and taken away, and everything a face does beyond that is its
tool's. It is named after its window: `%12%conversation`,
`notes.md%preview`.

- **A window has its lenses, on it or not** (protocol 87). A rule
  whose verb puts a lens on says which (`PlumbRule::lens`,
  `Rule::lens`, the bridge's `lens`): Preview's `View` on the files
  it converts is the lens `preview`, the agent tool's `View` on an
  agent's terminal `conversation`. Every window such a rule applies
  to has that lens (`Node::window_lenses`), and its tag shows it
  from the first: quiet while it is off, lit while it is on. A press
  runs the rule's verb in the window to put it on, and takes the
  face away (`Unface`) to put it off -- the machinery under it is
  as it was, "put on and taken away", and what the lens was (its
  scroll, a draft) is still its tool's to keep and give back; to the
  user it is one window with a state, hidden and shown. More than
  one tool may give a window a lens, each with its own verb. A face
  put on with no rule to say so (`apex editor`'s) is shown the same
  while it is on, and can only be put off. A lens's icon is the
  session's set `lens-NAME` where a tool gives one
  (`meta::lens_icon`: its outline for off, its filled drawing for
  on), else apex's own for `preview` (an eye) and `conversation` (a
  speech bubble), else its name is written. The
  `%` of `notes.md%preview` is how a reference writes a lens, and is
  no longer in a tag.
- **Put on and taken away, nothing else.** `Proposal::Face { window,
  body, name }` puts a face on `window`, on `body` (a buffer, or a
  page), and it shows. Taking it away (`Del` in it, its tag's ×,
  `Proposal::Unface`) shows what was under it. There is no swap, raise
  or reorder.
- **A stack, grown and shrunk at its top.** A face put on a window
  that has one goes over it. `$EDITOR` from an agent's terminal whose
  conversation is showing goes over the conversation, and the
  conversation shows again when the file's face goes. A face taken
  from the middle takes those over it with it.
- **It goes with its window.** Closing the window (⌘W; `Del` in the
  window itself) closes it whole: the terminal exiting takes its
  conversation with it.
- **It goes with its owner.** A face is its maker's attachment's, and
  goes when that detaches, as a status does: a tool that dies leaves
  no face on the window it was showing. (One holding the only view of
  text not yet put stays, the session's, to Put or Del.)
- **The place is the window's.** Stash, move, grow, fold act on the
  window, whatever shows. Keys and clicks are the showing face's. A
  jump to the window or to any face of it (B3, Goto, a notification)
  shows the window as it is, whatever face is on top. *Not built:*
  telling the face's owner (`Revealed { face, at }`), so Preview
  could scroll its page to the line, or take itself away if it would
  rather the text were seen.
- **The status is the window's.** The handle shows the most pressing
  of what the window's bodies say: an agent done under its
  conversation is done. So does every other place that says how a
  window's work stands (`activity::look` in the client: its row, its
  session's disc, a sketch -- Manifold's one rule, "motion is at
  work, a filled dot wants you -- its colour why -- and nothing once
  seen"). A notification is the window's.
- **The tag is the window's, its words the face's.** One tag; while a
  face shows it has that face's label, the words apex and the tools
  give that body, and the words written for it (a conversation's
  `Look Changes Stop`), and the window's own again when the face
  goes.
- **Not written down.** A dump leaves faces out: a page's is its
  tool's to put back, and an editor's is gone with its process.

The tool keeps what a face was: it can only be taken away, so what is
in it -- a page's scroll, a draft -- is the tool's to keep and give
back the next time. Preview puts the file at the page's top line as
its face goes (by the page's `data-line`, from `PageScroll`), and the
page at the file's when it is put on; the agent tool keeps an unsent
draft, and where the conversation was scrolled to, and puts them
back.

### `$EDITOR` is a lens

`apex editor FILE`, run in a window (`$winid`), puts a face called
`editor` on that window whose body is FILE's buffer -- a view of its
own on the file's text, as `EditOver` made -- and waits for the face
to go. Del takes it away (a dirty buffer warns first, as Del does),
the terminal shows again, and editor exits. Interrupted, it detaches,
and its face goes with it. There is no peeking at the terminal
meanwhile but by ⌃⌥ held: Swap is gone.

### ⌘↩ is a word

A key runs a word, as if B2'd in the window under the pointer, and the
rules say whose it is. ⌘↩ runs `View`. apex gives `View` no meaning of
its own; tools offer it:

- Preview, on a file it converts: `View` puts the rendered page on it,
  a face; `View` in the face takes it away.
- The agent tool, on an agent's terminal (`sync_targets` already offers
  it verbs there): `View` puts the conversation on it -- the prompts,
  tool calls folded to a line, the replies rendered, kept as the agent
  goes -- with an input strip; `View` in it takes it away.

At first the binding is the client's; later the keys a session binds
can be settings (`apex set key.cmd-enter View`).

*As built:* every key that can be is a word now, and the words are one
table.

`apex_core::words::WORDS` declares each of apex's words once: its
name, what it does in a line, the other names people look for it by,
what it destroys if it destroys something, who performs it (the
leader, the server, the client, or a tool that claims it), where it
applies, the icon it draws as in a tag, and each of its meanings where
it has more than one (`Send` has three: in an input strip, in a window
of text, in a terminal). What lists the words reads the table --
`plumb::BUILTINS`, the palette's rows and what they say, the B4 menu of
a window no tool offers a verb in, a tag's icons -- and what performs
them matches over the performer's own list (`LeaderWord`,
`ServerWord`, `ClientWord`), which the compiler holds each match to
and a test holds to the table. A tool's verb is not in the table: it
joins through its rule, and says what the rule says of it.

The client's `keys::KEYS` is each key and what it does: a word (⌘S is
`Put`, ⌘W `Del`, ⌘C `Snarf`, ⌘F `Look`, ⌘M `Stash`), run in the
subject's window as B2 on it there would be, or one of the app's
doings that is no word (a picker, the sidebar, the text's size). The
bindings, the keys beside the menu bar's items and Help ▸ Keys come
from it. The list is the shape a settings file would have; nothing
reads one yet, and the keys are not the session's.

A word that destroys (`Get`, `Del`, `Delete`, `Delcol`, `Kill`,
`Exit`, `End`) says so where it is offered, and no list runs it by
default: the palette lists it after what destroys nothing unless it
was asked for by its whole name, and the B4 menu never opens with it
under the pointer. Nothing asks "are you sure" but Session ▸ End
Session…, a menu's item.

### The input strip

A body can have an **input strip** (the window's own, or a face's):
a second text buffer, its owner's, drawn under the body, a few lines tall and growing as it is
typed into. It is apex text -- B2, snarf, Edit, undo all work in it --
and it is replicated as any buffer is, so a draft is in every UI and
survives switching. Submitting is a word (`Send`), run in the strip's
context, so a key can mean it there (⌘↩ in the strip is `Send`, not
`View`) while ↩ stays a newline. The owner hears it, reads the strip
and clears it. The agent lens uses one for prompts, and `Stop` in its
tag interrupts the agent; a REPL, a search, a notebook's prompt could
use one too.

The agent tool needs to type into a terminal for this, prompts and
Stop: a `Tool::term_send`, not `apex term send` run as a process.

### Outlines

A tool can give a window an **outline**:
`Proposal::Outline { window, items }`, each item a level, a title and
an anchor -- in text an offset `apply` moves with edits, as it moves
views; in a page an element or a `data-line`; in a terminal a prompt
mark. It is the tool's and goes with it. The client draws it as it
draws a page's headings now (`lane.rs`, `outline.rs`: marks and runs
down the scrollbar, the list the pointer brings out), from the page
or from a tool.

The lsp tool gives each file window it serves its symbols
(`textDocument/documentSymbol`), kept up as the file changes. As built
an outline is a text's (`Buffer::outline`), its anchors offsets; a
page's outline is its headings still, and the agent tool gives its
conversation its turns by making each a heading, not by an outline of
its own. A text's stops show where its scrollbar does (a text that
fits its window has none).

### The outline lens

Built after the rest, as a tool and nothing else, to see that the API
is enough for one: `apex tool outline`, behind **Outline** in every
window's tools menu (shift-B1), the session's rule starting it.

- **One outline per window, read by anyone**
  (`apex_server::outline::of`): a text's as its tool gave it, a
  terminal's commands, a buffer page's parsed from its HTML as the
  client's `TOC_SCRIPT` finds it (marked elements, else h1 to h4). A
  page's maker overrides its headings by marking elements, as the agent
  does its turns; there is no outline a tool gives a page. The client's
  scrollbar reads the same thing for texts and terminals (a page's has
  its pixel positions from the page itself).
- **Each entry where it is in its own terms** (`At`): a place in the
  text, a terminal's history line, the page's nth entry.
  `Tool::reveal(w, at)` shows the window there on every client: a
  text's origin and dot, a terminal's scroll, a page's
  `Scroll::Outline(i)` (`Window::scrolls` counts page scrolls, so
  going to the same entry twice scrolls twice).
- **The lens is text** (`Tool::lens_text`, a face called `outline` on
  a scratch buffer `PATH+Outline`): an entry a line, indented by depth,
  a command's when and how long after it, `✗` before a failure. B1 or
  B3 on a line goes there and the face goes; its input strip filters
  (the title's letters in order), ↩ or ⌘↩ there going to the entry
  selected; Outline or ⌘↩ in the face takes it away. Kept as the
  outline changes. Its lines stand for the entries of the body under
  it, in the same window.
- Not yet: which entry a page is showing (its scroll is the client's,
  so the lens starts on its first); outlines composed from several
  windows (a workspace's), which the same calls would make.

### Order

As built, one commit each (the input strip and the agent's lens two):

1. `Lens` and its removal, replacing the stacks: the layout's model,
   going with the base and the owner, the place's status; `apex
   editor` moved onto it; covers, Swap and `EditOver` taken out.
2. ⌘↩ running `View`; Preview's lens, scroll carried both ways.
3. The input strip and `Send`; `Tool::term_send`; the agent lens.
4. Outlines from tools; the lsp tool's symbols.
5. The outline lens: one outline per window, `reveal`, `lens_text`,
   `apex tool outline`.
6. Lenses as faces of one window, not windows on windows ("Names",
   "Faces, in the model").

## Names

*Built (protocol 82: names 77, sections 78, one outline 79, faces 80,
marks 81, how an outline is shown 82).* A thing in
apex can be **named**, so that it can be pointed at: above all so that
an agent can be told "fix this" -- some text selected in a window, a
shell command that failed -- and be given the name of what "this" is.

The answer is no new kind of object. There is an editing language
already, and it addresses into buffers. A window gets a name that is
not its path, the language gets outlines as a third unit beside lines
and characters, and then the way there has always been of writing down
a place, `some_path/foo.c:123`, points anywhere. A reference can be
made by a tool that is not apex, and it is B3-able as `foo.c:123` is.

### A reference

A reference is `NAME[:ADDRESS]`.

| written | names |
|---|---|
| `%12` | window 12, its own body |
| `%12:@34` | section 34 of window 12: a terminal's command, say |
| `%12%conversation` | the conversation face of window 12 |
| `%12%conversation:@3` | its third turn |
| `notes.md%preview:@intro` | the section `intro` of the preview of `notes.md` |
| `src/lane.rs:120,148` | lines 120 to 148 of a file, as ever |
| `src/lane.rs:'m3` | the mark `m3` of that file: a range that follows the text |
| `%12%conversation%outline` | the outline of that conversation |
| `apex://SESSION/%12%conversation:@3` | the same turn, from another session or host |

- **`%N` is a window.** N is the window's id (`WindowId`; `apex win
  list` prints it). It does not change while the window lives and is
  never another's. It is not a path and is not written as one.
- **A path is a window too**, when a window has it: a window that has
  a path is named by the path or by its `%N`, and they are the same
  window. A path resolves to the window showing it, as B3 on a path
  does; a file not yet open is opened.
- **`%word` after either is a face**: `%12%conversation`,
  `notes.md%preview`. Faces chain (`%12%conversation%outline`). The
  sigil is the same for both because both name a semantic thing, not a
  place in a file tree: `%` and digits is a window, `%` and a word
  (`[a-z][a-z0-9-]*`) a face. A name with no face is the window's own
  body.
- **A face is a lens**: another way to see the same window, not
  another kind of window, and in the model a second body of the one
  window ("Faces, in the model"). `X%face` is the topmost face of
  that name on X. A face's name is said by the tool that puts it on
  (`state::Face::name`): the agent's conversation is `conversation`,
  a preview `preview`, the outline lens `outline`, the file `apex
  editor` edits `editor`; one whose maker says nothing is `lens`.
- **Across sessions and hosts** the URL there already is goes in
  front: `apex://SESSION/` and then the same name and address. A path
  there is the host's, from its root (`apex://SESSION/src/a.rs` is
  `/src/a.rs`). The older `apex://SESSION/#N[:LINE]` is still read,
  and no longer written.

**Reading one.** NAME is split from ADDRESS at the first colon that an
address can follow (acme's rule for `path:addr`: the next rune is one
an address starts with, or the colon ends the text). In NAME the
trailing `%word` parts are faces, and what is left is `%digits` or a
path. A file whose own name ends in `%word` is not lost: the path as
written is tried first, and only when no window and no file is called
that are the faces taken off it.

**In a shell.** `%12`, `%12%conversation:@3` and `a.md%preview:@3` are
single words in rc, zsh, bash and fish, unquoted. (`^` was the other
candidate; it is rc's concatenation.) In rc `#` begins a comment even
inside a word, so `x:#3,#9` is quoted there, and a reference apex
makes prefers a form without `#` where there is one. A mark's `'` is
a quote in all four, and a reference with one is quoted ("Marks",
its table).

### A terminal is a buffer that refuses writes

A terminal's text -- its scrollback and then its screen -- is read as
a buffer's is. Every Edit address works in it, and every command that
only reads (`p`, `=`, the loops and guards round them), and `k`, which
marks it and changes nothing of it ("Marks"); anything that would
change it is refused with one error, and nothing is changed. The
scrollback is the daemon's, which leads terminals, so an address in a
terminal is evaluated there, as a terminal's Look is.

The text is one line a line of the terminal, a line that wrapped
joined as the terminal's own copy joins it, blanks at a line's end and
blank lines after the last dropped, each line ended by a newline. Its
lines are numbered from the top of the scrollback that is kept, so a
line's number drifts as the scrollback is trimmed: which is why the
sections below have ids that do not.

### Sections

The Edit language's third unit, beside lines and `#` characters, is
the **section**, written `@`.

| address | means |
|---|---|
| `@ID` | the section with that id |
| `@/re/` | the next section whose title matches; `@?re?` the one before |
| `@` | the innermost section the current position is in |
| `+@n`, `-@n` | n sections on, or back |
| `120@` | the section line 120 is in |
| `$@` | the section the end is in: a terminal's last command |
| `@3,@5` | from section 3 through section 5 |
| `@/Design/@/Icons/` | the section Icons after the section Design |

They compose as addresses do. `@` alone is to sections what `.` with a
line is to lines: given a position, the section that holds it.

- **An id** is letters, digits and `_`, and after its first rune `.`
  and `-` too (a slug has hyphens, and may be in any script; a
  symbol's name may begin with `_`, and its container's comes before
  it with a `.`). Digits are an id like any other: `@3` is the section
  called 3, not the third. An id runs as far as its runes do, so what follows one is set
  off by a blank: `@34 p`, `@intro -@`.
- **`@/re/` matches titles**, not the text. It looks forwards among
  the sections that start after the address so far starts -- at or
  after it, when that is a caret -- and round to the first; `@?re?`
  backwards among those that start before it. So a search begun from
  a section looks inside it first, and `@/Design/@/Icons/` is the
  Icons under Design.
- **`+@n`** is the nth section starting after the address so far
  does, **`-@n`** the nth before the section it is in: in the
  outline's order, at any level. After a sign, `@` and a number is a
  count; anywhere else it is an id.
- A position in no section is an error, `no section here`; an id no
  section has, `no section @34`.

- **A section's extent** is what its provider says it is, where it
  says (a symbol's range: a function is its body, and stops short of
  the next); where it says nothing, from its heading to the next entry
  at the same level or a shallower one, so its subsections are in it.
  A command's is its prompt's line through the end of its output.
- **An entry has an id its provider keeps stable**, because a
  reference that is made should be exact and should last: a command's
  number since its terminal began (not its place in what scrollback is
  left), a turn's number, a heading's slug (GitHub's rule, a repeat
  numbered), a symbol's qualified name. An entry whose provider gives
  none has its ordinal. `@ID` is what apex writes; `@/title/` is for
  typing.

#### One outline

Sections are the window's outline, and there is **one** of those: one
form, one way to define it, one reader.

- **One form.** An outline is a list of entries (`OutlineItem`): each
  a level, a title, a place, an id, an end where its provider knows
  it, and for a command when it ran and how it went. Its places are in
  its body's own unit: runes in a text, where they move with the
  edits; history rows in a terminal; in a page, which has no text in
  the session, the entry's place among the page's.
- **One way to define it: a provider says it.** Apex reads no outline
  out of a text for itself. A markdown file is not outlined by being
  markdown, nor a document by being drawn as one: a window nobody has
  outlined has no stops in its lane, no sections, and nothing for the
  Outline lens.
- **One reader.** `Node::outline(w)` is the outline of window `w`,
  whatever its body and whoever said it; everything that shows an
  outline, searches one, or addresses by one asks it and does not
  know the sources.

| what | who says its outline | an entry's id | its extent |
|---|---|---|---|
| a markdown file, while previewed | Preview (`Proposal::Outline`), before the lens it makes is there | the heading's own name (`{#name}`), else its slug, a repeat `-1`, `-2` | reckoned: to the next heading at its level or a shallower one |
| an agent's conversation | the agent tool | the turn's number in the session | reckoned: to the next turn |
| win's transcript | win | the command's number | reckoned: to the next command |
| a file a language server serves | lsp, from `textDocument/documentSymbol`, again once edits settle | the symbol's qualified name: its containers' and its own, joined with `.` | the symbol's range, in whole lines |
| a terminal | the daemon, which hosts it: the commands its shell marks | the command's number since the terminal began | reckoned: to the next command's prompt |
| a page | the client showing it, from what the page says of itself (`Proposal::PageOutline`) | the heading's own `id`, else its title's slug | none: a page has no text here |
| a tool's window, through the SDK or the bridge | that tool (`set_outline`) | what it gives, else the entry's ordinal | what it gives (`end`), else reckoned |

- *A text's* outline is kept on its buffer (`Buffer::outline`), so
  every window on that text has it: the file's own window while its
  preview is up (`notes.md:@intro`). One tool's at a time: Preview
  leaves another tool's outline of the text be while that tool is
  here.
- *A terminal's* is not said twice. The daemon keeps the shell's
  marks (`Term::marks`, replicated as they were), and a mark becomes
  an entry in one place, `apex_core::outline::of_marks`, which
  `Node::outline` and the terminal's host both use. The marks stay
  what is replicated because they are the shell's own record -- a
  prompt with nothing yet run at it is a mark and no entry -- and
  nothing else reads them.
- *A page's* is the page's own to say (its headings, or the elements
  it marks `data-apex-outline`), and only a client showing it can
  hear it. That client says it to the session as a tool says a
  text's, kept on the window (`Window::outline`), and says it again
  only when it is another outline: where a heading is down the page
  changes with every layout and is not part of it. A page no client
  shows has no outline.
- *A symbol's id* is cleaned to what an id holds
  (`apex_tool_lsp::id_part`): letters, digits, `_`, `-` and `.` are
  kept, every run of anything else between them is one `_`, and none
  is left at the ends. `impl Trait for Foo` is `impl_Trait_for_Foo`
  and its method `impl_Trait_for_Foo.method`; Go's `(*T).Close` is
  `T.Close`. So `src/lane.rs:@paint_lane` is that function,
  `src/lane.rs:120@` the function line 120 is in, and `Edit =@` with
  a caret in it mints `src/lane.rs:@paint_lane`.
- *How its list is shown is the provider's to say.* The list of an
  outline (the scrollbar's, pinned or scrubbed) has one row an entry,
  one line a row, and titles that do not always fit. What to do about
  that depends on what the entries are -- a path says most by its end,
  a prompt by its start -- and apex does not guess what they are. It
  has the means, and whoever says the outline chooses among them, with
  the outline (`buffer::Show`, `buffer::Crop`; nothing said is today's
  list):

  | said | of | what the list does |
  |---|---|---|
  | `crop`: `end` (the default), `start`, `middle` | an entry | where its title is cut, an ellipsis there, when it is too long for its row: the row's room is measured as it is drawn, and as much kept as fits |
  | `lead`: some text | the outline | a title that begins with it is listed without it, and it is shown once, quiet, over the rows (cut at its own start if it is too long). The title is still the whole of it to the field's search, `@/re/` and `=@` |
  | `wide` | the outline | the pinned list opens as wide as its longest row needs, between its usual width and six tenths of the window (and the room beside the lane). Reckoned once as it opens and held: what is typed takes rows away and leaves the width alone. The scrub list keeps its one width |

  A tool says them through the SDK (`set_outline_shown`,
  `OutlineItem::crop`), the bridge (`"show": {lead, wide}`, an item's
  `"crop"`) and Go (`SetOutlineShown`, `OutlineItem.Crop`). A page
  says them in its markup, as it says the rest of its outline:
  `data-apex-crop="start"` on an entry's element, and
  `data-apex-outline-lead="…"` and `data-apex-outline-wide` on its
  root element or its body. The diff page is the one that does so far:
  its files are cut at their starts, the directory they share
  (`apex_diff::shared_dir`) is the lead, and its list is wide. (It was
  apex that knew a diff's file was a path, by its markup, and cut it
  at a rune count; that is gone.) A row stays one line whatever it
  holds: the list does not change shape under the pointer.
- *A page's sections are gone to, not read.* `%N:@id` on a page
  scrolls it to that heading (`Scroll::Outline`), from B3, `apex
  plumb` and `apex show`. Its text is not in the session, so `apex
  text read '%N:@id'` says so, and no other address means anything in
  a page.

### Making one

`Edit =@` prints the address of the selection in these words: the
section where there is one, and what `=` prints otherwise.

- a caret in a section, or a selection that is exactly a section:
  `NAME:@ID`;
- a selection that is exactly a mark somebody named or apex made
  (`k NAME`, `Addr`): `NAME:'ID` ("Marks");
- any other selection: its range, exactly, under the new NAME -- as
  `=` prints it, in lines, where it is whole lines (`3,5`), and in
  runes where it is part of one (`#38,#43`: the one form that is
  exact, and the one rc wants quoted);
- a caret in no section, and a buffer with no outline: as `=`, its
  line.

`=@` prints and does nothing else: it sets no mark, and a state is the
same after it as before.

NAME is the window's path when it is a saved file's, and `%N`
otherwise, with its face where it is one. In a terminal with nothing
selected the position is its end, so what is named is its last
command.

⌘⇧C (copy, with a shift) puts what `Edit =@` prints on the
clipboard and in the snarf buffer, for the window the keys act on; the
word `Addr` is this. Before it prints, it marks: a selection that is
no section, and that no mark covers exactly, is given one (`k`, under
a name apex makes: `m1`, `m2`), so that what is copied is
`NAME:'m3` and not a range of lines that the next edit above it makes
wrong. So the key is `k` and then `=@`. In the whole outline, pinned,
⌘⇧C is the chosen row's: `NAME:@ID`. Pasted anywhere -- an agent's
input strip, a shell -- the reference can be read (`apex text read
REF`), gone to (B3) and edited through.

| what is selected | ⌘⇧C copies | a mark is set |
|---|---|---|
| nothing, the caret in a section | `NAME:@ID` | no |
| exactly a section | `NAME:@ID` | no |
| anything else: a word, three lines of a function, lines across two sections | `NAME:'mN`, the next of the text's numbers | yes |
| the same again, or a range `k NAME` marked | `NAME:'mN` (`NAME:'NAME`), the mark there is | no |
| nothing, the caret in no section (or a text with no outline) | `NAME:LINE` | no: a line is what was meant |
| a page | `NAME` | no: a page has no text here |
| a terminal: a click in a command, or nothing selected | `%N:@ID`, that command or the last | no |
| a terminal: a sweep that is no command | `%N:'mN` | yes, by its host |
| a row of the whole outline | `NAME:@ID` | no |

Where the mark cannot be set -- the text is another's to lead, or it
has its 256 marks and every one was named by somebody -- what is
copied is the range, as before there were marks.

### Marks

A reference that is made should be exact and should last. A section's
id does; a range of lines does not: `path:3,5` is exact when it is
made and wrong as soon as a line goes in above it. Sam has the answer
in small -- `k` sets the file's one mark to the range, and the address
`'` is that mark -- and apex gives the mark a **name**.

A mark is a named range of a text that **moves with the text**.

| written | means |
|---|---|
| `'keep` | the range of the mark `keep` |
| `'` | sam's: the mark that has no name, the one `k` alone sets |
| `'a,'b` | from the mark `a` through the mark `b` |
| `'a+1`, `'a/re/` | the line after it; the next match after it |
| `'a@` | the section it is in |
| `k NAME` | set the mark NAME to the range (dot, with no address): `3,5 k keep` |
| `k` | set the mark with no name |
| `k -NAME` | take the mark NAME away; `k -` the one with no name |
| `='` | print every mark of the text, in the text's order |

- **A name** is an id as a section's is (`apex_edit::is_id`): letters,
  digits and `_`, and after the first rune `.` and `-` too. It runs as
  far as its runes do, so a command after one, and a step back, is set
  off by a blank: `'keep p`, `'keep -1`, and `' p` for sam's mark,
  where sam writes `'p`. A mark nobody set is said: `no mark 'x`.
- **`k` writes the state and not the text.** It prints nothing, makes
  nothing dirty, is nothing to undo, and leaves dot alone (sam's does
  too). So it is allowed where a write is not: in a document a tool
  keeps (a conversation, a preview drawn as a document), and in a
  terminal, which refuses every command that would change it
  (`TERM_READS` has `k`). Sam has no way to take a mark away; `k -NAME`
  is ours, the smallest that fits: a name cannot begin with `-`.
- **Every address in a program is in the text as it was**, a mark's
  too: `3,4 k a` and then `1d` in one program marks lines 3 and 4 of
  the text the program ran over, and the deletion then moves the mark
  as it moves any. A program reads the marks it has just set.
- **`='`** prints a line a mark: its reference, a tab, and the first
  line of what it covers (cut at 72 runes). The language had no way to
  list marks, sam having one; this is `=` with one more argument, as
  `=#` and `=@` are.

**How a mark moves.** As an outline's entry does, by the same code
(`Buffer::adjust_views`), so that it stays what was marked:

| the edit | the mark |
|---|---|
| text put in before it | moves along, the same runes |
| text put in after it | is where it was |
| text put in inside it | has that text in it |
| text put in at its start | is after that text: what was put in is before it, outside |
| text put in at its end | ends where it did: what was put in is after it, outside |
| text put in at a mark that is a caret | stays before that text |
| part of it deleted | is what is left |
| all of it deleted, or more | is a caret where it was: it is not removed |
| that deletion undone | is still the caret: what a mark covered is not remembered |

A selection is not held to this: acme's selection takes text typed at
its start into itself. A mark does not, because a mark is a name for
some text and the text put in beside it was not named. (It is one
condition in `adjust_views` to have it the other way.)

**Whose it is.** A mark is a body's, as a dot is, and is kept on the
buffer (`Buffer::marks`: a name, the range, who set it and when), so
two bodies on one text -- a file and its preview drawn as a document
-- have the same marks, as they have the same sections:
`notes.md:'m3` and `notes.md%preview:'m3` are one range.
`BufferOp::SetMark` and `ClearMark` are the ops; `Node::set_mark`,
`clear_mark`, `marks`. The evaluator is handed them beside the
sections, in the one `apex_edit::Outline` every site already hands in
(`Node::sections` fills them), and what a program's `k`s did comes
back in its `Outcome` (`marks`) for the leader to do before the
program's changes (`Node::marking`).

- *A terminal* has no runes in the state, only rows, so its marks are
  its host's (`TermHost::named`): each the two places it runs between,
  `(column, history line)` as a selection in a terminal is said, taken
  to the text and back by the mapping the sections use
  (`body_places`, `places_of`). Rows are numbered from the oldest
  kept, and the scrollback is pruned from that end once it is full,
  by whole pages and with nothing to say by how much. So a mark also
  keeps the lines it was on as they read, and is those rows for as
  long as they still read so. Once they do not -- pruned, or moved up
  by the pruning of rows above them, or drawn over by a program on
  the screen -- the mark is lost and the address says `no mark 'm3`.
  A mark that might be somewhere else now would be worse than none.
  With the default scrollback that is some 10000 lines printed after
  it. `Clear` renumbers the rows, and the marks are lost with it. A
  terminal restored is a new one, with no marks.
- *A page* has no text here and no marks: `no text to mark`.

**The names apex makes.** `m` and a number, counted per buffer from 1
(`Buffer::minted`; a terminal's by its host) and never given twice
while the buffer lives, whatever marks have gone. A mark with exactly
the selection's range, with a name, is used again and none made, a
name somebody gave before one of apex's, so pressing ⌘⇧C twice is one
mark and one reference. A name of that form somebody sets (`k m7`) is
one of apex's from then on, and takes its number.

**Lifetime.** A mark goes with its buffer, and is kept with the
session: a dump writes a buffer's marks and its count (`DumpBuffer::
marks`, `minted`; neither for a buffer with none, so a session with no
marks is written as it was), and a dump from before there were marks
reads with none. A file read again from disk when the session is made
again holds its marks to the text there is. A buffer keeps at most 256
(`MAX_MARKS`): one more drops the oldest of those apex named, since a
reference copied and never used is clutter and nobody's to clear. A
mark somebody named is never dropped for room; with 256 of those the
next is refused (`too many marks (256): take one away first`).

**Not seen.** A mark is not in the tag, does not make its buffer
dirty, and is drawn nowhere: the lane has stops, Look's ticks and the
failed rows' diamonds already, and nobody has asked to see a mark.
`Edit ='` lists them.

**In a shell.** `'` is a quote in every shell, so a reference with a
mark in it is quoted when it is typed. What each makes of
`apex text read x:'m3`, tried in each:

| written | rc | zsh | bash | fish |
|---|---|---|---|---|
| `x:'m3` | error: the line ends inside a quote | error: unmatched `'` | error: unexpected EOF | error: quotes are not balanced |
| `x:'m3 y:'m4` (two on a line) | one word, `x:m3 y:m4`, and no error | the same | the same | the same |
| `"x:'m3"` | error (`"` is no quote in rc) | `x:'m3` | `x:'m3` | `x:'m3` |
| `x:\'m3` | error (`\` is no escape in rc) | `x:'m3` | `x:'m3` | `x:'m3` |
| `'x:''m3'` | `x:'m3` | `x:m3`, the quote lost | `x:m3` | `x:m3` |

So: **double quotes** in zsh, bash and fish, `apex text read
"notes.md:'m3"`; in rc the quote doubled inside single quotes,
`apex text read 'notes.md:''m3'`. No one spelling is right in all
four, and the bare word is an error in each (or, two to a line,
silently two other words). Pasted into an agent's strip or B3'd in a
window no shell reads it, which is where a reference made by ⌘⇧C
mostly goes.

*Proposed, not adopted:* a second spelling of the same address with a
sigil no shell reads, for what apex writes. `~` is free in the Edit
language and is one word everywhere after a name's colon:

| written | rc | zsh | bash | fish |
|---|---|---|---|---|
| `x:~m3`, `x:~m3,~m4`, `a.md%preview:~m3` | as written | as written | as written | as written |
| `x:!m3` | as written | as written; typed at a prompt, `event not found` | the same | as written |
| `x:=m3`, `x:%m3` | as written | as written | as written | as written |
| `x:^m3` | `x:m3` (rc's concatenation) | as written | as written | as written |

`=` is a command in the language and `%` a face in a name; `!` is
history at a prompt. With `~`, `'NAME` would stay what is typed in an
Edit program, sam's, and `~NAME` be read as the same thing and be
what `=@` writes. The default remains `'`.

### One parser, one resolver

`apex_core::names` is the only reader of a name. `parse` is pure: text
to an optional session, a base (`Window(id)` or `Path`), the faces,
and the address's text. `Node::resolve_name` finds the window meant --
the body's or the face's -- or says which part was not found (`no
window %12`, `%12 has no conversation face`). Everything that takes a
window by name goes through them: the CLI's WIN arguments, B3, `Goto`
(`Node::window_named`), an `apex://` address. `Node::name_of` writes a
window's name the other way.

A place to go carries its address as text (`Pos::Addr`), evaluated
where it lands against the body there and its dot (`names::range`: an
address and nothing else -- a program that would do anything is
refused). So B3 on `NAME:ADDRESS` honours every Edit address, where
before `name:12` and `name:#12` were all it read.

### Faces, in the model

*Built (protocol 80); "As built", 6, says what came of the plan.* A lens was
a second window: an id of its own, a tag, a body, a strip, and a
record in the layout (`Lens { lens, base, by, face }`) that put it in
its base's slot and the base nowhere. Everything that asks "which
window" then had to ask twice -- the one in the tiling or the one
under it -- and a row of special cases grew to hide the second window
again. It becomes what its name says: **one window, with faces**.

**The model.** A window has, once: its id, its place in the tiling,
its font, tab stop and indent, its execs, its notification, and what
it is called. It has one or more **bodies**: its own, and any that
tools have put on it, each a **face** (`state::Face`). What a body
needs is the same for both and is one record, `state::Pane`:

| in a `Pane` | |
|---|---|
| `body` | a text, a page or a terminal (`Body`) |
| `doc` | drawn as a document |
| `tag` | the tag's words while this body shows: the user's and its tool's (`Look Changes Stop`) |
| `path`, `label` | where it is, and what it is called beside that |
| `input` | its input strip, when it has one |
| `outline` | a page's outline (a text's is its buffer's) |
| `scroll`, `scrolls`, `reload`, `via`, `base` | a page's |
| `status` | what its tool, or the program in it, says of its work |
| `owner`, `live`, `draft` | whose it is, and whether a file's rules apply |

A `Window` is a `Pane` (its own body's) and `faces: Vec<Face>`; a
`Face` is a `Pane`, an id (`FaceId`: its number among its window's
faces, from 1 as each is put on, never another's), its name
(`conversation`, `preview`, `outline`, `editor`; empty reads as
`lens`) and `by`, the attachment that put it on.

- **Exactly one body shows: the top of the stack.** Faces stack in
  the order they are put on -- an outline over a conversation over a
  terminal -- and the last shows; with none, the window's own body
  does. The stack is the window's: `Layout` has no lenses, and
  `LayoutOp::Arrange` none. A window keeps its slot whatever shows.
- **A face is put on and taken away, nothing else.** `WindowOp::Face`
  puts one on (it shows); `WindowOp::Unface` takes one away, and those
  above it with it, which were put on it; what was under shows. A
  face goes with `by` as a lens did, but one holding the only view of
  unsaved text, which becomes the session's (`SERVER`'s). `View`
  stays the tools' word: Preview's and the agent's `View` put the
  face on and take it away, as they made and removed the lens.
- **A body is `(window, face)`**: `ids::FaceRef { window, face:
  Option<FaceId> }`, none the window's own. A face has no window id.
  Wherever a `WindowId` meant "the lens" there is a `FaceRef`:
  `Node::resolve_name` answers `Named::Window(FaceRef)`, `name_of`
  writes one, a proposal that acts on a body (`Input`, `Doc`,
  `PageScroll`, `Set` (the key `label`), `SetStatus`, `EditDone`, ...) names one,
  and a tool holds one for its face.
- **Views.** `ViewId::Body(w)` and `ViewId::Input(w)` stay the
  window's own body and strip; a face's are `ViewId::Face(w, f)` and
  `ViewId::FaceInput(w, f)`. A view is its body's whether or not it
  shows, so a tool writes, selects in and scrolls its face while
  another shows, and a face come back to is where it was left. One
  key for "what shows" would not do: a preview that is a document is
  the file's own buffer under a second view, and the two must not
  share a dot. `ViewId::Tag(w)` is the window's one tag; the text
  behind it is the showing pane's (`Pane::tag`), so the tag's words
  follow the face and nothing else about the tag does.
- **Where a thing happens says which body.** `ExecCtx::Face(w, f)`
  beside `ExecCtx::Window(w)`: a word run in a window while a face
  shows is run in that face, and acts on its body (Edit, Look, Put,
  Snarf, Send, Zerox -- which copies the body it was run in as a
  window of its own, without its faces). `Del` there takes the face
  away; `Del` in `ExecCtx::Window(w)` closes the window, all of it:
  that is ⌘W, and `apex exec %12 Del`, with nothing to look up. A
  rule that names a window names the body too (`PlumbRule::win` and
  `face`), and a rule's kind, owner and file are asked of the body
  the word was run in.
- **What a `WindowId` alone means.** In a name, the window's own body
  (`%12`). In `Node`'s readers of how a window looks (`window_kind`,
  `window_path`, `window_label`, `window_verbs`, `window_doc`, ...),
  the body showing, since that is what is looked at; each has a twin
  that takes a `FaceRef` (`kind_of`, `path_of`, ...). `Node::shown(w)`
  is the `FaceRef` showing, `Node::under(w)` the one beneath it.
- **Once a window.** Its status is the most pressing of what its
  bodies say (`Node::window_status`; `status_of` is one body's), the
  top's among those alike, as `place_status` had it over a chain. Its
  notification, its row, its card, its sketch, its line in `apex win
  list` are the window's, with no chain to fold.
- **Outlines.** An outline is a body's: `Node::outline(FaceRef)`
  (`Node::outline(w)` the showing one's) is still the one reader. A
  text's is its buffer's, so a document face on a file's own buffer
  and the file's body have the same sections, and `notes.md:@intro`
  and `notes.md%preview:@intro` both work. The Outline face's lines
  stand for entries of the body under it (`OutlineItem::of`), which
  is now a body of the same window and not another window's.
- **Names.** `%12%conversation` is the topmost face of that name on
  window 12; a second face in a name (`%12%conversation%outline`) is
  looked for above the first, and still reads. `name_of` writes a
  face as its window's name and its own (`%12%outline`).

**Tools.** `Proposal::Lens` becomes `Proposal::Face { window, by,
body, name }`; `LensesGone` `FacesGone`; `Proposal::Unface { face }`
takes one away. The SDK keeps `lens_text` and `lens_page` (their
callers are spared) and they return a `FaceRef`; every call that
took the lens's `WindowId` takes `impl Into<FaceRef>`, so a window's
own body is still said with its id. `Event::Unfaced { face }` is a
face gone; `Plumb::face` says which body a word was run in. The
bridge's `lens` and `lens_text` answer `"window"` and `"face"`, and
a request may say `"face"` beside `"window"` (its number, or its
name); the Go package's `Lens` and `LensText` take the face's name
and return a `*Window` that names the face (`Window.Face`).

**Saved sessions.** A dump never wrote a lens down (it was its
tool's to make again, or gone with its process), and writes no face
for the same reason: a face goes with the attachment that put it on,
and none outlives the daemon. So an older dump has no lens in it to
migrate, and reads as it did: the format is unchanged, and a test
holds a dump of the last build to that. The conversation comes back
when its agent is resumed and `View` is run; a preview when asked
for.

**What goes**, each a case that was there for the second window:

- `Layout::lenses`, `lens_of`, `base_of`, `top_of`, `chain`, `lens`;
  `tiling::lens_on`, `unlens`; `dump::unlensed`.
- `Node::place_status`, `place_working`, `place_progress`: a window's
  status is one question.
- `app::first_base` (⌘W is `Del` in the window) and `handle_of` (a
  handle is one window's).
- The chain folded for a notification (`activity::look`,
  `attention`, `notify`, `pool`), a sidebar row, a card's lines, a
  sketch's focus, the finder's rows, `apex win list`.
- `Node::window_at` preferring "not a lens"; the CLI's "a lens that
  shows a file's own text is not a second match".
- `runs.rs` hopping to another window for an Outline line's entry.
- `finder::closed_of` refusing a lens: a face is not a window closed.
- `Proposal::Exec "Delete"` in a lens as the way a tool took its own
  lens away.

**What changes for the user**, because the second window is gone:

- There is no id for a face: `ID` in a conversation prints the
  window's, `apex win list` lists a window once (its faces in `-json`
  and with `-names`), and `$winid` in a face is the window's.
- A face over a face is named from the window (`%12%outline`); the
  longer name is still read.
- The window's font, tab stop and indent are one for all its bodies.

**Order.** The plan (this); core, server, SDK, bridge, Go, the
bundled tools, the CLI and what of the client must change for the
rest to build, together, since none builds without the others; the
client's own special cases; the docs.

### As built

1. **Names** (protocol 77). `apex_core::names`: `parse`,
   `Node::resolve_name`, `Node::name_of`, `names::range`.
   - *Faces.* `Lens::face`, set through `Proposal::Lens { face }`
     (`Node::name_face`) and the SDK's `lens_text(base, face, ..)` and
     `lens_page(base, face, ..)`; the bridge's `lens` and `lens_text`
     take `"face"`. Declared: `conversation` (the agent tool),
     `preview` (Preview, its page and its document alike), `outline`
     (the Outline lens), `editor` (`apex editor`'s file over the window
     it ran in). The Go package's `Lens` and `LensText` say none yet,
     and theirs are `lens`.
   - *The CLI.* Every WIN is a name, beside the ways a window was
     found before (`apex help windows`); `apex text read`, `apex sel`
     and `apex show` take a whole reference (`apex sel REF` sets the
     selection to what the address means). `apex win list` lists a
     lens after the window it is on, which was not listed at all while
     it was under one; its six columns are as they were (a script
     may take the last for the status), and `-names` adds the window's
     name as a seventh. `-json` has `name`, and for a lens `face` and
     `base`.
   - *B3.* A reference with `%` in it is taken whole
     (`Node::reference_at`) and gone to by apex itself, no rule asked,
     as an `apex://` address is (`reference` in apex-server): a `Goto`
     to the window by its id, with the address. A dry run says `apex:
     would go to %14:3,5 (the conversation of zsh)`, and the hint "Go
     to the conversation of zsh at 3,5" -- what the window is called,
     its name where it is called nothing -- under a badge of its own
     (`Badge::Window`), which keeps its words. What is not found is
     said (`no window %12`) and nothing is looked for.
   - *The address* after any name: `12` is a line and `#12` a
     character, as they were (`Pos::Line`, `Pos::Chars`); every other
     Edit address is carried as written (`Pos::Addr`) and selected
     where it lands. `12-40`, as a range is written outside Edit, is
     read as `12,40`. An address that finds nothing leaves the
     selection alone. In a terminal the window is shown and nothing
     is selected: its selection is each client's, not the session's.
   - *`apex://`.* `address` is the same parser; `Addr` writes
     `apex://SESSION/%N` and a lens by its face, and `#N` is read.
     Where a URL comes percent-encoded (the Mac opening one), `%` is
     both sigil and escape: a window's number where the place starts
     is not an escape, and an escape is in capitals (`%20`), which a
     face never is (`opens::address_decoded`).
   - *A file called `x%word`*: among windows, and on disk where
     plumbing and the CLI can look, the name as written is tried
     first. A bare `Goto` to such a path while `x` is open with that
     face goes to the face.
2. **Terminals read as buffers** (protocol 77). `TermHost::body` is
   the text; `Server::term_edit` runs an Edit program over it and
   refuses, whole and before it runs, one with any command but a bare
   address, `p`, `=`, `x`, `y`, `g`, `v` and a block of them
   (`TERM_READS`; and `k`, since marks): "Edit: a terminal is read,
   not written". `>` and `w`, which would only read it, are refused
   with the rest for now.
   - `Edit` as a word in a terminal's window is the server's
     (`Node::resolve_in`), its printing in `+Errors` as any Edit's.
   - `ClientMsg::TermEdit` / `TermEdited` and `Remote::term_edit`
     carry one from anywhere; the CLI's `apex text read %T`, `-addr`
     or a whole reference, and `apex edit %T PROGRAM` (which prints)
     go through it.
   - *Dot is the end.* A terminal's selection is each client's and
     is not in the session, so there is none to read: `apex sel %T`
     prints where the text ends, `apex sel %T:ADDR` the offsets the
     address means, and neither sets anything. `=` names the text
     `%N`.
   - *Not yet:* going to an address in a terminal (B3 on `%T:3,5`)
     shows the terminal and selects nothing; the selection would
     have to be handed to the client, as a Look's finding is.
3. **Sections** (protocol 78; one outline, protocol 79).
   `apex_edit::Outline` is what an evaluation is handed
   (`Edit::run_over`): the sections, each an id, a level, a title and
   its extent in runes, and the name `=@` writes.
   `Outline::from_starts` makes the extents: the end an entry says
   (`OutlineItem::end`), else to the next entry at the level or a
   shallower one, or the text's end. `Node::outline(w)`
   (`apex_core::outline`) is the window's outline, whoever said it;
   `Node::sections(w)` is a text window's sections, made from it, and
   `Server::term_sections` a terminal's, from the same conversion of
   its marks with each row taken to its place in the text. Every site
   hands one in: `names::range`, `Node::run_edit`, `Server::run_edit`,
   `Server::term_edit`, the CLI's `text read -addr` and `apex edit`.
   - *Who reads `Node::outline`:* the lane's stops, the scrub list and
     the whole outline (`Acme::outline_of`, through
     `apex_server::outline::of`, which adds the words a list shows: a
     command's when and how long); ⌘↑ ⌘↓; the finder's sections; a
     card's last command; a command's dot and what is done to it
     (`runs.rs`, `outline::run_of`); the failed rows in a terminal's
     gutter; the Outline lens and any tool (`Tool::outline`); the Edit
     language's sections. `Node::outline_stamp` says in one number
     whether it has changed, for what asks every frame.
   - *Ids* (`OutlineItem::id`, `PromptMark::seq`; an entry with none
     has its place in the outline, from 1):
     - a terminal's command, its number since the terminal began
       (`TermHost::commands`), given when it is run; it is its own
       through trimming and `Clear`. Not through a restart: a
       restored terminal is a new one, its window under a new id, and
       what it showed before is text with no marks.
     - win's command, the same, the tool's count.
     - an agent's turn, its number in the agent's session, whichever
       forty are shown (`page::Doc::numbers`). The conversation's
       outline has turns only; a call under one is no entry.
     - a markdown heading, from Preview, for the document lens it
       makes (`apex_tool_preview::outline_of`, kept as the text
       changes): the name a link to it would use -- its own
       (`{#name}`), else its slug, a repeat numbered. One rule,
       `names::slug` and `names::slugs`, for this, the client's
       links and Preview's HTML. The outline is the buffer's, so the
       file's own window has it too while it is previewed
       (`notes.md:@intro`); a preview that is a page (a file with
       HTML in it) has no text to address, and no sections.
   - *Nothing is apex's own about headings* (protocol 79).
     `outline::of` read a document's headings from its text where no
     tool had outlined it; it reads none now, and the reader of
     markdown headings is Preview's (`apex_tool_preview::headings`).
     The moment that reading covered -- the lens up and Preview's
     outline not yet come -- is closed the other way round: Preview
     gives the buffer its outline first and makes the lens after, so
     no state has the document without its stops. The HTML reader
     that found a buffer page's headings for the finder and for tools
     is gone too: a page's outline is what its client passed on.
   - *A language server's symbols* (`apex_tool_lsp::outline_of`):
     nested (`DocumentSymbol`) or flat (`SymbolInformation`, its
     container by name), each entry the symbol's whole range --
     taken out to its lines' ends where it has its lines to itself --
     under its qualified name, a repeat numbered
     (`names::distinct`). Asked for as a file opens and again once
     its edits settle, the entries moving with the text between.
   - *A page's outline* (`Window::outline`, `WindowOp::Outline`,
     `Proposal::PageOutline`; `Toc::items` in the client).
     `Node::set_page_outline` writes only an outline that differs.
     Going to `%N:@id` is `Node::page_entry` and
     `Scroll::Outline(i)`, which any page now takes (an address's
     page took no scroll from the log before); a page that navigates
     drops it. What the session's outline of a page does not carry
     stays with the client that shows it (`Webs::said`): where each
     heading is down the page, for the lane; that an entry is a path;
     and what B2 on an entry sends, where the page says
     (`data-apex-send`).
   - *A terminal's sections.* Marks are in history rows and the text
     joins wrapped rows, so each mark is taken through
     `TermHost::body_offsets`. A command runs to the next command's
     prompt or the text's end, so the last has the prompt that waits
     after it, and `$@` is the last command.
   - *Going to one.* `NAME:@ID` is an address like any other
     (`Pos::Addr`). In a terminal the host shows it
     (`Server::term_show`): scrolled so the line the address starts on
     is at the top, unless it is on screen; nothing is selected, and
     an address it has not is said and not gone to.
4. **Minting** (protocol 78). `=@` in `apex-edit`. `Node::reference_of`
   is what it prints for a window's selection, and `Addr` puts that
   in the snarf buffer and on the clipboard (`Acme::addr`), the
   window's path swept in its tag as it is taken. ⌘⇧C runs `Addr`
   (`keys::KEYS`; Edit ▸ Copy Reference).
   - *In a terminal* the selection is the client's, so `Addr` sends it
     with the asking: `ClientMsg::TermEdit { program: "=@", dot }`, the
     dot as `(column, history line)` places, which the host turns into
     offsets in the text (`TermHost::body_places`). A click there is a
     caret, so `Addr` after one is that command; with nothing selected
     it is the last.
   - *A page* has no text to address: `Addr` there is its name.
   - *`apex edit WIN PROGRAM`* prints here when the program only
     reads, so `apex edit FILE '=@'` prints the reference of what is
     selected in FILE.
   - `Addr` wrote `apex://SESSION/...` before; it writes the
     reference alone now, for pasting within the session. `apex://`
     is read everywhere still.
5. **One outline** (protocol 79): "One outline" above, and under 3.
   A language server's symbols are sections.
6. **Faces** (protocol 80): "Faces, in the model", as planned, in one
   step from core to client, since none builds without the others.
   - *Core.* `state::Pane`, `Face`, `Window { pane, faces }` (a
     `Window` reads as its own `Pane`); `ids::FaceId`, `FaceRef`,
     `ViewId::Face`/`FaceInput`, `ExecCtx::Face`; `WindowOp::Face`,
     `Unface`, `FaceBy`, and `In { face, op }`, which carries a pane's
     op to a face. `Node::put_face`, `face_text`, `face_page`,
     `take_face`, `drop_faces_of`; `shown`, `under`, `pane`,
     `body_view`, `input_view`, `ctx_of`. Each reader of how a window
     looks has a twin for one body (`kind_of`, `path_of`, `label_of`,
     `owner_of`, `status_of`, `unsaved_of`, ...); `outline`,
     `sections`, `reference_of`, `name_of` and the pane's setters take
     either. `window_status` is the window's; `window_unsaved` any
     body's. `Layout` has no lenses and the tiling no `lens_on`.
   - *The tag.* `ViewId::Tag(w)` is one view; `view_buffer` of it is
     the showing pane's `tag`, so a face's words are its own buffer
     and go with it.
   - *Rules.* `PlumbRule::win` is a `FaceRef`: a rule for a window's
     own body does not apply in a face, nor a face's under it (`apex
     plumb rule add -win=N -face=F`). An exec records its face
     (`ExecOp::face`), and the server performs it in that body.
   - *Server.* `Proposal::Face`, `Unface`, `FacesGone`; the proposals
     that act on a body take a `FaceRef`; `ClientMsg::EditFace`;
     `WindowEvent`, `PostToPage` and `Request::Navigate` say the body.
     `outline::of`, `run_of`, `current` take a body; an Outline line's
     entry is the body's under it (`Node::under`). `$winid` in a face
     is its window's. A dry run says `would go to %14%conversation:3,5`.
   - *SDK, bridge, Go.* As planned; `Tool::exec_at`, `shown`, `under`;
     `WindowInfo::faces`. The bridge takes `"face"` by number or name
     and says `unfaced`; Go's `Window` has `Face`, and `FaceOf`.
   - *The tools.* The agent's conversation, Preview's document and
     page, the Outline lens and `apex editor`'s file are faces, held
     as `FaceRef`s. A tool takes its own face away with `Unface`, not
     by running `Delete` in it. `View` in a file's own body while its
     preview is up leaves the preview be.
   - *The CLI.* Every WIN is a body (`find_body`). `apex win list`
     lists a window once, as its own body is, `*` if any body of it is
     unsaved; `-names` adds its name and its faces'; `-json` has
     `faces: [{face, name, kind, path, label, showing}]`. `apex exec
     %12 Del` closes the window, `apex exec %12%preview Del` takes the
     face away.
   - *The client.* One element a window, drawing the body that shows;
     what is a body's is kept by `FaceRef` or by its view (a web view,
     a document's folds, an outline's list, Look's marks, scroll), what
     is the window's by its id. A word run in a window is run in
     `ctx_of(w)`, and ⌘W is `Del` in `ExecCtx::Window(w)`. ⌃⌥ draws
     the body under, under the same tag.
   - *Gone:* every case listed above, and with them
     `Node::window_at`'s "not a lens", the CLI's second match, the
     finder's rows per chain.
   - *Saved sessions:* unchanged in form; `a_session_saved_before_
     faces_with_a_lens_up_loads_as_one_window` reads one the build
     before wrote.
7. **Marks** (protocol 81): "Marks" above.
   - *The language* (`apex-edit`). `'NAME` and `'` in `simpleaddr`
     (the parser read `'` before, and the evaluator refused it, as
     acme's does); `k` in the command table, which acme's leaves out
     (`k_cmd`); `='` (`marks_cmd`); `=@` saying a mark that is exactly
     the range (`mark_exactly`). `Outline::marks` is what an
     evaluation is handed and `Outcome::marks` (`Marking`) what its
     `k`s did. `is_id` is the one rule for a section's id and a mark's
     name, and `minted` reads `m3`.
   - *Core.* `buffer::Mark`, `Buffer::marks` and `minted`,
     `Buffer::set_mark` (the cap) and `adjust_views` (the moving);
     `BufferOp::SetMark` and `ClearMark`; `apex_core::marks`:
     `Node::marks`, `set_mark`, `clear_mark`, `marking`, and `Addr`'s
     decision, `Node::addr_of` (pure) and `addr` (which does it), over
     `wants_mark`, the one rule a terminal's host uses too.
     `Node::sections` hands the marks in, so `names::range`,
     `Node::run_edit`, `Server::run_edit` and the CLI's local runs
     have them with no change of their own. `Node::run_edit` sets what
     `k` marked before it makes the program's changes, and a program
     that marks and would also write a read-only body is refused
     whole.
   - *A reference with a mark.* `names::starts_address` takes `'`, so
     `NAME:'m3` splits as any reference; `expand` (B3 on a path) reads
     `path:'m3` and `path:@id` as a file and its address, which before
     it read only where the address began as acme's do, and leaves a
     sentence's full stop off one. Gone to like any address
     (`Pos::Addr`): the range selected, and in a terminal scrolled to
     (`Server::term_show`).
   - *Server.* A program the server runs (one with file or shell
     commands) sends its marks with its changes (`Proposal::EditDone
     { marks }`), held to the version it ran over. `TermHost::named`,
     `set_mark`, `clear_mark`, `body_marks`, `places_of`;
     `Server::term_edit` does a terminal program's `k`s, and
     `term_sections` hands the terminal's marks in; `TERM_READS` has
     `k`. `Server::term_addr` is `Addr` in a terminal, asked for by
     `ClientMsg::TermEdit { addr: true }`.
   - *The client.* `Acme::addr` is `Node::addr` for a text and
     `term_addr` for a terminal. Marks are drawn nowhere.
   - *The CLI.* `apex edit WIN 'ADDR k NAME'` sets one (a program with
     `k` in it is the leader's to run, though it writes no text, so
     what such a program prints goes to `+Errors`, as an editing
     program's does); `apex edit WIN "='"` lists them; `apex text
     read "NAME:'ID"`, `apex sel`, `apex show` and `apex plumb` take
     the reference.
   - *Saved sessions.* `DumpBuffer::marks` and `minted`, absent for a
     buffer with none; `a_session_saved_before_marks_loads_with_none_
     and_one_with_none_is_written_as_before` holds the form to that.
   - *Not done:* a terminal's command sections are numbered by rows
     that the same pruning moves, and nothing corrects them: after
     30000 lines in a terminal keeping 10000, `@1 p` prints the three
     rows now where command 1 was. A mark is held to its lines' text
     for that reason, and a section is not yet.

## Diffs

*Built (protocol 83; 84 once joined with the upstream `Start`).* A diff is shown as a document is: its text in a
window, and the window drawn as what the text says. `apex diff` (and
`Tool::diff`, the bridge's `diff`, Go's `Diff`) puts the unified diff
in a scratch window at the directory its paths are under, labelled
Diff, and asks that it be drawn as a diff (`WindowOp::Diff`,
`Pane::diff`). It was a page of HTML made from the diff; the page
could not be selected in as text is, addressed, or looked through with
the session's own Look, and it was a second thing to keep looking like
the first.

The same principles as a document's, since it is the same kind of
thing:

- **The text is still the text.** What is selected, looked for,
  addressed and copied is the diff's own runes; `apex text read` reads
  a diff. A line's marker is not drawn, and is there to copy.
- **A flag on the body**, replicated; the client draws from the text
  alone (`apex_diff::view`, read once a version). Read only where it
  is drawn so.
- **No syntax colouring**, here either. A diff reads by its tints, its
  gutter and the parts of lines that changed.

### What is drawn

The layout and its measures are after Pierre's diffs (diffs.com),
which is where to look when in doubt about how something should sit.

- **A file's header**: a chevron in the ink of what became of it
  (added, removed, or neither) -- B1 on it shuts the file to its
  header alone, the chevron then to the right, and again shows it;
  which files are shut is the client's to keep, by their names, so a
  diff written over or given more context is shut where it was -- its
  name -- the text's own, where its `diff`
  line says it, so it is opened and looked for as any name is -- what
  it was called before a rename, what the diff notes of it, and at the
  right how much was removed and added. The lines a diff says of a
  file before its hunks (`index`, `---`, `+++`, modes) are not drawn.
- **A hunk's lines**, in the fixed face, each with its number in a
  gutter: two columns of room, the number at the right, one more. A
  line that changed has a bar at the gutter's left -- solid for an
  addition, in stripes for a removal, so the two are told apart
  without their colour -- its number in its ink, and a tint across the
  row, a little paler in the gutter. Added is blue and removed orange
  (Pierre's pair for an eye that does not tell red from green), on the
  theme's `diff_add` and `diff_del`. A long line wraps in its column.
- **The part of a line that changed** against the line it replaced,
  on a deeper tint with rounded corners: by words
  (`apex_diff::view::emphasis`, Pierre's `word-alt`: two changed runs
  with one rune between them are one), not for lines over a thousand
  runes, and not where the two lines share nothing.
- **Stacked or side by side, by the room.** Where each side would
  have sixty columns, the old file is on the left and the new on the
  right, each with its own gutter, a removed line beside the added
  line that replaced it (a run of removals against the additions
  after it, row by row) and a line that did not change on both. A
  side with no line in it is hatched. Narrower, one column, numbered
  by the new file but for a removed line. A file that is new, or
  gone, is one column always.
- **A commit's message** -- the lines a log sets in by four spaces
  before a file (git's, Sapling's) -- read as the markdown it is
  written in and drawn as a document is: paragraphs flowed in the
  text face, code, lists, links (`diffs::Message`). The document is
  read from the message without its indent, and every place in what
  is drawn is taken back to the diff's own runes, so it is selected
  and looked for as the rest is. What is about it (the commit, its
  author, its date) stays as written.
- **A pill between hunks**: how many of the file's lines are not
  shown there, and what the hunk is in (the `@@` line's own words).
  A hunk at the file's first line has none.

### More context

A press on a pill brings the lines it stands for; where there are
more than twenty, an arrow at its left brings twenty from either end
and a press elsewhere all of them. They are read from the file as it
is now on the host, and *written into the text as the context they
are* (`apex_diff::view::expand`): the hunk's `@@` line is rewritten,
and two hunks with nothing left between them become one. So the view
is never more than its text, and what was brought is there to select,
address and copy as the rest is. Every line the hunk already has of
the new file is checked against the file first; a file that has
changed since the diff was made has nothing to bring, and the press
beeps. (The lines after a file's last hunk have no pill: a pill is a
hunk's `@@` line.)

### Going to the file

B3 on a line's number opens the file at that line (a removed line's,
at the line of the new file where it was). B3 on text is Look, as
anywhere. The paths are under the window's directory.

Its outline is its files, said by the client drawing it as a page's
is, and listed as paths are ("Names", how a list is shown): ⌘↑ and ⌘↓
go from file to file.

### What it is called

A diff's window is called by the file it is showing: `diff: lane.rs`,
in its tag and in every list of windows (`diffs::title`) -- the file
whose header is the last at or over the top of its view, as its
outline has it, by its name's last part as a file's window is called.
"Diff" said nothing of which, and two of them nothing of either. It is
the client's to say and is not written: the label stays the one the
window was made with (`apex_diff::LABEL`), which is how `Tool::diff`
finds its window again, and a label written at every scroll would be
a name that is never the same twice to whoever asks for it.
A window whose label is anything else is called that -- its user's
word for it, typed in its tag or set by `apex win label`, or a tool's
(`Changes` labels its diff with whose it is).

### Where it is

| what | where |
|---|---|
| the diff read for drawing: what each source line is, in runes; pairs; changed parts; `expand` | `crates/apex-diff/src/view.rs` |
| the flag | `Pane::diff`, `WindowOp::Diff`, `Proposal::Diff`, `Node::set_diff` |
| rows, gutters, tints, pills; the line beside a line | `crates/apex-client/src/text_element/diffs.rs` |
| the frame both a document and a diff are laid out by | `text_element::Frame`, `lay_doc` |
| pills pressed, numbers pressed, the outline said | `crates/apex-client/src/diffs.rs` |

Side by side, a row is two of the text's lines, and the second is
elsewhere in the text. The row is the removed line's `LineInfo` with
the added line's whole `LineInfo` in it (`DiffDeco::beside`); the
added line's own place in the frame is a line of no height, as a
fence's is in a document. What paints a line paints the one beside it,
and `offset_in` and `point_of` look beside. A row is one scroll row
however its sides wrap.

Not done: `View` on a `.diff` file (Preview does not know diffs yet);
stepping between changes (the page's Prev and Next); the lines after a
file's last hunk; a merge's combined diff is drawn against its first
parent and its context is not brought.

## Documents

*Built (protocol 73), and in use.* A window's body can be **drawn as
the document its text describes**: markdown shown as what it says --
headings, lists, tables, code -- in the text's place, by apex's own
text drawing, not a web view. An agent's conversation and a markdown
file's preview are documents. MODEL.md says why.

- **The text is still the text.** The buffer holds the markdown
  source and nothing else holds anything. What is selected, looked
  for (B3, Look), run (B2), addressed (`apex://…:LINE`, and any
  reference: "Names") and copied is
  the source: every rune drawn is a rune of it, and knows which. A
  document is a way of drawing, as a font is.
- **A flag on the window** (`Window::doc`, `WindowOp::Doc`,
  `Proposal::Doc`, the SDK's `set_doc`). Not on the buffer: the same
  buffer can be a file's text in one window and its document in
  another, the second a lens over the first.
- **Read only where it is drawn so** (`Node::read_only`). What is on
  screen is not the runes a key would be typed among. A file is edited
  in its own window and the document follows, being the same buffer.
- **Only where a tool asks.** A file's window is never a document of
  itself; a tool makes a lens that is. There is no syntax colouring
  and this is not a way to get it.
- **Drawn by the client, from the text alone.** A tool sends no
  styles. It writes markdown; every client draws it the same way.

### What is drawn

CommonMark, with GitHub's tables, strikethrough, task lists and
footnotes, a heading's own name (`# Title {#name}`), and mathematics
between dollars. What it is read with is said once
(`apex_html::markdown`), for the drawing, for Preview's choice
between a document and a page, and for the page (`apex md`): the
three read a file alike.

- **A paragraph is set whole.** Its source lines are joined, a
  newline within it a space as markdown has it, and it wraps; two
  spaces or a backslash at a line's end is a break. The runes drawn
  are still the source's, the space a newline's.
- **Running text is set to a measure.** A paragraph, a list's item,
  a quote and a heading wrap at 36 ems of the prose face at the
  text's size -- about 75 characters -- from the document's left,
  however wide the window: a line longer than that is not read with
  ease. A narrower window is all the text's. Code, a table, a figure,
  a rule and a fold's summary have the whole room; a prompt has its
  own share of it; what is centred is centred in the room.
- **Markup is not drawn.** A line's markup is left out (`**`, `#`, backticks, a list's marker, which is drawn as a
  bullet or its number) and what is left is set as what it is: a
  heading larger and heavier, by its level; emphasis and strong in the
  face's italic and bold; code in the fixed face on a wash; a link in
  the link's ink.
- **B3 on a link goes where the link goes**, not to the words it
  shows: a file or a directory of the host, by its path from the
  document's directory; a heading, by its name after `#`; anything
  with a scheme, as the address it is. All of it by the plumbing B3
  always uses, so the session's rules still say what opens what. B1
  on it selects and B2 runs its words, as of any text; and B3 swept
  across it, or clicked in a selection, takes that text.
- **A link to a markdown file, followed from a file's document, comes
  up as its document.** From a conversation it opens as a file does.
- **A list's and a quote's lines** hang under their first rune.
- **A code block** is its lines in the fixed face on a wash the
  block's width; its fences are not drawn, and a line longer than the
  room wraps. Its language -- its fence's info word -- is said on the
  wash's first row at the right, small and dim, left of where the
  copy handle comes, where that is clear of the code.
- **A diff** (a block called `diff` or `patch`) has its added lines
  (`+`) and its removed ones (`-`) on the tints `apex diff` has
  them on, a blue and an orange; the lines naming its files, and
  context, plain.
- **A code block has a copy handle** at its wash's top right while the
  pointer is on the block, as a page's had: B1 on it puts the block's
  code -- what is drawn of it, no fence and none of the indent of a
  list or a quote it is in -- in the snarf buffer and on the
  clipboard, and it shows a tick for a moment. It is not text: nothing
  of it is selected, addressed or looked for. A diagram and an image
  have none.
- **A table** is a grid: its columns as wide as their widest cell, its
  head heavier, a rule under it, each column's cells at its left, in
  its middle or at its right as the delimiter row says (`:--`,
  `:--:`, `--:`). The delimiter row is not drawn. Cells do not wrap.
  **A table wider than its room is drawn as its source**: each row
  as written, pipes and all, in the fixed face, wrapping as code
  does -- all of it there to read, where a grid would be cut at the
  window's edge.
- **Front matter** -- a block at a file's very top between two lines
  of `---` or `+++` -- is drawn as written, in the fixed face and the
  secondary ink, the two lines not. It is no markdown (not a rule
  and a heading), and it is not left out: it is text of the file.
- **A footnote's reference** (`[^1]`) is its label in its brackets, a
  link: B3 on it goes to its definition. **Its definition**
  (`[^1]: …`) is drawn where it is written, its lines hung under its
  label. A reference with no definition is the text it is.
- **A blank line** is half a line's space.
- **A diagram** (a fenced block called `mermaid`) is drawn as a
  figure where it stands, by `apex-mermaid`: flowcharts, sequence,
  state and class diagrams. Wider than its room it is drawn smaller,
  to half its size at the least. One that does not read, or is of a
  kind not drawn, is the code it is.
- **Mathematics is shown as its TeX**, and is not set: there is no
  TeX layout here, and none in a page. `$x$` and a `$$…$$` among
  words are drawn as inline code is, without their dollars; a
  displayed one with its lines to itself is a block on code's wash,
  with code's copy handle, the lines of dollars not drawn. It makes
  no file a page.

### Figures and a little HTML

*Built, and not yet seen running: checked by its tests, never by
eye.* Two things markdown files have besides markdown, and how far a
document goes with each. The line is drawn well short of a browser: a
document is text, set by apex.

**An image**, written as markdown has it or as an `<img>`:

- **Only a file on the session's host is drawn**, by its path from
  the document's directory, read as any file of the host is. An image
  at a web address is not fetched: it is its description and a link,
  which B3 opens. A conversation's text is an agent's, and an address
  in it that is fetched says something to whoever serves it; and a
  document that goes to the network by being looked at is a page.
- **By itself on a line it is a figure**: at its own size, smaller
  where its room is narrower, never larger; an `<img>`'s `width` its
  size at most. Among words it is its description, a link: there is no
  setting words round a picture.
- Until it is read, and when it cannot be, it is its description.

**HTML, where it is one of these and nothing more:**

| Written | Drawn as |
|---|---|
| `<img src alt width height>` | an image, as above |
| `<p align="center">`, `<div align="center">` | what is in it, centred |
| `<br>` | a line's end |
| `<details>`, `<summary>` | a fold, its summary the summary's |
| `<kbd>` | a key: the fixed face on a wash, as code |
| `<sub>`, `<sup>` | smaller |
| `<b>`, `<strong>`, `<i>`, `<em>`, `<code>`, `<a href>` | what markdown's own are |
| `<!-- … -->` | nothing |

- An attribute not in the table is not read; it changes nothing.
- **A tag not in the table is not drawn, and nothing is guessed.** A
  block of HTML with one in it is drawn as the text it is; and a
  markdown file with such a block is a page (`Preview`), as any HTML
  block makes it now. No styles, no scripts, no tables of HTML, no
  frames: those are a page's.
- Whether a block is of the table is one function, asked by the
  drawing and by Preview's choice between a document and a page, so
  that the two never disagree; and what makes a file a page at all
  is one more (`apex_html::markdown::needs_page`): a block of HTML
  not of the table, or a diagram a document does not draw. Nothing
  else does.

### Containers

Three things a conversation has that markdown has not, written as
fenced containers -- a line of three colons and a name, the lines of
it, and a line of three colons:

```
:::prompt
what the user asked, set at the right on a wash
:::

:::aside
what is said in passing, in the secondary ink
:::

:::fold Read 2 files · Ran tests
- Read `main.rs`
- Ran `cargo test`
:::
```

And one for what a lens that is a list has, an outline or a history
to choose from:

```
:::list
mod a
    fn b
✗ cargo test	2m ago › failed after 3.0s
:::
```

- **A list's lines are entries, as written.** Nothing in one is read
  as markdown (a title is a symbol's name, a command: `*`, `_` and
  `<T>` are themselves), and its lines are never joined.
- An entry is set in the interface's face, on a row of its own a
  little taller than a line of text; indented four spaces, or a tab, a
  level; the top level a little heavier where there are levels.
- What follows a tab in it is said of it: in the secondary ink, at the
  row's right.
- The entry dot is on -- its whole line selected -- is washed across
  the row, as a chosen row of a palette is.

- A container's fences are not drawn.
- **A fold** shows its summary (the rest of its first line) and, open,
  its lines under it. B1 on the summary opens and closes it; which are
  open is each client's own, not the session's. Closed, its lines are
  not drawn, and are still found by Look, which opens it.
- Containers do not nest, but for a fold in an aside.

### The status at its foot

A document ends with **how the work behind its window stands**, drawn
by the client from the window's status (`Window::status`, the same
the tag's pill and the sidebar say): turning while it works, with
what it says it is doing; what it is blocked on, when it is; nothing
when it is idle or done. It is not in the text. A tool that says its
status says it here too, and there is one account of it.

### Where it is

- `apex-client/src/doc.rs`: the text read into lines of a document
  (what each is, what of it is drawn, in what face), with no drawing
  in it; tested there.
- `apex-client/src/text_element.rs`: the lines drawn, by the element
  that draws every text, each line with a height and an indent of its
  own. Selection, sweeps, the caret, Look's marks and the hints under
  ⌘ and ⌥ are the ones every text has.
- `apex-mermaid`: diagrams read, laid out and drawn.
- `apex-html`: which HTML is of the table, and which image is a file
  of the host; nothing else, and no dependencies.
- `apex-client/src/pictures.rs`: images read from the host, decoded
  and kept.
- The agent tool's conversation is a document
  (`apex-tool-agent/src/page.rs`); `View` on a markdown file is one
  (`apex-tool-preview`).

### What a conversation writes

All of it markdown and the containers above, nothing of its own
(`page::told`; apex-tool-agent's README has one written out):

- **A call is an item of its fold's list, what it was under it**, set
  in as the item's: a block of `sh` (the command, where the title is
  the agent's description of it), a block of `diff` (an edit, its
  title its file and, where the agent says, `:LINE`), a block of what
  a failed call answered. A block in a list's item in a fold is read
  as code, a line of colons in it too.
- **A turn's plan is a list of tasks in an aside** (`- [x]`, `- [ ]`,
  the step in hand in bold), one a turn, after its folds: a step
  ticked is written where it stands.
- **A permission asked is an aside** after the call it is for: what
  it asks, in bold's company; the command or the diff; and a line of
  the words that answer it, which its tool offers on the window while
  they do, so B2 on one is the answer. Answered, it is one line that
  says how. No container is a question's own: an aside whose words
  are verbs is one.
- **A prompt sent and not yet taken is a prompt** at the end, as any,
  under an aside that says it is queued when it is. The outline has
  it when it is a turn.

### As built

- **A fold is known by its number** among its document's folds, not
  by its summary: a tool rewrites a summary as its steps come, and an
  open fold would shut. Earlier turns dropped from the top shift the
  numbers.
- **A table's cells are set at their columns** by moving the glyphs
  of a row shaped once; widths are kept with the model, by version.
- **Prose is in the reading face** (the font set's serif, Apex
  Serif) at the text's size, lines 1.15 apart; a
  prompt in the interface's sans. Headings 1.5, 1.3 and 1.15 times the
  size, heavier; the lower three the text's size, bold.
- **A link's pill is on its words**; what is plumbed is where it goes
  (`doc::dest`, from `Link::to`, which is the destination as
  `pulldown-cmark` resolves it: a reference's definition looked up, an
  autolink's address, mail with its `mailto:`; an `<a>`'s `href` and
  an image's source as written). It is sent with no place in the
  buffer (`at`), because the host expands from a place it is given,
  and under the pointer are the link's words: so it is read as
  `apex plumb`'s text is, a file's name and its address.
  - **A path** is reckoned from the document's directory, the one its
    images are read from (`apex_html::resolve`), its `%20`s read, a
    `?query` dropped; `~/` is left for the host. `path:LINE` and
    `path:LINE:COL` keep their address, and `path#L12` is line 12.
    What is plumbed is the whole path, or `path:LINE`.
  - **`#name`** is a heading of the document: GitHub's names
    (`doc::slug`: lower case, a space a hyphen, nothing else kept but
    letters, digits, `-` and `_`; the second of a name `-1`, the third
    `-2`). Its source line is selected and put at the top, and a fold
    it is in opened. A name no heading has goes to the top, silently.
    `path#name` does the same in the file once its window is there,
    document or text.
  - **Anything with a scheme** (`http:`, `https:`, `mailto:`,
    `file:`, `apex://`, any other) and `//host/…` is plumbed as
    written: the rules choose the browser or Web, and `apex://` is an
    address as it always is.
  - **A markdown file linked from a file's document** (`.md`,
    `.markdown`) is plumbed like any path, and when a window is on it
    the client runs `View` there, once, as ⌘↩ on it would
    (`follow_tick`): Preview then decides, a document or a page. Not
    when it is shown another way already. The wait is ten seconds, and
    is by the path's name: a file that opens under another (through a
    symbolic link, `~/`) is left as it opens.
  - **A reference with no definition is no link**: its words are
    words.
  - **A footnote's reference is a link to `#^label`**, and its
    definition is among what a fragment names (`Doc::headings`, at
    level 0, named `^` and its label in lower case -- which no
    heading's name can be, a slug having no `^`). So it is gone to as
    a heading is, by `goto_heading`, with nothing of its own in the
    client; the hint under ⌘ says `Go to #^label`. The reference is
    not drawn smaller: a line is shaped at one size. A reference and
    its definition are found together only within one piece of a
    conversation (between two `:::` fences), as markdown reads each
    piece by itself.
  - **The hint under ⌘** asks the host the same thing a click would
    send -- the destination, dry -- so the badge and the words are the
    destination's; for a heading of the document it says `Go to #name`
    itself, when there is one. ⌘-B3 (Def) is as it was.
- **A code block's copy handle is the element's, not the text's**: a
  20-point box three points inside the top right of the wash of the
  block's first line (`text_element::handle_box`), painted over the
  lines after them, with Snarf's icon (its 16 drawing, in 16 points of
  the box) and a tick (`doc:copied`) for 1.2 seconds after it copies. No line is set for
  it and no height changes. Where the block's first line is its
  widest the wash is made wide enough to clear the handle, when there
  is the room; where a line wraps that far the handle is on the
  wash's own colour over it. It is found from the lines as drawn, at
  the pointer (`code_under`), so it goes with its block when the text
  scrolls. The window is drawn again when the pointer comes onto a
  block or a handle or leaves one, and once when the tick is done: at
  rest nothing is asked. What is copied (`Doc::code`) has no newline
  after its last line, where a page's had one, so that a command
  pasted at a prompt is not run by the paste. A prompt's code, which
  has no wash of its own, has no handle. There is no word for it from
  the keyboard.
- **A click on a word with markup round it takes the word**, not the
  markup: `**main.rs**` is `main.rs`.
- **A code block's wash is as wide as its longest line is reckoned**
  (its columns, the face being fixed), not measured; and wide enough
  to clear its copy handle and its language of its first line where
  there is the room. The language is not said where it would be over
  code (`doc::lang_start`), and never in a prompt, whose code has no
  wash.
- **The measure is one constant** (`doc::MEASURE`, 36 ems of the
  prose face's size; `text_element::measured` says which lines it
  holds), reckoned from the document's left and not from a line's
  indent, so every level of a list ends at one edge. No setting yet.
- **A table is its source when its columns and the gaps between them
  are more than its rows' room** (`DocSet::cramped`), asked alike for
  every row, so it is a grid or its source whole; its delimiter row
  stays undrawn either way. Its cells were not wrapped in their
  columns instead because a line's rows are runs of its runes, one
  after another, and a click finds a rune by that.
- **Displayed mathematics is a block** where its opening dollars have
  nothing before them on their line but a quote's `>` and its closing
  ones nothing after: so too between a paragraph's lines. In a
  heading, a cell or an item's first line it is in the line.
- **A heading's braces are its name only where they say one**
  (`{#name}`, `.class`es with it). The reading takes anything in
  braces at a heading's end for its attributes, and `### POST
  /users/{id}` would lose its last word: such braces are the
  heading's text, in the document and in the page
  (`apex_html::markdown::heading_braces`, `names`).
- **Front matter is found by one function** (`apex_html::markdown::
  front_matter_len`), the document's and the page's; the page still
  leaves it out, its line markers counting its lines.
- **Look opens a fold** it lands in. Output arriving does not.
- **The foot** is one line after the last, from the status of the
  window's place (an agent's is said on its terminal, under the
  lens). A program that says its own status (OSC 7501) is quoted.
- **A content line that would be a fence** is kept from it by a
  zero-width space before its colons, which is not drawn; a backslash
  that escapes markup is not drawn either.

- **Diagrams are `apex-mermaid`'s**: a crate that reads, lays out
  and draws four kinds -- flowcharts, sequence, state and class
  diagrams -- in Pele's look, with no browser and no script. Read once
  with the model, laid out once for the faces (kept with the model),
  painted from that. In a file's preview a `mermaid` block it cannot
  read makes the file a page, whose script draws every kind; in a
  conversation it is the code it is.
- **A figure is one line of the document**, a diagram or an image:
  the line it is written on (a diagram's opening fence), with no
  glyphs, as high as the figure. It is scrolled across in bands of at
  most 120 points, each a rune of that line, so that one taller than
  the window is stepped through. Nothing is selected on it; B3 on an
  image goes to where it is from, as on a link, and on a diagram does
  nothing.
- **What HTML is of the table is `apex-html`'s to say** (`pieces`),
  asked by the model and by Preview. It tells tags from text and
  builds no tree: an element need not close where it opened, since
  markdown cuts HTML into blocks at every blank line. A tag that does
  not end, a declaration, any tag not in the table: the block is its
  text.
- **HTML in a line follows the same table**, and never makes a page:
  a tag there that is not in the table is shown as the text it is, as
  it always was. A comment no longer makes a page.
- **An image is a figure when it is alone on its source line** --
  alone in its paragraph or not, in a link or not -- and is a path
  (`apex_html::host_path`: no scheme, no host). It is read over the
  session's I/O plane as a web view's `apexfile:` is (from this
  machine's disk, the session being here), from the document's
  directory -- its file's, or the one a conversation is called by --
  on a thread of its own, and until it lands the line is its
  description. PNG, JPEG and a GIF's first frame are decoded, told by
  how the file starts; SVG is not (its renderer reads the files it
  names), nor anything else.
- **Images are kept by path, a session's own** (`pictures.rs`): a
  file of 32 MB at most, 16384 pixels a side at most, kept at 4096 a
  side at most, 192 MB of them decoded at once, the least lately drawn
  let go first. One being drawn is watched (`pictures::follow`, a
  watch on the plane: "Bytes"), so a plot made again is drawn again
  as soon as it is whole, and is watched no longer once it has not
  been drawn for five seconds.
- **An image is its pixels in points**, no more than its `<img>`'s
  `width` and `height` say, in its shape; and as small as its room,
  where a diagram stops at half.
- **Centred is by the line**: its widest row in the middle of its
  room. A centred line that wraps is centred as one piece, not row by
  row. What is centred stays so across the blank lines between
  `<p align="center">` and its `</p>`.
- **A block of HTML's lines are each a line**: they are not joined
  as a paragraph's are. A `<br>` at a line's end ends it; with words
  after it on its line it is a space, which is its `<` (a line is one
  line whatever is in it).
- **`<details>` is a fold** as `:::fold` is, in the same ink and
  under the same chevron, numbered after the document's `:::` folds;
  in a fold, or in another `<details>`, it is no fold and its summary
  is a line.
- **`<sub>` and `<sup>` are the text's size**: a line is shaped at
  one size. `<kbd>` is inline code.

- **A turn in the outline sends its prompt again** on B2. What was
  asked is read out of the document -- the prompt the entry is in, its
  escapes taken off (`outline::asked_at`) -- so an outline's entry
  carries nothing for it.
- **A conversation opens where it was left** when that was up from its
  end, and at its end otherwise: the agent tool keeps where each was
  scrolled to, by session.
- **What is kept for a document goes with its window**: its lines as
  read, which of its folds are open.

Gone from the client, a conversation no longer being a page: pages
that did not take their own keys, with the strip's keys routed round
them; and the pill to a page's end, which a script drew in the page.

Not done:

- the model is read again whole when the text changes, not by the
  part that changed.

