"""Bind the report landing page to audited real, synthetic, and deployment evidence. No external dependency."""
from pathlib import Path
import sys,os,re
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from html import escape
from collections import defaultdict

REPORT=OUT/"reports"
STATIC=HERE/"offline"
MENU={"37":("실제 사진의 성공과 실패","기존 7편의 회귀 사진 25타일과 16개 모델 결과"),
      "37-extra":("처음 보는 공개 사진","새 출처 3편과 기존 논문의 추가 그림을 구분한 12타일"),
      "37-pairs":("과병합과 과분할","406쌍에서 모델이 나눈 두 위치의 결정립 번호"),
      "37-stress":("대비와 해상도가 달라질 때","저대비·밝기·조명·잡음·흐림·축소의 영향"),
      "37-camera":("같은 구리 박막의 검출기 차이","같은 위치에서 검출기 5개와 평균 신호를 비교한 72개 결과"),
      "37-labels":("라벨 수를 얼마나 줄일 수 있나","14~136타일의 지도·반지도·자기지도 학습 결과"),
      "37-sim":("결정립 개수와 지름 측정","후보 고정 후 만든 108개 합성 시야와 초소형 누락"),
      "34":("CNN·Transformer·Hybrid","0.4.34 · 구조 8종과 동일한 조건의 검증"),
      "35":("라벨이 있는 사진과 없는 사진","0.4.35 · 학습 방식과 라벨 수에 따른 비교"),
      "35-unlabeled":("비지도 분할의 장단점","0.4.35 · 밝기와 질감으로 찾은 경계"),
      "36":("경계에서 결정립 번호까지","0.4.36 · 18개 합성 검증 시야와 다중 과제"),
      "36-photo":("희미한 선을 더 찾는 방법","0.4.36 · 공개 사진에서 보조 과제를 비교한 결과")}
ORDER=("r3","cu32","cu33","v35","v36")
METRICS={
 "f1":dict(label="경계 F1 · 2 px",unit="점",note="경계를 두 화소 이내로 찾은 정밀도와 재현율을 함께 봅니다."),
 "weak_recall":dict(label="약경계 재현율",unit="%",note="약한 선으로 판독한 곳을 2 px 이내로 찾은 비율입니다."),
 "precision":dict(label="정밀도",unit="%",note="예측한 선 가운데 검수한 선과 가까운 비율입니다."),
 "recall":dict(label="재현율",unit="%",note="검수한 전체 경계에서 예측 선이 가까운 비율입니다."),
 "unique":dict(label="일대일 경계 F1",unit="점",note="검수 화소 하나당 예측 화소 하나를 허용한 시야 평균입니다."),
 "f1_1":dict(label="경계 F1 · 1 px",unit="점",note="허용 거리를 한 화소로 줄여 같은 경계를 평가합니다.")}
TRADE={"nominal":"원본","contrast":"저대비","bright":"밝기 증가","slope":"조명 기울기","noise":"잡음","blur":"흐림","resample":"해상도 축소"}


def bind(title,summary,note):
    return f"<div><h3>{escape(title)}</h3><b>{escape(summary)}</b><p>{escape(note)}</p></div>"


