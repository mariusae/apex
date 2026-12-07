# apex — buffer I/O

How a file gets into a buffer, how a buffer gets back into the file, and
what moves between the host and an app on the way: for text and for
files that are not text (bytes), with the conflicts each step can meet.
DESIGN.md says the why ("Files", §9; "Proposals", §5; "Bytes"; "Sessions
on disk", §12); this is the protocol, as built at protocol 97.

## 1. Rules

1. **The host does file I/O.** Only `apexd`, running where the files
   are, reads, writes, watches and hashes them. An app never touches
   the host's disk except through it.
2. **Only a shard's leader writes its log.** The UI usually leads a
   buffer. The daemon changes a buffer only by *proposing*
   (`Proposal`, `apex-server/src/proposal.rs`); the leader lowers the
   proposal into entries against its live state.
3. **The log carries names, not bytes.** A buffer's content beyond a
   small text is said as hashes: of chunks, and of versions
   (manifests). The bytes travel on the I/O plane (`apex-blob:`, §4),
   fetched by whoever needs them.
4. **The log never names what the host lacks.** A version enters a
   buffer's log only once the host's store holds it whole, and the
   store holds it for as long as a buffer names it (pins, §3), so Undo,
   Put and every other attached UI can always resolve it.
5. **Dirty and stale are worked out from versions, not set as flags.**
   A buffer knows three things: what it was made from (base), what it
   is (ours) and what is on disk (theirs). A Put or a reload records
   *which* version was clean, so an edit made during a slow Put or
   reload is never mistaken for clean; the disk's is recorded each time
   it changes, so what Put warns of or merges with is what is there.

## 2. Channels

| channel | carries | between |
|---|---|---|
| the attach stream (`proto.rs`, postcard frames) | log entries, proposals, execs, snapshots | daemon ⇄ UI |
| the I/O plane (`Io{stream, frame}`, WEB.md §1) | `apex-blob:` requests and their answers; a page's traffic | UI ⇄ daemon, on the stream's own connection: frames of the two take turns, and the plane's bodies are paced both ways so that the stream's are not left waiting (WEB.md §1, *Pacing*) |
| the disk | files | daemon only |

A session in the app's own process has no plane: its `Host` is the
local store answering as the daemon would (`HereHost`).

## 3. Names and stores

- **Chunk**: a run of a file's bytes, named by its blake3 hash. Every
  file is cut one way (`apex_blob::chunk::line_cut`): FastCDC (16–256 KB,
  64 KB on average, fixed gear table), then moved to the end of the line
  the cut falls in. A chunk is whole lines, never splits a UTF-8
  character or a `\r\n`; a line longer than a chunk is cut where a
  character starts. A cut can be decided a piece at a time, so a text
  held in pieces is cut as it would be whole.
- **Manifest**: a version's chunks in order with their lengths.
  **Version id** = the manifest's hash. Two copies are the same iff
  their ids are, without either being whole.
- **Stores** (`apex_blob::Store`): chunks and manifests by name, capped
  (8 GiB), oldest let go first, every read checked against its name.
  A store is a cache, except for what is nowhere else: the daemon
  **pins** every version its sessions' buffers name (of bytes: the
  one held, Undo's and Redo's, the base and the disk's; of a text: its
  base, kept to merge with -- `Buffer::versions`),
  in `ROOT/apexd-….pins`, rewritten as that changes and at least daily.
  Nothing pinned is let go, by any process trimming the directory; a
  pin not restated for 90 days is dropped.
  - the host's (the daemon's): what it has read and been sent;
  - the app's, `~/Library/Caches/apex/blobs`: what it has been sent or
    made, shared by every session and kept between them.
- **Patch**: zstd `--patch-from`, long-distance matching: version B
  as made from version A that the other side has whole.

## 4. `apex-blob:` on the I/O plane

Answers are **records**: a 4-byte big-endian length, then the payload
(`apex_blob::wire`). A record is at most 64 MiB.

| request | body | answer |
|---|---|---|
| `GET apex-blob:file:PATH` | — | one `Said` record: `Version{id, manifest}` or `Gone(why)` |
| … with `Watch: 1` | — | a `Said` now and one more at each change, until the stream is closed |
| … with `Have: ID` | — | as above, but nothing first if the file is still `ID` |
| `POST apex-blob:get` | hashes (32 bytes each) | a record per chunk or manifest: hash ‖ bytes |
| `POST apex-blob:missing` | hashes | the hashes of those the host lacks |
| `POST apex-blob:put` | chunk records | kept; each checked against its hash |
| `GET apex-blob:patch?from=A&to=B` | — | B as a patch from A |
| `PUT apex-blob:patch?from=A&to=B` | B's patch (B's manifest put first) | B made from A and kept |
| `PUT apex-blob:file:PATH`, `Blob: ID` | — | the file written as version ID (the host must hold it) |

