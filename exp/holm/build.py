#!/usr/bin/env python3
"""Holm Sans, Holm Serif and Holm Mono: a parametric derivation from the Go fonts (Bigelow & Holmes, BSD licence).

    uv run --with fonttools --with numpy --with shapely build.py [OUTDIR] [GODIR]

(`mac/build-app.sh` runs it, into `crates/apex-client/assets/fonts/holm`.)  Go's letterforms with strokes
after Ideal Sans: lower contrast, flared stroke ends, round dots, drawn punctuation; the mono is Go Mono
without its slabs, the serif the sans with slab serifs and a cursive italic; kerning is computed (`kern.py`).

Outline operations work directly on TrueType points so the result keeps Go's
clean point structure.  Units are Go's 2048/em.
"""
import math, os, sys
from dataclasses import dataclass
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import GlyphCoordinates
from fontTools.ttLib.tables import ttProgram
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import RecordingPen

@dataclass
class Params:
    family: str = 'Holm Sans'
    style: str = 'Regular'
    flare: float = 11       # outward swell at each stroke end, per side, for a Regular-weight stem (scales with weight)
    flare_len: float = 0.24 # fraction of a straight stem over which the flare develops
    flare_max: float = 300
    term_min: float = 95
    term_max: float = 290
    term_rot: float = 0.6   # how far curved-stroke cuts turn toward square-across-the-stroke
    term_rot_max: float = math.radians(14)
    thin_x: float = -2      # straight vertical strokes lose this per side
    bowl: float = 0.972     # targets, as a fraction of the stem: thickest part of a bowl ...
    bar: tuple = ((193, 0.877), (243, 0.827), (292, 0.780))   # ... and its thinnest part, by stem weight (from Ideal Sans)
    cut_l: float = 18       # angled top terminals: left corner drops ...
    cut_r: float = 7        # ... right corner rises
    dot: float = 1.18       # round dot diameter relative to Go's square side
    punct: bool = True
    mono: bool = False
    serifs: bool = False    # Holm Serif: bracketed serifs added to the sans skeleton
    contrast: float = 1.0   # how much of the move to Ideal's low contrast to apply (the serif keeps Go's own)
    serif_over: float = 105 # serif overhang beyond the stem, per side
    serif_thick: float = 108 # thickness at the serif's tip
    serif_bracket: float = 105
    serif_flare: float = 16
    serif_flare_len: float = 330
    serif_space: float = 58 # added to each sidebearing of seriffed letters
    bar_scale: float = 1.0  # the mono keeps more contrast: its narrow letters have no room for Ideal's heavy horizontals
    paren_adv: int = 850
    kern_floor: float = 50
    metrics: tuple = ()     # reference faces to take advances and room from: ((path, share), ...)
    _skip: set = None
    _ital: bool = False

REG_STEM=197   # Go Regular's lowercase stem; drawn shapes scale their weight by stem/REG_STEM

def area(c):
    return sum(c[i][0]*c[(i+1)%len(c)][1]-c[(i+1)%len(c)][0]*c[i][1] for i in range(len(c)))/2

def contours_of(glyph, glyf):
    co, ends, fl = glyph.getCoordinates(glyf); out=[]; s=0
    for e in ends:
        out.append([[x,y,bool(f&1)] for (x,y),f in zip(co[s:e+1], fl[s:e+1])]); s=e+1
    return out

def set_contours(glyph, cs):
    pts=[]; flags=[]; ends=[]
    for c in cs:
        for x,y,on in c: pts.append((round(x),round(y))); flags.append(1 if on else 0)
        ends.append(len(pts)-1)
    glyph.coordinates=GlyphCoordinates(pts); glyph.flags=bytearray(flags); glyph.endPtsOfContours=ends
    glyph.numberOfContours=len(cs); glyph.program=ttProgram.Program(); glyph.program.fromBytecode(b'')

# ---------- shapes drawn fresh (cubic paths → quadratic contours) ----------
def arc(cx, cy, r, a0, a1):
    """Cubic segments for a circular arc from a0 to a1 (degrees)."""
    n=max(1, math.ceil(abs(a1-a0)/90)); segs=[]; d=math.radians((a1-a0)/n); k=4/3*math.tan(d/4)
    for i in range(n):
        t0=math.radians(a0)+i*d; t1=t0+d
        p0=(cx+r*math.cos(t0), cy+r*math.sin(t0)); p3=(cx+r*math.cos(t1), cy+r*math.sin(t1))
        segs.append(((p0[0]-k*r*math.sin(t0), p0[1]+k*r*math.cos(t0)), (p3[0]+k*r*math.sin(t1), p3[1]-k*r*math.cos(t1)), p3))
    return segs

def to_quad(start, segs):
    """[('L',p)|('C',c1,c2,p)] → contour point list [[x,y,on]]."""
    rec=RecordingPen(); pen=Cu2QuPen(rec, 1.0); pen.moveTo(start)
    for s in segs:
        if s[0]=='L': pen.lineTo(s[1])
        else: pen.curveTo(*s[1:])
    pen.closePath(); out=[[start[0],start[1],True]]
    for op,a in rec.value:
        if op=='lineTo': out.append([a[0][0],a[0][1],True])
        elif op=='qCurveTo':
            for p in a[:-1]: out.append([p[0],p[1],False])
            out.append([a[-1][0],a[-1][1],True])
    if len(out)>1 and abs(out[-1][0]-out[0][0])<.5 and abs(out[-1][1]-out[0][1])<.5: out.pop()
    return out

def dot(cx, cy, r):
    return to_quad((cx+r,cy), [('C',*s) for s in arc(cx,cy,r,0,-360)])

def comma(cx, cy, r, fx=1, fy=1):
    """Round head at (cx,cy) with a tail swept down and to the left, thinning to a cut tip."""
    P=lambda x,y:(cx+fx*x*r, cy+fy*y*r)
    a_out, a_in = -4, -100   # where the tail leaves the head
    p1=P(math.cos(math.radians(a_out)), math.sin(math.radians(a_out)))
    segs=[('C', P(1.05,-1.2), P(0.45,-2.5), P(-0.62,-3.2)),     # outer edge of tail
          ('L', P(-0.98,-2.78)),                                    # cut tip
          ('C', P(-0.35,-2.45), P(0.05,-1.9), P(math.cos(math.radians(a_in)), math.sin(math.radians(a_in))))]
    hs=arc(0,0,1,a_in,a_out-360)
    segs+=[('C', P(*s[0]), P(*s[1]), P(*s[2])) for s in hs]
    return to_quad(p1, segs)

def clockwise(c):
    return c if area(c)<0 else c[::-1]

def paren(adv, right=False, bot=-461, top=1628, lsb=195, k=1.0):
    """A lens: full weight at the middle, tapering to cut ends."""
    ym=(bot+top)/2; H=top-ym; x0=lsb; pts=lambda x,y,sy:(x, ym+sy*(y-ym))
    def half(sy):   # from the middle of the outer edge to its end, across the cut, back along the inner edge
        return [('C', pts(x0,ym+0.50*H,sy), pts(x0+248,top-233,sy), pts(x0+522,top+8,sy)), ('L', pts(x0+522+76*k,top+8-66*k,sy)),
                ('C', pts(x0+306+76*k,top-199-66*k,sy), pts(x0+190*k,ym+0.45*H,sy), pts(x0+190*k,ym,sy))]
    up=half(1); dn=half(-1)
    rev=[('C', dn[2][2], dn[2][1], dn[1][1]), ('L', dn[0][3]), ('C', dn[0][2], dn[0][1], (x0,ym))]
    c=to_quad((x0,ym), up+rev)
    if right: c=[[adv-x,y,on] for x,y,on in c]
    return clockwise(c)

def brace(adv, right=False, bot=-461, top=1628, k=1.0):
    """Drawn as one stroke of a broad pen, and an eccentric one: a pointed nib well out to the side, a swing in
    to a stem that leans back and bows out, and a hook thrown over.  The stroke swells from the nib and thins
    again into the hook, so the brace is unlike a parenthesis or a bracket at any size."""
    ym=(bot+top)/2; st=172*k; w=150*(k-1)
    segs=[((84,ym+4),(232,ym+18),(418+w*.5,ym+52),(402+w*.5,ym+250)),
          ((402+w*.5,ym+250),(388+w*.5,ym+430),(272+w*.5,top-560),(296+w*.5,top-330)),
          ((296+w*.5,top-330),(316+w*.5,top-120),(484+w,top-74),(716+w,top-52))]
    wid=[(36*k, st*.80, st), (st, st*1.04, st*.96), (st*.96, st*.80, st*.60)]
    L=[]; R=[]
    for (p0,p1,p2,p3),(w0,w1,w2) in zip(segs,wid):
        for i in range(13):
            u=i/12; v=1-u
            x=v**3*p0[0]+3*v*v*u*p1[0]+3*v*u*u*p2[0]+u**3*p3[0]; y=v**3*p0[1]+3*v*v*u*p1[1]+3*v*u*u*p2[1]+u**3*p3[1]
            dx=3*v*v*(p1[0]-p0[0])+6*v*u*(p2[0]-p1[0])+3*u*u*(p3[0]-p2[0]); dy=3*v*v*(p1[1]-p0[1])+6*v*u*(p2[1]-p1[1])+3*u*u*(p3[1]-p2[1])
            d=math.hypot(dx,dy) or 1; h=(v*v*w0+2*v*u*w1+u*u*w2)/2
            if L and i==0: continue
            L.append((x-dy/d*h, y+dx/d*h)); R.append((x+dy/d*h, y-dx/d*h))
    # the hook's end is cut on a slant, as a pen held at an angle leaves it
    R[-1]=(R[-1][0]+34*k, R[-1][1])
    inner=[]
    for q0,q1 in zip(R[::-1], R[::-1][1:]):           # the stroke's inner side, down to where it meets its mirror
        inner.append(q0)
        if q1[1]<ym: u=(q0[1]-ym)/(q0[1]-q1[1]); inner.append((q0[0]+(q1[0]-q0[0])*u, ym)); break
    up=L+inner; m=lambda p:(p[0], 2*ym-p[1])
    pts=up+[m(p) for p in up[-2::-1]]
    c=[[x,y,True] for x,y in pts]
    if right: c=[[adv-x,y,on] for x,y,on in c]
    return clockwise(c)

