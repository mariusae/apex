# The model, taken whole

November 2026. A look at apex's interaction model as one thing: whether
it is coherent, what could be removed, and what should be added. It
follows the performance audit (PERFORMANCE.md) and the interface audit
(UX.md), and draws on both.

It comes from reading the code and the design documents and from two
screenshots, not from daily use. Weigh it against the hand.

**In one line:** the core holds and is coherent; what has grown round
it is not. Apex has one strong idea and about three interfaces laid
over it, and most of the faults the two audits found are in the seams
between them.

---

## The one idea

acme's grammar is three things:

- a **subject**: what is under the pointer;
- a **verb**: a word;
- an **object**: some text.

Everything good in apex is that grammar carried further: plumbing,
tools as peers, lenses, sessions that outlive their window.

Each of the three has sprung a leak.

### The subject has nine definitions

What a key, a command or a click acts on is decided separately by
`key_view`, `key_window`, `key_term`, `key_down`, `menu_edit`,
`window_at_pointer`, `view_key`, `command_target` and `scroll_wheel`.
Between them they consult the pointer as gpui last saw it, the pointer
as the system reports it, the last text selected in, the window that
is ringed, the view with the caret, what "had the keys before" a
toast, and where a warp is headed.

Every routing fault in UX.md was two of these disagreeing: the caret
in one window and the keys in another; ⌘↩ sending or not by where in
the window the pointer was; ⌘W closing a window nothing marked.

*This one is mended: there is one definition now (below, "Nine
definitions of the subject, for one", as built).*

### The verb has seven spellings

`Put` is a word in the tag, an icon, a menu item, ⌘S, a row in ⌘P, an
entry in the B4 menu, and a builtin. Each has its own path through the
code, its own rule for what it acts on, and its own wording (Put,
Save, "Save this window's file").

*This one is mended: the seven are one declaration read seven ways
(below, "Words that say what they are, once", as built).*

### The object stops at a page's edge

In a web view B2 and B3 do nothing, Look and Edit do not apply, and
the caret and the ring are borrowed. The window used most, an agent's
conversation, is the one where the grammar is suspended.

---

## What to remove

### Nine definitions of the subject, for one

*Decided: the ring is the subject, and warps stay. How apex moves the
pointer is part of how it feels in the hand, day to day.*

One rule: **the ring and the pointer are always in the same window.**
Either can lead. The mouse moved, the ring follows it. The ring moved
by apex -- a new window, a Look, a close, ⌘P -- the pointer follows it,
by a warp. That is acme's behaviour, said as a rule.

What follows from it:

- one function decides the subject, and the nine that decide it now
  ask that one; a test holds that what is ringed is what a key, a
  command and a click act on, for each kind of window;
- a key that moves the ring -- to the window left, right, above, below
  -- is a warp too, which is keyboard navigation with no second kind
  of focus;
- a warp's hazards are mended where they are (the second click on a
  Del; a terminal not told it has the keys), not by taking the warp
  away.

*As built* (`subject.rs`). `subject::decide` is the one function. It is
told where the pointer is, resolved already to what is there (`Place`:
a text and the strip that takes its keys, a terminal, a page, a page's
header or scrollbar, a toast or a panel, the ground), where a warp is
taking it, whether a field has the keyboard, what the subject was, and
the last text selected in. It says the window, whether that window is
ringed (`marked`), the text with the caret, the terminal with the keys,
whether a page has them. It knows nothing of gpui, and a table tests
it: for each kind of place, what is ringed is what a click, a key and a
command find.

