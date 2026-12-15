//! The windows: what each verb opens -- a transcript window, at the
//! agent's own directory (labelled with the agent and its session) so
//! that a `path:line` in it is B3'd from where the agent worked; its
//! page; its changes, at the root of its repository -- and, with `-a`,
//! the pane at DIR, labelled agents, with a block an agent, and its own
//! history. All are scratch windows, at a directory and labelled. All are the tool's own (`set_owner`): what is in
//! them is the agents' doing and not a file's contents. Without `-a`
//! there is no pane, and the tool's whole face is the verbs it offers
//! on the agents' own windows and the notifications it raises for them.
//!
//! Nothing here waits on anything: the logs' directory and each open
//! transcript's are watched (directories, not files, as the server's
//! own watcher does: what is appended to is one thing, what is renamed
//! into place another), a change wakes the loop, and what is new is
//! read and written; the window's events are taken in between. A slow
//! pass every few seconds asks after the agents' processes and catches
//! anything a watch let by.
//!
//! What the pane says back to an agent goes the way apex already has:
//! a decision is an event in the agent's log, which its hook is
//! waiting to read; a prompt is typed into the agent's terminal, by
//! the tool itself in its own session and by `apex term send` in
//! another; an agent is started by `Newterm`.
//!
//! An agent running in a terminal of this very session is known by
//! the session and window its hooks recorded, and the tool offers its
//! verbs on that window too -- `Transcript`, `Preview`, `Changes` in
//! the terminal's own tools menu while the agent runs, and `Allow
//! Deny Ask` while it asks -- so the agent's window is the place to
//! answer it from, as apex-acp's is, with nothing added to the agent.
//! Its conversation (`View`) is another: the permission it asks is the
//! document's last lines, the words that answer it among them.
//! An agent that wants you has its window notified, so the window's
//! handle and the session's square say someone is waiting and a click
//! on the square goes to them; it is lowered as soon as the agent is
//! back at work.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use apex_tool::{Event, FaceRef, Range, Rule, RuleId, Tool, WinKind, WindowId, END};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::agent::{self, Agents, State};
use crate::event::{self, Tail};
use crate::history::{self, Past};
use crate::page;
use crate::transcript::{self, Op, Parser, Writer};
use crate::vcs;

pub struct Opts {
    pub cwd: PathBuf,
    /// Where the logs are.
    pub dir: PathBuf,
    pub thoughts: bool,
    /// The overview window, `DIR/-agent` (`-a`). Without it the tool
    /// has no window of its own.
    pub pane: bool,
    /// Every agent, wherever it is, rather than this session's (`-all`).
    pub all: bool,
    /// No notes in +Errors when an agent asks or fails.
    /// Where the agents keep their sessions: `~/.claude`, `~/.codex`,
    /// `~/.local/share/muse`, `~/.pi/agent`, `~/.gemini/antigravity-cli`.
    pub claude_home: PathBuf,
    pub codex_home: PathBuf,
    pub muse_home: PathBuf,
    pub pi_home: PathBuf,
    pub agy_home: PathBuf,
}

impl Opts {
    pub fn new(cwd: PathBuf, dir: PathBuf) -> Opts {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
        Opts { cwd, dir, thoughts: false, pane: false, all: false, claude_home: home.join(".claude"), codex_home: home.join(".codex"), muse_home: history::muse_home(), pi_home: history::pi_home(), agy_home: history::agy_home() }
    }
}

/// How often the slow pass runs: the agents' processes asked after,
/// and the logs and transcripts looked at whether or not a watch said
/// to, so that nothing is missed for longer than this.
const SLOW: Duration = Duration::from_secs(5);
/// How often the pane is written again with nothing new heard: the
/// minutes an agent has been quiet.
const MINUTES: Duration = Duration::from_secs(15);

/// The verbs in the pane's tools menu, in the order they are reached
/// for. The rest are unlisted: two of the three that answer a question
/// are written into the block to be B2'd where they stand (`Ask` is
/// listed, being the way to hand a question back with nothing to
/// click), and `Resume` means nothing without an id.
const VERBS: [&str; 8] = ["Open", "Goto", "Preview", "Changes", "Send", "Start", "History", "Ask"];
const UNLISTED: [&str; 3] = ["Allow", "Deny", "Resume"];

/// A transcript window.
struct Detail {
    session: String,
    w: WindowId,
    /// The file, while there is one to read.
    tail: Option<Tail>,
    parser: Box<dyn Parser>,
    wr: Writer,
    /// What we last told the window about the work behind it.
    pulsing: bool,
    /// `Send` in its tag: what is typed after the end is the prompt.
    send: RuleId,
}

/// An agent's conversation, a lens on its terminal (`View`, ⌘↩), which
/// is a face of the terminal's window (DESIGN.md "Lenses"): what
/// was asked and answered, a document (markdown in a text of the tool's,
/// which apex draws: DESIGN.md "Documents"), kept up as it goes, an
/// input strip under it for the next prompt; `View` again, the terminal
/// back; `Changes`, as in the terminal, what the agent has changed. It shows the agent running in the terminal now: after a
/// `/resume`, the session resumed, from the start of its transcript.
struct Lens {
    session: String,
    /// The words offered on it (`LENS_VERBS`), each with its rule; and
    /// those that answer a permission (`ASKING_VERBS`), offered, and in
    /// its tag, for as long as its agent asks one apex can answer.
    rules: Vec<(RuleId, &'static str)>,
    asking: Vec<(RuleId, &'static str)>,
    /// The markdown it last wrote, so that only a change is written,
    /// and the outline it last gave (a turn each).
    md: String,
    outline: Vec<(usize, String)>,
    /// The session's transcript, read as it grows, and what it has said:
    /// the whole conversation, a resumed session's before this tool saw
    /// it too. None for an agent whose hooks name no transcript (its
    /// exchanges, as the hooks told them, then).
    told: Option<Told>,
}

/// A prompt sent to an agent and not yet a turn of its conversation:
/// as the conversation shows it; when it was sent; how many prompts of
/// these words the agent's transcript had when it was first read after
/// that, with those of the same words sent before it and not yet taken
/// (one more, and this one is taken); and when the agent's hook said
/// it had a prompt of these words.
struct Pending {
    sent: page::Sent,
    at: i64,
    had: Option<usize>,
    taken: Option<i64>,
}

/// How long a prompt sent stays in a conversation with nothing to say
/// the agent has it: after the agent was last heard from with its turn
/// over (interrupted, it gives what was queued back to its own prompt),
/// or after its hook said it took one the transcript then did not show.
const SETTLE: i64 = 5000;

/// Two prompts with the same words, however they are spaced: what was
/// typed into a terminal and what the agent wrote down of it.
fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// How many prompts of these words a transcript has.
fn asked(items: &[transcript::Item], text: &str) -> usize {
    items.iter().filter(|i| matches!(i, transcript::Item::User(t) if same(t, text))).count()
}

/// What was sent to agent `a` and is still not its own, at `now`: one
/// goes when the transcript (`items`, when the conversation is read
/// from one) has a prompt of its words more than it had -- the turn it
/// is now is in its place; with no transcript, when the agent's hook
/// says it has it; and when the agent never took it -- gone, or its
/// turn over (or failed) and nothing heard for `SETTLE`: interrupted,
/// or a line that was no prompt.
fn settle(q: &mut Vec<Pending>, a: Option<&agent::Agent>, items: Option<&[transcript::Item]>, now: i64) {
    let Some(a) = a.filter(|a| a.state != State::Ended) else {
        q.clear();
        return;
    };
    let quiet = matches!(a.state, State::Idle | State::Failed);
    // (those of the same words are taken in the order sent)
    let mut ahead: Vec<String> = Vec::new();
    q.retain_mut(|p| {
        let before = ahead.iter().filter(|t| same(t, &p.sent.text)).count();
        ahead.push(p.sent.text.clone());
        if let Some(items) = items {
            let n = asked(items, &p.sent.text);
            match p.had {
                // (its hook spoke before its transcript was read: the
                // prompt there is this one)
                None if p.taken.is_some() && n > before => return false,
                None => p.had = Some(n + before),
                Some(had) if n > had => return false,
                Some(_) => {}
            }
        }
        match p.taken {
            Some(at) => items.is_some() && now - at <= SETTLE,
            None => !(quiet && now - a.last.max(p.at) > SETTLE),
        }
    });
}

/// A transcript read for a lens: the file, how it is read, what it said.
struct Told {
    tail: Tail,
    parser: Box<dyn Parser>,
    items: Vec<crate::transcript::Item>,
}

impl Lens {
    /// The word rule `r` of this lens is for.
    fn word(&self, r: RuleId) -> Option<&'static str> {
        self.rules.iter().chain(&self.asking).find(|(x, _)| *x == r).map(|(_, v)| *v)
    }
}

/// An agent's open preview and the exchange it is showing.
struct Page {
    session: String,
    at: Option<usize>,
    back: RuleId,
    fwd: RuleId,
    latest: RuleId,
}

#[derive(Clone, Copy)]
enum PageNav {
    Back,
    Fwd,
    Latest,
}

pub struct Pane {
    t: Tool,
    /// The overview window, when `-a` asked for one.
    w: Option<WindowId>,
    opts: Opts,
    agents: Agents,
    /// Each session's log, read as it grows.
    logs: HashMap<String, Tail>,
    /// What the window says: the header, the blocks and where they
    /// start, the footer.
    header: String,
    blocks: Vec<(String, String)>,
    starts: Vec<usize>,
    footer: String,
    details: HashMap<WindowId, Detail>,
    /// The pages open, each showing one of an agent's exchanges.
    pages: HashMap<WindowId, Page>,
    /// The diff windows open, by agent.
    diffs: HashMap<WindowId, String>,
    /// The conversations that are lenses on agents' terminals, each by
    /// the face it is: its window is the terminal's.
    lenses: HashMap<FaceRef, Lens>,
    /// What was in a lens's input strip, not sent, when it went: put back
    /// the next time, by agent.
    drafts: HashMap<String, String>,
    /// The prompts sent to each agent from here that it has not taken
    /// yet, by session, in the order sent: its conversation shows them
    /// at its end until it does (`settle`).
    sent: HashMap<String, Vec<Pending>>,
    /// Where each agent's conversation was scrolled to when last seen, by
    /// session: the first rune it showed (`note_spot`). A lens made again
    /// opens there.
    spots: HashMap<String, usize>,
    /// The history window, while `History` has one open, and the
    /// sessions it last listed, by id, which is what an id B3'd
    /// anywhere is looked up in.
    hist: Option<WindowId>,
    past: HashMap<String, Past>,
    verbs: HashMap<RuleId, &'static str>,
    /// B3 anywhere in a block of the pane's, when there is a pane.
    look: Option<RuleId>,
    /// B3 on a session's id anywhere: its transcript.
    look_any: RuleId,
    pulsing: bool,
    /// Whether we have written the pane since we last said it was
    /// clean.
    dirty: bool,
    last_slow: Instant,
    last_render: Instant,
    home: Option<String>,
    /// The watcher, and each directory watched with how many
    /// transcripts want it (the logs' directory is wanted always).
    watcher: Option<RecommendedWatcher>,
    woken: mpsc::Receiver<()>,
    watched: BTreeMap<PathBuf, usize>,
    /// Our presence file, which says to the hooks that there is a pane
    /// to ask.
    presence: PathBuf,
    /// This session's id: an agent whose hooks recorded it runs here.
    session: String,
    /// The agents' own windows in this session, with the verbs offered
    /// on each: the ones for as long as the agent runs, and the ones
    /// for as long as it asks.
    targets: HashMap<WindowId, Target>,
    /// `CopyContext`, in every text window.
    copy: Vec<RuleId>,
    /// The notification raised for each agent that wants you, by the
    /// agent's session.
    flags: HashMap<String, Flag>,
    /// The windows given a status for the agent in them, and what it said.
    said: HashMap<WindowId, apex_tool::Status>,
    /// The windows given an agent's icon, and which (`sync_icons`).
    iconed: HashMap<WindowId, &'static str>,
}

/// How an agent stands, as its window's status (OSC 7501's states): at
/// work, as far along as its plan is done, what the call it runs is
/// doing ("Running make"; between calls, "Working"); blocked on the
/// call it asks leave for, with the words that answer it while apex can
/// (`Agent::answerable` at `now`: they are in its conversation and on
/// its window), or on a question that is its own prompt's to take, and
/// that it is answered there; its turn over, done until the user has
/// `seen` it and idle after; failed, and why; once it has ended,
/// nothing. The one account of it: the handle,
/// the sidebar and the foot of its conversation (a document's foot is
/// its window's status) all say this.
fn status_of(a: &agent::Agent, seen: bool, now: i64) -> Option<apex_tool::Status> {
    use crate::transcript::brief;
    use apex_tool::{Kind, State as S, Status};
    Some(match a.state {
        State::Working => Status::new(S::Working).progress(a.plan.map(|(done, of)| (done * 100 / of.max(1)).min(100) as u8)).msg(a.running.last().map(|(_, t)| brief(&page::activity(t))).unwrap_or_else(|| "Working".into())),
        State::Starting => Status::new(S::Working).msg("Starting"),
        State::Asking => match &a.asked {
            Some(call) if a.answerable(now) => Status::new(S::Blocked).kind(Some(Kind::Permission)).msg(format!("{} — Allow, Deny or Ask", brief(call))),
            // answered by apex and not yet by its hook, or handed on
            Some(call) if a.decided.as_deref().is_some_and(|d| d != "ask") => Status::new(S::Blocked).kind(Some(Kind::Permission)).msg(brief(call)),
            Some(call) => Status::new(S::Blocked).kind(Some(if a.asking.is_some() { Kind::Permission } else { Kind::Question })).msg(format!("{} — answer in its terminal (⌘↩)", brief(call))),
            None => Status::new(S::Blocked).kind(Some(Kind::Question)).msg("Answer in its terminal (⌘↩)"),
        },
        State::Idle if seen => Status::new(S::Idle),
        State::Idle => Status::new(S::Done),
        State::Failed => Status::new(S::Error).msg(a.why.as_deref().map(brief).unwrap_or_default()),
        State::Ended => return None,
    })
    // (an empty message is none)
    .map(|s| Status { msg: s.msg.filter(|m| !m.is_empty()), ..s })
}

/// An agent's terminal in this session, and what is offered on it.
struct Target {
    session: String,
    rules: Vec<RuleId>,
    asking: Vec<RuleId>,
}

/// The notification apex raised for one agent's status, on its window,
/// as the user has dealt with it.
struct Flag {
    window: WindowId,
    /// What the agent wanted when it was raised.
    state: State,
    /// It has been seen raised: until then, not seeing it is the daemon
    /// not having said so yet, and not the user having taken it.
    raised: bool,
    /// The user has taken it, or used the window: the agent is seen.
    dismissed: bool,
}

/// The most recently active agent in each window of this apex session.
/// A terminal can be reused for another provider session; its verbs and
/// notification belong to the new session, not the first one seen there.
fn current_in_windows<'a>(agents: &'a Agents, session: &str, windows: &[WindowId], pane: Option<WindowId>) -> Vec<(WindowId, &'a agent::Agent)> {
    let mut current = BTreeMap::new();
    for a in agents.ordered() {
        if session.is_empty() || a.apex.as_deref() != Some(session) {
            continue;
        }
        let Some(w) = a.win.map(WindowId).filter(|w| windows.contains(w) && Some(*w) != pane) else { continue };
        let newer = current.get(&w).is_none_or(|old: &&agent::Agent| (a.last, a.started, a.session.as_str()) > (old.last, old.started, old.session.as_str()));
        if newer {
            current.insert(w, a);
        }
    }
    current.into_iter().collect()
}

