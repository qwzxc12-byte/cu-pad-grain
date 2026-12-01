"""Fine-tune the released ZPR19 DS detector using the existing synthetic S4 split."""

import argparse
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw
from skimage.morphology import skeletonize
import torch
from torch.nn import functional as F

from grain_nn import json_read, json_write, manifest, read_gray, summarize
from grain_s4_candidates import record, truth, save_mask
from grain_zpr19 import GrainBoundaryDS, checkpoint_hash, load_model


TUNABLE = ("up2", "decoder2", "up1", "decoder1", "sideout3", "sideout2", "final_conv")
PATCH = 128
SEED = 20261201
THRESHOLDS = [1e-5, .001, .005, .01, .025] + [i/20 for i in range(1,20)] + [.975,.99]


def snapshot(model):
    return {key:value.detach().cpu().clone() for key,value in model.state_dict().items()
            if key.partition(".")[0] in TUNABLE}


def restore(model, weights):
    state = model.state_dict()
    expected = {key for key in state if key.partition(".")[0] in TUNABLE}
    if weights.keys() != expected:
        raise ValueError("Adaptation checkpoint has missing or unexpected parameters")
    state.update(weights)
    model.load_state_dict(state,strict=True)


def soft_skeleton(prob, iterations=4):
    def erode(x):
        return torch.minimum(-F.max_pool2d(-x,(3,1),1,(1,0)), -F.max_pool2d(-x,(1,3),1,(0,1)))
    def ridge(x):
        return F.relu(x - F.max_pool2d(erode(x),3,1,1))
    skeleton = ridge(prob)
    for _ in range(iterations):
        prob = erode(prob)
        extra = ridge(prob)
        skeleton = skeleton + F.relu(extra - skeleton*extra)
    return skeleton


def objective(logits, fused, target, valid, weak):
    # Weak labeled boundary pixels carry extra positive weight; ambiguous pixels are masked.
    weight = valid * (1 + 0.75*weak)
    pos = target.new_tensor(6.0)
    bce = 0
    for key, factor in (("final_conv", 1.), ("sideout2", .5), ("sideout3", .25)):
        up = F.interpolate(logits[key],size=target.shape[-2:],mode="bilinear",align_corners=False)
        raw = F.binary_cross_entropy_with_logits(up, target,reduction="none",pos_weight=pos)
        bce += factor * (raw*weight).sum()/weight.sum().clamp_min(1)
    masked = fused * valid
    truth_mask = target * valid
    dice = (2*(masked*truth_mask).sum()+1)/(masked.sum()+truth_mask.sum()+1)
    centre = soft_skeleton(masked)
    precision = ((centre*truth_mask).sum()+1)/(centre.sum()+1)
    # The target is already a one-pixel boundary.
    sensitivity = ((truth_mask*masked).sum()+1)/(truth_mask.sum()+1)
    cldice = (2*precision*sensitivity)/(precision+sensitivity).clamp_min(1e-6)
    return bce/1.75 + .5*(1-dice) + .5*(1-cldice)


def training_image(pilot, row):
    image = read_gray(pilot/row["id"]/"contrast.pgm")
    roi,(target,valid,weak,_,_) = truth(row)
    if image.shape != roi.shape or min(image.shape)<PATCH:
        raise ValueError(f"Training image shape is incompatible: {row['id']}")
    centers = [np.argwhere(m) for m in (weak, target, valid)]
    return np.stack((image,target,valid,weak)).astype(np.uint8), centers


def patch(sample, sample_index, rng):
    data,centers = sample
    pool = centers[0 if sample_index % 4 < 2 else 1 if sample_index % 4 == 2 else 2]
    if not len(pool):
        pool = centers[1] if len(centers[1]) else centers[2]
    yx = pool[rng.integers(len(pool))] + rng.integers(-20,21,2) - PATCH//2
    y,x = np.clip(yx,0,np.array(data.shape[1:])-PATCH)
    crop = data[:,y:y+PATCH,x:x+PATCH]
    if rng.random()<.5:
        crop=crop[:,:,::-1]
    if rng.random()<.5:
        crop=crop[:,::-1,:]
    return crop


