"""Descriptive evidence on new sources, local probes and the one detector stress specimen."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.held import *

EXT=("f1","precision","recall","weak_recall","unique","strong_recall","f1_1","distance_px","p95_distance_px")
WHICH=("v36","cu33","r3","cu32","v35","V","hybrid","resnet","segformer","ds","ssl","pseudo")
assert set(WHICH)==set(METHODS)


def fraction(row,field="errors"):
    return f"{row[field]}/{row['n']}"if row["n"]else "—"


def zero(scores,mode="center"):
    return sum(scores[mode][j]["unknown"]for j in ("same","different"))


def point_lines(d,scope):
    out=[]
    for t in WHICH:
        item=d[t]["scores"][scope]
        x=item["center"];y=item["majority"]
        rows=[NAMES_REAL[t],fraction(x["different"]),fraction(x["weak"]),fraction(x["same"]),zero(item)]
        if scope!="history":rows.append(fraction(x["band"],"correct"))
        rows+=[fraction(y["different"]),fraction(y["same"]),zero(item,"majority")]
        out.append(rows)
    return out


def contact_results(d):
    prior=d["cu33"]["scores"]
    new=d["v36"]["scores"]
    p=prior["history"];q=new["history"]
    ok=dict(merged=q["center"]["different"]["errors"]<=p["center"]["different"]["errors"],
            splits=q["center"]["same"]["errors"]<=p["center"]["same"]["errors"],
            missing=zero(q)<=zero(p))
    cols=["모델","병합","약한 선 병합","분할","미판정"]
    extra=["3×3 병합","3×3 분할","3×3 미판정"]
    book=["# 같은 영역에 있어야 할 두 점이 갈라졌나",
        "국소 점쌍은 실제 사진에서 보이는 선이나 한 덩어리 내부를 확인하는 보조 지표다. 양수 ID가 같으면 연결, 다르면 분리, 0이 포함되면 미판정이다. 병합과 분할의 분모에 미판정도 남긴다. 주 판독은 중심점 두 개이며 3×3에서 절반을 넘는 ID를 쓰는 결과는 별도다.",
        "## 기존 두 논문 · 201쌍",
        f"0.4.33에서 V 보강으로 바꿀 때 병합은 {fraction(p['center']['different'])}에서 {fraction(q['center']['different'])}, 분할은 {fraction(p['center']['same'])}에서 {fraction(q['center']['same'])}, 미판정은 {zero(p)}건에서 {zero(q)}건이었다. "+"세 항목 모두 비증가 기준을 충족했다." if all(ok.values())else
        f"0.4.33의 병합·분할·미판정은 {fraction(p['center']['different'])}, {fraction(p['center']['same'])}, {zero(p)}건이고 V 보강에서는 {fraction(q['center']['different'])}, {fraction(q['center']['same'])}, {zero(q)}건이다. 세 항목의 비증가 기준을 모두 충족하지 못했다.",
        table([*cols,*extra],point_lines(d,"history")),
        "약한 선 30쌍은 서로 다른 영역 119쌍 안에 들어 있다. 검토 뒤 제외한 27개는 이전 판정 그대로다. 초기 R3, 0.4.32, 0.4.33 모두 과거 중심점과 다수결 판정을 201개씩 개별 대조했다.",
        "## 새로 표시한 4편 · 주 비교 168쌍",
        "띠 양쪽의 분리 수를 따로 표시했다. 띠를 갈라 놓는 것이 올바른 결정립 판정이라고 확정하지 않는다. 미판정 열은 병합·분할 대상 기준이며 띠에서의 미판정은 원자료에서 보고한다.",
        table([*cols,"띠 분리",*extra],point_lines(d,"main")),
        "## 같은 출처의 확대 구역 · 37쌍",
        "다른 시야나 독립 시료로 더하지 않는다. Ong의 두 번째 그림은 해상도 차이를 살피는 용도다.",
        table([*cols,"띠 분리",*extra],point_lines(d,"zoom")),
        "## 새로 표시한 전체 205쌍 · 중복 가능성 포함",
        table([*cols,"띠 분리",*extra],point_lines(d,"all"))]
    details=[]
    for k,r in new["main"]["by_field"].items():
        x=prior["main"]["by_field"][k]["center"];y=r["center"]
        details.append([k,fraction(x["different"]),fraction(y["different"]),fraction(x["same"]),fraction(y["same"]),
            fraction(x["band"],"correct"),fraction(y["band"],"correct"),y["band"]["unknown"]])
    book+=["## 주 비교 구역별 차이",
           table(["구역","기존 병합","V 병합","기존 분할","V 분할","기존 띠 분리","V 띠 분리","V 띠 미판정"],details)]
    pairs=[]
    for lev,title in (("history","기존"),("main","새 출처")):
        for name in ("different","weak","same"):
            c=d["v36"]["point_pairs"][lev][name]
            if not c:continue
            pairs.append([title,{"different":"병합","weak":"약한 선 병합","same":"분할"}[name],
                    delta(c["diff"])," ~ ".join(delta(k)for k in c["diff_ci"]),c["valid_draws"]])
    book+=["## 출처별 차이의 불확실성",
       "V 보강에서 기존 0.4.33을 뺀 오류율 차이 %p다. 각각의 표집에서 전체 점쌍 수로 나눈다. 오류 대상이 있는 논문이 1편 이하이면 구간을 내지 않는다. 2편 또는 4편의 재표집은 매우 거칠며 점쌍 수가 많아도 독립성이 커지지 않는다.",
       table(["자료","중심 판정","차이","95% 구간","유효 표집"],pairs,2),
       "[점쌍별 결과](../../../target/cu-study/reports/0.4.37-contacts.csv) · [제작과 해석](../QUALITY.md) · [추가 선 판독](SUPPLEMENT.md)"]
    save(HERE/"v37/CONTACTS.md",book)
    return ok


def extra_results(d):
    vals=[]
    a=d["cu33"]["lines"][MAIN]["macro"]
    b=d["v36"]["lines"][MAIN]["macro"]
    pair=d["v36"]["paired"][MAIN]
    header=["방법","F1","정밀도","재현율","약경계","일대일","강경계","1 px","거리 px","95% px","보정 전 F1"]
    content=["# 이전 학습에 쓰지 않은 공개 사진에서",
       f"새 출처 3편의 8타일에서 0.4.33은 {pct(a['f1'])}점, V 보강은 {pct(b['f1'])}점이었다. F1 차이 {delta_ci(pair['f1'])}점, 약경계 차이 {delta_ci(pair['weak_recall'])}%p다. 대괄호는 논문 단위로 재표집한 95% 범위다.",
       "이전 공개 시험과 별도로 고정한 단일 판독이다. 동일 실험자·장비·시료일 가능성을 완전히 배제하지 못한다. 원저자나 별도 금속조직 전문가의 판독과 일치한다는 근거도 없다. 현장 일반화의 증명으로 사용하지 않는다."]
    for scope,head in ((MAIN,"세 논문 · 6개 구역 · 8타일"),(KNOWN,"이미 사용한 논문의 다른 그림 · 2개 구역 · 4타일")):
        lines=[]
        group=[]
        for name in WHICH:
            s=d[name]["lines"][scope]
            lines.append([NAMES_REAL[name],*[display(s["macro"][k],k)for k in EXT],pct(s["before_f1"])])
        for doi,src in d["cu33"]["lines"][scope]["papers"].items():
            newer=d["v36"]["lines"][scope]["papers"][doi]
            group.append([f"[{doi}](https://doi.org/{doi})",pct(src["f1"]),pct(newer["f1"]),delta(newer["f1"]-src["f1"]),
                             pct(src["weak_recall"]),pct(newer["weak_recall"]),pct(src["precision"]),pct(newer["precision"])])
        content+=["## "+head,table(header,lines),table(["출처","기존","V","차이","기존 약경계","V 약경계","기존 정밀도","V 정밀도"],group)]
    for k in EXT:
        p=pair[k]
        vals.append([LABELS[k],display(p["reference"],k),display(p["value"],k),delta_ci(p,k),p["used"]])
    content+=["## 세 논문의 차이",table(["지표","기존","V 보강","차이 [95% 구간]","유효 논문"],vals),
        "선 중심에서 허용 거리 2 px, 논문별 화소 합산 후 평균을 유지했다. 일대일은 시야 평균이다. 보정 전은 처음 그린 선과 비교한 점수다. 고정된 수동선과 영상 단차에 최대 2 px 맞춘 최종선 사이의 민감도를 보이며 모델별 정답 수정은 하지 않았다.",
        "처음 보는 논문의 유효 경계 11,033 px 중 약한 선은 4,664 px였다. 기존 논문의 추가 구역은 7,303 px 중 2,680 px였다. 후자는 한 논문뿐이라 논문 간 구간을 만들지 않는다. 같은 출처가 일부 겹치는 점쌍 자료와 합산하지 않는다.",
        "[구역별 수치](../../../target/cu-study/reports/0.4.37-supplement.csv) · [판독 기록](../blind/README.md) · [점쌍](CONTACTS.md) · [사진 보기](../../../target/cu-study/reports/0.4.37-extra.html)"]
    save(HERE/"v37/SUPPLEMENT.md",content)


def camera_results(d):
    img="Cios-LowerCentre"
    tab=[]
    seq=[]
    for method in WHICH:
        c=d[method]["camera"]
        r=c[img]
        spread0=lambda k,scale=1:" ~ ".join(fmt(t(k),scale=scale)for t in (lambda k:min(v[k] for v in c.values()),lambda k:max(v[k]for v in c.values())))
        tab.append([NAMES_REAL[method],r["pieces"],pct(r["rate"],3),pct(r["unassigned"],3),pct(r["largest"]),
                   spread0("rate",100),spread0("pieces"),spread0("largest",100)])
        for k,q in c.items():
            if method in ("cu33","v36"):seq.append([NAMES_REAL[method],k.split("-")[-1],q["pieces"],pct(q["rate"],3),pct(q["unassigned"],3),pct(q["largest"])])
    doc=["# 같은 구리 박막에서 검출기를 바꾸면",
        "[Cios의 공개 자료](https://doi.org/10.5281/zenodo.17079414)의 전방산란 전자 검출기 다섯 대와 아래쪽 세 장의 단순 평균을 확인했다. 동일 시야다. 제공된 회절 기준의 가장 큰 번호 하나가 115,620위치 중 115,617개를 차지한다. 입력 사진과 참조의 정확한 위치 대응을 확보하지 못했으므로 각 선의 오류 여부를 판정하지 않았다.",
        "가운데 하단 검출기의 입력이 대표 조건이다. 픽셀 배열은 1024×704이고 선 비율은 외곽 1 px 안쪽에서 양수 번호 사이 경계 화소의 비중이다. 미배정과 최대 비중은 사진 전체를 분모로 쓴다. 마지막 세 열은 여섯 입력에 걸친 범위다.",
        table(["방법","구역","선 %","미배정 %","최대 %","선 범위 %","구역 범위","최대 범위 %"],tab),
        table(["방법","검출기","구역","선 %","미배정 %","최대 %"],seq,2),
        "잘 보이는 사선이나 내부 명암차가 있을 수 있다. 구역 수가 많아진 경우와 아예 구역을 찾지 못한 경우를 모두 남긴다. 이 한 시야만으로 과분할 횟수·물리 크기 오차 또는 현장 오류율을 계산할 수 없다.",
        "[입력과 방위 자료](../paired/README.md) · [원수치](../../../target/cu-study/reports/0.4.37-camera.csv)"]
    save(HERE/"v37/CAMERA.md",doc)


def main():
    rec=get(ROOT37/"assessed.json")
    checked(rec["inputs"])
    d=rec["results"]
    flags=contact_results(d)
    extra_results(d);camera_results(d)
    put(ROOT37/"contact-guard.json",dict(inputs=signature([ROOT37/"assessed.json",Path(__file__).resolve()]),flags=flags))
    print("contact checks",flags,"new F1",delta_ci(d["v36"]["paired"][MAIN]["f1"]))

if __name__=="__main__":main()
