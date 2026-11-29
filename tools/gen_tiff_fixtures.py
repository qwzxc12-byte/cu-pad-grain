"""pg_tiff 시험용 작은 TIFF와 기대 화소를 만든다(개발용. 실행 파일에는 들어가지 않는다).

쓰는 법:
    python tools/gen_tiff_fixtures.py [출력 폴더]

출력 폴더를 주지 않으면 crates/pg_tiff/tests/fixtures 에 쓴다. 그 폴더의 *.tif, *.bin, manifest.txt 는
이 스크립트가 관리하므로 지우고 다시 만든다. 난수는 고정 시드라 같은 환경에서 다시 돌리면 같은 파일이 나온다.

만드는 것
- *.tif        Pillow(libtiff)와 tifffile로 쓴 작은 TIFF(67x43). 일부는 태그 값을 바이트 단위로 고쳐 만든다.
- *.bin        기대 화소. 리틀 엔디안 u16, 행 우선, 채널 교차. pg_tiff::Raster.data 와 바로 견준다.
- manifest.txt 파일마다 한 줄. `키=값`을 `|`로 구분한다. 구조 값(쪽 수, 압축, 스트립 수 등)은 tifffile이
               읽은 값이고, 화소 기대값은 이 스크립트가 원본 배열에서 직접 계산한 값이다.

기대 화소의 규칙(pg_tiff::decode 와 같은 뜻)
- 회색: 저장된 값 그대로. WhiteIsZero는 (최댓값 - 저장된 값).
- RGB: 앞의 3표본. 알파는 버린다.
- 팔레트: ColorMap을 적용한 16비트 값. 회색 팔레트(모든 항목 r=g=b)는 1채널, 색 팔레트는 3채널.
- Predictor=2가 적혀 있어도 LZW·Deflate가 아니면 차분 복원을 하지 않는다(libtiff 관례).

imagecodecs가 없어 tifffile은 LZW·PackBits로 쓰지 못한다. 그 조합은 Pillow(libtiff)로 만든다.
"""

from __future__ import annotations

import struct
import sys
from pathlib import Path

import numpy as np
import tifffile
from PIL import Image

W, H = 67, 43
SEED = 20261127

FEI_INI = "\r\n".join(
    [
        "[User]",
        "Date=11/27/2026",
        "UserText=FIXTURE synthetic CD=512.3nm",
        "",
        "[Beam]",
        "HV=30000",
        "ScanRotation=0",
        "Beam=IBeam",
        "Scan=IScan",
        "",
        "[IBeam]",
        "HV=30000",
        "HFW=2.2579e-07",
        "StageTa=0.907571211037051",
        "StageTb=0",
        "",
        "[Scan]",
        "PixelWidth=3.37e-09",
        "PixelHeight=3.37e-09",
        "",
        "[IScan]",
        "PixelWidth=3.37e-09",
        "PixelHeight=3.37e-09",
        "",
        "[Stage]",
        "StageT=0.907571211037051",
        "StageTb=0",
        "",
        "[Image]",
        "ResolutionX=67",
        "ResolutionY=38",
        "",
        "[PrivateFei]",
        "DatabarHeight=5",
        "",
    ]
)


def make_images() -> dict[str, np.ndarray]:
    """원본 배열을 만든다. 압축이 여러 경로를 타도록 계단·평탄한 구역·잡음을 섞는다."""
    rng = np.random.default_rng(SEED)
    yy, xx = np.mgrid[0:H, 0:W]

    g8 = ((xx * 3 + yy * 5) % 256).astype(np.uint8)
    g8[5:15, 10:40] = 200  # 평탄한 구역(반복 구간)
    g8[20:35, 30:60] = rng.integers(0, 256, (15, 30), dtype=np.uint8)  # 잡음
    g8[0, 0], g8[0, 1] = 0, 255
    g8[38:, :] = 17  # 아래쪽 긴 평탄 구역

    g16 = ((xx * 977 + yy * 1543) % 65536).astype(np.uint16)
    g16[5:15, 10:40] = 51234
    g16[20:35, 30:60] = rng.integers(0, 65536, (15, 30), dtype=np.uint16)
    g16[0, 0], g16[0, 1] = 0, 65535
    g16[38:, :] = 300

    rgb8 = np.stack(
        [g8, np.roll(g8, 7, axis=1), (255 - g8)], axis=-1
    ).astype(np.uint8)
    rgb8[20:35, 30:60] = rng.integers(0, 256, (15, 30, 3), dtype=np.uint8)

    rgb16 = np.stack(
        [g16, np.roll(g16, 5, axis=0), (65535 - g16)], axis=-1
    ).astype(np.uint16)
    rgb16[20:35, 30:60] = rng.integers(0, 65536, (15, 30, 3), dtype=np.uint16)

    rgbgray8 = np.stack([g8, g8, g8], axis=-1)
    alpha8 = rng.integers(0, 256, (H, W), dtype=np.uint8)
    alpha16 = rng.integers(0, 65536, (H, W), dtype=np.uint16)
    return {
        "g8": g8,
        "g16": g16,
        "rgb8": rgb8,
        "rgb16": rgb16,
        "rgbgray8": rgbgray8,
        "alpha8": alpha8,
        "alpha16": alpha16,
    }