def asterisk(cx, cy, R=445, w_out=172, r_valley=78, arms=5):
    pts=[]
    for k in range(arms):
        th=math.radians(90-k*360/arms); v=math.radians(90-(k-.5)*360/arms)
        ux,uy=math.cos(th),math.sin(th)
        pts.append([cx+r_valley*math.cos(v), cy+r_valley*math.sin(v), True])
        pts.append([cx+R*ux+uy*w_out/2*-1, cy+R*uy+ux*w_out/2, True])
        pts.append([cx+R*ux+uy*w_out/2, cy+R*uy-ux*w_out/2, True])
    return clockwise(pts)

def deslab(c, serif, maxjog):
    """Remove slab serifs: a stroke side that jogs outward by a short step, runs the serif's thickness, then turns
    back across the stroke end.  The side is extended straight to the end instead."""
    def one(c):
        n=len(c)
        for i in range(n):
            Z,A,B,C,D=c[i-1],c[i],c[(i+1)%n],c[(i+2)%n],c[(i+3)%n]
            if not (A[2] and B[2] and C[2] and D[2]): continue
            for ax in (0,1):            # ax: the axis the jog runs along
                pr=1-ax
                jog=B[ax]-A[ax]
                if abs(B[pr]-A[pr])>2 or not 30<=abs(jog)<=maxjog: continue
                th=C[pr]-B[pr]
                if abs(C[ax]-B[ax])>2 or not 0.7*serif<=abs(th)<=1.35*serif: continue
                back=D[ax]-C[ax]
                if abs(D[pr]-C[pr])>2 or back*jog>=0 or abs(back)<abs(jog)+60: continue
                dz=(A[0]-Z[0],A[1]-Z[1])
                if dz[pr]*th<=0 or abs(dz[pr])<1.2*abs(dz[ax]) or math.hypot(*dz)<60: continue
                t=(C[pr]-A[pr])/dz[pr]; A2=[0,0,True]; A2[pr]=C[pr]; A2[ax]=A[ax]+dz[ax]*t
                keep=[j for j in range(n) if j not in ((i+1)%n,(i+2)%n)]
                out=[A2 if j==i else c[j] for j in keep]
                return out
        # beaks on curved strokes (C G S a c f r s): the stroke end drops into a vertical tick; cut it off at the stroke
        for i in range(n):
            Z,A,B,C,D,E=c[i-1],c[i],c[(i+1)%n],c[(i+2)%n],c[(i+3)%n],c[(i+4)%n]
            if Z[2] or E[2] or not (A[2] and B[2] and C[2] and D[2]): continue
            for ax in (0,1):
                pr=1-ax; tick=B[pr]-A[pr]
                if abs(B[ax]-A[ax])>2 or not 170<=abs(tick)<=440: continue
                if abs(C[pr]-B[pr])>2 or not 0.7*serif<=abs(C[ax]-B[ax])<=1.35*serif: continue
                back=D[pr]-C[pr]
                if back*tick>=0 or abs(back)<80 or abs(back)>abs(tick)+10 or abs(D[ax]-C[ax])>80: continue
                # keep the cut from running too oblique: leave a stub of the tick if needed
                run=abs(D[ax]-A[ax]); rise=D[pr]-A[pr]; A2=None
                if abs(rise)>0.35*run+20:
                    A2=[0,0,True]; A2[ax]=A[ax]; A2[pr]=D[pr]-math.copysign(0.35*run, rise)
                out=[]
                for j in range(n):
                    if j in ((i+1)%n,(i+2)%n): continue
                    out.append(c[j])
                    if j==i and A2: out.append(A2)
                return out
        return None
    changed=True; count=0
    while changed:
        changed=False
        for rev in (False,True):
            r=one(c[::-1] if rev else c)
            if r is not None:
                c=r[::-1] if rev else r; changed=True; count+=1
    return c, count

def surgery(f, P):
    """Letterform changes made on Go's own points before the general treatment.  Returns {glyph: contour indices to treat as stems}."""
    glyf=f['glyf']; hmtx=f['hmtx']; force={}
    def key(c):
        x0=min(p[0] for p in c); y0=min(p[1] for p in c); return tuple(sorted((p[0]-x0,p[1]-y0,p[2]) for p in c))
    cI=contours_of(glyf['I'],glyf)[0]; cl=contours_of(glyf['l'],glyf)[0]; kI=key(cI); kl=key(cl); lsbH=hmtx['H'][1]
    xsI=[]
    for x in sorted({p[0] for p in cI}):
        if not xsI or x-xsI[-1]>3: xsI.append(x)
    iL,iR=xsI[1]-xsI[0],xsI[2]-xsI[0]            # I: stem edges relative to the serif's left end
    top=max(p[1] for p in cl); tl=[p[0] for p in cl if p[1]==top]; lx0=min(p[0] for p in cl); lL,lR=min(tl)-lx0,max(tl)-lx0
    l_dadv=(2*min(tl)+(lR-lL))-hmtx['l'][0]
    for name in ([] if P.mono else f.getGlyphOrder()):
        g=glyf[name]
        if g.numberOfContours<=0: continue
        cs=contours_of(g,glyf); changed=False; dx=0; dadv=0
        for i,c in enumerate(cs):
            k=key(c); x0=min(p[0] for p in c); y0=min(p[1] for p in c); y1=max(p[1] for p in c)
            if k==kI:      # I: drop the slab serifs
                cs[i]=[[x0+iL,y0,True],[x0+iL,y1,True],[x0+iR,y1,True],[x0+iR,y0,True]]
                if i==0: dx=lsbH-(x0+iL); dadv=2*dx
                force.setdefault(name,set()).add(i); changed=True
            elif k==kl:    # l: a plain stem, no tail
                cs[i]=[[x0+lL,0,True],[x0+lL,y1,True],[x0+lR,y1,True],[x0+lR,0,True]]
                dadv=l_dadv; force.setdefault(name,set()).add(i); changed=True
            elif name in ('J','Jcircumflex','IJ','uni0408'):   # J: drop the top-left serif
                n=len(c)
                for j in range(n):
                    a,b,d,e=c[j],c[(j+1)%n],c[(j+2)%n],c[(j+3)%n]
                    if all(p[2] for p in (a,b,d,e)) and a[1]==b[1] and abs(b[0]-d[0])<=2 and d[1]==e[1]==P.cap and P.cap-260<a[1]<P.cap-100 and b[0]<a[0]<e[0]:
                        a[1]=P.cap
                        for q in sorted([(j+1)%n,(j+2)%n], reverse=True): del c[q]
                        changed=True; break
        if changed:
            if dx: cs=[[[x+dx,y,on] for x,y,on in c] for c in cs]
            set_contours(g,cs); g.recalcBounds(glyf)
            adv,lsb=hmtx[name]; hmtx[name]=(adv+dadv, g.xMin)
    if P.punct: proportions(f, P)
    return force

# mono letters whose bars are structural: they fill the cell and tell I l 1 apart -- and the r's foot, without
# which its stem stands at one side of a cell with nothing under its arm, and a hole follows it in a word
KEEP_SLABS=('i','j','l','I','one','r')
def ckey(c):
    x0=min(p[0] for p in c); y0=min(p[1] for p in c); return tuple(sorted((round(p[0]-x0),round(p[1]-y0),p[2]) for p in c))
FLARED_BOXES={'hyphen','endash','emdash','equal','minus'}   # (not the bar: see `told_apart`)
# thin horizontal marks keep Go's weight (already Ideal's) instead of taking the letters' contrast change
LIGHT={'hyphen','endash','emdash','underscore','equal','minus','plus','less','greater','asciitilde','asciicircum','plusminus','multiply','divide'}

