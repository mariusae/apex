#!/usr/bin/env python3
"""Apex Sans, Apex Serif (`serif.py`) and Apex Mono (`mono.py`), made from
the Go fonts (Bigelow & Holmes, BSD).

    uv run --with fonttools build.py OUTDIR

Go's sans keeps Arial's advance widths, so that a page set in one holds
in the other: its n and t are narrow, its E and S wide. This gives each
letter a width and sidebearings of its own (`ROMAN`), open ones, and
leaves its heights and the weight of its strokes as they are.

A glyph is stretched across, and then its outline taken in (or let out,
where it was narrowed) by what the stretch did to its strokes' weight
(`stretch`): so a stem, a bowl and a diagonal all weigh what they did.
The italics are the romans slanted, as Go's are, but for the `a`.

And what Go has not: the chevrons prompts are made of (`chevron`), and
round dots (`rounded`): a point, a comma's head, an i's dot. Go's own
square ones are in the font still, as stylistic set 1 (`ss01`).
"""

import logging
import math
import os
import sys
import unicodedata as ud

from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import Glyph, GlyphCoordinates
from fontTools.ttLib.tables.ttProgram import Program

import script

logging.disable(logging.CRITICAL)  # Go's post table has a byte too many

HERE = os.path.dirname(os.path.abspath(__file__))
GO = os.path.join(HERE, "../../crates/apex-client/assets/fonts/go")
VERSION = "0.130"
SLANT = math.tan(math.radians(11))

# The strokes' weight, down and across, per 1000 of the em, as measured.
STROKE = {False: (96, 72), True: (144, 90)}
# What a stem is heavier by than Go's: its bold is a stem and a half, which
# a screen of many pixels shows as less. (Lucida Grande's got 4% for it.)
MORE = {False: 0, True: 6}

# Beside a capital's stem, a bowl, a diagonal; a small letter's stem, and
# the stem an arch comes down to.
S, O, D = 92, 54, 10
L, N = 96, 91
# A figure is two spaces: columns of them line up, and an indent of spaces
# falls on them. A point is a space of the regular's; a bold one, whose
# dot is no wider by much, has less.
# By whether bold: what Lucida Grande has, as the small letters' sides and
# widths below are its own -- a line is as long in the one as in the
# other, and the text as large.
FIGURE, POINT = {False: 632, True: 660}, {False: 316, True: 256}
# What a figure was wide (Go's, as first fitted): it is as much wider as
# its room is.
FIGURED = 620

# A slash's sides (see `SLASH`).
SLASHED = 22

# Left side, width of the letter itself (None: as Go has it), right side.
ROMAN = {
    "a": (50, 478, 24), "b": (L, 478, O), "c": (O, 410, 48), "d": (O, 478, L), "e": (O, 440, 63),
    "f": (39, 340, -11), "g": (O, 478, N), "h": (L, 434, N), "i": (92, None, 91), "j": (-37, 250, 91),
    "k": (L, 466, 22), "l": (L, None, 13), "m": (L, 746, N), "n": (L, 434, N), "o": (O, 506, O),
    "p": (L, 478, O), "q": (O, 478, L), "r": (L, 290, 20), "s": (74, 364, 72), "t": (34, 301, 39),
    "u": (N, 434, L), "v": (D, 502, D), "w": (D, 754, D), "x": (43, 525, 45), "y": (D, 504, D), "z": (60, 450, 60),
    # the capitals too, but an I and a J, which are Go's own: with bars,
    # which the sans has not (`barless`)
    "A": (D, 668, D), "B": (S, 440, 42), "C": (52, 585, 56), "D": (S, 605, 52), "E": (S, 425, 24),
    "F": (S, 404, 39), "G": (52, 585, 86), "H": (S, 550, S), "I": (62, None, 62), "J": (30, None, 84),
    "K": (S, 542, 18), "L": (S, 428, 12), "M": (S, 676, S), "N": (S, 554, S), "O": (52, 676, 50),
    "P": (S, 442, 18), "Q": (52, 676, 50), "R": (S, 529, 10), "S": (49, 440, 50), "T": (9, 615, 8),
    "U": (87, 519, 87), "V": (11, 632, 11), "W": (1, 853, 1), "X": (17, 592, 17), "Y": (10, 602, 11), "Z": (46, 511, 47),
    "'": (54, None, 54), '"': (54, None, 54),
    # a grave that stands alone is around a word, as a quote is: with a
    # figure's room it stood off from what it is around. It leans, its
    # foot to the right, so the one after a word is further from it at
    # the letters' height than the one before, and has less at its left
    "`": (40, None, 90),
    "(": (62, None, 44), ")": (44, None, 62), "[": (64, None, 36), "]": (36, None, 64), "{": (50, None, 38), "}": (38, None, 50),
    # paths and flags are half of what apex shows: a slash that keeps
    # a path one word, a hyphen that is not a minus and does not run
    # into the next
    "/": (SLASHED, None, SLASHED), "\\": (SLASHED, None, SLASHED), "-": (62, 330, 62), "­": (62, 330, 62), "‐": (62, 330, 62),
}
# Not a figure, but a figure wide.
AS_FIGURE = "0123456789$*+=<>~#×÷−±¬≈≠≤≥≡€£¥¢"
# The sans's own, where the serif (which has the sans's points in its own
# room) keeps the above: Lucida Grande's again. Its signs have more room
# than a figure, and so has a caret; a hyphen is longer, and what
# encloses is closer. (An asterisk has a little less than its, and is
# off the word a pair of them is around.)
SIGNS, SIGN, STANDING = "+=<>×÷−±¬≈≠≤≥≡", 795, "^"
# And drawn as large as its are in that room, the upright ones as high
# again as they are made wide.
SIGNED, UPRIGHT = 578, "+<>×"

