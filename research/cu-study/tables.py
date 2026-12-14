"""Tables and confidence intervals for the local research notes."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from statistics import mean,stdev

NAMES={"ds":"DS U-Net","plain":"소형 U-Net","nested":"축소 U-Net++","attention":"Attention U-Net",
       "resnet":"ResNet34 U-Net","hybrid":"Hybrid","segformer":"SegFormer 계열","convnext":"ConvNeXt Tiny U-Net",
       "r3":"초기 R3","cu31":"0.4.31","cu32":"0.4.32","photo":"0.4.32 사진용","cu33":"0.4.33"}
def name(v):return NAMES.get(v,v)
def fmt(x,n=2,scale=1):
    return "—" if x is None else f"{x*scale:,.{n}f}"
def pct(x,n=2):return fmt(x,n,100)
def delta(x):return "—" if x is None else f"{x*100:+.2f}"
def spread(seq,scale=100):
    a=[x for x in seq if x is not None]
    if not a:return "—"
    return fmt(mean(a),2,scale)+(" ± "+fmt(stdev(a),2,scale) if len(a)>1 else "")
def table(keys,rows,left=1):
    def row(vs):
        vs=list(vs)
        if len(vs)!=len(keys):raise ValueError((keys,vs))
        return "| "+" | ".join(str(v).replace("|","\\|").replace("\n"," ") for v in vs)+" |"
    return "\n".join([row(keys),row(["---"]*left+["---:"]*(len(keys)-left)),*(row(r) for r in rows)])
def save(path,sections):
    path=Path(path)
    path.parent.mkdir(exist_ok=True,parents=True)
    txt="\n\n".join(v.strip() for v in sections)+"\n"
    assert not any(q in txt for q in ["nan ±","None%","None점","TBD","undefined"])
    path.write_text(txt,encoding="utf8",newline="\n")
def marks(r,keys=("f1","precision","recall","weak_recall","unique")):
    return [pct(r.get(k)) for k in keys]
