"""pg_report 예시 보고서 대조 도구(개발용).

예시 자료(합성)로 HTML·Excel 보고서를 만들고(cargo run --example make_sample),
html.parser와 openpyxl로 다시 읽어 Rust 시험과 같은 대조를 한다.

  1. HTML에 외부 주소(http:, https:, // 로 시작하는 src·href)와 스크립트가 없다.
  2. HTML 태그 짝이 맞는다(void 요소와 SVG의 <.../> 제외).
  3. HTML 조건 표·차이 표·접합면 표의 숫자 = Excel 원값을 pg_compare 표시 규칙으로 반올림한 글자.
     Excel 칸의 표시 형식 자릿수도 HTML 글자의 자릿수와 같다.

결과 파일은 %TEMP%\\pg_report_check\\ 에 남기므로 report.html을 브라우저로 열어 눈으로 확인할 수 있다.

쓰는 법:
  python tools/check_report.py            # 예시 자료(example)
  python tools/check_report.py minimal    # 조건 1개·이미지 1장
  python tools/check_report.py --open     # 끝나면 기본 브라우저로 연다
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import webbrowser
from decimal import ROUND_HALF_UP, Decimal
from html.parser import HTMLParser
from pathlib import Path

import openpyxl

ROOT = Path(__file__).resolve().parent.parent
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
SIG = 3
MAX_DEC = 12


# ---------------------------------------------------------------------------
# pg_compare::format 와 같은 표시 규칙
# ---------------------------------------------------------------------------

def _exp(x: float) -> int:
    return Decimal(repr(abs(x))).adjusted()


def decimals_for(values: list[float]) -> int:
    m = max((abs(v) for v in values), default=0.0)
    if m == 0.0:
        return 0
    return max(0, min(MAX_DEC, SIG - 1 - _exp(m)))


def fixed(x: float, d: int, shift: int = 0) -> str:
    q = Decimal(repr(x)).scaleb(shift).quantize(Decimal(1).scaleb(-d), rounding=ROUND_HALF_UP)
    s = f"{q:f}"
    if s.startswith("-") and set(s[1:]) <= {"0", "."}:
        s = s[1:]
    return s


def texts(unit: str, values: list[float]) -> list[str]:
    if unit in ("nm", "ratio"):
        d = decimals_for(values)
        return [fixed(v, d) for v in values]
    if unit in ("percent", "pp"):
        return [fixed(v, 1, 2) for v in values]
    return [fixed(v, 0) for v in values]


def signed(t: str) -> str:
    if t.startswith("-") or set(t) <= {"0", "."}:
        return t
    return "+" + t


def fmt_decimals(code: str) -> int | None:
    if code == "General":
        return None
    if "." in code:
        tail = code.split(".", 1)[1]
        return len(tail) - len(tail.lstrip("0"))
    return 0


# ---------------------------------------------------------------------------
# HTML 읽기
# ---------------------------------------------------------------------------

class Reader(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.stack: list[str] = []
        self.errors: list[str] = []
        self.links: list[str] = []
        self.scripts = 0
        self.rows: list[dict] = []  # {"table": class, "attrs": {...}, "fields": {...}}
        self.table: list[str] = []
        self.row: dict | None = None
        self.field: str | None = None
        self.buf = ""

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        for k in ("src", "href"):
            if k in a and a[k] is not None:
                self.links.append(a[k])
        if tag == "script":
            self.scripts += 1
        if tag == "table":
            self.table.append(a.get("class") or "")
        if tag == "tr" and "data-case" in a:
            self.row = {"table": self.table[-1] if self.table else "", "attrs": a, "fields": {}}
        if "data-f" in a and self.row is not None:
            self.field = a["data-f"]
            self.buf = ""
        if tag not in VOID:
            self.stack.append(tag)

    def handle_startendtag(self, tag, attrs):
        a = dict(attrs)
        for k in ("src", "href"):
            if k in a and a[k] is not None:
                self.links.append(a[k])

    def handle_endtag(self, tag):
        if tag in VOID:
            return
        if not self.stack or self.stack[-1] != tag:
            self.errors.append(f"</{tag}> 가 열린 태그 {self.stack[-1:]} 와 맞지 않음 (줄 {self.getpos()[0]})")
            if tag in self.stack:
                while self.stack and self.stack.pop() != tag:
                    pass
            return
        self.stack.pop()
        if self.field is not None and self.row is not None:
            self.row["fields"][self.field] = self.buf
            self.field = None
        if tag == "tr" and self.row is not None:
            self.rows.append(self.row)
            self.row = None
        if tag == "table" and self.table:
            self.table.pop()

    def handle_data(self, data):
        if self.field is not None:
            self.buf += data


# ---------------------------------------------------------------------------

CASE = {"case1": "CASE 1", "case2": "CASE 2"}
POS = {"single": "단독 pad", "upper": "위 pad", "lower": "아래 pad"}


def check(out_dir: Path) -> int:
    html = (out_dir / "report.html").read_text(encoding="utf-8")
    r = Reader()
    r.feed(html)
    r.close()
    problems: list[str] = []
    if r.stack:
        problems.append(f"닫히지 않은 태그: {r.stack}")
    problems += r.errors
    if r.scripts:
        problems.append(f"script 태그 {r.scripts}개")
    for link in r.links:
        low = link.lower()
        if low.startswith(("http:", "https:", "//")):
            problems.append(f"외부 주소: {link}")
    for bad in ("http://", "https://", "url("):
        if bad in html.lower():
            problems.append(f"HTML에 '{bad}' 글자가 있음")

    wb = openpyxl.load_workbook(out_dir / "report.xlsx")
    ws = wb["조건 요약"]
    head = {c.value: i for i, c in enumerate(ws[1])}
    rows = {}
    for row in ws.iter_rows(min_row=2):
        rows[(row[head["CASE"]].value, row[head["pad 위치"]].value, row[head["조건"]].value)] = row

    def num(row, name):
        v = row[head[name]].value
        return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None

    compared = 0
    for tr in (x for x in r.rows if x["table"] in ("cond", "diff")):
        a = tr["attrs"]
        key = (CASE[a["data-case"]], POS[a["data-pos"]], a["data-cond"])
        row = rows.get(key)
        if row is None:
            problems.append(f"Excel에 {key} 행이 없음")
            continue
        f = tr["fields"]
        if tr["table"] == "cond":
            vals = [num(row, c) for c in ("평균 절편 길이 (nm)", "95% 하한 (nm)", "95% 상한 (nm)", "추정 정밀도 반폭 (nm)")]
            vals = [v for v in vals if v is not None]
            want = texts("nm", vals)
            names = ["mean", "lo", "hi", "hw"]
            for n_, w in zip(names, want):
                compared += 1
                if f.get(n_) != w:
                    problems.append(f"{key} {n_}: HTML {f.get(n_)!r} / Excel {w!r}")
            if want:
                code = row[head["평균 절편 길이 (nm)"]].number_format
                d = len(want[0].split(".")[1]) if "." in want[0] else 0
                if fmt_decimals(code) != d:
                    problems.append(f"{key} 평균 칸 표시 형식 {code!r}의 자릿수가 {d}가 아님")
            for n_, cols, unit in (
                ("h", ("가로 평균 (nm)", "가로 하한 (nm)", "가로 상한 (nm)"), "nm"),
                ("v", ("세로 평균 (nm)", "세로 하한 (nm)", "세로 상한 (nm)"), "nm"),
                ("aspect", ("세로/가로", "세로/가로 하한", "세로/가로 상한"), "ratio"),
                ("ecd", ("평균 ECD (nm)", "ECD 하한 (nm)", "ECD 상한 (nm)"), "nm"),
            ):
                vals = [v for v in (num(row, c) for c in cols) if v is not None]
                w = texts(unit, vals)[0] if vals else "미산출"
                compared += 1
                if f.get(n_) != w:
                    problems.append(f"{key} {n_}: HTML {f.get(n_)!r} / Excel {w!r}")
        else:
            vals = [num(row, c) for c in ("기준 대비 차이 (nm)", "차이 하한 (nm)", "차이 상한 (nm)", "차이 반폭 (nm)")]
            vals = [v for v in vals if v is not None]
            want = texts("nm", vals)
            for n_, w in zip(["d", "dlo", "dhi"], want):
                compared += 1
                if f.get(n_) != w:
                    problems.append(f"{key} {n_}: HTML {f.get(n_)!r} / Excel {w!r}")
            rel = num(row, "변화율 (참고)")
            if rel is not None:
                compared += 1
                w = signed(texts("percent", [rel])[0]) + "%"
                if f.get("rel") != w:
                    problems.append(f"{key} rel: HTML {f.get('rel')!r} / Excel {w!r}")

    wsb = wb["접합면 지표(조건)"]
    bhead = {c.value: i for i, c in enumerate(wsb[1])}
    brows = {(row[bhead["CASE"]].value, row[bhead["조건"]].value): row for row in wsb.iter_rows(min_row=2)}
    for tr in (x for x in r.rows if x["table"] == "bond"):
        a = tr["attrs"]
        key = (CASE[a["data-case"]], a["data-cond"])
        row = brows.get(key)
        if row is None:
            problems.append(f"접합면 지표 Excel에 {key} 행이 없음")
            continue
        v = row[bhead["BIF"]].value
        if isinstance(v, float):
            compared += 1
            w = texts("percent", [v])[0]
            if tr["fields"].get("bif") != w:
                problems.append(f"{key} BIF: HTML {tr['fields'].get('bif')!r} / Excel {w!r}")

    print(f"HTML {len(html):,} 글자, 대조한 숫자 {compared}개, 시트 {len(wb.sheetnames)}개: {', '.join(wb.sheetnames)}")
    if problems:
        print("문제:")
        for p in problems:
            print("  -", p)
        return 1
    print("문제 없음: 외부 주소 없음, 태그 짝 맞음, HTML·Excel 숫자 같음.")
    return 0


def main() -> int:
    # --dir <폴더>: 프로그램(cu-pad-grain.exe)에서 저장한 report.html·report.xlsx를 그대로 대조한다.
    if "--dir" in sys.argv:
        i = sys.argv.index("--dir")
        if i + 1 >= len(sys.argv):
            print("--dir 뒤에 report.html과 report.xlsx가 든 폴더를 주세요.")
            return 2
        return check(Path(sys.argv[i + 1]))
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    kind = args[0] if args else "example"
    out_dir = Path(tempfile.gettempdir()) / "pg_report_check" / kind
    out_dir.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target" / "agent-report"))
    cmd = ["cargo", "run", "-q", "-p", "pg_report", "--example", "make_sample", "--", str(out_dir), kind]
    print("실행:", " ".join(cmd))
    res = subprocess.run(cmd, cwd=ROOT, env=env)
    if res.returncode != 0:
        print("예시 보고서를 만들지 못했습니다.")
        return res.returncode
    code = check(out_dir)
    print(f"브라우저로 열어 보기: {out_dir / 'report.html'}")
    if "--open" in sys.argv:
        webbrowser.open((out_dir / "report.html").as_uri())
    return code


if __name__ == "__main__":
    sys.exit(main())
