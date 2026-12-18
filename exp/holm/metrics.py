import sys; sys.path.insert(0,'tools')
from fontTools.ttLib import TTFont
from geom import shape, spans
def rep(path):
    f=TTFont(path); upm=f['head'].unitsPerEm; k=1000/upm
    b=lambda c: shape(f,c).bounds
    xh=b('x')[3]; cap=b('H')[3]; asc=b('l')[3]; desc=b('p')[1]; fig=b('0')[3]
    gs=f.getGlyphSet(); cm=f.getBestCmap(); adv=lambda c: gs[cm[ord(c)]].width
    def stem(c,frac,ref): 
        s=spans(shape(f,c), ref*frac); return [round((b_-a)*k) for a,b_ in s]
    l=shape(f,'l'); I=shape(f,'I')
    prof=lambda g,top:[round((spans(g,top*t)[0][1]-spans(g,top*t)[0][0])*k,1) for t in (.04,.15,.3,.5,.7,.85,.96)]
    o=shape(f,'o'); ov=spans(o,xh/2); ob=o.bounds; oh=spans(o,(ob[0]+ob[2])/2,False)
    O=shape(f,'O'); Ov=spans(O,cap/2); Ob=O.bounds; Oh=spans(O,(Ob[0]+Ob[2])/2,False)
    print(f"{path.split('/')[-1]:34s} upm {upm}")
    print(f"  per-1000: xh {xh*k:.0f} cap {cap*k:.0f} asc {asc*k:.0f} desc {desc*k:.0f} fig {fig*k:.0f}  xh/cap {xh/cap:.3f}")
    print(f"  l stem profile bottom→top {prof(l,asc)}   I {prof(I,cap)}")
    print(f"  n stems {stem('n',.3,xh)}  o: vert {round((ov[0][1]-ov[0][0])*k)} horiz {round((oh[0][1]-oh[0][0])*k)}  O: vert {round((Ov[0][1]-Ov[0][0])*k)} horiz {round((Oh[0][1]-Oh[0][0])*k)}")
    print("  adv/1000: "+' '.join(f"{c}{adv(c)*k:.0f}" for c in "nomaetilHOM0 .,"))
    print(f"  o overshoot {-(ob[1])*k:.0f}/{(ob[3]-xh)*k:.0f}  hhea {f['hhea'].ascent*k:.0f}/{f['hhea'].descent*k:.0f}/{f['hhea'].lineGap*k:.0f}")
for p in sys.argv[1:]: rep(p)