def proportions(f, P):
    """Punctuation re-proportioned toward Ideal Sans's: taller, deeper enclosures and slashes, more room around them."""
    glyf=f['glyf']; hmtx=f['hmtx']; k=P.k
    def bbox(cs):
        xs=[p[0] for c in cs for p in c]; ys=[p[1] for c in cs for p in c]; return min(xs),min(ys),max(xs),max(ys)
    def put(name, cs, lsb=None, adv=None):
        if lsb is not None:
            d=lsb-bbox(cs)[0]; cs=[[[x+d,y,on] for x,y,on in c] for c in cs]
        if P.mono and lsb is not None:   # fixed pitch: centre in the cell instead
            x0,_,x1,_=bbox(cs); d=(hmtx[name][0]-(x0+x1))/2; cs=[[[x+d,y,on] for x,y,on in c] for c in cs]
        g=glyf[name]; set_contours(g,cs); g.recalcBounds(glyf); hmtx[name]=(adv if adv is not None and not P.mono else hmtx[name][0], g.xMin)
    def vstretch(cs, dt, db, slope=0):
        _,y0,_,y1=bbox(cs); mid=(y0+y1)/2
        return [[[x+slope*dt,y+dt,on] if y>mid else [x-slope*db,y-db,on] for x,y,on in c] for c in cs]
    def mirror(cs, adv): return [[[adv-x,y,on] for x,y,on in c][::-1] for c in cs]
    get=lambda n: contours_of(glyf[n],glyf)
    BOT,TOP=-461,1628       # enclosures run from below the descender to above the ascender
    # brackets: longer arms, taller, wider set
    cs=get('bracketleft'); x0,y0,x1,y1=bbox(cs)
    if P.mono:
        put('bracketleft', vstretch(cs, TOP-y1, y0-BOT)); cs=get('bracketright'); x0,y0,x1,y1=bbox(cs); put('bracketright', vstretch(cs, TOP-y1, y0-BOT))
    else:
        cs=[[[x+(123 if x>x0+250*k else 0),y,on] for x,y,on in c] for c in cs]
        cs=vstretch(cs, TOP-y1, y0-BOT); put('bracketleft', cs, 195, 758)
        put('bracketright', mirror(contours_of(glyf['bracketleft'],glyf), 758), None, 758)
    for n in ('braceleft','braceright'): hmtx[n]=(hmtx[n][0] if P.mono else 880, 0)   # redrawn in build()
    # bar and slashes: stretched along their own direction
    cs=get('bar'); x0,y0,x1,y1=bbox(cs); put('bar', vstretch(cs, TOP-y1, y0-BOT), x0+61, hmtx['bar'][0]+123)
    # The three plain quotes are one mark: a wedge cut square at its head, as tall and as heavy in each.  The
    # straight ones stand upright (the curly ones lean and have round heads); the backtick is the same wedge
    # thrown over to the left, a little heavier, so it is told from an apostrophe by its direction alone.
    def wedge(x, top, bot, head, foot, throw=0.0):
        m=x+head/2; return [[m-foot/2+throw*(top-bot),bot,True],[x,top,True],[x+head,top,True],[m+foot/2+throw*(top-bot),bot,True]]
    if P.mono:
        put('grave', [wedge(0, 1600, 950, 286*k, 116*k, 0.54)], 0)
        return
    for n in ('slash','backslash'):
        cs=get(n); x0,y0,x1,y1=bbox(cs); pts=sorted(cs[0], key=lambda p:p[1])
        slope=((pts[2][0]+pts[3][0])-(pts[0][0]+pts[1][0]))/((pts[2][1]+pts[3][1])-(pts[0][1]+pts[1][1]))
        cs=vstretch(cs, 1610-y1, y0+410, slope); put(n, cs, 20, hmtx[n][0]+190)
    # dashes: a short hyphen, clearly shorter than the en dash
    for n,w,adv in (('hyphen',880 if P.metrics else 737,1000),('endash',942,1188)):     # (longer in Apex's wider room)
        cs=get(n); x0,y0,x1,y1=bbox(cs); kx=w/(x1-x0)
        put(n, [[[(x-x0)*kx,y,on] for x,y,on in c] for c in cs], (adv-w)/2, adv)
    # operators: equals no wider than plus; narrower angle brackets
    cs=get('equal'); x0,y0,x1,y1=bbox(cs); mid=(x0+x1)/2
    put('equal', [[[x+74 if x<mid else x-74,y,on] for x,y,on in c] for c in cs])
    for n in ('less','greater'):
        cs=get(n); x0,y0,x1,y1=bbox(cs); mid=(x0+x1)/2; w=(x1-x0)*0.86
        put(n, [[[mid+(x-mid)*0.86,y,on] for x,y,on in c] for c in cs], (1100-w)/2, 1100)
    put('asciicircum', [[[x,y-50,on] for x,y,on in c] for c in get('asciicircum')])      # a caret no taller than a capital
    # number sign wider; at sign lowered to sit with the lowercase
    cs=get('numbersign'); put('numbersign', [[[x*1.16,y,on] for x,y,on in c] for c in cs], None, round(hmtx['numbersign'][0]*1.16))
    put('at', [[[x,y-100,on] for x,y,on in c] for c in get('at')])
    # (and an exaggerated one: taller than an ascender and heavier than a stem at its head, so that a quote in
    # code is seen before it is read)
    QT,QB,QH,QF=1668,1030,252*k,104*k
    put('quotesingle', [wedge(88, QT, QB, QH, QF)], None, round(176+QH))
    put('quotedbl', [wedge(88, QT, QB, QH, QF), wedge(88+118+QH, QT, QB, QH, QF)], None, round(294+2*QH))
    put('grave', [wedge(0, QT, QB, QH*1.1, QF*1.1, 0.58)], 96, round(682+110*(k-1)))

# ---------- recognisers for Go's rectangular punctuation ----------
def boxlike(c, tol=2):
    """Four on-curve points at the corners of an axis-aligned box (to within rounding)."""
    if len(c)!=4 or not all(p[2] for p in c): return None
    xs=[p[0] for p in c]; ys=[p[1] for p in c]; x0,x1,y0,y1=min(xs),max(xs),min(ys),max(ys)
    if all(min(abs(p[0]-x0),abs(p[0]-x1))<=tol and min(abs(p[1]-y0),abs(p[1]-y1))<=tol for p in c): return x0,y0,x1-x0,y1-y0
    return None

def is_rect(c, k=1.0):
    r=boxlike(c)
    if r and 120<=r[2]<=345*k and 0.8<=r[2]/r[3]<=1.25: return r
    return None

def is_comma(c, k=1.0):
    """Go's comma/quote: a square with a hooked tail, 10 points. Returns (head box, tail dx sign, tail dy sign)."""
    if not 9<=len(c)<=16: return None
    xs=[p[0] for p in c]; ys=[p[1] for p in c]; x0,x1,y0,y1=min(xs),max(xs),min(ys),max(ys)
    w=x1-x0; h=y1-y0
    if not (180<=w<=345*k and 1.7<=h/w<=2.9): return None
    tp=[p[0] for p in c if p[1]==y1 and p[2]]; bp=[p[0] for p in c if p[1]==y0 and p[2]]
    if not tp or not bp: return None
    ts=max(tp)-min(tp); bs=max(bp)-min(bp)          # the head is the end whose edge spans the full width
    if ts>=0.9*w and bs<0.6*w: fy=1; tipx=sum(bp)/len(bp)
    elif bs>=0.9*w and ts<0.6*w: fy=-1; tipx=sum(tp)/len(tp)
    else: return None
    fx = 1 if abs(tipx-x0)<abs(tipx-x1) else -1
    return (x0, y1-w if fy>0 else y0, w), fx, fy

# ---------- contrast: direction-dependent offset of the control polygon ----------
def unit(x, y):
    d=math.hypot(x,y); return (x/d, y/d) if d>1e-9 else (0.0,0.0)

def offset(c, ax_line, ax_curve, ay):
    """Move every edge along its outward normal n by ax·nx² + ay·ny² (ink is to the right of travel).
    Straight edges and curve edges take different ax, so bowls can thin more than stems."""
    n=len(c); out=[]; lim=2.5*max(abs(ax_line),abs(ax_curve),abs(ay),1e-9)
    def nb(i, step):
        j=(i+step)%n
        while j!=i and abs(c[j][0]-c[i][0])<.01 and abs(c[j][1]-c[i][1])<.01: j=(j+step)%n
        return c[j]
    for i in range(n):
        p=c[i]; a=nb(i,-1); b=nb(i,1)
        d1=unit(p[0]-a[0],p[1]-a[1]); d2=unit(b[0]-p[0],b[1]-p[1])
        n1=(-d1[1],d1[0]); n2=(-d2[1],d2[0])
        l1=p[2] and a[2]; l2=p[2] and b[2]
        k1=(ax_line if l1 else ax_curve)*n1[0]**2+ay*n1[1]**2; k2=(ax_line if l2 else ax_curve)*n2[0]**2+ay*n2[1]**2
        det=n1[0]*n2[1]-n1[1]*n2[0]
        if abs(det)<0.25:
            m=unit(n1[0]+n2[0],n1[1]+n2[1]); k=k1 if (l1 and not l2) else k2 if (l2 and not l1) else (k1+k2)/2
            w=(m[0]*k, m[1]*k)
        else:
            w=((k1*n2[1]-k2*n1[1])/det, (n1[0]*k2-n2[0]*k1)/det)
            l=math.hypot(*w)
            if l>lim: w=(w[0]*lim/l, w[1]*lim/l)
        out.append([p[0]+w[0], p[1]+w[1], p[2]])
    return out

# ---------- stroke endings ----------
def convex(c, i, sign):
    a,b,d=c[i-1],c[i],c[(i+1)%len(c)]
    cr=(b[0]-a[0])*(d[1]-b[1])-(b[1]-a[1])*(d[0]-b[0])
    return cr*sign>0

def angle_tops(c, P, sign):
    """Ascender and x-height stems are cut on a slope, rising to the right."""
    n=len(c)
    for i in range(n):
        p,q=c[i],c[(i+1)%n]; a=c[i-1]; b=c[(i+2)%n]
        if not (p[2] and q[2] and a[2] and b[2]): continue
        if abs(p[1]-q[1])>2 or not (120<=abs(p[0]-q[0])<=350*P.k): continue
        if min(abs(p[1]-P._xh),abs(p[1]-P._asc))>5: continue
        if abs(a[0]-p[0])>3 or abs(b[0]-q[0])>3 or p[1]-a[1]<150 or q[1]-b[1]<150: continue
        if not (convex(c,i,sign) and convex(c,(i+1)%n,sign)): continue
        l,r=(p,q) if p[0]<q[0] else (q,p)
        l[1]-=P.cut_l*P.k; r[1]+=P.cut_r*P.k

