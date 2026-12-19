# Terminals

A terminal window in apex is a window whose body is `Body::Term`. Its contents are a grid of cells kept in a **term shard**. The shell runs on the host that owns the session, on a pseudoterminal that the server opens itself. Ghostty's VT library (libghostty-vt) parses the program's output into a screen. A loop then turns that screen into `TermOp` entries, which the daemon appends to the term shard as its leader. Every client replays those entries like any other shard (see [Sessions, Shards and Leadership](sessions-and-replication.md)) and paints the grid straight from core state. Keystrokes go the other way, as messages to the daemon. The daemon encodes them for the program, because the encoding depends on terminal modes that only the server knows.

The pipeline has four layers. `pty.rs` owns the pty and the child process. `ghostty-vt-sys` is the FFI crate and C shim over libghostty-vt. `term_loop.rs` and `term.rs` hold the pty thread and the `TermHost`. On the client, `term_element.rs` draws the grid and `contrast.rs` corrects colours. This page follows the bytes through each layer. What programs say about themselves with OSC 7501 is covered in [Program Status Protocol (OSC 7501)](program-status.md); this page shows only where those reports enter the terminal plumbing. The `win` tool, which runs a shell in an editable *text* window instead of a grid, is covered in [win and Language Servers](tool-win-and-lsp.md). The surrounding `Server` and daemon are covered in [The Server](server.md) and [The Daemon](daemon.md).

## Architecture at a glance

```mermaid
flowchart LR
    subgraph Host["apexd host"]
        Shell["shell / program"] <-->|"pty master"| Loop["EventLoop (pty thread)"]
        Loop -->|"scan: labels cut out"| VT["Terminal (libghostty-vt via shim.c)"]
        VT -->|"events: WritePty, Title, Clipboard, Bell, Progress"| Loop
        Loop -->|"Report to TermEvent"| Srv["Server::pump"]
        Srv -->|"changed_ops"| Shard["term shard (TermOps)"]
        Srv -->|"SetPath, Set label, Snarf, SetStatus"| Props["Proposals"]
    end
    Shard -->|"Entries over the attach protocol"| Client["apex-ui Node state.terms"]
    Client --> Paint["TermElement paints the grid"]
    Client -->|"TermKey, TermResize, TermScroll, ..."| Srv
```

