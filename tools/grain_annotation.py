"""GPU assistance and transfer learning for the manual Cu annotation workspace."""
import argparse
import hashlib
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

# The executable writes these bundled modules into a fresh private work directory.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import numpy as np
from PIL import Image
import torch
from grain_nn import (COMPANY_SELECTION, calibrated_centerlines, read_gray, labeled_region, label_boundaries,
                      optional_mask, run_rust, save_checkpoint, selection_rank)
from grain_finetune_s4 import TUNABLE, objective, patch, restore
from grain_zpr19 import GrainBoundaryDS, averaged_scores, checkpoint_hash, load_model, network_scores


R3_FORMAT = "grain-r3-384-cnn/v1"
ARCHITECTURES = {"ds": "GrainBoundaryDS", "convnext": "arch192:convnext-unet"}
PREPROCESSING = "runner-contrast/u8-div255-edge-pad32-tile1024-halo128-d4-mean/v1"
THRESHOLD_POLICY = "roi-p95-calibrated-centerlines/v1"
R3_DS_SHA256 = "8fd592b7127aec6eb057455bf4aad46b26ccfa147d7171175f87704993e8db9f"
# SHA-256 over sorted (name + NUL, native tensor bytes) of all immutable Phase 6 DS layers.
R3_DS_FROZEN_SHA256 = "3407ce9add7f048cfd844657cfb37d5eb7d84f9d4bbc9b650177be6564319d73"


def is_sha256(value):
    return isinstance(value, str) and len(value) == 64 and all(c in "0123456789abcdef" for c in value)


def ds_pair_compatible(model, state, digest):
    if digest == R3_DS_SHA256:
        return True
    parent = state.get("starting_checkpoint_sha256")
    if (model.development_identity_sha256 is None or not is_sha256(parent) or
            state.get("r3_pair_root_sha256", parent) != R3_DS_SHA256):
        return False
    # Confirm the inherited weights as well as the declared lineage; only the company decoder can differ.
    frozen = hashlib.sha256()
    for name, tensor in sorted(model.state_dict().items()):
        if name.partition(".")[0] not in TUNABLE:
            frozen.update(name.encode("ascii") + b"\0")
            frozen.update(memoryview(tensor.detach().contiguous().numpy()).cast("B"))
    return frozen.hexdigest() == R3_DS_FROZEN_SHA256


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


@torch.inference_mode()
def boundary_scores(model, gray):
    """Native R3 probability on an entire runner contrast field, before any ROI or cutoff."""
    if gray.ndim != 2 or gray.dtype != np.uint8 or not gray.size:
        raise ValueError("Expected a nonempty 2D uint8 runner contrast field")
    model.eval()
    with torch.backends.cudnn.flags(benchmark=False, deterministic=True, enabled=True,
                                    allow_tf32=torch.backends.cudnn.allow_tf32):
        scores = averaged_scores(model, gray)
    if (scores.shape != gray.shape or scores.dtype != np.float32 or
            not np.isfinite(scores).all() or scores.min() < 0 or scores.max() > 1):
        raise ValueError("CNN 경계 점수를 계산할 수 없습니다.")
    return scores


def r3_scores(checkpoint, contrast, device):
    """Load a DS or ConvNeXt checkpoint and return its native, unthresholded field probabilities."""
    model, _ = trained_model(checkpoint, device)
    return boundary_scores(model, contrast)


def boundary_mask(model, gray, roi, threshold):
    return calibrated_centerlines(boundary_scores(model, gray), roi, threshold)


def trained_model(path, device, *, fingerprint=False):
    if path is None:
        raise ValueError("학습한 .pt 파일을 선택하세요.")
    with Path(path).open("rb") as stream:
        state = torch.load(stream, weights_only=True, map_location="cpu")
        r3_ds = isinstance(state, dict) and state.get("format") == R3_FORMAT and state.get("arch") == "ds"
        digest = None
        if fingerprint or r3_ds:
            stream.seek(0)
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if not isinstance(state, dict) or "state_dict" not in state:
        raise ValueError("DS 또는 ConvNeXt의 전체 체크포인트가 필요합니다.")
    architecture = state.get("architecture")
    if architecture not in ARCHITECTURES.values():
        raise ValueError(f"지원하지 않는 체크포인트 구조입니다: {architecture}")
    r3 = state.get("format") == R3_FORMAT
    if "format" in state and not r3:
        raise ValueError("지원하지 않는 체크포인트 형식입니다.")
    if r3 and (ARCHITECTURES.get(state.get("arch")) != architecture or state.get("input") != "runner-contrast"):
        raise ValueError("R3 체크포인트의 구조 또는 입력 영상 정보가 일치하지 않습니다.")
    if (state.get("preprocessing", PREPROCESSING) != PREPROCESSING or
            state.get("threshold_policy", THRESHOLD_POLICY) != THRESHOLD_POLICY):
        raise ValueError("지원하지 않는 경계 전처리 또는 문턱 보정 방식입니다.")
    if architecture == ARCHITECTURES["ds"]:
        model = GrainBoundaryDS()
    else:
        from label192.arch192 import EncoderUNet
        model = EncoderUNet("convnext_tiny", pretrained=False)
    model.load_state_dict(state["state_dict"], strict=True)
    model.starting_checkpoint_sha256 = digest
    identities = state.get("development_identity_sha256")
    if identities is not None:
        if not isinstance(identities, dict) or set(identities) != {"dies", "originals"}:
            raise ValueError("Invalid company development identity metadata")
        for items in identities.values():
            if not isinstance(items, list) or not items or not all(is_sha256(s) for s in items):
                raise ValueError("Invalid company development SHA-256 list")
    model.development_identity_sha256 = identities
    model.pair_compatible = r3_ds and ds_pair_compatible(model, state, digest)
    threshold = float(state.get("threshold", state.get("starting_threshold", 0.50 if r3 else 0.65)))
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


