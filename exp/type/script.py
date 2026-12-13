"""Apex Mono's other italic, stylistic set 2 (`ss02`): written, not cut.

Where the italic's letters are the roman's with a turn of the pen for a
head and a foot, these are the pen's whole way: each is a stroke or two,
by its middle line (`WAYS`), that comes in by a hook and goes off by a
curl; an e, a k and an x are the ones a hand makes, a v and a w are
round, a y is a u with a tail, an f has one.

`stroke` gives a line its weight, the face's: what goes down is heavier
than what goes across, as in the letters these are set among.
"""

import math

SET = "ss02"

# The middle line of each stroke, upright, per 1000 of the em in a cell of
# 556: a point to start from, then a point (a line to it) or three (a
# curve's two handles and its end). The weight is of the strokes of a
# letter that has many.


def hook(x, top, out=92):
    """In from the left, up and over into a stem at `x`."""
    w = out * 0.42
    return [(x - out, top - 50), ((x - out * 0.84, top - 20), (x - w - out * 0.26, top), (x - w, top)), ((x - w * 0.45, top), (x, top - 50), (x, top - 112))]


def curl(x, out=108):
    """Down a stem at `x`, round and off to the right."""
    w = out * 0.42
    return [(x, 134), ((x, 72), (x + w * 0.45, 22), (x + w, 22)), ((x + w + out * 0.28, 22), (x + out * 0.86, 42), (x + out, 74))]


def tail(x, left):
    """Down from a stem at `x` below the line, and back up at `left`."""
    w = x - left
    return [(x, -10), ((x, -108), (x - w * 0.2, -173), (x - w * 0.5, -173)), ((x - w * 0.78, -173), (x - w * 0.92, -152), (left, -118))]


BOWL = [(400, 400), ((382, 470), (340, 508), (286, 508)), ((172, 508), (88, 384), (88, 214)), ((88, 88), (132, 22), (206, 22)), ((290, 22), (366, 110), (400, 250))]
ARCH = [((184, 430), (258, 508), (326, 508)), ((386, 508), (402, 462), (402, 400))]
ROUND = [((176, 424), (244, 508), (324, 508)), ((404, 508), (456, 424), (456, 296)), ((456, 136), (376, 22), (262, 22))]
CUP = [((136, 62), (168, 22), (226, 22)), ((298, 22), (364, 116), (400, 250))]

