"""The signs of mathematics and logic, drawn for all three faces.

Go has few of them (`→ ≠ ≤ ≥ ∪ ∩ ¬`), each on a line of its own, and for
the rest the system finds another font: Menlo's beside the mono, beside
the serif a lighter one with smaller signs. These are one family, and the
face's: a stroke is as heavy as its equals sign's, their middle is the
line its plus is on, and a sign is as wide as those are. What encloses is
its bracket's height and stands where its bracket does.

Run by `build.py`, on a font whose own signs are in place. All of it is
per 1000 of the em, and upright: what leans is slanted at the end.
"""

import math

import build as B

# How high a sign is over its line and under it: as a small letter is, or
# a little over. A set's and a quantifier's are told from a letter by it
# (`∪`, where Go's is a capital U), and by having no serif or stress.
HALF = 292
# A sign's stroke to the equals sign's; and to it, of one lying aslant.
WEIGHT, ASLANT = 0.97, 1.06
# A sign's width to the equals sign's: a set, a wedge, a turnstile.
SET, WEDGE, TURNSTILE = 0.86, 0.94, 0.84
# Its sides to the equals sign's, where it is in no cell.
SIDE = 0.80
# Angle brackets are told from a parenthesis by how deep they are, and
# from < and > by their height: how deep, in a text and in a cell, and
# their weight to a stem's, in either weight.
DEEP, DEEP_CELL, ANGLED = 205, 225, {False: 0.84, True: 0.72}
# A letter's doubled stroke (ℕ): its lines' weight to a stem's, and the
# ground between the two, in either weight; and its single strokes'.
DOUBLED, BETWEEN, LIGHT = {False: 0.62, True: 0.50}, {False: 82, True: 84}, {False: 0.80, True: 0.64}
# A quantifier's diagonals to a stem: an A's counter, turned over, is the
# smaller for its bar being in it, and a bold one's closes.
TURNED = {False: 0.94, True: 0.76}
# A double bracket's: what its stems are to a bracket's, and between them.
PAIR, PAIRED = {False: 0.84, True: 0.66}, {False: 78, True: 76}
# An arrow: how long in a text (in a cell, its signs' width and a little
# more), how high its head is to either side, and how far back; a double
# one's lines from its middle, and its head.
LONG, HEAD, BACK, APART, DOUBLE = 800, 190, 176, 78, 226
# What leans in an italic: what encloses, as ( does, and what stands
# among = and <. The rest are upright there, as in a book.
LEANS = "≠≤≥⟨⟩⌈⌉⌊⌋⟦⟧"
# Signs a face has, that are put on the line: where a dot stands between
# two words it was as high as it is between two figures.
ON_LINE = "·•◦¬"


def bar(x0, y0, x1, y1):
    return [(x0, y0, 1), (x0, y1, 1), (x1, y1, 1), (x1, y0, 1)]


def aslant(x0, y0, x1, y1, t):
    """A stroke `t` heavy up from (x0, y0) to (x1, y1), its ends level."""
    h = t / 2 * math.hypot(x1 - x0, y1 - y0) / (y1 - y0)
    return [(x0 - h, y0, 1), (x1 - h, y1, 1), (x1 + h, y1, 1), (x0 + h, y0, 1)]


def band(x, y, r, t, a, b):
    """The points of a part of a ring, clockwise from `a` to `b` outside,
    and back within."""
    at = lambda r: (x + r * math.cos(math.radians(a)), y + r * math.sin(math.radians(a)), 1)
    return [at(r)] + B.arc(x, y, r, a, b), ([at(r - t)] + B.arc(x, y, r - t, a, b))[::-1]


def ring(x, y, r, t):
    return [B.arc(x, y, r, 0, -360), B.arc(x, y, r - t, 0, -360)[::-1]]


def mirror(cs):
    return [[(-x, y, f) for x, y, f in c][::-1] for c in cs]


def over(cs, line):
    """Turned upside down about `line`."""
    return [[(x, 2 * line - y, f) for x, y, f in c][::-1] for c in cs]


def wedge(wide, foot, top, t):
    """`∧`, its feet level."""
    a = math.atan2(wide / 2, top - foot)
    leg, within = t / math.cos(a), top - t / math.sin(a)
    return [(0, foot, 1), (wide / 2, top, 1), (wide, foot, 1), (wide - leg, foot, 1), (wide / 2, within, 1), (leg, foot, 1)]


def less(wide, foot, top, t):
    """`<`, its ends upright and its point blunt, as the face's is."""
    mid, v = (foot + top) / 2, t
    for _ in range(8):
        v = t * math.hypot(wide, top - mid - v / 2) / wide
    within = v / 2 * wide / (top - mid - v / 2)
    return [(0, mid + v / 2, 1), (wide, top, 1), (wide, top - v, 1), (within, mid, 1), (wide, foot + v, 1), (wide, foot, 1), (0, mid - v / 2, 1)]


