"""Create isolated diagnostic line readings. Never mark them as expert labels."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from blind.prepare_fields import *
import os
import io
from contextlib import redirect_stdout
os.environ["CU_LABEL192_WORKSPACE"]=str(D.resolve())
sys.path.insert(0,str(TOOLS/"label192"))
import label192 as lines

assert lines.TILES.resolve()==TILES.resolve()


def render(name):
    if (D/"labels.json").exists():raise RuntimeError("Sealed")
    source=HOME/"lines"/(name+".txt")
    tile=TILES/name
    folder=tile/"blind"
    folder.mkdir(exist_ok=True)
    value=read(source)
    dest=folder/"design.txt"
    rev=tile/"edits"
    rev.mkdir(exist_ok=True)
    if not dest.exists() or value!=read(dest):
        stub=f"{len(list(rev.glob('*.txt')))+1:02d}.txt"
        (rev/stub).write_bytes(source.read_bytes())
        log(tile/"timeline.jsonl",dict(at=now(),filename=stub,sha256=sha(source)))
        dest.write_bytes(source.read_bytes())
    with redirect_stdout(io.StringIO()):lines.render(name,"blind")
    info=get(folder/"stats.json")
    print(name,{k:v for k,v in info.items()if k!="role"})


def grid(key,role="raw",scale=3):
    root,r,a=lines.load(key)
    ox,oy=r["context_offset"]
    xx,yy=r["source_xywh"][2:]
    if role=="raw":im=a
    elif role=="enh":im=lines.enhance(a)
    else:
        rgb=np.tile(lines.enhance(a)[:,:,None],(1,1,3))
        reg=rgb[oy:oy+yy,ox:ox+xx]
        for layer,color in [("uncertain",[215,122,4]),("boundary",[255,16,54]),("weak",[254,230,0])]:
            mask=np.asarray(Image.open(root/"blind"/(layer+".png")))>0
            reg[mask]=color
        im=rgb
    chart=lines.panel(im,(0,0,xx,yy),scale,(ox,oy),key+" "+role,(xx,yy),labels=role=="marks")
    chart.save(root/(role+".png"))


def main(argv):
    cmd=argv[0]
    locked=get(D/"areas.json")["tiles"]
    for key in argv[1:] or list(locked):
        assert key in locked
        if cmd=="render":render(key)
        if cmd=="view":
            for role in ("raw","enh"):grid(key,role)
        if cmd in ("render","overlay"):grid(key,"marks")
        if cmd=="zoom":
            for role in ("raw","enh"):grid(key,role,5)


if __name__=="__main__":main(sys.argv[1:])
