"""Read archived GPU runs only. Compare repeatability and preserve the prior fallback test. No inference."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v37.practical import (PRACTICE,TAGS,REPEATS,LARGE,files,dev_fields,references,edges)
from statistics import median
from predict import evaluate_map
from score import aggregate


def labels(path):
    with np.load(path,allow_pickle=False)as z:return z["labels"]


def relabelled_pixels(previous,current):
    # Each earlier region's largest overlap is a valid upper bound on matched pixels.
    # If those choices are all distinct, the bound is attained by a one-to-one assignment.
    a,i=np.unique(previous,return_inverse=True)
    b,j=np.unique(current,return_inverse=True)
    assert np.array_equal(previous==0,current==0)
    pairs,hits=np.unique(i.astype(np.int64)*len(b)+j,return_counts=True)
    left,right=np.divmod(pairs,len(b))
    winners={}
    for u,v,n in zip(left,right,hits,strict=True):
        if u not in winners or winners[u][1]<int(n):winners[u]=(int(v),int(n))
    assert len(winners)==len(a)==len(b)==len({v for v,n in winners.values()})
    return int(current.size-sum(n for v,n in winners.values()))


def review_gpu(tag,fields,card):
    rows=[]
    validation=[]
    reference=[]
    for f in fields:
        k=f["key"]
        records=sorted((q for q in card["results"]if q["key"]==k),key=lambda r:r["rep"])
        assert [v["rep"]for v in records]==list(range(REPEATS))
        close(median(v["seconds"]for v in records),card["medians"][k])
        maps=[labels(PRACTICE/"cuda"/tag/str(i)/(k+".npz"))for i in range(REPEATS)]
        y=maps[0]
        assert all(np.array_equal(y,z)for z in maps[1:])
        previous=references(tag,k)
        d=edges(y)^edges(previous)
        count=int((d&f["core"]&f["valid"]).sum())
        for r in records:
            assert r["route"]=="cu_microscope" and count==r["valid_diff"]
            assert int(d.sum())==r["edge_diff"]and int((y!=previous).sum())==r["id_diff"]
        # Recount stored GPU maps only, without instantiating any model.
        validation.append(evaluate_map(f,edges(y),True))
        reference.append(evaluate_map(f,edges(previous),True))
        rows.append(dict(tag=tag,name=NAMES_REAL[tag],key=k,shape=" × ".join(map(str,y.shape[::-1])),
                   gpu_median_s=card["medians"][k],repeat_count=len(maps),same_ids=True,previous_id_diff=int((y!=previous).sum()),aligned_diff=relabelled_pixels(previous,y),all_px=int(y.size),
                   previous_edge_diff=int(d.sum()),previous_review_diff=count,previous_f1=reference[-1]["f1"],gpu_f1=validation[-1]["f1"]))
    return rows,aggregate(validation)["macro"],aggregate(reference)["macro"]


def display_memory(x,k):
    return fmt(x[k],1)


def cuda_parity(rec):
    test=rec["oom_test"]
    gap=test["opt_delta"]
    assert gap is not None
    if "diagnostics" not in rec:
        assert gap<1e-4
        return dict(passed=True,gap=gap),["선택한 CPU 전환이 GPU와의 최대 출력차 0.000100 미만을 충족했다."]
    checked(rec["diagnostics"])
    assert rec["state"] in ("parity_failure_reproduced","failure_not_reproduced")
    assert not test["original_passed"]and test["test_limit"]==1e-4
    stats=test["details"]
    d=stats["cpu_vs_gpu4"]
    assert d["maximum"]==gap and d["ge_limit"]==sum(d["counts"])and max(d["maxima"])==gap
    assert (gap<1.e-4)==test["repeat_passed"]==d["passed"]
    assert rec["per_tensor_values"]==9*192*192
    readings=[["GPU 4장 중 첫 장",d],["GPU 한 장",stats["cpu_vs_gpu1"]],
            ["CPU에서 직접 실행",stats["cpu_vs_direct_cpu"]],["전환한 CPU에서 반복",stats["cpu_repeat"]]]
    rows=[[label,f"{v['maximum']:.9f}",v["ge_limit"],f"{v['maxima'][0]:.9f}",v["counts"][0],
           "충족"if v["passed"]else"미달"] for label,v in readings]
    planes=["경계","내부","거리","선분 1","선분 2","선분 3","선분 4","오류","약한 선"]
    where=", ".join(f"{planes[i]} {count}개" for i,count in enumerate(d["counts"])if count)or "없음"
    note="실패를 재현했다."if not test["repeat_passed"]else"최초 실패는 재현되지 않았다."
    return dict(passed=False,gap=gap,repeat=test["repeat_passed"],over=d["ge_limit"],boundary_max=d["maxima"][0]),[
      "### GPU에서 CPU로 바뀌면 같은 수치가 나오는가",
      f"**전체 출력의 일치 검사는 실패했다.** 고해상도 추론 두 건과 번호 지도 저장은 끝났고, 이어진 예외 주입 시험에서 장치 전환 후 최대 절대차가 0.000100 미만이어야 한다는 조건을 충족하지 못했다. 원래 로그와 두 측정 결과를 보존하고 같은 192×192 타일만 재검사했다. {note}",
      table(["전환한 CPU와 비교한 대상","최대 차이","기준 이상 개수","경계 최대 차이","경계 기준 이상","전체 결과"],rows),
      f"출력 9개 층에서 총 {rec['per_tensor_values']:,}개 값을 비교했다. 첫 행에서 허용차 이상인 출력은 {where}였다. 제품 후보 V가 분할에 쓰는 값은 첫 번째 경계층이다. 수치 허용차를 변경하거나 초과값을 제외하지 않았다. 이 차이의 내부 원인을 확정하지 못했다.",
      "한 타일에서 장치를 바꿔도 전체 영상의 최종 결정립 번호가 동일하다고 가정하지 않는다. 메모리가 모자라면 명시적 오류를 유지하고, GPU에서 한 타일까지 줄여도 실행이 불가능하면 해당 시야의 처리를 중단해 알린다. 별도 CPU 전환은 사용하지 않는다. 이번 관찰은 장치 간 수치 일치 여부에 관한 것이며, 별도로 측정한 정상 처리 시간과 실제 메모리 부족 발생 여부를 바꾸지 않는다."]


def run():
    _,token=locked()
    fs=dev_fields()
    scope=get(PRACTICE/"scope.json")
    assert scope["token"]==token and scope["selected"]==["cuda"]and not scope["cpu_aggregate"]
    saved=scope["change"]["finished_samples"]
    inputs=[PRACTICE/"scope.json"]
    devices=tuple(scope["selected"])
    metrics=[];latency=[];timings=[];size=[];problems=[]
    product={};high={};fast={};votes={};detail=[]
    for device in devices:
        product[device]={}
        fast[device]={}
        for tag in TAGS:
            source=PRACTICE/device/tag/"summary.json"
            a=get(source);inputs.append(source)
            spec=a["spec"]
            assert spec["device"]==device and spec["tag"]==tag and spec["token"]==token and spec["inputs"]==signature(files(tag))
            checked(a["files"])
            close(a["median"],median(a["medians"].values()))
            close(a["save"],median(b["save"]for b in a["results"]))
            for trial in a["results"]:metrics.append(dict(device=device,tag=tag,**trial))
            ev=[e for trial in [a["cold"],*a["results"]]for e in trial["events"]]
            count=sum(t["event"]=="oom"for t in ev)
            product[device][tag]=a
            factor=a["median"]/product[device]["cu33"]["median"]
            memory_ok=(a["allocated_mib"]or 0)<6144
            fast[device][tag]=dict(load=a["load"],cold=a["cold"]["seconds"],median=a["median"],seconds_by_field=a["medians"],
                        ratio=factor,valid=factor<=FORMULA["runtime"]and not count and memory_ok,oom=count,
                        peak=a["allocated_mib"],ram=a["process_mib"],reserved=a["reserved_mib"])
            latency.append([device.upper(),NAMES_REAL[tag],fmt(a["median"],3),fmt(factor,3)+"×",fmt(a["load"],3),
                fmt(a["cold"]["seconds"],3),fmt(a["save"],3),display_memory(a,"process_mib"),display_memory(a,"allocated_mib"),
                display_memory(a,"reserved_mib"),count])
            timings.append([device.upper(),NAMES_REAL[tag],*[fmt(a["medians"][f["key"]],3)for f in fs]])
        path=PRACTICE/"large"/device/"summary.json"
        if device=="cuda"and path.with_name("recovery.json").exists():path=path.with_name("recovery.json")
        inputs.append(path);rec=get(path)
        assert rec["spec"]["token"]==token and rec["spec"]["shape"]==list(LARGE)
        assert rec["spec"]["source"]==signature(files("v36"))
        checked(rec["files"]);high[device]=rec
        for tag in ("cu33","v36"):
            r=rec["results"][tag]
            assert r["route"]=="cu_microscope"
            y=labels(path.parent/(tag+".npz"));assert y.shape==LARGE
            assert int(np.sum(y==0))==r["unassigned"] and int(y.max())==r["max_label"]
            size.append([device.upper(),NAMES_REAL[tag],fmt(r["seconds"],3),int(np.unique(y[y>0]).size),r["unassigned"],
                         display_memory(r,"process_mib"),display_memory(r,"allocated_mib"),sum(e["event"]=="oom"for e in r["events"])])
        z=rec["oom_test"]
        assert z["injected"] and len(z["batch"])==3 and len(z["stopped"])==1 and z["batch_delta"]<1e-4
        problems.append([device.upper(),len(z["batch"]),f"{z['batch_delta']:.3g}",len(z["stopped"]),
                         f"{z['opt_delta']:.3g}"if z["opt_delta"]is not None else "해당 없음"])
    assert len(metrics)==REPEATS*len(devices)*len(TAGS)*4
    wide={k:high["cuda"]["results"][k]for k in ("cu33","v36")}
    summary=[]
    for tag in TAGS:
        rows,unit,ref=review_gpu(tag,fs,product["cuda"][tag])
        detail+=rows
        cnt={k:sum(r[k]for r in rows)for k in ("previous_id_diff","aligned_diff","all_px","previous_edge_diff","previous_review_diff")}
        votes[tag]=dict(counts=cnt,values=unit,previous=ref)
        summary.append([NAMES_REAL[tag],f"{cnt['previous_id_diff']:,}",cnt["aligned_diff"],cnt["previous_edge_diff"],cnt["previous_review_diff"],
             pct(ref["f1"],4),pct(unit["f1"],4),fmt(100*(unit["f1"]-ref["f1"]),5)])
    parity,explanation=cuda_parity(high["cuda"])
    flag={d:fast[d]["v36"]["valid"]and not high[d]["results"]["v36"]["events"] for d in devices}
    lead="GPU 정상 추론의 속도와 메모리 기준을 충족했다."if flag["cuda"]else"GPU 속도 또는 메모리 기준에 미달했다."
    body=["# GPU 전체 처리 시간과 반복성",
      f"현미경 경로의 V 보강은 0.4.33 대비 {fmt(fast['cuda']['v36']['ratio'],3)}배 시간이 걸렸다. {lead} 채택에는 사진 F1과 병합·분할 기준도 필요하다.",
      f"최종 장치 평가는 요청 변경에 따라 GPU만 집계했다. 중단 전에 저장한 0.4.33 CPU {saved}회는 보존했으나 세 방법의 같은 조건 측정이 완료되지 않아 비교에서 제외했다. CPU 고해상도와 장치 간 전체 번호 일치는 미확인이다. 초기에 이미 수행한 장치 전환 오류 검사는 별도 기록으로 제시한다.",
      "## 같은 공개 사진에서 신경망과 후처리를 함께 실행",
      "각 조합을 새 Python 프로세스에서 실행했다. 같은 두 논문의 검증 4시야를 반복마다 순서를 바꿔 세 번씩 분석했다. 시야별 중앙값 네 개의 중앙값이 대표 시간이다. 모든 반복에서 저장한 번호가 같은 GPU 안에서 일치했다. 0.4.35 보조 조합도 같은 조건으로 별도 측정했다.",
      "하드웨어는 RTX 4050 Laptop 6 GiB이며 CPU 연산은 PyTorch 2스레드, OpenCV 1스레드다. 실행 초는 메모리의 영상·대비·ROI를 넣은 뒤 경로 판정, 기존 DS의 8방향 평균, 윤곽선, 해당 시 추가 신경망, 영역 쌍 병합, 장치 동기화와 번호 반환까지다. 입력 준비·읽기, 보고서와 UI는 제외한다.",
      table(["장치","경로","실행 초","기존 대비","로드 초","첫 호출 초","저장 초","RAM MiB","GPU MiB","예약 MiB","OOM"],latency,2),
      "로드는 로컬 지문 검사와 가중치 적재를 포함하며 파이썬 시작·모듈 임포트와 별개다. 첫 호출은 256×192 px 공통 잘라내기로 초기화한 시간이다. 저장은 압축 번호 지도 한 장을 쓰는 중앙값이다. RAM은 Windows 프로세스 최고 작업 집합, GPU는 PyTorch 할당과 예약 최고치다. 운영체제 전체나 패키지 실행 직후의 점유량은 이 측정에서 알 수 없다.",
      "## 시야별 처리 시간과 이전 GPU 결과 대조",
      table(["장치","경로",*[f"{i+1} · {f['raw'].shape[1]}×{f['raw'].shape[0]}"for i,f in enumerate(fs)]],timings,2),
      table(["경로","번호 차이 px","번호 대응 후 px","경계 차이 px","검수 내 차이 px","이전 F1","반복 F1","ΔF1"],summary),
      "세 번 반복한 GPU 결과끼리는 시야마다 모든 번호가 같았다. 표의 차이는 이전 단계에서 보존한 GPU 번호와 이번 전체 경로의 차이다. 정수 번호가 달라진 경우와 경계가 이동한 경우를 구분했다. 검수 내 차이는 유효 범위 안에서 서로 다른 경계 화소 수다. 검증 사진에서의 F1이며 기존 7편 회귀 시험과 별도로 둔다.",
      f"0.4.33의 이전 결과와 이번 측정은 숫자가 많이 달라 보이지만 같은 구역에 다른 정수 번호가 붙을 수 있다. 시야별로 각 이전 구역과 가장 많이 겹친 현재 구역을 골랐고, 선택한 구역이 모두 달라 일대일로 대응했다. 이렇게 번호를 맞춘 뒤에는 {votes['cu33']['counts']['all_px']:,}화소 중 {votes['cu33']['counts']['aligned_diff']}화소만 달랐다. 한 화소 차이가 인접 경계 여러 화소에 영향을 줄 수 있다. 이 차이의 원인은 미확인이다.",
      "## 고해상도 처리",
      f"3072×2048 px 합성 영상을 가로세로로 반사해 이어 붙이고 흐림을 적용했다. 대비 입력에는 원본을 사용했다. 상태를 확인한 두 경로 모두 현미경 분기를 탔다. V의 추가 추론은 {high['cuda']['tiles']}개 겹침 타일에 나눴다. 속도와 크기만 시험하는 인공 부하이며 이 이미지의 결정립 개수를 정답과 비교하지 않는다.",
      table(["장치","경로","초","예측 개수","미할당 px","RAM MiB","GPU MiB","OOM"],size,2),
      "같은 GPU 프로세스에서 두 모델을 적재한 채 기존과 보강 순서로 실행했으므로 최고 메모리는 누적 상한이다. 더 큰 입력이나 동시 실행은 미확인이다.",
      "## 메모리 부족과 회복",
      table(["장치","축소 분기","최대 확률차","1타일 중지","CPU 전환 차이"],problems),
      "실제 메모리를 고갈시키지 않고 V의 한 묶음 처리 함수에 메모리 예외를 주입했다. 4개에서 2개, 1개로 줄여 결과를 다시 결합했다. 마지막 1개도 불가능하면 명시적인 오류로 멈췄다. GPU에서 CPU 전환을 따로 허용한 실험에서만 장치를 바꿨다. 이 제어는 연구용 타일 함수에 해당하며 다른 경로의 메모리 자동 복구까지 보장하지 않는다.",
      *explanation,
      "[전체 반복 원자료](../../../target/cu-study/reports/0.4.37-runtime.csv) · [기존 GPU 결과와의 차이](../../../target/cu-study/reports/0.4.37-devices.csv) · [호환성](COMPATIBILITY.md) · [절차](../REPLAY.md)"]
    save_csv(OUT/"reports/0.4.37-runtime.csv",metrics)
    save_csv(OUT/"reports/0.4.37-devices.csv",detail)
    save(HERE/"v37/OPERATION.md",body)
    put(PRACTICE/"summary.json",dict(token=token,inputs=signature([*inputs,Path(__file__).resolve()]),devices=fast,differences=votes,
          high=wide,guard=flag,samples=len(metrics),parity=parity,selected=list(devices),partial_cpu=saved))
    print(len(metrics),flag,votes["v36"]["counts"],flush=True)


if __name__=="__main__":run()
