"""Apex Mono's cursive letters, stylistic set 2 (`ss02`).

The italic is plain: the roman leaning, but for a few letters. This set
is the italic as a hand writes it. Its small letters have a pen's way
in and out of their stems, and are as wide as the roman's for all that
(`mono.HAND`). And those that would
still be the roman's are made as a hand makes them, of the same parts:
a v and a w are a stem and flag with a u's cup, a y is a u and an f an
f with a j's tail, an e has a bowl for an eye and a k for an arm, an x
and a z turn at their ends. The strokes are the face's weight and end
cut as its own do.

What is new is drawn by its middle line (`WAYS`): `stroke` gives a line
the face's weight, heavier down than across.
"""

import math

SET, NAME = "ss02", "Cursive letters"

# The middle line of each stroke, upright, per 1000 of the em in a cell of
# 556: a point to start from, then a point (a line to it) or three (a
# curve's two handles and its end).
WAYS = {
    "e": [[(98, 244), ((250, 250), (432, 296), (432, 410)), ((432, 472), (386, 508), (322, 508)), ((194, 508), (98, 384), (98, 222)), ((98, 92), (164, 22), (272, 22)), ((352, 22), (420, 56), (466, 112))]],
    "k": [[(146, 771), (146, 0)], [(146, 210), ((190, 400), (274, 508), (354, 508)), ((424, 508), (446, 460), (436, 412)), ((418, 324), (310, 276), (196, 268))], [(176, 268), (250, 268), ((326, 266), (348, 200), (360, 136)), ((372, 72), (402, 22), (452, 22)), ((482, 22), (504, 38), (518, 66))]],
    "v": [[(150, 530), (150, 22), ((290, 22), (458, 240), (458, 412)), ((458, 462), (450, 496), (432, 522))]],
    "w": [[(106, 530), (106, 22), ((190, 22), (262, 96), (282, 210))], [(282, 470), (282, 22), ((390, 22), (486, 190), (486, 396)), ((486, 456), (476, 494), (452, 520))]],
    "x": [[(52, 448), ((70, 488), (100, 508), (138, 508)), ((214, 508), (242, 424), (276, 265)), ((310, 106), (338, 22), (410, 22)), ((448, 22), (482, 44), (502, 86))], [(498, 456), ((484, 490), (460, 508), (428, 508)), ((356, 508), (316, 400), (276, 265)), ((236, 130), (196, 22), (124, 22)), ((94, 22), (70, 40), (56, 76))]],
    "z": [[(80, 404), ((90, 466), (120, 496), (170, 496)), (446, 496)], [(446, 496), (92, 34)], [(92, 34), (370, 34), ((430, 34), (470, 64), (480, 126))]],
}
INTO = {"k": 36, "v": 36, "w": 30}  # the italic's flags, on a first stroke
LIGHTER = {"w": 0.86, "k": 0.95, "x": 0.95, "e": 0.97}
FLAT = (0, 530, 771, -193)  # a stem's end, which is where the line is
NEAR = 110  # how far along a line its side may meet it again, in steps
FAR = 40  # how far a side is led on to its corner
LINE = 12  # a step this long is a line, not a curve's
JOIN = 70  # a tail is its stem down to here
TAIL = 262, 290  # an f's, across (and the bold's): a j's is wider than its place here


def stroke(way, down, across, thin=None):
    """The outline of a line with a pen's weight along it. `thin`: at its
    start and at its end, how much of that weight it has there and how far
    from there it has it all (a stroke that leaves a stem, or joins one)."""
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
    # where the line has a corner the pen goes round it
    round_ = []
    for a, b in zip(dots, dots[1:] + dots[-1:]):
        round_.append(a)
        bend = turn(math.atan2(a[3], a[2]), math.atan2(b[3], b[2]))
        if a[:2] == b[:2] and abs(bend) > 0.2:
            n = int(abs(bend) / 0.08) + 1
            way = math.atan2(a[3], a[2])
            round_ += [(a[0], a[1], math.cos(way + bend * k / n), math.sin(way + bend * k / n)) for k in range(1, n)]
    dots = round_
    wide = []
    for x, y, dx, dy in dots:
        l = math.hypot(dx, dy)
        wide.append((across + (down - across) * (dy / l) ** 2) / 2)
    if thin:
        far = [0.0]
        for a, b in zip(dots, dots[1:]):
            far.append(far[-1] + math.dist(a[:2], b[:2]))
        for at, end in zip((far, [far[-1] - f for f in far]), thin):
            if end:
                least, reach = end
                for i, f in enumerate(at):
                    if f < reach:
                        t = f / reach
                        wide[i] *= least + (1 - least) * t * t * (3 - 2 * t)
    sides = []
    for k in (1, -1):
        side, cuts, cut = [], set(), False
        for i, (x, y, dx, dy) in enumerate(dots):
            l = math.hypot(dx, dy)
            p = x - dy / l * wide[i] * k, y + dx / l * wide[i] * k
            # inside a bend tighter than the pen is wide a side is within
            # the line a little way on, or back: there it has a corner,
            # where what comes to it and what leaves it meet
            if any(within(p, dots[j], dots[j + 1], wide[j], wide[j + 1]) for j in range(max(0, i - NEAR), min(len(dots) - 1, i + NEAR))):
                cut = True
                continue
            if side and math.dist(p, side[-1]) <= 0.5:
                continue
            if cut and len(side) > 1:
                cuts.add(len(side))
            side.append(p)
            cut = False
        sides.append(met(side, cuts))
    left, right = (curved(s) for s in sides)
    return left + right[::-1]


