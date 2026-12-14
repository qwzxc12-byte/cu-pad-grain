"""Error maps anchored to the same instance and boundary numerators as the score tables."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from viewer import *
from bench import limits
from metrology import instance_detail
from audit_runs import close
from grain_nn import label_boundaries


def panel(r,labels,profile,risk=None):
    active=r["valid"]
    actual=r["truth"]
    info,regions=instance_detail(actual,labels,active,r["raw"],r["sx"],r["sy"],limits(),locate=True)
    assert info==profile["info"]
    target=edges(actual)
    assert np.array_equal(target,label_boundaries(actual))
    m=np.isin(labels,regions["merged_ids"])
    s=np.isin(actual,regions["split_ids"])
    t=np.isin(actual,regions["missed_small_ids"])
    assert len(regions["missed_small_ids"])==info["bins"]["tiny"]["missed"]
    uncertainty=None
    if risk is not None:
        z=risk[active]
        k=len(z)-int(np.ceil(len(z)*.10))
        cut=np.partition(z,k)[k]
        uncertainty=risk>=cut
    field=dict(r,truth=target)
    pix=panel_map(field,labels,m,s,t,uncertainty)
    kind=pix&7
    assert not np.any(pix[~active])
    pred=edges(labels)&active
    assert np.array_equal((kind==2)|(kind==4),pred)
    assert np.array_equal(m&active,(pix&8)>0) and np.array_equal(s&active,(pix&16)>0) and np.array_equal(t&active,(pix&32)>0)
    if pred.any() and (target&active).any():
        close(float((kind==2).sum()/pred.sum()),profile["metrics"]["boundary_precision_2px"])
        close(float(1-(kind==3).sum()/(target&active).sum()),profile["metrics"]["boundary_recall_2px"])
    return pix


def setup_item(r,title,label):
    visible=dict(r,truth=edges(r["truth"]))
    y,x=np.where(r["roi"])
    # Display all of the specimen; remove large empty margins only.
    x0=max(0,int(x.min())-10)
    y0=max(0,int(y.min())-10)
    x1=min(int(x.max())+11,r["raw"].shape[1])
    y1=min(int(y.max())+11,r["raw"].shape[0])
    cut=(x0,y0,x1-x0,y1-y0)
    note=f"{r['id']} · {fmt(r['sx'])} × {fmt(r['sy'])} nm/px"
    item=raw_item(visible,cut,title,note,label,True)
    return item,cut


def add_item(r,item,cut,t,profile,labels,risk=None,highlight=False):
    pic=panel(r,labels,profile,risk)
    txt=f"F1 {pct(profile['metrics']['instance_f1_50'])} · {profile['info']['predicted']}개"
    append_panel(item,cut,t,txt,pic,highlight,risk is not None)
    missed=(pic&32)>0
    yy,xx=np.where(missed)
    ids,inverse=np.unique(r["truth"][missed],return_inverse=True)
    assert len(ids)==profile["info"]["bins"]["tiny"]["missed"]
    marker=[]
    for i in range(len(ids)):
        mx=float(xx[inverse==i].mean())-cut[0]
        my=float(yy[inverse==i].mean())-cut[1]
        assert 0<=mx<cut[2] and 0<=my<cut[3]
        marker.append([mx,my])
    item["panels"][-1]["tinyPoints"]=marker


def final_view(dest,data,**params):
    info=render(dest,data,**params)
    # Keep the earlier 34/35 viewer and embedded bytes unmodified.
    before=read(dest)
    after=before.replace("uncertain:'예측 불일치'","uncertain:'예상 오류 상위 10%'")
    assert after!=before
    dest.write_text(after,encoding="utf8",newline="\n")
    return dict(info,sha=sha(dest),size=dest.stat().st_size)
