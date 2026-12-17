# Vendored assets

- `SymbolsNerdFontMono-Regular.ttf`: [Nerd Fonts](https://www.nerdfonts.com)
  3.5.1, the symbols-only font from that release's
  `NerdFontsSymbolsOnly.tar.xz`, unchanged. MIT licence. It carries the
  private-use glyphs programs mean when they print an icon -- `exa
  --icons`, a shell prompt's powerline arrows -- which no font macOS
  ships has. apex registers it with CoreText for its own process at
  launch (`text_element::install_symbols`) and names it as the fallback
  behind its own fonts, so an icon draws whether or not the user has
  installed a patched font. Its SHA-256 is
  `fe471e538392f51910faab985fa8e192a39dd3426125edd15b71b3680df0e749`.

  To update: take the `.ttf` out of the release's
  `NerdFontsSymbolsOnly` archive and change the version and hash here.

- `mermaid.min.js.gz`: [Mermaid](https://mermaid.js.org) 12.0.0,
  `dist/mermaid.min.js` from the npm package, gzipped (`gzip -9 -n`).
  MIT licence. Previews draw ```` ```mermaid ```` blocks with it; the
  client decompresses it once and gives it to a page that has such a
  block (`web.rs`). The uncompressed file's SHA-256 is
  `28fca7ae6ebc7ed7bb63bde63136a74bfef14f296a57e403657eeb8b32836073`.

  To update: fetch `https://cdn.jsdelivr.net/npm/mermaid@VERSION/dist/mermaid.min.js`,
  gzip it as above, and change the version and hash here.

- `fonts/`: faces for Settings ▸ Fonts' sets (`fonts.rs`), but for
  `apex/` copied unchanged from Manifold's `Frameworks/`, which fetches them
  (`scripts/fetch-fonts.sh` there):
  - `go/`: [Go](https://go.dev/blog/go-fonts) and Go Mono,
    golang/image v0.46.0 `font/gofont/ttfs`, regular, bold and their
    italics. BSD licence (`go/LICENSE`).
  - `mona/`: [Mona Sans](https://github.com/github/mona-sans) v2.0.27,
    the static OTFs: Regular, Medium, Bold, Italic, BoldItalic. SIL Open
    Font License 1.1 (`mona/OFL.txt`).
  - `monaspace/`: [Monaspace](https://github.com/githubnext/monaspace)
    v1.400's statics: Xenon Regular and Bold, and Radon Italic and
    BoldItalic (Xenon's italics in pages, as Manifold's are). SIL Open
    Font License 1.1 (`monaspace/LICENSE`).

  - `apex/`: Apex Sans, Apex Serif and Apex Mono, apex's own, regular,
    bold and their italics, made by `exp/type/build.py` from the files in
    `go/`: the first Go's sans in other widths, its capitals a little
    shorter and lighter and its I and J without their bars, the second
    (`exp/type/serif.py`) Go Mono's letters at widths of their own, their
    serifs shorter, the third (`exp/type/mono.py`) Go Mono without its
    serifs, in a narrower cell, with boxes and blocks of its own, its
    asterisk on the line its plus is on; the
    sans's italics are cursive (`exp/type/italic.py`: arches that
    leave their stems low, one bowl to `a d g q`), and the
    serif's have a pen's turns. Their dots are round; `ss01`
    has them square, as Go's are. A colon between two figures is
    raised to the middle of their height (`calt`: `19:03`, but not
    `main.rs:12:5`), and so is the x of `0x1F`, a smaller one (not
    `10x10`'s); in the sans and the serif two signs side by side
    are nearer (`->`, `>=`, `||`: glyphs with a side less) and
    `()`, `[]`, `{}` further apart. Dashes between capitals, and
    brackets round nothing but capitals, figures and signs, are raised
    to the middle of the capitals (`calt`: `UTF-8`, `(HOME)`, but not
    `X-Forwarded-For` or `f(MAX)`; `case` raises them all), and an at
    sign, which is in the middle of small letters, is in that of a
    capital beside it (`USER@HOST`). An exclamation mark is a wedge, not
    an i upside down; a caret is as high as a capital. The signs of mathematics and
    logic, the arrows and the angle brackets are drawn for the three
    alike (`exp/type/maths.py`). The mono's italics are plain; `ss02`
    has them as a hand writes them, a pen's turns on their stems and
    cursive forms of `e f k v w x y z` (`exp/type/script.py`); the
    serif's italics have those eight as their `ss02` too.
    Under Go's BSD licence (`apex/LICENSE`), as made from it.
    Not to be edited: change the tool and run it again,
    `uv run --with fonttools exp/type/build.py
    crates/apex-client/assets/fonts/apex`.

  Only `apex/` is built in now (`fonts::FACES`); `go/` is what it is made
  from. What is built in goes to gpui at launch and to pages from
  `apexfile://localhost/.apex-font/FILE`, answered from the binary.

- `icons/`: [Pierre Computer's icons](https://github.com/pierrecomputer/icons),
  its v2 set (`beta/svg` there), the icons apex draws and no others,
  unchanged and under its names: each `IconNAME/outline-12px.svg` and
  `outline-16px.svg` -- a drawing made for 12 points and one made for
  16, not one scaled -- and the `fill-` pairs of the icons of a window's kind
  (`IconFolder`, `IconFileText`, `IconSquircleTerminal`,
  `IconTriangleBang`, `IconComment`: a window with changes not written,
  in the sidebar's rows).
  Apache License 2.0 (`icons/LICENSE`). Every icon the client draws is
  one of these (`icons.rs`, which says which stands for what): a tag's
  verbs, a window's kind, a status's state, the chevrons, the ×, the
  plus.

  `icons/apex/` holds apex's own, drawn after Pierre's where it has
  none for what apex means -- on its grid, a line of 1 at 12 points and
  1.25 at 16, its round ends and corners -- and made of its parts where
  they serve, so under the same licence: `Undo` and `Redo` (a short
  arrow with `IconArrowDownLeft`'s head, its tail turned back under
  it), `Ellipsis` (`IconCircleEllipsis`'s three dots without the
  bubble), `ChevronRight` and `ChevronLeft` (`IconChevron`, turned a quarter
  each way),
  `Highlight` (a marker over its line) and `Note` (a sheet with its
  corner turned up; filled for the `notes` lens on), a PDF's marks,
  `DelToTerm` (`IconSquircle` with `IconArrowShortLeft` in it),
  `DelToPage` (`IconFileArrow`, its arrow turned to point left) and
  `Get` (one arc round to its own head, a reload: Pierre's two arrows
  run straight and read as a swap), and `Here` and `Web` (the session's
  directory at the head of a path, and the web at the head of an
  address: a folder and a globe in outline with as little in them as
  says what they are, to stand at 10 points among letters).

  To update: copy the files again from `beta/svg/IconNAME/` of the
  library, and for one more icon add its two sizes here and a line to
  `icons::ICONS`.
