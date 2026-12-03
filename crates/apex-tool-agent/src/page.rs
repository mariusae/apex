//! An agent's conversation as a document (`Doc`: markdown, which apex
//! draws; DESIGN.md "Documents"), for its lens; and the page: the last
//! exchange an agent finished, rendered as
//! apex-acp's `Preview` renders its own -- what was asked, quoted as
//! markdown quotes it, and then the answer, through the converter the
//! session names for markdown (`Preview.md`, `apex md` unless a setting
//! says otherwise), so a page here looks like every other preview.

use std::path::Path;

use apex_tool::Tool;

use crate::transcript::{Show, Step};

/// The exchange as markdown: the prompt quoted, then the answer.
pub fn markdown(asked: &str, said: &str) -> String {
    let mut md = String::new();
    for line in asked.trim().lines() {
        md.push_str("> ");
        md.push_str(line);
        md.push('\n');
    }
    if !md.is_empty() {
        md.push('\n');
    }
    md.push_str(said.trim());
    md.push('\n');
    md
}

/// A turn: what was asked, and what came of it, in order (a call; the
/// agent's words); and its plan, as the turn last set it.
#[derive(Default)]
struct Turn<'a> {
    asked: Option<&'a str>,
    parts: Vec<Part<'a>>,
    plan: Option<&'a [(Step, String)]>,
}

enum Part<'a> {
    Said(&'a str),
    Call(Call<'a>),
    Note(&'a str),
    /// A permission it asks now: what for, what the call is, and
    /// whether apex can answer it.
    Ask { title: &'a str, show: &'a Show, words: bool },
    /// One apex answered: how, and what it was.
    Decided { word: &'a str, title: &'a str },
}

/// What a conversation has that its transcript has not, the hooks' word
/// and apex's own: the permission the agent asks now, those apex has
/// answered, and the prompts sent to it that it has not taken yet.
#[derive(Clone, Copy, Default)]
pub struct Standing<'a> {
    pub asks: Option<Asks<'a>>,
    pub decisions: &'a [crate::agent::Decision],
    pub sent: &'a [Sent],
}

/// A prompt sent to the agent from apex and not yet a turn of its own:
/// its words, and whether it waits behind the agent's work (`queued`)
/// or was sent to an agent with nothing to do, which takes it at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub text: String,
    pub queued: bool,
}

/// A permission asked and not yet answered: what for, in a line (the
/// call's title); the call, as the transcript names it; and whether
/// apex can answer (`Agent::answerable`), or only the agent's own prompt.
#[derive(Clone, Copy)]
pub struct Asks<'a> {
    pub title: &'a str,
    pub call: Option<&'a str>,
    pub words: bool,
}

impl<'a> Standing<'a> {
    /// As agent `a` stands at `now` (milliseconds).
    pub fn of(a: &'a crate::agent::Agent, now: i64) -> Standing<'a> {
        let asks = match (a.state, a.asked.as_deref(), a.decided.as_deref()) {
            (crate::agent::State::Asking, Some(title), None) => Some(Asks { title, call: a.asked_call.as_deref().or(a.asking.as_deref()), words: a.answerable(now) }),
            _ => None,
        };
        Standing { asks, decisions: &a.decisions, sent: &[] }
    }
}

/// A call: its title, its tool's name first; what it was (the command,
/// the diff); the line its edit landed at, when the agent said; and,
/// of one that failed, what it answered.
#[derive(Clone, Copy)]
struct Call<'a> {
    title: &'a str,
    show: &'a Show,
    at: Option<usize>,
    failed: Option<&'a str>,
}

/// An agent's conversation as a document (DESIGN.md "Documents"):
/// markdown and its three containers, nothing else -- what was asked a
/// `:::prompt`, what the agent did on the way a `:::fold` under a line
/// that says it (a call an item of its list, what the call was under
/// it: `item`), what it said in between an `:::aside`, its answer the
/// markdown it wrote. A permission it asks is an aside after the call
/// it is for, with the words that answer it (`ask`), and once answered
/// a line there that says how. A prompt sent and not yet taken is a
/// `:::prompt` at the end, under a line that says it is queued when it
/// waits behind the agent's work. How it stands is not here: its window's status
/// says that, and the client draws it at the document's foot.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Doc {
    pub md: String,
    /// Its outline, a turn each: where the first line of what was asked
    /// is in `md` (in runes), and its title.
    pub turns: Vec<(usize, String)>,
    /// Which turn of the agent's session each of `turns` is, from 1:
    /// what it is addressed by as a section (`%12%conversation:@7`),
    /// the same while the conversation grows and its earliest turns
    /// stop being shown.
    pub numbers: Vec<usize>,
}

/// An agent's conversation from its transcript (`transcript::Item`s),
/// for its lens: a turn after a turn, the latest last; and as it stands
/// (`st`), what it asks after the call it asks about -- the one of that
/// id, or the last so titled -- and at the end when the transcript has
/// no such call yet.
pub fn told(items: &[crate::transcript::Item], st: &Standing) -> Doc {
    use crate::transcript::Item;
    use std::collections::HashMap;
    // what a call failed with, and where an edit landed: said after it
    let failed: HashMap<&str, &str> = items.iter().filter_map(|i| match i {
        Item::Result { id, ok: false, text } => Some((id.as_str(), text.as_str())),
        _ => None,
    }).collect();
    let ats: HashMap<&str, usize> = items.iter().filter_map(|i| match i {
        Item::At { id, line } => Some((id.as_str(), *line)),
        _ => None,
    }).collect();
    // the calls apex was asked about: each answer's, then the one asked
    // now (which is not yet answered, whatever was said of it before)
    let call_of = |id: Option<&str>, title: &str, taken: &HashMap<usize, Part>| {
        let by_id = id.and_then(|id| items.iter().position(|i| matches!(i, Item::Call { id: c, .. } if c == id)));
        by_id.or_else(|| items.iter().enumerate().rposition(|(n, i)| matches!(i, Item::Call { title: t, .. } if t == title) && !taken.contains_key(&n)))
    };
    let mut asked: HashMap<usize, Part> = HashMap::new();
    for d in st.decisions {
        if let Some(n) = call_of(Some(&d.call), &d.title, &asked) {
            asked.insert(n, Part::Decided { word: &d.word, title: &d.title });
        }
    }
    let mut asks = st.asks;
    if let Some(a) = asks {
        if let Some(n) = call_of(a.call, a.title, &HashMap::new()) {
            let Item::Call { show, .. } = &items[n] else { unreachable!() };
            asked.insert(n, Part::Ask { title: a.title, show, words: a.words });
            asks = None;
        }
    }
    let mut turns: Vec<Turn> = Vec::new();
    for (n, it) in items.iter().enumerate() {
        match it {
            Item::User(t) => turns.push(Turn { asked: Some(t), ..Turn::default() }),
            Item::Agent(t) | Item::Call { title: t, .. } | Item::Note(t) if turns.is_empty() => {
                let _ = t;
                turns.push(Turn::default());
            }
            _ => {}
        }
        let Some(turn) = turns.last_mut() else { continue };
        if let Item::Call { show: Show::Plan(steps), .. } = it {
            turn.plan = Some(steps);
        }
        match it {
            Item::Agent(t) => turn.parts.push(Part::Said(t)),
            Item::Call { id, title, show, .. } => turn.parts.push(Part::Call(Call { title, show, at: ats.get(id.as_str()).copied(), failed: failed.get(id.as_str()).copied() })),
            Item::Note(t) => turn.parts.push(Part::Note(t)),
            _ => {}
        }
        if let Some(p) = asked.remove(&n) {
            turn.parts.push(p);
        }
    }
    // asked about a call the transcript has not yet: at the end
    if let Some(a) = asks {
        if turns.is_empty() {
            turns.push(Turn::default());
        }
        turns.last_mut().expect("a turn").parts.push(Part::Ask { title: a.title, show: &Show::Nothing, words: a.words });
    }
    doc(&turns, st.sent)
}

