"""Apex Serif, made from Go Mono and Go's italic (Bigelow & Holmes, BSD).

Run by `build.py`, with Apex Sans, whose heights and stems it has.

The roman is Go Mono's letters, which have the serifs, at widths of
their own (`ROMAN`) in place of a cell's. What runs across is thinner
than what runs down, and so is a diagonal that goes up (`Serif.stretch`),
by what Go Mono has them: a screen's contrast, not a book's, whose thin
strokes a small size loses. A serif is short, half its stem or so
(`trimmed`), and joins it by a small curve (`bracketed`); the letters
stand apart by more than their serifs take.

The points, the signs and the figures' width are the sans's.
"""

import math
import os
import statistics

import build as B
import script
from fontTools.ttLib import TTFont

# The strokes' weight, per 1000 of the em, by whether bold: down and
# across in Go Mono, and here. Its light ones (a diagonal that goes up,
# an N's stems) are under `LIGHT` of the others; what they are here.
WAS = {False: (97, 60), True: (142, 84)}
NOW = {False: (97, 62), True: (148, 86)}
STRAIGHT = "vwxyzkAVWXYZKMN"
LIGHT, THIN = 0.75, {False: 60, True: 90}
# A serif: how far it stands out from its stem on the left and the
# right, and the curve it joins it by.
LEFT, RIGHT, CURVE = 58, 50, 22
# What every serif is then shorter by, by whether bold.
TRIM = {False: 8, True: 4}

# Left side, width with the serifs untrimmed, right side: beside a serif's
# end, a bowl, a slope's (which has the room under it), a capital's serif.
A, O, V, C = 40, 54, 18, 38
ROMAN = {
    "a": (52, 492, 24), "b": (A, 528, O), "c": (O, 436, 44), "d": (O, 532, A), "e": (O, 468, 50),
    "f": (A, None, -12), "g": (O, 526, A), "h": (A, 552, A), "i": (A, None, A), "j": (-56, 318, 74),
    "k": (A, 560, 20), "l": (A, None, A), "m": (A, 868, A), "n": (A, 552, A), "o": (O, 494, O),
    "p": (A, 534, O), "q": (O, 534, A), "r": (A, 400, 22), "s": (62, 396, 52), "t": (22, 344, 26),
    "u": (A, 552, A), "v": (V, 556, V), "w": (V, 836, V), "x": (30, 556, 30), "y": (V, 556, V), "z": (50, 440, 48),
    "A": (V, 710, V), "B": (C, 570, 54), "C": (50, 588, 48), "D": (C, 670, 56), "E": (C, 560, 46),
    "F": (C, 524, 40), "G": (50, 650, 38), "H": (C, 726, C), "I": (C, None, C), "J": (40, 430, 34),
    "K": (C, 692, 18), "L": (C, 538, 36), "M": (36, 868, 36), "N": (C, 740, 32), "O": (50, 686, 50),
    "P": (C, 548, 48), "Q": (50, 686, 50), "R": (C, 654, 16), "S": (58, 448, 52), "T": (32, 616, 32),
    "U": (32, 704, 32), "V": (16, 696, 16), "W": (16, 980, 16), "X": (28, 676, 28), "Y": (16, 664, 16), "Z": (46, 536, 44),
}
BOLDER = 30  # what a bold letter is wider by
# A figure's room, and so a space's and a point's: in either weight.
FIGURE = 620
# The rest keep a cell's width, but for those two letters wide, and more.
WIDE = {**dict.fromkeys("мфωФ", 1.3), **dict.fromkeys("жшщюыЖШЩЮЫ", 1.45), **dict.fromkeys("æœ", 1.45), **dict.fromkeys("ÆŒ", 1.6)}

# Where the stem is of those a cell had stretched, by whether bold: the
# serifs and the bar that were let out to fill it are taken back.
STEM = {
    "i": ((263, 359), (249, 394)), "r": ((163, 259), (148, 292)), "f": ((205, 301), (191, 335)),
    "t": ((194, 290), (168, 313)), "j": ((344, 441), (322, 466)),
    "I": ((251, 348), (227, 372)),
}


