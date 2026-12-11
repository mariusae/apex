//! Names: how a thing is written down so that it can be pointed at
//! (DESIGN.md "Names"). A reference is `NAME[:ADDRESS]`. NAME is a
//! window by its id (`%12`) or by its path, and then any faces of it
//! (`%12%conversation`, `notes.md%preview`); ADDRESS is an Edit
//! address in that body. `apex://SESSION/` in front says whose session.
//!
//! This is the one reader of a name. `parse` is pure, text to its
//! parts; `Node::resolve_name` finds the body meant -- a window's own,
//! or a face of it (`FaceRef`) -- or says which part was not found;
//! `Node::name_of` writes a body's name. What
//! takes a window by name -- the CLI, B3, `Goto`, an address of
//! another session -- goes through them.

use crate::entry::WinKind;
use crate::ids::{FaceRef, WindowId};
use crate::node::Node;

/// The scheme of a reference to a place in a session by its id.
pub const SCHEME: &str = "apex://";

/// The name of a face whose maker gave it none.
pub const LENS: &str = "lens";

/// What a name starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    /// `%N`: a window, by its id.
    Window(WindowId),
    /// A path, as written: the window showing it, or the file to open.
    Path(String),
}

/// A reference, read: `[apex://SESSION/]BASE[%face]...[:ADDRESS]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference<'a> {
    /// The session, by its id or the start of it, when the reference
    /// says one.
    pub session: Option<&'a str>,
    pub base: Base,
    /// The faces after the base, the outermost last.
    pub faces: Vec<String>,
    /// The Edit address after the name's colon, as written.
    pub address: Option<&'a str>,
}

/// What a name resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// A window: its own body, or a face of it.
    Window(FaceRef),
    /// A path no window shows: a file to open.
    File(String),
}

/// A rune an address can start with after a name's colon: acme's
/// `isaddrc`, and `@`, a section, and `'`, a mark.
pub fn starts_address(c: char) -> bool {
    crate::expand::isaddrc(c) || c == '@' || c == '\''
}

