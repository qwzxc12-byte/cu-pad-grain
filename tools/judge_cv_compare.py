# -*- coding: utf-8 -*-
"""판정용: 새 무작위 영상으로 Rust(pg_filter, pg_edge)와 이 PC의 OpenCV(cv2) 출력을 화소 단위로 견준다.

기준 자료(tests/fixtures)에 없는 영상을 그 자리에서 만들어 쓴다. 영상과 출력은 임시 폴더에만 쓰고 지운다.

사용법
    python tools/judge_cv_compare.py <cv_compare 실행 파일 경로> [시드]

합격선(계획서): Canny는 다른 화소 0개, 잡음 제거와 CLAHE는 최대 1 DN 차이에 다른 화소 0.1% 이하,
스레드 수를 바꿔도 결과가 같다.
"""
import os
import shutil
import subprocess
import sys
import tempfile

import cv2
import numpy as np


def write_pgm(path, img):
    with open(path, "wb") as f:
        f.write(b"P5\n%d %d\n255\n" % (img.shape[1], img.shape[0]))
        f.write(img.tobytes())


def read_pgm(path):
    with open(path, "rb") as f:
        data = f.read()
    parts = data.split(b"\n", 3)
    w, h = (int(v) for v in parts[1].split())
    return np.frombuffer(parts[3], dtype=np.uint8).reshape(h, w).copy()


def make_images(seed):
    """생김새가 다른 영상 3장: 조각 무늬 + 상관 잡음, 매끄러운 기울기 + 흰 잡음, 강한 대비의 띠 + 세로 줄."""
    rng = np.random.RandomState(seed)
    out = []
    # 1) 무작위 씨앗의 가까운 점 조각(grain 비슷) + 상관 잡음. 홀수 크기.
    h, w = 301, 437
    pts = rng.rand(60, 2) * [h, w]
    gray = rng.randint(20, 236, size=60)
    yy, xx = np.mgrid[0:h, 0:w]
    d = (yy[..., None] - pts[:, 0]) ** 2 + (xx[..., None] - pts[:, 1]) ** 2
    img = gray[np.argmin(d, axis=2)].astype(np.float64)
    noise = cv2.GaussianBlur(rng.randn(h, w), (0, 0), 0.8) * 9.0
    out.append(("조각+상관잡음 437x301", np.clip(img + noise, 0, 255).astype(np.uint8)))
    # 2) 매끄러운 기울기와 원 + 흰 잡음.
    h, w = 256, 512
    yy, xx = np.mgrid[0:h, 0:w]
    img = 60 + 100 * xx / w + 40 * np.sin(yy / 17.0)
    img[(yy - 128) ** 2 + (xx - 300) ** 2 < 60 ** 2] += 50
    img = img + rng.randn(h, w) * 5.0
    out.append(("기울기+흰잡음 512x256", np.clip(img, 0, 255).astype(np.uint8)))
    # 3) 어두운 바탕 위 밝은 띠들과 폭 1~2화소 세로 줄, 포화 화소 포함.
    h, w = 400, 333
    img = np.full((h, w), 25.0)
    for _ in range(25):
        y0, x0 = rng.randint(0, h - 30), rng.randint(0, w - 40)
        img[y0:y0 + rng.randint(4, 30), x0:x0 + rng.randint(6, 40)] = rng.randint(0, 256)
    for _ in range(20):
        x = rng.randint(0, w - 2)
        img[rng.randint(0, h // 2):, x:x + rng.randint(1, 3)] += rng.randint(-40, 60)
    img = img + rng.randn(h, w) * 3.0
    out.append(("띠+세로줄 333x400", np.clip(img, 0, 255).astype(np.uint8)))
    return out


def main():
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    exe = sys.argv[1]
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else 20261127
    print(f"OpenCV {cv2.__version__}, 시드 {seed}")
    tmp = tempfile.mkdtemp(prefix="judge_cv_")
    bad = 0
    try:
        for name, img in make_images(seed):
            src = os.path.join(tmp, "in.pgm")
            dst = os.path.join(tmp, "out.pgm")
            write_pgm(src, img)

            def rust(*args):
                subprocess.run([exe, args[0], src, dst] + [str(a) for a in args[1:]], check=True)
                return read_pgm(dst)

            # 잡음 제거: 세기와 창 크기 세 가지, 스레드 1개와 5개.
            for (hh, t, s) in [(9.0, 7, 21), (4.5, 5, 15), (18.0, 7, 11)]:
                ref = cv2.fastNlMeansDenoising(img, None, hh, t, s)
                a = rust("nlm", hh, t, s, 1)
                b = rust("nlm", hh, t, s, 5)
                diff = np.abs(a.astype(int) - ref.astype(int))
                same_threads = bool(np.array_equal(a, b))
                ok = diff.max() <= 1 and (diff > 0).mean() <= 0.001 and same_threads
                bad += not ok
                print(f"[{'합격' if ok else '불합격'}] {name} nlm h={hh} {t}/{s}: 최대 차 {diff.max()} DN, "
                      f"다른 화소 {(diff > 0).sum()}개({100 * (diff > 0).mean():.4f}%), 스레드 1 대 5 같음={same_threads}")
            # CLAHE.
            for (clip, tx, ty) in [(2.0, 8, 8), (2.0, 2, 1), (4.0, 5, 3), (1.0, 16, 12)]:
                ref = cv2.createCLAHE(clipLimit=clip, tileGridSize=(tx, ty)).apply(img)
                a = rust("clahe", clip, tx, ty)
                diff = np.abs(a.astype(int) - ref.astype(int))
                ok = diff.max() <= 1 and (diff > 0).mean() <= 0.001
                bad += not ok
                print(f"[{'합격' if ok else '불합격'}] {name} clahe clip={clip} {tx}x{ty}: 최대 차 {diff.max()} DN, "
                      f"다른 화소 {(diff > 0).sum()}개")
            # Canny: 원본과, 잡음 제거·CLAHE를 거친 영상(분석 흐름과 같은 순서) 둘 다.
            den = cv2.fastNlMeansDenoising(img, None, 9.0, 7, 21)
            cla = cv2.createCLAHE(clipLimit=2.0, tileGridSize=(2, 2)).apply(den)
            for label, im in [("원본", img), ("nlm+clahe 뒤", cla)]:
                write_pgm(src, im)
                for (lo, hi, l2) in [(12.0, 30.0, 0), (40.0, 100.0, 0), (25.5, 63.7, 1), (5.0, 9.0, 0)]:
                    ref = (cv2.Canny(im, lo, hi, apertureSize=3, L2gradient=bool(l2)) > 0)
                    a = rust("canny", lo, hi, l2) > 0
                    n = int((a != ref).sum())
                    bad += n != 0
                    print(f"[{'합격' if n == 0 else '불합격'}] {name} canny({label}) {lo}/{hi} l2={l2}: "
                          f"다른 화소 {n}개, 경계 화소 {int(ref.sum())}개")
            write_pgm(src, img)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"불합격 {bad}건")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