def cut(ch, cs, bold, u):
    """`cs`, a cell's letter, with its serifs the length they are in the
    others."""
    if ch == "l":  # Go Mono's has a tail in place of a foot
        t, w = WAS[bold][1], WAS[bold][0]
        p = [(0, 0), (0, t), (LEFT, t), (LEFT, 771 - t), (0, 771 - t), (0, 771), (LEFT + w, 771), (LEFT + w, t), (LEFT + w + RIGHT, t), (LEFT + w + RIGHT, 0)]
        return [[(x * u, y * u, 1) for x, y in p]]
    left, right = (x * u for x in STEM[ch][bold])
    low, high = (WAS[bold][1] + 4) * u, 440 * u
    caps = ch == "I"
    out = []
    for c in cs:
        k = []
        for x, y, f in c:
            if x < left - LEFT * u and (ch != "j" or y > high):
                x = left - (LEFT + (14 if caps or ch == "t" else 0)) * u
            elif x > right + RIGHT * u and (caps or ch in "irf" and y < low):
                x = right + (RIGHT + (18 if caps else 10)) * u
            k.append((x, y, f))
        out.append(k)
    return out


def armed(cs, bold, u):
    """A k's arm run on to its stem, which in the cell it but touches."""
    c = cs[0]
    n = len(c)
    # the two points level with each other that are the joint's top: on the
    # stem, and where the arm leaves
    i = next((
        i for i in range(n)
        if abs(c[i][1] - c[(i + 1) % n][1]) < 4 * u and 0 < c[(i + 1) % n][0] - c[i][0] < 45 * u
        and 180 * u < c[i][1] < 460 * u and c[(i + 2) % n][1] > c[i][1] + 50 * u
    ), None)
    if i is None:  # a kra has no such joint
        return cs
    stem, arm, end = c[i], c[(i + 1) % n], c[(i + 2) % n]
    slope = (end[1] - arm[1]) / (end[0] - arm[0])
    x = stem[0] - 20 * u
    y = arm[1] - slope * (arm[0] - x)  # its upper side, there
    thick = THIN[bold] * u * math.hypot(1, slope)
    far = arm[0] + 60 * u
    return cs + [[(x, arm[1], 1), (arm[0], arm[1], 1), (far, arm[1] + slope * (far - arm[0]), 1), (far, arm[1] + slope * (far - arm[0]) - thick, 1), (x, y - thick, 1)]]


