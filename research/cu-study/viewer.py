"""Static offline numerical reports. Encode source crops and categorical assessment rasters losslessly."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from tables import *
import numpy as np
from scipy import ndimage as ndi
from domain import edges
from PIL import Image
from base64 import b64encode
import io
from html import escape

STATIC=HERE/"offline"
REPORT=OUT/"reports"
_DISK=np.arange(-2,3)**2
DISK=(_DISK[:,None]+_DISK[None,:])<=4


def png(data):
    stream=io.BytesIO()
    Image.fromarray(np.asarray(data,dtype="u1")).save(stream,"PNG")
    return b64encode(stream.getvalue()).decode("ascii")


def raw_item(f,cut,title,note,detail,has_ids=False):
    x,y,w,h=cut
    sl=np.s_[y:y+h,x:x+w]
    valid=f["valid"][sl]
    truth=f["truth"][sl]&valid
    mask=np.where(truth,np.where(f["weak"][sl],3,2),valid)
    return dict(raw=png(f["raw"][sl]),name=title,note=note,detail=detail,hasIds=has_ids,shape=f"{w} × {h} px",
                truth=dict(name="생성 정답" if has_ids else "검수 경계",map=png(mask),
                    score=f"유효 {valid.mean()*100:.1f}%"),panels=[])


def panel_map(f,pred,merge=None,split=None,tiny=None,uncertain=None):
    valid=f["valid"]
    p=edges(pred)&valid
    boundary=f["truth"]&valid
    near=ndi.binary_dilation(boundary,structure=DISK)
    missed=boundary&~ndi.binary_dilation(p,structure=DISK)
    mask=np.where(p,np.where(near,2,4),np.where(missed,3,valid)).astype("u1")
    for v,flag in [(merge,8),(split,16),(tiny,32),(uncertain,64)]:
        if v is not None:
            assert v.shape==valid.shape
            mask[(v>0)&valid]|=flag
    return mask


def append_panel(item,cut,name,score,mask,focus=False,uncertainty=False):
    x,y,w,h=cut
    data=mask[y:y+h,x:x+w]
    assert data.shape==(h,w)
    item["panels"].append(dict(name=name,score=score,map=png(data),selected=bool(focus),uncertain=bool(uncertainty)))


def grid(keys,rows):
    def cell(v):return escape(str(v))
    h="".join(f"<th scope='col'>{cell(k)}</th>" for k in keys)
    body=[]
    for r in rows:
        r=list(r)
        assert len(r)==len(keys)
        t="<th scope='row'>"+cell(r[0])+"</th>"+"".join("<td>"+cell(v)+"</td>" for v in r[1:])
        body.append("<tr>"+t+"</tr>")
    return ("<div class='scroll' tabindex='0' role='region' aria-label='비교표 가로 이동'><table><thead><tr>"+h+
            "</tr></thead><tbody>"+"".join(body)+"</tbody></table></div>")


def details(header,content,opened=False):
    return ("<details"+(" open" if opened else "")+"><summary>"+escape(header)+"</summary>"+content+"</details>")


def para(*lines):
    return "".join("<p>"+escape(line)+"</p>" for line in lines)


def bullets(*lines):
    return "<ul>"+"".join("<li>"+escape(line)+"</li>" for line in lines)+"</ul>"


def metric(label,unit,note,top=100,lower=False,sorted=True,digits=2):
    return dict(label=label,unit=unit,note=note,max=top,lower=lower,sorted=sorted,digits=digits)


def render(dest,data,**kwargs):
    assert len(data["items"])>0 and len(data["scores"])>0
    html=read(STATIC/"frame.html")
    text=json.dumps(data,ensure_ascii=False,allow_nan=False,separators=(",",":")).replace("<","\\u003c")
    for k,v in kwargs.items():
        if "@@"+k.upper()+"@@" not in html:raise ValueError(k)
        html=html.replace("@@"+k.upper()+"@@",v if k in ("details","method") else escape(v))
    html=html.replace("@@STYLE@@",read(STATIC/"frame.css")).replace("@@SCRIPT@@",read(STATIC/"frame.js"))
    assert html.count("@@")==2
    html=html.replace("@@DATA@@",text)
    dest.parent.mkdir(exist_ok=True,parents=True)
    dest.write_text(html,encoding="utf8",newline="\n")
    return dict(path=dest.as_posix(),sha=sha(dest),size=dest.stat().st_size,samples=len(data["items"]),
                images=sum(len(it["panels"])+2 for it in data["items"]))
