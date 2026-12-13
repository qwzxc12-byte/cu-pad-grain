"""Transfer only the R3 decoder on the official reviewed centreline training split.

Use label192 train/train_add exclusively for updates, tune for selection and never open test images.
"""
from pathlib import Path
import sys, time, os, argparse, hashlib, json
import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_public_boundaries import load_split, score, SPLITS
from grain_annotation import (trained_model, boundary_scores, existing_batch, TUNABLE, objective,
                              R3_FORMAT, PREPROCESSING, THRESHOLD_POLICY, R3_DS_SHA256)
from grain_nn import json_write, read_gray, read_existing_patches
from grain_splits import check_label_splits, merge
from r3_pair import segment


def evaluate(original, fields, model):
    def predictions():
        for f in fields:
            raw = read_gray(original.ROOT/"fields"/f["key"]/"input"/"image.pgm")
            yield segment(boundary_scores(model, f["contrast"]), raw, f["roi"])
    return score(original, fields, predictions())


def key(result):
    m = result["paper_macro"]
    return .5*m["f1"] + .25*m["weak_recall"] + .25*result["field_unique_f1"]


def eligible(result, start):
    a, b = result["paper_macro"], start["paper_macro"]
    return (a["f1"] >= b["f1"] and a["weak_recall"] >= b["weak_recall"]
            and a["precision"] >= b["precision"]-.02 and
            result["field_unique_f1"] >= start["field_unique_f1"]-.01)


def neighborhood_loss(probability, target, valid, weak):
    """Localize a thin line within one pixel. Keep penumbra, padding and voids out of the loss."""
    p, t = probability*valid, target*valid
    pool = torch.nn.functional.max_pool2d
    # A radius-one cross is used instead of the 3x3 square (which includes diagonals).
    def near(a):
        return torch.maximum(pool(a,(1,3),stride=1,padding=(0,1)),
                             pool(a,(3,1),stride=1,padding=(1,0)))
    reference = t*(1+2*weak)
    sensitivity = ((near(p)*reference).sum()+1) / (reference.sum()+1)
    precision = ((near(t)*p).sum()+1) / (p.sum()+1)
    return 1 - (2*precision*sensitivity)/(precision+sensitivity).clamp_min(1.e-6)