def cup(wide, foot, top, t):
    """`∪`."""
    r = wide / 2
    out, within = band(r, foot + r, r, t, 0, -180)
    return [(0, top, 1), (t, top, 1)] + within + [(wide - t, top, 1), (wide, top, 1)] + out


def open_right(wide, foot, top, t):
    """`⊂`: a cup on its side."""
    return [(y, top - x, f) for x, y, f in cup(top - foot, 0, wide, t)]


def head(tip, line, high, back, t):
    """An arrow's head, open, its point at `tip`."""
    l = math.hypot(high, back)
    x, in_, up = tip - back, t * high / l, t * back / l  # its ends cut square
    return [
        (x - in_, line + high - up, 1), (x, line + high, 1), (tip, line, 1),
        (x, line - high, 1), (x - in_, line - high + up, 1), (tip - t * l / high, line, 1),
    ]


def angle(deep, foot, top, t):
    """`⟨`, its ends level."""
    mid = (foot + top) / 2
    h = t * math.hypot(deep, top - mid) / (top - mid)
    return [(0, mid, 1), (deep, top, 1), (deep + h, top, 1), (h, mid, 1), (deep + h, foot, 1), (deep, foot, 1)]


def doubled(wide, top, t, stem, line, between, light):
    """ℕ, ℤ and ℝ: a letter's first stroke is two lines, closed at its
    ends, and the rest of it one."""
    d = 2 * line + between
    n = [bar(0, 0, line, top), bar(d - line, 0, d, top), bar(0, 0, d, line), bar(0, top - line, d, top)]
    r = (top * 0.56) / 2
    out, within = band(wide * 0.94 - r, top - r, r, t, 90, -90)
    bowl = [(d - line, top, 1)] + out + [(d - line, top - 2 * r, 1), (d - line, top - 2 * r + t, 1)] + within + [(d - line, top - t, 1)]
    leg = stem * light * 1.25
    h = leg / 2 * 1.2
    r_ = n + [bowl, [(wide * 0.50 - h, top - 2 * r + t / 2, 1), (wide * 0.50 + h, top - 2 * r + t / 2, 1), (wide, 0, 1), (wide - 2 * h, 0, 1)]]
    # an N's diagonal is from its inner line's head to its last stem's foot
    s = stem * light
    x0, x1 = d - line, wide
    a = math.atan2(x1 - x0, top)
    g = s / math.cos(a)
    n_ = n + [[(x0, top, 1), (x0 + g, top, 1), (x1, 0, 1), (x1 - g, 0, 1)], bar(wide - s, 0, wide, top)]
    # a Z's is two, from bar to bar
    a = math.atan2(wide - d, top - 2 * t)
    g = line / math.cos(a)
    z = [bar(0, 0, wide, t), bar(0, top - t, wide, top)]
    for x in (0, d * 1.06 / math.cos(a) - g):
        far = wide - d * 1.06 / math.cos(a) + x
        z.append([(x, t / 2, 1), (x, t, 1), (far, top - t, 1), (far, top - t / 2, 1), (far + g, top - t / 2, 1), (far + g, top - t, 1), (x + g, t, 1), (x + g, t / 2, 1)])
    return {"ℕ": n_, "ℤ": z, "ℝ": r_}


