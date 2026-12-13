"""Continue the 0.4.32 affinity head on fixed synthetic training fields.

This command never consumes real evaluation masks. The encoder is not updated.
The development score uses unmodified grain_nn, including the size and ECD terms.
"""
import argparse
import hashlib
from pathlib import Path
import sys
from time import monotonic
import zipfile

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import grain_nn as nn
from grain_links import GrainLinks, LinkAverage, link_loss, link_scores, refine_regions

DEVELOPMENT_SHA = "e8ba8b3e964d21e0abd11e0f358a60af98d01d8fff64ee79018d870e51ec5b08"
PARENTS = {
    20261201: "fd6cc419a14f2dd04e91fc20e4b40df19d92032f5fbd1b0653cda0f69859de48",
    20261202: "925b42683ef1d20cc790d53a7ef81d428c846a130a7b132e62dcc6c3b298c9a1",
    20261203: "2946e1d28c108840f13a0983684042588b8f6435dc25908d63e532d35a08de51",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def data(path):
    """Only extract a byte-for-byte match of the original public development ZIP."""
    source = path/"expanded.zip"
    root = path/"expanded"
    if digest(source) != DEVELOPMENT_SHA:
        raise ValueError("Check 0.4.32 expanded.zip")
    with zipfile.ZipFile(source) as z:
        if not root.exists():
            z.extractall(root)
        else:
            for name in z.namelist():
                if (root/name).read_bytes() != z.read(name):
                    raise ValueError(f"Modified development file {name}")
    rows = nn.json_read(root/"manifest.json")["samples"]
    expected = [("train", i) for i in range(640000, 640720)] + [("tune", i) for i in range(740000, 740018)]
    for r, (role, seed) in zip(rows, expected, strict=True):
        if r["split"] != role or r["id"] != f"synthetic-{seed}":
            raise ValueError("Invalid development assignment")
        r["path"] = root/r["dir"]
    return rows[:720], rows[720:]


def prepare(rows):
    """Store one complete field per item. No duplication by number of patch centres."""
    items = []
    for row in rows:
        if row["split"] != "train":
            raise ValueError("Training fields only")
        _, valid, ids = nn.labeled_region(row)
        raw = nn.read_gray(row["path"]/"image.pgm")
        weak = nn.optional_mask(row["path"]/"weak.pgm", raw.shape) & nn.label_boundaries(ids) & valid
        totals = np.bincount(ids[valid].astype(np.int64), minlength=int(ids.max())+1)
        inv = (1./np.maximum(totals, 1)).astype("f")[ids]
        items.append(np.stack([raw, ids, valid, inv, weak]).astype("f"))
    return np.stack(items)


def collect(rows):
    lim = nn.tune_size_limits(rows)
    for r in rows:
        if r["split"] != "tune":
            raise ValueError("Tune fields only")
        roi, valid, truth = nn.labeled_region(r)
        r.update(roi=roi, valid=valid, truth=truth, limits=lim, raw=nn.read_gray(r["path"]/"image.pgm"),
                 weak=nn.optional_mask(r["path"]/"weak.pgm", roi.shape), area=nn.pixel_area_nm2(r))
    return rows


def assess(row, pred):
    o = nn.grain_overlap(pred, row["truth"], row["valid"])
    m = nn.region_metrics(pred, row["truth"], row["valid"], row["area"], weak=row["weak"], overlap=o)
    m["final_f1"] = m["boundary_f1_2px"]
    m["size_recall"] = nn.size_counts(o, row["area"], row["limits"])
    return dict(id=row["id"], die=row["die"], metrics=m)


def criteria(metrics, prior):
    return [metrics["final_f1"] > .9, metrics["final_weak_recall"] > prior["final_weak_recall"],
            *(metrics["size_recall"][k] < prior["size_recall"][k]
              for k in ("merge_excess_rate", "split_excess_rate"))]


def key(metrics, prior):
    return (sum(criteria(metrics, prior)), *nn.selection_rank(metrics))


def show(label, summary):
    s = summary["size_recall"]
    print(label, *(round(v, 5) for v in (summary["selection_loss"], summary["final_f1"],
          summary["final_weak_recall"], s["merge_excess_rate"], s["split_excess_rate"],
          summary["instance_f1_50"], s["small"]["recall"], summary["mean_count_size_error"])), flush=True)


def train(args):
    now = monotonic()
    dest = args.output
    dest.mkdir(parents=True, exist_ok=False)
    torch.manual_seed(args.seed)
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    rng = np.random.default_rng(args.seed)
    start = args.previous/"models"/f"r3-0.4.32-720-public-{args.seed}.pt"
    parent = digest(start)
    if parent != PARENTS[args.seed]:
        raise ValueError("Check the 0.4.32 parent checkpoint")
    weights = torch.load(start, map_location="cpu", weights_only=True)
    training, tune = data(args.previous)
    tune = collect(tune)
    prior = nn.selection_metrics(weights["validation"]["methods"]["trained"])
    show("parent", prior)
    net = GrainLinks()
    net.load_state_dict({k.removeprefix("grain_links."): v for k, v in weights["state_dict"].items()
                         if k.startswith("grain_links.")})
    del weights
    net.cuda().train()
    smooth = LinkAverage(net)
    optim = torch.optim.AdamW(net.parameters(), lr=args.lr)
    timer = torch.optim.lr_scheduler.CosineAnnealingLR(optim, T_max=args.epochs, eta_min=args.lr*.08)
    samples = prepare(training)
    rows, best, winner = [], None, None

    def evaluate(epoch, loss):
        nonlocal best, winner
        fields = []
        model = smooth.model
        for row in tune:
            scores = link_scores(model, row["raw"])
            pred = refine_regions(row["roi"].astype(np.uint32), scores)
            fields.append(assess(row, pred))
        stats = nn.selection_metrics(nn.summarize(fields))
        row = dict(epoch=epoch, loss=loss, summary=stats, checks=criteria(stats, prior))
        nn.json_write(dest/f"tune-{epoch}.json", dict(**row, fields=fields))
        rows.append(row)
        state = dict(epoch=epoch, links=model.state_dict(), seed=args.seed, parent=parent, dev=DEVELOPMENT_SHA)
        torch.save(state, dest/f"links-{epoch}.pt")
        if epoch and stats["selection_loss"] is not None and (best is None or key(stats, prior) > key(best, prior)):
            best, winner = stats, epoch
        show(f"{round(monotonic()-now)}s ep {epoch} best {winner}", stats)
        nn.json_write(dest/"selection.json", dict(seed=args.seed, lr=args.lr, epochs=args.epochs, batch=args.batch,
                      weak=args.weak, prior=prior, seed_model=parent, winner=winner, rows=rows))

    print("seconds epoch best loss F1 weak merge split grain small error")
    evaluate(0, None)
    for epoch in range(1, args.epochs+1):
        losses = []
        order = rng.permutation(len(samples))
        for start in range(0, len(order), args.batch):
            ids = order[start:start+args.batch]
            batch = np.stack([samples[j, :, ::rng.choice([-1, 1]), ::rng.choice([-1, 1])] for j in ids])
            raw, labels, valid, density, weak = torch.from_numpy(batch).cuda().split(1, 1)
            optim.zero_grad(set_to_none=True)
            with torch.autocast("cuda", dtype=torch.bfloat16):
                loss = link_loss(net, raw, labels, valid, density, weak*args.weak)
            if not torch.isfinite(loss):
                raise ValueError("Nonfinite affinity loss")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(net.parameters(), 5., error_if_nonfinite=True)
            optim.step()
            smooth.add(net)
            losses.append(float(loss.detach()))
        timer.step()
        evaluate(epoch, float(np.mean(losses)))
    if winner is None:
        raise ValueError("No candidate with complete development measurements")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--previous", type=Path, default=Path("target/verification-0.4.32"))
    p.add_argument("--seed", type=int, choices=list(PARENTS), default=20261201)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--epochs", type=int, default=20)
    p.add_argument("--batch", type=int, default=4)
    p.add_argument("--lr", type=float, default=.00045)
    p.add_argument("--weak", type=float, default=1.)
    args = p.parse_args()
    if not (1 <= args.epochs <= 200 and 2 <= args.batch <= 16 and 0 < args.lr < .1 and 0 <= args.weak <= 5):
        p.error("Invalid training configuration")
    train(args)
