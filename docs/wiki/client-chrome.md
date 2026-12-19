# Sessions, Tabs and Window Chrome

Everything the apex client draws *around* acme's tiled columns lives in a set of small modules in `crates/apex-client/src`. These modules cover the tabs and the pool of sessions behind them, the session picker, the sidebar and title bar, the ctrl-tab walk and the ⌘⇧\ overview, the stash shelf and column strips, window glides, notifications and the Dock, diagnostic toasts, process pills, the window's standing with its daemon, and restarting a daemon of another build. Most of these modules are `impl Acme` blocks that add methods to the one big client type described on [The UI Client (apex-ui)](client.md). A few hold app-wide state as gpui globals: `Pool` and the attention queue.

None of this chrome changes the replicated model, with two exceptions. Stashing goes through the node into the layout shard. Killing a process and taking a notification go to the server. Everything else is read from the session's replica (`Node`) every frame and painted. The tiling these pieces decorate is on [Tiling and Layout](tiling-and-layout.md). Leases, fencing and attachments, which the "standing" chip reports on, are on [Sessions, Shards and Leadership](sessions-and-replication.md). Input inside the windows is on [Mouse, Keyboard and Look](client-input.md), and the other pickers are on [Pickers and Overlays](client-overlays.md). The window statuses that the sidebar shows come from [Program Status Protocol (OSC 7501)](program-status.md).

## Module map

