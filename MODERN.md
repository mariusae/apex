# apex as a modern Mac app (the `modern-mac` branch)

An experiment in the UI, after Manifold (`~/src/manifold`). What makes
apex apex is untouched: acme's tiling and its rectangles (which are
shared state, in the log), tags that are text you type into and B2,
the three buttons and their chords, plumbing, the sessions and the
daemon. Everything here is drawn inside the rectangles the tiling
gives, or beside them, with one deliberate exception: the stash (below),
windows put away out of the tiling, which is the core's
(`Layout::stash`, protocol 37).

## What changed

- **Settings** (⌘,, Apex ▸ Settings…; `settings.rs`): a window of the
  app's, as Manifold's -- the appearance (Match System, Light, Dark),
  the theme, the fonts, the text's size and the switches that were the
  View menu's (a terminal's colours lifted where they don't read on its
  paper, the cursor's blink and its smooth movement, the layout's
  animations). The session's setup, its profile, is ⌘⇧, (Apex ▸
  Profile…). The View menu keeps the text's size (⌘+ ⌘− ⌘0), the
  sidebar, the stash and the overview.
- **Look.** Four palettes, each a light and a dark (Acme's the same in
  both), the appearance choosing which (`theme.rs`; Apex until another
  is chosen): Apex (what was Classic: acme's make -- cream paper, pale
  blue tags, a yellow selection -- toned down, in the hues of go.dev's
  playground), Acme (acme's own colours, for a reader who needs its
  contrast), and Manifold's Terra (linen and walnut, a sage accent,
  sienna and indigo for B2 and B3) and Spectrum (Claude's white pages
  and clay, its blue for B3). Settings shows each as a small apex in its
  colours: windows in a column, a text with a selection and B2's and
  B3's sweeps, a terminal printing in its sixteen, the keys' window
  ringed. Each is a handful of key colours from which the rest follows
  (`make`); every one but Acme keeps orange-for-red and blue-for-green
  where it matters (the terminal's ANSI, apex diff's lines) and B2's and
  B3's sweeps apart under a deuteranopia simulation, as a test holds
  them (Spectrum's own terminal red and green were 26 apart: it has the
  colour-blind sixteen). A palette chosen before and gone since
  (Alabaster, Xcode, GitHub, Nova, rsms) comes back as Apex. A grey
  header over each window, hairlines for acme's black borders.
