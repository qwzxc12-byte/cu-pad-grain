"""Fine-tune the last two DS stages with reviewed Cu microscope centerlines.

All fitting happens on the official train/train_add roles and new training papers.
Each epoch uses the same number of updates in the matched historical-only control.
Evaluation is a separate, full-field command.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import sys
from time import monotonic
import zipfile

import numpy as np
from scipy import ndimage
import torch
from torch.nn import functional as F

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_public_boundaries import load_split, SPLITS, ARCHIVE_SHA
from grain_annotation import trained_model, TUNABLE, R3_DS_SHA256, objective
from grain_finetune_s4 import snapshot
from grain_nn import json_write, read_gray, MICRO_CU_SHA256
from grain_splits import check_label_splits, merge, lineage
from train_public_reference import neighborhood_loss
from train_cu_links import digest
from cu_microscopy import source_fields

ADD_SHA = MICRO_CU_SHA256
PAPER = Path("dist/Cu-grain-label192-dataset.zip")
ADD = Path("dist/Cu-grain-real-boundaries-0.4.33.zip")
R3 = Path("dist/cu-ds-model/checkpoints/r3-ds384.pt")


def added_tiles(archive):
    if digest(archive) != ADD_SHA:
        raise ValueError("Modified Cu microscope training ZIP")
    with zipfile.ZipFile(archive) as z:
        data = json.loads(z.read("dataset/manifest.json"))
        spec = json.loads(z.read("sources.json"))
        ids = source_fields(spec)
        tiles = data["training_tiles"]
        if (len(tiles) != 27 or len(ids) != 23 or any(x["split"] != "train" for x in ids)
                or data["version"] != "public-cu-0.4.33" or lineage(ids) != data["lineage"]):
            raise ValueError("Invalid public role assignment")
        arrays = np.load(io.BytesIO(z.read("dataset/tiles.npy")), allow_pickle=False)
        if arrays.dtype != np.uint8 or arrays.shape != (27, 4, 192, 192):
            raise ValueError("Invalid Cu microscope array")
        for row, tensor in zip(tiles, arrays, strict=True):
            if hashlib.sha256(tensor.tobytes()).hexdigest() != row["pixels"]:
                raise ValueError("Training tile checksum failed")
    if (np.any(arrays[:, 3] > arrays[:, 1]) or np.any(arrays[:, 1] > arrays[:, 2])
            or arrays[:, 1].sum() != 35362 or arrays[:, 3].sum() != 16684):
        raise ValueError("Cu microscope training label mismatch")
    return arrays[:, 0], arrays[:, 1:], ids


def batches(work, control=False, excluding=()):
    original = load_split(PAPER, work, "train")
    original = load_split(PAPER, work, "tune")
    train_ids = check_label_splits(original.ROOT, [("train", SPLITS["train"]), ("tune", "tune")])
    old, images, labels = [], [], []
    for tile in original.split_tiles(SPLITS["train"]):
        role = original.final_role(tile)
        if not role:
            continue
        folder = work/"tiles"/tile
        m = original.read_json(folder/"meta.json")
        field = work/"fields"/m["field"]
        fx, fy = original.read_json(field/"field.json")["xywh"][:2]
        x, y, w, h = m["source_xywh"]
        px = read_gray(field/"contrast.pgm")[y-fy:y-fy+h, x-fx:x-fx+w]
        masks = original.tile_labels(tile, role)
        pad = ((0, 192-h), (0, 192-w))
        images.append(np.pad(px, pad, mode="reflect"))
        labels.append(np.stack([np.pad(masks[k], pad) for k in ("boundary", "valid", "weak")]))
        old.append(m)
    images, labels = np.stack(images), np.stack(labels).astype(np.uint8)
    labels[:, 0] &= labels[:, 1]
    labels[:, 2] &= labels[:, 0]
    if len(images) != 109 or labels[:, 0].sum() != 241260 or labels[:, 2].sum() != 102387:
        raise ValueError("Unexpected official review set")
    keep = [n for n, item in enumerate(old) if item["doi"] not in excluding]
    if not keep:
        raise ValueError("Empty training set")
    # A training-only inner fold may withhold additional papers. No test images are loaded here.
    images, labels = images[keep], labels[keep]
    old = [old[n] for n in keep]
    historical = len(images)
    new = []
    if not control:
        added, annotations, new = added_tiles(ADD)
        train_ids = merge(train_ids, lineage(new))
        images = np.concatenate([images, added])
        labels = np.concatenate([labels, annotations])
    tune = [original.read_json(work/"tiles"/t/"meta.json") for t in original.split_tiles("tune")
            if original.final_role(t)]
    known = old + new + tune

    def ids(k):
        return sorted({hashlib.sha256(m[k].encode()).hexdigest() for m in known})
    dev = dict(originals=ids("source_sha256"), dies=ids("doi"))
    return images, labels, historical, train_ids, dev


def tolerant_loss(probability, target, valid, weak):
    """Differentiable soft coverage. A wide response still pays the ordinary thin-line loss."""
    radius = 2
    def disk_max(value):
        a = F.max_pool2d(value, 3, 1, 1)
        b = F.max_pool2d(value, (1, 5), 1, (0, radius))
        c = F.max_pool2d(value, (5, 1), 1, (radius, 0))
        return torch.maximum(a, torch.maximum(b, c))
    p, t = probability*valid, target*valid
    w = (1.0 + 1.5*weak)*t
    got = disk_max(p)
    response = .5*got + .5*F.avg_pool2d(got, 3, stride=1, padding=1)
    sensitivity = ((response*w).sum()+1)/(w.sum()+1)
    precision = ((disk_max(t)*p).sum()+1)/(p.sum()+1)
    return 1 - 2*sensitivity*precision/(sensitivity+precision).clamp_min(1.e-6)


def batch_arrays(images, labels, ids, rng, degrade):
    xp, yp = [], []
    for i in ids:
        turn = rng.integers(4)
        x = np.rot90(images[i], turn)
        y = np.rot90(labels[i], turn, axes=(1, 2))
        if rng.random() < .5:
            x, y = x[:, ::-1], y[:, :, ::-1]
        x = x.astype(np.float32)
        if rng.random() < .3:
            x = ndimage.gaussian_filter(x, rng.uniform(.3, 1.))
        mu = x.mean()
        x = (x - mu)*rng.uniform(.8, 1.25) + mu + rng.uniform(-15, 15)
        if degrade and rng.random() < .42:
            # Attenuate local contrast while preserving boundary coordinates.
            local = ndimage.gaussian_filter(x, sigma=rng.uniform(4, 12))
            x = local + (x-local)*rng.uniform(.45, .9)
            if rng.random() < .6:
                x += rng.normal(0., rng.uniform(.3, 4.), size=x.shape).astype("f")
            if rng.random() < .3:
                x = 255.-x
        xp.append(np.clip(x, 0., 255.))
        yp.append(y)
    return np.stack(xp), np.stack(yp)


def run(args):
    now = monotonic()
    torch.manual_seed(args.seed)
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    rng, draws = np.random.default_rng(args.seed), np.random.default_rng(args.seed+1)
    images, masks, historical, train_ids, dev = batches(args.staging, args.control, args.exclude)
    model, threshold = trained_model(R3, "cuda", fingerprint=True)
    if model.starting_checkpoint_sha256 != R3_DS_SHA256 or not model.pair_compatible:
        raise ValueError("Invalid R3 parent")
    out = args.output
    out.mkdir(exist_ok=False, parents=True)
    model.eval().requires_grad_(False)
    for name in TUNABLE:
        getattr(model, name).requires_grad_(True)
    params = [p for p in model.parameters() if p.requires_grad]
    optim = torch.optim.AdamW(params, lr=args.lr)
    logits, hooks = {}, []
    def hook(name):
        def record(module, inputs, output):
            logits[name] = output
        return record
    for layer in ("final_conv", "sideout2", "sideout3"):
        hooks.append(getattr(model, layer).register_forward_hook(hook(layer)))
    history = []
    state = dict(base=R3_DS_SHA256, threshold=threshold, seed=args.seed, exclude=args.exclude,
                 original_archive=ARCHIVE_SHA, additional_archive=None if args.control else ADD_SHA,
                 training_tiles=len(images), historical=historical, draws=historical+27*args.repeat,
                 weak=args.weak, neighborhood=args.near, coverage=args.coverage, lr=args.lr,
                 degradation=args.degrade, repeat=args.repeat)
    try:
        for epoch in range(1, max(args.keep)+1):
            order = np.arange(historical)
            if args.control:
                extra = draws.integers(0, historical, size=27*args.repeat)
            else:
                extra = np.tile(np.arange(historical, len(images)), args.repeat)
            order = rng.permutation(np.concatenate([order, extra]))
            losses = []
            for j in range(0, len(order), 4):
                x, y = batch_arrays(images, masks, order[j:j+4], rng, args.degrade)
                inp = torch.from_numpy(x).cuda()[:, None]/255.
                t, v, w = torch.from_numpy(y).cuda().float().split(1, 1)
                optim.zero_grad(set_to_none=True)
                p = model(inp)
                loss = objective(logits, p, t, v, w*args.weak)
                if args.near:
                    loss = loss + args.near*neighborhood_loss(p, t, v, w)
                if args.coverage:
                    loss = loss + args.coverage*tolerant_loss(p, t, v, w)
                if not torch.isfinite(loss):
                    raise ValueError("Nonfinite DS loss")
                loss.backward()
                torch.nn.utils.clip_grad_norm_(params, 5., error_if_nonfinite=True)
                optim.step()
                logits.clear()
                losses.append(float(loss.detach()))
            history.append(float(np.mean(losses)))
            print("epoch", epoch, "mean", round(history[-1], 6), "elapsed", round(monotonic()-now, 1), flush=True)
            if epoch in args.keep:
                ckpt = dict(format="cu-real-stage/v1", epoch=epoch, config=state, decoder=snapshot(model),
                            loss=history, lineage=merge(train_ids, model.split_lineage), development=dev)
                torch.save(ckpt, out/f"epoch-{epoch}.pt")
    finally:
        for h in hooks:
            h.remove()
    json_write(out/"training.json", dict(**state, loss=history, keep=args.keep))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--staging", type=Path, required=True)
    p.add_argument("--seed", type=int, default=20261201)
    p.add_argument("--lr", type=float, default=.00007)
    p.add_argument("--weak", type=float, default=1.5)
    p.add_argument("--near", type=float, default=1.5)
    p.add_argument("--coverage", type=float, default=0.)
    p.add_argument("--degrade", action="store_true")
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument("--control", action="store_true")
    p.add_argument("--exclude", nargs="*", default=[])
    p.add_argument("--keep", nargs="+", type=int, default=[1, 4, 8, 12, 18, 24])
    args = p.parse_args()
    if not (0 < args.lr < .1 and min(args.keep) >= 1 and max(args.keep) <= 100 and 1 <= args.repeat <= 5
            and all(0 <= q <= 10 for q in (args.weak, args.near, args.coverage))):
        p.error("Invalid setting")
    run(args)