class Builder:
    def __init__(self, out: Path) -> None:
        self.out = out
        self.lines: list[str] = []
        self.bins: dict[str, bytes] = {}

    # ---- 기대 화소 ----
    def expect(self, name: str, array: np.ndarray) -> str:
        """기대 화소를 name.bin으로 둔다. 같은 이름으로 다시 부르면 내용이 같아야 한다."""
        data = np.ascontiguousarray(array.astype("<u2")).tobytes()
        file_name = name + ".bin"
        if file_name in self.bins:
            assert self.bins[file_name] == data, f"{file_name}: 같은 이름에 다른 기대 화소"
        else:
            self.bins[file_name] = data
            (self.out / file_name).write_bytes(data)
        return file_name

    # ---- manifest ----
    def structure(self, path: Path) -> dict[str, object]:
        """tifffile이 읽은 구조 값."""
        with tifffile.TiffFile(path) as tif:
            pages = list(tif.pages)
            main = 0
            for i, page in enumerate(pages):
                if not (int(page.subfiletype) & 1):
                    main = i
                    break
            else:
                main = max(range(len(pages)), key=lambda i: (pages[i].imagewidth * pages[i].imagelength, -i))
            page = pages[main]
            bits = page.tags["BitsPerSample"].value if "BitsPerSample" in page.tags else 1
            bits_list = list(bits) if isinstance(bits, tuple) else [bits]
            info = {
                "order": "II" if tif.byteorder == "<" else "MM",
                "big": int(tif.is_bigtiff),
                "pages": len(pages),
                "main": main,
                "w": page.imagewidth,
                "h": page.imagelength,
                "fbits": "/".join(str(b) for b in bits_list),
                "spp": page.samplesperpixel,
                "comp": int(page.compression),
                "photo": int(page.photometric),
                "planar": int(page.planarconfig),
                "pred": int(page.predictor),
                "layout": "tiles" if page.is_tiled else "strips",
                "chunks": len(page.dataoffsets),
                "tags": ",".join(str(t.code) for t in page.tags.values()),
            }
            if page.is_tiled:
                info["tw"] = page.tilewidth
                info["tl"] = page.tilelength
            else:
                info["rps"] = page.rowsperstrip
            return info

    def add(self, name: str, expected: np.ndarray | None = None, expect_name: str | None = None, **raster: object) -> None:
        """파일 name.tif를 manifest에 넣는다. expected가 있으면 화소 기대값도 넣는다."""
        path = self.out / (name + ".tif")
        fields: dict[str, object] = {"file": path.name}
        if expected is None:
            # 지원하지 않는 구성: 오류 문장만 본다. tifffile이 읽지 못하는 파일일 수도 있다.
            assert "error" in raster
        else:
            assert expect_name is not None
            fields.update(self.structure(path))
            fields["expect"] = self.expect(expect_name, expected)
            fields["ch"] = 1 if expected.ndim == 2 else expected.shape[2]
            fields["rbits"] = raster.pop("rbits")
            # 회색 한 채널로 바꾼 기대값(pg_tiff::Raster::to_gray 와 같은 규칙을 여기서 따로 계산한다).
            gray_array, gray_bits = to_gray_expected(expected, int(fields["rbits"]), raster)
            same = expected.ndim == 2 and (gray_array == expected).all()
            fields["gray"] = fields["expect"] if same else self.expect(expect_name + "_gray", gray_array)
            fields["graybits"] = gray_bits
        fields.update(raster)
        for key, value in fields.items():
            assert "|" not in str(value) and "\n" not in str(value), (key, value)
        self.lines.append("|".join(f"{k}={v}" for k, v in fields.items()))

    def finish(self) -> None:
        header = [
            "# tools/gen_tiff_fixtures.py 가 만든 파일이다. 손으로 고치지 않는다.",
            "# 한 줄에 파일 하나. 키=값을 | 로 구분한다. 구조 값은 tifffile이 읽은 값이다.",
        ]
        (self.out / "manifest.txt").write_text("\n".join(header + self.lines) + "\n", encoding="utf-8", newline="\n")


