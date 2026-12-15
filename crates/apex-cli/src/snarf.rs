//! `apex snarf` and `apex paste`: Snarf and Paste from a shell, on any
//! host the session is on.
//!
//! There are two places. The snarf buffer is the session's: text, there
//! for whatever is on the session. The clipboard is the app's, a Mac's,
//! and what ⌘V pastes. `snarf` puts text in both, as ⌘C does. `paste`
//! has what ⌘V would: the clipboard of the app the user is at, read
//! through the daemon (`clip`), which is wherever they are and not where
//! this runs. It is refused when no one is at a key; it does not then
//! fall back on the snarf buffer, which may hold something else, but
//! says how to ask for that (`-snarf`).

use super::*;
use crate::clip::{infer, want_of, Clip};

fn clipboard(ctx: &Ctx) -> Result<clip::Daemon, String> {
    clip::Daemon::connect(&ctx.socket, &ctx.session, "apex-cli")
}

/// The text `spec` is of: the selection of a window, or what a whole
/// reference names. With `refer`, a reference to it instead.
fn named(c: &mut Remote, spec: &str, refer: bool) -> Result<String, String> {
    let (w, addr) = find_reference(c, spec)?;
    let name = c.node.name_of(w);
    if is_term(c, w) {
        // (its selection is each app's own, and its text its host's)
        let a = addr.ok_or(format!("{name}: a terminal's selection is its app's, not the session's: say which part ({name}:$@ is the last command)"))?;
        let said = c.term_edit(w.window, &format!("{a} {}", if refer { "=@" } else { "p" }), TIMEOUT)?;
        return Ok(if refer { said.trim_end().to_string() } else { said });
    }
    let b = c.node.pane(w).and_then(|x| x.body_buffer());
    let Some(b) = b else {
        return if refer && addr.is_none() { Ok(name) } else { Err(format!("{name}: a page's text is not read")) };
    };
    let (q0, q1) = match &addr {
        Some(a) => address_range(c, w, a)?,
        None => c.node.selection(w.view()).map_err(|e| e.to_string())?,
    };
    let text = &c.node.state.buffer(b).map_err(|e| e.to_string())?.text;
    if refer {
        let path = c.node.name_of(w);
        let out = apex_edit::Edit::new().run_over(text, &c.node.sections(w), (q0, q1), Some(&path), "=@", &mut apex_edit::NoHost).map_err(|e| e.to_string())?;
        return Ok(out.output_string().trim_end().to_string());
    }
    if q0 == q1 {
        return Err(match addr {
            Some(a) => format!("{name}:{a}: no text there"),
            None => format!("{name}: nothing is selected"),
        });
    }
    Ok(text.slice(q0, q1))
}

pub fn snarf(ctx: &Ctx, p: &Parsed) -> R {
    let append = p.is("a");
    let bytes = match p.args.as_slice() {
        [] if p.is("ref") => return Err("usage".into()),
        [] => {
            if std::io::stdin().is_terminal() {
                return Err("usage".into());
            }
            let mut b = Vec::new();
            std::io::stdin().read_to_end(&mut b).map_err(|e| e.to_string())?;
            b
        }
        [spec] => named(&mut tool(ctx)?, spec, p.is("ref"))?.into_bytes(),
        _ => return Err("usage".into()),
    };
    // (a command that printed nothing takes nothing away)
    if bytes.is_empty() {
        return Err("nothing to snarf; what was there still is".into());
    }
    let want = infer(&bytes);
    if want != "text" {
        if append {
            return Err(format!("{want}: an image is not added to text"));
        }
        return clipboard(ctx)?.put(want, &bytes);
    }
    let text = String::from_utf8(bytes).map_err(|_| "not text, nor a PNG or a JPEG")?;
    let mut c = tool(ctx)?;
    let text = if append { c.node.state.layout.snarf.clone() + &text } else { text };
    // the daemon puts it on the clipboard of every app on the session
    c.propose(Proposal::Snarf { text }, TIMEOUT)?;
    Ok(())
}

pub fn paste(ctx: &Ctx, p: &Parsed) -> R {
    let own = p.is("snarf");
    if own && (p.is("types") || p.get("type").is_some()) {
        return Err("the snarf buffer is text: -snarf takes no -type and no -types".into());
    }
    if p.is("types") {
        if !p.args.is_empty() {
            return Err("usage".into());
        }
        for t in clipboard(ctx)?.targets()? {
            println!("{t}");
        }
        return Ok(());
    }
    let want = match p.get("type") {
        None | Some("text") => "text",
        Some(t) => want_of(t).ok_or(format!("-type={t}: text, image/png or image/jpeg"))?,
    };
    let bytes = if own {
        tool(ctx)?.node.state.layout.snarf.clone().into_bytes()
    } else {
        let mut clip = clipboard(ctx)?;
        match clip.get(want)? {
            Some(b) => b,
            None => {
                let there = clip.targets()?;
                return Err(match there.is_empty() {
                    true => "nothing is copied".into(),
                    false => format!("no {want} is copied; there is {} (-type={})", there.join(" and "), there[0]),
                });
            }
        }
    };
    match p.args.as_slice() {
        [] => {
            let mut out = std::io::stdout().lock();
            // (whoever reads it may have had enough: `| head`)
            let _ = out.write_all(&bytes).and_then(|_| out.flush());
            Ok(())
        }
        [spec] => {
            if want != "text" {
                return Err(format!("{want}: an image is not pasted into a window"));
            }
            into(&mut tool(ctx)?, spec, String::from_utf8_lossy(&bytes).into_owned())
        }
        _ => Err("usage".into()),
    }
}

/// `text` pasted in what `spec` names: over a window's selection, or
/// what an address means; in a terminal, as ⌘V pastes there.
fn into(c: &mut Remote, spec: &str, text: String) -> R {
    let (w, addr) = find_reference(c, spec)?;
    let name = c.node.name_of(w);
    if let Some(Body::Term(term)) = c.node.pane(w).map(|x| x.body) {
        if addr.is_some() {
            return Err(format!("{name}: a terminal is pasted into where its program is, not at an address"));
        }
        c.send(&ClientMsg::TermPaste { term, text });
        // give the daemon a moment to take it before we hang up
        let _ = c.step(Duration::from_millis(50));
        return Ok(());
    }
    let b = c.node.pane(w).and_then(|x| x.body_buffer()).ok_or(format!("{name}: a page is not pasted into"))?;
    let (q0, q1) = match addr {
        Some(a) => address_range(c, w, &a)?,
        None => c.node.selection(w.view()).map_err(|e| e.to_string())?,
    };
    let version = c.node.state.buffer(b).map_err(|e| e.to_string())?.version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0, q1, text }, TIMEOUT)?;
    Ok(())
}
