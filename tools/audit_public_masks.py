"""Offline annotation sensitivity for the published Cu supplement. No trained network is loaded.

A one-pixel shift or a second plausible extraction criterion can change the supervision.
Quantify the change without using any predictions to change the training archive.
"""
import argparse
import hashlib
from io import BytesIO
import json
from pathlib import Path
import sys
import zipfile

import numpy as np
from PIL import Image
from scipy import ndimage
from skimage.morphology import skeletonize

sys.path.insert(0, str(Path(__file__).resolve().parent))
from cu_register import load, register, ebsd_labels
from grain_nn import strict_boundary_f1
from prepare_public_cu import SOURCE, BSE, EBSD, gradient, digest

SUPPLEMENT = "180417fcd72ee30a063ac697a3cc26adea8fa34bc7975f04b39dd7aa6bea564c"


def difference(a, b):
    """Two thinned masks on the same support. Each hit counts at most once per direction."""
    n, m = int(a.sum()), int(b.sum())
    output = dict(base=n, alternate=m, removed=int((a & ~b).sum()), added=int((b & ~a).sum()))
    for r in (0, 1, 2):
        def near(edge):
            return ndimage.binary_dilation(edge, iterations=r) if r else edge
        x, y = int((a & near(b)).sum()), int((b & near(a)).sum())
        p, q = x/n if n else float(not m), y/m if m else float(not n)
        output[f"f1_{r}px"] = 2*p*q/(p+q) if p+q else 0.
    output["unique_f1_2px"] = strict_boundary_f1(a, b)
    return output


def inspect(source, archive):
    if digest(archive) != SUPPLEMENT:
        raise ValueError("The published 0.4.32 supplement is required.")
    for file,expected in SOURCE.values():
        if digest(source/file)!=expected:
            raise ValueError(f"Unexpected source bytes in {file}")
    with zipfile.ZipFile(archive) as z:
        manifest = json.loads(z.read("dataset/manifest.json"))
        with np.load(BytesIO(z.read("dataset/public.npz")), allow_pickle=False) as arrays:
            maps = {a:arrays[a].astype(bool) for a in ("boundary","weak","valid")}
    page = np.asarray(Image.open(source/SOURCE[BSE][0]).convert("L"))
    results = {}
    for field in manifest["parents"]:
        key = field["id"]
        if field["doi"] == BSE:
            def crop(kind):
                x,y,w,h = field[kind+"_xywh"]
                return page[y:y+h, x:x+w]
            raw = crop("source")
            alt = {f"mask_level_{cut}":skeletonize(crop("mask") > cut) for cut in (96,127,160)}
            base_name = "mask_level_127"
        elif field["doi"] == EBSD:
            data = load(source/SOURCE[EBSD][0])
            raw,registered,stats,_ = register(data)
            alt = {}
            for threshold in (5,10,15):
                labels,valid,_ = ebsd_labels(data,angle=threshold)
                valid &= registered
                v = np.zeros_like(valid)
                for i,j in ((np.s_[:-1,:],np.s_[1:,:]),(np.s_[:,:-1],np.s_[:,1:])):
                    v[i] |= valid[i] & valid[j] & (labels[i]!=labels[j])
                alt[f"angle_{threshold}"] = v
            base_name = "angle_10"
        else:
            raise ValueError("Unknown source")
        if hashlib.sha256(raw.tobytes()).hexdigest() != field["original_hash"]:
            raise ValueError(f"The source image changed for {key}")
        full = {k:np.zeros(raw.shape,bool) for k in maps}
        included = np.zeros(raw.shape,bool)
        patches = [r for r in manifest["samples"] if r["parent"]==key]
        for r in patches:
            x,y,w,h = r["xywh"]
            box = np.s_[y:y+h,x:x+w]
            if r["split"]!="train" or included[box].any() or (w,h)!=(32,32):
                raise ValueError("Overlapping or reassigned supervised patch")
            if hashlib.sha256(raw[box].tobytes()).hexdigest()!=r["pixel_sha256"]:
                raise ValueError("Incorrect patch coordinates")
            included[box] = True
            for k in maps:
                full[k][box] = maps[k][r["offset"]]
        edge,mask,weak = (full[k] for k in ("boundary","valid","weak"))
        if not np.array_equal(edge, alt[base_name] & mask) or (weak & ~edge).any():
            raise ValueError("Published supervision does not reproduce at the declared coordinates")
        # Avoid artificially protecting the base label using the intentionally unsupervised
        # 1-pixel margin around positive lines. For sensitivity, count on included crops and
        # report invalidated sites separately. Only count baseline positives for retention.
        measures = {}
        for name,alternate in alt.items():
            if name==base_name:
                continue
            measures[name] = dict(
                same_patches_unmasked=difference(alt[base_name] & included, alternate & included),
                retained_train_edge=int((edge & alternate).sum()),
                retained_train_weak=int((weak & alternate).sum()),
                retained_train_edge_2px=int((edge & ndimage.binary_dilation(alternate,iterations=2)).sum()),
                retained_train_weak_2px=int((weak & ndimage.binary_dilation(alternate,iterations=2)).sum()))
        strength=gradient(raw)
        shifts=[(x,y) for x in (-1,0,1) for y in (-1,0,1) if x or y]
        scores=[difference(edge,np.roll(edge,(y,x),(0,1))) for x,y in shifts]
        results[key]=dict(patches=len(patches),edge=int(edge.sum()),weak=int(weak.sum()),valid=int(mask.sum()),
                          median_gradient_weak=float(np.median(strength[weak])),
                          median_gradient_other=float(np.median(strength[edge & ~weak])),
                          median_gradient_interior=float(np.median(strength[mask & ~edge])),
                          shifts_1px_min={k:min(s[k] for s in scores) for k in
                                 ("f1_0px","f1_1px","f1_2px","unique_f1_2px")},
                          base=base_name,variants=measures)
    totals={k:sum(r[k] for r in results.values()) for k in ("edge","weak","valid","patches")}
    if totals!=dict(edge=23597,weak=6875,valid=509934,patches=681):
        raise ValueError("Incorrect totals")
    return dict(sha256=SUPPLEMENT, totals=totals, fields=results)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source",type=Path)
    parser.add_argument("archive",type=Path)
    parser.add_argument("output",type=Path)
    args=parser.parse_args()
    result=inspect(args.source,args.archive)
    with args.output.open("x",encoding="utf8") as stream:
        json.dump(result,stream,indent=2,allow_nan=False)
    for name,r in result["fields"].items():
        print(name,r["edge"],r["weak"], {k: (round(v["same_patches_unmasked"]["f1_2px"],4),
             v["retained_train_edge"],v["retained_train_weak"]) for k,v in r['variants'].items()})
