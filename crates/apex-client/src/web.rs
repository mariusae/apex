//! Web windows on the client (WEB.md §2): a native web view (`wry`,
//! WebKit) as a child view of the gpui window, placed over the body
//! rectangle the layout gives a `Body::Page(apex_core::Source::Url)` window, hidden while a gpui
//! overlay (the tools menu, the finder, the picker) would be painted
//! under it. The page's navigations come back as events the app turns
//! into `Navigate` proposals, so the window's name follows the page.
//!
//! The page's traffic goes through the session's host (§2.3): a
//! localhost `CONNECT` proxy whose tunnels are streams on the I/O
//! plane, which the view's data store is pointed at. `apexfile:///path`
//! is a file on the host (§2.4), fetched on the plane and watched, so
//! the page reloads when it changes. Without a link (an in-process
//! server) the view uses its own network and reads files directly.
//!
//! A page stands on the editor's paper where it can (`canvas`): the view
//! is told the theme's light or dark as its appearance, which is what a
//! page's `prefers-color-scheme` answers from, and a page drawn in the
//! scheme the paper is has no canvas of WebKit's under it, so one that
//! paints no background shows the paper. A page in the other scheme
//! keeps WebKit's canvas, as a browser shows it. No page's styles are
//! touched.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Bounds, Pixels, Point, Window};

use apex_core::FaceRef;
use apex_server::plane::{alias_loopback_url, host_file, mime_for, start_connect_proxy, unalias_url, IoPlane};
use apex_server::proto::file_url_path;
use apex_server::remote::Wake;

pub enum WebEvent {
    /// The page went to `url` (a link, a redirect, a form).
    Navigated(String),
    /// The CSS cursor under the pointer changed (`pointer` over a link,
    /// `text`, `default`...): the page's script says, since WebKit's own
    /// cursor never reaches the screen inside this window.
    Cursor(String),
    /// The document's title changed: told to the page's owner.
    Title(String),
    /// A host file the page uses changed: load it again.
    Reload,
    /// A link followed in a page rendered from a buffer: open it.
    Link(String),
    /// A link clicked in a page at an address that a tool owns
    /// (`NAV_SCRIPT`): where it goes is the owner's to say.
    Ask(String),
    /// The page's script said this to its owner (`apex.send`): JSON.
    Message(String),
    /// A page went for the host's loopback by its bare name, which the
    /// view would take for the client's: load it under the alias instead.
    Reroute(String),
    /// A `file://` link with a line (`?line=N`): the file in a text
    /// window, at that line.
    Open(String, Option<usize>),
    /// The page started (true) or finished loading.
    Loading(bool),
    /// The page asked for a window of its own on an address (a link
    /// with `target=_blank`, `window.open`), and whether a press in the
    /// page came just before: the app opens one beside (`asked`).
    Wants(String, bool),
    /// The page went for an address no view loads (`mailto:`, `tel:`,
    /// an app's own scheme), and whether a press came just before: the
    /// Mac's to open.
    Outside(String, bool),
    /// The page did not come: what was asked for, and why (`fail`).
    Failed(Failure),
    /// A button went down in the page (a click there, which gpui does not
    /// see: the toasts go, as for a click anywhere off them).
    Down,
    /// A code block's copy handle was clicked: its text, for the snarf
    /// buffer and the clipboard.
    Copy(String),
    /// A page from a buffer has mermaid blocks to draw and no mermaid:
    /// the client's copy is given to it.
    Mermaid,
    /// Where the page is scrolled, as the scrollbar beside it shows it:
    /// how far down (`top`), how long the page is, and how much shows,
    /// in CSS pixels.
    /// Where the page is scrolled, and the source line of the last
    /// `data-line` mark at or above its top, if it has marks.
    Scroll { top: f64, height: f64, view: f64, line: Option<u32> },
    /// The page's outline, as `TOC_SCRIPT` says it.
    Toc(String),
    /// Where the places its Look's word is are down the page, as
    /// `LOOK_SCRIPT` says them; empty when its marks are gone.
    Looks(String),
    /// One of the app's shortcuts typed while the page had the keyboard
    /// (`page_shortcut`): to be dispatched as if gpui had heard it.
    Key(gpui::Keystroke),
}

/// The theme, as a page rendered from a buffer sees it: the editor's
/// colours as CSS variables, and the copy handle on code blocks. The
/// variables are set on `:root:root`, which outweighs a page's own
/// `:root` wherever it is (`apex md`'s stylesheet keeps acme's colours
/// there, for the page shown elsewhere); the paper, `html`'s, is outweighed
/// by any rule of the page's for its own background (`dress`).
fn theme_css() -> String {
    theme_rules().replace(":root{", ":root:root{")
}

fn theme_rules() -> String {
    let t = crate::theme::theme();
    let hex = |c: u32| format!("#{c:06X}");
    let (code_bg, rule, dim) = if crate::theme::is_dark() { (0x2A2A2C, 0x3A3A3C, t.text_dim) } else { (0xF0F0EE, 0xDCDCD9, t.text_dim) };
    // links as B3's sweep is drawn: its pale wash, its ink, and the wash
    // a little stronger under the pointer
    let (link_bg, link) = t.sweep(false);
    let link_hover = crate::text_element::mix(t.body_bg, t.look_hl, if crate::theme::is_dark() { 0.48 } else { 0.2 });
    let links = format!(":root{{--apex-link-bg:{};--apex-link-hover:{}}}", hex(link_bg), hex(link_hover));
    // a diff's added and removed lines (apex diff): pale, one tint each.
    // Removed is orange rather than red, which stays apart from the green
    // for a reader with deuteranopia where red does not (under a
    // simulation, 14 apart in CIELAB on light and 16 on dark), and each
    // still clears the paper for that reader (8 and 12 on light, 11 and
    // 18 on dark)
    // on the modern-mac branch, GitHub Colorblind's diff lines: added in
    // its blue (its green scale is blue), removed in its orange
    let (add, del) = (t.diff_add, t.diff_del);
    let diff = format!(":root{{--apex-add:{};--apex-del:{}}}", hex(add), hex(del));
    // the font set's faces and families (View ▸ Font), for a page's
    // stylesheet to set itself in
    let accent = format!(":root{{--apex-accent:{}}}", hex(t.accent));
    diff + &accent + &links + &crate::fonts::page_css() + &format!(
        ":root{{--apex-bg:{};--apex-fg:{};--apex-code-bg:{};--apex-rule:{};--apex-border:{};--apex-link:{};--apex-sel:{};--apex-dim:{};--apex-tag-bg:{}}}\
         html{{background:{}}}\
         .apex-copy{{position:absolute;top:4px;right:4px;font:11px var(--apex-font);color:{};background:{};border:1px solid {};border-radius:4px;padding:1px 6px;cursor:pointer;opacity:0;transition:opacity .15s}}\
         pre:hover .apex-copy,.apex-copy:focus{{opacity:1}}",
        hex(t.body_bg), hex(t.text), hex(code_bg), hex(rule), hex(t.body_border), hex(link), hex(t.body_sel), hex(dim), hex(t.tag_bg),
        hex(t.body_bg), hex(dim), hex(t.body_bg), hex(rule)
    )
}

/// Look in a page (`Webs::find`): the next place, found as the browser
/// finds (whole words or not, any case), and every place the text is,
/// marked by CSS custom highlights -- which leave the page's own DOM
/// alone, so a preview's morph neither loses them nor trips on them. The
/// page's selection, which the found place is, goes clear while they are
/// up so that it does not paint over the mark; a click or a key takes
/// them down. And where the places are down the page is said (`look:`),
/// for the ticks in the scrollbar beside it (`Looks`): each as a share
/// of the page's length in 4096ths, as the scroll says its top, in
/// order and each once; first the one found. None are said when the
/// marks go.
const LOOK_SCRIPT: &str = r#"(function () {
  let t = __TEXT__;
  if (__TYPED__) {
    // a look as it is typed: from where the place found begins, so that a
    // letter more or less finds the same place while it still can;
    // nothing typed, nothing marked
    const s = window.getSelection();
    if (s.rangeCount) s.collapseToStart();
    if (!t) {
      if (window.CSS && CSS.highlights) { CSS.highlights.delete('apex-look'); CSS.highlights.delete('apex-look-here'); }
      try { window.ipc.postMessage('look:'); } catch (e) {}
      return;
    }
  }
  if (!t) t = String(window.getSelection());
  if (!t) return;
  window.find(t, false, __REVERSE__, true, false, true, false);
  if (!(window.CSS && CSS.highlights && window.Highlight)) return;
  if (!window.__apexLook) {
    window.__apexLook = { sheet: new CSSStyleSheet(), up: false };
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, window.__apexLook.sheet];
    const down = function () {
      CSS.highlights.delete('apex-look');
      CSS.highlights.delete('apex-look-here');
      window.__apexLook.sheet.replaceSync('');
      if (window.__apexLook.up) {
        window.__apexLook.up = false;
        try { window.ipc.postMessage('look:'); } catch (e) {}
      }
    };
    addEventListener('mousedown', down, true);
    addEventListener('keydown', down, true);
  }
  window.__apexLook.sheet.replaceSync(
    '::highlight(apex-look){background-color:__ELSE__}' +
    '::highlight(apex-look-here){background-color:__HERE__}' +
    '::selection{background-color:transparent}');
  const all = new Highlight(), here = new Highlight();
  here.priority = 1;
  const sel = window.getSelection();
  if (sel.rangeCount && !sel.isCollapsed) here.add(sel.getRangeAt(0).cloneRange());
  // where a range is down the page, in 4096ths of its length (-1 for
  // one that is not drawn)
  const page = document.scrollingElement || document.documentElement;
  const high = Math.max(1, page.scrollHeight), off = page.scrollTop;
  const share = function (r) {
    const b = r.getBoundingClientRect();
    if (!b.width && !b.height) return -1;
    return Math.round(Math.min(1, Math.max(0, (b.top + off) / high)) * 4096);
  };
  const places = [];
  // the page's text in order, each node where it starts in the whole, so
  // that a place split by markup (a bold half) is found as one; a block's
  // edge is a break, so that none runs on into the next
  const nodes = [], starts = [];
  let whole = '', block = null;
  const blockOf = function (e) {
    for (; e; e = e.parentElement) {
      const d = getComputedStyle(e).display;
      if (d !== 'inline' && d !== 'contents') return e;
    }
    return null;
  };
  const walk = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT, {
    acceptNode: function (x) {
      const p = x.parentElement;
      return p && p.closest('script,style,noscript,textarea,.apex-copy') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
    }
  });
  for (let x = walk.nextNode(); x; x = walk.nextNode()) {
    const b = blockOf(x.parentElement);
    if (b !== block) { whole += '\n'; block = b; }
    nodes.push(x); starts.push(whole.length);
    whole += x.data;
  }
  const at = function (i) {
    let lo = 0, hi = nodes.length - 1;
    while (lo < hi) { const m = (lo + hi + 1) >> 1; if (starts[m] <= i) lo = m; else hi = m - 1; }
    return lo;
  };
  const want = t.toLowerCase(), n = want.length, text = whole.toLowerCase();
  let count = 0;
  for (let i = text.indexOf(want); i >= 0 && count < 5000; i = text.indexOf(want, i + n)) {
    const a = at(i), b = at(i + n - 1);
    const r = document.createRange();
    r.setStart(nodes[a], i - starts[a]);
    r.setEnd(nodes[b], i + n - starts[b]);
    all.add(r);
    const p = share(r);
    if (p >= 0) places.push(p);
    count++;
  }
  CSS.highlights.set('apex-look', all);
  CSS.highlights.set('apex-look-here', here);
  places.sort(function (a, b) { return a - b; });
  const once = places.filter(function (p, i) { return !i || p !== places[i - 1]; });
  const found = here.size ? share(sel.getRangeAt(0)) : -1;
  window.__apexLook.up = true;
  try { window.ipc.postMessage('look:' + found + ';' + once.join(',')); } catch (e) {}
})();"#;

/// A link to a place in the page (`#binding-phase`, a footnote's `#1`):
/// the page scrolls there. The page's `<base>` is its file's directory,
/// against which `#x` alone is that directory's -- a navigation away,
/// which a page from a buffer opens as a window -- so the click is taken
/// here, before it goes anywhere: to the element of that id (or that
/// name). The page's address is left as it is: against the `<base>`, a
/// new one would be the directory's.
const ANCHOR_SCRIPT: &str = r#"(function () {
  document.addEventListener('click', function (e) {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = e.target && e.target.closest && e.target.closest("a[href^='#']");
    if (!a) return;
    e.preventDefault();
    let id = a.getAttribute('href').slice(1);
    try { id = decodeURIComponent(id); } catch (_) {}
    const el = id === '' ? document.body : (document.getElementById(id) || document.getElementsByName(id)[0]);
    if (!el) return;
    el.scrollIntoView({ block: 'start' });
  }, true);
})();"#;

/// The copy handle: every code block gets a button that sends the
/// block's text over (`copy:`), those made later too (a re-render).
const COPY_SCRIPT: &str = r#"(function () {
  function dress(pre) {
    if (pre.querySelector(':scope > .apex-copy')) return;
    const b = document.createElement('button');
    b.className = 'apex-copy'; b.type = 'button'; b.title = 'Copy to the snarf buffer'; b.textContent = 'copy';
    b.addEventListener('click', function (ev) {
      ev.preventDefault(); ev.stopPropagation();
      const code = pre.querySelector('code');
      const text = code ? code.textContent : Array.from(pre.childNodes).filter(n => n !== b).map(n => n.textContent).join('');
      try { window.ipc.postMessage('copy:' + text); } catch (e) {}
      b.textContent = 'copied'; setTimeout(function () { b.textContent = 'copy'; }, 1200);
    });
    pre.appendChild(b);
  }
  function all() { document.querySelectorAll('pre:not(.mermaid)').forEach(dress); }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', all); else all();
  new MutationObserver(all).observe(document.documentElement, { childList: true, subtree: true });
})();"#;

/// A page from a buffer's contents, as a scrubber down its left edge (its
/// scrollbar is at the right):
/// each heading (h1 to h4) a tick where it stands in the page, longer the
/// higher it is, the part of the page in view a faint band over them, and
/// the heading of the part being read -- the last one above a quarter of
/// the way down the view -- in the accent (a scrollspy). A press on the
/// rail goes to that place in the page, and a drag scrubs through it; the
/// pointer on it brings out the contents, the headings as a list beside
/// it, the one being read in the accent, and a click on one goes there.
/// At most half the view's height, in the middle of it; the list may take
/// all of it. Only with two headings or more, and room for it: the page moved over as
/// much as it lacks, or no rail on a view too narrow to spare it. The
/// pointer on the rail marks the nearest tick's heading in the list. It
/// hangs off the document's root, not
/// its body, so a preview's morph (which redoes the body) leaves it be,
/// and it is laid out again whenever the page changes (a morph, an image
/// or a diagram coming in, the view resized).
/// What a page's own scripts make (and what a link is when clicked): a
/// host file's `file://` URL as apex's scheme, as `file_to_apexfile`
/// does to the page as written.
const FILE_SCRIPT: &str = r#"(function () {
  var ATTRS = ['href', 'src', 'poster', 'action'];
  var HOST = /^file:\/\/(localhost)?\//i;
  function fix(el) {
    if (!el || el.nodeType !== 1) return;
    for (var i = 0; i < ATTRS.length; i++) {
      var v = el.getAttribute(ATTRS[i]);
      if (v && HOST.test(v)) el.setAttribute(ATTRS[i], v.replace(HOST, 'apexfile://localhost/'));
    }
  }
  function scan(root) {
    fix(root);
    if (root.querySelectorAll) root.querySelectorAll('[href^="file:" i],[src^="file:" i],[poster^="file:" i],[action^="file:" i]').forEach(fix);
  }
  new MutationObserver(function (ms) {
    ms.forEach(function (m) {
      if (m.type === 'attributes') fix(m.target);
      else m.addedNodes.forEach(scan);
    });
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ATTRS });
  document.addEventListener('DOMContentLoaded', function () { scan(document); });
  document.addEventListener('click', function (e) {
    var a = e.target && e.target.closest && e.target.closest('a[href]');
    if (a) fix(a);
  }, true);
})();"#;

/// A page's outline, as the page says it (`Toc`): its headings (h1 to
/// h4, a diff's files among them), each line `level TAB top TAB
/// crop TAB what-B2-sends TAB id TAB title` after a first line, `height
/// TAB wide TAB lead`, said to the client whenever it changes. How the
/// list is shown is the page's to say, as it is any provider's
/// (`apex_core::buffer::Show`, `Crop`): an entry's element says where
/// its title is cut when it is too long, `data-apex-crop="start"` (or
/// `middle`, `end`); the page's root element (or its body) what its
/// titles share that is listed once, `data-apex-outline-lead="src/"`,
/// and that the list is to be wide enough for them,
/// `data-apex-outline-wide`. And
/// `__apexTocGo(i)`, the page scrolled to heading `i`. The client
/// passes what is the outline's on to the session (`Toc::items`,
/// `Proposal::PageOutline`), where every reader of outlines finds it;
/// where each heading is down the page stays here, for the lane. A
/// heading's id is the element's own (`data-apex-id`, else `id`), for
/// its section's name (`%N:@id`). ⌘↑ ⌘↓ go from entry to entry, as in any window with an
/// outline (`Acme::outline_jump`): the one before or after where the
/// view is, past the first the top and past the last the end, kept
/// there as the page grows (an agent's conversation, answering); a page
/// with no entries keeps WebKit's top and bottom. Nothing of it is
/// drawn in the page.
const TOC_SCRIPT: &str = r#"(function () {
  if (window.__apexToc) return;
  window.__apexToc = true;
  function start() {
    const view = () => document.scrollingElement || document.documentElement;
    const at = (h) => h.getBoundingClientRect().top + view().scrollTop;
    let heads = [], last = '';
    function build() {
      // a page that says what its outline is -- its elements marked
      // data-apex-outline="LEVEL", titled by data-apex-title or their
      // text: an agent's conversation, a turn each -- has that alone;
      // any other, its headings
      const body = document.body;
      const marked = body ? Array.from(body.querySelectorAll('[data-apex-outline]')) : [];
      const title = (h) => (h.getAttribute('data-apex-title') || h.textContent).trim().replace(/\s+/g, ' ');
      heads = (marked.length ? marked : Array.from(body ? body.querySelectorAll('h1,h2,h3,h4') : [])).filter((h) => title(h));
      const said = (n) => { const r = document.documentElement.getAttribute(n); return r !== null ? r : (body ? body.getAttribute(n) : null); };
      const wide = said('data-apex-outline-wide') !== null ? '1' : '';
      const lines = [Math.round(view().scrollHeight) + '\t' + wide + '\t' + encodeURIComponent(said('data-apex-outline-lead') || '')];
      for (const h of heads) {
        // a diff's file: its name alone
        const name = h.querySelector('.name');
        const label = marked.length ? title(h) : (name || h).textContent.trim().replace(/\s+/g, ' ');
        const level = marked.length ? Math.min(4, Math.max(1, parseInt(h.getAttribute('data-apex-outline'), 10) || 1)) : h.tagName[1];
        // what B2 on it sends (an agent's turn: what was asked), encoded
        // so its tabs and newlines stay in its field
        const send = marked.length ? (h.getAttribute('data-apex-send') || '') : '';
        const id = h.getAttribute('data-apex-id') || h.id || '';
        lines.push(level + '\t' + Math.round(at(h)) + '\t' + (h.getAttribute('data-apex-crop') || '') + '\t' + encodeURIComponent(send) + '\t' + encodeURIComponent(id) + '\t' + label);
      }
      const now = lines.join('\n');
      if (now !== last) {
        last = now;
        try { window.ipc.postMessage('toc:' + now); } catch (e) {}
      }
    }
    window.__apexTocGo = function (i) {
      const h = heads[i];
      if (window.__apexNotEnd) __apexNotEnd();
      if (h) view().scrollTo({ top: Math.max(0, at(h) - 12), behavior: 'smooth' });
    };
    // ⌘↑ ⌘↓: from entry to entry. Where each is is where __apexTocGo
    // puts it; a jump still gliding counts as arrived, so a key held or
    // pressed again goes on to the next
    let aim = null, aimed = 0;
    addEventListener('keydown', function (e) {
      if (!e.metaKey || e.shiftKey || e.altKey || e.ctrlKey || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return;
      const t = e.target;
      if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
      if (!heads.length) return;
      e.preventDefault();
      e.stopPropagation();
      const v = view(), max = Math.max(0, v.scrollHeight - v.clientHeight);
      const y = aim !== null && Date.now() - aimed < 700 ? aim : v.scrollTop;
      const tops = heads.map(function (h) { return Math.min(max, Math.max(0, at(h) - 12)); });
      if (window.__apexUser) __apexUser();
      if (e.key === 'ArrowUp') {
        let to = 0;
        for (let i = tops.length - 1; i >= 0; i--) if (tops[i] < y - 2) { to = tops[i]; break; }
        if (window.__apexNotEnd) __apexNotEnd();
        aim = to; aimed = Date.now();
        v.scrollTo({ top: to, behavior: 'smooth' });
      } else {
        const to = tops.find(function (p) { return p > y + 2; });
        if (to === undefined || to >= max) {
          aim = max; aimed = Date.now();
          if (window.__apexToEnd) __apexToEnd(); else v.scrollTo({ top: max, behavior: 'smooth' });
        } else {
          if (window.__apexNotEnd) __apexNotEnd();
          aim = to; aimed = Date.now();
          v.scrollTo({ top: to, behavior: 'smooth' });
        }
      }
    }, true);
    // again when the page changes, once a frame at most
    let queued = false;
    function later() {
      if (queued) return;
      queued = true;
      requestAnimationFrame(function () { queued = false; build(); });
    }
    addEventListener('resize', later);
    addEventListener('load', later, true);
    new MutationObserver(later).observe(document.documentElement, { childList: true, subtree: true, characterData: true });
    build();
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start);
  else start();
})();"#;