# The signs a program is read by, where Go's are a text's: drawn to be
# told apart at a text's size, each from what it is taken for.
# A grave that stands alone is no accent. It is told from a quote by its
# lean and its length: its top and its foot, how far its foot is to the
# right of its top, and its top's weight to the accent's.
TICK = (790, 520, 215, 1.3)
# A caret is a sign, not a circumflex: how wide it is in either weight,
# how high, and its stroke's weight to the circumflex's. Its top is the
# capitals', which it is beside (`^C`, `HEAD^`); over them it is an
# accent on nothing (`a^b`).
CARET = ({False: 530, True: 566}, 451, 1.06)
# An exclamation mark is told from an i, and an l, by being a wedge. Go's
# is an i upside down: as wide as its stem for a third of the way, with
# its dot. How wide it is at its top and at its foot, by one slope, and
# its dot to what that was.
BANG = {False: (146, 58, 1.06), True: (194, 82, 1.04)}
# A wedge has its width at the letters' height, and is further from them
# than a point: how much wider its room is, where it has a point's.
BANGED = 34
# And the wedge in a cell, where strokes are heavier.
CELLED = {False: (164, 64, 1), True: (212, 86, 1.04)}
# An at sign and a star are among small letters more than capitals
# (`user@host`, `a*b`), and are in the middle of them: the one is lower
# than Go's, which stands on the baseline as high as a capital (and does
# yet beside one: `capped`), the other on the line the signs are on,
# and larger.
AT, STAR = 75, 1.08
# A tilde's wave is as high again, and it is as wide in either weight.
WAVE, WAVED = 1.3, {False: 530, True: 556}
# A brace is told from a parenthesis, and from a bracket, by its point,
# and by the wave it comes to it in: from its hook each half comes in to
# its back, which leans out a little on the way down, and turns in to
# the point, where the two meet thin. The wave is a calm one, and the
# point short: a deep wave with a long point is a 3, or a xi, at a
# text's size. How wide it is in either weight; how far from the point
# its back is under the hook, and by the point, of that width; how far
# its hook's end is over its top; how far short of the middle a half
# comes to the point from; how much of its weight a half has there, and
# from how far; its weight along the line to its weight down it; and
# how far the point goes out past all that. It has four fifths of a
# stem's weight (Go's brace had seven eighths): a wave is more stroke
# than a parenthesis in a little more room, and at a stem's is a bold
# sign among light ones. A bold one is wider, and lighter by as much
# again, or its hooks close.
BRACE, BRACE_WEIGHT = {False: 340, True: 380}, {False: 0.80, True: 0.70}
CURL, BULGE, LIFT, NIB, TAPER, ACROSS, REACH = 0.43, 0.53, 8, 0.07, (0.5, 110), 0.87, 12
# A bracket is told from a parenthesis by its feet: how much longer they
# are (in the room it had: Lucida Grande's width still).
FOOT = 40
# A parenthesis is told from a stem beside it, an l's or a bar's, and
# from a bracket: it is round, an arc of a circle from end to end, and
# the two of a pair an oval round what they hold. Lucida Grande's is a
# text's, a shallow bow of a stem's weight, which among stems is one
# more, a little bent. It is a pen's stroke: how far it bows in either
# weight; its weight in the middle to a stem's (a bold one's is no more
# than its stem: more, and it is a crescent); how much of that it has at
# its ends, and from how far; and how flat it is in the middle, to the
# arc (more than 1, and it is upright there and turns at its ends, as a
# bracket does).
PAREN = ({False: 240, True: 248}, {False: 1.06, True: 0.92}, 0.5, 300, 1.0)
# What encloses goes as far under the line as a p does, where Go's stops
# short of it: a parenthesis that long can bow further.
DEEP = 193
# A slash is in a path more than it is a sign of division, and a path is
# one word: from as deep as what encloses to as high, it is steep and
# takes little room across, and has little at its sides (its foot is
# under the letter before it, its top over the next). How steep, in
# degrees, and its weight to Go's (its sides are `SLASHED`).
SLASH = (74, 1.15)
# An angle is a bracket in a program as often as a sign (`Vec<T>`,
# `<div>`): as high as the signs are, and this wide, in a figure's room,
# where a sign's width made of it two long arrows' heads.
ANGLES, ANGLED = "<>", 400
# A number sign is a grid, and Go's a figure wide: its counters are a
# pixel at a text's size. How wide it is, and its room.
HASH, HASHED = 636, 728
# A dollar's stroke leans, by this (the tangent of four degrees and a
# half), through an S that stands: Go's is upright, one more stem among
# the figures'.
DOLLAR = 0.079
LUCIDA = {
    "-": (72, 434, 73), "­": (72, 434, 73), "‐": (72, 434, 73), "*": (45, None, 45), "|": (148, None, 149),
    "(": (50, None, 36), ")": (36, None, 50), "[": (68, None, 24), "]": (24, None, 68), "{": (44, None, 34), "}": (34, None, 44),
    "&": (36, 619, 42), "!": (104, None, 104),
    # a J's hook is under the letter before it, but by a j's, and not by
    # its 90: an underscore before it would be in the hook
    "I": (S, None, S), "J": (-37, None, 90), "Ĳ": (S, None, 90),
}
# And its bold's, where that is not the regular's made bold by rule.
BOLDS = {
    "I": (90, None, 90), "J": (-34, None, 90), "Ĳ": (90, None, 90),
    "-": (96, 446, 97), "­": (96, 446, 97), "‐": (96, 446, 97), "/": (SLASHED, None, SLASHED), "\\": (SLASHED, None, SLASHED), "|": (136, None, 136),
    "a": (40, 515, 33), "c": (42, 444, 46), "e": (42, 485, 59), "f": (32, 400, -21), "k": (90, 520, 22), "m": (90, 795, 84),
    "o": (42, 554, 42), "r": (90, 342, 22), "s": (76, 421, 68), "t": (37, 330, 39), "v": (18, 556, 20), "w": (36, 792, 34),
    "x": (33, 527, 30), "y": (15, 556, 12), "z": (60, 477, 54),
    "A": (11, 713, 12), "B": (90, 498, 42), "C": (45, 626, 41), "D": (90, 658, 45), "E": (90, 475, 36), "F": (90, 455, 29),
    "G": (45, 622, 78), "H": (90, 600, 90), "K": (90, 606, 13), "L": (90, 476, 15), "M": (90, 727, 90), "N": (90, 588, 90),
    "O": (45, 733, 45), "P": (90, 497, 26), "Q": (45, 733, 45), "R": (90, 587, 13), "S": (48, 484, 39), "T": (11, 668, 11),
    "U": (84, 567, 84), "V": (11, 676, 11), "W": (10, 885, 9), "X": (23, 621, 23), "Y": (20, 646, 21), "Z": (52, 534, 59),
    "!": (60, None, 60),
    "(": (50, None, 42), ")": (42, None, 50), "[": (76, None, 22), "]": (22, None, 76), "{": (50, None, 40), "}": (40, None, 50),
}
# The sans's capitals, how high they were and are, and how heavy to what
# they were. Go's and Lucida Grande's are 723 and 103 where a small
# letter's stem is 96: a name in capitals, which a program is full of, is
# a sixth darker than one in small letters. They are near a small letter's
# weight, and as much shorter as a figure beside them does not show.
CAPS, CAPITAL, LIGHTER = 723, 700, 98 / 103
# How long its underscore is: Go's is a figure of its own's width.
UNDERSCORE = 500
# An underscore's drop from the baseline, and how far over the next it is.
DROP, JOIN = 96, 6
AS_SPACE = ".,:;·|!"
# The same letter in another script.
LIKE = dict(zip("АВЕЅІЇЈКМНОРСТХаеорсухѕіјԁΑΒΕΖΗΙΚΜΝΟΡΤΥΧοЀЁѐёї", "ABESIIJKMHOPCTXaeopcyxsijdABEZHIKMNOPTYXoEEeei"))
LIKE.update({"ı": "i", "ĸ": "k", "ſ": "f", "ﬁ": None, "ﬂ": None})
# What a bold letter is wider by, and what it takes back at each side.
BOLD = 50
BOLD_SIDE = 6


# The prompts' chevrons, Go's own small ones (`›`) grown up: one stroke,
# bent, its ends cut square across it. Higher than a small letter, and
# heavier: a prompt is what the eye goes back up a terminal by. They are
# on the line the signs are on (`>`, `-`), and a cell wide: Menlo's, here
# and in the serif, and in the mono its own.
CELL = 1233  # of 2048
AXIS = 289
RISE, RUN = 318, 238  # the stroke's middle, from its bend to an end
CHEVRONS = {  # what it weighs in either weight, and which way it looks
    "❯": (118, 152, 1), "❮": (118, 152, -1),  # heavy angle quotation marks
    "❱": (156, 182, 1), "❰": (156, 182, -1),  # the heavier
}

# A round dot across, to the side of the square it is for: as much ink (2
# over the root of pi, 1.13), and a little for the corners it has not.
ROUND = 1.15
# A comma is told from a point by its tail, and a semicolon from a colon:
# a hair under a dot is a speck at a text's size, and Go's tail thins to
# two fifths of a stem. The tail is a stroke: how far out past the head's
# middle its end is, and how wide that end is cut, in the head's radius;
# where its inner side leaves the head, and how far that side is led
# before it turns; and how much longer the comma is than Go's.
TAIL, TAILED = (1.42, 0.56, -0.5, 0.19), 24
# A square is a dot, of a letter or a point, from this to this a side: to
# `ROUNDS`, where it is to be made round (a bold mono's point is wide).
DOT = (78, 165)
ROUNDS = 190
NOT_DOTS = "#░▒▓▫\N{REPLACEMENT CHARACTER}"
SQUARE = "ss01"

# A colon between two figures (a time's, 19:03:47) is in the middle of
# the figures' height, not of a small letter's, where it sits a tenth of
# the em low: another glyph, put in its place by the font where the
# text is (`calt`, which joins nothing: a glyph for a glyph). A place in
# a file is no time -- `main.rs:12:5` -- and none of its colons is
# raised: one that follows figures after a colon left low is left low.
FIGURED_COLON, FIGURES_HIGH, CHAIN = "colon.fig", 723, 10
# And the x that says a number is in sixteens, `0x1F`: raised the same
# way, it is no digit of the number's and no letter of a word's. Only
# there: after a 0 that begins a number, before a digit of sixteen --
# not `10x10`, `a0x1`, `2.0x`.
HEX_X, HEX, WORD = "x.hex", "0123456789abcdefABCDEF", "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_."
# A letter as high as a small one is, raised, has its head at the
# figures' and reads as hung from it: this x is smaller (of a small
# letter's 530), with room over it and under. Its strokes are given
# back half of what the scaling took of them: all of it, and a small
# letter is a bold one among the figures, its serifs run together.
HEX_HIGH, HEX_KEPT = 440, 0.5
# Two signs side by side are one, `->` and `>=` and `||`, and each has
# Lucida Grande's room, which is a text's: there they are two. Beside
# another, a sign has no more than this at that side (these have; those
# are only beside, and what encloses is: the ! of `cfg!(`, a closure's
# bars), as a glyph of its own with that side less, the other, or both. A hyphen beside a hyphen is as it was: a flag's two
# are two. A bar keeps more: two strokes that near are one stroke.
NEAR, NEARED, BESIDE, NEARS = {"|": 70}, "+=<>-|!~^", "*&%/:()[]{}", ("left", "right", "both")
NEAR.update({ch: 55 for ch in NEARED if ch not in NEAR})
# And what encloses nothing is this far apart, or `()` is an oval and
# the feet of `[]` meet.
APART, ENCLOSING, APARTS = 110, ("()", "[]", "{}"), "apart"
# What stands between small letters, or round them, is in the middle of
# their height, and low among capitals: there it is in the middle of
# theirs, moved and not drawn again, and so as wide (`case`, and `calt`
# where the text is in capitals: `capped`). A dash is between capitals,
# or a capital and a figure (`UTF-8`), and neither of them a word's that
# goes on in small letters (`X-Forwarded-For`); not between figures (a
# date), but for one that follows such a dash (`ISO-8859-1`). What
# encloses is raised both or neither: round no more than `ENCLOSED`
# characters, two capitals at the least among them and no small letter
# -- and not right after a small letter, whose call or whose type it is
# (`f(MAX)`, `Vec<ID>`). An angle has no space in it, or it is a sign
# of less and one of more, and beside another is half of a shift.
CAPPED, DASHES, ENCLOSED = "cap", "-\u2010\u2011\u00ad\u2013\u2014", 16
ENCLOSERS = ("()", "[]", "{}", "<>", "«»", "‹›")
AMONG = " _.,:;/&+*#'\"`’‘“”@!?%=$|~^\\·•×" + DASHES