/// The verbs on an agent's own window: the transcript, named as
/// apex-acp names its own; the page; the changes.
const TARGET_VERBS: [&str; 4] = ["Transcript", "Preview", "Changes", "View"];
const ASKING_VERBS: [&str; 3] = ["Allow", "Deny", "Ask"];
/// The words on an agent's conversation: the terminal back, what is in
/// the strip sent, the agent's changes, its turn interrupted; and its
/// transcript, which has the whole of what the conversation says some
/// of (a fold says so where it has cut, and the word there is B2'd).
const LENS_VERBS: [&str; 5] = ["View", "Send", "Changes", "Stop", "Transcript"];

impl Pane {
    /// The tool, attached to session `session` of the daemon at `socket`.
    pub fn run(socket: &std::path::Path, session: &str, opts: Opts) -> apex_tool::Result<()> {
        let t = Tool::attach_to(socket, session, "agent")?;
        Pane::start(t, opts)?.serve()
    }

    /// The tool, its windows made and written once; `serve` keeps it.
    pub fn start(mut t: Tool, opts: Opts) -> apex_tool::Result<Pane> {
        let mut verbs = HashMap::new();
        // the overview window, with `-a`, and the verbs that mean
        // something only in it: each with dot in a block or the agent
        // named after it, and B3 anywhere in a block. Without it the
        // tool has no window of its own, and what it offers is offered
        // on the agents' own windows instead
        let (w, look) = if opts.pane {
            let dir = format!("{}/", opts.cwd.display().to_string().trim_end_matches('/'));
            let w = t.new_scratch(&dir, Some("agent"))?;
            let _ = t.set_owner(w, true);
            let _ = t.set_tag(w, &format!("Look {}", VERBS.join(" ")));
            for v in VERBS {
                verbs.insert(t.offer(Rule::verb(v).window(w))?, v);
            }
            for v in UNLISTED {
                verbs.insert(t.offer(Rule::verb(v).window(w).unlisted())?, v);
            }
            (Some(w), Some(t.offer(Rule::plumb().window(w).priority(10))?))
        } else {
            (None, None)
        };
        // a hex word with the shape of an id, wherever it is: one that
        // names no session of ours is handed back, and B3 does what it
        // always does with it
        let look_any = t.offer(Rule::plumb().text(r"[0-9a-fA-F]{6,}(-[0-9a-fA-F]{4,})*").priority(-1))?;
        // a selection, with where it is, for an agent's prompt
        let mut copy = Vec::new();
        for kind in [WinKind::File, WinKind::Dir, WinKind::Errors, WinKind::Output] {
            copy.push(t.offer(Rule::verb("CopyContext").kind(kind))?);
        }
        let home = std::env::var("HOME").ok();
        // a change under a watched directory wakes the loop; what it
        // was is not said, since looking is cheap and the watch is
        // only ever the reason to
        let (tx, woken) = mpsc::channel();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if is_change(&ev.kind) {
                    let _ = tx.send(());
                }
            }
        })
        .ok();
        // the directory must be there to be watched: a hook makes it
        // otherwise, and the watch would miss the making. And we say we
        // are here, for the hooks that have a question
        let _ = std::fs::create_dir_all(event::panes_dir(&opts.dir));
        let presence = event::panes_dir(&opts.dir).join(std::process::id().to_string());
        let _ = std::fs::write(&presence, b"");
        let (session, _) = t.session();
        // the agents' icons, the session's from here on
        for (name, outline, filled) in ICONS {
            let _ = t.offer_icon(name, outline, filled);
        }
        let mut pane = Pane { t, w, opts, agents: Agents::default(), logs: HashMap::new(), header: String::new(), blocks: Vec::new(), starts: Vec::new(), footer: String::new(), details: HashMap::new(), pages: HashMap::new(), diffs: HashMap::new(), lenses: HashMap::new(), drafts: HashMap::new(), sent: HashMap::new(), spots: HashMap::new(), hist: None, past: HashMap::new(), verbs, look, look_any, pulsing: false, dirty: false, last_slow: Instant::now(), last_render: Instant::now(), home, watcher, woken, watched: BTreeMap::new(), presence, session, targets: HashMap::new(), copy, flags: HashMap::new(), said: HashMap::new(), iconed: HashMap::new() };
        let dir = pane.opts.dir.clone();
        pane.watch(&dir);
        pane.look()?;
        pane.sweep();
        pane.render()?;
        pane.sync_targets()?;
        pane.sync_flags();
        // (not left to the first pass: with no change to wake it, that
        // is the slow one)
        pane.sync_status();
        pane.sync_icons();
        Ok(pane)
    }

    /// Until the pane is deleted, or -- with no pane of our own -- the
    /// session is over.
    pub fn serve(&mut self) -> apex_tool::Result<()> {
        loop {
            let woken = self.woken.try_iter().count() > 0;
            let slow = self.last_slow.elapsed() >= SLOW;
            if woken || slow {
                if slow {
                    self.last_slow = Instant::now();
                    self.check_alive();
                    let _ = std::fs::write(&self.presence, b"");
                }
                // the transcripts first, so that a hook speaking of a
                // call finds its line already there
                self.tick_details()?;
                self.look()?;
                self.sweep();
                self.render()?;
                self.render_lenses()?;
                self.sync_targets()?;
                self.sync_flags();
                self.sync_status();
                self.sync_icons();
            } else if self.last_render.elapsed() >= MINUTES {
                self.render()?;
            }
            let ev = match self.t.next_event(Some(Duration::from_millis(20))) {
                Err(e) if e.is_closed() => return Ok(()),
                r => r?,
            };
            match ev {
                None if self.w.is_some_and(|w| !self.t.windows().iter().any(|x| x.id == w)) => return Ok(()),
                None if self.w.is_none() && !self.t.alive() => return Ok(()),
                None => {}
                Some(Event::Deleted { window }) if Some(window) == self.w => return Ok(()),
                // a conversation taken away (Del in it, or a face under
                // it gone), or its terminal closed
                Some(Event::Unfaced { face }) => self.drop_lens(face),
                Some(Event::Deleted { window }) => {
                    // (a terminal closed takes its conversation with it,
                    // whichever of the two is said first)
                    let on: Vec<FaceRef> = self.lenses.keys().copied().filter(|f| f.window == window).collect();
                    for face in on {
                        self.drop_lens(face);
                    }
                    if let Some(page) = self.pages.remove(&window) {
                        self.t.withdraw(page.back);
                        self.t.withdraw(page.fwd);
                        self.t.withdraw(page.latest);
                    }
                    self.diffs.remove(&window);
                    if self.hist == Some(window) {
                        self.hist = None;
                    }
                    if let Some(d) = self.details.remove(&window) {
                        self.t.withdraw(d.send);
                        if let Some(dir) = d.tail.as_ref().and_then(|t| t.path.parent()).map(Path::to_path_buf) {
                            self.unwatch(&dir);
                        }
                    }
                }
                // (a face on a transcript's window has a text of its own)
                Some(Event::Edit(e)) if e.face.is_none() => {
                    if let Some(d) = self.details.get_mut(&e.window) {
                        d.wr.shift(e.q0, e.nd, e.text.chars().count());
                    }
                }
                Some(Event::Plumb(p)) if self.copy.contains(&p.rule) => {
                    let taken = self.copy_context(p.body(), p.at)?;
                    self.t.answer(&p, taken)?;
                }
                Some(Event::Plumb(p)) => {
                    let page_nav = p.window.and_then(|w| {
                        self.pages.get(&w).and_then(|page| {
                            if p.rule == page.back {
                                Some((w, PageNav::Back))
                            } else if p.rule == page.fwd {
                                Some((w, PageNav::Fwd))
                            } else if p.rule == page.latest {
                                Some((w, PageNav::Latest))
                            } else {
                                None
                            }
                        })
                    });
                    // in an agent's own window, the verb means that agent
                    // (in the terminal itself: a word in a face of its
                    // window is that face's)
                    let target = p.window.filter(|_| p.face.is_none()).and_then(|w| self.targets.get(&w).map(|t| t.session.clone()));
                    // a word in a conversation lens
                    let lens = p.body().and_then(|w| self.lenses.get(&w).and_then(|l| l.word(p.rule)).map(|v| (w, v)));
                    let taken = match (page_nav, self.verbs.get(&p.rule).copied(), target) {
                        _ if lens.is_some() => {
                            let (w, v) = lens.unwrap();
                            self.lens_verb(w, v, &p.text)?
                        }
                        (None, Some("View"), Some(key)) => self.view_for(p.window.unwrap(), &key)?,
                        (Some((w, nav)), _, _) => self.navigate_page(w, nav)?,
                        (None, Some(v), Some(key)) => self.verb_for(v, &key)?,
                        (None, Some(v), None) => self.verb(v, &p.text, p.at)?,
                        (None, None, _) if Some(p.rule) == self.look => self.open_at(p.sel.or(p.at))?,
                        (None, None, _) if p.rule == self.look_any => self.open_id(&p.text)?,
                        (None, None, _) => match p.window.and_then(|w| self.details.get(&w).map(|d| (d.send, w))) {
                            Some((send, w)) if send == p.rule => self.send_from_detail(w, &p.text)?,
                            _ => false,
                        },
                    };
                    self.t.answer(&p, taken)?;
                }
                Some(_) => {}
            }
        }
    }

    /// A verb in an agent's own window: about that agent, whatever dot
    /// or the words say.
    fn verb_for(&mut self, v: &str, key: &str) -> apex_tool::Result<bool> {
        match v {
            "Transcript" => {
                self.open_detail(key)?;
                Ok(true)
            }
            "Preview" => self.preview_for(key),
            "Changes" => self.changes_for(key),
            "Allow" | "Deny" | "Ask" => self.decide_for(v, key),
            _ => Ok(false),
        }
    }

    /// The agents running in terminals of this session, and what is
    /// offered on their windows: verbs for as long as the agent runs,
    /// and the three that answer a permission for as long as it asks
    /// one apex can answer (`Agent::answerable`).
    /// A window gone, or an agent gone, takes its verbs away.
    fn sync_targets(&mut self) -> apex_tool::Result<()> {
        let windows: Vec<WindowId> = self.t.windows().iter().map(|x| x.id).collect();
        let now = event::now_ms();
        // what should be targeted now
        let want: Vec<(WindowId, String, bool)> = current_in_windows(&self.agents, &self.session, &windows, self.w)
            .into_iter()
            .map(|(w, a)| (w, a.session.clone(), a.answerable(now)))
            .collect();
        // gone: the window, or the agent, or another agent in its place
        let stale: Vec<WindowId> = self.targets.iter().filter(|(w, t)| !want.iter().any(|(ww, s, _)| ww == *w && *s == t.session)).map(|(w, _)| *w).collect();
        for w in stale {
            if let Some(t) = self.targets.remove(&w) {
                for r in t.rules.into_iter().chain(t.asking) {
                    self.verbs.remove(&r);
                    self.t.withdraw(r);
                }
            }
        }
        for (w, session, asking) in want {
            if !self.targets.contains_key(&w) {
                let mut rules = Vec::new();
                for v in TARGET_VERBS {
                    // (View puts the conversation on: a lens the agent's
                    // window has, and its tag says so, on it or not)
                    let rule = Rule::verb(v).window(w).priority(5);
                    let r = self.t.offer(if v == "View" { rule.lens("conversation") } else { rule })?;
                    self.verbs.insert(r, v);
                    rules.push(r);
                }
                self.targets.insert(w, Target { session: session.clone(), rules, asking: Vec::new() });
            }
            let t = self.targets.get_mut(&w).expect("just made");
            if asking && t.asking.is_empty() {
                for v in ASKING_VERBS {
                    let r = self.t.offer(Rule::verb(v).window(w).priority(5))?;
                    self.verbs.insert(r, v);
                    t.asking.push(r);
                }
            } else if !asking && !t.asking.is_empty() {
                for r in std::mem::take(&mut t.asking) {
                    self.verbs.remove(&r);
                    self.t.withdraw(r);
                }
            }
        }
        Ok(())
    }

    /// `CopyContext` in a window (in the body of it that shows): its selection, or the line at dot when
    /// the selection is empty, headed by where it is and fenced, into the
    /// snarf buffer and the clipboard, for whatever prompt it goes into.
    fn copy_context(&mut self, w: Option<FaceRef>, at: Option<Range>) -> apex_tool::Result<bool> {
        let Some(w) = w else { return Ok(false) };
        let at = match at {
            Some(r) => r,
            None => self.t.selection(w)?,
        };
        let text = self.t.read(w)?;
        let r = context_range(&text, at);
        let sel: String = text.chars().skip(r.q0).take(r.q1 - r.q0).collect();
        let line = text.chars().take(r.q0).filter(|c| *c == '\n').count() + 1;
        let name = self.t.window(w).map(|i| i.path).unwrap_or_default();
        self.t.snarf(&quoted(&name, line, &sel))?;
        Ok(true)
    }

    // ---- the notifications ----

    /// Whether the user has seen each agent that wants them -- its turn
    /// over and the next prompt theirs, a question of its own to answer,
    /// or a turn that failed. Its window's status says so (`status_of`),
    /// and apex raises the window's notification from that, and lowers
    /// it when the agent is back at work or gone. Taken, or the window
    /// used, the agent is seen (`dismissed`): its done turn idle, until
    /// it wants something afresh. An agent with no window here (one
    /// elsewhere, with `-all`) has none; one that says what it is doing
    /// itself (OSC 7501: Claude Code does) has its window's status, and
    /// so its notification, from that, and none of this.
    fn sync_flags(&mut self) {
        if self.session.is_empty() {
            return;
        }
        let windows: Vec<WindowId> = self.t.windows().iter().map(|x| x.id).collect();
        let want: Vec<(String, WindowId, State)> = current_in_windows(&self.agents, &self.session, &windows, self.w)
            .into_iter()
            .filter(|(_, a)| matches!(a.state, State::Idle | State::Asking | State::Failed))
            // an agent saying what it is doing itself (OSC 7501): apex
            // has its window's status from that
            .filter(|(w, _)| self.t.term_status(*w).is_empty())
            .map(|(w, a)| (a.session.clone(), w, a.state))
            .collect();
        // back at work, gone, moved, or wanting something else: forgotten
        self.flags.retain(|s, f| want.iter().any(|(k, w, st)| k == s && *w == f.window && *st == f.state));
        for (key, w, state) in want {
            let on = self.t.notified(w);
            let f = self.flags.entry(key).or_insert(Flag { window: w, state, raised: false, dismissed: false });
            f.dismissed |= f.raised && !on;
            f.raised |= on;
        }
    }

    /// Each agent's window says how the agent stands, as a program
    /// speaking OSC 7501 would (`status_of`): at work, its handle turning
    /// (filled as far as its plan is done), the call it runs beside its
    /// label and in the sidebar; asking; its turn done, not yet seen;
    /// failed. The agent gone, the window says nothing. The status is
    /// this tool's, so it dying leaves none behind. Not for an agent
    /// saying it itself (OSC 7501), whose window's status apex takes
    /// from that.
    fn sync_status(&mut self) {
        if self.session.is_empty() {
            return;
        }
        let windows: Vec<WindowId> = self.t.windows().iter().map(|x| x.id).collect();
        let now = event::now_ms();
        let want: HashMap<WindowId, apex_tool::Status> = current_in_windows(&self.agents, &self.session, &windows, self.w)
            .into_iter()
            .filter(|(w, _)| self.t.term_status(*w).is_empty())
            .filter_map(|(w, a)| {
                // done until the user has seen it (taken its notification)
                let seen = self.flags.get(&a.session).is_none_or(|f| f.dismissed);
                status_of(a, seen, now).map(|s| (w, s))
            })
            .collect();
        let gone: Vec<WindowId> = self.said.keys().copied().filter(|w| !want.contains_key(w)).collect();
        for w in gone {
            self.said.remove(&w);
            if self.t.term_status(w).is_empty() {
                let _ = self.t.set_status(w, None);
            }
        }
        for (w, s) in want {
            if self.said.get(&w) != Some(&s) {
                let _ = self.t.set_status(w, Some(s.clone()));
                self.said.insert(w, s);
            }
        }
    }

    /// Each agent's window says what it is by its icon: the agent's own
    /// (`ICONS`), for as long as the agent is in it. The agent gone, the
    /// window is a terminal again and says nothing.
    fn sync_icons(&mut self) {
        if self.session.is_empty() {
            return;
        }
        let windows: Vec<WindowId> = self.t.windows().iter().map(|x| x.id).collect();
        let want: HashMap<WindowId, &'static str> = current_in_windows(&self.agents, &self.session, &windows, self.w).into_iter().map(|(w, a)| (w, icon_of(&a.kind))).collect();
        let gone: Vec<WindowId> = self.iconed.keys().copied().filter(|w| !want.contains_key(w)).collect();
        for w in gone {
            // (ours to take back only while it is still what we said)
            if let Some(was) = self.iconed.remove(&w) {
                if self.t.window(w).is_some_and(|i| i.meta.get(apex_tool::meta::ICON).map(String::as_str) == Some(was)) {
                    let _ = self.t.set_icon(w, None);
                }
            }
        }
        for (w, name) in want {
            if self.iconed.get(&w) != Some(&name) {
                // (one that failed is tried again, the next pass)
                if self.t.set_icon(w, Some(name)).is_ok() {
                    self.iconed.insert(w, name);
                }
            }
        }
    }

    /// A verb of the pane's.
    fn verb(&mut self, v: &str, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        match v {
            "Open" => self.open_verb(args, at),
            "Goto" => self.goto_verb(args, at),
            "Preview" => self.preview_verb(args, at),
            "Changes" => self.changes_verb(args, at),
            "Send" => self.send_verb(args, at),
            "Start" => self.start_verb(args),
            "Resume" => self.resume_verb(args),
            "History" => self.toggle_history(),
            "Allow" | "Deny" | "Ask" => self.decide(v, at),
            _ => Ok(false),
        }
    }

    // ---- the watches ----

    /// Watch a directory, one more wanting it.
    fn watch(&mut self, dir: &Path) {
        let n = self.watched.entry(dir.to_path_buf()).or_insert(0);
        *n += 1;
        if *n == 1 {
            if let Some(w) = self.watcher.as_mut() {
                let _ = w.watch(dir, RecursiveMode::NonRecursive);
            }
        }
    }

    /// One fewer wanting it; unwatched when none does.
    fn unwatch(&mut self, dir: &Path) {
        let Some(n) = self.watched.get_mut(dir) else { return };
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.watched.remove(dir);
            if let Some(w) = self.watcher.as_mut() {
                let _ = w.unwatch(dir);
            }
        }
    }

    // ---- the logs ----

    /// What the logs say that they did not last time.
    fn look(&mut self) -> apex_tool::Result<()> {
        let Ok(rd) = std::fs::read_dir(&self.opts.dir) else { return Ok(()) };
        let mut seen = Vec::new();
        for e in rd.flatten() {
            let path = e.path();
            if !path.is_file() {
                continue;
            }
            let Some(session) = event::session_of(&path) else { continue };
            seen.push(session.clone());
            let tail = self.logs.entry(session.clone()).or_insert_with(|| Tail::new(path));
            let lines = tail.lines();
            if lines.is_empty() {
                continue;
            }
            for ev in event::events(&lines) {
                if std::env::var_os("APEX_AGENT_DEBUG").is_some() {
                    eprintln!("agent: {} {} {:?}", ev.session, ev.event, ev.title);
                }
                let was = self.agents.get(&ev.session).map(|a| a.state);
                self.agents.apply(&ev);
                self.heard(&ev, was)?;
            }
        }
        // a log taken away is an agent gone
        let gone: Vec<String> = self.logs.keys().filter(|s| !seen.contains(s)).cloned().collect();
        for s in gone {
            self.logs.remove(&s);
            self.ended(&s)?;
        }
        Ok(())
    }

    /// A hook's word about a call, in the transcript window when one is
    /// open: running, wanted, refused. A turn's end, in the page. An
    /// agent come to want you is said by its window's status alone
    /// (`statuses`), not again in +Errors.
    fn heard(&mut self, ev: &event::Event, _was: Option<State>) -> apex_tool::Result<()> {
        if ev.event == "Stop" {
            self.show_page(&ev.session)?;
        }
        // a prompt the agent has: the first of those sent from here with
        // its words is taken (`settle` takes it away once the
        // conversation has it); and one sent to an agent that had
        // nothing to do was to be its next prompt -- another is, so it
        // was not taken as one
        if let (true, Some(text), Some(q)) = (matches!(ev.event.as_str(), "UserPromptSubmit" | "PreInvocation"), ev.text.as_deref(), self.sent.get_mut(&ev.session)) {
            if let Some(p) = q.iter_mut().find(|p| p.taken.is_none() && p.at <= ev.ms + 1000 && same(&p.sent.text, text)) {
                p.taken = Some(ev.ms);
            }
            q.retain(|p| p.sent.queued || p.taken.is_some() || p.at > ev.ms + 1000);
        }
        let Some(d) = self.details.values_mut().find(|d| d.session == ev.session) else { return Ok(()) };
        let glyph = match ev.event.as_str() {
            "PreToolUse" => Some("▶"),
            "PermissionRequest" => Some("?"),
            "PermissionDenied" | "PostToolUseFailure" => Some("✗"),
            "Decision" if ev.kind.as_deref() == Some("deny") => Some("✗"),
            "Decision" if ev.kind.as_deref() == Some("allow") => Some("▶"),
            _ => None,
        };
        // (what is asked and answered is about the call as the transcript
        // names it, which the request may not)
        let id = match ev.event.as_str() {
            "PermissionRequest" | "Decision" => self.agents.get(&ev.session).and_then(|a| a.asked_call.clone()).or_else(|| ev.call.clone()),
            _ => ev.call.clone(),
        };
        if let (Some(id), Some(g)) = (&id, glyph) {
            if let Some(op) = d.wr.glyph(id, g) {
                apply(&mut self.t, d.w, op)?;
            }
        }
        Ok(())
    }

    /// An agent gone: its block goes, its transcript window says so.
    fn ended(&mut self, session: &str) -> apex_tool::Result<()> {
        self.agents.remove(session);
        if let Some(d) = self.details.values_mut().find(|d| d.session == session) {
            let ops = d.wr.item(&transcript::Item::Note("the agent is gone".to_string()));
            for op in ops {
                apply(&mut self.t, d.w, op)?;
            }
            if d.pulsing {
                d.pulsing = false;
                let _ = self.t.set_status(d.w, None);
            }
        }
        Ok(())
    }

    /// Sessions over are cleaned away, log and all; those whose
    /// process is gone were found so by `check_alive`.
    /// A log written to since it was read is not cleaned away: an agent
    /// resumed (`claude --resume`, as a restored terminal starts it again)
    /// keeps its session, and its `SessionStart` can land in the log of
    /// the process that ended as the tool reads the others -- the two
    /// start together when the daemon does. What was written is taken
    /// as any is, and the agent, begun again, stays.
    fn sweep(&mut self) {
        let over: Vec<String> = self.agents.map.values().filter(|a| a.state == State::Ended).map(|a| a.session.clone()).collect();
        for s in over {
            match self.logs.get_mut(&s).map(|t| t.take_away()) {
                Some(event::Swept::Kept(lines)) => {
                    for ev in event::events(&lines) {
                        let was = self.agents.get(&ev.session).map(|a| a.state);
                        self.agents.apply(&ev);
                        let _ = self.heard(&ev, was);
                    }
                }
                swept => {
                    if swept.is_none() {
                        let _ = std::fs::remove_file(event::log_path(&self.opts.dir, &s));
                    }
                    self.logs.remove(&s);
                    let _ = self.ended(&s);
                }
            }
        }
    }

    /// An agent killed outright sends no `SessionEnd`: its process is
    /// asked after instead.
    fn check_alive(&mut self) {
        for a in self.agents.map.values_mut() {
            if a.state == State::Ended {
                continue;
            }
            if let Some(pid) = a.pid {
                if !event::alive(pid as i32) {
                    a.state = State::Ended;
                }
            }
        }
    }

    // ---- the pane ----

    /// The directory the pane's name filters by, unless `-all`.
    fn under(&self) -> Option<String> {
        if self.opts.all {
            return None;
        }
        let d = self.opts.cwd.display().to_string();
        let home = self.home.as_deref().unwrap_or("");
        // a pane in the home directory, or the root, is one of everything
        if d.trim_end_matches('/') == home.trim_end_matches('/') || d == "/" {
            return None;
        }
        Some(d)
    }

    /// What the windows should say now: the pane, when there is one,
    /// and the pulse of each transcript whose agent is at work.
    fn render(&mut self) -> apex_tool::Result<()> {
        self.last_render = Instant::now();
        if let Some(w) = self.w {
            self.render_pane(w)?;
        }
        // each transcript's handle pulses while its agent works
        let mut pulse = Vec::new();
        for d in self.details.values_mut() {
            let on = self.agents.get(&d.session).is_some_and(|a| a.state == State::Working);
            if on != d.pulsing {
                d.pulsing = on;
                pulse.push((d.w, on));
            }
        }
        for (w, on) in pulse {
            let _ = self.t.set_status(w, on.then(|| apex_tool::Status::new(apex_tool::State::Working)));
        }
        Ok(())
    }

    /// The pane as it should read now, written where it differs: a block
    /// that changed is written in place, and the whole only when the
    /// blocks are not the ones they were, in the order they were.
    fn render_pane(&mut self, w: WindowId) -> apex_tool::Result<()> {
        let now = event::now_ms();
        let under = self.under();
        // this session's agents, unless `-all`; and, outside a session
        // of apex's, those under the directory the pane is named for
        let session = (!self.opts.all && !self.session.is_empty()).then_some(self.session.as_str());
        let (header, blocks, footer) = agent::pane(&self.agents.ordered(), now, self.home.as_deref(), under.as_deref(), session);
        let same_keys = header == self.header && footer == self.footer && blocks.len() == self.blocks.len() && blocks.iter().zip(&self.blocks).all(|(a, b)| a.0 == b.0);
        if same_keys {
            // last first, so that what comes before keeps its offsets
            for i in (0..blocks.len()).rev() {
                if blocks[i].1 != self.blocks[i].1 {
                    let (q0, q1) = (self.starts[i], self.starts[i] + self.blocks[i].1.chars().count());
                    self.t.replace(w, q0, q1, &blocks[i].1)?;
                    self.dirty = true;
                }
            }
        } else {
            let (text, _) = agent::pane_text(&header, &blocks, &footer);
            self.t.replace(w, 0, END, &text)?;
            self.dirty = true;
        }
        let (_, starts) = agent::pane_text(&header, &blocks, &footer);
        self.header = header;
        self.blocks = blocks;
        self.starts = starts;
        self.footer = footer;
        // the handle pulses while any agent works, as the agent's own
        // window would
        let working = self.agents.working();
        if working != self.pulsing {
            self.pulsing = working;
            let _ = self.t.set_status(w, working.then(|| apex_tool::Status::new(apex_tool::State::Working)));
        }
        // and is clean while none does: what it says is whole, and
        // nothing is going on behind it. Written while agents work, it
        // is dirty as any window a program is writing is, and the
        // pulse says why
        if !working && self.dirty {
            self.dirty = false;
            let _ = self.t.set_clean(w);
        }
        Ok(())
    }

    /// The block the character at `at` is in.
    fn block_at(&self, at: usize) -> Option<&str> {
        for (i, (key, text)) in self.blocks.iter().enumerate() {
            let q0 = self.starts[i];
            if at >= q0 && at < q0 + text.chars().count() {
                return Some(key);
            }
        }
        None
    }

    /// B3 in the pane: the agent under the pointer, opened. Outside any
    /// block it is handed back, and B3 does what it always does.
    fn open_at(&mut self, at: Option<Range>) -> apex_tool::Result<bool> {
        let Some(r) = at else { return Ok(false) };
        let Some(key) = self.block_at(r.q0).map(String::from) else { return Ok(false) };
        self.open_detail(&key)?;
        Ok(true)
    }

    /// B3 on an id anywhere: an agent's transcript, or a past
    /// session's. A word that names neither is handed back.
    fn open_id(&mut self, text: &str) -> apex_tool::Result<bool> {
        let want = text.trim();
        if let Some(key) = self.agents.by_id(want).map(|a| a.session.clone()) {
            self.open_detail(&key)?;
            return Ok(true);
        }
        let hits: Vec<Past> = self.past.values().filter(|p| p.id.starts_with(want)).cloned().collect();
        if let [one] = hits.as_slice() {
            self.open_past(one.clone())?;
            return Ok(true);
        }
        Ok(false)
    }

    /// The agent a verb means: with words after it, the one whose id
    /// begins so (or whose kind or directory is named); without, the
    /// one dot is in, or the only one there is. `None` when there is no
    /// such one, and +Errors says why, unless dot is simply outside any
    /// block with nothing to choose from.
    fn meant(&mut self, verb: &str, args: &str, at: Option<Range>) -> apex_tool::Result<Option<String>> {
        let want = args.trim();
        if want.is_empty() {
            if let Some(key) = at.and_then(|r| self.block_at(r.q0).map(String::from)) {
                return Ok(Some(key));
            }
            return match self.blocks.len() {
                0 => Ok(None),
                1 => Ok(Some(self.blocks[0].0.clone())),
                n => {
                    self.t.errors(None, &format!("{verb}: which of the {n}? B2 it with dot in the agent's block, or say its id: {verb} ID\n"))?;
                    Ok(None)
                }
            };
        }
        let canon = crate::install::canonical(want);
        let keys: Vec<String> = self.agents.ordered().iter().filter(|a| a.session.starts_with(want) || a.kind == want || canon == Some(a.kind.as_str()) || a.cwd.ends_with(want)).map(|a| a.session.clone()).collect();
        match keys.as_slice() {
            [one] => Ok(Some(one.clone())),
            [] => {
                self.t.errors(None, &format!("{verb} {want}: no such agent\n"))?;
                Ok(None)
            }
            many => {
                self.t.errors(None, &format!("{verb} {want}: {} agents match; say more of the id\n", many.len()))?;
                Ok(None)
            }
        }
    }

    /// `Open`: the agent's transcript.
    fn open_verb(&mut self, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        match self.meant("Open", args, at)? {
            Some(key) => {
                self.open_detail(&key)?;
                Ok(true)
            }
            None => Ok(!args.trim().is_empty()),
        }
    }

    /// `Goto`: the window the agent was started in, in whatever session
    /// that was -- the hooks carry the `apexsession` and `winid` apex
    /// put in its environment -- so the pane is a way straight to any
    /// agent. One started outside apex has nowhere to go to, and
    /// +Errors says so.
    fn goto_verb(&mut self, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        let Some(key) = self.meant("Goto", args, at)? else { return Ok(!args.trim().is_empty()) };
        let Some(a) = self.agents.get(&key) else { return Ok(true) };
        let (kind, short) = (a.kind.clone(), a.short());
        match (a.apex.clone(), a.win) {
            (Some(session), Some(win)) => self.t.switch(&session, Some(WindowId(win)))?,
            _ => self.t.errors(None, &format!("Goto {short}: {kind} was not started in an apex window\n"))?,
        }
        Ok(true)
    }

    // ---- answering ----

    /// `Allow`, `Deny`, `Ask`: apex's answer to the permission an
    /// agent is asking -- in the pane, on the agent's window or in its
    /// conversation, all by this one way -- written into its log as a
    /// `Decision`, which is the record of it and what the hook, waiting,
    /// reads. `Ask` hands
    /// the question to the agent's own prompt. With dot outside any
    /// block, the one agent asking is meant.
    fn decide(&mut self, word: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        let key = match at.and_then(|r| self.block_at(r.q0).map(String::from)) {
            Some(k) => k,
            None => {
                let asking: Vec<String> = self.agents.ordered().into_iter().filter(|a| a.state == State::Asking && a.decided.is_none()).map(|a| a.session.clone()).collect();
                match asking.as_slice() {
                    [one] => one.clone(),
                    [] => {
                        self.t.errors(None, &format!("{word}: no agent is asking\n"))?;
                        return Ok(true);
                    }
                    _ => {
                        self.t.errors(None, &format!("{word}: which? B2 it in the agent's block\n"))?;
                        return Ok(true);
                    }
                }
            }
        };
        self.decide_for(word, &key)
    }

    /// The answer, for the agent named.
    fn decide_for(&mut self, word: &str, key: &str) -> apex_tool::Result<bool> {
        let Some(a) = self.agents.get(key) else { return Ok(true) };
        let (Some(call), State::Asking) = (a.asking.clone(), a.state) else {
            // (a question of its own is asked, and is not apex's to answer)
            let why = if a.state == State::Asking { "asks what only its terminal can answer" } else { "is not asking anything" };
            self.t.errors(None, &format!("{word}: {} {} {why}\n", a.kind, a.short()))?;
            return Ok(true);
        };
        let ev = event::Event { ms: event::now_ms(), agent: a.kind.clone(), event: "Decision".into(), session: a.session.clone(), call: Some(call), kind: Some(word.to_ascii_lowercase()), ..event::Event::default() };
        if let Err(e) = event::append(&self.opts.dir, &ev) {
            self.t.errors(None, &format!("{word}: {e}\n"))?;
        }
        Ok(true)
    }

    // ---- starting and sending ----

    /// `Start [claude|codex|muse|pi|agy] [DIR]`: the agent in a new terminal
    /// beside the pane, in the pane's directory or the one named, which
    /// the hooks then pick up. `Newterm` is what apex starts terminals
    /// with, so that is what this is.
    fn start_verb(&mut self, args: &str) -> apex_tool::Result<bool> {
        let words: Vec<&str> = args.split_whitespace().collect();
        let (agent, dir) = match words.as_slice() {
            [] => ("claude", None),
            [a] if crate::install::canonical(a).is_some() => (crate::install::canonical(a).unwrap(), None),
            [d] => ("claude", Some(*d)),
            [a, d] if crate::install::canonical(a).is_some() => (crate::install::canonical(a).unwrap(), Some(*d)),
            [d, a] if crate::install::canonical(a).is_some() => (crate::install::canonical(a).unwrap(), Some(*d)),
            _ => {
                self.t.errors(None, "Start: usage: Start [claude|codex|muse|pi|agy] [DIR]\n")?;
                return Ok(true);
            }
        };
        self.start_agent(agent, dir, "")
    }

    /// `Resume ID`: the session taken up again, in a new terminal in
    /// the directory it was had in; the agent replays it there.
    fn resume_verb(&mut self, args: &str) -> apex_tool::Result<bool> {
        let want = args.trim();
        if want.is_empty() {
            self.t.errors(None, "Resume: which? Resume ID, from History\n")?;
            return Ok(true);
        }
        let hits: Vec<Past> = self.past.values().filter(|p| p.id.starts_with(want)).cloned().collect();
        let Some(p) = hits.first() else {
            self.t.errors(None, &format!("Resume {want}: no such session in the history; History lists them\n"))?;
            return Ok(true);
        };
        let (kind, cwd, id) = (p.kind.clone(), p.cwd.clone(), p.id.clone());
        let extra = match kind.as_str() {
            "codex" | "muse" => format!("resume {id}"),
            "pi" => format!("--session {id}"),
            // claude and agy both take --resume ID
            _ => format!("--resume {id}"),
        };
        self.start_agent(&kind, Some(&cwd), &extra)
    }

    /// A terminal running `agent` in `dir`, by Newterm from the pane's
    /// window; a directory not the pane's is gone to first.
    fn start_agent(&mut self, agent: &str, dir: Option<&str>, extra: &str) -> apex_tool::Result<bool> {
        let here = self.opts.cwd.display().to_string();
        let dir = match dir {
            Some(d) if d.starts_with('/') => d.to_string(),
            Some(d) if d.starts_with("~/") => format!("{}/{}", self.home.as_deref().unwrap_or(""), &d[2..]),
            Some(d) => format!("{}/{d}", here.trim_end_matches('/')),
            None => here.clone(),
        };
        let cmd = if extra.is_empty() { agent.to_string() } else { format!("{agent} {extra}") };
        let text = if dir.trim_end_matches('/') == here.trim_end_matches('/') { format!("Newterm {cmd}") } else { format!("Newterm cd '{}' && exec {cmd}", dir.replace('\'', "'\\''")) };
        self.t.exec_in(self.w, &text)?;
        Ok(true)
    }

    /// `Send TEXT` in the pane: typed into the agent's terminal, Enter
    /// after it (`send_to`). With no text, the snarf buffer is not ours to read:
    /// +Errors says to say it.
    fn send_verb(&mut self, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        // the agent first, when the first word names one and more follows
        let (target, text) = match args.split_once(char::is_whitespace) {
            Some((first, rest)) if self.agents.by_id(first).is_some() || crate::install::canonical(first).is_some() => (first, rest.trim()),
            _ => ("", args.trim()),
        };
        if text.is_empty() {
            self.t.errors(None, "Send: say what to send: Send TEXT, or type it under the transcript and Send there\n")?;
            return Ok(true);
        }
        let Some(key) = self.meant("Send", target, at)? else { return Ok(true) };
        self.send_to(&key, text)
    }

    /// `Send` in a transcript window: what is typed after the end of
    /// the transcript is the prompt, or the words after `Send`. What
    /// was typed is taken away, since it comes back as the agent's
    /// record of it.
    fn send_from_detail(&mut self, w: WindowId, args: &str) -> apex_tool::Result<bool> {
        let Some(d) = self.details.get(&w) else { return Ok(false) };
        let (session, end) = (d.session.clone(), d.wr.len);
        let draft: String = self.t.read(w)?.chars().skip(end).collect();
        let text = if args.trim().is_empty() { draft.trim().to_string() } else { args.trim().to_string() };
        if text.is_empty() {
            self.t.errors(None, "Send: type the prompt after the end of the transcript, or say it: Send TEXT\n")?;
            return Ok(true);
        }
        if self.send_to(&session, &text)? && args.trim().is_empty() {
            self.t.replace(w, end, END, "")?;
            let _ = self.t.select(w, end, end);
        }
        Ok(true)
    }

    /// Text into the agent's terminal, Enter after it; whether it went.
    /// A terminal of this session is typed into as the tool types into
    /// any (`type_prompt`); one in another session (an agent elsewhere,
    /// with `-all`) is not ours to type into, and `apex term send` does
    /// it, which finds the session by its id.
    fn send_to(&mut self, key: &str, text: &str) -> apex_tool::Result<bool> {
        let Some(a) = self.agents.get(key) else { return Ok(false) };
        let (kind, short) = (a.kind.clone(), a.short());
        let (Some(session), Some(win)) = (a.apex.clone(), a.win) else {
            self.t.errors(None, &format!("Send: {kind} {short} was not started in an apex terminal; there is nowhere to type\n"))?;
            return Ok(false);
        };
        let sent = if session == self.session { self.type_prompt(WindowId(win), kind == "claude", text).map_err(|e| e.0) } else { term_send(&session, win, text) };
        match sent {
            Ok(()) => {
                self.note_sent(key, text)?;
                Ok(true)
            }
            Err(e) => {
                self.t.errors(None, &format!("Send: {e}\n"))?;
                Ok(false)
            }
        }
    }

    /// A prompt just sent to agent `key`, kept until the agent has it
    /// (`settle`), and its conversation written with it: queued, if the
    /// agent is at work or others wait before it. A line for the agent
    /// itself and not its model (`/compact`) is no prompt, and no turn
    /// comes of it.
    fn note_sent(&mut self, key: &str, text: &str) -> apex_tool::Result<()> {
        if text.trim().is_empty() || text.trim_start().starts_with('/') {
            return Ok(());
        }
        let Some(a) = self.agents.get(key) else { return Ok(()) };
        let q = self.sent.entry(key.to_string()).or_default();
        let queued = !q.is_empty() || matches!(a.state, State::Working | State::Asking | State::Starting);
        q.push(Pending { sent: page::Sent { text: text.trim().to_string(), queued }, at: event::now_ms(), had: None, taken: None });
        self.render_lenses()
    }

    /// A prompt typed into terminal `w` of this session, and entered.
    fn type_prompt(&mut self, w: WindowId, claude: bool, text: &str) -> apex_tool::Result<()> {
        if claude && text.contains('\n') {
            // typed, its lines broken with ^J, then Enter: Claude
            // Code takes a paste of several lines for pasted
            // material (`<pasted_content>`, whose instructions
            // the model is not to follow), and this is the
            // user's own prompt
            self.t.term_keys(w, &text.replace("\r\n", "\n"))?;
            // Enter apart from the typing, or Claude Code takes
            // it for part of it
            self.t.term_enter(w)
        } else {
            // pasted, then Enter: a prompt of several lines is one
            self.t.term_send(w, &format!("{text}\n"))
        }
    }

    // ---- the pages ----

    /// `Preview`: the agent's exchanges as a page beside the pane,
    /// what was asked and then the answer, rendered as apex-acp's is;
    /// again, to close it. It is written afresh as each turn ends, so
    /// it follows the latest answer while that is the one being shown;
    /// Back and Fwd move among finished answers, and Latest catches up.
    fn preview_verb(&mut self, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        let Some(key) = self.meant("Preview", args, at)? else { return Ok(!args.trim().is_empty()) };
        self.preview_for(&key)
    }

    /// The page for the agent named, or closed again.
    fn preview_for(&mut self, key: &str) -> apex_tool::Result<bool> {
        let key = key.to_string();
        if let Some((&w, _)) = self.pages.iter().find(|(_, page)| page.session == key) {
            let _ = self.t.delete(w);
            if let Some(page) = self.pages.remove(&w) {
                self.t.withdraw(page.back);
                self.t.withdraw(page.fwd);
                self.t.withdraw(page.latest);
            }
            return Ok(true);
        }
        let Some(a) = self.agents.get(&key).cloned() else { return Ok(true) };
        let kind = if a.kind.is_empty() { "agent" } else { &a.kind };
        let dir = format!("{}/", a.cwd.trim_end_matches('/'));
        let at = a.exchanges.len().checked_sub(1);
        let html = page::render(&self.t, Path::new(&a.cwd), at.and_then(|i| a.exchanges.get(i)).map(|x| (x.asked.as_str(), x.said.as_str())));
        let w = self.t.new_page(&dir, Some(&format!("{kind} {}", a.short())), &html)?;
        // ours, as the preview tool's page is: Del does not ask
        let _ = self.t.set_owner(w, true);
        let _ = self.t.set_live(w, true);
        let _ = self.t.set_tag(w, "Look Back Fwd Latest");
        let back = self.t.offer(Rule::verb("Back").window(w))?;
        let fwd = self.t.offer(Rule::verb("Fwd").window(w))?;
        let latest = self.t.offer(Rule::verb("Latest").window(w))?;
        self.pages.insert(w, Page { session: key, at, back, fwd, latest });
        Ok(true)
    }

    /// Follow a newly finished exchange only when the page was already
    /// showing the newest one. A page being read further back stays put.
    fn show_page(&mut self, session: &str) -> apex_tool::Result<()> {
        let Some((&w, page)) = self.pages.iter().find(|(_, page)| page.session == session) else { return Ok(()) };
        let latest = self.agents.get(session).and_then(|a| a.exchanges.len().checked_sub(1));
        let following = match (page.at, latest) {
            (None, Some(0)) => true,
            (Some(at), Some(latest)) => at.checked_add(1) == Some(latest),
            _ => false,
        };
        if !following {
            return Ok(());
        }
        self.pages.get_mut(&w).expect("page just found").at = latest;
        self.render_page(w)
    }

    /// Back to the previous exchange, Fwd to the next, or straight to
    /// Latest. At either end the verb is still taken and the page stays.
    fn navigate_page(&mut self, w: WindowId, nav: PageNav) -> apex_tool::Result<bool> {
        let Some(page) = self.pages.get(&w) else { return Ok(false) };
        let len = self.agents.get(&page.session).map(|a| a.exchanges.len()).unwrap_or(0);
        let next = match nav {
            PageNav::Back => page.at.and_then(|at| at.checked_sub(1)),
            PageNav::Fwd => page.at.and_then(|at| (at + 1 < len).then_some(at + 1)),
            PageNav::Latest => len.checked_sub(1),
        };
        let Some(next) = next else { return Ok(true) };
        if page.at == Some(next) {
            return Ok(true);
        }
        self.pages.get_mut(&w).expect("page just found").at = Some(next);
        self.render_page(w)?;
        Ok(true)
    }

    /// Render the exchange selected in an open page.
    fn render_page(&mut self, w: WindowId) -> apex_tool::Result<()> {
        let Some(page) = self.pages.get(&w) else { return Ok(()) };
        let Some(a) = self.agents.get(&page.session) else { return Ok(()) };
        let html = page::render(&self.t, Path::new(&a.cwd), page.at.and_then(|i| a.exchanges.get(i)).map(|x| (x.asked.as_str(), x.said.as_str())));
        self.t.replace(w, 0, END, &html)
    }

    // ---- the conversation, a lens ----

    /// `View` (⌘↩) in an agent's terminal: its conversation in the
    /// terminal's place, a lens on it (DESIGN.md "Lenses") drawn as a
    /// document, the draft left last time back in its input strip.
    fn view_for(&mut self, base: WindowId, key: &str) -> apex_tool::Result<bool> {
        // (the word run in the terminal's own body while its conversation
        // is on it -- `apex exec %N View` -- is the word in the
        // conversation: there is one, and View takes it away)
        if let Some(w) = self.lenses.keys().copied().find(|f| f.window == base) {
            return self.lens_verb(w, "View", "");
        }
        let Some(a) = self.agents.get(key).cloned() else { return Ok(false) };
        // where the agent works is where its conversation is: its text is
        // called by that directory, as the terminal under it is, so that
        // its tag says the place and a path in it is B3'd from there. Which
        // agent's it is, its label says (each face has a buffer of its own
        // whatever it is called)
        let path = format!("{}/", a.cwd.trim_end_matches('/'));
        // (with what was sent to it and it has not taken: a lens made
        // again says what the last one did)
        let sent: Vec<page::Sent> = self.sent.get(key).map(|q| q.iter().map(|p| p.sent.clone()).collect()).unwrap_or_default();
        let doc = page::conversation(&a, &page::Standing { sent: &sent, ..page::Standing::of(&a, event::now_ms()) });
        // (a face of the terminal's window, and no window of its own:
        // `w` is the face from here on, `base` the window)
        let w = self.t.lens_text(base, "conversation", &path, &doc.md)?;
        let _ = self.t.set_doc(w, true);
        let _ = self.t.set_owner(w, true);
        let _ = self.t.set_live(w, true);
        let _ = self.t.set_tag(w, &lens_tag(false));
        let _ = self.t.set_outline(w, Some(outline(&doc.turns, &doc.numbers)));
        let _ = self.t.set_clean(w);
        let mut rules = Vec::new();
        for v in LENS_VERBS {
            rules.push((self.t.offer(Rule::verb(v).window(w))?, v));
        }
        let draft = self.drafts.remove(key).unwrap_or_default();
        self.t.set_input(w, Some(&draft))?;
        // where it was left, asked before the lens is looked at below:
        // that look takes where the lens is now, its top, for where it is
        let spot = self.spots.get(key).copied();
        // written again from the transcript, once it is read
        self.lenses.insert(w, Lens { session: key.to_string(), rules, asking: Vec::new(), md: doc.md, outline: doc.turns, told: None });
        self.render_lenses()?;
        // where it was left: showing what it showed then, which at its
        // end is its end still (and what has come since is under it, the
        // pill at its foot saying so). The first time, the latest at the
        // foot, where the next prompt goes. From here its
        // scroll is the client's (a live window whose end is in view
        // follows what is written there, one scrolled up stays)
        match spot {
            // (its dot there too, an empty one: a UI brings a body just
            // made to its dot, which at the text's start would take the
            // lens to its top after it was put here)
            Some(at) => {
                let at = at.min(self.lenses.get(&w).map_or(at, |l| l.md.chars().count()));
                let _ = self.t.select(w, at, at);
                let _ = self.t.set_origin(w, at);
            }
            None => self.show_end(w),
        }
        Ok(true)
    }

    /// Where conversation lens `w` is scrolled to now, kept for its
    /// session (`spots`). A face keeps its place while another body of
    /// its window shows, so this is asked whenever it is there.
    fn note_spot(&mut self, w: FaceRef) {
        let Some(l) = self.lenses.get(&w) else { return };
        let Some(at) = self.t.origin(w) else { return };
        self.spots.insert(l.session.clone(), at);
    }

    /// A conversation's lens with its end in view.
    fn show_end(&mut self, w: FaceRef) {
        if let Some(end) = self.lenses.get(&w).map(|l| l.md.chars().count()) {
            let _ = self.t.show(w, end);
        }
    }

    /// A conversation gone: its words withdrawn, its transcript's
    /// directory no longer watched. Its draft and where it was scrolled
    /// to were noted as it was looked at, and stay for the next.
    fn drop_lens(&mut self, w: FaceRef) {
        let Some(l) = self.lenses.remove(&w) else { return };
        for (r, _) in l.rules.into_iter().chain(l.asking) {
            self.t.withdraw(r);
        }
        if let Some(dir) = l.told.as_ref().and_then(|t| t.tail.path.parent()).map(Path::to_path_buf) {
            self.unwatch(&dir);
        }
    }

    /// A word in a conversation lens: View takes it away (its draft kept
    /// for the next), Send gives the agent what is in the strip -- or,
    /// `Send TEXT`, the text, the strip's draft left as it is (what B2
    /// on a turn in its outline runs, with what was asked then, which
    /// the client reads out of the document) -- Changes is what the
    /// agent's repository says has changed since its session began, in
    /// a window of its own, as the word in its terminal has it; Stop
    /// interrupts its turn.
    fn lens_verb(&mut self, w: FaceRef, verb: &str, args: &str) -> apex_tool::Result<bool> {
        let Some(l) = self.lenses.get(&w) else { return Ok(false) };
        let (base, key) = (w.window, l.session.clone());
        if verb == "View" {
            // where it is scrolled to, for the next time
            self.note_spot(w);
            // what is in the strip now, and only that, kept for the next
            let draft = self.t.input(w).unwrap_or_default();
            if draft.trim().is_empty() {
                self.drafts.remove(&key);
            } else {
                self.drafts.insert(key, draft);
            }
            // the face, and not the window it is a face of: the terminal
            // is what is left. Forgotten here and now, and not when apex
            // says it is gone: a look between the two would find no
            // strip, and take that for a draft cleared
            self.t.delete(w)?;
            self.drop_lens(w);
        } else if verb == "Send" {
            let text = if args.trim().is_empty() {
                let text = self.t.take_input(w)?;
                // sent: no draft left of it
                self.drafts.remove(&key);
                text
            } else {
                args.to_string()
            };
            let text = text.trim_end();
            if !text.is_empty() {
                let claude = self.agents.get(&key).is_some_and(|a| a.kind == "claude");
                self.type_prompt(base, claude, text)?;
                // in the conversation at once, until the agent has it
                self.note_sent(&key, text)?;
                // what comes of it is at the end
                self.show_end(w);
            }
        } else if verb == "Changes" {
            return self.changes_for(&key);
        } else if verb == "Transcript" {
            self.open_detail(&key)?;
        } else if ASKING_VERBS.contains(&verb) {
            // a word of the question in the conversation, or of its tag:
            // the answer, as the agent's terminal gives it
            return self.decide_for(verb, &key);
        } else if verb == "Stop" {
            // the agents' interrupt: Escape
            self.t.term_key(base, "escape", Some("\x1b"))?;
        }
        Ok(true)
    }

    /// Each conversation lens kept up with its agent: the one running in
    /// its terminal now (another after a `/resume`, from the start of its
    /// transcript), the words that answer a permission offered while it
    /// asks one (`lens_asking`), its transcript read as it grows, what was
    /// sent to it and it has not taken at its end (`settle`), what
    /// changed in what it says written and nothing else (nearly always more at its end:
    /// the view does not move and a selection stays), its outline its
    /// turns, and its strip's draft remembered, so a lens gone (its
    /// terminal, the user's Del) leaves it for the next.
    fn render_lenses(&mut self) -> apex_tool::Result<()> {
        // what was sent to an agent whose conversation is not open
        // settles by its hooks' word alone
        let now_ms = event::now_ms();
        for (key, q) in self.sent.iter_mut() {
            if !self.lenses.values().any(|l| l.session == *key) {
                settle(q, self.agents.get(key), None, now_ms);
            }
        }
        self.sent.retain(|_, q| !q.is_empty());
        let windows: Vec<WindowId> = self.t.windows().iter().map(|x| x.id).collect();
        let now: HashMap<WindowId, String> = current_in_windows(&self.agents, &self.session, &windows, self.w).into_iter().map(|(w, a)| (w, a.session.clone())).collect();
        let ws: Vec<FaceRef> = self.lenses.keys().copied().collect();
        for w in ws {
            // (one gone that we have not been told of yet has no strip
            // and no place to ask after: what was last seen of it stands)
            if self.t.window(w).is_none() {
                continue;
            }
            // the agent its terminal runs now
            let (base, was) = match self.lenses.get(&w) {
                Some(l) => (w.window, l.session.clone()),
                None => continue,
            };
            if let Some(key) = now.get(&base).filter(|k| **k != was).cloned() {
                if let Some(draft) = self.t.input(w).filter(|d| !d.trim().is_empty()) {
                    self.drafts.insert(was, draft);
                }
                let told = self.lenses.get_mut(&w).and_then(|l| {
                    l.session = key;
                    l.told.take()
                });
                if let Some(dir) = told.as_ref().and_then(|t| t.tail.path.parent()).map(Path::to_path_buf) {
                    self.unwatch(&dir);
                }
            }
            let Some(l) = self.lenses.get(&w) else { continue };
            let Some(a) = self.agents.get(&l.session).cloned() else { continue };
            let now_ms = event::now_ms();
            self.lens_asking(w, a.answerable(now_ms))?;
            let Some(l) = self.lenses.get(&w) else { continue };
            // its transcript: read from its start the first time, as it
            // grows after; another file (a session's own), afresh
            // (as the transcript window finds it: Muse's hooks name none)
            let path = transcript::transcript_path(a.transcript.as_deref())
                .map(Path::to_path_buf)
                .or_else(|| (a.kind == "muse").then(|| history::muse_transcript(&self.opts.muse_home, &a.session)).flatten())
                .or_else(|| (a.kind == "agy").then(|| history::agy_transcript(&self.opts.agy_home, &a.session)).flatten());
            let stale = l.told.as_ref().map(|t| t.tail.path.clone()) != path;
            if stale {
                let old = self.lenses.get_mut(&w).and_then(|l| l.told.take());
                if let Some(dir) = old.as_ref().and_then(|t| t.tail.path.parent()).map(Path::to_path_buf) {
                    self.unwatch(&dir);
                }
                if let Some(p) = &path {
                    if let Some(dir) = p.parent() {
                        self.watch(dir);
                    }
                    let parser = crate::transcript::parser(&a.kind, &a.cwd, false);
                    if let Some(l) = self.lenses.get_mut(&w) {
                        l.told = Some(Told { tail: Tail::new(p.clone()), parser, items: Vec::new() });
                    }
                }
            }
            let Some(l) = self.lenses.get_mut(&w) else { continue };
            if let Some(t) = l.told.as_mut() {
                let before = t.tail.read;
                let lines = t.tail.lines();
                // shorter than it was: read again from its start
                if t.tail.read < before {
                    t.items.clear();
                }
                for line in lines {
                    let items = t.parser.line(&line);
                    t.items.extend(items);
                }
            }
            // what was sent and the agent has not taken, as of what its
            // transcript says now
            let items = l.told.as_ref().map(|t| t.items.as_slice()).filter(|i| !i.is_empty());
            let sent: Vec<page::Sent> = match self.sent.get_mut(&l.session) {
                Some(q) => {
                    settle(q, Some(&a), items, now_ms);
                    q.iter().map(|p| p.sent.clone()).collect()
                }
                None => Vec::new(),
            };
            let st = page::Standing { sent: &sent, ..page::Standing::of(&a, now_ms) };
            let doc = match items {
                Some(items) => page::told(items, &st),
                None => page::conversation(&a, &st),
            };
            // where it is scrolled to, as of this look (a face taken
            // away from under us is not there to ask)
            self.note_spot(w);
            let Some(l) = self.lenses.get(&w) else { continue };
            // the draft is what the strip holds, nothing when it is empty
            let session = l.session.clone();
            match self.t.input(w).filter(|d| !d.trim().is_empty()) {
                Some(draft) => {
                    self.drafts.insert(session, draft);
                }
                None => {
                    self.drafts.remove(&session);
                }
            }
            let Some(l) = self.lenses.get(&w) else { continue };
            // (a prompt sent that the agent takes is the text it was, and
            // a turn of the outline it was not)
            if l.md == doc.md && l.outline == doc.turns {
                continue;
            }
            // against what the text holds (what was last written, unless
            // something else wrote it): only the runes that differ
            let held = self.t.read(w).unwrap_or_else(|_| l.md.clone());
            let turns = l.outline != doc.turns;
            if let Some((q0, q1, text)) = page::change(&held, &doc.md) {
                self.t.replace(w, q0, q1, &text)?;
            }
            if turns {
                let _ = self.t.set_outline(w, Some(outline(&doc.turns, &doc.numbers)));
            }
            let _ = self.t.set_clean(w);
            if let Some(l) = self.lenses.get_mut(&w) {
                l.md = doc.md;
                l.outline = doc.turns;
            }
        }
        Ok(())
    }

    /// Whether conversation `w` offers the words that answer a
    /// permission: while its agent asks one apex can answer, they are
    /// words of the face (so B2 on one, in the question the document
    /// ends with or in the tag, is the answer) and in its tag; and not
    /// before or after, when they would answer nothing.
    fn lens_asking(&mut self, w: FaceRef, on: bool) -> apex_tool::Result<()> {
        let Some(l) = self.lenses.get(&w) else { return Ok(()) };
        if on == !l.asking.is_empty() {
            return Ok(());
        }
        let mut rules = Vec::new();
        if on {
            for v in ASKING_VERBS {
                rules.push((self.t.offer(Rule::verb(v).window(w))?, v));
            }
        }
        let _ = self.t.set_tag(w, &lens_tag(on));
        if let Some(l) = self.lenses.get_mut(&w) {
            for (r, _) in std::mem::replace(&mut l.asking, rules) {
                self.t.withdraw(r);
            }
        }
        Ok(())
    }

    // ---- the changes ----

    /// `Changes`: what the agent's repository says has changed since
    /// the session began -- the status, then the diff -- in a window at
    /// the root of the repository, labelled with the agent, and drawn
    /// as a diff, as `apex diff` shows one (`Tool::set_diff`): each
    /// file under its name, the old beside the new, a line's number a
    /// way to that line of the file, the paths taken from the root the
    /// window is at. Again, and it is written afresh.
    fn changes_verb(&mut self, args: &str, at: Option<Range>) -> apex_tool::Result<bool> {
        let Some(key) = self.meant("Changes", args, at)? else { return Ok(!args.trim().is_empty()) };
        self.changes_for(&key)
    }

    /// The changes of the agent named, written afresh.
    fn changes_for(&mut self, key: &str) -> apex_tool::Result<bool> {
        let key = key.to_string();
        let Some(a) = self.agents.get(&key).cloned() else { return Ok(true) };
        let kind = if a.kind.is_empty() { "agent" } else { &a.kind };
        let cwd = Path::new(&a.cwd);
        let root = vcs::repo(cwd).map(|r| r.root).unwrap_or_else(|| cwd.to_path_buf());
        let since = match &a.rev {
            Some(r) => format!("since the session began ({})", r.chars().take(12).collect::<String>()),
            None => "since the last commit (where the session began was not recorded)".to_string(),
        };
        let (body, diff) = match vcs::changes(cwd, a.rev.as_deref()) {
            Ok(text) => (format!("– changes in {} {since}\n\n{text}", root.display()), true),
            // (why there is no diff is said in plain text)
            Err(e) => (format!("– {e}\n"), false),
        };
        let w = match self.diffs.iter().find(|(_, s)| **s == key).map(|(w, _)| *w) {
            Some(w) => w,
            None => {
                let dir = format!("{}/", root.display().to_string().trim_end_matches('/'));
                let w = self.t.new_scratch(&dir, Some(&format!("{kind} {} diff", a.short())))?;
                let _ = self.t.set_owner(w, true);
                let _ = self.t.set_live(w, true);
                let _ = self.t.set_tag(w, "Look Changes");
                let again = self.t.offer(Rule::verb("Changes").window(w))?;
                self.verbs.insert(again, "Changes");
                self.diffs.insert(w, key.clone());
                w
            }
        };
        self.t.replace(w, 0, END, &body)?;
        let _ = self.t.set_diff(w, diff);
        let _ = self.t.select(w, 0, 0);
        let _ = self.t.set_clean(w);
        Ok(true)
    }

    // ---- the history ----

    /// `History`: the sessions the pane's directory has had, newest
    /// first, in `DIR/-agent+history`; again, to close it. B3 on an id
    /// there (or anywhere) opens the transcript; `Resume ID` takes the
    /// session up.
    fn toggle_history(&mut self) -> apex_tool::Result<bool> {
        if let Some(w) = self.hist.take() {
            let _ = self.t.delete(w);
            return Ok(true);
        }
        let dir = self.opts.cwd.display().to_string();
        let past = history::sessions(&self.opts.claude_home, &self.opts.codex_home, &self.opts.muse_home, &self.opts.pi_home, &self.opts.agy_home, &dir);
        let text = history::listing(&dir, &past, history::now());
        self.past = past.into_iter().map(|p| (p.id.clone(), p)).collect();
        let w = self.t.new_scratch(&format!("{}/", dir.trim_end_matches('/')), Some("agent history"))?;
        let _ = self.t.set_owner(w, true);
        let _ = self.t.set_tag(w, "Look Resume");
        let resume = self.t.offer(Rule::verb("Resume").window(w).unlisted())?;
        self.verbs.insert(resume, "Resume");
        self.t.replace(w, 0, END, &text)?;
        let _ = self.t.set_clean(w);
        self.hist = Some(w);
        Ok(true)
    }

    // ---- the transcripts ----

    /// A window for a transcript, live or past.
    #[allow(clippy::too_many_arguments)]
    fn detail_window(&mut self, session: &str, kind: &str, cwd: &str, short: &str, transcript: Option<&Path>, note: Option<String>, running: &[(String, String)], asking: Option<&str>) -> apex_tool::Result<()> {
        let kind = if kind.is_empty() { "agent" } else { kind };
        let w = self.t.new_scratch(&format!("{}/", cwd.trim_end_matches('/')), Some(&format!("{kind} {short}")))?;
        let _ = self.t.set_owner(w, true);
        let _ = self.t.set_live(w, true);
        // Enter does not send here (a prompt is as many lines as it
        // wants), so the verb that does is in the tag
        let _ = self.t.set_tag(w, "Look Send");
        let send = self.t.offer(Rule::verb("Send").window(w))?;
        self.t.watch(w)?;
        let mut wr = Writer::new();
        let mut parser = transcript::parser(kind, cwd, self.opts.thoughts);
        let mut tail = transcript.map(|p| Tail::new(p.to_path_buf()));
        if let Some(dir) = tail.as_ref().and_then(|t| t.path.parent()).map(Path::to_path_buf) {
            self.watch(&dir);
        }
        if let Some(n) = note {
            wr.item(&transcript::Item::Note(n));
        }
        match &mut tail {
            Some(t) => {
                for line in t.lines() {
                    for it in parser.line(&line) {
                        wr.item(&it);
                    }
                }
                if wr.text.is_empty() {
                    wr.item(&transcript::Item::Note(format!("nothing in {} yet", t.path.display())));
                }
            }
            None => {
                wr.item(&transcript::Item::Note(format!("{kind} did not say where it keeps this session's transcript")));
            }
        }
        // what the hooks have said of the calls going: the transcript
        // knows nothing of a call's running or being asked about
        for (id, _) in running {
            wr.glyph(id, "▶");
        }
        if let Some(id) = asking {
            wr.glyph(id, "?");
        }
        // the whole of it at once, and the dot at the end so that what
        // comes next carries it along
        self.t.replace(w, 0, END, &wr.text)?;
        let _ = self.t.select(w, wr.len, wr.len);
        let _ = self.t.set_clean(w);
        self.details.insert(w, Detail { session: session.to_string(), w, tail, parser, wr, pulsing: false, send });
        Ok(())
    }

    /// The agent's transcript in a window of its own, or the one it has
    /// brought forward.
    fn open_detail(&mut self, session: &str) -> apex_tool::Result<()> {
        if let Some(d) = self.details.values().find(|d| d.session == session) {
            let w = d.w;
            let _ = self.t.bring(w);
            return Ok(());
        }
        let Some(a) = self.agents.get(session).cloned() else { return Ok(()) };
        let asking = match (a.state, a.asked_call.as_deref().or(a.asking.as_deref())) {
            (State::Asking, Some(id)) => Some(id),
            _ => None,
        };
        // Muse says nothing of where its log is, so it is looked up by
        // the session when its transcript is wanted
        let transcript = transcript::transcript_path(a.transcript.as_deref())
            .map(Path::to_path_buf)
            .or_else(|| (a.kind == "muse").then(|| history::muse_transcript(&self.opts.muse_home, &a.session)).flatten())
            .or_else(|| (a.kind == "agy").then(|| history::agy_transcript(&self.opts.agy_home, &a.session)).flatten());
        self.detail_window(session, &a.kind, &a.cwd, &a.short(), transcript.as_deref(), None, &a.running, asking)
    }

    /// A past session's transcript: the same window, read from the
    /// agent's record, with a word at the top saying it is over.
    fn open_past(&mut self, p: Past) -> apex_tool::Result<()> {
        if let Some(d) = self.details.values().find(|d| d.session == p.id) {
            let w = d.w;
            let _ = self.t.bring(w);
            return Ok(());
        }
        let short: String = p.id.chars().take(8).collect();
        let when = history::when(p.when, history::now());
        self.detail_window(&p.id, &p.kind, &p.cwd, &short, Some(&p.path), Some(format!("a past session, last worked in {when}; Resume {short} takes it up")), &[], None)
    }

    /// What the transcripts say that they did not last time.
    fn tick_details(&mut self) -> apex_tool::Result<()> {
        let mut todo: Vec<(WindowId, Vec<Op>, usize)> = Vec::new();
        for d in self.details.values_mut() {
            let Some(t) = &mut d.tail else { continue };
            let lines = t.lines();
            if lines.is_empty() {
                continue;
            }
            let mut ops = Vec::new();
            for line in lines {
                for it in d.parser.line(&line) {
                    ops.extend(d.wr.item(&it));
                }
            }
            todo.push((d.w, ops, d.wr.len));
        }
        for (w, ops, len) in todo {
            for op in ops {
                apply(&mut self.t, w, op)?;
            }
            // clean, unless a prompt is being typed under it: that is
            // theirs, and not acted on, which is what dirty means
            if self.t.read(w)?.chars().count() <= len {
                let _ = self.t.set_clean(w);
            }
        }
        Ok(())
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.presence);
    }
}