/// Mermaid in a page from a buffer (WEB.md §3): each `pre.mermaid` block
/// (what `apex md` makes of a ```mermaid fence) drawn as its diagram, in
/// the page's theme. Mermaid itself is large and most pages have no
/// diagram, so a page asks for it (`mermaid:`) only when it has a block,
/// and the client gives it its copy. A block keeps the source it was drawn
/// from, so re-rendering the page leaves a diagram whose source did not
/// change alone (`morph_script`), and a drawing that finishes after its
/// source changed is dropped; a theme change draws them all again.
const MERMAID_SCRIPT: &str = r#"(function () {
  if (window.__apexMermaid) return;
  let asked = false, n = 0;
  function dark() {
    const v = getComputedStyle(document.documentElement).getPropertyValue('--apex-bg').trim();
    const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(v);
    if (!m) return false;
    const [r, g, b] = [m[1], m[2], m[3]].map(function (x) { return parseInt(x, 16) / 255; });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5;
  }
  window.__apexMermaid = function () {
    // a page with scripts of its own (its own diagram library, it may be)
    // draws its own: apex's would draw over them
    if (document.querySelector('script:not([data-apex])')) return;
    const blocks = Array.from(document.querySelectorAll('pre.mermaid'));
    if (!blocks.length) return;
    if (!window.mermaid) {
      if (!asked) { asked = true; try { window.ipc.postMessage('mermaid:'); } catch (e) {} }
      return;
    }
    const d = dark();
    if (window.__apexMermaidDark !== d) {
      window.mermaid.initialize({ startOnLoad: false, theme: d ? 'dark' : 'neutral', securityLevel: 'strict', suppressErrorRendering: true });
      window.__apexMermaidDark = d;
      blocks.forEach(function (b) { delete b.dataset.apexDrawn; });
    }
    blocks.forEach(function (b) {
      if (b.dataset.apexDrawn) return;
      if (b.dataset.apexSrc === undefined) b.dataset.apexSrc = b.textContent;
      const src = b.dataset.apexSrc;
      window.mermaid.render('apex-mermaid-' + (++n), src).then(function (r) {
        if (b.isConnected && b.dataset.apexSrc === src) { b.innerHTML = r.svg; b.dataset.apexDrawn = '1'; b.removeAttribute('title'); }
      }).catch(function (e) {
        if (b.isConnected && b.dataset.apexSrc === src) { b.textContent = src; b.dataset.apexDrawn = '1'; b.title = String((e && e.message) || e); }
      });
    });
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', function () { window.__apexMermaid(); });
  else window.__apexMermaid();
})();"#;

/// Mermaid, the browser build, vendored gzipped (`assets/`): unpacked the
/// first time a page asks for it.
fn mermaid_js() -> &'static str {
    static JS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    JS.get_or_init(|| {
        use std::io::Read;
        let gz: &[u8] = include_bytes!("../assets/mermaid.min.js.gz");
        let mut js = String::new();
        if flate2::read::GzDecoder::new(gz).read_to_string(&mut js).is_err() {
            js.clear();
        }
        js
    })
}

/// One window's view.
pub struct WebHost {
    view: wry::WebView,
    /// The URL we loaded or were told the page went to: when the window's
    /// name differs, the state moved the page and we load it.
    url: String,
    bounds: Option<Bounds<Pixels>>,
    shown: bool,
    /// The holes cut in the view (`set_holes`), in the view's own
    /// coordinates, as last applied.
    holes: Vec<(f64, f64, f64, f64)>,
    /// A page from a buffer: the buffer version shown, and the directory
    /// its relative links resolve in.
    html: Option<(u64, String)>,
    /// Where the page was last scrolled to, as the log said
    /// (`Window::scroll`).
    followed: Option<(apex_core::Scroll, u64)>,
    /// The window's reload count when the page was last loaded: a count
    /// that moves is a reload asked for (`Window::reload`).
    reloads: Option<u64>,
    /// Whether the page was told a tool owns it (`set_owned`).
    owned: Option<bool>,
    /// Loading since: the handle pulses. Set the moment a load is asked
    /// for (WebKit says "started" only once content arrives), cleared
    /// when the page finishes, or after a while when it never says so.
    loading: Option<std::time::Instant>,
    /// Watch streams on the host files this page fetched, by path.
    watches: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// Where the page last said it was scrolled: top, length, and how much
    /// shows, for the scrollbar beside it.
    scroll: Option<(f64, f64, f64)>,
    /// What the page calls itself, as it last said: said after its
    /// address in its header.
    title: Option<String>,
    /// A page loaded afresh (`scripted`): where it is being scrolled back
    /// to, and when -- the place a next load keeps while this one has not
    /// got there yet.
    restoring: Option<(f64, std::time::Instant)>,
    /// Its outline, as it last said (a page from a buffer's).
    toc: Option<Toc>,
    /// The places its Look's word is, as it last said, and their ticks.
    looks: Looks,
    look_ticks: crate::lane::Ticks,
    /// The veil laid over the page while a dialog has the window (`set_veils`):
    /// its colour, and the layer that draws it.
    veil: Option<(u32, VeilLayer)>,
    /// What the page last said of its canvas (`CANVAS_SCRIPT`): none
    /// until a page has, then the last page's until the next one says.
    says: Option<Says>,
    /// How big the page is drawn (`zoom`): 1 its own size.
    zoom: f64,
    /// When that was last changed by hand: said in the header for a
    /// moment (`Webs::zoom_said`).
    zoomed: Option<std::time::Instant>,
    /// The page did not come (`Failure`): the window says so in the
    /// view's place until it is asked for again, or goes elsewhere.
    failed: Option<Failure>,
}

/// What becomes of a page's asking for a window of its own (`asked`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A web window beside the page's, on this address (as the session
    /// names one).
    Window(String),
    /// Not a page's address: the Mac's to open, as a plumbed address of
    /// that scheme is.
    Mac(String),
    /// A window with nothing in it, for the page's script to fill: apex
    /// has no window a page can write into, and says so.
    Blank,
}

/// What a page's asking for a new window on `url` comes to. wry (0.56)
/// with no handler for it has WebKit open nothing at all, and with one
/// that allows it a bare native window of its own; apex's handler
/// refuses the window and opens one of the session's instead.
pub fn asked(url: &str) -> Asked {
    let u = url.trim();
    if u.is_empty() || u.starts_with("about:") || u.starts_with("javascript:") || u.starts_with("data:") || u.starts_with("blob:") {
        Asked::Blank
    } else if page_scheme(u) {
        Asked::Window(apex_url(u))
    } else {
        Asked::Mac(u.to_string())
    }
}

/// An address's scheme, when it has one: `mailto` of `mailto:me@x.org`.
fn scheme(url: &str) -> Option<&str> {
    let (s, _) = url.split_once(':')?;
    let mut cs = s.chars();
    (cs.next().is_some_and(|c| c.is_ascii_alphabetic()) && cs.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then_some(s)
}

/// Whether `url` is of a kind a view loads itself: the web's, a file's,
/// apex's own schemes, and WebKit's steps of its own (`about:`, `data:`,
/// `blob:`). Anything else with a scheme (`mailto:`, `tel:`, `zoommtg:`)
/// is another program's.
pub fn page_scheme(url: &str) -> bool {
    match scheme(url) {
        Some(s) => ["http", "https", "file", "apexfile", "apextool", "tool", "about", "data", "blob", "javascript"].iter().any(|k| s.eq_ignore_ascii_case(k)),
        None => true,
    }
}

/// How long after a press in a page what the page asks for is taken to
/// be what the press asked for. A page may open a window, or another
/// program, only on the user's say: a frame's advertisement that goes
/// for an app's scheme by itself opens nothing.
const PRESSED: Duration = Duration::from_secs(5);

/// A page that did not load: WebKit's word that a navigation failed
/// before any of it came (`fail`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The address that was asked for, as the session names one.
    pub url: String,
    /// What went wrong, in a line.
    pub why: String,
    /// The view still has the page it was on (a link from it failed):
    /// Back from the failure is that page.
    pub over: bool,
}

/// What went wrong with a load, in a line, from the error WebKit gives
/// (an `NSError`'s domain, code and the system's own description); none
/// for what is no failure of the page's -- a load given up for another
/// (cancelled), or one that became something else (a download, a file
/// opened in a window: "frame load interrupted"). The common ones are
/// said plainly; the rest as the system says them.
pub fn failure(domain: &str, code: i64, said: &str) -> Option<String> {
    let why = match (domain, code) {
        ("NSURLErrorDomain", -999) | ("WebKitErrorDomain", 102 | 204) => return None,
        ("NSURLErrorDomain", -1004) => "Cannot connect: nothing answers there.",
        ("NSURLErrorDomain", -1003 | -1006) => "No such host.",
        ("NSURLErrorDomain", -1001) => "Timed out waiting for an answer.",
        ("NSURLErrorDomain", -1005) => "The connection was lost.",
        ("NSURLErrorDomain", -1009) => "Not connected to a network.",
        ("NSURLErrorDomain", -1200) => "A secure connection could not be made.",
        ("NSURLErrorDomain", -1204..=-1201) => "The server's certificate is not trusted.",
        ("NSURLErrorDomain", -1206 | -1205) => "The server wants a certificate from this side.",
        ("NSURLErrorDomain", -1002) => "Not an address a page can be loaded from.",
        _ => {
            let said = said.trim();
            return Some(if said.is_empty() { format!("The page could not be loaded ({domain} {code}).") } else { said.to_string() });
        }
    };
    Some(why.to_string())
}

/// How long a page's header says its zoom after it has changed.
pub const ZOOM_SAID: Duration = Duration::from_millis(1500);

/// A CALayer over a page, retained while it is there.
pub struct VeilLayer(*mut objc::runtime::Object);

impl Drop for VeilLayer {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        // SAFETY: a layer we made and retained; removed from its parent
        // before the last reference goes.
        unsafe {
            use objc::{msg_send, sel, sel_impl};
            let _: () = msg_send![self.0, removeFromSuperlayer];
            let _: () = msg_send![self.0, release];
        }
    }
}

impl Drop for WebHost {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS;
            let wk = self.view.webview();
            fail::forget(&*wk as *const _ as *mut objc::runtime::Object);
        }
        // the watches end with the page
        for (_, stop) in self.watches.lock().unwrap().drain() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Run in every page: the CSS cursor of the element under the pointer,
/// reported when it changes. `auto` is read as WebKit would: a hand
/// within a link, a beam in a text field, the arrow elsewhere.
/// The thumb for a page scrolled `top` down a page `height` long with
/// `view` of it showing: the part of the bar, 0 to 1, the view covers.
/// All of the bar before the page has said, or when it all shows.
/// A page's outline: its headings, where they are, and how long the
/// page is, in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Toc {
    pub height: f64,
    pub heads: Vec<TocHead>,
    /// How its list is shown, as whoever said the outline would have
    /// it: a lead the titles share, whether it is wide.
    pub show: apex_core::buffer::Show,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TocHead {
    /// What more an item says, after its title (a command's run: "18m ago
    /// › took 2.4s"), and whether it went wrong (a command that failed).
    pub detail: Option<String>,
    pub failed: bool,
    /// 1 to 4: h1 to h4.
    pub level: u8,
    pub title: String,
    /// Where it is, from the page's top.
    pub top: f64,
    /// Where the title is cut when it does not fit its row, as its
    /// provider says (a diff's file, a path: its start, its end saying
    /// most).
    pub crop: apex_core::buffer::Crop,
    /// What B2 on it sends, when it is something to send again: an
    /// agent's turn's prompt (the page's `data-apex-send`).
    pub send: Option<String>,
    /// The name the page's element gives itself (its `id`), where it
    /// has one: what its section is called, if it can be (`Toc::items`).
    pub id: Option<String>,
}

/// `encodeURIComponent` undone: `%XX` bytes, UTF-8 whole again.
pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Toc {
    /// What is said once over the list and left off its titles: the
    /// lead its provider said they share (`Show::lead`), when any
    /// begins with it.
    pub fn lead(&self) -> Option<&str> {
        self.show.lead.as_deref().filter(|l| !l.is_empty() && self.heads.iter().any(|h| h.title.starts_with(l)))
    }

    /// Heading `h`'s title as a list has it: without the lead.
    pub fn listed<'a>(&self, h: &'a TocHead) -> &'a str {
        self.show.lead.as_deref().filter(|l| !l.is_empty()).and_then(|l| h.title.strip_prefix(l)).filter(|rest| !rest.is_empty()).unwrap_or(&h.title)
    }

    /// What `TOC_SCRIPT` says: the height, then a line a heading.
    pub fn parse(text: &str) -> Option<Toc> {
        let mut lines = text.lines();
        let mut first = lines.next()?.split('\t');
        let height = first.next()?.trim().parse().ok()?;
        let wide = first.next() == Some("1");
        let lead = first.next().map(percent_decode).filter(|s| !s.is_empty());
        let heads = lines
            .filter_map(|l| {
                let mut f = l.splitn(6, '\t');
                let level = f.next()?.parse().ok()?;
                let top = f.next()?.parse().ok()?;
                let crop = apex_core::buffer::Crop::named(f.next()?).unwrap_or_default();
                let send = Some(percent_decode(f.next()?)).filter(|s| !s.is_empty());
                let id = Some(percent_decode(f.next()?)).filter(|s| !s.is_empty());
                Some(TocHead { level, top, crop, title: f.next()?.to_string(), detail: None, failed: false, send, id })
            })
            .collect();
        Some(Toc { height, heads, show: apex_core::buffer::Show { lead, wide } })
    }

    /// What of this is the page's outline, as the session keeps one
    /// (`Proposal::PageOutline`): each heading's level and title, its
    /// place among them, and its id -- the element's own where that
    /// can be written after `@` (`names::is_section_id`), else its
    /// title's slug, a repeat numbered (`names::slugs`, as a document's
    /// headings are named). Nothing of where it is down the page, which
    /// changes as the page is laid out and is this client's to know.
    pub fn items(&self) -> Vec<apex_core::OutlineItem> {
        let own = |h: &TocHead| h.id.as_deref().filter(|id| apex_core::names::is_section_id(id)).map(str::to_string);
        let given: Vec<Option<String>> = self.heads.iter().map(own).collect();
        let ids = apex_core::names::slugs(self.heads.iter().zip(&given).map(|(h, id)| (id.as_deref(), h.title.as_str())));
        self.heads
            .iter()
            .zip(ids)
            .enumerate()
            .map(|(i, (h, id))| apex_core::OutlineItem { level: h.level.clamp(1, 4), title: h.title.clone(), at: i, id: Some(id).filter(|id| apex_core::names::is_section_id(id)), crop: h.crop, ..Default::default() })
            .collect()
    }

    /// Where heading `i` is down the page, 0 to 1, the page as long as the
    /// scroll says it is now (it may have grown since the outline was said).
    pub fn at(&self, i: usize, scroll: Option<(f64, f64, f64)>) -> f32 {
        let height = scroll.map_or(self.height, |s| s.1.max(self.height)).max(1.);
        (self.heads[i].top / height).clamp(0., 1.) as f32
    }

    /// The heading the view is in: the last above a quarter of the way
    /// down it; at the page's foot, the last of all.
    pub fn current(&self, scroll: Option<(f64, f64, f64)>) -> Option<usize> {
        let (top, height, view) = scroll?;
        if top + view >= height - 2. {
            return self.heads.len().checked_sub(1);
        }
        let line = top + view * 0.25;
        self.heads.iter().rposition(|h| h.top <= line)
    }
}

/// Where the places a page's Look's word is are down it, as the page
/// said them (`LOOK_SCRIPT`'s `look:`): each a share of its length, in
/// order, and the one found, if it said one. `said` counts the times it
/// has: what its ticks are kept by (`lane::TickKey`), a page having no
/// version.
#[derive(Default, Debug, PartialEq)]
pub struct Looks {
    pub at: Vec<f32>,
    pub here: Option<f32>,
    said: u64,
}

impl Looks {
    /// As many places as a lane could tick, and no more, whatever a page
    /// says.
    const MOST: usize = 4097;

    /// `found;place,place,…`, each in 4096ths, the found one -1 when
    /// there is none. Anything else is no places.
    fn parse(text: &str) -> (Vec<f32>, Option<f32>) {
        let share = |x: &str| x.trim().parse::<f32>().ok().filter(|v| (0. ..=4096.).contains(v)).map(|v| v / 4096.);
        let Some((found, places)) = text.split_once(';') else { return (Vec::new(), None) };
        let mut at: Vec<f32> = places.split(',').filter_map(share).take(Self::MOST).collect();
        at.sort_by(f32::total_cmp);
        (at, share(found))
    }
}

fn thumb_of(scroll: Option<(f64, f64, f64)>) -> (f32, f32) {
    match scroll {
        Some((top, height, view)) if height > view && height > 0. => {
            let t0 = (top / height).clamp(0., 1.) as f32;
            let t1 = ((top + view) / height).clamp(0., 1.) as f32;
            (t0, t1)
        }
        _ => (0., 1.),
    }
}

/// acme's scrollbar for a page (WEB.md §2.2): the page's own is hidden,
/// in a constructed stylesheet a page's morph cannot take out, and where
/// the page is scrolled is said whenever that or its length changes, once
/// a frame, for the scrollbar drawn beside the view.
/// A page at an address that a tool owns (`__apexOwned`, set by the
/// client): a link clicked in its main document is not followed, but
/// asked of the owner (`nav:`), who says where it goes. A click with a
/// modifier, to another frame or within the page is left alone; so is
/// every page no tool owns.
const NAV_SCRIPT: &str = r#"(function () {
  if (window.top !== window) return;
  document.addEventListener('click', function (e) {
    if (!window.__apexOwned || e.defaultPrevented || e.button !== 0) return;
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = e.target && e.target.closest && e.target.closest('a[href]');
    if (!a || (a.target && a.target !== '_self')) return;
    const raw = a.getAttribute('href') || '';
    if (raw.startsWith('#') || raw.startsWith('javascript:')) return;
    e.preventDefault();
    window.ipc.postMessage('nav:' + a.href);
  }, true);
})();"#;

/// The script bridge (ARCHITECTURE.md §5): `apex.send(msg)` says msg to
/// the page's owner, and `apex.onmessage` is handed what the owner posts.
/// Not in a page fetched from the web; and what such a page might say
/// anyway is dropped by the client, which knows what the window is.
const BRIDGE_SCRIPT: &str = r#"(function () {
  if (window.top !== window || location.protocol === 'http:' || location.protocol === 'https:') return;
  window.apex = {
    send: function (msg) { window.ipc.postMessage('msg:' + JSON.stringify(msg)); },
    onmessage: null,
  };
})();"#;

