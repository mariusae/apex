//! `apex`: the command. Scripts and tools never see the wire; they see
//! this. Every subcommand attaches to a session as a tool (a follower with
//! its own replica), reads from the replica, and proposes to the leader.
//! `apex help` lists the commands; `apex help <command>` explains one.
//!
//! Flags are Go's: `-flag=value`, or `-flag` for a boolean, before the
//! arguments; `--` ends them.

use std::collections::HashMap;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::{default_socket, Daemon};
use apex_server::proto::{ClientMsg, ServerMsg};
use apex_server::remote::Remote;
use apex_server::Proposal;

mod clip;
mod snarf;

const TIMEOUT: Duration = Duration::from_secs(10);

type R = Result<(), String>;

// ---- flags, Go style ---------------------------------------------------------------

#[derive(Clone, Copy)]
struct Flag {
    name: &'static str,
    /// `-flag` alone; otherwise `-flag=value`.
    boolean: bool,
    help: &'static str,
}

const fn flag(name: &'static str, help: &'static str) -> Flag {
    Flag { name, boolean: false, help }
}
const fn switch(name: &'static str, help: &'static str) -> Flag {
    Flag { name, boolean: true, help }
}

/// Parsed flags, and the arguments after them.
struct Parsed {
    flags: HashMap<&'static str, String>,
    args: Vec<String>,
}

impl Parsed {
    fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }
    fn is(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }
}

/// Flags come before the arguments; the first argument that is not a
/// flag ends them, as does `--`. `-h` and `-help` are the usage.
fn parse(defs: &[Flag], args: &[String]) -> Result<Parsed, String> {
    let mut flags = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            i += 1;
            break;
        }
        if !a.starts_with('-') || a == "-" {
            break;
        }
        let body = a.trim_start_matches('-');
        let (name, value) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (body, None),
        };
        if name == "h" || name == "help" {
            return Err("help".into());
        }
        let Some(def) = defs.iter().find(|d| d.name == name) else {
            return Err(format!("flag provided but not defined: -{name}"));
        };
        let value = match (def.boolean, value) {
            (true, None) => "true".to_string(),
            (true, Some(v)) if v == "true" || v == "false" => v,
            (true, Some(v)) => return Err(format!("invalid boolean value {v:?} for -{name}")),
            (false, Some(v)) => v,
            // -flag value, as Go's flag package takes it: the next argument
            (false, None) => match args.get(i + 1) {
                Some(v) => {
                    i += 1;
                    v.clone()
                }
                None => return Err(format!("flag needs an argument: -{name}")),
            },
        };
        if value != "false" {
            // (-set may be given again and again: each on a line)
            let value = match flags.get(def.name) {
                Some(was) if def.name == "set" => format!("{was}\n{value}"),
                _ => value,
            };
            flags.insert(def.name, value);
        }
        i += 1;
    }
    Ok(Parsed { flags, args: args[i..].to_vec() })
}

// ---- the commands and their documentation --------------------------------------------

struct Cmd {
    name: &'static str,
    usage: &'static str,
    short: &'static str,
    flags: &'static [Flag],
    long: &'static str,
    run: fn(&Ctx, &Parsed) -> R,
}

struct Ctx {
    socket: PathBuf,
    session: String,
}

const GLOBAL: &[Flag] = &[
    flag("socket", "the daemon's socket (default $APEX_SOCKET, else $TMPDIR/apex-$USER/main.sock)"),
    flag("session", "the session to work on, by id, a prefix of it, or label (default $apexsession, $APEX_SESSION, else default)"),
    switch("ensure-server", "start the daemon first if none answers on the socket"),
];

const RULE_FLAGS: &[Flag] = &[
    flag("verb", "the command the rule answers: plumb (B3, the default) or a word for the tools menu"),
    switch("unlisted", "the verb is no word in the menu; B2 still runs it where it is written"),
    flag("text", "the plumbed text (a verb's arguments) must match this regexp, whole; groups bind $0..$9"),
    flag("file", "the window's name must match this regexp"),
    flag("owner", "a tool of this name (a regexp) owns the window; empty for one no tool owns"),
    flag("says", "KEY=RE: what the window says of itself under KEY (apex win set) must match this regexp, whole; type is its text's kind, said or by its name's suffix"),
    flag("win", "the rule is for the window with this id alone (ids are never reused)"),
    flag("face", "with -win: for that face of the window alone, by its number there (as apex plumb rule ls prints it)"),
    flag("kind", "the window must be: file, dir, term, errors or output"),
    flag("isfile", "this (expanded, relative to the window's directory) must be a file"),
    flag("isdir", "... a directory"),
    flag("edit", "open this (name or name:line) in the session"),
    flag("run", "run this command on the host, in the window's directory, the selection on stdin"),
    flag("client", "ask the UI to do this verb (open, preview); it may refuse"),
    flag("args", "the argument for -client"),
    flag("tool", "ask the tool attached under this name; it may refuse"),
    flag("start", "with -tool: the command that starts that tool when none is attached; what the rule matched waits for it"),
    flag("to", "where a -run command's output goes: errors (default) or window"),
    flag("priority", "higher rules are tried first (default 0)"),
    switch("mine", "owned by this attachment, gone when it detaches, rather than by the session"),
];

