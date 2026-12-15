//! What the server asks the leader to do. In-process the client applies
//! these immediately; over the socket they travel as messages. Either way
//! the leader lowers them into its own entries (§5 of the design).

use serde::{Deserialize, Serialize};

use apex_core::*;

/// A file as read, as a buffer of it holds it: a text and its hash, or
/// the version of its bytes (which the host's store holds whole).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Read {
    Text { text: apex_core::text::Text, hash: String },
    Bytes(apex_core::buffer::Bytes),
}

impl Read {
    /// The text `text`, as a file of it would be read.
    pub fn text(text: impl Into<apex_core::text::Text>) -> Read {
        let text = text.into();
        let hash = text.content_hash();
        Read::Text { text, hash }
    }

    /// Its name: what `Buffer::disk_hash` is for a buffer of it.
    pub fn id(&self) -> &str {
        match self {
            Read::Text { hash, .. } => hash,
            Read::Bytes(b) => &b.id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Proposal {
    /// Open a window showing a file's contents, or a directory's listing
    /// (`kind` says which): in the active column, else the column of
    /// `from`, else `col` (acme's `makenewwindow`).
    OpenWindow {
        col: ColumnId,
        from: Option<WindowId>,
        name: String,
        kind: WinKind,
        /// (a large one sent as its chunks: `apex_core::text`)
        text: apex_core::text::Text,
        hash: String,
        select_line: Option<usize>,
        /// A file that is not text: its bytes, its buffer's in place of
        /// text (`Buffer::bytes`).
        #[serde(default)]
        bytes: Option<apex_core::buffer::Bytes>,
    },
    /// A face put on `window` by `by` (`state::Face`): another body of
    /// the window, shown in its place until the face is taken away, the
    /// window goes, or `by` does. `name` is what the face is called
    /// after its window's name (`%12%conversation`), empty for `lens`.
    Face {
        window: WindowId,
        by: AttachmentId,
        body: FaceBody,
        #[serde(default)]
        name: String,
    },
    /// A face taken away, and those put on over it: what was under it
    /// shows. Not asked about, as `Del` in it would be: its tool's doing.
    Unface { face: FaceRef },
    /// The faces `by` put on gone with it (it detached).
    FacesGone { by: AttachmentId },
    /// Buffer `buffer`'s outline, `by`'s (`Buffer::outline`): its items, or
    /// none.
    Outline {
        buffer: BufferId,
        by: AttachmentId,
        items: Option<Vec<apex_core::OutlineItem>>,
        #[serde(default)]
        show: apex_core::buffer::Show,
    },
    /// Page `window`'s outline, `by`'s (`Pane::outline`): what the
    /// page says its headings are, passed on by the client showing it,
    /// each item's `at` its place among them; or none. Written only
    /// when it is another than the one there.
    ///
    /// Here and below a `window` that is a `FaceRef` is a body: a
    /// window's own (what a `WindowId` reads as), or a face of it.
    PageOutline {
        window: FaceRef,
        by: AttachmentId,
        items: Option<Vec<apex_core::OutlineItem>>,
        #[serde(default)]
        show: apex_core::buffer::Show,
    },
    /// Body `window`'s input strip made, with `text` in it, or taken
    /// away (`None`): text the user writes there, for its tool.
    Input { window: FaceRef, text: Option<String> },
    /// A window on a new, empty buffer at this path (`New path`): a
    /// file's, or scratch (a tool's window, a transcript), with a label
    /// beside the path.
    NewWindow {
        col: ColumnId,
        name: String,
        label: Option<String>,
        scratch: bool,
        /// Diagnostic (`WindowOp::Diagnostic`): made in the stash.
        #[serde(default)]
        diagnostic: bool,
    },
    /// A window of text closed and kept (`dump::Kept`, as JSON: what it
    /// leaves out the wire could not read back) made again in `col`,
    /// with what the host `found` of its file.
    WindowAgain { col: ColumnId, window: String, found: apex_core::dump::Found },
    /// A window on a terminal the server created, in directory `dir`,
    /// labelled (its command, else the host).
    TermWindow { col: ColumnId, dir: String, label: Option<String>, term: TermId },
    /// A page in `col` (ARCHITECTURE.md §5): its document a buffer of
    /// HTML or an address, fetched via the host, the client or a tool.
    OpenPage { col: ColumnId, page: apex_core::NewPage },
    /// Show another session (by id, a prefix, or label), at `window`
    /// there when given: a UI leading this one switches to it.
    Switch { session: String, window: Option<WindowId> },
    /// A page at an address went somewhere (its client says, or its tool
    /// sends it): the window's path follows.
    Navigate { window: FaceRef, url: String },
    /// A page loaded again: every client showing it fetches anew.
    Reload { window: FaceRef },
    /// A buffer page scrolled (a preview following its file's caret).
    PageScroll { window: FaceRef, scroll: Option<apex_core::Scroll> },
    /// `Put` over a file that changed on disk, where what was changed
    /// there and what was changed here are apart (`merge::merge3`): the
    /// file is now `merged`, hashing to `hash`. The buffer, if it is
    /// still at `version`, takes the disk's (`theirs`), clean, as Get
    /// gives it, and over it the merge, clean: an Undo is the file as
    /// it was there, another the text as it was here. One changed
    /// since is only told of the file (`Disk`), and merges again.
    Merged { buffer: BufferId, version: Version, theirs: Read, merged: apex_core::text::Text, hash: String },
    /// A buffer's file as it is now (`Read`), for the buffer to take,
    /// clean: unconditionally (`Get`), or only if the buffer is still at
    /// `version` (a watched file changed) -- one edited meanwhile is
    /// only told of it (`Disk`), and is stale. Get is a step to undo; a
    /// change on disk is one of a text, and of a file's bytes is none
    /// (`Buffer::follow`). One proposal, whatever a
    /// file is: a text and a file's bytes differ in how the buffer
    /// takes them, not in what is asked.
    Reread { buffer: BufferId, version: Option<Version>, read: Read },
    /// The file on disk equals the buffer at `version` (`Put`).
    /// The buffer is clean at this version, and this is what stands on
    /// disk -- `None` when nothing does, as for a window a tool writes.
    Clean { buffer: BufferId, version: Version, hash: Option<String> },
    /// Where a window is, set: a text window renamed (`Put newname`, a
    /// rename in its tag, a tool's), a terminal's directory changed.
    SetPath { window: FaceRef, path: String },
    /// Something said of a window's body by a key (`apex_core::meta`),
    /// or, with no value, taken back: its label (a terminal's title, a
    /// tool's window's name), its type, its tool's note and how that
    /// tool is started again, and whatever else anyone has to say.
    Set { window: FaceRef, key: String, value: Option<String> },
    /// How the work behind a window stands (a tool's word, a terminal
    /// program's), as OSC 7501 says a program's: at work, its handle
    /// turning; done, blocked or failed; its message beside the label.
    /// None to take it away.
    SetStatus { window: FaceRef, status: Option<apex_core::WindowStatus> },
    /// A range replaced, valid at `version`: pipe output (`select`, as
    /// acme's `|` leaves the output selected), or a tool's write, which
    /// leaves dot alone as a write to acme's `data` file does.
    ReplaceRange { select: bool, dir: Option<String>, buffer: BufferId, version: Version, q0: usize, q1: usize, text: String },
    /// Several ranges replaced at once, valid at `version`: `[q0, q1)`
    /// with its text, the ranges in the text as it stands at `version`,
    /// in order and apart. One undo step, and all or nothing: a tool
    /// writing what changed in a window it renders afresh, where one
    /// `ReplaceRange` a change would leave it half written between them.
    /// Dot is left where the edits leave it.
    Edits { buffer: BufferId, version: Version, edits: Vec<(usize, usize, String)> },
    /// An Edit program the server ran over a window's body (one with file
    /// or shell commands): its changes, in original coordinates and in
    /// application order, made as one undo step only if the body is still
    /// at `version`, and its dot. The buffer is then clean with `clean` on
    /// disk (`e`, `w` of all of it), or marked changed (`mark`: part of it
    /// written to its file). `marks` are the marks its `k`s set (a name
    /// and a range) or took away (a name), in the text it ran over: done
    /// before the changes, which move them.
    EditDone {
        window: FaceRef,
        version: Version,
        changes: Vec<(usize, usize, String)>,
        dot: (usize, usize),
        clean: Option<String>,
        mark: bool,
        #[serde(default)]
        marks: Vec<(String, Option<(usize, usize)>)>,
    },
    /// Text for `dir`'s errors window (acme's errorwin), or the session's.
    Errors { dir: Option<String>, text: String },
    /// The outcome of an exec.
    Status { ctx: ExecCtx, exec: Seq, status: ExecStatusOp },
    /// Put this text in the snarf buffer (a terminal selection's text).
    Snarf { text: String },
    /// B3 did not name a file: search the body instead; backwards for
    /// shift-B3.
    Look { ctx: ExecCtx, text: String, reverse: bool },
    /// A plumbing rule asks the UI to do something (`open` a URL, say).
    /// Only a UI can; a headless leader refuses, and the server tries the
    /// next rule.
    ClientDo { verb: String, args: String },
    /// What is on disk now (none: the file is gone), for a buffer that
    /// is not to take it: a dirty one, or one whose file went.
    Disk { buffer: BufferId, hash: Option<String> },
    // ---- from tools (the control protocol) ----
    /// As if B2 on `text` in `ctx`.
    Exec { ctx: ExecCtx, text: String },
    /// As if B2 took `text` from `from`, in `ctx`'s window: a client that
    /// does not lead the window says where its B2 was.
    ExecFrom { ctx: ExecCtx, text: String, from: Span },
    /// Run an Edit program on a window's body.
    Edit { window: FaceRef, program: String },
    Select { view: ViewId, q0: usize, q1: usize },
    /// Bring the text at `at` on screen (acme's `show`, on a program's
    /// `addr`): the window grown if it shows no lines, the view scrolled
    /// only if `at` is off it. Dot, the mouse and the back stack are left
    /// alone; a tool keeping a changed line in sight wants this, not
    /// `Goto`.
    Show { view: ViewId, at: usize },
    /// The text at `at` the first a view shows (its origin, acme's
    /// `org`): where a tool puts a window back as its face was showing it.
    Origin { view: ViewId, at: usize },
    /// A tool owns this window (`by` its attachment), or no longer does
    /// (`None`): it made it and writes it, so it is no file. Which tool
    /// that is, by name, is the attachment's, said where it is applied.
    Own { window: FaceRef, by: Option<AttachmentId> },
    /// A tool's process is behind this window (`by` its attachment), or
    /// no longer is (`None`).
    Live { window: FaceRef, by: Option<AttachmentId> },
    /// The window is a draft, the user's text (`WindowOp::Draft`), or
    /// no longer is.
    Draft { window: FaceRef, on: bool },
    /// Put in an autoindent window (acme's `trimspaces`): the file on
    /// disk is the buffer at `version` without the blanks at the ends of
    /// its lines. The leader deletes those `runs` (from the end backwards)
    /// as one undo step and marks the buffer clean at the version that
    /// leaves; a buffer that moved on meanwhile is left as it is, dirty.
    PutTrimmed { buffer: BufferId, version: Version, runs: Vec<(usize, usize)>, hash: String },
    /// Apex's own meaning of a word, performed without asking the rules:
    /// where a word a tool had claimed falls through when the tool
    /// declines it (§6.2). Never resolved again, so a tool cannot loop.
    Builtin { ctx: ExecCtx, text: String },
    /// Take the user to a place: the origin goes on the back stack; the
    /// window is opened if it must be (the leader asks the server), and
    /// selected, shown, and warped to.
    Goto { loc: Loc },
    /// A link followed in window `from` (a preview's): `Goto`, the origin
    /// that window -- a page by its window (`Node::page_loc`), so that
    /// Back returns to the page, not to the file it shows.
    Follow { loc: Loc, from: WindowId },
    /// `Back` (or `Fwd`): to the top of that stack. `from` is the window
    /// it was asked in; a page there is where it goes back (or forward)
    /// from, as its own place, not the text last selected.
    Nav {
        back: bool,
        #[serde(default)]
        from: Option<WindowId>,
    },
    /// Insert at an address, valid at `version`, leaving the selection
    /// alone (what a tool writing output at a point wants; `ReplaceRange`
    /// selects what it put, as a pipe's output is selected). With
    /// `follow`, a view whose dot sits at `at` (an empty selection, at
    /// win's output point) has it moved past the text, so typing stays
    /// after the output: win's Insert and its Select in one round trip.
    Insert { buffer: BufferId, version: Version, at: usize, text: String, follow: bool },
    /// A window was notified: not left hidden (`Node::notice`).
    Notice { window: WindowId },
    /// The window's body drawn as a document (`WindowOp::Doc`), or as
    /// its text again.
    Doc { window: FaceRef, on: bool },
    /// Text for the session's `+Recovered` window (`Node::recovered`):
    /// what a client had typed and its link dropped before the daemon
    /// had it, sent by that client once it is attached again.
    Recovered { text: String },
    /// The window's body drawn as the diff its text is
    /// (`WindowOp::Diff`), or as its text again.
    Diff { window: FaceRef, on: bool },
    /// What was asked for in `dir` (or of the session), for its output
    /// window (`Node::output`): `text`, under `title` -- what it
    /// answers, a command as it was run -- and `exit` how that ended,
    /// if it is known. Where `Errors` is what went wrong or is to be
    /// noted, and is shown in passing, this is the answer, and is put
    /// on screen.
    Output { dir: Option<String>, title: String, text: String, exit: Option<i32> },
    /// The current hit list is where this says (`apex_core::hits`): a
    /// terminal's host read a command's hits of it.
    Hits { hits: apex_core::hits::Current },
}

impl Proposal {
    /// A window's label, set; none to take it away.
    pub fn label(window: impl Into<FaceRef>, label: Option<String>) -> Proposal {
        Proposal::Set { window: window.into(), key: apex_core::meta::LABEL.into(), value: label }
    }
    /// The owning tool's note on the window (`meta::NOTE`).
    pub fn note(window: WindowId, note: Option<String>) -> Proposal {
        Proposal::Set { window: window.into(), key: apex_core::meta::NOTE.into(), value: note }
    }
    /// How the owning tool is started to serve the window again, as a
    /// session made from a dump does (`meta::START`).
    pub fn start(window: WindowId, start: Option<String>) -> Proposal {
        Proposal::Set { window: window.into(), key: apex_core::meta::START.into(), value: start }
    }
    /// A page at `url` in `col`, fetched through the host.
    pub fn open_url(col: ColumnId, url: &str) -> Proposal {
        Proposal::OpenPage { col, page: apex_core::NewPage { content: apex_core::NewContent::Url(url.to_string()), via: apex_core::Via::Host, base: String::new(), label: None } }
    }

    /// A page whose document is a buffer of HTML named `name` (the file
    /// it shows), labelled, in `col`.
    pub fn open_html(col: ColumnId, name: &str, text: &str, label: Option<String>) -> Proposal {
        Proposal::OpenPage { col, page: apex_core::NewPage { content: apex_core::NewContent::Html { name: name.to_string(), text: text.to_string() }, via: apex_core::Via::Host, base: String::new(), label } }
    }
}

/// `Goto`, the origin `from` (the place the user leaves).
fn goto_from(node: &mut Node, log: &mut Log, loc: Loc, from: Option<Loc>) -> Result<Option<WindowId>, CoreError> {
    node.append(log, Shard::Layout, Op::Layout(LayoutOp::Visit { from, to: loc.clone() }))?;
    if node.elsewhere(&loc) {
        node.switches.push(loc); // another session: a UI switches to it
        return Ok(None);
    }
    let w = node.land(log, &loc)?;
    if w.is_none() {
        node.gotos.push(loc); // the window must be opened first
    }
    Ok(w)
}

/// What a face shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FaceBody {
    /// A file, as `OpenWindow` opens one (`apex editor` run in a window,
    /// `ClientMsg::EditFace`): a view of its own, on the file's buffer if
    /// it is open already.
    File { name: String, kind: WinKind, text: apex_core::text::Text, hash: String, select_line: Option<usize> },
    /// The window's own text, seen again: another view of the buffer
    /// its own body holds (a document drawn of its source). The window
    /// is the one the face is put on, by its id: no name is looked up,
    /// a name not being one window's alone.
    Own,
    /// A page (a preview, a conversation), as `OpenPage` opens one.
    Page(apex_core::NewPage),
    /// Text of the tool's, in a scratch buffer called `name`: nothing
    /// for Del to ask about (an outline, a list to choose from).
    Scratch { name: String, text: String },
}

/// Apply a proposal through the leader. Returns the window it opened or
/// searched in, if any.
pub fn apply(node: &mut Node, log: &mut Log, p: Proposal) -> Result<Option<WindowId>, CoreError> {
    match p {
        Proposal::OpenWindow { col, from, name, kind, text, hash, select_line, bytes } => {
            if let Some(at) = node.body_at(&name, kind) {
                // acme's openfile: show it (a window with no lines grows a
                // few), and jump the mouse to the selection
                node.reveal(log, at.window)?;
                select(node, log, at, select_line)?;
                node.seltext = Some(at.view());
                node.warp = Some(Warp::Sel(at.view()));
                return Ok(Some(at.window));
            }
            let b = match bytes {
                Some(bytes) => node.create_bytes_buffer(log, &name, bytes)?,
                None => node.create_buffer_as(log, &name, text, Some(hash.clone()), kind, false)?,
            };
            let w = node.make_window(log, from, col, b)?;
            // a directory in columns to fit where it landed
            node.columnate_dir(log, b, hash)?;
            select(node, log, w.into(), select_line)?;
            node.seltext = Some(ViewId::Body(w));
            Ok(Some(w))
        }
        Proposal::Face { window, by, body, name } => {
            node.catch_up(log)?;
            match body {
                // a view of its own on the buffer open already (as Zerox
                // makes one) or a new one
                FaceBody::File { name: file, kind, text, hash, select_line } => {
                    let b = match node.body_at(&file, kind).and_then(|at| node.pane(at)).and_then(|w| w.body_buffer()) {
                        Some(b) => b,
                        None => node.create_buffer_as(log, &file, text, Some(hash), kind, false)?,
                    };
                    let at = node.face_text(log, window, &name, b, by)?;
                    select(node, log, at, select_line)?;
                    node.seltext = Some(at.view());
                }
                FaceBody::Own => {
                    let b = node.state.window(window)?.body_buffer().ok_or(CoreError::Missing("a lens on a window's own text: not a text window".into()))?;
                    let at = node.face_text(log, window, &name, b, by)?;
                    node.seltext = Some(at.view());
                }
                FaceBody::Page(page) => {
                    node.face_page(log, window, &name, page, by)?;
                }
                FaceBody::Scratch { name: file, text } => {
                    let b = node.create_buffer_as(log, &file, &text, None, WinKind::File, true)?;
                    node.face_text(log, window, &name, b, by)?;
                }
            };
            // (the window: the face it shows now is the one put on)
            Ok(Some(window))
        }
        Proposal::Unface { face } => {
            node.catch_up(log)?;
            node.take_face(log, face)?;
            Ok(None)
        }
        Proposal::Outline { buffer, by, items, show } => {
            node.catch_up(log)?;
            node.set_outline_shown(log, buffer, by, items, show)?;
            Ok(None)
        }
        Proposal::PageOutline { window, by, items, show } => {
            node.catch_up(log)?;
            node.set_page_outline_shown(log, window, by, items, show)?;
            Ok(None)
        }
        Proposal::Input { window, text } => {
            node.catch_up(log)?;
            node.set_input(log, window, text.as_deref())?;
            Ok(Some(window.window))
        }
        Proposal::FacesGone { by } => {
            node.catch_up(log)?;
            node.drop_faces_of(log, by)?;
            Ok(None)
        }
        Proposal::NewWindow { col, name, label, scratch, diagnostic } => {
            let w = node.new_window_as(log, col, &name, "", &Spec { kind: WinKind::File, scratch, label, diagnostic })?;
            // (a diagnostic one, stashed, is no place for the keys)
            if !diagnostic {
                node.seltext = Some(ViewId::Body(w));
            }
            Ok(Some(w))
        }
        Proposal::WindowAgain { col, window, mut found } => {
            node.catch_up(log)?;
            let kept = serde_json::from_str(&window).map_err(|e| CoreError::Missing(format!("a window kept, as it can be read: {e}")))?;
            let w = node.window_again(log, col, &kept, &mut found)?;
            let at = node.shown(w);
            if node.pane(at).is_some_and(|p| matches!(p.body, Body::Text(_))) {
                node.seltext = Some(at.view());
            }
            Ok(Some(w))
        }
        Proposal::TermWindow { col, dir, label, term } => {
            node.catch_up(log)?;
            let w = node.open_term_window(log, col, &dir, label, term)?;
            Ok(Some(w))
        }
        Proposal::OpenPage { col, page } => {
            node.catch_up(log)?;
            let w = node.open_page(log, col, page)?;
            Ok(Some(w))
        }
        Proposal::Navigate { window, url } => {
            node.web_navigate(log, window, &url)?;
            Ok(None)
        }
        Proposal::Reload { window } => {
            node.reload_page(log, window)?;
            Ok(None)
        }
        Proposal::PageScroll { window, scroll } => {
            node.scroll_page(log, window, scroll)?;
            Ok(None)
        }
        Proposal::Reread { buffer, version, read } => {
            let b = node.state.buffer(buffer)?;
            let id = read.id().to_string();
            if version.is_some_and(|v| v != b.version) && b.dirty() {
                if b.disk_hash.as_deref() != Some(id.as_str()) {
                    node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Disk { hash: Some(id) }))?;
                }
                return Ok(None);
            }
            match read {
                Read::Text { text, .. } => {
                    if b.bytes.is_some() {
                        return Err(CoreError::Missing(format!("buffer {buffer}: a file's bytes, not text")));
                    }
                    node.set_content(log, buffer, text)?;
                }
                Read::Bytes(bytes) => {
                    if b.bytes.is_none() {
                        return Err(CoreError::Missing(format!("buffer {buffer}: not a file's bytes")));
                    }
                    // (the version it holds, with changes made on it: without them)
                    if b.bytes.as_ref() != Some(&bytes) || !b.made.is_empty() {
                        // (a change on disk is followed; Get is a
                        // step, what it let go of to be had back)
                        if version.is_some() && !b.dirty() {
                            node.follow_bytes(log, buffer, bytes)?;
                        } else {
                            node.set_bytes(log, buffer, bytes)?;
                        }
                    }
                }
            }
            let version = node.state.buffer(buffer)?.version;
            node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(id.clone()) }))?;
            node.columnate_dir(log, buffer, id)?;
            Ok(None)
        }
        Proposal::Clean { buffer, version, hash } => {
            node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: hash }))?;
            Ok(None)
        }
        Proposal::SetPath { window, path } => {
            node.set_window_path(log, window, &path)?;
            Ok(None)
        }
        // (a label is trimmed, and an empty one is none)
        Proposal::Set { window, key, value } if key == apex_core::meta::LABEL => {
            node.set_window_label(log, window, value.as_deref())?;
            Ok(None)
        }
        Proposal::Set { window, key, value } => {
            node.set_meta(log, window, &key, value)?;
            Ok(None)
        }
        Proposal::SetStatus { window, status } => {
            node.set_window_status(log, window, status)?;
            Ok(None)
        }
        Proposal::ReplaceRange { select, dir, buffer, version, q0, q1, text } => {
            let ok = node.state.buffer(buffer).map(|b| b.version == version).unwrap_or(false);
            if ok {
                // the view to select in: the one last selected in, when it
                // is on this buffer (where the command ran, a Zerox's twin
                // or not); else a body on it -- not whichever comes first
                let views: Vec<ViewId> = node.state.buffer(buffer)?.views.keys().copied().collect();
                let view = node.seltext.filter(|v| views.contains(v)).or_else(|| views.iter().copied().find(|v| v.is_body())).or_else(|| views.first().copied());
                match (select, view) {
                    (true, Some(v)) => {
                        node.select(log, v, q0, q1)?;
                        node.replace_selection(log, v, &text)?;
                    }
                    _ => node.replace_text(log, buffer, q0, q1.saturating_sub(q0), &text)?,
                }
            } else {
                // refused, and said to be: the caller's write did not land.
                // One that names a directory (a command's pipe output) has
                // its text kept in that directory's errors window as well
                if dir.is_some() {
                    node.errors(log, dir.as_deref(), &format!("pipe output not applied: buffer changed meanwhile\n{text}"))?;
                }
                return Err(CoreError::Missing(format!("buffer {buffer} changed meanwhile: at version {}, the write was for {version}", node.state.buffer(buffer).map(|b| b.version).unwrap_or(version))));
            }
            Ok(None)
        }
        Proposal::Edits { buffer, version, edits } => {
            let b = node.state.buffer(buffer)?;
            if b.version != version {
                return Err(CoreError::Missing(format!("buffer {buffer} changed meanwhile: at version {}, the edits were for {version}", b.version)));
            }
            let len = b.text.len();
            let ordered = edits.windows(2).all(|p| p[0].1 <= p[1].0) && edits.iter().all(|(q0, q1, _)| q0 <= q1 && *q1 <= len);
            if !ordered {
                return Err(CoreError::Missing("edits out of order, overlapping or past the end".into()));
            }
            // from the end backwards, so that each range is where it was
            let runs: Vec<(usize, usize, String)> = edits.into_iter().rev().collect();
            node.replace_runs(log, buffer, &runs)?;
            Ok(None)
        }
        Proposal::EditDone { window, version, changes, dot, clean, mark, marks } => {
            let marks: Vec<apex_edit::Marking> = marks.into_iter().map(|(name, range)| apex_edit::Marking { name, range }).collect();
            node.apply_edit(log, window, version, &changes, &marks, dot, clean, mark)?;
            Ok(None)
        }
        Proposal::Errors { dir, text } => {
            node.errors(log, dir.as_deref(), &text)?;
            Ok(None)
        }
        Proposal::Output { dir, title, text, exit } => {
            node.output(log, dir.as_deref(), &title, &text, exit)?;
            Ok(None)
        }
        Proposal::Hits { hits } => {
            node.hits_in(log, hits)?;
            Ok(None)
        }
        Proposal::Recovered { text } => Ok(Some(node.recovered(log, &text)?)),
        Proposal::Snarf { text } => {
            node.append(log, apex_core::Shard::Layout, apex_core::Op::Layout(apex_core::LayoutOp::Snarf { text }))?;
            Ok(None)
        }
        Proposal::Status { ctx, exec, status } => {
            // the window may be gone (Del); the metalog is the record then
            let alive = ctx.window().is_none_or(|w| node.state.window(w).is_ok());
            if alive {
                node.append_status(log, ctx, exec, status)?;
            }
            Ok(None)
        }
        Proposal::ClientDo { verb, .. } => Err(CoreError::Missing(format!("no client here can {verb}"))),
        Proposal::Insert { buffer, version, at, text, follow } => {
            let b = node.state.buffer(buffer)?;
            if b.version != version {
                return Err(CoreError::Missing("buffer changed meanwhile".into()));
            }
            let at = at.min(b.text.len());
            let following: Vec<ViewId> = if follow { b.views.iter().filter(|(_, v)| (v.q0, v.q1) == (at, at)).map(|(id, _)| *id).collect() } else { Vec::new() };
            node.insert_text(log, buffer, at, &text)?;
            let end = at + text.chars().count();
            for v in following {
                node.select(log, v, end, end)?;
            }
            Ok(None)
        }
        Proposal::Goto { loc } => {
            let from = node.current_loc();
            goto_from(node, log, loc, from)
        }
        Proposal::Follow { loc, from } => {
            let from = node.page_loc(from).or_else(|| node.current_loc());
            goto_from(node, log, loc, from)
        }
        Proposal::Switch { session, window } => {
            node.switches.push(Loc { session: Some(session), name: window.map(|w| w.0.to_string()).unwrap_or_default(), pos: Pos::Keep });
            Ok(None)
        }
        Proposal::Nav { back, from } => node.nav(log, back, from),
        Proposal::Merged { buffer, version, theirs, merged, hash } => {
            let b = node.state.buffer(buffer)?;
            if b.version != version || b.bytes.is_some() {
                // changed while the file was written: it is the merge
                // now, which this was not made from
                node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Disk { hash: Some(hash) }))?;
                return Ok(None);
            }
            if let Read::Text { text, hash } = theirs {
                node.set_content(log, buffer, text)?;
                let version = node.state.buffer(buffer)?.version;
                node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) }))?;
            }
            node.set_content(log, buffer, merged)?;
            let version = node.state.buffer(buffer)?.version;
            node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) }))?;
            Ok(None)
        }
        Proposal::PutTrimmed { buffer, version, runs, hash } => {
            if node.state.buffer(buffer)?.version != version {
                // typed into while the file was written: what is on disk
                // is the buffer as it was then (but for the blanks), so
                // it is dirty, and made from that
                node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) }))?;
                return Ok(None);
            }
            node.delete_runs(log, buffer, &runs)?;
            let version = node.state.buffer(buffer)?.version;
            node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) }))?;
            Ok(None)
        }
        Proposal::Builtin { ctx, text } => {
            node.run_builtin(log, ctx, &text)?;
            Ok(None)
        }
        Proposal::Own { window, by } => {
            node.set_owner(log, window, by)?;
            Ok(None)
        }
        Proposal::Live { window, by } => {
            node.set_live(log, window, by)?;
            Ok(None)
        }
        Proposal::Draft { window, on } => {
            node.set_draft(log, window, on)?;
            Ok(None)
        }
        Proposal::Doc { window, on } => {
            node.set_doc(log, window, on)?;
            Ok(None)
        }
        Proposal::Diff { window, on } => {
            node.set_diff(log, window, on)?;
            Ok(None)
        }
        Proposal::Look { ctx, text, reverse } => {
            // B3 in a page's tag or a terminal's: found in the page, or the
            // terminal's history, which is what the user sees there (the
            // client finds it); seltext is not in it
            if let Some(w) = node.found_by_client(ctx) {
                node.find_in_client(w, &text, reverse);
                return Ok(None);
            }
            // acme's look3: the search runs in the body of the window B3
            // was in (`ct = &t->w->body`), its tag's too -- not in seltext,
            // which a window never selected in (`apex new`'s) is not, so the
            // look went off to whatever window was. Outside any window (the
            // top row, a column's tag) acme has nowhere to look; the text
            // last selected is somewhere
            let view = match ctx {
                ExecCtx::Window(_) | ExecCtx::Face(..) => ctx.at().map(|at| at.view()),
                ExecCtx::Column(c) => node.seltext.filter(|v| node.view_buffer(*v).is_ok()).or(Some(ViewId::ColTag(c))),
                ExecCtx::Top => node.seltext.filter(|v| node.view_buffer(*v).is_ok()).or(Some(ViewId::Top)),
            };
            if let Some(v) = view {
                if node.view_buffer(v).is_ok() && node.look_dir(log, v, &text, reverse)? {
                    // textshow grows a window with no lines; a stashed one
                    // B3 was in is being looked at in the stash's preview,
                    // and stays stashed
                    let peeked = ctx.window().is_some_and(|w| node.state.layout.is_stashed(w));
                    if let Some(w) = v.window().filter(|_| !peeked) {
                        node.reveal(log, w)?;
                    }
                    node.warp = Some(Warp::Sel(v)); // acme moves the mouse to what it found
                    // what was looked for in a window is its Look's word
                    // now: marked where else it is, ⌘G to the next
                    if let (Some(w), Some(vw)) = (ctx.window(), v.window()) {
                        if w == vw {
                            node.set_look_arg(log, w, &text)?;
                        }
                    }
                }
                return Ok(v.window());
            }
            Ok(None)
        }
        Proposal::Disk { buffer, hash } => {
            if node.state.buffer(buffer)?.disk_hash != hash {
                node.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Disk { hash }))?;
            }
            Ok(None)
        }
        Proposal::Exec { ctx, text } => exec(node, log, ctx, &text, None),
        Proposal::ExecFrom { ctx, text, from } => exec(node, log, ctx, &text, Some(from)),
        // the Edit command's, whatever asked: its output and its warnings
        // to the errors window, a file or pipe command refused -- one
        // meaning, however it arrives
        Proposal::Edit { window, program } => match node.exec(log, window.ctx(), &format!("Edit {program}"))? {
            Executed::Failed(_, reason) => Err(CoreError::Missing(reason)),
            _ => Ok(Some(window.window)),
        },
        Proposal::Select { view, q0, q1 } => {
            // a program moving dot (win's, after its output) is not a
            // look into the window: no scrolling to it, no focus
            node.select(log, view, q0, q1)?;
            Ok(None)
        }
        Proposal::Notice { window } => {
            node.notice(log, window)?;
            Ok(None)
        }
        Proposal::Origin { view, at } => {
            let b = node.view_buffer(view)?;
            let t = &node.state.buffer(b)?.text;
            // at a line's start, as an origin always is
            let at = t.line_start(t.line_of(at.min(t.len())));
            node.set_origin(log, view, at)?;
            // (not a window opened or gone to: a UI shows such a window
            // and brings its dot into view, which would take it from the
            // very place this puts it)
            Ok(None)
        }
        Proposal::Show { view, at } => {
            let b = node.view_buffer(view)?;
            let at = at.min(node.state.buffer(b)?.text.len());
            if let Some(w) = view.window() {
                node.reveal(log, w)?;
            }
            node.shows.push((view, at));
            Ok(view.window())
        }
    }
}