def terminals(c, P, sign):
    """Indices i where c[i]→c[i+1] is the cut end of a stroke."""
    n=len(c); out=[]
    for i in range(n):
        p,q,a,b=c[i],c[(i+1)%n],c[i-1],c[(i+2)%n]
        if not (p[2] and q[2]): continue
        if P._skip and ((round(p[0]),round(p[1])) in P._skip or (round(q[0]),round(q[1])) in P._skip): continue
        L=math.hypot(q[0]-p[0],q[1]-p[1])
        if not (P.term_min<=L<=P.term_max*P.k): continue
        if not (convex(c,i,sign) and convex(c,(i+1)%n,sign)): continue
        if math.hypot(a[0]-p[0],a[1]-p[1])<40 or math.hypot(b[0]-q[0],b[1]-q[1])<40: continue
        sa=unit(a[0]-p[0],a[1]-p[1]); sb=unit(b[0]-q[0],b[1]-q[1]); e=unit(q[0]-p[0],q[1]-p[1])
        if sa[0]*sb[0]+sa[1]*sb[1]<0.80: continue
        if abs(sa[0]*e[0]+sa[1]*e[1])>0.72 or abs(sb[0]*e[0]+sb[1]*e[1])>0.72: continue
        out.append(i)
    return out

SERIF_FIGS=('one','two','three','four','five','six','seven','nine')
ITAL_EXIT='adhiklmnu'
BEAK_TOP='CGSscfr2356'; BEAK_BOT='Ss35'
def beak_fr(c, P):
    """The beak of a roman f's hook and an r's arm, which end in a cut too short and too tightly curved for the
    general rule: the cut is stood upright and carried down past the stroke, and comes back to its underside."""
    n=len(c); xm=max(p[0] for p in c)
    for i in range(n):
        a,b,o,d=c[i],c[(i+1)%n],c[(i+2)%n],c[(i+3)%n]
        cut=a[1]-b[1]
        if not (a[2] and b[2] and not o[2] and d[2]): continue
        if a[0]<xm-60 or a[1]<P.xh*0.9 or not 0.5*P.stem<cut<1.7*P.stem or abs(a[0]-b[0])>0.5*cut or d[0]>=b[0]: continue
        x=a[0]; low=a[1]-cut*1.28; bw=0.46*P.stem; new=[[x,low,True],[x-bw,low,True],[x-bw-8,d[1],True]]
        idx=[(i+1)%n,(i+2)%n]+([(i+3)%n] if d[0]>x-bw-28 else [])
        out=[]
        for j in range(n):
            if j==idx[0]: out+=new
            if j not in idx: out.append(c[j])
        return out, 1
    return c, 0

def add_serifs(c, P, sign, upper, base=''):
    """Humanist slab serifs: lightly bracketed feet on stems and diagonals, a sloped one-sided head on lowercase
    stems, beaks on arms (E F L T Z) and on the curved ends of C G S s.  Serif ends are cut slightly flared."""
    n=len(c); k=P.k; ov=P.serif_over*k**0.5; th=P.serif_thick*k**0.7; hb=P.serif_bracket; put={}; count=0
    near=lambda y,*ls: any(abs(y-l)<=12 for l in ls)
    def foot(corner, other, out, arriving, ov=ov):
        """out: unit vector along the stroke's end, pointing away from the stroke; the serif grows that way."""
        d=unit(other[0]-corner[0], other[1]-corner[1]); nrm=(-out[1],out[0])
        if nrm[0]*d[0]+nrm[1]*d[1]<0: nrm=(-nrm[0],-nrm[1])
        dn=nrm[0]*d[0]+nrm[1]*d[1]; ln=math.hypot(other[0]-corner[0], other[1]-corner[1])
        pos=lambda t,o=0: [corner[0]+d[0]*t/dn+out[0]*o, corner[1]+d[1]*t/dn+out[1]*o]
        T1=[corner[0]+out[0]*ov+nrm[0]*th, corner[1]+out[1]*ov+nrm[1]*th, True]; T2=[corner[0]+out[0]*(ov+10*k), corner[1]+out[1]*(ov+10*k), True]
        H=min(ln*dn*0.45, P.serif_flare_len); fl=P.serif_flare*k; hb2=min(hb*0.45, ov*0.4)
        if H>th+hb2+40:      # the stem swells into the serif, then a small bracket
            seq=[pos(H)+[True], pos(th+hb2+(H-th-hb2)*0.5)+[False], pos(th+hb2,fl)+[True], pos(th,fl)+[False], pos(th,fl+hb2)+[True], T1, T2]
        else:
            h=min(hb, ln*dn*0.45); seq=[pos(h)+[True], pos(th)+[False], T1, T2]
        return seq if arriving else seq[::-1]
    ital=P._ital and not upper and not base.isdigit()
    if ital and base=='f':                       # the italic f descends
        for p in c:
            if p[1]<=5: p[1]=round(P.desc*0.62)
    ys=[p[1] for p in c]; ymid=(min(ys)+max(ys))/2
    terms=terminals(c, P, sign)
    feet=[max(c[i][0],c[(i+1)%n][0]) for i in terms if abs(c[i][1]-c[(i+1)%n][1])<=3 and near(c[i][1],0)]
    def hook(left, right, arriving):
        """Italic exit stroke: the stem turns right and up instead of standing on a foot."""
        w=right[0]-left[0]; e=ov*1.25; h=0.2*P.xh; tt=th*0.72; xr=right[0]; y=right[1]
        seq=[[xr+e*0.3,y,False],[xr+e,y+h*0.42,True],[xr+e-tt*0.7,y+h*0.42+tt*0.75,True],[xr+10,y+tt*1.55,False],[xr,y+h*1.45,True]]
        return seq if arriving else seq[::-1]
    for i in terms:
        j=(i+1)%n; p,q,a,b=c[i],c[j],c[i-1],c[(i+2)%n]
        da=unit(a[0]-p[0],a[1]-p[1]); db=unit(b[0]-q[0],b[1]-q[1])
        la=a[2] and math.hypot(a[0]-p[0],a[1]-p[1])>=200; lb=b[2] and math.hypot(b[0]-q[0],b[1]-q[1])>=200
        if abs(p[1]-q[1])<=3 and abs(da[1])>=0.5 and abs(db[1])>=0.5 and (la or lb):       # stems and diagonals
            y=p[1]; bottom=da[1]>0; slanted=abs(da[0])>0.12 or abs(db[0])>0.12; outp=(1,0) if p[0]>q[0] else (-1,0)
            if bottom: kind='foot' if near(y,0,P.desc) else None
            elif near(y,P.cap) or (slanted and near(y,P.xh,P._asc)): kind='foot'
            elif near(y,P.xh,P._asc) and not upper: kind='head'
            else: kind=None
            if kind=='head' and base in ('q','g','a'): kind=None
            if ital and kind=='foot' and not near(y,P.desc):
                kind=None
                if bottom and not slanted and base in ITAL_EXIT and max(p[0],q[0])>=max(feet)-3 and la and lb:
                    if p[0]<q[0]: put[j]=hook(p,q,True)
                    else: put[i]=hook(q,p,False)
                    count+=1
            if base.isdigit() and not bottom: kind=None
            if kind=='foot':
                one=bottom and base in ('d','u','a'); dv=0.8 if slanted else 1.0   # stems that leave a bowl: right side only
                if la and not (one and outp[0]<0): put[i]=foot(p,a,outp,True,ov*dv)
                if lb and not (one and outp[0]>0): put[j]=foot(q,b,(-outp[0],0),False,ov*dv)
                count+=1
            elif kind=='head' and la and lb:
                left,right,arr=(p,q,True) if p[0]<q[0] else (q,p,False); L=left[0]; t=th*0.75
                fl=[[L,y-ov-hb*0.8,True],[L,y-ov*0.9,False],[L-ov*0.95,y-ov*0.9,True],[L-ov*0.95-6*k,y-ov*0.9+t,True]]
                put[i if arr else j]=fl if arr else fl[::-1]; put[j if arr else i]=[[right[0],y+14,True]]; count+=1
        elif base and base in BEAK_TOP+BEAK_BOT and not (a[2] and b[2]):                     # curved ends: a vertical beak
            o=unit(-(da[0]+db[0]), -(da[1]+db[1]))
            if abs(o[0])<0.45: continue
            dr=1 if o[0]>0 else -1; top=(p[1]+q[1])/2>ymid; sg=1 if top else -1
            if base not in (BEAK_TOP if top else BEAK_BOT): continue
            outer,inner=(p,q) if (p[1]>q[1])==top else (q,p); nb=a if inner is p else b
            X=max(p[0],q[0]) if dr>0 else min(p[0],q[0]); bw=th*0.95; bk=ov*0.62
            t=unit(nb[0]-inner[0], nb[1]-inner[1]); back=(bw+(X-inner[0])*dr)/max(abs(t[0]),0.5)
            if back>math.hypot(nb[0]-inner[0], nb[1]-inner[1])*0.8: continue
            J=[inner[0]+t[0]*back, inner[1]+t[1]*back, True]; yt=inner[1]-sg*bk
            seq=[[X,outer[1],True],[X,yt,True],[X-dr*bw*0.92,yt,True],J]
            if outer is p: put[i]=seq[:1]; put[j]=seq[1:]
            else: put[i]=seq[:0:-1]; put[j]=seq[:1]
            count+=1
        elif abs(p[0]-q[0])<=3 and abs(da[0])>=0.9 and abs(db[0])>=0.9:                    # arms: a beak toward the letter's middle
            hi,lo=(p,q) if p[1]>q[1] else (q,p)
            if near(hi[1],P.cap,P.xh) and not near(lo[1],0): corner,out=lo,(0,-1)
            elif near(lo[1],0) and not near(hi[1],P.cap,P.xh): corner,out=hi,(0,1)
            else: continue
            if corner is p and la and math.hypot(a[0]-p[0],a[1]-p[1])>=250: put[i]=foot(p,a,out,True,ov*0.85); count+=1
            elif corner is q and lb and math.hypot(b[0]-q[0],b[1]-q[1])>=250: put[j]=foot(q,b,out,False,ov*0.85); count+=1
    if upper:      # stem meeting a long arm at a corner (B D E F L P R): one-sided serif pointing away from the arm
        for i in range(n):
            if i in put: continue
            p,a,b=c[i],c[i-1],c[(i+1)%n]
            if not (p[2] and a[2] and b[2]) or not convex(c,i,sign) or not near(p[1],0,P.cap): continue
            for v,hz,arr in ((a,b,True),(b,a,False)):
                if abs(v[0]-p[0])<=3 and abs(v[1]-p[1])>=300 and abs(hz[1]-p[1])<=3 and abs(hz[0]-p[0])>=300:
                    put[i]=foot(p,v,(1,0) if p[0]>hz[0] else (-1,0),arr); count+=1
    out=[]
    for i in range(n): out+=put.get(i,[c[i]])
    P._skip={(round(pt[0]),round(pt[1])) for v in put.values() for pt in v}
    return out, count

