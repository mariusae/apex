//! B3 on a window's name: `%12`, a face of a window, either with an
//! address, is gone to by apex itself, as an `apex://` address is; a
//! path is still the rules'.

use apex_core::*;
use apex_server::{PlumbReq, PlumbStep, Proposal, Server};

struct Made {
    log: Log,
    node: Node,
    server: Server,
    notes: WindowId,
    term: WindowId,
    conversation: FaceRef,
    dir: std::path::PathBuf,
}

fn made(tag: &str) -> Made {
    let dir = std::env::temp_dir().join(format!("apex-names-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "test");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let (mut server, _rx) = Server::new(&log);
    server.install_default_rules(&mut log);
    node.catch_up(&log).unwrap();
    let notes = node.new_window(&mut log, col, &dir.join("notes").display().to_string(), "").unwrap();
    let term = node.new_window(&mut log, col, "", "one\ntwo\nthree\nfour\n").unwrap();
    let cb = node.create_buffer_as(&mut log, &format!("{}/", dir.display()), "alpha\nbeta\ngamma\n", None, WinKind::File, true).unwrap();
    let conversation = node.face_text(&mut log, term, "conversation", cb, AttachmentId(7)).unwrap();
    node.set_window_label(&mut log, term, Some("zsh".into())).unwrap();
    Made { log, node, server, notes, term, conversation, dir }
}

impl Made {
    fn req(&self, text: &str, dry: bool) -> PlumbReq {
        PlumbReq { ctx: ExecCtx::Window(self.notes), text: text.into(), dir: None, verb: "plumb".into(), edit_only: false, dry, exec: None, at: None, sel: None, alt: None, reverse: false, word: None }
    }
    /// Where plumbing `text` goes: the place of its `Goto`.
    fn goes(&mut self, text: &str) -> Result<Loc, String> {
        let req = self.req(text, false);
        match self.server.plumb_start(&self.node, req).1 {
            PlumbStep::Done(props) => props.into_iter().find_map(|p| if let Proposal::Goto { loc } = p { Some(loc) } else { None }).ok_or_else(|| "no Goto".to_string()),
            PlumbStep::Refused { why, .. } => Err(why),
            other => Err(format!("{other:?}")),
        }
    }
    /// What a dry run of plumbing `text` says last.
    fn would(&mut self, text: &str) -> String {
        let req = self.req(text, true);
        match self.server.plumb_start(&self.node, req).1 {
            PlumbStep::Trace(lines) => lines.last().cloned().unwrap_or_default(),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_windows_name_is_gone_to_with_its_address_selected() {
    let mut m = made("goto");
    let t = m.term.0;
    // the window by its number, at lines: landed on, the lines selected
    let loc = m.goes(&format!("%{t}:2,3")).unwrap();
    assert_eq!(loc, Loc { session: None, name: format!("%{t}"), pos: Pos::Addr("2,3".into()) });
    apex_server::perform(&mut m.node, &mut m.log, vec![Proposal::Goto { loc }]).unwrap();
    assert_eq!(m.node.selection(ViewId::Body(m.term)).unwrap(), (4, 14));
    // its face, at a pattern: the face, by the window's number and its
    // own name (it has no number), and the match selected in it
    let loc = m.goes(&format!("%{t}%conversation:/gam/")).unwrap();
    assert_eq!(loc.name, format!("%{t}%conversation"));
    apex_server::perform(&mut m.node, &mut m.log, vec![Proposal::Goto { loc }]).unwrap();
    assert_eq!(m.node.selection(m.conversation.view()).unwrap(), (11, 14));
    assert_eq!(m.node.selection(ViewId::Body(m.term)).unwrap(), (4, 14), "the terminal's own dot is where it was");
    // a line alone and a character are the positions they always were
    assert_eq!(m.goes(&format!("%{t}:3")).unwrap().pos, Pos::Line(3));
    assert_eq!(m.goes(&format!("%{t}:#5")).unwrap().pos, Pos::Chars(5, 5));
    assert_eq!(m.goes(&format!("%{t}")).unwrap().pos, Pos::Keep);
    let _ = std::fs::remove_dir_all(&m.dir);
}

#[test]
fn a_dry_run_says_which_window_and_what_is_not_found() {
    let mut m = made("dry");
    let t = m.term.0;
    assert_eq!(m.would(&format!("%{t}:2,3")), format!("apex: would go to %{t}:2,3 (zsh)"));
    assert_eq!(m.would(&format!("%{t}%conversation")), format!("apex: would go to %{t}%conversation (the conversation of zsh)"));
    assert_eq!(m.would("%9999"), "apex: no window %9999");
    assert_eq!(m.would(&format!("%{t}%preview:3")), format!("apex: %{t} has no preview face"));
    // and plumbed in earnest, it is refused with the same words
    assert_eq!(m.goes("%9999:3"), Err("no window %9999".into()));
    assert_eq!(m.goes(&format!("%{t}%preview")), Err(format!("%{t} has no preview face")));
    let _ = std::fs::remove_dir_all(&m.dir);
}

#[test]
fn a_click_on_a_name_takes_all_of_it() {
    let mut m = made("click");
    let t = m.term.0;
    let text = format!("see (%{t}%conversation:2), and 100%sure\n");
    let col = m.node.state.layout.cols[0].id;
    let w = m.node.new_window(&mut m.log, col, &m.dir.join("read").display().to_string(), &text).unwrap();
    let b = m.node.state.window(w).unwrap().body_buffer().unwrap();
    for q in [5, 8, 20, 6 + format!("%{t}%conversation:2").len() - 1] {
        let at = Span { buffer: b, q0: q, q1: q };
        let req = PlumbReq { ctx: ExecCtx::Window(w), at: Some(at), ..m.req("", true) };
        match m.server.plumb_start(&m.node, req).1 {
            PlumbStep::Trace(lines) => assert_eq!(lines.last().map(String::as_str), Some(&*format!("apex: would go to %{t}%conversation:2 (the conversation of zsh)")), "at {q}: {lines:?}"),
            other => panic!("{other:?}"),
        }
    }
    // prose with a per cent sign in it is a word, looked for as ever
    let q = text.find("100").unwrap() + 5;
    let req = PlumbReq { ctx: ExecCtx::Window(w), at: Some(Span { buffer: b, q0: q, q1: q }), ..m.req("", true) };
    match m.server.plumb_start(&m.node, req).1 {
        PlumbStep::Trace(lines) => assert_eq!(lines.last().map(String::as_str), Some("no rule: Look"), "{lines:?}"),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(&m.dir);
}

#[test]
fn a_path_with_a_face_is_its_face_unless_a_file_is_called_that() {
    let mut m = made("literal");
    let notes = m.dir.join("notes").display().to_string();
    std::fs::write(&notes, "n\n").unwrap();
    let nb = m.node.state.window(m.notes).unwrap().body_buffer().unwrap();
    let preview = m.node.face_text(&mut m.log, m.notes, "preview", nb, AttachmentId(7)).unwrap();
    // by its path, relative to where it is written, and whole
    assert_eq!(m.goes("notes%preview:1").unwrap(), Loc { session: None, name: format!("%{}%preview", m.notes.0), pos: Pos::Line(1) });
    assert_eq!(m.goes(&format!("{notes}%preview")).unwrap().name, format!("%{}%preview", m.notes.0));
    assert_eq!(m.node.named(&format!("%{}%preview", m.notes.0)), Some(preview));
    assert_eq!(m.goes("notes%outline"), Err(format!("{notes} has no outline face")));
    // a file of that very name: the file, by the rules, as any path is
    std::fs::write(format!("{notes}%preview"), "odd\n").unwrap();
    assert_eq!(m.goes("notes%preview:1").unwrap(), Loc { session: None, name: format!("{notes}%preview"), pos: Pos::Line(1) });
    // and a path with no face is not apex's to take from the rules
    assert_eq!(m.goes("notes:1").unwrap().name, notes);
    let _ = std::fs::remove_dir_all(&m.dir);
}
