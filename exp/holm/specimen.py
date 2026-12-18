"""Holm's type specimen: one self-contained page (the faces are in it), written to specimen.html.

  python exp/holm/specimen.py [FONTDIR] [OUT]
"""
import base64, html, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
FONTS = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "..", "..", "crates", "apex-client", "assets", "fonts", "holm")
OUT = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "specimen.html")

FACES = [
    ("Holm Sans", "HolmSans", [("Regular", 400, False), ("Italic", 400, True), ("Medium", 500, False), ("MediumItalic", 500, True), ("Bold", 700, False), ("BoldItalic", 700, True)]),
    ("Holm Serif", "HolmSerif", [("Regular", 400, False), ("Italic", 400, True), ("Bold", 700, False), ("BoldItalic", 700, True)]),
    ("Holm Mono", "HolmMono", [("Regular", 400, False), ("Italic", 400, True), ("Bold", 700, False), ("BoldItalic", 700, True)]),
]
WEIGHT = {400: "Regular", 500: "Medium", 700: "Bold"}

e = html.escape


def faces_css():
    out = []
    for family, stem, styles in FACES:
        for style, weight, italic in styles:
            data = base64.b64encode(open(os.path.join(FONTS, f"{stem}-{style}.ttf"), "rb").read()).decode()
            out.append(f"@font-face{{font-family:'{family}';font-weight:{weight};font-style:{'italic' if italic else 'normal'};"
                       f"src:url(data:font/ttf;base64,{data}) format('truetype')}}")
    return "\n".join(out)


UPPER, LOWER, FIGS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz", "0123456789"
PUNCT = ". , : ; ! ? ' \" ` ‘ ’ “ ” ( ) [ ] { } < > / \\ | _ - – — + = * ^ ~ # @ $ % &"
ACCENTS = "Å Ç É Ñ Ö Ø Ş Ž å ç é ñ ö ø ş ž ß æ œ ð þ"
GREEK = "ΑΒΓΔΕΖΗΘΛΞΠΣΦΨΩ αβγδεζηθλμξπσφψω"
CYRIL = "АБВГДЖЗИКЛМФЦЧШЩЫЭЮЯ абвгджзиклмфцчшщыэюя"

PROSE = ("A holm is a small island, in a river or close to shore. The family takes Go’s letters — open counters, "
         "a calligraphic turn in the bowls — and gives them the low contrast and flared stroke ends of a pen held "
         "at a steady angle, so that the weight of a line comes from its strokes and not from thick and thin.")
CODE = """/// The store at `root`, made if it is not there.
pub fn open(root: impl Into<PathBuf>, cap: u64) -> io::Result<Store> {
    let s = Store { root: root.into(), cap, held: Default::default() };
    let n: u64 = files(&s.root).iter().map(|(_, n, _)| n).sum();
    if n >= cap || s.root != "/" { return Err(full(0x1F, n)); }
    Ok(s)   // 19:03:47  main.rs:12:5  ~/src/apex  a_b  x^2
}"""


def weights(family, styles, sample):
    rows = []
    for style, weight, italic in styles:
        label = WEIGHT[weight] + (" Italic" if italic else "")
        rows.append(f"<div class=row><span class=label>{label}</span><span style=\"font-family:'{family}';font-weight:{weight};"
                    f"font-style:{'italic' if italic else 'normal'}\">{e(sample)}</span></div>")
    return "\n".join(rows)


def family_section(family, stem, styles, word, note, text_class):
    ff = f"font-family:'{family}'"
    sizes = "".join(f"<div class=row><span class=label>{s}px</span><span style=\"{ff};font-size:{s}px;line-height:1.35\">{e(PROSE if s < 24 else PROSE[:92])}</span></div>" for s in (13, 16, 20, 28))
    return f"""
<section>
  <header><h2>{family}</h2><p class=note>{note}</p></header>
  <div class=display style="{ff}">{e(word)}</div>
  <div class=glyphs style="{ff}">{UPPER}<br>{LOWER}<br>{FIGS} {e(PUNCT)}</div>
  <div class="glyphs small" style="{ff}">{e(ACCENTS)}<br>{GREEK}<br>{CYRIL}</div>
  <h3>Styles</h3>
  <div class="rows styles">{weights(family, styles, "Hamburgefonstiv quickly, 0123456789")}</div>
  <h3>Sizes</h3>
  <div class="rows {text_class}">{sizes}</div>
</section>"""


def pair(label, text, family="Holm Sans"):
    ff = f"font-family:'{family}'"
    return (f"<div class=pair><span class=label>{label}</span>"
            f"<span class=off style=\"{ff}\">{e(text)}</span><span class=on style=\"{ff}\">{e(text)}</span></div>")