/// A conversation's tag: its words, and while its agent asks a
/// permission apex can answer, those that answer it.
/// The agents' icons, each a set the tool gives the session
/// (`Tool::offer_icon`): its name, its drawing, and its drawing filled
/// where it has one. One a kind of agent: its maker's mark, in one
/// ink -- Claude's, Codex's, Meta AI's for Muse, Pi's, Antigravity's
/// -- as Manifold has them (Lobe Icons', MIT: `icons/LobeIcons-LICENSE`;
/// Pi's from pi.dev). A mark is solid and has no filled drawing: what
/// is typed in its window and not sent is said by the dot at its
/// corner. A speech bubble, hollow and filled, for any agent with no
/// mark of its own.
pub const ICONS: [(&str, &str, Option<&str>); 6] = [
    ("agent-claude", include_str!("icons/claude.svg"), None),
    ("agent-codex", include_str!("icons/codex.svg"), None),
    ("agent-muse", include_str!("icons/muse.svg"), None),
    ("agent-pi", include_str!("icons/pi.svg"), None),
    ("agent-agy", include_str!("icons/agy.svg"), None),
    ("agent", include_str!("icons/agent.svg"), Some(include_str!("icons/agent-fill.svg"))),
];

/// The icon of an agent of `kind`: its own, else any agent's.
pub fn icon_of(kind: &str) -> &'static str {
    ICONS.iter().map(|i| i.0).find(|n| n.strip_prefix("agent-") == Some(kind)).unwrap_or("agent")
}

