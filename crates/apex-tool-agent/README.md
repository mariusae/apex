# apex tool agent

Serves the terminals of an apex session that are running agents --
Claude Code, Codex, Muse, pi and Antigravity (`agy`) -- so that each of them has its transcript,
its last answer as a page and its changes as a diff on its own window,
and says with a notification when one wants you. It is fed by the hooks
those agents offer and written against the public tool API
(`apex-tool`) only, as every tool that comes with apex is.

## Running it

    apex tool agent install           # the hooks, for every agent; and Claude Code's skill
    apex tool agent install claude    # or one of them
    apex tool agent                   # this session's agents; no window of its own
    apex tool agent -a                # and the overview window, DIR/-agent
    apex tool agent -all              # every agent on the machine, not only this session's
    apex tool agent -thoughts         # transcripts show the agents' thinking
    apex tool agent uninstall

    apex tool agent ls                # every agent, as text
    apex tool agent skill             # the skill, as it is installed
    apex tool agent wait ID           # until the agent's turn ends; exits with its state
    apex tool agent events [-all]     # the events as they come, a line each

For Claude Code, Codex and Antigravity the hooks also tell the terminal how to
resume the session (OSC 7577, the program resume protocol), when the
terminal gave them a token: at its start the agent's command line, its
options kept, resuming this session; when the user ends it, that there
is nothing to resume (for Antigravity, which has no `SessionEnd` hook,
the record is cleared when its process is gone at the shell's next
prompt). apex's terminals run it again when their session
comes back after the daemon restarts (`apex resume`).

`install` writes the hooks into `~/.claude/settings.json`,
`~/.codex/hooks.json`, `~/.config/muse/settings.json` (wherever
`$XDG_CONFIG_HOME` says, for Muse) and `~/.gemini/config/hooks.json`
(for Antigravity, under the named hook set `"apex"`), and for pi, which
has extensions rather than hooks, writes one, `~/.pi/agent/extensions/apex.ts`
(wherever `$PI_CODING_AGENT_DIR` says), that runs the hook at pi's
events; naming apex by its full path
as it was invoked -- a bare `apex` as PATH finds it, symlinks and
launchers (dotslash) not followed, so the hooks stay right as what they
lead to moves; everything else in those files stays as it was, an
install over an install changes nothing, and `uninstall` takes ours out
and no others. Agents started after that are seen; one already running
is not, until it is started again. Codex has its hooks on by default in
current versions; an older one wants `codex_hooks = true` under
`[features]` in `~/.codex/config.toml`. A pi already running takes
the extension up with `/reload`.

Run `apex tool agent` from an apex terminal or B2 it in a window: it attaches
to the session it was started in, and from then on the agents in that
session's terminals have its verbs on their own windows. It has no
window of its own unless `-a` asks for the overview one, `DIR/-agent`.

## How it works

The hook is this same program, `apex tool agent hook claude`, run by the
agent at every event with the event's JSON on its standard input. It
appends one line to `~/.apex/agent/SESSION.jsonl` and exits: what
happened, when, which tool and what the call was in words, the prompt
or the last message when the event carries one (those two kept whole,
within reason, since the page shows them), and, once, the agent's
process, the apex session and window it was started in, and where its
repository stood. The agent's input is not kept -- a `Write`'s input is
the file -- so a log stays small. Muse keeps its subagents in sessions
of their own and says nothing of the parent, so those events are folded
into the parent's log, found on disk; its own observers (the
`*-reminder` kind) are dropped. Muse hands its hooks neither the apex
session nor the window, so those are read from the agent's own
environment instead. pi's extension hands the hook its events said
as Claude Code's hooks say theirs -- a prompt as `UserPromptSubmit`, a
tool call's start and end as `PreToolUse` and `PostToolUse`, the end of
a turn as `Stop`, or `StopFailure` or `Interrupt` as it ended -- and
waits for each, so the log has them in order. Antigravity's hooks speak
camelCase (`SessionStart`, `PreInvocation`, `PreToolUse`, `PostToolUse`,
`Stop`), expect JSON on standard output (`{"decision":"allow"}` for
`PreToolUse`, which is fail-closed, and `{}` for the rest), and carry no
assistant reply on `Stop`, so the hook reads the turn's last reply from
`transcriptPath`.