def to_gray_expected(expected: np.ndarray, rbits: int, raster: dict[str, object]) -> tuple[np.ndarray, int]:
    """회색 한 채널 기대값.

    - 팔레트 값이 전부 257의 배수(또는 256의 배수)이면 8비트 값으로 정확히 되돌린다.
    - 3채널이면 정수 BT.601 휘도 (299R + 587G + 114B + 500) // 1000.
    """
    values = expected.astype(np.int64)
    bits = rbits
    if raster.get("palette") == 1 and raster.get("scale") in ("257", "256"):
        values = values // int(str(raster["scale"]))
        bits = 8
    if values.ndim == 3:
        values = (299 * values[..., 0] + 587 * values[..., 1] + 114 * values[..., 2] + 500) // 1000
    return values, bits


# ---- 바이트 단위로 태그 고치기(클래식 TIFF, 항목 안에 든 SHORT/LONG 값 하나) ----
def patch_tag(src: Path, dst: Path, tag: int, value: int) -> None:
    data = bytearray(src.read_bytes())
    order = "<" if data[:2] == b"II" else ">"
    assert struct.unpack(order + "H", data[2:4])[0] == 42, "클래식 TIFF만 고친다"
    (ifd,) = struct.unpack(order + "I", data[4:8])
    (count,) = struct.unpack(order + "H", data[ifd : ifd + 2])
    for i in range(count):
        pos = ifd + 2 + 12 * i
        entry_tag, field_type, n = struct.unpack(order + "HHI", data[pos : pos + 8])
        if entry_tag != tag:
            continue
        assert n == 1 and field_type in (3, 4), (tag, field_type, n)
        if field_type == 3:
            data[pos + 8 : pos + 10] = struct.pack(order + "H", value)
        else:
            data[pos + 8 : pos + 12] = struct.pack(order + "I", value)
        dst.write_bytes(bytes(data))
        return
    raise AssertionError(f"태그 {tag}가 없다: {src}")


def read_back_pillow(path: Path) -> np.ndarray:
    with Image.open(path) as im:
        return np.array(im)


def read_back_tifffile(path: Path, page: int = 0) -> np.ndarray:
    with tifffile.TiffFile(path) as tif:
        return tif.pages[page].asarray()


