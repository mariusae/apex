# Sessions, Shards and Leadership

Every part of apex — the daemon, the UI, tools and the `apex` command — holds a copy of the same state and agrees on it in the same way. A **session** is a set of append-only logs called **shards**. Each shard has exactly one **leader**, the only party allowed to append to it. Everyone else is a **follower**: they replay the shard's entries through the same deterministic `apply` and reach identical state. This page describes that model: what a session, an attachment and a connection are, how state is split into shards, who leads each one, and how leadership moves through leases with fence epochs. It also explains two design decisions that follow from the model: views live in the buffer shard, and ids need no coordination.

The entry types and `State::apply` itself are covered in [Entries, State and Apply](core-state.md). The `Node` that leads and follows is covered in [The Node: Leading and Built-in Commands](node.md). The messages that carry entries between processes are covered in [The Attach Protocol](attach-protocol.md), and the way non-leaders ask for changes is covered in [Proposals: How Others Change State](proposals.md).

## Sessions, attachments and connections

DESIGN.md defines three terms, and the code keeps them apart:

| Term | What it is | Where it lives in code |
|---|---|---|
| **Session** | A whole workspace (shards, layout, windows, terminals) on one host. One daemon holds many. | `daemon.rs`'s `Session { id, label, log, server, view, leader }`, keyed by the session's identity |
| **Attachment** | The fenced identity a client gets when it joins a session. Leases are granted to attachments, never to sockets. | `AttachmentId(u64)`, recorded by `MetaOp::Attach { attachment, kind, name }` |
| **Connection** | A socket (or any byte stream) carrying framed messages. | `Conn { session, attachment, kind, out, sent, streams, adopted }` in the daemon |

A session's identity is a random UUID minted with the log (`new_session_id`, [crates/apex-core/src/log.rs:401-404](crates/apex-core/src/log.rs#L401-L404)). It is the metalog's second entry, `MetaOp::Identity`, and it never changes. The human label is a separate `MetaOp::Label` that a rename appends again.