/// An agent's conversation as its hooks told it (no transcript to read):
/// what was asked and its last word, a turn each; in each the
/// permissions apex answered in it, and at the end the one asked now
/// (`st`, as the agent stands).
pub fn conversation(a: &crate::agent::Agent, st: &Standing) -> Doc {
    let decided = |turn: usize| st.decisions.iter().filter(move |d| d.turn == turn).map(|d| Part::Decided { word: &d.word, title: &d.title });
    let mut turns: Vec<Turn> = a.exchanges.iter().enumerate().map(|(n, x)| Turn { asked: Some(&x.asked), parts: decided(n).chain([Part::Said(&x.said)]).collect(), plan: None }).collect();
    let finished = a.exchanges.last().map(|x| x.asked.trim()) == a.prompt.as_deref().map(str::trim);
    if let Some(p) = a.prompt.as_deref().filter(|_| !finished && going(a)) {
        turns.push(Turn { asked: Some(p), parts: decided(a.exchanges.len()).collect(), plan: None });
    }
    if let Some(q) = st.asks {
        if turns.is_empty() {
            turns.push(Turn::default());
        }
        turns.last_mut().expect("a turn").parts.push(Part::Ask { title: q.title, show: &Show::Nothing, words: q.words });
    }
    doc(&turns, st.sent)
}

/// How many turns are shown, the latest: the rest said in a line.
const MOST: usize = 40;

/// A container: its fence, its lines, its fence, and a blank line.
fn block(md: &mut String, name: &str, body: &str) {
    md.push_str(&format!(":::{name}\n{body}\n:::\n\n"));
}

fn doc(turns: &[Turn], sent: &[Sent]) -> Doc {
    let mut md = String::new();
    let mut marks = Vec::new();
    let mut numbers = Vec::new();
    let shown = &turns[turns.len().saturating_sub(MOST)..];
    let earlier = turns.len() - shown.len();
    match turns.len() - shown.len() {
        0 => {}
        1 => block(&mut md, "aside", "1 earlier turn"),
        n => block(&mut md, "aside", &format!("{n} earlier turns")),
    }
    if shown.is_empty() && sent.is_empty() {
        block(&mut md, "aside", "Nothing asked yet: what you write below is its first prompt.");
    }
    for (n, t) in shown.iter().enumerate() {
        if let Some(asked) = t.asked {
            numbers.push(earlier + n + 1);
            // each turn an entry of the outline, titled by what was asked,
            // at the first line of it (its fence is no line of the document)
            let name = if notification(asked).is_some() { "aside" } else { "prompt" };
            marks.push((md.chars().count() + name.len() + 4, title(asked)));
            match notification(asked) {
                // not the user's: said in passing
                Some(note) => block(&mut md, name, &plain(&note)),
                None => block(&mut md, name, &plain(asked.trim())),
            }
        }
        // what it did on the way (up to its last call), and its answer
        let cut = t.parts.iter().rposition(|p| matches!(p, Part::Call(_) | Part::Ask { .. } | Part::Decided { .. })).map_or(0, |i| i + 1);
        along(&t.parts[..cut], &mut md);
        if let Some(steps) = t.plan {
            block(&mut md, "aside", &checklist(steps));
        }
        for p in &t.parts[cut..] {
            match p {
                Part::Said(s) if !s.trim().is_empty() => {
                    md.push_str(&guard(s.trim()));
                    md.push_str("\n\n");
                }
                Part::Note(s) => block(&mut md, "aside", &plain(s.trim())),
                _ => {}
            }
        }
    }
    // what was sent and is not yet a turn: a prompt each, as sent, in
    // the order sent, those that wait behind the agent's work under a
    // line that says so. They are no turns of the outline: nothing has
    // come of them, and one is a turn there once the agent takes it
    for (n, s) in sent.iter().enumerate() {
        if s.queued && !sent[..n].iter().any(|x| x.queued) {
            block(&mut md, "aside", "Queued");
        }
        block(&mut md, "prompt", &plain(s.text.trim()));
    }
    // one newline at its end: what comes next is put after it, and
    // nothing before it is written again
    while md.ends_with("\n\n") {
        md.pop();
    }
    Doc { md, turns: marks, numbers }
}

/// What a turn did on the way: what it said as it went, an aside, and
/// each run of calls between a fold under a line that says what they
/// did, a call an item of its list (`item`).
fn along(parts: &[Part], md: &mut String) {
    let mut run: Vec<Call> = Vec::new();
    let flush = |run: &mut Vec<Call>, md: &mut String| {
        if run.is_empty() {
            return;
        }
        // what the calls were, as far as the fold has room: after that
        // their titles, and where the rest is
        let mut room = FOLD_LINES;
        let mut over = false;
        let mut body = String::new();
        for c in run.iter() {
            over |= !item(c, &mut room, &mut body);
        }
        if over {
            body.push_str("- … what more they did is in its Transcript\n");
        }
        block(md, &format!("fold {}", summary(run)), body.trim_end_matches('\n'));
        run.clear();
    };
    for p in parts {
        match p {
            Part::Call(c) => run.push(*c),
            Part::Said(s) => {
                flush(&mut run, md);
                if !s.trim().is_empty() {
                    block(md, "aside", &guard(s.trim()));
                }
            }
            Part::Note(s) => {
                flush(&mut run, md);
                block(md, "aside", &plain(s.trim()));
            }
            Part::Ask { title, show, words } => {
                flush(&mut run, md);
                block(md, "aside", &ask(title, show, *words));
            }
            Part::Decided { word, title } => {
                flush(&mut run, md);
                let how = match *word {
                    "allow" => "Allowed",
                    "deny" => "Denied",
                    _ => "Left to its terminal",
                };
                block(md, "aside", &format!("{how}: {}", plain_line(title.lines().next().unwrap_or("").trim())));
            }
        }
    }
    flush(&mut run, md);
}

/// A permission the agent asks, as the aside that puts it to the user:
/// what for, in bold's company so that it is seen among what is said in
/// passing; what the call is, as a fold has it (the command, the diff:
/// what is to be allowed is that, and a title may be the agent's
/// description of it); and the words that answer it, to be B2'd where
/// they stand -- the conversation offers them for as long as apex can
/// answer (`Agent::answerable`). When it cannot (the agent's own
/// question, or its hook has stopped waiting), where it is answered:
/// its terminal, which `View` shows.
fn ask(title: &str, show: &Show, words: bool) -> String {
    let mut md = format!("**It asks:** {}\n\n", plain_line(title.lines().next().unwrap_or("").trim()));
    for (info, lines) in shown(&Call { title, show, at: None, failed: None }) {
        fenced(&mut md, "", info, &lines);
        md.push('\n');
    }
    md.push_str(if words { "Allow Deny Ask" } else { "It is answered in its terminal: View" });
    md
}

/// A turn's plan, a list of tasks: a step done ticked, the one in hand
/// in bold. One a turn, as the turn last set it, after what the turn
/// did and before its answer: while the turn goes it is the last thing
/// in the document, over the agent's status, a step ticked in place
/// and what the agent does next written above it -- each a few runes
/// written and no more (`change`). A plan is a line a step, the first
/// `PLAN_STEPS` of them.
fn checklist(steps: &[(Step, String)]) -> String {
    let mut lines: Vec<String> = steps
        .iter()
        .take(PLAN_STEPS)
        .map(|(step, what)| {
            let what = plain_line(what.lines().next().unwrap_or("").trim());
            match step {
                Step::Done => format!("- [x] {what}"),
                Step::Doing if !what.is_empty() => format!("- [ ] **{what}**"),
                _ => format!("- [ ] {what}"),
            }
        })
        .collect();
    if steps.len() > PLAN_STEPS {
        lines.push(format!("- … {} more steps", steps.len() - PLAN_STEPS));
    }
    lines.join("\n")
}

const PLAN_STEPS: usize = 20;

/// How much of what its calls were a conversation's document says: the
/// lines of one call's command or diff, of what a failed one answered,
/// of all of them in one fold, and the runes of a line. A conversation
/// is forty turns of these, written again as it grows; the whole of
/// every call is in the agent's transcript (`Transcript`).
const CALL_LINES: usize = 16;
const FAILED_LINES: usize = 8;
const FOLD_LINES: usize = 60;
const LINE_RUNES: usize = 240;