const SCROLL_SCRIPT: &str = r#"(function () {
  if (window.__apexScroll) return;
  window.__apexScroll = true;
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync('html, body { scrollbar-width: none !important; } ::-webkit-scrollbar { display: none !important; width: 0 !important; height: 0 !important; }');
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  } catch (e) {}
  let asked = false, last = '';
  function say() {
    asked = false;
    const e = document.scrollingElement || document.documentElement;
    // the last source line's mark (a converter's data-line) at or above
    // the top: where the page's owner would put its file to show the same
    let line = -1;
    const marks = document.querySelectorAll('[data-line]');
    for (let i = 0; i < marks.length; i++) {
      if (marks[i].getBoundingClientRect().top > 1) break;
      line = +marks[i].getAttribute('data-line');
    }
    if (line < 0 && marks.length) line = +marks[0].getAttribute('data-line');
    const now = Math.round(e.scrollTop) + ',' + Math.round(e.scrollHeight) + ',' + Math.round(e.clientHeight) + ',' + line;
    if (now !== last) { last = now; try { window.ipc.postMessage('scroll:' + now); } catch (x) {} }
  }
  function soon() { if (!asked) { asked = true; requestAnimationFrame(say); } }
  // a page scrolled to its end stays at its end as it grows, as a
  // terminal does (a conversation going on, a log): what comes is shown,
  // never left under the foot of the window
  // Whether it is at its end is the user's to change: a scroll they made
  // (the wheel, a key, a click, apex's scrollbar: `__apexUser`) says so;
  // one the page made itself -- WebKit keeping what was in view in place
  // as the page is written anew -- does not, else a conversation filling
  // in under the view would leave it at some old turn
  let atEnd = false, userAt = 0;
  function end() { const e = document.scrollingElement || document.documentElement; return e.scrollTop + e.clientHeight >= e.scrollHeight - 4; }
  const user = function () { userAt = Date.now(); };
  for (const t of ['wheel', 'keydown', 'mousedown', 'touchstart']) addEventListener(t, user, { passive: true, capture: true });
  window.__apexUser = user;
  // apex taking it somewhere else (a line, a fraction, an outline entry)
  window.__apexNotEnd = function () { atEnd = false; };
  // to its end, and kept there as it grows: what the log's scroll all
  // the way down means (`Scroll::Fraction(1.0)`), whether or not the
  // page is long enough yet to scroll at all
  window.__apexToEnd = function () {
    atEnd = true;
    const e = document.scrollingElement || document.documentElement;
    e.scrollTop = e.scrollHeight;
    soon();
  };
  addEventListener('scroll', function () { if (Date.now() - userAt < 1000) atEnd = end(); soon(); }, { passive: true, capture: true });
  function grew() {
    if (atEnd && !end()) { const e = document.scrollingElement || document.documentElement; e.scrollTop = e.scrollHeight; }
    soon();
  }
  addEventListener('resize', grew);
  addEventListener('load', soon);
  function watch() {
    try { new ResizeObserver(grew).observe(document.documentElement); } catch (x) {}
    try { new ResizeObserver(grew).observe(document.body); } catch (x) {}
    soon();
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', watch); else watch();
})();"#;

/// A page's selection kept while the page has not the keyboard. WebKit
/// clears a page's selection when its view stops being the window's
/// first responder, and in apex the keyboard follows the pointer, so
/// the pointer going off a page lost what was selected there. The last
/// selection the page had is kept (let go of only when a click or a key
/// in the page empties it), painted as the selection is while the page
/// is away (`__apexAway`), and put back when the keyboard comes back to
/// it (`__apexBack`): `Webs::focus_tick` says which.
const KEEP_SCRIPT: &str = r#"(function () {
  let kept = null, input = 0;
  const marks = function () { return window.CSS && CSS.highlights && window.Highlight; };
  const touched = function () { input = Date.now(); };
  addEventListener('mousedown', touched, true);
  addEventListener('keydown', touched, true);
  document.addEventListener('selectionchange', function () {
    const s = getSelection();
    if (s.rangeCount && !s.isCollapsed) kept = s.getRangeAt(0).cloneRange();
    else if (Date.now() - input < 1000) kept = null;
  });
  let sheet = null;
  window.__apexAway = function () {
    if (!kept || !marks()) return;
    if (!sheet) {
      sheet = new CSSStyleSheet();
      sheet.replaceSync('::highlight(apex-kept){background-color:var(--apex-sel, Highlight)}');
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    }
    CSS.highlights.set('apex-kept', new Highlight(kept));
  };
  window.__apexBack = function () {
    if (marks()) CSS.highlights.delete('apex-kept');
    const s = getSelection();
    if (kept && kept.startContainer.isConnected && (!s.rangeCount || s.isCollapsed)) {
      try { s.removeAllRanges(); s.addRange(kept); } catch (e) {}
    }
  };
})();"#;

const CURSOR_SCRIPT: &str = r#"(function () {
  let last = '';
  function say(c) { if (c !== last) { last = c; try { window.ipc.postMessage('cursor:' + c); } catch (e) {} } }
  function at(e) {
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el) { say('default'); return; }
    let c = getComputedStyle(el).cursor || 'auto';
    if (c === 'auto') {
      if (el.closest && el.closest('a[href], button, summary, [role=button], [role=link]')) c = 'pointer';
      else if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable) c = 'text';
      else c = 'default';
    }
    say(c);
  }
  document.addEventListener('mousemove', at, { capture: true, passive: true });
  document.addEventListener('mouseleave', function () { say('default'); }, { capture: true, passive: true });
  // a button down in the page, which the app does not hear otherwise
  document.addEventListener('mousedown', function () { try { window.ipc.postMessage('down:'); } catch (e) {} }, { capture: true, passive: true });
})();"#;

/// Run in every page: what the page says of its canvas, for `canvas` to
/// decide by -- whether its root or its body paints a background, the
/// root's `color-scheme`, and its `<meta name="color-scheme">` -- said
/// when it changes. Nothing is said while a stylesheet is still coming
/// (WebKit paints nothing of the page until they are in, and a page
/// asked before its sheet has come says nothing of a scheme the sheet
/// declares: the canvas would go white and back); once the page has
/// loaded it is said whatever is still out. A page that changes its
/// scheme under a class or an attribute of its root or body (a site's
/// own light and dark switch) says so again, as does one come back from
/// the history whole. Nothing of the page is changed.
const CANVAS_SCRIPT: &str = r#"(function () {
  if (window.top !== window || window.__apexCanvas) return;
  window.__apexCanvas = true;
  let last = null, body = null;
  function paints(e) {
    if (!e) return false;
    const s = getComputedStyle(e);
    if (s.backgroundImage && s.backgroundImage !== 'none') return true;
    const c = s.backgroundColor;
    return !!c && c !== 'transparent' && !/[,\/]\s*0\)$/.test(c);
  }
  function coming() {
    const links = document.querySelectorAll('link[rel~="stylesheet" i]');
    for (let i = 0; i < links.length; i++) if (!links[i].sheet && !links[i].disabled && !links[i].__apexDone) return true;
    return false;
  }
  function say(anyway) {
    const root = document.documentElement;
    if (!root || (anyway !== true && document.readyState !== 'complete' && coming())) return;
    const meta = document.querySelector('meta[name="color-scheme" i]');
    const now = (paints(root) || paints(document.body) ? '1' : '0') + '|' + (getComputedStyle(root).colorScheme || '') + '|' + (meta ? meta.content : '');
    if (now !== last) { last = now; try { window.ipc.postMessage('canvas:' + now); } catch (x) {} }
  }
  const seen = new MutationObserver(function () {
    // the body, when it comes: its attributes watched as the root's are
    if (document.body && document.body !== body) { body = document.body; seen.observe(body, { attributes: true }); }
    say();
  });
  function watch() {
    const root = document.documentElement;
    if (!root) return false;
    seen.observe(root, { attributes: true, childList: true });
    return true;
  }
  if (!watch()) {
    const first = new MutationObserver(function () { if (watch()) first.disconnect(); });
    first.observe(document, { childList: true });
  }
  // a stylesheet come, or failed: loads do not bubble, but are heard on
  // their way down
  function sheet(e) { const t = e.target; if (t && t.tagName === 'LINK') { t.__apexDone = true; say(); } }
  document.addEventListener('load', sheet, true);
  document.addEventListener('error', sheet, true);
  document.addEventListener('DOMContentLoaded', function () { say(); });
  addEventListener('load', function () { say(true); });
  addEventListener('pageshow', function (e) { if (e.persisted) { last = null; say(true); } });
  try { matchMedia('(prefers-color-scheme: dark)').addEventListener('change', function () { say(); }); } catch (x) {}
})();"#;

/// What a page says of its canvas (`CANVAS_SCRIPT`).
#[derive(Clone, Debug, Default, PartialEq)]
struct Says {
    /// Its root or its body paints a background of its own.
    paints: bool,
    /// Its root's computed `color-scheme`: `normal` when it sets none.
    root: String,
    /// Its `<meta name="color-scheme">`, empty when it has none.
    meta: String,
}

impl Says {
    /// As the script says it: `1|light dark|dark`.
    fn parse(text: &str) -> Option<Says> {
        let mut parts = text.splitn(3, '|');
        let paints = match parts.next()? {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        Some(Says { paints, root: parts.next()?.trim().to_string(), meta: parts.next()?.trim().to_string() })
    }

    /// Whether the page is drawn in its dark scheme where dark is
    /// `preferred`: the scheme CSS calls used, which its default canvas
    /// and default text follow. The root's `color-scheme` says, else the
    /// meta tag; a page that names both light and dark takes the one
    /// preferred, one that names one has that one whatever is preferred,
    /// and one that names neither is light, as every page was before
    /// there was a choice.
    fn dark(&self, preferred: bool) -> bool {
        let named = |list: &str| {
            let has = |name: &str| list.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case(name));
            Some((has("light"), has("dark"))).filter(|(light, dark)| *light || *dark)
        };
        let (light, dark) = named(&self.root).or_else(|| named(&self.meta)).unwrap_or((true, false));
        dark && (preferred || !light)
    }
}

/// How a view is set for its page.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Canvas {
    /// The appearance the view is given, dark or light: what the page's
    /// `prefers-color-scheme` answers from.
    dark: bool,
    /// No canvas of WebKit's under the page: what the editor paints
    /// behind the view shows wherever the page paints nothing.
    clear: bool,
    /// The colour past the page's ends when it is pulled beyond them;
    /// `None` is WebKit's own choice, made from the page's background.
    under: Option<u32>,
}

/// WebKit's own canvas under a light page and under a dark one (what
/// CSS's `Canvas` reads as in each scheme).
const WEBKIT_CANVAS: (u32, u32) = (0xFFFFFF, 0x1E1E1E);

/// Whether a paper is a dark one: by how light it is, not by the
/// appearance chosen, since Acme's paper is the same pale yellow in
/// either.
fn dark_paper(paper: u32) -> bool {
    let (r, g, b) = ((paper >> 16) & 0xFF, (paper >> 8) & 0xFF, paper & 0xFF);
    299 * r + 587 * g + 114 * b < 128_000
}

/// How the view over `paper` (what the editor paints behind it) is set
/// for a page that has said `says` of itself, or nothing yet.
///
/// The view's appearance is always the paper's, so a page with a light
/// and a dark takes the one the editor is in, whatever the system's is.
/// The canvas is clear exactly when the page is drawn in the scheme the
/// paper is: its default text is then ink that reads on the paper (dark
/// on light, light on dark), and a page that paints no background of its
/// own stands on the paper. A page in the other scheme keeps WebKit's
/// canvas, as a browser shows it: a plain page that declares nothing is
/// light, its text the default black, and on dark paper it stays black
/// on white rather than black on dark; a page that is dark only stays
/// light on dark over light paper. A page that paints its own background
/// covers the canvas either way.
///
/// Before a page has said anything the canvas is clear, so a view just
/// made shows paper and not a white slab; a page gone to from another
/// keeps what the other had until it says, pages of one site being
/// mostly alike.
fn canvas(paper: u32, says: Option<&Says>) -> Canvas {
    let dark = dark_paper(paper);
    match says {
        None => Canvas { dark, clear: true, under: Some(paper) },
        Some(s) => {
            let page_dark = s.dark(dark);
            let clear = page_dark == dark;
            // past the ends of a page, more of what it stands on: the
            // paper, or WebKit's canvas; a page with a background of its
            // own has what WebKit makes of that
            let ground = if clear {
                paper
            } else if page_dark {
                WEBKIT_CANVAS.1
            } else {
                WEBKIT_CANVAS.0
            };
            Canvas { dark, clear, under: Some(ground).filter(|_| !s.paints) }
        }
    }
}

/// What the editor paints behind a page's view (`main.rs`, the paper
/// under the view): the body's paper for a page from a buffer, the
/// column's ground for one from the web.
fn paper_behind(from_buffer: bool) -> u32 {
    let t = crate::theme::theme();
    if from_buffer { t.body_bg } else { t.column }
}

