"""Analyzer worker of the R3 DS + region-pair merge method (accepted Phase 6 candidate, stop 0.4).

The analyzer writes grain_annotation.py and the modules it imports into a private folder, r3_pair/ beside them, and
runs
  python -E -P -X utf8 -u r3_pair/detect.py --work DIR --checkpoint FILE [--pair-threshold 0.4]
DIR holds three inputs of one width and height, row-major:
  image.pgm      original 8-bit input image (binary P5), read by the pair features
  contrast.pgm   S3 runner contrast of that image (binary P5), the CNN input
  roi.raw        uint8 analysis ROI, nonzero inside (width x height bytes)
and receives
  regions.u32le  uint32 little-endian grain ids, 0 outside the ROI (width x height values)
The checkpoint is opened once with grain_annotation.trained_model(fingerprint=True). Its pair_compatible flag (the
Phase 6 DS weights or a DS checkpoint trained on from them) is required here as well as in the analyzer's preflight,
so a standalone run refuses other weights too. The CNN reads contrast.pgm as given. A model with
multi-distance refinement can reuse this input with its reference decoder on unfamiliar fields.
"""
import argparse
import json
import sys
from pathlib import Path

# python -P does not put the script folder on sys.path; the bundled modules sit one level up.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import numpy as np  # noqa: E402
from PIL import Image  # noqa: E402
import torch  # noqa: E402
from grain_annotation import boundary_scores, trained_model  # noqa: E402
from r3_pair import default_model, segment  # noqa: E402


def read_u8(path):
    with Image.open(path) as image:
        if image.mode != "L":
            raise ValueError(f"{path.name}: 8비트 흑백 PGM이 필요합니다.")
        return np.array(image)


def main():
    p = argparse.ArgumentParser(description="R3 DS U-Net + region-pair merge grain map")
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--checkpoint", type=Path, required=True)
    p.add_argument("--pair-threshold", type=float)
    a = p.parse_args()
    model = default_model()
    if a.pair_threshold is not None and a.pair_threshold != model["pair_threshold"]:
        p.error(f"영역 쌍 병합 문턱은 Phase 6에서 고정한 {model['pair_threshold']}만 쓸 수 있습니다.")
    image = read_u8(a.work / "image.pgm")
    contrast = read_u8(a.work / "contrast.pgm")
    roi = np.fromfile(a.work / "roi.raw", dtype=np.uint8)
    if image.shape != contrast.shape or roi.size != contrast.size:
        raise ValueError("image.pgm, contrast.pgm, roi.raw의 크기가 서로 다릅니다.")
    device = "cuda" if torch.cuda.is_available() else "cpu"
    cnn, _ = trained_model(a.checkpoint, device, fingerprint=True)
    if getattr(cnn, "pair_compatible", None) is not True:
        raise ValueError("영역 쌍 병합에는 R3 DS 배포 가중치 또는 그 모델에서 이어 학습한 DS 체크포인트가 필요합니다.")
    links = getattr(cnn, "grain_links", None)
    trace = {}
    labels = segment(boundary_scores(cnn, contrast), image, roi.reshape(contrast.shape),
                     links=links, contrast=contrast, trace=trace)
    if links is not None:
        print({"cu_microscope": "0.4.33 실제 Cu 현미경 영상으로 학습한 경계 모델을 사용했습니다.",
               "cu_affinities": "0.4.33 다중 거리 인접 화소 모델로 결정립을 분리했습니다.",
               "multiscale": "네 거리의 가로·세로 경계로 소형 결정립을 보정했습니다.",
               "reference_texture": "훈련 영상의 밝기 변화 범위를 벗어나 시작 R3를 사용했습니다.",
               "reference_fragmentation": "과분할 위험이 커 시작 R3를 사용했습니다.",
               "standard": "R3 기본 구분을 유지했습니다."}[trace["route"]], flush=True)
    out = a.work / "regions.u32le"
    pending = out.with_suffix(".partial")
    labels.astype("<u4").tofile(pending)
    pending.replace(out)
    digest = cnn.starting_checkpoint_sha256
    origin = ("Phase 6 가중치" if digest == model["cnn"]["phase6_checkpoint_sha256"]
              else "Phase 6 DS에서 이어 학습한 가중치(Phase 6 검증 범위 밖)")
    (a.work/"inference.json").write_text(json.dumps(dict(**trace, sha256=digest, device=device)), encoding="utf8")
    if getattr(links, "cu_profile", None) is not None:
        print(f"Cu grain 0.4.33 · {device} · {digest[:12]}", flush=True)
    else:
        print(f"R3 DS + 영역 쌍 병합 {model['pair_threshold']} · {device} · {origin} {digest[:12]}", flush=True)


if __name__ == "__main__":
    main()