def run(args):
    now = time.monotonic()
    out = args.output
    out.mkdir(exist_ok=False, parents=True)
    original = load_split(args.archive, args.staging, "train")
    original = load_split(args.archive, args.staging, "tune")
    sys.path.insert(0, str(Path(__file__).resolve().parent/"label192"))
    from train192 import real_tiles, augment
    torch.manual_seed(args.seed)
    torch.backends.cudnn.deterministic = True
    torch.backends.cudnn.benchmark = False
    rng = np.random.default_rng(args.seed)
    extras = np.random.default_rng(args.seed+1)
    device = "cuda"
    model, threshold = trained_model(args.start, device, fingerprint=True)
    if model.starting_checkpoint_sha256 != R3_DS_SHA256:
        raise ValueError("Expected original R3 DS")
    model.eval().requires_grad_(False)
    lineage = check_label_splits(original.ROOT, [("train", SPLITS["train"]),("tune","tune")],
                                  model.split_lineage)
    supplement = None
    if args.public:
        existing, supplement = read_existing_patches(args.public, bundled=True)
        lineage = merge(lineage, supplement.pop("split_lineage"))
    images, labels = real_tiles(SPLITS["train"])
    labels[:, 0] &= labels[:, 1]
    labels[:, 2] &= labels[:, 0]
    if len(images) != 109 or labels[:,0].sum() != 241260 or labels[:,2].sum() != 102387:
        raise ValueError("Unexpected review mask or split")
    known = [original.read_json(original.ROOT/"tiles"/t/"meta.json")
             for t in original.split_tiles("train+train_add+tune") if original.final_role(t)]
    def ids(k):
        return sorted({hashlib.sha256(m[k].encode()).hexdigest() for m in known})
    development = {"originals":ids("source_sha256"), "dies":ids("doi")}
    fields = original.field_sets("tune")
    baseline = evaluate(original, fields, model)
    best = baseline
    winner = 0
    history = []
    json_write(out/"initial.json", baseline)
    print("epoch, objective, F1, precision, recall, weak, 1:1, eligible, best, elapsed")
    def describe(epoch, result):
        print(epoch, round(key(result), 6), *(round(v, 5) for v in result["paper_macro"].values()),
              round(result["field_unique_f1"], 5), eligible(result,baseline),winner, round(time.monotonic()-now,1))
    describe(0,baseline)
    for name in TUNABLE:
        getattr(model,name).requires_grad_(True)
    params = [p for p in model.parameters() if p.requires_grad]
    optim = torch.optim.AdamW(params, lr=args.lr)
    logits = {}
    def hook(name):
        def capture(module, inputs, output):
            if torch.is_grad_enabled():
                logits[name] = output
        return capture
    handles = [getattr(model,k).register_forward_hook(hook(k)) for k in ("final_conv","sideout2","sideout3")]
    batches = []
    if args.public:
        picks = extras.permutation(len(existing[0]))
        # Present every public patch exactly once over twelve epochs.
        batches = np.array_split(picks,12)
        supplement["draws"] = [len(a) for a in batches]
    try:
        for epoch in range(1,13):
            # Keep pretrained normalization statistics fixed on the relatively small paper collection.
            order = rng.permutation(len(images))
            normal = [(False,order[i:i+4]) for i in range(0,len(order),4)]
            if args.public:
                supplement_ids = batches[epoch-1]
                other = [(True,supplement_ids[i:i+4]) for i in range(0,len(supplement_ids),4)]
                rows = extras.permutation(len(normal)+len(other)) < len(other)
                u,v = iter(normal),iter(other)
                normal = [next(v if public else u) for public in rows]
            epoch_losses = []
            for extra, indices in normal:
                if extra:
                    patches = existing_batch(existing,indices,extras)
                    x = patches[:,0].astype("f")
                    lab = patches[:,1:].astype("f")
                else:
                    x,lab = augment(images[indices],labels[indices],rng)
                    x = x.reshape(len(indices),192,192)
                x = torch.from_numpy(x).to(device, dtype=torch.float32)[:,None]/255.
                t,v,w = torch.from_numpy(lab).to(device,dtype=torch.float32).split(1,dim=1)
                optim.zero_grad(set_to_none=True)
                probability = model(x)
                loss = objective(logits,probability,t,v,w*args.weak_factor)
                if args.neighborhood:
                    loss = loss + args.neighborhood*neighborhood_loss(probability,t,v,w)
                if not torch.isfinite(loss):
                    raise ValueError("invalid loss")
                loss.backward()
                torch.nn.utils.clip_grad_norm_(params,5.)
                optim.step()
                logits.clear()
                epoch_losses.append(float(loss.detach()))
            print("updates", epoch, len(normal), round(float(np.mean(epoch_losses)),6))
            if epoch not in (1,4,8,12):
                continue
            result = evaluate(original,fields,model)
            candidate = {"epoch":epoch, "objective":key(result),"eligible":eligible(result,baseline), **result}
            json_write(out/f"tune-{epoch}.json",candidate)
            history.append({k:v for k,v in candidate.items() if k not in ("papers","fields")})
            if candidate["eligible"] and key(result)>key(best):
                state = dict(format=R3_FORMAT,arch="ds",architecture="GrainBoundaryDS",input="runner-contrast",
                             pair_refinement="none",threshold=threshold,starting_threshold=threshold,pair_threshold=.4,
                             preprocessing=PREPROCESSING,threshold_policy=THRESHOLD_POLICY,
                             state_dict=model.state_dict(),starting_checkpoint_sha256=R3_DS_SHA256,
                             r3_pair_root_sha256=R3_DS_SHA256,development_identity_sha256=development,
                             split_lineage=lineage,epoch=epoch,seed=args.seed,supplement=supplement,
                             purpose="public reviewed centerlines only",weak_factor=args.weak_factor,
                             neighborhood=args.neighborhood,history=history)
                torch.save(state,out/"paper.pt")
                best,winner=result,epoch
            describe(epoch,result)
    finally:
        for h in handles:
            h.remove()
    if winner:
        del model, optim
        restored,_=trained_model(out/"paper.pt",device,fingerprint=True)
        assert evaluate(original,fields,restored) == best
    json_write(out/"selection.json",dict(best=winner,history=history,lr=args.lr,seed=args.seed,weak_factor=args.weak_factor,
                                          base=R3_DS_SHA256,public=supplement,neighborhood=args.neighborhood,
                                          seconds=time.monotonic()-now))
    print("winner",winner,flush=True)


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--archive",type=Path,default=Path("dist/Cu-grain-label192-dataset.zip"))
    p.add_argument("--start",type=Path,default=Path("dist/cu-ds-model/checkpoints/r3-ds384.pt"))
    p.add_argument("--public",type=Path)
    p.add_argument("--seed",type=int,default=20261201)
    p.add_argument("--lr",type=float,default=.00004)
    p.add_argument("--weak-factor",type=float,default=1.)
    p.add_argument("--neighborhood",type=float,default=0.)
    p.add_argument("--staging",required=True,type=Path)
    p.add_argument("--output",required=True,type=Path)
    args=p.parse_args()
    if not 0 < args.lr < 1 or not 0 < args.weak_factor <= 10 or not 0 <= args.neighborhood <= 10:
        p.error("Check the learning rate and the weak boundary multiplier.")
    run(args)