fn lens_tag(asking: bool) -> String {
    if asking { format!("Look Changes Stop {}", ASKING_VERBS.join(" ")) } else { "Look Changes Stop".to_string() }
}

/// A conversation's outline: its turns, each where what was asked is,
/// under its number in the agent's session (`numbers`), which is what
/// it is addressed by as a section.
pub(crate) fn outline(turns: &[(usize, String)], numbers: &[usize]) -> Vec<apex_tool::OutlineItem> {
    turns.iter().enumerate().map(|(i, (at, title))| apex_tool::OutlineItem { level: 1, title: title.clone(), at: *at, id: numbers.get(i).map(|n| n.to_string()), ..Default::default() }).collect()
}

/// An event that may have changed a file's contents or existence: a
/// write, a creation, a removal, a rename; not an open or a read,
/// which on Linux every read of ours would be.
fn is_change(kind: &notify::EventKind) -> bool {
    use notify::EventKind::*;
    match kind {
        Access(_) | Other => false,
        Any | Create(_) | Modify(_) | Remove(_) => true,
    }
}

/// One change to a transcript window. Text goes at the end of the
/// transcript with the dot following it, as a win's output does, and
/// before any draft typed after it; a glyph is written over in place
/// and moves nothing.
fn apply(t: &mut Tool, w: WindowId, op: Op) -> apex_tool::Result<()> {
    match op {
        Op::Append { at, text } => t.insert_following(w, at, &text),
        Op::Glyph { at, glyph } => t.replace(w, at, at + 1, glyph),
    }
}

