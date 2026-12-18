"""Specimen sheets: sheet(out, [(font, size, text), ...]).  A font is a path or one of the names below.
Needs the renderer compiled once: swiftc -O render.swift -o render"""
import json,subprocess,os,tempfile
HERE=os.path.dirname(os.path.abspath(__file__))
F=os.path.expanduser('~/Library/Fonts/'); GO=os.path.join(HERE,'../../crates/apex-client/assets/fonts/go/')
HOLM=os.path.join(HERE,'../../crates/apex-client/assets/fonts/holm/')
fonts={'go':GO+'Go-Regular.ttf','ideal':F+'IdealSansSSm-Book-Pro.otf','gomono':GO+'Go-Mono.ttf','lb':F+'LucidaBright.otf',
       'sans':HOLM+'HolmSans-Regular.ttf','serif':HOLM+'HolmSerif-Regular.ttf','mono':HOLM+'HolmMono-Regular.ttf'}
def sheet(out, rows, width=1500):
    lines=[]
    for font,size,text in rows:
        f=fonts.get(font,font)
        lines.append({'font':os.path.abspath(f) if '/' in f else f,'size':size,'text':text})
    with tempfile.NamedTemporaryFile('w',suffix='.json',delete=False) as t: json.dump({'width':width,'lines':lines},t)
    subprocess.run([os.path.join(HERE,'render'),out,t.name],check=True); os.unlink(t.name)
