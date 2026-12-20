"""Automatic kerning for Holm.

Each glyph gets a left and a right profile: the horizontal distance from its sidebearing line to the ink, sampled
at rows 40 units apart.  A pair is kerned by how far it departs from what the two sidebearings were designed for
(a straight-sided neighbour): shapes that interlock or leave a hole (AV, To, r.) come out negative.  A floor on the
true gap pushes colliding pairs apart.  Accented letters kern as their base letter.  Figures are left tabular.
"""
import unicodedata as ud, re
import numpy as np
from fontTools.pens.basePen import BasePen
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

Y0, Y1, STEP = -520, 1960, 40
ROWS = np.arange(Y0, Y1 + 1, STEP)
# (not the straight quotes: they are code's, and stand as far from what they quote on either side)
PUNCT = '.,:;!?-–—‘’“”()[]{}/\\*«»‹›&@_'


class _Flat(BasePen):
    def __init__(self, gs): super().__init__(gs); self.segs = []; self.cur = None
    def _moveTo(self, p): self.cur = self.start = p
    def _lineTo(self, p): self.segs.append((self.cur, p)); self.cur = p
    def _curveToOne(self, a, b, c):
        p0 = self.cur
        for i in range(1, 9):
            t = i / 8; u = 1 - t
            p = (u**3*p0[0] + 3*u*u*t*a[0] + 3*u*t*t*b[0] + t**3*c[0], u**3*p0[1] + 3*u*u*t*a[1] + 3*u*t*t*b[1] + t**3*c[1])
            self._lineTo(p)
    def _closePath(self):
        if self.cur != self.start: self._lineTo(self.start)


def profiles(font, names):
    gs = font.getGlyphSet(); hm = font['hmtx']
    L = np.full((len(names), len(ROWS)), np.inf); R = np.full((len(names), len(ROWS)), np.inf)
    for gi, n in enumerate(names):
        pen = _Flat(gs); gs[n].draw(pen); adv = hm[n][0]
        lo = np.full(len(ROWS), np.inf); hi = np.full(len(ROWS), -np.inf)
        for (x0, y0), (x1, y1) in pen.segs:
            if y0 > y1: x0, y0, x1, y1 = x1, y1, x0, y0
            r0 = max(0, int(np.ceil((y0 - Y0) / STEP))); r1 = min(len(ROWS) - 1, int(np.floor((y1 - Y0) / STEP)))
            for r in range(r0, r1 + 1):
                x = x0 if y1 == y0 else x0 + (x1 - x0) * (ROWS[r] - y0) / (y1 - y0)
                lo[r] = min(lo[r], x, ); hi[r] = max(hi[r], x)
            # ink between rows still counts for the nearest row
            for x, y in ((x0, y0), (x1, y1)):
                r = int(round((y - Y0) / STEP))
                if 0 <= r < len(ROWS) and abs(ROWS[r] - y) <= STEP / 2: lo[r] = min(lo[r], x); hi[r] = max(hi[r], x)
        L[gi] = lo; R[gi] = adv - hi
    def dilate(A):      # ink one row away is nearly as close
        B = A.copy(); B[:, 1:] = np.minimum(B[:, 1:], A[:, :-1]); B[:, :-1] = np.minimum(B[:, :-1], A[:, 1:]); return B
    return dilate(L), dilate(R)


def _script(ch):
    nm = ud.name(ch, '')
    for s in ('LATIN', 'GREEK', 'CYRILLIC'):
        if nm.startswith(s): return s
    return None


