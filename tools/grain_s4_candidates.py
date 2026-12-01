"""Compare boundary detectors at S4 on the existing native-resolution contrast images."""

from pathlib import Path
from types import SimpleNamespace
import argparse
import shutil

import numpy as np
from PIL import Image, ImageDraw, ImageFont
import torch
from torch import nn
from torch.nn import functional as F
from skimage.morphology import skeletonize

from grain_nn import (boundary_metrics, distances, json_read, json_write, label_boundaries,
                      labeled_region, manifest, optional_mask, probability, read_gray, summarize, train_unet)


class SpatialAttention(nn.Module):
    def __init__(self, channels):
        super().__init__()
        self.query = nn.Conv2d(channels, channels // 8, 1)
        self.key = nn.Conv2d(channels, channels // 8, 1)
        self.value = nn.Conv2d(channels, channels, 1)
        self.gamma = nn.Parameter(torch.zeros(()))

    def forward(self, x):
        q, k, v = (layer(x).flatten(2).transpose(1, 2) for layer in (self.query, self.key, self.value))
        attended = F.scaled_dot_product_attention(q.unsqueeze(1), k.unsqueeze(1), v.unsqueeze(1))
        return x + self.gamma * attended.squeeze(1).transpose(1, 2).reshape_as(x)


def convolutions(inputs, outputs):
    return nn.Sequential(
        nn.Conv2d(inputs, outputs, 3, padding=1), nn.GroupNorm(4, outputs), nn.SiLU(),
        nn.Conv2d(outputs, outputs, 3, padding=1), nn.GroupNorm(4, outputs), nn.SiLU(),
    )


class CopperUNet(nn.Module):
    """Local fourth-encoder attention variant for an S4 comparison. Train from scratch."""

    def __init__(self):
        super().__init__()
        widths = (16, 32, 64, 128, 256)
        self.encoder = nn.ModuleList(convolutions(a, b) for a, b in zip((1, *widths[:-1]), widths))
        self.attention = SpatialAttention(widths[3])
        self.decoder = nn.ModuleList(convolutions(widths[i]+widths[i-1], widths[i-1]) for i in range(4, 0, -1))
        self.out = nn.Conv2d(16, 1, 1)

    def forward(self, x):
        skips = []
        for i, block in enumerate(self.encoder):
            x = block(x)
            if i == 3:
                x = self.attention(x)
            if i < 4:
                skips.append(x)
                x = F.max_pool2d(x, 2)
        for block, skip in zip(self.decoder, reversed(skips)):
            x = block(torch.cat((F.interpolate(x, size=skip.shape[-2:]), skip), dim=1))
        return self.out(x)


def truth(row):
    roi, valid, labels = labeled_region(row)
    target = label_boundaries(labels) & valid
    weak = optional_mask(row["path"]/"weak.pgm", roi.shape) & target
    areas = np.bincount(labels[roi])
    large = areas[labels] >= np.quantile(areas[areas > 0], .75)
    return roi, (target,valid,weak,large,distances(target))


def record(row, mask, reference):
    return {"id":row["id"],"die":row["die"],"group":row["group"],
            "metrics":boundary_metrics(mask.copy(), *reference)}


def save_mask(path, mask):
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(mask.astype(np.uint8)*255).save(path)


def run_copper(args, samples):
    run = args.run/"cunet"
    run.mkdir(parents=True, exist_ok=False)
    training = [r for r in samples if r["split"] == "train"]
    for row in training:
        directory = run / row["id"]
        directory.mkdir()
        # Use the existing immutable contrast pixels in this run's data loader.
        shutil.copyfile(args.pilot/row["id"]/"contrast.pgm", directory/"contrast.pgm")
    cfg = SimpleNamespace(run=run, epochs=12, batch=8, seed=20261201)
    model, history = train_unet(cfg, training, torch, model_factory=lambda framework: CopperUNet())
    thresholds = [0.005,0.01,0.025] + [i / 20 for i in range(1,20)] + [.98,.99]
    tuning = {t:[] for t in thresholds}
    for row in (r for r in samples if r["split"]=="tune"):
        gray = read_gray(args.pilot/row["id"]/"contrast.pgm")
        roi, reference = truth(row)
        scores = probability(model, gray, torch)
        for t in thresholds:
            tuning[t].append(record(row, skeletonize((scores >= t) & roi), reference))
    summaries = {t:summarize(v) for t,v in tuning.items()}
    selected = max(thresholds, key=lambda t:summaries[t]["f1"])
    json_write(run/"frozen.json", {"threshold":selected,"calibration":{str(k):v for k,v in summaries.items()},
                                   "loss":history, "input":"contrast.pgm", "seed":cfg.seed, "epochs":cfg.epochs,
                                   "architecture":"fourth-encoder residual spatial attention, C/8 Q,K; 128px training patches",
                                   "checkpoint_source":"trained locally on synthetic train split"})
    print("Frozen CUNet-style cutoff", selected, flush=True)
    def detect(gray, roi):
        return skeletonize((probability(model, gray, torch) >= selected) & roi)
    evaluate(args, samples, run, detect)


def evaluate(args, samples, run, detect):
    real = json_read(args.public_root/"public-crops"/"manifest.json")["samples"]
    for row in real:
        sample = args.public_root/"public-crops"/row["dir"]
        gray = read_gray(args.public_root/"comparison"/row["id"]/"contrast.pgm")
        roi = read_gray(sample/"roi.pgm") != 0
        mask = detect(gray, roi)
        assert mask.shape == gray.shape and not np.any(mask & ~roi)
        save_mask(run/row["id"]/"s4.png", mask)
        print("Public",row["id"],int(mask.sum()),flush=True)
    results = []
    for row in (r for r in samples if r["split"]=="test"):
        gray = read_gray(args.pilot/row["id"]/"contrast.pgm")
        roi, reference = truth(row)
        mask = detect(gray,roi)
        save_mask(run/row["id"]/"s4.png",mask)
        results.append(record(row,mask,reference))
        print("Test",row["id"],flush=True)
    json_write(run/"scores.json",{"summary":summarize(results),"by_sample":results})


def run_matsam(args, samples):
    from grain_matsam_inference import load_detector
    run = args.run/"matsam-fp32"
    run.mkdir(parents=True,exist_ok=False)
    detect = load_detector(args.project,run)
    public = json_read(args.public_root/"public-crops"/"manifest.json")["samples"]
    records = {"matsam-fp32":[], "matsam-contours-fp32":[]}
    diagnostics = {}
    for row in public + [r for r in samples if r["split"]=="test"]:
        sid = row["id"]
        if row in public:
            gray = read_gray(args.public_root/"comparison"/sid/"contrast.pgm")
            roi = read_gray(args.public_root/"public-crops"/row["dir"]/"roi.pgm")!=0
            ref = None
        else:
            gray = read_gray(args.pilot/sid/"contrast.pgm")
            roi,ref = truth(row)
        outputs, info = detect(gray,roi)
        diagnostics[sid] = info
        for method,mask in outputs.items():
            assert mask.shape==gray.shape and not np.any(mask & ~roi)
            save_mask(args.run/method/sid/"s4.png",mask)
            if ref is not None:
                records[method].append(record(row,mask,ref))
        json_write(run/"diagnostics.json", diagnostics)
        print(sid,info,flush=True)
    for method, items in records.items():
        json_write(args.run/method/"scores.json",{"summary":summarize(items),"by_sample":items})


def figures(args):
    methods = [("공통 전처리 입력",None),("Marr-Hildreth 70","marr"),("ZPR19 DS","ds"),
               ("CUNet 구조 적용판","cunet"),("MatSAM 기본 후처리","matsam-fp32"),("MatSAM 영역 윤곽","matsam-contours-fp32")]
    base = args.public_root/"edge-stage-same-input-final"
    reference = json_read(base/"synthetic-report.json")["comparison"]
    scores = {k:reference[k] for k in ("canny-40","marr-hildreth-70","local-unet","zpr19-ds")}
    for key in ("cunet","matsam-fp32","matsam-contours-fp32"):
        scores[key]=json_read(args.run/key/"scores.json")["summary"]
    result = {
        "stage":"S4 before watershed; all methods receive the same native-resolution contrast.pgm",
        "synthetic":scores, "public":{},
        "training_split_sizes":{"local_synthetic_train":48,"threshold_tune":12,"previously_viewed_test":18},
        "tolerance_original_px":2, "real_reference":"visual comparison on three published Cu crops",
        "methods":{
            "cunet":"local fourth-encoder attention variant trained from scratch on synthetic data",
            "zpr19-ds":"official DS checkpoint; frozen S4 threshold from prior native-resolution experiment",
            "matsam-fp32":"original ViT-H checkpoint, FP32; notebook grain processing through the last skeleton",
            "matsam-contours-fp32":"diagnostic skeleton of returned mask outlines before size pruning",
        },
    }
    font_path = Path("C:/Windows/Fonts/malgun.ttf")
    font = ImageFont.truetype(str(font_path), 15) if font_path.is_file() else ImageFont.load_default(size=15)
    for row in json_read(args.public_root/"public-crops"/"manifest.json")["samples"]:
        sid=row["id"]
        old=args.public_root/"comparison"/sid
        gray=read_gray(old/"contrast.pgm")
        roi=read_gray(args.public_root/"public-crops"/row["dir"]/"roi.pgm")!=0
        height,width=gray.shape
        cols=2 if width>500 else 3
        canvas=Image.new("RGB",(cols*width, ((len(methods)+cols-1)//cols)*(height+26)),(24,29,34))
        draw=ImageDraw.Draw(canvas)
        counts={}
        for i,(name,key) in enumerate(methods):
            image=np.repeat(gray[:,:,None],3,axis=2)
            if key:
                path = {"marr":old/"marr-hildreth-70"/"detected.pgm",
                        "ds":base/sid/"ds-detected.pgm"}.get(key,args.run/str(key)/sid/"s4.png")
                mask=(read_gray(path)!=0)&roi
                image[mask]=(255,65,45)
                counts[key]=int(mask.sum())
            y,x=divmod(i,cols)
            ox,oy=x*width,y*(height+26)
            canvas.paste(Image.fromarray(image),(ox,oy+26))
            draw.text((ox+6,oy+4),name,font=font,fill="white")
        canvas.save(args.run/(sid+"-comparison.png"))
        result["public"][sid]=counts
    json_write(args.run/"report.json",result)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action",choices=("cunet","matsam","figures"))
    for name in ("project","public-root","run"):
        parser.add_argument("--"+name,type=Path,required=True)
    args=parser.parse_args()
    args.project=args.project.resolve()
    args.run=args.run.resolve()
    args.pilot=args.project/"target/grain-nn-cuda-pilot"
    _, samples=manifest(args.project/"target/grain-nn-synthetic-balanced/manifest.json")
    if args.action=="cunet":
        run_copper(args,samples)
    elif args.action=="matsam":
        run_matsam(args,samples)
    else:
        figures(args)

if __name__=="__main__":
    main()
