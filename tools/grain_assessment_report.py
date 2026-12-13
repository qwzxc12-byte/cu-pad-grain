"""Static local comparison report. IDs and model names are escaped, images use fixed relative paths."""
from html import escape

from grain_assessment import METHODS


STYLE = """
* { box-sizing:border-box }
body { margin:2rem auto 5rem; max-width:1040px; padding:0 1.4rem; font:15px/1.65 'Malgun Gothic',sans-serif;
       color:#192230; word-break:keep-all; overflow-wrap:anywhere; font-variant-numeric:tabular-nums }
h1 { font-size:2rem; margin:0 } h2 { font-size:1.3rem; margin:2rem 0 .5rem }
h3 { font-size:1rem; margin:1.4rem 0 .4rem } p { margin:.5rem 0; color:#465263 }
aside { border-left:4px solid #ce8200; padding:1rem; background:#fff6e6; margin:1rem 0 }
aside ul { margin:.4rem 0 0; padding-left:1.4rem } section { border-top:1px solid #abb7c6; margin-top:1.6rem }
div { overflow-x:auto } table { width:100%; border-collapse:collapse; margin:.8rem 0; font-size:14px }
th,td { text-align:right; padding:8px; border-bottom:1px solid #dae1ea; white-space:nowrap }
th:first-child { text-align:left; white-space:normal } thead { background:#eef3f8 }
nav { display:flex; flex-wrap:wrap; gap:1.5rem; margin:1rem 0 } a { color:#04579d; text-underline-offset:3px }
img { display:block; max-width:100%; margin:10px auto } code { font-size:.9em }
summary { padding:10px 0; cursor:pointer; font-weight:700; color:#04579d }
details { border-top:1px solid #dae1ea } dd { margin:0 0 .6rem; font-family:monospace }
@media print { body { margin:0; font-size:10pt } nav { display:none } tr,figure,img { break-inside:avoid }
  table { font-size:8pt } th,td { padding:3px; white-space:normal } details { break-before:page } }
"""
TREND = {"same":"동일", "mixed":"지표 엇갈림", "better":"개선", "worse":"악화", "incomplete":"측정 불완전"}
LABELS = {"reviewed":"검수", "before":"기준", "after":"후보"}
BANDS = {"small":"소형", "middle":"중형", "large":"대형"}
COVERAGE = {"small_complete": "소형 · 전체 포함", "small_partial": "소형 · 일부 제외",
            "px_1_3": "전체 · 1~3 px", "px_4_15": "전체 · 4~15 px", "px_16_up": "전체 · 16 px 이상"}


def label_coverage(report):
    if not report.get("label_coverage"):
        return ""
    return ("<p>같은 결정립 번호의 일부가 ROI 가장자리 또는 불확실 영역에서 빠지면 일부 제외로 표시합니다. "
            "첫 두 행은 소형을 나눈 결과입니다. 나머지는 모든 검수 결정립을 유효 화소 수로 나눴습니다.</p>"
            + table("라벨 포함 범위와 유효 면적별 검출 재현율",
                    ["검수 구간", "검수 수", "기준 대응", "기준 재현율", "후보 대응", "후보 재현율"],
                    [(COVERAGE[k], g["reviewed"], g["before"]["matched"], fmt(g["before"]["recall"]),
                      g["after"]["matched"], fmt(g["after"]["recall"])) for k,g in report["label_coverage"].items()]))


def fmt(x, spec=".2%"):
    return "—" if x is None else format(x, spec)


def table(title, headers, rows):
    def cells(tag, values, scope=""):
        return "".join(f"<{tag}{scope}>{escape(str(x))}</{tag}>" for x in values)
    header = cells("th", headers, ' scope="col"')
    body = "".join("<tr>"+cells("th", row[:1], ' scope="row"')+cells("td", row[1:])+"</tr>" for row in rows)
    title = escape(title)
    return (f'<h3>{title}</h3><div role="region" aria-label="{title}" tabindex="0">'
            f'<table aria-label="{title}"><thead><tr>{header}</tr></thead><tbody>{body}</tbody></table></div>')


