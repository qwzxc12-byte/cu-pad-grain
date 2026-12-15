"""공개 Windows 앱을 고정 목록으로 묶는다. 설치 환경·훈련 자료·개인 모델을 탐색하지 않는다."""
import argparse
import hashlib
from pathlib import Path
import shutil
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
VERSION = tomllib.loads((ROOT / "crates/pg_app/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
R3 = "cu-ds-model/checkpoints/r3-ds384.pt"
# 공개 v0.4.27의 r3-ds384.pt와 같은 파일만 허용한다.
R3_SHA = "8fd592b7127aec6eb057455bf4aad46b26ccfa147d7171175f87704993e8db9f"


def digest(file):
    with file.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()


def manifest(hashes):
    return "".join(f"{value}  {key}\n" for key, value in hashes.items()).encode("utf-8")


def write_zip(target, files, hashes):
    with zipfile.ZipFile(target, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, source in files.items():
            info = zipfile.ZipInfo(name)
            info.compress_type = zipfile.ZIP_STORED if name == R3 else zipfile.ZIP_DEFLATED
            with source.open("rb") as src, archive.open(info, "w") as dst:
                shutil.copyfileobj(src, dst, 1024**2)
        archive.writestr(zipfile.ZipInfo("SHA256SUMS.txt"), manifest(hashes))
    with zipfile.ZipFile(target) as archive:
        if archive.namelist() != [*files, "SHA256SUMS.txt"] or archive.read("SHA256SUMS.txt") != manifest(hashes):
            raise ValueError("배포 목록 또는 지문이 달라졌습니다.")
        for name, expected in hashes.items():
            with archive.open(name) as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                    raise ValueError(f"보관 파일 지문 불일치 · {name}")


def package(output):
    app = f"cu-pad-grain-{VERSION}.exe"
    runner = f"cu-grain-preprocess-{VERSION}.exe"
    launcher = f"Cu-grain-training-{VERSION}.cmd"
    common = {
        app: DIST / app,
        runner: DIST / runner,
        launcher: DIST / launcher,
        "사용안내.md": ROOT / f"docs/{VERSION}-Windows.md",
        "tools/setup_cu_python.ps1": ROOT / "tools/setup_cu_python.ps1",
        "tools/requirements-cu128.txt": ROOT / "tools/requirements-cu128.txt",
    }
    full = {**common, R3: DIST / R3}
    main_name = f"Cu-grain-{VERSION}-windows-x64.zip"
    update_name = f"Cu-grain-{VERSION}-update-windows-x64.zip"
    sum_name = f"Cu-grain-{VERSION}-SHA256.txt"
    names = [main_name, update_name, sum_name]
    output.mkdir(exist_ok=True, parents=True)
    for name in names:
        if (output / name).exists():
            raise FileExistsError(f"기존 배포 파일을 유지합니다 · {name}")
    for name, source in full.items():
        if not source.is_file() or source.is_symlink() or not source.resolve().is_relative_to(ROOT.resolve()):
            raise ValueError(f"배포 원본 경로를 확인하세요 · {name}")
    hashes = {name: digest(source) for name, source in full.items()}
    if hashes[R3] != R3_SHA:
        raise ValueError("공개 R3 가중치와 SHA-256이 다릅니다.")
    if app not in (DIST / launcher).read_text(encoding="ascii"):
        raise ValueError("학습 실행 파일의 버전을 확인하세요.")
    with tempfile.TemporaryDirectory(dir=output) as folder:
        tmp = Path(folder)
        write_zip(tmp / main_name, full, hashes)
        write_zip(tmp / update_name, common, {k: hashes[k] for k in common})
        (tmp / sum_name).write_bytes(manifest({
            main_name: digest(tmp / main_name), update_name: digest(tmp / update_name), **hashes
        }))
        for name in names:
            with (tmp / name).open("rb") as src, (output / name).open("xb") as dst:
                shutil.copyfileobj(src, dst, 1024**2)
            print(name, digest(output / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DIST)
    package(parser.parse_args().output)
