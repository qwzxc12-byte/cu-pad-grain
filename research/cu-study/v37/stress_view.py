"""All prescribed stress conditions and all tiles, linked to original coordinates and the full-field scores."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v37.stability import STRESS,TAGS,LABEL,by_id
from v37.real_view import attribution,planes
from viewer import raw_item,png,panel_map,append_panel,REPORT,metric,details,grid,render,bullets
from score import rule
from history import historical_fields
from domain import edges


def image_rows(fs,report):
    data=[]
    for i,f in enumerate(fs):
        k=f["key"]
        old=report["cu33"]["nominal"]["fields"][i]
        original=planes(k,"cu33")[0]
        assert rule.counts(edges(original),f["truth"],f["valid"],f["weak"],f["core"]).tolist()==old["counts"]
        vis=panel_map(f,original)
        choices=[[]for _ in f["tiles"]]
        for cond in SETTINGS[1:]:
            with np.load(STRESS/"input"/cond/(k+".npz"),allow_pickle=False)as z:raw=z["raw"]
            assert np.array_equal(raw,apply_change(f["raw"],cond,i))
            current=report["cu33"][cond]["fields"][i]
            change=current["f1"]-old["f1"]
            trace=current["trace"]["route"]
            route="연결"if trace=="cu_affinities"else "현미경"
            samples=[]
            for j,tile in enumerate(f["tiles"]):
                x,y,w,h=cut=tile["xywh"]
                title=f"{i+1:02d} · {j+1} / {len(choices)} · {LABEL[cond]} · {delta(change)}점"
                note=f"{f['doi']} · ({x}, {y})"
                text=f"0.4.33의 F1은 {pct(old['f1'])}점에서 {pct(current['f1'])}점으로 변했습니다. 변형 시야의 적용 경로는 {route}입니다."
                item=raw_item(dict(f,raw=raw),cut,title,note,text)
                item["panels"].append(dict(type="raw",name="원본 사진",score=item["shape"],map=png(f["raw"][y:y+h,x:x+w])))
                append_panel(item,cut,"0.4.33 원본","F1 "+pct(old["f1"]),vis)
                samples.append((item,cut))
            for t in TAGS:
                q=report[t][cond]["fields"][i]
                assert q["key"]==k
                pred=by_id(cond,t,k)[0]["labels"]
                assert rule.counts(edges(pred),f["truth"],f["valid"],f["weak"],f["core"]).tolist()==q["counts"]
                overlay=panel_map(f,pred)
                for item,cut in samples:
                    append_panel(item,cut,NAMES_REAL[t]+(" 변형" if t=="cu33"else""),"F1 "+pct(q["f1"]),overlay,t=="cu33")
            for j,(item,_)in enumerate(samples):
                assert len(item["panels"])==7
                choices[j].append(item)
        for v in choices:data.extend(v)
        print("Cross-checked stress maps for field",i+1,flush=True)
    return data


def chart(report,values):
    metrics={
        "worst":metric("최저 경계 F1","점","원본과 여섯 변화 조건에서 논문 평균 F1이 가장 낮은 조건을 봅니다."),
        "drop":metric("가장 큰 하락폭","점","원본의 점수에서 가장 낮은 조건의 점수를 뺍니다. 작을수록 좋습니다.",100,True),
        **{c:metric(LABEL[c]+" · F1","점",LABEL[c]+" 조건에서 2 px 허용 경계 F1을 계산하고 7편을 같은 비중으로 평균했습니다.")for c in SETTINGS},
        "weak":metric("최저 약경계 재현율","%","일곱 조건의 약경계 재현율 중 최솟값입니다. 최저 F1 조건과 다를 수 있습니다.")}
    bars=[];rows=[]
    for tag in TAGS:
        by=report[tag]
        a=values[tag]
        points={k:recompute(by[k],14)["f1"]for k in SETTINGS}
        close(a["worst_f1"],min(points.values()))
        close(a["max_drop"],points["nominal"]-a["worst_f1"])
        points.update(worst=a["worst_f1"],drop=a["max_drop"],weak=min(q["macro"]["weak_recall"]for q in by.values()))
        bars.append(dict(label=NAMES_REAL[tag],mark="base"if tag=="cu33"else"target"if tag=="v36"else"",
            values={k:[100*points[k],None]for k in metrics}))
        rows.append([NAMES_REAL[tag],*[pct(points[k])for k in SETTINGS],pct(points["drop"])])
    return metrics,bars,rows


def main():
    p=get(STRESS/"summary.json")
    assert p["token"]==sha(LOCK)
    checked(p["inputs"])
    fs=historical_fields()
    metrics,bars,rows=chart(p["full"],p["summary"])
    pictures=image_rows(fs,p["full"])
    assert len(pictures)==150
    best=p["by_floor"][0]
    a=p["summary"]["cu33"]
    limit=bullets("모든 사진에서 같은 유효 영역과 판독 선을 유지합니다. 대조에는 원본의 경계도 함께 표시합니다. 실제로 보이지 않을 정도로 열화된 선도 평가에 남아 있습니다.",
        "대비는 128을 중심으로 55%로 낮췄습니다. 밝기는 30을 더하고 기울기는 왼쪽 −35에서 오른쪽 +35까지입니다. 잡음은 표준편차 8인 가우스 잡음, 흐림은 표준편차 1.35 px입니다. 해상도는 양쪽 길이를 절반으로 축소 후 원래 크기로 복원했습니다.",
        "0.4.33과 V 보강은 원래 제품의 경로 선택 및 영역 병합을 씁니다. 세 가지 구조는 공통 학습률 0.0006과 공통 유역분할 문턱 0.30의 첫 시드입니다. 제품과 단독 구조에는 후처리 차이도 있습니다.",
        "초록 막대는 연구 후보 V 보강입니다. 사진의 초록 테두리는 변형 입력에 대한 0.4.33입니다. 같은 원본을 여러 번 변형했으므로 전체 표본 수는 7편입니다.")
    path=REPORT/"0.4.37-stress.html"
    table0=details("원본과 변형별 경계 F1",grid(["방법",*[LABEL[c]for c in SETTINGS],"최대 하락"],rows))
    text=f"0.4.33에서 가장 많이 떨어진 조건은 {LABEL[a['worst_condition']]}입니다. 원본 대비 {pct(a['max_drop'])}점 내려갔습니다. 최저 F1이 가장 높은 방법은 {NAMES_REAL[best]}입니다."
    q=render(path,dict(items=pictures,metrics=metrics,scores=bars),
        title="사진 조건이 달라지면",version="0.4.37  /  촬영 변화",scope="7편 · 원본 14시야 · 변형 84시야",
        focus="0.4.33 · 최저 경계 F1",value=pct(a["worst_f1"])+"점",
        base="원본은 "+pct(p["full"]["cu33"]["nominal"]["macro"]["f1"])+"점",lead=text,
        charthead="가장 불리한 조건에서도 선을 찾는가",chartnote="동일한 검수 좌표에서 영상의 밝기, 선명도와 잡음만 바꿨습니다. 실제 장비 간 차이는 별도 검증이 필요합니다.",
        details=table0,choice="각 타일의 변형 6개씩, 25타일의 150개 비교를 전부 실었습니다. 선택창의 증감은 0.4.33의 원본과 변형 F1 차이입니다.",
        method=limit+attribution(fs))
    html=read(path)
    # The third panel stores the original intensity, the fourth is scored on the unmodified field.
    for src,rep in [("type:'raw',name:'원본'","type:'raw',name:'변형 입력'"),
       ("const {w,h,a}=base,layer=", "const {w,h}=base,a=panel===panels[2]||panel===panels[3]?panels[2].mask:base.a,layer=")]:
        assert html.count(src)==1
        html=html.replace(src,rep)
    path.write_text(html,encoding="utf8",newline="\n")
    d=dict(q,sha=sha(path),size=path.stat().st_size,token=sha(LOCK))
    put(D/"0.4.37-stress-view.json",d)
    print(d,flush=True)


if __name__=="__main__":main()