def met(side, cuts):
    """A side whose two parts at a cut are led on to where they meet."""
    out = []
    for i, p in enumerate(side):
        if i in cuts and i + 1 < len(side) and i + 1 not in cuts:
            (ax, ay), (bx, by), q = side[i - 2], side[i - 1], side[i + 1]
            ux, uy, vx, vy = bx - ax, by - ay, p[0] - q[0], p[1] - q[1]
            d = ux * vy - uy * vx
            if abs(d) > 1e-9:
                t = ((p[0] - bx) * vy - (p[1] - by) * vx) / d
                m = bx + ux * t, by + uy * t
                if t >= 0 and math.dist(m, side[i - 1]) < FAR and math.dist(m, p) < FAR:
                    out.append(m)
        out.append(p)
    return out


def within(p, a, b, wa, wb):
    """Is `p` in the line's weight between `a` and `b` of it?"""
    vx, vy = b[0] - a[0], b[1] - a[1]
    l = vx * vx + vy * vy
    if not l:
        return False
    t = ((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / l
    if not 0 <= t <= 1:
        return False
    return math.dist(p, (a[0] + vx * t, a[1] + vy * t)) < wa + (wb - wa) * t - 1


def turn(a, b):
    return (b - a + math.pi) % (2 * math.pi) - math.pi


def curved(line):
    """A side's many points as a few, with the handles of the curves
    between them."""
    way = [math.atan2(b[1] - a[1], b[0] - a[0]) for a, b in zip(line, line[1:])]
    # which way it goes at a point: between its two sides there, but at a
    # corner
    corner = [abs(turn(a, b)) > 0.3 for a, b in zip(way, way[1:])]
    out = [(*line[0], 1)]
    i = 0
    far = [math.dist(a, b) for a, b in zip(line, line[1:])]
    while i < len(way):
        j, bent = i, 0
        if far[i] > LINE:  # a line, and not the start of a curve
            out.append((*line[i + 1], 1))
            i += 1
            continue
        # on while it bends one way, by no more than an eighth of a turn,
        # and at no corner
        while j + 1 < len(way):
            b = turn(way[j], way[j + 1])
            if corner[j] or far[j + 1] > LINE or b * bent < -1e-4 or abs(bent + b) > math.pi / 4:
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


def drawn(u, now, bold, part, pen, wide=None, tail=None, light=1, ways=None):
    """The letters, upright, by what they are. `part` is a letter of the
    italic's, with or without its way in and out; `pen` puts those on.
    `wide`: how wide each is to be, where not as it is here in a cell;
    `tail`: how wide the j is that an f's tail is; `light`: how much of
    their weight the drawn ones have, where they turn in less room;
    `ways`: a face's own middle lines, where they are not `WAYS`."""
    ways = {**WAYS, **(ways or {})}
    down, across = (w / u for w in now)
    lower = (across - 68) / 2  # a heavier line's middle is further in

    def made(ch, by):
        def put(p, end):
            x, y = p
            if not (end and y in FLAT):
                y += lower * (-1 if y >= 470 else 1 if y <= 60 else 1 - 2 * (y - 60) / 410)
            return (278 + (x - 278) * by, y)

        k = LIGHTER.get(ch, 1) * (0.94 if bold and ch in LIGHTER else 1) * light
        cs = []
        for way in ways[ch]:
            last = len(way) - 1
            line = [tuple(put(q, False) for q in p) if isinstance(p[0], tuple) else put(p, i in (0, last)) for i, p in enumerate(way)]
            cs.append([(x * u, y * u, f) for x, y, f in stroke(line, down * k, across * k)])
        return cs

    out = {}
    for ch in ways:
        by = 0.96 if bold else 1
        for _ in range(4 if wide and ch in wide else 0):
            xs = [p[0] for c in made(ch, by) for p in c]
            by *= 1 + (wide[ch] * u - (max(xs) - min(xs))) / ((max(xs) - min(xs)) - down * u)
        cs = made(ch, by)
        if ch in INTO:
            cs[:1] = pen(ch, cs[:1], into=INTO[ch], on=0)
        out[ch] = cs

    # a j's stem and tail, under a stem of the italic's
    def tailed(cs, wide=None):
        tail = part("j", into=0, wide=wide)
        flat = lambda y, f: f & 1 and abs(y) < 8 * u
        foot = max(x for c in cs for x, y, f in c if flat(y, f))
        # (the stem ends above where the tail's turns from it)
        cs = [[(x, JOIN * u if flat(y, f) else y, f) for x, y, f in c] for c in cs]
        return cs + [[(x + foot - max(p[0] for c in tail for p in c), y, f) for x, y, f in c] for c in tail]

    out["y"] = tailed(part("u", on=0))
    out["f"] = tailed(part("f", foot=False), tail or TAIL[bold])
    return out