def base_of(ch):
    """`ch` without its accents, where it is a letter with them."""
    d = ud.normalize("NFD", ch)
    return d[0] if len(d) > 1 and d[0].isalpha() else None


def contours(g):
    out, at = [], 0
    for end in g.endPtsOfContours:
        out.append([(x, y, f) for (x, y), f in zip(g.coordinates[at : end + 1], g.flags[at : end + 1])])
        at = end + 1
    return out


def put(g, cs):
    g.endPtsOfContours, pts, flags = [], [], []
    for c in cs:
        pts += [(round(x), round(y)) for x, y, _ in c]
        flags += [f for _, _, f in c]
        g.endPtsOfContours.append(len(pts) - 1)
    g.coordinates, g.flags = GlyphCoordinates(pts), bytearray(flags)
    g.numberOfContours = len(cs)
    g.program = Program()
    g.program.fromBytecode(b"")


def ink(c):
    """Whether `c` is an outline of ink, and not of a hole in it."""
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(c, c[1:] + c[:1])) < 0


def extent(cs):
    xs = [x for c in cs for x, _, _ in c]
    return (min(xs), max(xs)) if xs else (0, 0)


def stretch(cs, k, stroke):
    """`cs` `k` times as wide, its strokes the weight they were.

    Each side of the outline (a TrueType one has its ink on its right) is
    moved in by half of what the stretch added to a stroke lying along
    it: nothing for one that runs across, all of it for a stem, between
    them for a diagonal. Its corners are where the moved sides meet."""
    down, across = stroke

    def taken(i, p, nx, ny, l, on):
        weight = across + (down - across) * abs(nx)
        return weight * (math.hypot(k * nx, ny) - 1) / 2

    return offset(cs, k, taken)


def offset(cs, k, taken):
    """`cs` `k` times as wide, each side of it then moved in by what
    `taken` says of it: which it is, from where, its normal, its length, and
    whether both its ends are on the outline."""
    out = []
    for c in cs:
        p = [(x * k, y) for x, y, _ in c]
        n = len(p)
        sides = []  # each point's side on to the next: its inward normal, how far it moves
        for i in range(n):
            j = (i + 1) % n
            while p[j] == p[i] and j != i:
                j = (j + 1) % n
            dx, dy = p[j][0] - p[i][0], p[j][1] - p[i][1]
            l = math.hypot(dx, dy) or 1
            nx, ny = dy / l, -dx / l
            sides.append((nx, ny, taken(i, p[i], nx, ny, l, c[i][2] & c[j][2] & 1)))
        new = []
        for i in range(n):
            (ax, ay, a), (bx, by, b) = sides[i - 1], sides[i]
            cross = ax * by - ay * bx
            if abs(cross) < 0.15:  # a smooth join: along the normal
                mx, my = ax + bx, ay + by
                l = math.hypot(mx, my) or 1
                dx, dy = mx / l * (a + b) / 2, my / l * (a + b) / 2
            else:
                dx, dy = (a * by - b * ay) / cross, (ax * b - bx * a) / cross
            most = 3 * max(abs(a), abs(b))
            l = math.hypot(dx, dy)
            if l > most > 0:
                dx, dy = dx * most / l, dy * most / l
            new.append((p[i][0] + dx, p[i][1] + dy, c[i][2]))
        out.append(new)
    return out


def closed(star):
    """An asterisk without the hole in its middle: each ray run on to the
    centre, and the ground between them there filled. (At a text's size
    the hole is less than a pixel, and only greys it.)"""
    far = lambda p, c: math.hypot(p[0] - c[0], p[1] - c[1])
    pts = [p for c in star for p in c]
    mid = [sum(p[i] for p in pts) / len(pts) for i in (0, 1)]
    out, hub = [], []
    most = max(far(p, mid) for p in pts)
    for c in star:
        tip = [far(p, mid) > most / 2 for p in c]
        n = len(c)
        # round from where the ray's end begins: its end, then its root
        at = next(i for i in range(n) if tip[i] and not tip[i - 1])
        c, tip = c[at:] + c[:at], tip[at:] + tip[:at]
        end = [p for p, t in zip(c, tip) if t]
        root = [p for p, t in zip(c, tip) if not t]
        hub += [root[0], root[-1]]
        out.append(end + [root[0], (*mid, 1), root[-1]])
    hub.sort(key=lambda p: -math.atan2(p[1] - mid[1], p[0] - mid[0]))
    return out + [hub]


def taller(cs, k, weight):
    """`cs` `k` times as high about its middle, its strokes the weight
    they were: `stretch`, on its side."""
    ys = [y for c in cs for _, y, _ in c]
    mid = (min(ys) + max(ys)) / 2
    side = [[(y - mid, x, f) for x, y, f in reversed(c)] for c in cs]
    return [[(x, y + mid, f) for y, x, f in reversed(c)] for c in stretch(side, k, (weight, weight))]


def brace(foot, top, wide, down, across):
    """A left brace `wide` wide from `foot` to `top`, its point at 0: its
    upper half a pen's stroke from the hook's end to the point, and the
    lower the same, turned over."""
    mid = (top + foot) / 2
    high = top - across / 2 - mid
    y = lambda f: top - across / 2 - f * high
    x = lambda f: REACH + f * (wide - REACH)
    way = [
        (wide, y(0) + LIFT),
        ((x(0.58), y(0) + LIFT * 0.3), (x(CURL), y(0.05)), (x(CURL), y(0.24))),
        ((x(CURL), y(0.44)), (x(BULGE), y(0.50)), (x(BULGE), y(0.74))),
        ((x(BULGE), y(0.88)), (x(0.44), y(1 - NIB)), (0, mid)),
    ]
    upper = script.stroke(way, down, across, (None, TAPER))
    return [upper, [(x, 2 * mid - y, f) for x, y, f in upper][::-1]]


def paren(foot, top, bow, down, tip, far, flat):
    """A left parenthesis from `foot` to `top`, its middle at 0: a pen's
    stroke `down` heavy there and `tip` of it at its ends."""
    mid, half = (top + foot) / 2, (top - foot) / 2
    # an arc of a circle through its ends and its middle, its handle at
    # the middle `flat` times as long as that has
    r = (half * half + bow * bow) / (2 * bow)
    a = math.asin(half / r)
    k = 4 / 3 * math.tan(a / 4) * r
    dx, dy = k * math.sin(a), k * math.cos(a)
    way = [
        (bow, top),
        ((bow - dx, top - dy), (0, mid + k * flat), (0, mid)),
        ((0, mid - k * flat), (bow - dx, foot + dy), (bow, foot)),
    ]
    c = script.stroke(way, down, down * 0.8, ((tip, far), (tip, far)))
    # (its ends are cut across the stroke, and so go a little over)
    over = (max(y for _, y, _ in c) - min(y for _, y, _ in c)) / (top - foot)
    return [[(x, mid + (y - mid) / over, f) for x, y, f in c]]


def wedge(cs, u, top, foot, k):
    """An exclamation mark, or one upside down, or two: each stroke a
    wedge from `top` wide to `foot`, each dot `k` times what it was,
    where it stood."""
    out = []
    for c in cs:
        (x0, x1), ys = extent([c]), [y for _, y, _ in c]
        mid, low, high = (x0 + x1) / 2, min(ys), max(ys)
        if len(c) == 4:
            # (its outer edge is where it was: the baseline, or the top of
            # a small letter)
            edge = low if low < 100 * u else high
            out.append([(mid + (x - mid) * k, edge + (y - edge) * k, f) for x, y, f in c])
            continue
        across = lambda at: max(x for x, y, _ in c if y == at) - min(x for x, y, _ in c if y == at)
        wide = {low: top, high: foot} if across(low) > across(high) else {low: foot, high: top}
        out.append([(mid + (1 if x > mid else -1) * wide[y] * u / 2, y, f) for x, y, f in c if y in wide])
    return out


def dollar(cs, lean):
    """A dollar sign whose stroke leans: Go's S without its stroke, the
    counters the stroke closed open again, and the stroke over it, as
    heavy as it was in them."""
    outer = next(c for c in cs if ink(c))
    holes = [c for c in cs if c is not outer]
    ys = [y for _, y, _ in outer]
    low, high = min(ys), max(ys)
    ends = [x for x, y, _ in outer if y in (low, high)]
    at, wide = (min(ends) + max(ends)) / 2, max(ends) - min(ends)
    # the stroke's ends, over the S and under it, are the stroke's
    outer = [p for p in outer if p[1] not in (low, high)]
    upright = lambda c: [(i, a, b) for i, (a, b) in enumerate(zip(c, c[1:] + c[:1])) if a[0] == b[0] and a[2] & b[2] & 1]
    for hole in holes:
        # its side that is the stroke's, and the rest of it from there
        i, a, b = max(upright(hole), key=lambda e: abs(e[1][1] - e[2][1]))
        rest = hole[i + 1 :] + hole[: i + 1]
        # and the S's side the stroke was, at its other side: across it
        # from the one to the other
        lo, hi = sorted((a[1], b[1]))
        over = lambda e: min(e[1][1], e[2][1]) < hi and max(e[1][1], e[2][1]) > lo and (e[1][0] - at) * (a[0] - at) < 0
        j, c, _ = min((e for e in upright(outer) if over(e)), key=lambda e: abs(e[1][0] - a[0]))
        wide = min(wide, abs(c[0] - a[0]))
        outer = outer[: j + 1] + rest + outer[j + 1 :]
    mid = (low + high) / 2
    to = lambda x, y: (x + (y - mid) * lean, y, 1)
    left, right = at - wide / 2, at + wide / 2
    return [outer, [to(left, low), to(left, high), to(right, high), to(right, low)]]


