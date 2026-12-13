"""Create a train-only, Cu centreline supplement from local, checksum-verified CC BY sources.

This offline research helper does not download files. h5py is needed only to read the original
diffraction map, never for training with the generated ZIP. See the accompanying data card.
"""
from pathlib import Path
import argparse
import hashlib
import io
import json
import sys
import tempfile
import zipfile

import numpy as np
from PIL import Image
from scipy import ndimage
from skimage.morphology import skeletonize

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_nn import EXISTING_FORMAT, read_existing_patches, read_gray, run_rust
from grain_splits import add900_rows, lineage, merge

BSE = "10.3390/coatings15080969"
EBSD = "10.5281/zenodo.16902083"
SOURCE = {
    BSE: ("coatings-15-00969-g007.png","21f64349bf9af3ecc5d62292365178e46809271151506f234756ccc54d39c9d1"),
    EBSD: ("copper29.h5oina","92f49ee909261e7cc040a0568987666b5a308c2547c6dd3d4840f57f83c77538"),
}
CREDITS = """# 공개 구리 보조 학습자료 0.4.32

경계선 학습용 자료입니다. 검증·최종 평가와 ECD 계산에는 쓰지 마세요. 일부분에 자동 생성한 마스크가 포함됩니다.

1. Shiqi Yang, Jianpeng Zhu, Zhenfeng Cao, Minglai Yang, Ying Wang (2025).
   SEM Image Segmentation Method for Copper Microstructures Based on Enhanced U-Net Modeling.
   Coatings 15(8), 969, Figure 7. https://doi.org/10.3390/coatings15080969
   위쪽 원본 4개와 가운데 수동 마스크만 잘라 흑백 변환 및 중심선 추출을 했습니다. 예측 행은 제외했습니다.
   논문 그림의 화소 크기를 원시 SEM 화소 크기로 간주하지 않았습니다.
2. Vivian Tong, Matthias Grabner, Manuel Petersmann. Data for MTEX TrueEBSD example --
   grain boundary voids in a copper polycrystal. https://doi.org/10.5281/zenodo.16902083
   copper29.h5oina의 구리 EBSD와 ABSinner_0deg 영상을 등록했습니다. 구리 입방정 24회전 대칭을 반영한
   인접 화소의 최소 결정방위 차이 10°를 경계 기준으로 삼았습니다. 저신뢰 표식·미측정·정렬 불량은 제외했습니다.

두 출처 모두 CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/)입니다.
원 저자의 보증이나 승인과 무관한 가공 자료입니다. 재사용 시 저자, 원문 링크, 라이선스와 변경 내용을 유지하세요.

모든 영상에 기존 전처리기를 적용해 96×96 화소 문맥과 중앙 32×32 화소 라벨을 만들었습니다.
약한 경계는 정답 중심선 중 완만한 밝기 변화에 준 보조 가중치입니다. 전문가의 약경계 판정이나 독립 평가값이 아닙니다.
마스크의 불확실한 곳에는 오답 학습을 막는 제외 영역을 설정했습니다. 한 논문과 한 EBSD 시야 안의 패치들은 서로 독립적이지 않습니다.
"""


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def gradient(gray):
    a = ndimage.gaussian_filter(gray.astype(np.float32), 1.4)
    return np.hypot(ndimage.sobel(a,0),ndimage.sobel(a,1))