def finish_strokes(c, P, sign):
    n=len(c); T=terminals(c, P, sign); ins={}
    moves=[]
    for i in T:
        j=(i+1)%n; p,q,a,b=c[i],c[j],c[i-1],c[(i+2)%n]
        L=math.hypot(q[0]-p[0],q[1]-p[1]); e=unit(q[0]-p[0],q[1]-p[1])
        sa=unit(a[0]-p[0],a[1]-p[1]); sb=unit(b[0]-q[0],b[1]-q[1])
        np_, nq = list(p), list(q)
        # cut curved strokes closer to square across the stroke
        if P.term_rot and not (a[2] and b[2]):
            s=unit(sa[0]+sb[0], sa[1]+sb[1]); t=(-s[1],s[0])
            if t[0]*e[0]+t[1]*e[1]<0: t=(-t[0],-t[1])
            th=math.atan2(e[0]*t[1]-e[1]*t[0], e[0]*t[0]+e[1]*t[1])*P.term_rot
            th=max(-P.term_rot_max, min(P.term_rot_max, th)); mx,my=(p[0]+q[0])/2,(p[1]+q[1])/2
            for pt in (np_, nq):
                x,y=pt[0]-mx,pt[1]-my
                pt[0]=mx+x*math.cos(th)-y*math.sin(th); pt[1]=my+x*math.sin(th)+y*math.cos(th)
            e=unit(nq[0]-np_[0], nq[1]-np_[1])
        f=P.flare*P.k*min(1.25, L/P.stem)
        moves.append((i, np_[0]-p[0]-e[0]*f, np_[1]-p[1]-e[1]*f)); moves.append((j, nq[0]-q[0]+e[0]*f, nq[1]-q[1]+e[1]*f))
        # straight sides: let the flare develop over the last part of the stem
        for corner, other, seg, first in ((p,a,(i-1)%n,False),(q,b,j,True)):
            if not other[2]: continue
            ln=math.hypot(other[0]-corner[0],other[1]-corner[1])
            if ln<100: continue
            d=unit(other[0]-corner[0],other[1]-corner[1])
            fl=min(P.flare_max, ln*(P.flare_len if ln>=300 else 0.4), ln*0.46)
            on=[corner[0]+d[0]*fl, corner[1]+d[1]*fl, True]; off=[corner[0]+d[0]*fl*.5, corner[1]+d[1]*fl*.5, False]
            lst=ins.setdefault(seg,[[],[]])
            if first: lst[0]=[off,on]
            else: lst[1]=[on,off]
    c=[list(p) for p in c]
    for i,dx,dy in moves: c[i][0]+=dx; c[i][1]+=dy
    out=[]
    for i in range(n):
        out.append(c[i])
        if i in ins: out+=ins[i][0]+ins[i][1]
    return out

def ref_boxes(path):
    """A reference face's metrics, upright: {glyph: (xmin, xmax, ymax, advance)} (no box: None), and its line metrics."""
    r=TTFont(path); t=-math.tan(math.radians(r['post'].italicAngle)); g=r['glyf']; out={}
    for n in r.getGlyphOrder():
        co=g[n].getCoordinates(g)[0] if g[n].numberOfContours else []
        xs=[x-y*t for x,y in co]
        out[n]=((min(xs),max(xs),max(y for _,y in co),min(y for _,y in co)) if xs else None, r['hmtx'][n][0])
    h=r['hhea']; o=r['OS/2']
    return out, dict(slope=t, hhea=(h.ascent,h.descent,h.lineGap), typo=(o.sTypoAscender,o.sTypoDescender,o.sTypoLineGap), win=(o.usWinAscent,o.usWinDescent))

# A cell's capitals are lower than Go Mono's, as the sans's are than Go's: by as much (1433 of 1480).  Full
# height, in a cell narrower than Go Mono's, they stood over the small letters.
MONO_CAPS=1433/1480
MONO_POINTS=0.84
OPERATORS={'less','greater','plus','equal','minus','plusminus','multiply','divide','asciitilde','lessequal','greaterequal','notequal'}

def apex_type():
    """Apex's own builder (`exp/type/build.py`), for what it makes of a font's signs."""
    import importlib.util
    d=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','type')
    if d not in sys.path: sys.path.insert(0,d)
    spec=importlib.util.spec_from_file_location('apex_type', os.path.join(d,'build.py')); m=importlib.util.module_from_spec(spec)
    was=sys.dont_write_bytecode; sys.dont_write_bytecode=True       # (no cache left beside Apex's sources)
    sys.modules.setdefault('build', m)                                  # (what Apex's `maths` draws with)
    try: spec.loader.exec_module(m)
    finally: sys.dont_write_bytecode=was
    return m

def brackets(f, lean):
    """Square brackets with shorter arms, each stem where it was: the arms of an empty pair, and of one inside
    another, came near enough to close into a box."""
    glyf=f['glyf']; hm=f['hmtx']
    for name,side in (('bracketleft',1),('bracketright',-1)):
        if name not in glyf.glyphs: continue
        g=glyf[name]; cs=[[[x-y*lean,y,on] for x,y,on in c] for c in contours_of(g,glyf)]
        xs=[p[0] for c in cs for p in c]; x0,x1=min(xs),max(xs); w=x1-x0
        inner=min(x for x in xs if x>x0+0.2*w) if side>0 else max(x for x in xs if x<x1-0.2*w)
        sq=lambda x: inner+(x-inner)*0.86 if (x-inner)*side>0 else x
        set_contours(g, [[[sq(x)+y*lean,y,on] for x,y,on in c] for c in cs]); g.recalcBounds(glyf); hm[name]=(hm[name][0], g.xMin)

