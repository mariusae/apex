"""Apex Mono, made from Go Mono (Bigelow & Holmes, BSD) without its serifs.

Run by `build.py`, with Apex Sans and Apex Serif, whose heights it has.

Go Mono is a slab face. Its serifs are cut where they leave a stroke, and
the stroke run on to the line it stood on (`bare`): the slabs at the top
and the foot, the stubs at the end of an arm, the beaks of a curve. What
fills a cell stays, the bars of an i, an l, an I and a 1.

Its cell is narrower (`CELL`): at the text's 13 it is Menlo's at 12, so
the mono is the size of the text beside it and a line holds what it did.

The italic is the roman slanted, but for what a hand makes otherwise and
a plain face keeps: one storey to its a, an f that descends, and a turn
of the pen on what a cell has room beside (i j l r). Its stems end cut
flat, as the roman's do (`PLAIN`). With a pen's way into and out of every
stem, a short one, the small letters are the face's second set, with
the cursive ones (`HAND`, `script.py`).
"""

import math
import os

import build as B
import script
from fontTools.ttLib import TTFont

CELL = 1138  # of 2048
# The strokes' weight, down and across: Go Mono's, and here.
WAS = {False: (97, 60), True: (142, 84)}
NOW = {False: (93, 68), True: (134, 84)}
# A bold's letters of three strokes across, one over the other: lighter
# across, for the room between them.
OPEN, OPENED = "aes", 76
# A sign's strokes are lighter by what the stems are, by whether bold.
LESS = {False: 4, True: 0}
# How wide a brace is in the cell, in either weight (`build.brace`).
BRACE = {False: 445, True: 471}
# How long a serif is at the most, and the lines it stands on.
LONG = 200
LINES = (0, 530, 723, 771, -193)
BARRED = "iIl1σΩ\N{OHM SIGN}"  # (the Greeks stand on feet, not serifs)

# How wide a letter is, of its cell's 556 (the rest: `WIDER` of what it
# was), and how far off its middle it is put.
WIDER = 0.955
MOST = 500
WIDTH = {"m": 486, "w": 520, "M": 474, "W": 532, "A": 520, "V": 520, "v": 480, "y": 480, "x": 470, "X": 510, "Y": 510, "r": 330, "@": 500, "0": 466}
# The signs of sums are one width, with room between two of them.
SUMS, SUM = "+-=<>~^*±×÷−≠≤≥≈≡¬", 472
OFF = {"r": 22, "b": 6, "p": 6, "h": 2, "d": -6, "q": -6, "g": -6, "E": 8, "F": 14, "L": 12, "P": 8, "B": 6, "R": 8, "K": 10, "k": 8, "D": 4, "C": -2, "c": -2, "f": 4, "J": -14, "j": -18}


def line(p, q, level, across):
    """Where the line from `p` to `q` comes to `level`, a height or
    (`across`) a place along."""
    a, b = (0, 1) if across else (1, 0)
    if abs(q[a] - p[a]) < 1e-6:
        return q[0], q[1]
    t = (level - p[a]) / (q[a] - p[a])
    v = p[b] + t * (q[b] - p[b])
    return (level, v) if across else (v, level)