/// Is `s` a face's name: `[a-z][a-z0-9-]*`?
pub fn is_face(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase()) && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A session as an address names one: its id or the start of it, hex
/// and dashes, four or more.
fn is_session(s: &str) -> bool {
    s.len() >= 4 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A heading's words as a link's fragment names them, by GitHub's rule:
/// in lower case, each space a hyphen, and nothing kept but letters,
/// digits, hyphens and underscores. What a heading is called as a
/// section too (`notes.md%preview:@getting-started`).
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.trim().chars() {
        match c {
            ' ' => out.push('-'),
            c if c.is_alphanumeric() || matches!(c, '-' | '_') => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

/// Can `s` be written after `@` as a section's id: a letter, a digit
/// or `_`, and after it those and `.` and `-` (the Edit language's
/// rule, `apex_edit`'s parser)?
pub fn is_section_id(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_alphanumeric() || c == '_') && cs.all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The ids, each its own: the second of a name with `-1` after it, the
/// third `-2`, in their order, as a document's headings of one title
/// are told apart (`slugs`). For a provider whose names may repeat: two
/// functions of one name in a file.
pub fn distinct(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for base in ids {
        let mut name = base.clone();
        while seen.contains_key(&name) {
            let k = seen.entry(base.clone()).or_insert(0);
            *k += 1;
            name = format!("{base}-{k}");
        }
        seen.entry(name.clone()).or_insert(0);
        out.push(name);
    }
    out
}

/// The name each of a document's headings goes by, in their order:
/// each is the name it gives itself (`# Title {#name}`), in lower case,
/// or else its title; a title's is its slug (`slug`), the second of a
/// name with `-1` after it, the third `-2`, as GitHub has them.
pub fn slugs<'a>(headings: impl IntoIterator<Item = (Option<&'a str>, &'a str)>) -> Vec<String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (given, title) in headings {
        if let Some(name) = given {
            let name = name.to_lowercase();
            seen.entry(name.clone()).or_insert(0);
            out.push(name);
            continue;
        }
        let base = slug(title);
        let mut name = base.clone();
        // (a name already had, by a heading or by another's suffix)
        while seen.contains_key(&name) {
            let k = seen.entry(base.clone()).or_insert(0);
            *k += 1;
            name = format!("{base}-{k}");
        }
        seen.entry(name.clone()).or_insert(0);
        out.push(name);
    }
    out
}

/// NAME and ADDRESS apart: at the first colon an address can follow
/// (the rune after it starts one, or it ends the text), as acme reads
/// `path:addr`. A colon that ends the text gives no address.
pub fn split(text: &str) -> (&str, Option<&str>) {
    for (i, c) in text.char_indices() {
        if c != ':' {
            continue;
        }
        let rest = &text[i + 1..];
        match rest.chars().next() {
            None => return (&text[..i], None),
            Some(n) if starts_address(n) => return (&text[..i], Some(rest)),
            Some(_) => {}
        }
    }
    (text, None)
}

/// Read a reference. The trailing `%word` parts of its name are faces,
/// and what is left is `%digits`, a window, or a path. Whether a path
/// that ends in `%word` is a file of that very name is not known here:
/// `Reference::literal` is the name as written, for whoever can look
/// (`Node::resolve_name` looks among the windows).
pub fn parse(text: &str) -> Result<Reference<'_>, String> {
    let text = text.trim();
    let bad = |why: &str| Err(format!("{text}: {why}"));
    let (session, rest) = match text.strip_prefix(SCHEME) {
        Some(rest) => {
            let Some((session, place)) = rest.split_once('/') else { return bad("an address names a session and then a place") };
            if !is_session(session) {
                return bad("a session is named by its id, or the start of it");
            }
            (Some(session), place)
        }
        None => (None, text),
    };
    // the form addresses were first written in: `#N`, `#N:LINE`
    if let (Some(_), Some(old)) = (session, rest.strip_prefix('#')) {
        let (n, line) = match old.split_once(':') {
            Some((n, l)) => (n, Some(l)),
            None => (old, None),
        };
        let Ok(n) = n.parse::<u64>() else { return bad("a window is named by its number") };
        if line.is_some_and(|l| l.is_empty() || !l.chars().all(|c| c.is_ascii_digit())) {
            return bad("a line is a number");
        }
        return Ok(Reference { session, base: Base::Window(WindowId(n)), faces: Vec::new(), address: line });
    }
    let (name, address) = split(rest);
    let mut faces = Vec::new();
    let mut base = name;
    while let Some((before, face)) = base.rsplit_once('%') {
        if !is_face(face) {
            break;
        }
        faces.push(face.to_string());
        base = before;
    }
    faces.reverse();
    if base.is_empty() {
        return bad(if faces.is_empty() { "no name" } else { "a face is of a window: %N or a path comes first" });
    }
    let base = match base.strip_prefix('%') {
        Some(n) => match n.parse::<u64>() {
            Ok(n) if n_is_digits(base) => Base::Window(WindowId(n)),
            _ => return bad("a window is % and its number"),
        },
        // under the scheme a path is the host's, from its root
        None if session.is_some() => Base::Path(format!("/{base}")),
        None => Base::Path(base.to_string()),
    };
    Ok(Reference { session, base, faces, address })
}

/// `%` and digits, nothing else (`%+7` parses as a number and is no id).
fn n_is_digits(base: &str) -> bool {
    base.len() > 1 && base[1..].chars().all(|c| c.is_ascii_digit())
}

impl Reference<'_> {
    /// The name as written, faces and all, with no session and no
    /// address: `%12%conversation`, `/a/notes.md%preview`.
    pub fn name(&self) -> String {
        let mut s = match &self.base {
            Base::Window(w) => format!("%{}", w.0),
            Base::Path(p) => p.clone(),
        };
        for f in &self.faces {
            s.push('%');
            s.push_str(f);
        }
        s
    }

    /// A path's name read as a file's own, its `%word`s part of it:
    /// what is tried before they are taken for faces. None for a name
    /// that cannot be one (a window's, or a path with no faces).
    pub fn literal(&self) -> Option<String> {
        match &self.base {
            Base::Path(_) if !self.faces.is_empty() => Some(self.name()),
            _ => None,
        }
    }

    /// The reference with the file of its literal name as its base,
    /// and no faces.
    pub fn as_literal(mut self) -> Self {
        if let Some(l) = self.literal() {
            self.base = Base::Path(l);
            self.faces.clear();
        }
        self
    }

    /// The reference with its path, where its base is one, made the
    /// path `f` gives for it (absolute, from where it was written).
    pub fn rooted(mut self, f: impl Fn(&str) -> String) -> Self {
        if let Base::Path(p) = &self.base {
            self.base = Base::Path(f(p));
        }
        self
    }

    /// Can this only be a window: `%N`, or something with a face?
    pub fn is_window(&self) -> bool {
        matches!(self.base, Base::Window(_)) || !self.faces.is_empty()
    }
}