def told_apart(f, lean):
    """The sans's three upright strokes, told apart by how each ends, which is the face's own way of ending a
    stroke: the capital I flares at both ends, on both sides and plainly; the small l is straight but for its
    foot, which sweeps out to the right at the line; the bar (left a box) has no modulation at all.  Every glyph
    that holds I's stem or l's has it so (their accented forms, and Greek's and Cyrillic's that are the same)."""
    glyf=f['glyf']; hm=f['hmtx']; n=0
    def stem(c):
        """(bottom-left, top-left, top-right, bottom-right corner indices, left edge, right edge) of a stem
        drawn as four corners, each between a curve's control point and the next corner."""
        if len(c)!=12 or [p[2] for p in c]!=[True,False,True,True,False,True]*2: return None
        xs=sorted(p[0] for p in c if p[2]); ys=[p[1] for p in c]
        if max(ys)-min(ys)<4*(xs[-1]-xs[0]): return None
        return c[2][0], c[9][0]
    def shaped(c, kind):
        e=stem(c)
        if e is None: return None
        L,R=e; w=R-L; y0=min(c[0][1],c[11][1]); y1=max(c[5][1],c[6][1]); H=y1-y0; c=[list(p) for p in c]
        if kind=='I':
            d=0.21*w; z=0.30*H
            for (corner,ctl,on),x,sy in (((0,1,2),L,1),((5,4,3),L,-1),((6,7,8),R,-1),((11,10,9),R,1)):
                c[corner][0]=x+(-d if x==L else d); c[ctl]=[x+(-0.02*w if x==L else 0.02*w), c[corner][1]+sy*0.36*z, False]; c[on]=[x, c[corner][1]+sy*z, True]
        else:
            d=0.50*w; z=0.26*H
            c[0]=[L,y0,True]; c[1]=[L,y0+0.1*H,False]; c[2]=[L,y0+0.2*H,True]
            c[11]=[R+d,y0,True]; c[10]=[R+0.04*w,y0+0.30*z,False]; c[9]=[R,y0+z,True]
            c=[[x-d/3,y,on] for x,y,on in c]
        return c
    # and the T's bar, which ended the plainest of the capitals' arms: it thickens toward its ends as theirs do,
    # from further in on its underside
    def tee(c):
        if len(c)!=20 or [p[2] for p in c]!=[True,False,True,True,True,False,True,True,False,True,True,False,True,True,False,True,True,True,False,True]: return None
        c=[list(p) for p in c]; th=c[9][1]-c[4][1]; wid=c[13][0]-c[6][0]; e=0.045*th
        if th<=0 or wid<4*th: return None
        c[6][1]=c[4][1]-e; c[13][1]=c[16][1]-e; c[7][1]=c[9][1]+e; c[12][1]=c[10][1]+e
        c[4][0]=c[6][0]+0.2*wid; c[5][0]=c[6][0]+0.09*wid; c[15][0]=c[13][0]-0.2*wid; c[14][0]=c[13][0]-0.09*wid
        return c
    tkey=ckey([[round(x-y*lean),round(y),on] for x,y,on in contours_of(glyf['T'],glyf)[0]])
    for name in f.getGlyphOrder():
        g=glyf[name]
        if g.numberOfContours<=0: continue
        cs=[[[x-y*lean,y,on] for x,y,on in c] for c in contours_of(g,glyf)]; hit=False; out=[]
        for c in cs:
            new=tee(c) if ckey([[round(x),round(y),on] for x,y,on in c])==tkey else None
            out.append(new or c); hit=hit or bool(new)
        if hit: set_contours(g, [[[x+y*lean,y,on] for x,y,on in c] for c in out]); g.recalcBounds(glyf); hm[name]=(hm[name][0], g.xMin); n+=1
    keys={}
    for kind,name in (('I','I'),('l','l')):
        cs=[[[x-y*lean,y,on] for x,y,on in c] for c in contours_of(glyf[name],glyf)]
        if len(cs)==1 and stem(cs[0]): keys[ckey([[round(x),round(y),on] for x,y,on in cs[0]])]=kind
    for name in f.getGlyphOrder():
        g=glyf[name]
        if g.numberOfContours<=0: continue
        cs=[[[x-y*lean,y,on] for x,y,on in c] for c in contours_of(g,glyf)]; hit=False; out=[]
        for c in cs:
            kind=keys.get(ckey([[round(x),round(y),on] for x,y,on in c])); new=shaped(c,kind) if kind else None
            out.append(new or c); hit=hit or bool(new)
        if hit:
            set_contours(g, [[[x+y*lean,y,on] for x,y,on in c] for c in out]); g.recalcBounds(glyf); hm[name]=(hm[name][0], g.xMin); n+=1
    return n

def maths(f, bold, lean, mono):
    """Apex's mathematical signs, drawn by Apex's rules from this face's own plus, equals and stems: the ones Go
    has not, which would come from another font and another weight."""
    B=apex_type(); import maths as M
    u=f['head'].unitsPerEm
    cell=f['hmtx'][f.getBestCmap()[ord('m')]][0]/u*1000 if mono else None
    n=0
    for ch,(cs,adv) in M.drawn(f, bold, lean, cell).items(): B.add(f, ch, cs, adv); n+=1
    return n

def contextual(f, lean):
    """Apex's contextual signs, made of Holm's glyphs by Apex's rules: the colon raised between figures and the
    x of `0x`; signs nearer one another (`->`, `>=`, `||`); and dashes, brackets and the at sign at the height
    of capitals among them (`calt`), or wherever asked (`case`)."""
    from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
    m=apex_type(); bar=m.NEAR['|']; m.NEAR['|']=92       # (two bars a little further apart than Apex's: Holm's is taller)
    try: fea=m.raised(f, lean)
    finally: m.NEAR['|']=bar
    # (and an empty pair of braces further apart than Apex's rule sets it: Holm's end in hooks, point to point;
    # brackets a little, their arms tip to tip)
    d=round(0.03*f['head'].unitsPerEm); gl,hm_=f['glyf'],f['hmtx']
    for l_,r_,d in (('braceleft.apart','braceright.apart',d),('bracketleft.apart','bracketright.apart',round(d*0.6))):
        if l_ not in gl.glyphs or r_ not in gl.glyphs: continue
        hm_[l_]=(hm_[l_][0]+d, hm_[l_][1])
        m.put(gl[r_], [[(x+d,y,fl) for x,y,fl in c] for c in m.contours(gl[r_])]); gl[r_].recalcBounds(gl)
        hm_[r_]=(hm_[r_][0]+d, gl[r_].xMin)
    # Holm's own: a hyphen before a figure, with nothing it could be joining or taking from before it, is a
    # minus (`-1.0`, `(-1)`, `>= -1`; not `utf-8`, `x-1`, `10-20`).  A minus's stroke with a hyphen's room.
    import unicodedata
    from fontTools.ttLib.tables._g_l_y_f import Glyph
    cmap=f.getBestCmap(); glyf=f['glyf']; hm=f['hmtx']; hy,mi=cmap[ord('-')],cmap[0x2212]
    cs=m.contours(glyf[mi]); x0=min(x for c in cs for x,_,_ in c); x1=max(x for c in cs for x,_,_ in c)
    cell=hm[cmap[ord('i')]][0]==hm[cmap[ord('m')]][0]; lsb=hm[mi][1] if cell else hm[hy][1]; rsb=hm[mi][0]-x1 if cell else hm[hy][0]-glyf[hy].xMax
    neg=hy+'.neg'; f.setGlyphOrder(f.getGlyphOrder()+[neg]); glyf[neg]=Glyph()
    m.put(glyf[neg], [[(x-x0+lsb,y,fl) for x,y,fl in c] for c in cs]); glyf[neg].recalcBounds(glyf); hm[neg]=(round(lsb+(x1-x0)+rsb), glyf[neg].xMin)
    figs=' '.join(cmap[ord(ch)] for ch in '0123456789')
    before=' '.join(sorted({n for u,n in cmap.items() if unicodedata.category(chr(u))[0] in 'LN'}|{cmap[ord(ch)] for ch in ')]}_'}))
    head="feature calt {\n"; assert head in fea
    fea=f"@holm_fig = [{figs}];\n@holm_before = [{before}];\n"+fea.replace(head, head+f"  lookup negative {{\n    ignore sub @holm_before {hy}' @holm_fig;\n    ignore sub {hy} {hy}' @holm_fig;\n    sub {hy}' @holm_fig by {neg};\n  }} negative;\n", 1)
    addOpenTypeFeaturesFromString(f, "languagesystem DFLT dflt;\nlanguagesystem latn dflt;\nlanguagesystem cyrl dflt;\nlanguagesystem grek dflt;\n"+fea, tables=["GSUB"])