def sources(preview):
    base={k:view(k)for k in ORDER}
    out={}
    def entries(t,fields):
        aligned(list(t.values()))
        return {name:{k:100*recompute(q,fields)[k]for k in METRICS}for name,q in t.items()}
    real=entries(base,14)
    assert pct(base["cu33"]["macro"]["f1"])=="75.78" and delta(paired(base["cu33"],base["r3"])["delta"])=="+2.99"
    assert pct(base["v35"]["macro"]["f1"])=="76.53"
    out["original"]=dict(values=real,label="기존 7편",source="회귀 7편 · 14시야 · 25타일 · 첫 시드",link="0.4.37.html",
            title="76.53점이 교체 근거로 부족한 이유",
            notes=["임시 라벨 결합은 0.4.33보다 F1이 0.75점 높았습니다. 95% 구간은 −0.43~+2.55점입니다.",
            "검수 선이 91화소인 한 논문을 제외하면 나머지 여섯 편에서는 0.12점 낮았습니다. 정식 성적은 7편을 모두 포함합니다."])
    if preview:return out
    added=get(D/"contexts/assessed.json")["results"]
    for key,n in [("unseen-sources",6),("known-source",2)]:
        real={t:added[t]["lines"][key]for t in ORDER}
        rates=entries(real,n)
        a,b,v=[real[t]["macro"]for t in ("cu33","v36","v35")]
        if n==6:
            gap=paired(real["v36"],real["cu33"])
            assert all(x<0 for x in gap["by_paper"].values())
            assert pct(real["r3"]["macro"]["f1"])=="73.10" and pct(a["f1"])=="63.14"
            assert delta(paired(real["cu33"],real["r3"])["delta"])=="-9.96"
            out["fresh"]=dict(values=rates,label="신규 3편",source="추가 출처 3편 · 6구역 · 8타일 · 첫 시드",link="0.4.37-extra.html",
               title="새 논문 3편에서는 초기 R3가 앞섰습니다",
               notes=[f"R3 73.10점, 0.4.33 {pct(a['f1'])}점, V 보강 {pct(b['f1'])}점입니다. 0.4.32는 여기서 6개 구역 모두 R3와 같은 번호 지도를 냈습니다.",
                      f"임시 라벨 결합의 F1은 {pct(v['f1'])}점입니다. Codex가 판독한 새 출처 3편의 결과입니다. 전문가 간 합의나 생산 장비 성능은 미확인입니다."])
        else:
            out["reuse"]=dict(values=rates,label="기존 1편 추가",source="기존 출처의 다른 그림 · 2구역 · 4타일 · 첫 시드",link="0.4.37-extra.html",
              title="같은 논문의 다른 그림은 별도로 평가",
              notes=[f"0.4.33의 경계 F1은 {pct(a['f1'])}점, V 보강은 {pct(b['f1'])}점입니다. 신규 3편과 결과의 방향이 다릅니다.",
                     "출처가 한 편이어서 논문 간 차이의 구간을 추정하지 않았습니다. 회귀 7편에 새 점수를 합산하지 않았습니다."])
    return out


def hero():
    f=REPORT/"0.4.37.html"
    q=json.loads(re.search(r'<script type="application/json" id="dataset">(.*?)</script>',read(f),re.S).group(1))
    import io,base64
    from PIL import Image
    def dense_example(v):
        a=np.asarray(Image.open(io.BytesIO(base64.b64decode(v["panels"][0]["map"]))))
        return a.shape[1]>a.shape[0] and (a==3).sum()>=100 and (a==4).sum()>=100
    item=next(t for t in q["items"]if dense_example(t))
    assert "10.3390/nano16211424"in item["note"]and item["shape"]=="192 × 160 px"
    panel=next(k for k in item["panels"]if k["name"]=="0.4.33")
    assert panel["score"]=="F1 "+pct(view("cu33")["fields"][2]["f1"])
    return dict(raw=item["raw"],color=panel["map"],source=item["note"])


def recommend(preview):
    lines=[bind("회귀 사진에서 가장 높은 점수","임시 라벨 결합 · 76.53점",
          "기존 확률 75%와 반지도 Hybrid의 확률 25%를 섞었습니다. 처음부터 보조 비교로 정한 한 시드의 결과입니다.")]
    if preview:return "".join(lines),""
    stable=get(D/"robust/summary.json")
    best=stable["by_floor"][0]
    min_drop=stable["by_drop"][0]
    m=stable["summary"][best]
    lines.append(bind("원본과 변형 중 최저 F1이 가장 높은 방법",NAMES_REAL[best]+" · "+pct(m["worst_f1"])+"점",
       f"다섯 방법의 원본과 여섯 변형에서 비교했습니다. 이 방법은 {TRADE[m['worst_condition']]} 조건에서 가장 낮았습니다. 하락폭이 가장 작은 방법은 {NAMES_REAL[min_drop]}입니다."))
    caution="장치 전환 시 수치 일치 검사가 실패해 한 시야를 같은 장치에서 처리하도록 권합니다."if not get(D/"operation/summary.json")["parity"]["passed"]else""
    lines.append(bind("현장 검증을 시작할 모델","현행 운영본과 R3·0.4.33",
       "새 출처에서 순위가 달라져 현재 설정을 유지했습니다. 독립 시료와 사람이 검수한 결정립 번호가 필요합니다. "+caution))
    synthetic=get(D/"synthetic/report.json")["summaries"]["fresh"]["cu33"]["scores"]
    note=(f"새 합성 108시야에서 0.4.33의 경계 F1은 {pct(synthetic['final_f1'])}점, 개별 결정립 F1은 {pct(synthetic['instance_f1_50'])}점입니다. "
          f"개수 절대상대오차는 평균 {pct(synthetic['count_error'])}%, 중앙 등가원지름 오차는 {pct(synthetic['size_error'])}%입니다. "
          "합성 영상에서는 기존 연결 경로만 작동했습니다. 실제 사진에는 전체 결정립 번호 정답이 없어 두 측정 오차를 계산할 수 없습니다.")
    return "".join(lines),note