def stands(cs):
    """An at sign whose ring stands: Go's leans as an italic does, ring
    and letter, and among upright letters is the one that does. By the
    ring's own lean, from its foot to its top."""
    on = [p for p in cs[0] if p[2] & 1]
    top, foot = max(on, key=lambda p: p[1]), min(on, key=lambda p: p[1])
    lean = (top[0] - foot[0]) / (top[1] - foot[1])
    mid = (top[1] + foot[1]) / 2
    return [[(x - (y - mid) * lean, y, f) for x, y, f in c] for c in cs]


def centre(cs):
    """The middle of `cs`, across and up."""
    ys = [y for c in cs for _, y, _ in c]
    return sum(extent(cs)) / 2, (min(ys) + max(ys)) / 2


def signs(font, u, weight, bold, which="`^~{}[]()|/\\$@", upright=None, braced=BRACE, caps=CAPS, deep=None):
    """The signs of `which` drawn anew, by `font`'s glyphs (see `TICK`
    and what follows it); those of `upright` as high again as they are to
    be made this wide. A brace is `braced` wide. What encloses goes
    `deep` under the line, where that is not as deep as it was."""
    cmap, glyf = font.getBestCmap(), font["glyf"]
    was = lambda ch: contours(glyf[cmap[ord(ch)]])
    out = {}
    # how far what encloses goes, in the em's thousandths
    def reach(ch):
        ys = [y / u for c in was(ch) for _, y, _ in c]
        return (-deep if deep else min(ys)), max(ys)

    if "$" in which:
        out[cmap[ord("$")]] = dollar(was("$"), DOLLAR)
    if "@" in which:
        out[cmap[ord("@")]] = stands(was("@"))
    for ch, way in (("/", 1), ("\\", -1)):
        if ch in which:
            (c,) = was("/")
            foot, top = reach("(")
            steep, more = SLASH
            high = max(y for _, y, _ in c)
            t = sorted(x for x, y, _ in c if y == high)
            wide, run = (t[-1] - t[0]) / u * more, (top - foot) / math.tan(math.radians(steep))
            k = [(0, foot), (run, top), (run + wide, top), (wide, foot)]
            k = k if way > 0 else [(run + wide - x, y) for x, y in reversed(k)]
            out[cmap[ord(ch)]] = [[(x * u, y * u, 1) for x, y in k]]
    if "`" in which:
        (c,) = was("`")
        top, foot, lean, more = TICK
        high = max(y for _, y, _ in c)
        t = sorted(x for x, y, _ in c if y == high)
        b = sorted(x for x, y, _ in c if y != high)
        wt, wb = (t[-1] - t[0]) * more, b[-1] - b[0]
        out[cmap[ord("`")]] = [[(lean * u + wb, foot * u, 1), (lean * u, foot * u, 1), (0, top * u, 1), (wt, top * u, 1)]]
    if "^" in which:
        (c,) = was("^")
        wide, high, more = CARET
        top, foot = caps, caps - high
        ys = [y for _, y, _ in c]
        feet = sorted({x for x, y, _ in c if y == min(ys)})
        t = (feet[1] - feet[0]) * math.cos(math.atan2((feet[-1] - feet[0]) / 2, max(ys) - min(ys))) * more
        w, top, foot = wide[bold] * u, top * u, foot * u
        a = math.atan2(w / 2, top - foot)
        leg, inner = t / math.cos(a), top - t / math.sin(a)
        out[cmap[ord("^")]] = [[(0, foot, 1), (w / 2, top, 1), (w, foot, 1), (w - leg, foot, 1), (w / 2, inner, 1), (leg, foot, 1)]]
    if "~" in which:
        out[cmap[ord("~")]] = taller(was("~"), WAVE, weight)
    if "{" in which:
        down = stem(was("H"), FIGURES_HIGH * u / 4) / u * BRACE_WEIGHT[bold]
        wide = braced[bold]
        cs = brace(*reach("{"), wide, down, down * ACROSS)
        out[cmap[ord("{")]] = [[(x * u, y * u, f) for x, y, f in c] for c in cs]
        out[cmap[ord("}")]] = [[((wide - x) * u, y * u, f) for x, y, f in c][::-1] for c in cs]
    if "(" in which:
        bow, heavy, tip, far, straight = PAREN
        cs = paren(*reach("("), bow[bold], stem(was("H"), FIGURES_HIGH * u / 4) / u * heavy[bold], tip, far, straight)
        wide = max(x for c in cs for x, _, _ in c)
        out[cmap[ord("(")]] = [[(x * u, y * u, f) for x, y, f in c] for c in cs]
        out[cmap[ord(")")]] = [[((wide - x) * u, y * u, f) for x, y, f in c][::-1] for c in cs]
    for ch, way in (("[", 1), ("]", -1)):
        if ch in which:
            cs = was(ch)
            xs = sorted({round(x * way) for c in cs for x, _, _ in c})
            edge = next(x for x in xs if x > xs[0] + 20 * u)  # the stem's far side
            out[cmap[ord(ch)]] = [[(x + way * FOOT * u if x * way > edge + 10 * u else x, y, f) for x, y, f in c] for c in cs]
    for ch in "[]|":
        if ch in which and deep:
            # (its foot, and what is at its foot, that much lower)
            cs = out.get(cmap[ord(ch)]) or was(ch)
            low = min(y for c in cs for _, y, _ in c)
            out[cmap[ord(ch)]] = [[(x, y - (deep * u + low) if y < 0 else y, f) for x, y, f in c] for c in cs]
    for ch, wide in (upright or {}).items():
        cs = was(ch)
        lo, hi = extent(cs)
        high = lambda cs: max(y for c in cs for _, y, _ in c) - min(y for c in cs for _, y, _ in c)
        to = high(cs) * wide * u / (hi - lo)
        k = to / high(cs)
        for _ in range(6):
            k *= to / high(taller(cs, k, weight))
        out[cmap[ord(ch)]] = taller(cs, k, weight)
    return out


class Sans:
    """How a face is made of the one it is from: what `refit` asks. The
    serif is another (`serif.py`)."""

    family = "Apex Sans"

    def __init__(self, bold, u, figure=None):
        self.bold, self.u = bold, u
        self.stroke = tuple(s * u for s in STROKE[bold])
        self.more = MORE[bold] * u
        # a figure's room, a space's, a point's: its own, or as asked
        # (the serif's are not these)
        self.own = not figure
        self.figure = figure or FIGURE[bold]
        self.space, self.point = self.figure / 2, self.figure / 2 if figure else POINT[bold]

    def room(self, ch):
        """How wide the room is that `ch` is put in the middle of, if it
        is put in one."""
        if self.own and ch == "#":
            return HASHED
        if self.own and ch in SIGNS and ch not in ANGLES:
            return SIGN
        if ch in STANDING:
            return self.figure
        if self.own and ch in LUCIDA:
            return None
        if ch == "!":
            return self.point + BANGED
        return self.figure if ch in AS_FIGURE else self.point if ch in AS_SPACE else None

    def wide(self, ch):
        """How wide `ch` itself is made in its room, where that is not
        as wide as it was."""
        if self.own and ch in ANGLES + "#":
            return HASH if ch == "#" else ANGLED
        return WAVED[self.bold] if ch == "~" else SIGNED if self.own and ch in SIGNS else None

    def stretch(self, cs, k, ch=""):
        down, across = self.stroke

        def taken(i, p, nx, ny, l, on):
            weight = across + (down - across) * abs(nx)
            return (weight * (math.hypot(k * nx, ny) - 1) - self.more * abs(nx)) / 2

        if not self.more:
            return stretch(cs, k, self.stroke)
        # (a dot is no stroke: it is the dot it was)
        dot = lambda c: len(c) == 4 and all(max(p[i] for p in c) - min(p[i] for p in c) < DOT[1] * self.u for i in (0, 1))
        return [(stretch([c], k, self.stroke) if dot(c) else offset([c], k, taken))[0] for c in cs]

    def design(self, ch):
        return design(ch, self.bold, self.own)

    def rest(self, ch, cs, adv):
        """A letter not in the table: how many times as wide it is to be,
        and its sides."""
        lo, hi = extent(cs)
        side = (14 if ch.islower() else 8) * self.u
        return 1.04 if ch.islower() else 1.0, lo + side, adv - hi + side

    def fit(self, cs, width, ch=""):
        """`cs` stretched to be `width` wide, strokes and all."""
        return self.stretch(cs, self.times(cs, width, ch), ch)

    def times(self, cs, width, ch=""):
        """How many times as wide `cs` is to be stretched to be `width`."""
        lo, hi = extent(cs)
        k = width / (hi - lo)
        for _ in range(6):
            a, b = extent(self.stretch(cs, k, ch))
            k *= width / (b - a)
        return k


def moved(cs, dx):
    return [[(x + dx, y, f) for x, y, f in c] for c in cs]


