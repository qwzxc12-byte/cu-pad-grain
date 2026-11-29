"""pg_tiff가 쓴 합성 예시 TIFF를 다른 구현(tifffile, Pillow)으로 다시 읽어 확인한다(개발용. 실행 파일에는 들어가지 않는다).

쓰는 법:
    cargo run -p pg_tiff --example write_samples -- <폴더>
    python tools/check_sample_tiff.py <폴더> [--recompress]
    cargo run --release -p pg_tiff --example bench_decode -- <폴더>

<폴더>/samples.txt 에 적힌 파일마다 본다.
- tifffile: 쪽 수, 크기, 비트 수, 색 구성, 압축, 화소가 기대값(.bin)과 같은지, ColorMap이 회색 계단(i×257)인지,
  태그 34682를 FEI 장비 정보(dict)로 읽는지와 그 값(Beam, StageT, PixelWidth, HFW, ResolutionX/Y, DatabarHeight 등).
- Pillow: 모드, 크기, 화소가 기대값과 같은지, 태그 34682의 원문이 .ini 파일과 같은지.

--recompress 를 주면 Pillow(libtiff)로 LZW·Deflate·PackBits(LZW·Deflate는 Predictor=2 판도)로 다시 저장한 파일을
<폴더>/recompressed 에 두고, 다시 읽어 화소가 같은지 본다. 이 파일들은 pg_tiff의 압축 해제를 실제 크기에서
견주고 속도를 재는 데 쓴다(bench_decode 예시).

하나라도 다르면 종료 코드 1로 끝난다. 네트워크와 현재 시각을 쓰지 않는다.
"""

from __future__ import annotations

import sys
from pathlib import Path

import numpy as np
import tifffile
from PIL import Image, TiffImagePlugin

FEI_TAG = 34682
# (꼬리표, Pillow 압축 이름, Predictor=2를 쓸지). pg_tiff 예시 bench_decode 의 VARIANTS 와 맞춘다.
VARIANTS = [
    ("lzw", "tiff_lzw", False),
    ("lzw_pred", "tiff_lzw", True),
    ("deflate", "tiff_adobe_deflate", False),
    ("deflate_pred", "tiff_adobe_deflate", True),
    ("packbits", "packbits", False),
]


class Checker:
    def __init__(self) -> None:
        self.failures: list[str] = []
        self.checks = 0

    def check(self, where: str, what: str, got: object, want: object) -> None:
        self.checks += 1
        if isinstance(got, np.ndarray) or isinstance(want, np.ndarray):
            same = np.array_equal(got, want)
        else:
            same = got == want
        if not same:
            self.failures.append(f"{where}: {what} = {got!r} (기대 {want!r})")

    def close(self, where: str, what: str, got: float, want: float, tolerance: float = 1e-12) -> None:
        self.checks += 1
        if not (abs(got - want) <= tolerance * max(1.0, abs(want))):
            self.failures.append(f"{where}: {what} = {got!r} (기대 {want!r})")


def read_listing(folder: Path) -> list[dict[str, str]]:
    rows = []
    for line in (folder / "samples.txt").read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        rows.append(dict(part.split("=", 1) for part in line.split("|")))
    return rows


def expected_pixels(folder: Path, row: dict[str, str]) -> np.ndarray:
    width, height = int(row["w"]), int(row["h"])
    data = np.frombuffer((folder / row["bin"]).read_bytes(), dtype="<u2")
    assert data.size == width * height, (row["file"], data.size)
    return data.reshape(height, width)


def check_with_tifffile(c: Checker, folder: Path, row: dict[str, str], want: np.ndarray) -> None:
    name = row["file"]
    where = f"{name} [tifffile]"
    bits, palette = int(row["bits"]), row["palette"] == "1"
    with tifffile.TiffFile(folder / name) as tif:
        c.check(where, "byteorder", tif.byteorder, "<")
        c.check(where, "is_bigtiff", tif.is_bigtiff, False)
        c.check(where, "pages", len(tif.pages), 1)
        page = tif.pages[0]
        c.check(where, "shape", page.shape, (int(row["h"]), int(row["w"])))
        c.check(where, "bitspersample", page.bitspersample, bits)
        c.check(where, "samplesperpixel", page.samplesperpixel, 1)
        c.check(where, "compression", int(page.compression), 1)
        c.check(where, "photometric", int(page.photometric), 3 if palette else 1)
        c.check(where, "strips", len(page.dataoffsets), 1)
        c.check(where, "화소", page.asarray(), want.astype(page.dtype))
        if palette:
            ramp = (np.arange(256, dtype=np.uint32) * 257).astype(np.uint16)
            c.check(where, "colormap", np.asarray(page.colormap), np.stack([ramp, ramp, ramp]))

        # 태그 34682: tifffile이 FEI 장비 정보로 알아보고 dict로 읽어야 한다.
        c.check(where, "is_fei", tif.is_fei, True)
        meta = tif.fei_metadata
        c.check(where, "fei_metadata가 dict", isinstance(meta, dict), True)
        if isinstance(meta, dict):
            get = lambda section, key: meta.get(section, {}).get(key)  # noqa: E731
            c.check(where, "[Beam] Beam", get("Beam", "Beam"), "IBeam")
            c.check(where, "[Beam] Scan", get("Beam", "Scan"), "IScan")
            c.check(where, "[Beam] HV", get("Beam", "HV"), 30000)
            c.close(where, "[Stage] StageT", float(get("Stage", "StageT")), float(row["tilt"]))
            c.close(where, "[IBeam] StageTa", float(get("IBeam", "StageTa")), float(row["tilt"]))
            c.close(where, "[Scan] PixelWidth", float(get("Scan", "PixelWidth")), 3.37e-09)
            c.close(where, "[Scan] PixelHeight", float(get("Scan", "PixelHeight")), 3.37e-09)
            c.close(where, "[IBeam] HFW", float(get("IBeam", "HFW")), 3.37e-09 * int(row["w"]))
            c.close(where, "[IBeam] VFW", float(get("IBeam", "VFW")), 3.37e-09 * int(row["rows"]))
            c.check(where, "[Image] ResolutionX", get("Image", "ResolutionX"), int(row["w"]))
            c.check(where, "[Image] ResolutionY", get("Image", "ResolutionY"), int(row["rows"]))
            c.check(where, "[PrivateFei] DatabarHeight", get("PrivateFei", "DatabarHeight"), int(row["bar"]))
            c.check(where, "[System] SystemType", get("System", "SystemType"), "Helios 5 (synthetic sample)")
            c.check(where, "[Detectors] Name", get("Detectors", "Name"), "CDEM")
            # CASE 1 예시에만 기울기 보정 키가 있다.
            c.check(where, "TiltCorrectionIsOn 있음", "TiltCorrectionIsOn" in meta.get("IBeam", {}), row["case"] == "1")


