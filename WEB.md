# apex — web windows, the I/O plane, and Preview

A design for three things that belong together: an I/O plane multiplexed
over the session socket, web windows rendered on the client, and `Preview`
as a live pipe through a converter. It resolves the "decide later" in
DESIGN.md §10. All eight stages are built; each section carries an *as
built* note with what runs and where it deviates. Where this document
and DESIGN.md disagree, this one is the intent for web windows and file
I/O, and DESIGN.md's *as built* notes describe what runs today.

*Since:* pages are ARCHITECTURE.md §5's. `Body::Web` and `Body::Html`
are one kind, `Body::Page`, and its state (navigation, reloads, a buffer
page's scroll) is in the log; `OpenWeb`, `OpenHtml` and `WebNavigate`
are `OpenPage` and `Navigate`; Web and Preview are tools (`apex tool
web`, `apex tool preview`), which own their pages, their rules and, for
Web, each page's history. Where this document says otherwise of those,
§5 is what runs.

Decisions taken in discussion, restated so they are not relitigated:

- A web window always renders on the client. Only the URL (and a title)
  is session state. Cookies, history, zoom and scroll are the client's.
  Reattaching reloads the page; that is accepted.
- Network and file I/O for clients go through the server, on a plane of
  their own, separate from the log. Streams belong to the connection
  that opened them and end with it. The plane is HTTP-shaped and nothing
  else: file reading and watching are HTTP requests too, a watch being a
  response that streams `(version, path, contents)` frames.
- The host-file scheme a web view uses is `apexfile://`.
- `Preview` is a pipe through a converter, live from the buffer.
  External applications (Marked) are an ordinary rule anyone can add.
- Preview from a terminal or the CLI on a file that is not open opens it
  first. The preview window's buffer is a normal buffer; debounce and
  diffing keep the log small, and we measure before inventing a
  buffer-without-history.
- The preview follows dot: scroll sync is in scope, as a second pass.

*As built, overlays:* a web view is a native view above everything the
client paints, so an overlay (the picker, the finder, the tools
menu) would be under it. Rather than hide the views while
one is up, the client cuts a hole: each overlay records its bounds as
it is laid out, and the last thing laid out masks every view's layer
with its rectangle less the overlays' (a CAShapeLayer, even-odd, the
panels' shadow margin included), so the overlay shows through and the
page stays live around it. No overlay over a view, no mask. The
picker also dims the window behind it, and a page is above that veil
as it is above everything else: so each page gets the veil itself, a
CALayer of the veil's colour in the page's own layer (`Webs::set_veil`,
`shell::veil` the one colour for both), above the page's layers and cut
by the same holes. A layer takes no events, so the page answers the
pointer as it did.

Order of work, done in this order: the I/O plane (porting today's
`Watch` onto it), then web windows with `wry`, then `apex md` and
`apex tool preview`.

---

## 1. The I/O plane

*As built (stage 1):* `Io{stream, frame}` both ways, `IoFrame::{Request,
Response, Body, End, Reset}`, `GET file://` (with `Watch`: `FileFrame`
bodies, version 1 first), `PUT file://`; `ReadFile`/`Watch`/`Unwatch`/
`File` and the per-connection watch sets are gone; `apex io` drives it
from a shell; `Remote::{io_open, io_send, io_end, io_response,
io_collect, io_next_file, read_file, watch, unwatch}` for programs.
*Stage 2:* `CONNECT host:port` (a thread per tunnel connects and reads;
the daemon writes; the client's `End` half-closes, the far end's close
ends the stream; a refused connection is a 502) and `http(s)://` (any
method, the body gathered until `End`, fetched with `ureq` on a thread,
status, headers and body streamed back; statuses pass through, a
failure before the head is a 502, after it a `Reset`). `apex io
CONNECT HOST:PORT` is nc over the plane.
*Pacing* (`pace.rs`, after Manifold's `Mux`): a request with a `Paced`
header has its body acknowledged as the daemon takes it (`IoAck`, the
paced bytes of the connection in all), and the client sends it only as
the link takes it (`IoPlane::send_paced`): no more on the way than a
budget steered by the queue the round trips show, as LEDBAT steers --
grown while the queue is under 15 ms (or a fifth of the round trip),
shrunk while over. A file on its way leaves a key behind it no more than
that queue and a piece.
The daemon's bodies are paced the same way, and all of them: each
connection has a pacer of the daemon's (`Conn::pacer`), the client's
reader says what it has taken of every `Body` (`ClientMsg::IoAck`), and
a thread that answers -- a blob's chunks or patch, a fetch, a tunnel's
far end -- waits for room and sends in pieces (`Pacer::pieces`), so a
patch of megabytes is many frames and a key's echo goes between them.
What is sent without waiting (a refusal, a watched file's version, a
relay's frame) is counted all the same. A connection gone ends the
waits; a tunnel with no room stops reading its socket.
*Drops* (`drops.rs`): `PUT apex-drop:NAME` with `Key` and `Length` is a
file dropped on another machine, for `~/.apex/drops/KEY/NAME` -- its
own name, the key the client's of the file. Here already: a 200 with
`Have` and its `Location`, nothing to send. Else a 100 with the
`Location` it will have, the body (paced), and a 200 once it is there
whole: it comes in as `.NAME.N.part` and takes its name only whole, and
one stopped, cut off or short leaves nothing. A week after it was last
given, it goes.

### 1.1 Why a second plane

`ReadFile`, `Watch` and `Unwatch` are already connection-scoped messages
rather than log entries, but they live in the same enum as everything
else and the daemon keeps their bookkeeping by hand: a `watched` set per
connection, `drop_watches` on gone and on fencing, `unwatch_unused` to
reference-count the file watcher. Web views need more of the same kind
of thing (fetches, tunnels), driven by programs on the client that are
outside the shared state. So: one socket, two planes. The log plane is
what DESIGN.md §6 describes. The I/O plane is a set of numbered streams
multiplexed beside it.

### 1.2 Streams

Two messages, one per direction:

```
ClientMsg::Io { stream: u32, frame: IoFrame }
ServerMsg::Io { stream: u32, frame: IoFrame }

IoFrame
  Request  { method, url, headers }      opens the stream (client → server)
  Response { status, headers }           the answer's head (server → client)
  Body     (bytes)                       either direction, any number
  End                                    the sender is done
  Reset    { reason }                    abort, either direction
```

A client picks stream ids (odd, increasing; the server never opens a
stream). A stream is open from `Request` until both sides have sent
`End` or either has sent `Reset`. Postcard-encoded like every other
frame: HTTP is the shape, not the encoding. There is no HTTP/1.1 text on
the wire and no HTTP library on the log side of the daemon.

HTTP is the right shape because it already has the three things needed:
a request that opens, a body that streams, and `CONNECT` for a raw byte
tunnel. Nothing else is added; in particular there is no second "raw
stream" kind.

Every stream belongs to the connection that opened it and dies with it.
A fenced UI keeps its streams (they are read-only and it is still
attached); they end when its connection does. That removes the
per-connection sets and the special handling on fencing.

### 1.3 Schemes the server answers

`file://` — files on the host, resolved as the server resolves names.

- `GET file:///path` reads the file: `Response{200}`, `Body` frames, `End`.
  Errors are `Response{404|403|500}` with the message as body.
- `GET file:///path` with header `Watch: 1` never ends on its own. The
  first body is the file now; then, on every change the host's watcher
  sees, another `(version, path, contents)` frame (a postcard struct per
  `Body`; version is a counter per stream). The client ends the watch by
  sending `End` or `Reset`. The daemon keeps one filesystem watch per
  path, reference-counted by open streams, sharing the watcher the
  server already runs for open files (DESIGN.md §9).
- `PUT file:///path` writes the body to the file (used later by tools on
  the client side; Put from the UI stays a proposal on the log plane).

`http://`, `https://` — fetched by the host with a streaming client
(`ureq` or `reqwest`), request body forwarded, response streamed back.
For a program on the client that wants a resource as the host sees it.

`CONNECT host:port` — a byte tunnel. The server opens the TCP connection;
from then on `Body` frames flow both ways until `End`. This is how a web
view's own traffic reaches the host's network (§2.3).

The daemon does not do TLS: for `https://` the host's HTTP client does;
for `CONNECT` the web view does, end to end through the tunnel.

### 1.4 What moves onto the plane

- `ReadFile` → `GET file://`.
- `Watch`/`Unwatch`/`File` → `GET file://` with `Watch: 1`, ended by the
  client. The remote Preview of today (a subscribed local copy under a
  mirrored path, for an external application) is one such stream.
- `Conn.watched`, `drop_watches`, `unwatch_unused` go away; a stream
  table per connection replaces them.

Tools keep the log plane for everything they do today. The lsp tool
reads buffers from entries, not files; win never touches files.

`apex events` and the CLI are unaffected. A CLI verb `apex io GET URL`
(streaming the body to stdout) is cheap and useful for testing the
plane headlessly; it is the first thing to build after the frames.

---

## 2. Web windows

### 2.1 State

*As built (stage 4):* no web shard. `Body::Web` carries nothing; the
URL is the window's path (`Window.path`), exactly as a terminal's
directory is, so `WebNavigate{window, url}` is a `WindowOp::Path` plus
a `Visit` on the navigation stack, and `OpenWeb{col, url}` makes the window. Titles are
not kept yet. `WinKind::Web` for rules (`-kind=web`). A `Goto` to a URL
no window shows opens a web window on it (the daemon and the client
both), which is also what Back does after a page moved on: a new window
on the old page rather than the same window going back.

A third body kind beside text and terminal:

```
Body::Web(WebId)

web shard (per window, pinned to the server like term)
  WebOp::Navigate { url, title }      the client hosting the view reports where it is
  WebOp::Title    { title }
```

Session state is the URL and the title; nothing else. The window's name
is the title (or the URL until there is one), so the tag reads as acme
would name it. The client that hosts the view proposes `Navigate` when
the page navigates (links, redirects, form posts), so a reattach
elsewhere lands on the current page. *As built*: the reported URL is
the view's own at page load, the main frame's; WebKit's navigation
policy callback fires for every frame (an ad's, a captcha's) without
saying which, so it is not the source of the name, and `about:` URLs
(the blank page a redirect passes through) are never reported.
Navigations also push onto the
session's navigation stack (`LayoutOp::Visit`, DESIGN.md §6.1), so
`Back`, `Fwd`, ⌘[ and ⌘] work across web and text windows alike.

The Edit menu over a page is the page's: with the pointer over a web
window, Copy, Cut, Paste and Select All (and their keys) go to the
WKWebView's own editing actions, so a selection in a page or a preview
copies and a field in one pastes; elsewhere they act on the text under
the pointer as before.

Cookies, local storage, history, zoom and scroll live in the client's
own data store, one per session URL, never in the log. Attaching reloads
the page.

Two ways to open one:

- `Newweb URL` in a tag (acme's word, a stub today) or `apex web open
  URL` from a shell: a window on a URL.
- `cmd | apex web [-name NAME]`: a window whose HTML comes from a
  buffer (§2.4).

`Del` closes it as any window. Zerox of a web window is a second view
on the same URL, not a shared page.

### 2.2 Rendering

*As built (stage 4):* `client/web.rs` keeps one `wry` view per web
window, placed by a `canvas` element at the body's rectangle every
frame, hidden while the tools menu, the finder or the picker is up and
when the layout does not draw the window, dropped with the window; a
name that changed under it (a Goto, another client) is loaded. The
view's traffic is its own until stage 5.

*Keys and the pointer:* a native view keeps the pointer's moves over
it to itself, so the client asks the system where the pointer is
(`native_mouse`) whenever a page could be under it: the page under the
pointer is "the window" for ⌘[, ⌘] and the rest, and a timer gives the
keyboard to the page under the pointer and back to gpui's view when it
leaves, as keys follow the pointer everywhere in acme. A web window's
tag carries `Back Fwd Get`, the page's history and reload, which the
client does itself (⌘[ and ⌘] reach them through the window under the
pointer); in other windows those words stay the navigation stack's.
`Web` in the top row opens a web window on the URL given after it or
selected: `file://` URLs and paths are the host's files (`apexfile://`,
relative paths from the window's directory), and a `file://` link
followed in a page goes the same way, and a `file://` link carrying a
line (`?line=N`, or GitHub's `#L7`) opens the file in a text window at
that line instead (a `Goto`). The page's own context menu (back,
forward, reload) is WebKit's, untouched. A web window's handle shows
the live colour, as a terminal's does, and breathes towards pale while
the page loads (WebKit's page-load events, drawn on the pointer timer).
`apex md` pages are styled as the editor is: acme's papers and inks,
Lucida Grande for text and Menlo for code, code blocks on a grey
ground (inline code only in the fixed-width face), headings unruled.
Front matter (a `---` or `+++` block at the top) is left out of the
page; the line markers still count its lines, so following dot stays
right. (A document draws it, quietly: DESIGN.md "Documents".) The page
reads markdown as a document does (`apex_html::markdown`), mathematics
among it: shown as its TeX, not set. The stylesheet takes its colours
from `--apex-*` variables
that the client sets on every page rendered from a buffer (a
`<style id="apex-theme">` it adds, rewritten in place when the theme
changes, so Dark and Light follow the View menu without a reload); a
page whose stylesheet does not use them is untouched. Every code block
gets a copy handle, a button the client's script adds (on re-renders
too): clicking it sends the block's text over the page's IPC
(`copy:`), into the snarf buffer and onto the clipboard.

*The scrollbar:* a page's is acme's, where a text window's is and as
wide (`SCROLLWID`), drawn by the client in a strip left of the view as
a text window's is, a line and a bar (`lane.rs`). The page's own is hidden, horizontal included, by a
stylesheet a script on every page adopts (`scrollbar-width: none` and
`::-webkit-scrollbar`), a constructed one rather than a `<style>`
element, so re-rendering a buffer's page, which morphs the document
head and all, cannot take it out. The same script says where the page
is, once a frame when that or the page's length changes (scroll,
resize, load, and a `ResizeObserver` on the document): `scroll:top,
height,view` over the IPC, in CSS pixels, from which the bar is the
part of the track the view covers. A Look in the page says where its
places are the same way (`look:found;place,place,…`, each a share of
the page's length in 4096ths, with the marks and again empty when they
go), for the ticks in the scrollbar. The bar takes acme's buttons, repeating
while held as a text window's does: B1 takes the page back by as far as
the pointer is down the bar, B3 forward by as much (what is at the
pointer comes to the top), B2 to as far down the page as the pointer is
down the bar; the wheel over the bar scrolls the page. Clicks go to the
page as `scrollBy` and `scrollTo` on its scrolling element. A page that
scrolls an element of its own inside a fixed document (some web apps
do) shows no bar, and the scrollbar does not move it; its content still
scrolls under the wheel as before.

*Spike (stage 3), done:* a `wry` 0.56 child view built with
`build_as_child` on gpui's `Window` (which implements
`HasWindowHandle`) sits exactly at the rectangle gpui gives, in logical
coordinates with a top-left origin, moves with `set_bounds`, and hides
and shows with `set_visible`; the `mac-proxy` feature's
`with_proxy_config(ProxyConfig::Http)` sent the page's traffic to a
localhost `CONNECT` proxy on macOS 26; and a gpui element painted over
the same area is indeed hidden behind the native view. `wry` is the
dependency.

gpui has no web view; Zed's `gpui_web` is gpui compiled to WebAssembly,
not a browser. The view is a native `WKWebView` (WebKitGTK on Linux)
placed as a child view of the gpui window at the rectangle the layout
gives the window body. The `wry` crate does this on both platforms and
is taken as the dependency rather than bridging Objective-C ourselves.

A native child view draws above everything gpui paints. The tools menu,
the finder (⌘P) and the session picker are gpui overlays and would be
hidden behind a web window. To start, web views are hidden while any
gpui overlay is up and shown again when it closes; if that proves
annoying the overlays move into small windows of their own. Column and
window resizing move and clip the native view with the layout.

Keys: a web body takes the keyboard when the pointer is over it, as
text and terminals do. Mouse: B1 goes to the page; B2 and B3 on the
tag work as in any window; B2/B3 inside the page are the page's
(B3 = context menu is suppressed, since acme's B3 means plumb, and a
page's own selection can be plumbed with the B3 on the selected text
through the tag's `Look` as a later refinement).

*As built, Look in a page:* `Look` in a web window's or a preview's tag,
and B3 there on text no rule takes, find in the page rather than in a
buffer: a web window has none, and a preview's is the HTML, which is not
what the user sees. The leader queues the text (`Node::find_in_page`,
drained by the client each sync) instead of searching seltext, and the
client runs WebKit's `window.find` in the view, case-blind, wrapping,
from the page's own selection onward (backwards for shift-B3), which
selects the match and scrolls it into view; `Look` with nothing after it
looks for the page's selection again. The pointer is not moved to what
was found, as it is in text. What was found is marked, and so is every
other place the text is in the page, by CSS custom highlights
(`LOOK_SCRIPT`), which paint without touching the DOM, so a preview's
morph neither drops them nor diffs against them: the place found in the
selection's colour deepened a quarter of the way to the ink, the others
in the selection's colour -- told apart by how dark, not by hue. The
places are found in the page's text joined across inline markup (a word
half bold is one place) and broken at block edges; the page's own
selection is painted clear while the marks are up, so as not to cover
the one found, and a click or a key in the page takes them down.

### 2.3 Network through the server

*As built (stage 5):* `plane::IoPlane` is the link's I/O plane for
threads (streams they open get their frames from the link's reader
directly, through a sink registry); `plane::start_connect_proxy` is
the localhost `CONNECT` proxy, one per web-hosting client link, each
accepted connection a `CONNECT` stream on the plane; every view's data
store is pointed at it (`mac-proxy`), so its traffic leaves from the
host. With no link (an in-process server) the view is on its own. A
web view never sends a loopback connection through a proxy, so a page
on the host's `127.0.0.1` or `localhost` is loaded under an alias the
proxy undoes (`127-0-0-1.apex-host`, `localhost.apex-host`); the
session sees the bare name, navigations are mapped back, and a link to
a bare loopback name inside a page is rerouted the same way. Absolute
loopback URLs in a page's own resources (images, scripts) still go to
the client's loopback, and the page's server sees the alias in its
`Host` header: known gaps. The app bundle allows cleartext loads
(`NSAllowsArbitraryLoads`), since App Transport Security would
otherwise refuse `http://` to anything but a bare localhost, the alias
included.

`WKWebView` cannot intercept `http` or `https` with a scheme handler;
only custom schemes. It can, on macOS 14 and later, take a per-data-store
proxy configuration. So:

- The client runs a small HTTP `CONNECT` proxy on localhost, one per
  session connection, and points the view's data store at it.
- Each proxied connection is a `CONNECT host:port` stream on the I/O
  plane; the host opens the TCP connection. TLS is between the page and
  the origin, through the tunnel.

The page sees the host's network: an internal dashboard on the remote
box just works, which is the point of a remote session. Locally the
tunnel is a loop through the daemon and costs little.

On macOS before 14, and if WebKitGTK's proxy setting misbehaves, the
fallback is the view's own network, documented as such. It is not the
design.

### 2.4 `apexfile://`

*As built (stage 5):* an asynchronous custom protocol per view: the
path is fetched with `GET file://` on the plane (the disk, with no
link), answered with a content type from the extension, and watched
from then on (one watch stream per path per page, capped at 200,
ended with the page); a change after the first frame reloads the page.
WebKit dispatches a custom scheme only when the URL has a host, so the
client loads `apexfile:///path` as `apexfile://localhost/path` and maps
navigations back; the session never sees the `localhost` form.

A custom scheme handled by the client: `apexfile:///path` is
`GET file:///path` on the plane. With it:

- `Newweb apexfile:///home/me/doc.html` renders a host file; the handler
  adds `Watch: 1` and reloads on change.
- Relative resources of a page built from a buffer (§2.5) resolve
  through a `<base href="apexfile:///dir/">`, so images and stylesheets
  beside the source load from the host.

MIME types come from the extension; the response headers carry them.

### 2.5 HTML from a buffer

*As built (stage 6):* `Body::Html(buffer)`, a text buffer the client
shows as a page: `cmd | apex web [-label LABEL]` (`Proposal::OpenHtml`,
a scratch window at the current directory, labelled `web` unless
given), edited and got as text. The
view is built with the HTML and, on every later version, patched in
place by an injected script (a small morphdom: nodes matched by
position and name, attributes and text updated), so scroll and state
survive; a `<base>` on the window's directory (`apexfile://`) is
added unless the HTML brings one. A link followed in such a page does
not navigate it: one that leaves the host (`http`, `https`, not the
host's loopback) opens in the system's browser, as a link in a document
does; one to the host's files or loopback opens a window on it (a
`Goto`).
`WinKind::Web` too.

A web body may render a text buffer instead of a URL: `cmd | apex web`
makes a window whose body buffer holds the HTML and whose view renders
it. The HTML lives in the log, which is fine at the sizes commands and
converters produce; editing the buffer re-renders.

The client keeps the page alive across re-renders: rather than reloading,
it patches the document in place through injected script (a morphdom-
style diff of the new HTML against the DOM), so scroll position and any
state in the page survive. The base URL is `apexfile://` at the source's
directory when there is one (the preview tool sets it; §3.2).

---

## 3. Preview

*As built (stage 7):* `apex tool preview FILE` (crate
`apex-tool-preview`, a command named `preview`) opens the file if need
be (a `Goto`), finds or makes FILE's preview, an HTML window of kind
`Preview` at FILE's path (`OpenHtml`), in the column beside the source, marks it live, and
renders the source buffer through the converter on every change once
it has settled for 250 ms, writing the page as a minimal diff
(`ReplaceRange` over the changed span); it ends with either window and
a second `Preview` warps to a live one. Converters are
`Preview.EXT` settings, `apex_core::preview` resolving the session's,
then any attachment's, then the defaults (`md`/`markdown`: `apex md`,
`html`/`htm`/`svg`: `cat`; an empty setting turns one off). The server
derives the rules for every setting it sees (session and attachments
alike), so the client derives none; `apex preview FILE` runs the tool
as a command of the session; `apex md` is pulldown-cmark with tables,
footnotes, strikethrough, task lists and a small stylesheet. External
applications are a rule (`-run='open -a Marked $file' -priority=10`);
the client's `-client=preview` action (a local app or Quick Look on a
watched copy) stays for rules that ask for it. Not yet: line markers
and following dot (§3.3).