The app keeps what it said (`Acme::subject`, brought up to now by
`settle`: when the pointer moves, on the tick, as a warp goes, and by
every key before it acts). The ring, the carets, the window whose
notifications are attended to and the terminal told it has the keys are
read from that one value, so the indicator and the routing cannot
differ; and ⌘W, ⌘M, ⌘S, ⌘R, ⌘F, ⌘G, ⌘↩, ⌘P, the Edit menu, typing and
the windows' menu ask it and nothing else. Of the nine, `key_view`,
`key_term`, `window_at_pointer` and `command_target` are gone, with
`pointer_on_window`, `kept_target` and `warp_onto`; `key_window` reads
the subject; `key_down`, `menu_edit` and `view_key` ask it. (A click,
the wheel and a drop are where they happen, by `locate`, which the
subject's `Place` is made of.)

- **One fallback.** With no window ringed -- the pointer on the ground,
  the sidebar, the title bar, a column's tag, the top row -- the
  subject's window is the last selected in, unmarked. What only looks
  or opens may use it: ⌘F, ⌘G, ⌘P, the windows' menu, `New`. What
  destroys, moves or goes to a file may not, and beeps: ⌘W, ⌘M, ⌘S,
  ⌘R; and cut, paste, undo and redo are done where the caret is or not
  at all.
- **Under a warp the subject is where it is headed**, from the moment
  the warp is asked for until it lands: the frames it waits for the new
  layout and the glide it rides, to a terminal as to a text.
- **A field with the keyboard** (a palette's, a tag's being renamed)
  has the typing and the Edit menu; the ring stays where the pointer
  is, and nothing is stashed from under it.
- **Not built:** the keys that would move the ring to the window left,
  right, above or below. apex is worked with the mouse.

### Five of the six palettes

⌘P (windows), ⌘⇧O (windows in every session), ⌘O (files), ⌘T
(sessions), ⌘P (commands) and ⌘⇧J (what waits) are one box with six
scopes. Today they are six implementations: some wrap at the ends and
some stop, three matchers, page keys in two, and a wheel that scrolls
the text behind two of them.

*As built, since:* two of the six are gone. ⌘P's list of this
session's windows is the windows' menu (⌘⇧A; `finder.rs`,
MODERN.md), a popover and not a palette, which lists the other
sessions too, by name; and ⌘⇧J's list of what waits is no more -- the
sidebar shows what waits. The palettes are four: ⌘⇧O, ⌘O, ⌘T and ⌘P.

*And since:* they are one list under four contents. `list.rs` holds
the cursor, the rows in view, the keys, the wheel and the pointer's
rule, and the four and the windows' menu use it: all stop at the ends,
all have the page keys, all match with `apex_core::fuzzy`, none lets
the wheel past, and each one's key again closes it. What each lists,
how it ranks beyond the score, and how it is drawn stay its own; they
are not yet one box with scopes.

### "Tab"

It is the client's word for a session it has attached. The File menu
says tab; everything else says session. One noun.

*As built:* the menu bar says session (Session ▸ New Session…, Close
Session, Go ▸ All Sessions' Windows…). The types keep their names
(`TabId`, `Pool::tabs`).

### Three of the five ways to change session

The sidebar, the title bar's strip, the overview (⌘⇧\\), ctrl-tab, and
⌘T (⌘1 to ⌘9 are gone already). Keep the sidebar (to see them), ctrl-tab (to go back),
and the one palette (to go by name).

### apex's words in column tags and the top row

*Decided: the tags are typed into, and stay.*

`New Cut Paste Snarf Sort Zerox Delcol` in every column's tag, and
`Newcol Newterm Win Web Kill Putall Exit End` in the top row, are
apex's, not the user's. What is left to settle is small:

- the words these rows begin with are a setting, in the profile, so
  that they are the user's own;
- `End` and `Exit` are not among the defaults: a word that ends the
  session is not one ⌥-click from `Newcol`.

*As built:* three settings of the session's, made with `apex set` in
the profile: `Tag.top`, `Tag.column` and `Tag.window`, the words the
top row, a column's tag and a new window's tag begin with. A tag is
given its words when it is made, and is the user's after: a setting
changed rewrites only the top row and the column tags that still read
as they were made, which is how a profile, run once the session is
laid out, sets the tags of the session it is making. A session there
already keeps its text. The top row's own words are `Newcol Newterm
Win Web Kill Putall`; `Exit` and `End` do what they did, typed.

### The trackpad chord's accident, not the chord

*Decided: the chords stay.*

⌘ or ⌥ pressed while B1 is down pastes or cuts at once. The accident
is one case: the modifier followed by a key -- a selection swept and
⌘C pressed before the finger lifts.

- **In a text** the chord is made as the modifier goes down, as now.
  A key that then comes with it still held undoes the chord and is the
  shortcut. Nothing is slower.
- **In a terminal**, where a paste cannot be taken back, the chord
  waits for the modifier to come up, or the button.

*As built* (`Trackpad` in the client's app.rs): a key that comes first
in a terminal is no chord; in a text the undo is one undo, the
selection as it was and the clipboard what it was before a cut.

### The server inside the app

`Backend::Local` is a second server carried in the client, with its
own paths through `sync`, `after`, plumbing and resize. ARCHITECTURE.md
already marks it for removal.

### Most pages

Under "What to add", the first.

---

## What to add

### Documents: markdown drawn by apex

*Decided, and being built: DESIGN.md "Documents" is its account.*

An agent's conversation and a markdown file's preview are web pages.
They become **documents**: a window's body drawn as what its markdown
says, by apex's own text drawing.

- **The buffer is the markdown, and stays the only thing there is.**
  Every rune drawn is a rune of the source and knows which, so B1, B2
  and B3, sweeps, Look, Edit, the hints and an address all work on a
  document as on any text. It is drawn richly -- real headings, lists,
  code blocks, tables -- and copied plainly.
- **Only where a tool asks, and read only there.** A flag on a body,
  which a tool sets on a face it has put on a window (a lens). A file's own window is never styled;
  there is no way from here to syntax colouring.
- **No styles from tools.** A tool writes markdown; the client draws
  it. Three containers stand for what a conversation has that markdown
  has not: a prompt, an aside, a fold.
- **The status is not in the text.** A document ends with how the
  work behind its window stands, drawn from the window's status: one
  account of it, for the pill, the sidebar and the foot of the
  conversation. Any tool that says its status has it.
- **By the agent tool, from general parts**: a document body, the
  status at its foot, an input strip. No agent's panel in the client.

Not AppKit's attributed strings or swift-markdown: they parse, which
is the easy half (`pulldown-cmark` already does it here), and what
draws their result is another native view, with a page's faults. Zed
draws markdown in gpui and keeps every drawn run's place in the
source; that is the idea taken, and none of its code (it is GPL).

What goes when the conversation is a document: pages that do not take
their own keys and the strips over them; the scripts put in a page for
its scroll, selection and the pill to its end; the page built again on
a change of session. A page stays for the web, and for a markdown file
with what a document does not draw: HTML beyond the little it has, a
diagram of a kind it does not read.

### A Del that loses nothing

DESIGN.md's first principle: *nothing is ever lost; silent discard is
a bug*. A dirty window closed is gone.

Let Del put a window on a shelf of what was lately closed, which
empties in time. Then:

- no "modified" warning, and no second Del to mean it;
- no armed state that nothing shows;
- "open what I just closed" is the shelf;
- undo for the layout is the same idea, one step on.

*As built, a part of it:* there is now a list of what was lately
closed (the windows' menu, ⌘⇧A; ⌘⇧T opens the last again;
`finder::Closed`, MODERN.md). It remembers where a window was, and what
was in it only when that is nowhere else -- text not saved, a window of
no name, errors, a tool's -- which it keeps for a day. A file comes back at the line it showed, from the disk; a
directory and a page as they are now; a terminal as a new shell where
it was -- its program resumed when the program said how (an agent's
conversation), its last command never run again -- and a transcript as
a new Win there. A terminal's output is not kept, and nothing is put
back where it stood. Del still warns of a modified file: the text would
be there for a day, and the warning could go.

### `+Recovered`

The same principle, for what was typed while the link was down. It is
promised in DESIGN.md §4.4, and built now, in two parts. While a
session's link is not up nothing is typed into it at all: it is
read-only, as one that watches is. And what was typed in the moment
before the loss was noticed, which the daemon never confirmed, is put
in the session's `+Recovered` window when it is attached again: one
scratch window, a section a buffer -- its name, and the text.

### Words that say what they are, once

Each builtin and each tool's verb declares, in one place:

- what it does, in a line;
- the other names people look for it by;
- whether it destroys something.

From that one table come the menus, the palette's rows, the hints
under ⌘ and ⌥, tooltips, and which commands ask first. A tool's verbs
join it through the rule that offers them.

"A key runs a word" is already how ⌘↩ works. Make it true of every
key: the shortcut table becomes settings, and a menu is a list of
words with the keys bound to them beside.

*As built:* the table is `apex_core::words::WORDS`, in the core, since
the leader, the server and the client all perform words. A row is a
word: its name; what it does, in a line; the other names people look
for it by; what it destroys, if it destroys something; who has a hand
in performing it; where it applies (anywhere, in a window, in windows
of some kinds); the icon it draws as in a tag; and, for a word that
means different things by where it is run, each place and what it
does there. `Send` says its three.

The seven spellings, now:

| Was | Is |
|---|---|
| `plumb::BUILTINS` | the table's rows that are the leader's or the server's, made at compile time |
| `Node::resolve` and `Node::builtin`'s match | a match over `LeaderWord`, the leader's rows as a type: every one has an arm and nothing else has |
| `Server::perform`'s match | the same, over `ServerWord` |
| the client's intercepts in `execute_from` | the same, over `ClientWord` (`Acme::client_word`) |
| `commands::ABOUT` and `OWN` | gone: ⌘P's rows and what they say are the table's (`Acme::rows_for`), and the B4 menu lists from the same rows |
| `icons::VERBS` | gone: a word's icon is the one its row names; `icons.rs` keeps the drawings |
| `shell::menus()` and `bindings()` | an item is a word with its key beside it; the keys are one list (`keys::KEYS`), each naming the word it runs |

The compiler holds each performer's match to its list, and a test
holds each list to the table, both ways. Other tests hold the rest:
every row says what it does; no two share a name or another name; a
key's word and a menu item's word are rows; every bound key is beside
an item; the user's guide has every key and every word.

What destroys: `Get` (what was changed and not saved), `Del`,
`Delete`, `Delcol`, `Kill`, `Exit`, `End`. Not `Put`: it is what
saving is, and the server will not write over a file changed under it
unasked. Such a word says what it destroys beside what it does, and
is never run by default: ⌘P lists it after every match that destroys
nothing unless it was typed whole, and where it is the first row all
the same no row is chosen until the cursor goes to one; the B4 menu
never opens with one under the pointer. Nothing is asked, but by
Session ▸ End Session…, which is a menu's item and not the word.

A key runs a word: ⌘S is `Put`, ⌘W `Del`, ⌘C `Snarf`, ⌘F `Look`, ⌘M
`Stash`, ⌘⇧T `Reopen`, ⌘E `View`, and so the rest; ⌘↩ is `View`, or
`Send` in an input strip. What is no word stays an action (the
pickers, the overview, the sidebar, the text's size, Settings, quit).
The menu bar is Apex, File, Edit, View, Go, Session, Window, Help;
"tab" is said nowhere in it.

Not built, and left on purpose:

- **The keys as settings.** `keys::KEYS` has the shape; nothing reads
  it from a file.
- **A tool's verb's own line.** A rule cannot carry one without a
  change to the protocol, so a tool's verb says what its rule says
  (whose it is, or what it runs). The bundled tools' few verbs that
  stand in apex's tags and menus have rows in the table instead.
- **Tooltips**, and the hints under ⌘ and ⌥ beyond what they already
  took from the table (a word's line, for the word under the pointer).

### The address as the common currency

`apex://SESSION/…` names a window or a file at a line. Let it also:

- name a range, a selection;
- be what a notification and a status point at;
- be what a tool takes as an argument, in place of copied text.

"Send this to that agent" is then plumbing an address. Nothing new is
needed for it.

*As built, since:* an address is a name and an Edit address,
`NAME[:ADDRESS]`, and the name need not be a path: `%12` is a window,
`%12%conversation` a face of it (a lens: no window of its own, and
with no id), and a section of either is to be
`:@ID`, of the outline a tool gave its text. A terminal is read by one
as a buffer is, its commands its sections. `Edit =@`, on ⌘⇧C, writes
the reference of what is selected. DESIGN.md's "Names" is the design
and says how much of it is built.

### One model of attention

Toasts, `+Errors`, a tag's status pill, notifications, the Dock's
badge and ⌘⇧J's list are six surfaces over two ideas: something
happened, and something needs you.

One kind of event, with how pressing it is and where it came from.
Shown once where it happened, and once in the list.

*As built, since:* ⌘⇧J's list is gone, and the list is the sidebar: a
session's mark on its disc, and its windows that want the user coming
out under it (MODERN.md). Five surfaces.

*As built, later:* "something needs you" is one set now
(`attention::wanting`: the places whose look wants the user, in every
session the app holds, the most pressing first). The sidebar's marks,
⌘J, the Dock's mark, the sidebar button's badge, a stashed card coming
out and the Mac's notifications (`notify.rs`) are all read from it or
from the rule under it (`activity`), so they cannot disagree about a
blocked window that has been looked at, as they did. What remains
separate is "something happened": toasts and `+Errors` for
diagnostics, which are not places and are in no set; and a tool's bare
notification, which has a place at the set's end but no look.

---

## Is it coherent?

| Layer | |
|---|---|
| Replicated state, sessions, who leads | Coherent, and held to its principles |
| Tools as peers; plumbing; rules | Coherent. The protocol has several ways to do each thing (ARCHITECTURE.md) |
| Lenses and input strips | Coherent and new: the best idea added since acme. A lens is a face of its window now, not a second window in its place, so "which window" has one answer |
| The subject: focus | Coherent now: one answer (`subject::decide`), and the ring is drawn from it |
| Verbs | Coherent now: one table of words (`words::WORDS`), read by everything that lists or performs one |
| Pages | A foreign body inside the grammar |
| Palettes, switching, attention | Accreted: each answered a real need by itself |

What was designed from a principle holds. What was borrowed — the
Mac's conventions, Manifold's chrome, the web — was each fastened on
with its own rules.

---

## Where to start

1. **Documents.** They bring the window used most back inside the
   grammar. Being built.
2. **One function for the subject**, under the rule that the ring and
   the pointer are in the same window. Built: `subject.rs`.

Both take away more code than they add. Most of what is left open in
UX.md, and several items in PERFORMANCE.md, are symptoms of one or the
other.

Then, in whatever order suits: the one palette; Del that loses
nothing, with `+Recovered`; the table of words (built:
`words::WORDS`); one model of attention.

## Decided

1. **Column tags and the top row are typed into.** They stay; their
   first words become a setting, without `End` and `Exit`.
2. **The trackpad's chord stays.** Its accident goes: a key after the
   modifier undoes the chord.
3. **The ring is the subject; warps stay.** The ring and the pointer
   are always in the same window. Built (`subject.rs`), without keys
   that move the ring between windows.
4. **Documents**: markdown drawn by apex, the buffer the only thing
   there is, only where a tool asks; the conversation first, a
   markdown file's `View` with it.