WAYS = {
    "a": [BOWL, [(400, 530), *curl(400)]],
    "b": [hook(146, 747) + [(146, 150), ((146, 66), (186, 22), (262, 22)), ((376, 22), (456, 136), (456, 296)), ((456, 424), (404, 508), (324, 508)), ((244, 508), (176, 424), (146, 280))]],
    "d": [BOWL, hook(400, 747) + curl(400)],
    "e": [[(98, 244), ((250, 250), (432, 296), (432, 410)), ((432, 472), (386, 508), (322, 508)), ((194, 508), (98, 384), (98, 222)), ((98, 92), (164, 22), (272, 22)), ((352, 22), (420, 56), (466, 112))]],
    "f": [[(520, 694), ((504, 730), (470, 749), (426, 749)), ((350, 749), (316, 690), (316, 600)), *tail(316, 122)], [(156, 476), (458, 476)]],
    "g": [BOWL, [(400, 530), *tail(400, 96)]],
    "h": [hook(146, 747) + [(146, 0)], [(146, 260), *ARCH, *curl(402)]],
    "i": [hook(250, 506, 130) + curl(250, 180)],
    "j": [hook(316, 506, 130) + tail(316, 62)],
    "k": [hook(146, 747) + [(146, 0)], [(146, 210), ((190, 400), (274, 508), (354, 508)), ((424, 508), (446, 460), (436, 412)), ((418, 324), (310, 276), (196, 268))], [(236, 268), ((330, 262), (352, 190), (370, 120)), ((386, 54), (408, 22), (442, 22)), ((474, 22), (500, 42), (516, 76))]],
    "l": [hook(246, 747, 130) + curl(246, 186)],
    "m": [hook(106, 506, 66) + [(106, 0)], [(106, 290), ((126, 430), (166, 508), (212, 508)), ((258, 508), (274, 468), (274, 410)), (274, 0)], [(274, 290), ((294, 430), (334, 508), (380, 508)), ((426, 508), (442, 468), (442, 410)), *curl(442, 82)]],
    "n": [hook(146, 506) + [(146, 0)], [(146, 260), *ARCH, *curl(402)]],
    "p": [hook(146, 506) + [(146, -193)], [(146, 280), *ROUND, ((206, 22), (166, 50), (146, 104))]],
    "q": [BOWL, [(400, 530), (400, -70), ((400, -142), (418, -173), (448, -173)), ((480, -173), (506, -152), (520, -118))]],
    "r": [hook(184, 506, 104) + [(184, 0)], [(184, 260), ((222, 420), (302, 508), (384, 508)), ((436, 508), (474, 486), (490, 440))]],
    "t": [[(252, 662), *curl(252, 180)], [(104, 476), (424, 476)]],
    "u": [hook(136, 506) + [(136, 160), *CUP], [(400, 530), *curl(400)]],
    "v": [hook(150, 506, 100) + [((150, 330), (168, 190), (190, 92)), ((204, 30), (232, 22), (250, 22)), ((330, 22), (458, 250), (458, 412)), ((458, 466), (446, 496), (422, 520))]],
    "w": [hook(106, 506, 74) + [(106, 150), ((106, 62), (130, 22), (168, 22)), ((222, 22), (262, 90), (282, 200))], [(282, 470), (282, 150), ((282, 62), (306, 22), (346, 22)), ((424, 22), (486, 200), (486, 396)), ((486, 456), (476, 494), (452, 520))]],
    "x": [[(52, 448), ((70, 488), (100, 508), (138, 508)), ((214, 508), (242, 424), (276, 265)), ((310, 106), (338, 22), (410, 22)), ((448, 22), (482, 44), (502, 86))], [(498, 456), ((484, 490), (460, 508), (428, 508)), ((356, 508), (316, 400), (276, 265)), ((236, 130), (196, 22), (124, 22)), ((94, 22), (70, 40), (56, 76))]],
    "y": [hook(136, 506) + [(136, 160), *CUP], [(400, 530), *tail(400, 90)]],
    "z": [[(80, 404), ((90, 466), (120, 496), (170, 496)), (446, 496)], [(446, 496), (92, 34)], [(92, 34), (370, 34), ((430, 34), (470, 64), (480, 126))]],
}
LIGHTER = {"m": 0.84, "w": 0.86, "k": 0.95, "x": 0.95, "e": 0.97}
FLAT = (0, 530, -193)  # a stem's end, which is where the line is


# The pen comes down and lifts where a curve begins and ends: this much of
# its weight there, and all of it this far on.
LIGHT, SOON = 0.7, 110


def stroke(way, down, across):
    """The outline of a line with a pen's weight along it."""
    if len(way) == 2 and way[0][0] != way[1][0] and way[0][1] != way[1][1]:
        # a z's slope, between its bars: from the end of the one to the end
        # of the other, cut level
        (x, y), (a, b) = way
        l = math.dist(*way)
        w = (across + (down - across) * ((y - b) / l) ** 2) * l / (y - b)
        return [(a, b, 1), (x - w, y, 1), (x, y, 1), (a + w, b, 1)]
    dots = []  # along the line: where, and which way it goes
    at = way[0]
    for step in way[1:]:
        if isinstance(step[0], tuple):
            a, b, c, d = at, *step
            n = 64
            for i in range(n + 1):
                t = i / n
                s = 1 - t
                p = [s**3 * a[k] + 3 * s * s * t * b[k] + 3 * s * t * t * c[k] + t**3 * d[k] for k in (0, 1)]
                v = [3 * s * s * (b[k] - a[k]) + 6 * s * t * (c[k] - b[k]) + 3 * t * t * (d[k] - c[k]) for k in (0, 1)]
                dots.append((*p, *v))
            at = d
        else:
            v = step[0] - at[0], step[1] - at[1]
            dots += [(*at, *v), (*step, *v)]
            at = step
    long = [0.0]
    for a, b in zip(dots, dots[1:]):
        long.append(long[-1] + math.dist(a[:2], b[:2]))
    ends = [isinstance(way[1][0], tuple), isinstance(way[-1][0], tuple)]
    sides = ([], [])
    for (x, y, dx, dy), on in zip(dots, long):
        l = math.hypot(dx, dy)
        nx, ny = -dy / l, dx / l  # to its left
        w = (across + (down - across) * nx * nx) / 2
        for end, far in zip(ends, (on, long[-1] - on)):
            if end and far < SOON:
                w *= LIGHT + (1 - LIGHT) * math.sin(far / SOON * math.pi / 2)
        for side, k in zip(sides, (1, -1)):
            p = x + nx * w * k, y + ny * w * k
            if not side or math.dist(p, side[-1]) > 0.5:
                side.append(p)
    left, right = (curved(untied(s)) for s in sides)
    return left + right[::-1]


