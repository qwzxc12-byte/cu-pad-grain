"""Assemble the selected Cu 0.4.33 checkpoint. This command never reads test images."""
import argparse
from pathlib import Path
import sys
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_annotation import trained_model, R3_DS_SHA256
from grain_cu import FORMAT, POLICY, validate_profile
from cu_affinity import load_cost
from grain_nn import json_read, json_write
from train_cu_decoder import R3, ADD_SHA
from train_cu_links import PARENTS, DEVELOPMENT_SHA, digest
from grain_finetune_s4 import restore
from grain_splits import merge

BASE = Path("target/verification-0.4.32")
WORK = Path("target/runtime/study33")
NAME = "cu-grain-0.4.33-final.pt"


def freeze(work, previous, dest, seed):
    suffix = "" if seed == 20261201 else str(seed % 10)
    folder = "linksB" + suffix
    sel = json_read(work/folder/"selection.json")
    parent = previous/"models"/f"r3-0.4.32-720-public-{seed}.pt"
    head = work/folder/f"links-{sel['winner']}.pt"
    weights = work/"synth-fit"/folder/"parameters.json"
    real = work/("real-smooth"+suffix)/"epoch-24.pt"
    contour = work/("contour"+suffix)/"epoch-48.pt"
    gate = work/"gate-final.json"
    files = {str(p): digest(p) for p in [R3, parent, head, weights, real, contour, gate]}
    if files[str(parent)] != PARENTS[seed] or files[str(R3)] != R3_DS_SHA256:
        raise ValueError("Unexpected base")
    if (work/"synth"/folder/"head.sha").read_text() != files[str(head)]:
        raise ValueError("Wrong contact training parent")
    if any(path.exists() for path in [dest, dest.with_suffix(".json")]):
        raise FileExistsError(dest)
    start, _ = trained_model(R3, "cpu")
    old, decoder, link, local = (torch.load(p, weights_only=True, map_location="cpu")
                                  for p in (parent, real, head, contour))
    cfg = decoder["config"]
    if not (sel["seed"] == link["seed"] == local["seed"] == cfg["seed"] == seed
            and sel["winner"] == link["epoch"] and link["dev"] == DEVELOPMENT_SHA
            and link["parent"] == files[str(parent)] and cfg["base"] == R3_DS_SHA256
            and local["epoch"] == 48 and decoder["epoch"] == 24 and not local["control"]
            and cfg["additional_archive"] == local["source"] == ADD_SHA and cfg["training_tiles"] == 136):
        raise ValueError("Unexpected public development run")
    restore(start, decoder["decoder"])
    sd = start.state_dict()
    sd.update({"grain_links."+k: v for k,v in link["links"].items()})
    cost = json_read(weights)
    load_cost(cost)
    profile = validate_profile(json_read(gate)["profile"])
    identity = {k:sorted(set(old["development_identity_sha256"][k]) | set(v))
                for k,v in decoder["development"].items()}
    lineage = merge(old["split_lineage"], decoder["lineage"])
    state = {k:old[k] for k in ("architecture","arch","input","preprocessing","threshold_policy",
                               "pair_threshold","threshold","starting_threshold","r3_pair_root_sha256")}
    selection = dict(components=files, real=cfg, contour_epoch=48, decoder_epoch=24, links_epoch=link["epoch"],
                     blend=[.55,.45], affinity="variant-B2", seed=seed)
    state.update(format=FORMAT, state_dict=sd, pair_refinement=POLICY, cu_contour=local["weights"],
                 cu_profile=profile, cu_cost=cost, cu_selection=selection, seed=seed,
                 split_lineage=lineage, development_identity_sha256=identity,
                 starting_checkpoint_sha256=R3_DS_SHA256)
    dest.parent.mkdir(parents=True,exist_ok=True)
    part = dest.with_suffix(".partial")
    with part.open("xb") as stream:
        torch.save(state, stream)
    model, _ = trained_model(part, "cpu", fingerprint=True)
    if not model.pair_compatible:
        raise ValueError("Frozen R3 layers or lineage invalid")
    part.rename(dest)
    json_write(dest.with_suffix(".json"), dict(name=dest.name, sha256=digest(dest), **selection))
    print(dest, digest(dest), flush=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--work", type=Path, default=WORK)
    cli.add_argument("--previous", type=Path, default=BASE)
    cli.add_argument("--seed", type=int, choices=list(PARENTS), default=20261201)
    cli.add_argument("--dest", type=Path, required=True)
    args = cli.parse_args()
    freeze(args.work, args.previous, args.dest, args.seed)