/// The `apex` command: on PATH, else beside this program, else where a
/// remote install puts it.
pub fn apex_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("apex")).find(|p| p.is_file())) {
        return Some(p);
    }
    if let Some(p) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("apex"))).filter(|p| p.is_file()) {
        return Some(p);
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".apex/bin/apex")).filter(|p| p.is_file())
}

/// Text typed into the terminal `win` of another session, Enter after
/// it: `apex term send`, which finds the session by its id and the
/// terminal by its window. (A terminal of the tool's own session is
/// typed into by the tool: `Pane::type_prompt`.)
pub fn term_send(session: &str, win: u64, text: &str) -> Result<(), String> {
    let apex = apex_bin().ok_or("no apex command to type with: put apex on PATH")?;
    let out = std::process::Command::new(&apex).arg(format!("-session={session}")).args(["term", "send", &win.to_string(), &format!("{text}\n")]).output().map_err(|e| format!("{}: {e}", apex.display()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("apex term send: {}", out.status) } else { err });
    }
    Ok(())
}

/// The selection to copy, or the whole line containing an empty dot.
fn context_range(text: &str, at: Range) -> Range {
    let len = text.chars().count();
    let at = Range { q0: at.q0.min(len), q1: at.q1.min(len) };
    if at.q1 > at.q0 {
        return at;
    }
    let q0 = text.chars().take(at.q0).enumerate().filter_map(|(i, c)| (c == '\n').then_some(i + 1)).last().unwrap_or(0);
    let q1 = at.q0 + text.chars().skip(at.q0).position(|c| c == '\n').unwrap_or(len - at.q0);
    Range { q0, q1 }
}

