//! acme's B3 expansion (look.c: `expand`, `expandfile`), one for one:
//! from the point clicked, a file name with an address after its colon
//! when such a file exists, else the word; a sweep or selection is
//! taken as it is, still read for a name and address.

use crate::node::acme_isalnum;
use crate::text::Text;

/// acme's `isfilec`: alnum and `.-+/:@`; and `~`, so that `~/x` (and a
/// backup's `x~`) is a name. Whether it is a file, and where, is
/// plumbing's to say (`is_file`): nothing here expands it.
pub fn isfilec(c: char) -> bool {
    acme_isalnum(c) || ".-+/:@~".contains(c)
}

/// acme's `isaddrc` (addr.c).
pub fn isaddrc(c: char) -> bool {
    "0123456789+-/$.#,;?".contains(c)
}

/// A rune an address after a name's colon can start with: acme's
/// `isaddrc`, and the sigils of apex's own addresses, `@` (a section)
/// and `'` (a mark), so that `notes.md:@intro` and `notes.md:'m3` are a
/// file and its address as `notes.md:12` is.
fn starts_addr(c: char) -> bool {
    isaddrc(c) || c == '@' || c == '\''
}

/// A rune of a section's id or a mark's name (`apex_edit::is_id`).
fn isidc(c: char) -> bool {
    c.is_alphanumeric() || "._-".contains(c)
}

/// acme's `isregexc` (addr.c).
pub fn isregexc(c: char) -> bool {
    acme_isalnum(c) || "^+-.*?#,;[]()$".contains(c)
}

/// What B3 took: the text `[q0, q1)`, and, when it names a file, the
/// name as written (empty for the window's own file, `:12` alone) with
/// the address text after its colon (empty when none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub q0: usize,
    pub q1: usize,
    pub file: Option<(String, String)>,
}

/// `expand`: `q0 == q1` is a click (the text around it is read); a
/// range is a sweep or selection. `is_file(name)` says whether the name,
/// as written, is a file here (a window's name, or one on disk relative
/// to the window's directory). `None` when nothing is there.
pub fn expand(t: &Text, q0: usize, q1: usize, is_file: &dyn Fn(&str) -> bool) -> Option<Expansion> {
    if let Some(e) = expandfile(t, q0, q1, is_file) {
        return Some(e);
    }
    let (mut q0, mut q1) = (q0, q1);
    if q0 == q1 {
        while q1 < t.len() && acme_isalnum(t.char_at(q1)) {
            q1 += 1;
        }
        while q0 > 0 && acme_isalnum(t.char_at(q0 - 1)) {
            q0 -= 1;
        }
    }
    (q1 > q0).then_some(Expansion { q0, q1, file: None })
}

/// A manual page's name around `at` in `line` (char offsets): `cat(1)`,
/// `printf(3)`, `git-log(1)`, `keyboard(7)` -- a name, then its section
/// (a digit, and letters or digits after it) in parentheses -- as
/// plan9port's plumbing rules read them; where it starts and ends. A
/// click anywhere in it takes it all: B3 on a reference to a page.
pub fn man_ref_at(line: &[char], at: usize) -> Option<(usize, usize)> {
    let name_c = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '+');
    for (open, _) in line.iter().enumerate().filter(|(_, c)| **c == '(') {
        let mut start = open;
        while start > 0 && name_c(line[start - 1]) {
            start -= 1;
        }
        // a name to it, and not one that is all punctuation
        if start == open || !line[start..open].iter().any(|c| c.is_alphanumeric()) {
            continue;
        }
        let mut k = open + 1;
        if !line.get(k).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        while line.get(k).is_some_and(|c| c.is_ascii_alphanumeric()) {
            k += 1;
        }
        if line.get(k) != Some(&')') {
            continue;
        }
        let end = k + 1;
        if (start..end).contains(&at) {
            return Some((start, end));
        }
    }
    None
}

fn has_at(t: &Text, at: isize, s: &str) -> bool {
    if at < 0 {
        return false;
    }
    let at = at as usize;
    s.chars().enumerate().all(|(i, c)| at + i < t.len() && t.char_at(at + i) == c)
}

