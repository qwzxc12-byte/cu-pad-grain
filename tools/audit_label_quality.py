"""Compare the existing label192 draft and reviewer masks without opening any test tile.

Both are model-assisted annotations. Agreement measures consistency, not ground-truth accuracy.
"""
import argparse
from collections import Counter, defaultdict
import hashlib
from io import BytesIO
import json
from pathlib import Path
import sys
import zipfile

import numpy as np
from PIL import Image
from scipy import ndimage

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_nn import strict_boundary_f1
from grain_splits import lineage, merge, INDEX

RELEASE = "c979e290f85a61e706e8b50236fc1933784bda0759281ffb439de1dcecccd0b6"
KINDS = ("cu","valid","uncertain","boundary","weak")


def f1(precision, recall):
    return 2*precision*recall/(precision+recall) if precision+recall else 0.


def compare_masks(first, second, radius):
    """Count on both sides using the same intersection of the valid masks."""
    kernel = ndimage.generate_binary_structure(2,1)
    one = ndimage.binary_dilation(first,structure=kernel,iterations=radius)
    two = ndimage.binary_dilation(second,structure=kernel,iterations=radius)
    if radius > 2:
        raise ValueError("The cross dilation matches a Euclidean disk only at radius 1 or 2.")
    return [int((first & two).sum()),int(first.sum()),int((second & one).sum()),int(second.sum())]


def score(c):
    ph, npred, rh, nref = map(int,c)
    p, r = ph / npred if npred else float(not nref), rh / nref if nref else float(not npred)
    return dict(f1=f1(p,r),draft_hit_rate=p,review_hit_rate=r,
                draft_pixels=npred,review_pixels=nref,draft_unmatched=npred-ph,review_unmatched=nref-rh)


def inspect(archive):
    with archive.open("rb") as fp:
        if hashlib.file_digest(fp,"sha256").hexdigest()!=RELEASE:
            raise ValueError("Expected the published label192 ZIP.")
    with zipfile.ZipFile(archive) as z:
        splits = json.loads(z.read("label192/splits.json"))
        available = set(z.namelist())
        identity, rows, reasons = [],[],defaultdict(Counter)
        seen = set()
        for split in ("train","train_add","tune"):
            role = "tune" if split=="tune" else "train"
            for key in splits[split]:
                if key in seen:
                    raise ValueError("Repeated training tile")
                seen.add(key)
                root = f"label192/tiles/{key}/"
                if root+"review/review.json" not in available:
                    reasons[role]["unreviewed"] += 1
                    continue
                review = json.loads(z.read(root+"review/review.json"))
                verdict = review["verdict"]
                reasons[role][verdict] += 1
                if verdict=="reject":
                    continue
                if verdict not in ("accept","corrected"):
                    raise ValueError("Invalid review status")
                meta = json.loads(z.read(root+"meta.json"))
                identity.append(dict(meta, split=role))
                def read(k):
                    with Image.open(BytesIO(z.read(root+k+".png"))) as image:
                        mask = np.asarray(image)
                    if mask.ndim!=2 or not set(np.unique(mask)) <= {0,1,255}:
                        raise ValueError("Expected a binary mask")
                    return mask>0
                a, b = ({k:read(folder+"/"+k) for k in KINDS} for folder in ("astra","review"))
                if len({arr.shape for arr in (*a.values(),*b.values())})!=1:
                    raise ValueError("Mask shapes differ")
                valid = a["valid"] & b["valid"]
                bad = (b["valid"] & ~b["cu"]) | (b["weak"] & ~b["boundary"]) | (b["uncertain"] & b["valid"])
                if bad.any():
                    raise ValueError("Inconsistent reviewed annotation")
                x,y = a["boundary"] & valid, b["boundary"] & valid
                weak1,weak2 = a["weak"] & valid,b["weak"] & valid
                record = dict(id=key,role=role,doi=meta["doi"],field=meta["field"],review=verdict,
                              common_valid=int(valid.sum()),all_pixels=valid.size,
                              reviewed_valid=int(b["valid"].sum()),
                              valid_status_changed=int((a["valid"] ^ b["valid"]).sum()),
                              excluded_boundary=int((b["boundary"] & ~b["valid"]).sum()),
                              supervised_boundary=int((b["boundary"] & b["valid"]).sum()),
                              supervised_weak=int((b["weak"] & b["valid"]).sum()),
                              boundary_pixels_changed=int((x ^ y).sum()),
                              one_to_one_f1=strict_boundary_f1(x,y),
                              counts_2px=compare_masks(x,y,2),counts_1px=compare_masks(x,y,1),
                              weak_counts_2px=compare_masks(weak1,weak2,2))
                rows.append(record)
    assignments = lineage(identity)
    index=json.loads(INDEX.read_text("utf8"))
    merge(index["label192"],assignments)
    summary = {}
    for role in ("train","tune"):
        selected = [r for r in rows if r["role"]==role]
        counts = {k:sum(r[k] for r in selected) for k in ("common_valid","all_pixels","reviewed_valid",
                  "valid_status_changed","excluded_boundary","supervised_boundary","supervised_weak","boundary_pixels_changed")}
        summary[role]=dict(review=dict(reasons[role]),selected=len(selected),papers=len({r["doi"] for r in selected}),
                           fields=len({r["field"] for r in selected}),**counts,
                           mean_tile_one_to_one_f1=float(np.mean([r["one_to_one_f1"] for r in selected])),
                           **{k:score(np.sum([r[k] for r in selected],axis=0)) for k in
                              ("counts_2px","counts_1px","weak_counts_2px")})
    return dict(archive_sha256=RELEASE,summary=summary,tiles=rows,
                historical_overlap={name:{role:{k:len(set(roles[role])&set(other[k])) for k in other}
                    for role in roles} for name,other in index.items() for roles in [index["label192"]]})


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--archive",type=Path,default=Path("dist/Cu-grain-label192-dataset.zip"))
    p.add_argument("--output",type=Path,required=True)
    args=p.parse_args()
    audit=inspect(args.archive)
    with args.output.open("x",encoding="utf8") as stream:
        json.dump(audit,stream,ensure_ascii=False,allow_nan=False,indent=2)
    print(json.dumps(audit["summary"],ensure_ascii=False))