const COMMANDS: &[Cmd] = &[
    Cmd { name: "server", usage: "apex [-socket=PATH] [-session=NAME] server", short: "run the daemon in the foreground", flags: &[], run: server, long: "\
Server runs the daemon on the socket, in the foreground, with one session
(the -session flag; default) to begin with. The daemon holds every
session's state; clients attach to it over the socket, or from other
machines through ssh (see apex help sessions). It ignores SIGHUP.

Attach and new-session start a daemon themselves when none answers, so
server is for running one by hand, under a supervisor, say." },
    Cmd { name: "ls", usage: "apex ls [-where KEY=VALUE]", short: "list the daemon's sessions", flags: &[flag("where", "only the sessions that say KEY=VALUE of themselves")], run: ls, long: "\
Ls prints every session on the daemon, one per line: its label, a tab,
and its id. Sessions are known by their id (a UUID, minted when the
session is made and never changed); the label is for people and can be
renamed. Anywhere a session is named, its id, a unique prefix of it
(four characters or more) or its label will do -- or KEY=VALUE, what
one session and no other says of itself (apex set, and apex
new-session's -set and -key): apex switch work.path=/src/tree. Ls
-where KEY=VALUE lists only the sessions that say so (KEY= : those
that say nothing there). Anywhere a window is
named, a bare id or name is a window of the session at hand, and
SESSION.N (the session by id or a prefix) a window of that session:
the command works there." },
    Cmd { name: "stop", usage: "apex stop", short: "stop the daemon; its sessions are kept", flags: &[], run: stop, long: "\
Stop asks the daemon to exit. Its sessions are written down first (in
~/.apex/sessions) and are back when a daemon next starts on the socket:
their windows, and the changes not saved in them. What ends is what was
running: the programs in their terminals and the commands under way;
each terminal comes back with a new shell. Use it to let a daemon of an
old build go before attaching with a new one (see apex help sessions).
A daemon from before apex kept its sessions ends them, and their changes
not saved are lost." },
    Cmd { name: "shell-integration", usage: "apex shell-integration zsh|bash|fish", short: "print the lines by which a shell marks its prompts", flags: &[], run: shell_integration, long: "\
In an apex terminal a shell marks each command (OSC 133, the semantic
prompts): where its prompt begins, where its output begins and what was
run, where it ends and how it exited; and says its directory (OSC 7).
The terminal's outline of commands is these, and so are the keys that
go from prompt to prompt (cmd-up, cmd-down), the mark beside a command
that failed, and the last command's output copied (cmd-shift-C).

A session's terminals do this as they come, with nothing in the user's
files: zsh through $ZDOTDIR (a .zshenv of apex's, in ~/.apex/marks,
that reads the user's own from where it was and then marks), bash
through $PROMPT_COMMAND, fish before 4.0 through a command given at
its start (fish marks its own from 4.0 on), rc by its rcmain. Each
waits for the first prompt and stands down where something marks
prompts already -- a prompt or a hook that says 133;A, powerlevel10k
told to, in an old bash a DEBUG trap that is not apex's -- so no
command is marked twice. A bash startup file that sets PROMPT_COMMAND
anew loses it. To turn it off for a session:

    apex set Newterm.marks off

Shell-integration prints the same lines, for a shell the session does
not start: one on another machine, reached by ssh from a terminal. In
its startup file there:

    eval \"$(apex shell-integration zsh)\"

Anywhere but an apex terminal the lines do nothing." },
    Cmd { name: "new-session", usage: "apex new-session [-set KEY=VALUE]... [-key KEY=VALUE] NAME [DIR]", short: "make a session, or find the one for a thing", flags: &[flag("set", "KEY=VALUE the new session says of itself (apex set); may be given more than once"), flag("key", "the session that says KEY=VALUE, whatever it is called now; made, saying it, when there is none")], run: new_session, long: "\
New-session makes a session labelled NAME on the daemon, starting a
daemon if none answers, and prints its id. A label starts with a
letter, then lowercase letters, digits and -. The session starts in
DIR (relative to the current directory), or where the daemon runs.
Making a session that exists is fine: it is there, its directory as it
was, and its id is printed all the same.

A session says things of itself, KEY=VALUE: its settings (apex set).
-set KEY=VALUE has a new session say one from the start, before its
profile runs. -key KEY=VALUE is for a tool that keeps a session for
each of something (a worktree, a review): it prints the session that
says KEY=VALUE, whatever its label is now, and makes none; with no
such session, the one labelled NAME is it if it says nothing under
KEY, and says it from now on; else one is made, saying it. So a label
is for people, and renaming a session loses nothing:

    s=$(apex new-session -key work.path=$tree $name $tree)
    apex switch $s

It fails where two sessions say KEY=VALUE, or where the session
labelled NAME says something else under KEY. A key is a word of
letters, digits, ., - and _; put a tool's under its name.

A new session runs its profile, ~/.apex/profile on the daemon's host
(see apex help scripts), in its directory. So a workspace is a script:

    s=$(apex new-session work ~/src/apex)
    apex -session $s open README.md
    apex -session $s term new make watch" },
    Cmd { name: "end-session", usage: "apex end-session [-f] [NAME]", short: "end a session", flags: &[switch("f", "end it even with unsaved windows")], run: end_session, long: "\
End-session ends the session NAME (the current one when omitted): its
commands and terminals are killed, everything attached to it is told
and cut off (a window on it goes offline, saying so), and the session
is gone from the daemon, which keeps running for the others. It is
refused while any of its windows has unsaved changes, unless -f. The
picker's end on a session row does the same, and so does End in the
top row of a window (End -f forces), which then closes the window." },
    Cmd { name: "rename-session", usage: "apex rename-session [FROM] TO", short: "rename a session", flags: &[], run: rename_session, long: "\
Rename-session gives the session FROM (the current session when omitted)
the name TO. Everything attached stays attached; session names are
labels, and clients follow the rename." },
    Cmd { name: "attach", usage: "apex attach [-stdio] [[DEST/]SESSION | URL] [FILE...]", short: "open the app on a session, here or on a host", flags: &[switch("stdio", "bridge the daemon's socket to stdin and stdout (what ssh runs on a host)")], run: attach, long: "\
Attach opens the app (apex-ui) on a session: the current one, SESSION on
this machine's daemon, or DEST/SESSION on a destination reached through
its provider (user@host over ssh, or provider:name; see apex help
sessions), where apex is installed first. A session URL names both. FILEs
are opened in the session.

With -stdio, attach instead copies bytes between the daemon's socket and
its own stdin and stdout, starting the daemon if none answers. That is
what runs on a host: `ssh host apex -session=NAME attach -stdio` is the
whole remote story." },
    Cmd { name: "new", usage: "apex new [-diagnostic | -scratch [-view]] [-label=LABEL] [-type=TYPE] [-set KEY=VALUE]... [PATH]", short: "a new window, with stdin in it", flags: &[switch("diagnostic", "a diagnostic window: scratch, made stashed, what is new in it said in a toast"), switch("scratch", "a scratch window, never dirty, and always a new one: what it shows is changed by the %ID printed (apex text write %ID)"), switch("view", "with -scratch: shown as its View (a .md drawn as a document), not as its source"), flag("label", "the window's label, beside its path"), flag("type", "what kind of text it holds, as a file's suffix says (md, html, diff): -set type=TYPE"), flag("set", "KEY=VALUE said of the window (apex win set); may be given more than once")], run: new, long: "\
New makes a new, empty window in the session and prints its name,
%ID, which is what any command takes for a window. When
stdin is not a terminal, its content goes into the window:

	./somecommand | apex new

A PATH is the window's file (relative to the current directory when it
is not absolute): Put writes the window there. Double-click the path in
the tag, or apex win rename, to change it later. See apex help windows.

With -diagnostic the window is a diagnostic one, as an +Errors window
is: a scratch window (PATH is where it is about, the current directory
by default) made in the stash, not laid out; what is written to it
after (apex text write, a tool) is said in a toast while it is stashed.
For a script's report on how things stand.

With -scratch the window is a scratch one, never saved and never dirty,
at PATH (a name for it: /man/cat(1)). It is always a new window, even
where one of that name is open: to change what a window shows, write
to the %ID this printed (apex text write %ID). Output to read, as
acme's plumber shows a manual page:

	man 1 cat | col -b | apex new -scratch '/man/cat(1)'

With -view as well, the window is shown as its View, as ⌘E or View in
its tag would: Markdown drawn as a document (its headings, lists,
tables, code and diagrams), HTML and SVG as pages. What it is, is said
by PATH's suffix (.md) or by -type:

	./report | apex new -scratch -view -type=md -label=Report $PWD/

is a window at the directory it is about, with words beside it for
what it is, and no file's name made up. -set KEY=VALUE (as often as
needed) says anything else of the window, to find it again by (apex
win list -where KEY=VALUE) or for a rule to ask (apex plumb rule add
-says); see apex help win. The name printed, %ID, is what to keep:
apex text write %ID replaces what is shown, and it stays a View. The
same command again at the same PATH is another window. For a script
or an agent to show the user something to read:

	printf '# Plan\\n\\n1. one\\n2. two\\n' | apex new -scratch -view plan.md" },
    Cmd { name: "open", usage: "apex open FILE...", short: "open files", flags: &[], run: open, long: "\
Open opens each FILE (relative to the current directory) in the first
column, as B2 on `New FILE` would, and prints the id and name of each
window. A file already open gets no second window." },
    Cmd { name: "win", usage: "apex win list [-json] [-names] [-where KEY=VALUE] | del WIN | rename WIN PATH | label WIN [TEXT] | set WIN KEY=VALUE... | get WIN [KEY] | status WIN STATE [kind=K] [progress=N] [MSG] | tag WIN [TEXT]", short: "list windows; delete, rename, label, status or tag one; say things of one", flags: &[], run: win, long: "\
Win list prints every window, column by column, a line each, the
fields separated by tabs: its id, its kind (file, dir, term, errors,
output, web, preview), its marks (* for unsaved text; > for a live window, a
process behind it, a terminal's or a win's, which is neither clean nor
dirty; + for a scratch window, which is never saved; - for none), its
path, its label, and its status (its state, and its message). A
window is listed once, as its own body is, whatever face shows on it
(a terminal under its agent's conversation is a term), and its status
is the most pressing of what its bodies say. With -names its name
follows as a seventh field, as a reference writes it -- its path when
it is a saved file's, %ID otherwise -- and after it the name of each
face on it, in the order they were put on, the last the one showing
(%12%conversation, /a/notes.md%preview). With -json, each line is
instead a JSON object with the fields id, kind, path, label, status
(state, kind, progress and msg, or null), scratch, live, dirty, name,
and faces: a list, empty for a window with none, of objects with face
(its word: preview), name, kind, path, label and showing (true for
the last). A face has no id of its own.

Win del WIN deletes a window as Del would: a dirty window is warned
once, and deleted the second time. The window goes whole, its faces
with it; WIN with a face (%12%preview) takes that face away and
leaves the window. Win rename WIN PATH moves the
window to another file (relative to the current directory); nothing is
written until Put. Win label WIN TEXT sets the window's label, the
words shown beside its path; no TEXT clears it. Win set WIN KEY=VALUE...
says VALUE of the window under KEY, and KEY= takes it back; win get WIN
prints all that is said, KEY=VALUE a line, and win get WIN KEY the one
value (failing where nothing is said). A key is a word of letters,
digits, ., - and _. Apex's own are label, tool (the tool that owns the
window), note, start, diagnostic, and type: what kind of text the
window holds, as a file's suffix would say (md, html), which is what
View goes by where the name has no suffix. Any other key is yours: put
a tool's under its name (mytool.source=...). Win list -where KEY=VALUE
lists only the windows that say so (KEY= : those that say nothing
there), and -json has it all under meta. Win status WIN STATE
sets its status, how the work behind it stands, as apex status says a
terminal's (which see), and win status WIN clear takes it away. Win tag WIN prints the
user's text in the tag, the words after the path, label and verbs; with
TEXT, it replaces them.

WIN is a window's name -- %ID, its path, either with a face after it
(%12%conversation) -- or its bare id, its label, its kind when it is
the only window of that kind (errors), or a unique substring of a path
or label (see apex help windows)." },
    Cmd { name: "text", usage: "apex text read [-addr=ADDR] WIN | apex text read REF | apex text write [-addr=ADDR] WIN | apex text append WIN", short: "read a window's text, or what a reference names; write it", flags: &[flag("addr", "print only this address (sam syntax: 3,5 or /re/)")], run: text, long: "\
Text read prints the body of window WIN. With -addr, only the text the
address selects, in the Edit language's address syntax: a line range
(2,5), a regexp (/func main/), or anything Edit takes.

A terminal's text is read the same way: all it has shown that is kept,
its scrollback and then its screen, a line of the terminal a line (one
that wrapped joined), blanks at a line's end and blank lines after the
last dropped. Its lines are numbered from the top of what scrollback
is kept, so they drift as it is trimmed. apex term read prints only
the screen, as it is.

A whole reference, WIN:ADDR, is the same in one word, as it is written
where it is pointed at (apex help windows):

	apex text read '%12:3,5'
	apex text read src/lane.rs:120,148
	apex text read '%12%conversation:/Design/'

are apex text read -addr=3,5 %12 and so on. Quote a reference with #
in it for rc, and one with a regexp for any shell.

Text write puts stdin in the body of WIN in place of what is there:
all of it, or, with -addr or a whole reference, what the address
selects. Text append puts it after the body's end. Only the lines that
differ are changed, so a window written again and again by the tool
that keeps it -- apex new prints its name, %ID -- stays where whoever
reads it has it, and is one change to undo:

	w=$(apex new -scratch -label=Plan $PWD/)
	./plan | apex text write $w

A terminal is typed into (apex term send) and a page is not written." },
    Cmd { name: "edit", usage: "apex edit WIN PROGRAM", short: "run an Edit program on a window", flags: &[], run: edit, long: "\
Edit runs PROGRAM, in acme's Edit language (sam's commands), on the body
of window WIN, as `Edit PROGRAM` in its tag would:

	apex edit main.go ',x/foo/ c/bar/'

A program that only reads -- addresses, p and =, and the loops round
them (x, y, g, v) -- prints here, and leaves the window's selection
where Edit would; any other prints, as Edit in a tag does, in the
window's errors. apex edit FILE '=@' prints a reference to what is
selected there (apex help windows).

A terminal is read, not written: a program that only reads runs over
its text, and any other is refused, nothing changed:

	apex edit %12 ',x/error.*\\n/ p'
	apex edit %12 '$@ p'    the last command and its output" },
    Cmd { name: "sel", usage: "apex sel WIN [Q0 Q1] | apex sel REF", short: "read or set a window's selection", flags: &[], run: sel, long: "\
Sel prints the selection of window WIN as two character offsets, or with
Q0 and Q1 sets it. A whole reference, WIN:ADDR (apex sel '%12:3,5'),
sets it to what the address means there. The window is not scrolled to
it: see show. A terminal's selection is each client's and not the
session's to read or set: sel prints where its text ends, and for a
reference the offsets its address means, setting nothing." },
    Cmd { name: "snarf", usage: "apex snarf [-a] < TEXT | apex snarf [-a] [-ref] WIN[:ADDR]", short: "copy: stdin, a window's selection, or what a reference names", flags: &[switch("a", "add to what is in the snarf buffer"), switch("ref", "a reference to it, not its text")], run: snarf::snarf, long: "\
Snarf copies, as \u{2318}C does: into the session's snarf buffer and onto the
clipboard of every app on the session, which is the user's Mac's
wherever this runs. It copies stdin; or the selection of window WIN; or
what a whole reference names (apex help windows):

	make 2>&1 | apex snarf
	apex snarf %12
	apex snarf 'main.go:/func main/'
	apex snarf '%7:$@'        the last command in a terminal, and its output

With -ref it copies a reference to that, as Addr in a tag does, to paste
where a place is meant. With -a it adds to what is in the snarf buffer:

	apex snarf one.go:3,9 && apex snarf -a two.go:20,31

A PNG or a JPEG on stdin goes on the clipboard, and the snarf buffer,
which is text, stays as it is. Nothing on stdin copies nothing. A
terminal's selection is its app's and not the session's: say which part." },
    Cmd { name: "paste", usage: "apex paste [-snarf | -type=TYPE] [WIN[:ADDR]] | apex paste -types", short: "print what \u{2318}V would paste, or paste it in a window", flags: &[switch("snarf", "the session's snarf buffer, not the clipboard"), flag("type", "what to take: text (the default), image/png or image/jpeg"), switch("types", "list what there is to take")], run: snarf::paste, long: "\
Paste prints what \u{2318}V would paste: the clipboard of the app the user is
at, which is their Mac's, though the session and this are on another
host. With WIN it is pasted there: over the window's selection, or over
what an address means ($ is the end), one change to undo; in a
terminal, as \u{2318}V pastes there.

	apex paste | jq .
	apex paste %12
	apex paste '%12:$'
	apex paste -types
	apex paste -type=image/png > shot.png

The clipboard is read just after a key in one of the session's
terminals, as when this is typed there, from the app the key was typed
in: a program does not read it behind the user's back. What a password
manager marked as one is not read at all. Where it is refused, paste
says so and prints nothing else: it never prints another thing in its
place.

With -snarf it is the session's own snarf buffer, always there to read,
for a script or an agent: what was last snarfed in the session, which is
not what was copied in another program since." },
    Cmd { name: "show", usage: "apex show WIN [Q | :LINE] | apex show REF", short: "bring a place in a window on screen", flags: &[], run: show, long: "\
Show brings the text at character offset Q, or the start of line LINE,
of window WIN into view, scrolling only if it is off screen; with a
whole reference, WIN:ADDR, where its address starts; with no
place, the selection. Nothing else moves: not the selection, not the
mouse, not the back stack (compare plumbing a file:line, which does all
three). acme's show after addr=." },
    Cmd { name: "exec", usage: "apex exec [WIN] COMMAND", short: "run a command as B2 would", flags: &[], run: exec, long: "\
Exec runs COMMAND as B2 on it would: in the context of window WIN, or of
the top row when no window is given. Built-ins (Put, Del, Look, ...),
rule verbs and shell commands alike. WIN is the body the command is
run in: a window's own, or with a face after it that face, so View in
notes.md%preview takes the preview away. Del closes the window wherever
it is run, whatever lens is on it (apex win del WIN%FACE takes a face
away and leaves the window):

	apex exec main.go Put
	apex exec notes.md%preview View
	apex exec 'Newterm'" },
    Cmd { name: "events", usage: "apex events [-shard=S]", short: "stream the session's entries", flags: &[flag("shard", "only shards whose name starts with S (buffer, window, layout, term, meta)")], run: events, long: "\
Events prints every entry appended to the session, as it happens, one
JSON object per line: the shard, its sequence number, the attachment that
appended it, and the operation. It runs until the connection ends. This
is acme's event file, generalised: a tool that wants to follow edits,
selections, or windows reads this." },
    Cmd { name: "ps", usage: "apex ps [-a]", short: "the processes the session is running", flags: &[switch("a", "the last few that ended too, and how each is")], run: ps, long: "\
Ps lists the processes the session is running, as its record has them
(what the session's tag shows as pills): what B2 started from a tag
(shell commands, Win, the profile and attach scripts, tools started
from them). One per line: the pid, the name (the first word, what Kill
and apex kill go by), where it was started from (a window id, or top),
when (3:04PM today, Mon3:04PM this week, 2Jan06 before), its directory,
and the whole command line. With -a the last few that ended are listed
too, and a last field says how each is: running, done, exit N, signal N
or hangup, and when it ended. Terminals' shells are listed too while they run, named
after the shell (or the command Newterm was given). A program may say
what it is called (apex tool lsp is lsp, not apex); one the server did
not start is listed for as long as it stays connected." },
    Cmd { name: "cd", usage: "apex cd [DIR]", short: "the session's current directory", flags: &[], run: cd, long: "\
Cd changes the session's current directory to DIR (relative to the
directory apex cd is run in, so apex cd . is here), a directory on the
session's host. Commands run from the session's tag or a column's tag
run there, terminals made from them start there, and windows show
paths inside it relative to it (the directory itself as ./). The title
bar shows it, after the host, as crumbs to change it by. Cd alone
prints it." },
    Cmd { name: "kill", usage: "apex kill NAME|PID...", short: "end running commands", flags: &[], run: kill, long: "\
Kill ends every running command named NAME, or the one with pid PID, as
Kill in the top row does: the command's process group is sent SIGTERM,
so what a shell started goes with it. Kill waits for them to end (ten
seconds at most); the commands left running are listed afterwards, as
ps lists them, and if one of those named is among them kill says so
and fails." },
    Cmd { name: "resume", usage: "apex resume TICKET", short: "start a program again where it was (program resume)", flags: &[], run: resume, long: "\
Resume is what a restored terminal types at its shell's first prompt
when a program in it said how to start it again (OSC 7577, the program
resume protocol): TICKET, a file the daemon wrote and only the user can
read, holds the command and its directory. Resume reads and removes it,
goes to the directory (or, gone, says so and stops), says what it
resumes, tells the terminal it is now that program's process, and
becomes the program, its arguments as they were, never read by a shell.

Which programs a terminal keeps a resume record for is the session's
Resume.programs setting: names, space-separated, claude, codex and agy
unless set (apex set Resume.programs 'claude codex agy nvim' in the
profile); off keeps none, and resumes none." },
    Cmd { name: "term", usage: "apex term new [CMD...] | apex term send TERM TEXT | apex term read TERM | apex term clear TERM", short: "terminals", flags: &[], run: term, long: "\
Term new makes a terminal window running the user's shell (the
Newterm.shell setting, else the daemon's $SHELL), or CMD through it (as
Newterm does), and prints its window's name, %ID. Term send
types TEXT into terminal TERM; a final newline is the Enter key. Term
read prints the terminal's screen. Term clear drops the terminal's
scrollback, keeping the screen (Clear in a terminal's tools menu). TERM
is a terminal's id, or its window's id or name.

A terminal keeps Newterm.scrollback lines of history (apex set
Newterm.scrollback N in the profile), 10000 by default." },
    Cmd { name: "web", usage: "apex web open URL | apex web [-label LABEL] <HTML", short: "web windows", flags: &[flag("label", "the window's label (default web)")], run: web, long: "\
Web open makes a web window on URL in the session, as Newweb URL in a
tag does, and prints the window's id. The page is rendered by the
client showing the session; only the URL is session state (the window's
path), so a reattach loads the page anew, and where the page goes the
path follows, with Back and Fwd along the navigation stack.

Web alone reads HTML on stdin into a window shown as a page: the HTML
is the window's text (edit, Put and Get it as text; the page follows
every change in place), a scratch window in the current directory,
labelled LABEL, or web. Relative links in it resolve against the window's directory on the
host (apexfile://). A link followed in such a page opens a web window
on it." },
    Cmd { name: "plumb", usage: "apex plumb [-dry-run] [-edit] [-win=WIN] TEXT | apex plumb rule add FLAGS | rm ID | ls", short: "plumb text; the rule table", flags: &[switch("dry-run", "only say what each rule would do"), switch("edit", "plan 9's B: only rules that open in the session, else TEXT as a path"), flag("win", "plumb as from window WIN (an id or a name), as B3 there would")], run: plumb, long: "\
Plumb sends TEXT through the session's plumbing rules from the current
directory, as B3 on it would: the first rule that matches and is taken
acts, and with none left the text is looked for in the window (Look).
With -win, the plumb comes from that window, as B3 in it would (rules
for one window, -win=ID, then apply), and a dry run says what would
happen there. With -dry-run, plumb prints what each rule would do instead. With -edit
only rules that open in the session are tried, and failing those TEXT is
opened as a path; that is what B does. Plumb exits non-zero when no
rule takes TEXT (the session looks for it instead, as B3 would).

Sessions have xdg-open in their PATH and as $BROWSER: a link to apex
beside the binary that plumbs its one argument, so programs opening a
URL or a file that way (gh, cargo doc --open, a browser's absence on
a remote host) open it in the session, as B3 on it would.

Plumb rule ls prints the table in the order it is tried: the rule's id,
its owner, its priority, and the flags that make it. Plumb rule rm ID
removes one of the session's; a tool's or a UI's is its own, to remove
or to take with it when it goes. Plumb rule add installs one, owned by
the session (or by this attachment with -mine, gone when it detaches):

	apex plumb rule add -text='https?://\\S+' -client=open -args='$0'
	apex plumb rule add -verb=Preview -file='\\.md$' -run='open -a Marked $file' -priority=10
	apex plumb rule add -file='\\.go$' -text='\\w+' -tool=lsp -priority=10
	apex plumb rule add -verb=Preview -file='\\.rst$' -tool=preview -start='apex tool preview'

See apex help rules for the predicates, the actions, and the templates." },
    Cmd { name: "switch", usage: "apex switch SESSION [WIN]", short: "show another session in the window on this one", flags: &[], run: switch_cmd, long: "\
Switch asks the window showing this session to show SESSION instead
(by its id, a unique prefix of it, its label, or KEY=VALUE that one
session says of itself: apex help ls), at window WIN there when given. Nothing happens when no window shows this session. B with
SESSION.WIN[:LINE] does the same and lands at a line." },
    Cmd { name: "B", usage: "apex B FILE[:LINE]... | apex B SESSION.WIN[:LINE]", short: "open files in the session (plan 9's B)", flags: &[], run: b, long: "\
B opens each FILE in the session from the current directory, at LINE when
given, through the plumbing rules that open in the session (see apex
help rules), else as a path. It is plan 9's B: a shell in an apex terminal
has it as a function." },
    Cmd { name: "editor", usage: "apex editor FILE", short: "$EDITOR: open FILE, exit when its window is deleted", flags: &[], run: editor, long: "\
Editor is plan9port's editinacme for apex, for use as $EDITOR: it opens
FILE in the session (through the rules that open in the session, as B
does, so an open window is shown and the pointer warped to it), waits
until the file's window is deleted, and exits. Run in a window ($winid says
which: a terminal, win's, a command run from a tag), it opens FILE over
that window instead, as a face on it called editor (%12%editor) -- on
the file's text if it is open elsewhere too -- and what the window
showed comes back when the face is deleted, or when editor goes. While
it waits the file's window, or the face, is labelled $EDITOR for the program waiting on it (git, say: the first
of its callers that is not a shell), since closing that window is what
the program waits for; interrupted, it puts the label back as it was.
Terminals and commands
have EDITOR set to apex-editor, a link to the apex binary beside it that
does the same (one word, since zsh and rc do not split $EDITOR into
words), unless the profile says otherwise." },
    Cmd { name: "notify", usage: "apex notify [-win=WIN]", short: "ask for the user's attention about a window, and wait until it is given", flags: &[flag("win", "the window the notification is about (an id, or a name); $winid by default")], run: notify_cmd, long: "\
Notify raises a notification on a window and waits until the user attends
to it. The window's handle shows it, and while any window is notified the
square at the top left takes the notification colour, and so does the
session's tab in the app. A click on the square takes the user to the
oldest notified window. The notification goes when the user takes it that
way, or uses the window -- a click or a key in it -- and notify exits 0.
Interrupted, it exits and its notification goes with it, as a tool's does
when it detaches. Without -win it is about $winid, the window the command
runs in. For scripts that want someone to look:

\tmake test; apex notify" },
    Cmd { name: "env", usage: "apex env [-import] [KEY=VALUE...] | apex env agent [SOCKET]", short: "the session's environment", flags: &[switch("import", "this environment's changes become the session's")], run: env_cmd, long: "\
Env sets variables in the session's environment: what every terminal and
command started from then on gets, beyond the daemon's own. With no
arguments it prints the environment.

With -import, what env's own environment has changed, against what the
session gives a command, is applied to the session's: variables set or
changed are set there, and variables dropped are unset. The profile's
exit hook runs this, so the profile's environment at its end is the
session's, rc functions included (see apex help scripts).

The ssh agent: on a host, the daemon was started over one ssh connection
and would give everything that connection's agent, which dies with it.
Instead its terminals and commands get SSH_AUTH_SOCK as a link,
~/.apex/agent.sock, kept pointed at the newest agent that answers: one
forwarded to an apex connection (apex attach -stdio notes its own), to
an ssh login of yours (sshd's /tmp/ssh-*/agent.*), or one named by apex
env agent SOCKET (this shell's SSH_AUTH_SOCK when none is given). When
the connection whose agent it is ends, the link goes to the next, under
the shells already running. A daemon no connection started, whose own
agent answers (a Mac's), keeps it. apex env says where the link points.
SSH_AUTH_SOCK set in the session's environment overrides the link." },
    Cmd { name: "set", usage: "apex set [KEY VALUE | KEY=VALUE | KEY]", short: "a setting: what the session says of itself", flags: &[], run: set, long: "\
Set records a setting in the session: the session's own, or the attaching
client's when run from its attach script (see apex help scripts), gone
when that client detaches. A client reads its own settings first, then
the session's. With no arguments, set prints every setting with its
owner. Set KEY prints the session's own value (failing where it says
nothing), and set KEY=VALUE is set KEY VALUE; KEY= takes it back.

A session's own settings are what it says of itself, and it is found
by them: apex ls -where KEY=VALUE, apex new-session -key, and
KEY=VALUE wherever a session is named (apex help ls). Any key apex
does not use is yours: put a tool's under its name (work.path=...).
With -session, another session's: apex -session NAME set KEY.

Settings in use:

	Preview.EXT CMD   the converter for files with that extension: a
	                  command reading the file on stdin, writing HTML
	                  (apex help preview); .md and .markdown have
	                  'apex md', .html, .htm and .svg 'cat' unless set;
	                  an empty value turns one off
	Preview APP       the app a rule's own -client=preview falls back to
	lsp.LANG CMD      the language server for LANG (apex help tool)
	lsp.LANG.ext EXTS the extensions of LANG's files ('ml mli'): any
	                  language, with lsp.LANG; a known one's replaced
	lsp.root MARKER   an overriding workspace-root marker for every language;
	lsp.LANG.root MARKER overrides it for one language
	Newterm.shell SH  the shell Newterm runs (a path, or a name on the
	                  daemon's PATH); the daemon's $SHELL otherwise
	Newterm.marks off a terminal's shell is not led to mark its prompts
	                  (apex help shell-integration)
	Tag.top WORDS     the words the top row begins with; Tag.column
	Tag.column WORDS  and Tag.window, a column's tag and a new window's.
	Tag.window WORDS  A tag still as it was made takes them (so a profile
	                  sets its session's); one typed into is left alone.
	                  Empty, apex's own: 'Newcol Newterm Win Web Kill
	                  Putall', 'New Cut Paste Snarf Sort Zerox Delcol',
	                  'Look'" },
    Cmd { name: "cat", usage: "apex cat [-watch] PATH", short: "the bytes of a file on the host", flags: &[switch("watch", "and again at every change, until interrupted")], run: cat, long: "\
Cat prints the file PATH as it is on the session's host, whatever machine
the command runs on. With -watch it prints it again each time it
changes, until interrupted. The bytes come as the app's do (apex-blob:,
DESIGN.md \"Bytes\"): what this machine has had of the file before is
not sent again." },
    Cmd { name: "put", usage: "apex put PATH <BYTES", short: "stdin written to a file on the host", flags: &[], run: put, long: "\
Put writes stdin to the file PATH on the session's host, whatever
machine the command runs on: as the app writes a file (apex-blob:),
only the chunks of it the host has not got going." },
    Cmd { name: "io", usage: "apex io [-watch] METHOD URL [<BODY]", short: "a request on the session's I/O plane", flags: &[switch("watch", "keep the stream open: every change to the file comes again")], run: io_cmd, long: "\
Io sends one request on the session's I/O plane, the streams beside the
log that clients use for files and, later, the network (WEB.md), and
prints the answer's body. The status goes to stderr when it is not 200
and the exit status is 1 then. What the host answers today:

	apex-blob:...      a file's bytes, as chunks and versions (DESIGN.md
	                   \"Bytes\"; apex cat and apex put are the plain way)
	GET http://URL     fetched by the host, on its network (any method;
	                   stdin is the body when it is not a terminal)
	CONNECT HOST:PORT  a byte tunnel to there from the host: stdin goes
	                   in, what comes back goes to stdout (nc)

The plane is HTTP-shaped: a request opens a numbered stream, the answer
is a status and a body, and a watch or a tunnel is a stream that does
not end on its own." },
    Cmd { name: "preview", usage: "apex preview FILE", short: "show FILE as a page, live", flags: &[], run: preview_cmd, long: "\
Preview shows FILE as a page (Preview in its tag does the same): the
file's buffer, opened if it is not, goes through the converter its
extension names in the settings (Preview.EXT, see apex help set) and
the HTML is a preview window at FILE beside it, kept so as the
buffer changes, unsaved edits included. The converter runs on the
host as apex tool preview FILE, a command named preview (apex ps,
Kill preview); it ends with either window. Relative links in the page
resolve in the file's directory (apexfile://)." },
    Cmd { name: "diff", usage: "apex diff [-C DIR | -R] [FILE]", short: "show a diff: its files, the old beside the new, each line's number a way into its file", flags: &[flag("C", "the directory the diff's paths are under (default the current one)"), switch("R", "the diff's paths are under the repository's root: -C that, found from the current directory")], run: diff_cmd, long: "\
Diff shows a unified diff -- what diff -u or git diff writes, read from
FILE or from stdin (git diff | apex diff); git's however it is set to
write it, in colour, with other prefixes or none -- in the window DIR/
labelled Diff. The window's text is the diff itself, and apex draws it
as one: each file under a header naming it with how much it changed;
the old file on the left and the new on the right when the window is
wide enough for that, and one column when it is not (it switches as the
window is resized; a file that is new, or gone, is always one); every
line numbered, with a bar in its gutter and a tint when it was added
(blue) or removed (orange, in stripes), and the part of a changed line
that differs from the line it replaced on a deeper tint.

Between hunks a pill says how many of the file's lines are not shown. A
click on it brings them, read from the file as it is now; where there
are many, its arrows bring twenty from either end. They are written
into the diff as context, so the window is still a diff and no more. A
file that is no longer as the diff left it has nothing to bring.

B3 on a line's number opens the file at that line of it (a removed
line, at the line of the new file where it was); a file's name in its
header is opened as any name is. The paths in the diff are taken under
DIR, -C's, or the current directory; a git diff's a/ and b/ come off.
A diff made in a directory under a repository's root has its paths
from the root (git diff, jj diff, hg diff): -R is -C the root, which
is the nearest directory up from the current one with a .git, .jj,
.hg or .sl in it.
What is selected, looked for and copied is the diff's own text. The
window is made the first time and written over after that, and it is
scratch: nothing for Del to ask about. Tools have the same through the
SDKs (Tool::diff in Rust, Diff in Go, diff in the bridge)." },
    Cmd { name: "output", usage: "apex output [-C DIR] [LABEL...]", short: "put what is read from stdin in a directory's output window, under LABEL", flags: &[flag("C", "the directory whose output window it is (default the current one)")], run: output_cmd, long: "\
Output reads stdin and puts it in the output window of DIR (the current
directory's): the window a command run in apex prints to, which is on
screen and kept, where an errors window is shown in passing. What is
read is one run there, an entry of the window's outline, under a line
that says LABEL -- as a command's output is under its command:

    grep -n TODO *.rs | apex output todos

With no LABEL the line says output. Lines that begin path:line are
hits: B3 on one goes there, and what was read is then the session's
current hit list (apex hits), for Next and Prev (⌥⌘] and ⌥⌘[) to go
through. Nothing read is nothing written, and no window made." },
    Cmd { name: "hits", usage: "apex hits", short: "print the current hit list, and where in it the user is", flags: &[], run: hits_cmd, long: "\
Hits prints the session's current hit list, what Next and Prev go
through: a line each, the fields separated by tabs -- the window the
list is in, > for the hit last gone to and - for the others, and the
place (path:line, or path:line:col, the path as it was printed). The
list is what a command last printed with hits in it, in an output or an
errors window, a win or a terminal, or the one the user last B3'd a hit
of. Nothing is printed where there is none." },
    Cmd { name: "md", usage: "apex md <MARKDOWN", short: "Markdown on stdin to HTML on stdout", flags: &[], run: md, long: "\
Md converts Markdown on stdin to an HTML page on stdout: CommonMark
with tables, footnotes, strikethrough and task lists, styled as GitHub
renders Markdown (its own stylesheet, fonts included), each heading
with the id GitHub gives it (#binding-phase), for links within the page.
Every block is preceded by an empty span carrying the
source line it starts on (data-line, counted from 1), which is how a
preview follows dot; a converter of your own may do the same. It is the
converter Preview uses for .md and .markdown files unless a setting
names another." },
    Cmd { name: "tool", usage: "apex tool win [CMD...] | apex tool lsp [-v] | apex tool preview [[-alone] FILE] | apex tool web | apex tool outline | apex tool agent [ARGS] | apex tool bridge NAME", short: "the tools that come with apex", flags: &[], run: tool_cmd, long: "\
Tool runs one of the tools that come with apex. None is privileged: each
attaches to the session like anything else on this command line and works
through the same protocol.

apex tool win [CMD...] is acme's win: a shell ($acmeshell, rc by default;
or CMD) in a text window named dir/-host in the last column, the editable
transcript. The shell's output is inserted at the output point; what you
type after it goes to the shell at each newline (or ^D), and the point
moves past it; ^C or DEL typed interrupts and drops the typing; Send
appends the snarf buffer and a newline; the tools menu offers Interrupt
and EOF; labels in the output (awd) name the window. A program that
turns echo off (a password) is served raw: keys go at once and leave the
window. Win in a tag runs this in the window's directory; Kill Win ends
it. Newterm is the other kind of shell window: a real terminal, running
the user's shell.

apex tool lsp attaches as the tool named lsp and runs language
servers for the files open in it, one per workspace root: gopls,
rust-analyzer, pyright, typescript-language-server, clangd, Lean's
(lake serve) and Dafny's (dafny server) unless a setting lsp.LANG names another command. Any other language is the
extensions of its files and its server, two settings:

	apex set lsp.ocaml.ext 'ml mli'
	apex set lsp.ocaml ocamllsp

(an lsp.LANG.ext for a language it knows replaces that one's
extensions; a workspace root is found by .git). The optional lsp.root setting names
a workspace marker that takes precedence over the built-in language markers;
lsp.LANG.root overrides it for one language. Documents are opened as buffers
appear and every edit is fed incrementally. Diagnostics go to root/+lsp,
one plumbable file:line:col: message per line. Each document's
symbols are its window's outline, stops down its scrollbar and a list
the pointer there brings out, asked again as edits settle. What matters goes to
stderr as it happens: a server starting, its indexing beginning and
ending, when it is ready, and when it exits; with -v every request,
answer, progress report and diagnostic too (APEX_LSP_DEBUG=1 dumps the
messages themselves). A language's verbs appear in its windows only
once a server of it is ready, so their appearing says so.

apex tool bridge NAME attaches as the tool named NAME and speaks JSON,
one object per line, on its standard input and output, so a tool can
be written in any language without the wire protocol: commands in
(windows, new, open, read, write, select, rename, live, delete, exec,
errors, output, rule, unrule, ack, watch, set) answered in order, events out
(hello, plumb when a rule of the tool's matched, edit for a watched
window, renamed, deleted, bye). The Go package under go/ is a client
of it; its source lists every command and event. A tool in Rust uses
the apex-tool crate, which the bridge is built on, in-process.

Its rules, gone when it exits: cmd-B3 on an identifier in a source file
goes to the definition (B3 itself stays acme's look; on a laptop, where
cmd-click is B3, ctrl-cmd-click is cmd-B3), and the tools menu of a
source window offers Def Refs Type Hov Sig Fmt Rn. Definitions open and select; references are listed in the
output window, a place a line with the line's text (Next and Prev go through them); hover and signatures go
to the errors window; Fmt replaces the text with the server's formatting; Rn NAME
renames. Back and Fwd are apex's own words, this tool running or not:
they walk the session's navigation stack. Every jump (Def, B3 on
file:line, apex B) records where it left from, and Back returns there,
Fwd undoes a Back; cmd-[ and shift-cmd-B3 are Back, cmd-] is Fwd. With
nowhere to go they do nothing.

Start it from the host's profile: apex tool lsp & (see apex help scripts).
APEX_LSP_DEBUG=1 traces the JSON-RPC on stderr.

apex tool preview is the resident tool behind Preview, started when
first wanted: a session's rules send Preview on Markdown, HTML and SVG
files to it, with -start='apex tool preview' (see apex help plumb), and
it adds the session one for every other extension a converter is set
for (Preview.EXT) while it runs. It shows each file Preview is used on
as a page beside it, live, and exits when no preview has been open for
a minute. A link in a preview to a file Preview converts opens that
file's preview alone (at the link's line), made from the file on disk
until a window is open on it; to any other file, it plumbs it. Source
in a preview plumbs the file it shows. What a preview fetches on the web
(http, https, localhost too) the client fetches itself; its file's
directory and file:// links are the host's. Back and Fwd in a preview (cmd-[
and cmd-]) walk the session's navigation stack, a link followed a jump
from the page it was in to the next. apex tool preview FILE does that once, for FILE (apex preview
FILE); apex tool preview -alone FILE shows FILE's preview alone, as a
link's, its window not opened. A session made again from a dump
starts each preview it had again, as it was made.

apex tool web is the resident tool behind pages on the web, started
the same way, by the session's Web and Newweb rules: it answers Web
(the address given, else the selection: a URL, or a path that is the
host's file; with neither, a blank page whose address is typed) and
Newweb URL anywhere, owns the pages they make and any other at an
address nobody owns, keeps each page's history, answers Back, Fwd and
Get in their tags, and exits when it has had no page for a minute. Run
by hand, it offers Web and Newweb itself where no rule of the
session's does.

apex tool outline is the resident tool behind Outline, in every
window's tools menu, started by the session's Outline rule: it makes
the window's outline (what its scrollbar shows: a file's symbols, a
terminal's commands, a page's headings) a text lens on it, the
window's outline face, an entry a line. B1 or B3 on a line goes there,
the lens gone; the lens's input strip filters it, and Return there
goes to the selected entry. Outline or cmd-Return on the lens takes it
away. It exits when it has had no lens for a minute.

apex tool agent attaches as the tool named agent and serves the
session's terminals that run coding agents (Claude Code, Codex, Muse,
pi, Antigravity), fed by the hooks those agents offer: apex tool agent install puts
them in (uninstall takes them out), each one apex tool agent hook AGENT,
which appends the event to ~/.apex/agent/SESSION.jsonl. While an agent
runs, its terminal's tools menu has Transcript, Preview and Changes,
and View (⌘↩) puts its conversation in the terminal's place, a prompt
written under it and Send (⌘↩ there) typing it in, View again giving
the terminal back;
while it asks something, Allow Deny Ask; when it wants you, its
terminal raises a notification; and its terminal's status says how it
stands, as apex status has it (working on the call it runs, as far
along as its plan; blocked on what it asks; done; failed), beside the
window's label and in the sidebar. An agent that says what it is doing
itself (OSC 7501, the Program Status Protocol: Claude Code from 2.1.295
does) has its terminal's status and marks from that, and none from the tool. -a adds the overview window, DIR/-agent;
-all widens it to every agent on the machine. apex tool agent ls, wait
ID and events [-all] are the logs as text, for scripts." },
    Cmd { name: "label", usage: "apex label TEXT", short: "title this terminal's window", flags: &[], run: label_cmd, long: "\
Label gives the window of the terminal it runs in the title TEXT,
through the escape sequence acme's win reads (plan9port's label). A
terminal's window is named DIR/-TITLE, DIR being the directory the shell
last reported (OSC 7; apex awd reports it) and TITLE its title (a label,
or an xterm title); with no directory ever reported the name is -TITLE,
and before either it is where the shell started and the host." },
    Cmd { name: "status", usage: "apex status [-win=WIN | -id=ID] STATE [kind=K] [progress=N] [MSG] | clear", short: "say how this window's work stands", flags: &[flag("win", "the window (an id, or a name); $winid by default"), flag("id", "a record of the terminal's, for a part of the work (build/test), said through OSC 7501")], run: status_cmd, long: "\
Status says how the work in the window it runs in stands -- a
terminal's, a win's, any window apex started it in ($winid), or WIN --
as the Program Status Protocol (OSC 7501) has a program say it. STATE is
one of the protocol's:

  idle     at rest, waiting for the user's next instruction
  working  running, perhaps progress=N percent along
  done     finished, the result ready and not yet seen
  blocked  unable to go on until the user does something:
           kind=permission, question or auth says what, MSG why
  error    failed and stopped

and MSG says more: the window's status, its state and its MSG (or its
state's word), beside its label and in the sidebar. Working turns the
window's handle, filled as far as its progress says; done, blocked and
error raise its notification. It stands until the next is said, until
clear, or until a click on its pill clears it.

With -id, or with no window known (a shell over ssh), it is said to the
terminal instead, as a program would (OSC 7501): one record of the
terminal's, by ID, its window's status being the most pressing of them
(blocked, then error, done, working, idle). A terminal's working and
blocked records end at the shell's next prompt; idle and done stand
until cleared. Clear clears the record (with no ID, every one).

  apex status working progress=40 compiling
  apex status blocked kind=question which region?
  apex status -id=deploy working deploying
  apex status clear" },
    Cmd { name: "awd", usage: "apex awd [LABEL]", short: "name this terminal's window after its directory", flags: &[], run: awd, long: "\
Awd reports the terminal's working directory (OSC 7) and titles the
window LABEL (the host's name unless given), so the window is named
PWD/-LABEL, as plan9port's awd names it. rc does this on every cd in an
apex terminal; for zsh, bash and fish see examples/profile." },
    Cmd { name: "version", usage: "apex version", short: "print the build id, and the daemon's", flags: &[], run: version, long: "\
Version prints this build's id, a hash of the sources it was built from,
and the protocol it speaks; then, when a daemon answers on the socket,
a second line with the daemon's own, and a note when they differ. A
daemon says its own on every connection; a client of another protocol
refuses to go on and says so, and one of another build with the same
protocol carries on." },
];

/// Help topics beyond the commands.
const TOPICS: &[(&str, &str, &str)] = &[
    ("sessions", "sessions, daemons and their URLs", "\
A daemon holds sessions; a session is a set of windows, buffers and
terminals on one machine, with its state kept by the daemon so that
clients can attach and detach without losing anything. Every session is a
URL: local:///NAME on this machine's daemon, ssh://user@host/NAME on a
host reached over ssh, PROVIDER://ARG/NAME through a provider. The
default session is called default.

A provider is a command apex-remote-PROVIDER on the PATH that runs a
command on a destination: apex-remote-PROVIDER DEST COMMAND. ssh is built
in. Attaching through a provider installs this build's apex and rc on the
destination (in ~/.apex/bin), starts a daemon there if none answers, and
bridges frames through `apex attach -stdio` run there.

A daemon says its build id first on every connection. A client of another
build stops there and says what to do: apex stop on its machine, then
attach again. A daemon keeps its sessions across that (apex help stop);
the programs running in their terminals end."),
    ("scripts", "the profile and attach scripts", "\
Two scripts, named by what they configure. The host's ~/.apex/profile
is the session's setup on the machine running the daemon; the client's
~/.apex/attach is its own per attachment, the UI's tweaks. On one
machine both live in the same ~/.apex, each run once in its role. When
a session is made, one rc on its host sources the host's profile. It runs
like any command, a process named profile with its output in
the errors window, with apexsession (the session's id), apexsessionlabel and
APEX_SOCKET set, so apex in it
configures the session: apex open, apex exec Newcol, apex set, apex
plumb rule add, apex tool lsp &. The profile's environment at its end
is the session's: variables it sets or changes (x=y, path=($home/bin
$path)) and functions it defines (fn g { ... }, exported as rc does)
are what every terminal and command gets from then on, and what it
unsets is gone. An exit hook (rc's sigexit) sends it back through apex
env -import, so a profile that defines its own sigexit forgoes this.

Every time a client attaches, its ~/.apex/attach runs on the host the
same way, with apexattachment naming the attaching client, so apex set
there records that client's own settings (apex help set). See
examples/profile for one that has shells name their windows on cd."),
    ("rules", "plumbing rules", "\
B3 (and apex plumb) walks the session's rule table in priority order,
highest first, then by age; the first rule that matches and is taken ends
the walk, and with none left the text is looked for in the window (Look).
A rule's verb is the command it answers: plumb is B3; any other verb is
offered in the tools menu (B4, or shift-click) of every window the rule
applies to, and B2 on the word does the same. The verb exec is special:
it takes every B2 command in the windows it applies to that no builtin
and no other verb took, the whole line as its text (win's rule, so that
B2 on an old command line runs it again); it is no word in the menu.
-unlisted keeps a verb of your own out of the menu the same way, without
taking it away: B2 still runs it wherever it is written. It is for verbs
that want a place or an argument -- a word a tool writes into a window
to be clicked where it stands, or one that means nothing on its own --
which would otherwise only crowd the menu.

Predicates (all given must hold):
	-text=RE      the plumbed text (a verb's arguments) matches RE, whole;
	              its groups bind $0..$9
	-file=RE      the window's name matches RE
	-owner=RE     a tool named by RE owns the window (it made it and
	              writes it): what says a rule is about one tool's
	              windows and no others, where a name would guess. A
	              window no tool owns is owned by nobody, its name the
	              empty one, so -owner='' means a real file
	-says=KEY=RE  what the window says of itself under KEY (apex win set,
	              apex new -set) is named by RE, whole; nothing said is the
	              empty word, so -says=KEY= means it says nothing there.
	              type is the kind of text it holds -- what it says, else
	              its name's suffix: -says=type=md is every Markdown, a
	              file notes.md and a tool's window that says type=md alike
	-win=ID       the window is the one with this id, whatever its name
	              (ids are never reused: a tool's rules for its own window),
	              in its own body
	-face=N       with -win: in that face of the window instead, by its
	              number there (apex plumb rule ls prints it)
	-kind=K       file, dir, term, errors, output, web or preview
	-isfile=EXPR  EXPR, expanded, is a file (relative to the window's directory)
	-isdir=EXPR   ... a directory
Actions (exactly one):
	-edit=EXPR    open EXPR (name, or name:line) in the session
	-run=CMD      run CMD on the host in the window's directory, the
	              selection on stdin, output to dir's errors window
	-client=VERB -args=ARGS
	              ask the UI that asked to do VERB with ARGS (open a URL,
	              say); a UI that cannot refuses, and the walk goes on
	-tool=NAME    ask the tool attached as NAME; it answers within a second
	              or is taken to refuse (NACK), and the walk goes on
	  -start=CMD  when no tool NAME is attached, run CMD on the host (Plan
	              9's plumb client) and hold what matched until NAME
	              attaches; ten seconds without is a failure, and the walk
	              goes on
Templates expand $0..$9, $file, $dir, $win, $line and $sel.

Rules from the command line are the session's. A UI installs its own on
attach (URLs go to the platform's open; Preview where a Preview.EXT
setting names an app), a tool those naming it; both go when their owner
does. The session starts with three rules at priority -100 that open name
and name:line when they exist (~/name in the home directory), as B3
always did, and with rules at -10
that start the tools apex comes with when first wanted: Preview on
Markdown, HTML and SVG files (apex tool preview), Web and Newweb
anywhere (apex tool web). apex plumb -dry-run TEXT prints what each rule
would do."),
    ("windows", "naming windows", "\
A window has a path, a kind and perhaps a label, and these are its
state, not words in its tag. A file's window has the file's path; a
directory's ends in /; a terminal's is the directory its shell is in,
labelled with the host or the command; a directory's output window
(what commands run there printed, a run of it an entry of its
outline), its errors window (what they complained of, and notes) and
a file's preview are at the directory or file, of kind output, errors
and preview. A web window's path is its URL. A scratch window (output,
errors, a tool's pane) is never saved and never dirty.

A window has a name, by which it is pointed at. %N is the window
whose id is N (apex win list prints the ids, and with -names each
window's name): it does not change while the window lives, and is
no other window's. A window that has a path is named by its path too,
and the two are the same window.

A lens -- an agent's conversation over its terminal, a file's preview
-- is a face a tool puts on a window: another body of the same
window, not a window, with no id of its own. The last put on is the
one that shows, and when it is taken away what was under it shows
again. A face is named by its window's name and then %word:
%12%conversation, notes.md%preview. One put on over another is named
from the window all the same (%12%outline; the longer
%12%conversation%outline is still read). The faces are conversation
(the agent tool's), preview (Preview's), outline (the Outline lens),
editor (the file apex editor edits over the window it was run in),
and lens for one whose tool gave it no name. A name with no face is the window's own body.

A reference is a name and then, after a colon, an address in the Edit
language, NAME[:ADDRESS]:

	%12                     window 12
	%12:3,5                 its lines 3 to 5
	%12%conversation        the conversation over it
	notes.md%preview:/Use/  the next Use in the preview of notes.md
	src/lane.rs:120,148     lines 120 to 148 of a file

B3 on one goes there, the window (or its face) shown and the address
selected; apex plumb does the same from a shell, and apex text read,
apex sel and apex show take one whole. apex://SESSION/ in front of one
names it from another session (apex://3f2a9c1e/%12:3,5); the older
apex://SESSION/#N is still read. %12 and %12%conversation:3 are one
word in rc, zsh, bash and fish; quote a reference with # in it for rc
(a comment starts there), and one with a regexp for any shell. A file
whose own name ends in %word is still that file: the name as written
is tried first.

Commands take a window as WIN: such a name (%12, a path, either with
a face), or, as before, its bare id, its label, its kind when only one
window has it (errors), or a unique substring of a path or label. The
window a face is of may be said in any of those ways (errors%outline).

The tag shows the path, the label and the window's verbs (Del, Put,
Undo...) ahead of the user's own text, which is all the tag's text
holds. Double-click the path to rename the window (Put then writes it
there); an empty window from New (or apex new, with stdin in it) is
Untitled until it is given one. apex win rename and apex win label do
the same from a shell."),
];

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `apex-editor FILE`, the link $EDITOR names: `apex editor FILE`
    let argv0 = std::env::args().next().unwrap_or_default();
    match argv0.rsplit('/').next() {
        Some("apex-editor") => args.insert(0, "editor".into()),
        // xclip, xsel, wl-paste, wl-copy: the Mac's clipboard, through the
        // session's daemon (`clip`)
        Some(tool @ ("xclip" | "xsel" | "wl-paste" | "wl-copy")) => std::process::exit(clip::main(tool, &args)),
        // `xdg-open URL-or-FILE`, the link $BROWSER names and programs
        // call to open things: plumbed, as B3 on it would
        Some("xdg-open") => {
            if args.len() != 1 || args[0].starts_with('-') {
                eprintln!("usage: xdg-open URL-or-FILE (apex: plumbed into the session)");
                std::process::exit(2);
            }
            args.insert(0, "plumb".into());
        }
        _ => {}
    }
    let global = match parse(GLOBAL, &args) {
        Ok(p) => p,
        Err(e) if e == "help" => overview(),
        Err(e) => die(&e),
    };
    let socket = global.get("socket").map(PathBuf::from).or_else(|| std::env::var("APEX_SOCKET").ok().map(PathBuf::from)).unwrap_or_else(default_socket);
    // in a terminal apex runs, `apexsession` names the session it is in
    let session = global
        .get("session")
        .map(String::from)
        .or_else(|| std::env::var("apexsession").ok())
        .or_else(|| std::env::var("APEX_SESSION").ok())
        .unwrap_or_else(|| "default".into());
    // a window named anywhere (session.N) as an argument: the command
    // works in that session, on that window
    let mut args = global.args.clone();
    let mut session = session;
    if !matches!(global.args.first().map(String::as_str), Some("B" | "plumb" | "switch" | "attach" | "new-session" | "end-session" | "rename-session" | "ls" | "editor")) {
        for a in args.iter_mut().skip(1) {
            if let Some(loc) = apex_server::global_window(a) {
                if let Some(s) = loc.session {
                    session = s;
                    *a = loc.name;
                }
            }
        }
    }
    let ctx = Ctx { socket, session };
    if global.is("ensure-server") {
        if let Err(e) = ensure_server(&ctx.socket, &ctx.session) {
            die(&e);
        }
    }
    let Some(name) = args.first().cloned() else { overview() };
    if name == "help" {
        help(global.args.get(1).map(String::as_str));
    }
    let Some(cmd) = COMMANDS.iter().find(|c| c.name == name) else {
        eprintln!("apex {name}: unknown command\nRun 'apex help' for usage.");
        std::process::exit(2);
    };
    let parsed = match parse(cmd.flags, &args[1..]) {
        Ok(p) => p,
        Err(e) if e == "help" => {
            usage(cmd);
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("apex {name}: {e}");
            usage(cmd);
            std::process::exit(2);
        }
    };
    if let Err(e) = (cmd.run)(&ctx, &parsed) {
        if e == "usage" {
            usage(cmd);
            std::process::exit(2);
        }
        eprintln!("apex {name}: {e}");
        std::process::exit(1);
    }
}

fn die(msg: &str) -> ! {
    eprintln!("apex: {msg}\nRun 'apex help' for usage.");
    std::process::exit(2);
}

/// `apex CMD -h`: the usage, briefly, and where the rest is.
fn usage(cmd: &Cmd) {
    eprintln!("usage: {}", cmd.usage);
    for f in cmd.flags {
        eprintln!("\t-{}{}\n\t\t{}", f.name, if f.boolean { "" } else { "=VALUE" }, f.help);
    }
    eprintln!("Run 'apex help {}' for details.", cmd.name);
}

/// `apex help`, `apex`: the commands and the topics.
fn overview() -> ! {
    println!("Apex is acme, remade: a text editor and shell, remote and scriptable.\n");
    println!("Usage:\n\n\tapex [-socket=PATH] [-session=NAME] [-ensure-server] <command> [arguments]\n");
    println!("The commands are:\n");
    for c in COMMANDS {
        println!("\t{:<19}{}", c.name, c.short);
    }
    println!("\nUse \"apex help <command>\" for more information about a command.\n");
    println!("Additional help topics:\n");
    for (t, s, _) in TOPICS {
        println!("\t{:<19}{}", t, s);
    }
    println!("\nUse \"apex help <topic>\" for more information about that topic.\n");
    println!("The flags apply to every command:\n");
    for f in GLOBAL {
        println!("\t-{}{}\n\t\t{}", f.name, if f.boolean { "" } else { "=VALUE" }, f.help);
    }
    std::process::exit(0);
}

/// `apex help CMD|TOPIC`.
fn help(what: Option<&str>) -> ! {
    let Some(what) = what else { overview() };
    if let Some(c) = COMMANDS.iter().find(|c| c.name == what) {
        println!("usage: {}\n", c.usage);
        if !c.flags.is_empty() {
            for f in c.flags {
                println!("\t-{}{}\n\t\t{}", f.name, if f.boolean { "" } else { "=VALUE" }, f.help);
            }
            println!();
        }
        println!("{}", c.long);
        if c.name == "plumb" {
            println!("\nThe flags of plumb rule add:\n");
            for f in RULE_FLAGS {
                println!("\t-{}{}\n\t\t{}", f.name, if f.boolean { "" } else { "=VALUE" }, f.help);
            }
        }
        std::process::exit(0);
    }
    if let Some((_, _, text)) = TOPICS.iter().find(|(t, _, _)| *t == what) {
        println!("{text}");
        std::process::exit(0);
    }
    eprintln!("apex help {what}: unknown help topic. Run 'apex help'.");
    std::process::exit(2);
}

fn tool(ctx: &Ctx) -> Result<Remote, String> {
    Remote::connect_as(&ctx.socket, &ctx.session, "apex-cli", AttachmentKind::Tool).map_err(|e| format!("{}: {e}", ctx.socket.display()))
}

/// Pump until `done` or the timeout.
fn wait(r: &mut Remote, mut done: impl FnMut(&Remote) -> bool) -> Result<(), String> {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if done(r) {
            return Ok(());
        }
        match r.step(Duration::from_millis(20)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("connection closed".into()),
        }
    }
    if done(r) {
        Ok(())
    } else {
        Err("timed out".into())
    }
}

// ---- server, sessions -----------------------------------------------------------

fn server(ctx: &Ctx, _: &Parsed) -> R {
    if let Some(d) = ctx.socket.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    eprintln!("apex server: session {} on {}", ctx.session, ctx.socket.display());
    // the host's ssh agent, or the link to the newest forwarded one
    apex_server::agent::keep();
    Daemon::run(&ctx.socket, &ctx.session).map_err(|e| e.to_string())
}

/// Start a daemon in the background if the socket does not answer.
fn ensure_server(socket: &Path, session: &str) -> R {
    if UnixStream::connect(socket).is_ok() {
        return Ok(());
    }
    // a new daemon's first session: the label asked for, or the default
    // when what was asked for is an id (of a session that is gone with
    // the old daemon)
    let first = if apex_server::providers::valid_label(session).is_ok() { session } else { apex_server::providers::DEFAULT_SESSION };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    apex_server::daemon::spawn_server(&exe, socket, first).map_err(|e| format!("start server: {e}"))
}

fn hits_cmd(ctx: &Ctx, _: &Parsed) -> R {
    let c = tool(ctx)?;
    let Some(h) = c.node.hits() else { return Ok(()) };
    for (i, hit) in h.hits.iter().enumerate() {
        println!("%{}\t{}\t{}", h.at.window.0, if h.now == Some(i) { '>' } else { '-' }, hit.place);
    }
    Ok(())
}

fn ls(ctx: &Ctx, p: &Parsed) -> R {
    // -where KEY=VALUE: those that say so of themselves (KEY= : those
    // that say nothing under it)
    let said: Vec<(String, String)> = p.get("where").map(key_value).transpose()?.map(|(k, v)| (k, v.unwrap_or_default())).into_iter().collect();
    for s in apex_server::remote::sessions_saying(&ctx.socket, &said).map_err(|e| format!("{}: {e}", ctx.socket.display()))? {
        println!("{}\t{}", s.label, s.id);
    }
    Ok(())
}

/// What `eval "$(apex shell-integration zsh)"` sources: the marks a
/// session's shells are led to by default (`apex_server::shellmarks`),
/// for a shell that is not: one on another machine, reached by ssh.
fn shell_integration(_: &Ctx, p: &Parsed) -> R {
    use apex_server::shellmarks;
    let script = match p.args.first().map(String::as_str) {
        Some("zsh") => shellmarks::ZSH,
        Some("bash") => shellmarks::BASH,
        Some("fish") => shellmarks::FISH,
        _ => return Err("usage: apex shell-integration zsh|bash|fish".into()),
    };
    print!("{script}");
    Ok(())
}

/// `apex resume TICKET` (`Cmd` "resume"): the restored program started
/// again in place of this process, as its ticket says.
fn resume(_: &Ctx, p: &Parsed) -> R {
    use std::os::unix::process::CommandExt;
    let ticket = p.args.first().ok_or("usage: apex resume TICKET")?;
    let text = std::fs::read(ticket).map_err(|e| format!("{ticket}: {e}"))?;
    // a ticket is good once
    let _ = std::fs::remove_file(ticket);
    let r: apex_core::dump::DumpResume = serde_json::from_slice(&text).map_err(|e| format!("{ticket}: {e}"))?;
    let Some(prog) = r.argv.first() else { return Err("nothing to resume".into()) };
    // shown as it is, its controls and its direction marks escaped
    let shown: Vec<String> = r.argv.iter().map(|a| a.escape_debug().to_string()).collect();
    if let Some(dir) = &r.cwd {
        if std::env::set_current_dir(dir).is_err() {
            return Err(format!("{} is gone: not resuming {}", dir.escape_debug(), shown.join(" ")));
        }
    }
    eprintln!("apex: resuming {}", shown.join(" "));
    // the terminal's record is this process's now, which the program
    // will be: its pid stays across the exec
    if let Ok(token) = std::env::var(apex_server::resume::TOKEN_ENV) {
        use std::io::Write;
        let ask = apex_server::resume::Ask::Resume { argv: r.argv.clone(), cwd: r.cwd.clone() };
        let seq = apex_server::resume::sequence(std::process::id(), apex_server::resume::now(), &ask, &token);
        let mut out = std::io::stdout();
        let _ = out.write_all(seq.as_bytes());
        let _ = out.flush();
    }
    let e = std::process::Command::new(prog).args(&r.argv[1..]).exec();
    Err(format!("{}: {e}", prog.escape_debug()))
}

fn stop(ctx: &Ctx, _: &Parsed) -> R {
    // whatever its version: an old daemon may not read our Stop as one
    apex_server::remote::stop_any(&ctx.socket).map_err(|e| format!("{}: {e}", ctx.socket.display()))
}

/// A process as ps prints it: its pid, name, where it was run from,
/// when it started, its directory and command line -- and with `status`
/// how it is now (running, or how it ended).
fn print_proc(pid: u32, name: &str, ctx: ExecCtx, started: u64, dir: &str, cmd: &str, status: Option<String>) {
    let from = match ctx {
        ExecCtx::Window(w) | ExecCtx::Face(w, _) => w.0.to_string(),
        ExecCtx::Column(c) => format!("col {c}"),
        ExecCtx::Top => "top".into(),
    };
    let when = apex_server::when(started);
    match status {
        Some(st) => println!("{pid}\t{name}\t{from}\t{when}\t{dir}\t{cmd}\t{st}"),
        None => println!("{pid}\t{name}\t{from}\t{when}\t{dir}\t{cmd}"),
    }
}

/// `apex ps [-a]`: the session's processes as its record has them
/// (`Meta::procs`), oldest first; with -a the last few that ended too,
/// and how each is.
fn ps(ctx: &Ctx, p: &Parsed) -> R {
    let c = tool(ctx)?;
    let all = p.is("a");
    for r in c.node.state.meta.procs.iter().filter(|r| all || r.running()) {
        let status = all.then(|| match &r.exit {
            None => "running".to_string(),
            Some((st, at)) if st.is_empty() => format!("done {}", apex_server::when(*at)),
            Some((st, at)) if st.starts_with("signal") || st == "hangup" => format!("{st} {}", apex_server::when(*at)),
            Some((st, at)) => format!("exit {st} {}", apex_server::when(*at)),
        });
        print_proc(r.pid, &r.name, r.origin, r.started, &r.dir, &r.cmd, status);
    }
    Ok(())
}

fn kill(ctx: &Ctx, p: &Parsed) -> R {
    if p.args.is_empty() {
        return Err("usage".into());
    }
    let mut c = tool(ctx)?;
    let before: Vec<_> = c.node.state.meta.procs.iter().filter(|r| r.running()).cloned().collect();
    let known = |t: &String| before.iter().any(|r| r.name == *t || r.pid.to_string() == *t);
    if let Some(t) = p.args.iter().find(|t| !known(t)) {
        return Err(format!("{t}: no such command; apex ps lists them"));
    }
    let targets: Vec<&apex_core::state::Proc> = before.iter().filter(|r| p.args.iter().any(|t| r.name == *t || r.pid.to_string() == *t)).collect();
    let ids: Vec<Seq> = targets.iter().map(|r| r.id).collect();
    c.link.error = None;
    c.kill(p.args.clone());
    // their going is in the record: waited for as anything else here is,
    // then what is left is listed, and one of those asked for still
    // there is a failure (it took the signal and stayed, or the daemon
    // found nothing to signal)
    let left = |r: &Remote| -> Vec<String> { ids.iter().filter_map(|id| r.node.state.meta.procs.iter().find(|x| x.id == *id).filter(|x| x.running()).map(|x| format!("{} ({})", x.name, x.pid))).collect() };
    let _ = wait(&mut c, |r| left(r).is_empty());
    for r in c.node.state.meta.procs.iter().filter(|r| r.running()) {
        print_proc(r.pid, &r.name, r.origin, r.started, &r.dir, &r.cmd, None);
    }
    match left(&c) {
        l if l.is_empty() => Ok(()),
        l => Err(format!("still running: {}{}", l.join(", "), c.link.error.take().map(|e| format!(" ({e})")).unwrap_or_default())),
    }
}

/// `apex cd [DIR]`: the session's current directory, changed or said.
fn cd(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    match p.args.as_slice() {
        [] => {
            println!("{}", c.node.state.meta.cwd);
            Ok(())
        }
        [dir] => {
            let mut want = absolute(dir)?;
            if !want.ends_with('/') {
                want.push('/');
            }
            // as a shell's cd: dir/.. and ./dir are the directories named
            let want = apex_server::resolve(std::path::Path::new("/"), &want).display().to_string();
            let want = if want.ends_with('/') { want } else { format!("{want}/") };
            c.link.error = None;
            c.send(&ClientMsg::Cd { dir: want.clone() });
            wait(&mut c, |r| r.node.state.meta.cwd == want || r.link.error.is_some())?;
            match c.link.error.take() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
        _ => Err("usage".into()),
    }
}

fn version(ctx: &Ctx, _: &Parsed) -> R {
    println!("apex build {} protocol {}", apex_server::BUILD_ID, apex_server::proto::PROTOCOL);
    // the daemon on the socket too, when one answers: whether the two
    // can talk is the question the command is usually asked for
    if let Ok((protocol, id)) = apex_server::remote::daemon_build(&ctx.socket) {
        println!("{}", daemon_line(protocol, &id));
    }
    Ok(())
}

/// `apex version`'s second line: the daemon's build and protocol, and how
/// they stand against this command's.
fn daemon_line(protocol: u32, id: &str) -> String {
    let note = if protocol != apex_server::proto::PROTOCOL {
        " (another protocol: this apex cannot attach to it; apex stop, then attach again)"
    } else if id != apex_server::BUILD_ID {
        " (another build, the same protocol)"
    } else {
        ""
    };
    format!("daemon build {id} protocol {protocol}{note}")
}

fn tool_cmd(ctx: &Ctx, p: &Parsed) -> R {
    match p.args.first().map(String::as_str) {
        Some("lsp") => apex_tool_lsp::run(&ctx.socket, &ctx.session, p.args[1..].iter().any(|a| a == "-v")),
        Some("bridge") => {
            let name = p.args.get(1).ok_or("apex tool bridge NAME")?;
            apex_tool_bridge::run(&ctx.socket, &ctx.session, name)
        }
        Some("win") => {
            let dir = std::env::current_dir().map_err(|e| e.to_string())?;
            apex_tool_win::run(&ctx.socket, &ctx.session, &dir, &p.args[1..])
        }
        Some("preview") => match (p.args.get(1).map(String::as_str), p.args.get(2)) {
            (Some("-alone"), Some(file)) => match apex_tool_preview::run_alone(&ctx.socket, &ctx.session, file) {
                Err(e) if e == "shown" => Ok(()),
                r => r,
            },
            (Some(file), _) => match apex_tool_preview::run(&ctx.socket, &ctx.session, file) {
                Err(e) if e == "shown" => Ok(()), // another preview of it is up: shown
                r => r,
            },
            // the resident tool: the verb, and a preview for each use
            (None, _) => apex_tool_preview::run_resident(&ctx.socket, &ctx.session),
        },
        Some("web") => apex_tool_web::run(&ctx.socket, &ctx.session),
        Some("outline") => apex_tool_outline::run(&ctx.socket, &ctx.session),
        Some("agent") => apex_tool_agent::cmd::run(&ctx.socket, &ctx.session, &p.args[1..]),
        _ => Err("usage".into()),
    }
}

/// `apex preview FILE`: the tool, run on the host as a command of the
/// session (so the terminal is free and the session's tag shows it).
fn preview_cmd(ctx: &Ctx, p: &Parsed) -> R {
    let [file] = p.args.as_slice() else { return Err("usage".into()) };
    let file = std::path::absolute(file).map_err(|e| format!("{file}: {e}"))?.display().to_string();
    let mut c = tool(ctx)?;
    let text = format!("apex tool preview {}", apex_server::shell_quote(&file));
    c.propose(Proposal::Exec { ctx: ExecCtx::Top, text }, TIMEOUT)?;
    Ok(())
}

/// `apex output`: stdin, as a run in a directory's output window.
fn output_cmd(ctx: &Ctx, p: &Parsed) -> R {
    let dir = match p.get("C") {
        Some(d) => std::path::absolute(d).map_err(|e| format!("{d}: {e}"))?,
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    let label = p.args.join(" ");
    let label = if label.trim().is_empty() { "output" } else { label.trim() };
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    let mut t = apex_tool::Tool::attach_to(&ctx.socket, &ctx.session, "output").map_err(|e| e.to_string())?;
    t.output(Some(&dir.display().to_string()), label, &text).map_err(|e| e.to_string())?;
    Ok(())
}

/// `apex diff`: a unified diff, from FILE or stdin, as a page.
fn diff_cmd(ctx: &Ctx, p: &Parsed) -> R {
    let text = match p.args.as_slice() {
        [] => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| e.to_string())?;
            t
        }
        [f] if f == "-" => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| e.to_string())?;
            t
        }
        [f] => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?,
        _ => return Err("usage".into()),
    };
    let root = match (p.get("R"), p.get("C")) {
        (Some(_), Some(_)) => return Err("-R and -C are two ways of saying one thing: give one".into()),
        (Some(_), None) => {
            let here = std::env::current_dir().map_err(|e| e.to_string())?;
            vcs_root(&here).ok_or_else(|| format!("{}: not in a repository (no .git, .jj, .hg or .sl above it)", here.display()))?.display().to_string()
        }
        (None, dir) => dir.unwrap_or("").to_string(),
    };
    let mut t = apex_tool::Tool::attach_to(&ctx.socket, &ctx.session, "diff").map_err(|e| e.to_string())?;
    t.diff(&text, &root).map_err(|e| e.to_string())?;
    Ok(())
}

/// The root of the repository `dir` is in: the nearest directory, `dir`
/// or one above it, that has a version control system's own directory
/// in it (a worktree's `.git` is a file, and counts).
fn vcs_root(dir: &std::path::Path) -> Option<&std::path::Path> {
    dir.ancestors().find(|d| [".git", ".jj", ".hg", ".sl"].iter().any(|m| d.join(m).exists()))
}

/// `apex md`: Markdown on stdin to an HTML page on stdout.
fn md(_: &Ctx, _: &Parsed) -> R {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    let html = apex_tool_preview::markdown::markdown_page(&text);
    std::io::stdout().write_all(html.as_bytes()).map_err(|e| e.to_string())
}

fn rename_session(ctx: &Ctx, p: &Parsed) -> R {
    let (from, to) = match p.args.as_slice() {
        [a, b] => (a.clone(), b.clone()),
        [b] => (ctx.session.clone(), b.clone()),
        _ => return Err("usage".into()),
    };
    apex_server::providers::valid_label(&to)?;
    apex_server::remote::rename_session(&ctx.socket, &from, &to).map_err(|e| e.to_string())
}

fn end_session(ctx: &Ctx, p: &Parsed) -> R {
    let name = match p.args.as_slice() {
        [] => ctx.session.clone(),
        [n] => n.clone(),
        _ => return Err("usage".into()),
    };
    apex_server::remote::end_session(&ctx.socket, &name, p.get("f").is_some()).map_err(|e| e.to_string())
}

fn new_session(ctx: &Ctx, p: &Parsed) -> R {
    let (name, dir) = match p.args.as_slice() {
        [name] => (name, None),
        [name, dir] => (name, Some(dir)),
        _ => return Err("usage".into()),
    };
    apex_server::providers::valid_label(name)?;
    // the daemon is on this host: the directory as this process sees it
    let dir = match dir {
        Some(d) => {
            let path = absolute(d)?;
            if !Path::new(&path).is_dir() {
                return Err(format!("{d}: not a directory"));
            }
            Some(path)
        }
        None => None,
    };
    // what it says of itself: each -set, and the -key it is found by
    let pair = |arg: &str| match key_value(arg)? {
        (k, Some(v)) => Ok((k, v)),
        (k, None) => Err(format!("{k}=: nothing said")),
    };
    let set = p.get("set").unwrap_or("").lines().map(pair).collect::<Result<Vec<_>, String>>()?;
    let key = p.get("key").map(pair).transpose()?;
    ensure_server(&ctx.socket, &ctx.session)?;
    let id = apex_server::remote::session_for(&ctx.socket, name, dir.as_deref(), &set, key.as_ref()).map_err(|e| e.to_string())?;
    println!("{id}");
    Ok(())
}

// ---- attach -----------------------------------------------------------------------

fn attach(ctx: &Ctx, p: &Parsed) -> R {
    let mut args = p.args.clone();
    let target = if args.first().is_some_and(|a| !Path::new(a).exists()) { args.remove(0) } else { ctx.session.clone() };
    // a URL names the destination and the session in one
    let target = match apex_server::providers::SessionUrl::parse(&target) {
        Some(u) if u.is_local() => u.session,
        Some(u) => format!("{}/{}", u.dest().unwrap_or_default(), u.session),
        None => target,
    };
    if p.is("stdio") {
        // the agent forwarded with this connection: the host's shells'
        // while it is the newest (`apex_server::agent`)
        let agent = std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty());
        if let Some(a) = &agent {
            apex_server::agent::note(a, "forwarded to an apex connection", Some(std::process::id()));
            apex_server::agent::update();
        }
        // the bridge on a host: the daemon there may need starting, with
        // an environment that is this connection's, which will end
        // SAFETY: no other thread yet
        unsafe { std::env::set_var(apex_server::agent::BRIDGED, "1") };
        ensure_server(&ctx.socket, &ctx.session)?;
        let r = bridge(&ctx.socket);
        if agent.is_some() {
            apex_server::agent::forget(std::process::id());
            apex_server::agent::update();
        }
        return r;
    }
    // beside this apex itself, not the link to it it was run as
    // (/usr/local/bin/apex, which Install apex Command makes)
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let ui = exe.canonicalize().unwrap_or(exe).with_file_name("apex-ui");
    let status = match apex_server::providers::split_spec(&target) {
        Some((host, sess)) => {
            // remote: the UI talks to `ssh host apex attach -stdio`,
            // after our apex is put on the host
            Command::new(&ui).arg("--remote").arg(host).arg("--session").arg(sess).args(&args).status()
        }
        None => {
            ensure_server(&ctx.socket, &target)?;
            Command::new(&ui).arg("--attach").arg(&ctx.socket).arg("--session").arg(&target).args(&args).status()
        }
    }
    .map_err(|e| format!("{}: {e}", ui.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("apex-ui exited with {status}"))
    }
}

/// Copy bytes between the socket and stdin/stdout, both ways, until one
/// side closes. Frames pass through untouched: this is the whole remote
/// story on the server side.
fn bridge(socket: &Path) -> R {
    let s = UnixStream::connect(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    let mut from_sock = s.try_clone().map_err(|e| e.to_string())?;
    let mut to_sock = s;
    let up = std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let _ = std::io::copy(&mut stdin, &mut to_sock);
        let _ = to_sock.shutdown(std::net::Shutdown::Write);
    });
    {
        let mut stdout = std::io::stdout().lock();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match from_sock.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stdout.write_all(&buf[..n]).and_then(|_| stdout.flush()).is_err() {
                        break;
                    }
                }
            }
        }
    }
    // stdin may still be open (the ssh session); we are done regardless
    drop(up);
    Ok(())
}

// ---- windows and text ---------------------------------------------------------------

/// The window WIN names (apex help windows): as a reference names one
/// -- `%12`, a face of a window, `%12%conversation`, `notes.md%preview`
/// -- or in one of the ways there were before: an id, `session.N`, a
/// path, a label, a kind with one window, a unique substring.
fn find_window(c: &Remote, spec: &str) -> Result<WindowId, String> {
    find_body(c, spec).map(|at| at.window)
}

/// WIN as the body it names: a window's own, or a face of it
/// (`%12%conversation`, `notes.md%preview`). A window is found by any
/// of its bodies -- its own path and label, or those of a face on it (a
/// conversation's label) -- and where a window's own body matches as a
/// face of it does, it is the window's own that is meant.
fn find_body(c: &Remote, spec: &str) -> Result<FaceRef, String> {
    let n = &c.node;
    if let Ok(id) = spec.parse::<u64>() {
        let w = WindowId(id);
        return n.state.window(w).map(|_| w.into()).map_err(|e| e.to_string());
    }
    if let Some(found) = named_window(c, spec) {
        return found;
    }
    // `session.N`, `session.%N`: a window named anywhere; here, it must
    // be this session's
    if let Some((session, id)) = spec.rsplit_once('.') {
        if let Ok(id) = id.strip_prefix('%').unwrap_or(id).parse::<u64>() {
            let sid = &n.state.meta.id;
            if session == sid || (session.len() >= 4 && sid.starts_with(session)) || session == n.state.meta.label {
                let w = WindowId(id);
                return n.state.window(w).map(|_| w.into()).map_err(|e| e.to_string());
            }
            return Err(format!("{spec}: window {id} of another session; use -session={session}"));
        }
    }
    // a path exactly first (notes.md, not its preview), then a label
    // exactly, then a unique substring of either. One body a window:
    // the lowest of its that matches, its own before a face
    let ws: Vec<FaceRef> = n.state.windows.values().flat_map(|w| w.bodies().map(|(at, _)| at)).collect();
    let once = |hits: Vec<FaceRef>| -> Vec<FaceRef> {
        let mut out: Vec<FaceRef> = Vec::new();
        for at in hits {
            if !out.iter().any(|x| x.window == at.window) {
                out.push(at);
            }
        }
        out
    };
    let exact = once(ws.iter().copied().filter(|w| n.path_of(*w) == spec).collect());
    if exact.len() > 1 {
        let files: Vec<FaceRef> = exact.iter().copied().filter(|w| n.kind_of(*w) == WinKind::File && !n.scratch_of(*w)).collect();
        if files.len() == 1 {
            return Ok(files[0]);
        }
        // the file's own window, not a face on another that shows the
        // same text (the file `apex editor` shows over a terminal)
        let own: Vec<FaceRef> = files.iter().copied().filter(|w| w.face.is_none()).collect();
        if own.len() == 1 {
            return Ok(own[0]);
        }
    }
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    let labelled = once(ws.iter().copied().filter(|w| n.label_of(*w).as_deref() == Some(spec)).collect());
    if labelled.len() == 1 {
        return Ok(labelled[0]);
    }
    // a kind with one window of it: `errors`, the session's one errors
    // window, when there is one
    if let Some(k) = WinKind::parse(&spec.to_lowercase()) {
        let kinds = once(ws.iter().copied().filter(|w| n.kind_of(*w) == k).collect());
        if kinds.len() == 1 {
            return Ok(kinds[0]);
        }
    }
    let hits = once(ws.iter().copied().filter(|w| n.path_of(*w).contains(spec) || n.label_of(*w).is_some_and(|l| l.contains(spec))).collect());
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(format!("no window matches {spec:?}")),
        n => Err(format!("{n} windows match {spec:?}")),
    }
}

/// WIN as a reference's name, when it is one that only a reference
/// can be: `%N`, and anything with a face. A window called by the whole
/// of it, `%word`s and all, is found the old way (None), as a path with
/// no face is. The window a face is of is found in any of the ways a
/// window is (`find_window`), so `notes.md%preview` needs no more of
/// the path than `notes.md` does.
fn named_window(c: &Remote, spec: &str) -> Option<Result<FaceRef, String>> {
    use apex_core::names::{parse, Base, Named, Reference};
    let r = parse(spec).ok().filter(|r| r.address.is_none() && r.is_window())?;
    if let Some(s) = r.session {
        let id = &c.node.state.meta.id;
        if !id.starts_with(s) {
            return Some(Err(format!("{spec}: a window of another session; use -session={s}")));
        }
    }
    let base = match &r.base {
        Base::Window(w) => *w,
        Base::Path(p) => {
            let whole = r.literal().unwrap_or_default();
            if c.node.at_path(&whole).is_some() || absolute(&whole).is_ok_and(|a| c.node.at_path(&a).is_some()) {
                return None;
            }
            match find_window(c, p) {
                Ok(w) => w,
                Err(e) => return Some(Err(e)),
            }
        }
    };
    let of = Reference { session: None, base: Base::Window(base), faces: r.faces.clone(), address: None };
    Some(match c.node.resolve_name(&of) {
        Ok(Named::Window(w)) => Ok(w),
        Ok(Named::File(p)) => Err(format!("no window {p}")),
        Err(why) => Err(why),
    })
}

/// A whole reference as one argument, `NAME[:ADDRESS]`: the body, and
/// the address if it has one. A window called by all of it is that
/// window (a label with a colon in it); else what follows the colon an
/// address can follow is the address, if it reads as one.
fn find_reference(c: &Remote, spec: &str) -> Result<(FaceRef, Option<String>), String> {
    let whole = match find_body(c, spec) {
        Ok(w) => return Ok((w, None)),
        Err(e) => e,
    };
    // (under the scheme the session's part has colons of its own)
    let (name, addr) = match spec.strip_prefix(apex_core::names::SCHEME) {
        Some(rest) => {
            let (n, a) = apex_core::names::split(rest);
            (&spec[..apex_core::names::SCHEME.len() + n.len()], a)
        }
        None => apex_core::names::split(spec),
    };
    match addr {
        Some(a) if apex_core::names::is_address(a) => Ok((find_body(c, name)?, Some(a.to_string()))),
        _ => Err(whole),
    }
}

/// A path as the user wrote it, made absolute against the current
/// directory; a trailing slash (a directory) is kept.
fn absolute(p: &str) -> Result<String, String> {
    if p.starts_with('/') {
        return Ok(p.to_string());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut s = cwd.join(p).display().to_string();
    if p.ends_with('/') && !s.ends_with('/') {
        s.push('/');
    }
    Ok(s)
}

fn body_text(c: &Remote, w: FaceRef) -> Result<String, String> {
    let b = c.node.view_buffer(w.view()).map_err(|e| e.to_string())?;
    Ok(c.node.state.buffer(b).map_err(|e| e.to_string())?.text.to_string())
}

/// `apex new [PATH]`: a new window, always; stdin's content in it when
/// stdin is not a terminal; PATH as its file.
/// `KEY=VALUE` as `-set` and `apex win set` take it: a key (`meta::
/// valid_key`), and what is said under it -- nothing, for `KEY=`, which
/// takes back what was.
fn key_value(arg: &str) -> Result<(String, Option<String>), String> {
    let (k, v) = arg.split_once('=').ok_or(format!("{arg}: KEY=VALUE"))?;
    if !apex_core::meta::valid_key(k) {
        return Err(format!("{k:?}: not a key (a word of letters, digits, . - and _)"));
    }
    Ok((k.to_string(), Some(v.to_string()).filter(|v| !v.is_empty())))
}

/// What `apex new`'s flags say of the window it made: `-type`, and each
/// `-set`.
fn said(c: &mut Remote, w: FaceRef, p: &Parsed) -> R {
    let mut sets: Vec<(String, Option<String>)> = p.get("type").map(|t| (apex_core::meta::TYPE.to_string(), Some(t.to_string()))).into_iter().collect();
    for arg in p.get("set").unwrap_or("").lines() {
        sets.push(key_value(arg)?);
    }
    for (key, value) in sets {
        c.propose(Proposal::Set { window: w, key, value }, TIMEOUT)?;
    }
    Ok(())
}

fn new(ctx: &Ctx, p: &Parsed) -> R {
    let label = match p.args.as_slice() {
        [] => None,
        [l] => Some(l.clone()),
        _ => return Err("usage".into()),
    };
    let mut c = tool(ctx)?;
    if p.is("diagnostic") {
        let path = match &label {
            Some(l) => absolute(l)?,
            None => format!("{}/", std::env::current_dir().map_err(|e| e.to_string())?.display().to_string().trim_end_matches('/')),
        };
        let col = c.node.state.layout.cols.last().map(|c| c.id).ok_or("no column")?;
        let w = c.propose(Proposal::NewWindow { col, name: path, label: p.get("label").map(String::from), scratch: true, diagnostic: true }, TIMEOUT)?.ok_or("no window made")?;
        wait(&mut c, |r| r.node.state.window(w).is_ok())?;
        if !std::io::stdin().is_terminal() {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
            let b = c.node.state.window(w).map_err(|e| e.to_string())?.body_buffer().ok_or("not a text window")?;
            if !text.is_empty() {
                let version = c.node.state.buffer(b).map_err(|e| e.to_string())?.version;
                c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: 0, text }, TIMEOUT)?;
            }
        }
        said(&mut c, w.into(), p)?;
        println!("%{}", w.0);
        return Ok(());
    }
    if p.is("scratch") {
        let path = label.ok_or("new: -scratch wants a PATH")?;
        let path = if path.starts_with('/') { path } else { absolute(&path)? };
        let text = if std::io::stdin().is_terminal() {
            String::new()
        } else {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
            text
        };
        // always a new window: its name is the %ID printed, which is
        // what writes to it again (apex text write). A path names many
        // things -- a directory its errors window, its listing, every
        // tool's window about it -- so none is taken for this one
        let col = c.node.state.layout.cols.last().map(|c| c.id).ok_or("no column")?;
        let w = c.propose(Proposal::NewWindow { col, name: path.clone(), label: p.get("label").map(String::from), scratch: true, diagnostic: false }, TIMEOUT)?.ok_or("no window made")?;
        wait(&mut c, |r| r.node.state.window(w).is_ok())?;
        let b = c.node.state.window(w).map_err(|e| e.to_string())?.body_buffer().ok_or("not a text window")?;
        let buf = c.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (version, len) = (buf.version, buf.text.len());
        c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: len, text }, TIMEOUT)?;
        c.propose(Proposal::Show { view: apex_core::ViewId::Body(w), at: 0 }, TIMEOUT)?;
        // (what is said of it first: its type is what View goes by,
        // where its name has no suffix to say it)
        said(&mut c, w.into(), p)?;
        // -view: its View, where a rule makes one of it (Preview's: a
        // document for Markdown, a page for HTML)
        if p.is("view") {
            c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "View".into() }, TIMEOUT)?;
        }
        println!("%{}", w.0);
        return Ok(());
    }
    if p.is("view") {
        return Err("new: -view goes with -scratch".into());
    }
    if p.get("label").is_some() {
        return Err("new: -label goes with -diagnostic or -scratch".into());
    }
    let before: Vec<WindowId> = c.node.state.windows.keys().copied().collect();
    c.propose(Proposal::Exec { ctx: ExecCtx::Top, text: "New".into() }, TIMEOUT)?;
    wait(&mut c, |r| r.node.state.windows.keys().any(|w| !before.contains(w)))?;
    let w = c.node.state.windows.keys().copied().find(|w| !before.contains(w)).ok_or("no window appeared")?;
    let b = c.node.state.window(w).map_err(|e| e.to_string())?.body_buffer().ok_or("not a text window")?;
    if !std::io::stdin().is_terminal() {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
        if !text.is_empty() {
            let version = c.node.state.buffer(b).map_err(|e| e.to_string())?.version;
            c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: 0, text }, TIMEOUT)?;
        }
    }
    if let Some(l) = label {
        let path = absolute(&l)?;
        c.propose(Proposal::SetPath { window: w.into(), path }, TIMEOUT)?;
    }
    said(&mut c, w.into(), p)?;
        println!("%{}", w.0);
    Ok(())
}

/// `apex open FILE...`: open files in the first column.
fn open(ctx: &Ctx, p: &Parsed) -> R {
    if p.args.is_empty() {
        return Err("usage".into());
    }
    let mut c = tool(ctx)?;
    let col = c.node.state.layout.cols.first().ok_or("no column")?.id;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let before = c.node.state.windows.len();
    for f in &p.args {
        let path = cwd.join(f);
        c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: path.to_string_lossy().to_string() });
    }
    // opening an already-open file adds no window; wait for what is new
    let want = p.args.len();
    let _ = wait(&mut c, |r| r.node.state.windows.len() >= before + want);
    for f in &p.args {
        let path = cwd.join(f).to_string_lossy().to_string();
        if let Ok(w) = find_body(&c, &path) {
            println!("%{}\t{}", w.window.0, c.node.path_of(w));
        }
    }
    Ok(())
}

fn win(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    match p.args.first().map(|s| s.as_str()) {
        Some("list") | None => {
            let f = parse(&[switch("json", "one JSON object a line"), switch("names", "each window's name after its other fields"), flag("where", "only the windows that say KEY=VALUE of themselves")], &p.args[p.args.len().min(1)..]).map_err(|e| if e == "help" { "usage".to_string() } else { e })?;
            let (json, names) = (f.is("json"), f.is("names"));
            let l = &c.node.state.layout;
            // the stashed ones too: where they stood in their columns, and
            // those whose column is gone at the end
            let order = (0..l.cols.len()).flat_map(|ci| apex_core::tiling::stash_order(l, ci)).map(|(w, _)| w);
            let orphans = l.stash.iter().filter(|s| l.column(s.col).is_none()).map(|s| s.slot.window);
            // a window once, as its own body is (a terminal is a
            // terminal whatever it shows), with how its work stands;
            // its faces after it, as they were put on, the last the one
            // showing
            let all: Vec<WindowId> = order.chain(orphans).collect();
            // -where KEY=VALUE: those that say so of their own body, whatever
            // is shown over it (KEY= : those that say nothing under it)
            let asked = f.get("where").map(key_value).transpose()?;
            for w in all {
                if let Some((k, v)) = &asked {
                    if !c.node.state.window(w).is_ok_and(|x| x.pane.get(k) == v.as_deref()) {
                        continue;
                    }
                }
                let n = &c.node;
                // (unsaved in any of its bodies: a file `apex editor` shows over it)
                let dirty = n.state.window(w).is_ok_and(|x| x.bodies().any(|(at, p)| at.face.is_some() && !n.scratch_of(at) && !n.live_of(at) && p.body_buffer().and_then(|b| n.state.buffer(b).ok()).is_some_and(|b| b.dirty())));
                let own = n.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|b| n.state.buffer(b).ok()).is_some_and(|b| b.dirty());
                let (kind, path, label, scratch, live) = (n.kind_of(w), n.path_of(w), n.label_of(w), n.scratch_of(w), n.live_of(w));
                let status = n.window_status(w);
                let dirty = dirty || (own && !scratch && !live);
                let name = n.name_of(w);
                let shown = n.shown(w);
                let faces: Vec<FaceRef> = n.state.window(w).map(|x| x.faces.iter().map(|f| FaceRef::of(w, f.id)).collect()).unwrap_or_default();
                if json {
                    let faces: Vec<serde_json::Value> = faces.iter().map(|f| serde_json::json!({"face": n.face_name(*f), "name": n.name_of(*f), "kind": n.kind_of(*f).name(), "path": n.path_of(*f), "label": n.label_of(*f), "showing": *f == shown})).collect();
                    let meta = n.state.window(w).map(|x| x.pane.meta.clone()).unwrap_or_default();
                    let v = serde_json::json!({"id": w.0, "kind": kind.name(), "path": path, "label": label, "meta": meta, "status": status.as_ref().map(|s| serde_json::json!({"state": s.state.name(), "kind": s.kind.map(|k| k.name()), "progress": s.progress, "msg": s.msg})), "scratch": scratch, "live": live, "dirty": dirty, "name": name, "faces": faces});
                    println!("{v}");
                } else {
                    let marks: String = [(dirty, '*'), (live, '>'), (scratch, '+')].iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect();
                    // (the names only where they are asked for: a script
                    // may take a line's last field for its status)
                    let name = if names { std::iter::once(name).chain(faces.iter().map(|f| n.name_of(*f))).map(|x| format!("\t{x}")).collect() } else { String::new() };
                    println!("%{}\t{}\t{}\t{}\t{}\t{}{name}", w.0, kind.name(), if marks.is_empty() { "-" } else { &marks }, path, label.unwrap_or_default(), status.map(|s| format!("{} {}", s.state.name(), s.msg.unwrap_or_default()).trim_end().to_string()).unwrap_or_default());
                }
            }
            Ok(())
        }
        Some("rename") => {
            let [_, spec, path] = p.args.as_slice() else { return Err("usage".into()) };
            let w = find_body(&c, spec)?;
            c.propose(Proposal::SetPath { window: w, path: absolute(path)? }, TIMEOUT)?;
            Ok(())
        }
        Some("label") => {
            let (spec, label) = match p.args.as_slice() {
                [_, spec] => (spec, None),
                [_, spec, rest @ ..] => (spec, Some(rest.join(" ")).filter(|l| !l.trim().is_empty())),
                _ => return Err("usage".into()),
            };
            let w = find_body(&c, spec)?;
            c.propose(Proposal::label(w, label), TIMEOUT)?;
            Ok(())
        }
        Some("set") => {
            let [_, spec, rest @ ..] = p.args.as_slice() else { return Err("usage".into()) };
            if rest.is_empty() {
                return Err("usage".into());
            }
            let w = find_body(&c, spec)?;
            for arg in rest {
                let (key, value) = key_value(arg)?;
                c.propose(Proposal::Set { window: w, key, value }, TIMEOUT)?;
            }
            Ok(())
        }
        Some("get") => {
            let (spec, key) = match p.args.as_slice() {
                [_, spec] => (spec, None),
                [_, spec, key] => (spec, Some(key)),
                _ => return Err("usage".into()),
            };
            let w = find_body(&c, spec)?;
            let pane = c.node.pane(w).ok_or(format!("no window {spec}"))?;
            match key {
                // one key: its value, and failure where nothing is said
                Some(k) => match pane.get(k) {
                    Some(v) => println!("{v}"),
                    None => return Err(format!("{}: nothing said under {k}", c.node.name_of(w))),
                },
                None => {
                    for (k, v) in &pane.meta {
                        println!("{k}={v}");
                    }
                }
            }
            Ok(())
        }
        Some("status") => {
            let [_, spec, rest @ ..] = p.args.as_slice() else { return Err("usage".into()) };
            let w = find_body(&c, spec)?;
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            // the session's own word, not this command's: it stands when
            // the command is gone, until it is cleared
            let status = status_args(rest)?.map(|r| apex_core::WindowStatus { state: r.state, kind: r.kind, progress: r.progress, msg: r.msg, by: apex_core::SERVER, since });
            c.propose(Proposal::SetStatus { window: w, status }, TIMEOUT)?;
            Ok(())
        }
        Some("tag") => {
            let (spec, text) = match p.args.as_slice() {
                [_, spec] => (spec, None),
                [_, spec, rest @ ..] => (spec, Some(rest.join(" "))),
                _ => return Err("usage".into()),
            };
            // the tag's words while that body shows
            let w = find_body(&c, spec)?;
            let b = c.node.state.pane(w).map_err(|e| e.to_string())?.tag;
            let buf = c.node.state.buffer(b).map_err(|e| e.to_string())?;
            match text {
                None => println!("{}", buf.text.to_string().trim_end()),
                Some(text) => {
                    let (len, version) = (buf.text.len(), buf.version);
                    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: len, text: format!("{} ", text.trim()) }, TIMEOUT)?;
                }
            }
            Ok(())
        }
        Some("del") => {
            // a window, all of it; a face of one (`%12%preview`), the
            // face alone
            // (the face by name is what is asked for: the word Del, run
            // anywhere in a window, closes the window)
            let w = find_body(&c, p.args.get(1).ok_or("usage")?)?;
            match w.face {
                Some(_) => c.propose(Proposal::Unface { face: w }, TIMEOUT)?,
                None => c.propose(Proposal::Exec { ctx: w.ctx(), text: "Del".into() }, TIMEOUT)?,
            };
            Ok(())
        }
        _ => Err("usage".into()),
    }
}

fn text(ctx: &Ctx, p: &Parsed) -> R {
    // the flags follow `read`, as the usage says
    let (Some(read), rest) = (p.args.first(), &p.args[p.args.len().min(1)..]) else { return Err("usage".into()) };
    if read == "write" || read == "append" {
        return text_write(ctx, rest, read == "append");
    }
    if read != "read" {
        return Err("usage".into());
    }
    let f = parse(&[flag("addr", "")], rest).map_err(|e| if e == "help" { "usage".to_string() } else { e })?;
    let mut c = tool(ctx)?;
    match f.args.as_slice() {
        [spec] => {
            // a window, or a whole reference: its address is -addr's
            let (w, addr) = find_reference(&c, spec)?;
            let addr = match (f.get("addr"), addr) {
                (Some(_), Some(_)) => return Err(format!("{spec}: an address, and -addr too")),
                (Some(a), None) => Some(a.to_string()),
                (None, a) => a,
            };
            // a terminal's text is its host's, scrollback and all, and
            // is read there, as a buffer's is here
            if is_term(&c, w) {
                let program = format!("{} p", addr.as_deref().unwrap_or(","));
                print!("{}", c.term_edit(w.window, &program, TIMEOUT)?);
                let _ = std::io::stdout().flush();
                return Ok(());
            }
            // a page's text is not in the session: a section of it is
            // gone to, and not read
            if let (Some(a), Some(true)) = (&addr, c.node.pane(w).map(|x| x.is_page())) {
                return Err(format!("{}:{a}: a page's text is not read; a section of it is gone to (apex show {}:@ID)", c.node.name_of(w), c.node.name_of(w)));
            }
            let text = body_text(&c, w)?;
            let out = match addr {
                None => text,
                Some(a) => {
                    let t = Text::new(&text);
                    let (q0, q1) = c.node.selection(w.view()).unwrap_or((0, 0));
                    let name = c.node.path_of(w);
                    // (the command set off from the address: a section's
                    // id runs as far as its runes do)
                    let outcome = apex_edit::Edit::new().run_over(&t, &c.node.sections(w), (q0, q1), Some(&name), &format!("{a} p"), &mut apex_edit::NoHost).map_err(|e| e.to_string())?;
                    outcome.output_string()
                }
            };
            print!("{out}");
            let _ = std::io::stdout().flush();
            Ok(())
        }
        _ => Err("usage".into()),
    }
}

/// `apex text write` and `append`: stdin in a window's body, in place
/// of all of it, of what an address selects, or after its end. Only
/// what differs is changed (`Node::replace_text`), so whoever is
/// reading the window stays where they are.
fn text_write(ctx: &Ctx, rest: &[String], append: bool) -> R {
    let f = parse(&[flag("addr", "")], rest).map_err(|e| if e == "help" { "usage".to_string() } else { e })?;
    let [spec] = f.args.as_slice() else { return Err("usage".into()) };
    let mut c = tool(ctx)?;
    let (w, addr) = find_reference(&c, spec)?;
    let addr = match (f.get("addr"), addr) {
        (Some(_), Some(_)) => return Err(format!("{spec}: an address, and -addr too")),
        (Some(a), None) => Some(a.to_string()),
        (None, a) => a,
    };
    if append && addr.is_some() {
        return Err("text append: it is after the window's end, and takes no address".into());
    }
    let name = c.node.name_of(w);
    let b = c.node.pane(w).and_then(|x| x.body_buffer()).ok_or(format!("{name}: no text to write (a terminal is typed into: apex term send; a page is not written)"))?;
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    let buf = c.node.state.buffer(b).map_err(|e| e.to_string())?;
    let (version, len) = (buf.version, buf.text.len());
    let (q0, q1) = match addr {
        _ if append => (len, len),
        None => (0, len),
        Some(a) => {
            // where the address is, as Edit's `=#` says it: #q0,#q1
            let t = Text::new(&buf.text.to_string());
            let dot = c.node.selection(w.view()).unwrap_or((0, 0));
            let out = apex_edit::Edit::new().run_over(&t, &c.node.sections(w), dot, Some(&c.node.path_of(w)), &format!("{a} =#"), &mut apex_edit::NoHost).map_err(|e| e.to_string())?.output_string();
            let runes: Vec<usize> = out.trim().rsplit(':').next().unwrap_or("").split(',').filter_map(|n| n.trim().strip_prefix('#')?.parse().ok()).collect();
            match runes[..] {
                [q] => (q, q),
                [q0, q1] => (q0, q1),
                _ => return Err(format!("{name}:{a}: no such place")),
            }
        }
    };
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0, q1, text }, TIMEOUT)?;
    Ok(())
}

fn edit(ctx: &Ctx, p: &Parsed) -> R {
    let [spec, program] = p.args.as_slice() else { return Err("usage".into()) };
    let mut c = tool(ctx)?;
    let w = find_body(&c, spec)?;
    // a terminal's text is read where it is, and what is read printed here
    if is_term(&c, w) {
        print!("{}", c.term_edit(w.window, program, TIMEOUT)?);
        let _ = std::io::stdout().flush();
        return Ok(());
    }
    // a program that only reads -- addresses, and what prints -- is run
    // on the text as it is here and prints here, as it does on a
    // terminal; the dot it leaves is the window's, as Edit leaves it.
    // One that marks (`k`) writes the session's state, though no text,
    // and is the leader's to run as a program that edits is
    let reads = apex_edit::commands(program).is_ok_and(|cs| cs.iter().all(|c| apex_server::TERM_READS.contains(c) && *c != 'k') && cs.iter().any(|c| matches!(c, 'p' | '=')));
    if reads {
        let v = w.view();
        let b = c.node.view_buffer(v).map_err(|e| e.to_string())?;
        let buf = c.node.state.buffer(b).map_err(|e| e.to_string())?;
        let name = Some(buf.name.as_str()).filter(|n| !n.is_empty());
        let dot = c.node.selection(v).unwrap_or((0, 0));
        let out = apex_edit::Edit::new().run_over(&buf.text, &c.node.sections(w), dot, name, program, &mut apex_edit::NoHost).map_err(|e| e.to_string())?;
        print!("{}", out.output_string());
        let _ = std::io::stdout().flush();
        if out.dot != dot {
            c.propose(Proposal::Select { view: v, q0: out.dot.0, q1: out.dot.1 }, TIMEOUT)?;
        }
        return Ok(());
    }
    c.propose(Proposal::Edit { window: w, program: program.clone() }, TIMEOUT)?;
    Ok(())
}

fn is_term(c: &Remote, w: FaceRef) -> bool {
    matches!(c.node.pane(w).map(|x| x.body), Some(Body::Term(_)))
}

/// The range `addr` means in the text of terminal window `w`, as
/// character offsets: asked of its host, which has the text, with `=#`.
fn term_range(c: &mut Remote, w: WindowId, addr: &str) -> Result<(usize, usize), String> {
    if !apex_core::names::is_address(addr) {
        return Err(format!("{addr}: not an address"));
    }
    let said = c.term_edit(w, &format!("{addr} =#"), TIMEOUT)?;
    // `#q0` or `#q0,#q1`, after the name and its colon
    let offsets = said.trim().rsplit_once(':').map_or(said.trim(), |(_, a)| a);
    let mut qs = offsets.split(',').map(|q| q.trim_start_matches('#').parse::<usize>());
    match (qs.next(), qs.next()) {
        (Some(Ok(q0)), None) => Ok((q0, q0)),
        (Some(Ok(q0)), Some(Ok(q1))) => Ok((q0, q1)),
        _ => Err(format!("{addr}: {said}")),
    }
}

/// The range `addr` means in the body of window `w`, from its dot.
fn address_range(c: &Remote, w: FaceRef, addr: &str) -> Result<(usize, usize), String> {
    let v = w.view();
    let b = c.node.view_buffer(v).map_err(|e| e.to_string())?;
    let text = &c.node.state.buffer(b).map_err(|e| e.to_string())?.text;
    apex_core::names::range(text, &c.node.sections(w), c.node.selection(v).unwrap_or((0, 0)), addr)
}

fn sel(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    let spec = p.args.first().ok_or("usage")?;
    match (p.args.get(1), p.args.get(2)) {
        (Some(q0), Some(q1)) => {
            let v = find_body(&c, spec)?.view();
            let q0 = q0.parse().map_err(|_| "Q0 must be a number")?;
            let q1 = q1.parse().map_err(|_| "Q1 must be a number")?;
            c.propose(Proposal::Select { view: v, q0, q1 }, TIMEOUT)?;
            Ok(())
        }
        (None, None) => {
            // a whole reference selects what its address means
            let (w, addr) = find_reference(&c, spec)?;
            let v = w.view();
            // a terminal's selection is each client's, not the session's:
            // with none to read, the place one is at in a terminal is its
            // end; what an address means there is said, and nothing set
            if is_term(&c, w) {
                let (q0, q1) = term_range(&mut c, w.window, addr.as_deref().unwrap_or("$"))?;
                println!("{q0} {q1}");
                return Ok(());
            }
            match addr {
                Some(a) => {
                    let (q0, q1) = address_range(&c, w, &a)?;
                    c.propose(Proposal::Select { view: v, q0, q1 }, TIMEOUT)?;
                }
                None => {
                    let (q0, q1) = c.node.selection(v).map_err(|e| e.to_string())?;
                    println!("{q0} {q1}");
                }
            }
            Ok(())
        }
        _ => Err("usage".into()),
    }
}

fn show(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    let spec = p.args.first().ok_or("usage")?;
    // a whole reference shows where its address starts
    let (w, addr) = match p.args.get(1) {
        None => find_reference(&c, spec)?,
        Some(_) => (find_body(&c, spec)?, None),
    };
    if is_term(&c, w) {
        return Err("show: a terminal is scrolled by its client; apex plumb its reference to go there".into());
    }
    // a page is shown at a section of its outline, which its client
    // scrolls it to: it has no text here for another place
    if c.node.pane(w).is_some_and(|x| x.is_page()) {
        let a = addr.ok_or("show: a page is shown at a section of it: apex show %N:@ID")?;
        let i = c.node.page_entry(w, &a)?;
        c.propose(Proposal::PageScroll { window: w, scroll: Some(apex_core::Scroll::Outline(i)) }, TIMEOUT)?;
        return Ok(());
    }
    let v = w.view();
    let at = match p.args.get(1) {
        None => match addr {
            Some(a) => address_range(&c, w, &a)?.0,
            None => c.node.selection(v).map_err(|e| e.to_string())?.0,
        },
        Some(a) if a.starts_with(':') => {
            let n: usize = a[1..].parse().map_err(|_| "LINE must be a number")?;
            let b = c.node.view_buffer(v).map_err(|e| e.to_string())?;
            let text = &c.node.state.buffer(b).map_err(|e| e.to_string())?.text;
            text.line_range(n.saturating_sub(1)).ok_or_else(|| format!("no line {n}"))?.0
        }
        Some(q) => q.parse().map_err(|_| "Q must be a number")?,
    };
    c.propose(Proposal::Show { view: v, at }, TIMEOUT)?;
    Ok(())
}

fn exec(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    let (ectx, text) = match p.args.as_slice() {
        [cmd] => (ExecCtx::Top, cmd.clone()),
        // in the body named: a window's own, or a face of it
        [w, cmd] => (find_body(&c, w)?.ctx(), cmd.clone()),
        _ => return Err("usage".into()),
    };
    c.propose(Proposal::Exec { ctx: ectx, text }, TIMEOUT)?;
    Ok(())
}

fn events(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    let only = p.get("shard").map(String::from);
    let mut out = std::io::stdout().lock();
    loop {
        let m = match c.link.rx.recv() {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        if let ServerMsg::Entries { shard, entries } = &m {
            if only.as_ref().is_none_or(|o| shard.to_string().starts_with(o)) {
                for e in entries {
                    let line = serde_json::json!({ "shard": shard.to_string(), "seq": e.seq, "attachment": e.attachment.0, "epoch": e.epoch, "op": e.op });
                    if writeln!(out, "{line}").is_err() {
                        return Ok(());
                    }
                }
                let _ = out.flush();
            }
        }
        c.handle(m);
    }
}

fn term(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    // a terminal's id, or its window (by id or name)
    let find_term = |c: &Remote, spec: &str| -> Result<TermId, String> {
        if let Ok(n) = spec.parse::<u64>() {
            if c.node.state.terms.contains_key(&TermId(n)) {
                return Ok(TermId(n));
            }
        }
        let w = find_window(c, spec).map_err(|_| format!("no terminal {spec}"))?;
        match c.node.state.window(w).map(|x| x.body) {
            Ok(Body::Term(t)) => Ok(t),
            _ => Err(format!("{spec}: not a terminal")),
        }
    };
    match p.args.first().map(|s| s.as_str()) {
        Some("new") => {
            // `term new CMD...`: the terminal runs CMD instead of a shell
            let before: Vec<TermId> = c.node.state.terms.keys().copied().collect();
            let text = std::iter::once("Newterm").chain(p.args[1..].iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
            c.propose(Proposal::Exec { ctx: ExecCtx::Top, text }, TIMEOUT)?;
            wait(&mut c, |r| r.node.state.terms.keys().any(|t| !before.contains(t)))?;
            let t = *c.node.state.terms.keys().find(|t| !before.contains(t)).unwrap();
            // its window's name, as every command that makes a window
            // prints it (a terminal's own id is taken too, as before)
            match c.node.state.windows.values().find(|w| w.body == Body::Term(t)) {
                Some(w) => println!("%{}", w.id.0),
                None => println!("{}", t.0),
            }
            Ok(())
        }
        Some("send") => {
            let t = find_term(&c, p.args.get(1).ok_or("usage")?)?;
            // the text is pasted; a final newline is the Enter key, since
            // shells take a pasted newline literally (bracketed paste)
            let mut text = p.args[2..].join(" ");
            let enter = text.ends_with('\r') || text.ends_with('\n');
            if enter {
                text.pop();
            }
            let pasted = !text.is_empty();
            if pasted {
                c.send(&ClientMsg::TermPaste { term: t, text });
            }
            if enter {
                // apart from the paste, or the program may take it for
                // part of it (`ENTER_AFTER`)
                if pasted {
                    std::thread::sleep(apex_server::term::ENTER_AFTER);
                }
                c.send(&ClientMsg::TermKey { term: t, key: apex_server::TermKey { key: "enter".into(), text: Some("\r".into()), shift: false, control: false, alt: false } });
            }
            // give the daemon a moment to take it before we hang up
            let _ = c.step(Duration::from_millis(50));
            Ok(())
        }
        Some("read") => {
            let t = find_term(&c, p.args.get(1).ok_or("usage")?)?;
            let term = &c.node.state.terms[&t];
            for row in &term.grid {
                let line: String = row.iter().map(|c| c.ch).collect();
                println!("{}", line.trim_end());
            }
            Ok(())
        }
        Some("clear") => {
            let t = find_term(&c, p.args.get(1).ok_or("usage")?)?;
            c.send(&ClientMsg::TermClear { term: t });
            let _ = c.step(Duration::from_millis(50));
            Ok(())
        }
        _ => Err("usage".into()),
    }
}

fn plumb(ctx: &Ctx, p: &Parsed) -> R {
    if p.args.first().is_some_and(|a| a == "rule") {
        return rule(ctx, &p.args[1..]);
    }
    let text = p.args.join(" ");
    if text.is_empty() {
        return Err("usage".into());
    }
    let (dry, edit_only) = (p.is("dry-run"), p.is("edit"));
    let dir = std::env::current_dir().ok().map(|d| d.display().to_string());
    let mut c = tool(ctx)?;
    let pctx = match p.get("win") {
        Some(spec) => find_body(&c, spec)?.ctx(),
        None => ExecCtx::Top,
    };
    if dry {
        for line in c.plumb_dry(pctx, &text, dir, edit_only, TIMEOUT)? {
            println!("{line}");
        }
        return Ok(());
    }
    c.link.plumbed = None;
    c.send(&ClientMsg::Plumb { ctx: pctx, text, dir, edit_only, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
    // the answer says whether a rule took it; none taking it is a
    // failure here (the session looked for the text instead), as
    // plan 9's plumb exits non-zero when the plumber refuses
    wait(&mut c, |r| r.link.plumbed.is_some())?;
    match c.link.plumbed.take() {
        Some((true, _)) | None => Ok(()),
        Some((false, why)) => Err(why),
    }
}

/// plan 9's `B`: each argument to the edit port, from this directory.
fn switch_cmd(ctx: &Ctx, p: &Parsed) -> R {
    let (session, win) = match p.args.as_slice() {
        [s] => (s.clone(), None),
        [s, w] => (s.clone(), Some(WindowId(w.parse().map_err(|_| format!("{w}: not a window id"))?))),
        _ => return Err("usage".into()),
    };
    // KEY=VALUE: the one session that says it, by its id (a window
    // knows the sessions by their ids and labels)
    let session = match session.split_once('=') {
        Some((k, v)) if apex_core::meta::valid_key(k) && !v.is_empty() => {
            let said = apex_server::remote::sessions_saying(&ctx.socket, &[(k.to_string(), v.to_string())]).map_err(|e| format!("{}: {e}", ctx.socket.display()))?;
            match said.as_slice() {
                [one] => one.id.clone(),
                [] => return Err(format!("no session says {session}")),
                many => return Err(format!("{} sessions say {session}", many.len())),
            }
        }
        _ => session,
    };
    let mut c = tool(ctx)?;
    c.propose(Proposal::Switch { session, window: win }, TIMEOUT)?;
    Ok(())
}

fn b(ctx: &Ctx, p: &Parsed) -> R {
    if p.args.is_empty() {
        return Err("usage".into());
    }
    let dir = std::env::current_dir().ok().map(|d| d.display().to_string());
    let mut c = tool(ctx)?;
    for a in &p.args {
        let before = c.node.state.windows.len();
        c.send(&ClientMsg::Plumb { ctx: ExecCtx::Top, text: a.clone(), dir: dir.clone(), edit_only: true, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
        let _ = wait(&mut c, |r| r.node.state.windows.len() > before);
    }
    Ok(())
}

/// `apex editor FILE`: editinacme. The absolute path, "editing FILE" on
/// stderr, the file plumbed to edit, then wait for the window named
/// after it to go. The log is read from before the plumb, as
/// editinacme opens acme's log first, so a quick Del is not missed.
fn editor(ctx: &Ctx, p: &Parsed) -> R {
    let [file] = p.args.as_slice() else { return Err("usage".into()) };
    let file = std::path::absolute(file).map_err(|e| format!("{file}: {e}"))?.display().to_string();
    let mut c = tool(ctx)?;
    eprintln!("editor: editing {file}");
    // run in a window ($winid: a terminal, win's, a command's from a tag):
    // the file a face on it, called `editor`, over whatever it shows, and
    // what it showed again when the face goes (or we do); else opened as
    // B would
    let term = std::env::var("winid").ok().and_then(|s| s.parse::<u64>().ok()).map(WindowId).filter(|w| c.node.state.window(*w).is_ok());
    let w: FaceRef = match term {
        Some(base) => {
            c.send(&ClientMsg::EditFace { window: base, name: file.clone() });
            // our face on it, on the file: this one, whatever other
            // windows the file has
            let me = c.attachment();
            let over = |r: &Remote| r.node.state.window(base).ok().and_then(|x| x.faces.iter().rev().find(|f| f.by == me).map(|f| FaceRef::of(base, f.id))).filter(|f| r.node.path_of(*f) == file);
            wait(&mut c, |r| over(r).is_some()).map_err(|_| format!("{file}: not opened"))?;
            over(&c).ok_or_else(|| format!("{file}: not opened"))?
        }
        None => {
            c.send(&ClientMsg::Plumb { ctx: ExecCtx::Top, text: file.clone(), dir: None, edit_only: true, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
            let window = |r: &Remote| r.node.body_at(&file, WinKind::File);
            wait(&mut c, |r| window(r).is_some()).map_err(|_| format!("{file}: not opened"))?;
            window(&c).ok_or_else(|| format!("{file}: not opened"))?
        }
    };
    // labelled for what it is while it is: closing it is the answer a
    // program waits on ($EDITOR for git), not only a window gone. Put
    // back as it was if we are interrupted first.
    apex_server::catch_interrupts();
    let was = c.node.label_of(w);
    let label = match apex_server::waiting_program() {
        Some(p) => format!("$EDITOR for {p}"),
        None => "$EDITOR".to_string(),
    };
    let _ = c.propose(Proposal::label(w, Some(label)), TIMEOUT);
    loop {
        if c.node.pane(w).is_none() {
            return Ok(());
        }
        if apex_server::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = c.propose(Proposal::label(w, was), TIMEOUT);
            return Err("interrupted".into());
        }
        match c.step(Duration::from_millis(100)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("connection closed".into()),
        }
    }
}

fn notify_cmd(ctx: &Ctx, p: &Parsed) -> R {
    if !p.args.is_empty() {
        return Err("usage".into());
    }
    let mut c = tool(ctx)?;
    let spec = match p.get("win") {
        Some(spec) => spec.to_string(),
        None => std::env::var("winid").ok().filter(|w| !w.is_empty() && w != "0").ok_or("notify: no window: -win=WIN, or run it in one")?,
    };
    let w = find_window(&c, &spec)?;
    c.send(&ClientMsg::Notify { window: w });
    let raised = |r: &Remote| r.node.window_notified(w);
    wait(&mut c, |r| raised(r)).map_err(|_| "notify: not raised".to_string())?;
    loop {
        if !raised(&c) {
            return Ok(());
        }
        match c.step(Duration::from_millis(100)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("connection closed".into()),
        }
    }
}

/// `apex plumb rule add|rm|ls`: the session's rule table.
fn rule(ctx: &Ctx, args: &[String]) -> R {
    let mut c = tool(ctx)?;
    match args.first().map(|s| s.as_str()) {
        Some("add") => {
            let f = match parse(RULE_FLAGS, &args[1..]) {
                Ok(f) => f,
                Err(e) if e == "help" => {
                    eprintln!("usage: apex plumb rule add FLAGS\nRun 'apex help rules' for the flags.");
                    std::process::exit(0);
                }
                Err(e) => return Err(format!("rule add: {e}")),
            };
            if !f.args.is_empty() {
                return Err(format!("rule add: unexpected argument {:?}", f.args[0]));
            }
            let (rule, priority, mine) = rule_of(&f)?;
            let id = c.rule_add(rule, priority, mine, TIMEOUT)?;
            println!("{id}");
            Ok(())
        }
        Some("rm") => {
            for a in &args[1..] {
                let n: u64 = a.trim_start_matches('r').parse().map_err(|_| format!("rule rm: {a}: not a rule id"))?;
                c.send(&ClientMsg::RuleRm { id: RuleId(n), session: true });
            }
            let _ = c.step(Duration::from_millis(50));
            Ok(())
        }
        Some("ls") | None => {
            let meta = &c.node.state.meta;
            for (id, r) in apex_core::plumb::ordered(&meta.rules) {
                let owner = if r.attachment == SERVER { "session".to_string() } else { meta.attachments.get(&r.attachment).map(|a| format!("{}({})", a.name, r.attachment)).unwrap_or_else(|| r.attachment.to_string()) };
                println!("{id}\t{owner}\tp{}\t{}", r.priority, r.rule.to_flags());
            }
            Ok(())
        }
        Some(_) => Err("usage".into()),
    }
}

/// The flags of `apex plumb rule add`, as a rule.
fn rule_of(f: &Parsed) -> Result<(PlumbRule, i32, bool), String> {
    let mut actions = Vec::new();
    if let Some(v) = f.get("edit") {
        actions.push(RuleAction::Edit(v.to_string()));
    }
    if let Some(v) = f.get("run") {
        actions.push(RuleAction::Run(v.to_string()));
    }
    if let Some(v) = f.get("tool") {
        actions.push(RuleAction::Tool(v.to_string()));
    }
    if let Some(v) = f.get("client") {
        actions.push(RuleAction::Client { verb: v.to_string(), args: f.get("args").unwrap_or("").to_string() });
    }
    let action = match actions.len() {
        1 => actions.remove(0),
        0 => return Err("rule add: one of -edit, -run, -client or -tool".into()),
        _ => return Err("rule add: only one of -edit, -run, -client and -tool".into()),
    };
    let kind = match f.get("kind") {
        Some(k) => Some(WinKind::parse(k).ok_or_else(|| format!("-kind={k}: file, dir, term, errors or output"))?),
        None => None,
    };
    let to = match f.get("to") {
        Some("errors") => Some(RunTo::Errors),
        Some("window") => Some(RunTo::Window),
        Some(t) => return Err(format!("-to={t}: errors or window")),
        None => None,
    };
    let priority = match f.get("priority") {
        Some(v) => v.parse().map_err(|_| format!("-priority={v}: not a number"))?,
        None => 0,
    };
    let says = match f.get("says") {
        Some(v) => {
            let (k, re) = v.split_once('=').ok_or(format!("-says={v}: KEY=RE"))?;
            if !apex_core::meta::valid_key(k) {
                return Err(format!("-says={v}: {k:?} is not a key"));
            }
            vec![(k.to_string(), re.to_string())]
        }
        None => Vec::new(),
    };
    let r = PlumbRule { start: None, lens: None,
        verb: f.get("verb").unwrap_or("plumb").to_string(),
        owner: f.get("owner").map(String::from),
        says,
        unlisted: f.is("unlisted"),
        tag: false,
        text: f.get("text").map(String::from),
        file: f.get("file").map(String::from),
        win: match f.get("win") {
            Some(v) => {
                let window = WindowId(v.parse().map_err(|_| format!("-win={v}: not a window id"))?);
                let face = match f.get("face") {
                    Some(n) => Some(apex_core::FaceId(n.parse().map_err(|_| format!("-face={n}: not a face's number"))?)),
                    None => None,
                };
                Some(FaceRef { window, face })
            }
            None if f.get("face").is_some() => return Err("rule add: -face goes with -win".into()),
            None => None,
        },
        kind,
        isfile: f.get("isfile").map(String::from),
        isdir: f.get("isdir").map(String::from),
        action,
        to,
    };
    let r = PlumbRule { start: f.get("start").map(String::from), ..r };
    r.check()?;
    Ok((r, priority, f.is("mine")))
}

/// plan9port's `label`: name the window this terminal shows, through the
/// sequence acme's win reads (`ESC ] ; text BEL`).
fn label(text: &str) -> R {
    to_terminal(&format!("\x1b];{text}\x07"))
}

/// Write an escape sequence to the terminal this runs in.
fn to_terminal(seq: &str) -> R {
    match std::fs::OpenOptions::new().write(true).open("/dev/tty") {
        Ok(mut f) => f.write_all(seq.as_bytes()).map_err(|e| e.to_string())?,
        Err(_) => {
            let mut out = std::io::stdout();
            out.write_all(seq.as_bytes()).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn status_cmd(ctx: &Ctx, p: &Parsed) -> R {
    use apex_core::status::encode;
    let said = status_args(&p.args)?;
    let id = p.get("id").unwrap_or("").to_string();
    // the window's own, through the session: a terminal's, a win's, any
    // window apex started this in
    let win = p.get("win").map(str::to_string).or_else(|| std::env::var("winid").ok().filter(|w| !w.is_empty() && w != "0"));
    if let Some(spec) = win.filter(|_| id.is_empty()) {
        let mut c = tool(ctx)?;
        let w = find_body(&c, &spec)?;
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let status = said.map(|r| apex_core::WindowStatus { state: r.state, kind: r.kind, progress: r.progress, msg: r.msg, by: apex_core::SERVER, since });
        c.propose(Proposal::SetStatus { window: w, status }, TIMEOUT)?;
        return Ok(());
    }
    // a record of the terminal's (-id), or no window known: said to the
    // terminal, as a program would (OSC 7501)
    let body = match said {
        Some(r) => encode(Some(&apex_core::status::Record { id, ..r }), None),
        None => encode(None, Some(id.as_str()).filter(|i| !i.is_empty())),
    };
    to_terminal(&format!("\x1b]7501;{body}\x07"))
}

/// A status as apex status and win status take it: STATE (or clear,
/// none), then kind=K and progress=N, then the message.
fn status_args(args: &[String]) -> Result<Option<apex_core::status::Record>, String> {
    use apex_core::status::{Kind, Record, State};
    let Some((first, mut rest)) = args.split_first() else { return Err("usage".into()) };
    if first == "clear" {
        return Ok(None);
    }
    let state = State::from_name(first).ok_or_else(|| format!("{first}: not a state (idle, working, done, blocked, error, clear)"))?;
    let mut r = Record { id: String::new(), state, kind: None, progress: None, app: None, title: None, msg: None };
    while let Some((w, more)) = rest.split_first() {
        if let Some(k) = w.strip_prefix("kind=") {
            r.kind = Some(Kind::from_name(k).ok_or_else(|| format!("{k}: not a kind (permission, question, auth)"))?);
        } else if let Some(n) = w.strip_prefix("progress=") {
            r.progress = Some(n.parse::<u8>().ok().filter(|n| *n <= 100).ok_or_else(|| format!("{n}: not a percentage"))?);
        } else {
            break;
        }
        rest = more;
    }
    r.msg = Some(rest.join(" ")).filter(|m| !m.trim().is_empty());
    Ok(Some(r))
}

fn label_cmd(_: &Ctx, p: &Parsed) -> R {
    if p.args.is_empty() {
        return Err("usage".into());
    }
    label(&p.args.join(" "))
}

/// plan9port's `awd [label]`: the window named `pwd/-label`, the label
/// being the host unless given. Under the terminals' rule that is the
/// directory reported (OSC 7) and the label as the title.
fn awd(_: &Ctx, p: &Parsed) -> R {
    let sys = match p.args.as_slice() {
        [] => apex_server::term::sysname(),
        [s] => s.clone(),
        _ => return Err("usage".into()),
    };
    let dir = std::env::current_dir().map_err(|e| e.to_string())?.display().to_string();
    let host = apex_server::term::sysname();
    to_terminal(&format!("\x1b]7;file://{host}{dir}\x07\x1b];{sys}\x07"))
}

/// The session's environment: what its terminals and commands get beyond
/// the daemon's own. `KEY=VALUE` sets; nothing prints it.
fn env_cmd(ctx: &Ctx, p: &Parsed) -> R {
    // the agent: one named, the link to it moved now
    if p.args.first().map(String::as_str) == Some("agent") {
        let socket = match p.args.get(1) {
            Some(s) => s.clone(),
            None => std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty()).ok_or("apex env agent SOCKET (this shell has no SSH_AUTH_SOCK)")?,
        };
        let socket = std::path::absolute(&socket).map_err(|e| e.to_string())?.display().to_string();
        if !apex_server::agent::answers(Path::new(&socket)) {
            return Err(format!("{socket}: no agent answers there"));
        }
        apex_server::agent::note(&socket, "named by apex env agent", None);
        apex_server::agent::update();
        println!("{}", apex_server::agent::status());
        return Ok(());
    }
    let mut c = tool(ctx)?;
    let set: Vec<(String, String)> = p
        .args
        .iter()
        .map(|a| a.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).ok_or_else(|| format!("{a}: not KEY=VALUE")))
        .collect::<Result<_, _>>()?;
    let show = set.is_empty() && !p.is("import");
    let vars = if p.is("import") {
        if !set.is_empty() {
            return Err("-import takes no arguments".into());
        }
        let own = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
        c.env_import(own, TIMEOUT)?
    } else {
        c.env(set, TIMEOUT)?
    };
    if show {
        for (k, v) in vars {
            println!("{k}={v}");
        }
        // the agent link, where this shell has it
        if std::env::var_os("SSH_AUTH_SOCK").is_some_and(|s| std::path::PathBuf::from(s) == apex_server::agent::link()) {
            println!("# SSH_AUTH_SOCK={}", apex_server::agent::status());
        }
    }
    Ok(())
}

/// `apex set KEY VALUE`: a setting of the session's, or of the attaching
/// client's when run from its attach script (`$apexattachment`). `apex
/// set` alone lists them all.
fn set(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    match p.args.as_slice() {
        [] => {
            let meta = &c.node.state.meta;
            for (owner, map) in &meta.settings {
                let who = if *owner == SERVER { "session".to_string() } else { meta.attachments.get(owner).map(|a| format!("{}({owner})", a.name)).unwrap_or_else(|| owner.to_string()) };
                for (k, v) in map {
                    println!("{who}\t{k}\t{v}");
                }
            }
            Ok(())
        }
        // KEY: what the session says under it, its own
        [key] if !key.contains('=') => match c.node.state.meta.settings.get(&SERVER).and_then(|s| s.get(key)).filter(|v| !v.is_empty()) {
            Some(v) => {
                println!("{v}");
                Ok(())
            }
            None => Err(format!("nothing said under {key}")),
        },
        [key, value] => set_to(&mut c, key, value),
        // KEY=VALUE, as win set takes it (KEY= takes it back)
        [said] => {
            let (key, value) = key_value(said)?;
            set_to(&mut c, &key, value.as_deref().unwrap_or(""))
        }
        _ => Err("usage".into()),
    }
}

/// `apex set KEY VALUE`: the setting recorded, the session's own or,
/// from an attach script, its client's.
fn set_to(c: &mut Remote, key: &str, value: &str) -> R {
    let attachment = std::env::var("apexattachment").ok().and_then(|a| a.parse::<u64>().ok()).map(AttachmentId);
    c.send(&ClientMsg::Set { key: key.to_string(), value: value.to_string(), attachment });
    let _ = c.step(Duration::from_millis(50));
    Ok(())
}

/// `apex web open URL`: a web window on URL; `apex web [-name NAME]`:
/// HTML on stdin shown as a page.
fn web(ctx: &Ctx, p: &Parsed) -> R {
    let mut c = tool(ctx)?;
    let col = c.node.state.layout.cols.first().map(|c| c.id).ok_or("no column")?;
    let before: Vec<WindowId> = c.node.state.windows.keys().copied().collect();
    match p.args.as_slice() {
        [open, url] if open == "open" => {
            c.propose(Proposal::open_url(col, &url), TIMEOUT)?;
        }
        [] => {
            let mut text = String::new();
            if !std::io::stdin().is_terminal() {
                std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
            }
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let mut path = cwd.display().to_string();
            if !path.ends_with('/') {
                path.push('/');
            }
            let label = Some(p.get("label").unwrap_or("web").to_string());
            c.propose(Proposal::open_html(col, &path, &text, label), TIMEOUT)?;
        }
        _ => return Err("usage".into()),
    }
    wait(&mut c, |r| r.node.state.windows.keys().any(|w| !before.contains(w)))?;
    let w = c.node.state.windows.keys().find(|w| !before.contains(w)).unwrap();
    println!("%{}", w.0);
    Ok(())
}

/// `apex io [-watch] METHOD URL`: one request on the I/O plane.
fn io_cmd(ctx: &Ctx, p: &Parsed) -> R {
    let [method, url] = p.args.as_slice() else { return Err("usage".into()) };
    let mut c = tool(ctx)?;
    let watch = p.get("watch").is_some();
    let headers: Vec<(&str, &str)> = if watch { vec![("Watch", "1")] } else { Vec::new() };
    let stream = c.io_open(method, url, &headers);
    if method == "CONNECT" {
        // nc: stdin in, the far end out, until either side is done
        let status = c.io_response(stream, TIMEOUT)?;
        if status != 200 {
            let (_, body) = c.io_collect_body_pub(stream, TIMEOUT)?;
            std::io::stderr().write_all(&body).map_err(|e| e.to_string())?;
            return Err(format!("{status}"));
        }
        let out = c.outbound();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            let mut stdin = std::io::stdin().lock();
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out.send(&ClientMsg::Io { stream, frame: apex_server::proto::IoFrame::Body(buf[..n].to_vec()) }).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = out.send(&ClientMsg::Io { stream, frame: apex_server::proto::IoFrame::End });
        });
        loop {
            for f in c.io_take(stream) {
                match f {
                    apex_server::proto::IoFrame::Body(b) => {
                        std::io::stdout().write_all(&b).map_err(|e| e.to_string())?;
                        std::io::stdout().flush().map_err(|e| e.to_string())?;
                    }
                    apex_server::proto::IoFrame::End => return Ok(()),
                    apex_server::proto::IoFrame::Reset { reason } => return Err(reason),
                    _ => {}
                }
            }
            match c.step(Duration::from_millis(100)) {
                Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("connection closed".into()),
            }
        }
    }
    let has_body = method == "PUT" || (!matches!(method.as_str(), "GET" | "HEAD" | "DELETE" | "OPTIONS") && !std::io::stdin().is_terminal());
    if has_body {
        let mut body = Vec::new();
        std::io::stdin().read_to_end(&mut body).map_err(|e| e.to_string())?;
        c.io_send(stream, &body);
        c.io_end(stream);
    } else if url.starts_with("http") {
        c.io_end(stream);
    }
    let status = c.io_response(stream, TIMEOUT)?;
    if !watch || status != 200 {
        let (_, body) = c.io_collect_body_pub(stream, TIMEOUT)?;
        std::io::stdout().write_all(&body).map_err(|e| e.to_string())?;
        if status != 200 {
            return Err(format!("{status}"));
        }
        return Ok(());
    }
    // a watch: each body as it comes, until we are killed
    loop {
        while let Some(b) = c.io_next_body(stream) {
            std::io::stdout().write_all(&b).map_err(|e| e.to_string())?;
            std::io::stdout().flush().map_err(|e| e.to_string())?;
        }
        match c.step(Duration::from_millis(100)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("connection closed".into()),
        }
        if c.io_take_ended(stream) {
            return Ok(());
        }
    }
}

/// The bytes of a file on the session's host, to stdout.
fn cat(ctx: &Ctx, p: &Parsed) -> R {
    use apex_server::blobs::Host;
    let [path] = p.args.as_slice() else { return Err("usage".into()) };
    let mut c = tool(ctx)?;
    if p.get("watch").is_none() {
        let bytes = c.read_file(path)?;
        return std::io::stdout().write_all(&bytes).map_err(|e| e.to_string());
    }
    // each version as the host says it, fetched as what changed
    let (host, store) = (c.file_host(), apex_server::remote::file_store()?);
    let watch = host.watch(path, None);
    let mut last = None;
    while let Ok(said) = watch.rx.recv() {
        match said {
            apex_blob::wire::Said::Version { id, manifest } => {
                let bytes = apex_server::blobs::fetch(&host, &store, id, &manifest, last, &mut |_, _| {})?;
                last = Some(id);
                std::io::stdout().write_all(&bytes).map_err(|e| e.to_string())?;
                std::io::stdout().flush().map_err(|e| e.to_string())?;
            }
            apex_blob::wire::Said::Gone(why) if last.is_none() => return Err(why),
            apex_blob::wire::Said::Gone(why) => eprintln!("apex cat: {why}"),
        }
    }
    Err("connection closed".into())
}

/// Stdin written to a file on the session's host.
fn put(ctx: &Ctx, p: &Parsed) -> R {
    let [path] = p.args.as_slice() else { return Err("usage".into()) };
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    tool(ctx)?.write_file(path, &bytes)
}


#[cfg(test)]
mod version_tests {
    use super::daemon_line;

    #[test]
    fn the_daemons_line_says_how_it_stands_against_this_command() {
        let (p, id) = (apex_server::proto::PROTOCOL, apex_server::BUILD_ID);
        assert_eq!(daemon_line(p, id), format!("daemon build {id} protocol {p}"));
        assert!(daemon_line(p, "0123456789ab").ends_with("(another build, the same protocol)"));
        let other = daemon_line(p - 1, "0123456789ab");
        assert!(other.starts_with(&format!("daemon build 0123456789ab protocol {}", p - 1)) && other.contains("cannot attach"), "{other}");
    }
}

#[cfg(test)]
mod status_tests {
    use super::status_args;
    use apex_core::status::{Kind, State};

    fn said(s: &[&str]) -> Result<Option<(State, Option<Kind>, Option<u8>, Option<String>)>, String> {
        status_args(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>()).map(|r| r.map(|r| (r.state, r.kind, r.progress, r.msg)))
    }

    #[test]
    fn a_status_is_its_state_then_its_keys_then_its_message() {
        assert_eq!(said(&["working", "progress=40", "compiling", "it", "all"]), Ok(Some((State::Working, None, Some(40), Some("compiling it all".into())))));
        assert_eq!(said(&["blocked", "kind=question", "which", "region?"]), Ok(Some((State::Blocked, Some(Kind::Question), None, Some("which region?".into())))));
        assert_eq!(said(&["done"]), Ok(Some((State::Done, None, None, None))));
        assert_eq!(said(&["idle", "kind=x"]).unwrap_err(), "x: not a kind (permission, question, auth)");
        assert!(said(&["working", "progress=140"]).is_err());
        assert_eq!(said(&["clear"]), Ok(None));
        assert!(said(&["busy"]).is_err() && said(&[]).is_err(), "the state is not optional");
    }
}

#[cfg(test)]
mod flag_tests {
    use super::{flag, parse, switch};

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn a_flag_takes_its_value_after_an_equals_or_as_the_next_argument() {
        let defs = [flag("C", ""), switch("f", "")];
        // Go's flag package takes both, and `-C dir` is how git and make write it
        let p = parse(&defs, &args(&["-C", "/w", "patch"])).unwrap();
        assert_eq!(p.get("C"), Some("/w"));
        assert_eq!(p.args, vec!["patch".to_string()]);
        let p = parse(&defs, &args(&["-C=/w"])).unwrap();
        assert_eq!(p.get("C"), Some("/w"));
        // a switch takes nothing after it
        let p = parse(&defs, &args(&["-f", "x"])).unwrap();
        assert!(p.is("f"));
        assert_eq!(p.args, vec!["x".to_string()]);
        // and a flag with nothing after it is still wanting
        assert!(parse(&defs, &args(&["-C"])).is_err());
    }
}