def main() -> None:
    # Windows 콘솔 코드 페이지와 상관없이 한글이 깨지지 않게 UTF-8로 낸다.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    default_out = Path(__file__).resolve().parent.parent / "crates" / "pg_tiff" / "tests" / "fixtures"
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else default_out
    out.mkdir(parents=True, exist_ok=True)
    for old in list(out.glob("*.tif")) + list(out.glob("*.bin")) + list(out.glob("manifest.txt")):
        old.unlink()

    img = make_images()
    g8, g16, rgb8, rgb16 = img["g8"], img["g16"], img["rgb8"], img["rgb16"]
    b = Builder(out)

    gray = {"palette": 0, "palgray": 0, "scale": "none", "rgb": 0, "rgbgray": 0, "wiz": 0, "alpha": 0}

    def flags(**changes: object) -> dict[str, object]:
        merged = dict(gray)
        merged.update(changes)
        return merged

    # 팔레트: Pillow는 8비트 팔레트 값 v를 ColorMap에 v*256으로 적는다.
    color_palette = []
    for i in range(256):
        color_palette += [i, (i * 7) % 256, 255 - i]
    gray_palette = []
    for i in range(256):
        gray_palette += [255 - i, 255 - i, 255 - i]  # 뒤집힌 회색 계단(항등이 아닌 회색 팔레트)

    def pillow_p(palette: list[int]) -> Image.Image:
        im = Image.frombytes("P", (W, H), g8.tobytes())
        im.putpalette(palette)
        return im

    def colormap_of(path: Path) -> np.ndarray:
        with tifffile.TiffFile(path) as tif:
            return np.asarray(tif.pages[0].colormap)

    def palette_expected(cmap: np.ndarray, index: np.ndarray) -> tuple[np.ndarray, dict[str, object]]:
        is_gray = bool((cmap[0] == cmap[1]).all() and (cmap[1] == cmap[2]).all())
        if (cmap % 257 == 0).all():
            scale = "257"
        elif (cmap % 256 == 0).all():
            scale = "256"
        else:
            scale = "full"
        if is_gray:
            expected = cmap[0][index]
        else:
            expected = np.stack([cmap[0][index], cmap[1][index], cmap[2][index]], axis=-1)
        return expected, flags(palette=1, palgray=int(is_gray), scale=scale)

    # ------------------------------------------------------------------
    # 1) Pillow(libtiff): {회색8, 회색16, RGB, 색 팔레트, 회색 팔레트} x {없음, LZW, LZW+예측, PackBits, Deflate, Deflate+예측}
    # ------------------------------------------------------------------
    compressions = [
        ("none", None, False),
        ("lzw", "tiff_lzw", False),
        ("lzw_pred", "tiff_lzw", True),
        ("packbits", "packbits", False),
        ("deflate", "tiff_adobe_deflate", False),
        ("deflate_pred", "tiff_adobe_deflate", True),
    ]
    sources = [
        ("gray8", lambda: Image.fromarray(g8), g8),
        ("gray16", lambda: Image.fromarray(g16), g16),
        ("rgb8", lambda: Image.fromarray(rgb8), rgb8),
        ("palcolor", lambda: pillow_p(color_palette), None),
        ("palgray", lambda: pillow_p(gray_palette), None),
    ]
    for source_name, make, array in sources:
        for comp_name, comp, pred in compressions:
            name = f"{source_name}_{comp_name}"
            path = out / (name + ".tif")
            kwargs: dict[str, object] = {}
            if comp:
                kwargs["compression"] = comp
            if pred:
                kwargs["tiffinfo"] = {317: 2}
            make().save(path, **kwargs)
            if array is not None:
                assert (read_back_pillow(path) == array).all(), name
                if source_name == "rgb8":
                    extra = flags(rgb=1, rgbgray=0)
                else:
                    extra = flags()
                b.add(name, array, source_name, rbits=8 if array.dtype == np.uint8 else 16, **extra)
            else:
                assert (read_back_pillow(path) == g8).all(), name  # P 모드는 색인을 돌려준다
                cmap = colormap_of(path)
                source_palette = np.array(color_palette if source_name == "palcolor" else gray_palette).reshape(256, 3).T
                assert (cmap == source_palette * 256).all(), name
                expected, extra = palette_expected(cmap, g8)
                b.add(name, expected, source_name, rbits=16, **extra)

    # ------------------------------------------------------------------
    # 2) WhiteIsZero: 위에서 만든 회색 파일의 PhotometricInterpretation을 1 → 0으로 고친다(저장된 값은 그대로).
    # ------------------------------------------------------------------
    for comp_name, _, _ in compressions:
        for source_name, array, top in (("gray8", g8, 255), ("gray16", g16, 65535)):
            if source_name == "gray16" and comp_name not in ("none", "lzw_pred", "deflate"):
                continue
            name = f"wiz_{source_name}_{comp_name}"
            patch_tag(out / f"{source_name}_{comp_name}.tif", out / (name + ".tif"), 262, 0)
            b.add(name, (top - array.astype(np.int64)), f"wiz_{source_name}", rbits=8 if top == 255 else 16, **flags(wiz=1))
    # tifffile이 직접 쓴 WhiteIsZero(저장된 값 그대로 쓴다)
    tifffile.imwrite(out / "wiz_gray8_tifffile.tif", g8, photometric="miniswhite", metadata=None)
    assert (read_back_tifffile(out / "wiz_gray8_tifffile.tif") == g8).all()
    b.add("wiz_gray8_tifffile", 255 - g8.astype(np.int64), "wiz_gray8", rbits=8, **flags(wiz=1))

    # ------------------------------------------------------------------
    # 3) Deflate의 옛 번호(32946): Compression 8 → 32946으로 고친다.
    # ------------------------------------------------------------------
    patch_tag(out / "gray8_deflate.tif", out / "gray8_deflate32946.tif", 259, 32946)
    b.add("gray8_deflate32946", g8, "gray8", rbits=8, **flags())
    patch_tag(out / "gray16_deflate_pred.tif", out / "gray16_deflate32946_pred.tif", 259, 32946)
    b.add("gray16_deflate32946_pred", g16, "gray16", rbits=16, **flags())

    # ------------------------------------------------------------------
    # 4) Predictor 태그만 있고 차분은 하지 않은 파일(libtiff는 PackBits·무압축에서 Predictor를 무시한다).
    # ------------------------------------------------------------------
    Image.fromarray(g8).save(out / "gray8_packbits_predtag.tif", compression="packbits", tiffinfo={317: 2})
    assert (read_back_pillow(out / "gray8_packbits_predtag.tif") == g8).all()
    b.add("gray8_packbits_predtag", g8, "gray8", rbits=8, prednote=1, **flags())
    Image.fromarray(g8).save(out / "gray8_none_predtag.tif", tiffinfo={317: 2})
    assert (read_back_pillow(out / "gray8_none_predtag.tif") == g8).all()
    b.add("gray8_none_predtag", g8, "gray8", rbits=8, prednote=1, **flags())

    # ------------------------------------------------------------------
    # 5) 여러 스트립
    # ------------------------------------------------------------------
    tifffile.imwrite(out / "gray8_strips10.tif", g8, rowsperstrip=10, metadata=None)
    assert (read_back_tifffile(out / "gray8_strips10.tif") == g8).all()
    b.add("gray8_strips10", g8, "gray8", rbits=8, **flags())
    tifffile.imwrite(out / "gray16_strips1.tif", g16, rowsperstrip=1, metadata=None)
    b.add("gray16_strips1", g16, "gray16", rbits=16, **flags())
    Image.fromarray(g8).save(out / "gray8_lzw_strips10.tif", compression="tiff_lzw", tiffinfo={278: 10})
    assert (read_back_pillow(out / "gray8_lzw_strips10.tif") == g8).all()
    b.add("gray8_lzw_strips10", g8, "gray8", rbits=8, **flags())
    Image.fromarray(rgb8).save(out / "rgb8_lzw_pred_strips7.tif", compression="tiff_lzw", tiffinfo={278: 7, 317: 2})
    assert (read_back_pillow(out / "rgb8_lzw_pred_strips7.tif") == rgb8).all()
    b.add("rgb8_lzw_pred_strips7", rgb8, "rgb8", rbits=8, **flags(rgb=1))
    Image.fromarray(g16).save(out / "gray16_lzw_pred_strips9.tif", compression="tiff_lzw", tiffinfo={278: 9, 317: 2})
    assert (read_back_pillow(out / "gray16_lzw_pred_strips9.tif") == g16).all()
    b.add("gray16_lzw_pred_strips9", g16, "gray16", rbits=16, **flags())
    Image.fromarray(g8).save(out / "gray8_packbits_strips4.tif", compression="packbits", tiffinfo={278: 4})
    assert (read_back_pillow(out / "gray8_packbits_strips4.tif") == g8).all()
    b.add("gray8_packbits_strips4", g8, "gray8", rbits=8, **flags())
    tifffile.imwrite(out / "gray16_deflate_pred_strips7.tif", g16, rowsperstrip=7, compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "gray16_deflate_pred_strips7.tif") == g16).all()
    b.add("gray16_deflate_pred_strips7", g16, "gray16", rbits=16, **flags())

    # ------------------------------------------------------------------
    # 6) 16비트 RGB, 알파
    # ------------------------------------------------------------------
    tifffile.imwrite(out / "rgb16_none.tif", rgb16, photometric="rgb", metadata=None)
    assert (read_back_tifffile(out / "rgb16_none.tif") == rgb16).all()
    b.add("rgb16_none", rgb16, "rgb16", rbits=16, **flags(rgb=1))
    tifffile.imwrite(out / "rgb16_deflate_pred.tif", rgb16, photometric="rgb", compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "rgb16_deflate_pred.tif") == rgb16).all()
    b.add("rgb16_deflate_pred", rgb16, "rgb16", rbits=16, **flags(rgb=1))
    Image.fromarray(img["rgbgray8"]).save(out / "rgbgray8_lzw.tif", compression="tiff_lzw")
    b.add("rgbgray8_lzw", img["rgbgray8"], "rgbgray8", rbits=8, **flags(rgb=1, rgbgray=1))
    rgba8 = np.dstack([rgb8, img["alpha8"]])
    Image.fromarray(rgba8).save(out / "rgba8_lzw_pred.tif", compression="tiff_lzw", tiffinfo={317: 2})
    assert (read_back_pillow(out / "rgba8_lzw_pred.tif") == rgba8).all()
    b.add("rgba8_lzw_pred", rgb8, "rgb8", rbits=8, **flags(rgb=1, alpha=1))
    la8 = np.dstack([g8, img["alpha8"]])
    Image.fromarray(la8).save(out / "graya8_none.tif")
    assert (read_back_pillow(out / "graya8_none.tif") == la8).all()
    b.add("graya8_none", g8, "gray8", rbits=8, **flags(alpha=1))
    Image.fromarray(la8).save(out / "graya8_deflate_pred.tif", compression="tiff_adobe_deflate", tiffinfo={317: 2})
    assert (read_back_pillow(out / "graya8_deflate_pred.tif") == la8).all()
    b.add("graya8_deflate_pred", g8, "gray8", rbits=8, **flags(alpha=1))
    rgba16 = np.dstack([rgb16, img["alpha16"]])
    tifffile.imwrite(out / "rgba16_deflate_pred.tif", rgba16, photometric="rgb", extrasamples=["unassalpha"], compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "rgba16_deflate_pred.tif") == rgba16).all()
    b.add("rgba16_deflate_pred", rgb16, "rgb16", rbits=16, **flags(rgb=1, alpha=1))

    # ------------------------------------------------------------------
    # 7) PlanarConfiguration 2(표본별 면 분리)
    # ------------------------------------------------------------------
    tifffile.imwrite(out / "rgb8_planar.tif", np.moveaxis(rgb8, -1, 0), photometric="rgb", planarconfig="separate", metadata=None)
    assert (np.moveaxis(read_back_tifffile(out / "rgb8_planar.tif"), 0, -1) == rgb8).all()
    b.add("rgb8_planar", rgb8, "rgb8", rbits=8, **flags(rgb=1))
    tifffile.imwrite(
        out / "rgb16_planar_deflate_pred_strips16.tif",
        np.moveaxis(rgb16, -1, 0),
        photometric="rgb",
        planarconfig="separate",
        compression="zlib",
        predictor=True,
        rowsperstrip=16,
        metadata=None,
    )
    assert (np.moveaxis(read_back_tifffile(out / "rgb16_planar_deflate_pred_strips16.tif"), 0, -1) == rgb16).all()
    b.add("rgb16_planar_deflate_pred_strips16", rgb16, "rgb16", rbits=16, **flags(rgb=1))
    tifffile.imwrite(
        out / "rgba8_planar.tif",
        np.moveaxis(rgba8, -1, 0),
        photometric="rgb",
        planarconfig="separate",
        extrasamples=["unassalpha"],
        metadata=None,
    )
    assert (np.moveaxis(read_back_tifffile(out / "rgba8_planar.tif"), 0, -1) == rgba8).all()
    b.add("rgba8_planar", rgb8, "rgb8", rbits=8, **flags(rgb=1, alpha=1))
    tifffile.imwrite(
        out / "rgb16_planar_be_tiles.tif",
        np.moveaxis(rgb16, -1, 0),
        photometric="rgb",
        planarconfig="separate",
        tile=(16, 32),
        byteorder=">",
        compression="zlib",
        predictor=True,
        metadata=None,
    )
    assert (np.moveaxis(read_back_tifffile(out / "rgb16_planar_be_tiles.tif"), 0, -1) == rgb16).all()
    b.add("rgb16_planar_be_tiles", rgb16, "rgb16", rbits=16, **flags(rgb=1))

    # ------------------------------------------------------------------
    # 8) 타일
    # ------------------------------------------------------------------
    tifffile.imwrite(out / "gray8_tiles32.tif", g8, tile=(32, 32), metadata=None)
    assert (read_back_tifffile(out / "gray8_tiles32.tif") == g8).all()
    b.add("gray8_tiles32", g8, "gray8", rbits=8, **flags())
    tifffile.imwrite(out / "gray16_tiles_deflate_pred.tif", g16, tile=(16, 32), compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "gray16_tiles_deflate_pred.tif") == g16).all()
    b.add("gray16_tiles_deflate_pred", g16, "gray16", rbits=16, **flags())
    tifffile.imwrite(out / "rgb8_tiles_deflate_pred.tif", rgb8, photometric="rgb", tile=(32, 16), compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "rgb8_tiles_deflate_pred.tif") == rgb8).all()
    b.add("rgb8_tiles_deflate_pred", rgb8, "rgb8", rbits=8, **flags(rgb=1))
    tifffile.imwrite(out / "gray8_tiles_big.tif", g8, tile=(64, 128), metadata=None)  # 타일 하나가 영상보다 크다
    assert (read_back_tifffile(out / "gray8_tiles_big.tif") == g8).all()
    b.add("gray8_tiles_big", g8, "gray8", rbits=8, **flags())

    # ------------------------------------------------------------------
    # 9) BigTIFF, 빅 엔디안
    # ------------------------------------------------------------------
    tifffile.imwrite(out / "gray8_bigtiff.tif", g8, bigtiff=True, metadata=None)
    assert (read_back_tifffile(out / "gray8_bigtiff.tif") == g8).all()
    b.add("gray8_bigtiff", g8, "gray8", rbits=8, **flags())
    tifffile.imwrite(out / "gray16_bigtiff_deflate_pred_strips5.tif", g16, bigtiff=True, compression="zlib", predictor=True, rowsperstrip=5, metadata=None)
    assert (read_back_tifffile(out / "gray16_bigtiff_deflate_pred_strips5.tif") == g16).all()
    b.add("gray16_bigtiff_deflate_pred_strips5", g16, "gray16", rbits=16, **flags())
    tifffile.imwrite(out / "gray16_bigtiff_be_tiles.tif", g16, bigtiff=True, byteorder=">", tile=(32, 32), metadata=None)
    assert (read_back_tifffile(out / "gray16_bigtiff_be_tiles.tif") == g16).all()
    b.add("gray16_bigtiff_be_tiles", g16, "gray16", rbits=16, **flags())
    tifffile.imwrite(out / "gray8_be.tif", g8, byteorder=">", metadata=None)
    assert (read_back_tifffile(out / "gray8_be.tif") == g8).all()
    b.add("gray8_be", g8, "gray8", rbits=8, **flags())
    tifffile.imwrite(out / "gray16_be.tif", g16, byteorder=">", metadata=None)
    assert (read_back_tifffile(out / "gray16_be.tif") == g16).all()
    b.add("gray16_be", g16, "gray16", rbits=16, **flags())
    # Pillow의 convert("I;16B")는 값을 바꾸므로 빅 엔디안 바이트에서 바로 만든다.
    Image.frombytes("I;16B", (W, H), g16.astype(">u2").tobytes()).save(out / "gray16_be_pillow.tif")
    assert (read_back_tifffile(out / "gray16_be_pillow.tif") == g16).all()
    b.add("gray16_be_pillow", g16, "gray16", rbits=16, **flags())
    tifffile.imwrite(out / "gray16_be_deflate_pred.tif", g16, byteorder=">", compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "gray16_be_deflate_pred.tif") == g16).all()
    b.add("gray16_be_deflate_pred", g16, "gray16", rbits=16, **flags())
    tifffile.imwrite(out / "rgb16_be_deflate_pred.tif", rgb16, photometric="rgb", byteorder=">", compression="zlib", predictor=True, metadata=None)
    assert (read_back_tifffile(out / "rgb16_be_deflate_pred.tif") == rgb16).all()
    b.add("rgb16_be_deflate_pred", rgb16, "rgb16", rbits=16, **flags(rgb=1))

    # ------------------------------------------------------------------
    # 10) 팔레트: tifffile로 ColorMap 값을 직접 정한다(Pillow의 x256과 다른 경우들).
    # ------------------------------------------------------------------
    ramp = np.arange(256, dtype=np.uint16)
    cmap257 = np.stack([ramp * 257] * 3)  # 항등 회색 계단(FEI 8비트 팔레트 영상에서 예상되는 꼴)
    tifffile.imwrite(out / "pal257_none.tif", g8, photometric="palette", colormap=cmap257, metadata=None)
    expected, extra = palette_expected(cmap257, g8)
    assert extra["scale"] == "257" and extra["palgray"] == 1
    b.add("pal257_none", expected, "pal257", rbits=16, **extra)
    tifffile.imwrite(out / "pal257_deflate_pred.tif", g8, photometric="palette", colormap=cmap257, compression="zlib", predictor=True, metadata=None)
    b.add("pal257_deflate_pred", expected, "pal257", rbits=16, **extra)

    cmap_full = np.stack([(ramp.astype(np.uint32) * 201 + 13).astype(np.uint16)] * 3)  # 8비트로 되돌릴 수 없는 회색
    tifffile.imwrite(out / "palfull_none.tif", g8, photometric="palette", colormap=cmap_full, metadata=None)
    expected, extra = palette_expected(cmap_full, g8)
    assert extra["scale"] == "full" and extra["palgray"] == 1
    b.add("palfull_none", expected, "palfull", rbits=16, **extra)

    cmap_color = np.stack(
        [ramp * 257, ((ramp.astype(np.uint32) * 3 + 5) % 256 * 257).astype(np.uint16), (255 - ramp) * 257]
    ).astype(np.uint16)
    tifffile.imwrite(out / "palcolor257_none.tif", g8, photometric="palette", colormap=cmap_color, metadata=None)
    expected, extra = palette_expected(cmap_color, g8)
    assert extra["scale"] == "257" and extra["palgray"] == 0
    b.add("palcolor257_none", expected, "palcolor257", rbits=16, **extra)

    # 16비트 색인 팔레트는 ColorMap만 393KB라 fixture로 두지 않는다(Rust 시험에서 쓰기 모듈로 만든다).

    # ------------------------------------------------------------------
    # 11) 여러 쪽: 축소판이 먼저 오는 파일, 전부 축소판인 파일
    # ------------------------------------------------------------------
    thumb = g8[::4, ::4].copy()
    with tifffile.TiffWriter(out / "pages_thumb_first.tif") as tw:
        tw.write(thumb, subfiletype=1, metadata=None)
        tw.write(g8, metadata=None)
        tw.write(g16, metadata=None)
    b.add("pages_thumb_first", g8, "gray8", rbits=8, **flags())
    with tifffile.TiffWriter(out / "pages_all_thumbs.tif") as tw:
        tw.write(thumb, subfiletype=1, metadata=None)
        tw.write(g8, subfiletype=1, metadata=None)
        tw.write(thumb, subfiletype=1, metadata=None)
    b.add("pages_all_thumbs", g8, "gray8", rbits=8, allthumbs=1, **flags())

    # ------------------------------------------------------------------
    # 12) FEI 장비 정보(태그 34682)와 ImageDescription
    # ------------------------------------------------------------------
    tifffile.imwrite(
        out / "fei_pal257.tif",
        g8,
        photometric="palette",
        colormap=cmap257,
        extratags=[(34682, "s", 0, FEI_INI, True)],
        description="fixture description line",
        metadata=None,
    )
    with tifffile.TiffFile(out / "fei_pal257.tif") as tif:
        assert tif.is_fei
        assert tif.fei_metadata["Stage"]["StageT"] == 0.907571211037051
        assert tif.fei_metadata["Beam"]["Beam"] == "IBeam"
    expected, extra = palette_expected(cmap257, g8)
    b.add("fei_pal257", expected, "pal257", rbits=16, fei=1, **extra)
    tifffile.imwrite(
        out / "fei_gray16_be.tif",
        g16,
        byteorder=">",
        extratags=[(34682, "s", 0, FEI_INI, True)],
        metadata=None,
    )
    b.add("fei_gray16_be", g16, "gray16", rbits=16, fei=1, **flags())

    # ------------------------------------------------------------------
    # 13) 지원하지 않는 구성: 오류 문장에 들어가야 할 글자를 적어 둔다.
    # ------------------------------------------------------------------
    Image.fromarray(g8).save(out / "bad_jpeg.tif", compression="jpeg")
    b.add("bad_jpeg", error="JPEG 압축(Compression=7)은 지원하지 않습니다")
    tifffile.imwrite(out / "bad_float32.tif", g8.astype(np.float32), metadata=None)
    b.add("bad_float32", error="BitsPerSample=32")
    tifffile.imwrite(out / "bad_int16.tif", g16.astype(np.int16), metadata=None)
    b.add("bad_int16", error="SampleFormat=2")
    tifffile.imwrite(out / "bad_uint32.tif", g16.astype(np.uint32), metadata=None)
    b.add("bad_uint32", error="BitsPerSample=32")
    Image.fromarray(g8 > 127).save(out / "bad_1bit.tif")
    b.add("bad_1bit", error="BitsPerSample=1")
    Image.fromarray(rgb8).convert("CMYK").save(out / "bad_cmyk.tif")
    b.add("bad_cmyk", error="PhotometricInterpretation=5")
    tifffile.imwrite(out / "bad_float16bits.tif", g8.astype(np.float16), metadata=None)
    b.add("bad_float16bits", error="SampleFormat=3")
    patch_tag(out / "gray8_lzw_pred.tif", out / "bad_predictor3.tif", 317, 3)
    b.add("bad_predictor3", error="Predictor=3")
    patch_tag(out / "rgb8_planar.tif", out / "bad_planar3.tif", 284, 3)
    b.add("bad_planar3", error="PlanarConfiguration=3")
    # Pillow는 회색 영상에 SamplesPerPixel 태그를 생략하므로 tifffile이 쓴 파일을 고친다.
    patch_tag(out / "gray8_strips10.tif", out / "bad_spp3.tif", 277, 3)
    b.add("bad_spp3", error="SamplesPerPixel=3")

    b.finish()

    total = sum(p.stat().st_size for p in out.iterdir() if p.is_file())
    tiffs = len(list(out.glob("*.tif")))
    bins = len(list(out.glob("*.bin")))
    print(f"{out}: TIFF {tiffs}개, 기대 화소 {bins}개, 합계 {total}바이트")
    assert total <= 2 * 1024 * 1024, "fixture 합계가 2MB를 넘는다"


if __name__ == "__main__":
    main()