def summary_table(values):
    a, b = values["before"], values["after"]
    data = []
    for key, label, spec in (("mean_count_size_error","개수·직경 평균 오차",".2%"),
                             ("count_error","결정립 개수 오차",".2%"),
                             ("size_error","중앙 ECD 오차",".2%"),
                             ("instance_f1_50","결정립 F1 · IoU ≥ 0.50",".4f"),
                             ("boundary_f1_2px","경계 F1 · 2 px 허용",".4f")):
        change = values["delta"][key]
        delta = "—" if change is None else (f"{change*100:+.2f}%p" if spec.endswith("%") else f"{change:+.4f}")
        data.append((label, fmt(a[key],spec), fmt(b[key],spec), delta))
    data.append(("ECD 측정 성공", *[f"{v['ecd_measured']} / {v['images']}" for v in (a,b)],"—"))
    data.append(("미검출 영상",a["no_detection"],b["no_detection"],"—"))
    return table("Die별 동일 비중 평균", ["지표","기준","후보","후보 − 기준"], data)


def boundary_table(r):
    goal = r.get("boundary_goal")
    if goal is None:
        return ""
    state = {None:"판단 보류", True:"달성", False:"미달"}[goal["passed"]]
    a, b = r["die_macro"]["before"], r["die_macro"]["after"]
    rows = []
    for key, label, spec in (
        ("boundary_precision_2px", "경계 정밀도 · 2화소", ".2%"),
        ("boundary_recall_2px", "경계 재현율 · 2화소", ".2%"),
        ("final_weak_recall", "약한 경계 재현율 · 2화소", ".2%"),
        ("boundary_f1_1px", "경계 F1 · 1화소", ".4f"),
        ("boundary_one_to_one_f1_2px", "일대일 경계 F1 · 2화소", ".4f"),
    ):
        d = r["delta"][key]
        delta = "—" if d is None else (f"{d*100:+.2f}%p" if spec.endswith("%") else f"{d:+.4f}")
        rows.append((label, fmt(a[key], spec), fmt(b[key], spec), delta))
    weak = (f"약한 경계 {goal['weak_pixels']:,}화소 · {goal['weak_images']}장 · {goal['weak_dies']} Die."
            if goal["weak_pixels"] else "유효한 약한 경계 표식이 없어 해당 재현율은 판단하지 않습니다.")
    return (f"<h3>경계 F1 0.90 초과 목표 {state}</h3><p>후보 {fmt(goal['score'],'.4f')} · "
            f"검수 경계가 있는 영상만 {fmt(goal['edge_only_score'],'.4f')}. "
            "두 2화소 F1이 반올림 전 모두 0.90을 넘으면 달성합니다. 결정립 F1과 별개입니다.</p>"
            + table("경계 위치와 검출", ["지표","기준","후보","후보 − 기준"], rows)
            + f"<p>{weak} 일대일 점수는 같은 경계 화소를 두 번 사용하지 않습니다.</p>")


def error_table(values):
    keys = ("reviewed_count","predicted_count","matched","unmatched_reviewed","unmatched_predicted",
            "over_split","merged","uncovered_reviewed")
    return table("결정립 수와 오류 합계",
                 ["모델","검수","예측","대응","미대응 검수","미대응 예측","과분할","과병합","완전 미검출"],
                 [(LABELS[k], *(values[k][key] for key in keys)) for k in METHODS])


def weak_preview(field, number, label):
    if not field.get("weak_preview"):
        return ""
    return ("<p>왼쪽 기준 · 오른쪽 후보. 하늘색은 2화소 이내에서 찾은 약한 경계이고 굵은 주황색은 놓친 약한 경계입니다. "
            "점수는 표시를 확대하기 전 원래 해상도로 계산했습니다.</p>"
            + f'<img loading="lazy" src="weak/field-{number}.png" alt="{label} 약한 경계의 검출과 누락">'
            + table("검수한 약한 경계", ["모델", "검출 화소", "검수 화소", "재현율"],
                    [(LABELS[m], field[m]["final_weak_hits"], field[m]["final_weak_pixels"],
                      fmt(field[m]["final_weak_recall"])) for m in METHODS]))


def excess_table(totals):
    if "merge_excess_rate" not in totals["before"]:
        return ""
    return table("과병합과 과분할 · 초과 수는 검수 결정립 100개당 집계",
                 ["모델", "과병합 / 예측", "과분할 / 검수", "병합 초과", "분할 초과"],
                 [(LABELS[m], fmt(totals[m]["merged_rate"]), fmt(totals[m]["over_split_rate"]),
                   fmt(100*totals[m]["merge_excess_rate"], ".2f"), fmt(100*totals[m]["split_excess_rate"], ".2f"))
                  for m in METHODS])