/// The range an Edit address means in `text`, whose sections are
/// `outline`'s, with the dot at `dot`: an address and nothing else. A
/// program that would do anything -- print, change, run -- is no
/// address, and is refused before it runs.
pub fn range(text: &dyn apex_edit::Text, outline: &apex_edit::Outline, dot: (usize, usize), address: &str) -> Result<(usize, usize), String> {
    let refused = || format!("{address}: not an address");
    let cmds = apex_edit::commands(address).map_err(|e| format!("{address}: {}", e.0))?;
    if cmds != ['\n'] {
        return Err(refused());
    }
    let out = apex_edit::Edit::new().run_over(text, outline, dot, None, address, &mut apex_edit::NoHost).map_err(|e| format!("{address}: {}", e.0))?;
    if !out.changes.is_empty() || !out.output.is_empty() || !out.intents.is_empty() {
        return Err(refused());
    }
    Ok(out.dot)
}

/// Does `address` read as an Edit address (whatever it would find)?
pub fn is_address(address: &str) -> bool {
    !address.trim().is_empty() && apex_edit::commands(address).is_ok_and(|c| c == ['\n'])
}

/// The token a click at `at` in `line` is on, if it could be a
/// reference with a window's name in it: from the blank before to the
/// blank after, less what brackets it or closes a sentence round it.
/// Whether it is one is `Node::reference_at`'s to say.
fn token_at(line: &[char], at: usize) -> Option<(usize, usize)> {
    let blank = |c: &char| c.is_whitespace();
    let at = at.min(line.len());
    let mut from = line[..at].iter().rposition(blank).map_or(0, |i| i + 1);
    let mut to = line[at..].iter().position(blank).map_or(line.len(), |i| at + i);
    while from < to && "([{<\"'`".contains(line[from]) {
        from += 1;
    }
    while to > from && ".,;:!?)]}>\"'`".contains(line[to - 1]) {
        to -= 1;
    }
    (from <= at && at <= to && to > from && line[from..to].contains(&'%')).then_some((from, to))
}

impl Node {
    /// The body showing `path`: the file's (or directory's) own
    /// window before a face on another (the file `apex editor` shows
    /// over a terminal), and not its errors window or its preview. A
    /// path only a page is at names nothing (the file is to be opened),
    /// though a name that is no path (a page's address) finds its page.
    pub fn at_path(&self, path: &str) -> Option<FaceRef> {
        let all = || self.state.windows.values().flat_map(|w| w.bodies().map(|(at, _)| at)).filter(|at| self.path_of(*at) == path);
        let own = |at: &FaceRef| !matches!(self.kind_of(*at), WinKind::Errors | WinKind::Output | WinKind::Page);
        let rooted = path.starts_with('/');
        all().find(|at| own(at) && at.face.is_none()).or_else(|| all().find(own)).or_else(|| all().find(|at| !rooted || self.kind_of(*at) != WinKind::Page))
    }

    /// The window showing `path` (`at_path`), whichever of its bodies.
    pub fn window_at(&self, path: &str) -> Option<WindowId> {
        self.at_path(path).map(|at| at.window)
    }

    /// The reference of what is selected in body `w`: what `Edit =@`
    /// prints there (DESIGN.md "Names"), with no newline -- the section
    /// a caret is in or that is exactly what is selected, `NAME:@ID`;
    /// else the range, as lines or as runes. A page has no text to
    /// address and is its name alone. None for a terminal, whose text
    /// and sections are its host's to say (`Server::term_edit`), and
    /// for a body that is not there.
    pub fn reference_of(&self, w: impl Into<FaceRef>) -> Option<String> {
        let w = w.into();
        let win = self.pane(w)?;
        match win.body {
            crate::entry::Body::Term(_) => None,
            crate::entry::Body::Page(_) => Some(self.name_of(w)),
            crate::entry::Body::Text(b) => {
                let text = &self.state.buffer(b).ok()?.text;
                let dot = self.selection(w.view()).unwrap_or((0, 0));
                let out = apex_edit::Edit::new().run_over(text, &self.sections(w), dot, None, "=@", &mut apex_edit::NoHost).ok()?;
                Some(out.output_string().trim_end().to_string())
            }
        }
    }

