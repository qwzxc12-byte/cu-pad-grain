"""GPU assistance and transfer learning for the manual Cu annotation workspace."""
import argparse
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

# The executable writes these bundled modules into a fresh private work directory.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import numpy as np
from PIL import Image
import torch
from grain_nn import (calibrated_centerlines, read_gray, labeled_region, label_boundaries, optional_mask, run_rust,
                      save_checkpoint)
from grain_finetune_s4 import TUNABLE, objective, patch, restore
from grain_zpr19 import GrainBoundaryDS, averaged_scores, checkpoint_hash, load_model, network_scores


def starting_model(base, head, device="cuda"):
    if device == "cuda" and not torch.cuda.is_available():
        raise RuntimeError("CUDA용 PyTorch와 GPU가 필요합니다.")
    if checkpoint_hash(head) != "eb9ef57be2e73b2775633da50be9aab625beb4e8d663f1f7f8bef6e05800cad1":
        raise ValueError("선정한 DS U-Net 보정 가중치의 지문이 다릅니다.")
    adaptation = torch.load(head, weights_only=True, map_location="cpu")
    if adaptation["base_sha256"] != checkpoint_hash(base) or adaptation["epoch"] != 6 or abs(adaptation["threshold"] - .65) > 1e-7:
        raise ValueError("DS U-Net 기본 가중치와 합성 평가에 사용한 보정 가중치를 확인하세요.")
    model = load_model(base, GrainBoundaryDS(), device=device)
    restore(model, adaptation["weights"])
    return model, float(adaptation["threshold"])


def boundary_mask(model, gray, roi, threshold):
    scores = averaged_scores(model, gray)
    if not np.isfinite(scores).all():
        raise ValueError("CNN 경계 점수를 계산할 수 없습니다.")
    return calibrated_centerlines(scores, roi, threshold)


def trained_model(path, device):
    if path is None:
        raise ValueError("학습한 .pt 파일을 선택하세요.")
    state = torch.load(path, weights_only=True, map_location="cpu")
    if not isinstance(state, dict) or state.get("architecture") != "GrainBoundaryDS" or "state_dict" not in state:
        raise ValueError("GrainBoundaryDS 형식의 전체 가중치 파일이 필요합니다.")
    model = GrainBoundaryDS()
    model.load_state_dict(state["state_dict"], strict=True)
    threshold = float(state.get("threshold", state.get("starting_threshold", 0.65)))
    if not np.isfinite(threshold) or not 0 <= threshold <= 1:
        raise ValueError("저장된 가중치의 경계 문턱을 확인하세요.")
    return model.eval().to(device), threshold


def detect(args):
    # Fix the initial weights and CUDA algorithm selection for repeated analyses.
    import os
    os.environ["CUBLAS_WORKSPACE_CONFIG"] = ":4096:8"
    torch.manual_seed(20261201)
    torch.backends.cudnn.benchmark = False
    torch.use_deterministic_algorithms(True)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    if args.detect == "ds_unet_initial":
        model = GrainBoundaryDS().eval().to(device)
    elif args.detect == "ds_checkpoint":
        model, reference = trained_model(args.checkpoint, device)
        # The UI maps sensitivity 40 to 0.65. Anchor that point to the checkpoint calibration.
        cutoff = args.threshold
        args.threshold = (reference * cutoff / 0.65 if cutoff <= 0.65 else
                          reference + (1.0 - reference) * (cutoff - 0.65) / 0.35)
    else:
        model, _ = starting_model(args.base, args.head, device)
    gray = read_gray(args.work/"contrast.pgm")
    roi = np.fromfile(args.work/"roi.raw", dtype=np.uint8).reshape(gray.shape) != 0
    boundary_mask(model, gray, roi, args.threshold).astype(np.uint8).tofile(args.work/"edges.raw")


def propose(args):
    model, threshold = starting_model(args.base, args.head)
    work = args.work
    run_rust(args.runner, "prepare", work, work/"prep")
    gray = read_gray(work/"prep"/"contrast.pgm")
    roi = read_gray(work/"roi.pgm") != 0
    mask = boundary_mask(model, gray, roi, threshold)
    Image.fromarray(mask.astype(np.uint8)*255).save(work/"edge.pgm")
    run_rust(args.runner, "score", work, work/"proposal", "mask", work/"edge.pgm")


def prepare_patches(args, rows, directory):
    samples = []
    has_boundary = False
    for index, row in enumerate(rows):
        gray = read_gray(args.run/row["id"]/"contrast.pgm")
        roi, valid, ids = labeled_region(row)
        if ids is None or gray.shape != roi.shape or not valid.any():
            raise ValueError("유효한 Cu 영역과 grain 번호 지도가 필요합니다.")
        target = label_boundaries(ids) & valid
        weak = optional_mask(row["path"]/"weak.pgm", roi.shape) & target
        has_boundary |= bool(target.any())
        pad = [(0,max(0,128-n)) for n in gray.shape]
        planes = [np.pad(gray,pad,mode="edge")] + [np.pad(v,pad) for v in (target,valid,weak)]
        paths = [directory / f"{index}-{name}.npy" for name in ("planes", "weak", "target", "valid")]
        np.save(paths[0], np.stack(planes), allow_pickle=False)
        for path, mask in zip(paths[1:], (weak, target, valid), strict=True):
            np.save(path, np.argwhere(mask).astype(np.int32), allow_pickle=False)
        samples.append(paths)
    if not has_boundary:
        raise ValueError("학습 샘플에 확인한 grain 경계가 필요합니다.")
    return samples


