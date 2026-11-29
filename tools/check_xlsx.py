#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_xlsx가 만든 Excel 파일을 openpyxl로 읽어 대조한다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법(프로젝트 폴더에서):
    python tools/check_xlsx.py                   예제를 cargo로 만들어 확인한다
    python tools/check_xlsx.py --rows 20000      '큰 표' 시트의 행 수를 바꾼다(기본 2000)
    python tools/check_xlsx.py --file <경로>      이미 만든 예제 파일을 확인한다(만들 때 준 --rows와 같은 값을 준다)
    python tools/check_xlsx.py --excel           openpyxl 확인 뒤 이 PC의 Excel(COM)로도 열어 본다(Windows, Excel 필요)

하는 일
    1. `cargo run -p pg_xlsx --example sample -- <파일> --rows N`으로 예제를 만든다(crates/pg_xlsx/examples/sample.rs).
    2. zipfile로 부품 목록과 CRC를 확인하고, 모든 XML 부품이 잘 짜인 XML인지, 수식(<f>)이 없는지 본다.
    3. openpyxl로 읽어(경고가 하나라도 나면 실패) 모든 칸의 값·종류·표시 형식·굵게·배경·테두리·줄 바꿈·맞춤,
       열 폭, 고정 행, 병합, 자동 필터, 시트 이름과 순서, 문서 속성을 아래 기대값과 견준다.
       기대값에 없는 칸이 파일에 있어도 실패다.
    4. (--excel) Excel을 보이지 않게 띄워 읽기 전용으로 열고, 시트 이름과 몇 칸의 값을 읽는다.
       Excel이 파일을 고쳐서 열었는지(복구) 확인한다. 띄운 Excel은 PID로 끝낸다.