class Serif(B.Sans):
    family = "Apex Serif"

    def __init__(self, bold, u):
        super().__init__(bold, u, FIGURE)
        self.was = [w * u for w in WAS[bold]]
        self.now = [w * u for w in NOW[bold]]
        self.trim = TRIM[bold] * u

    def design(self, ch):
        d = ROMAN.get(ch)
        if d and self.bold and d[1]:
            d = (d[0] - 4, d[1] + BOLDER * (1.5 if ch in "mMW" else 0 if ch == "w" else 1), d[2] - 4)
        return d

    def times(self, cs, width, ch=""):
        # (a width is the letter's with its serifs as they were)
        trim, self.trim = self.trim, 0
        try:
            return super().times(cs, width, ch)
        finally:
            self.trim = trim

    def rest(self, ch, cs, adv):
        def side(x):  # a serif's or a stem's, or a round one's
            flat = any(a[2] & b[2] & 1 and abs(a[0] - x) < 3 * self.u and abs(b[0] - x) < 3 * self.u for c in cs for a, b in zip(c, c[1:] + c[:1]))
            return (A if flat else O - 4) * self.u

        return WIDE.get(ch, 1.0), *map(side, B.extent(cs))

    def stretch(self, cs, k, ch=""):
        u = self.u
        down, across = self.was
        sides = [(a, b) for c in cs for a, b in zip(c, c[1:] + c[:1])]

        def through(p, nx, ny, l):
            """How thick the stroke is that a side's middle is on."""
            x, y = p[0] / k - ny * l / 2, p[1] + nx * l / 2
            best = 2 * down
            for a, b in sides:
                ex, ey = b[0] - a[0], b[1] - a[1]
                cross = nx * ey - ny * ex
                if abs(cross) < 1e-6:
                    continue
                t = ((a[0] - x) * ey - (a[1] - y) * ex) / cross
                v = ((a[0] - x) * ny - (a[1] - y) * nx) / cross
                if t > 8 * u and -0.01 <= v <= 1.01:
                    best = min(best, t)
            return best

        # what its stems weigh, as they were drawn: a cell's m has less of
        # it than its n
        stems = {}
        for c in cs:
            for i, a in enumerate(c):
                b = c[(i + 1) % len(c)]
                dx, dy = b[0] - a[0], b[1] - a[1]
                l = math.hypot(dx, dy)
                if a[2] & b[2] & 1 and l > 100 * u and abs(dy) > 0.3 * l:
                    w = through((a[0] * k, a[1]), dy / l, -dx / l, l)
                    if w < 1.35 * down:
                        stems[a[0], a[1], b[0], b[1]] = w
        most = statistics.median(stems.values()) if ch and (ch == "m" or ch in WIDE) and stems else down
        # where a stroke runs into a curve the two are to agree: there only
        # a light one is as measured
        at = {(x1 * k, y1): w for (x1, y1, _, _), w in stems.items() if ch and ch in STRAIGHT or ch == "U" and w < LIGHT * down}

        def taken(i, p, nx, ny, l, on):
            w = at.get(p) if on else None
            if ch == "U" and p[0] > 340 * u * k and abs(nx) > 0.9:
                w = min(stems.values())  # its thin side, into the curve
            # its face as it was before it was stretched
            hx, hy = k * nx, ny
            s = math.hypot(hx, hy)
            if w:
                heavy = w > LIGHT * down
                if abs(ny) > 0.08 and ch not in "zZ":
                    heavy = nx * ny > 0  # a diagonal: if it goes down
                to = self.now[0] * (0.92 if ch in "wWM" else 1) if heavy else THIN[self.bold] * u
                to = self.now[1] + (to - self.now[1]) * min(1, abs(nx) * 1.1)
                return (w * s - to) / 2
            weight = across + (most - across) * abs(nx)
            return (weight * s - self.now[1] - (self.now[0] - self.now[1]) * abs(nx)) / 2

        def dot(c):
            lo, hi = B.extent([c])
            return len(c) == 4 and hi - lo < B.DOT[1] * u and max(p[1] for p in c) - min(p[1] for p in c) < B.DOT[1] * u

        # a dot is moved, and is the dot it was
        dots = [[(x + (k - 1) * sum(B.extent([c])) / 2, y, f) for x, y, f in c] for c in cs if dot(c)]
        cs = B.offset([c for c in cs if not dot(c)], k, taken)
        # what it lost at its top and foot given back: those are where the
        # line is
        d = (self.was[1] - self.now[1]) / 2

        def level(y):
            lo, hi = 90 * u, 440 * u
            return y + (-d if y <= lo else d if y >= hi else d * (2 * (y - lo) / (hi - lo) - 1))

        cs = trimmed([[(x, level(y), f) for x, y, f in c] for c in cs], u, self.now[1], self.trim) + dots
        return armed(cs, self.bold, u) if ch and ch in "kK" else cs


def trimmed(cs, u, thick, by):
    """`cs` with its serifs shorter by `by`: a serif's end is as high as
    the serif is `thick`, on a line, and a little way out from its stem."""
    out = []
    for c in cs:
        n, new = len(c), list(c)
        for i in range(n if by else 0):
            p, a, b, q = c[i - 1], c[i], c[(i + 1) % n], c[(i + 2) % n]
            out_a, out_b = a[0] - p[0], b[0] - q[0]
            if (
                p[2] & a[2] & b[2] & q[2] & 1 and abs(a[0] - b[0]) < 2 * u and 0.6 * thick < abs(a[1] - b[1]) < 1.5 * thick
                and abs(p[1] - a[1]) < 3 * u and abs(q[1] - b[1]) < 3 * u and out_a * out_b > 0
                and 30 * u < min(abs(out_a), abs(out_b)) < 85 * u
                and any(abs(y - v * u) < 8 * u for y in (a[1], b[1]) for v in (0, 530, 771, 723, -193))
            ):
                dx = -math.copysign(by, out_a)
                new[i], new[(i + 1) % n] = (a[0] + dx, a[1], a[2]), (b[0] + dx, b[1], b[2])
        out.append(new)
    return out


def bracketed(cs, u, thick):
    """`cs` with a small curve where a serif leaves its stem."""
    levels = [thick, 530 - thick, 771 - thick, 723 - thick, -193 + thick]
    out = []
    for c in cs:
        n, new = len(c), []
        for i, (x, y, f) in enumerate(c):
            a, b = c[i - 1], c[(i + 1) % n]
            la, lb = math.hypot(x - a[0], y - a[1]), math.hypot(b[0] - x, b[1] - y)
            turn = (x - a[0]) * (b[1] - y) - (y - a[1]) * (b[0] - x)
            flat_a, flat_b = abs(y - a[1]) < 3 * u, abs(b[1] - y) < 3 * u
            short, long = (la, lb) if flat_a else (lb, la)
            if (
                f & 1 and a[2] & 1 and b[2] & 1 and turn > 0 and flat_a != flat_b
                and short < 125 * u and long > 110 * u and any(abs(y - v * u) < 5 * u for v in levels)
            ):
                r = min(CURVE * u, 0.5 * short)
                new += [
                    (x + (a[0] - x) / la * r, y + (a[1] - y) / la * r, 1), (x, y, 0),
                    (x + (b[0] - x) / lb * r, y + (b[1] - y) / lb * r, 1),
                ]
            else:
                new.append((x, y, f))
        out.append(new)
    return out