def page():
    sections = [
        family_section("Holm Sans", *FACES[0][1:], "Handgloves & Illinois", "Six styles. Go’s letters, low contrast, flared stroke ends; a plain l and a serifless I, with capitals shorter than ascenders to tell them apart. Kerned. Lucida Grande’s widths.", "sans"),
        family_section("Holm Serif", *FACES[1][1:], "Refer to the first fjord", "Four styles. A humanist slab: bracketed feet flared into the stem, beaks on arms and curved ends, and a cursive italic with exit strokes and a descending f. Kerned.", "serif"),
        family_section("Holm Mono", *FACES[2][1:], "fn main() { 0x1F }", "Four styles. Go Mono without its slabs; the bars of i j l I 1 are kept, so each is its own shape. One cell for every glyph.", "mono"),
    ]
    pairs = "\n".join([
        pair("Time, not a place in a file", "19:03:47   main.rs:12:5"),
        pair("Hexadecimal", "0x1F  0xDEADBEEF  10x10"),
        pair("Signs that belong together", "a->b  =>  !=  <=  >=  ||  <-  |x|"),
        pair("Among capitals", "UTF-8  (API)  [OK]  {ID}  USER@HOST"),
        pair("But not a call or a word", "f(MAX)  X-Forwarded-For  me@x.io"),
        pair("Serif", "ISO-8859-1 at 19:03, (RFC) 0x2A", "Holm Serif"),
    ])
    tell = "".join(f"<div><span style=\"font-family:'{f}'\">{e(t)}</span><span class=label>{f}</span></div>" for f in ("Holm Sans", "Holm Serif", "Holm Mono") for t in ("Il1| O0o {[()]} `'\" ,.;: -–—_",))
    return f"""<!DOCTYPE html>
<html lang=en><head><meta charset=utf-8><title>Holm — type specimen</title>
<meta name=viewport content="width=device-width,initial-scale=1">
<style>
{faces_css()}
:root{{--paper:#faf8f1;--ink:#22201c;--soft:#7a7468;--rule:#ddd8ca;--tint:#f1eee3;--mark:#4d6b3c}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--paper);color:var(--ink);font-family:'Holm Sans',sans-serif;font-size:15px;line-height:1.45;-webkit-font-smoothing:antialiased}}
main{{max-width:1120px;margin:0 auto;padding:56px 40px 96px}}
.hero{{border-bottom:1px solid var(--rule);padding-bottom:40px;margin-bottom:16px}}
.hero h1{{font-size:clamp(96px,19vw,220px);line-height:.9;margin:0 0 0 -.04em;font-weight:700;letter-spacing:-.01em}}
.hero .three{{display:grid;grid-template-columns:repeat(3,1fr);gap:24px;margin-top:36px;font-size:44px;line-height:1.1}}
.hero .three small{{display:block;font-family:'Holm Sans';font-size:12px;letter-spacing:.06em;text-transform:uppercase;color:var(--soft);margin-bottom:6px}}
.lede{{font-family:'Holm Serif';font-size:22px;line-height:1.45;max-width:46em;margin:32px 0 0}}
section{{padding:56px 0 8px;border-bottom:1px solid var(--rule)}}
section header{{display:grid;grid-template-columns:220px 1fr;gap:24px;align-items:baseline}}
h2{{font-size:13px;letter-spacing:.08em;text-transform:uppercase;margin:0;color:var(--mark);font-weight:700}}
h3{{font-size:12px;letter-spacing:.08em;text-transform:uppercase;color:var(--soft);font-weight:500;margin:40px 0 12px}}
.note{{margin:0;color:var(--soft);max-width:52em}}
.display{{font-size:clamp(34px,7.2vw,84px);line-height:1.05;margin:28px 0 28px -.02em;white-space:nowrap;overflow:hidden}}
.glyphs{{font-size:34px;line-height:1.35;word-break:break-all}}
.glyphs.small{{font-size:22px;color:#4a463e;margin-top:14px;word-break:normal}}
.rows .row{{display:grid;grid-template-columns:140px 1fr;gap:16px;align-items:baseline;padding:9px 0;border-top:1px solid var(--rule)}}
.styles .row span:last-child{{font-size:30px;line-height:1.2;white-space:nowrap;overflow:hidden}}
.label{{font-family:'Holm Sans';font-size:12px;color:var(--soft);font-style:normal;font-weight:400}}
.pair{{display:grid;grid-template-columns:220px 1fr 1fr;gap:16px;align-items:baseline;padding:12px 0;border-top:1px solid var(--rule);font-size:28px}}
.pair .off{{font-feature-settings:"calt" 0;color:var(--soft)}}
.pair .on{{font-feature-settings:"calt" 1}}
.heads{{display:grid;grid-template-columns:220px 1fr 1fr;gap:16px;font-size:12px;color:var(--soft);padding-bottom:6px}}
.tell div{{display:grid;grid-template-columns:1fr 140px;align-items:baseline;border-top:1px solid var(--rule);padding:10px 0;font-size:44px;white-space:nowrap;overflow:hidden}}
.tell .label{{text-align:right}}
pre{{font-family:'Holm Mono',monospace;font-size:15px;line-height:1.5;background:var(--tint);padding:20px 24px;border-radius:6px;overflow:auto;margin:0;font-feature-settings:"calt" 1}}
.use{{display:grid;grid-template-columns:1fr 1fr;gap:40px;align-items:start}}
.use article{{font-family:'Holm Serif';font-size:17px;line-height:1.55}}
.use article h4{{font-family:'Holm Serif';font-size:26px;line-height:1.2;margin:0 0 10px}}
.use article code{{font-family:'Holm Mono';font-size:.9em;background:var(--tint);padding:1px 5px;border-radius:3px}}
.ui{{border:1px solid var(--rule);border-radius:8px;overflow:hidden;font-size:13px;line-height:17px}}
.ui .bar{{background:var(--tint);padding:6px 12px;display:flex;gap:14px;color:var(--soft)}}
.ui .bar b{{color:var(--ink)}}
.ui .body{{padding:10px 12px;white-space:pre-wrap}}
footer{{padding-top:32px;color:var(--soft);font-size:13px}}
@media (max-width:760px){{main{{padding:32px 20px}}.hero .three,.use{{grid-template-columns:1fr}}section header,.pair,.heads{{grid-template-columns:1fr}}.rows .row{{grid-template-columns:1fr}}}}
</style></head><body><main>
<div class=hero>
  <h1>Holm</h1>
  <div class=three>
    <div style="font-family:'Holm Sans'"><small>Sans · 6 styles</small>Open counters</div>
    <div style="font-family:'Holm Serif'"><small>Serif · 4 styles</small>Flared slabs</div>
    <div style="font-family:'Holm Mono'"><small>Mono · 4 styles</small>{{ k: v }}</div>
  </div>
  <p class=lede>{e(PROSE)}</p>
</div>
{''.join(sections)}
<section>
  <header><h2>Telling apart</h2><p class=note>Made for technical text: the characters that are confused, and the punctuation that carries meaning in code, side by side in each family.</p></header>
  <div class=tell style="margin-top:28px">{tell}</div>
</section>
<section>
  <header><h2>Contextual signs</h2><p class=note>The <b>calt</b> feature, off and on. A colon between figures and the x of a hexadecimal number are raised; signs that make one operator close up; dashes, brackets and @ rise among capitals. <b>case</b> raises them everywhere.</p></header>
  <div class=heads style="margin-top:28px"><span></span><span>Off</span><span>On</span></div>
  {pairs}
</section>
<section>
  <header><h2>In use</h2><p class=note>The three together: prose in the serif with code in the mono, an interface in the sans.</p></header>
  <div class=use style="margin-top:28px">
    <article><h4>3.2 Shards</h4>State is partitioned into <b>shards</b>, each an independent replicated state machine with its own log and its own lease. A shard is either <i>leasable</i> (its lease moves between attachments) or <i>pinned</i>: a view is <code>(buffer id, q0, q1, origin)</code>, and <code>+Errors</code> is a buffer.</article>
    <div>
      <div class=ui><div class=bar><b>./crates/apex-blob/src/store.rs</b><span>Look</span><span>Del</span><span>Snarf</span><span>Zerox</span></div><div class=body>CHICAGO, Illinois’ illmatic neighbourhoods: 12 files, 3.4 MB
FOO%BAR, *blah->foo(); foo[{{(bar)}}] at 19:03:47</div></div>
      <pre style="margin-top:16px">{e(CODE)}</pre>
    </div>
  </div>
</section>
<footer>Holm is built from the Go fonts (Bigelow &amp; Holmes; BSD-style licence) by exp/holm/build.py. This page: exp/holm/specimen.py.</footer>
</main></body></html>
"""


if __name__ == "__main__":
    open(OUT, "w").write(page())
    print(OUT, f"{os.path.getsize(OUT) / 1e6:.1f} MB")