def bare(c, u, ch="", thick=60):
    """Outline `c` without its serifs, which are `thick`."""
    least, most = 50, thick + 15
    # a corner drawn as two points next to each other is one
    c = [p for p, q in zip(c, c[1:] + c[:1]) if not p[2] & q[2] & 1 or math.hypot(p[0] - q[0], p[1] - q[1]) > 2.5 * u]
    n = len(c)
    put, gone = {}, set()

    def at(i):
        return c[i % n]

    def turn(i):
        a, b, d = at(i - 1), at(i), at(i + 1)
        return (b[0] - a[0]) * (d[1] - b[1]) - (b[1] - a[1]) * (d[0] - b[0])

    # a yer's arm is a part of it; a tail is not a stub
    lines = (0,) if ch in "ъЪ" else LINES + ((142,) if ch == "@" else ())
    tail = ch in "дцщДЦЩ"
    for i in range(n):
        for way in (1, -1):
            # a stroke's side from p to its serif, at q, then out and to
            # its end, and back over the stroke
            p, q, r, s, back = (at(i + way * k) for k in range(5))
            out = r[0] - q[0], r[1] - q[1]
            end = s[0] - r[0], s[1] - r[1]
            slab = ch != "$" and q[2] & r[2] & s[2] & back[2] & 1 and turn(i + way) > 0
            for across in ((False,) if tail or not p[2] & 1 else (False, True)) if slab else ():  # standing on a line; at an arm's end
                a, b = (1, 0) if across else (0, 1)
                if (
                    abs(out[b]) < 3 * u and 8 * u < abs(out[a]) < LONG * u
                    and abs(end[a]) < 3 * u and least * u < abs(end[b]) < most * u
                    and (back[a] - s[a]) * out[a] < 0
                    and (across or ch == "&" or any(abs(s[1] - y * u) < 8 * u for y in lines))
                ):
                    put[(i + way) % n] = [(*line(p, q, s[b], across), 1)]
                    gone |= {(i + way * 2) % n, (i + way * 3) % n}
            # a foot that stands square on one side, its stroke leaning
            if ch in "kяЯ" and abs(p[1]) < 3 * u and abs(p[0] - q[0]) < 3 * u and least * u < q[1] - p[1] < most * u and abs(r[0] - q[0]) > 60 * u and r[1] > q[1]:
                put[i] = [(*line(r, q, p[1], False), 1)]
                gone.add((i + way) % n)
            # a beak: a curve's end, out of line with it
            p, q, r, s, t = (at(i + way * k) for k in range(5))
            if (
                p[2] & q[2] & r[2] & s[2] & 1 and not t[2] & 1 and abs(p[0] - q[0]) < 3 * u and abs(q[1] - r[1]) < 3 * u
                and least * u < abs(q[0] - r[0]) < most * u and 75 * u < abs(p[1] - q[1]) < 260 * u
                and 4 * u < abs(s[0] - r[0]) < 32 * u and (s[1] - r[1]) * (p[1] - q[1]) > 0 and 45 * u < abs(s[1] - r[1])
            ):
                # cut square across, as Go cuts a c's lower end
                far = at(i + way * 5)
                put[(i + way) % n] = [(p[0], t[1] - math.copysign(30 * u, p[1] - q[1]), 1)]
                gone |= {(i + way * 2) % n, (i + way * 3) % n}
                if far[2] & 1:
                    put[(i + way * 4) % n] = [((p[0] + far[0]) / 2, t[1], 0)]
    out = []
    for i, p in enumerate(c):
        if i in put:
            out += put[i]
        elif i not in gone:
            out.append(p)
    return tailed(out, u) if ch == "y" and abs(min(p[1] for p in out) + 193 * u) < 3 * u else out


def tailed(c, u):
    """A y whose tail is one stroke with its right arm, its left arm run
    into it: where the two met there was a step."""
    a, b, d, e = sorted((p for p in c if abs(p[1] - 530 * u) < 3 * u), key=lambda p: p[0])
    notch = max((p for p in c if -20 * u < p[1] < 200 * u), key=lambda p: p[1])
    low = min((p for p in c if -20 * u < p[1] < 30 * u), key=lambda p: p[0])
    foot = max(p for p in c if abs(p[1] + 193 * u) < 3 * u)
    lean = (e[0] - foot[0]) / (e[1] - foot[1])
    left = foot[0] - (e[0] - d[0])
    # where the tail's left side meets the left arm's
    m = (low[0] - a[0]) / (low[1] - a[1])
    y = (a[0] - m * a[1] - left + lean * foot[1]) / (lean - m)
    return [a, b, notch, d, e, foot, (left, foot[1], 1), (left + lean * (y - foot[1]), y, 1)]


def small(c, u):
    """Whether `c` is a dot, or a comma: moved, not stretched."""
    if not B.ink(c):
        return False
    xs, ys = [p[0] for p in c], [p[1] for p in c]
    return max(xs) - min(xs) < B.DOT[1] * u and max(ys) - min(ys) < 2.6 * B.DOT[1] * u


