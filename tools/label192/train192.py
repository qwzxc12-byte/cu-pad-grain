"""Train the DS U-Net decoder on 192 px real tiles, synthetic tiles, or both, selecting epochs on the real tune split."""
import argparse
import csv
import time
from pathlib import Path

import numpy as np
import torch
from scipy import ndimage

from common192 import ROOT, THRESHOLD, check_label_splits, evaluate, final_role, gray, load_model, read_json, split_tiles, tile_labels, write_json
from grain_finetune_s4 import TUNABLE, objective

SIZE = 192
# Layer groups the DS U-Net can train. Encoder and bottleneck layers use a reduced learning rate.
DS_DECODER = tuple(f"{kind}{level}" for level in range(1, 6) for kind in ("up", "decoder")) + ("sideout3", "sideout2", "final_conv")
DS_TRAINABLE = {
    "head": TUNABLE,
    "decoder": DS_DECODER,
    "decoder-bottleneck": DS_DECODER + ("bottleneck",),
    "decoder-bottleneck-enc45": DS_DECODER + ("bottleneck", "encoderconv4", "encoderconv5"),
}


def real_tiles(split):
    images, labels = [], []
    for tile in split_tiles(split):
        role = final_role(tile)
        if role is None:
            continue
        meta = read_json(ROOT / "tiles" / tile / "meta.json")
        field = read_json(ROOT / "fields" / meta["field"] / "field.json")
        contrast = gray(ROOT / "fields" / meta["field"] / "contrast.pgm")
        x = meta["source_xywh"][0] - field["xywh"][0]
        y = meta["source_xywh"][1] - field["xywh"][1]
        w, h = meta["source_xywh"][2:]
        lab = tile_labels(tile, role)
        pad = ((0, SIZE - h), (0, SIZE - w))
        images.append(np.pad(contrast[y:y + h, x:x + w], pad, mode="reflect"))
        labels.append(np.stack([np.pad(lab[k], pad) for k in ("boundary", "valid", "weak")]).astype(np.uint8))
    return np.stack(images), np.stack(labels)


def synthetic(split, folders=("synthetic",)):
    images, labels = [], []
    for folder in folders:
        for path in sorted((ROOT / folder).glob(f"{split}-*.npz")):
            with np.load(path, allow_pickle=False) as data:
                images.append(data["contrast"])
                labels.append(np.stack([data["boundary"], data["valid"], data["weak"]], axis=1))
    return np.concatenate(images), np.concatenate(labels)