/// A call as an item of its fold's list: its title, struck through if
/// it failed, and under it what the call was -- the command it ran, a
/// block of `sh` (so it is copied by the block's handle and run again
/// by B2, which its title, the agent's description of it, could not
/// be), unless the title is the command; an edit's diff, a block of
/// `diff`, the line it landed at after its file's name in the title
/// for B3 to open it there; of a call that failed, the first lines of
/// what it answered. A read's or a search's title is its path already.
/// Each cut at so many lines (`CALL_LINES`, `FAILED_LINES`), saying how
/// many more; and nothing under the title once the fold has had
/// `room`'s worth, which is said by the answer: whether all of it is
/// here.
fn item(c: &Call, room: &mut usize, md: &mut String) -> bool {
    let mut t = plain_line(c.title.replace('\n', " ").trim());
    if let (Some(line), Show::Diff { .. }) = (c.at, c.show) {
        t.push_str(&format!(":{line}"));
    }
    md.push_str(&if c.failed.is_some() && !t.is_empty() { format!("- ~~{t}~~\n") } else { format!("- {t}\n") });
    let blocks = shown(c);
    let want: usize = blocks.iter().map(|(_, l)| l.len()).sum();
    if want > *room {
        return false;
    }
    *room -= want;
    for (info, lines) in blocks {
        // set in under its item
        fenced(md, "  ", info, &lines);
    }
    true
}

/// What a call was, a block each: what the block is called, and its
/// lines, the last saying what was cut (`item`).
fn shown<'a>(c: &Call<'a>) -> Vec<(&'static str, Vec<String>)> {
    let mut blocks: Vec<(&str, Vec<String>)> = Vec::new();
    match c.show {
        // (a plan is the turn's, once: `checklist`)
        Show::Nothing | Show::Plan(_) => {}
        Show::Command(cmd) => {
            let lines: Vec<&str> = cmd.trim_end().lines().collect();
            let said = c.title.split_once(':').map_or("", |(_, w)| w.trim());
            if !(lines.len() == 1 && lines[0].trim() == said) {
                let mut out: Vec<String> = lines.iter().take(CALL_LINES).map(|l| short(l)).collect();
                if lines.len() > CALL_LINES {
                    // (a comment, to a shell)
                    out.push(format!("# … {} more lines", lines.len() - CALL_LINES));
                }
                blocks.push(("sh", out));
            }
        }
        Show::Diff { lines, more } => {
            // as much of what came as of what went, when both are there
            let gone = lines.iter().take_while(|l| l.starts_with('-')).count();
            let hunk = lines[gone..].iter().all(|l| l.starts_with('+'));
            let mut out: Vec<String> = if lines.len() <= CALL_LINES || !hunk {
                lines.iter().take(CALL_LINES).map(|l| short(l)).collect()
            } else {
                let a = gone.min((CALL_LINES / 2).max(CALL_LINES.saturating_sub(lines.len() - gone)));
                lines[..a].iter().chain(lines[gone..].iter().take(CALL_LINES - a)).map(|l| short(l)).collect()
            };
            let cut = lines.len() - out.len() + more;
            if cut > 0 {
                out.push(format!("… {cut} more lines"));
            }
            blocks.push(("diff", out));
        }
    }
    if let Some(text) = c.failed {
        let lines: Vec<&str> = text.trim().lines().collect();
        let mut out: Vec<String> = lines.iter().take(FAILED_LINES).map(|l| short(l)).collect();
        if lines.len() > FAILED_LINES {
            out.push(format!("… {} more lines", lines.len() - FAILED_LINES));
        }
        if !out.is_empty() {
            blocks.push(("", out));
        }
    }
    blocks
}

/// Lines as a block of code called `info`, set in by `indent`, in a
/// fence longer than any in them.
fn fenced(md: &mut String, indent: &str, info: &str, lines: &[String]) {
    let ticks = lines.iter().flat_map(|l| l.split(|c| c != '`').map(str::len)).max().unwrap_or(0).max(2) + 1;
    let fence = "`".repeat(ticks);
    md.push_str(&format!("{indent}{fence}{info}\n"));
    for l in lines {
        md.push_str(if l.is_empty() { "" } else { indent });
        md.push_str(l);
        md.push('\n');
    }
    md.push_str(&format!("{indent}{fence}\n"));
}

/// A line of code, cut where it is longer than a line is let be.
fn short(line: &str) -> String {
    let line = line.trim_end();
    if line.chars().count() <= LINE_RUNES {
        return line.to_string();
    }
    line.chars().take(LINE_RUNES).chain(['…']).collect()
}

/// Before a line's `:::`, so that it is no fence of a container: a
/// zero-width space, which draws as nothing in prose and in code alike
/// (a backslash would be drawn in a code block) and is no white space
/// for a reader to trim before looking for the colons.
const NO_FENCE: char = '\u{200b}';

/// A line of text, which opens and closes no container.
fn colons(line: &str) -> String {
    let lead = line.len() - line.trim_start().len();
    if line[lead..].starts_with(":::") { format!("{}{NO_FENCE}{}", &line[..lead], &line[lead..]) } else { line.to_string() }
}

/// The code fence a line opens: its rune and how many (CommonMark: three
/// or more, indented less than four; no backtick after a fence of them).
fn fence(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let ch = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.chars().take_while(|c| *c == ch).count();
    (n >= 3 && !(ch == '`' && rest[n..].contains('`'))).then_some((ch, n))
}

/// Whether a line closes the fence `(ch, n)` opened.
fn closes(line: &str, ch: char, n: usize) -> bool {
    let rest = line.trim_start_matches(' ');
    let m = rest.chars().take_while(|c| *c == ch).count();
    line.len() - rest.len() <= 3 && m >= n && rest[m * ch.len_utf8()..].trim().is_empty()
}

/// The agent's own words, markdown as it wrote them, made safe to stand
/// among containers: a line of its that begins `:::` is no fence, and a
/// code block it left open (cut short, or not yet all said) is closed,
/// so what follows is not taken into it.
fn guard(text: &str) -> String {
    let mut out = String::new();
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        match open {
            Some((ch, n)) if closes(line, ch, n) => open = None,
            Some(_) => {}
            None => open = fence(line),
        }
        out.push_str(&colons(line));
        out.push('\n');
    }
    if let Some((ch, n)) = open {
        out.push_str(&ch.to_string().repeat(n));
        out.push('\n');
    }
    out.pop();
    out
}

/// Text that is not markdown -- what the user asked, a call's title,
/// a remark -- written so that a document draws it as typed, line for
/// line: a backslash before what markdown would take for markup, and
/// only there, so that a name or a path in it is still the word B3
/// finds (`foo_bar`, `a[0]`, `src/x.rs:12` are left alone). What it
/// quotes as code is left as it is, and drawn so, as its bubble drew it:
/// a `span`, a fenced block that is closed, lines set in by four after
/// a blank one. A list is left a list (`- `, `1. `): it reads as typed.
fn plain(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    // whether the line before was blank, or code set in
    let (mut blank, mut code) = (true, false);
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some((ch, n)) = fence(line).filter(|(ch, _)| *ch == '`') {
            if let Some(j) = (i + 1..lines.len()).find(|j| closes(lines[*j], ch, n)) {
                out.extend(lines[i..=j].iter().map(|l| colons(l)));
                (blank, code) = (false, false);
                i = j + 1;
                continue;
            }
        }
        let lead: usize = line.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum();
        code = !line.trim().is_empty() && lead >= 4 && (blank || code);
        out.push(if code { colons(line) } else { plain_line(line) });
        blank = line.trim().is_empty();
        i += 1;
    }
    out.join("\n")
}