Attachments come in two kinds, `AttachmentKind::Ui` and `AttachmentKind::Tool` ([crates/apex-core/src/entry.rs:353-356](crates/apex-core/src/entry.rs#L353-L356)). The log issues attachment ids in increasing order from 1 (`Log::attach`). `AttachmentId(0)` is reserved as `SERVER`, the identity the daemon uses when it leads a shard itself ([crates/apex-core/src/ids.rs:44](crates/apex-core/src/ids.rs#L44)).

DESIGN.md §4.1 describes connections that drop and resume without ending the attachment. The daemon does not work that way. `Hello` carries no attachment id to resume. When a connection goes, `Daemon::gone` forgets the processes it adopted, removes the rules the attachment owned, appends `Detach`, and, if it was the leading UI, reclaims every lease it held so the server leads again ([crates/apex-server/src/daemon.rs:518-553](crates/apex-server/src/daemon.rs#L518-L553)). A client that reconnects comes back as a new attachment with a fresh snapshot.

Sources: [DESIGN.md:38-46](DESIGN.md#L38-L46), [crates/apex-core/src/ids.rs:29-44](crates/apex-core/src/ids.rs#L29-L44), [crates/apex-core/src/log.rs:72-100](crates/apex-core/src/log.rs#L72-L100), [crates/apex-core/src/entry.rs:353-356](crates/apex-core/src/entry.rs#L353-L356), [crates/apex-server/src/daemon.rs:128-141](crates/apex-server/src/daemon.rs#L128-L141), [crates/apex-server/src/daemon.rs:176-188](crates/apex-server/src/daemon.rs#L176-L188), [crates/apex-server/src/daemon.rs:518-553](crates/apex-server/src/daemon.rs#L518-L553)

## Shards

A shard is one independently replicated log together with the part of the state it drives. `Shard` is a small enum ([crates/apex-core/src/ids.rs:46-62](crates/apex-core/src/ids.rs#L46-L62)):

```rust
pub enum Shard {
    Buffer(BufferId),
    Window(WindowId),
    Layout,
    Term(TermId),
    /// The session's metalog: shards, attachments, leases, plumb rules.
    Meta,
}

impl Shard {
    /// Pinned shards never lease out; the server always leads them.
    pub fn is_pinned(&self) -> bool {
        matches!(self, Shard::Term(_) | Shard::Meta)
    }
}
```

Each shard kind has its own op type. `Op::fits` checks that an op belongs on the shard it is being appended to, and both the log store and `apply` reject a mismatch ([crates/apex-core/src/entry.rs:19-41](crates/apex-core/src/entry.rs#L19-L41)).

| Shard | One per | Holds | Leasable? | Usual leader |
|---|---|---|---|---|
| `buffer/bN` | buffer (a file, a tag, `+Errors`…) | text, version, undo history, dirty/stale state, **views** | leasable | the UI, else the daemon |
| `window/wN` | window | tag and body ids, body kind (Text, Term, Page), font, execs and statuses, flags; and its **faces**, the bodies tools have put on it (lenses), each a tag, a body and a status of its own | leasable | the UI, else the daemon |
| `layout` | session | columns, window placement in pixels, stash, navigation stacks, snarf | leasable | the UI, else the daemon |
| `term/tN` | terminal | grid rows, cursor, modes, size, prompt marks, progress, and the status records programs report (see [Program Status Protocol](program-status.md)) | **pinned** | always the daemon |
| `meta` | session | shards, attachments, leases, plumb rules, settings, notifications, processes, cwd | **pinned** | always the daemon |

A lens is not a shard and not a window: it is a face of the window it is on (`state::Face`, in `Window::faces`; DESIGN.md "Names", "Faces, in the model"), put on and taken away by entries on that window's shard (`WindowOp::Face`, `Unface`, and `In { face, op }` for an op on a face's body), and it goes with the attachment that put it on. `Layout` has no lenses. A saved session's dump writes no face, as it never wrote a lens: the tool puts it back, and the dump's format is unchanged.

DESIGN.md's table also lists a server-wide `registry` shard with `SessionNew/Del/Rename` entries. That shard is not built. The daemon keeps its sessions in an ordinary map, and a client learns about sessions from `ServerMsg::Sessions` listings, not from a replicated log.

### Why split the state into shards

Each shard has its own sequence numbers, so leadership can be decided shard by shard. The two pinned shards hold what only the host can produce. A terminal's grid comes from a pty and a VT parser that run where the daemon runs (see [Terminals](terminals.md)). The metalog is the record of who leads what, so it cannot itself be leased. The leasable shards hold everything the user edits directly. Those go to the UI, so typing, selecting and rearranging never wait on a round trip.

Shards have no atomicity between them. A cross-shard operation is several entries in several logs, and readers must tolerate seeing them in either order. Two things keep this workable. First, the metalog is replayed first: both `Node::catch_up` and the daemon's fan-out in `after` put `Shard::Meta` ahead of the others, so a shard's `ShardNew` arrives before its entries ([crates/apex-core/src/node.rs:323-334](crates/apex-core/src/node.rs#L323-L334), [crates/apex-server/src/daemon.rs:1559-1561](crates/apex-server/src/daemon.rs#L1559-L1561)). Second, exec entries name what they act on (`ExecAt { buffer, version, q0, q1 }`), so readers do not have to guess at cross-shard order.

### Why views live in the buffer shard

A *view* is one text's selection and scroll origin: acme's `Text`. `ViewId` names a window's tag, a window's body (its own, `Body(w)`, or a face's, `Face(w, f)`) and input strip, a column's tag, or the top row ([crates/apex-core/src/ids.rs:83-100](crates/apex-core/src/ids.rs#L83-L100)). It would be natural to keep a window's selection in that window's shard. apex keeps it in the buffer instead: `Buffer::views: BTreeMap<ViewId, View>`, changed by `BufferOp::ViewAdd`, `ViewDel`, `Select` and `Origin` ([crates/apex-core/src/entry.rs:136-141](crates/apex-core/src/entry.rs#L136-L141)).

The reason is that an edit moves every selection on the buffer. `Buffer::splice` calls `adjust_views`, which applies acme's `textdelete`/`textinsert` rules to every view ([crates/apex-core/src/buffer.rs:148-179](crates/apex-core/src/buffer.rs#L148-L179)). If `Select` lived in a separate log from `Edit`, two replicas could interleave a selection and an edit differently and end with different selections. Putting both in one shard gives them one sequence. This matters most for Zerox, where two windows show one buffer with independent selections.

Sources: [crates/apex-core/src/ids.rs:46-111](crates/apex-core/src/ids.rs#L46-L111), [crates/apex-core/src/entry.rs:19-41](crates/apex-core/src/entry.rs#L19-L41), [crates/apex-core/src/entry.rs:116-141](crates/apex-core/src/entry.rs#L116-L141), [crates/apex-core/src/buffer.rs:148-179](crates/apex-core/src/buffer.rs#L148-L179), [DESIGN.md:122-155](DESIGN.md#L122-L155), [crates/apex-core/src/node.rs:323-342](crates/apex-core/src/node.rs#L323-L342), [crates/apex-server/src/daemon.rs:1559-1561](crates/apex-server/src/daemon.rs#L1559-L1561)

## The replicated state machine

Every entry carries its sequence number and its provenance ([crates/apex-core/src/entry.rs:8-17](crates/apex-core/src/entry.rs#L8-L17)):

```rust
pub struct Entry {
    pub seq: Seq,                 // 1-based, per shard
    pub attachment: AttachmentId, // who sequenced it
    pub epoch: Epoch,             // under which fence epoch
    pub op: Op,
}
```

`State` holds the buffers, windows, layout, terminals and `Meta`, plus `applied: BTreeMap<Shard, Seq>`, the last sequence applied on each shard ([crates/apex-core/src/state.rs:511-518](crates/apex-core/src/state.rs#L511-L518)). `State::apply(shard, e)` rejects an op that does not fit the shard. It also rejects an entry whose `seq` is not exactly `applied + 1`, so a follower cannot skip or repeat an entry ([crates/apex-core/src/state.rs:578-596](crates/apex-core/src/state.rs#L578-L596)). `apply` is pure: no clock, no randomness, no I/O. That is why a leader that appends and applies, and a follower that only applies, end with equal state.

Any replica can take a snapshot of the whole `State` as postcard bytes (`to_snapshot`/`from_snapshot`, [crates/apex-core/src/state.rs:1028-1032](crates/apex-core/src/state.rs#L1028-L1032)). `applied` is part of the state, so a snapshot records exactly which prefix of each log it covers. A new attachment starts from the daemon's snapshot in `Welcome` and then applies entries after those marks. `State::hash` is a blake3 hash over the whole state, `applied` included, meant for detecting divergence ([crates/apex-core/src/state.rs:929-1026](crates/apex-core/src/state.rs#L929-L1026)). In the current code only the test suites and benchmarks call it. Those tests check that a follower replaying the log, and a node restored from a mid-way snapshot plus the tail, both equal the leader.

Because a snapshot carries the state, logs need not grow forever. `Log::compact(shard, upto)` drops a prefix and moves the log's `base`. After each fan-out the daemon compacts every shard up to the lowest point that the log's last sequence, both of its replicas (`view` and `Server::node`) and every connection's `sent` mark have reached ([crates/apex-server/src/daemon.rs:1576-1588](crates/apex-server/src/daemon.rs#L1576-L1588)). A client's mirror does the same in `compact_mirror`. For a shard the client leads, it also waits until the entries have been shipped and acked.

Sources: [crates/apex-core/src/entry.rs:8-17](crates/apex-core/src/entry.rs#L8-L17), [crates/apex-core/src/state.rs:511-518](crates/apex-core/src/state.rs#L511-L518), [crates/apex-core/src/state.rs:564-596](crates/apex-core/src/state.rs#L564-L596), [crates/apex-core/src/state.rs:927-1032](crates/apex-core/src/state.rs#L927-L1032), [crates/apex-core/src/log.rs:380-389](crates/apex-core/src/log.rs#L380-L389), [crates/apex-server/src/remote.rs:467-480](crates/apex-server/src/remote.rs#L467-L480), [DESIGN.md:157-187](DESIGN.md#L157-L187)

## The log store: authority and mirror

`Log` in `log.rs` is the in-memory store of one session. It keeps one `ShardLog { entries, base }` per shard and a lease table of `LeaseState { holder, epoch, released }`. It is the **fencing authority**: every append is checked against the lease table. The same type plays two roles:

- **On the daemon it is the authority.** It sequences the metalog itself (`push_meta`, always as `SERVER` at epoch 0). It accepts other leaders' entries through `append_entry`, which requires the entry's `(attachment, epoch)` to match the current lease and its `seq` to be the next one. It updates its lease table directly when it grants, reclaims or releases.
- **On a client it is a mirror** (`Log::mirror(state, hook)`), built from the welcome snapshot. The mirror assigns the *same* sequence numbers the daemon will store, so the client can lead without waiting. The mirror never writes metalog entries of its own. When the client creates or deletes a shard, the `MirrorHook` sends `CreateShard`/`DeleteShard` to the daemon, and the mirror assumes the grant the daemon will make. When metalog entries arrive from the daemon, `append_entry` passes them through `note_meta` to keep the mirror's lease table in step.

`Node` reads its leases from the log, not from `State`. `refresh_leases` sets `epochs = log.held_by(self.attachment)`, the shards whose lease this attachment holds and has not released. The node can only append where it holds a lease: `Node::append` looks up its epoch for the shard, fails with `CoreError::NotLeader` if it has none, and passes the epoch to `Log::append`. `Log::append` fences again against the store ([crates/apex-core/src/node.rs:344-356](crates/apex-core/src/node.rs#L344-L356)).

| `LogError` | Meaning |
|---|---|
| `Fenced { shard, holder, epoch }` | Wrong holder or epoch, lease released, or (in `append_entry`) a sequence gap |
| `NoShard` / `ShardExists` | Unknown shard, or it already exists |
| `WrongShard` | The op does not fit the shard |
| `Pinned` | Tried to request, grant, reclaim or delete a pinned lease or the metalog |
| `NotReleased` | Tried to grant while another attachment still holds the lease |

Sources: [crates/apex-core/src/log.rs:10-148](crates/apex-core/src/log.rs#L10-L148), [crates/apex-core/src/log.rs:213-264](crates/apex-core/src/log.rs#L213-L264), [crates/apex-core/src/node.rs:344-403](crates/apex-core/src/node.rs#L344-L403), [crates/apex-server/src/remote.rs:33-42](crates/apex-server/src/remote.rs#L33-L42)

## Leaders and followers in a running session

```mermaid
flowchart LR
    subgraph daemon["apexd: one Session"]
        log[("Log (authority)<br/>leases, fencing")]
        view["view: Node(SERVER)<br/>follower of all,<br/>leader when no UI"]
        srvnode["Server.node: Node(SERVER)<br/>leads term shards"]
    end
    ui["UI: Node(a) over mirror Log<br/>leads buffer, window, layout"]
    tool["tool / CLI: Node(t) over mirror Log<br/>follows everything"]
    ui -->|"Append (fenced)"| log
    srvnode -->|"append term, meta"| log
    log -->|"Entries, metalog first"| ui
    log -->|"Entries"| tool
    tool -->|"Propose"| log
    log -->|"Propose (routed)"| ui
    log --> view
```

The daemon keeps two `SERVER` nodes per session. `Session::view` replays every shard, and when no UI is attached it leads the leasable shards itself. In that case `Daemon::propose` applies tool proposals straight into it and then runs `after` so the result reaches every connection before the answer does ([crates/apex-server/src/daemon.rs:965-979](crates/apex-server/src/daemon.rs#L965-L979)). `Server::node` is the node that creates and appends to terminal shards and records processes. When a session is made, `view` lays out the session (`init_session`) before any UI exists, so tools can work in a session nobody is looking at.

`Daemon::after` is the daemon's single step after anything changed a session. It flushes process records, lets `view` catch up, and, only when no UI leads, applies the daemon's own proposals in a loop (opening windows for places to go, polling execs, updating notifications from statuses via `status_flags`) until none remain. Then it sends each connection the entries past its `sent` mark, metalog first, and compacts. When a UI leads, the proposals `after` collects (such as the notification changes) are forwarded to it as `Propose` instead ([crates/apex-server/src/daemon.rs:1513-1597](crates/apex-server/src/daemon.rs#L1513-L1597)).

When a UI attaches, it leads `layout`, every `window` and every `buffer`. It types and edits by appending to its mirror and applying locally, then `Link::flush` ships each led shard's new entries as `Append`. The daemon checks them with `append_entry`, has `view` catch up, acks, and sends the entries to every other connection through `after`. Tools and the CLI never lead. They follow and propose, and the daemon forwards each proposal to the leading UI's connection, whose `proposal::apply` turns it into the leader's own entries.

Sources: [crates/apex-server/src/daemon.rs:176-188](crates/apex-server/src/daemon.rs#L176-L188), [crates/apex-server/src/daemon.rs:386-394](crates/apex-server/src/daemon.rs#L386-L394), [crates/apex-server/src/daemon.rs:650-678](crates/apex-server/src/daemon.rs#L650-L678), [crates/apex-server/src/daemon.rs:965-979](crates/apex-server/src/daemon.rs#L965-L979), [crates/apex-server/src/daemon.rs:1513-1597](crates/apex-server/src/daemon.rs#L1513-L1597), [crates/apex-server/src/lib.rs:370-371](crates/apex-server/src/lib.rs#L370-L371), [crates/apex-server/src/remote.rs:314-372](crates/apex-server/src/remote.rs#L314-L372), [ARCHITECTURE.md:27-38](ARCHITECTURE.md#L27-L38)

## Leases, fence epochs, transfer and reclaim

A lease is a `(holder, epoch)` pair per shard. The metalog records every change to it, and `Meta::leases` holds the replicated view: `Lease { holder, epoch, seq, pending, released }` ([crates/apex-core/src/state.rs:402-412](crates/apex-core/src/state.rs#L402-L412)). Every grant and every reclaim bumps the **fence epoch**. Since the log store refuses any append whose epoch is not the current one, a client that still believes it leads cannot write anything once it has lost the lease.

```mermaid
stateDiagram-v2
    [*] --> Server: ShardNew (epoch 0)
    Server --> Holder: LeaseGrant (epoch+1)
    [*] --> Holder: create_shard by a client (ShardNew + LeaseGrant, epoch 1)
    Holder --> Pending: LeaseRequest
    Pending --> Released: LeaseRelease at seq
    Holder --> Released: LeaseRelease at seq
    Released --> Holder: LeaseGrant to new holder (epoch+1)
    Holder --> Server: LeaseReclaim (epoch+1)
    Pending --> Server: LeaseReclaim (epoch+1)
```

The operations on `Log`:

| Method | Metalog entry | Rule |
|---|---|---|
| `create_shard(shard, creator)` | `ShardNew`, then `LeaseGrant` | A leasable shard goes to its creator at epoch 1. A pinned shard, or one the server creates, stays with `SERVER` at epoch 0. |
| `request(shard, to)` | `LeaseRequest` | Refused for pinned shards. `apply` records the waiting attachment in `pending`. |
| `release(shard, from, seq)` | `LeaseRelease` | Only the holder may release. It records the last sequence flushed, and further appends are fenced. |
| `grant(shard, to)` | `LeaseGrant { epoch+1, seq }` | Allowed only if the server holds the lease or the holder has released. Otherwise `NotReleased`. |
| `reclaim(shard)` | `LeaseReclaim { from, epoch+1, seq }` | Takes the lease back to `SERVER` whether or not the holder answers. The old epoch is dead from then on. |

**Transfer** is cooperative: request, then the holder flushes and releases, then grant. Nothing is lost. **Reclaim** is the fallback for a holder that does not answer. It is safe because the old leader's unflushed entries can no longer be appended, so a reclaim can lose entries but can never let two leaders write the same shard.

### Single-player mode as built

DESIGN.md (§4.4) says a new UI tries transfer first and reclaims only after a deadline. The daemon is simpler: one UI leads a session at a time, and a UI that is given the lead takes over at once (its own comment reads "transfer else reclaim: single-player, so reclaim now"). Which UI is given it is the hello's to say. A UI that means to lead (`Hello { lead: true }`: the user took the lead there) always is. One that does not, which is everything an app does on its own account (tabs brought back at launch, links made again after a drop), is given the lead only where that takes it from nobody: no UI leads, or the UI that leads is the same client's own attachment (`Hello { client }`), left on a link that dropped. Otherwise it joins watching and the leader is left leading (`daemon::takes_lead`; see [The Attach Protocol](attach-protocol.md)). So an app opened on a second machine does not fence the first in every session it restores. In `Daemon::hello`, for a `Ui` attachment that is given the lead, the daemon goes over every non-pinned shard, reclaims any lease held by an attachment other than `SERVER` that has not released, and grants the lease to the newcomer ([crates/apex-server/src/daemon.rs:596-614](crates/apex-server/src/daemon.rs#L596-L614)). It then records the newcomer's connection as `Session::leader`. The request/release path exists in `Log` and `Node` (`take_lease`, `release_lease`, [crates/apex-core/src/node.rs:387-403](crates/apex-core/src/node.rs#L387-L403)), and the core test `fencing_rejects_a_stale_leader` exercises both a reclaim and a cooperative transfer back ([crates/apex-core/tests/core.rs:246-272](crates/apex-core/tests/core.rs#L246-L272)). The daemon does not use the cooperative path yet.

The UI that was displaced keeps following. It finds out from the metalog it replays: `Acme::fenced` is true for a remote backend when the mirror's `layout` lease is no longer held by this attachment, or has been released ([crates/apex-client/src/app.rs:2328-2331](crates/apex-client/src/app.rs#L2328-L2331)). The client then shows the session as fenced, or "watching". How a watching window gets the lead back is the client's affair: it attaches again meaning to lead, either when the user asks (Take over) or, for a session that stepped aside rather than had the lead taken from it, when the user acts in it (see [Sessions, Tabs and Window Chrome](client-chrome.md)).

### A link that is not up, and `+Recovered`

The recovery path DESIGN.md describes, which re-submits an unflushed tail as base-versioned proposals, is not what is built. What is built is narrower and has two parts.

First, a client sequences nothing while its link is not up. `Log::hold(true)` makes `append`, `create_shard` and `delete_shard` on a mirror fail with `LogError::Held`, while `append_entry` (entries from the daemon) still works. The UI holds its mirror whenever its link is stalled or closed (`standing::link_tick`), so the session is read-only exactly as a fenced one is, and for the same reason: an entry made then could not reach the daemon and would vanish with the replica. `Link::handle` lifts the hold around a proposal the daemon sends it to apply, since the proposal arriving shows the link is there. The core test `a_held_log_takes_nothing_typed_and_loses_nothing` checks that a refused edit leaves the replica untouched.

Second, the tail that can still be lost, what was sequenced before the loss was noticed and never acked, is recovered as text. `Link::unsent(log, node)` takes the entries of each buffer shard the link leads past `Link::confirmed(shard)` (the last `Ack`, or where the shard stood in the snapshot the link attached with) and reduces them to runs of inserted text: what was typed in one place is one run as it stood at the end, so a character typed and rubbed out is not in it, and a deletion alone is no run. When the link is let go the app keeps those (`Pool::keep_unsent`), and the next link made for the tab turns them into text with `remote::recovered(unsent, node, by)` and sends `Proposal::Recovered { text }`. Whoever leads applies it with `Node::recovered`, which appends to a scratch window named `+Recovered`, making it in the last column if the session has none. A run is left out when the daemon turns out to have had it: its buffer went at least as far as the run's last entry and holds the text. The test `what_was_typed_and_never_reached_the_daemon_is_put_in_recovered` covers both outcomes.

It is text only. It is not re-applied where it was typed, deletions are not recorded, and what was unconfirmed when the app quits is not kept.

Tool-held buffer leases with a TTL are design intent too. Today tools only propose.

```mermaid
sequenceDiagram
    participant U1 as UI 1 (attachment 3)
    participant D as apexd Log
    participant U2 as UI 2
    U2->>D: Hello(kind Ui)
    D->>D: Attach a4
    D->>D: LeaseReclaim(buffer/b.., epoch 2) for each lease a3 holds
    D->>D: LeaseGrant(to a4, epoch 3)
    D->>U2: Welcome(a4, snapshot)
    D->>U1: Entries(meta: Reclaim, Grant)
    U1->>D: Append(epoch 1 entries)
    D-->>U1: Error: fenced
    Note over U1: fenced() is true, so it follows
```

Sources: [crates/apex-core/src/log.rs:229-378](crates/apex-core/src/log.rs#L229-L378), [crates/apex-core/src/state.rs:402-412](crates/apex-core/src/state.rs#L402-L412), [crates/apex-core/src/state.rs:858-873](crates/apex-core/src/state.rs#L858-L873), [crates/apex-server/src/daemon.rs:588-642](crates/apex-server/src/daemon.rs#L588-L642), [crates/apex-core/tests/core.rs:246-272](crates/apex-core/tests/core.rs#L246-L272), [crates/apex-client/src/app.rs:2328-2331](crates/apex-client/src/app.rs#L2328-L2331), [DESIGN.md:311-365](DESIGN.md#L311-L365)

## Creating shards from a client

When a UI makes a new buffer, `Node::create_buffer_as` allocates a `BufferId`, calls `Node::create_shard`, and appends `BufferOp::Create`, all without waiting ([crates/apex-core/src/node.rs:413-418](crates/apex-core/src/node.rs#L413-L418)). On a mirror, `Log::create_shard` inserts the shard, assumes the lease `(creator, epoch 1)`, and sends `CreateShard` through the hook. Because the mirror writes no metalog entry of its own, `Node::create_shard` inserts the shard into `state.meta.shards` directly so that the entries that follow will apply ([crates/apex-core/src/node.rs:358-372](crates/apex-core/src/node.rs#L358-L372)).

The order on the wire is what makes this correct. The hook's `CreateShard` goes out on the same writer before the `Append` that `flush` sends later. So the daemon has already run `create_shard`, appending `ShardNew` and then `LeaseGrant` to the creator at epoch 1, by the time the entries arrive and pass the fence. Deleting works the same way in reverse. On a mirror, `Node::delete_shard` drops the shard's state at once with `apply_unsequenced` (a `ShardDel` that does not advance any sequence), and the daemon's `ShardDel` follows later ([crates/apex-core/src/node.rs:374-385](crates/apex-core/src/node.rs#L374-L385)).

Sources: [crates/apex-core/src/log.rs:229-264](crates/apex-core/src/log.rs#L229-L264), [crates/apex-core/src/node.rs:358-418](crates/apex-core/src/node.rs#L358-L418), [crates/apex-core/src/state.rs:568-575](crates/apex-core/src/state.rs#L568-L575), [crates/apex-server/src/daemon.rs:679-694](crates/apex-server/src/daemon.rs#L679-L694)

## Ids without coordination

All ids are plain `u64` newtypes: `BufferId`, `WindowId`, `ColumnId`, `TermId`, `AttachmentId`, `RuleId`, `GroupId`. Whoever creates a thing issues its id ([crates/apex-core/src/ids.rs:1-34](crates/apex-core/src/ids.rs#L1-L34)). A leader cannot ask the daemon for an id without waiting a round trip, so each `Node` takes ids from a range of its own:

```rust
/// Ids are unique per attachment without coordination.
fn alloc(&mut self) -> u64 {
    let id = (self.attachment.0 << 40) | self.next_id;
    self.next_id += 1;
    id
}
```

Undo groups use the same scheme with a separate counter (`new_group`). The attachment id fills the top 24 bits and a per-node counter the low 40 ([crates/apex-core/src/node.rs:304-315](crates/apex-core/src/node.rs#L304-L315)). Attachment ids are never reused within a session, so two attachments can never issue the same buffer, window or column id. The daemon's `SERVER` node allocates from prefix 0. The other ids come from the single place that sequences them:

- `AttachmentId` comes from the authoritative log's `next_attachment`.
- `RuleId` comes from the log's `next_rule`. A mirror starts its counter past the highest rule in its snapshot.
- `TermId` comes from the `Server`'s own `next_term`, since only the daemon creates terminals ([crates/apex-server/src/lib.rs:370-371](crates/apex-server/src/lib.rs#L370-L371)).

Sources: [crates/apex-core/src/ids.rs:1-44](crates/apex-core/src/ids.rs#L1-L44), [crates/apex-core/src/node.rs:304-315](crates/apex-core/src/node.rs#L304-L315), [crates/apex-core/src/log.rs:102-121](crates/apex-core/src/log.rs#L102-L121), [crates/apex-core/src/log.rs:275-298](crates/apex-core/src/log.rs#L275-L298), [crates/apex-server/src/lib.rs:128](crates/apex-server/src/lib.rs#L128), [crates/apex-server/src/lib.rs:370-371](crates/apex-server/src/lib.rs#L370-L371), [crates/apex-core/README.md:18-32](crates/apex-core/README.md#L18-L32)

## The metalog

Everything *about* the shards is in the metalog, rather than in the shards themselves. It is the session's authority, and the daemon always leads it. Its entries (`MetaOp`) fall into a few groups:

| Group | Entries | Effect in `Meta` |
|---|---|---|
| Session | `Init`, `Identity`, `Label`, `Cwd` | `id`, `label`, `host`, `cwd` |
| Shards | `ShardNew`, `ShardDel` | `shards`, and the default lease (`SERVER`, epoch 0). `ShardDel` also drops the buffer, window (and its layout place) or terminal, and the shard's `applied` mark. |
| Attachments | `Attach`, `Detach` | `attachments`. `Detach` also drops that attachment's settings and the notifications it raised. |
| Leases | `LeaseRequest`, `LeaseRelease`, `LeaseGrant`, `LeaseReclaim` | `leases` |
| Plumbing | `PlumbRuleInstall`, `PlumbRuleRemove` | `rules` (see [Plumbing Rules and Verbs](plumbing.md)) |
| Settings | `Set`, `Unset` | `settings`, per owner (see [Configuration](configuration.md)) |
| Attention | `Notify`, `Unnotify` | `notifications`, oldest first, at most one per window (a second `Notify` for a window changes who raised it) |
| Processes | `ProcStart`, `ProcRename`, `ProcExit` | `procs`, running ones plus the last few that ended |

Notifications and processes are in the metalog, not in window shards, because they are the daemon's to order and need no lease. Notifications follow the same rule as settings: a tool's notifications go when it detaches.

Sources: [crates/apex-core/src/entry.rs:508-554](crates/apex-core/src/entry.rs#L508-L554), [crates/apex-core/src/state.rs:427-445](crates/apex-core/src/state.rs#L427-L445), [crates/apex-core/src/state.rs:822-925](crates/apex-core/src/state.rs#L822-L925), [DESIGN.md:138-145](DESIGN.md#L138-L145)

## Design and code: what differs

DESIGN.md describes intent, and parts of this model are only partly built. In summary:

| DESIGN.md says | The code does |
|---|---|
| A `registry` shard lists sessions | The daemon keeps a `sessions` map. There is no registry shard. |
| Connections resume under the same attachment | A dropped connection detaches. Reconnecting gives a new attachment. |
| Transfer first, reclaim after a deadline | A UI that is given the lead reclaims and grants at once in `hello`; one that does not mean to lead, and would take it from another client, watches instead |
| Fenced tails are recovered into `+Recovered` | A client whose link is not up sequences nothing; the unacked text of a link let go is appended to `+Recovered` when the session is attached again. Not re-submitted as proposals |
| Tools may take buffer leases with a TTL | Tools only propose |
| Nodes compare hashes at attach and periodically | `State::hash` is used only in tests and benchmarks |

Everything else on this page — shards with fenced logs, pinned versus leasable shards, epoch-bumping grants and reclaims, the client mirror that sequences ahead of the daemon, views sequenced with edits, and attachment-prefixed ids — is what the code does today.

Sources: [DESIGN.md:122-145](DESIGN.md#L122-L145), [DESIGN.md:193-216](DESIGN.md#L193-L216), [DESIGN.md:311-365](DESIGN.md#L311-L365), [crates/apex-server/src/daemon.rs:518-642](crates/apex-server/src/daemon.rs#L518-L642)