def sources(root, audit):
    from cu_register import ebsd_labels, load, register
    for name, expected in SOURCE.values():
        if digest(root/name) != expected:
            raise ValueError(f"Unexpected public file {name}")
    page = np.asarray(Image.open(root/SOURCE[BSE][0]).convert("L"))
    if page.shape != (1793, 2820):
        raise ValueError("The published figure layout has changed")
    for i,x in enumerate((374,1007,1639,2272)):
        # Identical 7 pixel inset on the source and reference panel. The bottom (prediction) row is never sampled.
        gray = page[57:553,x+7:x+503].copy()
        thick = page[653:1149,x+7:x+503] > 127
        edge = skeletonize(thick)
        margin = ndimage.binary_erosion(np.ones_like(edge),iterations=4)
        end = edge & (ndimage.convolve(edge.astype(np.uint8),np.ones((3,3)))<=2)
        # No supervision at ambiguous tips, unusually wide junction blobs, or raster borders.
        mask = margin & ~ndimage.binary_dilation(end,iterations=3)
        mask &= ndimage.distance_transform_edt(thick) < 8
        strength = gradient(gray)
        score = np.minimum(strength,25)
        best = max((float(np.roll(score,[dy,dx],(0,1))[edge].mean()),dx,dy)
                   for dx in range(-6,7) for dy in range(-6,7))
        if max(abs(best[1]),abs(best[2]))>1:
            raise ValueError("Image/label alignment is unreliable")
        audit[f"bse-{i+1}"] = dict(best_shift=list(best[1:]),thick_pixels=int(thick.sum()),centreline=int(edge.sum()))
        yield f"bse-{i+1}",BSE,gray,edge,mask,dict(source_xywh=[x+7,57,496,496],
              mask_xywh=[x+7,653,496,496],label_origin="published_manual_mask_skeleton")
    data=load(root/SOURCE[EBSD][0])
    labels, valid, _=ebsd_labels(data)
    gray, registered, stats, _=register(data)
    check=stats[-1]
    if check["check_confident"]<16 or check["median_px"]>1 or check["p90_px"]>2:
        raise ValueError("Inadequate EBSD to SEM registration")
    valid &= registered
    edge=np.zeros_like(valid)
    for a,b in ((np.s_[:,:-1],np.s_[:,1:]),(np.s_[:-1,:],np.s_[1:,:])):
        edge[a]|=valid[a]&valid[b]&(labels[a]!=labels[b])
    # Invalid neighbours cannot be treated as evidence for a boundary or as reviewed interiors.
    valid = edge | ndimage.binary_erosion(valid,iterations=2)
    audit["ebsd"] = dict(registration=stats, initial_pixels=int(labels.size),successfully_indexed=int((data["Error"]==1).sum()),
                         centreline=int(edge.sum()))
    yield "copper29",EBSD,gray,edge,valid,dict(label_origin="auto_ebsd_10deg_registered", indexed_threshold_deg=10)


def preprocess(runner, gray, directory):
    source=directory/"source"
    source.mkdir()
    Image.fromarray(gray).save(source/"image.pgm")
    Image.fromarray(np.full_like(gray,255)).save(source/"roi.pgm")
    # Only the contrast image is used. The runner requires a positive scale even without measurements.
    (source/"sample.json").write_text(json.dumps(dict(px_w_nm=1,px_h_nm=1)),encoding="utf8")
    run_rust(runner,"prepare",source,directory/"ready")
    return read_gray(directory/"ready/contrast.pgm")


def fingerprint(gray):
    thumb=np.asarray(Image.fromarray(gray).resize((28,28),Image.Resampling.BOX),np.float64).ravel()
    thumb-=thumb.mean()
    return thumb/max(float(np.linalg.norm(thumb)),1.e-10)


def check_prior(dist, known, signatures):
    stats = {}
    for filename in ("Cu-grain-training-dataset-add900.zip","Cu-grain-label192-dataset.zip"):
        vectors=[]
        tokens=[]
        with zipfile.ZipFile(dist/filename) as z:
            if "dataset/manifest.json" in z.namelist():
                data=json.loads(z.read("dataset/manifest.json"))
                tokens=list(add900_rows(data))
                for p in data["parents"]:
                    im=Image.open(io.BytesIO(z.read(p["source_path"]))).convert("L")
                    x,y,w,h=p["xywh"]
                    vectors.append(fingerprint(np.asarray(im)[y:y+h,x:x+w]))
            else:
                for n in z.namelist():
                    if not n.endswith("/meta.json"):
                        continue
                    m=json.loads(z.read(n))
                    if (m["doi"] in SOURCE or m["source_sha256"] in {s[1] for s in SOURCE.values()}):
                        raise ValueError("Reused publication or source file")
                    vectors.append(fingerprint(np.asarray(Image.open(io.BytesIO(z.read(n[:-9]+"raw.png"))).convert("L"))))
        if tokens:
            # The original patch set has different historical split roles from label192.
            merge(lineage(tokens),known)
        # Use source & DOI identity plus a coarse similarity flag, not a claim of exhaustive duplicate detection.
        best=float((np.stack(vectors)@np.stack(signatures).T).max())
        if best>.96:
            raise ValueError("Potential repeated field")
        stats[filename]=dict(fields_or_tiles=len(vectors),peak_thumbnail_correlation=best)
    return stats


