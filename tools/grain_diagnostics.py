"""로컬 환경 진단과 GPU 추론 시작점. 자동 진단은 영상을 읽지 않는다."""
import argparse
import hashlib
import importlib
import io
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

PACKAGES = {
    "numpy": "numpy", "scipy": "scipy", "skimage": "scikit-image",
    "PIL": "Pillow", "cv2": "opencv-python-headless", "torch": "torch",
}


def inspect_packages():
    modules, problems = {}, []
    for name, distribution in PACKAGES.items():
        try:
            modules[name] = importlib.import_module(name)
        except Exception as error:
            problems.append(f"{distribution} ({type(error).__name__})")
    if problems:
        raise RuntimeError("불러올 수 없는 패키지 " + ", ".join(problems)
                           + " · 전용 환경의 requirements-cu128.txt를 확인하세요.")
    return modules


def check_cuda(torch):
    if not torch.cuda.is_available():
        raise RuntimeError("CUDA를 사용할 수 없습니다. NVIDIA 드라이버와 CUDA용 PyTorch를 확인하세요.")
    x = torch.arange(8, dtype=torch.float32, device="cuda")
    if x.dot(x).item() != 140:
        raise RuntimeError("GPU 계산 결과가 올바르지 않습니다.")
    return f"{torch.cuda.get_device_name(0)} · CUDA {torch.version.cuda} · PyTorch {torch.__version__}"


def check_weights(path, expected):
    if not path.is_file():
        raise FileNotFoundError(f"{path.parent.name} 폴더에 {path.name} 파일이 필요합니다.")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"{path.name} SHA-256 불일치 · 배포 가중치를 복원하세요.")


def run_inference(script, arguments):
    """실행 파일에 내장된 두 모듈만 허용한다. CUDA가 없으면 모델을 열기 전에 중단한다."""
    import runpy
    import torch

    base = Path(__file__).resolve().parent
    target = Path(script).resolve()
    if target not in (base / "grain_annotation.py", base / "r3_pair" / "detect.py"):
        raise ValueError("내장된 추론 모듈을 확인하세요.")
    check_cuda(torch)
    sys.argv = [str(target), *arguments]
    runpy.run_path(str(target), run_name="__main__")