The app side (`blobs::Host`, `hostfiles.rs`) builds three operations
on these:

- **`fetch(id, base)`**: the manifest (from the app's store, else
  `get`), then what is missing. When a quarter or more is missing and
  the app has a `base` version, it asks for a patch from it, else for
  the missing chunks. The result is checked: the bytes must hash to `id`.
- **`push(bytes, base)`**: added to the app's store; sent as a patch
  from `base` when both have it, else `missing` then `put` of the
  chunks the host lacks (8 MB at a time). Returns the id, which the
  host now holds whole.
- **`read(path)`**: `GET file:` then `fetch`.

The daemon answers `file://` with 501 (protocol 89): there is no other
way to a host file's bytes.

## 5. A buffer, as far as I/O goes

`apex_core::buffer::Buffer`:

| field | meaning |
|---|---|
| `name`, `kind`, `scratch` | the file's path; File, Dir, Errors…; no file behind it |
| `text` | a `Text` (§6.2), for a text file |
| `bytes` | `Bytes{id, len}`: the version held, for a file that is not text; `text` is then empty |
| `made` | changes made on `bytes` and not in them yet (§7.2); ours is the bytes with these made |
| `version` | rises with every modifying entry |
| `clean_version` | `version` at the last load or Put |
| `disk_hash` | **theirs**: the file as it is now, as far as the host has told: text hash, or version id for bytes; none, no file there |
| `clean_hash` | **base**: `disk_hash` as of the last load or Put; a change on disk doesn't move it |
| `marked` | dirty by acme's 1-2 chord, whatever the text |

With the content's own hash (**ours**) these are the three of a merge.