class Mono:
    """One weight's letters, let into the cell."""

    def __init__(self, font, bold):
        self.font, self.bold = font, bold
        self.u = font["head"].unitsPerEm / 1000
        self.was = [w * self.u for w in WAS[bold]]
        self.now = [w * self.u for w in NOW[bold]]
        self.cell = CELL / self.u

    def of(self, ch):
        """What weighs the letter `ch`."""
        if self.bold and ch and ch in OPEN:
            return lambda cs, k: self.weigh(cs, k, OPENED * self.u)
        return self.weigh

    def weigh(self, cs, k, lighter=None):
        """`cs` `k` times as wide, its strokes what they are to weigh
        (`lighter`: across)."""
        u = self.u
        (down, across), (down2, across2) = self.was, self.now
        across2 = lighter or across2

        def taken(i, p, nx, ny, l, on):
            weight = across + (down - across) * abs(nx)
            return (weight * math.hypot(k * nx, ny) - across2 - (down2 - across2) * abs(nx)) / 2

        dots = [[(x + (k - 1) * sum(B.extent([c])) / 2, y, f) for x, y, f in c] for c in cs if small(c, u)]
        cs = B.offset([c for c in cs if not small(c, u)], k, taken)
        d = (across - across2) / 2

        def level(y):
            lo, hi = 90 * u, 440 * u
            return y + (-d if y <= lo else d if y >= hi else d * (2 * (y - lo) / (hi - lo) - 1))

        return [[(x, level(y), f) for x, y, f in c] for c in cs] + dots

    def fit(self, cs, width, weigh=None):
        weigh = weigh or self.weigh
        lo, hi = B.extent(cs)
        k = width / (hi - lo)
        for _ in range(6):
            a, b = B.extent(weigh(cs, k))
            k *= width / (b - a)
        return k

    def plain(self, cs, k, less=0):
        """A sign `k` times as wide, its strokes what they were but for
        `less`; a point of it is as it was."""
        u = self.u
        down, across = 78 * u, 70 * u

        def taken(i, p, nx, ny, l, on):
            return ((across + (down - across) * abs(nx)) * (math.hypot(k * nx, ny) - 1) + less) / 2

        return B.offset([c for c in cs if not small(c, u)], k, taken) + B.stretch([c for c in cs if small(c, u)], k, (down, across))

    def letters(self, shapes, width, off):
        """Every glyph in its cell, by its name."""
        u, cell = self.u, self.cell
        cmap = self.font.getBestCmap()
        by, new, how = {}, {}, {}
        for c, g in cmap.items():
            by.setdefault(g, chr(c))
        for g in self.font.getGlyphOrder():
            cs, ch = shapes.get(g, []), by.get(g, "")
            if not cs:
                new[g] = ([], CELL)
                continue
            b = B.LIKE.get(ch) or B.base_of(ch) or ch
            b = {"ı": "i"}.get(b, b)
            if ch == "_":
                # one line with the next, under the letters
                lo, hi = B.extent(cs)
                new[g] = ([[(-B.JOIN * u if x < (lo + hi) / 2 else CELL + B.JOIN * u, y - B.DROP * u, f) for x, y, f in c] for c in cs], CELL)
                continue
            letter = ch.isalpha() or ch.isdigit() or ch in "@&"
            # (a sign that is drawn of strokes: not a shape, an arrow)
            less = LESS[self.bold] * u if ch and (ord(ch) < 0x2190 or 0x2200 <= ord(ch) < 0x2300) else 0
            weigh = self.of(b) if letter else lambda cs, k, less=less: self.plain(cs, k, less)
            # an accented one by its letter: the same cut, the same place
            bare_ = shapes.get(cmap.get(ord(b)), cs) if len(b) == 1 and b != ch else cs
            if b == "i" and len(bare_) > 1 and len(cs) == 1:
                bare_ = cs
            body = [max(bare_, key=lambda c: (B.extent([c])[1] - B.extent([c])[0]))] if b in "ij" or b != ch else bare_
            lo, hi = B.extent(body)
            w = (hi - lo) / u
            to = width.get(b)
            if to is None:
                to = min(w * WIDER, MOST) if letter else min(w, SUM if ch in SUMS else cell - 60)
            k = self.fit(body, to * u, weigh)
            at = B.extent(weigh(body, k))
            # its middle where it was of the cell, for a sign; a letter's
            # in the middle, but for `off`
            mid = cell / 2 + off.get(b, 0) if letter else cell / 2
            dx = mid * u - sum(at) / 2
            new[g] = (B.moved(weigh(cs, k), dx), CELL)
        return new