/// `expandfile`: a URL is taken whole; a file name (with its address
/// text after the colon) when the name is a file; else nothing.
fn expandfile(t: &Text, q0: usize, q1: usize, is_file: &dyn Fn(&str) -> bool) -> Option<Expansion> {
    let nc = t.len();
    let (mut q0, mut q1) = (q0.min(nc), q1.min(nc));
    let mut amax = q1;
    if q1 == q0 {
        let mut colon: Option<usize> = None;
        while q1 < nc && isfilec(t.char_at(q1)) {
            if t.char_at(q1) == ':' && !has_at(t, q1 as isize - 4, "http://") && !has_at(t, q1 as isize - 5, "https://") {
                colon = Some(q1);
                break;
            }
            q1 += 1;
        }
        while q0 > 0 && {
            let c = t.char_at(q0 - 1);
            // (and a mark's quote where it starts an address, `x:'m3`)
            isfilec(c) || isaddrc(c) || isregexc(c) || (c == '\'' && q0 >= 2 && t.char_at(q0 - 2) == ':')
        } {
            q0 -= 1;
            if colon.is_none() && t.char_at(q0) == ':' && !has_at(t, q0 as isize - 4, "http://") && !has_at(t, q0 as isize - 5, "https://") {
                colon = Some(q0);
            }
        }
        // if it looks like it might begin file: , consume address chars
        // after : ; otherwise terminate expansion at :
        if let Some(c) = colon {
            q1 = c;
            if c + 1 < nc && starts_addr(t.char_at(c + 1)) {
                q1 = c + 1;
                while q1 < nc && (starts_addr(t.char_at(q1)) || isidc(t.char_at(q1))) {
                    q1 += 1;
                }
                // (what closes a sentence is not the id's)
                while q1 > c + 2 && ".,;?".contains(t.char_at(q1 - 1)) && !isaddrc(t.char_at(c + 1)) {
                    q1 -= 1;
                }
            }
        }
        if q1 > q0 {
            match colon {
                Some(c) => {
                    // stop at white space
                    amax = c + 1;
                    while amax < nc && !matches!(t.char_at(amax), ' ' | '\t' | '\n') {
                        amax += 1;
                    }
                }
                None => amax = nc,
            }
        }
    }
    let mut amin = amax;
    let n = q1 - q0;
    if n == 0 {
        return None;
    }
    let r: Vec<char> = t.slice(q0, q1).chars().collect();
    let s: String = r.iter().collect();
    // is it a URL? http:// and https:// are taken whole
    if s.starts_with("http://") || s.starts_with("https://") {
        // avoid capturing end-of-sentence punctuation
        let q1 = if r[n - 1] == '.' { q1 - 1 } else { q1 };
        return Some(Expansion { q0, q1, file: None });
    }
    // first, does it have bad chars?
    let mut nname: Option<usize> = None;
    for (i, &c) in r.iter().enumerate() {
        if c == ':' && nname.is_none() {
            if q0 + i + 1 < nc && (i == n - 1 || starts_addr(t.char_at(q0 + i + 1))) {
                amin = q0 + i;
            } else {
                return None;
            }
            nname = Some(i);
        }
    }
    let nname = nname.unwrap_or(n);
    if r[..nname].iter().any(|&c| !isfilec(c) && c != ' ') {
        return None;
    }
    let name: String = r[..nname].iter().collect();
    // (acme turns <name> into an include file's name here; not done)
    if amin != q0 && !is_file(&name) {
        return None;
    }
    // Isfile: the address is what follows the colon, up to white space
    let mut addr = if amin < amax { t.slice(amin + 1, amax) } else { String::new() };
    // a section or a mark is named by an id, which what closes a
    // sentence round it is no part of
    if addr.starts_with(['@', '\'']) {
        let n = addr.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'', '`']).len();
        addr.truncate(n.max(1));
    }
    Some(Expansion { q0, q1, file: Some((name, addr)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files<'a>(names: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |n| names.contains(&n)
    }

    #[test]
    fn a_click_anywhere_in_a_name_with_an_address_takes_it_all() {
        let t = Text::new("see plan9port/CHANGES:123:1 there\n");
        let f = files(&["plan9port/CHANGES"]);
        // on the directory, on the file, on the number: the same file
        // and address (the text runs to the first colon right of the
        // pointer, then over address characters, as acme's does)
        for (q, text) in [(5, "plan9port/CHANGES:123"), (15, "plan9port/CHANGES:123"), (23, "plan9port/CHANGES:123:1")] {
            let e = expand(&t, q, q, &f).unwrap();
            assert_eq!(t.slice(e.q0, e.q1), text, "at {q}");
            assert_eq!(e.file, Some(("plan9port/CHANGES".into(), "123:1".into())));
        }
        // no such file: the word under the pointer
        let none = files(&[]);
        let e = expand(&t, 5, 5, &none).unwrap();
        assert_eq!(t.slice(e.q0, e.q1), "plan9port");
        assert_eq!(e.file, None);
        let e = expand(&t, 15, 15, &none).unwrap();
        assert_eq!(t.slice(e.q0, e.q1), "CHANGES");
    }

    #[test]
    fn a_section_and_a_mark_after_a_name_are_its_address() {
        let t = Text::new("see notes.md:'m3. and notes.md:@intro, then notes.md:'keep@\n");
        let f = files(&["notes.md"]);
        let at = |needle: &str| t.to_string().find(needle).unwrap();
        // a click on the name, and on the address: the file and the mark,
        // the sentence's full stop left out
        for q in [at("notes.md:'m3") + 2, at("'m3") + 2] {
            let e = expand(&t, q, q, &f).unwrap();
            assert_eq!(t.slice(e.q0, e.q1), "notes.md:'m3");
            assert_eq!(e.file, Some(("notes.md".into(), "'m3".into())));
        }
        let q = at("notes.md:@intro") + 2;
        let e = expand(&t, q, q, &f).unwrap();
        assert_eq!(t.slice(e.q0, e.q1), "notes.md:@intro");
        assert_eq!(e.file, Some(("notes.md".into(), "@intro".into())));
        let q = at("notes.md:'keep@") + 2;
        assert_eq!(expand(&t, q, q, &f).unwrap().file, Some(("notes.md".into(), "'keep@".into())));
        // swept, and given as text (`apex plumb`): the same
        let t = Text::new("notes.md:'m3");
        assert_eq!(expand(&t, 0, t.len(), &f).unwrap().file, Some(("notes.md".into(), "'m3".into())));
        // a line's address is read as it was, its full stop and all
        let t = Text::new("notes.md:12.");
        assert_eq!(expand(&t, 2, 2, &f).unwrap().file, Some(("notes.md".into(), "12.".into())));
    }

    #[test]
    fn a_click_in_a_manual_page_reference_takes_it_all() {
        let line: Vec<char> = "see cat(1), git-log(1) and printf(3p).".chars().collect();
        let at = |s: &str| line.iter().collect::<String>().find(s).unwrap();
        let got = |q: usize| super::man_ref_at(&line, q).map(|(a, b)| line[a..b].iter().collect::<String>());
        assert_eq!(got(at("cat")).as_deref(), Some("cat(1)"));
        assert_eq!(got(at("(1)") + 1).as_deref(), Some("cat(1)"), "in its section too");
        assert_eq!(got(at("git-log") + 4).as_deref(), Some("git-log(1)"));
        assert_eq!(got(at("printf")).as_deref(), Some("printf(3p)"));
        assert_eq!(got(at("see")), None);
        let none: Vec<char> = "f(x) and g() and (1)".chars().collect();
        assert!((0..none.len()).all(|q| super::man_ref_at(&none, q).is_none()), "no section, or no name: none");
    }

    #[test]
    fn addresses_urls_and_words() {
        let f = files(&["x.go", "/tmp/a b"]);
        // an address alone is the window's own file
        let t = Text::new("at :12 now\n");
        let e = expand(&t, 4, 4, &f).unwrap();
        assert_eq!((t.slice(e.q0, e.q1), e.file), (":12".into(), Some(("".into(), "12".into()))));
        // a name without an address
        let t = Text::new("x.go, then\n");
        let e = expand(&t, 1, 1, &f).unwrap();
        assert_eq!((t.slice(e.q0, e.q1), e.file), ("x.go".into(), Some(("x.go".into(), "".into()))));
        // a URL, whole, without a final period; the scheme's colon is no
        // address (a later colon ends it, as in acme)
        let t = Text::new("go to https://example.com/a-b. now\n");
        for q in [7, 10, 27] {
            let e = expand(&t, q, q, &f).unwrap();
            assert_eq!((t.slice(e.q0, e.q1), e.file), ("https://example.com/a-b".into(), None), "at {q}");
        }
        // a selection is taken as it is, but read for a name
        let t = Text::new("x.go:3 y\n");
        let e = expand(&t, 0, 6, &f).unwrap();
        assert_eq!((e.q0, e.q1, e.file), (0, 6, Some(("x.go".into(), "3".into()))));
        // (a longer selection still names the file; the address parser
        // stops after the 3, as acme's does)
        let e = expand(&t, 0, 8, &f).unwrap();
        assert_eq!((e.q0, e.q1, e.file), (0, 8, Some(("x.go".into(), "3 y".into()))));
        // a name from ~ is one, whatever the plumbing then makes of it;
        // a line range is address text, as acme's address characters have it
        let f = files(&["~/src/x/main.rs"]);
        let t = Text::new("Read ~/src/x/main.rs:1-130 now\n");
        for q in [5, 12, 22] {
            let e = expand(&t, q, q, &f).unwrap();
            assert_eq!((t.slice(e.q0, e.q1), e.file), ("~/src/x/main.rs:1-130".into(), Some(("~/src/x/main.rs".into(), "1-130".into()))), "at {q}");
        }
        let f = files(&["x.go", "/tmp/a b"]);
        // a colon followed by anything but an address character is no file
        let t = Text::new("x.go:y\n");
        assert_eq!(expand(&t, 0, 6, &f).unwrap().file, None);
        // nothing at a blank
        let t = Text::new("a  b\n");
        assert_eq!(expand(&t, 2, 2, &f), None);
    }
}