def augment(images, labels, rng):
    """Rotations, flips and the paper's blur and brightness/contrast jitter, applied per sample."""
    out_i, out_l = [], []
    for image, label in zip(images, labels):
        k = rng.integers(4)
        image, label = np.rot90(image, k), np.rot90(label, k, axes=(1, 2))
        if rng.random() < 0.5:
            image, label = image[:, ::-1], label[:, :, ::-1]
        image = image.astype(np.float32)
        if rng.random() < 0.3:
            image = ndimage.gaussian_filter(image, rng.uniform(0.3, 1.0))
        mean = image.mean()
        image = np.clip((image - mean) * rng.uniform(0.8, 1.25) + mean + rng.uniform(-15, 15), 0, 255)
        out_i.append(image)
        out_l.append(label.astype(np.float32))
    return np.stack(out_i), np.stack(out_l)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("name")
    parser.add_argument("--data", choices=("real", "synthetic", "both"), required=True)
    parser.add_argument("--arch", default="ds", choices=("ds", "resnet34-unet", "convnext-unet", "hed-vgg19"))
    parser.add_argument("--start", default="ds-head",
                        help="ds-head, pretrained (new architectures) or a full checkpoint of the chosen architecture")
    parser.add_argument("--trainable", default="head", choices=tuple(DS_TRAINABLE),
                        help="DS layer groups to train; new architectures always train every layer")
    parser.add_argument("--encoder-lr-scale", type=float, default=0.1)
    parser.add_argument("--tune-split", default="tune", help="split (or a+b) that selects the epoch")
    parser.add_argument("--train-split", default="train", help="real labeled split (or a+b) to train on")
    parser.add_argument("--synthetic-dirs", nargs="+", default=["synthetic"], help="folders with synthetic train-*.npz shards")
    parser.add_argument("--epochs", type=int, default=60)
    parser.add_argument("--patience", type=int, default=10)
    parser.add_argument("--lr", type=float, default=5e-5)
    parser.add_argument("--batch", type=int, default=4)
    parser.add_argument("--seed", type=int, default=20261204)
    args = parser.parse_args()
    roles = [("tune", args.tune_split)]
    if args.data in ("real", "both"):
        roles.append(("train", args.train_split))
    from grain_splits import merge
    assigned = check_label_splits(ROOT, roles)
    out = ROOT / "runs" / args.name
    torch.manual_seed(args.seed)
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    rng = np.random.default_rng(args.seed)
    sources = []
    if args.data in ("real", "both"):
        sources.append(real_tiles(args.train_split))
    if args.data in ("synthetic", "both"):
        sources.append(synthetic("train", args.synthetic_dirs))
    images = np.concatenate([s[0] for s in sources])
    labels = np.concatenate([s[1] for s in sources])
    if args.arch != "ds" and args.start == "pretrained":
        from arch192 import build
        model = build(args.arch).cuda()
    else:
        model, _ = load_model(args.start)
    model.split_lineage = merge(getattr(model, "split_lineage", {}), assigned)
    out.mkdir(parents=True, exist_ok=False)
    model.eval().requires_grad_(False)
    if args.arch == "ds":
        for name in DS_TRAINABLE[args.trainable]:
            getattr(model, name).requires_grad_(True)
        slow = {id(p) for n, p in model.named_parameters() if n.startswith(("encoderconv", "bottleneck"))}
    else:
        model.requires_grad_(True)
        slow = {id(p) for p in model.encoder_parameters()}
    params = [p for p in model.parameters() if p.requires_grad]
    groups = [dict(params=[p for p in params if id(p) not in slow], lr=args.lr),
              dict(params=[p for p in params if id(p) in slow], lr=args.lr * args.encoder_lr_scale)]
    optimizer = torch.optim.AdamW([g for g in groups if g["params"]])
    architecture = "GrainBoundaryDS" if args.arch == "ds" else f"arch192:{args.arch}"
    logits = {}

    def capture(key):
        def hook(module, inputs, output):
            logits[key] = output
        return hook

    hooks = [getattr(model, k).register_forward_hook(capture(k)) for k in ("final_conv", "sideout2", "sideout3")]
    config = dict(vars(args), train_samples=len(images), threshold=THRESHOLD,
                  trainable_parameters=sum(p.numel() for p in params),
                  slow_parameters=sum(p.numel() for p in params if id(p) in slow),
                  batchnorm="frozen running stats", selection="highest real tune paper-macro S4 F1",
                  device=torch.cuda.get_device_name(0))
    write_json(out / "config.json", config)
    model.eval()
    with torch.no_grad():
        for h in hooks:
            h.remove()
        start = evaluate(model, THRESHOLD, args.tune_split)
        hooks = [getattr(model, k).register_forward_hook(capture(k)) for k in ("final_conv", "sideout2", "sideout3")]
    history = [dict(epoch=0, loss=None, tune_macro_f1=start["s4_doi_macro_f1"], tune_f1=start["s4"]["f1"],
                    tune_weak_recall=start["s4"]["weak_recall"], seconds=0)]
    best, best_epoch, stale = start["s4_doi_macro_f1"], 0, 0
    print(f"start tune macro {best:.4f}, {len(images)} training tiles", flush=True)
    for epoch in range(1, args.epochs + 1):
        began = time.monotonic()
        order = rng.permutation(len(images))
        losses = []
        for i in range(0, len(order), args.batch):
            x, y = augment(images[order[i:i + args.batch]], labels[order[i:i + args.batch]], rng)
            inputs = torch.as_tensor(x, device="cuda")[:, None] / 255
            target, valid, weak = torch.as_tensor(y, device="cuda").split(1, dim=1)
            optimizer.zero_grad(set_to_none=True)
            loss = objective(logits, model(inputs), target, valid, weak)
            if not torch.isfinite(loss):
                raise ValueError("nonfinite training loss")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, 5.0, error_if_nonfinite=True)
            optimizer.step()
            losses.append(loss.item())
            logits.clear()
        for h in hooks:
            h.remove()
        with torch.no_grad():
            result = evaluate(model, THRESHOLD, args.tune_split)
        hooks = [getattr(model, k).register_forward_hook(capture(k)) for k in ("final_conv", "sideout2", "sideout3")]
        score = result["s4_doi_macro_f1"]
        history.append(dict(epoch=epoch, loss=float(np.mean(losses)), tune_macro_f1=score, tune_f1=result["s4"]["f1"],
                            tune_weak_recall=result["s4"]["weak_recall"], seconds=round(time.monotonic() - began, 1)))
        if score > best:
            best, best_epoch, stale = score, epoch, 0
            pending = out / "best.pending"
            torch.save(dict(architecture=architecture, state_dict=model.state_dict(), threshold=THRESHOLD,
                            epochs=epoch, seed=args.seed, start=args.start, data=args.data,
                            split_lineage=model.split_lineage, trainable=args.trainable), pending)
            pending.replace(out / "best.pt")
        else:
            stale += 1
        with (out / "epochs.csv").open("w", newline="", encoding="utf-8") as handle:
            writer = csv.DictWriter(handle, fieldnames=list(history[0]))
            writer.writeheader()
            writer.writerows(history)
        print(f"{epoch:03d} loss {history[-1]['loss']:.4f} tune macro {score:.4f} best {best:.4f}@{best_epoch} "
              f"{history[-1]['seconds']}s", flush=True)
        if stale >= args.patience:
            break
    for h in hooks:
        h.remove()
    write_json(out / "summary.json", dict(best_epoch=best_epoch, best_tune_macro_f1=best, start_tune_macro_f1=history[0]["tune_macro_f1"],
                                          epochs_run=len(history) - 1))


if __name__ == "__main__":
    main()