def cut(font, u, thick):
    """Go Mono's outlines, their serifs off."""
    out = {}
    glyf, by = font["glyf"], {}
    for c, g in font.getBestCmap().items():
        by.setdefault(g, chr(c))
    star = font.getBestCmap()[ord("*")]
    for g in font.getGlyphOrder():
        cs = B.contours(glyf[g]) if glyf[g].numberOfContours > 0 else []
        ch = by.get(g, "")
        b = B.LIKE.get(ch) or B.base_of(ch) or ch
        if (ch.isalpha() or ch.isdigit() or ch in "@&$") and b not in BARRED and b != "ı":
            cs = [bare(c, u, b, thick) for c in cs]
        out[g] = B.closed(cs) if g == star else cs
    # an l and its bar: Go's, one outline, has a nick in its foot
    cmap = font.getBestCmap()
    bar = [(83, 285, 1), (83, 285 + thick + 7, 1), (463, 475 + thick + 7, 1), (463, 475, 1)]
    out[cmap[ord("ł")]] = out[cmap[ord("l")]] + [[(x * u, y * u, f) for x, y, f in bar]]
    return out


# What a line of a terminal is high, of 2048: 16 to the 13 the letters are,
# about the line's middle; lines of a box run past it, by `OVER`, to meet
# the next line's at any size.
LOW, HIGH, OVER = -526, 1994, 22
MID = (LOW + HIGH) / 2
THIN, THICK, APART = 148, 300, 170  # a light line, a heavy, half a double's


def rect(x0, y0, x1, y1):
    return [(x0, y0, 1), (x0, y1, 1), (x1, y1, 1), (x1, y0, 1)]


def lines(words):
    """A box's lines by what Unicode calls them: how each of its arms is
    drawn, drawn."""
    arms, first = {}, None
    for clause in words.split(" AND "):
        ws = clause.split()
        how = next((w for w in ws if w in ("LIGHT", "HEAVY", "SINGLE", "DOUBLE")), first)
        first = first or how
        for w in ws:
            for d in {"HORIZONTAL": ("LEFT", "RIGHT"), "VERTICAL": ("UP", "DOWN")}.get(w, (w,)):
                if d in ("LEFT", "RIGHT", "UP", "DOWN"):
                    arms[d] = how
    t = THIN / 2
    out = []
    for d, how in arms.items():
        flat = d in ("LEFT", "RIGHT")
        sign = 1 if d in ("RIGHT", "UP") else -1
        less, more = ("DOWN", "UP") if flat else ("LEFT", "RIGHT")
        far = {"LEFT": CELL / 2 + B.JOIN, "RIGHT": CELL / 2 + B.JOIN, "UP": HIGH - MID + OVER, "DOWN": MID - LOW + OVER}[d]
        over = arms.get({"LEFT": "RIGHT", "RIGHT": "LEFT", "UP": "DOWN", "DOWN": "UP"}[d])
        cross = [arms.get(less), arms.get(more)]

        def bar(at, half, start):
            a, b = sorted((sign * start, sign * far))
            out.append(rect(CELL / 2 + a, MID + at - half, CELL / 2 + b, MID + at + half) if flat else rect(CELL / 2 + at - half, MID + a, CELL / 2 + at + half, MID + b))

        if how == "DOUBLE":
            for side, near, away in ((-1, cross[0], cross[1]), (1, cross[1], cross[0])):
                if near == "DOUBLE":
                    start = APART - t
                elif near:
                    start = -t
                else:
                    start = -APART - t if away == "DOUBLE" else -t
                bar(side * APART, t, start)
        else:
            half = THICK / 2 if how == "HEAVY" else t
            if "DOUBLE" in cross and not over:
                start = APART - t if all(cross) else -APART - t
            else:
                start = -(THICK / 2 if "HEAVY" in cross else t) if any(cross) else 0
            bar(0, half, start)
    return out