def sample_patch(paths, index, rng):
    planes, *centers = [np.load(path, mmap_mode="r", allow_pickle=False) for path in paths]
    # Detach the small crop so the batch does not keep full image mappings open on Windows.
    return patch((planes, centers), index, rng).copy()


def existing_batch(existing, indices, rng):
    """Stack 96 px context crops with their 32 px centre labels padded so only the centre carries loss."""
    images, labels = existing
    centre = np.pad(labels[indices], ((0, 0), (0, 0), (32, 32), (32, 32)))
    batch = np.concatenate((images[indices][:, None], centre), axis=1)
    for axis in (-1, -2):
        flip = rng.random(len(indices)) < .5
        batch[flip] = np.flip(batch[flip], axis=axis)
    return batch


def train(args, rows, base, head, *, starting=None, existing=None):
    with TemporaryDirectory(prefix="ds-patches-", dir=args.run) as directory:
        samples = prepare_patches(args, rows, Path(directory))
        model, threshold = starting if starting is not None else starting_model(base, head)
        return train_patches(args, samples, model, threshold, existing)


def train_patches(args, samples, model, threshold, existing=None):
    torch.manual_seed(args.seed)
    torch.backends.cudnn.deterministic = True
    torch.backends.cudnn.benchmark = False
    rng = np.random.default_rng(args.seed)
    # A separate stream keeps the company patch draws identical with or without existing data.
    existing_rng = np.random.default_rng(args.seed + 1)
    existing_order = np.empty(0, dtype=np.int64)
    model.eval().requires_grad_(False)
    for name in TUNABLE:
        getattr(model, name).train().requires_grad_(True)
    optimizer = torch.optim.AdamW([p for p in model.parameters() if p.requires_grad], lr=.00025)
    logits = {}
    def capture(name):
        def save(_, inputs, output):
            logits[name] = output
        return save
    hooks = [getattr(model,n).register_forward_hook(capture(n)) for n in ("final_conv","sideout2","sideout3")]
    history = []
    batch_size = min(4,args.batch)
    try:
        for epoch in range(args.epochs):
            order = rng.permutation(np.repeat(np.arange(len(samples)),8))
            batches = [(False, order[offset:offset+batch_size]) for offset in range(0,len(order),batch_size)]
            if existing is not None:
                # Each epoch adds as many existing patches as company patches and walks the whole set over epochs.
                while len(existing_order) < len(order):
                    existing_order = np.concatenate((existing_order, existing_rng.permutation(len(existing[0]))))
                picked, existing_order = existing_order[:len(order)], existing_order[len(order):]
                batches += [(True, picked[offset:offset+batch_size]) for offset in range(0,len(picked),batch_size)]
                batches = [batches[i] for i in existing_rng.permutation(len(batches))]
            losses = []
            for from_existing, indices in batches:
                batch = (existing_batch(existing, indices, existing_rng) if from_existing else
                         np.stack([sample_patch(samples[i],j,rng) for j,i in enumerate(indices)]))
                x, target, valid, weak = torch.from_numpy(batch).to("cuda",dtype=torch.float32).split(1,dim=1)
                optimizer.zero_grad(set_to_none=True)
                loss = objective(logits,model(x/255),target,valid,weak)
                if not torch.isfinite(loss):
                    raise ValueError("학습 손실이 유한하지 않습니다.")
                loss.backward()
                torch.nn.utils.clip_grad_norm_([p for p in model.parameters() if p.requires_grad],5.)
                optimizer.step()
                losses.append(loss.detach().item())
                logits.clear()
            history.append(float(np.mean(losses)))
            print(f"DS U-Net epoch {epoch+1}/{args.epochs} loss {history[-1]:.4f}",flush=True)
    finally:
        for hook in hooks:
            hook.remove()
    save_checkpoint(torch, {"architecture":"GrainBoundaryDS","state_dict":model.state_dict(),"loss":history,
                "epochs":args.epochs,"seed":args.seed,"starting_threshold":threshold},args.run/"unet.pt")
    return model.eval(), history


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--check", action="store_true")
    p.add_argument("--inspect-checkpoint", action="store_true")
    p.add_argument("--checkpoint", type=Path)
    p.add_argument("--detect", choices=("ds_unet_initial", "ds_unet_adapted", "ds_checkpoint"))
    p.add_argument("--threshold", type=float)
    for key in ("runner", "base", "head"):
        p.add_argument("--"+key, type=Path)
    a = p.parse_args()
    if a.inspect_checkpoint:
        trained_model(a.checkpoint, "cpu")
        (a.work / "sha256.txt").write_text(checkpoint_hash(a.checkpoint), encoding="ascii")
        sys.exit(0)
    if a.detect not in ("ds_unet_initial", "ds_checkpoint") and (a.base is None or a.head is None):
        p.error("기본 가중치와 합성 학습 가중치가 필요합니다.")
    if a.check:
        model, threshold = starting_model(a.base, a.head)
        scores = network_scores(model, np.zeros((32, 32), dtype=np.uint8))
        if not np.isfinite(scores).all():
            raise RuntimeError("GPU 추론 결과가 유한하지 않습니다.")
        print(f"준비 완료 · {torch.cuda.get_device_name(0)} · PyTorch {torch.__version__} · DS.pt + best-head.pt · 문턱 {threshold}")
    elif a.detect:
        if a.threshold is None or not 0 <= a.threshold <= 1:
            p.error("경계 점수 문턱은 0~1 사이여야 합니다.")
        detect(a)
    else:
        if a.runner is None:
            p.error("전처리 실행 파일이 필요합니다.")
        propose(a)