/// One line of `plain`.
fn plain_line(line: &str) -> String {
    let c: Vec<char> = line.chars().collect();
    let lead = c.iter().take_while(|x| **x == ' ' || **x == '\t').count();
    let mut out: String = c[..lead].iter().collect();
    let c = &c[lead..];
    // what its start would make of the whole line: a rule, the heading
    // of the line before, a table's second row; a heading; a quote
    let rule = !c.is_empty() && c.iter().all(|x| "-=|: \t".contains(*x)) && c.iter().any(|x| *x == '-' || *x == '=');
    let hashes = c.iter().take_while(|x| **x == '#').count();
    let heading = (1..=6).contains(&hashes) && c.get(hashes).is_none_or(|x| *x == ' ' || *x == '\t');
    if rule || heading || c.first() == Some(&'>') {
        out.push('\\');
    } else if c.starts_with(&[':', ':', ':']) {
        out.push(NO_FENCE);
    }
    let at = |i: usize| c.get(i).copied();
    let mut i = 0;
    while i < c.len() {
        let (prev, next) = (i.checked_sub(1).and_then(at), at(i + 1));
        match c[i] {
            '`' => {
                // a span, when a run as long closes it: as it is
                let n = c[i..].iter().take_while(|x| **x == '`').count();
                let mut j = i + n;
                let mut close = None;
                while j < c.len() && close.is_none() {
                    let m = c[j..].iter().take_while(|x| **x == '`').count();
                    if m == n {
                        close = Some(j + n);
                    }
                    j += m.max(1);
                }
                match close {
                    Some(end) => {
                        out.extend(&c[i..end]);
                        i = end;
                    }
                    None => {
                        out.push_str(&"\\`".repeat(n));
                        i += n;
                    }
                }
                continue;
            }
            '*' => out.push_str("\\*"),
            // inside a word it is no emphasis
            '_' if !(prev.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric)) => out.push_str("\\_"),
            '~' if prev == Some('~') || next == Some('~') => out.push_str("\\~"),
            '\\' if next.is_none_or(|x| x.is_ascii_punctuation()) => out.push_str("\\\\"),
            // an entity
            '&' if c[i + 1..].iter().position(|x| !(x.is_ascii_alphanumeric() || *x == '#')).is_some_and(|k| k > 0 && c[i + 1 + k] == ';') => out.push_str("\\&"),
            // a link, or what one is defined by
            '[' if i == 0 || c[i..].windows(2).any(|w| w == [']', '('] || w == [']', '[']) => out.push_str("\\["),
            x => out.push(x),
        }
        i += 1;
    }
    out
}

/// What to write over a text that holds `old` for it to hold `new`: the
/// runes `[q0, q1)` of `old` and what goes in their place -- what is the
/// same at both ends left alone, so a conversation grown at its end is
/// written at its end and its window does not move. None when nothing
/// changed.
pub fn change(old: &str, new: &str) -> Option<(usize, usize, String)> {
    if old == new {
        return None;
    }
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let p = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let s = o[p..].iter().rev().zip(n[p..].iter().rev()).take_while(|(a, b)| a == b).count();
    Some((p, o.len() - s, n[p..n.len() - s].iter().collect()))
}

/// A call's tool, as its title begins (`Bash: make`).
fn tool_of(title: &str) -> &str {
    title.split_once(':').map_or(title, |(t, _)| t).trim()
}

/// What a run of calls did, in a line: "Read 6 files · ran 3 commands".
fn summary(run: &[Call]) -> String {
    let mut order: Vec<&str> = Vec::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for c in run {
        let k = match tool_of(c.title) {
            "Read" | "NotebookRead" | "read_file" | "read" | "view_file" | "view_file_outline" | "view_code_item" => "read",
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "edit_file" | "write_file" | "edit" | "write" | "apply_patch" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => "edit",
            "Bash" | "bash" | "BashOutput" | "KillShell" | "shell" | "shell_command" | "exec_command" | "local_shell" | "container.exec" | "run_command" => "run",
            "Grep" | "Glob" | "LS" | "grep" | "find" | "search" | "ls" | "grep_search" | "find_by_name" | "list_dir" => "search",
            "WebFetch" | "WebSearch" | "search_web" | "read_url_content" => "web",
            "Task" | "Agent" | "subagent_spawn" | "invoke_subagent" => "agent",
            "TodoWrite" | "update_plan" | "write_todos" => "todo",
            _ => "other",
        };
        if !counts.contains_key(k) {
            order.push(k);
        }
        *counts.entry(k).or_insert(0) += 1;
    }
    let n = |k: &str, one: &str, many: &str| match counts.get(k).copied().unwrap_or(0) {
        1 => one.to_string(),
        c => many.replace("%d", &c.to_string()),
    };
    let words: Vec<String> = order
        .iter()
        .map(|k| match *k {
            "read" => n(k, "read a file", "read %d files"),
            "edit" => n(k, "made an edit", "made %d edits"),
            "run" => n(k, "ran a command", "ran %d commands"),
            "search" => n(k, "searched once", "searched %d times"),
            "web" => n(k, "looked on the web", "looked on the web %d times"),
            "agent" => n(k, "asked a subagent", "asked %d subagents"),
            "todo" => "kept its to-do list".to_string(),
            _ => n(k, "used another tool", "used %d other tools"),
        })
        .collect();
    let line = words.join(" · ");
    let mut c = line.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "Thought it through".to_string(),
    }
}

/// A prompt that was not asked but is the agent's harness telling it
/// something (Claude Code's `<task-notification>`), in a line.
fn notification(prompt: &str) -> Option<String> {
    let p = prompt.trim();
    if !p.starts_with("<task-notification>") {
        return None;
    }
    let tag = |name: &str| {
        let a = p.find(&format!("<{name}>"))? + name.len() + 2;
        let b = p[a..].find(&format!("</{name}>"))? + a;
        Some(p[a..b].trim().to_string())
    };
    Some(tag("summary").filter(|s| !s.is_empty()).unwrap_or_else(|| format!("A background task {}", tag("status").unwrap_or_else(|| "finished".into()))))
}

/// A turn's prompt in a line, for the outline.
fn title(asked: &str) -> String {
    if let Some(n) = notification(asked) {
        return n;
    }
    let first = asked.trim().lines().next().unwrap_or("").trim();
    let short: String = first.chars().take(60).collect();
    if first.chars().count() > 60 { format!("{short}…") } else { short }
}

fn going(a: &crate::agent::Agent) -> bool {
    use crate::agent::State;
    matches!(a.state, State::Working | State::Asking | State::Starting)
}