openpyxl 3.1은 Excel의 `_xHHHH_` 표기를 풀지 않고 'x005F_'만 지운다. 그래서 문자열은 두 번 견준다:
openpyxl이 돌려준 값은 "openpyxl이 읽을 꼴"과, 공유 문자열 표를 직접 Excel 방식으로 푼 값은 원래 문자열과.
기대값은 sample.rs의 내용과 같아야 한다. sample.rs를 고치면 여기도 함께 고친다.
빌드 폴더는 환경 변수 CARGO_TARGET_DIR을 따른다(없으면 target\\agent-xlsx).
"""

import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import warnings
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HEADER_FILL = "FFDDEBF7"
WARN_FILL = "FFFCE4D6"

EXPECTED_PARTS_HEAD = [
    "[Content_Types].xml",
    "_rels/.rels",
    "docProps/core.xml",
    "docProps/app.xml",
    "xl/workbook.xml",
    "xl/_rels/workbook.xml.rels",
]


class Checker:
    """확인 결과를 모아 두었다가 끝에 요약한다."""

    def __init__(self):
        self.passed = 0
        self.failed = []

    def check(self, ok, what):
        if ok:
            self.passed += 1
        else:
            self.failed.append(what)
            if len(self.failed) <= 50:
                print(f"  [실패] {what}")


# ---------------------------------------------------------------------------
# 기대값 (sample.rs와 같은 내용)
# ---------------------------------------------------------------------------


def col_width(chars):
    """sample.rs가 준 글자 수 -> 파일에 적힌 폭(ECMA-376 식, 숫자 폭 7픽셀)."""
    return math.trunc((chars * 7 + 5) / 7 * 256) / 256


def C(value, fmt="General", bold=False, fill=None, border=None, wrap=False, right=False):
    return dict(value=value, fmt=fmt, bold=bold, fill=fill, border=border, wrap=wrap, right=right)


def H(text):
    """머리글 칸."""
    return C(text, bold=True, fill=HEADER_FILL, border="thin")


def special_cells():
    return [
        ("수식처럼 보이는 글 =", C("=SUM(A1:A2)")),
        ("수식처럼 보이는 글 +", C("+1")),
        ("수식처럼 보이는 글 -", C("-1")),
        ("수식처럼 보이는 글 @", C("@SUM(1)")),
        ("앞뒤 공백", C("  앞뒤 공백  ")),
        ("탭으로 시작", C("\t탭으로 시작")),
        ("줄바꿈", C("줄\n바꿈", wrap=True)),
        ("CR LF", C("CR\r\nLF")),
        ("제어 문자", C("제어\x01\x08\x0b\x1f문자")),
        ("_x 꼴 그대로", C("_x0041_ 그대로")),
        ("_x005F_ 그대로", C("_x005F_")),
        ("이모지", C("😀👍🏽 이모지")),
        ("XML 특수 글자", C("<b>&amp;\"'</b> ]]>")),
        ("U+FFFE", C("￾")),
        ("32767자 한글", C("가" * 32767)),
        ("32767자 이모지 포함", C("a" * 32765 + "😀")),
        ("0.1", C(0.1)),
        ("1/3", C(1.0 / 3.0)),
        ("1e300", C(1e300)),
        ("-1e-300", C(-1e-300)),
        ("f64 최대", C(sys.float_info.max)),
        ("f64 최소 정규", C(sys.float_info.min)),
        ("-0", C(0)),
        ("큰 수", C(123456789012345.0)),
        ("2^53", C(9007199254740992)),
        ("음의 정수", C(-42)),
        ("Fixed(0)", C(2.5, fmt="0")),
        ("Fixed(2)", C(2.5, fmt="0.00")),
        ("Fixed(5)", C(2.5, fmt="0.00000")),
        ("Fixed(31)", C(2.5, fmt="0." + "0" * 30)),
        ("Percent(0)", C(0.125, fmt="0%")),
        ("Percent(2)", C(0.125, fmt="0.00%")),
        ("Thousands", C(-1234567.0, fmt="#,##0")),
        ("거짓", C(False)),
        ("꾸밈만 있는 빈 칸", C(None, fill=WARN_FILL)),
        ("굵게+오른쪽+줄바꿈", C("모두", bold=True, wrap=True, right=True)),
        ("머리글+주의", C("주황 배경", bold=True, fill=WARN_FILL, border="thin")),
    ]


def expected_book(big_rows):
    """시트 이름 -> 기대값 사전."""
    sheets = []

    # 1. 조건 요약
    cells = {"A1": C("Cu pad grain size 비교 (합성 예제)", bold=True)}
    for col, h in zip("ABCDE", ["조건", "die 수", "평균 절편 (µm)", "기준 대비", "판정"]):
        cells[f"{col}2"] = H(h)
    rows = [
        ("기준 (A)", 12, 1.23456, 0.0, "기준"),
        ("B: 어닐 300°C", 10, 1.5, 0.2150449, "커짐"),
        ("C: 어닐 350°C", 8, 1.75, 0.4175, "커짐"),
        ("D", 0, None, None, "die 없음"),
    ]
    for i, (name, dies, mean, diff, verdict) in enumerate(rows):
        r = 3 + i
        cells[f"A{r}"] = C(name)
        cells[f"B{r}"] = C(dies)
        cells[f"C{r}"] = C(mean, fmt="0.000") if mean is not None else C("미산출", fill=WARN_FILL)
        if diff is not None:
            cells[f"D{r}"] = C(diff, fmt="0.0%")
        cells[f"E{r}"] = C(verdict, fill=WARN_FILL) if dies == 0 else C(verdict, wrap=True)
    cells["A7"] = C("주: 줄바꿈이\n있는 메모", wrap=True)
    cells["C8"] = C(1234567.891, fmt="#,##0")
    cells["D8"] = C("오른쪽", right=True)
    cells["E8"] = C(True)
    sheets.append(dict(
        name="조건 요약",
        cells=cells,
        widths={"A": 18, "B": 8, "C": 14, "D": 12, "E": 30},
        freeze="A3",
        merges={"A1:E1", "A7:E7"},
        autofilter="A2:E6",
    ))

    # 2. 특수 문자 & 숫자
    cells = {"A1": H("항목"), "B1": H("값")}
    for i, (label, cell) in enumerate(special_cells()):
        cells[f"A{i + 2}"] = C(label)
        cells[f"B{i + 2}"] = cell
    sheets.append(dict(name="특수 문자 & 숫자", cells=cells, widths={"A": 24, "B": 40},
                       freeze=None, merges=set(), autofilter=None))

    # 3. 큰 표 (규칙으로 만든다: 칸 사전을 만들지 않고 함수로 기대값을 낸다)
    sheets.append(dict(name="큰 표", rule=big_rows, widths={}, freeze="A2", merges=set(),
                       autofilter=f"A1:J{big_rows + 1}"))

    # 4. 빈 시트
    sheets.append(dict(name="빈 시트", cells={}, widths={}, freeze=None, merges=set(), autofilter=None))
    return sheets


def big_cell(row, col, big_rows):
    """'큰 표'의 (1부터 세는 행, 1부터 세는 열) 기대값. 없으면 None."""
    if row == 1:
        return H("번호" if col == 1 else f"값{col - 1}") if col <= 10 else None
    r = row - 1
    if r > big_rows or col > 10:
        return None
    if col == 1:
        return C(r)
    c = col - 1
    if c == 9 and r % 7 == 0:
        return C(f"t{r}")
    return C((r * 10.0 + c) / 8.0, fmt="0.000")


# ---------------------------------------------------------------------------
# 확인
# ---------------------------------------------------------------------------

ESCAPED = re.compile(r"_x([0-9A-Fa-f]{4})_")
FORBIDDEN = re.compile("[\x00-\x08\x0b\x0c\x0e-\x1f\r￾￿]")


def excel_unescape(s):
    """Excel이 읽는 방식: `_xHHHH_`를 그 글자로 푼다."""
    return ESCAPED.sub(lambda m: chr(int(m.group(1), 16)), s)


def excel_escape(s):
    """pg_xlsx가 적어야 하는 꼴(독립 구현): `_xHHHH_` 꼴 앞의 `_`는 `_x005F_`, 쓸 수 없는 글자와 CR은 `_xHHHH_`."""
    s = ESCAPED.sub(lambda m: "_x005F_" + m.group(0)[1:], s)
    return FORBIDDEN.sub(lambda m: f"_x{ord(m.group(0)):04X}_", s)


def openpyxl_view(s):
    """openpyxl 3.1이 공유 문자열을 읽는 방식: `_xHHHH_`는 풀지 않고 'x005F_'만 지운다."""
    return excel_escape(s).replace("x005F_", "")


def check_package(path, ck):
    print("[1] ZIP 꾸러미와 XML")
    with zipfile.ZipFile(path) as z:
        ck.check(z.testzip() is None, "zipfile.testzip: CRC 오류")
        names = z.namelist()
        ck.check(names[: len(EXPECTED_PARTS_HEAD)] == EXPECTED_PARTS_HEAD, f"부품 순서: {names[:6]}")
        sheets = [n for n in names if n.startswith("xl/worksheets/")]
        ck.check(sheets == [f"xl/worksheets/sheet{i}.xml" for i in range(1, 5)], f"시트 부품: {sheets}")
        ck.check("xl/styles.xml" in names and "xl/sharedStrings.xml" in names, "styles·sharedStrings 부품")
        for n in names:
            data = z.read(n)
            try:
                root = ET.fromstring(data)
            except ET.ParseError as e:
                ck.check(False, f"{n}: XML이 잘못되었다: {e}")
                continue
            ck.check(data.startswith(b'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'), f"{n}: XML 선언")
            if n.startswith("xl/worksheets/"):
                ns = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
                ck.check(root.find(f".//{ns}f") is None, f"{n}: 수식이 있다")
            if n == "docProps/core.xml":
                ck.check(b"modified" not in data, "core.xml에 수정 시각이 있다")
        for info in z.infolist():
            ck.check(info.date_time == (1980, 1, 1, 0, 0, 0), f"{info.filename}: ZIP 시각이 고정값이 아니다")


def style_of(cell):
    fill = None
    if cell.fill is not None and cell.fill.fill_type == "solid":
        fill = cell.fill.fgColor.rgb
    return dict(
        fmt=cell.number_format,
        bold=bool(cell.font.b),
        fill=fill,
        border=cell.border.bottom.style if cell.border and cell.border.bottom else None,
        wrap=bool(cell.alignment.wrap_text),
        right=cell.alignment.horizontal == "right",
    )


def same_value(got, want):
    if want is None:
        return got is None
    if isinstance(want, bool):
        return isinstance(got, bool) and got == want
    if isinstance(want, (int, float)):
        return isinstance(got, (int, float)) and not isinstance(got, bool) and float(got) == float(want)
    if isinstance(want, str):
        return isinstance(got, str) and got == openpyxl_view(want)
    return False


def check_shared_strings(path, big_rows, ck):
    """공유 문자열 표를 직접 읽어 Excel 방식으로 풀면 기대한 문자열 모음과 꼭 같아야 한다."""
    ns = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
    with zipfile.ZipFile(path) as z:
        root = ET.fromstring(z.read("xl/sharedStrings.xml"))
    got = []
    for si in root.findall(f"{ns}si"):
        t = si.find(f"{ns}t")
        got.append(excel_unescape(t.text or ""))
    want = set()
    for exp in expected_book(big_rows):
        if "rule" in exp:
            for r in range(1, big_rows + 2):
                for c in range(1, 11):
                    cell = big_cell(r, c, big_rows)
                    if isinstance(cell["value"], str):
                        want.add(cell["value"])
        else:
            want.update(c["value"] for c in exp["cells"].values() if isinstance(c["value"], str))
    ck.check(len(got) == len(set(got)), "공유 문자열에 중복이 있다")
    missing = want - set(got)
    extra = set(got) - want
    ck.check(not missing and not extra,
             f"공유 문자열(Excel 방식으로 푼 값): 빠짐 {[short(s) for s in missing]}, 남음 {[short(s) for s in extra]}")


def short(v):
    s = repr(v)
    return s if len(s) <= 60 else s[:57] + "..."


def check_openpyxl(path, big_rows, ck):
    print("[2] openpyxl로 읽기")
    from openpyxl import load_workbook

    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        wb = load_workbook(path)
    ck.check(not caught, f"openpyxl 경고: {[str(w.message) for w in caught]}")

    ck.check(wb.properties.title == "Cu pad grain size 예제", f"제목: {wb.properties.title!r}")
    ck.check(wb.properties.creator == "pg_xlsx 예제", f"작성자: {wb.properties.creator!r}")
    created = wb.properties.created
    ck.check(created is not None and created.isoformat().startswith("2026-11-27T09:30:00"), f"만든 시각: {created!r}")

    expected = expected_book(big_rows)
    ck.check(wb.sheetnames == [s["name"] for s in expected], f"시트 이름: {wb.sheetnames}")
    for exp in expected:
        if exp["name"] not in wb.sheetnames:
            continue
        ws = wb[exp["name"]]
        print(f"  시트 '{exp['name']}'")
        if "rule" in exp:
            get = lambda r, c: big_cell(r, c, exp["rule"])  # noqa: E731
        else:
            def get(r, c, cells=exp["cells"]):
                from openpyxl.utils import get_column_letter
                return cells.get(f"{get_column_letter(c)}{r}")

        # 파일의 모든 칸을 기대값과 견준다(기대값에 없는 칸이 있어도 실패).
        seen = 0
        for row in ws.iter_rows():
            for cell in row:
                want = get(cell.row, cell.column)
                st = style_of(cell)
                if want is None:
                    plain = st == dict(fmt="General", bold=False, fill=None, border=None, wrap=False, right=False)
                    ck.check(cell.value is None and plain,
                             f"{exp['name']}!{cell.coordinate}: 기대하지 않은 칸 {short(cell.value)} {st}")
                    continue
                seen += 1
                ck.check(cell.data_type != "f", f"{exp['name']}!{cell.coordinate}: 수식")
                ck.check(same_value(cell.value, want["value"]),
                         f"{exp['name']}!{cell.coordinate}: 값 {short(cell.value)} != {short(want['value'])}")
                for k in ("fmt", "bold", "fill", "border", "wrap", "right"):
                    ck.check(st[k] == want[k],
                             f"{exp['name']}!{cell.coordinate}: {k} {st[k]!r} != {want[k]!r}")
        if "rule" in exp:
            n_expected = 10 * (exp["rule"] + 1)
        else:
            n_expected = len(exp["cells"])
        ck.check(seen == n_expected, f"{exp['name']}: 칸 수 {seen} != {n_expected}")

        widths = {k: v.width for k, v in ws.column_dimensions.items() if v.customWidth}
        want_w = {k: col_width(v) for k, v in exp["widths"].items()}
        ck.check(widths == want_w, f"{exp['name']}: 열 폭 {widths} != {want_w}")
        ck.check(ws.freeze_panes == exp["freeze"], f"{exp['name']}: 고정 {ws.freeze_panes!r} != {exp['freeze']!r}")
        merges = {str(r) for r in ws.merged_cells.ranges}
        ck.check(merges == exp["merges"], f"{exp['name']}: 병합 {merges} != {exp['merges']}")
        ck.check(ws.auto_filter.ref == exp["autofilter"],
                 f"{exp['name']}: 자동 필터 {ws.auto_filter.ref!r} != {exp['autofilter']!r}")


# ---------------------------------------------------------------------------
# Excel(COM)
# ---------------------------------------------------------------------------

EXCEL_PS = r"""
$ErrorActionPreference = 'Stop'
$path = $env:XLSX_CHECK_PATH
$before = @(Get-Process -Name EXCEL -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$x = New-Object -ComObject Excel.Application
$after = @(Get-Process -Name EXCEL -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$mine = @($after | Where-Object { $before -notcontains $_ })
# 시간이 넘으면 파이썬 쪽에서 끝낼 수 있게 PID를 먼저 적어 둔다.
Set-Content -Path $env:XLSX_CHECK_PIDFILE -Value ($mine -join ',') -Encoding ascii
$out = [ordered]@{ pid = $mine }
try {
    $x.Visible = $false
    $x.DisplayAlerts = $false
    $x.AutomationSecurity = 3
    # 알림을 끈 채 열면, 고쳐야 할 곳이 있는 파일은 Open이 예외를 낸다
    # (겹친 병합을 일부러 넣은 파일로 확인했다).
    $wb = $x.Workbooks.Open($path, 0, $true)
    $out.name = $wb.Name
    $out.sheets = @($wb.Worksheets | ForEach-Object { $_.Name })
    $s1 = $wb.Worksheets.Item(1)
    $s2 = $wb.Worksheets.Item(2)
    $out.a1 = $s1.Range('A1').Text
    $out.c3 = $s1.Range('C3').Text
    $out.d4 = $s1.Range('D4').Text
    $out.c8 = $s1.Range('C8').Text
    $out.b2 = [string]$s2.Range('B2').Value2
    $out.b9 = [string]$s2.Range('B9').Value2
    $out.b10 = [string]$s2.Range('B10').Value2
    $out.b11 = [string]$s2.Range('B11').Value2
    $out.b2_hasformula = $s2.Range('B2').HasFormula
    $out.b16_len = ([string]$s2.Range('B16').Value2).Length
    $out.b17_len = ([string]$s2.Range('B17').Value2).Length
    $out.b20 = [string]$s2.Range('B20').Value2
    $out.merge = $s1.Range('A1').MergeArea.Address($false, $false)
    $out.filter = $s1.AutoFilterMode
    $wb.Close($false)
} catch {
    $out.error = $_.Exception.Message
} finally {
    $x.Quit()
    [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($x)
}
$out | ConvertTo-Json -Compress
"""


def check_excel(path, ck):
    print("[3] Excel(COM)로 열기")
    if os.name != "nt":
        ck.check(False, "Excel 확인은 Windows에서만 된다")
        return
    pidfile = Path(tempfile.mkdtemp(prefix="check_xlsx_pid_")) / "excel.pid"
    env = dict(os.environ, XLSX_CHECK_PATH=str(Path(path).resolve()), XLSX_CHECK_PIDFILE=str(pidfile))

    def kill_ours():
        try:
            ids = [p for p in pidfile.read_text(encoding="ascii").strip().split(",") if p.strip().isdigit()]
        except OSError:
            ids = []
        for pid in ids:
            subprocess.run(["taskkill", "/PID", pid.strip(), "/F"], capture_output=True)
        shutil.rmtree(pidfile.parent, ignore_errors=True)

    try:
        r = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", EXCEL_PS],
                           capture_output=True, env=env, timeout=180)
    except subprocess.TimeoutExpired:
        kill_ours()
        ck.check(False, "Excel이 3분 안에 끝나지 않았다(대화 상자가 떴을 수 있다). 띄운 Excel은 끝냈다")
        return
    kill_ours()
    text = r.stdout.decode("utf-8", "replace").strip() or r.stdout.decode("cp949", "replace").strip()
    try:
        info = json.loads(text.splitlines()[-1])
    except (ValueError, IndexError):
        ck.check(False, f"Excel 결과를 읽지 못했다: {text!r} {r.stderr.decode('cp949', 'replace')!r}")
        return
    if "error" in info:
        ck.check(False, f"Excel 오류: {info['error']}")
        return
    print(f"  Excel이 연 이름: {info['name']!r}, 시트 {info['sheets']}")
    name = info["name"]
    ck.check(name == Path(path).name, f"Excel이 파일을 고쳐서 연 것 같다(이름: {name!r})")
    ck.check(info["sheets"] == ["조건 요약", "특수 문자 & 숫자", "큰 표", "빈 시트"], f"Excel 시트: {info['sheets']}")
    ck.check(info["a1"] == "Cu pad grain size 비교 (합성 예제)", f"Excel A1: {info['a1']!r}")
    ck.check(info["c3"] == "1.235", f"Excel C3 표시: {info['c3']!r}")
    ck.check(info["d4"] == "21.5%", f"Excel D4 표시: {info['d4']!r}")
    ck.check(info["c8"] == "1,234,568", f"Excel C8 표시: {info['c8']!r}")
    ck.check(info["b2"] == "=SUM(A1:A2)" and info["b2_hasformula"] is False, f"Excel B2: {info['b2']!r}")
    ck.check(info["b9"] == "CR\r\nLF", f"Excel B9(CR LF): {info['b9']!r}")
    ck.check(info["b10"] == "제어\x01\x08\x0b\x1f문자", f"Excel B10(제어 문자): {info['b10']!r}")
    ck.check(info["b11"] == "_x0041_ 그대로", f"Excel B11(_x 꼴): {info['b11']!r}")
    ck.check(info["b16_len"] == 32767 and info["b17_len"] == 32767,
             f"Excel 긴 문자열 길이: {info['b16_len']}, {info['b17_len']}")
    ck.check(info["b20"] == "1E+300", f"Excel B20(1e300): {info['b20']!r}")
    ck.check(info["merge"] == "A1:E1", f"Excel 병합: {info['merge']!r}")
    ck.check(info["filter"] is True, "Excel 자동 필터")


def build_sample(out, rows):
    env = dict(os.environ)
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target" / "agent-xlsx"))
    cmd = ["cargo", "run", "-q", "-p", "pg_xlsx", "--example", "sample", "--", str(out), "--rows", str(rows)]
    r = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True)
    if r.returncode != 0:
        print(r.stdout.decode("utf-8", "replace"))
        print(r.stderr.decode("utf-8", "replace"))
        sys.exit("예제를 만들지 못했습니다.")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rows", type=int, default=2000, help="'큰 표' 시트의 자료 행 수")
    ap.add_argument("--file", help="이미 만든 예제 파일")
    ap.add_argument("--excel", action="store_true", help="Excel(COM)로도 열어 본다")
    args = ap.parse_args()

    work = None
    if args.file:
        path = Path(args.file)
    else:
        work = Path(tempfile.mkdtemp(prefix="check_xlsx_"))
        path = work / "sample.xlsx"
        build_sample(path, args.rows)
    print(f"파일: {path} ({path.stat().st_size} 바이트)")
    ck = Checker()
    try:
        check_package(path, ck)
        check_shared_strings(path, args.rows, ck)
        check_openpyxl(path, args.rows, ck)
        if args.excel:
            check_excel(path, ck)
    finally:
        if work is not None:
            shutil.rmtree(work, ignore_errors=True)
    print(f"\n통과 {ck.passed}개, 실패 {len(ck.failed)}개")
    sys.exit(1 if ck.failed else 0)


if __name__ == "__main__":
    main()