def fit_metrics(f, t, P, cat, basech, cps):
    """Give every glyph the reference's advance and room (`P.metrics`: [(path, share), ...], Apex's faces, which are
    Lucida Grande's widths).  Letters and figures are stretched to the reference's ink width, and to its height
    where it changed Go's (Apex Sans's capitals), then taken in by what that did to their strokes; everything
    else keeps its drawing and is centred where the reference's ink is.  An italic (slope `t`) is fitted
    upright and leans as the reference does after; that slope is returned."""
    refs=[(ref_boxes(p),w) for p,w in P.metrics]; glyf=f['glyf']; hm=f['hmtx']; n=0
    lean=refs[0][0][1]['slope'] if t else 0.0
    def ref(name):
        if any(name not in r[0] for r,_ in refs): return None
        adv=sum(r[0][name][1]*w for r,w in refs); bs=[r[0][name][0] for r,_ in refs]
        if any(b is None for b in bs): return None, adv
        return tuple(sum(b[i]*w for b,(_,w) in zip(bs,refs)) for i in range(4)), adv
    ext=lambda cs: (min(p[0] for c in cs for p in c), max(p[0] for c in cs for p in c))
    thin=glyf['minus'].yMax-glyf['minus'].yMin        # a sign's stroke
    for name in f.getGlyphOrder():
        r=ref(name); g=glyf[name]
        if r is None: continue
        box,adv=r
        if g.numberOfContours<=0 or box is None: hm[name]=(round(adv), hm[name][1]); continue
        cs=[[[x-y*t,y,on] for x,y,on in c] for c in contours_of(g,glyf)]; x0,x1=ext(cs); c1=cat.get(name,'')[:1]; letter=c1 in ('L','N')
        if not P.serifs and not P.mono and basech.get(name)=='l' and x1-x0<1.6*P.stem and ref('i'):   # Holm's l is a stem: an i's room
            tall=box[2]; (ib,ia)=ref('i'); x_=ib[0]+(adv-ia)/2; box=(x_, x_+(x1-x0), tall)     # (an l's height and advance)
        kx=(box[1]-box[0])/(x1-x0); ky=1.0; whole=False
        if t and letter:
            # an italic's letters are not the reference's (cursive, where its are the roman leaning): the letter
            # and its sides together are made the reference's advance
            kx=adv/hm[name][0]; whole=0.8<=kx<=1.25
        if P.mono and basech.get(name,name)=='r' and not t:
            # the mono's r has its foot, which the reference's has not: it is Go Mono's r in this cell, not
            # the reference's narrower one (left as it was it ran into the letter after it)
            w_=min((x1-x0)*adv/hm[name][0], adv-0.1*f['head'].unitsPerEm); box=((adv-w_)/2, (adv+w_)/2, box[2]); kx=w_/(x1-x0)
        if not ((letter or P.mono) and 0.72<=kx<=1.3): kx=1.0
        top=max(p[1] for c in cs for p in c)
        if letter and top>0:
            k0=box[2]/top*(MONO_CAPS if P.mono and cat.get(name)=='Lu' else 1)
            if 0.9<k0<1.1 and abs(k0-1)>0.0015: ky=k0
        if kx!=1 or ky!=1:
            boxes=0x2500<=cps.get(name,0)<=0x259F       # these fill the cell: no stroke to keep
            new=[]
            for c in cs:
                c=[[x*kx,y*ky,on] for x,y,on in c]
                if not boxes: c=offset(c, -(kx-1)*P.stem/2, -(kx-1)*P.stem/2, -(ky-1)*P.stem*0.8/2)
                new.append(c)
            a,b=ext(new); k2=(box[1]-box[0])/(b-a)
            if abs(k2-1)<0.08 and not whole: new=[[[x*k2,y,on] for x,y,on in c] for c in new]
            cs=new; n+=1
        if name=='hyphen' and not P.mono:              # as long as the reference's, whatever its room
            a,b=ext(cs); k2=(box[1]-box[0])/(b-a); cs=[[[x*k2,y,on] for x,y,on in c] for c in cs]
        if P.mono and name=='hyphen':                  # a cell's hyphen is no dash
            a,b=ext(cs); m_=(a+b)/2; cs=[[[m_+(x-m_)*0.74,y,on] for x,y,on in c] for c in cs]
        if name=='asciicircum' and not P.mono:
            # a caret as wide as the reference's and as deep (from a capital's height down to a quarter em):
            # an operator in code and a power's sign, seen before it is read -- larger, its strokes as they were
            ya=[p[1] for c in cs for p in c]; a,b=ext(cs); top=max(ya); kx_=(box[1]-box[0])/(b-a); ky_=(box[2]-0.25*f['head'].unitsPerEm)/(top-min(ya)); m_=(a+b)/2
            w_=P.stem*0.75; cs=[offset([[m_+(x-m_)*kx_, box[2]+(y-top)*ky_, on] for x,y,on in c], -(kx_-1)*w_/2, -(kx_-1)*w_/2, -(ky_-1)*w_/2) for c in cs]
        if name in OPERATORS and not P.mono:
            # the signs are the reference's size, each way, at their own stroke: Go's are a text's, small
            # beside these letters and smaller than one another (`<=` under `&&`)
            ya=[p[1] for c in cs for p in c]; a,b=ext(cs); lo,hi=min(ya),max(ya); kx_=(box[1]-box[0])/(b-a); ky_=(box[2]-box[3])/(hi-lo) if hi-lo>1.5*thin else 1; m_=(a+b)/2
            yb=box[3] if ky_!=1 else (box[2]+box[3])/2-(hi-lo)/2
            cs=[offset([[m_+(x-m_)*kx_, yb+(y-lo)*ky_, on] for x,y,on in c], -(kx_-1)*thin/2, -(kx_-1)*thin/2, -(ky_-1)*thin/2) for c in cs]
        if name=='periodcentered':                     # in the middle of a small letter, where the reference's is
            dy=box[2]-max(p[1] for c in cs for p in c); cs=[[[x,y+dy,on] for x,y,on in c] for c in cs]
        if P.mono and name in ('period','comma','colon','semicolon'):
            # a cell's points are Go Mono's, large to fill it, and beside these stems heavy: smaller, each from
            # where it stands (a point from the line, a comma from its head)
            new=[]
            for c in cs:
                xa=[p[0] for p in c]; ya=[p[1] for p in c]; cx=(min(xa)+max(xa))/2; tall=max(ya)-min(ya)>1.3*(max(xa)-min(xa))
                ay=max(ya)-(max(xa)-min(xa))/2 if tall else (min(ya) if min(ya)<0.1*P.xh else (min(ya)+max(ya))/2)
                new.append([[cx+(x-cx)*MONO_POINTS, ay+(y-ay)*MONO_POINTS, on] for x,y,on in c])
            cs=new
        under=None
        if name=='underscore' and P.mono:
            # a cell's underscore hangs clear of the baseline and is its cell's width: a run of them is one line
            lo=max(p[1] for c in cs for p in c)+0.096*f['head'].unitsPerEm; a,b=ext(cs); k2=(box[1]-box[0])/(b-a)
            cs=[[[x*k2,y-lo,on] for x,y,on in c] for c in cs]
        elif name=='underscore':
            # Ideal's: a rule on the baseline, not under it, longer than a hyphen and with room at each side.  In
            # `snake_case` it is a low dash between the feet of two words, clear of every descender (and of the
            # foot of a pane, which cut a hanging one off).  Wider than the reference's: its advance is its own.
            em=f['head'].unitsPerEm; lo=min(p[1] for c in cs for p in c); a,b=ext(cs); k2=0.566*em/(b-a); side=0.042*em
            cs=[[[(x-a)*k2+side,y-lo,on] for x,y,on in c] for c in cs]; under=round(0.566*em+2*side)
        push=0
        if P.mono and name in ('braceleft','braceright'):
            # a cell's brace is no wider than six tenths of it, and stands toward its outside: what it holds
            # has room, where a centred one's hook met the letter inside
            a,b=ext(cs); m_=(a+b)/2; k2=min(1, 0.6*adv/(b-a)); cs=[[[m_+(x-m_)*k2,y,on] for x,y,on in c] for c in cs]
            push=(-1 if name=='braceleft' else 1)*0.03*f['head'].unitsPerEm
        a,b=ext(cs); dx=0 if whole else (box[0]+box[1])/2-(a+b)/2+push
        if under: dx=0; adv=under
        set_contours(g, [[[x+dx+y*lean,y,on] for x,y,on in c] for c in cs]); g.recalcBounds(glyf); hm[name]=(round(adv), g.xMin)
    line=lambda key,i: round(sum(r[1][key][i]*w for r,w in refs))
    h=f['hhea']; o=f['OS/2']
    h.ascent,h.descent,h.lineGap=(line('hhea',i) for i in range(3))
    o.sTypoAscender,o.sTypoDescender,o.sTypoLineGap=(line('typo',i) for i in range(3)); o.usWinAscent,o.usWinDescent=(line('win',i) for i in range(2))
    if 'slash' in glyf.glyphs and 'backslash' in glyf.glyphs:
        # a backslash is a slash seen in a mirror: `/\\` and `\\/` are as wide at the foot as at the head
        cs=[[[x-y*lean,y,on] for x,y,on in c] for c in contours_of(glyf['slash'],glyf)]; a,b=ext(cs); m_=(a+b)/2
        d=hm['backslash'][0]/2-m_; new=[]
        for c in cs:
            c=[[2*m_-x+d+y*lean,y,on] for x,y,on in reversed(c)]
            i=next(i for i,p in enumerate(c) if p[2]); new.append(c[i:]+c[:i])
        set_contours(glyf['backslash'], new); glyf['backslash'].recalcBounds(glyf); hm['backslash']=(hm['backslash'][0], glyf['backslash'].xMin)
    return n, lean

def measure(f, P):
    """Read the source's own dimensions and set the contrast change needed to reach Ideal's bowl proportions."""
    from geom import shape, spans
    glyf=f['glyf']; P.xh=max(p[1] for c in contours_of(glyf['x'],glyf) for p in c)
    sp=spans(shape(f,'n'), P.xh*0.3)[0]; P.stem=round(sp[1]-sp[0]); P.k=P.stem/REG_STEM
    P.asc=max(p[1] for c in contours_of(glyf['l'],glyf) for p in c); P.cap=max(p[1] for c in contours_of(glyf['H'],glyf) for p in c)
    o=shape(f,'o'); b=o.bounds; v=spans(o,(b[1]+b[3])/2)[0]; h=spans(o,(b[0]+b[2])/2,False)[0]
    stem=P.stem+2*P.thin_x; tb=P.bar
    r=tb[0][1] if stem<=tb[0][0] else tb[-1][1] if stem>=tb[-1][0] else next(a[1]+(b_[1]-a[1])*(stem-a[0])/(b_[0]-a[0]) for a,b_ in zip(tb,tb[1:]) if a[0]<=stem<=b_[0])
    P.thin_curve=P.contrast*(P.bowl*stem-(v[1]-v[0]))/2; P.thick_y=P.contrast*(r*P.bar_scale*stem-(h[1]-h[0]))/2; P.thin_x*=P.contrast
    P.desc=min(p[1] for c in contours_of(glyf['p'],glyf) for p in c)