/// What a call is doing, in a few words: "Running make", "Reading
/// main.rs". The agent's status says it while the call goes, and so the
/// foot of its conversation does.
pub fn activity(title: &str) -> String {
    let what = title.split_once(':').map(|(_, w)| w.trim()).unwrap_or("");
    let file = what.rsplit('/').next().unwrap_or(what);
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    match tool_of(title) {
        "Read" | "read_file" | "read" | "view_file" | "view_file_outline" | "view_code_item" => if what.is_empty() { "Reading".into() } else { format!("Reading {file}") },
        "Edit" | "MultiEdit" | "Write" | "edit_file" | "write_file" | "edit" | "write" | "apply_patch" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => if what.is_empty() { "Editing".into() } else { format!("Editing {file}") },
        "Bash" | "bash" | "shell" | "shell_command" | "exec_command" | "local_shell" | "run_command" => if what.is_empty() { "Running a command".into() } else { format!("Running {}", cut(what, 80)) },
        "Grep" | "Glob" | "LS" | "grep" | "find" | "search" | "ls" | "grep_search" | "find_by_name" | "list_dir" => if what.is_empty() { "Searching".into() } else { format!("Searching for {}", cut(what, 60)) },
        "WebFetch" | "WebSearch" | "search_web" | "read_url_content" => "Looking on the web".into(),
        "Task" | "Agent" | "subagent_spawn" | "invoke_subagent" => if what.is_empty() { "Asking a subagent".into() } else { format!("Asking a subagent: {}", cut(what, 60)) },
        "TodoWrite" | "update_plan" | "write_todos" => "Updating its to-do list".into(),
        // no tool's name but words of our own ("compacting the context")
        t if t.contains(' ') => {
            let mut c = t.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
        t => format!("Using {t}"),
    }
}

/// The exchange as a page, or a word when there is none yet.
pub fn render(t: &Tool, cwd: &Path, exchange: Option<(&str, &str)>) -> String {
    let Some((asked, said)) = exchange else {
        return "<p><em>no reply yet</em></p>".to_string();
    };
    let md = markdown(asked, said);
    let cmd = t.setting("Preview.md").unwrap_or_else(|| "apex md".to_string());
    match filter(&cmd, &md, cwd) {
        Ok(html) => html,
        Err(e) => format!("<pre>{}</pre>", escape(&format!("{cmd}: {e}\n\n{md}"))),
    }
}

/// Run `cmd` with `input` on its standard input, in `dir`, and take
/// what it writes.
pub fn filter(cmd: &str, input: &str, dir: &Path) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = if dir.is_dir() { dir } else { Path::new("/") };
    let mut child = Command::new(shell()).arg("-c").arg(cmd).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let text = input.to_string();
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    // a big reply would fill the pipe before the child reads it
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".to_string())
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exchange_is_the_prompt_quoted_and_then_the_answer() {
        assert_eq!(markdown("what is in hosts?\n\nsay it briefly\n", "It names localhost.\n"), "> what is in hosts?\n> \n> say it briefly\n\nIt names localhost.\n");
        assert_eq!(markdown("", "Hello."), "Hello.\n");
    }

    #[test]
    fn a_filter_takes_stdin_and_says_what_went_wrong() {
        assert_eq!(filter("cat", "a\nb\n", Path::new("/")).unwrap(), "a\nb\n");
        assert_eq!(filter("tr a-z A-Z", "abc", Path::new("/nonesuch")).unwrap(), "ABC");
        let e = filter("echo bad >&2; exit 3", "", Path::new("/")).unwrap_err();
        assert_eq!(e, "bad");
        assert_eq!(escape("<a & b>"), "&lt;a &amp; b&gt;");
    }

    use crate::agent::{Agent, Decision, Exchange, State};
    use crate::transcript::Item;

    /// A conversation with nothing asked of apex.
    fn told(items: &[Item]) -> Doc {
        super::told(items, &Standing::default())
    }
    fn conversation(a: &Agent) -> Doc {
        super::conversation(a, &Standing::of(a, 0))
    }

    fn user(t: &str) -> Item {
        Item::User(t.into())
    }
    fn said(t: &str) -> Item {
        Item::Agent(t.into())
    }
    fn call(id: &str, title: &str) -> Item {
        Item::Call { id: id.into(), title: title.into(), detail: Vec::new(), show: Show::Nothing }
    }
    fn result(id: &str, ok: bool) -> Item {
        Item::Result { id: id.into(), ok, text: String::new() }
    }

    /// Each entry of the outline is where a line of the document begins:
    /// the line at it.
    fn lines_at(d: &Doc) -> Vec<(String, String)> {
        d.turns.iter().map(|(at, title)| (d.md.chars().skip(*at).take_while(|c| *c != '\n').collect(), title.clone())).collect()
    }

    #[test]
    fn an_exchange_is_a_prompt_and_then_the_answer_as_it_was_written() {
        let mut a = Agent::new("s");
        a.exchanges.push(Exchange { asked: "what is in hosts?\n".into(), said: "It names **localhost**.\n\n- one\n- two\n".into() });
        let d = conversation(&a);
        assert_eq!(d.md, ":::prompt\nwhat is in hosts?\n:::\n\nIt names **localhost**.\n\n- one\n- two\n");
        assert_eq!(d.turns, vec![(10, "what is in hosts?".to_string())]);
        // the same from its transcript
        assert_eq!(told(&[user("what is in hosts?"), said("It names **localhost**.\n\n- one\n- two")]), d);
        // a turn going: what was asked, and nothing of how it stands (its
        // window's status says that)
        a.state = State::Working;
        a.prompt = Some("and resolv.conf?".into());
        a.running.push(("1".into(), "Read: /etc/resolv.conf".into()));
        let d = conversation(&a);
        assert_eq!(d.md, ":::prompt\nwhat is in hosts?\n:::\n\nIt names **localhost**.\n\n- one\n- two\n\n:::prompt\nand resolv.conf?\n:::\n");
        assert_eq!(lines_at(&d), vec![("what is in hosts?".into(), "what is in hosts?".into()), ("and resolv.conf?".into(), "and resolv.conf?".into())]);
    }

    #[test]
    fn what_a_turn_did_before_its_answer_is_folded_under_a_line_that_says_it() {
        let d = told(&[user("fix the build"), call("1", "Read: Makefile"), call("2", "Read: src/main.rs"), call("3", "Bash: make test"), result("3", true), said("Fixed: `make` passes.")]);
        assert_eq!(d.md, ":::prompt\nfix the build\n:::\n\n:::fold Read 2 files · ran a command\n- Read: Makefile\n- Read: src/main.rs\n- Bash: make test\n:::\n\nFixed: `make` passes.\n");
        // still at it: the calls so far, no answer
        let d = told(&[user("fix the build"), call("1", "Read: Makefile")]);
        assert_eq!(d.md, ":::prompt\nfix the build\n:::\n\n:::fold Read a file\n- Read: Makefile\n:::\n");
    }

    #[test]
    fn a_call_that_failed_is_struck_through() {
        let d = told(&[user("build"), call("1", "Bash: make *.o"), result("1", false), call("2", "Bash: make"), result("2", true), said("Done.")]);
        assert_eq!(d.md, ":::prompt\nbuild\n:::\n\n:::fold Ran 2 commands\n- ~~Bash: make \\*.o~~\n- Bash: make\n:::\n\nDone.\n");
    }

    fn ran(id: &str, title: &str, cmd: &str) -> Item {
        Item::Call { id: id.into(), title: title.into(), detail: Vec::new(), show: Show::Command(cmd.into()) }
    }
    fn edit(id: &str, title: &str, lines: &[&str], more: usize) -> Item {
        Item::Call { id: id.into(), title: title.into(), detail: Vec::new(), show: Show::Diff { lines: lines.iter().map(|l| l.to_string()).collect(), more } }
    }
    /// The fold of a turn that is one run of calls: its lines.
    fn fold(items: Vec<Item>) -> String {
        let md = told(&[vec![user("go")], items].concat()).md;
        let from = md.find(":::fold").expect("a fold");
        md[from..].to_string()
    }

    #[test]
    fn a_command_is_under_its_call_as_code_unless_its_title_is_the_command() {
        // the agent's description is the title: the command it ran is
        // under it, to be copied and run again
        let d = fold(vec![ran("1", "Bash: Run the tests", "cargo test -p apex-core \\\n  --lib"), ran("2", "Bash: make test", "make test"), call("3", "Read: src/main.rs")]);
        assert_eq!(d, ":::fold Ran 2 commands · read a file\n- Bash: Run the tests\n  ```sh\n  cargo test -p apex-core \\\n    --lib\n  ```\n- Bash: make test\n- Read: src/main.rs\n:::\n");
        // a command with a fence in it is in a longer one, and a line of
        // colons in it is as it was written: it is code
        let d = fold(vec![ran("1", "Bash: Write the notes", "cat <<EOF\n```\n:::\nEOF")]);
        assert_eq!(d, ":::fold Ran a command\n- Bash: Write the notes\n  ````sh\n  cat <<EOF\n  ```\n  :::\n  EOF\n  ````\n:::\n");
    }

    #[test]
    fn an_edit_is_under_its_call_as_its_diff_and_its_title_says_where_it_landed() {
        let mut items = vec![edit("1", "Edit: src/main.rs", &["-let a = 1;", "+let a = 2;", "+let b = 3;"], 0)];
        assert_eq!(fold(items.clone()), ":::fold Made an edit\n- Edit: src/main.rs\n  ```diff\n  -let a = 1;\n  +let a = 2;\n  +let b = 3;\n  ```\n:::\n");
        // the line, once the agent has said it: a place for B3
        items.push(Item::At { id: "1".into(), line: 12 });
        items.push(result("1", true));
        assert_eq!(fold(items), ":::fold Made an edit\n- Edit: src/main.rs:12\n  ```diff\n  -let a = 1;\n  +let a = 2;\n  +let b = 3;\n  ```\n:::\n");
    }

    #[test]
    fn a_call_that_failed_has_the_first_lines_of_what_it_answered() {
        let out: String = (1..=11).map(|i| format!("error {i}\n")).collect();
        let d = fold(vec![ran("1", "Bash: Build it", "make"), Item::Result { id: "1".into(), ok: false, text: format!("\n{out}") }, ran("2", "Bash: make", "make"), Item::Result { id: "2".into(), ok: true, text: out.clone() }]);
        let shown: String = (1..=8).map(|i| format!("  error {i}\n")).collect();
        assert_eq!(d, format!(":::fold Ran 2 commands\n- ~~Bash: Build it~~\n  ```sh\n  make\n  ```\n  ```\n{shown}  … 3 more lines\n  ```\n- Bash: make\n:::\n"));
    }

    #[test]
    fn what_a_call_was_is_cut_to_so_many_lines_and_a_fold_to_so_many_of_them() {
        // a command, and a line of one
        let long: String = (1..=20).map(|i| format!("step {i}\n")).collect();
        let d = fold(vec![ran("1", "Bash: Do it all", &long)]);
        assert_eq!(d.lines().count(), 2 + 1 + CALL_LINES + 1 + 1 + 1, "{d}");
        assert!(d.contains("  step 16\n  # … 4 more lines\n  ```\n"), "{d}");
        let d = fold(vec![ran("1", "Bash: Say it", &format!("echo {}", "x".repeat(300)))]);
        assert!(d.contains(&format!("  echo {}…\n", "x".repeat(LINE_RUNES - 5))), "{d}");
        // an edit: as much of what came as of what went, and how many
        // lines are not here (those its reader had cut already among them)
        let lines: Vec<String> = (1..=12).map(|i| format!("-old {i}")).chain((1..=12).map(|i| format!("+new {i}"))).collect();
        let d = fold(vec![edit("1", "Edit: a.rs", &lines.iter().map(String::as_str).collect::<Vec<_>>(), 5)]);
        assert!(d.contains("  -old 8\n  +new 1\n") && d.contains("  +new 8\n  … 13 more lines\n  ```\n"), "{d}");
        // a fold: the calls after it is full are their titles, and it
        // says where the rest is
        let ten: String = (1..=10).map(|i| format!("line {i}\n")).collect();
        let d = fold((0..8).map(|i| ran(&i.to_string(), &format!("Bash: Part {i}"), &ten)).collect());
        assert_eq!(d.matches("```sh").count(), FOLD_LINES / 10, "{d}");
        assert!(d.ends_with("- Bash: Part 6\n- Bash: Part 7\n- … what more they did is in its Transcript\n:::\n"), "{d}");
        // (one that has room after one that had not is still said)
        let eleven = format!("{ten}line 11\n");
        let d = fold((0..6).map(|i| ran(&i.to_string(), &format!("Bash: Part {i}"), &eleven)).chain([ran("s", "Bash: Short", "true")]).collect());
        assert!(d.ends_with("  line 11\n  ```\n- Bash: Part 5\n- Bash: Short\n  ```sh\n  true\n  ```\n- … what more they did is in its Transcript\n:::\n"), "{d}");
    }

    fn plan(id: &str, steps: &[(Step, &str)]) -> Item {
        Item::Call { id: id.into(), title: "TodoWrite: plan".into(), detail: Vec::new(), show: Show::Plan(steps.iter().map(|(s, t)| (*s, t.to_string())).collect()) }
    }

    #[test]
    fn a_turns_plan_is_a_list_of_tasks_after_what_it_did_as_it_last_set_it() {
        use Step::*;
        // set, and the turn going: the last thing there is
        let mut items = vec![user("fix the build"), plan("1", &[(Doing, "Read the *Makefile*"), (Todo, "Fix it"), (Todo, "Test")]), call("2", "Read: Makefile")];
        let a = told(&items).md;
        assert_eq!(a, ":::prompt\nfix the build\n:::\n\n:::fold Kept its to-do list · read a file\n- TodoWrite: plan\n- Read: Makefile\n:::\n\n:::aside\n- [ ] **Read the \\*Makefile\\***\n- [ ] Fix it\n- [ ] Test\n:::\n");
        // set again: the one list, as it stands now, where it was -- a
        // step ticked is a few runes written, and a call is its line (and
        // its fold's summary) written above the list
        items.push(plan("3", &[(Done, "Read the *Makefile*"), (Doing, "Fix it"), (Todo, "Test")]));
        let b = told(&items).md;
        assert_eq!(b.matches("- [").count(), 3, "{b}");
        assert!(b.ends_with(":::aside\n- [x] Read the \\*Makefile\\*\n- [ ] **Fix it**\n- [ ] Test\n:::\n"), "{b}");
        items.push(call("4", "Edit: Makefile"));
        let c = told(&items).md;
        let (_, q1, text) = change(&b, &c).unwrap();
        let list = b[..b.rfind(":::aside").unwrap()].chars().count();
        assert!(q1 < list && text.ends_with("- Edit: Makefile") && !text.contains("- ["), "the list is not written again: {q1} {list} {text:?}");
        // the turn over: before its answer; and the next turn's is its own
        items.extend([plan("5", &[(Done, "Read the *Makefile*"), (Done, "Fix it"), (Done, "Test")]), said("Fixed."), user("and the docs"), plan("6", &[(Todo, "Write them")])]);
        let d = told(&items).md;
        assert!(d.contains(":::aside\n- [x] Read the \\*Makefile\\*\n- [x] Fix it\n- [x] Test\n:::\n\nFixed.\n\n:::prompt\nand the docs\n:::\n"), "{d}");
        assert!(d.ends_with(":::fold Kept its to-do list\n- TodoWrite: plan\n:::\n\n:::aside\n- [ ] Write them\n:::\n"), "{d}");
        // a long one is its first steps, and how many more
        let long: Vec<(Step, String)> = (0..25).map(|i| (Todo, format!("step {i}"))).collect();
        let l = checklist(&long);
        assert!(l.lines().count() == PLAN_STEPS + 1 && l.ends_with("- [ ] step 19\n- … 5 more steps"), "{l}");
    }

    /// An agent asking leave for `title`, the call of that id, at 1000.
    fn asking(call: Option<&str>, title: &str) -> Agent {
        let mut a = Agent::new("s");
        a.state = State::Asking;
        a.prompt = Some("clean up".into());
        a.asked = Some(title.into());
        a.asking = call.map(|_| "claude-00c0ffee".to_string());
        a.asked_call = call.map(String::from);
        a.asked_at = 1000;
        a
    }

    #[test]
    fn a_permission_asked_is_an_aside_at_the_end_with_the_words_that_answer_it() {
        // after the call it is for, which is the end: what for, the
        // command itself (the title is the agent's word for it), the words
        let items = [user("clean up"), call("1", "Read: Makefile"), ran("2", "Bash: Remove the build directory", "rm -rf build")];
        let a = asking(Some("2"), "Bash: Remove the build directory");
        let d = super::told(&items, &Standing::of(&a, 2000));
        assert_eq!(d.md, ":::prompt\nclean up\n:::\n\n:::fold Read a file · ran a command\n- Read: Makefile\n- Bash: Remove the build directory\n  ```sh\n  rm -rf build\n  ```\n:::\n\n:::aside\n**It asks:** Bash: Remove the build directory\n\n```sh\nrm -rf build\n```\n\nAllow Deny Ask\n:::\n");
        // the call found by its title, when the request named another
        let mut b = a.clone();
        b.asked_call = Some("claude-00c0ffee".into());
        assert_eq!(super::told(&items, &Standing::of(&b, 2000)), d);
        // an edit: its diff; a call whose title says it all: the title
        let e = super::told(&[user("fix"), edit("1", "Edit: a.rs", &["-x", "+y"], 0)], &Standing::of(&asking(Some("1"), "Edit: a.rs"), 2000)).md;
        assert!(e.ends_with(":::aside\n**It asks:** Edit: a.rs\n\n```diff\n-x\n+y\n```\n\nAllow Deny Ask\n:::\n"), "{e}");
        let e = super::told(&[user("fix"), ran("1", "Bash: make *.o", "make *.o")], &Standing::of(&asking(Some("1"), "Bash: make *.o"), 2000)).md;
        assert!(e.ends_with(":::aside\n**It asks:** Bash: make \\*.o\n\nAllow Deny Ask\n:::\n"), "{e}");
        // its hook done waiting, or a question of its own: no words that
        // would answer nothing, and where it is answered
        let late = super::told(&items, &Standing::of(&a, 1000 + crate::hook::WAIT.as_millis() as i64)).md;
        assert!(late.ends_with("```sh\nrm -rf build\n```\n\nIt is answered in its terminal: View\n:::\n") && !late.contains("Allow"), "{late}");
        let q = super::told(&[user("clean up"), said("Let me ask.")], &Standing::of(&asking(None, "AskUserQuestion: Which way?"), 2000)).md;
        assert_eq!(q, ":::prompt\nclean up\n:::\n\n:::aside\nLet me ask.\n:::\n\n:::aside\n**It asks:** AskUserQuestion: Which way?\n\nIt is answered in its terminal: View\n:::\n");
        // with no transcript: at the end of the turn going
        assert_eq!(super::conversation(&a, &Standing::of(&a, 2000)).md, ":::prompt\nclean up\n:::\n\n:::aside\n**It asks:** Bash: Remove the build directory\n\nAllow Deny Ask\n:::\n");
        // and an agent that asks nothing has none
        let mut idle = a.clone();
        idle.state = State::Working;
        assert!(Standing::of(&idle, 2000).asks.is_none());
    }

    #[test]
    fn a_permission_answered_is_a_line_that_says_how_and_answers_nothing() {
        let decided = |word: &str| Decision { call: "2".into(), word: word.into(), title: "Bash: Remove the build directory".into(), turn: 0 };
        let mut items = vec![user("clean up"), call("1", "Read: Makefile"), ran("2", "Bash: Remove the build directory", "rm -rf build")];
        let record = |items: &[Item], d: &[Decision]| super::told(items, &Standing { decisions: d, ..Standing::default() }).md;
        let d = record(&items, &[decided("allow")]);
        assert!(d.ends_with("  rm -rf build\n  ```\n:::\n\n:::aside\nAllowed: Bash: Remove the build directory\n:::\n") && !d.contains("Allow "), "{d}");
        assert!(record(&items, &[decided("deny")]).ends_with(":::aside\nDenied: Bash: Remove the build directory\n:::\n"));
        // handed on and then allowed: the last word on it
        assert!(record(&items, &[decided("ask")]).ends_with(":::aside\nLeft to its terminal: Bash: Remove the build directory\n:::\n"));
        assert_eq!(record(&items, &[decided("ask"), decided("allow")]), d);
        // it stays where it was as the turn goes on, what comes next after it
        items.extend([result("2", true), call("3", "Read: build.log"), said("Clean.")]);
        let d = record(&items, &[decided("allow")]);
        assert!(d.ends_with(":::aside\nAllowed: Bash: Remove the build directory\n:::\n\n:::fold Read a file\n- Read: build.log\n:::\n\nClean.\n"), "{d}");
        // the same asked again: a question once more, the record of the
        // first with its own call
        items.extend([user("again"), ran("4", "Bash: Remove the build directory", "rm -rf build")]);
        let mut a = asking(Some("4"), "Bash: Remove the build directory");
        a.decisions = vec![decided("allow")];
        let d = super::told(&items, &Standing::of(&a, 2000)).md;
        assert_eq!((d.matches("Allowed: ").count(), d.matches("**It asks:**").count()), (1, 1), "{d}");
        assert!(d.find("Allowed: ").unwrap() < d.find(":::prompt\nagain").unwrap() && d.ends_with("Allow Deny Ask\n:::\n"), "{d}");
        // with no transcript: in the turn it was answered in
        let mut a = Agent::new("s");
        a.exchanges.push(Exchange { asked: "clean up".into(), said: "Clean.".into() });
        a.decisions = vec![decided("deny")];
        assert_eq!(conversation(&a).md, ":::prompt\nclean up\n:::\n\n:::aside\nDenied: Bash: Remove the build directory\n:::\n\nClean.\n");
    }

    #[test]
    fn a_prompt_sent_and_not_yet_taken_is_at_the_end_and_says_if_it_is_queued() {
        let sent = |text: &str, queued: bool| Sent { text: text.into(), queued };
        let with = |items: &[Item], sent: &[Sent]| super::told(items, &Standing { sent, ..Standing::default() });
        // sent while the agent works: at the end at once, under a line
        // that says it waits, and no turn of the outline yet
        let going = [user("fix the build"), call("1", "Read: Makefile")];
        let d = with(&going, &[sent("and run the *tests*\n", true)]);
        assert_eq!(d.md, ":::prompt\nfix the build\n:::\n\n:::fold Read a file\n- Read: Makefile\n:::\n\n:::aside\nQueued\n:::\n\n:::prompt\nand run the \\*tests\\*\n:::\n");
        assert_eq!(d.turns.len(), 1);
        // several: in the order sent, under the one line
        let two = with(&going, &[sent("and run the tests", true), sent("then commit", true)]);
        assert!(two.md.ends_with(":::aside\nQueued\n:::\n\n:::prompt\nand run the tests\n:::\n\n:::prompt\nthen commit\n:::\n"), "{}", two.md);
        // the agent takes the first: the turn it is, where the sent one
        // stood, and the other still waiting after it
        let taken = [user("fix the build"), call("1", "Read: Makefile"), said("Fixed."), user("and run the tests")];
        let after = with(&taken, &[sent("then commit", true)]);
        assert!(after.md.ends_with("Fixed.\n\n:::prompt\nand run the tests\n:::\n\n:::aside\nQueued\n:::\n\n:::prompt\nthen commit\n:::\n"), "{}", after.md);
        assert_eq!(after.turns.len(), 2);
        // sent to an agent with nothing to do: its prompt, as it will be
        // when the agent has it -- nothing is written again then
        let idle = [user("fix the build"), said("Fixed.")];
        let d = with(&idle, &[sent("and the docs", false)]);
        assert_eq!(d.md, ":::prompt\nfix the build\n:::\n\nFixed.\n\n:::prompt\nand the docs\n:::\n");
        assert_eq!(told(&[user("fix the build"), said("Fixed."), user("and the docs")]).md, d.md);
        // the first thing ever sent, and with no transcript
        assert_eq!(with(&[], &[sent("hello", false)]).md, ":::prompt\nhello\n:::\n");
        let a = Agent::new("s");
        let q = [sent("hello", true)];
        assert_eq!(super::conversation(&a, &Standing { sent: &q, ..Standing::of(&a, 0) }).md, ":::aside\nQueued\n:::\n\n:::prompt\nhello\n:::\n");
    }

    #[test]
    fn what_it_said_between_its_calls_is_an_aside_and_each_run_of_calls_a_fold() {
        let d = told(&[user("fix it"), said("Let me look."), call("1", "Read: Makefile"), said("One more.\n\n:::\n"), call("2", "Bash: make"), said("Fixed.")]);
        assert_eq!(d.md, ":::prompt\nfix it\n:::\n\n:::aside\nLet me look.\n:::\n\n:::fold Read a file\n- Read: Makefile\n:::\n\n:::aside\nOne more.\n\n\u{200b}:::\n:::\n\n:::fold Ran a command\n- Bash: make\n:::\n\nFixed.\n");
    }

    #[test]
    fn a_notification_is_an_aside_and_not_a_prompt() {
        let d = told(&[user("<task-notification>\n<status>completed</status>\n<summary>The build *finished*</summary>\n</task-notification>"), said("Good."), Item::Note("the agent is gone".into())]);
        assert_eq!(d.md, ":::aside\nThe build \\*finished\\*\n:::\n\nGood.\n\n:::aside\nthe agent is gone\n:::\n");
        assert_eq!(d.turns, vec![(9, "The build *finished*".to_string())]);
        // words before anything was asked: a turn with no prompt, and no entry
        let d = told(&[said("Hello.")]);
        assert_eq!((d.md.as_str(), d.turns.len()), ("Hello.\n", 0));
    }

    /// A conversation's turns are its outline as any window's is read
    /// (`Node::outline`): said by this tool for the document it makes,
    /// each turn a section under its number in the session.
    #[test]
    fn a_conversations_turns_are_its_outline_as_any_reader_has_it() {
        use apex_core::{AttachmentKind, Log, Node, SERVER};
        let items: Vec<Item> = (0..42).flat_map(|i| [user(&format!("q{i}")), said(&format!("a{i}"))]).collect();
        let d = told(&items);
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        let w = node.new_window(&mut log, col, "", &d.md).unwrap();
        let b = node.state.window(w).unwrap().body_buffer().unwrap();
        // the document alone has no outline: its turns are no headings apex reads
        assert_eq!(node.outline(w), None);
        node.set_outline(&mut log, b, SERVER, Some(crate::win::outline(&d.turns, &d.numbers))).unwrap();
        let o = node.outline(w).unwrap();
        assert_eq!(o.len(), 40);
        assert_eq!((o[0].id.as_deref(), o[0].title.as_str(), o[39].id.as_deref(), o[39].title.as_str()), (Some("3"), "q2", Some("42"), "q41"));
        let last = node.sections(w).by_id("42").cloned().unwrap();
        let text: String = d.md.chars().skip(last.start).take(last.end - last.start).collect();
        assert_eq!(text, "q41\n:::\n\na41\n");
    }

    #[test]
    fn turns_before_the_latest_forty_are_said_in_a_line() {
        let items: Vec<Item> = (0..42).flat_map(|i| [user(&format!("q{i}")), said(&format!("a{i}"))]).collect();
        let d = told(&items);
        assert!(d.md.starts_with(":::aside\n2 earlier turns\n:::\n\n:::prompt\nq2\n:::\n\na2\n\n:::prompt\nq3\n:::\n"), "{}", d.md);
        assert!(d.md.ends_with(":::prompt\nq41\n:::\n\na41\n"), "{}", d.md);
        let want: Vec<(String, String)> = (2..42).map(|i| (format!("q{i}"), format!("q{i}"))).collect();
        assert_eq!(lines_at(&d), want);
        // each turn under its number in the session, whichever are shown:
        // what it is addressed by as a section stays its own as the
        // conversation grows
        assert_eq!(d.numbers, (3..=42).collect::<Vec<_>>());
        assert_eq!(told(&items[..10]).numbers, vec![1, 2, 3, 4, 5]);
        // a turn nothing was asked in has its number, and no entry
        let d = told(&[said("Hello."), user("q"), said("a")]);
        assert_eq!((d.turns.len(), d.numbers.clone()), (1, vec![2]));
        assert!(told(&items[..82]).md.starts_with(":::aside\n1 earlier turn\n:::\n\n:::prompt\nq1\n"));
        assert!(told(&items[..80]).md.starts_with(":::prompt\nq0\n"));
    }

    #[test]
    fn nothing_asked_yet_says_so() {
        let d = conversation(&Agent::new("s"));
        assert_eq!(d.md, ":::aside\nNothing asked yet: what you write below is its first prompt.\n:::\n");
        assert_eq!(d.turns, vec![]);
        assert_eq!(told(&[]), d);
    }

    #[test]
    fn a_line_of_colons_in_what_was_said_or_asked_is_no_fence() {
        // the agent's: in prose and in code, and a block it left open closed
        let d = told(&[user(":::fold x\n  :::\nand :::this is nothing"), said("As so:\n:::prompt\nhi\n:::\n\n```md\n:::aside\n")]);
        assert_eq!(d.md, ":::prompt\n\u{200b}:::fold x\n  \u{200b}:::\nand :::this is nothing\n:::\n\nAs so:\n\u{200b}:::prompt\nhi\n\u{200b}:::\n\n```md\n\u{200b}:::aside\n```\n");
        // every fence left is one of ours
        let fences: Vec<&str> = d.md.lines().filter(|l| l.trim_start().starts_with(":::")).collect();
        assert_eq!(fences, vec![":::prompt", ":::"]);
        // a fence of the agent's that is closed is left as it is
        assert_eq!(guard("~~~\na\n~~~~\nb"), "~~~\na\n~~~~\nb");
        assert_eq!(guard("````\n```\nstill"), "````\n```\nstill\n````");
    }

    #[test]
    fn text_that_is_not_ascii_is_counted_in_runes() {
        let d = told(&[user("naïve — 日本語 ✓"), said("Ça marche 🎉"), user("où ça?"), said("Là.")]);
        assert_eq!(d.md, ":::prompt\nnaïve — 日本語 ✓\n:::\n\nÇa marche 🎉\n\n:::prompt\noù ça?\n:::\n\nLà.\n");
        assert_eq!(d.turns, vec![(10, "naïve — 日本語 ✓".to_string()), (52, "où ça?".to_string())]);
        assert_eq!(lines_at(&d), vec![("naïve — 日本語 ✓".into(), "naïve — 日本語 ✓".into()), ("où ça?".into(), "où ça?".into())]);
    }

    #[test]
    fn what_was_asked_is_drawn_as_typed_and_its_words_left_whole() {
        // what would be markup, and only that
        assert_eq!(plain("# not a heading\n> nor a quote\n---\n|-|-|"), "\\# not a heading\n\\> nor a quote\n\\---\n\\|-|-|");
        assert_eq!(plain("a * b, **bold**, _em_ and ~~gone~~"), "a \\* b, \\*\\*bold\\*\\*, \\_em\\_ and \\~\\~gone\\~\\~");
        assert_eq!(plain("see [x](y), ![z](w)\n[a]: b"), "see \\[x](y), !\\[z](w)\n\\[a]: b");
        assert_eq!(plain("a\\*b &amp; c"), "a\\\\\\*b \\&amp; c");
        // names, paths and the rest are the words they were
        let same = "fix foo_bar in ~/src/x.rs:12, a[0] < b && c #3 AT&T C:\\dir\n- one\n- two\n1. three";
        assert_eq!(plain(same), same);
        // what it quotes as code stays code: a span, a block that is closed,
        // lines set in after a blank one
        let code = "run `make *` then\n```sh\nmake *\n```\n\n    a * b\n    c";
        assert_eq!(plain(code), code);
        // and what only looks like it does not
        assert_eq!(plain("a ` b\n```\nopen *\ntext\n    a * b"), "a \\` b\n\\`\\`\\`\nopen \\*\ntext\n    a \\* b");
    }

    #[test]
    fn only_what_changed_is_written_counted_in_runes() {
        assert_eq!(change("same\n", "same\n"), None);
        // an append, which is nearly every change
        assert_eq!(change("ab\n", "ab\ncd\n"), Some((3, 3, "cd\n".into())));
        assert_eq!(change("", "x"), Some((0, 0, "x".into())));
        assert_eq!(change("aa", "aaa"), Some((2, 2, "a".into())));
        // a change in the middle, a cut, the end taken away
        assert_eq!(change("one two three", "one 2 three"), Some((4, 7, "2".into())));
        assert_eq!(change("- a\n- b\n:::\n", "- a\n- ~~b~~\n:::\n"), Some((6, 7, "~~b~~".into())));
        assert_eq!(change("abab", "ab"), Some((2, 4, String::new())));
        // not bytes
        assert_eq!(change("héllo wörld\n", "héllo wörld\n✓ 日本\n"), Some((12, 12, "✓ 日本\n".into())));
        assert_eq!(change("日本語のテキスト", "日本のテキスト"), Some((2, 3, String::new())));
        assert_eq!(change("ça 🎉 va", "ça 🎊 va"), Some((3, 4, "🎊".into())));
    }

    #[test]
    fn a_call_going_is_said_in_a_few_words() {
        assert_eq!(activity("Bash: make"), "Running make");
        assert_eq!(activity("Read: src/main.rs"), "Reading main.rs");
        assert_eq!(activity("Skill"), "Using Skill");
        assert_eq!(activity("compacting the context"), "Compacting the context");
    }
}