def bold_w(u):
    """The bold's w, drawn: a cell's is too thin in its middle to be let
    out to this."""
    t, top, mid = NOW[True][1], 530, 478
    # each stroke's two sides, from where they are at the foot to where
    # they would be at the top
    a, b = (200, 62), (332, 196)
    c, d = (236, 366), (332, 462)
    e, f = (506, 372), (638, 506)
    g, h = (544, 682), (638, 776)

    def at(s, y):
        return (s[0] + (s[1] - s[0]) * y / top, y)

    def meet(s, z):
        return at(s, (z[0] - s[0]) * top / ((s[1] - s[0]) - (z[1] - z[0])))

    p = [
        at(a, 0), at(a, top - t), (0, top - t), (0, top), (254, top), (254, top - t), at(b, top - t), meet(b, c),
        at(c, mid), at(f, mid), meet(f, g), at(g, top - t), (624, top - t), (624, top), (838, top), (838, top - t),
        at(h, top - t), at(h, 0), at(e, 0), meet(d, e), at(d, 0),
    ]
    return [(x * u, y * u, 1) for x, y in p]


def recut(font, bold, u):
    """Go Mono's shapes with `cut`'s, and their accented letters'."""
    cmap, glyf = font.getBestCmap(), font["glyf"]
    shapes = {}
    for c, g in cmap.items():
        if glyf[g].numberOfContours > 0 and (B.LIKE.get(chr(c)) or chr(c)) in "vwyAVWYMNm":
            # a corner drawn as two points next to each other is one: they
            # would part as its sides are let in
            cs = []
            for k in B.contours(glyf[g]):
                n, gone = len(k), set()
                for i in range(n):
                    a, b = k[i], k[(i + 1) % n]
                    if a[2] & b[2] & 1 and math.hypot(a[0] - b[0], a[1] - b[1]) < 6 * u:
                        # the one that a stem runs from stays
                        gone.add(i if abs(k[(i + 2) % n][0] - b[0]) < abs(k[i - 1][0] - a[0]) else (i + 1) % n)
                cs.append([p for i, p in enumerate(k) if i not in gone])
            if chr(c) == "m":
                # the foot a cell has no room for, on its first stem's left
                k = cs[0]
                i = next(i for i, p in enumerate(k) if p[1] == 0 and k[(i + 1) % len(k)][0] == p[0] and p[0] < 200 * u)
                (x, _, f), far = k[i], min(p[0] for p in k)
                cs[0] = k[:i] + [(far, 0, f), (far, WAS[bold][1] * u, f), (x, WAS[bold][1] * u, f)] + k[i + 1 :]
            shapes[g] = cs
    for ch in "irftjlI":
        g = cmap[ord(ch)]
        cs = B.contours(glyf[g])
        body = max(cs, key=lambda c: max(p[1] for p in c) - min(p[1] for p in c))
        made = cut(ch, [body], bold, u)[0]
        # its dot, or its accent, over the stem's middle still
        shift = 0 if ch != "l" else None
        for c, h in cmap.items():
            b = B.base_of(chr(c)) or chr(c)
            if glyf[h].numberOfContours <= 0:
                continue
            was = B.contours(glyf[h])
            new, hit = [], False
            for k in was:
                if len(k) == len(body) and all(abs(p[0] - q[0] - (k[0][0] - body[0][0])) <= 3 * u and abs(p[1] - q[1]) <= 3 * u for p, q in zip(k, body)):
                    dx = k[0][0] - body[0][0] + (190 * u if shift is None else 0)
                    new.append([(x + dx, y, f) for x, y, f in made])
                    hit = True
                else:
                    new.append(k)
            if hit:
                shapes[h] = new
            if ch == "l" and chr(c) == "ł":  # one outline with its bar
                dx, w = 190 * u, (LEFT + WAS[bold][0] + RIGHT) * u
                t = 60 * u if not bold else 88 * u
                bar = [(0, 318 * u), (0, 318 * u + t), (w, 424 * u + t), (w, 424 * u)]
                shapes[h] = [[(x + dx, y, f) for x, y, f in made], [(x + dx, y, 1) for x, y in bar]]
    return shapes