Each terminal has three threads of control. The **pty thread** (`EventLoop::run`) reads the master fd and feeds the parser. A forwarding thread started in `Server::new` moves `(TermId, TermEvent)` pairs into the single server event channel as `ServerEvent::Term` ([crates/apex-server/src/lib.rs:165-181](crates/apex-server/src/lib.rs#L165-L181)). The **daemon's state thread** calls `Server::pump`, which reads the screen under the `Terminal` mutex and appends ops. The `Terminal` is shared between the pty thread and the server as `Arc<Mutex<Terminal>>`. The pty thread holds the lock while it writes bytes into the parser, and the server holds it while it snapshots.

Sources: [crates/apex-server/src/term.rs:1-43](crates/apex-server/src/term.rs#L1-L43), [crates/apex-server/src/term_loop.rs:1-9](crates/apex-server/src/term_loop.rs#L1-L9), [crates/apex-server/src/lib.rs:165-181](crates/apex-server/src/lib.rs#L165-L181), [crates/apex-server/src/daemon.rs:695-715](crates/apex-server/src/daemon.rs#L695-L715)

## The pty and the child (`pty.rs`)

libghostty-vt opens no pty and starts no threads, so apex does both itself, following alacritty's `tty` module. `Pty::spawn` works in this order:

1. It calls `notify_ready()` first. On macOS, a fork that happens while another thread is setting up libnotify can leave the child half-initialised, and the child is then killed by SIGKILL before exec. Registering and cancelling a notification once, under a `Once`, makes sure setup is finished before any fork. On other platforms the function is a no-op ([crates/apex-server/src/pty.rs:135-162](crates/apex-server/src/pty.rs#L135-L162)).
2. It opens a pty with `rustix_openpty`, makes the master non-blocking (the loop polls and drains it), and sets the window size with `TIOCSWINSZ`. The size includes pixels at 8×16 per cell, which matches `CELL_W`/`CELL_H` in `term.rs`.
3. It spawns the program with the slave as stdin, stdout and stderr, and removes `XDG_ACTIVATION_TOKEN` and `DESKTOP_STARTUP_ID` from the environment. In `pre_exec` the child calls `setsid()`, takes the slave as its controlling terminal with `TIOCSCTTY`, and resets SIGCHLD, SIGHUP, SIGINT, SIGQUIT, SIGTERM and SIGPIPE to their defaults so that job control and ^C reach the shell.
4. It drops the parent's copy of the slave, so the slave is closed once the child closes it.

`Pty::exit` polls `try_wait` and caches the status. A death by signal is reported as `128 + signal`, the way a shell reports it. `hangup` kills and reaps the child, which is what closing the window does.

| Function | Role |
|---|---|
| `Pty::spawn(opts, cols, rows)` | Open the pty and start the program in its own session |
| `read` / `write` | Raw `libc::read`/`write` on the master; `Ok(0)` at EOF |
| `resize` | `TIOCSWINSZ` |
| `exit` / `hangup` | Exit status once ended / kill and wait |
| `setup_env` | Sets `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=apex`, `TERM_FEATURES=T3UBCwHP` in the process environment |
| `shell_path(shell)` | The `Newterm.shell` setting, else `$SHELL`, else `/bin/sh` |

Sources: [crates/apex-server/src/pty.rs:17-132](crates/apex-server/src/pty.rs#L17-L132), [crates/apex-server/src/pty.rs:177-211](crates/apex-server/src/pty.rs#L177-L211)

## libghostty-vt through `ghostty-vt-sys`

### Why a C shim

The VT library's API uses C enums, sized structs and tagged unions, and it is not yet stable. `shim.c` compiles against `<ghostty/vt.h>`, so those types are read from the real headers at compile time instead of being copied into Rust by hand. The shim walks the render state's rows and cells and returns exactly what the term shard needs: an `ApexCell` with a character, foreground, background, flags and link index. The Rust side (`lib.rs`) declares about fifteen `apex_vt_*` functions and wraps them in a safe `Terminal`.

```rust
#[repr(C)]
pub struct Cell { pub ch: u32, pub fg: u32, pub bg: u32, pub flags: u8, pub link: u16 }

pub struct Terminal { vt: *mut ApexVt, cells: Vec<Cell>, cols: u16, rows: u16 }
unsafe impl Send for Terminal {}
```

`Terminal` is `Send` because the library keeps no global state and starts no threads. Every call takes the handle.

### What the shim exposes

| C function | Rust wrapper | What it does |
|---|---|---|
| `apex_vt_new` / `apex_vt_free` | `Terminal::new`, `Drop` | Create the terminal, render state and row/cell iterators; set the scrollback limit and the callbacks |
| `apex_vt_write` | `write` | Feed bytes to the parser; afterwards, if the title callback fired, read the title and queue a title event |
| `apex_vt_resize`, `apex_vt_scroll`, `apex_vt_scroll_bottom` | `resize`, `scroll`, `scroll_to_bottom` | Resize the grid and move the viewport through the history |
| `apex_vt_snapshot` | `screen()` | Fill `cols*rows` cells, the cursor, the viewport's `top` line and the link table |
| `apex_vt_link` | (inside `screen()`) | URI of a 1-based link index, valid until the next snapshot |
| `apex_vt_size` | `size()` | `(scrollback rows, total rows, at_bottom)` |
| `apex_vt_text` | `text(from, to)` | Plain text between two screen points, wrapped lines joined; returns `-len` if the buffer is too small |
| `apex_vt_mode` | `mode(Mode)` | DECCKM, bracketed paste, focus events, alternate screen, any mouse mode, SGR mouse, alternate scroll |
| `apex_vt_set_colors` | `set_colors` | Default fg/bg and a 256-entry palette (the 16 given, plus the xterm cube and grey ramp) |
| `apex_vt_next_event` | `events()` | Pop queued events |

`Terminal::screen` calls the snapshot up to twice. If the program resized the grid itself (DECCOLM), the shim returns `-1`, and the wrapper grows its buffer and asks again ([crates/ghostty-vt-sys/src/lib.rs:186-213](crates/ghostty-vt-sys/src/lib.rs#L186-L213)).

### Colour packing

The shim packs colours the way `apex_core::Cell` documents them:

| Top byte | Meaning |
|---|---|
| `0x00` (whole value 0) | Theme default: ink for `fg`, no background for `bg` |
| `0xff` | An exact RGB colour the program named, including palette indices 16–255, which are resolved through the palette |
| `0xfe` | One of the 16 ANSI colours by index, left for the client's theme to colour |
| `0xfd` | The theme's own ink (`…00`) or paper (`…01`); appears where a cell is inverse and a default colour swaps sides |

`pack_color` keeps indices below 16 symbolic and resolves everything else. Three details in `apex_vt_snapshot` matter for full-screen programs:

- **Background-only cells.** An erase while a background is set leaves cells whose content tag is `BG_COLOR_PALETTE` or `BG_COLOR_RGB`. Their colour is stored in the cell, not in its style, so the shim reads it from the cell. Otherwise the colour would show only under text.
- **Inverse video.** Inverse swaps fg and bg, and a default side becomes `APEX_DEFAULT_FG`/`APEX_DEFAULT_BG`.
- **Faint.** Faint text gets a fixed grey ink (`0xff777777`).

Wide-character spacer cells are skipped and left blank, and invisible text becomes a space.

### Hyperlinks and events

OSC 8 links are interned per snapshot: `link_of` looks up the cell's URI in `vt->links` and returns a 1-based index. The table is cleared at the start of each snapshot.

The library's callbacks push to a linked list of `ApexEvent`s:

| Event | Source |
|---|---|
| `WritePty` | Answers to queries such as DSR |
| `Bell` | BEL |
| `Clipboard` | OSC 52; the first content, decoded |
| `Progress` | OSC 9;4; the state byte and a percentage, or `0xff` for none |
| `Title` | Read after the write, because the title is only available once the callback has returned |

`apex_vt_next_event` hands out each event's bytes borrowed until the next call. It keeps the last event in a thread-local and frees it on the following call. `Terminal::events` copies the bytes out immediately.

Sources: [crates/ghostty-vt-sys/src/lib.rs:1-273](crates/ghostty-vt-sys/src/lib.rs#L1-L273), [crates/ghostty-vt-sys/src/shim.c:1-142](crates/ghostty-vt-sys/src/shim.c#L1-L142), [crates/ghostty-vt-sys/src/shim.c:146-196](crates/ghostty-vt-sys/src/shim.c#L146-L196), [crates/ghostty-vt-sys/src/shim.c:215-415](crates/ghostty-vt-sys/src/shim.c#L215-L415), [crates/ghostty-vt-sys/src/shim.c:427-502](crates/ghostty-vt-sys/src/shim.c#L427-L502), [crates/apex-core/src/entry.rs:287-304](crates/apex-core/src/entry.rs#L287-L304)

### Building the library

libghostty-vt is Zig, and its C API exists only on Ghostty's main branch. `build.rs` therefore pins a commit (`GHOSTTY_COMMIT`) and builds that commit with Zig 0.17:

```
zig build -Demit-lib-vt=true -Demit-xcframework=false -Doptimize=ReleaseFast --prefix <cache>
```

When cross-compiling, it adds `-Dtarget=<zig triple>`; `zig_target` maps cargo triples to Zig's. The source checkout and the built libraries live under `$XDG_CACHE_HOME/apex` or `~/.cache/apex`, keyed by commit and target, so the build happens once per commit and target. The shim is compiled with `cc`, and only the static archive is copied into `OUT_DIR`, so the linker cannot pick up a dylib instead.

| Variable | Effect |
|---|---|
| `APEX_GHOSTTY_SRC` | Build from this checkout instead of cloning |
| `APEX_GHOSTTY_LIB` | Use a prebuilt directory holding `lib/libghostty-vt.a` and `include`; nothing is fetched or built |
| `ZIG` | The Zig to use; otherwise `zig` on PATH, otherwise the newest `~/.local/zig-*-0.17*/zig` |

More on the build is in [Building, Testing and Packaging](build-and-test.md).

Sources: [crates/ghostty-vt-sys/build.rs:1-95](crates/ghostty-vt-sys/build.rs#L1-L95), [crates/ghostty-vt-sys/build.rs:137-164](crates/ghostty-vt-sys/build.rs#L137-L164)

## The pty event loop (`term_loop.rs`)

`EventLoop` owns the `Pty`, a clone of the `Arc<Mutex<Terminal>>`, an `mpsc` receiver of `Msg` (`Input`, `Resize`, `Shutdown`), a self-pipe `Waker`, and a `report` callback. `spawn` runs it on a thread named `pty`. `Notifier` is the sending half. Each send also writes a byte to the waker pipe, so a message interrupts the `poll` even when the pty has been silent for hours.

```mermaid
sequenceDiagram
    participant P as Program
    participant L as EventLoop (pty thread)
    participant T as Terminal (mutex)
    participant S as Server::pump
    L->>L: messages() drains Input, Resize, Shutdown
    L->>P: flush pending input (as much as the pty takes)
    L->>L: poll(pty POLLIN or POLLOUT, waker, 1s)
    P-->>L: bytes
    L->>L: scan() cuts out OSC ;label, 7, 7501, 133 and notes RIS and ED
    L->>T: write(bytes), events()
    T-->>L: WritePty answers, Title, Clipboard, Bell, Progress
    L->>P: answers written back
    L-->>S: Report as TermEvent (Name, Cwd, Mark, Status, Reset, Title, ..., Wakeup)
    S->>T: changed_ops() snapshot and diff
    S->>S: append TermOps to the term shard
```

Each turn of `run` does the following. It drains messages: `Resize` resizes the pty and the `Terminal` together, so the program never reads a size the screen does not have, and then reports a `Wakeup`. It flushes pending input. It polls the pty, with `POLLOUT` only when input is pending, together with the waker, using a one-second timeout. When the pty is readable it calls `read`. Once the child has exited, the loop does one more read to drain what the program wrote last, reports `Exit(status)`, and returns. A `Shutdown` message, sent by `TermHost`'s `Drop`, or a disconnected channel makes the loop hang up the child.

### The label scan

plan9port's `win` watches its shell's output for `ESC ] ; label BEL`, which is what its `label` and `awd` commands emit. apex does the same, and also takes OSC 7 (the working directory), OSC 133 (semantic prompt marks) and OSC 7501 (the Program Status Protocol). These sequences are for apex, not for the parser, so `scan` removes them from the stream before Ghostty sees it. It returns the bytes for the parser and a list of `(offset, Label)`:

| Sequence | `Label` |
|---|---|
| `ESC ] ; text` | `Name(text)` |
| `ESC ] 7; url` | `Cwd(url)` |
| `ESC ] 7501; body` | `Status(body)`, the raw body, parsed later |
| `ESC ] 133; K[;status]` | `Mark(K, status)` |
| `ESC c` (RIS) | `Reset`; the two bytes still go on to the parser, so the terminal resets as ever |
| `CSI J`, `CSI 1 J`, `CSI 2 J` (ED) | `Erase(Below, Above, All)`, where the bytes begin; they go on to the parser too |

Every other OSC passes through untouched. An OSC ends at BEL or `ESC \`, and an ESC followed by anything else aborts it. An unterminated OSC of up to `MAX_LABEL` (4096) bytes is held in `carry`, so a label split across reads is still one label. A lone trailing ESC is also carried. Each label records the offset where it fell in the output.

`feed` uses those offsets for OSC 133. It writes bytes into the terminal only up to each mark, then has the terminal follow the place the cursor is at (`Terminal::track`, a tracked grid reference of Ghostty's) and gives the place's number in `Report::Mark`; a `B` mark, the prompt's end, is `Report::Input`. That way a mark refers to the line where the prompt actually is, and goes on doing so ("The rows of a mark", below). It stops before an erasing as well, and reports the followed places that are in what goes (`Report::Erased`). Parser events are collected; `WritePty` answers are written back to the pty, and the rest become reports. A `Wakeup` follows any read that returned data.

OSC 7501 has a query form (`?`). When `read` sees a `Status` label that `apex_core::status::is_query` accepts, it adds `ESC ] 7501 ; ? ESC \` to the answers. It does so in the order the program asked, ahead of the terminal's own answers, so a device-attributes query sent after it tells the program, by coming first, that the protocol is there. Other `Status` labels, and `Name`, `Cwd` and `Reset`, are reported as `Report::Label`.

Sources: [crates/apex-server/src/term_loop.rs:20-128](crates/apex-server/src/term_loop.rs#L20-L128), [crates/apex-server/src/term_loop.rs:131-161](crates/apex-server/src/term_loop.rs#L131-L161), [crates/apex-server/src/term_loop.rs:250-392](crates/apex-server/src/term_loop.rs#L250-L392)

## The rows of a mark (`marks.rs`)

A `PromptMark` says history rows, and a row's number does not stay its own: the history is pruned from the top, `CSI 3 J` empties it, a resize wraps the lines anew. So `TermHost::marks` (`Marks`) keeps each mark's places, and `settle` reads the rows from them at every publish; `say_marks` appends `Marks` when they are other than the session has. A mark whose rows are gone is dropped. One whose prompt went off the top with its output still coming, or still kept, starts at row 0.

A program also erases the screen and draws on the same rows again, which moves nothing. What an erasing took comes in its turn among the marks (`TermEvent::Erased`):

- a command that was over, and whose prompt was erased, is dropped;
- the prompt that waits (^L, after which zsh draws it again with no new `A`) and the command that is running (`watch`, or `clear` itself) are moved to the first row erased, where what comes next is drawn;
- a command whose prompt was above the erasing ends where it began.

An `A` at or above the rows of commands before it drops those, since the prompt is drawn over them: this is how `clear` goes once it is done. Erasing on the alternate screen takes nothing. With a dropped command go the hits in what it printed (`TermOp::Hits`).

Rows drawn over with no erasing first (the cursor taken home and each line written again) are not noticed, until a prompt comes at or above them.

While a program has the alternate screen, whose rows are its own, the marks are no places on it: the client draws none and goes by none (`Term::alt`), and the host gives none to an address (`TermHost::marks_here`). They are still the window's commands, in lists and on its card.

## Prompt marks by default (`shellmarks.rs`)

A terminal's commands are its outline, and the daemon is the provider. The marks stay what is replicated (`Term::marks`); `apex_core::outline::of_marks` is the one place a mark becomes an `OutlineItem` (a mark with nothing run at it is no entry; `at` and `output` are history rows; the id is `PromptMark::seq`), and `Node::outline(w)` returns that for a terminal's window. Every reader goes through it: the lane, the lists, ⌘↑/⌘↓, the card's last command, a command's dot, the failed rows in the gutter, the finder, and `Server::term_sections`, which uses the same conversion on the host's marks and then takes each row to its offset in the text (`TermHost::body_offsets`).

The outline of a terminal's commands (its marks down the scrollbar, where a failed command is a diamond, and the lists the pointer brings out there), ⌘↑/⌘↓, copying a command's output, the "last command" on a window's card, running a command again and the mark beside one that failed all come from OSC 133 marks, which a shell does not emit on its own (fish from 4.0 does, and apex's rc). `TermHost::spawn` therefore calls `shellmarks::arrange` for the shell it is about to start, unless the session's `Newterm.marks` setting is `off`. Nothing of the user's is written; apex's files live in `~/.apex/marks`, rewritten only when their text differs.

| Shell | How it is reached | What stays the user's |
|---|---|---|
| zsh | `ZDOTDIR` is `~/.apex/marks/zsh`, whose `.zshenv` puts `ZDOTDIR` back as it was (`APEX_ZDOTDIR` carries it, or it is unset), sources the user's `.zshenv`, then installs the marks | every startup file, read from where it always was |
| bash | `PROMPT_COMMAND` is `${__apex_prompt:-. ~/.apex/marks/marks.bash}`, then what it was, then `${__apex_armed:-:}`: the file is sourced at the first prompt and sets the two variables to its functions | a startup file that sets `PROMPT_COMMAND` anew loses the marks; one that adds to it keeps them |
| fish | started with `-C 'test -r FILE; and source FILE'`, run after its configuration; the file does nothing from fish 4.0 on | everything |
| rc | nothing: its `rcmain` marks | |

Each snippet acts only in an apex terminal (`TERM_PROGRAM`), once (`__apex_marks`), and decides at the first prompt, when the user's files have been read. It stands down where something marks prompts already, so no command is marked twice: in zsh a `PS1` or a `precmd` function whose text has `133;A`, or `POWERLEVEL9K_TERM_SHELL_INTEGRATION=true`; in bash a `PS1`, `PROMPT_COMMAND` or any function with `133;A`; in fish a prompt function or an event handler with it. bash marks a command through `PS0` from 4.4 on. An older bash has only a `DEBUG` trap for that, armed by the last word of `PROMPT_COMMAND` so that the prompt's own commands are not taken for the one typed, and stands down if a `DEBUG` trap is already set.

The marks carry the command (`C;cmdline_url=`, percent-encoded) and the directory (OSC 7). `apex shell-integration zsh|bash|fish` prints the same snippets for a shell the session does not start, such as one reached by ssh. The module's tests run real zsh and bash where they are installed: marks for each command, the user's `.zshenv` read and `ZDOTDIR` restored, and the stand-down cases.

## `TermHost`: one hosted terminal (`term.rs`)

`TermHost::spawn` ([crates/apex-server/src/term.rs:276-335](crates/apex-server/src/term.rs#L276-L335)) sets up one terminal:

- It starts the shell as a **login shell**: `-l`, or `-l -c CMD` for `Newterm cmd`.
- The environment holds the `TERM*` variables listed above plus `extra`, which is the session environment and `winid`.
- It creates a `Terminal` with `scrollback` lines; the `Newterm.scrollback` setting defaults to 10000.
- Its `report` closure maps each `Report` to a `TermEvent` and sends it on the server's channel.

The mapping is mostly one to one: `Name`, `Cwd`, `Mark`, `Title`, `Clipboard`, `Bell`, `Wakeup` and `Exit` keep their meaning, and `Label::Reset` becomes `TermEvent::Reset`. A `Label::Status` body is parsed with `apex_core::status::parse`, and a body that does not parse is dropped here, so only a `TermEvent::Status(report)` reaches the server. A `Progress` report becomes `Working(true, …)` only for the states `At` and `Unknown`. Failed, paused or removed all mean "no longer working".

The host also records what it needs for `ps`/`kill`: the pid, the name (the command's or the shell's), the command line and the start time. It keeps `dir` (where B2/B3 resolve names; updated from OSC 7 only when the path is a directory), `cwd` and `title` as reported, `initial_dir` and `label`, the working/progress state, the prompt marks, and the Program Status state: `status` (the `Records`), `status_heard`, `status_marked` and `status_said`.

| Method | Behaviour |
|---|---|
| `write` | Queue bytes via the `Notifier` |
| `resize` | Ignored if unchanged; otherwise `Msg::Resize` |
| `key(&TermKey)` | `encode_key` with the current DECCKM mode |
| `paste` | Bracketed (`ESC[200~ … ESC[201~`) if the program asked; otherwise newlines become CR |
| `type_in` | Newlines become CR and nothing is bracketed, so the text runs (`Send`, B2) |
| `focus(on)` | `CSI I` / `CSI O` if DECSET 1004 is on |
| `wheel(delta, at)` | With mouse reporting on: SGR or X10 wheel buttons 64/65, one per line. On the alternate screen with alternate scroll: up/down arrows. Otherwise `false`, meaning the display scrolls instead |
| `page(delta)` | On the alternate screen only, a scrollbar click sends one PageUp/PageDown |
| `text(p0, p1)` | Text between `(col, history line)` positions with the end exclusive, clamped to the screen |
| `body()` | The terminal read as a buffer is: all it has shown that is kept, scrollback and then screen, one line per line of the terminal (a wrapped line joined, as a copy joins it), blanks at a line's end and blank lines after the last dropped, every line ended by a newline. Lines count from the top of the scrollback that is kept, so a line's number drifts as scrollback is trimmed |
| `find(needle, from, reverse)` | Look over history and screen, wrapping, using `apex_core::text::find_match` row by row; scrolls the viewport so the match sits a third of the way down if it is out of view |
| `clear_history` | Writes `ESC[3J` into the parser |
| `set_colors` | Passes a client's `TermColors` to the parser if they changed |

### Key encoding

`encode_key` produces xterm sequences with **Option as Meta**: ESC followed by the unmodified key, so opt-b sends `ESC b` and not the `∫` the macOS option layer composes. Opt-left/right send `ESC b`/`ESC f`, Terminal.app's defaults and what shells bind, instead of xterm's modified arrows. Other modified cursor and editing keys use xterm's `CSI 1;m X` or `CSI n;m ~` forms, where `m = 1 + shift + 2·alt + 4·ctrl`. Unmodified arrows honour application cursor mode (`ESC O A`). Control letters map to `c & 0x1f`, and the usual punctuation aliases cover `^[ ^\ ^] ^^ ^_ ^? ^@`. Shift-Tab is `ESC[Z` and F1–F4 are SS3. The unit tests in `key_tests` pin these down.

Sources: [crates/apex-server/src/term.rs:17-43](crates/apex-server/src/term.rs#L17-L43), [crates/apex-server/src/term.rs:197-335](crates/apex-server/src/term.rs#L197-L335), [crates/apex-server/src/term.rs:337-658](crates/apex-server/src/term.rs#L337-L658)

## From screen to the term shard

### The ops and the state

A terminal's shard is **pinned to the daemon**, which is the only replica that can see the pty. `Server::new_term` creates `Shard::Term(id)`, appends `TermOp::Create { cols: 80, rows: 24 }`, and proposes a `TermWindow` for a leader to open (`Node::open_term_window`). The shell itself is not started yet. It is recorded as a `PendingTerm`, and `spawn_pending` starts it once the window appears in the state, with `winid` set in its environment as acme's win does. When it starts, the server also queues a `MetaOp::ProcStart` for the shell (kind `ProcKind::Term`, origin the window), which is how it shows in `ps` and can be killed; the matching `ProcExit` is queued when the terminal reports `Exit`. If the client sends a size before the shell starts, the size is stored in the pending entry and the shell starts at that size (a `Resize` op follows if it is not 80×24). If spawning fails, the server appends `Exit { status: 1 }` and writes the error to `+Errors`.

| `TermOp` | Applied to `state::Term` |
|---|---|
| `Create { cols, rows }` | New blank grid |
| `Rows { first, rows }` | Replace viewport rows starting at `first` |
| `Links { links }` | The OSC 8 URIs that cells index |
| `Cursor { col, row, visible }` | Cursor position and visibility |
| `Resize { cols, rows }` | Grid resized, padded with blanks |
| `View { top, total }` | History line of the viewport's first row; rows in history plus screen |
| `Progress { going, at }` | Whether the program's work goes on, and how far |
| `Marks { marks }` | All OSC 133 `PromptMark`s (prompt, output, end, exit, and `seq`, the command's number since the terminal began) |
| `Screen { alt }` | Whether the alternate screen is active |
| `Status { records }` | Every OSC 7501 record, as they now stand (`Term::status`) |
| `Exit { status }` | The program ended |

### Publishing only what changed

The pty wakes often, so the shard must grow with the output, not with the number of wakeups. `publish_term` calls `TermHost::changed_ops`. That function takes a full `snapshot_ops` (`View`, `Links`, all `Rows`, `Cursor`, `Screen`) and compares it with the last `Published` snapshot. If the shape is the same, it emits only a `View` if top or total moved, `Links` if they differ, one `Rows` op per **run of consecutive differing rows**, `Cursor` if it moved, and `Screen` if alt changed. On the first publish, or after a resize, it emits everything. Nothing is appended when nothing changed. `Progress`, `Marks` and `Status` are not part of the snapshot: `pump` appends them itself when the events that carry them change something.

### Resizing while scrolled back

`term_resize` resizes immediately only when the terminal is at the bottom. If the user has scrolled back into the history, the new size is kept in `held_size` and applied by the next `publish_term` after the view returns to the bottom. The reason is that a resize makes a program redraw, and a coding agent's redraw can clear the scrollback, which would move the text the user is reading. Keys, typing and pastes call `scroll_to_bottom` first, so input always goes to the live screen.

Sources: [crates/apex-server/src/lib.rs:364-442](crates/apex-server/src/lib.rs#L364-L442), [crates/apex-server/src/lib.rs:444-519](crates/apex-server/src/lib.rs#L444-L519), [crates/apex-server/src/term.rs:692-800](crates/apex-server/src/term.rs#L692-L800), [crates/apex-core/src/entry.rs:306-336](crates/apex-core/src/entry.rs#L306-L336), [crates/apex-core/src/state.rs:751](crates/apex-core/src/state.rs#L751), [crates/apex-core/src/node.rs:616](crates/apex-core/src/node.rs#L616)

## What the program says: titles, directories, clipboard, progress, status

`Server::pump` handles each `TermEvent`, and then always calls `publish_term`. It also gives every terminal the current client colours on each pump; it does this first.

| Event | Effect |
|---|---|
| `Wakeup`, `Bell` | Nothing beyond the publish |
| `Title(t)` (OSC 0/2) and `Name(t)` (`ESC ] ; t BEL`) | `h.title = Some(t)` |
| `Cwd(s)` (OSC 7) | `cwd_path` parses a `file://host/path` URL (percent-decoded) or a bare path, expanding `~` and `~/` to `$HOME`; sets `cwd`, and also `dir` if the path is a directory |
| `Clipboard(text)` (OSC 52) | Non-empty text goes into the snarf buffer via `Proposal::Snarf`, and into `clips`, which the daemon sends as `ServerMsg::Clipboard` to every UI on the session |
| `Working(on, at)` (OSC 9;4) | Only while no OSC 7501 report has been heard (`!status_heard`). On change: append `TermOp::Progress`, and propose `SetStatus` on the window: a `Working` status with that progress, or, when work stops, none (taken away only if it is the server's own) |
| `Status(report)` (OSC 7501) | Sets `status_heard`, applies the report to the host's `Records`, and if anything changed publishes the records and updates the window (below) |
| `Reset` (RIS) | Clears `status_heard`, so OSC 9;4 is heard again, and empties the records |
| `Erased(places)` | The marks in what was erased go, or are moved (`marks.rs`) |
| `Mark(kind, place, exit)` (OSC 133) | `A` settles the records (working and blocked ones go) and starts a mark (the list is capped at the latest 1000), `C` sets its output line and the command: what the shell said (`cmdline_url=`, `cmdline=`), else the text from where a `B` mark (`Input`) said the prompt ended, else the prompt's line with the prompt cut off by its look (`command_read`, which titles `$ echo a > b` as `b`); `D` sets its end and exit once; append `Marks` when the list changed |
| `Exit(status)` | Settle the records, queue the process exit for `ps`, clear any working state (and the window's status if it was the server's), append `TermOp::Exit` |

OSC 7501 takes over from OSC 9;4. Once a program in the terminal has spoken the Program Status Protocol, the terminal stops listening to progress reports, because the spec says a report of that kind would undo one of this. A full reset puts that back. The protocol's records, limits and life rules are in `crates/apex-core/src/status.rs` and described on [Program Status Protocol (OSC 7501)](program-status.md).

### The window's status from status records

A window carries an optional `WindowStatus` (state, kind, progress, message, who said it, and since when), set in the log by `Proposal::SetStatus` ([crates/apex-core/src/state.rs:95-110](crates/apex-core/src/state.rs#L95-L110), [crates/apex-server/src/proposal.rs:264-267](crates/apex-server/src/proposal.rs#L264-L267)). A terminal's status is stamped `by: SERVER`, so it lasts as long as the session. A tool's status on the same window is not taken away by the terminal (`terms_status` only clears a status whose `by` is `SERVER`).

When the records change, `status_marks` ([crates/apex-server/src/lib.rs:1975-1999](crates/apex-server/src/lib.rs#L1975-L1999)) appends `TermOp::Status { records }` to the shard (the records sorted by id), so every client can see them in `state.terms[id].status`. It then reduces them with `apex_core::status::summary` and `top`, ranking blocked, error, done, working, idle. Two things follow:

- If the "at work" flag or the progress changed (`status_marked`), it appends `TermOp::Progress`, so the terminal's bar fills as far as the program says.
- If the most pressing record's state, kind, progress or message (`status::said`, the first line of its message or title) differs from the last one (`status_said`), it proposes `SetStatus` on the window. The window's pill and sidebar line show it (see [Sessions, Tabs and Window Chrome](client-chrome.md)).

`status_marks` does not raise notifications itself. A window's notification follows its status, whoever set it: `Server::status_flags` ([crates/apex-server/src/lib.rs:576-610](crates/apex-server/src/lib.rs#L576-L610)) watches every window whose status is `Done`, `Blocked` or `Error`, and when a window comes to one of those (or changes from one to another) it raises a notification in the name of whoever said the status (`log.notify`, with `Proposal::Notice`). When the status no longer asks for the user, it lowers the notification (`log.unnotify`). A terminal's `SERVER` status is handled the same way as a tool's.

### Window naming: `DIR/-TITLE`

A terminal window carries a `path` and a `label`, and its tag reads as acme's win names it: the directory, then the label. `term::place` computes the pair:

```rust
pub fn place(cwd: Option<&Path>, title: Option<&str>, initial_dir: &Path, initial_label: &str) -> (String, String)
```

The **path** is the OSC 7 directory once one has been reported, and after that nothing else ever sets it. Until then it is the directory the terminal started in. It always ends with a slash. The **label** is the title (an xterm title or a plan9port label), trimmed only at its ends. A coding agent's title, spinner and bars included, is kept as written. Without a title, the label is the starting label: the command's name for `Newterm cmd`, otherwise `sysname()` (`$sysname`, else the hostname up to the first dot, else `gnot`, as in win.c).

`pump` computes `window_place()` before and after each event. If the path changed it proposes `SetPath`, and if the label changed it proposes `Set` (the key `label`). So `apex label TEXT` and `apex awd`, which only write these escape sequences to their terminal (see [The apex Command](cli.md)), rename the window through this path.

`crates/apex-cli/README.md` says that with no directory reported the name is `-TITLE`. The code instead falls back to the starting directory, as the `name_tests` test checks.

Sources: [crates/apex-server/src/lib.rs:576-610](crates/apex-server/src/lib.rs#L576-L610), [crates/apex-server/src/lib.rs:635-786](crates/apex-server/src/lib.rs#L635-L786), [crates/apex-server/src/lib.rs:1969-2014](crates/apex-server/src/lib.rs#L1969-L2014), [crates/apex-core/src/status.rs:331-369](crates/apex-core/src/status.rs#L331-L369), [crates/apex-core/src/state.rs:95-110](crates/apex-core/src/state.rs#L95-L110), [crates/apex-server/src/term.rs:59-143](crates/apex-server/src/term.rs#L59-L143), [crates/apex-cli/README.md:58-70](crates/apex-cli/README.md#L58-L70)

## Client messages

The client never writes to a term shard. It sends these `ClientMsg`s, which the daemon routes to `Server` methods ([crates/apex-server/src/daemon.rs:695-715](crates/apex-server/src/daemon.rs#L695-L715)):

| Message | Server method |
|---|---|
| `TermKey { term, key: TermKey }` | `term_key`; a `TermKey` is a gpui-style key name, its text, and shift/control/alt |
| `TermPaste`, `TermType` | `term_paste`, `term_type` |
| `TermResize` | `term_resize`, sent from the client's prepaint when the cell grid size changes |
| `TermScroll { delta, at }` | `term_wheel`: with a cell, the wheel; without one, the scrollbar |
| `TermText`, `TermRead` | Text of a selection (answered with a `Snarf` proposal) or of history lines |
| `TermFind` | Look in the terminal; answered by `TermFound` |
| `TermEdit { window, program, dot, addr }` | `term_edit`: an Edit program that only reads, or marks (`k`), run over the terminal's `body()` from `dot` (the sender's selection, or the end); answered by `TermEdited` with what it printed, or why it was refused. With `addr` it is the client's `Addr` in a terminal, `term_addr`: the selection marked where it is no command's, and then what `=@` prints |
| `TermFocus`, `TermClear` | Focus reports; `Clear` drops the scrollback and the marks |
| `ClientConfig { term: TermColors }` | From a UI only: the ink, paper and 16 ANSI colours that OSC 4/10/11 queries are answered from |

Sources: [crates/apex-server/src/proto.rs:28-37](crates/apex-server/src/proto.rs#L28-L37), [crates/apex-server/src/proto.rs:79-113](crates/apex-server/src/proto.rs#L79-L113), [crates/apex-server/src/proto.rs:338-340](crates/apex-server/src/proto.rs#L338-L340), [crates/apex-server/src/daemon.rs:695-715](crates/apex-server/src/daemon.rs#L695-L715)

## A terminal is a buffer that refuses writes

A terminal's text is read through the paths a text buffer's is (DESIGN.md "Names"), and the reading is done by the daemon, which has the scrollback; a replica has only the screen.

`Server::term_edit(view, window, program, dot)` runs an Edit program over `TermHost::body()`. It first lists the program's commands (`apex_edit::commands`) and refuses the whole program, before anything runs, unless every one is in `TERM_READS`: a bare address, `p`, `=`, `x`, `y`, `g`, `v` and a `{}` block of them, and `k`, which marks and writes no text (below). Anything else (`a c i d s m t u`, `< | >`, `e r w f`, `B D`) gets the one error `Edit: a terminal is read, not written`. Dot is the end of the text unless the asker sends one, because a terminal's selection belongs to each client and is not in the session; so `/re/` wraps to the first match and `-/re/` finds the last. A client that has a selection sends it as two `(column, history line)` places, which `TermHost::body_places` turns into offsets in the text. `=` names the text by the window's reference name, `%N`.

The terminal's sections are its commands (`Server::term_sections`). Each prompt mark that became a command (it has a command line or a start time) is a section from its prompt's line to the next command's prompt, or to the text's end, so the last command includes the prompt waiting after it. Marks count history rows and the text joins wrapped rows, so each mark goes through `TermHost::body_offsets` (`lines_of_rows` walks the rows once, asking which wrapped). A section's id is `PromptMark::seq`: `TermHost::commands` counts the commands run since the terminal began, and a mark takes the next number when its `C` arrives. The number stays the command's own when scrollback is trimmed, when the list of marks is capped, and through `Clear`. It does not survive a restart, where the terminal is a new one under a new window id and what it showed is restored as text with no marks. So `%12:@34` is the thirty-fourth command run in window 12, `$@` the last, and `=@` with no selection prints `%12:@N` for the last.

### Marks in a terminal

A terminal takes `k`, though it takes no write: a mark changes nothing a reader of the terminal sees (`TERM_READS` has `k`; DESIGN.md "Names", its marks). `apex edit %12 '/error/ k err'` marks a match, `apex text read "%12:'err"` reads it back after more has been printed, `apex edit %12 "='"` lists the marks, and B3 or `apex plumb` on `%12:'err` scrolls to it.

The session's state has a terminal's rows and no text, so a terminal's marks are its host's: `TermHost::named`, a `TermMark` each. A mark is the two places it runs between, `(column, history line)` as a client's selection is said, converted from offsets in `body()` by `places_of` and back by `body_places`, the mapping the sections use. `term_sections` hands the marks that are still there to every evaluation (`body_marks`), and `term_edit` does what a program's `k`s say (`set_mark`, `clear_mark`).

Rows are numbered from the oldest kept, and once the scrollback is full it is pruned from that end, a page at a time, with nothing to say by how much. A mark therefore also keeps the whole lines it was on as they read when it was set (`TermMark::lines`), and `body_marks` gives only the marks whose rows still read so. One whose rows were pruned, or moved up by pruning above them, or drawn over by a program on the screen, is left out, and the address then says `no mark 'err`. It is not looked for elsewhere: the same line may well be printed twice. With the default 10000 lines of scrollback a mark outlives that much output below it. `Clear` renumbers the rows too, and the marks are lost with it. A restored terminal is a new one and has none.

`Addr` (⌘⇧C) in a terminal is `Server::term_addr`: a click (a caret) or no selection is a command, as before; a sweep that is exactly no command and no mark is marked `m1`, `m2`, … by the host's own count (`TermHost::minted`), and the reference copied is `%12:'m1`. The same sweep again is the same mark. The cap is a buffer's (256, the oldest of apex's going first).

Three things reach it:

- `Edit PROGRAM` as a word in a terminal's window. `Node::resolve_in` sends `Edit` in a window whose body is `Body::Term` to the server whatever the program is, and `perform` prints the output to `+Errors`, as any Edit's printing goes.
- `ClientMsg::TermEdit`, answered at once with `TermEdited`; `Remote::term_edit` is the blocking call.
- The CLI, through that message: `apex text read %T` is the program `,p`, `-addr=A` or a reference's address is `Ap`, and `apex edit %T PROGRAM` prints what the program prints. `apex sel %T` prints where the text ends, and `apex sel %T:ADDR` the offsets the address means (`ADDR=#`), setting nothing.

Going to an address in a terminal (B3 or `apex plumb` on `%T:@34`) is done by the host too: `Server::term_show` evaluates the address, finds the history row its first line is on (`TermHost::row_of_line`) and scrolls that row to the top unless it is on screen, waking the server to publish. Nothing is selected. An address the terminal does not have (`no section @99`) is refused and said, and the window is not gone to.

## Painting the grid (`term_element.rs`)

`TermElement` is a gpui `Element` that fills the rectangle the tiling gives it. In **prepaint** it does the following:

1. It measures the monospace cell width by shaping `"M"`, and derives `cols` and `rows` from the bounds. It calls `acme.term_resize`, which is how a window's size reaches the daemon.
2. It reads `node.state.terms[term]`. For each cell it resolves colours with `color_rgb`: `0xfe` maps to `theme.ansi[i]`, `0xfd` to the theme's text or body background, and anything else is RGB.
3. If contrast correction is on, it corrects the ink of every cell that has a colour of its own (`fg != 0 || bg != 0`); see below.
4. It overlays highlights. A B2/B3 sweep in the button's colour (`term_hl`) wins over the selection (`term_sel`, acme's yellow `body_sel`). Where neither applies, the fading "what B2 just ran" blend (`term_ran`) is drawn.
5. It builds a `RowDraw` per row. Background runs are merged per colour. Text runs are split by ink and bold. Each byte maps to its column, and underline stretches cover underlined cells and OSC 8 links.
6. It collects prompt marks with a non-zero exit that are in view, the cursor, and the scrollbar's state (in use or not, the outline's marks from `Acme::lane_marks` and the stop chosen from it, and the row a Look last found, for its tick).

In **paint**, each row is shaped as a single line, so font fallback still works. Glyphs are then placed **cell by cell** at `origin.x + cell_w * col`, so a glyph wider than a cell, such as a Nerd Font icon or a CJK ideograph, cannot push the rest of the row along. Emoji are painted with `paint_emoji`.

On top of the text the element draws:

- a red gutter mark beside failed commands' prompts;
- the cursor: the accent caret, blinking and optionally gliding, when keys go to this terminal; a thin, quiet caret otherwise; with blinking off, the keys' a thin line that glows (`theme::caret_glow`; the glow painted in the rows' layer, under the glyphs) or, that off, a line with a dot at its head, over the ascenders, and as much longer under the row (`pin`, `Stand::still`); a hollow box once the program has exited;
- the scrollbar (`lane::paint_lane`), which measures `top` and `rows` against `total`: a track and a bar, as a text's. Only the match a Look last found is a tick there, since the host does the search and reports one place.

The element does not read the OSC 7501 records. Their effect on the screen comes through the window's status: its pill, which fills as far as the work says it has got (OSC 9;4's too; no bar is drawn over the terminal's text), its handle and its notification (see [Sessions, Tabs and Window Chrome](client-chrome.md)).

Finally it stores a `TermLayout` (bounds, origin, cell width, line height, row text) in `acme.term_layouts`. Mouse handling uses that layout to map points to cells (`cell_at`), as described in [Mouse, Keyboard and Look](client-input.md).

Sources: [crates/apex-client/src/term_element.rs:15-238](crates/apex-client/src/term_element.rs#L15-L238), [crates/apex-client/src/term_element.rs:240-362](crates/apex-client/src/term_element.rs#L240-L362), [crates/apex-client/src/theme.rs:496-499](crates/apex-client/src/theme.rs#L496-L499)

## Contrast correction (`contrast.rs`)

Programs pick colours for a dark terminal and name them outright. On light paper, `ls` then shows pale yellow, and the reverse happens on dark paper. `contrast::correct(fg, bg, theme)` checks each ink against the paper behind it and, where the pair does not read, moves **only the ink's lightness** until it does:

```mermaid
flowchart TD
    A["correct(fg, bg, theme)"] --> C{"cached?"}
    C -->|yes| R["cached ink"]
    C -->|no| L{"legible: WCAG 4.5 for normal and deuteranope?"}
    L -->|yes| F["fg unchanged"]
    L -->|no| H["Oklch of fg; hue pulled halfway to the nearest theme hue within 0.7 rad"]
    H --> E["end = black or white, whichever reads better on bg"]
    E --> X{"does the end read?"}
    X -->|no| M["ink at the end: as far as the hue goes"]
    X -->|yes| B["bisect lightness to the edge of reading"]
    B --> MI["mirror past the edge by half the original shortfall"]
    MI --> O["pack in 8 bits, check again, else the edge"]
```

Details of the algorithm:

- "Reads" means a WCAG contrast ratio of at least 4.5. The check runs twice, once for a normal viewer and once through the Machado–Oliveira–Fernandes deuteranopia matrix, and the worse result counts. The reason is that a red can pass for a normal viewer and fail for a deuteranope. The colour choices were checked with the colour-blind user in mind; see [Themes, Fonts and Colour](themes-and-fonts.md).
- Lightness moves in **Oklab**, so a step looks the same size on any hue. The chroma is kept where sRGB allows; otherwise `fit` bisects down to the largest chroma that is in gamut. Greys (chroma < 0.04) are not given a hue, and harmonisation only considers the twelve chromatic ANSI entries of the theme.
- Each ink is **mirrored** about the edge instead of being placed on it (`MIRROR = 0.5`). Shades a program uses to tell things apart therefore stay apart, and a dark theme's bright red becomes a light theme's deeper red.
- Results are cached in a thread-local `HashMap` keyed by `(fg, bg, dark)` and capped at 8192 entries. The cache is cleared when full, so a cell costs one lookup.

The theme's own ink on the theme's own paper skips the check entirely. Correction is a View-menu setting, on by default and saved in the `contrast` state file (`theme::contrast` and `set_contrast`). The same theme supplies the colours the daemon answers OSC 4/10/11 from: `theme::term_colors()` packs the text colour, body background and `ansi` palette into the `TermColors` that `ClientConfig` carries.

Sources: [crates/apex-client/src/contrast.rs:1-235](crates/apex-client/src/contrast.rs#L1-L235), [crates/apex-client/src/theme.rs:496-499](crates/apex-client/src/theme.rs#L496-L499), [crates/apex-client/src/theme.rs:584-602](crates/apex-client/src/theme.rs#L584-L602), [crates/apex-client/src/term_element.rs:186-192](crates/apex-client/src/term_element.rs#L186-L192)

## Tests and edge cases

- `ghostty-vt-sys` tests cover how the shard sees the screen: colour packing, background-only erased cells, scrollback and viewport movement, `text` from anywhere in the history, the seven modes, query answers, OSC 52, OSC 9;4 states, and link interning.
- `marks` tests write a shell's stream (`clear` in its several forms, ^L, a program that redraws, the alternate screen, pruning, a resize) and compare each mark with the text on its rows. `a_terminals_commands_go_with_the_screen_they_were_cleared_from` does it through a pty.
- `term_loop` tests check that labels leave the stream, that other OSCs pass through, that OSC 7501 (the query form too, and when split across reads) leaves the stream while RIS is noted and still goes on to the terminal, that an erasing is noted where it falls and still goes on, that a label split across reads stays one label, and that an aborting ESC lets the whole sequence through.
- `term.rs` tests cover `cwd_path`, `expand_tilde`, `place`, key encoding, and `scrolled_back_does_not_follow_output`, which spawns a real `sh` and checks that a scrolled-back view stays put while output continues.
- `contrast.rs` tests check, over a grid of RGB colours, papers and both themes, that every answer reads to both viewers or is pure black or white. They also check hue preservation and that distinguishable shades stay distinguishable.

Sources: [crates/ghostty-vt-sys/src/lib.rs:275-424](crates/ghostty-vt-sys/src/lib.rs#L275-L424), [crates/apex-server/src/term_loop.rs:395-448](crates/apex-server/src/term_loop.rs#L395-L448), [crates/apex-server/src/term.rs:146-177](crates/apex-server/src/term.rs#L146-L177), [crates/apex-server/src/term.rs:659-900](crates/apex-server/src/term.rs#L659-L900), [crates/apex-client/src/contrast.rs:237-397](crates/apex-client/src/contrast.rs#L237-L397)
