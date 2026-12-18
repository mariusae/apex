"""Glyph outlines as shapely geometry, for measuring."""
from fontTools.ttLib import TTFont
from fontTools.pens.recordingPen import DecomposingRecordingPen, RecordingPen
from fontTools.pens.pointPen import SegmentToPointPen
from fontTools.pens.basePen import BasePen
from shapely.geometry import Polygon, LineString
from shapely.ops import unary_union

class Flat(BasePen):
    def __init__(s, gs, n=12): super().__init__(gs); s.n=n; s.contours=[]; s.cur=None
    def _moveTo(s,p): s.cur=[p]
    def _lineTo(s,p): s.cur.append(p)
    def _curveToOne(s,a,b,c):
        p=s.cur[-1]
        for i in range(1,s.n+1):
            t=i/s.n;u=1-t
            s.cur.append((u**3*p[0]+3*u*u*t*a[0]+3*u*t*t*b[0]+t**3*c[0], u**3*p[1]+3*u*u*t*a[1]+3*u*t*t*b[1]+t**3*c[1]))
    def _closePath(s):
        if s.cur and len(s.cur)>2: s.contours.append(s.cur)
        s.cur=None
    _endPath=_closePath

def shape(font, ch):
    gs=font.getGlyphSet(); name=font.getBestCmap()[ord(ch)] if len(ch)==1 else ch
    pen=Flat(gs); gs[name].draw(pen)
    g=None
    polys=[Polygon(c).buffer(0) for c in pen.contours]
    polys.sort(key=lambda p:-p.area)
    for p in polys:  # even-odd by containment
        g = p if g is None else g.symmetric_difference(p)
    return g

def spans(g, y, horiz=True):
    line = LineString([(-3000,y),(6000,y)] if horiz else [(y,-3000),(y,6000)]).intersection(g)
    segs=[line] if line.geom_type=='LineString' else list(getattr(line,'geoms',[]))
    k=0 if horiz else 1
    return sorted((s.bounds[k], s.bounds[k+2]) for s in segs if not s.is_empty)