# The italic's small letters: the sans's italic, that has the shapes a
# hand makes (one storey to its a), narrower, with the serif's contrast,
# and led into and out of with a turn of the pen where the roman has a
# serif (`Cursive.pen`). Sides and width are of the letter without them.
ITALIC = {
    "a": (60, 428, 100), "b": (96, 432, 56), "c": (60, 366, 46), "d": (60, 432, 100), "e": (60, 396, 56),
    "f": (56, 330, -14), "g": (60, 430, 86), "h": (96, 396, 100), "i": (100, None, 100), "j": (-58, 254, 94),
    "k": (96, 416, 28), "l": (100, None, 22), "m": (96, 690, 100), "n": (96, 396, 100), "o": (60, 452, 60),
    "p": (96, 432, 56), "q": (60, 432, 90), "r": (96, 280, 24), "s": (56, 340, 56), "t": (52, 276, 24),
    "u": (94, 396, 100), "v": (54, 440, 30), "w": (54, 680, 30), "x": (48, 460, 40), "y": (54, 446, 30), "z": (56, 400, 54),
}
INTO = {**dict.fromkeys("ijmnpruvwxy", 530), **dict.fromkeys("bhkl", 771), "d": 771}
OUT = "adhimnu"
# The second set, the cursive letters the mono has (`script.py`), at this
# italic's widths and in its weights: a stem's left side (its flag is
# beyond that), the width without the flag, the right side. A y is the
# u and an f the f, each with a j's tail, where those are.
SCRIPT = {"e": (60, 396, 56), "k": (96, 416, 28), "v": (96, 392, 46), "w": (96, 610, 46), "x": (44, 466, 38), "z": (52, 416, 50)}
# What a bold one is wider by, where the pen turns in little room, and how
# much of its weight it has then.
ROOM, EASED = {"k": 16, "x": 30, "z": 24}, 0.92
TAIL = 236, 262  # the j an f's tail is, across (and the bold's)
Y = 14  # what a y is narrower than its u by: it does not go on


class Cursive(Serif):
    def __init__(self, bold, u):
        super().__init__(bold, u)
        self.was = [w * u for w in B.STROKE[bold]]
        self.now = [w * u for w in ((94, 58) if not bold else (144, 80))]
        self.trim = 0

    def design(self, ch):
        d = ITALIC.get(ch)
        if d and self.bold and d[1]:
            d = (d[0] - 6, d[1] + BOLDER * (1.5 if ch in "mw" else 1), d[2] - 6)
        return d

    def pen(self, ch, cs, enter=True, leave=True, foot=True):
        """`ch`'s outline with its strokes led into and out of: if it is
        to be (`enter`, `leave`), and an f down to its `foot`."""
        u = self.u
        out = []
        for c in cs:
            n = len(c)
            top = INTO.get(ch) if enter else None
            # the stroke the pen comes down on first, the one it leaves by
            first = [i for i in range(n) if top and c[i][2] & c[(i + 1) % n][2] & 1 and abs(c[i][1] - top * u) < 8 * u and abs(c[(i + 1) % n][1] - top * u) < 8 * u and c[(i + 1) % n][0] > c[i][0]]
            first = min(first, key=lambda i: c[i][0], default=None)
            last = [i for i in range(n) if leave and ch in OUT and c[i][2] & c[(i + 1) % n][2] & 1 and abs(c[i][1]) < 8 * u and abs(c[(i + 1) % n][1]) < 8 * u and c[(i + 1) % n][0] < c[i][0]]
            last = max(last, key=lambda i: c[i][0], default=None)
            new = []
            for i, (x, y, f) in enumerate(c):
                if i == first:
                    # on the side it came up by
                    a = c[i - 1]
                    l = math.hypot(a[0] - x, a[1] - y)
                    s = (a[0] - x) / l, (a[1] - y) / l
                    t = self.now[1] / u
                    new += [
                        (x + s[0] * (t + 62) * u, y + s[1] * (t + 62) * u, 1),
                        (x + s[0] * (t + 14) * u, y + s[1] * (t + 14) * u, 0),
                        (x - 34 * u, y - (t + 16) * u, 0), (x - 62 * u, y - (t + 34) * u, 1),
                        (x - 62 * u, y - 36 * u, 1), (x - 14 * u, y - 10 * u, 0), (x + 34 * u, y, 1),
                    ]
                elif i == last:
                    R, L = x, c[(i + 1) % n][0]
                    t = self.now[1] / u - 12
                    # into the bowl, where that is close above
                    close = c[(i + 2) % n][1] < 170 * u
                    new += [(R + a * u, b * u, f) for a, b, f in (
                        (0, 150, 1), (0, t + 60, 0), (16, t, 0), (44, t, 1), (64, t, 0), (90, t + 26, 1),
                        (90, t - 26, 1), (64, -12, 0), (30, -12, 1),
                    )]
                    new += [(L + (R - L) * 0.25, -12 * u, 0), (L, 34 * u, 0)] + ([] if close else [(L, 140 * u, 1)])
                elif last is not None and i == (last + 1) % n:
                    continue
                elif ch == "f" and foot and y < 8 * u and f & 1:
                    new.append((x, -193 * u, f))
                else:
                    new.append((x, y, f))
            out.append(new)
        return out