    /// The reference of the entry called `id` of body `w`'s outline:
    /// `NAME:@ID`. None where the entry is no section.
    pub fn reference_to(&self, w: impl Into<FaceRef>, id: Option<&str>) -> Option<String> {
        Some(format!("{}:@{}", self.name_of(w), id?))
    }

    /// The name of face `at`: what its maker called it, or `lens`.
    /// None for a window's own body.
    pub fn face_name(&self, at: FaceRef) -> Option<&str> {
        let f = self.face(at)?;
        Some(if is_face(&f.name) { f.name.as_str() } else { LENS })
    }

    /// The body a reference names -- a window's own, or the face's --
    /// or the path of a file no window shows; or which part of the name
    /// was not found. A path is as written: whoever knows where it was
    /// written makes it absolute first (`Reference::rooted`). A window
    /// called by the whole name, `%word`s and all, is that window.
    ///
    /// `X%face` is the topmost face of that name on X. A second face
    /// (`%12%conversation%outline`) is looked for over the first: the
    /// faces of a window are one stack, and a name may say the order it
    /// expects of them.
    pub fn resolve_name(&self, r: &Reference) -> Result<Named, String> {
        let (at, mut said) = match &r.base {
            Base::Window(w) => {
                if self.state.window(*w).is_err() {
                    return Err(format!("no window %{}", w.0));
                }
                (FaceRef::body(*w), format!("%{}", w.0))
            }
            Base::Path(p) => {
                if let Some(w) = r.literal().and_then(|l| self.at_path(&l)) {
                    return Ok(Named::Window(w));
                }
                match self.at_path(p) {
                    Some(w) => (w, p.clone()),
                    None if r.faces.is_empty() => return Ok(Named::File(p.clone())),
                    None => return Err(format!("no window {p}")),
                }
            }
        };
        let win = self.state.window(at.window).map_err(|_| format!("no window {said}"))?;
        // from the body named, up the stack
        let mut from = at.face.and_then(|f| win.faces.iter().position(|x| x.id == f)).map_or(0, |i| i + 1);
        let mut at = at;
        for face in &r.faces {
            let name = |i: usize| if is_face(&win.faces[i].name) { win.faces[i].name.as_str() } else { LENS };
            match (from..win.faces.len()).rev().find(|&i| name(i) == face) {
                Some(i) => {
                    at = FaceRef::of(win.id, win.faces[i].id);
                    from = i + 1;
                }
                None => return Err(format!("{said} has no {face} face")),
            }
            said.push('%');
            said.push_str(face);
        }
        Ok(Named::Window(at))
    }

    /// The name of body `w`, as a reference writes it: a face its
    /// window's and then its own; a saved file's or a directory's
    /// window its path, when the path reads back as this window; any
    /// other `%N`. A `WindowId` is the window's own body.
    pub fn name_of(&self, w: impl Into<FaceRef>) -> String {
        let w = w.into();
        if let Some(face) = self.face_name(w) {
            return format!("{}%{face}", self.name_of(w.window));
        }
        let path = self.path_of(w);
        let file = path.starts_with('/') && matches!(self.kind_of(w), WinKind::File | WinKind::Dir | WinKind::Media) && !self.scratch_of(w);
        // (a path with a blank in it is no word, and one that reads as
        // another thing -- a colon an address could follow, a `%word`
        // at its end -- would not come back here)
        let reads = || !path.contains(char::is_whitespace) && parse(&path).is_ok_and(|r| r.address.is_none() && r.faces.is_empty() && r.base == Base::Path(path.clone())) && !path.ends_with(':');
        if file && reads() && self.at_path(&path) == Some(w) {
            path
        } else {
            format!("%{}", w.window.0)
        }
    }

    /// Body `w`'s name by its window's number, whatever its path: `%12`,
    /// `%12%conversation`. What is written where the name must not
    /// depend on where it is read (a place to go, said in a line).
    pub fn numbered_name(&self, w: impl Into<FaceRef>) -> String {
        let w = w.into();
        match self.face_name(w) {
            Some(face) => format!("%{}%{face}", w.window.0),
            None => format!("%{}", w.window.0),
        }
    }

