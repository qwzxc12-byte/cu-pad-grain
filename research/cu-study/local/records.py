"""Local-only data adapter for the existing directory layout plus raw and partial samples."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from grain_splits import SampleRegistry,lineage,merge,normalize,ROLES
import re
import ctypes
import numpy as np
import cv2
from PIL import Image
from scipy import ndimage as ndi
from domain import edges

TRUSTED={"human_manual","human_corrected","human_reviewed","synthetic_truth"}
FILES=("sample.json","image.pgm","roi.pgm","labels.u32","boundary.pgm","valid.pgm","weak.pgm","uncertain.pgm")


def local(path):
    p=Path(path)
    if str(p).startswith(("\\\\","//")) or "://" in str(path):
        raise ValueError("로컬 디스크의 경로만 지정하세요.")
    p=p.absolute()
    if os.name=="nt" and ctypes.windll.kernel32.GetDriveTypeW(ctypes.c_wchar_p(p.anchor)) not in [2,3,6]:
        raise ValueError("네트워크 드라이브는 사용할 수 없습니다.")
    for parent in (p,*p.parents):
        if parent.is_symlink() or (hasattr(parent,"is_junction") and parent.is_junction()):
            raise ValueError("연결된 경로를 허용하지 않습니다.")
    return p.resolve()


def within(root,part):
    q=Path(part)
    if q.is_absolute() or q.drive or any(t in (".","..") for t in q.parts) or ":" in str(part):
        raise ValueError("폴더 내부 상대 경로가 필요합니다.")
    p=local(root/q)
    if not p.is_relative_to(root) or p==root:raise ValueError("자료 폴더 외부 경로")
    return p


def gray(p):
    with Image.open(p) as im:
        if im.mode not in ("L","1"):raise ValueError("8비트 회색조 PGM이 필요합니다.")
        a=np.asarray(im.convert("L")).copy()
    return a


def identity(a):
    values=[]
    for x in (a,np.fliplr(a)):
        for k in range(4):
            g=np.rot90(x,k)
            values.append(digest(str(g.shape).encode()+g.tobytes()))
    return min(values)


def triple(meta,row):
    role=row["split"]
    if role not in ROLES:raise ValueError("분할은 train, tune, test 가운데 하나입니다.")
    if not normalize(row["die"]) or not normalize(row["group"]):raise ValueError("Die와 조건명을 지정하세요.")
    file_id=normalize(row["original"])
    if not re.fullmatch("[0-9a-f]{64}",file_id) or file_id!=normalize(meta.get("original_sha256")):
        raise ValueError("원본 식별 지문이 없거나 일치하지 않습니다.")
    kind=meta.get("label_origin")
    raw=kind=="unlabeled"
    if raw:
        if role!="train" or meta.get("reviewed") is not False:
            raise ValueError("무라벨 원본은 미검수 훈련 전용입니다.")
    elif (kind not in TRUSTED or meta.get("reviewed") is not True or
          (kind=="synthetic_truth")!=(meta["source"]=="synthetic")):
        raise ValueError("임시 라벨을 검수 정답으로 사용할 수 없습니다.")
    return raw


def sample(row,include=True):
    path=row["path"]
    g=gray(path/"image.pgm")
    def mask(k,default):
        file=path/(k+".pgm")
        if not file.is_file():return default.copy()
        m=gray(file)
        if m.shape!=g.shape:raise ValueError("마스크 크기 불일치")
        return m!=0
    meta=row["meta"]
    if "crop_xywh" in meta and tuple(meta["crop_xywh"][2:])!=g.shape[::-1]:raise ValueError("원본 범위와 크기 불일치")
    roi=mask("roi",np.ones_like(g,bool))
    if not roi.any():raise ValueError("Cu ROI가 비어 있습니다.")
    rec=dict(raw=g,roi=roi,ignore=mask("uncertain",np.zeros_like(roi)),id=row["id"],die=row["die"],condition=row.get("condition") or row["group"],source=meta["source"])
    if not include:return rec
    if row["raw_only"]:
        if any((path/name).exists() for name in ("labels.u32","boundary.pgm","weak.pgm","valid.pgm")):
            raise ValueError("자동 초안은 무라벨 원본과 별도 폴더에 두세요.")
        return dict(**rec,valid=np.zeros_like(roi),wanted=roi.copy(),reviewed=False)
    present=path/"labels.u32"
    has_ids=present.is_file()
    if not has_ids and not (path/"boundary.pgm").is_file():raise ValueError("검수 경계나 번호 지도가 필요합니다.")
    if meta.get("partial") and not (path/"valid.pgm").is_file():
        raise ValueError("일부 검수한 샘플은 valid.pgm으로 검수 범위를 지정하세요.")
    reviewed=mask("valid",roi)
    unknown=rec["ignore"]
    valid=reviewed&ndi.binary_erosion(roi,iterations=2)&~unknown
    if not valid.any():raise ValueError("유효 검수 화소가 없습니다.")
    ids=None
    if has_ids:
        ids=np.fromfile(present,dtype="<u4").reshape(g.shape)
        if (ids[valid]==0).any() or (ids[~roi]>0).any():
            raise ValueError("번호 지도의 Cu 범위를 확인하세요.")
    target=mask("boundary",edges(ids) if has_ids else np.zeros_like(roi))&valid
    weak=mask("weak",np.zeros_like(roi))&target
    sx,sy=meta.get("px_w_nm"),meta.get("px_h_nm")
    if (sx is None)!=(sy is None) or (sx is not None and not all(np.isfinite(q) and q>0 for q in (sx,sy))):
        raise ValueError("물리 크기는 두 축 모두 양수여야 합니다.")
    return dict(**rec,truth=target,valid=valid,weak=weak,reviewed=True,instance=ids,
                wanted=roi&(~reviewed|unknown),
                sx=sx,sy=sy,core=np.ones_like(roi))


def inspect(path,roles=ROLES,content=None):
    manifest=local(path)
    root=manifest.parent
    d=get(manifest)
    if d["source"] not in ("real","synthetic"):raise ValueError("출처 미지정")
    roles=set(roles)
    rows=[]
    groups={}
    registry=SampleRegistry()
    identities=[]
    files={"manifest.json":sha(manifest)}
    occupied=set()
    for r in d["samples"]:
        folder=within(root,r["dir"])
        k=normalize(r["id"])
        if not k or k in occupied:raise ValueError("샘플 이름 중복")
        occupied.add(k)
        for item in FILES:within(root,str(Path(r["dir"])/item))
        meta=get(folder/"sample.json")
        if meta.get("source")!=d["source"]:raise ValueError("샘플 출처 불일치")
        raw=triple(meta,r)
        if not raw:registry.add(r,meta)
        item=dict(**r,meta=meta,path=folder,raw_only=raw)
        ident={**meta,**r}
        # Keep source groups sealed even if an evaluation role is not loaded.
        for key in ("specimen","wafer","lot"):
            value=normalize(ident.get(key))
            if value:
                code=digest((key+"|"+value).encode("utf8"))
                if groups.setdefault(code,r["split"])!=r["split"]:
                    raise ValueError("같은 시료·웨이퍼·Lot이 분할을 넘습니다.")
        if r["split"] in roles:
            a=sample(item,include=content is None or r["split"] in content)
            pixel=identity(a["raw"])
            identities.append(dict(pixel_sha256=pixel,split=r["split"]))
            item["canonical"]=pixel
            for f in FILES:
                q=folder/f
                if q.exists():files[q.relative_to(root).as_posix()]=sha(q)
            rows.append(item)
        identities.append(ident)
    if not rows:raise ValueError("지정한 용도의 자료가 없습니다.")
    links=lineage(identities)
    return rows,dict(version=1,source=d["source"],lineage=links,groups=groups,
                     identity=digest(json.dumps(files,sort_keys=True).encode("utf8")))


def combine(meta,prior):
    if not prior:return meta
    if meta["source"]!=prior["source"]:raise ValueError("합성 실습용 기록과 실측 기록을 혼용하지 마세요.")
    joint=merge(meta["lineage"],prior["lineage"])
    groups=dict(prior["groups"])
    for k,v in meta["groups"].items():
        if groups.setdefault(k,v)!=v:raise ValueError("이전 모델에서 쓰인 시료가 다른 용도로 옮겨졌습니다.")
    return dict(meta,lineage=joint,groups=groups)


def windows(a):
    h,w=a["raw"].shape
    def starts(n):
        return np.linspace(0,max(n-192,0),max(1,(n+191)//192),dtype=int)
    for y in starts(h):
        for x in starts(w):
            sl=np.s_[y:y+192,x:x+192]
            m=a["roi"][sl]
            if not m.any():continue
            mh,mw=m.shape
            pad=((0,192-mh),(0,192-mw))
            g=np.pad(a["raw"][sl],pad,mode="reflect")
            output=dict(image=g,rect=[int(x),int(y),mw,mh],select=np.pad(m&~a["ignore"][sl],pad))
            if a["reviewed"] and a["valid"][sl].any():
                v=[np.pad(a[k][sl],pad) for k in ["truth","valid","weak"]]
                output["supervised"]=np.stack([g,*v]).astype("u1")
            yield output


def batches(rows,include_labels=True,masks=False):
    supervised,raw,names,support=[],[],[],[]
    for row in rows:
        if row["split"]!="train":continue
        a=sample(row)
        for item in windows(a):
            if "supervised" in item and include_labels:supervised.append(item["supervised"])
            elif item["select"].any():
                support.append(item["select"])
                raw.append(item["image"])
                names.append(dict(id=row["id"],xywh=item["rect"]))
    result=(np.stack(supervised) if supervised else None,np.stack(raw) if raw else None,names)
    return result+(np.stack(support) if support else None,) if masks else result


def local_audit(manifest):
    rows,index=inspect(manifest)
    report=[]
    for r in rows:
        a=sample(r)
        report.append(dict(id=r["id"],role=r["split"],supervised=a["reviewed"],condition=a["condition"],
                           valid=int(a["valid"].sum()),scaled=a.get("sx") is not None,ids=a.get("instance") is not None))
    return dict(samples=report,fingerprint=index["identity"],source=index["source"])

def geometry_flags(manifest):
    """Suggest panel matches for review without using labels, images stay in process."""
    from itertools import combinations
    rows,_=inspect(manifest,content=set())
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    cv2.setRNGSeed(370310)
    sift=cv2.SIFT_create(nfeatures=480,contrastThreshold=.024)
    matcher=cv2.BFMatcher(cv2.NORM_L2)
    def describe(img):
        a,b=np.percentile(img,[1,99])
        g=np.clip((img.astype(float)-a)*(230/max(1.,float(b-a)))+12,0,255).astype("u1")
        points,features=sift.detectAndCompute(g,None)
        return np.asarray([p.pt for p in points],dtype="f"),features
    cache={}
    for r in rows:
        x=gray(r["path"]/"image.pgm")
        cache[r["id"]]=[describe(x),describe(np.fliplr(x))]
    result=[]
    compared=0
    for l,r in combinations(rows,2):
        if l["split"]==r["split"]:continue
        compared+=1
        point,features=cache[l["id"]][0]
        if len(point)<6:continue
        records=[]
        for mir,(other,desc) in enumerate(cache[r["id"]]):
            if len(other)<6:continue
            hits=[a for a,b in matcher.knnMatch(features,desc,k=2) if a.distance<.78*b.distance]
            x,y=[],[]
            for h in sorted(hits,key=lambda a:a.distance):
                p0=tuple(np.rint(point[h.queryIdx]).tolist())
                p1=tuple(np.rint(other[h.trainIdx]).tolist())
                if p0 not in x and p1 not in y:x.append(p0);y.append(p1)
            if len(x)<6:continue
            mat,ok=cv2.estimateAffinePartial2D(np.asarray(x,dtype="f"),np.asarray(y,dtype="f"),method=cv2.RANSAC,ransacReprojThreshold=3)
            if mat is None or int(ok.sum())<6:continue
            valid=ok.ravel().astype(bool)
            area=min(cv2.contourArea(cv2.convexHull(np.asarray(p,dtype="f")[valid])) for p in (x,y))
            if area<128:continue
            records.append(dict(left=l["id"],right=r["id"],points=int(ok.sum()),mirror=bool(mir),
                                scale=float(np.linalg.norm(mat[:,0])),status="manual_review"))
        if records:result.append(max(records,key=lambda r:r["points"]))
    return dict(compared=compared,review=result)