def build(src, dst, P):
    f=TTFont(src, recalcTimestamp=False); glyf=f['glyf']; stats=dict(dots=0, commas=0, terminals=0)
    t=-math.tan(math.radians(f['post'].italicAngle)); t=0.2 if abs(t-0.2)<0.01 else t     # Go's italics are an exact 1:5 shear
    P._ital=bool(t)
    if t:   # work upright, slant again at the end
        for name in f.getGlyphOrder():
            g=glyf[name]
            if g.numberOfContours>0: set_contours(g, [[[x-y*t,y,on] for x,y,on in c] for c in contours_of(g,glyf)]); g.recalcBounds(glyf)
    P.mono=bool(f['post'].isFixedPitch); cell=f['hmtx']['n'][0]
    if P.mono:
        P.bar_scale=0.86; cn=contours_of(glyf['n'],glyf)[0]; serif=min(p[1] for p in cn if p[1]>20); stats['deslab']=0
        keep={ckey(contours_of(glyf[n],glyf)[0]) for n in KEEP_SLABS}
        import unicodedata
        letters={n for u,n in f.getBestCmap().items() if unicodedata.category(chr(u))[0] in 'LN'}
        kept={n for u,n in f.getBestCmap().items() if unicodedata.normalize('NFD',chr(u))[0] in 'ijlI1r'}   # (an accented one's outline is not always its letter's, point for point)
        tees={n for u,n in f.getBestCmap().items() if unicodedata.normalize('NFD',chr(u))[0] in 'TΤТ'}   # a T's bar is no slab, however short a bold's is
        for name in f.getGlyphOrder():
            g=glyf[name]
            if g.numberOfContours<=0 or name not in letters: continue
            out=[]
            for c in contours_of(g,glyf):
                if ckey(c) in keep or name in kept: out.append(c); continue
                c2,nrm=deslab(c, serif, 320 if name in tees else 420); out.append(c2); stats['deslab']+=nrm
            set_contours(g,out); g.recalcBounds(glyf)
    measure(f, P); k=P.k
    force=surgery(f, P); stats['surgery']=len(force)
    import unicodedata as ud
    cat={n:ud.category(chr(u)) for u,n in f.getBestCmap().items()}; stats['serifs']=0
    basech={n:ud.normalize('NFD',chr(u))[0] for u,n in f.getBestCmap().items()}
    blocks={n for u,n in f.getBestCmap().items() if 0x2500<=u<=0x25FF}   # box drawing, shades, geometric shapes stay as they are
    s=P.xh/(P.xh+2*P.thick_y); P._xh=P.xh; P._asc=(P.asc+2*P.thick_y)*s
    fit=lambda c:[[x,(y+P.thick_y)*s,on] for x,y,on in c]
    slant=lambda c:[[x+y*t,y,on] for x,y,on in c]
    dotk=P.dot-0.16*(k-1)
    for name in f.getGlyphOrder():
        g=glyf[name]
        if g.numberOfContours<=0: continue
        cs=contours_of(g, glyf); new=[]
        mx=(cell-P.paren_adv)/2 if P.mono else 0; bx=(cell-880)/2 if P.mono else 0; shift=lambda cs,d:[[[x+d,y,on] for x,y,on in c] for c in cs]
        drawn = {'parenleft': lambda: shift([paren(P.paren_adv, k=k)], mx+60 if P.mono else 0), 'parenright': lambda: shift([paren(P.paren_adv, True, k=k)], mx-60 if P.mono else 0),
                 'braceleft': lambda: shift([brace(880, k=k)], bx+(30 if P.mono else 0)), 'braceright': lambda: shift([brace(880, True, k=k)], bx-(30 if P.mono else 0)),
                 'asterisk': lambda: [asterisk(cell/2 if P.mono else 598, 700, w_out=172*k, r_valley=78*k)]}.get(name) if P.punct else None
        if drawn:
            set_contours(g, [slant([[x,y*s,on] for x,y,on in c]) for c in drawn()]); g.recalcBounds(glyf)
            f['hmtx'][name]=(P.paren_adv if name.startswith('paren') and not P.mono else f['hmtx'][name][0], g.xMin); continue
        for ci,c in enumerate(cs):
            c=[list(map(float,p[:2]))+[p[2]] for p in c]; a=area(c); sign=1 if a>0 else -1; outer=a<0
            r=is_rect(c, k) if P.punct and ci not in force.get(name,()) and name not in blocks else None
            cm=is_comma(c, k) if P.punct else None
            if r:       # dots stay round in the italics: only their position is slanted
                x,y,w,h=r; cy=(y+h/2)*s
                new.append(dot(x+w/2+cy*t, cy, w*dotk/2)); stats['dots']+=1; continue
            if cm:
                (x,y,w),fx,fy=cm
                q=comma(x+w/2, (y+w/2)*s, w*dotk/2, fx, fy); new.append(slant(q if fx*fy>0 else q[::-1])); stats['commas']+=1; continue
            box=boxlike(c) is not None and ci not in force.get(name,()) and name not in FLARED_BOXES
            c=fit(offset(c, P.thin_x, P.thin_curve, P.thick_y)) if name not in LIGHT else [[x,y*s,on] for x,y,on in c]
            P._skip=None
            if outer and not box:
                if P.serifs and (cat.get(name,'')[:1]=='L' or name in SERIF_FIGS):
                    P._skip=None; c,ns=add_serifs(c, P, sign, cat[name]=='Lu', basech.get(name,'')); stats['serifs']+=ns
                    if not t and basech.get(name,'') in ('f','r'): c,nb=beak_fr(c, P); stats['serifs']+=nb
                elif not P.serifs: angle_tops(c, P, sign)
                stats['terminals']+=len(terminals(c,P,sign))
                c=finish_strokes(c, P, sign)
            new.append(slant(c))
        sb=round(P.serif_space*k**0.5*(0.45 if P._ital and cat.get(name)=='Ll' else 1)) if P.serifs and cat.get(name,'')[:1]=='L' else 0   # figures keep their tabular width     # room for the serifs
        if sb: new=[[[x+sb,y,on] for x,y,on in c] for c in new]
        set_contours(g, new); g.recalcBounds(glyf); f['hmtx'][name]=(f['hmtx'][name][0]+2*sb, g.xMin)
    if P.metrics:
        stats['fitted'],t=fit_metrics(f, t, P, cat, basech, {n:u for u,n in f.getBestCmap().items()})
    if P.metrics and not P.mono: brackets(f, t)
    if P.metrics and not P.serifs and not P.mono: stats['told']=told_apart(f, t)
    for tb in ('fpgm','prep','cvt ','gasp'):
        if tb in f: del f[tb]
    ribbi=P.style in ('Regular','Italic','Bold','Bold Italic')
    fam1=P.family if ribbi else P.family+' '+P.style.replace(' Italic','')
    sty2=P.style if ribbi else ('Italic' if 'Italic' in P.style else 'Regular')
    full=f"{P.family} {P.style}"; ps=P.family.replace(' ','')+'-'+P.style.replace(' ','')
    nm=f['name']
    for nid,val in {1:fam1,2:sty2,3:full+' dev',4:full,6:ps,16:P.family,17:P.style}.items():
        nm.setName(val,nid,3,1,0x409); nm.setName(val,nid,1,0,0)
    if not P.mono:
        import kern
        ks,pair=kern.add_kerning(f, slant=t, floor=P.kern_floor*(1 if not P.serifs else 0.6), strength=0.85, kmax=90, more=None if P.serifs else {('I','T'):44, ('T','I'):44}, ends=None if P.serifs else 135)
        stats['kern']=ks['pairs']; stats['rules']=ks['rules']
        stats['eg']=' '.join(f"{p}{pair(*p)}" for p in ('AV','To','Ty','LT','ry','r.','P.','f)','vw','oo','nn','HH','“A','Yo','ke'))
    if P.metrics: stats['maths']=maths(f, P.k>1.3, t, P.mono); contextual(f, t)
    f.save(dst)
    stats.update(stem=round(P.stem), thin_curve=round(P.thin_curve,1), thick_y=round(P.thick_y,1)); return stats

MONO={'Regular':'Go-Mono','Italic':'Go-Mono-Italic','Bold':'Go-Mono-Bold','Bold Italic':'Go-Mono-Bold-Italic'}
STYLES={'Regular':'Go-Regular','Italic':'Go-Italic','Medium':'Go-Medium','Medium Italic':'Go-Medium-Italic','Bold':'Go-Bold','Bold Italic':'Go-Bold-Italic'}
SERIF={'Regular':'Go-Regular','Italic':'Go-Italic','Bold':'Go-Bold','Bold Italic':'Go-Bold-Italic'}
HERE=os.path.dirname(os.path.abspath(__file__))
GO=os.path.join(HERE,'../../crates/apex-client/assets/fonts/go')
if __name__=='__main__':
    # build.py [OUTDIR] [GODIR]: every style whose Go source is in GODIR (apex bundles no Go Medium)
    out=sys.argv[1] if len(sys.argv)>1 else os.path.join(HERE,'../../crates/apex-client/assets/fonts/holm')
    go=sys.argv[2] if len(sys.argv)>2 else GO
    os.makedirs(out, exist_ok=True)
    apex=os.path.join(HERE,'../../crates/apex-client/assets/fonts/apex')
    def metrics(ref, style):
        """Apex's face of the same style; a Medium is halfway between its Regular and its Bold."""
        it='Italic' if 'Italic' in style else ''
        if 'Medium' in style: faces=(('Regular' if not it else 'Italic',0.5),('Bold'+it,0.5))
        else: faces=((style.replace(' ',''),1.0),)
        paths=tuple((f'{apex}/{ref}-{s_}.ttf',w) for s_,w in faces)
        return paths if all(os.path.exists(p) for p,_ in paths) else ()
    for family,file,ref,styles,params in (('Holm Sans','HolmSans','ApexSans',STYLES,{}),('Holm Serif','HolmSerif','ApexSerif',SERIF,dict(serifs=True,contrast=0.5)),('Holm Mono','HolmMono','ApexMono',MONO,{})):
        for style,src in styles.items():
            if not os.path.exists(f'{go}/{src}.ttf'): continue
            st=build(f'{go}/{src}.ttf', f"{out}/{file}-{style.replace(' ','')}.ttf", Params(family=family, style=style, metrics=metrics(ref,style), **params))
            print(f"{family} {style}: " + ' '.join(f'{k}={v}' for k,v in st.items() if k!='eg'))