/// Context as `CopyContext` copies it: where it is, as a place an agent
/// (and B3) can go to, then the text, fenced.
pub fn quoted(name: &str, line: usize, sel: &str) -> String {
    let nl = if sel.ends_with('\n') { "" } else { "\n" };
    format!("{name}:{line}:\n```\n{sel}{nl}```")
}

#[cfg(test)]
mod tests {
    use super::{context_range, current_in_windows, quoted};
    use crate::agent::Agents;
    use crate::event::Event;
    use apex_tool::WindowId;

    #[test]
    fn an_agents_window_says_how_it_stands_as_osc_7501_would() {
        use crate::agent::{Agent, State};
        use apex_tool::{Kind, State as S};
        let mut a = Agent::new("s");
        let said = |a: &Agent, seen: bool| super::status_of(a, seen, 1000).map(|s| (s.state, s.kind, s.progress, s.msg));
        a.state = State::Working;
        assert_eq!(said(&a, false), Some((S::Working, None, None, Some("Working".into()))), "between its calls");
        a.running.push(("1".into(), "Bash: cargo test\nmore".into()));
        a.plan = Some((1, 4));
        assert_eq!(said(&a, false), Some((S::Working, None, Some(25), Some("Running cargo test…".into()))), "as far as its plan, what the call going is doing");
        a.running.push(("2".into(), "Read: src/main.rs".into()));
        assert_eq!(said(&a, false).and_then(|s| s.3).as_deref(), Some("Reading main.rs"), "the last of them");
        a.state = State::Asking;
        assert_eq!(said(&a, false), Some((S::Blocked, Some(Kind::Question), None, Some("Answer in its terminal (⌘↩)".into()))));
        // a question of its own: what, and that its terminal answers it
        a.asked = Some("AskUserQuestion: Which way?".into());
        assert_eq!(said(&a, false), Some((S::Blocked, Some(Kind::Question), None, Some("AskUserQuestion: Which way? — answer in its terminal (⌘↩)".into()))));
        // a permission, its hook waiting: what for, and the words that
        // answer it here -- not the terminal
        a.asked = Some("Bash: rm -rf target".into());
        a.asking = Some("t1".into());
        a.asked_at = 900;
        assert_eq!(said(&a, false), Some((S::Blocked, Some(Kind::Permission), None, Some("Bash: rm -rf target — Allow, Deny or Ask".into()))), "what about, and how it is answered");
        // answered, till the agent goes on: what it was
        a.decided = Some("allow".into());
        assert_eq!(said(&a, false).and_then(|s| s.3).as_deref(), Some("Bash: rm -rf target"));
        // handed to its terminal, or its hook done waiting: there
        a.decided = Some("ask".into());
        assert_eq!(said(&a, false).and_then(|s| s.3).as_deref(), Some("Bash: rm -rf target — answer in its terminal (⌘↩)"));
        a.decided = None;
        a.asked_at = 900 - crate::hook::WAIT.as_millis() as i64;
        assert_eq!(said(&a, false), Some((S::Blocked, Some(Kind::Permission), None, Some("Bash: rm -rf target — answer in its terminal (⌘↩)".into()))));
        assert_eq!(super::lens_tag(false), "Look Changes Stop");
        assert_eq!(super::lens_tag(true), "Look Changes Stop Allow Deny Ask");
        a.state = State::Idle;
        assert_eq!(said(&a, false).map(|s| s.0), Some(S::Done), "its turn over, not yet seen");
        assert_eq!(said(&a, true).map(|s| s.0), Some(S::Idle), "and seen");
        a.state = State::Ended;
        assert_eq!(said(&a, false), None, "gone: nothing");
    }

