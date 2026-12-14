"""Quality check only. No predictions. Recompute historical training orientation masks independently."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from paired.source import *
import cv2
from collections import Counter

THIN_DOI="10.5281/zenodo.17079414"


def make_thin():
    with hdf.File(hdf.THIN) as f:
        def get_one(component,k):
            return f.numeric(f"1/{component}/Header/{k}").item()
        shapes={k:tuple(int(get_one(k,c+" Cells")) for c in ('Y','X')) for k in ('EBSD','Electron Image')}
        units={k:tuple(get_one(k,c+" Step") for c in ('X','Y')) for k in shapes}
        assert shapes["EBSD"]==(282,410) and shapes['Electron Image']==(704,1024)
        d=dict(doi=THIN_DOI,shapes=shapes,spacing_um=units)
        ids=f.numeric('1/Data Processing/Analyses/GrainSizing/Data/Grain Index').astype(int)
        d["original_labels"]=np.bincount(ids).tolist()
        assert d["original_labels"]==[0,115617,1,2]
        for field in ["EBSD","Data Processing"]:
            read_one=lambda k:f.numeric("1/"+field+"/Data/"+k)
            e=read_one("Euler").reshape(shapes["EBSD"]+(3,))
            indexed=read_one("Phase").reshape(shapes["EBSD"])==1
            result=d[field]={}
            for th,(m,info) in orientation_data(dict(indexed=indexed,eulers=e)).items():
                result[str(th)]=dict(**info,largest=int(np.bincount(m.ravel())[1:].max()),interfaces=int(copper.seams(m).sum()))
        arrays={"bc":grey(f.numeric("1/EBSD/Data/Band Contrast").reshape(shapes["EBSD"]))}
        for part in ("Lower Centre","Lower Left","Lower Right","Upper Left","Upper Right","SE"):
            key='FSE/'+part+' 2' if part!='SE' else 'SE/Electron Image 1 (SE)'
            t=f.numeric("1/Electron Image/Data/"+key).reshape(shapes["Electron Image"])
            arrays[part.replace(" ","")]=grey(t)
        arrays["mean"]=np.rint(np.mean([arrays["Lower"+q] for q in FS],axis=0)).astype(np.uint8)
        d["signal"]={k:dict(shape=a.shape,pixel_hash=digest(a.tobytes()),
                               clipped_min=float((a==0).mean()),clipped_max=float((a==255).mean()))
                     for k,a in arrays.items()}
    return d,arrays


def compare_train():
    s,data=read_pair()
    original=get(OLD/"screen.json")["inputs"]["copper29"]
    assert original["role"]=="train" and original["doi"]==DOI
    with np.load(hdf.TRAIN/"registered.npz",allow_pickle=False) as z:
        assert digest(z["sem"].tobytes())==original["pixels"]
        mask=z["mask"]
    check={}
    with np.load(hdf.TRAIN/"ebsd-core.npz",allow_pickle=False) as z:
        assert np.array_equal(z["bc"],data["bc"])
        for th,(y,r) in orientation_data(data).items():
            near=mask&z["valid"]&(z["lab"]>0)&(y>0)
            def agreement(first,second,region):
                a=first[region]
                b=second[region]
                pairs=np.unique(np.column_stack([a,b]),axis=0)
                return dict(sites=int(region.sum()),contact_disagreements=int(((first!=second)&region).sum())) if first.dtype==np.bool_ else dict(overlaps=len(pairs),old_regions=len(np.unique(a)),current_regions=len(np.unique(b)))
            def towards(l):
                return [l[:-1]!=l[1:],l[:,:-1]!=l[:,1:]]
            edges=[agreement(a,b,c) for a,b,c in zip(towards(z["lab"]),towards(y),[near[:-1]&near[1:],near[:,:-1]&near[:,1:]])]
            check[str(th)]=dict(regions=r,common=agreement(z["lab"],y,near),bonds=edges)
    return dict(doi=DOI,role="historical auxiliary train only",meta=s,old=original,checks=check,independent_test=False)


def main():
    DIR.mkdir(exist_ok=True,parents=True)
    check=copper.validate()
    old=compare_train()
    print('Prior training material',old['checks']['10'])
    thin,frames=make_thin()
    print(thin["EBSD"]["10"],thin["Data Processing"]["10"])
    print([(n,round(100*v['clipped_min'],2),round(100*v['clipped_max'],2)) for n,v in thin["signal"].items()])
    src=signature([hdf.TRAIN/"registered.npz",hdf.TRAIN/"ebsd-core.npz",OLD/"screen.json",Path(__file__).resolve(),
                   HERE/"paired/hdf.py",HERE/"paired/source.py",HERE/"paired/copper.py"])
    record=dict(test=check,old=old,thin=thin,inputs={**src,hdf.SOURCE.as_posix():EXPECTED,hdf.THIN.as_posix():hdf.THIN_SHA})
    p=DIR/"source-review.json"
    if p.is_file():assert get(p)==json.loads(json.dumps(record))
    else:put(p,record)
    t=DIR/"thin.npz"
    if not t.exists():np.savez_compressed(t,**frames)
    with np.load(t,allow_pickle=False) as z:assert all(np.array_equal(z[k],v) for k,v in frames.items())
    fig=np.vstack([np.hstack([cv2.resize(frame,(328,226),interpolation=cv2.INTER_AREA)
                           for frame in list(frames.values())[n:n+4]]) for n in (0,4)])
    assert cv2.imwrite(str(DIR/"thin-plates.png"),fig)


if __name__=="__main__":main()