/// Set a view as `canvas` says. The appearance is AppKit's own property
/// of a view; the colour past the page's ends is WebKit's
/// `underPageBackgroundColor` (macOS 12); whether the view draws a
/// canvas is `_drawsBackground`, which is not in WebKit's headers -- it
/// is what `wry`'s transparent option sets by its key, and is asked for
/// before it is used.
#[cfg(target_os = "macos")]
fn wear(view: &wry::WebView, c: Canvas) {
    use objc::runtime::{Object, BOOL, NO, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use wry::WebViewExtMacOS;
    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        static NSAppearanceNameAqua: *mut Object;
        static NSAppearanceNameDarkAqua: *mut Object;
    }
    let nil: *mut Object = std::ptr::null_mut();
    let wk = view.webview();
    let v = &*wk as *const _ as *mut Object;
    // SAFETY: the WKWebView is alive while its host is; AppKit on the
    // main thread, each selector WebKit's own asked for before it is sent.
    unsafe {
        let name = if c.dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua };
        let look: *mut Object = msg_send![class!(NSAppearance), appearanceNamed: name];
        if !look.is_null() {
            let _: () = msg_send![v, setAppearance: look];
        }
        let can: bool = msg_send![v, respondsToSelector: sel!(_setDrawsBackground:)];
        if can {
            let draws: BOOL = if c.clear { NO } else { YES };
            let _: () = msg_send![v, _setDrawsBackground: draws];
        }
        let can: bool = msg_send![v, respondsToSelector: sel!(setUnderPageBackgroundColor:)];
        if can {
            let color: *mut Object = match c.under {
                Some(rgb) => {
                    let part = |shift: u32| ((rgb >> shift) & 0xFF) as f64 / 255.;
                    msg_send![class!(NSColor), colorWithSRGBRed: part(16) green: part(8) blue: part(0) alpha: 1.0_f64]
                }
                // nil gives the choice back to WebKit
                None => nil,
            };
            let _: () = msg_send![v, setUnderPageBackgroundColor: color];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn wear(_view: &wry::WebView, c: Canvas) {
    let Canvas { dark: _, clear: _, under: _ } = c;
}

pub struct Webs {
    hosts: HashMap<FaceRef, WebHost>,
    tx: Sender<(FaceRef, WebEvent)>,
    rx: Receiver<(FaceRef, WebEvent)>,
    /// The session's I/O plane, and the proxy's port on it.
    plane: Option<IoPlane>,
    proxy: Option<u16>,
    /// Wakes the UI when a page reports something.
    wake: Option<Wake>,
    /// What pages have said of their canvases (`CANVAS_SCRIPT`) since
    /// the last `drain`, which sets their views by it.
    said: Arc<Mutex<Vec<(FaceRef, String)>>>,
    /// The page the keyboard was given to, the pointer being over it.
    focused: Option<FaceRef>,
    /// The cursor each page last asked for.
    cursors: HashMap<FaceRef, gpui::CursorStyle>,
    /// The overlays over the pages this frame (the window's coordinates):
    /// the pointer there is not on a page.
    cut: Vec<Bounds<Pixels>>,
}

/// A page that has the keyboard when its view goes hands it back first.
/// AppKit leaves the window itself as the first responder when a view
/// that is one is taken out of it, and a window responder answers no
/// key: every keystroke beeps then, and the keys that still arrive come
/// the roundabout way, twice. The views go together when a session is
/// parked or adopted (`Webs` replaced whole), where nothing else is
/// watching, so the handing back belongs here.
impl Drop for Webs {
    fn drop(&mut self) {
        for h in self.hosts.values() {
            let _ = h.view.focus_parent();
        }
    }
}

/// What Back, Fwd and Get do in a web window's tag.
#[derive(Clone, Copy)]
pub enum Nav {
    Back,
    Fwd,
    Reload,
}

impl Webs {
    /// Views over `plane` (the host's network and files) when there is
    /// one; on their own otherwise.
    pub fn new(plane: Option<IoPlane>, wake: Option<Wake>) -> Webs {
        let (tx, rx) = channel();
        let proxy = plane.as_ref().and_then(|p| match start_connect_proxy(p.clone()) {
            Ok(port) => Some(port),
            Err(e) => {
                eprintln!("web: no proxy: {e}");
                None
            }
        });
        if std::env::var_os("APEX_WEB_DEBUG").is_some() {
            eprintln!("web: views over a plane: {}, proxy port {proxy:?}", plane.is_some());
        }
        Webs { hosts: HashMap::new(), tx, rx, plane, proxy, wake, said: Arc::new(Mutex::new(Vec::new())), focused: None, cursors: HashMap::new(), cut: Vec::new() }
    }

    /// The shown page under `pos`, if any.
    pub fn window_at(&self, pos: Point<Pixels>) -> Option<FaceRef> {
        // an overlay over a page (a toast, a menu) is not the page
        if self.cut.iter().any(|b| b.contains(&pos)) {
            return None;
        }
        self.hosts.iter().find(|(_, h)| h.shown && h.bounds.is_some_and(|b| b.contains(&pos))).map(|(w, _)| *w)
    }

    /// An Edit menu command (`copy`, `cut`, `paste`, `select-all`) for
    /// the page in window `w`: WebKit does it on the page's selection,
    /// as the menu would were it its own. False when the page cannot.
    #[cfg(target_os = "macos")]
    pub fn edit(&self, w: FaceRef, what: &str) -> bool {
        use objc::runtime::{Object, Sel};
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        let Some(h) = self.hosts.get(&w) else { return false };
        let sel: Sel = match what {
            "copy" => sel!(copy:),
            "cut" => sel!(cut:),
            "paste" => sel!(paste:),
            "select-all" => sel!(selectAll:),
            _ => return false,
        };
        let wk = h.view.webview();
        let view = &*wk as *const _ as *mut Object;
        // SAFETY: the WKWebView is alive while its host is; the editing
        // selectors are WebKit's own on the main thread.
        unsafe {
            let can: bool = msg_send![view, respondsToSelector: sel];
            if !can {
                return false;
            }
            let nil: *mut Object = std::ptr::null_mut();
            let _: () = msg_send![view, performSelector: sel withObject: nil];
        }
        true
    }

    #[cfg(not(target_os = "macos"))]
    pub fn edit(&self, _w: FaceRef, _what: &str) -> bool {
        false
    }

    /// Holes cut in the views where the overlays are: a mask on each
    /// view's layer, the view's rectangle less the overlays' (even-odd),
    /// so gpui's overlay shows through and the page stays live around
    /// it. No overlay over a view, no mask.
    #[cfg(target_os = "macos")]
    pub fn set_holes(&mut self, holes: &[(Bounds<Pixels>, Pixels)]) {
        use objc::runtime::Object;
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        self.cut = holes.iter().map(|&(o, _)| o).collect();
        // the panels' shadows reach past their bounds, each its own way
        for h in self.hosts.values_mut() {
            let Some(vb) = h.bounds else { continue };
            if !h.shown {
                continue;
            }
            // what of the overlays lies over this page, their bounds alone:
            // the clicks there are theirs, not the page's (`hit_test`)
            {
                let wk = h.view.webview();
                let view = &*wk as *const _ as *mut Object;
                let hits: Vec<[f64; 4]> = holes
                    .iter()
                    .filter_map(|&(o, _)| {
                        let x0 = o.origin.x.max(vb.origin.x);
                        let y0 = o.origin.y.max(vb.origin.y);
                        let x1 = (o.origin.x + o.size.width).min(vb.origin.x + vb.size.width);
                        let y1 = (o.origin.y + o.size.height).min(vb.origin.y + vb.size.height);
                        (x1 > x0 && y1 > y0).then(|| [f64::from(f32::from(x0 - vb.origin.x)), f64::from(f32::from(y0 - vb.origin.y)), f64::from(f32::from(x1 - x0)), f64::from(f32::from(y1 - y0))])
                    })
                    .collect();
                hit::set(view, hits);
            }
            let local: Vec<(f64, f64, f64, f64)> = holes
                .iter()
                .filter_map(|&(o, margin)| {
                    let x0 = (o.origin.x - margin).max(vb.origin.x);
                    let y0 = (o.origin.y - margin).max(vb.origin.y);
                    let x1 = (o.origin.x + o.size.width + margin).min(vb.origin.x + vb.size.width);
                    let y1 = (o.origin.y + o.size.height + margin).min(vb.origin.y + vb.size.height);
                    (x1 > x0 && y1 > y0).then(|| (f64::from(f32::from(x0 - vb.origin.x)), f64::from(f32::from(y0 - vb.origin.y)), f64::from(f32::from(x1 - x0)), f64::from(f32::from(y1 - y0))))
                })
                .collect();
            let wk = h.view.webview();
            let view = &*wk as *const _ as *mut Object;
            // SAFETY: the WKWebView is alive while its host is; CoreAnimation
            // calls on the main thread.
            unsafe {
                // the holes as they were, and the mask still on the layer:
                // nothing to do. A layer not there yet (a page just made)
                // has none: they are cut once it is, not taken as cut
                let layer: *mut Object = msg_send![view, layer];
                if layer.is_null() {
                    continue;
                }
                let mask: *mut Object = msg_send![layer, mask];
                if local == h.holes && (local.is_empty() || !mask.is_null()) {
                    continue;
                }
            }
            h.holes = local.clone();
            mask(view, &local);
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn set_holes(&mut self, holes: &[(Bounds<Pixels>, Pixels)]) {
        self.cut = holes.iter().map(|&(o, _)| o).collect();
    }

    /// A dialog has the window, and the window goes quiet behind it: gpui
    /// paints its veil over everything it draws, but a page is a native
    /// view above all of that, so each page gets the veil too -- a layer of
    /// the same colour over it (RGBA), inside the page's own layer and so
    /// cut by the same holes the dialog cuts. A layer takes no events: the
    /// page answers the pointer as it did. Each page's is as `want` says,
    /// by its window (a window held while a drop goes to the host has its
    /// own); `None` takes it away.
    #[cfg(target_os = "macos")]
    pub fn set_veils(&mut self, want: impl Fn(FaceRef) -> Option<u32>) {
        use objc::runtime::Object;
        use objc::{class, msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGColorCreateSRGB(r: f64, g: f64, b: f64, a: f64) -> *mut std::ffi::c_void;
            fn CGColorRelease(c: *mut std::ffi::c_void);
        }
        /// kCALayerWidthSizable | kCALayerHeightSizable: the veil follows
        /// the page as it is laid out again
        const SIZABLE: u32 = 2 | 16;
        for (w, h) in self.hosts.iter_mut() {
            let want = want(*w).filter(|_| h.shown);
            if h.veil.as_ref().map(|(c, _)| *c) == want {
                continue;
            }
            h.veil = None; // the old one, if any, comes off
            let Some(c) = want else { continue };
            let wk = h.view.webview();
            let view = &*wk as *const _ as *mut Object;
            // SAFETY: the WKWebView is alive while its host is; CoreAnimation
            // and CoreGraphics calls on the main thread; the layer is
            // retained by `VeilLayer` and released when it is dropped.
            unsafe {
                let host: *mut Object = msg_send![view, layer];
                if host.is_null() {
                    continue;
                }
                // a CGRect, as CoreAnimation passes it
                #[repr(C)]
                #[derive(Clone, Copy)]
                struct Rect {
                    x: f64,
                    y: f64,
                    w: f64,
                    h: f64,
                }
                let bounds: Rect = msg_send![host, bounds];
                let veil: *mut Object = msg_send![class!(CALayer), layer];
                let veil: *mut Object = msg_send![veil, retain];
                let _: () = msg_send![veil, setFrame: bounds];
                let _: () = msg_send![veil, setAutoresizingMask: SIZABLE];
                // over whatever the page's own layers are doing
                let _: () = msg_send![veil, setZPosition: 1.0e6_f64];
                let comp = |shift: u32| f64::from((c >> shift) & 0xff) / 255.;
                let color = CGColorCreateSRGB(comp(24), comp(16), comp(8), comp(0));
                let _: () = msg_send![veil, setBackgroundColor: color];
                CGColorRelease(color);
                let _: () = msg_send![host, addSublayer: veil];
                h.veil = Some((c, VeilLayer(veil)));
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn set_veils(&mut self, _want: impl Fn(FaceRef) -> Option<u32>) {}

    /// Where window `w`'s page is shown (the window's coordinates).
    pub fn bounds(&self, w: FaceRef) -> Option<Bounds<Pixels>> {
        self.hosts.get(&w).filter(|h| h.shown).and_then(|h| h.bounds)
    }

    /// The theme changed: every page from a buffer takes the new colours
    /// in place (its `#apex-theme` style rewritten; nothing reloads), and
    /// every view the new paper's appearance and canvas (`canvas`).
    pub fn restyle(&self) {
        let css = js_string(&theme_css());
        for h in self.hosts.values() {
            wear(&h.view, canvas(paper_behind(h.html.is_some()), h.says.as_ref()));
            if h.html.is_some() {
                let _ = h.view.evaluate_script(&format!("(function(){{var s=document.getElementById('apex-theme');if(s){{s.textContent={css};}}window.__apexMermaid&&window.__apexMermaid();}})();"));
            }
        }
    }

    /// The page's history and reload: Back, Fwd, Get in its tag.
    pub fn go(&mut self, w: FaceRef, nav: Nav) {
        let Some(h) = self.hosts.get_mut(&w) else { return };
        // from a page that did not come: Back is the page its link was
        // on, still in the view; Get asks for it again (the view has
        // nothing of it to reload)
        match (h.failed.take(), nav) {
            (Some(f), Nav::Back) if f.over => return,
            (Some(f), Nav::Reload) => {
                h.loading = Some(std::time::Instant::now());
                let _ = h.view.load_url(&webkit_url(&f.url));
                return;
            }
            _ => {}
        }
        h.loading = Some(std::time::Instant::now());
        let _ = match nav {
            Nav::Back => h.view.go_back(),
            Nav::Fwd => h.view.go_forward(),
            Nav::Reload => h.view.reload(),
        };
    }

    /// Keys go where the pointer is, as everywhere in acme: over a page
    /// the page has the keyboard (the window's first responder), over
    /// anything else gpui's view does. Called on a timer while pages
    /// exist, since a native view keeps the pointer's moves to itself.
    pub fn focus_tick(&mut self, window: &Window) {
        let Some(pos) = native_mouse(window) else { return };
        let over = self.window_at(pos);
        if over != self.focused {
            // the page left keeps its selection painted; the one come to
            // has it back (`KEEP_SCRIPT`)
            if let Some(h) = self.focused.and_then(|w| self.hosts.get(&w)) {
                let _ = h.view.evaluate_script("window.__apexAway&&__apexAway()");
            }
        }
        match over {
            Some(w) if over != self.focused => {
                if let Some(h) = self.hosts.get(&w) {
                    let _ = h.view.focus();
                    let _ = h.view.evaluate_script("window.__apexBack&&__apexBack()");
                }
            }
            Some(_) => {}
            // every tick, not only when the pointer leaves a page: the
            // keyboard can go from gpui's view behind our back (a page
            // taking it, a view of AppKit's), and what `focused` says was
            // asked for is then not what the window has. `focus_ui` looks
            // before it acts, so a tick that finds it right costs nothing.
            None => {
                focus_ui(window);
            }
        }
        self.focused = over;
    }

    /// The keyboard back to gpui's view, whatever page the pointer is on:
    /// while an overlay is up (a walk ⌘ or control holds open ends when
    /// that key comes up, and a page with the keys would hear it instead).
    pub fn unfocus(&mut self, window: &Window) {
        focus_ui(window);
        if let Some(h) = self.focused.and_then(|w| self.hosts.get(&w)) {
            let _ = h.view.evaluate_script("window.__apexAway&&__apexAway()");
        }
        self.focused = None;
    }

    fn rect(bounds: Bounds<Pixels>) -> wry::Rect {
        wry::Rect {
            position: wry::dpi::LogicalPosition::new(f32::from(bounds.origin.x), f32::from(bounds.origin.y)).into(),
            size: wry::dpi::LogicalSize::new(f32::from(bounds.size.width), f32::from(bounds.size.height)).into(),
        }
    }

    /// Put window `w`'s view at `bounds`, building it on `url` the first
    /// time; shown or not.
    pub fn place(&mut self, w: FaceRef, url: &str, client: bool, bounds: Bounds<Pixels>, window: &Window, visible: bool) {
        if !self.hosts.contains_key(&w) {
            self.build(w, Page::Url { url, client }, bounds, window, visible);
            return;
        }
        let rect = Self::rect(bounds);
        let h = self.hosts.get_mut(&w).unwrap();
        if h.url != url {
            // the state moved the page (a Goto, another client): follow
            h.failed = None;
            h.url = url.to_string();
            h.loading = Some(std::time::Instant::now());
            let _ = h.view.load_url(&webkit_url(url));
        }
        h.settle_view(rect, bounds, visible);
    }

    /// Show a buffer's HTML (`version`) as window `w`'s page, relative
    /// links resolving in `dir` on the host: the page is patched in place
    /// when the version moves, so scroll and state in it survive.
    pub fn place_html(&mut self, w: FaceRef, html: &str, version: u64, dir: &str, client: bool, bounds: Bounds<Pixels>, window: &Window, visible: bool) {
        if !self.hosts.contains_key(&w) {
            self.build(w, Page::Html { html, version, dir, client }, bounds, window, visible);
            return;
        }
        let rect = Self::rect(bounds);
        let h = self.hosts.get_mut(&w).unwrap();
        if h.html.as_ref().is_some_and(|(v, _)| *v != version) {
            h.html = Some((version, dir.to_string()));
            if scripted(html) {
                // a page with scripts of its own (a library drawing its
                // diagrams): they run only in a document loaded as one, so
                // it is loaded afresh, and scrolled back to where it was
                let top = match h.restoring {
                    Some((top, at)) if at.elapsed() < Duration::from_millis(1500) => top,
                    _ => h.scroll.map_or(0., |s| s.0),
                };
                h.restoring = Some((top, std::time::Instant::now()));
                let _ = h.view.load_html(&scrolled_to(&dress(html, dir), top));
            } else {
                // patched in place: its scroll and state kept
                let _ = h.view.evaluate_script(&morph_script(&dress(html, dir)));
            }
        }
        h.settle_view(rect, bounds, visible);
    }

    fn build(&mut self, w: FaceRef, page: Page, bounds: Bounds<Pixels>, window: &Window, visible: bool) {
        let rect = Self::rect(bounds);
        // the pointer's moves looked at from the first page on: its
        // coming onto one and leaving it are told as they happen
        #[cfg(target_os = "macos")]
        hit::watch();
        let watches: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>> = Arc::new(Mutex::new(HashMap::new()));
        let (tx1, tx2, tx3, tx4) = (self.tx.clone(), self.tx.clone(), self.tx.clone(), self.tx.clone());
        let (wake1, wake2, wake3, wake4) = (self.wake.clone(), self.wake.clone(), self.wake.clone(), self.wake.clone());
        let said = self.said.clone();
        // when a button last went down in the page (`PRESSED`)
        let pressed: Arc<Mutex<Option<std::time::Instant>>> = Arc::new(Mutex::new(None));
        let (pressed1, pressed2, pressed3) = (pressed.clone(), pressed.clone(), pressed);
        let asked_for = move |p: &Arc<Mutex<Option<std::time::Instant>>>| p.lock().unwrap().is_some_and(|t| t.elapsed() < PRESSED);
        let (tx5, wake5) = (self.tx.clone(), self.wake.clone());
        let from_buffer = matches!(page, Page::Html { .. });
        // fetched by this machine: not through the host's proxy (a page
        // from a buffer still has the host's files by apexfile://)
        let own_network = matches!(page, Page::Url { client: true, .. } | Page::Html { client: true, .. });
        let mut b = wry::WebViewBuilder::new()
            .with_bounds(rect)
            // no canvas of WebKit's to begin with: paper until the page
            // says what it is (`canvas`)
            .with_transparent(true)
            .with_on_page_load_handler(move |ev, url| {
                let _ = tx3.send((w, WebEvent::Loading(matches!(ev, wry::PageLoadEvent::Started))));
                // where the page is: the view's own URL, the main frame's
                // (the navigation handler sees every frame's, an iframe's
                // ad or captcha included, and cannot tell them apart)
                if !from_buffer && !url.is_empty() && !url.starts_with("about:") {
                    let _ = tx3.send((w, WebEvent::Navigated(apex_url(&url))));
                }
                if let Some(k) = &wake3 {
                    k();
                }
            })
            // the cursor the page wants under the pointer, as it changes
            .with_initialization_script(CURSOR_SCRIPT)
            .with_initialization_script(KEEP_SCRIPT)
            .with_initialization_script(SCROLL_SCRIPT)
            .with_initialization_script(NAV_SCRIPT)
            .with_initialization_script(BRIDGE_SCRIPT)
            .with_initialization_script(CANVAS_SCRIPT)
            .with_ipc_handler(move |req| {
                if let Some(text) = req.body().strip_prefix("canvas:") {
                    said.lock().unwrap().push((w, text.to_string()));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if req.body() == "down:" {
                    *pressed1.lock().unwrap() = Some(std::time::Instant::now());
                    let _ = tx4.send((w, WebEvent::Down));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if req.body() == "mermaid:" {
                    let _ = tx4.send((w, WebEvent::Mermaid));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(rest) = req.body().strip_prefix("scroll:") {
                    let n: Vec<f64> = rest.split(',').filter_map(|x| x.parse().ok()).collect();
                    if let [top, height, view, ref rest @ ..] = n[..] {
                        let line = rest.first().filter(|l| **l >= 0.0).map(|l| *l as u32);
                        let _ = tx4.send((w, WebEvent::Scroll { top, height, view, line }));
                        if let Some(k) = &wake4 {
                            k();
                        }
                    }
                } else if let Some(t) = req.body().strip_prefix("look:") {
                    let _ = tx4.send((w, WebEvent::Looks(t.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(t) = req.body().strip_prefix("toc:") {
                    let _ = tx4.send((w, WebEvent::Toc(t.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(c) = req.body().strip_prefix("cursor:") {
                    let _ = tx4.send((w, WebEvent::Cursor(c.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(text) = req.body().strip_prefix("copy:") {
                    let _ = tx4.send((w, WebEvent::Copy(text.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(json) = req.body().strip_prefix("msg:") {
                    let _ = tx4.send((w, WebEvent::Message(json.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                } else if let Some(url) = req.body().strip_prefix("nav:") {
                    let _ = tx4.send((w, WebEvent::Ask(url.to_string())));
                    if let Some(k) = &wake4 {
                        k();
                    }
                }
            });
        b = match page {
            Page::Url { url, .. } => {
                if std::env::var_os("APEX_WEB_DEBUG").is_some() {
                    eprintln!("web: {w} loads {}", webkit_url(url));
                }
                b.with_url(&webkit_url(url))
            }
            Page::Html { html, dir, .. } => b.with_initialization_script(FILE_SCRIPT).with_initialization_script(ANCHOR_SCRIPT).with_initialization_script(COPY_SCRIPT).with_initialization_script(MERMAID_SCRIPT).with_initialization_script(TOC_SCRIPT).with_html(dress(html, dir)),
        };
        b = b
            .with_navigation_handler(move |u| {
                // a page from a buffer (a preview) linking to a host file:
                // where it goes is its owner's to say (another preview,
                // the file plumbed), else as below (`Acme::follow_link`)
                if from_buffer && host_file(&u).is_some() {
                    let _ = tx1.send((w, WebEvent::Link(apex_url(&u))));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                // a file link with a line, or to a file a view does not
                // show (source, text): the file in a text window, there
                if let Some((path, line)) = host_file(&u).filter(|(p, line)| line.is_some() || !shown_as_page(p)) {
                    let _ = tx1.send((w, WebEvent::Open(path, line)));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                if from_buffer {
                    // our page does not go anywhere: a link is a window
                    if u == "about:blank" || u.is_empty() {
                        return true;
                    }
                    let _ = tx1.send((w, WebEvent::Link(apex_url(&u))));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                // about:blank and its kin are WebKit's own steps (a popup's
                // first page, a redirect's hop), no place of the page's:
                // let them pass without renaming the window after them
                if u.starts_with("about:") || u.is_empty() {
                    return true;
                }
                if let Some(rest) = u.strip_prefix("file://") {
                    // a file link: the host's file, through apexfile://
                    let path = rest.strip_prefix("localhost").unwrap_or(rest);
                    let _ = tx1.send((w, WebEvent::Reroute(format!("apexfile://{path}"))));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                // an address no view loads (mailto:, an app's scheme):
                // the Mac's -- WebKit itself would do nothing with it,
                // and say nothing
                if !page_scheme(&u) {
                    let _ = tx1.send((w, WebEvent::Outside(u, asked_for(&pressed2))));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                if alias_loopback_url(&u) != u {
                    // a bare loopback link: the host's, through the proxy
                    let _ = tx1.send((w, WebEvent::Reroute(u)));
                    if let Some(k) = &wake1 {
                        k();
                    }
                    return false;
                }
                // any other navigation, the page's or a frame's, goes ahead;
                // the window's name follows the page from the load handler
                true
            })
            // a link that wants a window of its own (target=_blank,
            // window.open): never a native one, and never nothing --
            // refused here, and the app opens a web window beside
            .with_new_window_req_handler(move |u, _| {
                let _ = tx5.send((w, WebEvent::Wants(u, asked_for(&pressed3))));
                if let Some(k) = &wake5 {
                    k();
                }
                wry::NewWindowResponse::Deny
            })
            .with_document_title_changed_handler(move |t| {
                let _ = tx2.send((w, WebEvent::Title(t)));
                if let Some(k) = &wake2 {
                    k();
                }
            });
        if let Some(port) = self.proxy.filter(|_| !own_network) {
            if std::env::var_os("APEX_WEB_DEBUG").is_some() {
                eprintln!("web: {w} through the proxy on {port}");
            }
            b = b.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint { host: "127.0.0.1".into(), port: port.to_string() }));
        }
        let fetcher = Fetcher { plane: self.plane.clone(), watches: watches.clone(), events: self.tx.clone(), wake: self.wake.clone(), window: w };
        let tools = fetcher.clone();
        b = b.with_asynchronous_custom_protocol("apexfile".into(), move |_, request, responder| {
            let f = fetcher.clone();
            std::thread::spawn(move || f.serve(request, responder));
        });
        // what a tool serves (a page via it, and what it loads): asked of
        // the tool on the plane, `tool://NAME/...`
        b = b.with_asynchronous_custom_protocol("apextool".into(), move |_, request, responder| {
            let f = tools.clone();
            std::thread::spawn(move || f.serve_tool(request, responder));
        });
        let (url, html) = match page {
            Page::Url { url, .. } => (url.to_string(), None),
            Page::Html { version, dir, .. } => (String::new(), Some((version, dir.to_string()))),
        };
        match b.build_as_child(window) {
            Ok(view) => {
                let _ = view.set_visible(visible);
                round_foot(&view);
                wear(&view, canvas(paper_behind(from_buffer), None));
                #[cfg(target_os = "macos")]
                if !from_buffer {
                    use wry::WebViewExtMacOS;
                    let wk = view.webview();
                    fail::hear(&*wk as *const _ as *mut objc::runtime::Object, w, self.tx.clone(), self.wake.clone());
                }
                let loading = if from_buffer { None } else { Some(std::time::Instant::now()) };
                // a page of a site that was zoomed: as it was left
                let zoom = crate::zoom::site(&url).map_or(1.0, |s| crate::zoom::kept(&s));
                if zoom != 1.0 {
                    let _ = view.zoom(zoom);
                }
                self.hosts.insert(w, WebHost { failed: None, zoom, zoomed: None, view, url, bounds: Some(bounds), shown: visible, holes: Vec::new(), html, followed: None, reloads: None, owned: None, loading, watches, scroll: None, title: None, restoring: None, toc: None, looks: Looks::default(), look_ticks: Default::default(), veil: None, says: None });
            }
            Err(e) => eprintln!("web: {w}: {e}"),
        }
    }

    /// Hide every view not in `shown` (windows the layout does not draw:
    /// obscured by a full-column window, no body room), and drop the
    /// views of windows that are gone. A view that had the keyboard
    /// hands it back to the window's own view first: keys must not be
    /// left with a hidden or vanished responder.
    pub fn settle(&mut self, shown: &HashSet<FaceRef>, alive: impl Fn(FaceRef) -> bool) {
        for (w, h) in self.hosts.iter() {
            if !alive(*w) {
                let _ = h.view.focus_parent();
                #[cfg(target_os = "macos")]
                {
                    use wry::WebViewExtMacOS;
                    let wk = h.view.webview();
                    hit::forget(&*wk as *const _ as *mut objc::runtime::Object);
                }
            }
        }
        self.hosts.retain(|w, _| alive(*w));
        for (w, h) in self.hosts.iter_mut() {
            if !shown.contains(w) && h.shown {
                let _ = h.view.focus_parent();
                let _ = h.view.set_visible(false);
                h.shown = false;
            }
        }
        // the page the keyboard was given to is hidden or gone: the tick
        // must not read `focused` as though it still had it
        if self.focused.is_some_and(|w| !self.hosts.get(&w).is_some_and(|h| h.shown)) {
            self.focused = None;
        }
    }

    /// What window `w`'s page calls itself, if it has said.
    pub fn title(&self, w: FaceRef) -> Option<&str> {
        self.hosts.get(&w).and_then(|h| h.title.as_deref()).filter(|t| !t.trim().is_empty())
    }

    pub fn set_title(&mut self, w: FaceRef, title: &str) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.title = Some(title.to_string());
        }
    }

    /// Where window `w`'s page has been, and could go on to, as its view
    /// keeps it: the latest first -- what is ahead of it (the furthest
    /// first), the page it shows (`rel` 0), then what is behind it. Each
    /// with what it called itself and its address. The view's own: gone
    /// with the view.
    #[cfg(target_os = "macos")]
    pub fn history(&self, w: FaceRef) -> Vec<Past> {
        use objc::runtime::Object;
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        let Some(h) = self.hosts.get(&w) else { return Vec::new() };
        let wk = h.view.webview();
        let view = &*wk as *const _ as *mut Object;
        /// An NSString's text; nothing for nil.
        unsafe fn text(s: *mut Object) -> String {
            if s.is_null() {
                return String::new();
            }
            let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
        let mut out = Vec::new();
        // SAFETY: WebKit's own list of the view's pages, read on the main
        // thread; every object is checked for nil before it is asked
        unsafe {
            let list: *mut Object = msg_send![view, backForwardList];
            if list.is_null() {
                return out;
            }
            let back: *mut Object = msg_send![list, backList];
            let ahead: *mut Object = msg_send![list, forwardList];
            let behind: usize = if back.is_null() { 0 } else { msg_send![back, count] };
            let before: usize = if ahead.is_null() { 0 } else { msg_send![ahead, count] };
            // (no more than a list is good for)
            let (behind, before) = (behind.min(50) as isize, before.min(50) as isize);
            for rel in (-behind..=before).rev() {
                let item: *mut Object = msg_send![list, itemAtIndex: rel];
                if item.is_null() {
                    continue;
                }
                let url: *mut Object = msg_send![item, URL];
                let addr: *mut Object = if url.is_null() { url } else { msg_send![url, absoluteString] };
                let title: *mut Object = msg_send![item, title];
                out.push(Past { title: text(title), url: apex_url(&text(addr)), rel: rel as i64 });
            }
        }
        out
    }

    #[cfg(not(target_os = "macos"))]
    pub fn history(&self, _w: FaceRef) -> Vec<Past> {
        Vec::new()
    }

    /// Window `w`'s page gone to the one `rel` steps on in its history
    /// (back, when negative), as its Back and Forward go one.
    #[cfg(target_os = "macos")]
    pub fn go_rel(&self, w: FaceRef, rel: i64) {
        use objc::runtime::Object;
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        let Some(h) = self.hosts.get(&w) else { return };
        if rel == 0 {
            return;
        }
        let wk = h.view.webview();
        let view = &*wk as *const _ as *mut Object;
        // SAFETY: as `history`
        unsafe {
            let list: *mut Object = msg_send![view, backForwardList];
            if list.is_null() {
                return;
            }
            let item: *mut Object = msg_send![list, itemAtIndex: rel as isize];
            if !item.is_null() {
                let _: *mut Object = msg_send![view, goToBackForwardListItem: item];
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn go_rel(&self, _w: FaceRef, _rel: i64) {}

    /// Whether window `w`'s page has one to go back to, and one ahead.
    #[cfg(target_os = "macos")]
    pub fn can_go(&self, w: FaceRef) -> (bool, bool) {
        use objc::runtime::Object;
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        let Some(h) = self.hosts.get(&w) else { return (false, false) };
        let wk = h.view.webview();
        let view = &*wk as *const _ as *mut Object;
        // SAFETY: two questions of the view, on the main thread
        unsafe {
            let back: bool = msg_send![view, canGoBack];
            let fwd: bool = msg_send![view, canGoForward];
            // (back from a link that failed is the page it was on)
            (back || h.failed.as_ref().is_some_and(|f| f.over), fwd)
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn can_go(&self, _w: FaceRef) -> (bool, bool) {
        (false, false)
    }

    /// WebKit's Web Inspector on window `w`'s page, in a window of its
    /// own. Nothing of it is on until it is asked for: the page's view is
    /// made as any app's is, and Inspect turns WebKit's developer extras
    /// on for that view (the page's menu has Inspect Element from then
    /// on, and Safari's Develop menu can see it) and shows the
    /// inspector. Both are WebKit's own but not in its headers
    /// (`_setDeveloperExtrasEnabled:` on the preferences, the view's
    /// `_inspector`) -- what `wry`'s `devtools` feature does for every
    /// view from the start -- so each is asked for before it is used, and
    /// a WebKit without them says so. Detached: docked, the inspector
    /// would take its room out of the view where apex has put it.
    #[cfg(target_os = "macos")]
    pub fn inspect(&self, w: FaceRef) -> Result<(), String> {
        use objc::runtime::{Object, YES};
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;
        const NONE: &str = "this WebKit has no inspector to open";
        let h = self.hosts.get(&w).ok_or("no page here to inspect")?;
        let wk = h.view.webview();
        let view = &*wk as *const _ as *mut Object;
        // SAFETY: the WKWebView is alive while its host is; WebKit's own
        // objects on the main thread, each nil-checked and each selector
        // that is not in the headers asked for before it is sent.
        unsafe {
            let config: *mut Object = msg_send![view, configuration];
            let prefs: *mut Object = if config.is_null() { config } else { msg_send![config, preferences] };
            if prefs.is_null() {
                return Err(NONE.into());
            }
            let can: bool = msg_send![prefs, respondsToSelector: sel!(_setDeveloperExtrasEnabled:)];
            if !can {
                return Err(NONE.into());
            }
            let _: () = msg_send![prefs, _setDeveloperExtrasEnabled: YES];
            // (macOS 13.3: Safari's Develop menu may attach too)
            let can: bool = msg_send![view, respondsToSelector: sel!(setInspectable:)];
            if can {
                let _: () = msg_send![view, setInspectable: YES];
            }
            let can: bool = msg_send![view, respondsToSelector: sel!(_inspector)];
            if !can {
                return Err(NONE.into());
            }
            let inspector: *mut Object = msg_send![view, _inspector];
            if inspector.is_null() {
                return Err(NONE.into());
            }
            let can: bool = msg_send![inspector, respondsToSelector: sel!(show)];
            if !can {
                return Err(NONE.into());
            }
            let _: () = msg_send![inspector, show];
            let can: bool = msg_send![inspector, respondsToSelector: sel!(detach)];
            if can {
                let _: () = msg_send![inspector, detach];
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn inspect(&self, _w: FaceRef) -> Result<(), String> {
        Err("no inspector here".into())
    }

    /// Why window `w`'s page did not come, while that is what it shows.
    pub fn failure(&self, w: FaceRef) -> Option<&Failure> {
        self.hosts.get(&w).and_then(|h| h.failed.as_ref())
    }

    /// How many pages show that they did not come.
    pub fn failures(&self) -> usize {
        self.hosts.values().filter(|h| h.failed.is_some()).count()
    }

    /// Window `w`'s page did not come: no longer loading, and the window
    /// says why where the page would be.
    pub fn set_failed(&mut self, w: FaceRef, f: Failure) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.loading = None;
            h.failed = Some(f);
        }
    }

    /// Is window `w`'s page loading? Not after half a minute without a
    /// word from WebKit: a load that fails says so (`fail`), but one may
    /// hang with nothing said either way.
    pub fn loading(&self, w: FaceRef) -> bool {
        self.hosts.get(&w).is_some_and(|h| h.loading.is_some_and(|t| t.elapsed() < Duration::from_secs(30)))
    }

    pub fn any_loading(&self) -> bool {
        self.hosts.keys().any(|w| self.loading(*w))
    }

    /// WebKit's word: content started arriving (already pulsing, mostly),
    /// or the page is done.
    /// A page said what cursor it wants: the system one for the CSS name.
    pub fn set_cursor(&mut self, w: FaceRef, css: &str) {
        use gpui::CursorStyle::*;
        let style = match css {
            "pointer" => PointingHand,
            "text" | "vertical-text" => IBeam,
            "grab" => OpenHand,
            "grabbing" => ClosedHand,
            "crosshair" => Crosshair,
            "col-resize" | "ew-resize" | "e-resize" | "w-resize" => ResizeLeftRight,
            "row-resize" | "ns-resize" | "n-resize" | "s-resize" => ResizeUpDown,
            "not-allowed" | "no-drop" => OperationNotAllowed,
            _ => Arrow,
        };
        self.cursors.insert(w, style);
    }

    /// The cursor a page last asked for (the arrow until it says).
    pub fn cursor(&self, w: FaceRef) -> gpui::CursorStyle {
        self.cursors.get(&w).copied().unwrap_or(gpui::CursorStyle::Arrow)
    }

    /// Look in a page: the next place `text` is in it, after the page's
    /// selection (backwards when `reverse`), wrapping, selected and scrolled
    /// to; with no text, the page's own selection looked for again.
    ///
    /// What was found is marked in a deeper shade of the selection's
    /// colour, and every other place the text is in the page in the
    /// selection's colour, until a click or a key in the page.
    /// A word the page says it answers (`page_verbs`), run in the page:
    /// its `apexVerb`.
    pub fn verb(&self, w: FaceRef, word: &str) {
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("window.apexVerb && window.apexVerb({})", js_string(word)));
        }
    }

    pub fn find(&self, w: FaceRef, text: &str, reverse: bool) {
        self.find_as(w, text, reverse, false);
    }

    /// `find` for a look being typed (`Look/…` in the tag, ⌘F): from
    /// where the place last found begins, and an empty text no find.
    pub fn find_typed(&self, w: FaceRef, text: &str) {
        self.find_as(w, text, false, true);
    }

    fn find_as(&self, w: FaceRef, text: &str, reverse: bool, typed: bool) {
        if let Some(h) = self.hosts.get(&w) {
            // the other places the selection's tint, the place found that
            // tint deepened a quarter of the way to the ink: told apart by
            // how dark, not by hue
            let t = crate::theme::theme();
            let hex = |c: u32| format!("#{c:06X}");
            let deeper = crate::text_element::mix(t.body_sel, t.text, 0.25);
            // the text last, so that nothing in it is taken for a slot
            let js = LOOK_SCRIPT
                .replace("__REVERSE__", if reverse { "true" } else { "false" })
                .replace("__TYPED__", if typed { "true" } else { "false" })
                .replace("__HERE__", &hex(deeper))
                .replace("__ELSE__", &hex(t.body_sel))
                .replace("__TEXT__", &js_string(text));
            let _ = h.view.evaluate_script(&js);
        }
    }

    /// A page asked for mermaid: given, and its diagrams drawn.
    pub fn give_mermaid(&self, w: FaceRef) {
        let js = mermaid_js();
        if js.is_empty() {
            return;
        }
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("{js}\n;window.__apexMermaid && window.__apexMermaid();"));
        }
    }

    /// The page said where it is scrolled.
    pub fn set_scroll(&mut self, w: FaceRef, top: f64, height: f64, view: f64) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.scroll = Some((top, height, view));
        }
    }

    /// Where the page is scrolled, as it last said: top, length, view.
    pub fn page_scroll(&self, w: FaceRef) -> Option<(f64, f64, f64)> {
        self.hosts.get(&w).and_then(|h| h.scroll)
    }

    /// Page `w` loaded anew, its document new: the scroll the log has
    /// for it is to be said again (one said before the document was there
    /// went nowhere).
    pub fn loaded(&mut self, w: FaceRef) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.followed = None;
        }
    }

    /// The page's outline, as it said it (`TOC_SCRIPT`): kept, and
    /// returned as the session is to have it (`Toc::items`; none for a
    /// page with no headings). None for a page not shown here.
    pub fn set_toc(&mut self, w: FaceRef, text: &str) -> Option<(Option<Vec<apex_core::OutlineItem>>, apex_core::buffer::Show)> {
        let h = self.hosts.get_mut(&w)?;
        h.toc = Toc::parse(text);
        let items = h.toc.as_ref().map(Toc::items).filter(|items| !items.is_empty());
        Some((items, h.toc.as_ref().map(|t| t.show.clone()).unwrap_or_default()))
    }

    /// Where the page's Look's word is, as it said (`Looks`).
    pub fn set_looks(&mut self, w: FaceRef, text: &str) {
        if let Some(h) = self.hosts.get_mut(&w) {
            let (at, here) = Looks::parse(text);
            h.looks = Looks { at, here, said: h.looks.said + 1 };
        }
    }

    /// Those places as ticks down its scrollbar's lane, `height` high,
    /// and where the one found is: made when the page says them anew,
    /// kept between.
    pub fn look_ticks(&mut self, w: FaceRef, height: f32, scale: f32) -> (std::rc::Rc<Vec<(f32, f32)>>, Option<f32>) {
        let Some(h) = self.hosts.get_mut(&w) else { return Default::default() };
        let key = crate::lane::TickKey::new("", h.looks.said, height, scale);
        let at = &h.looks.at;
        (h.look_ticks.of(key, || crate::lane::ticks(at.iter().copied(), height, scale)), h.looks.here)
    }

    /// What the page last said of its headings (`TOC_SCRIPT`): where
    /// each is down it, and what the session's outline of it does not
    /// carry (what B2 on one sends, that it is a path). What its
    /// outline *is* is the session's to say (`Node::outline`), this
    /// client having passed it on.
    pub fn said(&self, w: FaceRef) -> Option<&Toc> {
        self.hosts.get(&w)?.toc.as_ref()
    }

    /// The page scrolled to its heading `i`.
    pub fn toc_go(&self, w: FaceRef, i: usize) {
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("window.__apexTocGo && window.__apexTocGo({i});"));
        }
    }

    /// Where the page is scrolled, as a thumb: the part of the scrollbar
    /// (0 to 1, top and bottom) the view covers. All of it before the
    /// page has said, or when it is no longer than the view.
    pub fn thumb(&self, w: FaceRef) -> (f32, f32) {
        thumb_of(self.hosts.get(&w).and_then(|h| h.scroll))
    }

    /// The page scrolled by `dy` CSS pixels (down when positive).
    pub fn scroll_by(&self, w: FaceRef, dy: f64) {
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("window.__apexUser && __apexUser(); (document.scrollingElement || document.documentElement).scrollBy(0, {dy});"));
        }
    }

    /// The page scrolled so that `frac` (0 to 1) of the way down it is at
    /// the top: acme's B2 in a scrollbar.
    pub fn scroll_to_fraction(&self, w: FaceRef, frac: f64) {
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("(function(){{if(window.__apexUser){{__apexUser();}}const e = document.scrollingElement || document.documentElement; e.scrollTo(0, {frac} * e.scrollHeight);}})();"));
        }
    }

    pub fn set_loading(&mut self, w: FaceRef, on: bool) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.loading = if on { h.loading.or_else(|| Some(std::time::Instant::now())) } else { None };
            // something of a page has come: whatever failed before is past
            if on {
                h.failed = None;
            }
        }
    }

    /// The page of `w` went to `url`, by its own doing: remember, so the
    /// name following it is not taken for a move to load. (Whether it is
    /// loading is not said here: where a page is is told when its load
    /// starts and again when it ends, after the word that it has ended,
    /// and a page taken for loading on that second telling pulsed on for
    /// half a minute after it had come.)
    pub fn navigated(&mut self, w: FaceRef, url: &str) {
        if let Some(h) = self.hosts.get_mut(&w) {
            // gone to another site: at the size that site was left at. A
            // view keeps its zoom from page to page, so it is set either
            // way, back to the page's own size too
            let (was, now) = (crate::zoom::site(&h.url), crate::zoom::site(url));
            if h.html.is_none() && was != now {
                let zoom = now.map_or(1.0, |s| crate::zoom::kept(&s));
                if zoom != h.zoom {
                    h.zoom = zoom;
                    let _ = h.view.zoom(zoom);
                }
            }
            h.url = url.to_string();
            // a new document: whether a tool owns it is to be said again
            h.owned = None;
        }
    }

    /// ⌘+ ⌘− ⌘0 over window `w`'s page: a step bigger (`by` over
    /// nothing) or smaller, or its own size again -- and every other page
    /// of its site here with it, the site kept at that (`zoom`). The size
    /// it is at now; none for a page from a buffer, which is set in the
    /// editor's own faces and follows the text's size.
    pub fn zoom(&mut self, w: FaceRef, by: i8) -> Option<f64> {
        let h = self.hosts.get_mut(&w).filter(|h| h.html.is_none())?;
        let zoom = crate::zoom::step(h.zoom, by);
        h.zoomed = Some(std::time::Instant::now());
        let site = crate::zoom::site(&h.url);
        if let Some(site) = &site {
            crate::zoom::keep(site, zoom);
        }
        for (other, h) in self.hosts.iter_mut() {
            let same = *other == w || (site.is_some() && h.html.is_none() && crate::zoom::site(&h.url) == site);
            if same && h.zoom != zoom {
                h.zoom = zoom;
                let _ = h.view.zoom(zoom);
            }
        }
        Some(zoom)
    }

    /// Window `w`'s page's zoom as a percentage, for the moment after it
    /// was changed (`ZOOM_SAID`): what its header says then.
    pub fn zoom_said(&self, w: FaceRef) -> Option<u32> {
        let h = self.hosts.get(&w)?;
        h.zoomed.filter(|at| at.elapsed() < ZOOM_SAID).map(|_| crate::zoom::percent(h.zoom))
    }

    /// A message from the page's owner, handed to its script's
    /// `apex.onmessage` (when it has one).
    pub fn post(&self, w: FaceRef, json: &str) {
        if let Some(h) = self.hosts.get(&w) {
            let _ = h.view.evaluate_script(&format!("(function(){{var a=window.apex;if(a&&typeof a.onmessage==='function'){{a.onmessage({json});}}}})();"));
        }
    }

    /// Whether a tool owns window `w`'s page, said to the page (its links
    /// are asked of the owner, `NAV_SCRIPT`): when it changes, and again
    /// for each new document.
    pub fn set_owned(&mut self, w: FaceRef, owned: bool) {
        let Some(h) = self.hosts.get_mut(&w) else { return };
        if h.owned != Some(owned) {
            h.owned = Some(owned);
            let _ = h.view.evaluate_script(&format!("window.__apexOwned = {owned};"));
        }
    }

    /// Load `url` in window `w`'s page (a loopback link, under the alias).
    pub fn load(&mut self, w: FaceRef, url: &str) {
        if let Some(h) = self.hosts.get_mut(&w) {
            h.failed = None;
            h.url = url.to_string();
            h.loading = Some(std::time::Instant::now());
            let _ = h.view.load_url(&webkit_url(url));
        }
    }

    /// Scroll window `w`'s page to the block whose marker (`data-line`,
    /// as `apex md` writes them) is the last at or before `line`: the
    /// preview follows dot in its source (WEB.md §3.3). Nothing happens
    /// when the page carries no markers.
    fn follow_line(h: &WebHost, line: u32) {
        let js = format!(
            r#"(function(){{
if (window.__apexNotEnd) __apexNotEnd();
const want = {line};
let best = null, bestLine = -1;
for (const el of document.querySelectorAll('[data-line]')) {{
  const n = parseInt(el.getAttribute('data-line'), 10);
  if (!isNaN(n) && n <= want && n > bestLine) {{ best = el; bestLine = n; }}
}}
if (best) {{
  const y = best.getBoundingClientRect().top + window.scrollY - Math.floor(window.innerHeight / 4);
  window.scrollTo({{ top: Math.max(0, y), behavior: 'auto' }});
}}
}})();"#
        );
        let _ = h.view.evaluate_script(&js);
    }

    /// Window `w`'s page scrolled as the log says (`Window::scroll`): to
    /// a source line's marker, a fraction of the way down, an outline's
    /// entry; once each time it says somewhere new, or is scrolled again
    /// (`count`, `Window::scrolls`).
    pub fn follow(&mut self, w: FaceRef, scroll: apex_core::Scroll, count: u64) {
        let Some(h) = self.hosts.get_mut(&w) else { return };
        if h.followed == Some((scroll, count)) {
            return;
        }
        h.followed = Some((scroll, count));
        match scroll {
            apex_core::Scroll::Line(line) => Self::follow_line(h, line),
            // all the way down: to its end, and kept there as it grows
            apex_core::Scroll::Fraction(f) if f >= 0.999 => {
                let _ = h.view.evaluate_script("(function(){if(window.__apexToEnd){__apexToEnd();}else{const e = document.scrollingElement || document.documentElement; e.scrollTo(0, e.scrollHeight);}})();");
            }
            apex_core::Scroll::Fraction(f) => {
                let _ = h.view.evaluate_script(&format!("(function(){{if(window.__apexNotEnd){{__apexNotEnd();}}const e = document.scrollingElement || document.documentElement; e.scrollTo(0, {f} * e.scrollHeight);}})();"));
            }
            apex_core::Scroll::Outline(i) => {
                let _ = h.view.evaluate_script(&format!("window.__apexTocGo && window.__apexTocGo({i});"));
            }
        }
    }

    /// Window `w`'s reload count as the log has it: moved since the page
    /// was loaded, it is loaded again (on every client showing it).
    pub fn reloads(&mut self, w: FaceRef, count: u64) {
        let Some(h) = self.hosts.get_mut(&w) else { return };
        match h.reloads {
            Some(c) if c == count => {}
            None => h.reloads = Some(count),
            Some(_) => {
                h.reloads = Some(count);
                self.reload(w);
            }
        }
    }

    /// Load the page again (a host file it uses changed). A page from a
    /// buffer is loaded from its text again at the next placement.
    pub fn reload(&mut self, w: FaceRef) {
        if let Some(h) = self.hosts.get_mut(&w) {
            match &mut h.html {
                Some((version, _)) => *version = u64::MAX, // stale: the next place() morphs it in
                // a page that did not come is asked for again: the view
                // has nothing of it to reload
                None => match h.failed.take() {
                    Some(f) => {
                        h.loading = Some(std::time::Instant::now());
                        let _ = h.view.load_url(&webkit_url(&f.url));
                    }
                    None => {
                        let _ = h.view.reload();
                    }
                },
            }
        }
    }

    /// What the pages reported since the last call.
    pub fn drain(&mut self) -> Vec<(FaceRef, WebEvent)> {
        // what pages said of their canvases is acted on here and goes no
        // further: each view set for the page it now has
        let said: Vec<(FaceRef, String)> = self.said.lock().unwrap().drain(..).collect();
        for (w, text) in said {
            if let (Some(h), Some(says)) = (self.hosts.get_mut(&w), Says::parse(&text)) {
                wear(&h.view, canvas(paper_behind(h.html.is_some()), Some(&says)));
                h.says = Some(says);
            }
        }
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Made over a plane (with a proxy), or on its own?
    pub fn armed(&self) -> bool {
        self.plane.is_some()
    }
}

/// The largest file a page's resource may be.
const MOST_RESOURCE: u64 = 256 << 20;

/// Answers `apexfile://` requests for one page: the file from the host
/// over the plane (or the disk, with no plane), watched from then on so
/// a change reloads the page.
#[derive(Clone)]
struct Fetcher {
    plane: Option<IoPlane>,
    watches: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    events: Sender<(FaceRef, WebEvent)>,
    wake: Option<Wake>,
    window: FaceRef,
}

impl Fetcher {
    fn serve(&self, request: wry::http::Request<Vec<u8>>, responder: wry::RequestAsyncResponder) {
        let url = request.uri().to_string();
        let debug = std::env::var_os("APEX_WEB_DEBUG").is_some();
        if debug {
            eprintln!("web: apexfile request {url} (plane: {})", self.plane.is_some());
        }
        // the bundled fonts, from the client itself (`fonts::page_css`
        // names them here, on the page's own scheme and origin)
        if let Some((bytes, mime)) = url.strip_prefix("apexfile://localhost").and_then(crate::fonts::serve) {
            return respond(responder, 200, mime, bytes.to_vec());
        }
        // (the loopback alias, should one have come with it, is no host)
        let rest = url.strip_prefix("apexfile://").unwrap_or(&url);
        let rest = rest.strip_prefix(&format!("localhost{}", apex_server::plane::HOST_ALIAS)).unwrap_or(rest);
        let path = match file_url_path(&format!("file://{rest}")) {
            Some(p) => p,
            None => return respond(responder, 400, "text/plain", format!("{url}: not a host file").into_bytes()),
        };
        let path = path.display().to_string();
        // (the host's, as every file's bytes come: `hostfiles`)
        let (status, body) = match crate::hostfiles::read(self.plane.clone(), &path, MOST_RESOURCE, &mut |_, _| {}) {
            Ok((_, b)) => (200, b),
            Err(e) if crate::hostfiles::not_there(&e) => (404, e.into_bytes()),
            Err(e) => (502, e.into_bytes()),
        };
        if status == 200 {
            self.watch(&path);
        }
        let mime = if status == 200 { mime_for(&path) } else { "text/plain; charset=utf-8" };
        if debug {
            eprintln!("web: apexfile {path}: {status}, {} bytes, {mime}", body.len());
        }
        respond(responder, status, mime, body);
    }

    /// A request on `apextool://NAME/...`: asked of tool NAME on the
    /// plane, its answer the page's. With no plane (an in-process
    /// server) there are no tools to ask.
    fn serve_tool(&self, request: wry::http::Request<Vec<u8>>, responder: wry::RequestAsyncResponder) {
        let url = request.uri().to_string();
        let Some(rest) = url.strip_prefix("apextool://") else {
            return respond(responder, 400, "text/plain", format!("{url}: not a tool's").into_bytes());
        };
        let Some(plane) = &self.plane else {
            return respond(responder, 503, "text/plain", b"no tools here: the session is in process".to_vec());
        };
        let method = request.method().as_str().to_string();
        let body = request.body();
        let body = (!body.is_empty()).then_some(body.as_slice());
        match plane.fetch(&method, &format!("tool://{rest}"), &[], body, Duration::from_secs(30)) {
            Ok((status, headers, bytes)) => {
                let path = rest.split(['?', '#']).next().unwrap_or(rest);
                let mime = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone()).unwrap_or_else(|| mime_for(path).to_string());
                respond(responder, status, &mime, bytes);
            }
            Err(e) => respond(responder, 502, "text/plain", e.into_bytes()),
        }
    }

    /// Watch `path` on the host (once per page): a change after the
    /// first frame reloads the page.
    fn watch(&self, path: &str) {
        let Some(plane) = &self.plane else { return };
        {
            let w = self.watches.lock().unwrap();
            if w.contains_key(path) || w.len() >= 200 {
                return;
            }
        }
        // from the version just read (`hostfiles::last_of`): only a
        // change is said
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.watches.lock().unwrap().insert(path.to_string(), stop.clone());
        let (events, wake, window, watches) = (self.events.clone(), self.wake.clone(), self.window, self.watches.clone());
        let (path, plane) = (path.to_string(), plane.clone());
        std::thread::spawn(move || {
            let host = crate::hostfiles::host(Some(plane));
            // (ended, dropped, with the page)
            let watch = host.watch(&path, crate::hostfiles::last_of(&path));
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                match watch.rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(apex_blob::wire::Said::Version { .. }) => {
                        let _ = events.send((window, WebEvent::Reload));
                        if let Some(k) = &wake {
                            k();
                        }
                    }
                    Ok(apex_blob::wire::Said::Gone(_)) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
            watches.lock().unwrap().remove(&path);
        });
    }
}

/// Native view `view`'s layer masked so that `holes` (its own
/// coordinates from its top left: x, y, wide, high) are cut out of it,
/// what gpui draws there seen through; none, and the mask goes. A view
/// with no layer yet is left as it is.
#[cfg(target_os = "macos")]
pub fn mask(view: *mut objc::runtime::Object, holes: &[(f64, f64, f64, f64)]) {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    #[repr(C)]
    struct CGPoint { x: f64, y: f64 }
    #[repr(C)]
    struct CGSize { w: f64, h: f64 }
    #[repr(C)]
    struct CGRect { origin: CGPoint, size: CGSize }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPathCreateMutable() -> *mut std::ffi::c_void;
        fn CGPathAddRect(path: *mut std::ffi::c_void, m: *const std::ffi::c_void, rect: CGRect);
        fn CGPathRelease(path: *mut std::ffi::c_void);
    }
    #[link(name = "QuartzCore", kind = "framework")]
    extern "C" {}
    // SAFETY: the view is alive (its caller's); CoreAnimation and
    // CoreGraphics calls on the main thread
    unsafe {
        let layer: *mut Object = msg_send![view, layer];
        if layer.is_null() {
            return;
        }
        if holes.is_empty() {
            let nil: *mut Object = std::ptr::null_mut();
            let _: () = msg_send![layer, setMask: nil];
            return;
        }
        let bounds: CGRect = msg_send![layer, bounds];
        let flipped: bool = msg_send![layer, isGeometryFlipped];
        let path = CGPathCreateMutable();
        CGPathAddRect(path, std::ptr::null(), CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { w: bounds.size.w, h: bounds.size.h } });
        for (x, y, w, hh) in holes {
            // the layer's origin is top-left when flipped, else bottom-left
            let y = if flipped { *y } else { bounds.size.h - y - hh };
            CGPathAddRect(path, std::ptr::null(), CGRect { origin: CGPoint { x: *x, y }, size: CGSize { w: *w, h: *hh } });
        }
        let shape: *mut Object = msg_send![class!(CAShapeLayer), layer];
        let _: () = msg_send![shape, setFrame: bounds];
        let _: () = msg_send![shape, setPath: path];
        let rule: *mut Object = msg_send![class!(NSString), stringWithUTF8String: b"even-odd\0".as_ptr()];
        let _: () = msg_send![shape, setFillRule: rule];
        let _: () = msg_send![layer, setMask: shape];
        CGPathRelease(path);
    }
}

/// Give the keyboard back to gpui's own view: a click in acme's part of
/// the window after a page had it. A web view that is the window's
/// first responder keeps it until someone takes it, and keys then reach
/// gpui by a roundabout route (WebKit passing them up the responder
/// chain) that delivers them twice.
/// The keyboard to gpui's view: true when it was elsewhere.
#[cfg(target_os = "macos")]
pub fn focus_ui(window: &Window) -> bool {
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // gpui's own `window_handle` is another thing: the trait's, by name
    let Ok(h) = HasWindowHandle::window_handle(window) else { return false };
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return false };
    let view = h.ns_view.as_ptr() as *mut objc::runtime::Object;
    // SAFETY: the view is gpui's own NSView, alive while the window is;
    // plain AppKit messages on the main thread.
    unsafe {
        let ns_window: *mut objc::runtime::Object = msg_send![view, window];
        if ns_window.is_null() {
            return false;
        }
        let first: *mut objc::runtime::Object = msg_send![ns_window, firstResponder];
        if first != view {
            let _: bool = msg_send![ns_window, makeFirstResponder: view];
            return true;
        }
    }
    false
}

#[cfg(not(target_os = "macos"))]
pub fn focus_ui(_window: &Window) -> bool {
    false
}

/// Whether ⌘ and control are down now, asked of the system rather than
/// of the events gpui was sent: a page that had the keys hears a
/// modifier come up, and gpui never does.
#[cfg(target_os = "macos")]
pub fn modifiers_down() -> (bool, bool) {
    use objc::{class, msg_send, sel, sel_impl};
    // SAFETY: a class method answering the current modifier flags
    let flags: u64 = unsafe { msg_send![class!(NSEvent), modifierFlags] };
    (flags & (1 << 20) != 0, flags & (1 << 18) != 0)
}

#[cfg(not(target_os = "macos"))]
pub fn modifiers_down() -> (bool, bool) {
    (true, true)
}

/// AppKit's own title bar container, shown or not. In full screen AppKit
/// slides it down with the menu bar when the pointer reaches the top, an
/// empty bar over our strip; hidden, our strip is what comes.
#[cfg(target_os = "macos")]
pub fn set_native_titlebar_hidden(window: &Window, hidden: bool) {
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
    let view = h.ns_view.as_ptr() as *mut Object;
    // SAFETY: gpui's own NSView, alive while the window is; AppKit
    // messages on the main thread. The container is the close button's
    // grandparent (NSTitlebarContainerView), as gpui finds it too.
    unsafe {
        let ns_window: *mut Object = msg_send![view, window];
        if ns_window.is_null() {
            return;
        }
        let close: *mut Object = msg_send![ns_window, standardWindowButton: 0u64];
        if close.is_null() {
            return;
        }
        let buttons: *mut Object = msg_send![close, superview];
        if buttons.is_null() {
            return;
        }
        let container: *mut Object = msg_send![buttons, superview];
        if container.is_null() {
            return;
        }
        let _: () = msg_send![container, setHidden: hidden];
        let alpha: f64 = if hidden { 0. } else { 1. };
        let _: () = msg_send![container, setAlphaValue: alpha];
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_native_titlebar_hidden(_window: &Window, _hidden: bool) {}

/// A page's foot-left corner rounded as its card's is (the card's radius
/// less the inset the page stands in by, `PAGE_INSET`), so the ring round
/// the window the keys go to shows there: the page is a native view over
/// everything gpui draws. Its right is the scrollbar's, drawn by gpui.
#[cfg(target_os = "macos")]
fn round_foot(view: &wry::WebView) {
    use objc::runtime::{Object, YES};
    use objc::{msg_send, sel, sel_impl};
    use wry::WebViewExtMacOS;
    let wk = view.webview();
    let v = &*wk as *const _ as *mut Object;
    // SAFETY: the WKWebView was just made and is alive; CoreAnimation on
    // the main thread.
    unsafe {
        let _: () = msg_send![v, setWantsLayer: YES];
        let layer: *mut Object = msg_send![v, layer];
        if layer.is_null() {
            return;
        }
        let flipped: bool = msg_send![layer, isGeometryFlipped];
        // kCALayerMinXMinYCorner (1) is the foot when y goes up, else
        // kCALayerMinXMaxYCorner (4)
        let corner: usize = if flipped { 4 } else { 1 };
        let _: () = msg_send![layer, setCornerRadius: (crate::text_element::CARD_RADIUS - PAGE_INSET) as f64];
        let _: () = msg_send![layer, setMaskedCorners: corner];
        let _: () = msg_send![layer, setMasksToBounds: YES];
    }
}

#[cfg(not(target_os = "macos"))]
fn round_foot(_view: &wry::WebView) {}

/// How far a page stands in from its card's left and foot: the width of
/// the ring round the window the keys go to, which a native view would
/// cover.
pub const PAGE_INSET: f32 = 2.;

/// The window's buttons shown or not, as Manifold shows them: with the
/// sidebar, faded in and out (AppKit's animator), and not to be pressed
/// while they are not there.
#[cfg(target_os = "macos")]
pub fn set_traffic_lights(window: &Window, visible: bool) {
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
    let view = h.ns_view.as_ptr() as *mut Object;
    // SAFETY: gpui's own NSView, alive while the window is; AppKit
    // messages on the main thread
    unsafe {
        let ns_window: *mut Object = msg_send![view, window];
        if ns_window.is_null() {
            return;
        }
        for kind in 0u64..3 {
            let b: *mut Object = msg_send![ns_window, standardWindowButton: kind];
            if b.is_null() {
                continue;
            }
            // as they are, not as they were last set: AppKit makes the
            // buttons anew now and then (a child window come or gone, the
            // key window changed), shown and enabled -- what is told only
            // on a change would leave them showing. Enabled is the mark:
            // set at once, where the alpha fades
            let alpha: f64 = if visible { 1. } else { 0. };
            let enabled: bool = msg_send![b, isEnabled];
            if enabled == visible {
                continue;
            }
            let animator: *mut Object = msg_send![b, animator];
            let _: () = msg_send![animator, setAlphaValue: alpha];
            let _: () = msg_send![b, setEnabled: visible];
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_traffic_lights(_window: &Window, _visible: bool) {}

/// What a view shows: a URL, or a buffer's HTML.
enum Page<'a> {
    /// At an address; fetched by this machine itself (`Via::Client`), or
    /// through the session's host, the proxy (`Via::Host`).
    Url { url: &'a str, client: bool },
    /// Made from a buffer: its links and the host's files through apex's
    /// scheme either way; the rest of what it fetches by this machine
    /// (`Via::Client`, a preview's), or through the host.
    Html { html: &'a str, version: u64, dir: &'a str, client: bool },
}

impl WebHost {
    fn settle_view(&mut self, rect: wry::Rect, bounds: Bounds<Pixels>, visible: bool) {
        if self.bounds != Some(bounds) {
            let _ = self.view.set_bounds(rect);
            self.bounds = Some(bounds);
        }
        if self.shown != visible {
            let _ = self.view.set_visible(visible);
            self.shown = visible;
        }
    }
}

/// The HTML with a `<base>` on the window's directory on the host, so
/// relative links and resources resolve there, unless it brings its own.
/// A page from a buffer dressed for the editor: its base, and the
/// theme's colours as `--apex-*` (a page whose stylesheet uses them,
/// `apex md`'s, takes the editor's look). The theme comes first in the
/// head, so that the page's own rules come after it and win: a page that
/// says nothing of its background has the editor's, one that does keeps
/// its own.
fn dress(html: &str, dir: &str) -> String {
    let html = file_to_apexfile(html);
    let html = with_base(&html, dir);
    let style = format!("<style id=\"apex-theme\">{}</style>", theme_css());
    let at = head_start(&html);
    format!("{}{}{}", &html[..at], style, &html[at..])
}

/// Where a page's head begins: after its `<head>` tag, else after its
/// `<html>` tag or its doctype (where a head is implied), else at the
/// start. Never before the doctype, which would put the page in quirks
/// mode.
fn head_start(html: &str) -> usize {
    let lower = html.to_ascii_lowercase();
    let after_tag = |name: &str| -> Option<usize> {
        let mut from = 0;
        while let Some(i) = lower[from..].find(name).map(|i| i + from) {
            let next = lower[i + name.len()..].chars().next();
            if matches!(next, Some('>' | ' ' | '\t' | '\n' | '\r')) {
                return lower[i..].find('>').map(|j| i + j + 1);
            }
            from = i + name.len();
        }
        None
    };
    after_tag("<head").or_else(|| after_tag("<html")).or_else(|| after_tag("<!doctype")).unwrap_or(0)
}

/// A host file's `file://` URL in a page's links and sources (`href`,
/// `src`, `srcset`, `poster`, `action`, a style's `url(...)`) as apex's
/// own scheme, which the view serves -- WebKit lets no app answer
/// `file://` itself, nor a page like ours go to it -- so a page may be
/// written with `file://` and work. Text that only shows such a URL is
/// left as it is; `FILE_SCRIPT` does the same to what the page's own
/// scripts make.
fn file_to_apexfile(html: &str) -> String {
    const ATTRS: [&str; 5] = ["href", "src", "srcset", "poster", "action"];
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() + 64);
    let mut from = 0;
    while let Some(k) = lower[from..].find("file://") {
        let at = from + k;
        let before = lower[..at].trim_end_matches(['"', '\'', '(']);
        let is_url_fn = lower[..at].trim_end_matches(['"', '\'']).ends_with("url(");
        let is_attr = before.strip_suffix('=').map(str::trim_end).is_some_and(|b| ATTRS.iter().any(|a| b.ends_with(a) && b[..b.len() - a.len()].ends_with(|c: char| c.is_whitespace())));
        let rest = &html[at + "file://".len()..];
        // file:///x and file://localhost/x: the host's; another host's is not
        let path_at = if rest.starts_with('/') {
            Some(0)
        // (`get`: ten bytes on may be inside a character -- a link to a
        // path with an accent in it -- and is then not `localhost/`)
        } else if rest.get(..10).is_some_and(|r| r.eq_ignore_ascii_case("localhost/")) {
            Some(9)
        } else {
            None
        };
        match path_at.filter(|_| is_attr || is_url_fn) {
            Some(p) => {
                out.push_str(&html[from..at]);
                out.push_str("apexfile://localhost");
                from = at + "file://".len() + p;
            }
            None => {
                out.push_str(&html[from..at + "file://".len()]);
                from = at + "file://".len();
            }
        }
    }
    out.push_str(&html[from..]);
    out
}

fn with_base(html: &str, dir: &str) -> String {
    if dir.is_empty() || html.to_ascii_lowercase().contains("<base ") {
        return html.to_string();
    }
    let base = format!("<base href=\"apexfile://localhost{}/\">", dir.trim_end_matches('/'));
    let lower = html.to_ascii_lowercase();
    match lower.find("<head>") {
        Some(i) => format!("{}{}{}", &html[..i + 6], base, &html[i + 6..]),
        None => format!("{base}{html}"),
    }
}

/// A page with scripts of its own, which a patch in place would never
/// run: a `<script>` parsed apart from the page (`morph_script`'s) is not
/// run when it is put in it.
fn scripted(html: &str) -> bool {
    html.to_ascii_lowercase().contains("<script")
}

/// A page loaded afresh, scrolled to `top` (CSS pixels) once it has
/// loaded, and again a moment later, after what its scripts draw.
fn scrolled_to(html: &str, top: f64) -> String {
    if top <= 0. {
        return html.to_string();
    }
    let script = format!("<script data-apex>(function(){{var go=function(){{scrollTo(0,{top})}};addEventListener('load',function(){{go();setTimeout(go,300)}})}})()</script>");
    let lower = html.to_ascii_lowercase();
    match lower.rfind("</body>") {
        Some(i) => format!("{}{}{}", &html[..i], script, &html[i..]),
        None => format!("{html}{script}"),
    }
}

/// A script that patches the document into `html` in place (a small
/// morphdom): nodes are matched by position and name, attributes and
/// text updated, so scroll position and page state survive re-renders.
fn morph_script(html: &str) -> String {
    let json = js_string(html);
    format!(
        r#"(function(){{
const doc = new DOMParser().parseFromString({json}, 'text/html');
function morph(a, b) {{
  if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName) {{ a.replaceWith(b.cloneNode(true)); return; }}
  if (a.nodeType === 1 && a.nodeName === 'PRE' && a.classList.contains('mermaid') && b.classList.contains('mermaid')) {{
    // a diagram: left drawn while its source is the same, else its new source
    if (a.dataset.apexSrc === b.textContent) return;
    a.textContent = b.textContent;
    delete a.dataset.apexSrc; delete a.dataset.apexDrawn;
    return;
  }}
  if (a.nodeType === 3 || a.nodeType === 8) {{ if (a.nodeValue !== b.nodeValue) a.nodeValue = b.nodeValue; return; }}
  if (a.nodeType === 1) {{
    for (const at of Array.from(a.attributes)) if (!b.hasAttribute(at.name)) a.removeAttribute(at.name);
    for (const at of Array.from(b.attributes)) if (a.getAttribute(at.name) !== at.value) a.setAttribute(at.name, at.value);
  }}
  const ac = Array.from(a.childNodes), bc = Array.from(b.childNodes);
  for (let i = 0; i < Math.max(ac.length, bc.length); i++) {{
    if (i >= bc.length) {{ ac[i].remove(); continue; }}
    if (i >= ac.length) {{ a.appendChild(bc[i].cloneNode(true)); continue; }}
    morph(ac[i], bc[i]);
  }}
}}
morph(document.head, doc.head);
morph(document.body, doc.body);
window.__apexMermaid && window.__apexMermaid();
}})();"#
    )
}

/// `s` as a JavaScript string literal.
fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A URL as the view must see it: WebKit dispatches a custom scheme only
/// with a host in the URL, so `apexfile:///path` loads as
/// `apexfile://localhost/path`; and the host's loopback goes under the
/// alias the proxy undoes, since a view never proxies a loopback name.
fn webkit_url(url: &str) -> String {
    // a tool's page: on the view's own scheme for it, served on the plane
    if let Some(rest) = url.strip_prefix("tool://") {
        return format!("apextool://{rest}");
    }
    if let Some(rest) = url.strip_prefix("apexfile:///") {
        return format!("apexfile://localhost/{rest}");
    }
    if let Some(rest) = url.strip_prefix(&format!("apexfile://localhost{}/", apex_server::plane::HOST_ALIAS)) {
        return format!("apexfile://localhost/{rest}");
    }
    alias_loopback_url(url)
}

/// The form the session names a page by, back from the view's; a
/// `file://` link is the host's file.
fn apex_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("apextool://") {
        return format!("tool://{rest}");
    }
    if let Some(rest) = url.strip_prefix("file://") {
        let path = rest.strip_prefix("localhost").unwrap_or(rest);
        return format!("apexfile://{path}");
    }
    match url.strip_prefix("apexfile://localhost/") {
        Some(rest) => format!("apexfile:///{rest}"),
        None => unalias_url(url),
    }
}

/// The words a page says it answers, as `<meta name="apex-verbs"
/// content="Prev Next">` in its head: B2 on one of them in the page's tag
/// runs it in the page (its `apexVerb`) rather than as a command. A page
/// declares them, rather than apex guessing, so that a word the page does
/// not answer still means what it means anywhere else.
pub fn page_verbs(html: &str) -> Vec<String> {
    // the head is at the top; a page's body is no place to look for it
    let head = &html[..html.len().min(8192)];
    let Some(at) = head.find("name=\"apex-verbs\"") else { return Vec::new() };
    // the tag it is in
    let from = head[..at].rfind('<').unwrap_or(0);
    let to = head[at..].find('>').map(|i| at + i).unwrap_or(head.len());
    let tag = &head[from..to];
    let Some(c) = tag.find("content=\"") else { return Vec::new() };
    let rest = &tag[c + 9..];
    rest[..rest.find('"').unwrap_or(rest.len())].split_whitespace().map(String::from).collect()
}

/// A link to a file carrying a line (`?line=N`, or `#L123` as GitHub
/// writes it): the host's path, percent-decoded, and the line. `file://`
/// as anyone writes one, and `apexfile://` (the host's files through
/// apex): a page from a buffer has no origin WebKit will let reach a
/// `file:` URL -- it refuses the navigation outright, and the handler
/// never hears of it -- so a page apex writes itself (apex diff) links
/// through its own scheme, which is asked about like any other.
fn file_link(url: &str) -> Option<(String, usize)> {
    let (path, line) = host_file(url)?;
    Some((path, line?))
}


/// What a web view shows as itself: a page, an image, a PDF. A link to
/// any other host file (source, text) opens the file in a window.
pub(crate) fn shown_as_page(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "html" | "htm" | "xhtml" | "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "pdf")
}

/// Where the pointer is, in the window's own coordinates, asked of the
/// system: a native view keeps the pointer's moves over it to itself,
/// so gpui's last known position is stale there.
#[cfg(target_os = "macos")]
pub fn native_mouse(window: &Window) -> Option<Point<Pixels>> {
    use objc::{class, msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct P {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct R {
        origin: P,
        size: P,
    }
    let h = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return None };
    let view = h.ns_view.as_ptr() as *mut objc::runtime::Object;
    // SAFETY: plain AppKit queries on the main thread, on gpui's own view
    unsafe {
        let ns_window: *mut objc::runtime::Object = msg_send![view, window];
        if ns_window.is_null() {
            return None;
        }
        let screen: P = msg_send![class!(NSEvent), mouseLocation];
        let in_window: P = msg_send![ns_window, convertPointFromScreen: screen];
        let frame: R = msg_send![view, frame];
        // AppKit's y grows upward from the bottom of the view; gpui's downward
        Some(Point { x: gpui::px((in_window.x - frame.origin.x) as f32), y: gpui::px((frame.size.y - (in_window.y - frame.origin.y)) as f32) })
    }
}

#[cfg(not(target_os = "macos"))]
pub fn native_mouse(_window: &Window) -> Option<Point<Pixels>> {
    None
}

fn respond(responder: wry::RequestAsyncResponder, status: u16, mime: &str, body: Vec<u8>) {
    let r = wry::http::Response::builder().status(status).header("Content-Type", mime).header("Access-Control-Allow-Origin", "*").body(body).unwrap();
    responder.respond(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_key_a_page_hears_is_said_as_gpui_says_it() {
        let ctrl_shift = gpui::Modifiers { control: true, shift: true, ..Default::default() };
        for (c, want) in [('W', "ctrl-shift-w"), ('{', "ctrl-{"), ('|', "ctrl-|")] {
            let k = keystroke(c, ctrl_shift);
            let want = gpui::Keystroke::parse(want).unwrap();
            assert_eq!((k.modifiers, k.key), (want.modifiers, want.key), "{c}");
        }
        assert!(crate::shell::app_shortcut(&keystroke('W', ctrl_shift)));
        assert!(!crate::shell::app_shortcut(&keystroke('c', gpui::Modifiers::control())));
    }

    #[test]
    fn a_link_that_wants_a_window_gets_one_of_the_sessions() {
        // the web, and the host's loopback under the view's alias, as the
        // session names them
        assert_eq!(asked("https://docs.rs/gpui"), Asked::Window("https://docs.rs/gpui".into()));
        assert_eq!(asked(&webkit_url("http://localhost:3000/a")), Asked::Window("http://localhost:3000/a".into()));
        // a host file and a tool's page, back from the view's schemes
        assert_eq!(asked("apexfile://localhost/tmp/x.html"), Asked::Window("apexfile:///tmp/x.html".into()));
        assert_eq!(asked("file:///tmp/x.html"), Asked::Window("apexfile:///tmp/x.html".into()));
        assert_eq!(asked("apextool://agent/run/3"), Asked::Window("tool://agent/run/3".into()));
        // another program's address: the Mac's
        assert_eq!(asked("mailto:me@x.org?subject=hi"), Asked::Mac("mailto:me@x.org?subject=hi".into()));
        assert_eq!(asked("zoommtg://zoom.us/join?confno=1"), Asked::Mac("zoommtg://zoom.us/join?confno=1".into()));
        // and a window with nothing in it, for a script to write into
        for blank in ["", "about:blank", "javascript:void(0)", "data:text/html,<p>x", "blob:https://x.org/1"] {
            assert_eq!(asked(blank), Asked::Blank, "{blank}");
        }
    }

    #[test]
    fn an_address_no_view_loads_is_another_programs() {
        for page in ["https://x.org/", "HTTP://x.org/", "about:blank", "data:text/html,x", "blob:https://x.org/1", "apexfile://localhost/a", "apextool://web/", "file:///a", "javascript:void(0)", "/a/b", "a/b?c=d:e"] {
            assert!(page_scheme(page), "{page}");
        }
        for other in ["mailto:me@x.org", "tel:+15551234", "sms:1", "itms-apps://apple.com/app/x", "x-custom:thing", "vscode://file/a"] {
            assert!(!page_scheme(other), "{other}");
        }
    }

    #[test]
    fn a_load_that_failed_says_why_in_a_line() {
        let ns = "NSURLErrorDomain";
        assert_eq!(failure(ns, -1004, "Could not connect to the server.").as_deref(), Some("Cannot connect: nothing answers there."));
        assert_eq!(failure(ns, -1003, "A server with the specified hostname could not be found.").as_deref(), Some("No such host."));
        assert_eq!(failure(ns, -1001, "The request timed out.").as_deref(), Some("Timed out waiting for an answer."));
        // a certificate of any kind of wrong: the system's two sentences
        // about who might be pretending are not the line
        for code in [-1201, -1202, -1203, -1204] {
            assert_eq!(failure(ns, code, "The certificate for this server is invalid. You might be…").as_deref(), Some("The server's certificate is not trusted."));
        }
        // what has no words of ours is said as the system says it
        assert_eq!(failure("WebKitErrorDomain", 103, "Not allowed to use restricted network port").as_deref(), Some("Not allowed to use restricted network port"));
        assert_eq!(failure(ns, -1017, " The data could not be parsed. ").as_deref(), Some("The data could not be parsed."));
        assert_eq!(failure("SomeDomain", 7, "").as_deref(), Some("The page could not be loaded (SomeDomain 7)."));
    }

    #[test]
    fn a_load_given_up_for_another_is_no_failure() {
        // cancelled: the page went elsewhere before this one came
        assert_eq!(failure("NSURLErrorDomain", -999, "The operation couldn’t be completed."), None);
        // "frame load interrupted": it became a download, or a window
        assert_eq!(failure("WebKitErrorDomain", 102, "Frame load interrupted"), None);
        assert_eq!(failure("WebKitErrorDomain", 204, "Plug-in handled load"), None);
        // the same codes in another domain are something else
        assert!(failure("WebKitErrorDomain", -999, "x").is_some() && failure("NSURLErrorDomain", 102, "x").is_some());
    }

    #[test]
    fn a_tools_page_is_on_the_views_own_scheme_and_back() {
        assert_eq!(webkit_url("tool://agent/run/3?x=1"), "apextool://agent/run/3?x=1");
        assert_eq!(apex_url("apextool://agent/run/3?x=1"), "tool://agent/run/3?x=1");
        assert_eq!(apex_url(&webkit_url("tool://web/")), "tool://web/");
    }

    #[test]
    fn the_bundled_mermaid_unpacks_to_the_browser_build() {
        let js = mermaid_js();
        assert_eq!(js.len(), 5_575_485, "the size of mermaid 12.0.0's dist/mermaid.min.js");
        assert!(js.contains("globalThis[\"mermaid\"]"), "it defines the global the page's script uses");
    }

    #[test]
    fn a_page_says_where_its_looks_places_are_and_nothing_else_is_taken_for_them() {
        use super::Looks;
        // the one found a quarter of the way down, three places
        let (at, here) = Looks::parse("1024;0,1024,4096");
        assert_eq!((at, here), (vec![0., 0.25, 1.], Some(0.25)));
        // none found (the selection elsewhere), and places out of order
        // put in it: the ticks are made from them in order
        assert_eq!(Looks::parse("-1;2048,1024"), (vec![0.25, 0.5], None));
        // the marks gone: nothing
        assert_eq!(Looks::parse(""), (vec![], None));
        assert_eq!(Looks::parse("-1;"), (vec![], None));
        // a page saying what it likes: no place off the page, no more
        // of them than a lane has room for
        assert_eq!(Looks::parse("9000;-5,nan,x,5000,2048"), (vec![0.5], None));
        let many = format!("-1;{}", vec!["7"; 100_000].join(","));
        assert_eq!(Looks::parse(&many).0.len(), Looks::MOST);
    }

    #[test]
    fn a_pages_thumb_is_the_part_of_it_that_shows() {
        // not said yet, or all of it showing: the whole bar
        assert_eq!(thumb_of(None), (0., 1.));
        assert_eq!(thumb_of(Some((0., 500., 800.))), (0., 1.));
        // a page four views long, at the top, then halfway, then at the end
        assert_eq!(thumb_of(Some((0., 4000., 1000.))), (0., 0.25));
        assert_eq!(thumb_of(Some((2000., 4000., 1000.))), (0.5, 0.75));
        assert_eq!(thumb_of(Some((3000., 4000., 1000.))), (0.75, 1.));
        // overscrolled (a bounce past either end) stays in the bar
        assert_eq!(thumb_of(Some((-50., 4000., 1000.))), (0., 0.2375));
        assert_eq!(thumb_of(Some((3100., 4000., 1000.))), (0.775, 1.));
    }

    #[test]
    fn a_file_url_to_a_path_with_accents_is_left_whole() {
        // ten bytes after file:// fall inside the sixth é: no panic, and
        // the URL is another host's (not /, not localhost/), so it stays
        let html = "<a href=\"file://aéééééé/x\">x</a>";
        assert_eq!(file_to_apexfile(html), html);
        assert_eq!(file_to_apexfile("<img src=\"file:///é/ü.png\">"), "<img src=\"apexfile://localhost/é/ü.png\">");
        assert!(dress("<html><head></head><body><a href=\"file://aéééééé\">é</a></body></html>", "/tmp").contains("aéééééé"));
    }

    #[test]
    fn a_pages_outline_is_read_and_placed_down_its_bar() {
        use apex_core::buffer::{Crop, Show};
        let toc = Toc::parse("4000\n1\t0\t\t\t\tapex\n2\t1000\t\t\twhat\tWhat changed\n2\t3000\tstart\t\t\tcrates/apex-client/src/a.rs\nbad line").unwrap();
        assert_eq!(toc.height, 4000.);
        assert_eq!(toc.show, Show::default(), "a page that says nothing of how its list is shown");
        assert_eq!(toc.heads.iter().map(|h| (h.level, h.top, h.crop, h.title.as_str())).collect::<Vec<_>>(), vec![(1, 0., Crop::End, "apex"), (2, 1000., Crop::End, "What changed"), (2, 3000., Crop::Start, "crates/apex-client/src/a.rs")]);
        // what the page says of the list: wide, and a lead its titles share
        let said = Toc::parse("4000\t1\tcrates%2Fapex-client%2F\n2\t0\tmiddle\t\t\tcrates/apex-client/src/a.rs").unwrap();
        assert_eq!(said.show, Show { lead: Some("crates/apex-client/".into()), wide: true });
        assert_eq!(said.heads[0].crop, Crop::Middle);
        assert_eq!(said.items()[0].crop, Crop::Middle, "the session has it as the page said it");
        // down the bar as the page is long now
        assert_eq!(toc.at(1, Some((0., 4000., 1000.))), 0.25);
        assert_eq!(toc.at(1, Some((0., 8000., 1000.))), 0.125, "grown since");
        // the heading the view is in: the last a quarter of the way down
        // it, at the foot the last of all
        assert_eq!(toc.current(Some((0., 4000., 1000.))), Some(0));
        assert_eq!(toc.current(Some((800., 4000., 1000.))), Some(1));
        assert_eq!(toc.current(Some((3000., 4000., 1000.))), Some(2));
        assert_eq!(toc.current(None), None);
        assert_eq!(Toc::parse("x"), None);
        assert!(toc.heads.iter().all(|h| h.send.is_none()));
    }

    /// What a page says of its headings, as the session's outline of
    /// it: the one form every outline has, each entry at its place
    /// among them, under the element's own id where it has one a
    /// section can be called by, else its title's slug.
    #[test]
    fn a_pages_headings_are_an_outlines_items_under_their_own_ids_or_their_slugs() {
        let toc = Toc::parse("4000\n1\t0\t\t\t\tThe Guide\n2\t1000\t\t\tWhat_Changed\tWhat changed\n2\t2000\t\t\tnot%20a%20name\tWhy\n2\t3000\t\t\t\tWhy").unwrap();
        let items = toc.items();
        assert_eq!(items.iter().map(|i| (i.level, i.title.as_str(), i.at, i.id.as_deref())).collect::<Vec<_>>(), vec![(1, "The Guide", 0, Some("the-guide")), (2, "What changed", 1, Some("what_changed")), (2, "Why", 2, Some("why")), (2, "Why", 3, Some("why-1"))]);
        // nothing of where a heading is: the page laid out again is the
        // same outline, and nothing is said to the session
        let again = Toc::parse("9000\n1\t10\t\t\t\tThe Guide\n2\t4000\t\t\tWhat_Changed\tWhat changed\n2\t5000\t\t\tnot%20a%20name\tWhy\n2\t7000\t\t\t\tWhy").unwrap();
        assert_ne!(toc, again);
        assert_eq!(items, again.items());
    }

    #[test]
    fn an_agents_turn_says_what_b2_sends_again() {
        // as TOC_SCRIPT encodes it: encodeURIComponent("fix it\n\tnow — ✓")
        let toc = Toc::parse("900\n1\t0\t\tfix%20it%0A%09now%20%E2%80%94%20%E2%9C%93\t\tfix it now — ✓\n1\t400\t\t\t\ta notification").unwrap();
        assert_eq!(toc.heads[0].send.as_deref(), Some("fix it\n\tnow — ✓"));
        assert_eq!(toc.heads[0].title, "fix it now — ✓");
        assert_eq!(toc.heads[1].send, None);
        assert_eq!(super::percent_decode("100%"), "100%", "a % not of an escape");
    }

    #[test]
    fn a_page_with_scripts_is_loaded_afresh_and_scrolled_back() {
        // its own scripts (a diagram library) would not run patched in
        assert!(scripted("<html><SCRIPT src=\"https://cdn/mermaid.js\"></SCRIPT><div class=\"mermaid\">a-->b</div>"));
        assert!(!scripted("<h1>notes</h1><pre class=\"mermaid\">a-->b</pre>"), "apex md's: its diagrams are apex's to draw");
        // loaded at the top: as it is; further down, scrolled back there
        // once loaded (in the body, the page's own last)
        assert_eq!(scrolled_to("<body>x</body>", 0.), "<body>x</body>");
        let out = scrolled_to("<body>x</body></html>", 420.);
        assert!(out.starts_with("<body>x<script data-apex>") && out.ends_with("</script></body></html>") && out.contains("scrollTo(0,420)"), "{out}");
        assert!(scrolled_to("<p>x", 10.).starts_with("<p>x<script data-apex>"));
    }

    #[test]
    fn the_theme_comes_before_a_pages_own_styles() {
        // the page's rules after the theme's, so its own background wins
        let page = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><style>html { background: #fff; }</style></head><body><header>x</header></body></html>";
        let out = dress(page, "");
        let (theme, own) = (out.find("id=\"apex-theme\"").unwrap(), out.find("background: #fff").unwrap());
        assert!(theme < own, "{out}");
        assert!(out.starts_with("<!doctype html><html lang=\"en\"><head><style id=\"apex-theme\">"), "{out}");
        // the theme's colours outweigh a page's own defaults for them (apex
        // md's acme cream), wherever those are: theirs on :root, apex's on
        // :root:root; and none of apex's left on a bare :root
        let md = "<html><head><style>:root{--apex-bg:#FFFFEA}</style></head><body></body></html>";
        let out = dress(md, "");
        let theme = &out[out.find("id=\"apex-theme\"").unwrap()..out.find(":root{--apex-bg:#FFFFEA}").unwrap()];
        assert!(theme.contains(":root:root{") && theme.contains("--apex-bg:"), "{theme}");
        assert!(!theme.replace(":root:root{", "").contains(":root{"), "{theme}");
        // no head: after the html tag, or the doctype; a header is no head
        assert_eq!(head_start("<!DOCTYPE html><p>x"), 15);
        assert_eq!(head_start("<html><body><header>"), 6);
        assert_eq!(head_start("<p>bare</p>"), 0);
        assert_eq!(head_start("<header>x</header><head >"), 25);
    }

    const LIGHT_PAPER: u32 = 0xF6F8FA;
    const DARK_PAPER: u32 = 0x22272E;

    fn says(text: &str) -> Says {
        Says::parse(text).unwrap()
    }

    #[test]
    fn a_page_is_light_unless_it_says_it_can_be_dark() {
        // nothing declared: light, whatever is preferred
        assert!(!says("0|normal|").dark(true));
        // both named: the one preferred; the order and `only` change nothing
        for both in ["0|light dark|", "0|dark light|", "0|normal|light dark", "0|normal|Dark Light", "0|only light dark|"] {
            assert!(says(both).dark(true), "{both}");
            assert!(!says(both).dark(false), "{both}");
        }
        // one named: that one, whatever is preferred
        assert!(says("0|dark|").dark(false) && says("0|only dark|").dark(false) && says("0|normal|dark").dark(false));
        assert!(!says("0|light|").dark(true) && !says("0|normal|only light").dark(true));
        // the root's own word outweighs the meta tag's; a root naming
        // neither (a custom scheme) leaves it to the tag
        assert!(!says("0|light|light dark").dark(true));
        assert!(says("0|sepia|light dark").dark(true));
        // what the script did not say is not guessed at
        assert_eq!(Says::parse("yes|normal|"), None);
        assert_eq!(Says::parse("1|normal"), None);
        assert_eq!(says("1| light dark |dark"), Says { paints: true, root: "light dark".into(), meta: "dark".into() });
    }

    #[test]
    fn a_page_in_the_papers_scheme_stands_on_the_paper() {
        // light paper: a plain page, and one with both schemes, are light
        // and clear; past their ends, more paper
        for page in ["0|normal|", "0|light dark|", "0|normal|light dark", "0|light|"] {
            assert_eq!(canvas(LIGHT_PAPER, Some(&says(page))), Canvas { dark: false, clear: true, under: Some(LIGHT_PAPER) }, "{page}");
        }
        // dark paper: a page that can be dark is, and is clear
        for page in ["0|light dark|", "0|normal|light dark", "0|dark|", "0|normal|dark"] {
            assert_eq!(canvas(DARK_PAPER, Some(&says(page))), Canvas { dark: true, clear: true, under: Some(DARK_PAPER) }, "{page}");
        }
        // one that paints its own background covers the paper anyway, and
        // what is past its ends is WebKit's to make of that background
        assert_eq!(canvas(LIGHT_PAPER, Some(&says("1|normal|"))), Canvas { dark: false, clear: true, under: None });
        assert_eq!(canvas(DARK_PAPER, Some(&says("1|light dark|"))), Canvas { dark: true, clear: true, under: None });
    }

    #[test]
    fn a_plain_page_is_never_black_on_dark_paper() {
        // declares nothing, paints nothing, its text the default black:
        // on dark paper it keeps WebKit's white canvas, as a browser has it
        let plain = canvas(DARK_PAPER, Some(&says("0|normal|")));
        assert_eq!(plain, Canvas { dark: true, clear: false, under: Some(0xFFFFFF) });
        // so too one that says light only, and one with a background of
        // its own under default text, past whose ends is WebKit's to say
        assert!(!canvas(DARK_PAPER, Some(&says("0|only light|"))).clear);
        assert_eq!(canvas(DARK_PAPER, Some(&says("1|normal|"))), Canvas { dark: true, clear: false, under: None });
        // the other way about: a page dark only, its default text white,
        // keeps its dark canvas over light paper
        assert_eq!(canvas(LIGHT_PAPER, Some(&says("0|dark|"))), Canvas { dark: false, clear: false, under: Some(0x1E1E1E) });
        // every page is told the paper's light or dark all the same
        assert!(plain.dark && !canvas(LIGHT_PAPER, Some(&says("0|dark|"))).dark);
    }

    #[test]
    fn a_view_shows_paper_until_its_page_has_said() {
        assert_eq!(canvas(DARK_PAPER, None), Canvas { dark: true, clear: true, under: Some(DARK_PAPER) });
        assert_eq!(canvas(LIGHT_PAPER, None), Canvas { dark: false, clear: true, under: Some(LIGHT_PAPER) });
    }

    #[test]
    fn dark_is_the_papers_to_say_not_the_appearances() {
        // every theme's paper and column ground, light and dark
        assert!(!dark_paper(crate::theme::LIGHT.body_bg) && !dark_paper(crate::theme::LIGHT.column));
        assert!(dark_paper(crate::theme::DARK.body_bg) && dark_paper(crate::theme::DARK.column));
        // Acme's pale yellow is light paper in either appearance
        assert!(!dark_paper(crate::theme::ACME.body_bg) && !dark_paper(crate::theme::ACME.column));
        assert!(!canvas(crate::theme::ACME.body_bg, Some(&says("0|light dark|"))).dark);
    }

    #[test]
    fn a_page_says_which_words_it_answers() {
        assert_eq!(page_verbs("<html><head><meta charset=\"utf-8\"><meta name=\"apex-verbs\" content=\"Prev Next\"><title>x</title>"), vec!["Prev", "Next"]);
        assert_eq!(page_verbs("<meta content=\"Up\" name=\"apex-verbs\">"), vec!["Up"], "in either order");
        assert!(page_verbs("<html><head><title>x</title></head><body>apex-verbs</body>").is_empty());
    }

    #[test]
    fn file_links_with_a_line_open_the_file_there() {
        assert_eq!(file_link("file:///a/b.md?line=12"), Some(("/a/b.md".to_string(), 12)));
        assert_eq!(file_link("file://localhost/a/b%20c.go?x=1&line=3"), Some(("/a/b c.go".to_string(), 3)));
        assert_eq!(file_link("file:///a/b.md#L7-L9"), Some(("/a/b.md".to_string(), 7)));
        assert_eq!(file_link("file:///a/b.md"), None);
        // apex's own scheme, as a page it writes links (apex diff)
        assert_eq!(file_link("apexfile://localhost/a/b%20c.rs?line=9"), Some(("/a/b c.rs".to_string(), 9)));
        assert_eq!(file_link("apexfile:///a/b.rs?line=2"), Some(("/a/b.rs".to_string(), 2)));
        assert_eq!(file_link("apexfile://localhost/a/b.html"), None, "no line: a page, as before");
        assert_eq!(file_link("https://x/?line=3"), None);
        assert_eq!(apex_url("file:///a/b.html"), "apexfile:///a/b.html");
        assert_eq!(webkit_url("apexfile:///a/b.html"), "apexfile://localhost/a/b.html");
        assert_eq!(webkit_url("http://localhost:8/"), "http://localhost.apex-host:8/");
        // a host file keeps its host, whatever form it comes in
        assert_eq!(webkit_url("apexfile://localhost/a/b.rs"), "apexfile://localhost/a/b.rs");
        assert_eq!(webkit_url("apexfile://localhost.apex-host/a/b.rs"), "apexfile://localhost/a/b.rs");
        // a compiler's place: the file, at its line
        assert_eq!(host_file("apexfile://localhost/data/x/runtime.rs:64"), Some(("/data/x/runtime.rs".to_string(), Some(64))));
        assert_eq!(host_file("apexfile://localhost/a/b.rs:12:5"), Some(("/a/b.rs".to_string(), Some(12))));
        assert_eq!(host_file("apexfile://localhost.apex-host/a/b.rs:3"), Some(("/a/b.rs".to_string(), Some(3))));
        assert_eq!(host_file("file:///a/b.rs"), Some(("/a/b.rs".to_string(), None)));
        // file:// in a page's links and sources is apex's scheme; in its
        // text it is left be, and another host's is not the host's
        let page = r#"<a href="file:///a/b.rs:3">x</a> <img src='file://localhost/i.png'> <p style="background:url(file:///bg.png)">file:///shown/in/text</p> <a href="file://other/x">y</a>"#;
        assert_eq!(
            file_to_apexfile(page),
            r#"<a href="apexfile://localhost/a/b.rs:3">x</a> <img src='apexfile://localhost/i.png'> <p style="background:url(apexfile://localhost/bg.png)">file:///shown/in/text</p> <a href="file://other/x">y</a>"#
        );
        // source opens as a file; a page, an image, a PDF as themselves
        assert!(!shown_as_page("/a/b.rs") && shown_as_page("/a/b.html") && shown_as_page("/a/c.PNG"));
    }
}

/// Those to tell when the pointer comes onto a page or leaves one.
static CROSSINGS: Mutex<Vec<futures::channel::mpsc::UnboundedSender<()>>> = Mutex::new(Vec::new());

/// Told each time the pointer comes onto a page, leaves one, or goes
/// from one to another: a page keeps the pointer's moves to itself, so
/// gpui hears nothing of them, and the keys and the ring that follow the
/// pointer would otherwise wait for a tick to find it gone (`hit`, which
/// looks at the app's mouse events as they come). Never ends.
pub fn crossings() -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    CROSSINGS.lock().unwrap().push(tx);
    rx
}

/// The pointer has crossed a page's edge: those listening are told (and
/// those gone, forgotten).
#[cfg(target_os = "macos")]
fn crossed() {
    CROSSINGS.lock().unwrap().retain(|tx| tx.unbounded_send(()).is_ok());
}

/// A page a view has been to, or could go on to (`Webs::history`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Past {
    pub title: String,
    pub url: String,
    /// How far from the page shown: none for it, behind it when negative.
    pub rel: i64,
}

/// A load that failed, heard. `wry` (0.56) answers WebKit's navigation
/// delegate for a page that commits and one that finishes, and has no
/// word for one that fails: a page that could not be reached pulsed for
/// half a minute and then showed nothing. WebKit says it failed to the
/// same delegate (`webView:didFailProvisionalNavigation:withError:`
/// before anything of the page has come, `webView:didFailNavigation:
/// withError:` after), so those two are added to the class of the
/// delegate wry made, once, and the delegate set again on each view:
/// WebKit asks a delegate what it answers when it is set, and one that
/// learned a method later is not asked again.
#[cfg(target_os = "macos")]
mod fail {
    use std::collections::HashMap;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;

    use objc::runtime::{class_addMethod, object_getClass, Imp, Object, Sel};
    use objc::{msg_send, sel, sel_impl};

    use super::{Failure, WebEvent, Wake};
    use apex_core::FaceRef;

    /// Whom to tell of each view's failures, by the view.
    type Told = (FaceRef, Sender<(FaceRef, WebEvent)>, Option<Wake>);
    static HEARD: Mutex<Option<HashMap<usize, Told>>> = Mutex::new(None);

    /// Failures of `view`'s loads are told to window `w` from now on.
    pub fn hear(view: *mut Object, w: FaceRef, tx: Sender<(FaceRef, WebEvent)>, wake: Option<Wake>) {
        // SAFETY: the WKWebView just made, on the main thread; its
        // delegate is wry's, alive while the view is. The methods have
        // the delegate protocol's own signature (three objects, nothing
        // returned); adding one a class already has does nothing.
        unsafe {
            let delegate: *mut Object = msg_send![view, navigationDelegate];
            if delegate.is_null() {
                return;
            }
            let class = object_getClass(delegate) as *mut objc::runtime::Class;
            let types = b"v@:@@@\0".as_ptr() as *const std::os::raw::c_char;
            let before: Imp = std::mem::transmute(provisional as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut Object));
            let after: Imp = std::mem::transmute(committed as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut Object));
            class_addMethod(class, sel!(webView:didFailProvisionalNavigation:withError:), before, types);
            class_addMethod(class, sel!(webView:didFailNavigation:withError:), after, types);
            let _: () = msg_send![view, setNavigationDelegate: delegate];
        }
        HEARD.lock().unwrap().get_or_insert_with(HashMap::new).insert(view as usize, (w, tx, wake));
    }

    /// `view` is going.
    pub fn forget(view: *mut Object) {
        if let Some(m) = HEARD.lock().unwrap().as_mut() {
            m.remove(&(view as usize));
        }
    }

    /// An NSString's text; nothing for nil.
    unsafe fn text(s: *mut Object) -> String {
        if s.is_null() {
            return String::new();
        }
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        if p.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }

    fn tell(view: *mut Object, event: impl FnOnce() -> Option<WebEvent>) {
        let told = HEARD.lock().unwrap().as_ref().and_then(|m| m.get(&(view as usize)).map(|(w, tx, wake)| (*w, tx.clone(), wake.clone())));
        let Some((w, tx, wake)) = told else { return };
        if let Some(ev) = event() {
            let _ = tx.send((w, ev));
            if let Some(k) = &wake {
                k();
            }
        }
    }

    /// Nothing of the page came: the window says why (`Failure`).
    extern "C" fn provisional(_this: &Object, _cmd: Sel, view: *mut Object, _navigation: *mut Object, error: *mut Object) {
        if view.is_null() || error.is_null() {
            return;
        }
        tell(view, || {
            // SAFETY: WebKit's error and view, on the main thread; each
            // object asked is checked for nil first
            unsafe {
                let domain: *mut Object = msg_send![error, domain];
                let code: isize = msg_send![error, code];
                let said: *mut Object = msg_send![error, localizedDescription];
                let why = super::failure(&text(domain), code as i64, &text(said))?;
                // the address that failed (NSURLErrorFailingURLErrorKey),
                // which the view itself never took
                let info: *mut Object = msg_send![error, userInfo];
                let key: *mut Object = msg_send![objc::class!(NSString), stringWithUTF8String: b"NSErrorFailingURLKey\0".as_ptr()];
                let url: *mut Object = if info.is_null() { info } else { msg_send![info, objectForKey: key] };
                let is_url: bool = if url.is_null() { false } else { msg_send![url, isKindOfClass: objc::class!(NSURL)] };
                let addr: *mut Object = if is_url { msg_send![url, absoluteString] } else { std::ptr::null_mut() };
                let here: *mut Object = msg_send![view, URL];
                Some(WebEvent::Failed(Failure { url: super::apex_url(&text(addr)), why, over: !here.is_null() }))
            }
        });
    }

    /// The page came in part and then failed: what came stays, and it is
    /// no longer loading.
    extern "C" fn committed(_this: &Object, _cmd: Sel, view: *mut Object, _navigation: *mut Object, _error: *mut Object) {
        if !view.is_null() {
            tell(view, || Some(WebEvent::Loading(false)));
        }
    }
}

/// A page's holes to the pointer: AppKit gives a click to the view under
/// it, and a page's view lies over gpui's whatever is drawn in its holes
/// (they are its layer's mask, drawing only). So the app's mouse events
/// are looked at before AppKit sends them on (a local monitor): a press
/// or a wheel in one of a page's holes goes to gpui's view, the page's
/// parent, and so does what follows a press until its button is up -- a
/// toast, a menu, a page's outline over a page takes its own clicks.
#[cfg(target_os = "macos")]
pub(crate) mod hit {
    use std::collections::HashMap;
    use std::sync::{Mutex, Once};

    use objc::runtime::{Object, Sel};
    use objc::{class, msg_send, sel, sel_impl};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct P {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct R {
        origin: P,
        size: P,
    }

    /// Each page's view (retained while it is here) and its holes, in its
    /// own coordinates from its top left.
    static HOLES: Mutex<Option<HashMap<usize, Vec<[f64; 4]>>>> = Mutex::new(None);
    /// The view a press in a hole went to, which has the events after it
    /// until its button is up.
    static PRESSED: Mutex<Option<usize>> = Mutex::new(None);
    static WATCHING: Once = Once::new();
    /// The page's view the pointer was last seen over (0: none), by the
    /// moves that come by (`moved`).
    static OVER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// Page view `view`'s holes now (none: its events all its own).
    pub fn set(view: *mut Object, holes: Vec<[f64; 4]>) {
        watch();
        let mut m = HOLES.lock().unwrap();
        let m = m.get_or_insert_with(HashMap::new);
        let key = view as usize;
        // SAFETY: retained while it is a key here, released when it is not
        unsafe {
            if holes.is_empty() {
                if m.remove(&key).is_some() {
                    let _: () = msg_send![view, release];
                }
            } else if m.insert(key, holes).is_none() {
                let _: () = msg_send![view, retain];
            }
        }
    }

    /// Page view `view` is going: its holes with it.
    pub fn forget(view: *mut Object) {
        set(view, Vec::new());
    }

    /// Native views whose B2 and B3 are apex's, not their own (a PDF's:
    /// `pdf.rs`): a press of either over one goes to gpui's view under it.
    static OWN: Mutex<Option<std::collections::HashSet<usize>>> = Mutex::new(None);

    /// View `view`'s B2 and B3 apex's (`on`), or its own again.
    pub fn own(view: *mut Object, on: bool) {
        watch();
        let mut m = OWN.lock().unwrap();
        let m = m.get_or_insert_with(Default::default);
        if on {
            m.insert(view as usize);
        } else {
            m.remove(&(view as usize));
        }
    }

    /// gpui's view under the view a B2 or B3 press `e` is over, when
    /// that is one whose presses are apex's (`own`).
    fn owned(e: *mut Object) -> Option<usize> {
        let m = OWN.lock().unwrap();
        let own = m.as_ref().filter(|m| !m.is_empty())?;
        // SAFETY: plain AppKit queries on the event's own window, main thread
        unsafe {
            let win: *mut Object = msg_send![e, window];
            if win.is_null() {
                return None;
            }
            let content: *mut Object = msg_send![win, contentView];
            let at: P = msg_send![e, locationInWindow];
            let mut v: *mut Object = msg_send![content, hitTest: at];
            while !v.is_null() && v != content {
                if own.contains(&(v as usize)) {
                    let sup: *mut Object = msg_send![v, superview];
                    return (!sup.is_null()).then_some(sup as usize);
                }
                v = msg_send![v, superview];
            }
        }
        None
    }

    /// The app's mouse events looked at before they are sent on.
    pub fn watch() {
        WATCHING.call_once(|| {
            // presses, releases and drags of each button, the wheel, and
            // the pointer's moves (which are only looked at, `moved`)
            const TYPES: [u64; 11] = [1, 2, 3, 4, 5, 6, 7, 22, 25, 26, 27];
            let mask: u64 = TYPES.iter().map(|t| 1u64 << t).sum();
            let block = block2::RcBlock::new(|e: *mut std::ffi::c_void| -> *mut std::ffi::c_void { route(e as *mut Object) as *mut std::ffi::c_void });
            // SAFETY: AppKit on the main thread; the monitor and its block
            // are kept for the life of the app
            unsafe {
                let handler = &*block as *const _ as *const std::ffi::c_void;
                let monitor: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask handler: handler];
                let _: *mut Object = msg_send![monitor, retain];
            }
            std::mem::forget(block);
        });
    }

    /// Mouse event `e` sent on as AppKit would, or to gpui's view instead
    /// (and nothing sent on) when it is in a hole, or follows a press that
    /// was.
    fn route(e: *mut Object) -> *mut Object {
        // SAFETY: AppKit's event, on the main thread
        let t: u64 = unsafe { msg_send![e, type] };
        if t == 5 {
            moved(e);
            return e;
        }
        let to = match t {
            3 | 25 => in_hole(e).or_else(|| owned(e)),
            1 | 22 => in_hole(e),
            _ => *PRESSED.lock().unwrap(),
        };
        let Some(to) = to else { return e };
        match t {
            1 | 3 | 25 => *PRESSED.lock().unwrap() = Some(to),
            2 | 4 | 26 => *PRESSED.lock().unwrap() = None,
            _ => {}
        }
        let sel: Sel = match t {
            1 => sel!(mouseDown:),
            2 => sel!(mouseUp:),
            3 => sel!(rightMouseDown:),
            4 => sel!(rightMouseUp:),
            6 => sel!(mouseDragged:),
            7 => sel!(rightMouseDragged:),
            22 => sel!(scrollWheel:),
            25 => sel!(otherMouseDown:),
            26 => sel!(otherMouseUp:),
            _ => sel!(otherMouseDragged:),
        };
        // SAFETY: gpui's view, alive while a page in it is; the locks are
        // let go first, since gpui may cut the holes again as it answers
        unsafe {
            let _: *mut Object = msg_send![to as *mut Object, performSelector: sel withObject: e];
        }
        std::ptr::null_mut()
    }

    /// The pointer has moved (`e`, sent on untouched): when the page it
    /// is over is not the one it was over -- onto a page, off one, from
    /// one to the next -- those following the pointer are told
    /// (`crossings`), who then look for themselves. Which view that is,
    /// AppKit says: the one a click there would go to, a page's when it or
    /// what holds it is a web view.
    fn moved(e: *mut Object) {
        // SAFETY: plain AppKit queries on the event's own window, on the
        // main thread
        let over = unsafe {
            let win: *mut Object = msg_send![e, window];
            let content: *mut Object = if win.is_null() { win } else { msg_send![win, contentView] };
            let mut page = std::ptr::null_mut::<Object>();
            if !content.is_null() {
                // (hitTest: takes its point as the view's superview has
                // it: the window's own, for its content view)
                let at: P = msg_send![e, locationInWindow];
                let mut v: *mut Object = msg_send![content, hitTest: at];
                while !v.is_null() && v != content {
                    let web: bool = msg_send![v, isKindOfClass: class!(WKWebView)];
                    // (or a native view whose window the pointer is on
                    // as it is on a page's: a PDF's, `own`)
                    if web || OWN.lock().unwrap().as_ref().is_some_and(|m| m.contains(&(v as usize))) {
                        page = v;
                        break;
                    }
                    v = msg_send![v, superview];
                }
            }
            page as usize
        };
        if OVER.swap(over, std::sync::atomic::Ordering::Relaxed) != over {
            super::crossed();
        }
    }

    /// The view beneath the page whose hole `e` is in, if it is in one.
    fn in_hole(e: *mut Object) -> Option<usize> {
        let m = HOLES.lock().unwrap();
        // SAFETY: plain AppKit geometry on retained views, main thread
        unsafe {
            let win: *mut Object = msg_send![e, window];
            let at: P = msg_send![e, locationInWindow];
            for (&key, holes) in m.as_ref()? {
                let view = key as *mut Object;
                let w: *mut Object = msg_send![view, window];
                let hidden: bool = msg_send![view, isHiddenOrHasHiddenAncestor];
                if win.is_null() || w != win || hidden {
                    continue;
                }
                let nil: *mut Object = std::ptr::null_mut();
                let local: P = msg_send![view, convertPoint: at fromView: nil];
                let flipped: bool = msg_send![view, isFlipped];
                let b: R = msg_send![view, bounds];
                let (x, y) = (local.x, if flipped { local.y } else { b.size.y - local.y });
                if holes.iter().any(|h| x >= h[0] && x < h[0] + h[2] && y >= h[1] && y < h[1] + h[3]) {
                    let sup: *mut Object = msg_send![view, superview];
                    return (!sup.is_null()).then_some(sup as usize);
                }
            }
        }
        None
    }
}