def check_with_pillow(c: Checker, folder: Path, row: dict[str, str], want: np.ndarray) -> None:
    name = row["file"]
    where = f"{name} [Pillow]"
    bits, palette = int(row["bits"]), row["palette"] == "1"
    ini = (folder / row["ini"]).read_bytes().decode("ascii")
    with Image.open(folder / name) as im:
        c.check(where, "format", im.format, "TIFF")
        c.check(where, "size", im.size, (int(row["w"]), int(row["h"])))
        mode = "P" if palette else ("I;16" if bits == 16 else "L")
        c.check(where, "mode", im.mode, mode)
        c.check(where, "화소", np.array(im).astype(np.uint16), want)
        c.check(where, "태그 34682 원문", im.tag_v2.get(FEI_TAG), ini)
        if palette:
            # Pillow는 16비트 ColorMap을 8비트로 줄여 보여 준다: 회색 계단이면 [0,0,0, 1,1,1, ...].
            c.check(where, "palette", im.getpalette()[:768], [v for i in range(256) for v in (i, i, i)])


def recompress(c: Checker, folder: Path, row: dict[str, str], want: np.ndarray) -> int:
    """Pillow(libtiff)로 다시 압축해 저장하고, 다시 읽어 화소를 견준다. 만든 파일 수를 돌려준다."""
    out = folder / "recompressed"
    out.mkdir(exist_ok=True)
    stem = row["file"][: -len(".tif")]
    ini = (folder / row["ini"]).read_bytes().decode("ascii")
    made = 0
    with Image.open(folder / row["file"]) as im:
        im.load()
        for suffix, compression, predictor in VARIANTS:
            path = out / f"{stem}_{suffix}.tif"
            info = TiffImagePlugin.ImageFileDirectory_v2()
            info[FEI_TAG] = ini
            info.tagtype[FEI_TAG] = 2  # ASCII
            if predictor:
                info[317] = 2
            im.save(path, format="TIFF", compression=compression, tiffinfo=info)
            made += 1
            where = f"recompressed/{path.name}"
            with Image.open(path) as back:
                c.check(where, "화소(Pillow로 다시 읽음)", np.array(back).astype(np.uint16), want)
            with tifffile.TiffFile(path) as tif:
                page = tif.pages[0]
                c.check(where, "predictor", int(page.predictor), 2 if predictor else 1)
                c.check(where, "압축됨", int(page.compression) != 1, True)
    return made


def main() -> int:
    # Windows 콘솔 코드 페이지와 상관없이 한글이 깨지지 않게 UTF-8로 낸다.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    flags = {a for a in sys.argv[1:] if a.startswith("--")}
    if len(args) != 1 or not flags <= {"--recompress"}:
        print(__doc__)
        return 2
    folder = Path(args[0])
    rows = read_listing(folder)
    if not rows:
        print(f"{folder / 'samples.txt'}: 파일이 하나도 적혀 있지 않습니다.")
        return 1

    c = Checker()
    made = 0
    for row in rows:
        want = expected_pixels(folder, row)
        before = len(c.failures)
        check_with_tifffile(c, folder, row, want)
        check_with_pillow(c, folder, row, want)
        if "--recompress" in flags:
            made += recompress(c, folder, row, want)
        state = "통과" if len(c.failures) == before else "실패"
        print(f"{row['file']}: {state}")

    print(f"파일 {len(rows)}개, 확인 {c.checks}건, 실패 {len(c.failures)}건" + (f", 다시 압축한 파일 {made}개" if made else ""))
    print(f"tifffile {tifffile.__version__}, Pillow {Image.__version__}, numpy {np.__version__}")
    for failure in c.failures:
        print("  " + failure)
    return 1 if c.failures else 0


if __name__ == "__main__":
    sys.exit(main())