    #[test]
    fn a_prompt_sent_stays_until_the_agent_has_it_or_never_will() {
        use super::{settle, Pending};
        use crate::agent::{Agent, State};
        use crate::transcript::Item;
        let pending = |text: &str, at: i64| Pending { sent: crate::page::Sent { text: text.into(), queued: true }, at, had: None, taken: None };
        let left = |q: &Vec<Pending>| q.iter().map(|p| p.sent.text.clone()).collect::<Vec<_>>();
        let user = |t: &str| Item::User(t.into());
        let mut a = Agent::new("s");
        a.state = State::Working;
        a.last = 1000;
        // at work: it waits, however long, the transcript not having it
        let mut q = vec![pending("run the tests", 2000), pending("then commit", 2100)];
        let mut items = vec![user("fix it"), user("run the tests")];
        settle(&mut q, Some(&a), Some(&items), 60_000);
        assert_eq!(left(&q), ["run the tests", "then commit"], "one of those words asked before is not this one");
        // the transcript has it, spaced as the agent wrote it: taken, and
        // the other waits still
        items.push(user("run  the\ntests"));
        settle(&mut q, Some(&a), Some(&items), 61_000);
        assert_eq!(left(&q), ["then commit"]);
        // two of the same words are taken one at a time
        let mut q = vec![pending("continue", 2000), pending("continue", 2100)];
        settle(&mut q, Some(&a), Some(&items), 3000);
        items.push(user("continue"));
        settle(&mut q, Some(&a), Some(&items), 4000);
        assert_eq!(q.len(), 1);
        items.push(user("continue"));
        settle(&mut q, Some(&a), Some(&items), 5000);
        assert_eq!(q.len(), 0);
        // with no transcript, the hook's word takes it
        let mut q = vec![pending("hello", 2000)];
        settle(&mut q, Some(&a), None, 3000);
        assert_eq!(q.len(), 1);
        q[0].taken = Some(3500);
        settle(&mut q, Some(&a), None, 3600);
        assert_eq!(q.len(), 0);
        // the hook's word before the transcript is read: the prompt there
        // is this one; and with a transcript that never shows it, it goes
        // a while after
        let mut q = vec![pending("fix it", 2000)];
        q[0].taken = Some(2500);
        settle(&mut q, Some(&a), Some(&items), 2600);
        assert_eq!(q.len(), 0);
        let mut q = vec![pending("cut short…", 2000)];
        q[0].taken = Some(2500);
        settle(&mut q, Some(&a), Some(&items), 2600);
        assert_eq!(q.len(), 1);
        settle(&mut q, Some(&a), Some(&items), 2500 + super::SETTLE + 1);
        assert_eq!(q.len(), 0);
        // never taken: its turn over (interrupted) and nothing heard for a
        // while, counted from when it was sent if that was later; or gone
        let mut q = vec![pending("then commit", 2100)];
        a.state = State::Idle;
        a.last = 9000;
        settle(&mut q, Some(&a), Some(&items), 9000 + super::SETTLE);
        assert_eq!(q.len(), 1, "it may yet be taken: an agent takes what was queued as its turn ends");
        settle(&mut q, Some(&a), Some(&items), 9001 + super::SETTLE);
        assert_eq!(q.len(), 0);
        let mut q = vec![pending("late", 20_000)];
        settle(&mut q, Some(&a), Some(&items), 20_000 + super::SETTLE);
        assert_eq!(q.len(), 1);
        a.state = State::Ended;
        settle(&mut q, Some(&a), Some(&items), 20_001);
        assert_eq!(q.len(), 0);
        let mut q = vec![pending("orphan", 1)];
        settle(&mut q, None, None, 2);
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn each_kind_of_agent_has_an_icon_of_its_own_and_any_other_the_agents() {
        use super::{icon_of, ICONS};
        assert_eq!((icon_of("claude"), icon_of("codex"), icon_of("agy"), icon_of("goose"), icon_of("")), ("agent-claude", "agent-codex", "agent-agy", "agent", "agent"));
        // each kind the hooks know has one, each a name and a drawing
        // (two, where it has a filled one) that is no other's, small
        for kind in crate::install::AGENTS {
            assert_eq!(icon_of(kind).strip_prefix("agent-"), Some(kind));
        }
        let mut seen = std::collections::HashSet::new();
        for (name, outline, filled) in ICONS {
            assert!(apex_tool::meta::valid_icon(name), "{name}");
            for svg in std::iter::once(outline).chain(filled) {
                assert!(svg.starts_with("<svg") && svg.len() <= apex_tool::meta::ICON_MOST && seen.insert(svg), "{name}");
            }
        }
    }

    #[test]
    fn a_selection_goes_with_where_it_is_and_fenced() {
        assert_eq!(quoted("/src/main.rs", 123, "fn main() {}"), "/src/main.rs:123:\n```\nfn main() {}\n```");
        assert_eq!(quoted("/src/main.rs", 7, "a\nb\n"), "/src/main.rs:7:\n```\na\nb\n```");
    }

    #[test]
    fn an_empty_selection_is_the_line_at_dot() {
        let text = "one\ntwo words\nthree\n";
        assert_eq!(context_range(text, apex_tool::Range { q0: 8, q1: 8 }), apex_tool::Range { q0: 4, q1: 13 });
        assert_eq!(context_range(text, apex_tool::Range { q0: 3, q1: 3 }), apex_tool::Range { q0: 0, q1: 3 });
        assert_eq!(context_range(text, apex_tool::Range { q0: text.chars().count(), q1: text.chars().count() }), apex_tool::Range { q0: 20, q1: 20 });
        assert_eq!(context_range(text, apex_tool::Range { q0: 4, q1: 13 }), apex_tool::Range { q0: 4, q1: 13 });
    }

    #[test]
    fn a_reused_window_belongs_to_the_most_recent_agent_session() {
        let event = |session: &str, event: &str, ms: i64| Event {
            ms,
            agent: "claude".into(),
            event: event.into(),
            session: session.into(),
            cwd: "/repo".into(),
            apex: Some("apex-session".into()),
            win: Some(42),
            ..Event::default()
        };
        let mut agents = Agents::default();
        agents.apply(&event("old-provider", "SessionStart", 1));
        agents.apply(&event("old-provider", "Stop", 2));
        agents.apply(&event("new-provider", "SessionStart", 3));
        agents.apply(&event("new-provider", "UserPromptSubmit", 4));

        let current = current_in_windows(&agents, "apex-session", &[WindowId(42)], None);
        assert_eq!(current.iter().map(|(_, a)| a.session.as_str()).collect::<Vec<_>>(), vec!["new-provider"]);
    }
}