def smoke_test(runner, checkpoint):
    device = "cuda"
    import numpy as np
    from PIL import Image
    from grain_annotation import boundary_scores, trained_model
    from r3_pair import segment

    with TemporaryDirectory(dir=Path(__file__).resolve().parent) as folder:
        work = Path(folder)
        source = work / "input"
        source.mkdir()
        y, x = np.indices((96, 128))
        raw = (40 + ((x // 18 + 3 * (y // 24)) % 5) * 40).astype(np.uint8)
        roi = (x >= 4) & (x < 124) & (y >= 4) & (y < 92)
        Image.fromarray(raw).save(source / "image.pgm")
        Image.fromarray(roi.astype(np.uint8) * 255).save(source / "roi.pgm")
        (source / "sample.json").write_text('{"px_w_nm":8,"px_h_nm":8}', encoding="utf-8")
        dest = work / "prep"
        subprocess.run([runner, "prepare", source, dest], check=True, timeout=30,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        # Pillow can keep a file-backed PGM mapping alive after exiting its context on Windows.
        with Image.open(io.BytesIO((dest / "contrast.pgm").read_bytes())) as image:
            contrast = np.array(image)
        model, _ = trained_model(checkpoint, device, fingerprint=True)
        if not model.pair_compatible or next(model.parameters()).device.type != device:
            raise RuntimeError("R3 DS 모델과 연산 장치를 확인하세요.")
        trace = {}
        links = getattr(model, "grain_links", None)
        labels = segment(boundary_scores(model, contrast), raw, roi, links=links, contrast=contrast, trace=trace)
        if getattr(links, "cu_profile", None) is not None and trace["route"] not in ("cu_microscope", "cu_affinities"):
            raise RuntimeError("최종 모델 추론 경로를 확인하세요.")
        if labels.dtype != np.uint32 or not np.array_equal(labels != 0, roi):
            raise RuntimeError("R3 결과와 입력 ROI가 일치하지 않습니다.")
        return f"{device.upper()} · 128 × 96 합성 영상 · 영역 {np.unique(labels[roi]).size}개 · {trace['route']}"


def diagnose(runner, model_dir, full=False, *, final_sha256=None):
    checks = []
    optional_missing = []

    def record(name, ok, detail):
        checks.append({"name": name, "ok": ok, "detail": str(detail)[:400]})

    def attempt(name, fn):
        try:
            detail = fn()
        except Exception as exc:
            record(name, False, str(exc) or type(exc).__name__)
            return False
        record(name, True, detail)
        return True

    current = sys.version_info >= (3, 11)
    record("Python", current, (sys.version.split()[0] + " · " + sys.executable) if current
           else "Python 3.11 이상이 필요합니다. 전용 환경은 3.12를 사용합니다.")
    record("전처리", runner.is_file(), runner.name if runner.is_file() else f"{runner.name} 파일을 실행 파일 옆에 두세요.")
    if current:
        try:
            modules = inspect_packages()
            record("필수 패키지", True, " · ".join(f"{v} {modules[k].__version__}" for k, v in PACKAGES.items()))
        except Exception as exc:
            record("필수 패키지", False, exc)
        else:
            torch = modules["torch"]
            gpu = attempt("GPU 연산", lambda: check_cuda(torch))
            checkpoint = model_dir / "checkpoints" / "r3-ds384.pt"

            def pair():
                from grain_annotation import R3_DS_SHA256
                from r3_pair import default_model
                config = default_model()
                if config["cnn"]["phase6_checkpoint_sha256"] != R3_DS_SHA256 or config["pair_threshold"] != 0.4:
                    raise RuntimeError("영역 쌍 병합 설정과 배포 모델을 확인하세요.")
                check_weights(checkpoint, R3_DS_SHA256)
                return "r3-ds384.pt · SHA-256 일치 · 병합 문턱 0.4"

            ready = attempt("R3 가중치", pair)
            # R3 전용 배포본은 선택 모델이 없다. 설치 흔적이 있는 파일은 반드시 검사한다.
            if final_sha256 and not (model_dir.parent / "cu-0.4.33").exists():
                optional_missing.append("0.4.33 최종 학습 모델")
            elif final_sha256:
                final = model_dir.parent/"cu-0.4.33"/"cu-grain-0.4.33-final.pt"
                def verify_final():
                    check_weights(final, final_sha256)
                    return f"{final.name} · SHA-256 {final_sha256[:12]} 일치"
                usable = attempt("0.4.33 최종 학습 모델", verify_final)
                if usable and full and gpu and runner.is_file():
                    attempt("최종 모델 추론", lambda: smoke_test(runner, final))
            if full:
                if ready and gpu and runner.is_file():
                    attempt("R3 추론과 병합", lambda: smoke_test(runner, checkpoint))
                if not any((model_dir / f).exists() for f in ("DS.pt", "best-head.pt")):
                    optional_missing.append("기본 DS")
                elif gpu:
                    def legacy():
                        from grain_annotation import starting_model
                        from grain_zpr19 import network_scores
                        import numpy as np
                        model, threshold = starting_model(model_dir / "DS.pt", model_dir / "best-head.pt")
                        if not np.isfinite(network_scores(model, np.zeros((32, 32), np.uint8))).all():
                            raise RuntimeError("기본 DS GPU 추론에 실패했습니다.")
                        return f"DS.pt + best-head.pt · 문턱 {threshold}"
                    attempt("기본 DS", legacy)
    return {"state": "ready" if all(x["ok"] for x in checks) else "error", "checks": checks,
            "optional_missing": optional_missing}


if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    if sys.argv[1:2] == ["--inference"]:
        run_inference(sys.argv[2], sys.argv[3:])
        sys.exit(0)
    parser = argparse.ArgumentParser()
    parser.add_argument("--runner", required=True, type=Path)
    parser.add_argument("--model-dir", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--final-sha256")
    args = parser.parse_args()
    result = diagnose(args.runner, args.model_dir, args.full, final_sha256=args.final_sha256)
    args.output.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")