def write_html(path, r):
    def route_summary(m):
        counts = r.get("inference_routes", {}).get(m, {})
        if counts.get("cu_microscope") or counts.get("cu_affinities"):
            return f"현미경 경계 {counts.get('cu_microscope',0)}장 · 인접 화소 {counts.get('cu_affinities',0)}장"
        previous = counts.get("reference_texture", 0) + counts.get("reference_fragmentation", 0)
        if previous:
            return f"인접 화소 {counts.get('multiscale', 0)}장 · 시작 R3 {previous}장"
        return "인접 화소 보정" if r["checkpoints"][m].get("pair_refinement") not in (None, "none") else "기본"

    mode = "R3 DS 호환 결정립 분석" if r["mode"] == "pair" else "S5 분할"
    source = "합성 자료" if r["source"] == "synthetic" else "실측 자료"
    counts = r["split_counts"]
    decision = r["decision"]
    verdict = "후보 채택 검토 가능" if decision["status"] == "review" else "채택 판단 보류"
    note = "".join("<li>"+escape(w)+"</li>" for w in r["warnings"])
    panels = ['<!doctype html><html lang="ko"><head><meta charset="utf-8">',
              '<meta name="viewport" content="width=device-width, initial-scale=1">',
              """<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src 'self' file:">""",
              f"<title>Cu 결정립 최종 평가</title><style>{STYLE}</style></head><body>",
              f"<h1>Cu 결정립 최종 평가</h1><p>{source} · {mode} · {escape(r['device'].upper())} · "
              f"최종 평가 {counts['test']}장 · Die {len(r['per_die'])}개</p>",
              f"<p>훈련 {counts['train']}장과 검증 {counts['tune']}장은 분할 이력 대조에만 사용했습니다.</p>",
              f"<aside><b>전체 지표 {TREND[decision['trend']]} · {verdict}</b><ul>{note}</ul></aside>",
              '<nav><a href="#overall">전체 지표</a><a href="#dies">Die별 비교</a><a href="#size">ECD 분포</a>'
              '<a href="#fields">영상별 경계와 오류</a><a href="#origin">실행 기록</a></nav>',
              table("사용한 가중치",["구분","가중치 파일","SHA-256 앞 12자리","병합 기준" if r["mode"]=="pair" else "S5 문턱","추론 경로"],
                    [(LABELS[m],r["checkpoints"][m]["file"],r["checkpoints"][m]["sha256"][:12],
                      fmt(r["pair_threshold"] if r["mode"]=="pair" else r["checkpoints"][m]["s5_threshold"],".2f"),
                      route_summary(m))
                     for m in METHODS]),
              '<section id="overall"><h2>전체 지표</h2>',
              "<p>오차는 작을수록, F1은 클수록 좋습니다. 각 Die의 영상 평균에 같은 비중을 줍니다. 측정이 불가능한 값은 —로 표시합니다.</p>",
              summary_table(dict(r["die_macro"],delta=r["delta"])), boundary_table(r)]
    e = r["paired_ecd"]
    panels += [f"<p>공통 ECD 측정 {e['common_images']} / {e['images']}장 · {e['common_dies']} Die · "
               f"중앙 직경 오차 {fmt(e['before'])} → {fmt(e['after'])}</p>", error_table(r["totals"]),
               excess_table(r["totals"]),
               "<p>검수 결정립 3개가 한 예측에 합쳐지면 과병합 1건, 병합 초과 2개입니다. 분할 초과는 반대 방향으로 셉니다.</p>",
               "<p>검수와 예측 결정립을 IoU 0.50 이상에서 일대일 대응합니다. 과분할은 검수 결정립 하나가 여러 예측으로 나뉜 경우, "
               "과병합은 예측 하나에 여러 검수 결정립이 합쳐진 경우입니다. 4화소 이상이 겹치고 대상 면적의 10% 이상이거나 "
               "상대 결정립 전체가 포함되는 교차 영역을 셉니다. 완전 미검출은 예측과 겹치는 화소가 없는 검수 결정립입니다. "
               "오류 유형은 중복될 수 있습니다.</p></section>",
               '<section id="dies"><h2>Die별 비교</h2>']
    def transition(d, key, spec=".2%"):
        return " → ".join(fmt(d[m][key],spec) for m in METHODS)
    panels += [table("기준 → 후보",["Die","영상","개수 오차","중앙 ECD 오차","결정립 F1","경계 F1","변화"],
                     [(d["die"],d["images"],transition(d,"count_error"),transition(d,"size_error"),
                       transition(d,"instance_f1_50",".4f"),transition(d,"boundary_f1_2px",".4f"),TREND[d["trend"]])
                       for d in r["per_die"]]),'</section><section id="size"><h2>결정립별 ECD 분포</h2>',
               "<p>유효 영역에서 각 결정립의 면적으로 등가원직경을 구합니다. 관측된 결정립을 모두 모은 분포와 모집단 표준편차를 표시합니다.</p>",
               table("직경 통계 · nm",["대상","개수","평균","표준편차","D10","D50","D90"],
                     [(LABELS[k],d["n"],*(fmt(d[s],",.2f") for s in ("mean_nm","sd_nm","d10_nm","d50_nm","d90_nm")))
                      for k,d in r["distribution"].items()]),
               "<p>검수 D10 미만은 소형, D90 초과는 대형, 나머지는 중형입니다. 측정 직경에 따른 개수와 "
               "검수 직경에 따른 대응 결과를 구분합니다. 대응쌍 오차는 짝을 찾은 결정립의 직경 절대 상대오차 평균입니다.</p>",
               table("측정한 직경으로 분류한 개수",["크기","검수","기준","기준 오차","후보","후보 오차"],
                     [(BANDS[k],g["reviewed"],g["before"]["predicted"],fmt(g["before"]["count_error"]),
                       g["after"]["predicted"],fmt(g["after"]["count_error"])) for k,g in r["size_bands"].items()]),
               table("검수 직경으로 분류한 대응 결과",["구간 · 모델","검수","대응","미대응","검출 재현율","대응쌍 오차"],
                     [(BANDS[k]+" · "+LABELS[m],g["reviewed"],g[m]["matched"],g[m]["unmatched"],fmt(g[m]["recall"]),
                       fmt(g[m]["matched_ecd_error"])) for k,g in r["size_bands"].items() for m in METHODS]),
               label_coverage(r),
               '</section><section id="fields"><h2>영상별 경계와 오류</h2>',
               "<p>영상 이름을 선택해 경계와 오류 위치를 확인하세요. 보고서 ZIP은 전체를 풀어 사용하세요.</p>"]
    for f in r["per_sample"]:
        number = f"{int(f['index']):04d}"
        label = escape(f["die"]+" · "+f["sample"])
        panels += [f"<details><summary>{label} · 개수 오차 {transition(f,'count_error')} · "
                   f"중앙 ECD 오차 {transition(f,'size_error')}</summary>",
                   "<p>원본 · 기준 · 후보 순서입니다. 하늘색은 검수, 빨간색은 예측, 노란색은 미리보기에서 겹친 경계입니다.</p>",
                   f'<img loading="lazy" src="overlays/field-{number}.png" alt="{label} 경계 비교">',
                   weak_preview(f,number,label),
                   "<p>왼쪽 기준 · 오른쪽 후보. 하늘색 삼각형은 과분할, 노란 사각형은 과병합, 빨간 원은 미대응 검수, "
                   "흰색 +가 함께 있으면 완전 미검출, 보라색 ×는 미대응 예측입니다.</p>",
                   f'<img loading="lazy" src="errors/field-{number}.png" alt="{label} 오류 위치">',
                   error_table(f), "</details>"]
    panels += ['</section><section id="origin"><h2>실행 기록</h2><dl>']
    for label, value in (("평가 버전",r.get("version", "—")), ("기준 SHA-256",r["checkpoints"]["before"]["sha256"]),
                         ("후보 SHA-256",r["checkpoints"]["after"]["sha256"]),
                         ("평가 자료 SHA-256",r["test_sha256"]),("전처리 SHA-256",r["runner_sha256"]),
                         ("PyTorch",r["torch_version"]),("결과 형식",r["format"])):
        panels.append(f"<dt>{label}</dt><dd>{escape(value)}</dd>")
    panels.append("</dl><p>모델과 분석 기본값은 자동 변경되지 않습니다. 검수 자료와 이 보고서에는 원본 영상 정보가 포함됩니다.</p></section></body></html>")
    path.write_text("\n".join(panels), encoding="utf8")