The tool reads those logs, and nothing else: no socket, no daemon.
Nothing need be running when an agent starts, nothing is lost when it
is not, one started late sees what came before it, and two see the
same. The logs' directory is watched (FSEvents on a Mac,
inotify on Linux, through the `notify` crate the server's own watcher
uses), and so is the directory of every transcript open, so a line is
read the moment it lands; directories rather than files, since a file
appended to is one thing and one renamed into place another. A slow
pass every five seconds looks anyway, so nothing a watch lets by is
missed for longer than that. A session that ends (`SessionEnd`) is
cleaned away, log and all; one killed outright sends no such thing, so
the agent's process, found once when the session starts, is asked
after on that same pass and a session whose process is gone goes the
same way.

What the tool says back to an agent goes the way apex already has. A
decision on a permission is an event in the agent's log, which the hook
that asked is waiting to read. A prompt is typed into the agent's
terminal: by the tool itself where the terminal is in its own session,
and by `apex term send` for an agent in another. An agent is started by
`Newterm`. Nothing
is added to the agents, and nothing to apex.

## The conversation

`View` (⌘↩) in an agent's terminal puts its conversation there, a lens
on the terminal (a face of the terminal's window, `%N%conversation`,
and no window of its own): markdown in a text of the tool's, which apex draws as
a document (DESIGN.md "Documents"), kept up as the agent goes, with a
strip under it for the next prompt. `View` again is the terminal back.
Its tag has `Changes` and `Stop` (Escape, the agents' interrupt); what
is in the strip is sent with ⌘↩.

    :::prompt
    fix the build
    :::

    :::fold Read a file · ran a command · made an edit
    - Read: Makefile
    - Bash: Run the tests
      ```sh
      cargo test -p apex-core
      ```
    - Edit: src/main.rs:12
      ```diff
      -let a = 1;
      +let a = 2;
      ```
    :::

    :::aside
    - [x] Read the Makefile
    - [ ] **Fix it**
    - [ ] Test
    :::

    Fixed: `make` passes.

What was asked is a prompt; what the agent said on the way an aside;
each run of its calls a fold under a line that says what they did; its
answer the markdown it wrote. The latest forty turns are there.

- **A call has what it was under it**, in its fold: the command it ran
  as a block of `sh`, to be copied or run again (its title may be the
  agent's description of it); an edit as its diff, and for Claude Code
  the line it landed at after the file's name, for B3; a call that
  failed, struck through, with the first lines of what it answered. 16
  lines of a command or a diff, 8 of a failure, 240 runes of a line,
  60 such lines in a fold: each cut says how many more, and
  `Transcript`, a word of the conversation, has all of it.
- **The plan is a list of tasks**: the turn's to-do list as it last
  set it, a step done ticked and the one in hand in bold, after what
  the turn did. Twenty steps at the most.
- **A permission is asked there** (see Answering): its last lines,
  with `Allow Deny Ask`.
- **A prompt sent is there at once**, at the end, as the prompt it
  will be; under a line that says `Queued` when the agent is at work
  or another waits before it. It is the turn it becomes when the agent
  takes it, and goes if the agent never does: ended, or its turn over
  and nothing heard for five seconds, or another prompt taken in the
  place of one sent to an agent with nothing to do.

## Notifications

An agent that wants you has its terminal notified: the turn is over
and the next prompt is yours, it is asking a permission, or the turn
failed. The terminal's handle shows it, a circle in a frame of the
notification colour; the session's square at the top left fills with
that colour, and so does its tab, so a session with an agent waiting
shows from any other. A click on the square goes to the terminal of the
agent that has waited longest and dismisses its notification; the next
click takes the next, one agent a click. Clicking or typing in the
terminal dismisses it too, and one raised while you are already in the
terminal, with apex in front, is dismissed at once.

A notification is lowered as soon as the agent leaves that state --
back at work, or gone -- and one you have dismissed is not raised again
until the agent has been back to work and come to want something
afresh. The notifications are the tool's, so it dying leaves none
waiting. An agent with no terminal in this session -- one of those
`-all` adds -- has none.

## The overview window (`-a`)

    – 2 agents

    ? claude  ~/src/apex  0b1c1425  2m
      build an experimental tool, apex-agent…
      ? Bash: Remove the build directory  Allow Deny Ask

    ▶ codex  ~/src/cmd  9e21ab77  1 subagent
      port the rc shell
      ▶ shell: cargo test
        ▶ Explore: Grep: fn main in src

A block an agent. The margin is its state, so a glance down the column
finds the one that wants you, and the blocks come in that order:

- `?` a permission or a question: it cannot go on until you say
- `✗` the turn ended badly (a rate limit, a server error)
- `~` the turn is over and the next prompt is yours -- the mark apex-acp
  ends a turn with, and means the same here
- `▶` at work
- `⋯` heard of, and nothing said yet

The first line of a block says which agent, where (the home directory
as `~`), enough of its id to tell it apart, how long it has been quiet
when that is a minute or more, and how many subagents it has out. The
second is what it was asked, cut to one line. The third is what it is
doing about it -- the tool call going, in the agent's own words for it
(`Bash: Build and test`) or the thing itself (`Edit: src/main.rs`) --
or the call it is asking leave for, or its last word on the turn, or
why the turn failed. Under that, a line a subagent, with what each is
doing. A block that changes is written in place. The window's handle
pulses while any agent works, and the window is clean while none does:
what it says is whole and nothing is going on behind it. The first line
is apex's own, `–`, and says how many; with no agents it is a guide,
and `Start claude`, `Start codex`, `Start muse`, `Start pi` and `Start agy` there are verbs to B2.

The pane shows the agents started in the apex session it was launched
from, wherever their directories are, and a last line counts the rest
(`– 2 in other sessions: -all shows all`); `-all` shows every agent on
the machine. Outside an apex session there is none to narrow to, and
the pane's name is its filter instead: `DIR/-agent` shows the agents
under `DIR`.

Every verb below takes the agent dot is in, or the only one there is,
or the one named after it by its id (`Open 0b1c`), its kind (`Goto
codex`, when there is one) or its directory. Outside any block with
several to choose from, `+Errors` says so.

## Answering

`Allow`, `Deny` and `Ask` are verbs, in the agent's own window while it
asks, in its conversation, and, in the pane, written into its block to
be B2'd where they stand. The answer is written into the agent's log as
a `Decision`, the record of it, and the hook that asked -- which has
been waiting, up to a minute and a half, since it saw the tool was
there (with a pane or without) -- reads it and tells the agent. `Ask`
hands the question to the agent's own prompt, as does saying nothing in
time: after that the words are offered no longer, since nothing would
hear them. With no agent tool running a hook does not wait at all, so
an agent is never held up by one that is not there. Until the answer is
in, the agent's terminal shows the hook running and no prompt: the
notification is what says where the question is.

In its conversation the permission is the document's last lines, an
aside after the call it is for: what it asks, the command itself or the
edit's diff (a call's title may be the agent's description of it), and
`Allow Deny Ask` to be B2'd. Answered, the aside is one line that says
how -- `Allowed: Bash: rm -rf build` -- and stays there, a record.

A request that names no call is given one made from the request, so the
answer finds it: Muse's, and Claude Code's, whose `PreToolUse` names the
call and whose `PermissionRequest` does not. A tool that is itself a
question to the user (Claude Code's `AskUserQuestion`) is not apex's to
allow: its hook does not wait, and the conversation says it is answered
in the terminal.
`apex tool agent wait ID` (an id, a prefix, or a kind when there is one)
returns when the agent is no longer working, with its state as the exit
status: 0 its turn is over, 1 it is asking something, 2 the turn
failed, 3 it is gone, 4 no such agent -- so `apex tool agent wait 0b1c &&
apex tool agent events` chains. `apex tool agent events` prints each event as it
lands, tab-separated: when, the session, the agent, what happened, and
the words for it; `-all` starts from the beginning of every log.

## Not done

Antigravity has no `PermissionRequest` or `SessionEnd` hook, so
permissions stay in its terminal and an exited `agy` is cleaned up when
the slow pass sees its process gone.

pi is read from its documentation and its published source, and not
against a running one. pi asks no permissions, so a pi agent never
asks the pane anything. A pi session's entries are a tree, and a
branch taken with `/tree` is shown after the one it left, as the file
has them.

Codex is read from its documented formats and not against a running
one, its permission decision included. Sapling and Mercurial are asked
in the words their documentation gives and not against a running one
either. Sessions the hooks were installed after are not seen until they
are started again. A Muse subagent's permission question is not put
to the pane -- the question the pane answers is the agent's own, and
waiting on one it will never answer would hold the agent up for
nothing. Where a Muse agent was started is read from the agent's own
environment, which on Linux is exact and elsewhere best-effort.

## The skill

With Claude Code's hooks, `install` puts a skill at
`~/.claude/skills/apex/SKILL.md` (`src/skill.md`): what an agent in an
apex terminal is told of the `apex` command -- how to see what the
user sees, how to run things in the session, and above all how to show
the user something. "Show this in a new window" is one command:

    apex new -scratch -view plan.md <<'EOF'
    # The plan
    ...
    EOF

a scratch window at that name, drawn as a document; the same command
again replaces what it shows. The skill is ours by its name (`apex`):
installing again replaces an older one, `uninstall` takes it away, and
a skill of another name in its place is left alone. `apex tool agent
skill` prints it, for an agent that reads skills from elsewhere.