def add_kerning(font, slant=0.0, depth=320, floor=80, strength=1.0, w_min=0.5, kmin=-300, kmax=160, quiet=True, more=None, ends=None):
    cmap = font.getBestCmap(); order = set(font.getGlyphOrder())
    base = {}; script = {}; lower = {}                       # glyph -> representative glyph ; representative -> script or 'P'
    for u, n in sorted(cmap.items()):
        ch = chr(u)
        if ch in PUNCT: base[n] = n; script[n] = 'P'; continue
        if ud.category(ch)[0] != 'L' or not _script(ch): continue
        b = ud.normalize('NFD', ch)[0]; bn = cmap.get(ord(b), n)
        if ch in 'ij' or bn not in order: bn = n
        base[n] = bn; script.setdefault(bn, _script(b) or _script(ch)); lower.setdefault(bn, ch.islower())
    reps = sorted(set(base.values())); idx = {n: i for i, n in enumerate(reps)}
    L, R = profiles(font, reps); N = len(reps)
    L = L - ROWS[None, :] * slant; R = R + ROWS[None, :] * slant      # measure italics upright; row gaps are unchanged
    has = np.isfinite(L) & np.isfinite(R)
    Lm = np.where(has, L, np.nan); Rm = np.where(has, R, np.nan)
    Lmin = np.nanmin(Lm, axis=1); Rmin = np.nanmin(Rm, axis=1)
    Lc = np.minimum(Lm, (Lmin + depth)[:, None]); Rc = np.minimum(Rm, (Rmin + depth)[:, None])    # depth-limited
    Lmean = np.nanmean(Lc, axis=1); Rmean = np.nanmean(Rc, axis=1)
    K = np.zeros((N, N), dtype=int)
    sc = [script[n] for n in reps]
    for a in range(N):
        gap_c = Rc[a][None, :] + Lc                      # (N, rows), nan where either has no ink
        gap = Rm[a][None, :] + Lm
        common = np.isfinite(gap)
        anyc = common.any(axis=1)
        with np.errstate(all='ignore'):
            amin = np.nanmin(np.where(common, gap_c, np.nan), axis=1); amean = np.nanmean(np.where(common, gap_c, np.nan), axis=1)
            tmin = np.nanmin(np.where(common, gap, np.nan), axis=1)
        exp = w_min * (Rmin[a] + Lmin) + (1 - w_min) * (Rmean[a] + Lmean)
        act = w_min * amin + (1 - w_min) * amean
        k = np.clip(strength * (exp - act), kmin, kmax)
        k = np.where(k < 0, np.maximum(k, np.minimum(0, floor * 1.6 - tmin)), k)       # never tighten into the floor
        k = np.maximum(k, floor - tmin)                                              # push colliding pairs apart
        if ends:
            # ...and two ends that face one another over a stroke's thickness (a T's bar and the next T's) are
            # further apart than two points that meet at one height (the tops of VV), which may come as near as
            # `floor`: the gap that holds over five rows, not the least one.  Small letters' bars are left to meet.
            held = np.sort(np.where(common, gap, np.inf), axis=1)[:, 4]
            push = np.where(np.isfinite(held), ends - held, -np.inf)
            both_small = np.array([bool(lower.get(reps[a]) and lower.get(n)) for n in reps])
            k = np.where(both_small, k, np.maximum(k, push))
        k = np.clip(k, kmin, kmax)
        for b in range(N):
            if not anyc[b]: continue
            if sc[a] != 'P' and sc[b] != 'P' and sc[a] != sc[b]: continue
            if {reps[a], reps[b]} <= {'slash', 'backslash'}: continue      # (`/\\`, `\\/`, `//`: as far apart whichever way)
            v = k[b]; ll = lower.get(reps[a]) and lower.get(reps[b])
            if ll and v < 0: v = max(v * 0.5, -48)        # lowercase pairs: keep word shapes (rn must not become m)
            v = int(round(v / 4) * 4)
            if abs(v) >= (32 if ll else 24): K[a, b] = v
    # pairs the measure does not see: nothing collides, but two ends meet at one height (a flared I's tip and
    # a T's bar)
    for (ca, cb), v in (more or {}).items():
        ga, gb = cmap.get(ord(ca)), cmap.get(ord(cb))
        if ga in base and gb in base: K[idx[base[ga]], idx[base[gb]]] += v
    # classes: a representative plus everything that kerns as it; then merge identical rows / columns
    members = {r: [] for r in reps}
    for n, b in base.items(): members[b].append(n)
    def merge(M, tag):
        groups = {}
        for i in range(N):
            if M[i].any(): groups.setdefault(M[i].tobytes(), []).append(i)
        return list(groups.values())
    lg = merge(K, 'L'); rg = merge(K.T, 'R')
    esc = lambda n: n if re.match(r'^[A-Za-z_][A-Za-z0-9._]*$', n) else '\\' + n
    cls = lambda g: '[' + ' '.join(esc(m) for i in g for m in sorted(members[reps[i]])) + ']'
    lines = ['languagesystem DFLT dflt;', 'languagesystem latn dflt;', 'languagesystem grek dflt;', 'languagesystem cyrl dflt;']
    for i, g in enumerate(lg): lines.append(f'@KL{i} = {cls(g)};')
    for j, g in enumerate(rg): lines.append(f'@KR{j} = {cls(g)};')
    lines.append('feature kern {'); n = 0
    # the plain quotes are not kerned with letters, but one beside another kind is two marks, not three strokes
    q = [cmap[ord(c)] for c in '\'"`' if ord(c) in cmap]
    # (unlike ones only: a mark doubled, `` and '', is one quote, an opening or a closing double)
    for a_ in q:
        for b_ in q:
            if a_ != b_: lines.append(f"  pos {a_} {b_} {round(font['head'].unitsPerEm * 0.085)};")
    for i, g in enumerate(lg):
        for j, h in enumerate(rg):
            v = K[g[0], h[0]]
            if v: lines.append(f'  pos @KL{i} @KR{j} {v};'); n += 1
    lines.append('} kern;')
    addOpenTypeFeaturesFromString(font, '\n'.join(lines))
    font['GPOS'].compile(font)      # fail here, not at save, if the table overflows
    def pair(a, b):
        ga, gb = cmap.get(ord(a)), cmap.get(ord(b))
        return int(K[idx[base[ga]], idx[base[gb]]]) if ga in base and gb in base else 0
    return dict(glyphs=N, left=len(lg), right=len(rg), rules=n, pairs=int((K != 0).sum())), pair