### 3.1 A pipe, live from the buffer

`Preview` on a file window runs `apex tool preview` on the host, a
command named `preview` in the top row, `apex ps` and `Kill`. Live means
from the buffer, not the file: the log carries the source, so the tool
subscribes to its entries as the lsp tool does, waits for a few hundred
milliseconds of idle, pipes the current text through the converter and
writes the HTML into the preview window. Unsaved edits show; `Put`
changes nothing. Watching the file on disk would be the wrong signal.

The tool:

- opens, or reuses, a web-bodied window at the source's path, of kind
  `Preview` (as an errors window is one at its directory, of kind
  `Errors`), in the column beside it,
  rendering from a buffer (§2.5);
- injects `<base href="apexfile:///dir/of/the/source/">`, so relative
  images and stylesheets resolve through the plane;
- replaces the window's buffer with the new HTML as a minimal diff
  (`ReplaceRange` over the changed span), so the log grows with the edit
  rather than with the document;
- exits when either window closes; `Del` of the preview ends it.
  A second `Preview` on the same source warps to the existing preview
  rather than starting another.

`apex preview FILE` from a terminal, and `Preview` from the CLI, open the
file first if it is not open, then do the same.

### 3.2 Converters are settings; one ships with apex

A converter is a command reading the source on stdin and writing HTML on
stdout, named by extension in settings: `Preview.md`, `Preview.rst`,
`Preview.dot`. The default profile carries:

```
apex set Preview.md 'apex md'
apex set Preview.markdown 'apex md'
apex set Preview.html cat
apex set Preview.svg cat
```

`apex md` is a Markdown-to-HTML converter built into the CLI on the
pulldown-cmark crate: GitHub-flavoured tables, task lists, footnotes,
strikethrough, a small default stylesheet, and line markers (§3.3).
Requiring pandoc on every host for the common case would be a poor
default.

*Mermaid:* a ```` ```mermaid ```` fence becomes `<pre class="mermaid">`
holding the diagram's source rather than a code block, and the page
draws it. The client carries Mermaid itself (12.0.0, the browser build,
vendored gzipped in `crates/apex-client/assets/`, unpacked once on first
use), so a diagram needs no network and the page's HTML, which the
session replicates as the preview window's text, stays as small as the
Markdown. A page from a buffer runs a small script: when it has a
`pre.mermaid` and no Mermaid it asks for it (`mermaid:` over the IPC),
the client evaluates its copy in that page, and each block is drawn in
the page's theme (`neutral` on light, `dark` on dark, read off the
`--apex-bg` the client sets). A block keeps the source it was drawn from:
re-rendering the page morphs it, and the morph leaves a drawn diagram
alone while its source is unchanged and resets it when it is not, so
typing elsewhere in the document does not redraw every diagram, and a
drawing that finishes after its source changed is dropped. A theme
change draws them all again. A diagram Mermaid cannot parse shows its
source, with the error as the block's tooltip. Diagrams get no copy
handle and no code-block ground. Someone who wants more adds a setting:

```
apex set Preview.rst 'pandoc -f rst -t html5'
apex set Preview.dot 'dot -Tsvg'
```

Rules are derived from these settings, so the verb is offered only in
windows whose extension has a converter. Today the client derives them
from its own per-attachment settings (DESIGN.md §7, *as built*); the
server takes over deriving rules for session settings (from the
profile), the client keeps deriving them for its attachment's.

External applications are an ordinary rule at a higher priority, and
nothing else is special about them:

```
apex plumb rule add -verb=Preview -file='\.md$' -run 'open -a Marked $file'
```

`Preview.EXT` then means one thing, a converter, and the remote case
(an application on the client showing a host file) is the same rule
with the client-side action and a watch stream behind it, as today.

### 3.3 Following dot

*As built (stage 8):* `apex md` writes an empty `<span class="apex-line"
data-line="N">` before every block (paragraph, heading, quote, code,
item, table, HTML block) with the source line it starts on, from 1;
the client, placing FILE's preview page each frame, takes dot's line
in FILE's window and scrolls the page so the last marker at or before
it sits a quarter down the view, only when that line changed. Any
converter that writes such markers gets the same.

Because the tool sees the source window's selection in the log, the
preview can follow dot. `apex md` emits `data-line="N"` on block
elements (pulldown-cmark gives byte offsets; the converter maps them to
lines). On a selection change in the source, the tool proposes nothing
on the log; the client that renders the preview watches the source
window's dot in its own mirror and scrolls the page to the marker
nearest the current line, through injected script. Converters that do
not emit markers get no sync and nothing breaks. This is a second pass,
after the rest works.

### 3.4 Log size

Every re-render is entries in the preview buffer. Debounce bounds the
rate; the diff bounds the size to what changed in the output. A normal
buffer, with undo, to start. If measurement shows a long editing session
on a large document bloating the log, the options are a shorter undo
bound for preview buffers or a buffer kind not kept in history; neither
is designed until it is needed.

---

## 3½. Diff

`apex diff [-C DIR] [FILE]` shows a unified diff -- what `diff -u` or
`git diff` writes, from FILE or stdin (`git diff | apex diff`) -- as a
page in the window `DIR/+Diff`: side by side, the old file on the left
and the new on the right, laid out as rsc's review lays out a change
(`crates/apex-diff`), while the page is wide enough for that (1100
pixels, about seventy columns of code a side); narrower, one above the
other, as `diff -u` writes it -- a line both sides share once with both
its numbers, a changed run's removed lines and then its added ones. The
page carries both and a media query picks, so the layout follows the
column as it is resized, with nothing rendered again.

The page is kept plain, as acme is: the paper and the text, the line
numbers dim, no bands, boxes or bold. Each file has a line naming it,
with a rule under it that stays at the top while its lines go by, a
`from` for a rename, how much it changed (`+N −M`) and what the diff
said of it (a mode, "Binary files … differ"); a dim `@@ −a +c @@` line
says where each hunk starts and the function it is in. Side by side
there are three kinds of changed line and only three looks: a removed
line is tinted on the left with nothing on the right, an added line
tinted on the right with nothing on the left, and a changed line --
one removed and one added in its place -- has both. There is one tint
for removed and one for added, the whole line; the part of a line that
changed is not marked. Text before the first file (a commit message,
`git show`'s header) is left out, and a hunk ends when it has the lines
its header counts, so a `---` in it is never the next file.

The colours are the page's theme, as every page from a buffer has
(`--apex-*`), so the page follows light and dark with the rest. Added is
a pale green and removed a pale orange rather than red (`--apex-add`,
`--apex-del`: #D8F0DC and #FFECC8, #203A2C and #443418 on dark). Under a
deuteranopia simulation red runs into the green, where this orange
stays 14 from it in CIELAB (16 on dark), and each clears the paper by
at least 8 (11 on dark). A line breaks at a space where it can
(review breaks anywhere, which suits a browser's width and splits every
other word in half a column).

`Prev` and `Next` are in the window's tag: B2 on them steps between
chunks, as review's `p` and `n` do in Gerrit's sense of a chunk -- a run
of changed lines, several to a hunk -- in the layout showing and across
files. Each goes from the chunk it last landed on (marked by a bar down
its edge), or from what is in view when the page has been scrolled away
from that, and brings the chunk up to a few lines below the file's
header; one already there stays put. They are the page's own words: a
page from a buffer may say which words it answers, as `<meta
name="apex-verbs" content="Prev Next">`, and B2 on one of those in its tag
runs the page's `apexVerb(word)` rather than a command (`web::page_verbs`).
A page says so rather than apex guessing, so a word it does not answer
means in its tag what it means anywhere.

Every file name and line number is a link, and nothing else is: a click
on a number opens its file in a text window at that line of the file as
it is now; a click in a line's text does nothing, so a
line can be selected without opening anything. A removed line's number
opens at the line of the new file where it was, and a name at its
file's first hunk. A deleted file has nowhere to go and no links. The paths are the diff's, `a/` and `b/` taken off a git
diff's, under `-C`'s directory or the current one. The links are
`apexfile://localhost/PATH?line=N`, not `file://`: a page from a buffer
has no origin WebKit lets navigate to a `file:` URL -- it refuses before
the navigation handler hears of it -- and a link on apex's own scheme is
asked about like any other, and taken as a file at a line.