def documents(preview):
    if preview:return ""
    docs=get(D/"pages.json")
    assert any(x["id"]=="intro-results" for x in docs)
    folders=defaultdict(list)
    for row in docs:
        assert (REPORT/row["url"]).exists()
        folders[row["folder"]or"intro"].append(row)
    labels={"intro":"연구 개요와 근거","v37":"0.4.37 · 최종 시험","v34":"0.4.34 · 모델 구조",
        "v35":"0.4.35 · 학습 방법","v36":"0.4.36 · 결정립 측정","local":"회사 적용과 오프라인 검증",
        "blind":"추가 판독","paired":"검출기 차이","legacy":"0.4.33과 기존 자료"}
    assert set(folders)==set(labels)
    priority=["intro-results","intro-readme","v37-results","v37-primary","v37-supplement","v37-learning","v37-architecture",
              "v37-budget","v37-stability","v37-synthetic","v37-measurement","local-field-plan"]
    def rank(row):return priority.index(row["id"])if row["id"]in priority else 100
    result=[]
    for k,description in labels.items():
        entries=sorted(folders[k],key=rank)
        parts=[f'<details data-group="{k}" data-label="{description}"><summary>{description} · {len(entries)}개</summary><ul>']
        for q in entries:
            title=q["title"].replace("**","").replace(chr(96),"")
            parts.append(f'<li data-source="{escape(q["source"])}"><a href="{escape(q["url"])}">{escape(title)}</a></li>')
        result.append("".join(parts)+"</ul></details>")
    return "".join(result)


def main(preview):
    _,token=locked()
    t=read(STATIC/"index.html")
    plots=sources(preview)
    rec,sim=recommend(preview)
    catalog=[]
    for version,(title,content)in MENU.items():
        url="0.4."+version+".html"
        if not preview:assert (REPORT/url).exists(),url
        catalog.append(f'<a href="{url}" class="entry"><strong>{title}</strong><span>{content}</span><i aria-hidden="true">↗</i></a>')
    files=sorted([p for p in REPORT.glob("*.csv") if p.name.startswith(("0.4.34-","0.4.35-","0.4.36-","0.4.37-")) or p.name=="size-history.csv"])
    links="".join(f'<a href="{escape(p.name)}" download>{escape(p.name)}</a>'for p in files)
    data=dict(sets=plots,metrics=METRICS,names={k:NAMES_REAL[k]for k in ORDER},hero=hero())
    for key,value in dict(STYLE=read(STATIC/"index.css"),SCRIPT=read(STATIC/"index.js"),
           DATA=json.dumps(data,separators=(",",":"),allow_nan=False,ensure_ascii=False).replace("<","\\u003c"),
           RECS=rec,SIM=escape(sim),NOTES=documents(preview),CATALOG="".join(catalog),CSVS=links,CSVCOUNT=str(len(files))).items():
        assert t.count("@@"+key+"@@")==1
        t=t.replace("@@"+key+"@@",value)
    assert "@@"not in t
    out=D/"index-preview.html"if preview else REPORT/"index.html"
    out.write_text(t,encoding="utf8",newline="\n")
    if not preview:
        put(D/"home.json",dict(token=token,html=sha(out),pages=len(get(D/"pages.json")),raw=len(files),charts=len(catalog)))
    print(out,len(files),len(plots),len(catalog),sha(out),flush=True)


if __name__=="__main__":main("--preview"in sys.argv)