def written(face, font, was, new, hand):
    """The second set's letters, upright, each with its advance: by the
    italic's own (`new` as refitted, `hand` as penned)."""
    u, bold, cmap = face.u, face.bold, font.getBestCmap()

    def part(ch, wide=None, into=None, on=None, foot=True):
        g = cmap[ord(ch)]
        cs = face.fit(was[g], (wide + (BOLDER if bold else 0)) * u, ch) if wide else new[g][0]
        if ch == "j":  # its stem and tail, without the dot
            cs = [max(cs, key=len)]
        return face.pen(ch, cs, enter=into != 0, leave=on != 0, foot=foot)

    fit = {ch: (l - (6 if bold else 0), w + (BOLDER * (1.5 if ch == "w" else 1) + ROOM.get(ch, 0) if bold else 0), r - (6 if bold else 0)) for ch, (l, w, r) in SCRIPT.items()}
    drawn = script.drawn(u, face.now, bold, part, lambda ch, cs, **how: face.pen(ch, cs), {ch: w for ch, (_, w, _) in fit.items()}, TAIL[bold], EASED if bold else 1)
    out = {}
    for ch, (l, w, r) in fit.items():
        cs = drawn[ch]
        out[ch] = (B.moved(cs, (l + w) * u - B.extent(cs)[1]), (l + w + r) * u)
    out["y"] = (drawn["y"], new[cmap[ord("u")]][1] - Y * u)
    out["f"] = (drawn["f"], new[cmap[ord("f")]][1])
    return out


def build(bold, up, it, R, I, sans, italic, out):
    u = R["head"].unitsPerEm / 1000
    M = TTFont(os.path.join(B.GO, "Go-Mono-Bold.ttf" if bold else "Go-Mono.ttf"))
    _, new = B.refit(M, Serif(bold, u), recut(M, bold, u))
    mc, rc = M.getBestCmap(), R.getBestCmap()
    letters = {}
    for c, g in mc.items():
        ch = chr(c)
        if g in new and (ch.isalpha() or ch.isdigit()) and c in rc:
            cs, adv = new[g]
            if bold and (B.base_of(ch) or ch) == "w":
                body = max(cs, key=len)
                w = B.moved([bold_w(u)], B.extent([body])[0])[0]
                adv += B.extent([w])[1] - B.extent([body])[1]
                cs = [w if k is body else k for k in cs]
            letters[rc[c]] = (bracketed(cs, u, NOW[bold][1]), adv)
    print(B.write(up, Serif.family, "Bold" if bold else "Regular", {**sans, **letters}, out))

    # the italic: its capitals and figures the roman's, slanted
    face = Cursive(bold, u)
    was, new = B.refit(R, face, B.own(R, I))
    hand = {}
    for c, g in rc.items():
        ch = B.LIKE.get(chr(c)) or B.base_of(chr(c)) or chr(c)
        ch = {"ı": "i"}.get(ch, ch)
        if g in new and ch in ITALIC:
            cs, adv = new[g]
            hand[g] = (face.pen(ch, cs), adv)
    whole = {**italic, **letters, **hand}
    # the second set: the cursive letters, for the asking
    others = B.slant(R, I, B.kin(R, whole, written(face, R, was, new, hand)))
    print(B.write(it, Serif.family, "Bold Italic" if bold else "Italic", B.slant(R, I, whole), out, others=others))
