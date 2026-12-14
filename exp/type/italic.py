"""Apex Sans's italic: a cursive one, as a humanist sans has.

Go's italic is the roman leaning, with a one-storey a. This is an
italic as Bigelow and Holmes make one for a sans: not a narrow face, and
without the strokes a pen comes in and goes out by, but with the letters
of a bowl or an arch made as a hand makes them. An arch leaves its stem
low and thin and goes over to the next (h m n r); a u is that turned
about. One bowl is an a's, a d's, a g's and a q's: level from the top of
its stem, round, and up into the stem again as a u's is; turned about it
is a b's and a p's. An f goes down under the line. The rest (c e o s, the
diagonals, i j l t) lean as the roman's do.

The letters are drawn by their middle lines, upright (`script.stroke`),
and slanted with the rest.
"""

import build as B
import script

X, UP, DOWN = 530, 771, -193
OVER = 12  # what a round stroke goes over a line by
# Left side, width, right side: the roman's sides, the letters a little
# under its widths.
FIT = {
    "a": (B.O, 462, B.L), "b": (B.L, 466, B.O), "d": (B.O, 466, B.L), "g": (B.O, 466, B.N), "p": (B.L, 466, B.O),
    "q": (B.O, 466, B.L), "h": (B.L, 428, B.N), "m": (B.L, 728, B.N), "n": (B.L, 428, B.N), "r": (B.L, 290, 14),
    "u": (B.N, 428, B.L),
}
BRANCH = 0.40  # of the x-height: where an arch's middle line leaves its stem
# An arch's weight where it leaves, and how far until it is whole: by
# whether bold.
THIN = {False: (0.46, 190), True: (0.36, 230)}
# Of the way across: where an arch is highest, and a bowl lowest (from its
# stem).
PEAK, CUP = 0.60, 0.50
FOOT = 20  # an f's stem, under the line: the points this near it go down


class Pen:
    def __init__(self, bold, u):
        self.bold, self.u = bold, u
        down, across = B.STROKE[bold]
        self.down, self.across = down + B.MORE[bold], across
        self.top, self.bot = X + OVER - across / 2, -OVER + across / 2
        self.thin = THIN[bold]

    def stroke(self, way, thin=None):
        return [(x * self.u, y * self.u, f) for x, y, f in script.stroke(way, self.down, self.across, thin)]

    def stem(self, x, top, foot):
        return self.stroke([(x, top), (x, foot)])

    def arch(self, l, r, end=0, peak=PEAK):
        """From low in the stem at `l` over to one at `r`, and down it."""
        top = self.top
        x0, y0 = l + self.down * 0.10, X * BRANCH
        xm = l + (r - l) * peak
        rad = r - xm
        ys = top - rad * 1.02
        return [
            (x0, y0),
            ((x0 + (r - l) * 0.02, y0 + (top - y0) * 0.62), (x0 + (xm - x0) * 0.40, top), (xm, top)),
            ((xm + rad * 0.58, top), (r, ys + (top - ys) * 0.52), (r, ys)),
            (r, end),
        ]

    def turned(self, way, wide):
        """A line turned about: an n's arch is a u's cup."""
        t = lambda p: (wide - p[0], X - p[1])
        return [tuple(t(q) for q in p) if isinstance(p[0], tuple) else t(p) for p in way]

    def bowl(self, l, r):
        """An a's: from the top of the stem at `r`, round, and up into it."""
        top, bot = self.top, self.bot
        # a u's cup, which is drawn from its stem: from where it is lowest
        # back up into the stem, here
        join, (c1, c2, low) = self.turned(self.arch(l, r, peak=CUP), l + r)[:2]
        xm = l + (r - l) * 0.50
        ym = X * 0.50
        return [
            (r, top - 16),
            ((r - (r - xm) * 0.34, top - 2), (xm + (r - xm) * 0.42, top), (xm, top)),
            ((xm - (xm - l) * 0.60, top), (l, ym + (top - ym) * 0.56), (l, ym)),
            ((l, ym - (ym - bot) * 0.58), (low[0] - (low[0] - l) * 0.56, bot), low),
            (c2, c1, join),
        ]

    def letters(self):
        h = self.down / 2
        more = B.BOLD if self.bold else 0
        out = {}
        for ch, (left, wide, right) in FIT.items():
            # (a bold bowl has a join to keep open, a bold m two)
            wide += more + (0 if not self.bold else 10 if ch in "abdgpqm" else 0)
            l, r = h, wide - h
            if ch in "hn":
                cs = [self.stem(l, UP if ch == "h" else X, 0), self.stroke(self.arch(l, r), (self.thin, None))]
            elif ch == "m":
                m = wide / 2
                cs = [self.stem(l, X, 0), self.stroke(self.arch(l, m), (self.thin, None)), self.stroke(self.arch(m, r), (self.thin, None))]
            elif ch == "r":
                a = self.arch(l, l + (r - l) * 1.62)
                (c1, c2, p) = a[2]
                # as far as its shoulder, and cut there
                end = split(a[1][2], c1, c2, p, 0.34)
                cs = [self.stem(l, X, 0), self.stroke([a[0], a[1], end], (self.thin, None))]
            elif ch == "u":
                way = self.turned(self.arch(l, r), wide)
                cs = [self.stem(r, X, 0), self.stroke(way, (self.thin, None))]
            else:
                way = self.bowl(l, r)
                bowl = self.stroke(way, (None, self.thin))
                if ch in "bp":
                    bowl = self.stroke(self.turned(way, wide), (None, self.thin))
                    cs = [self.stem(l, UP if ch == "b" else X, 0 if ch == "b" else DOWN), bowl]
                elif ch == "g":
                    low = DOWN - OVER + self.across / 2
                    tail = [(r, X), (r, -36), ((r, -118), (r - 62, low), (r - 150, low)), ((r - 222, low), (l + 54, low + 22), (l + 18, low + 58))]
                    cs = [self.stroke(tail), bowl]
                else:
                    cs = [self.stem(r, UP if ch == "d" else X, DOWN if ch == "q" else 0), bowl]
            side = (left - (B.BOLD_SIDE if self.bold else 0)) * self.u
            lo, hi = B.extent(cs)
            out[ch] = (B.moved(cs, side - lo), (hi - lo) + side + (right - (B.BOLD_SIDE if self.bold else 0)) * self.u)
        return out


def split(a, b, c, d, t):
    """The first part of a curve, to `t` of it: its two handles and its end."""
    mix = lambda p, q: (p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t)
    ab, bc, cd = mix(a, b), mix(b, c), mix(c, d)
    abc, bcd = mix(ab, bc), mix(bc, cd)
    return ab, abc, mix(abc, bcd)


def footed(cs, u):
    """An f, its stem down to the descender's line."""
    return [[(x, DOWN * u if f & 1 and abs(y) < FOOT * u else y, f) for x, y, f in c] for c in cs]


def drawn(font, new, bold):
    """`new` (what `refit` made of the roman, by its glyphs) with the
    italic's own letters in it, and those that are one of them with an
    accent."""
    u = font["head"].unitsPerEm / 1000
    cmap = font.getBestCmap()
    letters = Pen(bold, u).letters()
    letters["f"] = (footed(new[cmap[ord("f")]][0], u), new[cmap[ord("f")]][1])
    return {**new, **B.kin(font, new, letters)}