def train(args, rows, base, head, *, starting=None, existing=None, validate_epoch=None):
    with TemporaryDirectory(prefix="ds-patches-", dir=args.run) as directory:
        samples = prepare_patches(args, rows, Path(directory))
        model, threshold = starting if starting is not None else starting_model(base, head)
        return train_patches(args, samples, model, threshold, existing, validate_epoch)


def train_patches(args, samples, model, threshold, existing=None, validate_epoch=None):
    torch.manual_seed(args.seed)
    torch.backends.cudnn.deterministic = True
    torch.backends.cudnn.benchmark = False
    rng = np.random.default_rng(args.seed)
    # A separate stream keeps the company patch draws identical with or without existing data.
    existing_rng = np.random.default_rng(args.seed + 1)
    existing_order = np.empty(0, dtype=np.int64)
    arch = "ds" if isinstance(model, GrainBoundaryDS) else "convnext"
    tunable = (TUNABLE if arch == "ds" else
               ("up2", "up1", "up0", "sideout3", "sideout2", "final_conv"))
    device = next(model.parameters()).device
    model.eval().requires_grad_(False)
    for name in tunable:
        getattr(model, name).requires_grad_(True)
    optimizer = torch.optim.AdamW([p for p in model.parameters() if p.requires_grad], lr=.00025)
    logits = {}
    def capture(name):
        def save(_, inputs, output):
            if torch.is_grad_enabled():
                logits[name] = output
        return save
    hooks = [getattr(model,n).register_forward_hook(capture(n)) for n in ("final_conv","sideout2","sideout3")]
    history = []
    validation_history = []
    best_weights = None
    best_rank = None
    best_epoch = None
    best_threshold = threshold
    batch_size = min(4,args.batch)
    try:
        for epoch in range(args.epochs):
            for name in tunable:
                getattr(model, name).train()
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
                x, target, valid, weak = torch.from_numpy(batch).to(device,dtype=torch.float32).split(1,dim=1)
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
            print(f"{ARCHITECTURES[arch]} epoch {epoch+1}/{args.epochs} loss {history[-1]:.4f}",flush=True)
            if validate_epoch is not None:
                with torch.inference_mode():
                    selected, metrics = validate_epoch(model.eval())
                if metrics["final_f1"] is None or not np.isfinite(metrics["final_f1"]):
                    raise ValueError("검증용(tune) grain 라벨에서 최종 경계 F1을 계산할 수 없습니다.")
                validation_history.append({"epoch": epoch+1, "threshold": selected, **metrics,
                                           "selection_criterion": COMPANY_SELECTION})
                rank = selection_rank(metrics)
                if best_rank is None or rank > best_rank:
                    best_rank, best_threshold, best_epoch = rank, selected, epoch+1
                    # All other modules stay frozen in eval mode, including their running statistics.
                    best_weights = {key: value.detach().cpu().clone() for key, value in model.state_dict().items()
                                    if key.partition(".")[0] in tunable}
                print(f"tune count/ECD error {metrics['mean_count_size_error']} · "
                      f"cutoff {selected:g} · best epoch {best_epoch}", flush=True)
    finally:
        for hook in hooks:
            hook.remove()
    if best_weights is not None:
        model.load_state_dict({**model.state_dict(), **best_weights}, strict=True)
    checkpoint = {
        "format": R3_FORMAT, "architecture": ARCHITECTURES[arch], "arch": arch, "input": "runner-contrast",
        "preprocessing": PREPROCESSING, "threshold_policy": THRESHOLD_POLICY, "state_dict": model.state_dict(),
        "loss": history, "epochs": args.epochs, "epoch": best_epoch or args.epochs, "seed": args.seed,
        "best_epoch": best_epoch, "validation_history": validation_history,
        "selection_criterion": COMPANY_SELECTION if best_epoch is not None else None,
        "development_identity_sha256": getattr(model, "development_identity_sha256", None),
        "r3_pair_root_sha256": R3_DS_SHA256 if getattr(model, "pair_compatible", False) else None,
        "threshold": best_threshold, "starting_threshold": threshold,
        "starting_checkpoint_sha256": getattr(model, "starting_checkpoint_sha256", None),
    }
    save_checkpoint(torch, checkpoint, args.run/"unet.pt")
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
        model, threshold = trained_model(a.checkpoint, "cpu", fingerprint=True)
        (a.work / "sha256.txt").write_text(model.starting_checkpoint_sha256, encoding="ascii")
        (a.work / "pair_compatible.txt").write_text("1" if model.pair_compatible else "0", encoding="ascii")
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