- **Fonts** (Settings ▸ Fonts, `fonts.rs`; Apex until another is
  chosen), one choice for text windows and tags, mono windows and
  terminals, the sidebar, the palettes and menus, and pages (previews,
  apex diff, as `--apex-font` and `--apex-mono`), with a prose face for
  pages' running text -- a preview's, an agent's conversation
  (`--apex-prose`; what the user wrote to an agent is in the sans, the
  agent's words in the prose) -- Apex Serif in Apex, Lucida Bright in
  Humanist (Apex Serif where it is not installed), the text's own in
  System: Apex
  (Apex Sans 13/17, Apex Mono 13/16), System (SF Pro with its high
  legibility set and tabular figures, 14/20; Terminal's own SF Mono at
  Medium, 12/16, the Regular being thin) and Humanist (Lucida Grande
  13/17, Menlo 12/16: what Apex was before), and Holm (Holm Sans 13/17,
  Holm Mono 13/16, Holm Serif for the prose, the sans with a Medium, each as wide as Apex's face of its kind: a second family made from
  the Go fonts, `exp/holm`, which `mac/build-app.sh` builds into the
  assets). Apex Sans,
  Apex Serif and Apex Mono are apex's own, and all it brings
  (`exp/type`). The sans is the Go sans (whose
  heights and weight are Lucida Grande's, given open widths in
  place of Arial's, its letters, figures, points, signs and spaces set as
  wide as Lucida Grande's in either weight (but an `I` and a `J`, which
  are Go's own), so a line is as long and the text as large; its bold's stems a little over Go's stem and a half,
  as Lucida Grande's were made for a screen of many pixels; a figure two spaces wide, so columns
  of them and indents line up; its dots round, a point's, a comma's head,
  an i's, with Go's square ones kept as its stylistic set 1, `ss01`,
  which nothing in apex asks for yet; and the chevrons prompts are made
  of, `❯` and its like, which the three draw alike; the signs a
  program is read by drawn to be told apart at a text's size, in the
  three alike -- a grave that stands alone long and leaning, no accent
  and no quote, a caret and a tilde the size of signs, a brace that
  is a wave (each half curls round from its hook, comes in, and goes
  out to the point, which goes out past the curls, or they are all of
  it: Intel One Mono's idea, in a drawing of the faces'
  own), with room on the side its point is on, so it is no parenthesis
  and does not run into one; a bracket with longer feet in the room it
  had, so it is no parenthesis either; a parenthesis that is a pen's
  stroke, bowed further, heavy in the middle and thin at its ends, so
  it is no stem beside an l's or a bar's, where Lucida Grande's, a
  shallow bow of a stem's weight from end to end, was one more of
  them (the mono's is Go's, which bows as far); and the sans's `+ < > =` as
  large as Lucida Grande's in their room; a colon between two figures
  (a time's, `19:03:47`) raised to the middle of their height, where a
  colon's own place is a small letter's and a tenth of the em low --
  the faces' `calt`, a glyph for a glyph, which apex asks them for --
  but none of a place in a file's (`main.rs:12:5`), where the first is
  after a letter and the rest are left as it is; and the x of `0x1F`
  raised the same way, by the same rule, and a little smaller than a
  letter, with room over it and under, so a number in sixteens says
  so before its digits do (not `10x10`'s, nor a word's); two signs side
  by side nearer, by the same `calt`, in the sans and the serif: each
  has Lucida Grande's room, which is a text's, and in it `->` and `>=`
  and `||` are two signs each, so beside another, or beside what
  encloses (the `!` of `cfg!(`, a closure's bars), a sign is a glyph
  with that side less (but a hyphen beside a hyphen, a flag's), and
  what encloses nothing is further apart the same way, `()` and `[]`
  and `{}`, where it was an oval and feet that met (the mono's are in
  their cells); a grave around a word with a quote's room, not a
  figure's, and less of it at its left, which its lean takes from the
  word before it; the signs of mathematics and logic
  (`∀ ∈ ∅ ∧ ⊆ ⇒ ⊢ ⟨⟩ ⌈⌉ ⟦⟧ ℕ` and their like, where the system found
  Menlo's beside the mono and Apple Symbols' beside the serif) one
  family in all three, as heavy as the face's `=`, on the line its `+`
  is on, angle brackets a bracket's height and deep, so they are no
  parentheses and no `< >`, upright in an italic but for what encloses
  and what is among `=` and `<`; a middle dot, a bullet and a `¬` on
  that line too, where a dot between words was as high as one between
  figures (`exp/type/maths.py`); its italic a
  cursive one, as its authors make a humanist sans's -- no narrower,
  and with no strokes in or out, but its arches leaving their stems low
  and thin (`h m n r`, and a `u` turned about), one bowl to its `a d g q`
  and that turned about to its `b p`, an `f` that goes under the line,
  the rest the roman's leaning: `exp/type/italic.py`). The serif has the sans's heights, stems,
  points and signs, so the two sit on a line together: its letters are
  Go Mono's, let out of their cell to widths of their own and apart as
  the sans's are, their thin strokes Go Mono's (a screen's contrast: a
  book's hairlines go at 13 pixels) and their serifs cut to half a stem
  or so; its italic is a cursive one, the sans's one-storey `a` and the
  rest narrower, with a turn of the pen into and out of a stem, and has
  the mono's cursive letters as its own second set (below). The
  mono is Go Mono without its serifs, at the text's own size -- its cell
  at 13 is Menlo's at 12, so a line holds what it did -- and its italic
  is the roman leaning, its stems cut flat, but for a one-storey `a`, an
  `f` that descends, and the pen's turns in place of an `i`'s and an
  `l`'s bars. Stylistic set 2, `ss02`, is the italic as a hand writes
  it, for the asking (Settings ▸ Fonts, "Cursive
  italics in Apex Mono and Apex Serif", the one switch for both; off at
  first, kept in the `cursive` state file; to gpui as the mono's feature
  and the prose's, to pages in `--apex-mono-features` and
  `--apex-prose-features`): its
  small letters as wide as the roman's (as its authors' own mono italic
  is: narrower ones stand apart in their cells), with a short turn of
  the pen into and out of a stem,
  and those that would still be the roman's, `e f k v w x y z`
  (`exp/type/script.py`), made of the same parts, so a `v` is a
  stem and flag and a `y` a `u` with a `j`'s tail; the serif's `ss02` is
  those eight, at its own widths and in its own weights, its `x` two
  strokes that turn where the mono's is one and a plain one across it. It draws the box and block characters to the height of a
  terminal's line, so that they join; what it has not, Menlo draws
  (`fonts::behind`), then the symbols font. A page's code is at the mono's
  size (`--apex-mono-size`). ⌘+ and ⌘− (View ▸ Bigger, Smaller, and in
  Settings) take the text a pixel bigger or smaller a step, the mono
  faces in proportion, line heights to whole pixels; ⌘0 back to the
  set's own size. Kept, as the set is. (Over a page at an address the
  three keys are the page's zoom: "A web window's basic set".)
- **Full screen, apex's own** (`fullscreen.rs`; ⌃⌘F, View ▸ Enter
  Full Screen): the window over the whole of its screen where it is --
  gpui's simple full screen, borderless, in no Space of its own -- the
  menu bar and the Dock hidden until the pointer goes to them, and the
  title bar up in the menu bar's place. The menu bar comes only for the
  pointer at the very top edge, not anywhere in its height, where apex's
  bar is -- macOS's auto-hiding would show it over the session's chevron
  and take the click: the bar and the Dock are hidden outright, handed
  back to macOS at the top edge or the Dock's, and hidden again once the
  pointer is clear of both and no menu is open (`bars_tick`). On a screen with a camera's
  notch the bar is the band beside it (`safeAreaInsets.top`, 32 on a
  14-inch MacBook Pro), split round it, nothing behind the camera: the
  sidebar's card and the session lead the left wing, and the directory,
  the processes and the top row fill it in that order as far as they
  fit, the rest going to the right wing before the stash, each shown as
  richly as the two wings allow (`choose_split`). Kept as the window is: opened there
  again, its frame from before the one to come back to. The green button
  is still the Mac's own full screen, in a Space of its own.
- **Tags as title bars.** The window's name in the primary ink, a
  medium weight; the commands after it in the secondary. Column tags
  and the top row are all secondary. A header's caret is not drawn
  while it only rests at the start.
- **Handles as document dots** (`text_element::dot`): hollow clean,
  filled dirty, gold stale; live rings it in the accent and lights its
  middle; working turns a spinner's arc round it. A notified window's
  header takes a pale tint of the accent, as Mail tints a flagged row.
  Another session wanting the user is said by its avatar's mark alone
  (pjw's face, which once said it, is gone). Column boxes are
  drag grips; the
  session's square, having nothing to drag, is bare.
  B1 on the top row past its text drags the Mac window, as a title bar
  does.
  All still acme's layout boxes: B1, B2 and B3 on them as ever. A
  window grown to the whole column with others hidden behind it has a
  square handle; alone in its column it stays round.
- **One subject** (`subject.rs`). What a key or a command acts on is
  said in one place, `subject::decide`, and the ring and the carets are
  drawn from what it said: the window the pointer is in is ringed and
  is the one acted on, and under a warp the one it is headed for. With
  no window ringed (the pointer on the ground, a column's tag, the top
  row) what only looks or opens goes to the last window selected in --
  ⌘F, ⌘G, ⌘P, the windows' menu -- and what destroys, moves or goes
  to a file beeps: ⌘W, ⌘M, ⌘S, ⌘R, cut, paste, undo. A page's header
  and its scrollbar are their window's, and ring it.
- **The caret says where the keys go.** Every text's caret is a plain
  dark line, but the one the keys go to (the subject's: the text under
  the pointer; none on no window, or while apex is not in front)
  is the accent blue, a little wider, blinking as iOS's does -- solid for
  half a second after a key, a click or the pointer coming to it, then
  on and off every 530 ms (Settings ▸ Behaviour, the blink off: steady). Its
  smooth movement (Settings ▸ Behaviour; off at first, to live with) has it glide where it
  moves, over 90 ms, as Neovide's and Ghostty's cursor shaders do -- the
  terminal's cursor too, where the keys go -- and go with the text at
  once when the text itself moves (a scroll, a window gliding). A
  header's shows at its start too while it is the one. It is as tall
  as the ink -- the tallest ascender to the deepest descender, a pixel
  over each way -- centred on the line, not the line's height, which a
  tag's air makes taller. The window is drawn again only when the caret
  changes.
  A terminal's cursor is the same caret: the accent's, blinking, where
  the keys go, and the plain dark one where they do not (a hollow box
  once its program has ended).
- **Pointers.** The system's, not Plan 9's: the arrow over text as over
  everything else (a click in apex's text does far more than place an
  insertion point, which is all the I-beam promises), the open hand over
  what drags (a window's handle, a column's box, the session's) and the
  closed hand everywhere while one is held; a page keeps its own.
- **Scrollbars: a line and a bar.** acme's lane, down a body's left
  under its handle (#13): the handle's dot and the scrollbar on one axis
  (`SPINE`), so a window opened a little by its box is a few points from
  its scrollbar, as in acme. The lane is room of its own (`LANE`, the
  text 16 in), in text, document, terminal and page windows alike. What
  is drawn in it is apex's own (`lane.rs`), where it was the Mac's
  overlay scroller, a rounded pill that came and went: a hairline down
  the lane's middle for the body's whole height, the track (the
  secondary ink a quarter of the way out of the paper: 1.4 to 1 on light,
  1.6 on dark), and on it a bar 3 points wide with square ends, from
  where the text in view starts to where it ends as acme's scrollbar
  says it, never shorter than 14 points. Both are always there -- the
  lane is a tool the mouse aims at, and nothing in it fades in or out.
  With the pointer in the lane the track is darker, the bar's resting
  ink (darker and no wider: still a hairline): the whole lane takes a
  press there, not the bar alone, and the track says so.
  The bar is in the secondary ink, four fifths of it at rest and all of
  it in use: while the pointer is in the lane, a button scrolls there,
  or the text moves, and 0.4 s after (`Acme::scroller`,
  `lane::in_use`) -- one frame asked for when that is over, none at
  rest. A text that all fits has the track alone. The track, the bar
  and a Look's ticks are an odd number of points wide about an axis
  half a point off a whole one, so their edges are on whole pixels at
  1x and 2x. An input strip's lane is empty until what is typed there
  is more than it shows. B1 B2 B3 in the lane are acme's scrollbar.
- **A Look's places in the scrollbar** (`lane::ticks`,
  `Acme::look_ticks`): while a look goes on in a window, every place
  its word is in the whole text -- not only those in view -- is a tick
  in the window's lane, as far down it as the place is through the
  text, which is how the bar is placed (a document's too: its rows are
  placed by the runes they start at), so a tick is on the bar when its
  place shows. A tick is a short line across the track, 7 points by a
  point and a half, in B3's ink (the sweep's words': the wash the
  places have in the body is too pale for a line); an outline's stops
  are circles and its failures diamonds, so they differ in shape as
  well as ink. The one the
  selection is on is as wide as the lane (13). Places nearer than a
  tick is tall are one tick, so there are never more than the lane has
  rows of pixels. They are made from the places the body's marks
  already have (`look_marks`: found once a word and a version, in the
  whole text, and only while a look goes on -- typing in the body
  looks for nothing) once a word, a version and a lane's height, and
  kept. A page says where its places are (`look:` over its IPC, with
  the marks; up to the 5000 it marks); a terminal's client knows only
  the place the host last found, and ticks that one. A tick is no
  target: the lane's buttons are acme's over it.
- **Cards on a ground.** Each window is a card inset in its space, its
  outer corners rounded, on a ground a step below it that shows where
  acme drew black borders and under the column tags and the top row; no
  hairlines, tone parting a tag from its body. A window's tag inks its
  name's directory in the secondary, its last part in the primary, and
  its commands faintly until the pointer is on the tag (the column tags
  and the top row likewise). Selections and sweeps are softly rounded.
  B2 and B3 sweeps (and their pills) are drawn as a chat app draws a
  link: a pale wash of the button's colour -- the blue for B3, the
  action's orange for B2 -- with the text in that colour, deepened to
  read on it, and corners a little rounder than a selection's.
  The window the keys go to has a soft ring in the accent.
- **The title bar is the top row** (`main.rs`, `title_bar`), as a
  modern Mac app's: across the whole window, the window's buttons, the
  sidebar's button, the session (`titlebar.rs`), a divider, then acme's
  top tag, as editable as ever. The session is its name in bold -- a
  click makes it a field, return renames the session on its daemon --
  and a chevron that drops the sessions down (this one checked, New
  Session after them; a click goes to one).
  Its bare parts move the window and a double click there zooms
  it; the tiling's line for the top tag lies above acme's area (the
  row's rectangle starts a line up), the tag drawn in the bar instead.
- **Sidebar** (`sidebar.rs`; hidden until View ▸ Show Sidebar), as Manifold's: the
  sessions as vertical tabs in a card inset from the window's edges,
  running up round the window's buttons and its own toggle, one with
  them as Reflect's is (the title bar -- the top
  row, the stash -- is the rest's, right of it) -- every known host's, under the host's name
  (this Mac first) when there is more than one: those open in the app
  as their tabs, the others fainter (a ring for a disc), a click opening one. Each host is
  asked for its sessions in the background as the sidebar shows and
  each minute it stays (what it had last shown until it answers, and
  kept, marked unreachable, if it does not; the pointer on a host with
  nothing open here has an × to forget it).
  *A session is a row*, 30 high: its initial on an 18-point disc and
  its name at 13, under it what its tab is doing when it is not simply
  up, else its host. No session's row has a ground but the pointer's
  faint one, the shown one's neither: that one is told by its disc in
  the accent and its name in the full ink, medium; the others' discs
  are grey and their names in the secondary ink. B1 shows it, B3
  renames it, the pointer on it has an × that lets it go and brings its
  card up beside the sidebar. New Session, the last row, opens the
  picker.
  *The shown session's windows are under it, one flat list*, 10 in from
  its row so the tree reads: a row a window, 28 high -- one glyph in a
  16-point box and its name at 13, nothing else.
  All of them: those in the tiling in its order, column by column, a
  little more room (8) where a column ends and no heading; then,
  fainter under a hairline, those out of it -- hidden behind a window
  grown to its column or the row, and stashed, the latest put away
  first. A window is one row, whatever face it shows, named for what
  shows. The glyph is the
  window's kind (the sketches' icons), unless the window has something
  to say: how its work stands, by the one rule (below, *How work
  stands*) -- three dots, a light going along them, while it works
  (lit as far as it says it has come, when it says); one dot when it
  wants the user, its colour why (gold: it needs you; blue: done;
  red: failed), until seen; else, modified, its handle's filled dot.
  The wave is the one thing in the sidebar that asks for frames, and
  only while a row shows it. A file's name is its path
  from the session's directory, cut in its middle when it is long
  (`crates/⋯/sidebar.rs`: its first folder kept as an address keeps
  its host, `webbar::fit`), a page's what the page calls itself, a
  terminal's its label and its directory's last part. Only a window
  that wants the user says more, on a second line (what it waits
  for, and since when); anything else
  is on the card the pointer brings up once it has rested on the row
  (`card::summary`, drawn as a sketch's tile: name, place, lines,
  note). The window with the keys has the one raised pill, the only
  raised thing in the sidebar; no other
  row has a ground but the pointer's faint one. A click reveals a
  window and lands on it, as taking a notification does (a stashed one
  comes back); the pointer on a row has a × that closes it. The last
  of them is New, a plus in the dim ink: what New does in the last
  column's tag. What runs for the session is not here: its pills in
  the title bar are enough.
  *Every session's disc carries how its work stands*, the shown one's
  too: one mark over its upper right, cut out of the disc by the row's
  ground -- a dot in its tone for the most pressing of what wants the
  user there, else a hollow ring while any window of it works (an
  agent, a build that says so), still; nothing otherwise.
  *The other sessions stay idle but for what wants the user*: one not
  shown lists none of its windows, except those that want the user
  (blocked, looked at or not; done or failed and not yet seen), which
  come out from under its row as rows like any window's, each saying
  what it waits for and since when, a click going to it in its
  session. A window that merely works there does not come out, nor
  one whose failure has been seen.
  *The foot*: under the list, which scrolls as one, a quiet row with a
  chevron at its right, which opens the windows' menu over it (also
  ⌘⇧A; below).
  Shown or not by the title bar's button (⌃⌘S, View ▸ Show/Hide
  Sidebar), it stands beside the content; hidden, the content has the
  whole window. Nothing brings it out by itself (the pointer at the
  window's edge once did, over the content, on Liquid Glass): the button
  is always there. There is no tab strip.
- **The windows' menu and what was closed** (`finder.rs`): the
  sidebar's foot's chevron or ⌘⇧A (Go ▸ Windows…) opens a
  browser's tab search, a popover over the foot (in the middle of the
  window, where the palettes come, when the sidebar is hidden): a
  search field, then *Open windows* (this session's, the latest used
  first, five and Show all), *Sessions* (the other sessions, a row
  each by name -- its disc and its one mark as the sidebar draws
  them, its host at the right when it is elsewhere -- to switch to:
  the app's other tabs, the latest settled on first, then those known
  on their hosts and not open, fainter, which picking opens; five and
  Show all; nothing of a session's windows), *Recently closed* (this
  session's, five and Show more), and rows leading on -- All
  sessions' windows (⌘⇧O), Files (⌘O). What is here before what is
  elsewhere, the open before what would have to be opened again.
  Typed in, it is one list over this session's windows, the sessions'
  names and the closed, ranked by the fuzzy score, a window before a
  session and a session before the closed at equal scores; a window
  of another session is not found here (that is ⌘⇧O). After those,
  the sections it matches of the window the keys were in (its
  outline, by title, or the window's name and the title: `lib
  parse`). The sessions are the sidebar's own rows, read when the
  menu opens and again as its caret blinks; a keystroke only ranks,
  and no session is walked. Typed in, its last row is what was typed
  itself, "Open “x”": plumbed as B3 on the text would be in the window
  the keys were in -- a path opens, an address goes -- so Return with
  nothing matching does something (⇧↩ is that row from any other; ⌘⇧O
  ends the same way); and after it, for a name that could be a
  session's and is none's on this session's host, "New session “x”",
  which makes one as ⌘T's picker does. ⌘P was the finder over this session
  alone, a palette of its own: the menu has its place, and the key
  is the command palette's now. A window
  closed -- Del, ⌘W, a tool's delete: noticed as the layout loses it --
  is remembered per session on this machine (`recent-files`, the last
  fifty, each once by what would be opened): a file with the line it
  showed, a directory, a page with its address and name, a terminal
  with its directory, its label, its last command and how its program
  said it is brought back (below), win's transcript with its
  directory. Any other window -- one of no name, a scratch window,
  errors, output, a tool's, and a file closed with changes not saved --
  is one whose text is nowhere else, and it is kept with its text: the
  window as a session's dump has it (`dump::Kept`: its tag, its label,
  its marks, its selection), in a file of its own beside the list
  (`closed/`, the user's alone to read), for a day. Then it goes, text
  and row; a file's row stays, as the file on disk. Only an empty window
  nobody named is not remembered; and a face taken away is
  no window closed (a window closed is remembered as its own body,
  whatever face it showed). Windows that go in a session while the app's
  window shows another are noticed when it is shown again. Opened
  again (a row of the menu, or ⌘⇧T, File ▸ Reopen Closed Window, the
  command `Reopen`, for the last): the file at that line, the
  directory, the page; a terminal whose program said how it resumes
  is a new terminal there running that, as a restored one does (its
  row says "resumes"); any other terminal a new shell where it was
  ("new shell" -- its last command is never run again); a transcript,
  Win there; a window kept, with its text, untitled and unsaved still
  when it was. A file's unsaved text (its row says "unsaved") is put over
  the file as it is now, so an Undo is the file, and a file another has
  written since is stale, as ever, and merged at Put; with the file open
  here again it is put in that window, one change to undo. A tool's
  window starts its tool again when it said how and the tool is gone, as
  a restored one does; else it is what it showed. What is open again is
  closed no longer -- but for unsaved text, which a file open again has
  not got.
- **Palettes.** The picker (⌘T) and the lists that come with it in the
  middle of the window (⌘⇧O, ⌘O, ⌘P -- the command palette, which was
  ⌘⇧P) are drawn as the windows' menu is, one kind of thing with it: a
  popover's card 360 wide, centred across the window, its top 30% of
  the way down, over a light scrim; a 38-point search row with a
  magnifying glass, a popover's rows (26 high, the text at 13.5, what
  follows in the secondary ink). They were Manifold's command palette
  once, 560 wide with taller rows. The
  chosen row, in every list, wears the colours of what choosing it does,
  as the B4 menu's does (`shell::chosen`): B2's faint wash, ink and a bar
  at its left where it runs a command (⌘P), B3's where it goes to a
  place or opens a thing (the windows' menu, ⌘⇧O, ⌘O, the picker, the folder and path
  pickers, ^F's list, the session menu, the outline by a scrollbar);
  in a list with no keys, the row under the pointer. The pickers'
  rows -- these four and the windows' menu -- are gone through one
  way (`list.rs`): the cursor stops at the ends, and ⌘↑ ⌘↓ or Home
  and End are the first and the last; ↑ ↓, ^P ^N and ⇧Tab Tab move by
  one, PageUp and PageDown by a view (twelve rows in a palette,
  eighteen in the menu); a heading or a note is stepped over; the
  wheel moves the rows and nothing behind them; the pointer chooses
  the row it is on once it has moved, so a list that comes up under it
  chooses nothing; the key that brought a picker up puts it away, and
  another's brings that other in its place; what is typed is matched
  by one scorer (`apex_core::fuzzy`); and a foot says what Return does
  to the row chosen, and escape. Where a list
  already is (the session shown, ⌘⇧O's tab) is a ✓ in the quiet ink;
  the heading being read, in the outline by a scrollbar, has the
  accent's circle at its left, as its stop has in the lane. What is anchored to a thing -- the B4 menu, the
  session menu, the pickers, ^F's list, the outline, the cards -- is a
  popover, one chrome for all (`shell::popover`): rounded 9, the
  palette's half-pixel hairline, one nearer shadow, rows 26 high at the
  palette's 13.5 (the path picker's and ^F's in the face of the text
  they list, ^F's a line of it high); a foot, where a list has one, is
  under a hairline with its keys at the right; a list emptied by a
  query says "Nothing matches". Every overlay fades in over 90 ms, as
  the B4 menu always has.
- **Maximizing** (`tiling::colfull`, `colmaximize` and their kin, the
  core's). B3 on a window's box is acme's again: the window grown to
  the whole column, keeping its place in it, the others hidden behind
  it (`Column::full`); B3 again or B1 gives them back exactly where
  they were. Its handle is square while others are hidden. B2
  maximizes as acme's B2 does: the others in the column down to their
  tags, which show, so it needs no mark; B1 on the maximized window's
  box gives each back the size it had (`Slot::premax`). Adding a
  window to the column, closing one, dragging or growing gives the
  hidden ones back first; going to a hidden window does too.
- **The stash** (`shelf.rs`, `tiling::stash`): one for the session, not
  a column's. ⌘M (View ▸ Stash Window) puts the window the keys go to
  away -- out of its column, its space going to a neighbour as a closed
  window's does; `Stash` typed and run in a tag does the same (it is
  not in the tags as drawn). The stashed windows show at the title
  bar's right end as their tags made small, bunched like a hand of
  cards, the latest on top. The pointer on them, or a scroll over
  them, fans them out, and the one under the pointer (or scrolled to)
  shows below the bar: the window itself, live, at the size it had
  (at least 480 wide and 320 or two fifths of the window tall: one put
  away as it was made, an errors window, may have had a line or two;
  such a window comes back with an even share of its column, too).
  The pointer can go onto it and work in it as in any window --
  select, snarf, B2, B3, type, scroll -- and it stays stashed (a Look in
  it is found and shown there, the mouse going to it there); the fan
  closes a quarter second after the pointer has left the cards and the
  preview, not while a button is held. A window worked in there (a
  click or a key in it, or a toast's Show All) is brought forward as
  the fan closes -- rightmost, the first card met next time -- not while
  it is open, where its card moving would take the preview away. A click on a card, or B1 on the
  handle in the preview, brings the window back where it was -- under the window it was under, at the share of its
  column it had, or at the foot of the active column if its own is
  gone. The sidebar lists them last, fainter, with the windows hidden
  behind a grown one, and a click there does
  the same. That is the only way back but one: whatever goes to a
  stashed window (a Look, the plumber, the finder, a notification)
  brings it back too. The finder and `apex win list` list stashed
  windows where they stood.
- **ctrl-tab** (`switcher.rs`) walks the sessions as Manifold's ⌥⇥
  walks its spaces, most recently settled on first: a press begins on
  the session before this one, each press more goes one on
  (ctrl-shift-tab one back), and nothing is shown or switched while it
  goes. Control let go quickly, the window goes to the one chosen,
  sliding in from the right over the one it replaces (which slides out
  to the left, drawn from its replica for the moment it takes; from the
  left when the last step was back) -- a tap is the session before, two
  the one before that. Held a fifth of a second (Manifold's moment), the
  cards come up over the window, a panel in its middle: a card a
  session, in the walk's order, in rows of four (three rows at once;
  more scroll with the ring), each the session's sketch (`sketch.rs`,
  the sidebar's preview's) over its name, its host when it is not this
  Mac, at the label's right the session's one mark (the dot or the
  ring its disc has in the sidebar), and under it the window that
  makes it so and what it says. The one chosen is ringed in the accent;
  the presses, the arrows and the pointer once it has moved (cards
  coming up under a pointer at rest choose nothing) move the ring, the
  window behind staying as it is. Control let go, return, or a click on
  a card goes to the one chosen; escape puts the cards away where the
  walk began. A session not connected yet has a card with what its tab
  is doing in its picture's place, and is being connected when it is
  gone to. The sketches are made when the cards come up and again when
  a session changes, not each frame, and nothing in them moves.
- **⌘⇧\\ (or ⌘') shows every session** (View ▸ Show All Sessions), as Mission
  Control shows the windows: a grid of cards over the window, on an
  opaque ground, in the sidebar's order -- the cards ctrl-tab's walk
  shows (one component, `switcher.rs`'s `card_cell`: the session's
  sketch over its name, its host and what waits there), all of them at once and as large as the window allows,
  so each tile has room for more of what its window says: up to eight
  of its lines where the walk's small cards show three, at the same
  size of type. The window shrinks into its card as the grid comes up,
  drawn small and live for that moment (`miniature.rs`) and dissolving
  into its sketch. One ring, the accent's, is on the card chosen -- this
  session's at first -- and is at once on the one under the pointer or
  the arrows' next. A click or return goes to it, its window growing
  out of its card to fill this one; escape, a click off the cards or
  ⌘⇧\\ again goes back to this one the same way. The cards are made
  when the grid comes up and again when a session changes, as the
  walk's are; standing still, the overview asks for no frames.
- **Web windows** (`webbar.rs`) have a header of their own in the tag's
  place, as the Claude app's browser does: the handle (every button and
  drag of it as any window's -- it moves, grows, maximizes), the address, what the page calls itself, and then Del and back and
  forward, flowed on after them as a tag's icons are after its name
  (back and forward only where there is a page to go to, as a tag has
  Undo only with something to undo). The address is drawn and answers
  as a path does in any tag, its parts the other way about: the host in
  the ink, what follows it dim -- each step of its path, then its query
  and fragment -- and no scheme: in its place a small globe, as the session's
  directory's folder says where a path starts -- the folder's size, set
  as it is, apex's own drawing as the folder is (a round, one meridian
  and the equator). It was `//` drawn as one mark before the folder was. (Plain http to anywhere but this machine
  keeps its scheme, which says something; a file's address is a path,
  its name the bright part.) The page's title follows, quieter still,
  as much of it as there is room for; an address too long for its room
  has its first steps put away behind `/⋯`, its host always whole.
  One click on the address brings down, as a path's does, a list under
  it: the way up (the address a step shorter each time, to its site),
  then where the view has been and could go on to, the latest first.
  What is typed narrows it; return goes to the one chosen, or, nothing
  matching, to what was typed as an address. B3 on a part goes to the
  address as far as that part. A double click makes the address a field
  (all selected; one click, where there is none yet); return goes there
  (a bare host gets https://, a path is the host's file), escape or a
  click elsewhere leaves it. The tag is still the core's underneath -- its first word
  the address the page follows -- only not drawn. `Web` with nothing
  given or selected makes a blank page, its address field ready to type
  in (the core allows a web window with no address for it).
  A page stands on the editor's own ground where it can (`web.rs`,
  `canvas`). Its view is told the theme's light or dark as its
  appearance, whatever the system's is, so a page with both
  (`prefers-color-scheme`) shows the one the editor is in; and a page
  drawn in that scheme has no white canvas of WebKit's under it, so one
  that sets no background shows what the editor paints behind it (the
  column's ground for a page from the web, the paper for one from a
  buffer), before it has loaded and past its ends as well. A page in
  the other scheme keeps WebKit's canvas, as a browser shows it: a
  plain page that declares no `color-scheme` is light and its text
  black, so in a dark theme it stays black on white, not black on
  dark; a page that is dark only stays dark in a light theme. A page
  with a background of its own is as it is anywhere. Nothing of a
  page's styles is changed, and none is made dark that did not ask.
- **A web window's basic set** (`web.rs`, `webbar.rs`, `zoom.rs`): what
  a page needs to be worked with, and no more -- no tabs, bookmarks,
  passwords, extensions, reader or downloads; a page that wants a
  browser is sent to one.
  *Zoom.* ⌘+ ⌘− ⌘0 with the pointer over a page at an address are that
  page's (WebKit's page zoom, a browser's steps from 50% to 300%), and
  the text's anywhere else; a page from a buffer is set in the editor's
  faces and follows the text. A site's zoom -- its host and port -- is
  remembered for every page of it and across launches (`pagezoom`). The
  header says the size, dim, for a moment after it changes.
  *Open.* The page in the Mac's browser: an icon in the header after
  back and forward, and a command in the palette. Not offered for a
  page that browser could not reach (another host's loopback, which
  only apex reaches through the session's proxy; a file on another
  host; a tool's page), and the word run all the same says why in
  +Errors.
  *A page that does not come* says so where it would be: its address,
  what went wrong in a line (cannot connect, no such host, timed out,
  a certificate not trusted; else as the system says it), and Get to
  try again. Drawn by apex in the view's place -- not a page, and not
  in the history. Its handle stops pulsing at once. Back from a link
  that failed is the page the link was on.
  *A link that wants a window of its own* (`target=_blank`,
  `window.open`) opens a web window beside, in the page's column; an
  address of another program's (`mailto:`, `tel:`, an app's scheme)
  goes to the Mac. Both only on a press in the page: what a page asks
  for by itself is refused, and said in +Errors.
  *Inspect* (the palette, or typed and run; no icon) opens WebKit's
  Web Inspector on the page, in a window of its own. Nothing of it is
  on in any view until it is asked for there.
- **The app as the Mac's handler** (`opens.rs`, `mac/Info.plist`): the
  `apex` scheme is apex's, so an `apex://SESSION/…` address in a note
  or a chat comes back to where B3 on it would go; and apex is among
  the apps that open text, source, folders and any other file -- an
  alternate, never by itself a file's default -- so `open -a Apex
  path`, the Finder's Open With and a drop on the Dock icon open the
  file in the session shown, as B3 on its path would, a folder as its
  directory window. A path is this Mac's: with a session on another
  host shown, the window turns to the session on this Mac used last;
  with none open, +Errors says why not. What arrives before a session
  is up -- the launch it caused included -- waits and is opened then.
- **Letting a session go.** The pointer on a session's row in the
  sidebar shows an ×, as the
  tabs had: the tab goes, the session stays on its host.
- **Column edges.** The line between two columns takes the ↔ pointer, and
  a drag of it moves only the line (`tiling::rowmovecol`, what the
  column box's resize does): the columns either side wider and narrower,
  never shuffled, and a click on it does nothing.
- **Placement preview.** While a handle is held -- a window's, a
  column's, or the line between columns -- where it
  would land were it let go now is shaded in the accent, as Manifold
  shows where a dragged sheet would go. It is the drop itself, done on a
  copy of the layout (`Node::drag_window_preview` and its kin), so what
  is shown is what happens.
- **Programs resumed through a server restart** (`apex_server::resume`,
  the Program Resume Protocol, OSC 7577, as Rex has it): each terminal's
  shell gets a token of its own (`OSC7577_TOKEN`), and a program in it
  that says the command to bring it back -- signed with the token, so
  output from a file or a remote host cannot -- is kept with the
  terminal in the session's dump (the user's alone), when the session's
  `Resume.programs` names it (claude, codex and agy unless set; off keeps
  none). A genuine report of another, or of a process not the user's or
  not on that terminal, clears it; its process gone when the shell
  prompts again clears it, and so does the program saying so. When the
  daemon starts the session again, at the restored shell's first prompt
  (or two seconds on, a shell that marks none) `apex resume TICKET` is
  typed there: the ticket, the user's alone, holds the command and its
  directory, and `apex resume` goes there, says what it resumes, takes
  the record as its own, and becomes the program, its arguments never a
  shell's to read. apex's hooks report Claude Code, Codex and Antigravity at their
  session's start and as prompts are sent -- `claude [its options]
  --resume ID`, `codex resume [its options] ID`, `agy [its options]
  --resume ID`, once the agent has
  written the session down (at its first prompt; till then the agent
  started afresh, its options as they were) -- a prompt, a resume or a worktree it was started
  with left off, print mode, `codex exec` and `agy` subcommands not reported -- and clear
  when the user ends the session, not when its terminal goes. The record
  is said in the terminal's own state as well (`TermOp::Resume`, as it
  changes), so a client knows it of a terminal it closes: its recently
  closed offers that terminal again, and the daemon makes it
  (`ClientMsg::TermAgain`, `Server::term_again`) exactly as it makes a
  restored one -- a shell where it was, the ticket typed at its first
  prompt -- if `Resume.programs` still names the program.
- **Restarting the daemon** (`restart.rs`), as Manifold offers: an
  attach that finds this machine's daemon of another version (which
  this Apex cannot talk to) offers, once a launch, to restart it --
  saying which of the two is the older, since an app left open across
  an update is, and restarting for it puts the older daemon back -- and
  Apex ▸ Restart Daemon does whenever asked (one name for it, in the
  menu, the questions and the buttons): a submenu of this Mac and
  each host attached to this launch, each saying its daemon's protocol
  and build and whether that is this app's (or that it could not be
  reached), the host's restarted by putting this apex there and
  stopping its daemon, every tab on it attaching again. Both say first what goes
  with it: a server that keeps its sessions (DESIGN.md §12) has them
  back, windows and unsaved changes, the programs in its terminals
  ending; one from before that ends them (changes not saved counted,
  when it can); and the tabs stay, each attaching to its session again
  or to a fresh one of its name. A server of this
  protocol is asked to stop; one of another, which may not read our
  Stop as a Stop, is signalled, once the process at its socket's far
  end is seen to be an apex server on that socket
  (`remote::stop_any`). Nothing starts a second server over an old one
  any more: that took its socket and left it running, unreachable,
  with its sessions (`ensure_daemon`).
- **Force click is B3.** A trackpad pressed hard (macOS's "look up")
  turns the B1 press it began as into a B3 press where it is, before
  anything is swept: its release looks, or opens what the plumber finds.
- **Pills.** ⌘ held puts what a ⌘-click (B3) would take under the
  pointer -- the selection when the pointer is in it, else the word it
  would look for or open -- on a pill in B3's sweep colour, its text in
  the sweep's ink, the pointer a hand; ⌥ held, what a ⌥-click (B2) would
  run, on a pill in B2's. In tags as in bodies, and only with the
  modifier held.
- **Tag lines** are six pixels taller than a body's (`TAG_PAD`): the
  tiling's font height is theirs. The pad is the tag's, once, over its
  first row and under its last, not between them: a tag of `n` lines is
  a tag line and `n - 1` rows (`tiling::tag_height`, the client's
  `Info::tag_row` a body's line, `tag_row_height`), its rows a body's
  line apart, and a click in the pad is its nearest row's. What is drawn a
  tag's line high -- the handle's box, a selection, a sweep, a pill --
  still is, reaching into the pad over the first row and under the
  last, so a one-row tag is drawn as it always was. Text is centred by its ink, not by
  the face's ascent and descent (`ink_lift`: a face keeps room over its
  ascenders for accents, so text centred the usual way sits low), so
  there is as much air over the ascenders as under the descenders, in a
  pill as in a line; a folded window's card, a little shorter than the
  line, has its line and handle centred in it.
- **No list of what waits.** There was one (⌘⇧J, File ▸ Waiting for
  You…, `waiting.rs`: every window wanting the user, in every session,
  most pressing first, and a row of the windows' menu leading to it).
  It is gone, with its key: the sidebar is where what waits is seen --
  a session's one mark on its disc, and under a session not shown its
  windows that want the user, each saying what it waits for and since
  when, a click going there. ⌘J, the Dock's mark and the sidebar
  button's badge go by the same places the sidebar marks (below, *What
  wants you is one set*).
- **⌘P** (`commands.rs`) is a palette of commands to run in the
  subject's window (the one ringed, else the last selected in): the words in its tag, its tools (the B4 menu's),
  what was run lately anywhere in the session, and apex's own, fuzzy-
  matched (the pickers' scorer; apex's own by their other names a
  little behind, and by what they say after every name); return runs
  one there as B2 would, or what was typed. Every match is listed,
  twelve in view. Go to in All Tabs moves to ⌘⇧O. *Since:* what it
  lists and says is the table of words' (below, *One table of
  words*).
- **Windows glide** (`glide.rs`): what the tiling moves -- a grow, a
  stash or a recall, a drag, a close -- is drawn part of the way from
  where it was to where it is, for a sixth of a second; one that appears
  opens down from its top. Resizing the OS window or switching session
  snaps. A gliding window's terminal keeps its size, and its text its
  scroll, until it lands.
- **Empty columns** say what to do there, faintly, in the middle of
  them (where there is room): ⌘⇧A to go to a window, ⌘N for a new window,
  ⌥⌘N for a terminal (Newterm), ⇧⌘N for win, ⌘P for every command. Drawing only: the
  column's ground takes the buttons as ever.
- **Errors as toasts** (`toasts.rs`): a command's errors still go to its
  errors window, but that window is made in the stash (as every
  diagnostic window is: a language server's, a script's
  `apex new -diagnostic`) and what is new in it shows in a toast at the
  app's lower right, with Show All (the
  window shown in the stash's preview and left stashed, the pointer on
  the toast's first line there, selected; B1 anywhere on the toast
  does the same) and ×; it goes after eight
  seconds unless the pointer is on it, and at once on a click anywhere
  off the toasts (in a page too). An errors window brought back is
  written to as before.
- **Session previews**: the pointer on a session's row in the sidebar (not the
  one shown's) brings a sketch of its screen up beside the sidebar, over
  its name, its host and what waits there
  (`sketch.rs`): not its text drawn small, which is too fine to read and
  says less for it, but its windows where the tiling has them, as
  Manifold's space switcher draws a space -- each a tile with its
  handle's dot, what kind of window it is (a file, a directory, a
  terminal, a page, an agent's conversation, errors), its name and
  where it is; the window last worked in ringed in the accent, and the
  stash's count under it. ctrl-tab's cards are the same drawing.
- **A window's card** (`card.rs`): in a tile's body, what the window
  says for itself in a few lines, as Manifold's summary has a block --
  `card::summary(node, window)`, from the replica alone, so a window in
  a session not shown has one. A terminal says its last command and
  how it ended ("running 12s", "took 2.1s", "failed after 5.0s (exit
  2)", from its prompt marks; a shell that marks nothing, its last
  row), and so does `win`'s transcript, a terminal in this too, from
  its outline of commands; an agent's conversation what was last asked and the last line
  of the answer; a file its lines where it is scrolled to, and
  "modified"; a directory its first names and how many; an errors
  window its last lines; a page its site; a window showing a face with
  nothing of its own to say (a preview) what its own body has, under
  the face's name. Any window
  whose program or tool says how its work stands (its status) has that
  as its note, with how long it has waited when it asks for the user --
  so a tool that reports a status has a card for nothing. A tile shows
  as many lines as fit at a size that reads (10 px; fewer rather than
  smaller), a command's and a file's in the fixed face, and one too
  small for any keeps its bar; the kind's large faint icon is for a
  window with nothing to say. A tile's bar begins with how its
  window's work stands (a dot in its tone when it wants the user, a
  hollow ring while it works -- still: a sketch asks for no frames),
  else with its handle's dot; a note that failed or waits on the user
  keeps its icon by it (the triangle, the shield, the question, the
  lock) as well as its ink.
- **Prompt marks** (OSC 133): a terminal's shell marks each command's
  prompt, output and end as it comes, with nothing set up and nothing
  of the user's written (`shellmarks.rs`): zsh by a `ZDOTDIR` of apex's
  whose `.zshenv` reads the user's own first, bash by `PROMPT_COMMAND`,
  fish before 4.0 by a command at its start (4.0 marks its own), rc by
  its rcmain. Each stands down, at its first prompt, where something
  marks prompts already, so nothing is marked twice; `apex set
  Newterm.marks off` turns it off; `eval "$(apex shell-integration
  zsh)"` is the same lines for a shell on another machine. A shell
  that marks its prompt's end (`B`) and does not say the command has
  it read from there, whole. The terminal carries the marks
  (`TermOp::Marks`, protocol 33): ⌘↑ ⌘↓ go from prompt to prompt, a
  command that failed has a mark in the gutter by its prompt, in the
  terminal's red, and ⌘⌥C copies the last command's output.
- **^F completes inline** (`completion.rs`): the path fragment before
  the caret goes to the server (`Candidates`, protocol 34, answered to
  the asker alone), what its candidates share is typed in at once, and
  when more than one is left they are listed under the caret (over its
  line, when the window's foot leaves no room below). Typing
  goes on into the text and narrows the list; ↑ ↓ choose; return or tab
  takes the one chosen; a slash typed, escape or a click elsewhere puts
  the list away. One candidate is simply typed in, a directory with its
  slash, a file with a space after, as acme's ^F does. A completion done
  is done: the next list (a directory's names, say) comes only with the
  next ^F. No more lists in the errors window.
- **A window's outline in its scrollbar** (`lane.rs`, `outline.rs`): a
  page's scrollbar is a text's, in its lane down the page's left, B1 B2
  B3 acme's, and every window with an outline carries it down that
  lane -- a page its headings (the page says them, `web.rs`'s
  `TOC_SCRIPT`, and the client showing it passes them on to the
  session; two or more), a previewed document its headings, a text
  what a tool gave it, a file its language server's symbols, a
  terminal its commands, a conversation its turns -- always, not only
  under the pointer. Whoever said it, it is read in one place
  (`Node::outline`; the next entry but one below). At rest it is the
  outline's structure, not its items (`lane::marks`). A stop of the top
  level -- the shallowest the outline has: a prompt, a first heading, a
  command -- is a circle on the track where it stands in the text,
  darker than the bar. Stops nearer each other than 9 points are a
  run: the track made 5 wide, round-ended, in the track's own soft
  ink, for as far as they go, the bar (3) lying over it the darker,
  narrower thing; the deeper stops in a run are not drawn one by one,
  nor are stops of the top level that crowd each other (a long
  terminal's commands are a run, not a smear of dots). A deeper stop
  standing alone is a small circle. What is exceptional keeps a mark
  of its own however crowded: a command that failed is a diamond in
  the failed tone, its shape saying so before its red does; the stop
  the view is at is a circle in the accent (a scrollspy). Drawn the
  track, the runs, the bar, a Look's ticks, then the marks; made when
  the outline changes, the view comes to another stop or the lane is
  another, and kept between (`Acme::lane_marks`), so a frame at rest
  makes nothing.
  The pointer in the lane scrubs: the stop nearest its height is the
  chosen one, wherever in the lane it is (two as near, the one above)
  -- there is no dot to hit -- and its mark shows in the accent,
  ringed, though it was folded into a run. Beside the pointer a small
  list names it (`outline::scrub`), a popover: the chosen stop's title
  its middle row, in a chosen row's colours, B3's; up to three
  neighbours above and three below, each step smaller and fainter
  (13.5, 11.9, 10.6, 9.5 points; all, 0.78, 0.56, 0.38 of the ink),
  a row's height shrinking with its text -- the Dock's falloff, of
  text; a failed command with its diamond, in the failed tone; a stop
  of the top level over deeper ones (a prompt over its tool calls)
  with the accent's §; a command with its dot. The middle row is level
  with the stop, the list kept in the window, and it follows the
  pointer down the lane. It does not drop: it stands while the pointer
  is in the lane, on the list, or between the two, and for a quarter
  of a second after it has left both (`outline::hold`: one timer, no
  frames). On the list the rows keep still and the row under the
  pointer is the chosen one: B3 goes there, B2 sends it (below), and B1
  opens the list into the whole outline -- every stop a row, indented
  by level, the one chosen under the pointer, as tall as the window
  allows, scrolling under the wheel (a diff's files by their names,
  cut from the left when too long, since a path's end says most). The
  whole outline is pinned: it stays without the pointer. B1 on a row
  there chooses it and does no more, ↑ and ↓ choose too; B3 or return
  goes and puts it away; B2 sends; escape or a press elsewhere puts it
  away. At its top is a search field, the pickers' own (the magnifying
  glass, the caret, "Filter the outline…"), and it has the keys from
  the moment the list is pinned: what is typed narrows the rows
  (`outline::narrow`) to those whose titles match, by the pickers'
  scorer (`apex_core::fuzzy`) -- kept in the outline's order, not the
  scorer's, an outline's order being its meaning, and the best of them
  chosen as the typing changes. A deep row that matches keeps the
  headings it is under over it, fainter, so it is seen where it
  belongs (a tool call under its prompt); the arrows pass those over.
  Nothing matching, the list says "Nothing matches". The field's keys
  are a field's (the arrows across, ⌫, ⌘A, ⌘V); escape puts the list
  away at once, whatever is typed, as the windows' menu goes. Return
  goes to the chosen row, as B3 on it; and with the mouse's own
  modifiers the keyboard has both buttons -- ⌥↩ goes, as B3, and ⌘↩
  sends, as B2 (a prompt asked again, a command run again; a row with
  nothing to send, a beep). The
  panel keeps its top and its width as the rows narrow, and is shorter
  by those that are gone. It narrows the outline as its lane already
  keeps it: a key gathers nothing. The scrub list has no field. A button down in the lane
  to scroll by it (acme's B1, B2 or B3) puts the outline's lists away
  at once -- the press says what the pointer came for -- and none
  comes out again until the pointer has left the lane and come back.
  ⌘K (Go ▸ Outline…, `shell::WholeOutline`; not the word `Outline`,
  which is the lens) brings the whole outline from the keyboard: that
  of the window the keys are in (`subject`), pinned beside its lane as
  B1 on the scrub list pins it, the stop the view is at chosen and
  level with its place in the lane, the field with the keys -- the
  pointer neither asked where it is nor moved. ⌘K again puts it away,
  as a picker's own key does; a window with no outline, or no window,
  beeps. What is typed in the field is remembered, each window's own,
  for as long as the window is (in the client: not across a restart):
  however the list is brought back, by B1 or by ⌘K, the text is in the
  field again, selected -- typing replaces it, → or End keeps it, as
  ⌘F has the old Look word -- and the rows are narrowed by it, afresh
  if the outline has changed. Escape, a press elsewhere and going to a
  row put the list away and keep what was typed. Emptying the field
  forgets it, by whatever means: the × at the field's right, there
  while it holds something (B1; the list stays up, whole again), ⌘⌫,
  a cut, the last letter deleted. The scrub list is not narrowed and
  shows nothing of it. The
  lane's own buttons are acme's as ever, on a stop as off
  one. Nothing of it is drawn in the page.
  A page may say what its outline is instead: its elements marked
  `data-apex-outline="LEVEL"`, titled by `data-apex-title` or their
  text, are its entries and nothing else (an agent's conversation, a
  turn each, the headings of its answers not among them).
  How the list is shown is whoever said the outline's to choose, from
  what apex has (DESIGN.md "Names", its sections): where a title too
  long for its row is cut (its end, its start -- a path, by its file
  -- or its middle), a lead the titles share that is said once over
  the rows and left off each, and a list opened as wide as its rows
  need. A diff's files are listed so. A row is one line always.
- **A conversation scrolled up says how to get back.** A page its log
  keeps at its end (an agent's conversation), scrolled up from it, has
  a round pill at its foot, as Manifold's has: an arrow down, and a
  click on it goes to the end again. While the page's owner is at work
  (an element marked `data-apex-working`, the agent's standing line)
  its dots are in the pill in the arrow's place, and what has come
  since the end was last in view puts a dot at the pill's corner.
- **A tag is what the window is, then your words.** The head is drawn
  from the window's state (DESIGN.md, *Windows are what they are*), none
  of it in the tag's text: the path, its folders dim and its name
  strong (Untitled for a new window), a wider space after it; the label
  on a chip (a terminal's title, a tool's name for its pane; an errors
  window's or a preview's kind when it has none); apex's verbs as
  icons, faint until the pointer is on the tag; a hairline. Then the
  user's words, a step stronger: all the tag's text holds. The words
  it begins with are the session's settings, in the profile (`apex set
  Tag.window`, and `Tag.column` and `Tag.top` for a column's tag and
  the top row), apex's own when unset: `Look`; `New Cut Paste Snarf
  Sort Zerox Delcol`; `Newcol Newterm Win Web Kill Putall` -- without
  `Exit` and `End`, which end things and are typed by who means them.
  A tag is given its words when it is made and keeps what is typed in
  it; a setting changed rewrites only a top row or a column's tag
  still as it was made.
- **The session's place in the title bar**: the host, dim, and the
  session's directory as crumbs; a crumb clicked lists the folders in it
  to cd into (`./` for the folder itself). A path inside the directory
  is drawn in its tag from there on, after the directory's mark: a
  small folder in outline, with no slash after it (the folder is one), as
  [folder]src/main.rs, and [folder]README.md for a file in the
  directory itself -- so every
  path has its directory as a part, and B3 on the mark opens the
  session's directory as B3 on `src/` opens that folder. Every other
  path is whole; the directory's own window is the mark alone.
  The mark is drawn only: the path is the text, typed and copied as it
  was.
- **Layout Animations** (Settings ▸ Behaviour, off by default): windows and columns
  gliding to their places, a window opening down from its top, the
  pointer riding with the window it goes to. Off, the layout is where it
  goes at once; the overview, the stash's fan, a session sliding in, the
  scrolling and the status marks keep theirs.
- **Splitting a column by dragging**, as VS Code's and Zed's editors
  split: a window's box let go near a column's left or right edge (its
  outer eighth) makes a new column there, half the column wide, the
  window in it; the drag's shadow shows the window filling it. The
  window's own column too: at its left edge with the pointer pushed onto
  the edge itself (so a drag up or down drifting left still just moves
  it), at its right after a clear move right; never for a column's only
  window, nor a column too narrow to halve.
- **A column a drag empties stays**, as acme's does, whatever emptied
  it (a drag, Del, the stash): Delcol is what closes one (#4).
- **⌘O: open a file or folder in the session's directory.** The host
  lists everything under it and matches what is typed there, so a huge
  tree never crosses the wire: the walk (breadth first, leaving out
  dot-directories, node_modules and their like, stopping at a million)
  streams into an index; the matcher (Zed's fuzzy scoring, across the
  cores) sends only the best page, again as the walk goes on; a newer
  query abandons an older one, a longer one narrows the last one's
  matches; scrolling near the end asks for the next page; closing it
  stops both on the host. The list fills in from the first moment.
- **Processes as pills.** What runs for the session is shown before
  the top row's text, a pill each name: its name, how many when there
  are several (`Win 5`), and a × on a single one. The × ends it; B1 on
  it goes to its output, B3 to the window it was run from. The sidebar
  lists them too, under the session's windows, a row each with its ×.
- **The title bar fits its room** (`titlefit.rs`). The directory and the
  processes each have a few ways to show, and the bar takes the richest
  that leaves the top row its room -- all its text while the caret is
  in it. The directory gives way first: the host and the last two
  crumbs after `…/`, then the last crumb alone. Then the processes: the
  pills stacked as cards, the newest on top with the count of all; then
  the count alone. What is short fans out under the pointer, over the
  top row rather than pushing it along: the whole path, or every
  process on a pill of its own with its ×. It folds when the pointer
  leaves.
- **Where a window stands with its session** (`standing.rs`). It leads
  (what is typed takes), watches (another client leads), or has lost
  its link: stalled (the daemon has stopped answering) or offline (the
  link closed). Anything but leading is a chip after the session's name
  -- an eye in blue for watching, a broken link in gold for a lost one,
  and the word -- and a banner under the title bar saying what it means.
  Watching names the client that leads (UIs attach as `apex on HOST`)
  and offers Take over; the carets are hollow. A lost link is
  attached again by itself, after 1, 2, 5, 10, 20, then every 30
  seconds, and at once after the Mac wakes or its network changes; a
  stalled one with edits the daemon has not yet acknowledged is waited
  for instead, the banner naming their windows, and Reconnect asks
  before leaving them out. The chip's card says how the daemon answers
  and offers Take over, Reconnect, and Restart Daemon for one of
  another build; the page of a tab with no link counts down to its
  next try and says why it has none -- what ssh said, for a session
  elsewhere. The tabs, the sidebar and the session menu say the same
  words.
- **Every tab's link is watched** (`watch.rs`, kept by `pool.rs`), the
  parked ones as the shown one: pinged every three seconds, stalled
  when a ping goes eight unanswered, given up on and made again after
  fifteen, tried again with the same waits. A parked session that is
  stalled, offline or connecting says so on its row in the sidebar,
  the pointer on it has why, and its marks and what waits there are
  not shown until its link is up again (dropped, not dimmed: a mark
  that may be hours old is worse than none). When the Mac wakes or its
  network changes every link is asked at once and given two seconds.
- **Nobody's lead is taken by itself.** A UI's hello says whether it
  means to lead (`Hello{lead, client}`), and nothing the app does on
  its own account does: the tabs brought back at launch, a session
  opened, a link made again. They lead where no other client does and
  watch where one does, so Apex opened on a second Mac does not fence
  the first in every session. The lead is taken by the user: Take
  over; or, in a session that stepped aside for the client that leads
  (it was attached while that one led), simply by acting there -- a
  key in its text, a click -- which the banner says ("Typing or
  clicking here takes the lead"). One that had the lead taken from it
  asks, so two clients do not take it back and forth at a keystroke.
- **A session whose link is not up is read-only**, and nothing typed
  is lost to a dropped link. Stalled or offline, its log is held: keys
  and pastes beep and the banner flashes, the carets are hollow, a
  terminal takes no keys. What was typed in the moment before, and the
  daemon never confirmed, is put in the session's `+Recovered` window
  when it is attached again -- a section a buffer, its name and the
  text -- unless it turns out to have arrived.
- **A session elsewhere costs one ssh to attach** (`pool::connect`,
  `providers.rs`). Apex's command is put on a host on the first
  contact in a run of the app, not before every attach; the built-in
  ssh is run with ConnectTimeout, ServerAlive and a shared connection
  (ControlMaster, its socket under `~/.apex/ssh`), a provider of the
  user's exactly as written; and what ssh says for itself is on the
  Offline page ("box: closed before welcome: Permission denied
  (publickey)").
- **apex's verbs as icons** (`Node::window_verbs`; a word's icon is
  the one its row in the table of words names, `icons::verb`):
  `Del` (×), `Snarf` (two sheets), `Undo` and `Redo` (an arrow turned
  back under itself), `Put` (an arrow into a tray), `Get` (two arrows
  round), `Send` (an arrow up), `Back` and `Fwd` (arrows). B1 or B2 on
  one runs it. After a window closes, the pointer goes to the next
  window's `Del`, as acme's does.
- **One set of icons** (`icons.rs`, `assets/icons`): every icon the
  client draws -- a tag's verbs, a status's state, a window's kind in
  the sidebar, the sketches and the windows' menu, a web window's
  header, the copy handle, every ×, +, tick and chevron, the palettes'
  glass and where a command is from -- is Pierre Computer's
  (Apache-2.0), or apex's own drawn after it where it has none (Undo
  and Redo, the three dots of work, a chevron pointing right, Del's
  two on a lens). Each is two drawings, made for 12 points and for 16,
  not one scaled: the 16 from 14 points up, the 12 under that, and
  each at its own size on whole points where its place allows -- 12 in
  a tag beside text of 13 and in a web window's header, 16 before a
  row's name in the sidebar. They are outlines in one ink, the ink of
  the place they are in: none is told from another by its colour, and
  none is filled to say a state (the handle's dot says those) -- but
  in the
  sidebar's rows alone, the kind of a window with changes not written:
  its icon still, made solid, so a row says what its window is whether
  it is modified or not. What is not an
  icon is as it was: the marks of how work stands (the dots, the ring,
  the wave), the pointer's badges and the Dock's symbols (SF Symbols),
  the address's `//`.
- **The path is a breadcrumb.** One click on a folder or the name
  brings a picker down under it, as VS Code's do: that folder's entries
  (the name's siblings), listed by the host as ^F's names are, so a
  remote session's too, narrowed as a query is typed -- in the tag
  itself: while the picker is down the path shows the folder listed and
  then what is typed, with its caret, where the rest of the path was;
  the names below are in the tag's face, under it. First comes the
  folder listed itself, said as the tag says it (the session's
  directory as its mark) with "this folder" beside it: picked, it
  opens that folder's window -- a file's directory is a click on its
  name and one on the row (a directory's own window has no row for
  itself, and there is none while something is typed; the keys start
  on the row after it). Then come the windows open on the
  folder or a file in it that are not a plain file's or folder's -- its
  errors, a file's preview, a terminal or a tool's pane there -- errors
  first, then previews: the quick way to them. Return (or a
  click) opens the one chosen, a file or a folder, in a window of its
  own; ⌥return opens it here, in place of what this window shows -- a
  file in a file's window, a folder in a folder's (asking again when it
  is unsaved). → or tab (or the › at a folder's row's end) goes into a
  folder; ← or backspace with nothing typed goes up. A double-click on the
  path makes it a field (one click on Untitled): return renames the
  window, a relative path in the folder it was in. A double-click on
  the label edits it. B3 on a folder or the name plumbs the path to
  there.
- **Columns answer as windows do.** B1 on a column's box grows it a
  little. B2 maximizes it: the others folded where they stand, as a
  maximized window leaves the others their tags, each remembering its
  width; B1 on the maximized column's box brings them all back. A column
  is folded too when a drag on the line beside it takes it past half
  the least a column may be, as a window dragged over goes down to its
  tag, or when a neighbour's B1 squeezes it. A folded column is a
  slim card on its side where it stands, among the others in their
  order, its outline rounded as a folded window's tag is, the column's
  grip at its top (it is the column's box, and says it is a column),
  each window's handle down it where the window stands: a click on a handle brings the
  column back and lands on that window, and B1 anywhere else on it
  brings it back where it stands.
  B3 gives a column the whole row, as it grows a window to the whole
  column: the others hidden behind it (`Layout::full`), their places
  kept, its grip framed and its dots square while they are; B3 again or
  B1 on its box gives them back where they stood, it at the width it
  had (its share of the row, `Column::restore`). Anything that changes
  the row -- a column added, closed or dragged, B2, going to a window in
  a hidden one -- gives them back first. Columns are not put away. A column an older apex put away at
  the row's right is still drawn as the edges of sheets on their sides,
  and B1 brings it back where it stood.
- **Long paths shortened** (`text_element::shortened`, `Head::elided`):
  a window's path that takes more than half its tag and is what makes the
  tag wrap is drawn from a suffix instead -- the fewest of its leading
  folders put away for the tag to fit one line, its name always kept --
  behind `⋯/`, which says so. `⋯/` is a folder like the others: the last
  one it puts away, which B1 lists and B3 plumbs. A tag of more lines
  than one (a newline in it) is long anyway and keeps its path whole.
  One that would not fit on a line however short the path (a long name,
  a verb's icon more) has it as short as it goes, the name alone after
  `⋯/` -- never whole again for want of a few pixels.
- **Looking as you type** (`look.rs`): the query is the first `Look`'s
  argument in a window's tag (every tag begins with `Look `), the result
  the window's selection, as acme's Look has them. Written `Look/word`
  it is looked for as it is typed; `Look word` is acme's, and a word
  typed after an empty `Look ` is only a word (a command, say). A
  closing slash lets it have spaces, `Look/two words/`: the first slash
  followed by white space or the tag's end, so a path later in the tag
  is not taken for it. The slashes are in the text, so whatever a
  client does it shows; run (B2 takes a closed one whole), `Look/word`
  is `Look word`. While the caret is in a `Look/` argument, each
  change looks again from where the selection was
  when the typing began: a letter more narrows there or further on, a
  letter less goes back, empty puts the selection back; nothing found,
  it stays and the argument is struck through. A click ends it, and so
  does escape, which leaves a caret at the end of what was found with
  the pointer on it, to edit there. ⌘F takes
  the caret and the pointer to the argument, making it `Look/…/` (typing
  `Look// ` first where a tag has none), selected to type over; ⌘G and ⌘⇧G look again forwards
  and back, the pointer onto what they find as B3's is (⌘J is the next
  place that wants you now). B3 on a word, found in its
  window, puts the word in the argument too, as `Look/word/`. While a look goes on in a
  window -- live, or its selection one of the places -- every place the
  word is is washed faintly in B3's blue, under the selection, and is a
  tick in the scrollbar (above); once the
  selection is elsewhere, the marks are gone. A tag's later `Look`s are
  words like any other.
- **A lens on a window** (`state::Face`, DESIGN.md "Lenses"): another
  way to see a window, a face a tool puts on it -- a second body the
  window has, shown in its place, put on and taken away and nothing
  else. It is no window: it has no id, and is named after its window
  (`%12%editor`, `notes.md%preview`). `apex editor` run in a window --
  a terminal, win's, a command from a tag: `$winid` -- ($EDITOR for
  git, say) puts the file on that window as a face, rather than opening
  it somewhere else: a view of its own on the file's text if it is open
  elsewhere too (as Zerox makes one). The terminal is the same window,
  still running, and shows again when the face goes -- wherever the
  window has been moved or stashed meanwhile -- or when editor does: a
  face goes with the attachment that put it on, and with its window.
  Del in a face is drawn as what is under it -- a terminal's prompt, a
  page -- with a return arrow (it takes the face away only); ⌘W closes
  the window, all of it. Going to a window, or to a face of it -- Look,
  the plumber, the finder, a notification taken -- shows the window as
  it is, whatever face is on top, and its handle says the most pressing
  status of its bodies and the window's notification. The tag is the
  window's: while a face shows it has that face's label and words, and
  the window's own again when the face goes; its font, tab stop and
  indent are one for all its bodies. A face put on a window that has
  one goes over it; one taken from under others takes them with it.
- **⌘↩ is View**: the word `View`, run in the window under the
  pointer as B2 there would, its meaning its tools' -- apex has none of
  its own, and where no tool claims it nothing happens. Preview claims
  it on the files it converts (the session's default rule starts it):
  the file's preview a face on its window, scrolled to where the window
  was showing, kept live as the text changes; ⌘↩ on the page takes the
  face away, the window put at the line the page had at its top (the
  client tells a page's owner that line as it scrolls,
  `WindowEvent::Scrolled`; `Proposal::Origin` puts a window there).
- **A document's links and its code's copy handle** (DESIGN.md
  "Documents"). B3 on a link drawn in a document goes where the link
  goes -- a file by its path from the document's directory, a heading
  by its name, a URL -- through the plumbing, and the hint under ⌘
  says what that will do. A markdown file linked from a file's
  document comes up as its document (`View` run on it once its window
  is there). A code block shows a copy handle at its top right while
  the pointer is on it: B1 there snarfs the block's code, to the
  clipboard too, and the handle is a tick for a moment.
- **What a document draws besides** (DESIGN.md "Documents"). Running
  text is set to a measure, 36 ems of the prose face, however wide the
  window. A table's columns are set as its delimiter row says, and a
  table wider than its room is its source in the fixed face. A code
  block says its language at its wash's top right, and a diff's added
  and removed lines are on `apex diff`'s tints. Footnotes are drawn, a
  reference a link to its definition; mathematics is shown as its TeX
  and no longer makes a file a page; front matter is drawn quietly, as
  written.
- **An input strip** (`Window::input`): a window's second text, a
  tool's, afloat at its body's foot in a box of its own -- rounded,
  bordered, no shadow, in from the sides -- so it reads as a
  place to write, a round send button at its right (an arrow up, the
  accent's while there is something to send: what ⌘↩ in it does); as
  tall as its text, one line to six. Over a text it floats, the text's
  last line able to go to the window's top as ever; a terminal, which
  cannot scroll past its last row, and a page, a native view apex draws
  nothing over, stop above it, the box in a band of its own at the
  foot. (Over a page it once floated too, through a rounded hole cut in
  the page and a shadow the page drew in CSS: two layers to keep in
  step, and when they were not the box vanished.) Apex text, replicated, a draft in every UI. Enter
  in it, as in a chat's box, and ⌘↩ are Send, the word its tool claims
  there to take the text (`take_input`); shift-Enter is a new line.
  The window's body is then read-only (`Node::read_only`): its tool's
  to write, the user's to select in and copy from, every edit of the
  user's refused in the core -- typing, Cut, Paste, Undo, an `Edit`
  that changes it. So the keys typed with the pointer anywhere on the
  body are the strip's, its caret shown there, but for those that move
  through the body or copy from it (↑ ↓, page up and down, home, end,
  ⌘↑ ⌘↓, ⌘C, ⌘A); the tag keeps its keys. A page with a strip (an
  agent's conversation) is never given the keyboard (`Webs::keyless`):
  the keys over it are the strip's, its scroll keys and ⌘C ⌘A passed
  to it; a click in it gives WebKit the keys for the selection, taken
  back once the button is up, the selection kept painted.
- **An agent's conversation is its terminal's lens**: ⌘↩ in a terminal
  running an agent (`apex tool agent`) shows what was asked and
  answered in its place, kept up as it goes, a prompt written in the
  strip under it and sent with ⌘↩, typed into the terminal; Stop in its
  tag interrupts; ⌘↩ on the conversation gives the terminal back, an
  unsent draft kept for the next time, and where it was scrolled: at
  its end the first time, following what comes, and back where it was
  left after (only the user's own scrolling takes a page off its end;
  WebKit holding what was in view in place as the page is written anew
  does not). A call in one of its folds has what it was under it --
  the command it ran, to copy or run again; an edit's diff, its file
  and line a place for B3; what a failed one answered -- cut to a few
  lines, the whole in its Transcript. A turn's plan is a list of
  tasks, ticked as it goes. A permission the agent asks is the
  conversation's last lines, with Allow Deny Ask to B2 there (words
  of its tag too, for as long as it asks), and answered, a line that
  says how. A prompt sent is at its end at once, under "Queued" while
  the agent is at work, and the turn it becomes when the agent takes
  it. Changes, in its tag, is what the agent has changed.
- **A terminal's commands are its outline**: each command its shell
  marked (OSC 133) a stop down its scrollbar at its prompt, listed by
  what ran -- as the shell says it (`C`'s `cmdline_url`, fish's and
  ghostty's way, and now apex's zsh and bash integrations'), else as
  its prompt's line reads, the prompt left off -- with when it began
  and how it went, as Manifold says it: "18m ago › took 2m 52s",
  "4:05pm › failed after 5.0s (exit 2)", "just now › running"
  (`PromptMark::cmd`, `started`, `ended`, the server's clock). They
  are all of one level: with room between them each is a circle, a
  crowd of them a run, and one that failed a diamond in either. B3 on
  one in the lane's list scrolls the terminal to it.
- **A tool's outline of a text** (`Buffer::outline`): items a tool
  gives a window's text, each at a place that moves with the edits as
  dot does, gone with the tool; drawn as a page's headings are, marks
  and runs down the scrollbar and the list the pointer brings out
  there, B3 on one putting its line at the top. The lsp tool gives each file it
  serves its symbols (`textDocument/documentSymbol`, asked again as
  edits settle); an agent's conversation has its turns as headings.
- **There is one outline** (`apex_core::outline`, protocol 79;
  DESIGN.md "Names"). One form: a list of `OutlineItem`s, whose
  places are runes in a text, history rows in a terminal, and an
  entry's place in a page. One way to define it: a provider says it
  -- a tool a text's, the daemon a terminal's commands
  (`outline::of_marks`, the one place a prompt mark becomes an
  entry), the client showing a page what the page says its headings
  are (`Proposal::PageOutline`, kept on the window, said only when it
  is another). One reader, `Node::outline(w)`, which the lane, the
  scrub list, the whole outline, ⌘↑ ⌘↓, the finder's sections, the
  cards, a command's dot, the Outline lens and the Edit language's
  sections all ask. **Apex reads no headings out of a text for
  itself**: a markdown file nobody has outlined -- not previewed, no
  language server on it -- has no stops, no sections and nothing in
  the Outline lens. Preview gives a document its outline before it
  puts the face on, so the stops are there with the first frame.
- **A symbol is a section.** A language server's symbols outline a
  file with each entry the symbol's whole range (`OutlineItem::end`:
  a function is its body, not "to the next symbol") under its
  qualified name, what an id cannot hold made `_`:
  `src/lane.rs:@paint_lane` is that function,
  `src/lane.rs:@impl_Lane.paint` a method by its container (as
  rust-analyzer names one, `impl Lane`),
  `src/lane.rs:120@` the function line 120 is in, and ⌘⇧C with a
  caret in a function copies `src/lane.rs:@paint_lane`. An id may
  begin with `_` (`@__init__`).
- **A page's section is gone to.** A page's headings are sections by
  their own `id`s, else their slugs: B3 on `%14:@install`, `apex
  plumb` and `apex show` scroll the page there. Its text is not in
  the session, and `apex text read '%14:@install'` says so.
- **Win's commands are its outline** (`apex tool win`): rc's `rcmain`
  (mariusae/rustrc), in apex, marks each prompt and command as zsh's
  and bash's integrations do (OSC 133, through its `fn prompt` and
  `fn preexec` hooks); win takes the marks out of the text and gives
  its window an outline of them -- each command at its prompt, titled
  as typed (a block of lines one), with when it ran, how long it took
  and its status (`OutlineItem::started`, `ended`, `exit`, protocol
  67), said as a terminal's: "18m ago › failed after 2.0s (exit 2)". So
  the scrollbar's marks and its lists, the finder's sections and the
  Outline lens have win's commands as they have a terminal's. A
  command's `cmdline=` is the rest of its mark, semicolons and all.
- **A command is a thing to act on** (`runs.rs`, `outline::run_of`):
  a shell's commands, a terminal's or win's. A row in a list of them is
  a place, as any outline's row is: B3 goes there (in the lists by
  the scrollbar B1 is the list's own: it opens the scrub list into the
  whole outline, and chooses a row there); and B2 on a
  row of the outline by the scrollbar is Send, as B2 is everywhere --
  the command run again (typed to a terminal's shell; win's sent as its
  Send does), or on an agent's turn, what was asked sent to it again
  (`Send TEXT` in its conversation, the page marking each prompt
  `data-apex-send`, the strip's draft left). It takes on B2's colours
  while down, goes on letting go on the same row (off it, or B3 with
  it, it does not), blinks as B2's run text does, and the outline goes,
  the window at its end. B1 held on the row and B2 copies the command
  and its output, as on its dot. A row with nothing to send (a
  heading, a symbol) takes no B2. The command
  itself is its dot -- at the end of its prompt's row while the pointer
  is on that row, and always at the end of its row in the outline's
  list by the scrollbar, in the finder's sections and at the end of its line in
  the Outline lens while the pointer is on it (where B1 on it goes there
  too, as choosing does, the face or the finder going) -- quiet, blue while it runs, orange when it
  failed: B1 there selects the command and its output, B2 after it (B1
  still held) copies them, B2 runs it again (typed to its shell), B3
  opens its output in a window of its own (`dir/+make`, the command its
  label). A double-click on a prompt (on its characters, or at the
  start of its line) selects the command and its output as B1 on its
  dot does, as one by a bracket selects to its match; a selection
  copies as it reads, its prompt and all. ⌘C with the pointer on a dot
  or a command's row in the list, ⌘C in the finder with a command's section
  chosen, or `Snarfcmd` (B4, in a terminal or a
  win window: the command the pointer is in, else the last), copies it
  and its output: `$ ` and the command, then
  what it printed, whatever the prompt was. A terminal's output is read
  back from its history on the host; win's is the text between where
  its output began and ended (`OutlineItem::output`, kept with the
  edits; protocol 68).
- **Outline, a lens to filter and go to** (`apex tool outline`): in
  every window's tools menu; the window's outline (a file's symbols, a
  terminal's commands, a page's headings or an agent's turns) as text
  in its place, a face called `outline` (`%12%outline`, over whatever
  face the window showed), an entry a line. B1 or B3 on a line goes there; typing
  in its strip filters, ↩ going to the first match; Outline or ⌘↩ gives
  the window back. A tool like any other: `Tool::outline` reads any
  window's, `Tool::reveal` goes to an entry.
- **Files dropped from the Finder** (`drops.rs`; a screenshot's
  thumbnail is one): their paths where they land. On a terminal, as
  Terminal.app types them -- each escaped for a shell with backslashes,
  a space between and after, pasted -- so an agent there takes a path to
  an image for the image (Claude Code's `[Image #1]`); on a text at the
  place under the pointer, selected as a paste is, escaped the same where
  the text goes to a shell (a live window, an input strip), a line each
  anywhere else.
  On a session on another host, the files go there first, each to
  `~/.apex/drops/KEY/NAME` (its own name; the key of the file, so the
  same file dropped again goes no second time -- the key is of its name,
  size and modified time, not its contents, so a file changed with its
  size and time put back, `cp -p`, `rsync -t`, `touch -r`, is taken for
  the one there and not sent: kept so on purpose, hashing the contents
  first being a second a gigabyte before a drop goes), paced so keys are not
  left behind them, and their paths there are put in once all are
  there. Meanwhile the window is held, as if the drop took that long: its
  keys and clicks thrown away, a panel over it saying how far the files
  have got; Escape, its Stop or the sidebar's × stops them, nothing put
  in and nothing left there. Folders are not sent.
  An image dragged in with no file behind it (from a browser, a
  preview: `dragdata.rs`) is written to `~/.apex/drops/KEY/NAME` on this
  Mac first -- named as its URL names it, else as a screenshot is, its
  key the image's -- and dropped as that file: gpui's windows take only
  files, so they are registered for images too and its drag methods
  wrapped, a drag with files going to gpui as ever.
- **The Mac's clipboard on any host** (`apex_server::clip`, `apex-cli`'s
  `clip.rs`, the app's `clipboard.rs`): on a host that is not a Mac,
  apex stands in for xclip, xsel, wl-paste and wl-copy (links in
  `~/.apex/clip`, ahead on the session's PATH; `APEX_CLIPBOARD=0` for
  none), each answering as the tool does -- its options, its output byte
  for byte, its errors and exit status -- from the Mac's clipboard,
  through the daemon. So ^V in Claude Code there (`xclip -selection
  clipboard -t TARGETS -o`, then `-t image/png -o`) pastes the Mac's
  screenshot, a TIFF made a PNG. The daemon asks the app that last sent
  a terminal a key, and only within five seconds of it: a program reads
  the clipboard when the user pastes into it, not behind their back. The
  app answers on a paced stream of its own, so an image keeps no key
  waiting. What a program puts there (xclip -i, wl-copy) goes on the
  Mac's: text as OSC 52 does, the snarf buffer's too; an image as it is.
  What a password manager marked as one (`org.nspasteboard.ConcealedType`)
  is answered to no program.
- **`apex snarf`, `apex paste`** (`apex-cli`'s `snarf.rs`): ⌘C and ⌘V
  from a shell on any host. `snarf` copies stdin, a window's selection
  or what a reference names (`-ref`: the reference; `-a`: added to what
  is there), to the snarf buffer and the Mac's clipboard. `paste` prints
  what ⌘V would paste, or pastes it in a window (`apex paste %12`,
  `'%12:$'`), by the rule above: the clipboard of the app the last key
  was typed in, just after it. It never gives the snarf buffer in its
  place, which may be older: that is `-snarf`, for a script.
- **Transfers in the sidebar** (`transfers.rs`, as Manifold's): each
  file on its way at the foot of the sidebar's card -- its name, where
  to, a bar, how much of how much, how fast and how long to go, an × to
  stop it. One shows once it has taken a moment; a finished one stays a
  few seconds, a failed one (saying why) until its × puts it away.
- **⌘↑ ⌘↓ go from entry to entry** (`outline_jump`): in any window
  with an outline, to the entry before or after the line at the top
  (⌘↑ to the start of the one the view is in, when that is scrolled
  past); past the first, the top, and past the last, the end -- a
  terminal's screen, a text's end as End shows it. A terminal's or
  win's commands are scrolled to, the typing left where it is; a file's
  symbols are scrolled to and dot put there. A page from a buffer (a
  preview, apex diff, an agent's conversation) does it in the page
  (`TOC_SCRIPT`), by its headings, files or turns: past the last, its
  end, kept there as it grows. A window without one keeps its keys as
  they were (a page, WebKit's top and bottom).
- **The finder goes to sections too** (`finder.rs`): every open
  window's outline, from the same source as the scrollbar's and
  Outline's. Across the tabs (⌘⇧O), with nothing typed, the window the
  keys are in has its sections under it and the list starts on the one
  it is showing: ↑ ↩ is the section before, ↓ ↩ the one after. Typed,
  sections of every window of this session match by title, or by the
  window's name and the title (`lib parse`), a window first at equal
  scores. In the windows' menu (⌘⇧A), which has ⌘P's place, they
  are found and not listed: nothing typed, none (Outline and the
  scrollbar's stops show them); typed, those of the window the keys
  were in, after the windows. Ranked once a keystroke and only the
  rows in view drawn; a page not shown parsed once a version.
- **The ssh agent survives its connection** (`apex_server::agent`, after
  Manifold's): a daemon on a host gives its terminals and commands
  SSH_AUTH_SOCK as a link, `~/.apex/agent.sock`, kept pointed at the
  newest agent that answers -- one forwarded to an apex connection (each
  `apex attach -stdio` notes its own, and takes it back as it ends), to
  an ssh login of yours, or named by `apex env agent`. A connection
  gone, the link goes to the next under the shells already running: no
  dead agent in an old shell. A daemon no connection started keeps its
  own agent (a Mac's); `apex env` says where the link points.
- **How work stands: one rule** (`activity.rs`), Manifold's, in its
  words: *motion is at work, a filled dot wants you -- its colour why
  -- and nothing once seen.* A window has a look only by what its
  program or its tool says (OSC 7501, OSC 9;4, an agent's hooks, a
  tool's status): working; blocked (it needs you); done; failed.
  Nothing is inferred -- a shell at its prompt, a command merely
  running, a page loading, a process of the session's are not at
  work. Done and failed are *not yet seen* while the window's
  notification stands, and seen once it is taken: by working in the
  window (a click, a key, the wheel), by ⌘J going to it, or by its
  finishing while it has the keys and apex is in front, which reads
  it at once. Seen, a failure marks nothing -- no row, no disc, no
  list -- though its pill still says Failed, plainly. Blocked is never
  cleared by looking. Of several (a session's windows, a column put
  away) the most pressing: needs you, failed, done, working; one mark,
  never a count. Everything asks the one function: a window's row
  (the dots; the dot), a session's disc and a card's label (the dot;
  the ring), what comes out from under a session not shown, a
  sketch's tiles, a strip's head, the sidebar button's badge, the
  windows' menu's sessions, a tag's pill (the dots or the dot before its words). The
  tones are the theme's (`Theme::tone`): a gold, a blue, a dark red,
  chosen under a simulation of red-green colour blindness and apart
  in lightness as well as hue, each a mark on every ground. Where
  apex departs from Manifold: a tag's handle keeps its turning arc
  while its window works and its pulse while a page loads; a text
  changed on disk under its edits is the handle's gold, not "needs
  you"; nothing is asleep (no moon); a session's mark is on its disc's
  corner, not the disc drawn hollow; the Dock carries the symbol of
  what wants you most, on its tone, not a count; and there is no
  `read` on the wire -- the notification standing is the status not
  yet read.
- **What wants you is one set** (`attention::wanting`): the places
  whose look wants you, in every session the app holds a replica of
  (the one shown and the parked ones) -- what needs you first, then
  what failed, then what is done, the oldest of each first by the
  clock their statuses keep -- and after them a tool's bare
  notification on a window whose status asks nothing. ⌘J walks it,
  from the place with the keys to the one after it and round again, so
  what is blocked is come back to though it has been looked at (it
  took the oldest *notification* once, and beeped that there was
  nothing while a blocked window, clicked in, kept its gold); it beeps
  when the set is empty. The Dock's mark is the set's first, and the
  sidebar button's badge its first in another session: the most
  pressing, not the latest. A stashed card is out of the bunch by its
  look too; the title bar's menu of sessions and the picker's rows
  (⌘T) carry each session's mark; and with the sidebar in, the shown
  session's mark is after its name in the title bar. **Mark All Seen**
  (Go ▸ Mark All Seen; the word `Seen`; no key) reads everything done or failed
  in every session and leaves what is blocked.
- **The Mac is told what comes to want you out of sight** (`notify.rs`;
  Manifold's policy): what needs you, always, unless its window is in
  sight (apex's window in front, its session shown, the window in the
  tiling); what is done or failed, only while apex is not the app in
  front; work going on, never. Once for each change, and taken back
  out of Notification Center when its place is attended to or stops
  wanting. The window's name, its session (and host), what its status
  says; clicked, apex comes forward and goes there as ⌘J does. Leave
  is asked the first time there is something to say; Settings ▸
  Notifications turns it off; a bare `cargo run`, which is no bundle,
  posts nothing.
- **A status is said once** (as Manifold has it): in words only in its
  window's tag (the pill), and, one that waits for the user, on the
  second line of the sidebar's row for it (any other on the row's
  card);
  that it wants the user only by its handle's halo; per scope one mark
  more (the session's square, each session's row -- with, under it, its
  windows that wait -- the Dock). No toast
  and no line in +Errors for an agent asking or failing, nothing moved
  in the layout, no badge on the sidebar's button while the sidebar is
  open. Anything done in the window -- a click, a key, the wheel --
  takes its notification and a Done with it; a pill still blocked
  stays and wants the user still, one failed stays said plainly and
  is seen.
- **B4 on a box folds** -- shift-B1 on a laptop, which is B4
  everywhere (`tiling::colfold`, `rowfold`): on a
  window's box (or handle), the window down to its tag where it stands,
  its room to the window under it (over it, the last); on a column's
  box, the column a strip where it stands, its width to the nearest
  column with room, right of it first, and remembered for B1 on the
  strip to give back. B1 on a folded window's box grows it again. A
  window alone in its column, or the last column with room, stays.
- **Menus.** The B4 tools menu (`menu.rs`, `Menu::place`) has
  menuhit's ways: up while the button is held, run on release over an
  item, the last choice remembered and opened under the pointer (which
  lands on it), a part and a lane past 25 items. It looks like the
  app's other menus (a popover), its rows centred in the interface's face;
  the item under the pointer in B2's colours -- a faint wash, its text,
  a bar at the row's left -- since choosing one is running it; no mark
  on the remembered one, which is where the menu opens; the lane down
  its right with a slim thumb. It fades in over 90 ms; let go on an
  item, the item blinks and the menu fades out (the command has run).
- **One table of words** (`apex_core::words`). Each of apex's words
  is declared once: what it does, the other names it is looked for by,
  what it destroys, who performs it, where it applies, its icon, and
  each of its meanings where it has several (`Send`'s three). ⌘P's
  rows and what they say, the B4 menu, a tag's icons, the menu bar and
  the keys all read it, and the leader's, the server's and the
  client's dispatch are held to it by the compiler and a test. ⌘P
  finds `End` now, lists only the words that apply where it was
  opened, and says what a tool's verb's rule says where it said
  "tool".
- **What destroys is never the default.** `Get`, `Del`, `Delete`,
  `Delcol`, `Kill`, `Exit` and `End` say what they destroy on their
  rows in ⌘P ("Close this window · destroys the window (⌘⇧T opens it
  again)"), are listed after every match that destroys nothing unless
  typed whole (by name or by another name: `close`, `quit`), and where
  one is the first row all the same no row is chosen until the cursor
  goes to it. The B4 menu never opens with one under the pointer.
  Nothing is asked.
- **The B4 menu on any window.** Where no tool offers a window a verb
  it showed nothing; it shows the window's own words (those its tag
  draws as icons), what destroys last.
- **Pointing at things** (DESIGN.md "Names"). Anything in a session
  has a name to be pointed at by: `%12` is a window, by its id;
  `%12%conversation` and `notes.md%preview` are faces of one, its
  lenses; and after a colon any Edit address, of which a section is
  one -- `%12:@34`, a terminal's command and its output;
  `%12%conversation:@7`, a turn; `notes.md%preview:@intro`, a heading
  and what is under it. B3 on one goes there, `apex text read` prints
  it, and a terminal is read by one as a text is.
- **`Addr` is ⌘⇧C** (copy, with a shift; Edit ▸ Copy
  Reference; it was ⌘⌥C at first, which is now a terminal's copy of
  its last command's output, the two having changed places): a reference to what is selected in the window the keys
  act on, as `Edit =@` prints it, in the snarf buffer and on the
  clipboard -- the section where the selection is one or a caret is
  in one; a caret in no section, its line; in a terminal with nothing
  selected, its last command. Any other selection -- a word, three
  lines of a function -- it **marks** first, and what is copied is the
  mark's reference, `notes.md:'m3`, which follows the text where
  `notes.md:3,5` is wrong as soon as a line goes in above it. So the
  key is `k` and then `=@`; `=@` by itself only prints. The same
  selection again is the same mark. It is what "this" is, said to an
  agent: select, ⌘⇧C, paste into its strip. In the whole outline,
  pinned, ⌘⇧C is the chosen row's. It copied an `apex://` address
  before, which is still read.
- **Marks** (DESIGN.md "Names", its marks). Sam's mark, with a name:
  `Edit 3,5 k keep` marks lines 3 to 5 as `keep`, and `'keep` is that
  range in any address after it (`'keep p`, `'a,'b`, `'keep@` the
  section it is in), wherever the text's edits have taken it. `k`
  alone and `'` alone are sam's one mark with no name; `k -NAME` takes
  one away; `Edit ='` lists them. A mark moves with the text: what is
  put in before it moves it, what is put in inside it is in it, what
  is put in at either edge is outside it, and deleting all of it
  leaves a caret that is still the mark. `k` writes no text, so it
  works in a document a tool keeps and in a terminal, makes nothing
  dirty, and is not undone. A terminal's mark is its host's, kept by
  its rows, and is lost (`no mark 'm3`) once the scrollback's pruning
  takes or moves them. Marks are kept with the session, 256 a buffer
  (the oldest of those ⌘⇧C made goes first; one you named never
  does), and are drawn nowhere. In a shell the quote wants quoting:
  `apex text read "notes.md:'m3"` (rc: `'notes.md:''m3'`).
- **A key runs a word** (`keys::KEYS`). The one list of keys says what
  each does: ⌘S is `Put`, ⌘W `Del`, ⌘C `Snarf`, ⌘F `Look`, ⌘M `Stash`,
  ⌘⇧T `Reopen`, ⌘E `View`, ⌘↩ `View` or, in an input strip, `Send`;
  the rest are the app's own doings. The bindings, the keys beside the
  menus' items and Help ▸ Keys are made from it. No key changed.
- **The menu bar is the Mac's**: Apex, File, Edit, View, Go, Session,
  Window, Help, each item a word with its key beside it or one of the
  app's doings. It says session, never tab. File ▸ Close Window (⌘W)
  is apex's window, the one ringed; the Mac's window is Window ▸ Exit,
  with no key. Enter Full Screen is under View. Session ▸ Close
  Session says the session stays on its host; End Session… asks
  first. Window has Stash Window (⌘M), the Mac's Minimize to Dock and
  Zoom.
- **About and Help.** About Apex is `+About`, a scratch window: the
  version, the build and protocol, the daemon's, the credits. Help ▸
  Apex User's Guide opens the guide as a page in the session (in the
  Mac's browser for a session on another host); Help ▸ Keys is
  `+Keys`, every key and what it does; Help ▸ Show Logs is `+Logs`,
  the paths of the app's log and the daemon's, opened beside it.
- **Columns on paper.** A column is the body's paper where its windows
  leave it (a body's part line at its foot, the gaps), with a hairline
  where each window meets the one above, as acme's column is white with
  black between.
- **Waiting.** A tab coming up shows the system's spinner over its words.

## Not done

Dragging sessions to reorder them in the sidebar, the sidebar sliding
out from the left edge when hidden (Manifold's), and anything that
would move the tiling's rectangles: cards with gaps and rounded
corners round every window would need the layout to leave room for
them, and the layout is the core's.