def barless(cs, u):
    """An I or a J (or both, or one with an accent) without its bars: what
    of them is outside the stem is brought in to it. Go has them to tell
    an I from an l, and its l has a tail, which is enough; among capitals
    a barred I is the one slab letter, as wide as two. An accent is over
    the stem (Go's J has it over the middle of the bar)."""
    cap, bar = CAPS * u, 106 * u
    out, marks, at = [], [], None
    for c in cs:
        # the stem: its sides are the longest up and down
        sides = [(abs(a[1] - b[1]), a[0]) for a, b in zip(c, c[1:] + c[:1]) if a[0] == b[0] and a[2] & b[2]]
        sides = sorted({x for l, x in sides if l > cap / 2})
        if len(sides) != 2:
            marks.append(c)
            continue
        lo, hi = sides
        at = (lo + hi) / 2
        k = []
        for x, y, f in c:
            if -2 <= y <= bar or cap - bar <= y <= cap + 2:
                x = min(max(x, lo), hi)
            k.append((x, y, f))
        # and what is now nothing, or only on the way
        k = [p for i, p in enumerate(k) if p != k[i - 1]]
        mid = lambda a, p, b: a[2] & p[2] & b[2] and a[0] == p[0] == b[0]
        out.append([p for i, p in enumerate(k) if not mid(k[i - 1], p, k[(i + 1) % len(k)])])
    if marks and out and min(y for c in marks for _, y, _ in c) > cap:
        lo, hi = extent(marks)
        marks = moved(marks, at - (lo + hi) / 2)
    return out + marks


def design(ch, bold, own=True):
    """`ch`'s sides and width, in the em's thousandths, if it has any:
    the sans's `own`, or as the serif takes them."""
    if own and bold and ch in BOLDS:
        return BOLDS[ch]
    d = own and LUCIDA.get(ch) or ROMAN.get(ch)
    if d and bold:
        l, w, r = d
        if ch not in "/\\-­‐":
            w = None if w is None else w + (BOLD + 10 if ch in "mMwW" else BOLD)
            l, r = l - BOLD_SIDE, r - BOLD_SIDE
        d = (l, w, r)
    return d


def refit(font, face, shapes=None):
    """The letters refitted: what each glyph was, and its outline and
    advance now."""
    u = face.u
    cmap, glyf, hmtx = font.getBestCmap(), font["glyf"], font["hmtx"]
    was = {g: contours(glyf[g]) if glyf[g].numberOfContours > 0 else [] for g in font.getGlyphOrder()}
    was.update(signs(font, u, face.stroke[1], face.bold, upright={ch: SIGNED for ch in UPRIGHT if face.wide(ch)}, caps=CAPITAL if face.own else CAPS, deep=DEEP))
    was.update(shapes or {})
    star = closed(was[cmap[ord("*")]])
    mx, my = centre(star)
    was[cmap[ord("*")]] = [[(mx + (x - mx) * STAR, AXIS * u + (y - my) * STAR, f) for x, y, f in c] for c in star]
    for ch in "!¡‼":
        was[cmap[ord(ch)]] = wedge(was[cmap[ord(ch)]], u, *BANG[face.bold])
    if face.own:
        for c, g in cmap.items():
            ch = chr(c)
            b = base_of(ch) or ch
            if ch == "Ĳ" or (LIKE.get(b) or b) in ("I", "J"):
                was[g] = barless(was[g], u)
    new = {}

    def letter(g, d, ch):
        l, w, r = d
        cs = face.stretch(was[g], 1, ch) if w is None else face.fit(was[g], w * u, ch)
        lo, hi = extent(cs)
        return moved(cs, l * u - lo), (hi - lo) + (l + r) * u

    def centred(g, adv, k=1, to=None):
        lo, hi = extent(was[g])
        # a wide one is let in, so as not to touch the next
        most = (adv - 70) * u
        if to:
            cs = face.fit(was[g], min(most, to * u))
        else:
            cs = face.fit(was[g], min(most, (hi - lo) * k)) if hi - lo > most or k != 1 else face.stretch(was[g], 1)
        lo, hi = extent(cs)
        return moved(cs, (adv * u - (hi - lo)) / 2 - lo), adv * u

    for c, g in cmap.items():
        ch = chr(c)
        if ch in "  ":
            new[g] = ([], face.space * u)
        elif ch == "_":
            # under the letters, not at their feet, and one line with the
            # next (a little over it: edges that only meet show a seam)
            long = round(UNDERSCORE * u) if face.own else hmtx[g][0]
            ends = {0: -JOIN * u, hmtx[g][0]: long + JOIN * u}
            new[g] = ([[(ends[x], y - DROP * u, f) for x, y, f in c] for c in was[g]], long)
        elif face.room(ch):
            new[g] = centred(g, face.room(ch), face.figure / FIGURED if ch.isdigit() else 1, face.wide(ch))
        elif face.design(LIKE.get(ch) or ch):
            new[g] = letter(g, face.design(LIKE.get(ch) or ch), LIKE.get(ch) or ch)

    # (in the room they had)
    for ch, down in (("@", AT), ("¡", 0), ("‼", 0)):
        g = cmap[ord(ch)]
        new[g] = ([[(x, y - down * u, f) for x, y, f in c] for c in face.stretch(was[g], 1)], hmtx[g][0])

    # an i without its dot is as wide as one with it
    if 0x131 in cmap and cmap[0x131] in new:
        cs, adv = new[cmap[0x131]]
        new[cmap[0x131]] = (moved(cs, (new[cmap[ord("i")]][1] - adv) / 2), new[cmap[ord("i")]][1])

    # (Ukraine's has its dots out past its sides, as a Latin one's are)
    if face.own and 0x407 in cmap:
        new.pop(cmap[0x407], None)

    # an accented letter is its letter, the accent over the same place
    for c, g in cmap.items():
        ch = chr(c)
        b = base_of(ch)
        if g in new or not b or ord(b) not in cmap:
            continue
        bare = cmap.get(0x131) if b == "i" and was[g] and len(was[g]) >= 2 else cmap[ord(b)]
        if b == "j":
            continue
        bg = bare if bare in new else cmap[ord(b)]
        if bg not in new or not was[g]:
            continue
        blo, bhi = extent(was[bg])
        nlo, nhi = extent(new[bg][0])
        n = len(was[bg])

        def same(a, z):
            return len(a) == len(z) and all(abs(p[0] - q[0] - dx) <= 3 * u and abs(p[1] - q[1]) <= 3 * u for p, q in zip(a, z))

        body, marks = [], []
        for x in was[g]:
            hit = None
            for i, z in enumerate(was[bg]):
                if len(z) == len(x):
                    dx = x[0][0] - z[0][0]
                    if same(x, z):
                        hit = (i, dx)
                        break
            (body if hit else marks).append((x, hit))
        if len(body) != n:
            # its accent is one outline with it (a cedilla, an ogonek):
            # stretched as the letter was, and put where it is
            if ch.isalpha() and b.isascii():
                k = face.times(was[bg], nhi - nlo, b)
                cs = face.stretch(was[g], k, b)
                at = extent(face.stretch(was[bg], k, b))[0]
                new[g] = (moved(cs, nlo - at), new[cmap[ord(b)]][1])
            continue
        shift = body[0][1][1]
        mlo, mhi = extent([m for m, _ in marks]) if marks else (0, 0)
        mid = (mlo + mhi) / 2
        off = (mid - shift - blo) / (bhi - blo) * (nhi - nlo) + nlo - mid
        marks = moved([m for m, _ in marks], off)
        adv = new[bg][1]
        if ch in "ďľťĽ":  # its accent is beside it, and the next is after that
            adv = max(adv, extent(marks)[1] + 24 * u)
        new[g] = (new[bg][0] + marks, adv)

    # what is left of the letters: opened a little, in their own widths
    for c, g in cmap.items():
        ch = chr(c)
        if g in new or not was[g] or not ch.isalpha() or c > 0x2000:
            continue
        lo, hi = extent(was[g])
        k, left, right = face.rest(ch, was[g], hmtx[g][0])
        cs = face.fit(was[g], (hi - lo) * k, ch)
        a, b = extent(cs)
        new[g] = (moved(cs, left - a), left + (b - a) + right)
    if face.own:
        capitals(cmap, new, u)
    return was, new


def capitals(cmap, new, u):
    """The capitals of `new`, in any script, made `CAPITAL` high and
    `LIGHTER`: each scaled on the baseline, its sides as they were, and
    then let out to the weight it is to be. An accent over one is the
    accent it was, as far over it."""
    h = new[cmap[ord("H")]][0]
    lo, hi = extent(h)
    down = stem(h, CAPS * u / 4)
    across = stem([[(y, x, f) for x, y, f in c] for c in h], (lo + hi) / 2)
    k = (CAPITAL * u - across * LIGHTER) / (CAPS * u - across)
    out = lambda i, p, nx, ny, l, on: -(across + (down - across) * abs(nx)) * (LIGHTER - k) / 2
    up = across * (LIGHTER - k) / 2
    for g in {g for c, g in cmap.items() if ud.category(chr(c)) in ("Lu", "Lt") and g in new}:
        cs, adv = new[g]
        over = [min(y for _, y, _ in c) > (CAPS + 20) * u for c in cs]
        body, marks = [c for c, o in zip(cs, over) if not o], [c for c, o in zip(cs, over) if o]
        if not body:
            continue
        lo, hi = extent(body)
        body = offset([[(x * k, y * k, f) for x, y, f in c] for c in body], 1, out)
        a, b = extent(body)
        body = [[(x - a + lo, y + up, f) for x, y, f in c] for c in body]
        if marks:
            ma, mz = extent(marks)
            mid = (ma + mz) / 2
            dx = lo + (mid - lo) / (hi - lo) * (b - a) - mid
            marks = [[(x + dx, y - (CAPS - CAPITAL) * u, f) for x, y, f in c] for c in marks]
        new[g] = (body + marks, adv - (hi - lo) + (b - a))