| Module | What it owns |
|---|---|
| `pool.rs` | `Pool` global: the app's tabs (`TabId`, `Tab`, `State`), the parked sessions, recency order, launching links in the background |
| `app.rs` (parts) | `switch_to`, `park`, `adopt_parked`, `leave`, `close_current_session`, `tab_word`, `tab_notified`, `other_badge`, `next_notification`, `tabs_tick`, the 100 ms tick |
| `keys.rs` | `KEYS`: every key and what it does (a word, or an action that is no word); gpui's bindings and Help ▸ Keys' text made from it |
| `help.rs` | What apex says of itself: `+About`, `+Keys`, `+Logs`, and the user's guide |
| `shell.rs` (parts) | The menu bar (`menus`), `SIDEBAR_W`, and the session picker (`Selector`, `Row`, `Host`, `Loading`), known hosts and sessions, recent sessions |
| `activity.rs` | How a window's work stands and a session's (`Look`, `look`, `urgency`, `session_look`, `finished`), and the shared drawings: the corner mark, the row glyph and its wave |
| `titlebar.rs` | Session name (click to rename), the chevron's session menu |
| `sidebar.rs` | Vertical tabs per host, the shown session's windows as one flat list of quiet rows under it (stashed and hidden ones last), the windows of other sessions that wait for the user, the foot's chevron for the windows' menu, and the sidebar button's glyph and badge |
| `switcher.rs` | ctrl-tab walk (a tap switches, a hold shows the sessions' cards), the slide, the ⌘⇧\ overview grid (the same cards, larger), the card of a sidebar session row under the pointer |
| `sketch.rs` | `Sketch`: a session's windows as tiles where the tiling has them, for the sidebar's cards (a session's, and one window's on a row's) and ctrl-tab's cards |
| `card.rs` | `Summary`: a window in a few lines by its kind (a terminal's last command and how it ended, a `win` transcript's the same from its outline, a file's lines, an agent's last prompt), from the replica alone |
| `miniature.rs` | `Mini`: a session, window or column drawn small and live from a replica |
| `shelf.rs` | The stash as a fan of cards in the title bar, with a live preview |
| `strips.rs` | Stashed columns (sheet edges) and folded columns (slim cards with handles); `dot_in`, the handle's dot for any replica |
| `glide.rs` | Animating windows and columns between layout positions |
| `attention.rs` | The one set of what wants the user across sessions (`wanting`), what ⌘J walks; the Dock's mark and bounce; `NSBeep` |
| `notify.rs` | The Mac's notifications (UNUserNotificationCenter) for what comes to want the user out of sight |
| `toasts.rs` | Toasts for new text in diagnostic windows |
| `procs.rs`, `titlefit.rs` | Process pills and their hover card; fitting path and pills to the bar |
| `standing.rs` | Leading / watching / stalled / offline / coming; chip, banner, card; taking the lead; read-only while the link is not up |
| `watch.rs` | The watch on a tab's link, a machine with the clock passed in: ping, stalled, given up on, tried again, a wake |
| `restart.rs` | Offering and doing a restart of a mismatched local server or remote daemon |

Sources: [pool.rs:1-18](crates/apex-client/src/pool.rs#L1-L18), [standing.rs:1-17](crates/apex-client/src/standing.rs#L1-L17), [switcher.rs:1-18](crates/apex-client/src/switcher.rs#L1-L18), [shelf.rs:1-10](crates/apex-client/src/shelf.rs#L1-L10), [toasts.rs:1-17](crates/apex-client/src/toasts.rs#L1-L17), [titlefit.rs:1-12](crates/apex-client/src/titlefit.rs#L1-L12), [sidebar.rs:1-13](crates/apex-client/src/sidebar.rs#L1-L13), [strips.rs:213-219](crates/apex-client/src/strips.rs#L213-L219)

## Tabs and the session pool

### Tabs are the app's, sessions are the host's

A session's identity cannot be relied on to name a tab. If you end a session and attach to its label again, the host makes a new session with a new id. The pool therefore gives each tab its own `TabId(u64)`, which never changes and is never reused, and keeps the session's `SessionUrl` beside it in `Tab::url`, correcting it as attaches report more. Everything in the UI (keys, clicks, notifications) refers to a tab by `TabId`. `Pool::open` is the only place a URL is turned into a tab. It is also the only caller of `one_session`, which treats two URLs as the same session when they are equal, or when they have the same provider, host argument and label (so a re-made session, or a rename one side has not heard about yet, keeps its tab).

```rust
pub struct Tab {
    pub id: TabId,
    pub url: SessionUrl,
    pub state: State,   // Coming(Why) | Up | Down(String)
}
```

`State::word` gives the short word shown after a tab's name: "connecting…" or "restoring…" for `Coming(Why::Attaching | Why::Restoring)`, "offline" for `Down`, nothing for `Up`. `Why::sentence` gives the longer line shown on the blank page while a tab waits.

Tabs persist across launches. `Pool::install` reads one URL per line from the `open-sessions` file beside the client's state file. It keeps only URLs that carry an identity, and makes each a tab in state `Down("not attached")`, so the bar is right from the first frame. `save_tabs` rewrites the file whenever the tab list or a tab's URL changes. Parked sessions do not persist: "Nothing is parked across a launch."

Sources: [pool.rs:39-117](crates/apex-client/src/pool.rs#L39-L117), [pool.rs:186-238](crates/apex-client/src/pool.rs#L186-L238), [pool.rs:269-305](crates/apex-client/src/pool.rs#L269-L305)

### Parked sessions

apex has one window. When it switches away from a session, `Acme::park` takes the remote `Link`, `Log` and `Node` off the window, puts a blank in-process stand-in in their place, and returns a `Parked`. It returns `None` when the window is not on a connected remote link, since there is nothing to keep. The `Parked` holds the link, replica, URL, wake target, previews, live pages, snarfouts, a pending goto, and a `Seen` record. `Seen` stores the diagnostic text and notification times the window had already seen, so that showing the session again toasts and pings only what came in meanwhile. Parking also clears the window's toasts and pulled stash cards, which belong to the session. `Pool::park` stores the `Parked` under its tab and redirects the link's wake to the pool through `WakeTarget`: the reader thread holds a forwarding closure whose target can be swapped.

A parked session is still the leader of its shards. The pool's tending task (`Pool::tend`) runs whenever a parked link wakes it, and does the following:

- It polls each link, which applies incoming entries.
- It discards shows, and opens gotos in the first column (URLs via `Proposal::open_url`, files via `ClientMsg::OpenFile`).
- It answers the rules' client asks. Only `open` can be answered; anything else is refused with "the session is parked, nobody sees it".
- It clears pending I/O, then flushes and catches up.

A parked session that only watches (another client leads it) does none of this: the daemon sends proposals to the leader alone, and the pool refuses them here too.

After that it copies each parked session's metalog label onto its tab's URL, so a rename made elsewhere shows. A link that has ended leaves its tab in place with `Down("the link ended: …")`, the rest being what its bridge said as it went, and whatever it had sequenced that the daemon never confirmed is kept for `+Recovered`. Because a parked session keeps its replica, the sidebar can read its windows' statuses and notifications through `Pool::parked_nodes` while it is parked.

At most `CAP = 8` sessions stay parked. Beyond that, the least recently parked link is closed. Its tab stays, marked `Down("let go: 8 sessions are as many as stay attached")`, and showing it again attaches again. `park` also refuses to park a tab the window is already showing: a second attachment of the same client would take the lead from the window's (of one client's attachments the daemon lets the latest lead) and leave the window fenced.

### Every tab's link is watched

The pool keeps a `Watch` (`watch.rs`) for every tab, shown or parked, and it is one mechanism for both. The watch is a pure machine: each tick it is told how the link stands (`Link::Open { pong, unconfirmed }`, `Link::Down { hopeless }` or `Link::Coming`) and says what to do (`Do { ping, attach }`).

| What | When |
|---|---|
| A ping | Every 3 s (`PING`), answered or not |
| Stalled | A ping not answered in 8 s (`PATIENCE`) |
| Given up on, and attached again | 15 s after the ping it did not answer (`GIVE_UP`), unless edits made here have not reached the daemon, which only that link can still deliver |
| Tried again | A link that closed or an attach that failed: after 1, 2, 5, 10, 20, then every 30 s (`backoff`), unless `hopeless(why)`: a protocol mismatch, a tab let go, or "not attached" |
| A wake | Asked at once and given 2 s to answer (`PROBE`), or four of its own round trips if that is longer; a tab waiting its turn is tried now, and the waits start over |

`Pool::watch_all` runs once a second. It notices a wake (the wall clock running far ahead of its tick: the clock timers run on stops while a Mac sleeps) and a change of network (`remote::network`: the addresses of the interfaces that are up, link-local ones aside), and tells every watch; it also has the sidebar ask every host again. Then it ticks the watch of every tab no window shows: a parked link is pinged, its tab's state becomes `State::Stalled` or `State::Up` as it answers, and `Pool::again` attaches it again when the watch says so, to the session that is there (`existing`), without meaning to lead, with one ssh. The tab a window shows is ticked by the window, which holds its link (`standing::link_tick` over `Pool::step`). A tick that comes late (the app was napped) judges nothing by the time it was not listening for.

A parked tab whose link is not up says so with the word the shown one would have: `stalled`, `offline`, `connecting…`. The pointer on its row has a card saying why (`sidebar::session_why`: the reason in full, and when it is tried next). And its replica is not offered as how things stand: `Pool::parked_nodes`, `notified`, `notifications` and `mark_seen` leave out a session whose link is stalled (`Pool::current`), so its marks and what waits there are not shown at all until it is back. They are dropped rather than dimmed: a mark that may be hours old is worse than none.

The tests in `watch.rs` drive the machine through a missed ping, a stall, giving up, the backoff and coming back up, a stall that ends, a stalled link waited for because edits are on it, waking, and a late tick.

Sources: [pool.rs:119-184](crates/apex-client/src/pool.rs#L119-L184), [pool.rs:474](crates/apex-client/src/pool.rs#L474), [pool.rs:499-539](crates/apex-client/src/pool.rs#L499-L539), [pool.rs:586-659](crates/apex-client/src/pool.rs#L586-L659), [app.rs:821](crates/apex-client/src/app.rs#L821), [app.rs:905](crates/apex-client/src/app.rs#L905)

### Bringing a tab up

`Pool::start` marks a tab `Coming(why)` and runs `Acme::connect_existing_targeted` (for tabs restored at launch, which must already exist) or `Acme::connect_blocking` on the background executor. A tab that is already coming is left alone. When the attempt finishes, `Pool::landed` decides where the link goes:

- **The tab was closed meanwhile.** The link is closed.
- **Success.** The session's real identity (`app::identified`) is written to the tab, which goes `Up`. If a window is sitting on that tab unconnected (`waiting_on`), the window `adopt`s the link. Otherwise the link is parked.
- **Failure.** An `ErrorKind::Unsupported` error on a local URL means the server is from another version, and the app offers a restart (see below). A waiting window shows the error. With no window waiting, a "no session…" error drops the tab, since there is nothing to come back to, and any other error marks the tab `Down(why)`.

At launch, `main.rs` opens the window and then calls `Pool::restore`, which starts every tab the window is not showing with `Why::Restoring` and `existing = true`. The exception is when the launch target is the picker (`Target::Choose`); then the picker is opened and the tabs wait in the bar.

```mermaid
stateDiagram-v2
    [*] --> Down: "install (from open-sessions) or Pool::open"
    Down --> Coming: "Pool::start"
    Coming --> Up: "landed Ok (adopted or parked)"
    Coming --> Down: "landed Err"
    Coming --> [*]: "landed Err 'no session' and no window waiting"
    Up --> Down: "link ended / evicted past CAP"
    Up --> [*]: "Pool::let_go"
    Down --> [*]: "Pool::let_go"
```

Sources: [pool.rs:307-435](crates/apex-client/src/pool.rs#L307-L435), [main.rs:875-892](crates/apex-client/src/main.rs#L875-L892)

### Switching, closing and recency

`Acme::switch_to(id)` is the single path for showing a tab. It parks the current session, sets `self.tab`, and records the tab as settled unless a ctrl-tab walk is in progress. If the pool has the session parked, `adopt_parked` swaps the link, log and node back in at once and restores `Seen`. Otherwise the window shows a blank page with the tab's `Why::sentence` (or the pool's own reason, when the tab is already coming), and `Pool::start` makes the link. Nothing waits on the UI thread, so moving on before the link lands loses nothing: the link parks itself when it arrives.

The pool keeps two orders. `tabs` is the order the user arranged. `settled` holds tabs the window stopped on, most recent first. `by_recency` returns every settled tab first, followed by parked or coming tabs that were never settled on, most recently parked first. `most_recent` drives `next_tab`.

Three things end a tab's life in the window:

- **The current tab's ×** calls `close_current_session`, which switches to `next_tab` (the most recent other tab, else a neighbour) and then calls `Pool::let_go` on the old tab. If it was the last tab, it sets `close_requested`, so the window closes as a browser's does and the session stays.
- **A session ended under the window** (a `Ended` report during sync, or `End` finishing in `end_session`) sets `leave_requested`. `leave` then lets the tab go and switches to `next_tab`, or closes the window with `close_now` when nothing else is connected.
- **Closing the window** parks the session through `park_into_pool`.

The other keyboard path is ⌃Tab (`switcher.rs`); ⌘⇧W is bound to `CloseSession` (Session ▸ Close Session (It Stays on Its Host)).

```mermaid
sequenceDiagram
    participant UI as "Acme (window)"
    participant P as "Pool (global)"
    participant BG as "background executor"
    UI->>UI: "park() current link, log, node"
    UI->>P: "Pool::park(old tab, Parked)"
    UI->>P: "Pool::take(new tab)"
    alt parked
        P-->>UI: "Parked"
        UI->>UI: "adopt_parked (instant)"
    else not parked
        UI->>UI: "wait(sentence) blank page"
        UI->>P: "Pool::start(id)"
        P->>BG: "connect_blocking / connect_existing_targeted"
        BG-->>P: "landed(result)"
        P->>UI: "adopt(link) if window still waiting on tab, else park"
    end
```

Sources: [app.rs:905-1010](crates/apex-client/src/app.rs#L905-L1010), [app.rs:1043-1110](crates/apex-client/src/app.rs#L1043-L1110), [shell.rs:272-275](crates/apex-client/src/shell.rs#L272-L275), [shell.rs:280-291](crates/apex-client/src/shell.rs#L280-L291), [pool.rs:541-584](crates/apex-client/src/pool.rs#L541-L584)

## The session picker

⌘T, the sidebar's "New Session" row and the title menu's "New Session…" all call `open_selector`, which calls `open_picker`, or closes the picker when it is already up (`Acme::again`, as every picker's key does). At launch with nothing to reopen, `main.rs` opens it too. The picker's state is a `Selector` holding:

- the open tabs, and recently closed sessions not open here (from the `recent-sessions` file, one per host and label);
- the known hosts, with this Mac first (`known_hosts` reads the `known-hosts` file, and `open_picker` adds the window's own host if missing);
- each host's sessions as a `Loading`: `Seeded` from the `known-sessions` cache at once, `Ready` when the host answers, `Failed(last, why)` when it does not.

Each host is asked in the background by `ask_host`. A remote host with no apex yet gets one via `providers::deploy` and is asked again. An `epoch` counter drops answers meant for an earlier opening of the picker.

`Selector::rows` builds one list, filtered by the typed text. A session matches by `apex_core::fuzzy`, the other pickers' scorer, against its label, or against `"label host"` for one on another host. The `GoTo` and `Open` rows that match are sorted best first, a `GoTo` before an `Open` at equal scores; with nothing typed they keep their order. The cursor, the rows in view, the keys, the wheel and the pointer are `list::List`'s (see [Pickers and Overlays](client-overlays.md)). The list is the same whatever the way in:

| Row | Meaning |
|---|---|
| `GoTo(TabId, url)` | A tab open here, other than the current one |
| `Open(url)` | A session a host has, or one recently closed, and not already listed |
| `Create(url, host)` | Make a session with the typed name, on each host that lacks one by that name (only if `valid_label` accepts it) |
| `NewHost` | The "Add a host…" form (`Connect`: a provider from `providers::available()`, and a host) |
| `Rename(name)` | Shown when opened with `open_rename` (right-click on a sidebar row) |
| `Note(text)` | Unpickable: an invalid label |

`choose` dispatches the picked row. `GoTo` calls `switch_to`, `Open` and `Create` call `switch_to_url` (and so `Pool::open`), and `Rename` calls `rename_session` for this session or `rename_other`, which runs the daemon's rename locally or `apex rename-session` remotely and then `renamed_recent`. Picking a session saves the open tabs with `save_open`. `keeping` keeps the cursor on its row while answers arrive and rows move, and until the user moves or types (`moved`), the cursor lands on the window's own session once its host answers.

Sources: [shell.rs:805-840](crates/apex-client/src/shell.rs#L805-L840), [shell.rs:884-916](crates/apex-client/src/shell.rs#L884-L916), [shell.rs:1119-1224](crates/apex-client/src/shell.rs#L1119-L1224), [shell.rs:1265-1415](crates/apex-client/src/shell.rs#L1265-L1415), [shell.rs:1654-1691](crates/apex-client/src/shell.rs#L1654-L1691), [main.rs:857-868](crates/apex-client/src/main.rs#L857-L868)

## Title bar and sidebar

### The title bar

`title_bar` in `main.rs` builds the bar as a Mac app's. Its height is `title_h()`: the tag line height plus a border, and at least 38 px. From left to right it holds:

1. With the sidebar hidden: room for AppKit's traffic lights (`LIGHTS_W`, or 8 px in full screen), the sidebar button, then the session's name and chevron (`session_title`) followed by the standing chip. With the sidebar shown, the name lives in the sidebar, so the chip alone leads the bar, and the sidebar's card extends up around the lights, where the same sidebar button now sits on the card (`title-sidebar-card`).
2. The session's directory crumbs and the process pills, both fitted by `titlefit`.
3. acme's top tag (`ViewId::Top`), still editable.
4. Room for the stash shelf at the right end (`shelf_room`).

Bare parts of the bar move the window on drag and zoom it on double-click.

The sidebar button is a 24 px square holding `sidebar_glyph` (a window with a panel down its left) and, over its corner, `sidebar_badge`. The badge is how another session wanting the user is shown in the bar. It is built from `Acme::badge_shown`, a copy of `other_badge` kept by `tabs_tick` (see below): the most pressing place of another session in the one set (`attention::wanting`). It is drawn on the button in both layouts, so it is visible whether or not the sidebar is out. The badge is an 8 px dot ringed by the button's ground, and its colour says why:

- the tone of the place's look (`activity::Tone`: gold for `Blocked`, blue for `Done`, dark red for `Error`). Done and failed are here only while not seen; blocked is here until its program goes on;
- otherwise the accent, for a tool's bare notification on a window whose status asks nothing.

`titlebar.rs` draws the session's name. Clicking it turns it into a `LineEdit` field with everything selected: return renames the session if the new name is non-empty and has no whitespace, and escape cancels. After the name comes the shown session's own mark (`activity::mark` of `Acme::tab_look`), since the sidebar and its disc are hidden whenever this is drawn and the button's badge speaks only for other sessions. The chevron toggles a menu of every tab. The menu marks the current tab with ✓, shows each session's mark after its name (`tab_look`: `activity::session_look` of the window's node or the parked replica), shows a remote tab's host, shows `tab_word` (for example "watching" or "offline"). It ends with "New Session…". The chevron itself no longer carries a badge; that is the sidebar button's job. The session picker (⌘T, `shell.rs`) shows the same mark at the end of each row for a session that is open here.

Sources: [main.rs:1144-1146](crates/apex-client/src/main.rs#L1144-L1146), [main.rs:1193](crates/apex-client/src/main.rs#L1193), [main.rs:1274-1423](crates/apex-client/src/main.rs#L1274-L1423), [titlebar.rs:73-158](crates/apex-client/src/titlebar.rs#L73-L158), [titlebar.rs:213](crates/apex-client/src/titlebar.rs#L213), [sidebar.rs:673-707](crates/apex-client/src/sidebar.rs#L673-L707), [app.rs:2044-2056](crates/apex-client/src/app.rs#L2044-L2056)

### The sidebar

When the sidebar is toggled on (⌃⌘S, `theme::sidebar()`), it is a 236 px column (`SIDEBAR_W`) holding a card inset 6 px (`sidebar::INSET`). The card holds one scrolling list (hosts, their sessions, and windows under sessions) and, pinned under it, a foot row whose chevron opens the windows' menu. `sidebar_refresh` asks every host for its sessions in the background when the sidebar shows and again each minute; a host that fails keeps what it had before as `Loading::Failed(before, why)`.

#### Hosts and sessions

`sidebar::entries(hosts, tabs)` is the pure function that orders the list: this Mac first, then the other hosts in their order (a host that only a tab is on comes after the known ones). An `Entry::Host` header is emitted only when there is more than one host; it says "unreachable" when the last ask failed and, for a remote host with no session open here, carries the host so that hovering shows an × to forget it. Under each host come the app's tabs (`Entry::Tab`), then that host's other sessions (`Entry::Known`, a ring avatar and dim name; clicking one calls `switch_to_url`).

`session_row` draws a tab: an 18 px initial avatar with the session's one mark over its upper right (`activity::corner`, for every session including the shown one; see [How work stands](#how-work-stands-activityrs)), the name, and a second line with the tab word or else the host for a remote session. No session row has a background except the hover tint. The shown session is told apart by its accent-coloured avatar and its name in the full ink at medium weight; the others have the idle grey avatar and names in the secondary ink. Hovering shows an × that closes the current session or calls `Pool::let_go` on another. Right-click opens the rename picker. Hovering also draws `session_preview` beside the sidebar: the same `card_face` ctrl-tab uses (the session's sketch over its name, host and what waits), for a parked session.

#### Other sessions: only what wants the user

A session that is not shown lists none of its windows, with one exception. `waiting_rows(node)` returns the places whose look wants the user (`Look::wants`): blocked, or done or failed with the notification still standing. Those rows come out under the session's row in the same style as the shown session's rows, with a second line saying what they wait for and since when; clicking one calls `go_in_tab`, which switches to that tab and lands on the window. A window that is only working does not come out, and neither does one whose failure has been seen.

`other_sessions` computes each parked session's look (`activity::session_look`) and the waiting rows from each parked replica (`Pool::parked_nodes`) and caches them in `others_seen` by a stamp of the replica's applied sequence numbers, so a parked session is read again only when it has changed.

#### Window rows

`sidebar::rows(node, ringed, page)` is the pure function behind the shown session's list, drawn under its session row and indented 10 px (`INDENT`). It returns one `WinRow` per window of the shown session:

1. windows in the tiling, column by column and top to bottom; the first row of each later column has `column` set, which draws 8 px more room above it;
2. windows hidden behind one grown to its column or to the row (`away`);
3. stashed windows, latest first (`away` and `stashed`).

A row is its window's name (`sidebar::title`). When the name does not say which window it is, the row also says where, after the name in the secondary ink (`WinRow::place`). `sidebar::apart` is the pure rule, shared with the windows' menu:

- a name that is the kind's word and not the window's own (Output, Errors: each directory has one) always says where;
- a name two rows share says where on both, by no more of the place than tells them apart: the folders at its end that the others' places do not end with, after `…/` (`mod.rs  …/a/`, `mod.rs  …/b/`);
- rows of one name in one place say what each is doing in its stead, where they say: a terminal's last command;
- any other row says nothing more.

A place is said as `names` says it (from the session's directory when inside it; a page's site) and, where long, is cut at its start (`cut`), since a path's end is what differs. `sidebar::wheres(node, page, also, room)` applies the rule to every window of a session, the stashed ones too.

The `away` group is drawn in the dim ink under a hairline. A window is one row whatever face shows on it (a lens is a face of its window, not a window: DESIGN.md "Lenses"), named for the face showing. `ringed` is `Acme::key_window()`; the row of that window's place is `chosen` and gets the single raised pill.

| Part | Where it comes from |
|---|---|
| Glyph | `glyph(node, w)`: `Glyph::Look(look)` while the place's look has anything to show (working, or wanting the user), drawn by `activity::glyph`; `Glyph::Modified(kind)` when it is only modified, drawn as its kind's icon made solid (`Kind::icon_modified`); otherwise `Glyph::Kind(card::kind)`. The working wave is the only thing in the sidebar that requests frames, and only while a row shows it |
| Name | `title(node, w, page, room)`: a page's own title; a file's or directory's path from the session's directory, fitted by `fit_path`; a label, with the directory's last part after it for a terminal or transcript |
| Second line | `waits` and `since`: the status text in one line and how long it has stood (`age`), only for a window whose look wants the user (`activity::wanting`) |

`fit_path` reuses `webbar::fit`: the path's first folder is kept as an address's host is, the folders after it are put away behind `/⋯`, and the name is never cut (`crates/⋯/sidebar.rs`). When even that does not fit, the name stands alone.

Clicking a row calls `reveal_window`, or `unstash` for a stashed window. Hovering shows an × that runs `Del` in the window. After the pointer has rested 450 ms (`REST`), `window_preview` draws a card beside the sidebar: a one-tile `Sketch` holding the window's `card::summary`, cached in `row_card` by window and replica stamp so the summary is not recomputed each frame. A lens's card names what it is over (`sidebar::over`).

The last row of the session's windows, "New", executes `New` in the last column. Processes are not listed in the sidebar; they are pills in the title bar.

Since the statuses change without input, `tabs_tick` (see below) includes every session's status texts in what it compares, so the sidebar redraws when one changes.

#### The foot and the windows' menu

`sidebar_foot` is a 30 px row with a chevron at its right. The chevron or ⌘⇧A (`shell::Windows`) calls `open_windows_menu`, which opens the windows' menu (this session's windows, the other sessions by name, and windows closed lately); see [Client Overlays](client-overlays.md). Transfers in progress are listed just above the foot.

Sources: [sidebar.rs](crates/apex-client/src/sidebar.rs), [switcher.rs](crates/apex-client/src/switcher.rs), [finder.rs](crates/apex-client/src/finder.rs), [shell.rs:124](crates/apex-client/src/shell.rs#L124)

## ctrl-tab, the overview and miniatures

### Miniatures

`miniature::snapshot(node, theme)` turns a replica into a `Mini`, a list of coloured rectangles and text lines in the session's own pixel coordinates. It includes the top tag, each shown column's tag and body background, each visible window's tag (path, label, then dim tag text), and the window body:

- a text window's lines from its body view's origin, with tabs expanded;
- a terminal's grid, in runs of the cell colours;
- a page as plain paper with its name, since a page's native WKWebView belongs only to the shown session.

`snapshot_window` draws a single window and `snapshot_column_at` a single column. `Mini::paint` scales the result to fit a width. `paint_tilted` takes a `Tilt` that can lean a card back with a slope. A `Mini` is rebuilt from the replica each frame it is drawn, so it is live. It is used where the real window is on its way somewhere: the ctrl-tab slide, the overview's rise and pick, a strip's slice and the shelf.

Sources: [miniature.rs:1-80](crates/apex-client/src/miniature.rs#L1-L80), [miniature.rs:82-185](crates/apex-client/src/miniature.rs#L82-L185), [miniature.rs:187-307](crates/apex-client/src/miniature.rs#L187-L307)

### The ctrl-tab walk

The walk follows Manifold's ⌥⇥. On the first ctrl-tab, `switcher_step` freezes an order (this tab, then `Pool::by_recency`) in a `Walk`, a plain state machine with no gpui in it: `begin` puts the index on the session before this one (ctrl-shift-tab: the last), `step` moves it, and `release` returns the session to go to and the side it slides in from, or nothing when the walk has come round to where it began. Nothing is drawn and nothing is switched while the walk goes on.

`switcher_step` also starts a timer of `HOLD` (200 ms, Manifold's). If control comes up first, `switcher_commit` takes the walk and calls `slide_to` on its release: a tap goes to the previous session, two taps to the one before. `slide_to` snapshots the outgoing session as a `Mini`, calls `switch_to`, and starts a 220 ms `SwitchSlide`: the new content is offset by `dir * width * (1 - ease(t))` while the outgoing miniature slides out beside it. If control is still down when the timer fires, `switcher_held` builds one `Card` per session and marks the walk shown.

`switcher_overlay` then draws the cards in a centred panel in the popover colours: rows of at most four, at most three rows at once (`rows`; with more, the rows scroll to keep the ring in sight, `scrolled`). A card is the session's `Sketch` fitted into a fixed 1.6:1 picture, then its avatar, name, its host when remote, at the label's right the session's mark at 8 px (`activity::mark`: the dot or the ring), and under those `sidebar::waiting` (the window whose look is the session's, and what it says; gold when it wants the user), the tab word, or the stash count. The overview's `session_card` label carries the same mark. The chosen card has an accent border; every card reserves the border's room, so the ring is never clipped. A session with no replica here (attaching, offline) shows its tab word where the picture would be. With the cards up, ctrl-tab, ctrl-shift-tab and the arrows move the ring (`switcher_key`), return or a click on a card commits, and escape (`close_switcher`) drops the walk and leaves the window where it was. A card's `on_mouse_move` calls `Walk::pointer`, which ignores the pointer until it is 2 px from where it was when the cards came up, so cards appearing under a resting pointer do not take the choice.

Cards are not rebuilt per frame. Each holds its `Sketch` behind an `Rc` with a stamp (the replica's `state.applied`); the 100 ms tick calls `switcher_refresh`, which rebuilds only cards whose stamp or label changed and notifies only then. The sketch draws still dots (`sidebar::dot_still`), so nothing asks for animation frames while the cards stand. The tick also commits if control has come up without gpui seeing it, for example while a page had the keys, and `switcher_held` asks the system the same before showing. Only a shown walk counts in `overlay_up` (which takes the keys from pages).

### Sketches and cards

`sketch::sketch(node)` makes a `Sketch`: every visible window as a `Tile` in the unit square, with its kind, its handle's `Dot`, its `Look`, whether it was last worked in, and its `card::Summary`. `Sketch::picture(w, theme)` draws it `w` wide: each tile a bar (the look's mark when there is one to show, a 7 px dot in its tone or a still hollow ring, else the handle's dot; then kind icon, title, and place where wide enough) over a body. The body shows the summary's lines and note in 10 px type on 13 px rows, as many as `fitted` allows for the tile's height (a note that is running, failed or asking is kept before any line); a tile under 64 px wide or with no room keeps only its bar, and one with nothing to say shows its kind's icon large and faint. `session_preview` (the card of a sidebar session row under the pointer) keeps its `Card` and reuses the sketch while the stamp is the same; `window_preview` draws a one-tile `Sketch` for a row's card.

`card::summary(node, w)` is pure (no gpui) and decides by `card::kind`:

| Kind | Lines | Note and tone |
|---|---|---|
| Terminal | the last `PromptMark` with a command: its `cmd` (fixed face); with no marks, the last non-empty grid row | no `ended`: running, "running 12s"; exit 0: done, "took 2.1s"; otherwise failed, "failed after 5.0s (exit 2)"; "its shell ended" once the terminal has exited |
| Agent conversation (a text or buffer page with an input strip) | the last `:::prompt` container made one line, and the last line of the answer after it, markdown marks stripped (`plain`) | from its status |
| File | up to three non-blank lines from the body view's origin (fixed face; a markdown file's as words) | "modified" when `window_unsaved` |
| Directory | its first three names | "12 entries" |
| +Errors | its last three non-blank lines | from its status only |
| Web page | none (the tile keeps its icon) | title: its label, the page's own title for the shown session (`Sketch::titled`), else the address's last step; place: its host |
| A window showing a face with no lines of its own (a preview) | its own body's lines, place and note, under the face's title | |

After the kind's part, `said` applies `Node::window_status` to any window: working is running, blocked is attention (with its kind, for the icon), error is failed, done is done; the status text becomes the note, with its age appended when it asks for the user and has stood a minute. Every string goes through `one_line`, which collapses whitespace and control characters and cuts to a bound (`TITLE`, `PLACE`, `LINE`, `NOTE`) with an ellipsis.

### The overview (⌘⇧\)

`toggle_overview` opens an `Overview` (bound to ⌘⇧\, ⌘| and ⌘') and builds one `Card` per tab, in the sidebar's order, with the same `switcher_card` the walk uses. `overview_overlay` draws them with the same `card_cell` and `card_face` as the walk: the layout is the walk's `laid` with other limits (`overview_rows` tries every column count and keeps the one giving the largest cards, capped at 45% of the window's width, with every row shown), and each tile may show up to `card::LINES` (8) of its summary's lines where the walk's small cards show `card::GLANCE` (3). The type is the same size; a larger card has more rows, not larger letters. The ground is opaque. An accent ring shows the focus. Hover and the arrow keys move the focus (`overview_key`), and return or a click picks a card. Escape, a click off the cards, or ⌘⇧\ again picks the current tab.

The two transitions use a miniature only while they run. As the grid comes up (260 ms, `OVERVIEW_RISE`), the cards and the ground fade in while the current session's window, drawn as a live `Mini` by `session_card`, shrinks from the window's area into its card's picture and fades out over the sketch already there. When a card is picked (240 ms, `OVERVIEW_PICK`), that session's `Mini` fades in over its sketch and grows to the window while the rest fades, and then `overview_tick` calls `switch_to` and `note_settled`. Between the two nothing animates and no frame is requested: the 100 ms tick's `switcher_refresh` rebuilds a card whose replica stamp or label changed (and the whole list when a tab has come or gone) and notifies only then.

Sources: [switcher.rs](crates/apex-client/src/switcher.rs), [sketch.rs](crates/apex-client/src/sketch.rs), [card.rs](crates/apex-client/src/card.rs), [shell.rs:300-302](crates/apex-client/src/shell.rs#L300-L302)

## Stash shelf, column strips and glides

### The stash shelf

⌘M (`stash_key`) stashes the key window, or else the window under the pointer, through `Node::stash_window`. The shelf draws the layout's `stash` at the title bar's right end, latest on top, like a hand of cards. Each card peeks 5 px out from under the one above (at most 4 do). A card whose window is working or notified slides out a further 34 px (`PULL`) over 0.3 s, tracked per window by `sync_pulls` and `shelf_pulls`.

Hovering or scrolling opens the fan (`Shelf::fan`, 160 ms, eased, reversible midway). The cards then spread leftward across at most half the bar, on the card the process pills fan out on (`titlefit::fan_card`: the bar's ground, a hairline and a shadow, coming as they part; drawn deferred, so the shadow falls past the bar), and the picked card's window appears below the bar as `shelf_preview`. For text and terminal windows the preview is the real `TextElement` and `TermElement`, live and editable; pages are drawn as a miniature. The preview's size is the window's stashed size, at least 480 by 320 (or 40% of the height), scaled down to fit. The fan closes `GRACE = 250 ms` after the pointer leaves both the cards and the preview, but not while a button is held. When it closes, `restack` brings windows worked in during the fan (`touched`) forward with `restash_window`. Clicking a card calls `unstash`.

With Settings ▸ Behaviour ▸ *Show the stash as one flat pill* (`theme::flat_stash`, an experiment, off by default) the bunch is one pill: no card peeks (`peek`), none has a shadow, and the top card is on a process pill's chip with `+N` after its name for the cards under it, fading as the fan opens. The pill is as wide as what it says (`shelf_bunch_w`), not as the widest name in the stash; the cards come to their common width as they fan out. A pulled card still slides out from under it.

`peek_errors` serves a toast's Show All. It opens the fan on a stashed window, selects the first line of what the toast said, and warps the pointer there.

Sources: [shelf.rs:24-163](crates/apex-client/src/shelf.rs#L24-L163), [shelf.rs:165-326](crates/apex-client/src/shelf.rs#L165-L326), [shelf.rs:328-590](crates/apex-client/src/shelf.rs#L328-L590)

### Column strips

A column can be shown as a strip in two ways:

- **Stashed** (B3 on its box). `strip_element` draws three sheet edges at the right of the row; at its head is the mark of the most pressing look among the column's windows (`activity::strongest`: a dot in its tone, or the ring for work going on), and the edges are tinted toward the accent while anything there wants the user or is notified. Hovering it (`strip_tick`, also driven from the 100 ms tick through `native_mouse`) opens `strip_slice`: a live `snapshot_column_at` miniature at the width the column would come back to, from `restore` as a millionth of the row (default a third, clamped to 240 px up to half the row), placed on the side with more room. Clicking the slice calls `bring_back_column`. The slice closes 150 ms after the pointer leaves, and stays while a button is held.
- **Folded.** `folded_element` draws a slim card with the column grip at the top and each window's handle dot where the window stands (`window_dot`). Clicking a dot calls `press_handle` for that window; clicking anywhere else is the column box (`press_col_box`).

`window_dot` is a thin wrapper over `dot_in(node, w, note)`, which builds a handle's `Dot` from any replica: unsaved, live (a live window or a page from a URL), working, and progress. The sidebar uses `dot_in` for a row's glyph when its window is working or modified, and for the card of a row the pointer rests on.

Sources: [strips.rs:1-24](crates/apex-client/src/strips.rs#L1-L24), [strips.rs:29-110](crates/apex-client/src/strips.rs#L29-L110), [strips.rs:113-170](crates/apex-client/src/strips.rs#L113-L170), [strips.rs:174-210](crates/apex-client/src/strips.rs#L174-L210), [strips.rs:213-219](crates/apex-client/src/strips.rs#L213-L219)

### Glides

The core moves windows instantly. `glided_layout` returns a copy of the layout in which any window or column whose rectangle changed since the last frame sits partway along a 160 ms ease-out cubic (`ease`) from the old rectangle to the new. A move begun before the last one finished restarts from the last target with an 80 ms `HURRY`. A window that appears among existing ones opens down from its top edge. Resizing the window, switching tabs (`row` holds both the row rectangle and the `TabId`) or turning off View ▸ Layout Animations makes everything snap into place.

Sources: [glide.rs:1-147](crates/apex-client/src/glide.rs#L1-L147), [shell.rs:74](crates/apex-client/src/shell.rs#L74)

## How work stands (`activity.rs`)

Every place that says how a window's work stands asks one pure function, `activity::look(node, w)`, and every place that says it of a session asks `activity::session_look(node)`. The rule is Manifold's (its DESIGN.md §3.7), in its words: **motion is at work, a filled dot wants you — its colour why — and nothing once seen.**

### The definition

`look` reads the window's status (`Node::window_status`: the most pressing of what its bodies say, its own and its faces', the top's among those alike) and whether the window is notified. Both are the window's, once: there is no chain to fold.

| Rule | `Look` | Notes |
|---|---|---|
| status `Working` | `Working(progress)` | a program's OSC 7501 or OSC 9;4, an agent's hooks through `apex tool agent`, any tool's `set_status` |
| status `Blocked` | `NeedsYou(kind)` | never cleared by looking at the window |
| status `Done` | `Done { read }` | `read` is "no notification stands on the place" |
| status `Error` | `Failed { read }` | likewise |
| status `Idle`, or none | none | |

Nothing is inferred. A shell at its prompt, a command that merely runs (OSC 133 marks say so and the window's card does), a page loading and the session's processes have no look. A text edited and then changed on disk is not a look either; it stays the handle's gold.

"Seen" is the notification taken. The daemon raises one when a status comes to ask (`Server::status_flags`); the client lowers it when the window is worked in (`Acme::attend`: a click, a key, the wheel), when ⌘J goes to it, or by attend-on-finish: `Acme::attend_finished` runs on the 100 ms tick and attends the window with the keys when `activity::finished` says its place is done or failed and unread, the app is in front, and the notification has stood for a quarter of a second (so the tool that said the status sees it raised before it is taken). There is no `read` bit on the wire.

### The roll-up

`Look::urgency` orders looks: needs you (0), failed and unread (1), done and unread (2), working (3). Read looks rank past those and are never shown. `activity::strongest` takes the most pressing of several; `session_look` applies it to `activity::places(node)`, the windows in the tiling and then the stashed. The window with the keys is not excluded. One mark, never a count.

### The drawings

| Element | Where | Working | Wants the user | Read, or none |
|---|---|---|---|---|
| `activity::glyph` (13 px), `sidebar::working_name` | a sidebar window row | no glyph of its own (the row keeps its kind icon): the band of light that crosses a tag's status crosses the row's name (`shimmer::paint_work`, the one painter and clock for both); when progress is known the row is filled that far from its left in `Theme::pill_fill` and ringed in it, as the tag's pill is | one 7.25 px dot in its tone | the row's kind icon, or its modified dot |
| `activity::corner` (7 px on a 10 px knockout) | a session's avatar | a hollow ring, 1.5 px stroke, ink at 0.8 | a dot in its tone | nothing |
| `activity::mark` (7 or 8 px) | a sketch tile's bar, a ctrl-tab card's label, the overview's label, a put-away strip's head | the same ring | the same dot | the handle's dot (tile); nothing (labels, strip) |
| the tag's pill (`StatusChip::of`) | a window's tag | its words, a light crossing them; filled from its left as far as the work says it has got, and ringed in the fill (`Theme::pill_fill`) | a dot in its tone before its words, the pill in the gold | its words alone |
| `sidebar_badge` | the sidebar button's badge | not shown | a dot in its tone (the accent for a bare notification) | not shown |
| `activity::mark` (8 px) | after the session's name in the title bar, each row of its menu of sessions, the picker's rows for open sessions | the ring | the dot | nothing |
| the Dock's icon (`attention::badge`) | over the bunny's top right | not shown | the look's SF Symbol in white on a disc of its tone (a blue dot for a bare notification) | the icon as it is |

A stashed window's card slides out of the bunch while its look has anything to show (`shelf::pulls_out`: working, or wanting the user) or a bare notification is on it.

The tones are `Theme::tone_needs`, `tone_done` and `tone_failed` (`Theme::tone`): a gold of the stale handle's family, a blue and a dark red per palette and appearance. A status's colour is all that tells the three apart, and the reader is red-green colour-blind, so they were chosen under Machado's deuteranopia and protanopia simulations: every two are 30 or more apart in CIELAB to every eye and 8 or more apart in L*, and each is 3 to 1 on the sidebar, its hovered and chosen rows, a tag, the paper and a popover. `theme::default_tests::the_tones_are_three_to_a_deuteranope_on_every_ground` holds every palette to that.

Frames: the wave asks for its next frame through `text_element::draw_again_at` 50 ms on (20 a second), only from the paint of a row that shows it, so it coalesces with a tag's spinner and stops when the sidebar is hidden or no row works. Under the system's Reduce Motion (`NSWorkspace.accessibilityDisplayShouldReduceMotion`) it is drawn still and asks for none. Every other drawing is still.

### Where apex departs from Manifold

- A tag's handle keeps its turning arc while its window works and its pulse while a page loads. The handle is acme's and says more than status.
- `stale` (edited, and changed on disk) stays the handle's gold and is not "needs you".
- Nothing is asleep: there is no moon.
- A session's mark is a corner badge on a round avatar, not on a square.
- The second line under a row that wants the user and `waiting_rows` are apex's own and stay; they follow the one function. (A list of everything waiting, ⌘⇧J, was apex's own too and has been removed: the sidebar is where what waits is seen, as a session's mark and as its waiting windows coming out under it.)
- The Dock shows the symbol of the most pressing place that wants the user, on its tone, not a count. It is derived from the same set as ⌘J and the badge (`attention::wanting`).

Sources: [activity.rs](crates/apex-client/src/activity.rs), [sidebar.rs](crates/apex-client/src/sidebar.rs), [sketch.rs](crates/apex-client/src/sketch.rs), [strips.rs](crates/apex-client/src/strips.rs), [attention.rs](crates/apex-client/src/attention.rs), [theme.rs](crates/apex-client/src/theme.rs)

## Notifications, the Dock and toasts

### Where notifications come from

A window's notification is not only raised by tools: the server keeps it following the window's status. It is raised when the status comes to ask for the user and lowered when it no longer does (the daemon re-derives the notifications from the statuses as they now are). The client only reads the result, so a status that asks for the user shows up on the Dock, in the sidebar button's badge and on the window's handle without the client doing anything of its own. The daemon raises a notification only when a status *changes*: a blocked window whose notification has been taken (a click in it) is not notified again while it stays blocked. That is why nothing the client shows is derived from the notifications alone. See [Program Status Protocol (OSC 7501)](program-status.md) and [Proposals: How Others Change State](proposals.md).

Sources: [lib.rs:576](crates/apex-server/src/lib.rs#L576), [daemon.rs:1547-1554](crates/apex-server/src/daemon.rs#L1547-L1554)

### attention.rs

**One set.** `attention::wanting(sessions, queue)` is the places that want the user across every session the app holds a replica of: the shown session's node and each parked one (`Acme::wants` from inside the window, `attention::wanted` from the tick). A place is in it when `activity::look` says it wants the user: blocked (whether or not its notification still stands), or done or failed and not yet seen. They are ordered by `Look::urgency` (needs you, failed, done) and, within each, oldest first by the status's `since`, which is wall-clock seconds and so comparable across sessions. After them come the bare notifications: those in the queue (below) on a window whose place is not already in the set, in queue order, each mapped to the top of its lens chain. Each entry is a `Want { tab, window, look, since }`; `look` is `None` for a bare notification.

Everything that says "something wants you" across sessions reads this set:

| Reader | What it takes |
|---|---|
| ⌘J (`Acme::next_notification`) | `attention::next_after(set, here)`: the place after the one with the keys (`key_window`), wrapping; the first when the keys are in none of them; a beep when the set is empty |
| the Dock's mark (`attention::tick` → `badge`) | the first entry's look |
| the sidebar button's badge (`Acme::other_badge`) | the first entry of another session |
| the Mac's notifications (`notify::tick`) | every entry with a look |

⌘J is bound in `shell::bindings`. It switches tabs if needed (deferring through `pending_note` if the tab is still attaching), then `take_note` dismisses the window's notification, shows the window and warps the pointer to it. Because a blocked place stays in the set after its notification is taken, pressing ⌘J again moves on to the next place and eventually comes round to it.

**Mark All Seen** (`Acme::mark_all_seen`; Go ▸ Mark All Seen, which runs the command word `Seen`; no key) reads every place `attention::unseen(node)` returns (done or failed, not seen) in the shown session as `attend` would, and sends `Unnotify` for the same places of each parked session (`Pool::mark_seen`). Blocked places and bare notifications are left.

**The queue.** Each session's notifications are ordered by `Notification::at`, a sequence number in that session's metalog, so they cannot be compared across sessions. `attention::tick`, called at the end of every 100 ms tick, collects `(TabId, [(WindowId, Seq)])` from the parked sessions (`Pool::notifications`) and from the window's own node. `advance` then updates a global `Queue` of `Note = (TabId, WindowId, Seq)`. It drops notifications that have gone and appends new ones in the order first seen. It reports news only for tabs already in `Looked`, so a session seen for the first time brings no bounce for what it already had. The queue is used for two things only: the Dock's bounce, and the order of the bare notifications at the end of the set.

**The Dock.** `tick` redraws the icon only when the first entry's look changes (`Shown`). `badge` draws the look's SF Symbol in white on a disc of its tone (`Theme::tone`), or a blue dot for a bare notification, and clears any badge label: there is no count. If news came while no app window is active, `bounce` calls `requestUserAttention:` once with the informational level. At launch, `dock_icon` sets the running icon from `mac/space-bunny-1024.png`. A forgotten-on-arrival rule applies when a session is shown for the first time (`forget_seen`): its existing notifications are marked as long seen, so they do not ping.

### System notifications (`notify.rs`)

`notify::tick(cx, set)` runs at the end of `attention::tick` and posts to the Mac through `UNUserNotificationCenter`, after Manifold's `Notifier`. The decision is the pure function `notify::step(said, open, held, now, frontmost, on)`, which returns `Post`/`Withdraw` for places; `mac` carries them out.

| A place comes to… | Posted when |
|---|---|
| need the user (blocked) | always, unless its window is in sight: apex's window is active, its session is the one shown, and the window is in the tiling (`in_tiling`: not stashed, not hidden behind a window grown over its column or row) or is the stashed window being peeked |
| be done, or failed | only while apex is not the frontmost app (`NSApplication.isActive`) |
| work | never |

- **Once per change.** A place is new when its `(tone, since)` differs from what was last seen. It is not repeated while it stands, and what was not posted because it was in sight is not posted later.
- **Withdrawn** (removed from Notification Center) when the place leaves the set, when its notification stood and has been taken (a blocked window clicked in), when its tab is closed, or when the switch is turned off.
- **No news at first sight.** What a session already held when the app first held its replica is not posted. A session that is between its tab and the window for a tick (no replica held) is left as it was.
- **Fenced sessions are quiet.** A session another client leads (`Acme::fenced`, `Pool::fenced`) posts nothing here.
- **Wording** (`notify::words`): title, the window's name as its sidebar row has it (`sidebar::title`); subtitle, the session, and "on *host*" when it is remote; body, the status's text on one line (`WindowStatus::text`, as the row's second line).
- **Click.** The delegate records `(tab, window)` from the request's `userInfo` (ignored if it is from another run of the app); the next tick activates apex and calls `Acme::go_to_waiting`, the path ⌘J uses.
- **Standing down.** `mac::centre` returns nothing when the process has no bundle identifier (a bare `cargo run` binary; asking for the centre there raises an exception), when the framework's class is missing, or when `APEX_NO_NOTIFY` is set. Authorisation is requested the first time something would be posted; posts wait for the answer and are dropped if it is refused. The switch is Settings ▸ Notifications (`theme::notifications`, the `notifications` state file, on by default).

### The sidebar button's badge

`tabs_tick` keeps `badge_shown`, a copy of `other_badge(cx)`: the first entry of `Acme::wants` that is in another session, as `Option<(TabId, WindowId, Option<Tone>)>`. `Some(Some(tone))` draws a dot in that tone, `Some(None)` draws the accent dot (a bare notification), and `None` draws nothing (see [Title bar](#the-title-bar)).

Sources: [attention.rs:1-160](crates/apex-client/src/attention.rs#L1-L160), [app.rs:2026-2056](crates/apex-client/src/app.rs#L2026-L2056), [app.rs:2085-2114](crates/apex-client/src/app.rs#L2085-L2114), [app.rs:596-598](crates/apex-client/src/app.rs#L596-L598), [main.rs:170](crates/apex-client/src/main.rs#L170), [shell.rs:276-278](crates/apex-client/src/shell.rs#L276-L278)

### Toasts

What a command printed goes to its directory's output window, which is on screen (see `Node::output`); `Next`, `Prev` and `Hits` (`walk.rs`) go through the session's current hit list (`apex_core::hits`, DESIGN.md "Hits"). Command errors go to their directory's errors window, and tool reports, such as LSP diagnostics, go to diagnostic windows. Neither of those two is opened over the user's work. `diagnostic_news` runs during sync. For each window flagged `diagnostic`, it compares the text with what this client last saw (`diag_seen`). It skips windows that are laid out and showing lines (`diagnostic_seen`: `frmax > 0`). It stashes the window if it was laid out. It then appends the new text to the window's `Toast` or makes a new one. Windows that already existed when the client first looked are primed silently (`diag_primed`); `forget_seen` and `park` reset that flag so a session shown anew is primed again.

`news(old, text, typing)` takes what was appended. If the text was rewritten, it takes the lines that were not there before, counting multiplicity. Either way it drops lines about the file being typed in (`path:` prefix), whose errors come and go with each key.

Toasts stack at the lower right, newest at the bottom, and show the last 6 lines. Each stays 8 s (`STAY`) unless hovered. Any click off the toasts dismisses all of them (`toasts_click`). B1 on a toast, or its Show All, calls `toast_show_all`, which opens the stash preview (`peek_errors`) or reveals a window already in a column. The words in a toast respond as they would in the errors window: B3 or ⌘-click calls `look_in_errors` with the position of the word in the window, so `file:line` plumbs; B2 or ⌥-click executes the word in the window's context.

Sources: [toasts.rs:1-110](crates/apex-client/src/toasts.rs#L1-L110), [toasts.rs:112-316](crates/apex-client/src/toasts.rs#L112-L316), [toasts.rs:318-362](crates/apex-client/src/toasts.rs#L318-L362), [app.rs:2155](crates/apex-client/src/app.rs#L2155)

## Process pills

`running_procs` returns the metalog's `procs` that are still running, excluding terminal shells (`ProcKind::Term`). `titlefit::choose` picks the richest step of a five-step `LADDER` of (`PathFit`, `ProcFit`) that leaves the top tag its room. The path gives way first: (Full, Full), (Short, Full), (Short, Stack), (Last, Stack), (Last, Count). The top row needs its whole text while its caret is in it, and otherwise at most `TEXT_MIN = 200` px. Path fits are `Full` (host and every crumb), `Short` (host, `…/` and the last two crumbs) and `Last` (`…/` and the last crumb); the cwd picker forces `Full`. Process fits are:

- `Full`: one pill per command name, with a count when several share a name (`groups` keeps the order each name first ran).
- `Stack`: pills stacked as cards, newest on top, up to 4 showing, `STEP = 7` px apart.
- `Count`: just a number.

The room is measured by `title_room_mark` where the bar is laid out, and a change redraws with the new fit. If anything is folded away (the path is not `Full`, or processes are grouped or stacked), hovering fans it out over the top row, so the bar never reflows under the pointer. The path fan is a card holding the whole path; the process fan puts every process on a pill of its own, wrapping within 240–720 px and kept inside the window. Fans are placed by where the parts were drawn the frame before (`Marks::drawn_procs`, `drawn_path`), because `clear` resets the marks each frame.

A pill's × is drawn only while the pointer is on the pill (`proc_hover`). Its room is always there, so the chip is its name's at rest and grows into that room as the pointer comes, and nothing beside it moves.

On a pill, × calls `kill_proc` (via the × itself on B1, or through `press_proc` for B1 or B2 on an `Atom::ProcKill`), which sends `ClientMsg::Kill` with the pid, or calls `server.kill` in process. This asks the server directly rather than running a command. B1 on the name (`proc_output`) goes to the process's output: its directory's errors window (created if missing) or the window whose buffer it replaces, else where it was run from. B3 (`proc_origin`, reached by `press_proc` on a right press) goes to the window it was run from. Both use `go_to_window`, a `Proposal::Goto` by window id that pushes the back stack. Hovering a pill shows `proc_card`: the full command in the mono face, the pid and directory, and when and where it was started. A stack or count only offers a ×, on a single-process pill.

These are processes the server started. The status pills drawn in a *window's* tag (a program's own report of what it is doing) are a different thing, drawn by `text_element.rs` and described on [Program Status Protocol (OSC 7501)](program-status.md); the sidebar repeats their text under the window's name.

Sources: [procs.rs:1-149](crates/apex-client/src/procs.rs#L1-L149), [titlefit.rs:24-61](crates/apex-client/src/titlefit.rs#L24-L61), [titlefit.rs:100-127](crates/apex-client/src/titlefit.rs#L100-L127), [titlefit.rs:171-255](crates/apex-client/src/titlefit.rs#L171-L255), [titlefit.rs:279-367](crates/apex-client/src/titlefit.rs#L279-L367), [titlefit.rs:373-430](crates/apex-client/src/titlefit.rs#L373-L430), [titlefit.rs:468-481](crates/apex-client/src/titlefit.rs#L468-L481), [sidebar.rs:368-424](crates/apex-client/src/sidebar.rs#L368-L424)

## Connection standing

`Acme::standing` classifies the window's relationship with its session:

| Standing | When | Word | Mark |
|---|---|---|---|
| `Leading` | In process, or connected and holding the layout lease | none | none |
| `Watching { leader }` | `fenced()`: the layout lease is held by another attachment or has been released | watching | eye, blue |
| `Stalled` | Remote, link still open, and its watch says the daemon is not answering | stalled | broken link, gold |
| `Offline { why }` | Link closed, or the tab's attach failed | offline | broken link, gold |
| `Coming` | Waiting on a tab that is coming up | connecting… | spinner |

Blue and gold are fixed values, not the palette's accent. They sit on the blue–yellow axis, which red-green colour blindness keeps apart, and were checked under a deuteranopia simulation (see [Themes, Fonts and Colour](themes-and-fonts.md)). A non-leading standing shows a chip (`standing_chip`) at the head of the title bar's middle, after the session's name when the sidebar is hidden; clicking it opens `standing_card_panel` with the host, the state, the ping time, the retry countdown and any unconfirmed edits. A banner under the title bar explains what the standing means and offers actions. A parked tab reports "watching" in the tab list through `Pool::fenced`.

### Who leads

No link the app makes on its own account means to lead. The window's own at launch, the tabs brought back, a session opened from the picker, a link made again after a drop and Reconnect (⌘⇧R) all say `lead: false` in their hello (see [The Attach Protocol](attach-protocol.md)), so they lead where no other client does and watch where one does. The lead is taken from another client only by the user, by attaching again meaning to (`Pool::mean_to_lead`, then `reconnect`), in one of two ways:

- **Take over**, the banner's and the card's button, as before.
- **Acting in a session that stepped aside.** A session attached while another client led (`Link::joined_watching`) takes the lead when the user acts in it: a click (`flash_watching`) or a key in its text (`typed_watching`; ⌘C and ⌘A only read, and take nothing). Looking at it takes nothing. The banner says so: "Typing or clicking here takes the lead." The key or click that takes the lead is not itself carried over, since the replica is new.

A session that had the lead taken from it asks instead, and that is remembered across a link made again by itself (`Pool::note_standing`, `Pool::stepped_aside`), so two clients do not take the lead back and forth at a keystroke. Where nobody leads, acting takes it. Otherwise typing while watching flashes the banner.

### The window's link

`link_tick` runs every 100 ms and ticks the tab's watch (see "Every tab's link is watched" above) with how the window's link stands. It sends the ping the watch asks for, turns `connected` off and on as the watch finds the daemon not answering and answering again, mirrors the round trip and the next try for the card and the countdown, and attaches again (`reconnect_now`) when the watch says so.

While the link is not up the session is read-only: `link_tick` holds the mirror log (`Log::hold`), so nothing is sequenced here that could not reach the daemon. The carets are hollow (`read_only`), a key that would change something beeps and flashes the banner, and a terminal takes no keys (`refuses_input`). The banner and the card say the session is read-only until it is back.

`unconfirmed` lists, per shard this window leads, the entries the daemon has not confirmed (`Link::unconfirmed`, counted from the snapshot the link attached with). While the link is still open, `ask_reconnect` asks before letting them go (`confirm_drop`, with "Reconnect anyway" or "Wait"), since waiting may deliver them in place. When a link is let go with such entries, their text is kept (`keep_unsent`) and put in the session's `+Recovered` window by the next link made for the tab (see [Sessions, Shards and Leadership](sessions-and-replication.md)); a `lost_note` names the affected windows for 20 s and says where the text went.

Sources: [standing.rs:19-110](crates/apex-client/src/standing.rs#L19-L110), [standing.rs:112-273](crates/apex-client/src/standing.rs#L112-L273), [standing.rs:275-546](crates/apex-client/src/standing.rs#L275-L546), [pool.rs:439](crates/apex-client/src/pool.rs#L439), [shell.rs:306](crates/apex-client/src/shell.rs#L306)

## Restarting a mismatched server

When an attach to a local URL fails with `Unsupported` (the daemon "speaks apex protocol N"), `Pool::landed` and launch both call `offer_restart`. At launch, `main.rs` records the error as `stale` while ensuring the daemon and offers the restart once the window is open. A static `OFFERED` flag limits the offer to once per launch. The offer is a warning prompt naming the daemon's protocol (parsed by `their_protocol`) and this build's `PROTOCOL`, with Restart Daemon or Not Now, and it says which of the two is the older (`restart::offer`; protocols only go up): the daemon, so restart it; or this app, left open across an update, so quit it and open the newer one, since restarting for it would put the older daemon back. Apex ▸ Restart Daemon ▸ This Mac (`restart_server_asked`) asks at any time, and counts windows with unsaved changes across this window and parked local sessions (`local_unsaved`).

`restart_server` calls `remote::stop_any` on the default socket and then `reattach_on(None)`. That reconnects this window if its session is local, calls `Pool::start` for every other local tab not shown, and reconnects other windows on that daemon. The first attach brings up a fresh server. Tabs are kept, and each attaches to a fresh session of its name. It is called Restart Daemon everywhere (`restart::RESTART`): the menu, the questions and the buttons. For a remote session, the standing card's and waiting page's **Restart Daemon** (`restart_daemon_asked`) runs `providers::deploy` and then `apex stop` on the destination, off the UI thread, before calling `reattach_on(Some(dest))`. See [Remote Hosts and Providers](remote-hosts.md) and [The Attach Protocol](attach-protocol.md) for the build id and protocol check.

Sources: [restart.rs:1-172](crates/apex-client/src/restart.rs#L1-L172), [pool.rs:398-410](crates/apex-client/src/pool.rs#L398-L410), [main.rs:827-892](crates/apex-client/src/main.rs#L827-L892)

## Keys and menus

### A key runs a word

`keys::KEYS` is the one list of keys. A `Key` is its keystrokes, as gpui writes them, and what it `does`:

| `Does` | Meaning | Examples |
|---|---|---|
| `Word(w)` | runs word `w` in the subject's window | ⌘S `Put`, ⌘R `Get`, ⌘W `Del`, ⌘N `New`, ⌥⌘N `Newterm`, ⌘⇧N `Win`, ⌘Z `Undo`, ⌘⇧Z `Redo`, ⌘X `Cut`, ⌘C `Snarf`, ⌘V `Paste`, ⌘F `Look`, ⌘E `View`, ⌘[ `Back`, ⌘] `Fwd`, ⌘M `Stash`, ⌘⇧T `Reopen` |
| `WordOr(w, strip)` | `w`, or `strip` where an input strip has the keys and something is typed | ⌘↩: `View`, or `Send` |
| `Act(act)` | something of the app's that is no word | ⌘O, ⌘A, ⌘G, ⌘⇧G, ⌃⌘S, ⌘⇧\, ⌘= ⌘- ⌘0, ⌘;, ⌃⌘F, ⌘⇧A, ⌘⇧O, ⌘K, ⌘L, ⌘P, ⌘J, ⌘T, ⌘⇧W, ⌘⇧R, ⌘,, ⌘<, ⌘H, ⌘Q |
| `Heard(says)` | not a binding: heard in `key_down` or the modifiers' handler | ⌃Tab, ⌃⇧Tab, ⌃⌥, ^F, a terminal's ⌘↑ ⌘↓ ⌘⌥C, esc in a `Look` (the first ends it, `look_done`; the second empties its argument, `look_clear`) |

A word's key is bound to the action `keys::Run { word, strip }`, and `Acme::run_word` is the one handler (see [Input](client-input.md) for where it sends each word). `Key::action` gives a key's action, `keys::bindings` (called by `shell::bindings`) makes a `KeyBinding` for every keystroke that has one, and `keys::text` writes the list out for Help ▸ Keys, with the words no key runs under it. Tests check that every word a key names is a row of `apex_core::words::WORDS`, that no keystroke is bound twice, that the removed keys (⌘P, ⌘⇧J, ⌘1 to ⌘9, ⌘⇧K, ⌘⇧[ and ⌘⇧]) stay removed, and that docs/userguide.html has every key and every word.

Nothing reads the list from a file. A settings file for keys would replace `KEYS` with what it read.

### The menu bar

`shell::menus` builds the menus: Apex, File, Edit, View, Go, Session, Window, Help. An item is made by `keys::word_item(label, word)`, whose action is `Run::word(word)`, or by `keys::act_item(label, act)`. gpui shows beside an item the first key bound to an equal action, so the key hints come from `KEYS` without being written in the menu.

| Menu | Items (the word run, or the action) |
|---|---|
| Apex | About Apex (`About`), Settings… ⌘,, Profile… ⌘<, Install Command Line Tool…, Restart Daemon ▸, Hide Apex ⌘H, Quit Apex ⌘Q |
| File | New ⌘N (`New`), New Terminal ⌥⌘N (`Newterm`), New Win ⌘⇧N (`Win`), New Web Page (`Web`), Open… ⌘O, Put ⌘S, Putall, Get ⌘R, Reopen Closed Window ⌘⇧T (`Reopen`), Close Window ⌘W (`Del`) |
| Edit | Undo ⌘Z, Redo ⌘⇧Z, Cut ⌘X, Copy ⌘C (`Snarf`), Paste ⌘V, Select All ⌘A, Copy Reference ⌘⇧C (`Addr`), Find… ⌘F (`Look`), Find Next ⌘G, Find Previous ⌘⇧G, Run a Command… ⌘P |
| View | View Another Way ⌘E (`View`), Send What Is Typed, or View ⌘↩, Outline (`Outline`), Show/Hide Sidebar ⌃⌘S, Show All Sessions ⌘⇧\, Bigger Text ⌘=, Smaller Text ⌘-, Actual Size ⌘0, a grey note that these zoom a web page under the pointer, Enter Full Screen ⌘;, Enter Mac Full Screen ⌃⌘F |
| Go | Windows… ⌘⇧A, All Sessions' Windows… ⌘⇧O, Outline… ⌘K (the window's outline by its scrollbar, pinned), The Window's Tag ⌘L (`Acme::tag_focus`: the caret at the tag's end, the pointer warped to it), Back ⌘[ (`Back`), Forward ⌘] (`Fwd`), Next Notification ⌘J, Mark All Seen (`Seen`) |
| Session | New Session… ⌘T, Rename Session… (`session_edit_start`), Reconnect ⌘⇧R, Close Session (It Stays on Its Host) ⌘⇧W, End Session… (`ask_end_session`) |
| Window | Stash Window ⌘M (`Stash`), Minimize to Dock (`Window::minimize_window`), Zoom (`Window::zoom_window`), Exit (`Exit`) |
| Help | Apex User's Guide (`show_guide`), Keys (`show_keys`), Show Logs (`show_logs`) |

File ▸ Close Window is apex's window, the ringed one: `Del`. The Mac's window is closed by Window ▸ Exit, the word, which parks the session as it always did. gpui hands a menu named "Window" to AppKit as the app's windows menu, so the Mac lists the app's windows under these items.

Session ▸ End Session… is the word `End` behind a prompt (`Acme::ask_end_session`), as Apex ▸ Restart Daemon asks. `End` typed or chosen in the palette asks nothing.

`menu_tests` in `shell.rs` check the order of the menus, that no item says "tab", that every item that runs a word runs a row of the table, and that every bound key is beside some item. The `Heard` keys cannot be beside an item, since they are not bindings; Help ▸ Keys lists them.

### About and Help

`help.rs` writes three scratch windows in the shown session with `Node::written`: `+About` (the version, `apex_server::BUILD_ID` and `PROTOCOL`, what the session's daemon said of its build from `restart::said_of`, and `help::CREDITS`), `+Keys` (`keys::text`) and `+Logs` (the paths of the app's log and this Mac's `apexd.log`). `show_logs` also opens the two logs with `New path` when the session is on this Mac, and reveals them in the Finder when it is not.

`show_guide` finds docs/userguide.html with `help::guide`: `Contents/Resources/guide/userguide.html` in the app bundle, where `mac/build-app.sh` copies the guide and its pictures, or the repository's copy when run from a build directory. If the shown session is on this Mac and a rule offers `Web`, it runs `Web PATH` and the guide opens as a page in the session. Otherwise it runs `open PATH`, and the guide opens in the Mac's browser.

Sources: [keys.rs](crates/apex-client/src/keys.rs), [shell.rs](crates/apex-client/src/shell.rs), [help.rs](crates/apex-client/src/help.rs), [words.rs](crates/apex-core/src/words.rs)

## The tick that drives the chrome

Several pieces of chrome change without user input: parked links, links coming up, window statuses, notifications of other sessions, toasts expiring. They are re-evaluated on a 100 ms loop started in `Acme::over` in `app.rs`.

```mermaid
flowchart TD
    T["100 ms tick (app.rs)"] --> SP["spinners: web_focus_tick, any_working, waiting"]
    T --> SW["switcher_commit if ctrl released unseen"]
    T --> ST["strip_tick (native pointer)"]
    T --> TB["tabs_tick: tab names, notified, words, statuses, badge changed?"]
    T --> LK["link_tick: wake probe, retries, flashes"]
    T --> TO["toasts present: redraw to expire"]
    T --> AT["attention::tick: queue, the set, Dock mark, bounce, notify::tick"]
    PW["parked link wake"] --> TE["Pool::tend"]
    TE --> TB
```

`tabs_tick` compares three things with what was last drawn: a tuple of (id, URL, notified, word) for every tab; the statuses of every session's windows (`status_windows`, shown tab and parked ones) as (tab, window, text), with each session's looks (`activity::look` of its places, which change when a status is seen though its words do not), together with the current minute whenever any exist; and the sidebar button's badge from `other_badge`. The minute makes the sidebar's ages ("now", "3m") redraw as they pass. It is the only thing that redraws the window when a parked session or a background attach changes a tab, a status or the badge. The same tick calls `attend_finished` (see [How work stands](#how-work-stands-activityrs)) and keeps spinners turning: it notifies while a window is working (`any_working`) or waiting on a tab (`acme.waiting.is_some()`).

Sources: [app.rs:1698-1755](crates/apex-client/src/app.rs#L1698-L1755), [app.rs:2008-2056](crates/apex-client/src/app.rs#L2008-L2056), [pool.rs:189-218](crates/apex-client/src/pool.rs#L189-L218)

## Tests

The chrome's unit tests are small and pure:

- `pool.rs`: which URL pairs map to the same tab.
- `attention.rs`: the set's order across two sessions, blocked staying after its notification is taken, bare notifications at the end, a notification on a window showing a face, ⌘J's walk (`next_after`), what Mark All Seen marks; queue order, first-look suppression, and re-raised notifications.
- `notify.rs`: `step` (in sight and not, frontmost and not, each tone, once per change, withdrawal, first sight, the switch), the wording, and that the framework answers every selector used while a bare binary stands down.
- `watch.rs`: the link's watch, with the clock passed in (see above).
- `standing.rs`: `hopeless`, that only leading says nothing, and when acting in a watching session takes the lead.
- `pool.rs`: also that a session whose lead was taken is not one that stepped aside, and that a failure keeps its reason and says where.
- `restart.rs`: protocol parsing, and that the offer says which side is the older.
- `toasts.rs`: the `news` diff rules.
- `sidebar.rs`: `age` and `shortened` for a status's age and cut, `split_name`, and `shown`.
- `titlefit.rs`: the ladder gives way path first and then the pills, processes group by name in first-run order, a short path keeps its last crumbs, and a fan is placed by the previous frame's marks.

The server side of notifications following statuses is tested elsewhere (`apex-tool/tests/tool.rs`, `apex-server/tests/server.rs`). The rendering and gpui wiring, including the badge, have no automated tests.

Sources: [pool.rs:662-689](crates/apex-client/src/pool.rs#L662-L689), [attention.rs:162-199](crates/apex-client/src/attention.rs#L162-L199), [standing.rs:647-671](crates/apex-client/src/standing.rs#L647-L671), [restart.rs:174-181](crates/apex-client/src/restart.rs#L174-L181), [toasts.rs:346-362](crates/apex-client/src/toasts.rs#L346-L362), [sidebar.rs:709-739](crates/apex-client/src/sidebar.rs#L709-L739), [titlefit.rs:483-537](crates/apex-client/src/titlefit.rs#L483-L537), [tool.rs:262-266](crates/apex-tool/tests/tool.rs#L262-L266)