def drawn(font, bold, lean, cell=None):
    """The signs by character, each an outline and its advance (in the
    font's units), by the face's own. `lean`: an italic's slant."""
    u = font["head"].unitsPerEm / 1000
    cmap, glyf, hmtx = font.getBestCmap(), font["glyf"], font["hmtx"]
    pivot = font["OS/2"].sxHeight / 2 / u  # what `build.slant` slants about
    adv = lambda ch: hmtx[cmap[ord(ch)]][0] / u

    def was(ch):
        return [[((x / u) - (y / u - pivot) * lean, y / u, f) for x, y, f in c] for c in B.contours(glyf[cmap[ord(ch)]])]

    def across(cs):
        ys = [y for c in cs for _, y, _ in c]
        return min(ys), max(ys)

    foot, top = across(was("+"))
    line = (foot + top) / 2
    equals = was("=")
    lo, hi = B.extent(equals)
    wide, side = hi - lo, lo * SIDE
    low, high = across(equals[:1])
    t = (high - low) * WEIGHT
    heavy = t * ASLANT
    cap = across(was("H"))[1]
    stem = B.stem(was("H"), cap / 4)
    d, e = line - HALF, line + HALF
    half = min(HALF, (cell or 9999) / 2 - 36)  # a round one's

    out = {}
    # sets, and what is in one
    w = wide * SET
    into = open_right(w, d, e, t)
    out["∪"], out["⊂"], out["∈"] = [cup(w, d, e, t)], [into], [into, bar(t / 2, line - t / 2, w, line + t / 2)]
    out["∩"] = over(out["∪"], line)
    out["∉"] = out["∈"] + [aslant(w * 0.36, d - 74, w * 0.72, e + 74, t * 0.94)]
    gap = t * 1.35
    out["⊆"] = [open_right(w, d + gap, e + 24, t), bar(0, d - 24 - t * 0.4, w, d - 24 + t * 0.6)]
    for a, b in ("⊂⊃", "∈∋", "⊆⊇"):
        out[b] = mirror(out[a])
    r = half * 0.88
    out["∅"] = ring(0, line, r, t) + [aslant(-r * 0.80, line - r * 1.30, r * 0.80, line + r * 1.30, t * 0.92)]
    # logic
    out["∧"] = [wedge(wide * WEDGE, d, e, heavy)]
    out["∨"] = over(out["∧"], line)
    v = wide * TURNSTILE
    s = t * 1.08
    out["⊢"] = [bar(0, d, s, e), bar(s / 2, line - t / 2, v, line + t / 2)]
    out["⊨"] = [bar(0, d, s, e)] + [bar(s / 2, y - t / 2, v, y + t / 2) for y in (line - 84, line + 84)]
    out["⊤"] = [bar(0, e - t, wide * 0.92, e), bar(wide * 0.46 - s / 2, d, wide * 0.46 + s / 2, e - t / 2)]
    out["⊥"] = over(out["⊤"], line)
    # the quantifiers, as high as the capitals they are turned from
    a = wide * 1.02 if cell else cap * 0.84
    k = stem * TURNED[bold]
    (turned,) = over([wedge(a, 0, cap, k)], cap / 2)
    y = cap * 0.66
    reach = a / 2 * y / cap - k * 0.5
    out["∀"] = [turned, bar(a / 2 - reach, y - t / 2, a / 2 + reach, y + t / 2)]
    b = wide * 0.80 if cell else cap * 0.60
    out["∃"] = [bar(b - stem * 0.96, 0, b, cap), bar(0, 0, b - stem / 2, t), bar(0, cap - t, b - stem / 2, cap), bar(b * 0.08, cap / 2 - t / 2, b - stem / 2, cap / 2 + t / 2)]
    nabla = a * 1.02
    i = math.atan2(nabla / 2, cap)
    # (its inner edges are the stroke in from the outer ones)
    y0, y1 = k / math.sin(i), cap - t
    run = (y1 - y0) * math.tan(i)
    out["∇"] = [[(0, cap, 1), (nabla, cap, 1), (nabla / 2, 0, 1)], [(nabla / 2 - run, y1, 1), (nabla / 2, y0, 1), (nabla / 2 + run, y1, 1)]]
    # operators
    r, n = half * 0.98, t * 0.92
    out["⊕"] = ring(0, line, r, n) + [bar(-r + n / 2, line - n / 2, r - n / 2, line + n / 2), bar(-n / 2, line - r + n / 2, n / 2, line + r - n / 2)]
    q = (r - n / 2) * math.sqrt(0.5)
    rising = aslant(-q, line - q, q, line + q, n)
    out["⊗"] = ring(0, line, r, n) + [rising] + mirror([rising])
    out["∘"] = ring(0, line, 66 + t * 0.88, t * 0.88)
    # relations: the equals sign struck through, and a < with a bar of it
    out["≠"] = [bar(0, y0, wide, y1) for y0, y1 in (across([c]) for c in equals)] + [aslant(wide * 0.30, line - 258, wide * 0.70, line + 258, t * 0.94)]
    out["≤"] = [less(wide, line - 270 + t * 2.2, line + 284, t), bar(0, line - 284, wide, line - 284 + t)]
    out["≥"] = mirror(out["≤"])
    # arrows
    long = cell - 60 if cell else LONG
    size = 0.94 if cell else 1
    tip = head(long, line, HEAD * size, BACK * size, t)
    shaft = bar(0, line - t / 2, long - t, line + t / 2)
    out["→"] = [shaft, tip]
    out["↦"] = [shaft, tip, bar(0, line - HEAD * size * 0.86, t, line + HEAD * size * 0.86)]
    # (two heads in a cell are shallower, or they close on each other)
    near = 0.72 if cell else 1
    tip = head(long, line, HEAD * size, BACK * size * near, t)
    tail = mirror([tip])[0]
    out["↔"] = [bar(t, line - t / 2, long - t, line + t / 2), tip, [(x + long, y, f) for x, y, f in tail]]
    n = t * 0.92
    big, back = DOUBLE * size, BACK * size * 1.22
    for ch, back in (("⇒", back), ("⇔", back * (0.56 if cell else 1))):
        # its lines end within the head's stroke, cut as it leans
        ends = lambda y: long - abs(y - line) * back / big - n * math.hypot(big, back) / big / 2
        begins = (lambda y: long - ends(y)) if ch == "⇔" else (lambda y: 0)
        tip = head(long, line, big, back, n)
        tail = [(x + long, y, f) for x, y, f in mirror([tip])[0]]
        out[ch] = [[(begins(a), a, 1), (begins(b), b, 1), (ends(b), b, 1), (ends(a), a, 1)] for a, b in ((y - n / 2, y + n / 2) for y in (line - APART, line + APART))] + [tip] + ([tail] if ch == "⇔" else [])
    for a, b in ("→←", "⇒⇐"):
        out[b] = mirror(out[a])
    # up and down, where Go's are
    for ch, way in (("↑", 1), ("↓", -1), ("↕", 0)):
        f0, t0 = across(was(ch))
        n = t0 - f0
        up = [bar(t if way == 0 else 0, -t / 2, n - t, t / 2), head(n, 0, HEAD * size, BACK * size, t)]
        if way == 0:
            up.append([(x + n, y, f) for x, y, f in mirror([head(n, 0, HEAD * size, BACK * size, t)])[0]])
        cs = [[(-y, x + f0, f) for x, y, f in c] for c in up]
        out[ch] = cs if way >= 0 else over(cs, (f0 + t0) / 2)
    out.update(doubled(wide * 0.98 if cell else cap * 0.78, cap, t, stem, stem * DOUBLED[bold], BETWEEN[bold], LIGHT[bold]))

    placed = {}
    for ch, cs in out.items():
        lo, hi = B.extent(cs)
        # (an arrow has the room Go's has)
        room = cell or (500 if ch in "↑↓↕" else 1000 if ch in "→←↔↦⇒⇐⇔" else (hi - lo) + 2 * (side if ch not in "ℕℤℝ" else 62))
        placed[ch] = (B.moved(cs, (room - hi - lo) / 2), room)

    # what encloses: by the face's bracket, in its place
    bracket, room = was("["), adv("[")
    (f0, t0), (x0, x2) = across(bracket), B.extent(bracket)
    x1 = min(x for c in bracket for x, _, _ in c if x > x0 + 20)
    across_ = min(y for c in bracket for _, y, _ in c if y > f0 + 10) - f0
    post = bar(x0, f0, x1, t0)
    low, high = bar(x0, f0, x2 + 14, f0 + across_), bar(x0, t0 - across_, x2 + 14, t0)
    m, gap = (x1 - x0) * PAIR[bold], PAIRED[bold]
    far = x0 + 2 * m + gap
    toes = far + (x2 - x1) * 0.72
    white = [bar(x0, f0, x0 + m, t0), bar(far - m, f0, far, t0), bar(x0, f0, toes, f0 + across_), bar(x0, t0 - across_, toes, t0)]
    point = angle(DEEP_CELL if cell else DEEP, f0, t0, stem * ANGLED[bold])
    n = B.extent([point])[1]
    sides = (54, 34)
    for left, right, cs, wide_ in (
        ("⌈", "⌉", [post, high], room + 14), ("⌊", "⌋", [post, low], room + 14),
        ("⟦", "⟧", white, room + toes - x2), ("⟨", "⟩", B.moved([point], sides[0]), n + sum(sides)),
    ):
        if cell:
            lo, hi = B.extent(cs)
            # a little to the side of what it is around, as a bracket is
            cs, wide_ = B.moved(cs, (cell - hi - lo) / 2), cell
        placed[left] = (cs, wide_)
        placed[right] = (B.moved(mirror(cs), wide_), wide_)

    by = lambda ch, cs: [[((x + (y - pivot) * lean * (ch in LEANS)) * u, y * u, f) for x, y, f in c] for c in cs]
    out = {ch: (by(ch, cs), round(room * u)) for ch, (cs, room) in placed.items()}
    # and what the face has, put on the line as it is
    for ch in ON_LINE:
        cs = B.contours(glyf[cmap[ord(ch)]])
        up = line * u - sum(across(cs)) / 2
        out[ch] = ([[(x + up * lean, y + up, f) for x, y, f in c] for c in cs], hmtx[cmap[ord(ch)]][0])
    out["⋅"] = out["·"]
    return out