@torch.inference_mode()
def predict(model,image):
    h,w=image.shape
    padded=np.pad(image,((0,-h%32),(0,-w%32)),mode="edge")
    tensor=torch.from_numpy(padded).to("cuda",dtype=torch.float32)[None,None]/255
    prob=model(tensor)[0,0,:h,:w].cpu().numpy()
    if not np.isfinite(prob).all():
        raise ValueError("Invalid boundary probability")
    return prob


def mask_at(prob,roi,threshold):
    return skeletonize((prob>=threshold)&roi)


def tune(model,pilot,tuning):
    model.eval()
    groups={t:[] for t in THRESHOLDS}
    for row,roi,reference in tuning:
        prob=predict(model,read_gray(pilot/row["id"]/"contrast.pgm"))
        for threshold,items in groups.items():
            items.append(record(row,mask_at(prob,roi,threshold),reference))
    metrics={threshold:summarize(items) for threshold,items in groups.items()}
    best=max(THRESHOLDS,key=lambda t:metrics[t]["f1"])
    return best,metrics


def figure(path, gray, panels):
    h,w=gray.shape
    image=Image.new("RGB",(2*w,2*(h+24)),(25,29,34))
    draw=ImageDraw.Draw(image)
    for index,(name,mask) in enumerate(panels):
        rgb=np.repeat(gray[:,:,None],3,axis=2)
        rgb[mask]=(255,62,46)
        y,x=divmod(index,2)
        image.paste(Image.fromarray(rgb),(x*w,y*(h+24)+24))
        draw.text((x*w+6,y*(h+24)+5),name,fill="white")
    image.save(path)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("dataset","pilot","weights","result","prior"):
        parser.add_argument("--"+key,type=Path,required=True)
    args=parser.parse_args()
    source,samples=manifest(args.dataset.resolve())
    if source!="synthetic":
        raise ValueError("This experiment uses the existing synthetic manifest")
    previous=json_read(args.prior/"edge-stage-same-input-final/calibration.json")
    sha=checkpoint_hash(args.weights)
    assert sha==previous["checkpoint_sha256"]
    prior_scores=json_read(args.prior/"three-methods-s4/report.json")["synthetic"]
    args.result.mkdir(parents=True,exist_ok=False)
    torch.manual_seed(SEED)
    torch.backends.cudnn.benchmark=False
    torch.backends.cudnn.deterministic=True
    rng=np.random.default_rng(SEED)
    model=load_model(args.weights,GrainBoundaryDS()).eval().requires_grad_(False)
    original=snapshot(model)
    for key in TUNABLE:
        getattr(model,key).requires_grad_(True)
    optimizer=torch.optim.AdamW([p for p in model.parameters() if p.requires_grad],lr=0.00025)
    rows=lambda split:[r for r in samples if r["split"]==split]
    train=[training_image(args.pilot,r) for r in rows("train")]
    tuning=[(r,*truth(r)) for r in rows("tune")]
    assert (len(train),len(tuning),len(rows("test")))==(48,12,18)
    logits={}
    def capture(name):
        def hook(module,inputs,output):
            logits[name]=output
        return hook
    hooks=[getattr(model,key).register_forward_hook(capture(key)) for key in ("final_conv","sideout2","sideout3")]
    history=[]
    best_f1=-1.
    best_path=args.result/"best-head.pt"
    print("GPU",torch.cuda.get_device_name(0),"trainable",sum(p.numel() for p in model.parameters() if p.requires_grad),flush=True)
    for epoch in range(1,13):
        model.eval()
        for key in TUNABLE:
            getattr(model,key).train()
        order=rng.permutation(np.repeat(np.arange(len(train)),8))
        total=torch.zeros((),device="cuda")
        for offset in range(0,len(order),4):
            batch=np.stack([patch(train[index],j,rng) for j,index in enumerate(order[offset:offset+4])])
            image,target,valid,weak=torch.from_numpy(batch).to("cuda",dtype=torch.float32).split(1,dim=1)
            optimizer.zero_grad(set_to_none=True)
            fused=model(image/255)
            loss=objective(logits,fused,target,valid,weak)
            loss.backward()
            torch.nn.utils.clip_grad_norm_([p for p in model.parameters() if p.requires_grad],5.)
            optimizer.step()
            total+=loss.detach()
            logits.clear()
        avg=total.item()/(len(order)/4)
        if not np.isfinite(avg):
            raise RuntimeError("Nonfinite training loss")
        entry={"epoch":epoch,"loss":avg}
        if epoch in (3,6,9,12):
            threshold,metrics=tune(model,args.pilot,tuning)
            score=metrics[threshold]["f1"]
            entry.update(threshold=threshold,tune_f1=score,threshold_grid={str(k):v["f1"] for k,v in metrics.items()})
            if score>best_f1:
                best_f1=score
                torch.save({"weights":snapshot(model),"epoch":epoch,"threshold":threshold,"base_sha256":sha},best_path)
        history.append(entry)
        print("epoch",epoch,"loss",round(avg,4),"tune F1",entry.get("tune_f1"),flush=True)
    for h in hooks:
        h.remove()
    best=torch.load(best_path,weights_only=True,map_location="cpu")
    cfg={"epoch":best["epoch"],"threshold":best["threshold"],"base_sha256":sha,"seed":SEED,
         "trainable_modules":list(TUNABLE),"split_counts":[48,12,18],"history":history,
         "training":"128px shared contrast crops, 8 per train image per epoch; weak / boundary / valid sampling 2:1:1",
         "loss":"6x positive branch BCE, weighted weak labels, fused Dice and soft-clDice (4 iterations)"}
    json_write(args.result/"frozen.json",cfg)
    print("Frozen",cfg["epoch"],cfg["threshold"],"starting test",flush=True)
    test=rows("test")
    for mode, weights, threshold in [
        ("original",original,previous["threshold"]),("finetuned",best["weights"],best["threshold"])
    ]:
        restore(model,weights)
        model.eval()
        results=[]
        for row in test:
            sid=row["id"]
            roi,ref=truth(row)
            gray=read_gray(args.pilot/sid/"contrast.pgm")
            detected=mask_at(predict(model,gray),roi,threshold)
            save_mask(args.result/mode/sid/"s4.png",detected)
            results.append(record(row,detected,ref))
            if mode=="finetuned" and sid in {"synthetic-6100","synthetic-6104","synthetic-6114"}:
                baseline=read_gray(args.result/"original"/sid/"s4.png")!=0
                marr=(read_gray(args.pilot/sid/"classical-tuned/detected.pgm")!=0)&roi
                figure(args.result/(sid+".png"),gray,[("Synthetic reference",ref[0]),("Marr-Hildreth 70",marr),
                      ("DS pretrained",baseline),("DS synthetic fine-tune",detected)])
        summary=summarize(results)
        groups={g:summarize([r for r in results if r["group"]==g]) for g in sorted({r["group"] for r in results})}
        json_write(args.result/(mode+".json"),{"summary":summary,"groups":groups,"samples":results})
        print(mode,{k:round(summary[k],4) for k in ("f1","precision","recall","weak_recall","false_in_large_px")},flush=True)
    before=json_read(args.result/"original.json")["summary"]
    after=json_read(args.result/"finetuned.json")["summary"]
    json_write(args.result/"report.json",{"source":"existing synthetic S4 split; previously viewed benchmark",
               "selected_epoch":best["epoch"],"selected_threshold":best["threshold"],"comparison":{
               **prior_scores,"ds-pretrained-rerun":before,"ds-finetuned":after}})
    print("Saved",args.result/"report.json",flush=True)


if __name__=="__main__":
    main()