The window is scratch (a page labelled `Diff` at the directory): made in the
last column the first time, written over after that, nothing for `Del` to
ask about. Tools get the same: `Tool::diff(text, dir)` in apex-tool,
`diff {text, dir?}` in the bridge, `Diff(text, dir)` in the Go package.

## 4. Wire summary

Added to DESIGN.md §6.1 when built:

```
client → server
  Io{stream, frame}                       the I/O plane: Request opens; Body, End, Reset
  (ReadFile, Watch, Unwatch removed)

server → client
  Io{stream, frame}                       Response, Body, End, Reset
  (File removed)

proposals
  OpenWeb{col, url}                       a web window on a URL
  WebNavigate{window, url, title}         the hosting client reports the page

shards
  web (pinned to the server)              WebOp::Navigate{url, title} · Title{title}
```

### 2.6 The basic set, and what a web window is not

A web window is for a dev server's page, documentation, and a tool's
own page. It is not a browser: no tabs, bookmarks, passwords,
extensions, reader or downloads, and none wanted. What it has besides
the address, the history and Get (`web.rs`, `webbar.rs`):

- **Zoom**, the client's, by site: ⌘+ ⌘− ⌘0 over the page (`zoom.rs`).
- **Open**: the page handed to the Mac's browser, where that browser
  could reach it -- not the host's loopback from another machine,
  which exists only through §2.3's proxy.
- **A failed load said**, in the view's place, with Get to try again:
  `wry` reports none, so WebKit's two delegate methods for it are
  added to wry's delegate (`fail`).
- **A new window asked for** (`target=_blank`, `window.open`) is a web
  window beside, never a native one; another program's scheme goes to
  the Mac. Only on a press in the page.
- **Inspect**: WebKit's inspector, enabled for a view when it is first
  asked for there.

## 5. Open questions

- Linux: WebKitGTK's proxy configuration and child-view placement under
  Wayland need trying before the client claims it.
- Whether a web window's page selection should feed the snarf buffer
  (⌘C in the page copies as a browser would; making it acme's snarf is
  a small bridge, probably wanted).
- Printing and downloads inside a page: out of scope; a download link
  is plumbed to the host instead, later.
