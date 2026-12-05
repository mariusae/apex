---
name: apex
description: Use when running in an apex terminal (the environment has apexsession set) and the user asks to show, render or open something in a window ("show this in a new window", "put the plan beside me", "open that file at the error"), refers to what is on their screen ("this file", "what I selected", "the other terminal"), wants something run, typed or flagged in the editor, or their message has an apex reference in it -- a window `%12`, a place in one `%12:@34` or `%12%conversation:@7`, or a file with an address a plain path does not have, `src/lane.rs:@paint_lane`, `notes.md%preview:@intro`, `notes.md:'m3`, or an `apex://` address -- which is what they mean by "this" ("fix this %12:@34"). The apex command reads and drives the apex session you are in.
---

# apex: the apex command

You are in an apex terminal when `apexsession` is set (`winid` is this
terminal's window). apex is a text editor of tiled windows -- files,
directories, terminals, web pages -- and the `apex` command reads and drives
the session it runs in. Every command takes a window as WIN: its id, its
path, its label, or a unique part of either. `apex help` lists the commands;
`apex help COMMAND` says the rest.

## Showing the user something

To show text you have written -- a plan, a summary, a report, an explanation --
write it as Markdown and pipe it to a new window drawn as a document:

    apex new -scratch -view NAME.md <<'EOF'
    # The plan

    1. First ...
    EOF

- NAME.md is a name for it, not a file: nothing is written to disk. Choose a
  short one that says what it is (`plan.md`, `review-auth.md`). It is taken
  from the current directory.
- It prints the window's name, `%ID`. The window is scratch: never saved, never dirty.
- To change what it shows later, write to that name: `apex text write %ID <<'EOF' … EOF` (only the lines that differ change, so the reader is not scrolled away); `apex text append %ID` adds to its end.
- **`apex new` always makes a new window**, even at a name already open. To
  change what one shows, keep its `%ID` and write to that; do not run `new` again.
- The document draws headings, lists and task lists, tables, block quotes,
  fenced code (name the language: it is shown, and a block has a copy handle),
  `diff` fences with their added and removed lines tinted, footnotes, links
  (to files by path, relative to the current directory, with `:LINE`), images
  that are files on this host, and `mermaid` fences of the kinds flowchart,
  sequenceDiagram, stateDiagram-v2 and classDiagram, drawn as diagrams. Math
  is shown as its TeX. Images at web addresses are not fetched.
- For a tool that shows many such windows, do not make up file names: name
  the window by the directory it is about, say what it holds and what it is
  called, and keep the `%ID` it prints:
  `apex new -scratch -view -type=md -label='monitor.rs' -set mytool.of=src/monitor.rs "$PWD/"`.
  `apex win set %ID KEY=VALUE` and `apex win get %ID [KEY]` write and read what
  is said of a window; `apex win list -where mytool.of=src/monitor.rs` finds it again.
- Leave out `-view` to show the text as plain text to edit; leave out
  `-scratch` and give a real path to make a file's window (`Put` writes it).

Other things to show:

    apex B FILE:LINE              # open a file at a line (several are fine)
    apex B FILE && apex exec FILE View    # an existing .md file, drawn
    git diff | apex diff          # a diff, side by side, its lines links
    apex web open URL             # a web page, in a window
    apex web -label NAME <page.html       # HTML you wrote, as a page

In what you say to the user, write places as `path:LINE`: in apex they can
open any such text with the mouse's right button.

## Seeing what the user sees

    apex win list                 # every window: id, kind, marks, path, label, status
    apex win list -json           # the same, a JSON object a line
    apex text read WIN            # a window's text;  -addr=2,5 or -addr=/re/ for part
    apex sel WIN                  # its selection, as two character offsets
    apex term read TERM           # a terminal's screen
    apex text read %12            # a terminal's window: its scrollback and screen, as text
    apex text write WIN           # stdin in place of a window's text (-addr=ADDR: of that part);  apex text append WIN adds to its end

A `*` among a window's marks is unsaved text: what `apex text read` prints
is what the user sees, which may be newer than the file.

## References

A place in the session is written `NAME[:ADDRESS]`. The user makes one
by pointing at something and pasting it; when they say "this" ("fix
this", "why did this fail", "edit this") beside one, or paste one alone,
that is what they mean. Do this with it, before anything else:

    apex text read "REF"          # 1. read what it names: the text itself
    apex edit FILE "ADDR ="       # 2. for a file: where that is now, as path:LINE,LINE

Then act on what you read. A reference to a terminal's command
(`%12:@34`) is the command line and everything it printed: a failure to
explain or fix. A reference into a file is text to change: take its
lines from step 2 and edit the file as you edit any file (a `'m3` or
`@name` address has no meaning to your other tools, and line numbers
you were told earlier may have moved; ask again). If the file's window
has unsaved text (`*` in `apex win list`), say so and ask before
writing the file under it. If a reference does not resolve (`no
section`, `no mark`, `no window`), say that and ask, rather than guess.

The forms:

    %12                           # window 12, by its id (apex win list)
    %12%conversation              # a face of it: the conversation over an agent's terminal
    notes.md%preview              # a file's preview;  %outline, %editor are faces too
    src/lane.rs:12,40             # a file's lines 12 to 40;  :/re/ and any Edit address work
    %12:@34                       # a section: here a terminal's 34th command, with its output
    %12%conversation:@7           # the 7th turn of a conversation
    notes.md%preview:@intro       # a heading of a previewed document, and what is under it
    src/lane.rs:@paint_lane       # a function by its name, where a language server serves the file
    src/lane.rs:@impl_Lane.paint  # a method, by its container as the server names it (Rust: `impl Lane`)
    src/lane.rs:120@              # the function line 120 is in;  apex edit FILE '120@ =@' says its name
    notes.md:'m3                  # a marked range, which follows the text as it is edited;  apex text read "REF" prints it;  set your own with apex edit WIN "ADDR k NAME"

    apex text read 'REF'          # print what one names
    apex plumb 'REF'              # take the user there, the place selected
    apex edit WIN '=@'            # the reference of what is selected in WIN

A section is an entry of the window's outline, which something has to
have given it: a file has its functions when a language server is on
it, a markdown file its headings while it is previewed, and with
neither `@` finds `no section`; use lines then. A page's section is
gone to (`apex plumb '%14:@install'`), and its text is not read.

A terminal is read like any window (`apex text read '%12:$@'` is its last
command and what it printed) but not written: `apex edit` on one only
prints. `apex win list -names` prints each window's name last on its
line. Quote a reference that has `#`, `$` or a regexp in it, and one
with a mark's `'` in double quotes. Any WIN
below can be a name.

## Doing things in the session

    apex exec WIN Put             # run a word in a window as the user would: Put, Get, Del, Undo ...
    apex term new CMD...          # a terminal running CMD;  apex term send TERM 'text\n' types into one
    apex notify                   # ask for the user's attention on this terminal's window, and wait
    apex status working "msg"     # say how your work stands (working, blocked, done, error, idle)

Do not close or overwrite the user's windows unless asked; make your own.