def boxes():
    """The box drawing and the blocks, by character."""
    out = {}
    w, wide = CELL, CELL + B.JOIN
    for c in range(0x2500, 0x2580):
        words = B.ud.name(chr(c)).removeprefix("BOX DRAWINGS ")
        t = THICK if "HEAVY" in words else THIN
        if "DASH" in words:
            n = {"DOUBLE": 2, "TRIPLE": 3, "QUADRUPLE": 4}[words.split()[1]]
            if "HORIZONTAL" in words:
                s = w / n
                cs = [rect(s * (i + 0.16), MID - t / 2, s * (i + 0.84), MID + t / 2) for i in range(n)]
            else:
                s = (HIGH - LOW) / n
                cs = [rect(w / 2 - t / 2, LOW + s * (i + 0.14), w / 2 + t / 2, LOW + s * (i + 0.86)) for i in range(n)]
        elif "ARC" in words:
            r = w / 2
            # a quarter round, from the cell's side to its foot or head
            right, down = "RIGHT" in words, "DOWN" in words
            c0 = [(w - r - t / 2, MID - r, 1)] + B.arc(w, MID - r, r + t / 2, 180, 90)
            inner = [(w - r + t / 2, MID - r, 1)] + B.arc(w, MID - r, r - t / 2, 180, 90)
            k = c0 + [(wide, MID + t / 2, 1), (wide, MID - t / 2, 1)] + inner[::-1] + [(w / 2 + t / 2, LOW - OVER, 1), (w / 2 - t / 2, LOW - OVER, 1)]
            if not right:
                k = [(w - x, y, f) for x, y, f in k[::-1]]
            if not down:
                k = [(x, 2 * MID - y, f) for x, y, f in k[::-1]]
            cs = [k]
        elif "DIAGONAL" in words:
            s = t / 2 * math.hypot(w, HIGH - LOW) / (HIGH - LOW)
            up = [(-s, LOW, 1), (w - s, HIGH, 1), (w + s, HIGH, 1), (s, LOW, 1)]
            cs = ([up] if "CROSS" in words or "UPPER RIGHT TO" in words else []) + ([[(w - x, y, f) for x, y, f in up[::-1]]] if "CROSS" in words or "UPPER LEFT TO" in words else [])
        else:
            cs = lines(words)
        out[chr(c)] = cs
    top, foot, left = HIGH + OVER, LOW - OVER, -B.JOIN
    tall = HIGH - LOW
    out["▀"], out["▐"] = [rect(left, MID, wide, top)], [rect(w / 2, foot, wide, top)]
    for i in range(1, 9):
        out[chr(0x2580 + i)] = [rect(left, foot, wide, top if i == 8 else LOW + tall * i / 8)]
        out[chr(0x2590 - i)] = [rect(left, foot, wide if i == 8 else w * i / 8, top)]
    out["▔"], out["▕"] = [rect(left, HIGH - tall / 8, wide, top)], [rect(w * 7 / 8, foot, wide, top)]
    nw, ne = rect(left, MID, w / 2, top), rect(w / 2, MID, wide, top)
    sw, se = rect(left, foot, w / 2, MID), rect(w / 2, foot, wide, MID)
    for ch, cs in zip("▖▗▘▙▚▛▜▝▞▟", ([sw], [se], [nw], [nw, sw, se], [nw, se], [nw, ne, sw], [nw, ne, se], [ne], [ne, sw], [ne, sw, se])):
        out[ch] = cs
    # the shades: a quarter, a half and three of the ground
    nx, ny = 6, 14
    a, b = w / nx, tall / ny
    for ch, some in (("░", lambda i, j: i % 2 == 0 and j % 2 == 0), ("▒", lambda i, j: (i + j) % 2 == 0), ("▓", lambda i, j: i % 2 or j % 2)):
        out[ch] = [rect(i * a, LOW + j * b, (i + 1) * a, LOW + (j + 1) * b) for i in range(nx) for j in range(ny) if some(i, j)]
    return out