    /// What a reader would call body `w`, for a hint: its label, or
    /// its path's last name; a face as itself of its window ("the
    /// conversation of zsh"). Empty when it has neither.
    pub fn said_of(&self, w: impl Into<FaceRef>) -> String {
        let w = w.into();
        if let Some(face) = self.face_name(w) {
            let of = self.said_of(w.window);
            return if of.is_empty() { format!("the {face} of %{}", w.window.0) } else { format!("the {face} of {of}") };
        }
        match self.label_of(w).filter(|l| !l.trim().is_empty()) {
            Some(l) => l.trim().to_string(),
            None => self.path_of(w).trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string(),
        }
    }

    /// The reference a click at `at` in `line` is on, where it starts
    /// and ends, when it is one that only apex can follow: `%N` and
    /// what comes after it, or a path with a face that a window here
    /// has. Prose with a per cent sign in it (`100%sure`) is neither.
    /// `root` makes a path absolute from where the line is.
    pub fn reference_at(&self, line: &[char], at: usize, root: &dyn Fn(&str) -> String) -> Option<(usize, usize)> {
        let (from, to) = token_at(line, at)?;
        let token: String = line[from..to].iter().collect();
        self.is_reference(&token, root).then_some((from, to))
    }

    /// Is `text`, all of it, a reference only apex can follow
    /// (`reference_at`)?
    pub fn is_reference(&self, text: &str, root: &dyn Fn(&str) -> String) -> bool {
        match parse(text) {
            Ok(r) if r.session.is_none() => match r.base {
                Base::Window(_) => true,
                Base::Path(_) => !r.faces.is_empty() && matches!(self.resolve_name(&r.rooted(root)), Ok(Named::Window(w)) if w.face.is_some()),
            },
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(n: u64) -> Base {
        Base::Window(WindowId(n))
    }
    fn path(p: &str) -> Base {
        Base::Path(p.into())
    }
    fn faces(fs: &[&str]) -> Vec<String> {
        fs.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn every_form_of_a_reference_is_read() {
        let r = |session, base, fs: &[&str], address| Reference { session, base, faces: faces(fs), address };
        for (text, want) in [
            ("%12", r(None, win(12), &[], None)),
            ("%12:@34", r(None, win(12), &[], Some("@34"))),
            ("%12%conversation", r(None, win(12), &["conversation"], None)),
            ("%12%conversation:@3", r(None, win(12), &["conversation"], Some("@3"))),
            ("notes.md%preview:@intro", r(None, path("notes.md"), &["preview"], Some("@intro"))),
            ("src/lane.rs:120,148", r(None, path("src/lane.rs"), &[], Some("120,148"))),
            ("%12%conversation%outline", r(None, win(12), &["conversation", "outline"], None)),
            ("apex://3f2a9c1e/%12%conversation:@3", r(Some("3f2a9c1e"), win(12), &["conversation"], Some("@3"))),
            ("apex://3f2a9c1e/src/main.rs:42", r(Some("3f2a9c1e"), path("/src/main.rs"), &[], Some("42"))),
            ("apex://3f2a-9c1e/a/notes.md%preview", r(Some("3f2a-9c1e"), path("/a/notes.md"), &["preview"], None)),
            ("%12:3,5", r(None, win(12), &[], Some("3,5"))),
            ("%12:/re/", r(None, win(12), &[], Some("/re/"))),
            ("%12:#3,#9", r(None, win(12), &[], Some("#3,#9"))),
            ("%12:$", r(None, win(12), &[], Some("$"))),
            ("%12:'m3", r(None, win(12), &[], Some("'m3"))),
            ("notes.md%preview:'keep@", r(None, path("notes.md"), &["preview"], Some("'keep@"))),
            ("/a/b.c", r(None, path("/a/b.c"), &[], None)),
            // a colon nothing an address starts with follows is the name's
            ("a:b.c:12", r(None, path("a:b.c"), &[], Some("12"))),
            // and one that ends the text is dropped, as a compiler's `file:` is
            ("/a/b.c:", r(None, path("/a/b.c"), &[], None)),
        ] {
            assert_eq!(parse(text), Ok(want), "{text}");
        }
    }

    #[test]
    fn the_first_form_of_an_address_is_still_read() {
        assert_eq!(parse("apex://3f2a9c1e/#7"), Ok(Reference { session: Some("3f2a9c1e"), base: win(7), faces: vec![], address: None }));
        assert_eq!(parse("apex://3f2a9c1e/#7:12"), Ok(Reference { session: Some("3f2a9c1e"), base: win(7), faces: vec![], address: Some("12") }));
        for bad in ["apex://3f2a9c1e/#x", "apex://3f2a9c1e/#7:x", "apex://3f2a9c1e/#7:"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_is_no_reference_says_why() {
        for bad in ["", "%", "%x", "%conversation", "%12x", "%+7", "%12%", "apex://work/%1", "apex://3f/%1", "apex://3f2a9c1e", "apex://3f2a9c1e/", ":12"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse("%conversation").unwrap_err(), "%conversation: a face is of a window: %N or a path comes first");
        // a `%` and what is no face's name is the path's own
        assert_eq!(parse("a%20b.md").unwrap().base, path("a%20b.md"));
        assert_eq!(parse("a.md%Preview").unwrap().base, path("a.md%Preview"));
        assert_eq!(parse("100%").unwrap().base, path("100%"));
    }

    #[test]
    fn a_name_is_written_as_it_was_read() {
        for name in ["%12", "%12%conversation%outline", "/a/notes.md%preview"] {
            assert_eq!(parse(name).unwrap().name(), name);
        }
        let r = parse("notes.md%preview:3").unwrap();
        assert_eq!(r.literal().as_deref(), Some("notes.md%preview"));
        assert_eq!(r.clone().as_literal(), Reference { session: None, base: path("notes.md%preview"), faces: vec![], address: Some("3") });
        assert_eq!(parse("%12%preview").unwrap().literal(), None);
        assert_eq!(r.rooted(|p| format!("/d/{p}")).name(), "/d/notes.md%preview");
    }

    #[test]
    fn an_address_is_evaluated_and_a_command_is_not() {
        let t: Vec<char> = "one\ntwo\nthree\nfour\n".chars().collect();
        let none = apex_edit::Outline::none();
        let range = |dot, a: &str| range(&t, &none, dot, a);
        assert_eq!(range((0, 0), "2"), Ok((4, 8)));
        assert_eq!(range((0, 0), "2,3"), Ok((4, 14)));
        assert_eq!(range((0, 0), "/thr/"), Ok((8, 11)));
        assert_eq!(range((0, 0), "#1,#5"), Ok((1, 5)));
        assert_eq!(range((0, 0), "$"), Ok((19, 19)));
        assert_eq!(range((9, 9), "/o/"), Ok((15, 16)));
        for not in ["2d", ",p", "2a/x/", "=", ",x/o/ d", "|cat", "@2 p", "=@"] {
            assert!(range((0, 0), not).is_err(), "{not}");
            assert!(!is_address(not), "{not}");
        }
        assert!(range((0, 0), "/nowhere/").is_err());
        assert!(is_address("/nowhere/") && is_address("12,40") && !is_address(""));
        // a section, of the outline handed in
        let o = apex_edit::Outline::from_starts([(None, 1, "a".to_string(), 0, None), (Some("two".to_string()), 1, "b".to_string(), 8, None)], t.len());
        assert_eq!(super::range(&t, &o, (0, 0), "@two"), Ok((8, 19)));
        assert_eq!(super::range(&t, &o, (0, 0), "$@"), Ok((8, 19)));
        assert_eq!(super::range(&t, &o, (0, 0), "@1,@two"), Ok((0, 19)));
        assert_eq!(super::range(&t, &o, (0, 0), "@9").unwrap_err(), "@9: no section @9");
        assert_eq!(range((0, 0), "@two").unwrap_err(), "@two: no section @two");
        assert!(is_address("@two") && is_address("$@") && is_address("@/x/") && is_address("+@2"));
    }

    #[test]
    fn a_click_takes_a_reference_whole_and_not_its_brackets() {
        let line: Vec<char> = "see (%12%conversation:3,5). and 100%sure".chars().collect();
        let text = |(a, b): (usize, usize)| line[a..b].iter().collect::<String>();
        for at in [5, 9, 22, 25] {
            assert_eq!(token_at(&line, at).map(text).as_deref(), Some("%12%conversation:3,5"), "{at}");
        }
        assert_eq!(token_at(&line, 1), None);
        assert_eq!(token_at(&line, 36).map(text).as_deref(), Some("100%sure"));
    }
}
