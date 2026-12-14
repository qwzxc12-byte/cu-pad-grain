"""Architecture development view. No final samples are loaded here."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from viewer import *
from predict import dev_fields
from score import rule

D=OUT/"v34"

def pictures(rows):
    items=[]
    order=["ds","attention","hybrid","nested","plain","resnet","convnext","segformer"]
    order+=["hybrid-pair","cu33"]
    old=get(OLD/"tune/cu33/result.json")
    for i,f in enumerate(dev_fields()):
        key=f["key"]
        collection=[]
        for j,t in enumerate(f["tiles"]):
            rect=t["xywh"]
            x,y,w,h=rect
            note=f'{f["doi"]} · 시야 {i+1} · 원본 내 ({x}, {y})'
            title=f'검증 시야 {i+1} · 타일 {j+1:02d} / {len(f["tiles"])}'
            detail="첫 시드 단일 방향 결과입니다. 불확실성은 그 모델의 8방향 예측 편차로 표시합니다."
            item=raw_item(f,rect,title,note,detail)
            collection.append((rect,item))
        for a in order:
            pair=a=="hybrid-pair"
            k,mode=("hybrid","r3") if pair else (a,"tuned")
            if k=="cu33":
                with np.load(OLD/"tune/cu33"/(key+".npz")) as z:pred=z["labels"]
                rec=old["fields"][i]
                uncertainty=None
            else:
                folder=D/"fields"/rows[k]["ids"][0]
                rec=get(folder/"dev.json")["records"][mode]["fields"][i]
                with np.load(folder/(key+".npz")) as z:
                    pred=z[mode]
                    uncertainty=(z["sd"]>=.12) if not pair else None
            assert rec["key"]==key
            counts=rule.counts(edges(pred),f["truth"],f["valid"],f["weak"],f["core"])
            assert counts.tolist()==rec["counts"]
            value=f"F1 {pct(rec['f1'])}"
            panel=panel_map(f,pred,uncertain=uncertainty)
            for rect,item in collection:
                append_panel(item,rect,"Hybrid + R3" if pair else name(a),value,panel,a=="hybrid",uncertainty is not None)
        items.extend(k for r,k in collection)
    return items


def main():
    checked(get(D/"verification.json")["files"])
    study=get(D/"summary.json")
    rows=study["rows"]
    order=study["ranking"]
    f=get(D/"fields/summary.json")["table"]
    speed=get(D/"profiles/summary.json")["profiles"]
    note="같은 검증 시야 4개를 처리했습니다. 막대 끝의 선은 세 학습 시드의 표본 표준편차입니다."
    metrics={k:metric(label,unit,note) for k,label,unit in [
        ("f1","경계 F1 · 2 px","점 ± 표준편차"),("weak_recall","약경계 재현율","% ± 표준편차"),
        ("precision","정밀도","% ± 표준편차"),("recall","재현율","% ± 표준편차"),
        ("unique","일대일 F1","점 ± 표준편차"),("common","공통 조건 F1","점 ± 표준편차"),
        ("raw","세선화 F1","점 ± 표준편차")]}
    metrics.update(cpu=metric("CPU 처리 시간","초","512 × 768 입력의 확률 계산 중앙값입니다. 작은 값이 빠릅니다. CPU 2스레드 기준입니다.",10,True,digits=3),
        cuda=metric("GPU 처리 시간","초","512 × 768 입력의 확률 계산 중앙값입니다. 작은 값이 빠릅니다. GPU는 RTX 4050 Laptop입니다.",1,True,digits=3),
        file=metric("모델 파일","MiB","32회 학습한 첫 시드 후보의 저장 파일입니다. 임시 체크포인트는 제외했습니다.",300,True))
    chart=[]
    for a in order:
        q=f[a]
        vals={}
        for k in ["f1","weak_recall","precision","recall","unique","common","raw"]:
            category,idx=(k,"f1") if k in ["common","raw"] else ("tuned",k)
            vals[k]=[q[category]["mean"][idx]*100,q[category]["sd"][idx]*100]
        prof=speed[rows[a]["ids"][0]]
        vals["cpu"]=[prof["cpu"]["medium"]["median"]]
        vals["cuda"]=[prof["cuda"]["medium"]["median"]]
        vals["file"]=[prof["cpu"]["weights_mib"]]
        chart.append(dict(label=name(a),mark="target" if a=="hybrid" else "base" if a=="ds" else "",values=vals))
    data=dict(metrics=metrics,scores=chart,items=pictures(rows))
    details1=details("구조 선택에 사용한 타일 결과와 전체 시야 차이",
        para("왼쪽 두 수치는 원본의 일부인 검증 타일 24개를 개별 입력한 결과입니다. 오른쪽은 전체 시야를 분할한 결과입니다. 후보를 고를 때는 타일 F1과 약경계·일대일 지표를 함께 사용했습니다.")+
        grid(["구조","타일 F1","타일 종합","시야 F1","시야 정밀도","시야 약경계","시야 일대일"],
            ([name(a),pct(rows[a]["mean"]["f1"]),pct(rows[a]["mean"]["quality"]),
              *marks(f[a]["tuned"]["mean"],("f1","precision","weak_recall","unique"))]for a in order)))
    details2=details("학습 시간과 연산 자원",grid(["구조","파라미터 M","학습 초","CPU 초","GPU 초","고해상도 GPU 초","GPU MiB","가중치 MiB"],
         ([name(a),fmt(rows[a]["params"]/1.e6),fmt(mean(get(D/r/"run.json")["train_seconds"] for r in rows[a]["ids"]),1),
           fmt(p["cpu"]["medium"]["median"],3),fmt(p["cuda"]["medium"]["median"],3),fmt(p["cuda"]["large"]["median"],2),
           fmt(p["cuda"]["cuda_mib"],0),fmt(p["cpu"]["weights_mib"])] for a in order for p in [speed[rows[a]["ids"][0]]]))+
         para("CPU·GPU는 512 × 768 입력 3회의 중앙값입니다. 고해상도는 2048 × 3072 모의 입력 1장입니다. 추론 장치의 GPU 메모리는 PyTorch 최대 할당량입니다. 후처리와 파일 저장 시간은 별도입니다."))
    perf=f["hybrid"]["tuned"]["mean"]
    diff=perf["f1"]-f["ds"]["tuned"]["mean"]["f1"]
    methods=bullets("이 화면의 모든 수치는 구조 개발용 검증 자료입니다. 0.4.33의 최종 시험 7편과 섞지 않습니다. 4개 시야가 2편의 논문에서 왔기 때문에 장비가 달라졌을 때의 신뢰성은 확인할 수 없습니다.",
        "주 비교에서는 원본을 겹치는 192 px 타일로 나누고 경계 확률을 평균했습니다. 유역분할 문턱은 검증 타일 전체에서 모델별로 선택해 전체 시야에서 유지했습니다. 공통 조건은 학습률 0.0006과 문턱 0.30입니다.",
        "경계 F1은 허용 거리 2 px로 논문 안에서 화소 수를 더한 뒤 두 논문을 평균합니다. 일대일 F1은 같은 화소를 두 번 사용하지 않고 시야별 점수를 평균합니다. 어두운 영역은 정답이 유효하지 않은 곳입니다.",
        "예측 불일치는 회전과 반전 8방향의 확률 표준편차가 0.12 이상인 곳입니다. 오류 확률로 보정한 값은 아닙니다. 개별 결정립의 ID와 실제 직경은 정답이 없어 판정하지 않습니다.",
        "화면의 Hybrid + R3는 영역 병합의 영향만 확인한 조건이고 0.4.33은 별도 훈련된 기존 모델입니다. 두 수치를 구조별 순위에 넣지 않았습니다. 기본 모델도 그대로입니다.")
    methods+=para("사진은 공개 논문의 검증용 구역을 회색조로 잘라 경계를 덧그렸습니다. Huang 외, Materials 2024, DOI 10.3390/ma17071638 및 Lee 외, Royal Society Open Science 2024, DOI 10.1098/rsos.240459. 원본의 CC BY 4.0 조건과 저자 정보는 공개 자료 목록을 참조하세요.")
    tag=render(REPORT/"0.4.34.html",data,version="0.4.34  /  모델 구조",scope="실제 사진 검증 · 논문 2편 · 4시야 · 24타일",
        title="전체 시야 F1이 가장 높은 Hybrid",
        lead=f"원본 시야에서 Hybrid의 경계 F1은 같은 방식으로 학습한 DS U-Net보다 {pct(diff)}점 높았습니다. 약경계 재현율은 {pct(perf['weak_recall'])}%입니다. 희미한 선의 절반 이상을 놓쳐서 후속 연구에서 학습 방식을 비교합니다.",
        focus="Hybrid · 전체 시야 F1",value=pct(perf["f1"])+"점",base="DS U-Net "+pct(f["ds"]["tuned"]["mean"]["f1"])+"점 · 3시드 평균",
        charthead="전체 시야에서 비교한 8개 구조",chartnote="구조별 학습률과 문턱을 같은 수의 후보에서 고른 뒤 동일한 유역분할을 적용했습니다.",
        details=details1+details2,choice="검증 타일 24개를 원본 순서대로 모두 실었습니다. 그림에는 첫 번째 학습 시드의 결과를 사용했습니다. 위 그래프는 세 시드 평균입니다.",method=methods)
    put(D/"view.json",tag)
    print(tag,flush=True)


if __name__=="__main__":main()