# The italic's own small letters: how wide without what the pen adds, how
# far it comes in by at the top and goes on by at the foot, and what the
# bold's is wider by. The rest are the roman's.
PLAIN = {"a": (428, 0, 0, 40), "f": (466, 0, 0, 24)}
SAME = "ijlr"  # as the second set has them
# The second set's, in the same way: led into and out of. A letter is as
# wide as the roman's, or near it, as its authors' own mono italic is
# (Lucida Grande Mono's are the roman's widths to a hundredth), and the
# pen's turns are short: a narrow letter with long ones stands alone in
# its cell, its stems further from the next letter's than from each
# other, and a line of them does not hold together.
HAND = {
    "a": (424, 0, 48), "b": (428, 36, 0), "c": (446, 0, 0), "d": (424, 40, 48), "e": (410, 0, 0), "f": (380, 0, 0),
    "g": (432, 0, 0), "h": (392, 36, 48), "i": (None, 150, 150), "j": (300, 130, 0), "k": (410, 46, 0), "l": (None, 150, 150),
    "m": (462, 20, 26), "n": (392, 36, 48), "o": (462, 0, 0), "p": (428, 38, 0), "q": (432, 0, 0), "r": (318, 96, 0),
    "s": (420, 0, 0), "t": (424, 0, 0), "u": (392, 38, 48), "v": (440, 40, 0), "w": (486, 34, 0), "x": (430, 0, 0),
    "y": (440, 40, 0), "z": (410, 0, 0),
}
# And the drawn ones' (`script.WAYS`), without a flag: an x and a z no
# wider than the roman's, a v and a w no narrower. The bold's are wider by
# `DRAWN_MORE`, and all of them lighter by `EASED` where they are more
# ink than the roman's letter by much (two strokes that cross, a loop).
DRAWN = {"e": 452, "k": 430, "v": 434, "w": 484, "x": 470, "z": 448}
DRAWN_MORE, EASED = {"e": 34}, {False: 0.96, True: 0.94}
# What a bold round one is wider by, as the roman's are (the rest: 10).
ROUNDER = dict.fromkeys("cogqt", 26)
# In a cell an x is one stroke of the pen, turned at its ends, and a
# plain one across it (two that turn are half as much ink again as the
# roman's x, and a dark place in a line); a k's loop is higher, so as
# to be open at a text's size.
WAYS = {
    "x": [[(52, 448), ((70, 488), (100, 508), (138, 508)), ((214, 508), (242, 424), (276, 265)), ((310, 106), (338, 22), (410, 22)), ((448, 22), (482, 44), (502, 86))], [(486, 530), (66, 0)]],
    "k": [[(146, 771), (146, 0)], [(146, 190), ((190, 390), (274, 508), (354, 508)), ((424, 508), (446, 456), (436, 400)), ((418, 304), (310, 250), (196, 242))], [(176, 242), (250, 242), ((326, 240), (348, 186), (360, 130)), ((372, 70), (402, 22), (452, 22)), ((482, 22), (504, 38), (518, 66))]],
}
TOP = {**dict.fromkeys("ijmnpruvwy", 530), **dict.fromkeys("bdhkl", 771)}


def penned(ch, cs, u, now, into=None, on=None, foot=True):
    """`ch`'s outline led into and out of, in a hand's way: by `into` and
    `on`, if not its own, and an f to its `foot`."""
    into, on = (HAND[ch][i + 1] if v is None else v for i, v in enumerate((into, on)))
    t = now[1] / u
    out = []
    for c in cs:
        n = len(c)

        def edge(i, y, way):
            a, b = c[i], c[(i + 1) % n]
            return a[2] & b[2] & 1 and abs(a[1] - y * u) < 8 * u and abs(b[1] - y * u) < 8 * u and (b[0] - a[0]) * way > 0

        first = min((i for i in range(n) if into and edge(i, TOP[ch], 1)), key=lambda i: c[i][0], default=None)
        last = max((i for i in range(n) if on and edge(i, 0, -1)), key=lambda i: c[i][0], default=None)
        new = []
        for i, (x, y, f) in enumerate(c):
            if i == first:
                a = c[i - 1]
                l = math.hypot(a[0] - x, a[1] - y)
                s = (a[0] - x) / l, (a[1] - y) / l
                fall = min(30, into * 0.4)
                new += [
                    (x + s[0] * (t + 46) * u, y + s[1] * (t + 46) * u, 1), (x + s[0] * t * u, y + s[1] * t * u, 0),
                    (x - into * 0.45 * u, y - t * u, 0), (x - into * u, y - (t + fall) * u, 1),
                    (x - into * u, y - fall * u, 1), (x - into * 0.4 * u, y, 0), (x + 24 * u, y, 1),
                ]
            elif i == last:
                R, L = x, c[(i + 1) % n][0]
                close = c[(i + 2) % n][1] < 170 * u  # a bowl's end, just above
                rise = min(34, on * 0.4)
                new += [(R + a * u, b * u, f) for a, b, f in (
                    (0, t + 84, 1), (0, t - 6, 0), (on * 0.42, t - 6, 0), (on, t + rise - 8, 1),
                    (on, rise - 8, 1), (on * 0.5, -12, 0), (on * 0.2, -12, 1),
                )]
                new += [(L + (R - L) * 0.3, -12 * u, 0), (L, 30 * u, 0)] + ([] if close else [(L, 136 * u, 1)])
            elif last is not None and i == (last + 1) % n:
                continue
            elif ch == "f" and foot and y < 8 * u and f & 1:
                new.append((x, -193 * u, f))
            else:
                new.append((x, y, f))
        out.append(new)
    return out