def build(root,runner,destination,review):
    parents,rows,signatures,blocks=[],[],[],[]
    audit={}
    review.mkdir(exist_ok=True,parents=True)
    used=set()
    for key,doi,gray,edge,mask,details in sources(root,audit):
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            contrast=preprocess(runner,gray,Path(tmp))
        edge &= mask
        strength=gradient(gray)
        weak=edge & (strength<=np.percentile(strength[edge],30))
        # A one-pixel displacement should not be strongly penalized at a thick annotated line.
        valid=mask & (edge|~ndimage.binary_dilation(edge))
        valid &= edge | (strength<np.percentile(strength[mask],95))
        valid=valid.astype(bool)
        signatures.append(fingerprint(gray))
        parent=dict(id=key,folder="fields/"+key,split="train",doi=doi,license="CC BY 4.0",
                    source_sha256=SOURCE[doi][1],original_hash=sha(gray.tobytes()),**details)
        parents.append(parent)
        positive=negative=0
        overlay=np.stack([gray]*3,-1)
        overlay[~mask]//=3
        overlay[edge]=[246,65,39]
        overlay[weak]=[11,192,255]
        Image.fromarray(overlay).save(review/(key+".png"))
        for y in range(32,len(gray)-63,32):
            for x in range(32,gray.shape[1]-63,32):
                center=np.s_[y:y+32,x:x+32]
                context=np.s_[y-32:y+64,x-32:x+64]
                b,v,w=edge[center],valid[center],weak[center]
                if v.sum()<384 or (0<b.sum()<4):
                    continue
                if not b.any() and ((x//32+3*(y//32))%8!=0 or not mask[center].all()):
                    continue
                raw=gray[center]
                hit=sha(raw.tobytes())
                if hit in used:
                    raise ValueError("Repeated centre pixels")
                used.add(hit)
                idx=len(rows)
                rows.append(dict(id=f"{key}-{y}-{x}",parent=key,field=key,split="train",doi=doi,
                                 group="published",xywh=[x,y,32,32],offset=idx,shard="public.npz",
                                 pixel_sha256=hit,original_hash=parent["original_hash"],
                                 image_pixels_sha256=parent["original_hash"],
                                 boundary_px=int(b.sum()),weak_px=int(w.sum()),valid_px=int(v.sum())))
                blocks.append((contrast[context],b,v,w))
                if b.any():positive+=1
                else:negative+=1
        audit[key]={**audit.get(key,{}),**details,"contributing":positive+negative,"with_edges":positive,
                    "interiors":negative,"pixels":int(valid.sum()),"edge":int(edge.sum()),"weak":int(weak.sum())}
    manifest=dict(format=EXISTING_FORMAT,version="public-cu-0.4.32",patch_size=32,context_size=96,parents=parents,
                  samples=rows,weak_rule="lower 30% of annotated gradient per field, training weight only")
    known=lineage(list(add900_rows(manifest)))
    audit["overlap_checks"]=check_prior(runner.parent,known,signatures)
    audit["totals"]=dict(fields=len(parents),patches=len(rows),unique_centres=len(used),
                         **{k:sum(row[k] for row in rows) for k in ("boundary_px","weak_px","valid_px")})
    out=io.BytesIO()
    arrays={k:np.stack(g).astype(np.uint8) for k,g in zip(("contrast","boundary","valid","weak"),zip(*blocks),strict=True)}
    np.savez(out,**arrays)
    with zipfile.ZipFile(destination,"x") as z:
        for name,content in (("dataset/manifest.json",json.dumps(manifest,indent=1)),("dataset/public.npz",out.getvalue()),
                             ("CREDITS.md",CREDITS),("quality.json",json.dumps(audit,indent=2))):
            z.writestr(zipfile.ZipInfo(name),content,compress_type=zipfile.ZIP_DEFLATED)
    (review/"quality.json").write_text(json.dumps(audit,indent=2),encoding="utf8")
    (review/"CREDITS.md").write_text(CREDITS,encoding="utf8")
    (images,labels),summary=read_existing_patches(destination)
    assert len(images)==len(rows) and not np.any(labels[:,2]>labels[:,0]) and not np.any(labels[:,0]>labels[:,1])
    print(destination,summary["sha256"],audit["totals"],audit["overlap_checks"])


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("root",type=Path)
    p.add_argument("destination",type=Path)
    p.add_argument("review",type=Path)
    p.add_argument("--runner",type=Path,default=Path("dist/cu-grain-preprocess-0.4.32.exe"))
    args=p.parse_args()
    build(args.root,args.runner.resolve(),args.destination,args.review)