- **dirty** = `marked`, or `version ≠ clean_version` and ours ≠ theirs
  (undone back to the file's content is clean).
- **stale** = theirs ≠ base and ours ≠ theirs: the file changed, or
  went, under what is here. Not kept (protocol 93): a file back as it
  was read, or a text made the disk's, is not stale. Shown as the gold
  handle and `Get` in the tag.

Entries (buffer shard) that matter here: `Create{name, text, disk_hash,
kind, scratch, bytes}`, `Edit{version, q0, nd, text, group}`,
`Bytes{version, bytes, group}`, `Made{version, change, group}`,
`Undo`/`Redo{version}`,
`Clean{version, disk_hash}` (base and theirs, both), `Disk{hash}`
(theirs alone; none, the file gone), `Rename`.

Proposals the daemon sends for I/O: `OpenWindow`, `Reread{buffer, version?,
read}` (`read`: `Text{text, hash}` or `Bytes{id, len}`),
`Clean{buffer, version, hash}`, `PutTrimmed{buffer, version, runs,
hash}`, `Merged{buffer, version, theirs, merged, hash}`,
`Disk{buffer, hash}`, `SetPath`, `Errors`.

A proposal carrying `version: Some(v)` was judged against the daemon's
replica at `v`. The replica lags the leader by a round trip, so the
leader re-checks it on arrival: if the buffer has moved on and is dirty,
the reload becomes `Disk` (the buffer is stale) instead of overwriting
typing.

## 6. Text files

### 6.1 Opening (`Server::open_file`)

1. `files::head` reads the first bytes. A PDF, PNG, JPEG, GIF, WebP,
   HEIC/AVIF or anything with a NUL is **bytes** (§7); everything else,
   SVG included, is text.
2. `files::decode`: UTF-8. Bytes that are not UTF-8 are shown as U+FFFD;
   the file is recorded as *lossy* (`Known::lossy`) and a note goes to
   the directory's errors window.
3. A directory is read as one name a line; the leader lays the names
   out in columns to fit the window (`columnate_dir`), still clean
   because the hash is of the names.
4. `Text::new(&text)`: a text of 1 MiB or more (`BIG`) is made of its
   chunks, kept in the daemon's store (§6.2).
5. The daemon proposes `OpenWindow{text, hash, kind}`; the leader makes
   the buffer and window, clean, `disk_hash = clean_hash = hash`.

### 6.2 A text on the wire, and in a client

`Text` is a run of leaves, each a rope; a leaf may stand for a chunk
(`Chunk{hash, bytes, runes, breaks, cut}`). On the attach stream
(binary serde) a text is:

- `Wire::Whole(String)`: no chunked leaves (every text under 1 MiB);
- `Wire::Leaves([Runes(String) | Chunk(Chunk)])`: chunk leaves sent as
  their metadata, no content.

Written for people (a dump), a text is always its plain string.

- **The daemon holds every text whole** (`set_holder(true)`): a chunk
  named to it is read from its store as it arrives; every chunk it sends
  is kept again if the store had let it go.
- **A client has a chunk when something reads it** (`text::Source`,
  `blobs::Chunks`): from the app's store, else `POST apex-blob:get`
  from the host, then kept. Length, line count and which leaf a line
  is in are known with nothing fetched.
- **Drawing never waits** (`unwaited`): a missing chunk draws as blanks
  of its runes and lines, is fetched on a thread, and the window redraws
  when it comes. Anything else that reads (Look, Edit, a document or
  diff view, Put on the daemon) waits for it.
- **An edit** reads the chunks it touches and joins them into one leaf
  held here; the rest stay names.
- **The version** (`Text::version`, `content_hash`) is a manifest id,
  computed from the chunks' names where the whole would be cut there,
  so a text as read is clean with none of it here.

### 6.3 Editing

Typing is the leader's: `Edit` entries, applied at once, shipped to the
daemon's replica. The daemon never edits a buffer directly; tools do so
by proposal (`ReplaceRange{version, q0, q1, text}`, checked against the
version; or intents the leader evaluates: an Edit program, `Reread`).

### 6.4 Put (`Server::put`, `files.rs`)

`Put` is an exec with `handler: server`. The leader logs `Exec{Put}`;
the daemon, seeing it live, applies its replica up to the exec and:

1. **Target**: the buffer's name, or the argument (resolved against
   the window's directory; a rename). An unnamed buffer goes under its
   label. A scratch or directory buffer needs a name.
2. **Data**: the text, whole. In an autoindent window trailing blanks
   are trimmed first (acme's `trimspaces`), and the buffer loses them
   too, as an undo step of its own (`PutTrimmed`).
3. **Check** (`files::at`, `may_write`): the file read and hashed *now*,
   not trusted to the watcher. A file that is still the buffer's base
   is the buffer's to write. One that changed is **merged** with where
   it can be (§6.6). Otherwise refused once for each thing found, and
   a second Put overwrites exactly what the first warned of:
   - "changed on disk since it was read; Put again to overwrite, or Get to reload"
   - "no longer on disk; Put again to write it back"
   - "already exists; Put again to overwrite it" (a new name)
   - "not UTF-8: Put would damage it, and is refused" (always, for a
     lossy text to its own file; another name is allowed)
4. **Write** (`files::write`): a temp file beside the target, synced,
   renamed over it, so a crash leaves the old file whole. The mode is
   kept; a symlink is written through. Where a rename cannot stand in
   for the old file (hard links, another's file, a device, an
   unwritable directory), it is written in place.
5. **Record**: `watches.written[path] = hash`, so the watcher ignores
   the echo; propose `Clean{version, hash}` (plus `SetPath` on a rename).
   `Clean` names the version written, so text typed meanwhile stays dirty.

### 6.5 Get and changes on disk

- **The watcher** (`watch.rs`) watches parent directories (editors and
  git replace files by rename), forwarding writes, creations, removals
  and renames, never opens. A periodic rescan covers what changed
  before a watch began.
- **On an event** the file is read as its buffer holds one (`read_as`:
  a text and its hash, or its bytes' version) and judged, one way for
  both (`disk_changed`):

| buffer | file | proposal |
|---|---|---|
| any | hash = `written[path]` (our own Put) | nothing |
| any | hash = `disk_hash` | nothing |
| clean | changed | `Reread{version: Some(v), read}` |
| dirty | changed, each time | `Disk{hash}` |
| clean | back, and the buffer's text | `Disk{hash}` |
| any | gone | `Disk{none}`: stale, Put will ask |

- **Get** proposes `Reread{version: None}`: the file, whatever is held.
- **Lowering `Reread`** (leader): if `version` is given, has moved,
  and the buffer is dirty, it becomes `Disk`. Otherwise
  `Node::set_content` replaces only the middle between the common prefix
  and suffix (found by chunk names for a large text, so the unchanged
  chunks aren't read), as one undo group; views adjust through the
  normal edit path. Then `Clean{version, hash}`.

### 6.6 Put over a change on disk: merge

One rule for every file: **a Put that loses nothing is made; one that
would is asked of, once.**

- **Base.** The daemon keeps each text it reads or writes (16 MiB at
  most) in its store, under its hash (`keep_base`; a text's hash is
  the id of the version its bytes are), and pins what a buffer was
  made from (`clean_hash`, §3).
- **Merge** (`Server::merged`, `merge::merge3`): base, ours (the
  buffer, as it would be written) and theirs (the file, now) by line,
  diff3. A run of lines one side left alone is the other's; one both
  made the same is that; one each made its own way, or next to the
  other's, is a conflict.
- **No conflict**: the merge is written, and the daemon proposes
  `Merged{buffer, version, theirs, merged, hash}` with a line in the
  errors window. The leader, still at `version`, takes theirs, clean
  (as Get), then the merge over it, clean: Undo once is the file as it
  was there, twice the text as it was here. Changed since, the buffer
  is only told (`Disk{hash}`): stale against the merge, to merge again.
- **Conflict**, no base kept, a text not UTF-8 or too large, or texts
  that differ by more than 2000 lines: the refusal of step 3, then the
  overwrite.

## 7. Files that are not text (bytes)

### 7.1 Opening and showing

1. `bytes_of`: the daemon reads the file into its store; its version id
   is the buffer's.
2. `OpenWindow{bytes: Bytes{id, len}}`: the buffer holds the version, clean.
3. The client draws it (`media.rs`): `Medias::shown(path, want=id)`
   fetches the version on a thread (a patch from the version shown,
   when there is one), keeps the last version read as the base for the
   next, and decodes it: PDF (`apex-pdf`), image, or "Open".

### 7.2 Changing a PDF (`Buffer::made`)

A change is kept as **what it does**, in the buffer, beside the
version of the bytes it is made on: `Made::Add(mark)` (Highlight,
Note), `Made::Set(marks)` (`%notes` put). It is an entry,
`Made{version, change, group}`, as an edit of a text is:

```
make (Highlight/Note, or Put in %notes)
  → Made: the buffer's at once: dirty, undoable, every client's, dumped
shown: each client draws the bytes held with `made` made on them (`apex-pdf`), kept
Put  → bake: those bytes pushed (a patch from the version held)
       → Bytes{new id}, `made` empty, in the last change's undo group
       → the session's Put (§7.3)
```

- No bytes are made and nothing is sent until Put. Nothing is in
  flight between a change and the log, so there is nothing to queue,
  retry or lose, and Undo is always of the last change.
- **Only a client bakes** (`pdf::with_made`). A Put that reaches the daemon
  with `made` not empty (`Putall`, `apex`) is answered with
  `ClientDo{pdfput, window}`: the client bakes and puts. With no such
  client the Put fails, saying so.
- A bake that lands on a buffer changed meanwhile is made again of
  what it holds (3 times, then said).
- Any other `Bytes` (Get, a reload) lets `made` go, as part of its
  undo step.
- `%notes` follows what is shown: rewritten whenever the version or
  `made` changes, unless typed in since it was written.

### 7.3 Put, Get and changes on disk

The text paths with versions for hashes:

- **Put**: after the bake. The daemon reads the version from its
  store, `may_write` with `files::at` (the disk's version id
  now), writes atomically, records `written`, proposes `Clean{version, id}`.
- **Get**: `Reread{version: None, read: Bytes(disk's)}`, an
  undo step of its own.
- **A change on disk**: §6.5's table, the same code; a clean buffer
  takes `Reread{version: Some(v), read: Bytes}`.
- **Undo/Redo** move between versions and changes made; the client
  fetches a version by id (normally already in its store).

### 7.4 Put over a change on disk: merge

When the buffer is stale (and the file is there), Put in the PDF or
in `%notes` merges instead of refusing (`pdf_pump`):

1. Read on a thread: **theirs** = `disk_hash`, **base** = `clean_hash`
   (both pinned in the host's store, §3).
2. `pdf::merge(base, ours, theirs)` on the marks, ours being those of
   what is shown: theirs, less the marks ours took away from base,
   plus the marks ours put on (a mark is page + words + note, counted;
   a note changed on both sides is there as each has it; with no base,
   ours that theirs lacks).
3. `Reread{Bytes(theirs)}` (as Get), then one change over it,
   `Made::Set(merged)`, then the bake and the Put as in §7.2. Undo
   once gives the disk's version alone.

No refusal first, since nothing is overwritten. A disk that changes
again before the Put is merged with again.

## 8. Conflicts at a glance

| race | text | bytes (PDF) |
|---|---|---|
| typing or another change during Put | stays dirty (`Clean` names the version written) | same |
| typing during a merged Put | told of the merge (`Disk`): stale, merges again | the bake is made again |
| disk changes, buffer clean | reloaded, middle replaced | new version shown, patched |
| disk changes, buffer dirty | stale (`Disk`); Put **merges** lines changed apart, else refuses once, then overwrites; Get reloads | stale; Put **merges** marks; Get loads the disk's (undoable) |
| disk changes again, buffer stale | `Disk` again: theirs is what is there | same |
| disk back as it was read | not stale; Put writes unasked | same |
| reload arrives after typing | lowered to `Disk` by the leader | same |
| disk changes between Put's check and its write | lost (the window is the read-then-rename; no lock) | same |
| file deleted | stale (`Disk{none}`); Put asks once | same |
| two changes made quickly | both entries, in order | same (`Made`) |
| a change made during Put | stays dirty | the bake is made again of what is held |
| Put with no client that can bake | — | fails, saying so (`pdfput`) |
| a chunk or version the host has let go | reads as blanks (said on stderr); the daemon holds every text whole and keeps again what it sends | not let go while a buffer names it (pinned) |
| not UTF-8 | shown with U+FFFD, Put to its own file refused | — (it is bytes) |

## 9. Sessions on disk

Logs live in memory only. The daemon dumps each session
(`~/.apex/sessions/`, atomically, at most every 5 s, and on stop): each
window's file and what isn't anywhere else: unsaved text, scratch
windows, the bytes version held and the changes made on it. Loading reads each file again and lays
unsaved changes over it: dirty, one Undo from the file, stale if the
file moved since. Undo history isn't kept.

## 10. Other readers and writers

- **Tools**: `ReplaceRange{version}` (refused on a version mismatch)
  and intents (`Reread`, Edit programs, run on daemon threads and
  sharing `Known` with Put).
- **The CLI and tools' files**: `Remote::read_file` / `write_file`, on
  `apex-blob:` (`apex cat`, `apex put`).
- **Pages, documents, diffs, Quick Look**: `hostfiles::read`, on
  `apex-blob:`; a page's `apexfile://` resources likewise, reloaded on
  change.

## 11. Versioning

Everything on the attach stream (messages, proposals, entries, ops and
the state they carry) is postcard, which isn't self-describing:
**any change bumps `PROTOCOL`** (`proto.rs`). The daemon says its
version first; a client of another stops with advice. Recent bumps:

| protocol | change |
|---|---|
| 89 | `file://` gone; all file bytes on `apex-blob:` |
| 90 | a buffer can hold bytes (`Buffer::bytes`, `BufferOp::Bytes`, `SetBytes`) |
| 91 | a large text as its chunks (`Text` on the wire as `Wire::Leaves`) |
| 92 | `Buffer::clean_hash` |
| 93 | stale worked out, not kept: `Buffer::stale` gone, `BufferOp::Stale` is `Disk{hash?}` |
| 94 | changes made on bytes are the buffer's: `Buffer::made`, `BufferOp::Made`, a `Rec`'s `made`/`unmade` |
| 95 | one proposal for a file read: `SetContent` and `SetBytes` are `Reread{read}` |
| 96 | `Proposal::Merged`: a text put over a change on disk, merged |
| 97 | `ClientMsg::IoAck`: the daemon's bodies on the plane are paced too, and a patch goes in pieces |

## 12. Not done

- Reload is prefix/suffix, not a diff: two separate changes in one
  file reset the views between them.
- A merge is by whole lines, and a conflict is all or nothing: no
  conflict is shown to be settled by hand; the second Put overwrites.
- Text encodings other than UTF-8 are refused, not converted.
- Put's check and write aren't atomic against another writer.
- A session in the app's own process (`HereHost`) has no one to ask
  for `pdfput`: Put in the PDF's window bakes; `Putall` does not.
- The attach snapshot carries undo history (≈770 KB for 115 KB of text
  after 100k keystrokes).