fn select(node: &mut Node, log: &mut Log, w: FaceRef, line: Option<usize>) -> Result<(), CoreError> {
    // a file shown as itself: its page `n`, as the client shows it
    if node.is_bytes(w) {
        if let Some(n) = line.and_then(|n| apex_core::node::page_of(&Pos::Line(n))) {
            node.scroll_page(log, w, Some(Scroll::Line(n)))?;
        }
        return Ok(());
    }
    if let Some(n) = line {
        let b = node.view_buffer(w.view())?;
        if let Some((s, e)) = node.state.buffer(b)?.text.line_range(n.saturating_sub(1)) {
            let len = node.state.buffer(b)?.text.len();
            node.select(log, w.view(), s, (e + 1).min(len))?;
        }
    }
    Ok(())
}

/// `Exec` and `ExecFrom`: run as B2 would, the window it was in, if any,
/// what it shows.
fn exec(node: &mut Node, log: &mut Log, ctx: ExecCtx, text: &str, from: Option<Span>) -> Result<Option<WindowId>, CoreError> {
    match node.exec_from(log, ctx, text, from)? {
        Executed::Failed(_, reason) => Err(CoreError::Missing(reason)),
        // not a stashed window: one the command put away (`Stash`),
        // or one worked in in the stash's preview
        _ if ctx.window().is_some_and(|w| node.state.layout.is_stashed(w)) => Ok(None),
        _ => Ok(ctx.window()),
    }
}