def heavier(font, face, was, new):
    """The signs that were not refitted, their strokes as much heavier as
    the letters' are (`MORE`): each where it was."""
    for c, g in font.getBestCmap().items():
        if g not in new and was[g] and c < 0x2190:
            new[g] = (face.stretch(was[g], 1), font["hmtx"][g][0])


def kin(font, new, letters):
    """`letters` (each an outline and its advance) by the glyphs they are
    drawn for: a letter's own, and those that are it with an accent, or
    are it in another script, of `new` (what `refit` made). An accent
    stays over the same place of its letter; a letter that is one outline
    with its accent (an ogonek) is not here."""
    cmap, out = font.getBestCmap(), {}
    for c, g in cmap.items():
        ch = chr(c)
        b = LIKE.get(ch) or base_of(ch) or ch
        b = {"ı": "i"}.get(b, LIKE.get(b) or b)
        if g not in new or b not in letters or ord(b) not in cmap or ch == "ſ":
            continue
        was, (body, adv) = new[cmap[ord(b)]][0], letters[b]
        cs = new[g][0]
        if cs[: len(was)] != was:
            continue
        marks = cs[len(was) :]
        if marks:
            (a, z), (lo, hi), (ma, mz) = extent(was), extent(body), extent(marks)
            mid = (ma + mz) / 2
            marks = moved(marks, (mid - a) / (z - a) * (hi - lo) + lo - mid)
        out[g] = (body + marks, max(adv, new[g][1]) if ch in "ďľť" else adv)
    return out


def slanted(cs, dx):
    return [[(x + y * SLANT + dx, y, f) for x, y, f in c] for c in cs]


def chevron(weight, way, u, cell):
    """A chevron's outline: its stroke's two edges, met at the bend."""
    long = math.hypot(RISE, RUN)
    nx, ny = RISE / long * weight / 2, RUN / long * weight / 2
    tip = weight / 2 * long / RISE
    c = [(-nx, RISE - ny), (nx, RISE + ny), (RUN + tip, 0), (nx, -RISE - ny), (-nx, -RISE + ny), (RUN - tip, 0)]
    if way < 0:
        c = [(-x, y) for x, y in reversed(c)]
    lo, hi = min(x for x, _ in c), max(x for x, _ in c)
    return [[(x * u + (cell - (hi + lo) * u) / 2, (y + AXIS) * u, 1) for x, y in c]]


def add(font, ch, cs, cell):
    """A glyph Go has not, or has otherwise."""
    g = font.getBestCmap().get(ord(ch)) or f"uni{ord(ch):04X}"
    if g not in font.getGlyphOrder():
        font.setGlyphOrder(font.getGlyphOrder() + [g])
        font["glyf"][g] = Glyph()
    put(font["glyf"][g], cs)
    font["glyf"][g].recalcBounds(font["glyf"])
    font["hmtx"][g] = (cell, font["glyf"][g].xMin)
    for t in font["cmap"].tables:
        if t.isUnicode():
            t.cmap[ord(ch)] = g


def arc(x, y, r, a, b):
    """Round (x, y) clockwise from angle `a` to `b`, in degrees: the points
    after the first, which is on the outline, as the last is."""
    n = math.ceil((a - b) / 45)
    step = math.radians((a - b) / n)
    out = []
    for i in range(n):
        t = math.radians(a) - i * step
        out.append((x + r / math.cos(step / 2) * math.cos(t - step / 2), y + r / math.cos(step / 2) * math.sin(t - step / 2), 0))
        out.append((x + r * math.cos(t - step), y + r * math.sin(t - step), 1))
    return out


def comma(r, foot):
    """A round head at the origin, and from its right side a tail that
    sweeps under it and out past its left, down to `foot`: a stroke, cut
    across at its end, and not a hair (`TAIL`)."""
    out, cut, root, lead = TAIL
    tip, end = (-r * out + r * cut, foot), (-r * out, foot + r * cut)
    at = -math.degrees(math.acos(root))  # where the tail's inner side leaves the head
    x, y = r * math.cos(math.radians(at)), r * math.sin(math.radians(at))
    far = x + r * lead - end[0]
    return [
        (r, 0, 1), (r, foot + r - tip[0], 0), (*tip, 1),
        (*end, 1), (end[0] + far, end[1] + far, 0), (x, y, 1),
    ] + arc(0, 0, r, at, -360)[:-1]


def rounded(cs, lean, u):
    """`cs` with its square dots round, and its commas' heads; None if it
    has neither. `lean` is the italics' slant: their dots are round too,
    not slanted, and are where the square was."""
    out, hit = [], False
    for c in cs:
        up = [(x - y * lean, y, f) for x, y, f in c]
        xs, ys = [p[0] for p in up], [p[1] for p in up]
        left, right, foot, top = min(xs), max(xs), min(ys), max(ys)
        w, h, x = right - left, top - foot, (left + right) / 2
        small = ink(c) and DOT[0] * u < w < ROUNDS * u
        upright = all(min(a - left, right - a) < 2 * u for a in xs)
        if small and len(c) == 4 and upright and abs(w - h) < 36 * u:
            y = (foot + top) / 2
            out.append(arc(x + y * lean, y, (w + h) / 4 * ROUND, 0, -360))
        elif small and 10 <= len(c) <= 15 and 1.9 * w < h < 2.6 * w:
            # a comma, or one turned or mirrored: the head is the end
            # that is flat, the other the tail's tip
            flat = lambda y: [a for a, b, f in up if f & 1 and abs(b - y) < 2 * u]
            low, high = flat(foot), flat(top)
            down = max(low) - min(low) < 0.9 * w
            tip = (low if down else high)[0]
            sx, sy = 1 if tip < x else -1, 1 if down else -1
            # (longer at its tail, which is no higher for it: one that
            # goes up has its head lower)
            more = TAILED * u
            y = top - w / 2 if down else foot + w / 2 - more
            k = [(x + sx * a, y + sy * b, f) for a, b, f in comma(w / 2 * ROUND, w / 2 - h - more)]
            out.append([(a + b * lean, b, f) for a, b, f in (k if sx == sy else k[::-1])])
        else:
            out.append(c)
            continue
        hit = True
    return out if hit else None


def stem(cs, y):
    """How wide the first of `cs`'s ink is along the line at `y`: an H's
    stem, between its foot and its bar."""
    xs = []
    for c in cs:
        for (x0, y0, _), (x1, y1, _) in zip(c, c[1:] + c[:1]):
            if (y0 > y) != (y1 > y):
                xs.append(x0 + (y - y0) / (y1 - y0) * (x1 - x0))
    xs.sort()
    return xs[1] - xs[0]


def smaller(cs, high, weight, kept=1):
    """`cs` made `high` high about its middle, its strokes given back
    `kept` of the weight that took of them: scaled, and each side of it
    then moved out by half of that."""
    xs, ys = [x for c in cs for x, _, _ in c], [y for c in cs for _, y, _ in c]
    mx, my = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2

    def at(k):
        scaled = [[(mx + (x - mx) * k, my + (y - my) * k, f) for x, y, f in c] for c in cs]
        return offset(scaled, 1, lambda *side: -weight * (1 - k) / 2 * kept)

    lo, hi = 0.3, 1.0
    for _ in range(30):
        k = (lo + hi) / 2
        ys = [y for c in at(k) for _, y, _ in c]
        lo, hi = (lo, k) if max(ys) - min(ys) > high else (k, hi)
    return at(k)