def stem(ch, u, bold):
    """An i, an l: a stem, and all the rest of it the pen's."""
    w = WAS[bold][0]
    top = TOP[ch]
    return [(0, 0, 1), (0, top * u, 1), (w * u, top * u, 1), (w * u, 0, 1)]


def hand(face, up, it, shapes):
    """The italic's small letters, upright, by the roman's glyphs; and what
    makes one, which other letters are made of too."""
    u, cell = face.u, face.cell
    cmap, own = up.getBestCmap(), B.own(up, it)
    thick = WAS[face.bold][1]
    a = [bare(c, u, "a", thick) for c in own[cmap[ord("a")]]]
    base = {ch: shapes[cmap[ord(ch)]] for ch in HAND}
    base["a"] = a
    for ch in "il":
        base[ch] = [stem(ch, u, face.bold)]
    body = max(base["j"], key=len)
    # its bar is the pen's now
    edge = max(p[0] for p in body) - WAS[face.bold][0] * u
    base["j"] = [[(max(x, edge) if y > 400 * u else x, y, f) for x, y, f in body]]
    def part(ch, wide=None, more=10, **how):
        cs, wide = base[ch], wide or HAND[ch][0]
        weigh = face.of(ch)
        made = weigh(cs, 1 if wide is None else face.fit(cs, (wide + (more if face.bold else 0)) * u, weigh))
        return penned(ch, made, u, face.now, **how)

    led = {ch: middled(face, ch, part(ch, more=ROUNDER.get(ch, 10))) for ch in HAND}
    plain = {ch: middled(face, ch, part(ch, wide, more, into=into, on=on), slip=OFF.get(ch, 0)) for ch, (wide, into, on, more) in PLAIN.items()}
    return {**plain, **{ch: led[ch] for ch in SAME}}, led, part


def middled(face, ch, cs, by=None, slip=None):
    """A letter in the middle of its cell, or where `by` is in its."""
    lo, hi = B.extent(by or cs)
    return B.moved(cs, (face.cell / 2 + (SLIP.get(ch, 0) if slip is None else slip)) * face.u - (lo + hi) / 2)


STEM = 420  # where an i's and a j's right side is its stem's
CLEAR = 26  # between a ď and its comma
SLIP = {"f": 10, "j": -24, "r": 8, "b": 4, "p": 4, "q": -4, "g": -4, "k": 8}


def accented(face, roman, cmap, drawn):
    """An italic's small letters, `drawn` upright, and those with accents,
    by the roman's glyphs."""
    u, out = face.u, {}
    for c, g in cmap.items():
        ch = chr(c)
        b = B.LIKE.get(ch) or B.base_of(ch) or ch
        b = {"ı": "i"}.get(b, B.LIKE.get(b) or b)
        if b not in drawn or ch == "ſ":
            continue
        # its accents stay where they were, over a letter that is in the
        # middle too; an i's go over its stem
        marks = [k for k in roman[g][0] if min(p[1] for p in k) > 400 * u or max(p[1] for p in k) < -20 * u]
        if b in "ij" and marks and min(p[1] for k in marks for p in k) > 0:
            lo, hi = B.extent(marks)
            stem_ = max(p[0] for k in drawn[b] for p in k if p[1] > STEM * u) - face.now[0] / 2
            marks = B.moved(marks, stem_ - (lo + hi) / 2)
        elif not marks and B.base_of(ch):
            continue  # one outline with its accent: the roman's
        body = drawn[b]
        if ch in "ďľ":  # the comma beside the stem, and clear of it
            edge = max(p[0] for k in body for p in k if p[1] > 600 * u)
            short = max(0, edge + CLEAR * u - B.extent(marks)[0]) / 2
            body, marks = B.moved(body, -short), B.moved(marks, short)
        out[g] = (body + marks, CELL)
    return out


