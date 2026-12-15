# The I/O Plane and Pages

A **page** is a window whose body the client draws as a web document instead of text or a terminal grid. Preview's rendered Markdown, `apex diff`'s side-by-side view, the agent tool's transcripts and a web browser on a URL are all pages. A page is session state like any other window. What it shows, where it has navigated to, how many times it has been reloaded and (for some pages) how far it is scrolled all live in the replicated log, so every client that attaches draws the same page. The pixels are a native `WKWebView` that each UI client places over the window's body rectangle.

Pages need things the log is not built to carry: file bytes, file watches, HTTP fetches and raw TCP tunnels. The **I/O plane** carries them. It is a second set of numbered, HTTP-shaped streams multiplexed over the same session socket as the log, and it is scoped to the connection that opens them. This page covers both halves, and the client's scrollbar and outline for a page. For the log side of the wire, see [The Attach Protocol](attach-protocol.md). For how page state changes reach a leader, see [Proposals](proposals.md). For the tools that write pages, see [Preview, Web and Diff Tools](tool-pages.md).

## Two planes on one socket

WEB.md sets out the rule that the two planes never mix. The **log plane** carries entries, leases and proposals, and everything on it is replicated. The **I/O plane** carries `Io { stream, frame }` messages in both directions ([proto.rs:204-207](crates/apex-server/src/proto.rs#L204-L207)). They are never logged, they belong to the connection that opened them, and they end when that connection ends. A fenced UI keeps its streams until its connection closes ([WEB.md:114-117](WEB.md#L114-L117)). The plane is "HTTP-shaped and nothing else": reading a file, watching it, fetching a URL and opening a tunnel are all requests. The frames are postcard-encoded like every other message. HTTP/1.1 text never appears on the wire.

```mermaid
flowchart LR
    subgraph Client["UI client (apex-ui)"]
        View["WKWebView per page"]
        Proxy["localhost CONNECT proxy (plane.rs)"]
        Fetcher["apexfile and apextool handlers"]
        Plane["IoPlane (ids, sinks)"]
        View -->|"http(s) traffic"| Proxy
        View -->|"custom schemes"| Fetcher
        Proxy --> Plane
        Fetcher --> Plane
    end
    subgraph Daemon["apexd"]
        Io["Daemon::io / io_request"]
        Files["file GET, Watch, PUT"]
        Tunnel["CONNECT tunnel thread"]
        Fetch["http(s) fetch thread (ureq)"]
        Relay["tool relay"]
        Io --> Files
        Io --> Tunnel
        Io --> Fetch
        Io --> Relay
    end
    Tool["Tool attachment (apex-tool)"]
    Plane <-->|"ClientMsg::Io / ServerMsg::Io"| Io
    Relay <-->|"streams from 0x80000000"| Tool
```

Sources: [WEB.md:21-36](WEB.md#L21-L36), [WEB.md:59-160](WEB.md#L59-L160), [crates/apex-server/src/proto.rs:204-246](crates/apex-server/src/proto.rs#L204-L246)

## Frames and streams

`IoFrame` has five variants, and both directions use the same type ([proto.rs:221-227](crates/apex-server/src/proto.rs#L221-L227)):

```rust
pub enum IoFrame {
    Request { method: String, url: String, headers: Vec<(String, String)> },
    Response { status: u16, headers: Vec<(String, String)> },
    Body(Vec<u8>),
    End,
    Reset { reason: String },
}
```

A client opens a stream by sending `Request` on an id it picks itself. `IoIds` hands out odd, increasing numbers, starting at 1 and stepping by 2 ([plane.rs:17-29](crates/apex-server/src/plane.rs#L17-L29)). The server answers with `Response`, any number of `Body` frames, and `End`. Either side may send `Reset` to abort. A client never sends `Response`, and the daemon ignores one if it arrives.

A file's bytes go one way, `apex-blob:` (DESIGN.md "Bytes", `blobs.rs`): a file's version is a manifest of content-defined chunks named by their hashes, sent as length-prefixed records; a watched file sends its version again at each change. There is no `file://` transfer: the daemon answers it with `501`.

The daemon tracks each connection's open streams in `Conn::streams: HashMap<u32, IoStream>`. One enum says what each stream is:

| `IoStream` | Opened by | Held state |
|---|---|---|
| `Blob { ask, body, started }` | `apex-blob:…` | what is asked, its body until `End`, and whether a thread is answering it |
| `BlobWatch { path }` | `GET apex-blob:file:PATH` with `Watch: 1` | the path, whose version is sent again at each change |
| `Tunnel { sock, pending, headed }` | `CONNECT host:port` | the socket once it connects, bytes that arrived before then, and whether the 200 has been sent |
| `Fetch { method, url, headers, body, started, headed }` | `http://` or `https://` | the request; the body is gathered until `End` |
| `Relay { conn, stream }` | `tool://NAME/…` | the other half of the relay, on the tool's connection |

Sources: [crates/apex-server/src/proto.rs:214-276](crates/apex-server/src/proto.rs#L214-L276), [crates/apex-server/src/daemon.rs:136-174](crates/apex-server/src/daemon.rs#L136-L174), [crates/apex-server/src/plane.rs:17-54](crates/apex-server/src/plane.rs#L17-L54)

## What the daemon answers

`Daemon::io` receives every client frame. It first checks whether the stream is half of a relay. If so, it forwards the frame unchanged to the other half and tears both halves down on a `Reset`, or on an `End` from the tool's side. Otherwise it dispatches on the frame type ([daemon.rs:984-1050](crates/apex-server/src/daemon.rs#L984-L1050)). `io_request` picks the handler from the method and the URL scheme ([daemon.rs:1054-1110](crates/apex-server/src/daemon.rs#L1054-L1110)):

- **`apex-blob:`** is `blob_request` (`blobs::Ask`): `GET apex-blob:file:PATH` the file's version (with `Watch: 1`, again at each change, from the session's file watcher; `Have: ID` and the version the client holds is not said first), `POST apex-blob:get` and `apex-blob:missing` asked with hashes, `POST apex-blob:put` sent chunks, `GET`/`PUT apex-blob:patch?from=A&to=B` a zstd patch between versions, and `PUT apex-blob:file:PATH` with `Blob: ID` the file written as that version. Each is answered on a thread of its own, from the daemon's store.
- **`CONNECT host:port`** (a `tcp://` prefix is accepted too) is handled by `io_connect`. It spawns a thread that resolves the target and tries each address with a 15-second timeout. The thread hands a clone of the socket back to the state thread as `IoUp::Connected`, then reads from the socket and posts each chunk as `IoUp::Data`. The state thread writes everything the client sends straight into the socket. Bytes that arrive before the connection is up are kept in `pending` and flushed once it is ([daemon.rs:1112-1161](crates/apex-server/src/daemon.rs#L1112-L1161)). An `End` from the client half-closes the socket with `shutdown(Write)`. The stream ends when the far end closes.
- **`http://` and `https://`** are handled by `io_fetch`, which fetches with `ureq` on a thread and sets `http_status_as_error(false)` so that every status passes through. The `Host` and `Content-Length` headers are dropped. For `GET`, `HEAD`, `DELETE` and `OPTIONS` the fetch starts immediately. For any other method the daemon gathers the body until the client's `End` ([daemon.rs:1163-1206](crates/apex-server/src/daemon.rs#L1163-L1206)). The daemon does no TLS of its own: for `https` the host's HTTP client does it, and inside a tunnel the web view does.
- **`tool://NAME/…`** goes to `io_relay` (see below).
- Any other scheme gets `501`.

Results from the worker threads come back to the single state thread as `Event::Io(conn, stream, IoUp)`. `io_up` then forwards them, but only while the stream is still open. A failure before the response head becomes `502` with the reason as the body. A failure after the head becomes `Reset` ([daemon.rs:1208-1250](crates/apex-server/src/daemon.rs#L1208-L1250)).

### Watches as streaming responses

There is one filesystem subscription per path per session. It is shared with the watcher the server already runs for open files, and the open streams act as its reference count. When the watcher or the two-second rescan reports a change, the server waits on a thread for the file to be whole (`Server::follow`, [settle.rs](crates/apex-server/src/settle.rs)), makes its version there (`blobs::version`, its chunks into the daemon's store), and `file_changed` sends it to every `BlobWatch` stream on that path, in every connection of the session. So a file half written is not said, and a burst of writes is one version. The receiving side (`PlaneHost::watch`) says a version only when it is not the last one said, so a change reported twice is said once, and a change made between the first read and the start of the OS's watch is said when the rescan first looks at the file. When a watch stream ends, whether by `End`, `Reset` or the connection going, `unwatch_unused` drops the subscription if no other stream still wants the path ([daemon.rs:1337-1354](crates/apex-server/src/daemon.rs#L1337-L1354)). This design replaced the older `ReadFile`, `Watch` and `Unwatch` messages along with the per-connection `watched` sets ([WEB.md:146-153](WEB.md#L146-L153)).

### Tool-served requests and the relay

A page `via` a tool loads `tool://NAME/path`. `io_relay` looks for a connection in the session whose attachment is named `NAME`. If it finds one, `relay_to` opens a stream on that connection, numbered from `RELAYED = 0x8000_0000` upward so that it cannot collide with the odd ids the tool picks for itself. It records each half as the other's `Relay` and forwards the `Request` ([daemon.rs:1254-1283](crates/apex-server/src/daemon.rs#L1254-L1283)).

If no such tool is attached but a rule whose action is `Tool(NAME)` has a `start` command, the request is held as `Held::Stream` and the command is run. When the tool says hello, the held request is relayed to it ([daemon.rs:631](crates/apex-server/src/daemon.rs#L631)). If the tool does not attach within `START_WAIT` (10 s), the request gets `503` ([daemon.rs:1422](crates/apex-server/src/daemon.rs#L1422)). With no rule to start the tool, it gets `503` straight away. See [Plumbing](plumbing.md) for `start`.

On the tool's side, `apex-tool` treats incoming streams at or above `0x8000_0000` as requests and leaves lower ones for other users of the link. It gathers each request's body until `End` and then emits `Event::Request(Served)`. The tool answers with `Tool::respond(req, status, headers, body)`, which sends `Response`, the body in 256 KiB chunks, and `End` ([apex-tool/src/lib.rs:507-536](crates/apex-tool/src/lib.rs#L507-L536), [lib.rs:580-592](crates/apex-tool/src/lib.rs#L580-L592)).

Sources: [crates/apex-server/src/daemon.rs:984-1354](crates/apex-server/src/daemon.rs#L984-L1354), [crates/apex-server/src/daemon.rs:1393-1425](crates/apex-server/src/daemon.rs#L1393-L1425), [crates/apex-server/src/daemon.rs:1637-1643](crates/apex-server/src/daemon.rs#L1637-L1643), [crates/apex-tool/src/lib.rs:507-592](crates/apex-tool/src/lib.rs#L507-L592)

## The plane from a client's side

A program has two ways to use the plane.

**Pumped by the owner.** `Remote` exposes `io_open`, `io_send`, `io_end`, `io_take`, `io_response`, `io_collect` and `io_next_body`, plus the file helpers `read_file`, `write_file` and `file_host` (over `apex-blob:`). These read frames from `link.io` as the owner steps the link. The CLI's `apex io` is built this way ([remote.rs:804-925](crates/apex-server/src/remote.rs#L804-L925)).

**From threads.** `IoPlane` (in `plane.rs`) is a cloneable handle made of the link's `Outbound` sender, the shared `IoIds`, and an `IoSinks` registry that maps a stream to an mpsc `Sender`. `IoPlane::open` registers a sink before it sends the request. The link's reader thread (`spawn_reader`) offers every `ServerMsg::Io` to the sinks first, so frames for a stream that a thread is waiting on go straight to that thread and never reach the UI's queue ([remote.rs:1056-1082](crates/apex-server/src/remote.rs#L1056-L1082)). `IoPlane::fetch` performs one whole request with a timeout. It sends `End` after a body, or with no body for `http*` and `tool://` URLs. The result is `(status, headers, body)`, or an error such as "timed out waiting for the host" ([plane.rs:56-138](crates/apex-server/src/plane.rs#L56-L138)). `reset` sends `Reset` and drops the sink; `close` only drops the sink.

`apex io [-watch] METHOD URL` drives the plane from a shell: `GET` and `PUT` on files, a watch, `GET` on a URL fetched by the host, and `CONNECT HOST:PORT` acting as `nc` ([apex-cli/src/main.rs:440](crates/apex-cli/src/main.rs#L440), implemented by `io_cmd` at [main.rs:2067](crates/apex-cli/src/main.rs#L2067)). These integration tests exercise the plane: `a_watched_file_streams_its_changes_until_unwatched` ([cli.rs:397](crates/apex-cli/tests/cli.rs#L397)), `tunnels_and_fetches_go_through_the_host` ([cli.rs:700](crates/apex-cli/tests/cli.rs#L700)) and `a_web_views_proxy_and_files_ride_the_plane` ([cli.rs:834](crates/apex-cli/tests/cli.rs#L834)).

Sources: [crates/apex-server/src/plane.rs:56-138](crates/apex-server/src/plane.rs#L56-L138), [crates/apex-server/src/remote.rs:804-925](crates/apex-server/src/remote.rs#L804-L925), [crates/apex-server/src/remote.rs:1056-1140](crates/apex-server/src/remote.rs#L1056-L1140), [crates/apex-cli/src/main.rs:440-441](crates/apex-cli/src/main.rs#L440-L441), [crates/apex-cli/src/main.rs:2066-2067](crates/apex-cli/src/main.rs#L2066-L2067)

## The Page kind in the core

A window's body is one of `Text`, `Term` or `Page(Source)` ([entry.rs:49-56](crates/apex-core/src/entry.rs#L49-L56)). A page's state is split between the body and fields that every `Window` carries:

| Piece | Where | Meaning |
|---|---|---|
| `Source::Buffer(id)` | `Body::Page` | The document is a buffer's HTML. It is written with ordinary edits, replicated, and patched in place on change. Used by Preview, diffs and the agent's pages. |
| `Source::Url` | `Body::Page` | The document is at `Window::path`. |
| `Via::Host` (the default) | `Window::via` | The document and its resources are fetched through the session's host: its network, and its files as `file:///…`. |
| `Via::Client` | `Window::via` | Fetched by the machine showing the window. Only the user makes these, never a tool. |
| `Via::Tool(name)` | `Window::via` | Served by that tool over the plane (`tool://name/…`). |
| `base` | `Window::base` | Where relative addresses resolve. If empty for a buffer page, the folder of the buffer's name is used. |
| `reload` | `Window::reload` | A counter. Each client loads the page again when it moves. |
| `scroll` | `Window::scroll` | Buffer pages only: `Scroll::Line(n)` (the last `data-line` marker at or before source line n) or `Scroll::Fraction(f)`. |

`WindowOp::Create` carries `via` and `base` alongside the body and path, and starts `reload` at 0 and `scroll` at none. Three window ops change a page afterwards. `Path` records a navigation, `Reload` bumps the counter, and `PageScroll` sets the scroll. `State::apply` handles them in [state.rs:671-673](crates/apex-core/src/state.rs#L671-L673). `State::hash` includes `via`, `base`, `reload` and `scroll`, so replicas that diverge on page state are detected ([state.rs:956-957](crates/apex-core/src/state.rs#L956-L957)).

On the leader, `Node::open_page` turns a `NewPage { content, via, base, label }` into entries. For `NewContent::Html`, it creates a scratch buffer of `WinKind::Page` (the base defaults to the folder of the buffer's name), then the window. For `NewContent::Url`, it creates a window whose path is the URL. `reload_page` refuses a window that is not a page. `scroll_page` refuses anything but a buffer page, because a URL page scrolls on the client, and it appends nothing if the scroll value is unchanged. `web_navigate` accepts only `Source::Url` pages and appends `WindowOp::Path` when the URL differs. A page's link history deliberately stays off the session's navigation stack: "its history is its tool's" ([node.rs:620-743](crates/apex-core/src/node.rs#L620-L743)). Other attachments reach these through `Proposal::OpenPage`, `Navigate`, `Reload` and `PageScroll` ([proposal.rs:45-55](crates/apex-server/src/proposal.rs#L45-L55), [proposal.rs:222-240](crates/apex-server/src/proposal.rs#L222-L240)). The SDK wraps them as `Tool::new_page`, `new_web_page`, `navigate` and `reload` ([apex-tool/src/lib.rs:699-755](crates/apex-tool/src/lib.rs#L699-L755)).

```mermaid
classDiagram
    class Window {
        body: Body
        path: String
        via: Via
        base: String
        reload: u64
        scroll: Option~Scroll~
        owner: Option~AttachmentId~
    }
    class Body {
        Text(BufferId)
        Term(TermId)
        Page(Source)
    }
    class Source {
        Buffer(BufferId)
        Url
    }
    class Via {
        Host
        Client
        Tool(String)
    }
    class Scroll {
        Line(u32)
        Fraction(f32)
    }
    Window --> Body
    Body --> Source
    Window --> Via
    Window --> Scroll
```

Sources: [crates/apex-core/src/entry.rs:45-113](crates/apex-core/src/entry.rs#L45-L113), [crates/apex-core/src/entry.rs:192-208](crates/apex-core/src/entry.rs#L192-L208), [crates/apex-core/src/state.rs:662-673](crates/apex-core/src/state.rs#L662-L673), [crates/apex-core/src/node.rs:620-743](crates/apex-core/src/node.rs#L620-L743), [ARCHITECTURE.md:705-751](ARCHITECTURE.md#L705-L751)

## Drawing pages on the client: `web.rs`

`Webs` owns one `WebHost` per page window. A `WebHost` wraps a `wry::WebView` built as a child of gpui's window with `build_as_child`, which on macOS is a `WKWebView`. `Webs` also owns the shared event channel, the session's `IoPlane`, and the port of the `CONNECT` proxy. `Acme::io_plane` returns a plane only when the backend is a remote link. An in-process `Backend::Local` has none, and its views use their own network and read files from disk directly ([app.rs:4417-4424](crates/apex-client/src/app.rs#L4417-L4424)).

### Placement every frame

The body element calls `Acme::web_place(w, bounds, window)` each time it is laid out ([app.rs:4329-4383](crates/apex-client/src/app.rs#L4329-L4383)). It creates `Webs` with a plane the first time a view is wanted. Overlays no longer hide the view: it is always placed visible, and holes are cut where overlays are (see below). `web_place` then branches on the body:

- **Buffer page.** The client reads the buffer's text and version and works out the directory: `base`, or else the buffer name's folder. It calls `Webs::place_html`. On first use, `build` loads the HTML after `dress` has rewritten it. `dress` turns `file://` links in `href`, `src`, `srcset`, `poster`, `action` and CSS `url()` into `apexfile://localhost…`, adds `<base href="apexfile://localhost DIR/">` unless the page brings its own (`with_base`), and puts a `<style id="apex-theme">` with the `--apex-*` colours at the start of the head ([web.rs:1968-2050](crates/apex-client/src/web.rs#L1968-L2050)). When the version changes, a page without scripts is not reloaded. Instead, `morph_script` patches the DOM in place by matching nodes by position and name, so scroll position and page state survive, and a drawn Mermaid diagram is kept while its source is unchanged ([web.rs:2076-2107](crates/apex-client/src/web.rs#L2076-L2107)). A page with `<script>` elements of its own (`scripted`) is the exception: scripts parsed by the morph's `DOMParser` do not run when inserted, so `place_html` loads such a page afresh and has `scrolled_to` restore its last scroll position once it has loaded, and again 300 ms later ([web.rs:1139-1164](crates/apex-client/src/web.rs#L1139-L1164), [web.rs:2052-2071](crates/apex-client/src/web.rs#L2052-L2071)). If `Window::scroll` is set, `Webs::follow` applies it once per new value: to a `data-line` marker a quarter of the way down the view, or to a fraction of the page ([web.rs:1592-1607](crates/apex-client/src/web.rs#L1592-L1607)).
- **URL page.** If `page_orphaned` finds that the page's `Via::Tool` has no attachment, the client draws a placeholder rather than a page ([app.rs:4372-4374](crates/apex-client/src/app.rs#L4372-L4374), [app.rs:4411-4415](crates/apex-client/src/app.rs#L4411-L4415)). Otherwise `Webs::place` builds the view on `webkit_url(path)`. If the window's path later differs from the URL the view last loaded or reported, the state has moved the page (a Goto, another client, a tool's `navigate`), and the view loads the new path ([web.rs:1120-1134](crates/apex-client/src/web.rs#L1120-L1134)). `set_owned` tells the page through `window.__apexOwned` whether a tool owns it.
- **Both.** `Webs::reloads(w, win.reload)` reloads the view when the logged counter moves. It ignores the counter's first value ([web.rs:1609-1634](crates/apex-client/src/web.rs#L1609-L1634)).

After layout, `Webs::settle` hides views for windows the layout does not draw and drops views for windows that are gone. A view that had the keyboard hands it back to gpui first ([web.rs:1348-1353](crates/apex-client/src/web.rs#L1348-L1353)).

### What a view is built with

`build` installs a set of initialization scripts and handlers ([web.rs:1166-1346](crates/apex-client/src/web.rs#L1166-L1346)):

| Piece | Purpose |
|---|---|
| `CURSOR_SCRIPT` | Reports the CSS cursor under the pointer (`cursor:`) and button presses (`down:`). WebKit's own cursor never reaches the screen inside this window. A `down:` clears the toasts. |
| `KEEP_SCRIPT` | Keeps the page's selection painted while the keyboard is elsewhere (`__apexAway`/`__apexBack`). |
| `SCROLL_SCRIPT` | Hides the page's own scrollbar with a constructed stylesheet and reports `scroll:top,height,view` once per frame when it changes, for acme's scrollbar drawn over the view. |
| `NAV_SCRIPT` | On a page a tool owns, intercepts plain left-clicks on links in the main document and posts `nav:URL` instead of following them. |
| `BRIDGE_SCRIPT` | Defines `window.apex.send` and `apex.onmessage`, except in an `http:` or `https:` document. |
| `FILE_SCRIPT`, `ANCHOR_SCRIPT`, `COPY_SCRIPT`, `MERMAID_SCRIPT`, `TOC_SCRIPT` | Installed for buffer pages only: file links made by scripts, anchors, copy handles on code blocks, Mermaid on request (`mermaid:`), and the outline (`toc:`, see below). |
| Page-load handler | `Loading(started)` events. For URL pages it also reports `Navigated(apex_url(url))` from the main frame's URL, ignoring `about:` pages. |
| Navigation handler | In buffer pages, a link to a host file becomes `Link` (its owner's to say), and every other link becomes `Link` too, except `about:blank`. In any page, a file link with a line, or to a file the view does not show itself, becomes `Open(path, line)`. In URL pages, `file://` links become `Reroute` to `apexfile://`, bare-loopback links become `Reroute` through the alias, and `about:` steps pass. Everything else proceeds. |
| Proxy config | For any page not fetched on the client's own network (`Via::Client`), `wry::ProxyConfig::Http` pointing at the local `CONNECT` proxy. |
| `apexfile` and `apextool` protocols | Asynchronous custom-scheme handlers, each request served on its own thread by `Fetcher`. |

The IPC handler turns the page's `window.ipc.postMessage` strings into `WebEvent`s by prefix: `down:`, `mermaid:`, `scroll:`, `toc:`, `cursor:`, `copy:`, `msg:` and `nav:` ([web.rs:1195-1240](crates/apex-client/src/web.rs#L1195-L1240)).

### URL forms

The session and WebKit spell some URLs differently. `webkit_url` and `apex_url` convert between the two forms, and the session only ever sees its own ([web.rs:2135-2163](crates/apex-client/src/web.rs#L2135-L2163)):

| Session form | View form | Why |
|---|---|---|
| `tool://NAME/p` | `apextool://NAME/p` | WKWebView can only intercept custom schemes. |
| `apexfile:///p` | `apexfile://localhost/p` | WebKit dispatches a custom scheme only when the URL has a host. |
| `http://127.0.0.1:N/…` | `http://127-0-0-1.apex-host:N/…` | A web view never sends a loopback name through a proxy, so the host's loopback travels under an alias that the proxy undoes. |
| `http://localhost/…` | `http://localhost.apex-host/…` | Same reason. |

Sources: [crates/apex-client/src/web.rs:1-66](crates/apex-client/src/web.rs#L1-L66), [crates/apex-client/src/web.rs:1120-1346](crates/apex-client/src/web.rs#L1120-L1346), [crates/apex-client/src/web.rs:1968-2163](crates/apex-client/src/web.rs#L1968-L2163), [crates/apex-client/src/app.rs:4329-4424](crates/apex-client/src/app.rs#L4329-L4424), [crates/apex-server/src/plane.rs:140-196](crates/apex-server/src/plane.rs#L140-L196)

## Network through the host: the CONNECT proxy

`WKWebView` cannot intercept `http` or `https` with a scheme handler, but on macOS 14 and later it accepts a proxy configuration per data store ([WEB.md:353-369](WEB.md#L353-L369)). `start_connect_proxy(plane)` binds `127.0.0.1:0` and accepts connections, each handled on its own thread by `proxy_one` ([plane.rs:198-296](crates/apex-server/src/plane.rs#L198-L296)). For each connection, `proxy_one`:

1. Reads the request head byte by byte up to the blank line, with a 64 KiB cap. Anything other than `CONNECT` gets `405`.
2. Undoes the loopback alias in the target host (`unalias_host`).
3. Opens a `CONNECT` stream on the plane and waits up to 30 s for the answer. A non-200 answer becomes `502 Bad Gateway`, with the plane's status in `X-Apex-Status`. No answer becomes `504`.
4. Replies `200 Connection Established`. It then pumps the socket into the stream on one thread, sending `End` when the socket closes, and pumps the stream's `Body` frames into the socket until `End` or `Reset`.

TLS runs between the page and the origin, end to end through the tunnel. The page therefore sees the host's network: on a remote session, an internal dashboard on the remote machine loads as it would there. The alias has known gaps. Absolute loopback URLs in a page's own resources still go to the client's loopback, and the page's server sees the alias in its `Host` header ([WEB.md:334-351](WEB.md#L334-L351)). `APEX_WEB_DEBUG` in the environment makes the proxy and the views log what they do.

```mermaid
sequenceDiagram
    participant V as WKWebView
    participant P as proxy_one (client)
    participant L as IoPlane / link
    participant D as apexd (io_connect)
    participant O as origin server
    V->>P: CONNECT example.com:443
    P->>L: Io Request CONNECT example.com:443
    L->>D: ClientMsg::Io
    D->>O: TCP connect (thread)
    D-->>L: Response 200
    L-->>P: frame via sink
    P-->>V: 200 Connection Established
    V->>P: TLS bytes
    P->>D: Io Body frames
    D->>O: write to socket
    O-->>D: bytes (reader thread)
    D-->>P: Io Body frames
    P-->>V: bytes
    O-->>D: close
    D-->>P: Io End
    P-->>V: shutdown
```

Sources: [crates/apex-server/src/plane.rs:140-296](crates/apex-server/src/plane.rs#L140-L296), [crates/apex-client/src/web.rs:1315-1320](crates/apex-client/src/web.rs#L1315-L1320), [WEB.md:332-369](WEB.md#L332-L369)

## `apexfile://` and `apextool://`

`Fetcher::serve` answers `apexfile://` requests ([web.rs:1668-1705](crates/apex-client/src/web.rs#L1668-L1705)). It serves the bundled fonts first, from the client itself (`fonts::serve`). Otherwise it strips `localhost` (and the alias, if present), decodes the path with `file_url_path`, and reads it as every file is read (`hostfiles::read`, over `apex-blob:`), or from the disk when there is no plane. A file that is not there is `404`; another failure is `502`. Once served, the file is watched from the version read, and a change reloads the page. The content type comes from `mime_for` on the extension ([plane.rs:333](crates/apex-server/src/plane.rs#L333)), and non-200 answers are `text/plain`.

After a successful read, `Fetcher::watch` watches the path from the version just read (`hostfiles::last_of`), so only a change is said. There is at most one such watch per path per page, and at most 200 per page. Each new version sends `WebEvent::Reload`. The watches end when the `WebHost` is dropped ([web.rs:1733-1767](crates/apex-client/src/web.rs#L1733-L1767), [web.rs:482-492](crates/apex-client/src/web.rs#L482-L492)). Editing an image or stylesheet on the host therefore reloads the page that uses it. For a buffer page, a reload marks its version stale (`u64::MAX`), and the next placement morphs it (or reloads it, if it has scripts) ([web.rs:1625-1634](crates/apex-client/src/web.rs#L1625-L1634)).

`Fetcher::serve_tool` turns `apextool://NAME/…` into `tool://NAME/…` and passes the method and body through with `plane.fetch`. It takes the content type from the tool's `Content-Type` header, or else from the extension. An error is `502`. With no plane it answers `503`, because an in-process session has no tools to ask ([web.rs:1710-1729](crates/apex-client/src/web.rs#L1710-L1729)).

`plane::host_file` is the client's reading of a link to a host file (`file://` or `apexfile://`, with a line from `?line=N`, `#LN` or a compiler-style `:N[:M]`). Both the navigation handler and `follow_link` use it ([plane.rs:298-330](crates/apex-server/src/plane.rs#L298-L330)).

Sources: [crates/apex-client/src/web.rs:1655-1767](crates/apex-client/src/web.rs#L1655-L1767), [crates/apex-server/src/plane.rs:298-340](crates/apex-server/src/plane.rs#L298-L340)

## Page events, owners and the script bridge

Views report into `Webs`' channel. `Acme::web_events` drains it each sync and acts on each event ([app.rs:4470-4533](crates/apex-client/src/app.rs#L4470-L4533)):

- `Navigated(url)` records the URL in the host, so that the window's name following it is not mistaken for a move to load. It tells the owner, and proposes `Navigate` if the window's path differs.
- `Ask(url)`, and `Link(url)` on an owned page, become `ClientMsg::Ask { Request::Navigate }` (`ask_owner`, [app.rs:4585-4590](crates/apex-client/src/app.rs#L4585-L4590)). The daemon forwards the ask to the window's owner and gives it `ASK_ANSWER` (2 s) to reply. If nobody owns the window, or the owner does not answer in time, the asker receives `Answered { answer: None }` ([daemon.rs:768-791](crates/apex-server/src/daemon.rs#L768-L791), [daemon.rs:209](crates/apex-server/src/daemon.rs#L209)). `page_answers` carries out the reply. `Handled` does nothing. `Redirect(u)` goes to `u`. `Allow`, `Default` or no answer go to the original URL. For a URL page this is a `Navigate` proposal when the target is `http(s)`, `apexfile`, `file` or `tool`; any other target is passed to the system's `open`. For a buffer page the link is followed with `follow_link` ([app.rs:4596-4627](crates/apex-client/src/app.rs#L4596-L4627)).
- `Link(url)` on a page nobody owns goes straight to `follow_link`: a host file with a line, or one the view does not show as a page, becomes a `Goto`; an off-host `http(s)` link goes to the system browser (`/usr/bin/open`); anything else, including the host's own loopback, becomes a `Goto` that opens a window on it ([app.rs:4535-4555](crates/apex-client/src/app.rs#L4535-L4555)).
- `Title`, `Loading` and `Message` are sent to the owner as `ClientMsg::WindowEvent`, which the daemon delivers only to the owner's connection ([daemon.rs:801-809](crates/apex-server/src/daemon.rs#L801-L809)). `Message` is forwarded only if `bridged(w)` holds: the page is a buffer page, or a `Via::Tool` page at a `tool://` path. A page fetched from the web never speaks to an owner, even if it fakes `window.ipc` ([app.rs:4563-4572](crates/apex-client/src/app.rs#L4563-L4572)).
- `Copy` puts a code block's text into the snarf buffer (`LayoutOp::Snarf`) and onto the clipboard. `Scroll`, `Toc` and `Looks` update the page's scrollbar state (where it is, its outline, and where a Look's matches are, for the ticks), `Cursor` updates the pointer, `Reroute` loads an aliased or `apexfile` URL and proposes the new path, and `Open` becomes a `Goto` at a line.

`page_owned(w)` holds only for a remote, unfenced client showing a page owned by an attachment other than its own. `tell_owner` checks it before sending anything, which is how "only the leading client reports what happens in a page" is enforced ([app.rs:4557-4581](crates/apex-client/src/app.rs#L4557-L4581)).

The bridge also runs the other way. A tool calls `Tool::post_to_page(w, json)`, which sends `ClientMsg::PostToPage`. The daemon accepts it only from the window's owner and forwards it to the session's leader, which queues it in `link.page_posts`. `page_answers` hands it to `Webs::post`, and that calls `window.apex.onmessage(json)` in the page. Posted messages are never logged ([daemon.rs:792-800](crates/apex-server/src/daemon.rs#L792-L800), [web.rs:1544](crates/apex-client/src/web.rs#L1544)). A tool opts into navigation questions and page events with `Tool::handle_pages`, and then hears `Event::Navigate` (answered with `answer_navigation`) and `Event::Page` ([apex-tool/src/lib.rs:537-545](crates/apex-tool/src/lib.rs#L537-L545), [lib.rs:594-616](crates/apex-tool/src/lib.rs#L594-L616)). The wire types are `Request::Navigate`, `NavAnswer` (`Allow`, `Redirect`, `Handled`, `Default`) and `WindowEvent` (`Navigated`, `Loading`, `Title`, `Message`) ([proto.rs:407-449](crates/apex-server/src/proto.rs#L407-L449)).

```mermaid
sequenceDiagram
    participant Pg as Page script
    participant C as Leading UI (Acme)
    participant D as apexd
    participant T as Owning tool
    Pg->>C: ipc "nav:URL" (owned page)
    C->>D: Ask Navigate window url
    D->>T: Ask (2 s deadline)
    T->>D: Answer Navigate Redirect or Allow or Handled
    D->>C: Answered
    C->>D: Propose Navigate (URL page)
    D-->>C: Entries WindowOp Path
    Pg->>C: ipc "msg:JSON" (apex.send)
    C->>D: WindowEvent Message
    D->>T: WindowEvent
    T->>D: PostToPage JSON
    D->>C: PostToPage (to leader)
    C->>Pg: apex.onmessage(JSON)
```

Sources: [crates/apex-client/src/app.rs:4470-4627](crates/apex-client/src/app.rs#L4470-L4627), [crates/apex-server/src/daemon.rs:768-809](crates/apex-server/src/daemon.rs#L768-L809), [crates/apex-server/src/proto.rs:132-143](crates/apex-server/src/proto.rs#L132-L143), [crates/apex-server/src/proto.rs:407-449](crates/apex-server/src/proto.rs#L407-L449), [crates/apex-tool/src/lib.rs:537-616](crates/apex-tool/src/lib.rs#L537-L616), [ARCHITECTURE.md:753-773](ARCHITECTURE.md#L753-L773)

## The page scrollbar and outline

The page's own scrollbar is hidden by `SCROLL_SCRIPT`, and acme's scrollbar is drawn over the view's right edge as it is over a text. In the body element ([main.rs:445-484](crates/apex-client/src/main.rs#L445-L484)) a zero-paint `canvas` records the bar's bounds in `Acme::web_bars` ([app.rs:665](crates/apex-client/src/app.rs#L665)), works out the thumb from the page's reported scroll (`Webs::thumb`), and hands `Webs::set_bar` a `BarLook`: the strip's width, an optional gutter, the thumb, and the outline's ticks. The lane counts as open when the pointer has opened it (`lane_open`) or when the outline is out for this window (`acme.outline.open == Some(w)`); an open lane widens the pass-through strip and shows a gutter and a stronger thumb. On macOS `set_bar` draws that as a CALayer inside the page's own layer and rebuilds it only when the look changes ([web.rs:960-1044](crates/apex-client/src/web.rs#L960-L1044)). The bar's strip is registered as a pass-through region for the hit-test override (`bar_pass`), so the pointer in the strip belongs to apex rather than to the page ([web.rs:833-838](crates/apex-client/src/web.rs#L833-L838)). `locate` maps a pointer in `web_bars` to `Region::WebScrollbar`, and the usual acme buttons apply: B1 and B3 scroll by the distance to the pointer, B2 jumps to a fraction ([app.rs:3157-3158](crates/apex-client/src/app.rs#L3157-L3158), [app.rs:4869](crates/apex-client/src/app.rs#L4869)).

### Where the outline comes from

A page's outline is the session's, as any window's is: `Node::outline(w)` (`apex_core::outline`) is the one reader of outlines, and for a page it returns what is kept on the window (`Window::outline`). The page is the provider, and the client showing it is how it is heard. `Acme`'s `WebEvent::Toc` handler keeps what the page said (`Webs::set_toc`) and proposes `Proposal::PageOutline { window, by, items }` with `Toc::items()`: each heading's level and title, its place among them as `at`, and its id, which is the element's own (`data-apex-id`, else `id`) where that can be written after `@`, else its title's slug, a repeat numbered (`names::slugs`). `Node::set_page_outline` appends `WindowOp::Outline` only when the items differ from the ones there, so a page that re-posts on every layout change writes nothing to the log. A page also says how its list is shown, which goes to the session with the outline (`Show`, `Crop`): `data-apex-crop="start"` (or `middle`, `end`) on an entry's element is where its title is cut when it is too long for its row, and on the root element or the body `data-apex-outline-lead="…"` is what the titles share, listed once and left off each, and `data-apex-outline-wide` asks for a list as wide as its rows need. The diff page (`apex_diff::page`) says all three. A page that no client shows has no outline; one whose client has gone has none either (the outline is `by` that attachment). `%N:@id` on a page is gone to (`Node::page_entry`, `Scroll::Outline(i)`, which a page at an address now takes too, and which a navigation clears); its text is not in the session, so nothing reads it by section.

What the session's outline does not carry stays in the client (`Webs::said`): where each heading is down the page, whether it is a path, and what B2 on it sends. `Acme::outline_of` joins the two for the lane, entry for entry, and shows nothing while their counts differ.

The headings come from `TOC_SCRIPT`, which is installed in buffer pages only. It collects every `h1` to `h4` that has text and posts them as `toc:` lines: first the page's scroll height, then one line per heading holding its level, its top in CSS pixels, a `p` if it sits in a `section.file` (a diff's file, whose `.name` element gives the label), what B2 on it sends, its id, and its title. It re-posts, at most once a frame, on resize, load and any DOM mutation, and only when the text changed ([web.rs:287-332](crates/apex-client/src/web.rs#L287-L332)). The client parses this into a `Toc { height, heads: Vec<TocHead { level, title, top, path }> }` ([web.rs:500-553](crates/apex-client/src/web.rs#L500-L553)):

| `Toc` method | What it answers |
|---|---|
| `at(i, scroll)` | Heading `i`'s position down the page, 0 to 1. The page counts as long as the larger of the outline's height and the latest scroll report, since it may have grown. |
| `current(scroll)` | The heading the view is in: the last one at or above a quarter of the way down the view, or the last of all once the page is scrolled to its foot. |

`Webs::said(w)` returns what the page last said. A page's lane is drawn when its outline has two or more headings. `Webs::toc_go(w, i)` calls `window.__apexTocGo(i)` in the page, which scrolls smoothly to the heading, 12 pixels short of it ([web.rs:1481-1501](crates/apex-client/src/web.rs#L1481-L1501)).

### Marks, the scrub list and the whole outline

What follows is one implementation for every window with an outline. `Acme::outline_of` reads `apex_server::outline::of` (which is `Node::outline` with the words a list shows beside an entry) and turns it into a `Toc`, a text's lines or a terminal's history rows standing for a page's pixels. Only where each entry is placed, and what going to a stop does (`outline_go`), differ by kind. A text that no tool has outlined has no lane stops: apex reads no headings out of a text for itself.

**At rest.** `Acme::lane_marks(w, height, scale)` gives the lane its `lane::Marks`, and the lane draws them always, not only under the pointer. `lane::marks` is pure. It places each stop with `lane::place`, takes the shallowest level present as the top level, and then:

| Stop | Drawn as |
|---|---|
| Top level, no other top-level stop within `CROWD` (9 points) | A circle, 4 points across |
| Deeper, no stop of any level within `CROWD` | A smaller circle (3, 2, 2 points by depth under the top) |
| Any stop within `CROWD` of its neighbour | Part of a run: the track drawn `RUN` (5 points) wide with round ends from the first such stop to the last, in the track's own ink (`Theme::run_ink`). Deeper stops in a run, and top-level stops that crowd each other, get no mark of their own |
| Failed (`TocHead::failed`: a command with a non-zero exit) | A diamond 7 points corner to corner, in `tone_failed`, whatever its level and however crowded |
| The stop the view is at (`Toc::current`) | A circle in the accent, whatever its level and however crowded (a diamond in the accent if it also failed) |

`paint_lane` draws the track, the runs, the bar, a Look's ticks, then the marks, and last the chosen stop's mark. The marks are cached per window (`outline::Kept`, in `Acme::outline_kept`). `Acme::outline_what` hashes what the outline is made from without building it (`Node::outline_stamp`, with a page's heading positions or a text's buffer version); the `Toc` is rebuilt only when that hash changes, and the marks only when the hash, the text's length, the current stop, or the lane's pixel height or scale changes (`lane::MarkKey`).

**Scrubbing.** `Acme::outline_hover` runs on every pointer move. In the lane of a window with an outline, the chosen stop (`Outline::near`) is the one nearest the pointer's height (`lane::nearest`; a tie goes to the one above), and `outline::scrub` lays out the scrub list: the chosen stop's row in the middle, up to three neighbours each side, sizes and ink strengths from `FALL`, the middle row level with the stop and the list clamped into the window. `outline_scrub` draws it in `shell::popover` chrome beside the lane (`side` picks the right, or the left when there is no room). The chosen stop's mark is drawn in the accent with a ring of the ground, even if it was folded into a run (`Marks::chosen`).

The list is held by a small state machine, `outline::hold`, over `Hold { Gone, Lane, List, Leaving(until) }` and where the pointer is (`whereabouts`: `Lane`, `List`, `Between`, `Away`). In the lane or on the list it stays. Between the two (the gap, or within 6 points of the list's edge) it stays as it was. Away from both it gets `GRACE` (250 ms): `outline_hover` starts one timer, and `outline_lapse` closes the list when it fires unless the pointer came back. On the list the layout is frozen (`Outline::scrub` is not recomputed) and the chosen stop is the row under the pointer (`Scrub::row_at`).

**Buttons.** `outline::press` decides what a button on a row does, for both lists:

| Button | Scrub list | Whole outline |
|---|---|---|
| B1 | Opens the whole outline, pinned, with this row chosen and under the pointer (`outline_expand`, `placed`) | Chooses the row; nothing else. Held, B2 copies a command and its output |
| B2 | Send: armed on press, sent on release on the same row (`outline_send`), then the row blinks and the list closes. Nothing if the row has nothing to send | The same |
| B3 | Goes to the stop (`outline_go`); the list stays under the pointer | Goes to the stop and closes the list |

The whole outline is the full list: a search field at the top, then one 26-point row per stop, indented 12 points per level, as tall as the window allows and scrolling. It ignores pointer movement. It closes on Escape, on B3 or Return on a row, after a B2 send, on a press anywhere outside it, or when its window or its outline goes.

**The search field.** The field is the pickers' (`shell::palette_field` over `field::field_view`, a `LineEdit` in `Outline::filter`). While the list is pinned `has_field` is true, so the keyboard and the Edit menu (cut, copy, paste, select all, undo, through `overlay_field`) are the field's, and `key_typed` sends every key to `outline_key`. `outline::key` sorts them:

| Key | What it does |
|---|---|
| Escape | Closes the list at once, whatever is typed (the finder's and the windows' menu's convention) |
| Return | Goes to the chosen row, as B3 does, and closes. With nothing matching, nothing |
| ↑ ↓, ⌃P ⌃N, Tab ⇧Tab, PageUp PageDown, ⌘↑ ⌘↓, Home End (`list::Move`) | Move the chosen row among the rows that match (`outline::step`), stopping at the ends |
| Anything else | `LineEdit::key`: typing and the field's editing keys |

When the text changes, `outline_narrow` calls `outline::narrow` over the titles of the outline the lane already keeps (`Kept::toc`), so a keystroke gathers nothing. `narrow` scores each title with `apex_core::fuzzy` and keeps the matches in the outline's order, not ranked. In a nested outline a matching row also keeps the headings above it (each nearest shallower stop, up to the top), marked as not matching and drawn in the dim ink; the arrows skip them, though B1, B2 and B3 work on them as on any row. The best-scoring match (the first, on a tie) becomes the chosen row. With no match the list shows `shell::NOTHING`. With an empty field the rows are the whole outline and the chosen row is left alone. The panel keeps its top and, once something is typed, the width it was drawn at; its height follows the number of rows, so it shrinks from the bottom. If the outline itself changes while the list is up, `outline_settle` narrows again with the same text.

**⌘K.** `shell::WholeOutline` (Go ▸ Outline…, `keys::Act::Outline`) calls `Acme::outline_recall`. It asks `subject` for the window the keys act on and `outline::recall` for what to do:

| Case | Result |
|---|---|
| The subject's window has an outline in its lane | Its whole outline opens pinned, through the same `outline_expand` as B1 on the scrub list: beside that window's lane (`outline_bar_of`), with the stop the view is at (`Toc::current`) chosen and placed level with its mark. Any picker that is up closes. The pointer is not read or moved |
| That window's whole outline is already pinned | It closes, as a picker's own key closes it |
| No subject, or a window with no outline | `attention::beep` |

Opening any picker (`Acme::again`) closes a pinned outline.

**The remembered filter.** `Outline::remembered` (`outline::Remembered`) maps a window to the last text typed in its field. It is client state only: it does not survive a restart, and `outline_settle` drops entries whose window has gone. `outline_narrow(true)`, which runs on every change to the field (a key, the Edit menu, the ×), records the field's text, and an empty field removes the entry. Closing the list (Escape, a press elsewhere, going to a row) does not touch it. `outline_expand` starts the field from `outline::recalled`: the remembered text with all of it selected, so typing replaces it and → or End keeps it, and the rows are narrowed with it against the outline as it is now. If the row that would have been chosen is not among the narrowed rows, the best match is chosen instead. While the field holds text it has a × at its right (`outline::clearable`); B1 on it empties the field, forgets the text and leaves the list up. The scrub list is never narrowed. A path title longer than 44 characters is cut from the front to its last 43. Both lists record their bounds in `panel_at`, which is also how they are treated as overlays over the native view (see the holes below).

In the lane itself the buttons are still acme's scrollbar everywhere, on a stop or off one.

Sources: [crates/apex-client/src/outline.rs:1-188](crates/apex-client/src/outline.rs#L1-L188), [crates/apex-client/src/web.rs:287-332](crates/apex-client/src/web.rs#L287-L332), [crates/apex-client/src/web.rs:439-553](crates/apex-client/src/web.rs#L439-L553), [crates/apex-client/src/web.rs:1476-1501](crates/apex-client/src/web.rs#L1476-L1501), [crates/apex-client/src/main.rs:445-484](crates/apex-client/src/main.rs#L445-L484), [crates/apex-client/src/app.rs:3657-3667](crates/apex-client/src/app.rs#L3657-L3667)

## Back, Fwd, Get and the web header

A URL page has no tag text. `webbar.rs` draws a header in the tag's place instead ([webbar.rs:87](crates/apex-client/src/webbar.rs#L87)). It holds the window's handle, which moves, resizes and folds the window like any other (`Acme::press_handle`, with B4 folding), plus back and forward buttons and an address pill. Clicking the pill starts a `UrlEdit` on a `LineEdit` pre-filled with the window path. Enter passes the typed text through `address()` and calls `node.web_navigate`. `address()` keeps any text with a scheme, `about:` or `data:` as it is. Text starting with `/` or `~` becomes `file://…`. Text starting with `localhost` or `127.0.0.1` becomes `http://…`, and anything else becomes `https://…` ([webbar.rs:33-84](crates/apex-client/src/webbar.rs#L33-L84)). While an address is being typed (or any other overlay is up: menu, finder, selector, command palette, switcher, overview, tag or session editing, pickers, quick open), `overlay_up` is true, which keeps the keyboard away from the pages ([app.rs:4426-4431](crates/apex-client/src/app.rs#L4426-L4431)).

`Acme::page_nav` handles the buttons and the tag words Back, Fwd and Get. On a window a tool owns, it proposes `Exec` of the word in the window, so the tool, which keeps the page's history, answers. On any other page, Get proposes `Reload`, so every client loads the page again, and Back and Fwd use the view's own WebKit history (`Webs::go`) ([app.rs:4385-4407](crates/apex-client/src/app.rs#L4385-L4407)).

A buffer page can declare words of its own with `<meta name="apex-verbs" content="Prev Next">`. `page_verbs` parses them from the first 8 KiB of the HTML, and B2 on one of those words runs `window.apexVerb(word)` in the page (`Webs::verb`). `apex diff`'s Prev and Next work this way ([web.rs:2165-2181](crates/apex-client/src/web.rs#L2165-L2181), [web.rs:1423](crates/apex-client/src/web.rs#L1423)).

Sources: [crates/apex-client/src/webbar.rs:1-192](crates/apex-client/src/webbar.rs#L1-L192), [crates/apex-client/src/app.rs:4385-4431](crates/apex-client/src/app.rs#L4385-L4431), [crates/apex-client/src/web.rs:2165-2181](crates/apex-client/src/web.rs#L2165-L2181)

## Zoom, Open, Inspect, failed loads and new windows

A web window is not a browser, and has a small set of what a page needs besides its address and history.

- **Zoom.** ⌘+ ⌘− ⌘0 are global actions; `shell::zoom_or_resize` asks the window whether the pointer is over a page at an address (`Acme::zoom_page`) and only otherwise resizes the text. `Webs::zoom` steps the view's `pageZoom` (wry's `zoom`; macOS 11) through `zoom::STEPS`, 50% to 300%, and sets every other view on the same site. A site is an http(s) address's host and port, or a tool (`zoom::site`); `zoom::keep` writes the `pagezoom` state file beside `fontsize`. A view is given its site's zoom when built and again in `Webs::navigated` when the site changes, since a WKWebView keeps its zoom across pages. Buffer pages are not zoomed. The header shows the percentage for `ZOOM_SAID`.
- **Open.** `webbar::outside(url, client, local)` decides what the Mac's browser is handed: the address itself; `file://` for an `apexfile://` page of a session on this Mac; or a refusal for a loopback address of another host's (`alias_loopback_url` changes it, the page is not `Via::Client`, and the session is not local), a host file there, and a `tool://` page. `Acme::open_outside` passes it to `client_do("open", …)`, the path a plumbed `Client open` rule takes, or writes the refusal to +Errors. The header shows the icon only where `outside` is `Ok`.
- **Failed loads.** wry 0.56's navigation delegate implements commit and finish and nothing for failure. `web::fail::hear` adds `webView:didFailProvisionalNavigation:withError:` and `webView:didFailNavigation:withError:` to that delegate's class with `class_addMethod` and sets the delegate on the view again, because WebKit records which methods a delegate answers when it is set. A provisional failure becomes `WebEvent::Failed(Failure { url, why, over })`: `web::failure` maps the `NSError` to a line (and to nothing for `NSURLErrorCancelled` and WebKit's "frame load interrupted"), the address is the error's `NSErrorFailingURLKey`, and `over` says the view still holds a committed page. `Webs::set_failed` stops the pulse; the layout draws `Acme::web_failure` instead of placing the view, which is hidden but still follows the window's name and reload count. Get loads the failed address with `load_url` (a view whose first load failed has nothing to reload); Back from a failure `over` a page only clears it. A failure after commit is `Loading(false)`.
- **New windows.** Without a handler wry returns no view from `createWebViewWithConfiguration`, and WebKit drops the navigation; allowing it makes a bare `NSWindow`. `with_new_window_req_handler` sends `WebEvent::Wants(url, pressed)` and denies. `web::asked` turns the address into `Asked::Window` (a `Proposal::OpenPage` in the page's column with the page's `Via`), `Asked::Mac` (`client_do("open")`) or `Asked::Blank` (said in +Errors). The navigation handler also sends `WebEvent::Outside` for any address `web::page_scheme` says no view loads (`mailto:`, `tel:`), which WebKit would drop silently. Both are honoured only when the page's `down:` message came within `PRESSED` (five seconds); otherwise +Errors says what was refused.
- **Inspect.** `Webs::inspect` sets `_setDeveloperExtrasEnabled:` on the view's `WKPreferences` and `inspectable` on the view, then sends `show` and `detach` to the view's `_inspector`, checking `respondsToSelector:` for each private one. wry's `devtools` feature, which does the first two for every view at creation, is not enabled.

## Opening what the Mac hands over

`mac/Info.plist` declares the `apex` URL scheme and document types (text and source, folders, and `public.data`), all with `LSHandlerRank` `Alternate`. `main` registers `opens::arrived` with gpui's `on_open_urls` before `run`, so an event that launched the app is kept in `opens::ARRIVED`. `Acme::open_arrived`, called from `render`, moves what arrived into the window's `opens::Waiting` and takes it once `session_up()`. `opens::what` classifies each URL (an address through `apex_server::address`, a `file://` path as a file or a folder) and `opens::route` decides: an address to `switch_for` or `goto`; a path to `goto` in the shown session when it is on this Mac, else to the most recently used local tab (`switch_to` then `goto_once_up`), else a line in +Errors.

## Living with a native view

A `WKWebView` draws above everything gpui paints and keeps pointer events to itself. The client works around this in four ways.

- **Holes for overlays.** As each overlay (picker, finder, tools menu, toast, the outline panel) is laid out, it records its bounds. `Webs::set_holes` then masks each view's layer with a `CAShapeLayer`: the view's rectangle minus the overlays' (even-odd fill), widened by each panel's shadow margin. The overlay shows through and the page stays live around it. The same rectangles, without the margins, go to a hit-test override, so clicks inside an overlay belong to the overlay; the scrollbar strip is added to that list as well. With no overlay over a view, the mask is removed ([web.rs:794-888](crates/apex-client/src/web.rs#L794-L888)).
- **The veil.** While a dialog dims the window, `set_veil` adds a `CALayer` of the veil's colour inside each page's own layer, at a high z-position, so the same holes cut it ([web.rs:895-958](crates/apex-client/src/web.rs#L895-L958)).
- **Keys follow the pointer.** `focus_tick` runs on a timer. It asks AppKit where the pointer is (`native_mouse`) and gives the keyboard to the page under it, or back to gpui's view (`focus_ui`) when the pointer is elsewhere, saving and restoring the page's selection as it goes ([web.rs:1068-1098](crates/apex-client/src/web.rs#L1068-L1098)). With the pointer over a page, the Edit menu's Copy, Cut, Paste and Select All go to WebKit's own selectors (`Webs::edit`).
- **Find in a page.** Look in a page's tag runs `LOOK_SCRIPT`. It uses `window.find` and marks matches with CSS custom highlights, so a morph neither drops the marks nor diffs against them. It also posts `look:found;place,…` over the IPC, each match's position as a share of the page's length, which `Webs::set_looks` keeps for the ticks in the page's scrollbar (an empty `look:` when the marks are taken down) ([web.rs:109-194](crates/apex-client/src/web.rs#L109-L194)). See [Mouse, Keyboard and Look](client-input.md).

### The canvas and the colour scheme

A page that sets no background shows the browser's default canvas, which is white beside the editor's ground in a light theme and a white slab in a dark one. `web.rs` deals with this with standard pieces only, and changes no page's styles.

- **The scheme signal.** Each view's `appearance` (AppKit's `NSAppearance`, Aqua or DarkAqua) is set from the editor's theme, not left to the system's. WebKit answers `prefers-color-scheme` from it, so a page with a light and a dark shows the one the editor is in. Dark is asked of the ground's colour (`dark_paper`), not of the appearance chosen, because Acme's palette is the same pale yellow in either.
- **What the page says.** `CANVAS_SCRIPT` runs in every page and reports three things over IPC (`canvas:`): whether the root or the body paints a background, the root's computed `color-scheme`, and the `<meta name="color-scheme">` content. It waits for stylesheets that are still loading, and says again when the root's or the body's attributes change, when the preferred scheme changes, and when a page comes back whole from the history.
- **The rule.** `canvas(paper, says)` is a pure function. `Says::dark` works out the page's used scheme as CSS defines it: both named, the preferred one; one named, that one; none named, light. The canvas is clear (`_drawsBackground` off, as `wry`'s transparent option sets it) exactly when the page's used scheme is the ground's, so its default text reads on the ground. Otherwise WebKit's own canvas is kept, as a browser shows it. A plain page that declares nothing therefore stays black on white in a dark theme, never black on dark.
- **Past the page's ends.** `underPageBackgroundColor` (macOS 12) is set to what the page stands on (the ground, or WebKit's canvas colour), and given back to WebKit (`nil`) for a page that paints its own background.

| Page | Light theme | Dark theme |
| --- | --- | --- |
| Declares `light dark` (root or meta), no background | Light, on the ground | Dark, on the ground |
| Declares `dark` only, no background | Dark, on WebKit's dark canvas | Dark, on the ground |
| Declares nothing, no background | Light, on the ground | Light, on WebKit's white canvas |
| Declares nothing, own background | Its own background | Its own background |
| From a buffer (`dress`) | The paper, from `html{background}` in the theme's style | The same |

The ground is what the client paints behind the view (`paper_behind`): `column` for a page from the web, `body_bg` for a page from a buffer. A view starts clear, so it shows the ground before its page has said anything; on a navigation it keeps the last page's setting until the new page reports. `Webs::drain` applies the reports, and `Webs::restyle` applies the rule again to every view when the theme changes.

Linux (WebKitGTK) placement and its proxy configuration are open questions. Most of the AppKit-specific code above is compiled out or stubbed off macOS.

Sources: [crates/apex-client/src/web.rs:794-1098](crates/apex-client/src/web.rs#L794-L1098), [WEB.md:38-51](WEB.md#L38-L51), [WEB.md:653-661](WEB.md#L653-L661)

## Design status and what remains

ARCHITECTURE.md §5's note dated October 2026 lists what is built: the Page kind (`Body::Page`, `Source`, `Via`), its state in the log, the request and event framework (`Ask`/`Answer`, `WindowEvent`, `PostToPage`), tool-served pages, the script bridge, and Preview and Web as tools started when first wanted. Three special cases from before remain. Page verbs are still parsed from HTML (`apex diff` has no tool to answer them), Look in a page still goes through `Node`'s `page_finds` queue, and `ClientDo` is still used for things other than pages ([ARCHITECTURE.md:685-696](ARCHITECTURE.md#L685-L696)).

Older sections of WEB.md describe `Body::Web`, `Body::Html`, `OpenWeb`, `OpenHtml` and `WebNavigate`. Those names are gone; where WEB.md and ARCHITECTURE.md §5 disagree, §5 describes what runs. The review in ARCHITECTURE.md also notes that the daemon's own HTTP fetch overlaps with `CONNECT` tunnelling, and that folder listings could become `GET file:///dir/` on the plane ([ARCHITECTURE.md:513-521](ARCHITECTURE.md#L513-L521)).

Sources: [ARCHITECTURE.md:670-869](ARCHITECTURE.md#L670-L869), [WEB.md:11-17](WEB.md#L11-L17)
