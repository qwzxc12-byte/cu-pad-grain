"""브라우저에서 저장한 Excel의 셀을 같은 세션의 가공 전 수치와 대조한다."""
import json
import math
import sys
from pathlib import Path

import openpyxl


def rows(sheet):
    values = sheet.values
    header = next(values)
    return [dict(zip(header, row)) for row in values]


def verify(directory):
    saved = json.loads((directory / "result.json").read_text(encoding="utf-8"))
    result = saved["result"]
    book = openpyxl.load_workbook(directory / "report.xlsx", read_only=True, data_only=True)
    checked = 0

    def compare(row, column, expected):
        nonlocal checked
        value = row[column]
        if expected is None:
            assert value in (None, "-", "—", "미산출"), (column, value)
        elif isinstance(expected, (int, float)):
            assert isinstance(value, (int, float)) and math.isclose(
                value, expected, rel_tol=1e-12, abs_tol=1e-12
            ), (column, value, expected)
        else:
            assert value == expected, (column, value, expected)
        checked += 1

    def metrics(row, part, bond, length):
        for name, field in [(length, "intercept"), ("평균 ECD (nm)", "ecd"),
                            ("면적 가중 ECD (nm)", "area_weighted_ecd"), ("ASTM 번호", "astm")]:
            compare(row, name, (part.get(field) or {}).get("value"))
        for field in ("BIF", "GPD", "IVL"):
            compare(row, field, ((bond or {}).get(field.lower()) or {}).get("value"))
        for name, field in [("계면 void 수", "void_count"), ("주변 pore 수", "pore_count")]:
            compare(row, name, (bond or {}).get(field))

    try:
        images = rows(book["이미지별"])
        summary = rows(book["결과 요약"])
        conditions = rows(book["조건 요약"])
        grains = {}
        for grain in rows(book["grain별 ECD"]):
            grains.setdefault((grain["이미지 id"], grain["부위"]), []).append(grain)
        weighted = {}
        assert len(images) == sum(len(im["parts"]) for im in result["images"])
        assert len(summary) == sum(len(group["parts"]) for group in result["conditions"])
        for im in result["images"]:
            for part in im["parts"]:
                row = next(r for r in images if r["이미지 id"] == im["ref"] and r["부위"] == part["label"])
                compare(row, "파일 이름", im["file_name"])
                compare(row, "조건", im["condition_name"])
                compare(row, "grain 수", part["grain_count"])
                correction = im["correction"]
                compare(row, "관찰각 (°)", correction["view_angle_deg"])
                source = "정면" if im["case"] == "case1" else "사진별" if correction["individual"] else "공통"
                compare(row, "관찰각 출처", source)
                target = 1 / math.sin(math.radians(row["관찰각 (°)"]))
                compare(row, "목표 세로 배율", target)
                compare(row, "장비 세로 배율", correction["device_factor"])
                compare(row, "세로 보정 배율", target / correction["device_factor"])
                compare(row, "픽셀 가로 (nm/px)", correction["px_w_nm"])
                compare(row, "픽셀 세로 (nm/px, 보정 포함)", correction["px_h_nm"])
                # 부위별 원자료에서 직접 계산한다. 잘린 grain은 가중치와 기여분도 비워 둔다.
                points = grains.get((im["ref"], part["label"]), [])
                complete = [g for g in points if g["잘림 (분포·평균에서 뺌)"] == "아니오"]
                assert len(complete) == part["grain_count"]
                area = math.fsum(g["넓이 (nm²)"] for g in complete)
                assert math.isclose(area, part["uncut_area_nm2"], rel_tol=1e-12)
                for g in points:
                    diameter = math.sqrt(4 * g["넓이 (nm²)"] / math.pi)
                    compare(g, "ECD (nm)", diameter)
                    w = g["넓이 (nm²)"] / area if g["잘림 (분포·평균에서 뺌)"] == "아니오" else None
                    compare(g, "면적 비중", w)
                    compare(g, "가중 기여분 (nm)", w * diameter if w is not None else None)
                if complete:
                    assert math.isclose(math.fsum(g["면적 비중"] for g in complete), 1, rel_tol=1e-12)
                    one = math.fsum(g["가중 기여분 (nm)"] for g in complete)
                    compare(row, "면적 가중 ECD (nm)", one)
                    compare(row, "평균 ECD (nm)", math.fsum(g["ECD (nm)"] for g in complete) / len(complete))
                    if im["included"]:
                        weighted.setdefault((im["condition_name"], im["case"], part["label"]), []).append(one)
                else:
                    assert part["area_weighted_ecd"] is None and part["ecd"] is None
                assert "Die ID " + im["die_id"] in row["확인 기록"]
                metrics(row, part, im["bond"], "평균 절편 합친 값 (nm)")
        for group in result["conditions"]:
            for part in group["parts"]:
                def find(items):
                    return next(r for r in items if r["조건"] == group["name"] and r["부위"] == part["label"])
                top, row = find(summary), find(conditions)
                compare(top, "장수", part["n"])
                metrics(top, part, group["bond"], "평균 절편 길이 (nm)")
                compare(row, "기준 조건", "공정 B")
                diff = part.get("comparison")
                compare(row, "기준 대비 차이 (nm)", diff["intercept"]["value"] if diff else None)
                calculated = weighted.get((group["name"], group["case"], part["label"]), [])
                compare(row, "면적 가중 ECD 산출 Die 수", len(calculated))
                avg = math.fsum(calculated) / len(calculated) if calculated else None
                compare(row, "면적 가중 ECD (nm)", avg)
                ref = weighted.get((row["기준 조건"], group["case"], part["label"]), [])
                delta = avg - math.fsum(ref) / len(ref) if diff and ref and avg is not None else None
                compare(row, "면적 가중 ECD 차이 (nm)", delta)
                values = [p["intercept"]["value"] for im in result["images"]
                          if im["condition_name"] == group["name"] for p in im["parts"]
                          if p["position"] == part["position"]]
                compare(row, "평균 절편 길이 (nm)", math.fsum(values) / len(values))
        appendix = "\n".join(str(x) for row in book["부록"].values for x in row if x)
        assert saved["title"] in appendix and f"결과 기록 {saved['version']}" in appendix
        if saved["version"] != result["result_version"]:
            assert "동일 시험선 대조 1건" in appendix
        print(f"Excel 셀 {checked}개와 제목·결과 기록 대조 통과")
    finally:
        book.close()


if __name__ == "__main__":
    verify(Path(sys.argv[1]))