def build(bold, out):
    sources = ("Go-Mono-Bold.ttf", "Go-Mono-Bold-Italic.ttf") if bold else ("Go-Mono.ttf", "Go-Mono-Italic.ttf")
    up, it = (TTFont(os.path.join(B.GO, f)) for f in sources)
    u = up["head"].unitsPerEm / 1000
    face = Mono(up, bold)
    shapes = cut(up, u, WAS[bold][1])
    # the signs a program is read by: Go Mono's caret and brackets are
    # large already; its brace is the wave the others' is, in its cell
    shapes.update(B.signs(up, u, 70 * u, bold, "`~{}", braced=BRACE))
    cmap = up.getBestCmap()
    for ch in "!¡":
        shapes[cmap[ord(ch)]] = B.wedge(shapes[cmap[ord(ch)]], u, *B.CELLED[bold])
    shapes[cmap[ord("@")]] = [[(x, y - B.AT * u, f) for x, y, f in c] for c in shapes[cmap[ord("@")]]]
    shapes[cmap[ord("$")]] = B.dollar(shapes[cmap[ord("$")]], B.DOLLAR)
    roman = face.letters(shapes, WIDTH, OFF)
    # a star among a program's signs is one of them (`a * b`, `**`,
    # `/* */`), not a mark over a word as a text's is: on the line the
    # plus and the minus are on, where Go Mono's rides a pixel over it
    middle = lambda g: (min(y for c in roman[g][0] for _, y, _ in c) + max(y for c in roman[g][0] for _, y, _ in c)) / 2
    star, plus = (up.getBestCmap()[ord(ch)] for ch in "*+")
    down = middle(star) - middle(plus)
    roman[star] = ([[(x, y - down, f) for x, y, f in c] for c in roman[star][0]], roman[star][1])
    box = boxes()
    print(B.write(sources[0], "Apex Mono", "Bold" if bold else "Regular", roman, out, CELL, box))

    # the italic: what is not a small letter is the roman's, slanted, and
    # what is not a letter's kin (an arrow, a box) the roman's
    cmap, ic = up.getBestCmap(), it.getBestCmap()
    drawn, led, part = hand(face, up, it, shapes)
    cursive = {**roman, **accented(face, roman, cmap, drawn)}
    # the second set: the letters led into and out of, and the cursive
    # ones, where the italic's are, by what of them is its
    wide = {ch: w + (DRAWN_MORE.get(ch, 8) if bold else 0) for ch, w in DRAWN.items()}
    other = script.drawn(u, face.now, bold, part, lambda ch, cs, **how: penned(ch, cs, u, face.now, **how), wide, light=EASED[bold], ways=WAYS)
    other = {ch: middled(face, ch, cs, cs[:1] if ch in "fy" else None) for ch, cs in other.items()}
    other = {**{ch: cs for ch, cs in led.items() if ch not in SAME}, **other}
    written = accented(face, roman, cmap, other)
    others = {g: cs for g, (cs, _) in B.slant(up, it, written).items()}
    slanted = B.slant(up, it, cursive)
    for c, g in cmap.items():
        if 0x2190 <= c < 0x2500 or 0x25A0 <= c < 0x2700 or chr(c) in "_‗¯‾":
            slanted[ic[c]] = roman[g]
    for g in it.getGlyphOrder():  # (what has no character, in the cell too)
        if g not in slanted:
            slanted[g] = (B.contours(it["glyf"][g]) if it["glyf"][g].numberOfContours > 0 else [], CELL)
    print(B.write(sources[1], "Apex Mono", "Bold Italic" if bold else "Italic", slanted, out, CELL, box, others))