def nearer(font, lean):
    """The signs that are nearer a sign beside them, and what encloses
    nothing, further apart, as glyphs of their own; and the lookups that
    put them there. None in a cell: there each has its place."""
    u = font["head"].unitsPerEm / 1000
    glyf, hmtx, cmap = font["glyf"], font["hmtx"], font.getBestCmap()
    if hmtx[cmap[ord("i")]][0] == hmtx[cmap[ord("m")]][0]:
        return ""
    ys = [y for c in contours(glyf[cmap[ord("+")]]) for _, y, _ in c]
    line = (min(ys) + max(ys)) / 2

    def sides(g):
        # (an italic's, where the signs are: on their line)
        xs = [x - (y - line) * lean for c in contours(glyf[g]) for x, y, _ in c]
        return min(xs), hmtx[g][0] - max(xs)

    def made(g, as_, left, right):
        """`g` with `left` less at its left side and `right` at its right."""
        new = f"{g}.{as_}"
        font.setGlyphOrder(font.getGlyphOrder() + [new])
        glyf[new] = Glyph()
        put(glyf[new], [[(x - left, y, f) for x, y, f in c] for c in contours(glyf[g])])
        glyf[new].recalcBounds(glyf)
        hmtx[new] = (hmtx[g][0] - left - right, glyf[new].xMin)
        return new

    signs = [cmap[ord(ch)] for ch in NEARED]
    # (not for a unit or two: an italic's side is not measured so finely)
    less = {cmap[ord(ch)]: [round(s - n * u) if s - n * u > 6 * u else 0 for s in sides(cmap[ord(ch)])] for ch, n in NEAR.items()}
    left, right = ([g for g in signs if less[g][i]] for i in (0, 1))
    both = [g for g in left if g in right]
    lefts = [made(g, NEARS[0], less[g][0], 0) for g in left]
    rights = [made(g, NEARS[1], 0, less[g][1]) for g in right]
    boths = [made(g, NEARS[2], *less[g]) for g in both]
    named = lambda gs: "[" + " ".join(gs) + "]"
    beside = signs + [cmap[ord(ch)] for ch in BESIDE]
    hyphen = cmap[ord("-")]
    hyphens = [g for g in [hyphen] + lefts + rights + boths if g.split(".")[0] == hyphen]
    turned = [f"{g}.{NEARS[1]}" for g in both]
    out = f"""  lookup nearer_right {{
    ignore sub {hyphen}' {hyphen};
    sub {named(right)}' {named(beside)} by {named(rights)};
  }} nearer_right;
  lookup nearer_left {{
    ignore sub {named(hyphens)} {named([g for g in hyphens if not g.endswith((NEARS[0], NEARS[2]))])}';
    sub {named(beside + lefts + rights + boths)} {named(left)}' by {named(lefts)};
    sub {named(beside + lefts + rights + boths)} {named(turned)}' by {named(boths)};
  }} nearer_left;
"""
    apart = []
    for a, b in ENCLOSING:
        a, b = cmap[ord(a)], cmap[ord(b)]
        more = round(APART * u - sides(a)[1] - sides(b)[0])
        if more > 0:
            a2, b2 = made(a, APARTS, 0, -(more // 2)), made(b, APARTS, more // 2 - more, 0)
            apart += [f"    sub {a}' {b} by {a2};", f"    sub {a2} {b}' by {b2};"]
    if apart:
        out += "  lookup apart {\n" + "\n".join(apart) + "\n  } apart;\n"
    return out


def capped(font, lean):
    """The dashes and what encloses, as they are among capitals, and the
    at sign, beside one, glyphs of their own (`CAPPED`); the lookups that put them there, and the feature
    that has them wherever it is on (`case`). After the signs are
    `nearer`: one that is, is so here too."""
    glyf, hmtx, cmap = font["glyf"], font["hmtx"], font.getBestCmap()
    order = set(font.getGlyphOrder())
    of = lambda chars: list(dict.fromkeys(cmap[ord(ch)] for ch in chars if ord(ch) in cmap))
    forms = lambda chars: [f for g in of(chars) for f in (g, *(f"{g}.{n}" for n in NEARS)) if f in order]
    named = lambda gs: "[" + " ".join(gs) + "]"
    caps = lambda gs: [f"{g}.{CAPPED}" for g in gs]
    middle = glyf[cmap[ord("H")]].yMax / 2
    all_ = [g for g in forms(DASHES + "".join(ENCLOSERS))]
    at = cmap[ord("@")]
    for g in all_ + [at]:
        # (as much up for a sign that is nearer as for itself)
        cs = contours(glyf[g])
        ys = [y for c in cs for _, y, _ in c]
        up, new = AT * font["head"].unitsPerEm / 1000 if g == at else middle - (min(ys) + max(ys)) / 2, f"{g}.{CAPPED}"
        font.setGlyphOrder(font.getGlyphOrder() + [new])
        glyf[new] = Glyph()
        put(glyf[new], [[(x + up * lean, y + up, f) for x, y, f in c] for c in cs])
        glyf[new].recalcBounds(glyf)
        hmtx[new] = (hmtx[g][0], glyf[new].xMin)

    kind = lambda k: list(dict.fromkeys(g for c, g in cmap.items() if ud.category(chr(c)) == k))
    capitals, small, figures = kind("Lu"), kind("Ll"), of("0123456789")
    small = [g for g in small if g not in capitals]
    dash = forms(DASHES)
    signs = forms(AMONG) + caps(dash) + [FIGURED_COLON]
    opens = forms("".join(a for a, _ in ENCLOSERS))
    out = [f"@capital = {named(capitals)};", f"@small = {named(small)};", "@capfig = [@capital @figure];",
           f"@dash = {named(dash)};", f"@dash_cap = {named(caps(dash))};", f"@open = {named(opens)};", f"@open_cap = {named(caps(opens))};",
           # (what may come before a capital, the count of them being of
           # what is enclosed, and not of what comes after)
           f"@uncounted = {named(figures + signs + opens + caps(opens))};"]
    opened, closed = [], []
    for i, (a, b) in enumerate(ENCLOSERS):
        others = [g for x in ENCLOSERS if x != a + b for g in forms(x)]
        inside = figures + [g for g in signs if a != "<" or g != cmap[ord(" ")]] + others + caps(others)
        out += [f"@open{i} = {named(forms(a))};", f"@open{i}_cap = {named(caps(forms(a)))};", f"@close{i} = {named(forms(b))};",
                f"@close{i}_cap = {named(caps(forms(b)))};", f"@in{i} = [@capital {' '.join(inside)}];"]
        opened.append(f"    ignore sub @small @open{i}';")
        if a == "<":
            opened += [f"    ignore sub @open{i} @open{i}';"] + [f"    ignore sub @open{i}' {f'@in{i} ' * n}@close{i} @close{i};" for n in range(2, ENCLOSED + 1)]
        opened += [f"    sub @open{i}' {f'@in{i} ' * n}@close{i} by @open{i}_cap;" for n in range(2, ENCLOSED + 1)]
        closed += [f"    sub @open{i}_cap {f'@in{i} ' * n}@close{i}' by @close{i}_cap;" for n in range(2, ENCLOSED + 1)]
    few = [f"    ignore sub @open_cap' {'@uncounted ' * i}@capital {'@uncounted ' * j}@capital;" for i in range(ENCLOSED - 1) for j in range(ENCLOSED - 1 - i)]
    run = [f"    sub @dash_cap {'@figure ' * n}@dash' @capfig by @dash_cap;" for n in range(1, CHAIN + 1)]
    look = lambda name, rules: [f"  lookup {name} {{", *rules, f"  }} {name};"]
    ways = ["    ignore sub @small @capital @dash';", "    ignore sub @dash' @capfig @small;",
            "    sub @capital @dash' @capfig by @dash_cap;", "    sub @figure @dash' @capital by @dash_cap;"]
    out += ["feature calt {", *look("capital_dashes", ways + run), *look("capital_opens", opened),
            *look("capital_few", few + ["    sub @open_cap' by @open;"]), *look("capital_closes", closed),
            *look("capital_at", [f"    sub @capital {at}' by {at}.{CAPPED};", f"    sub {at}' @capital by {at}.{CAPPED};"]), "} calt;",
            "feature case {", *(f"  sub {g} by {g}.{CAPPED};" for g in all_ + [at]), "} case;"]
    return "\n".join(out) + "\n"


def raised(font, lean):
    """The colon that goes between figures and the x of `0x`, as glyphs
    of their own, and the feature that puts them there; the signs that
    are `nearer`, and those raised among capitals (`capped`)."""
    u = font["head"].unitsPerEm / 1000
    glyf, hmtx, cmap = font["glyf"], font["hmtx"], font.getBestCmap()
    named = lambda chars: " ".join(cmap[ord(ch)] for ch in chars)
    cell = hmtx[cmap[ord("i")]][0] == hmtx[cmap[ord("m")]][0]
    weight = stem(contours(glyf[cmap[ord("H")]]), FIGURES_HIGH * u / 4)
    for ch, new, high in ((":", FIGURED_COLON, None), ("x", HEX_X, HEX_HIGH)):
        cs, adv = contours(glyf[cmap[ord(ch)]]), hmtx[cmap[ord(ch)]][0]
        if high:
            # (as far from its neighbours as the letter is, but in a cell)
            wide = lambda cs: max(x for c in cs for x, _, _ in c) - min(x for c in cs for x, _, _ in c)
            was, cs = wide(cs), smaller(cs, high * u, weight, HEX_KEPT)
            less = 0 if cell else was - wide(cs)
            cs, adv = [[(x - less / 2, y, f) for x, y, f in c] for c in cs], adv - less
        ys = [y for c in cs for _, y, _ in c]
        up = FIGURES_HIGH * u / 2 - (min(ys) + max(ys)) / 2
        font.setGlyphOrder(font.getGlyphOrder() + [new])
        glyf[new] = Glyph()
        put(glyf[new], [[(x + up * lean, y + up, f) for x, y, f in c] for c in cs])
        glyf[new].recalcBounds(glyf)
        hmtx[new] = (round(adv), glyf[new].xMin)
    colon, x, zero = (cmap[ord(ch)] for ch in ":x0")
    low = "\n".join(f"    ignore sub {colon} {' '.join(['@figure'] * n)} {colon}' @figure;" for n in range(1, CHAIN + 1))
    return f"""@figure = [{named("0123456789")}];
@sixteens = [{named(HEX)}];
@word = [{named(WORD)}];
feature calt {{
  lookup figured {{
{low}
    sub @figure {colon}' @figure by {FIGURED_COLON};
  }} figured;
  lookup sixteens {{
    ignore sub @word {zero} {x}' @sixteens;
    sub {zero} {x}' @sixteens by {HEX_X};
  }} sixteens;
{nearer(font, lean)}}} calt;
{capped(font, lean)}"""


def rounds(font, lean, more=(), first=""):
    """The font's dots made round, and the square ones kept as `SQUARE`; of
    glyphs no character has (`more`) too. `first`: a feature that comes
    before these, whose glyphs have dots as well."""
    u = font["head"].unitsPerEm / 1000
    glyf, hmtx = font["glyf"], font["hmtx"]
    cmap, was = font.getBestCmap(), {}
    # (a sign that is nearer the next has its dot still)
    also = {g for g in font.getGlyphOrder() if g == FIGURED_COLON or g.rsplit(".", 1)[-1] in NEARS}
    for g in sorted({g for c, g in cmap.items() if chr(c) not in NOT_DOTS and not 0x2500 <= c < 0x25A0} | set(more) | also, key=font.getGlyphID):
        cs = contours(glyf[g]) if glyf[g].numberOfContours > 0 else []
        new = rounded(cs, lean, u)
        if new:
            was[g] = cs
            put(glyf[g], new)
            glyf[g].recalcBounds(glyf)
            hmtx[g] = (hmtx[g][0], glyf[g].xMin)
    font.setGlyphOrder(font.getGlyphOrder() + [f"{g}.{SQUARE}" for g in was])
    for g, cs in was.items():
        sq = f"{g}.{SQUARE}"
        glyf[sq] = Glyph()
        put(glyf[sq], cs)
        glyf[sq].recalcBounds(glyf)
        hmtx[sq] = (hmtx[g][0], glyf[sq].xMin)
    subs = "\n".join(f"  sub {g} by {g}.{SQUARE};" for g in was)
    # the other letters first: their dots are square too, where both are on
    others = "\n".join(f"  sub {g.rsplit('.', 1)[0]} by {g};" for g in more)
    others = others and f"""feature {script.SET} {{
  featureNames {{ name "{script.NAME}"; name 1 0 0 "{script.NAME}"; }};
{others}
}} {script.SET};
"""
    addOpenTypeFeaturesFromString(font, f"""
languagesystem DFLT dflt;
languagesystem latn dflt;
languagesystem cyrl dflt;
languagesystem grek dflt;
{first}{others}feature {SQUARE} {{
  featureNames {{ name "Square dots"; name 1 0 0 "Square dots"; }};
{subs}
}} {SQUARE};
""")


def name(font, family, style):
    t = font["name"]
    t.names = []
    bold, italic = "Bold" in style, "Italic" in style
    full = family if style == "Regular" else f"{family} {style}"
    ps = f"{family.replace(' ', '')}-{style.replace(' ', '')}"
    for i, s in {
        0: "Made from the Go fonts, Copyright (c) 2016 Bigelow & Holmes Inc. and The Go Authors. Changes Copyright (c) 2026 Marius Eriksen and the Apex contributors.",
        1: family, 2: style, 3: f"{VERSION};{ps}", 4: full, 5: f"Version {VERSION}", 6: ps,
        9: "Kris Holmes and Charles Bigelow (Go); refitted for Apex",
        13: "Under the Go project's BSD license: see LICENSE beside the font.",
    }.items():
        t.setName(s, i, 3, 1, 0x409)
        t.setName(s, i, 1, 0, 0)
    font["head"].fontRevision = float(VERSION)
    font["head"].macStyle = (1 if bold else 0) | (2 if italic else 0)
    o = font["OS/2"]
    o.usWeightClass = 700 if bold else 400
    o.fsSelection = (0x20 if bold else 0) | (0x01 if italic else 0) or 0x40


def write(src, family, style, new, out, cell=CELL, more={}, others={}):
    import maths  # (which is drawn with what is here)

    font = TTFont(os.path.join(GO, src), recalcBBoxes=True, recalcTimestamp=False)
    glyf, hmtx = font["glyf"], font["hmtx"]
    for g, (cs, adv) in new.items():
        if cs:
            put(glyf[g], cs)
            glyf[g].recalcBounds(glyf)
        hmtx[g] = (round(adv), glyf[g].xMin if cs else 0)
    for g in font.getGlyphOrder():  # no instructions: they were for the old widths
        if g not in new and glyf[g].numberOfContours > 0:
            glyf[g].program = Program()
            glyf[g].program.fromBytecode(b"")
    bold = "Bold" in style
    for ch, (w, b, way) in CHEVRONS.items():
        cs = chevron(b if bold else w, way, font["head"].unitsPerEm / 1000, cell)
        add(font, ch, slanted(cs, -AXIS * font["head"].unitsPerEm / 1000 * SLANT) if "Italic" in style else cs, cell)
    for ch, cs in more.items():  # in place of Go's, where it has one
        add(font, ch, cs, cell)
    fixed = hmtx[font.getBestCmap()[ord("i")]][0] == hmtx[font.getBestCmap()[ord("m")]][0]
    for ch, (cs, adv) in maths.drawn(font, bold, SLANT if "Italic" in style else 0, cell / font["head"].unitsPerEm * 1000 if fixed else None).items():
        add(font, ch, cs, adv)
    # no taller than Menlo says it is: a chevron of ours on a line of its
    # leaves that line's baseline where it was
    font["hhea"].ascent = min(font["hhea"].ascent, 1900)
    for t in ("fpgm", "prep", "cvt ", "gasp"):
        if t in font:
            del font[t]
    advs = [a for a, _ in hmtx.metrics.values() if a]
    font["OS/2"].xAvgCharWidth = round(sum(advs) / len(advs))
    # (what an icon beside the text is centred by)
    font["OS/2"].sCapHeight = glyf[font.getBestCmap()[ord("H")]].yMax
    name(font, family, style)
    for g, cs in others.items():
        # (as wide as the letter it is for, if it does not say)
        cs, adv = cs if isinstance(cs, tuple) else (cs, hmtx[g][0])
        o = f"{g}.{script.SET}"
        font.setGlyphOrder(font.getGlyphOrder() + [o])
        glyf[o] = Glyph()
        put(glyf[o], cs)
        glyf[o].recalcBounds(glyf)
        hmtx[o] = (round(adv), glyf[o].xMin)
    lean = SLANT if "Italic" in style else 0
    rounds(font, lean, [f"{g}.{script.SET}" for g in others], raised(font, lean))
    path = os.path.join(out, f"{family.replace(' ', '')}-{style.replace(' ', '')}.ttf")
    font.save(path)
    return path


def stood(cs):
    """An italic's outline without its slant."""
    return [[(x - y * SLANT, y, f) for x, y, f in k] for k in cs]


def own(R, I):
    """The italic's shapes that are not the roman's slanted, its `a` and
    its like, stood up, by the roman's glyphs."""
    shapes, ic = {}, I.getBestCmap()
    for c, g in R.getBestCmap().items():
        ig = I["glyf"][ic[c]] if c in ic else None
        if ig is None or ig.numberOfContours <= 0:
            continue
        cs = contours(ig)
        if [len(x) for x in cs] != [len(x) for x in (contours(R["glyf"][g]) if R["glyf"][g].numberOfContours > 0 else [])]:
            shapes[g] = stood(cs)
    return shapes


def slant(R, I, new):
    """The roman's letters slanted, by the italic's glyphs."""
    rc, ic = R.getBestCmap(), I.getBestCmap()
    mid = R["OS/2"].sxHeight / 2 if getattr(R["OS/2"], "sxHeight", 0) else 543
    by = {v: ic[k] for k, v in rc.items() if k in ic}
    return {by[g]: (slanted(cs, -mid * SLANT), adv) for g, (cs, adv) in new.items() if g in by}


def main(out):
    import italic as cursive
    import mono
    import serif

    os.makedirs(out, exist_ok=True)
    for bold, up, it in ((False, "Go-Regular.ttf", "Go-Italic.ttf"), (True, "Go-Bold.ttf", "Go-Bold-Italic.ttf")):
        R, I = TTFont(os.path.join(GO, up)), TTFont(os.path.join(GO, it))
        sans = Sans(bold, R["head"].unitsPerEm / 1000)
        was, new = refit(R, sans)
        if sans.more:
            heavier(R, sans, was, new)
        print(write(up, sans.family, "Bold" if bold else "Regular", new, out))
        # the italic: the roman's letters but those a hand makes
        # otherwise (`italic.py`), then all of it slanted
        was, italic = refit(R, sans, own(R, I))
        if sans.more:
            heavier(R, sans, was, italic)
        print(write(it, sans.family, "Bold Italic" if bold else "Italic", slant(R, I, cursive.drawn(R, italic, bold)), out))
        # the serif's points are the sans's, in its own room
        sans = Sans(bold, R["head"].unitsPerEm / 1000, serif.FIGURE)
        was, new = refit(R, sans)
        was, italic = refit(R, sans, own(R, I))
        if sans.more:
            heavier(R, sans, was, new)
            heavier(R, sans, was, italic)
        serif.build(bold, up, it, R, I, new, italic, out)
        mono.build(bold, out)


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "out")