def untied(line):
    """A side without the loops it makes inside a bend that is tighter than
    the pen is wide: there it has a corner."""
    i, out = 0, []
    while i < len(line) - 1:
        out.append(line[i])
        (ax, ay), (bx, by) = line[i], line[i + 1]
        for j in range(min(len(line) - 2, i + 110), i + 1, -1):
            (cx, cy), (dx, dy) = line[j], line[j + 1]
            d = (bx - ax) * (dy - cy) - (by - ay) * (dx - cx)
            if abs(d) < 1e-9:
                continue
            t = ((cx - ax) * (dy - cy) - (cy - ay) * (dx - cx)) / d
            s = ((cx - ax) * (by - ay) - (cy - ay) * (bx - ax)) / d
            if 0 <= t <= 1 and 0 <= s <= 1:
                out.append((ax + t * (bx - ax), ay + t * (by - ay)))
                i = j
                break
        i += 1
    return out + [line[-1]]


def curved(line):
    """A side's many points as a few, with the handles of the curves
    between them."""
    way = [math.atan2(b[1] - a[1], b[0] - a[0]) for a, b in zip(line, line[1:])]
    turn = lambda a, b: (b - a + math.pi) % (2 * math.pi) - math.pi
    # which way it goes at a point: between its two sides there, but at a
    # corner
    corner = [abs(turn(a, b)) > 0.3 for a, b in zip(way, way[1:])]
    out = [(*line[0], 1)]
    i = 0
    while i < len(way):
        j, bent = i, 0
        # on while it bends one way, by no more than an eighth of a turn,
        # and at no corner
        while j + 1 < len(way):
            b = turn(way[j], way[j + 1])
            if corner[j] or b * bent < -1e-4 or abs(bent + b) > math.pi / 4:
                break
            bent += b
            j += 1
        a, b = line[i], line[j + 1]
        if abs(bent) > 0.02:
            p = way[i] if i == 0 or corner[i - 1] else way[i - 1] + turn(way[i - 1], way[i]) / 2
            q = way[j] if j + 1 == len(way) or corner[j] else way[j] + turn(way[j], way[j + 1]) / 2
            ux, uy, vx, vy = math.cos(p), math.sin(p), math.cos(q), math.sin(q)
            d = ux * vy - uy * vx
            t = ((b[0] - a[0]) * vy - (b[1] - a[1]) * vx) / d
            out.append((a[0] + ux * t, a[1] + uy * t, 0))
        out.append((*b, 1))
        i = j + 1
    return out


def drawn(u, now, bold):
    """The letters, upright, by what they are."""
    down, across = (w / u for w in now)
    lower = (across - 68) / 2  # a heavier line's middle is further in

    def put(p, end):
        x, y = p
        if not (end and y in FLAT):
            y += lower * (-1 if y >= 470 else 1 if y <= 60 else 1 - 2 * (y - 60) / 410)
        return (278 + (x - 278) * (0.96 if bold else 1), y)

    out = {}
    for ch, ways in WAYS.items():
        k = LIGHTER.get(ch, 1) * (0.94 if bold and ch in LIGHTER else 1)
        cs = []
        for way in ways:
            last = len(way) - 1
            line = [tuple(put(q, False) for q in p) if isinstance(p[0], tuple) else put(p, i in (0, last)) for i, p in enumerate(way)]
            cs.append([(x * u, y * u, f) for x, y, f in stroke(line, down * k, across * k)])
        out[ch] = cs
    return out
