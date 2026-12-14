"""Join one entry per saved training artifact to the test manifest. Count continuation once, not twice."""
from pathlib import Path
import sys,os,csv
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from collections import Counter
from statistics import median

REP=OUT/"reports"
SETS_OF_RUNS={"34-rows":("0.4.34","구조별 경계",V34),
  "35-rows":("0.4.35","학습 방식",V35/"jobs"),"35-composition":("0.4.35","25% 구성 보충",V35/"composition/jobs"),
  "36-training":("0.4.36","합성 개체",V36/"jobs"),"36-photo-train":("0.4.36","실사 보조",V36/"real/jobs")}


def records(tag):
    with (REP/f"0.4.{tag}.csv").open(encoding="utf-8-sig",newline="")as file:return list(csv.DictReader(file))


def main():
    plans,token=locked()
    groups=get(REG/"groups.json")
    assert groups["token"]==token
    cases={**plans["regression"],**plans["synthetic"]}
    models=[];join={};paths=[Path(__file__).resolve(),REG/"groups.json",LOCK,DATA/"manifest.json"]
    finished={}
    cpu_device=get(D/"compatibility/compat.json")["models"]["arms"]
    for p,(tag,scope,root0)in SETS_OF_RUNS.items():
        vals=records(p)
        paths.append(REP/f"0.4.{p}.csv")
        if p=="35-composition":
            assert Counter(r["source"]for r in vals)=={"extra":60,"main":18,"sensitivity":12}
            keep=[]
            for r in vals:
                if r["source"]=="extra":keep.append(r)
                else:assert join[r["weight"]]["id"]==r["id"]
            vals=keep
        local=[]
        for v in vals:
            key=v.get("id",v.get("run"))
            home=root0/key
            code=home/"run.json"
            paths.append(code)
            r=get(code)
            cfg=r["cfg"]
            h=r["sha256"]
            assert v.get("sha256",v.get("weight",v.get("sha")))==h
            model=home/"model.pt"
            assert model.stat().st_size==r["model_bytes"] and sha(model)==h and h not in join
            assert cfg["id"]==key and r["status"]in ("complete","screen")
            assert datetime.fromisoformat(r["ended"])>=datetime.fromisoformat(r["started"])
            assert cfg["seed"]==int(v["seed"]) and r["epoch"]==int(v.get("epoch",v.get("trained",32)))
            seconds=float(v.get("train_s",v.get("training_s",v.get("seconds"))))
            close(seconds,r["train_seconds"])
            assert r["validation_seconds"]>=0
            condition="dev-only"
            test=None
            if key in cases:
                spec=cases[key]
                assert h==spec["sha"] and spec["path"]==home.as_posix()
                if key in plans["regression"]:
                    z=get(IDX/(key+".json"))
                    assert z["job"]==spec
                    test=z["results"]["primary"]["macro"]["f1"]
                    condition="photo-7"
                else:condition="synthetic-324"
            elif r["status"]=="screen":condition="screen"
            elif cfg.get("mask_only"):condition="pretrain-only"
            row=dict(stage=tag,task=scope,id=key,arch=cfg.get("arch",cfg.get("architecture")),
                  mode=cfg.get("mode",v.get("method",v.get("arm","supervised"))),seed=cfg["seed"],status=r["status"],
                  start_utc=r["started"],end_utc=r["ended"],epochs=r["epoch"],batch=cfg["batch"],learning_rate=cfg["lr"],
                  init=cfg.get("init"),parent=cfg.get("parent"),budget_pct=cfg.get("pct",v.get("nominal_budget")),draw=cfg.get("draw"),
                  train_s=r["train_seconds"],held_dev_s=r["validation_seconds"],parameters=r["params"],bytes=r["model_bytes"],
                  sha256=h,peak_gpu_mib=r["max_mib"],peak_process_mib=r["process_peak_mib"],phase=condition,
                  cut=r.get("dev",{}).get("cut"),dev_boundary_f1=r.get("dev",{}).get("f1"),test_photo_primary_f1=test,
                  record=code.as_posix(),record_sha=sha(code))
            models.append(row);local.append(row);join[h]=row
        finished[p]=local
        print(p,len(local),"verified model file and run",flush=True)
    assert len(models)==len(join)==393
    assert all(r["sha"]in join for r in cpu_device.values())
    assert Counter(v["phase"]for v in models)["photo-7"]==243
    assert Counter(v["phase"]for v in models)["synthetic-324"]==10
    assert len([t for t in models if t["status"]=="screen"])==28
    refit=[]
    for tag in ("E","T"):
        for seed in SEEDS:
            k=f"links-{tag}-s{seed}"
            folder=V36/"refit"/k
            val=get(folder/"fit.json")
            assert val["cases"]==720 and val["id"]==k and sha(folder/"parameters.json")==val["sha256"]
            paths.extend([folder/"parameters.json",folder/"fit.json"])
            refit.append({k1:v for k1,v in val.items()if k1 not in ("inputs","used")})
    assert len({v["sha256"]for v in refit})==6
    tot=0
    table0=[]
    for key,data in finished.items():
        t,s,d=SETS_OF_RUNS[key]
        secs=sum(v["train_s"]for v in data)
        tot+=secs
        table0.append([t,s,len(data),sum(v["status"]=="screen"for v in data),sum(v["phase"]=="photo-7"for v in data),
             sum(v["phase"]=="synthetic-324"for v in data),fmt(secs/3600,3),fmt(sum(v["held_dev_s"]for v in data)/3600,3),
             fmt(max(v["peak_gpu_mib"]for v in data),1),fmt(max(v["peak_process_mib"]for v in data),1)])
    counts=Counter(v["phase"]for v in models)
    assert counts["pretrain-only"]==18
    assert [len(f)for f in finished.values()]==[34,254,60,24,21]
    refit_s=sum(v["training_s"]for v in refit)
    rx=sum(v["extract_s"]for v in refit)
    group=records("37-costs")
    assert len(group)==243 and all(v["model"]in join and v["id"]==join[v["model"]]["id"]for v in group)
    err=sum(int(v["events"])for v in group)
    real_rows=records("37-scores")
    terms=Counter(t["condition"]for t in real_rows)
    assert len(real_rows)==520 and len(records("37-fields"))==7280
    paths+=[REP/f"0.4.37-{q}.csv"for q in ("costs","scores","fields")]
    summary=["# 실행별 근거와 계산량",
       f"0.4.34~36에 저장한 서로 다른 신경망 체크포인트 {len(models)}개의 SHA-256, 설정과 시작·종료 시각을 대조했다. 이 중 28개는 8회 선별까지만 실행한 파일이다. 학습 갱신에 기록된 시간을 더하면 {fmt(tot/3600,2)}시간이다. 0.4.33의 이전 학습과 보고서, 자료 준비, 선별 대기 및 드라이버 시간은 포함하지 않았다.",
       table(["단계","분류","저장","선별만","사진 시험","합성 시험","갱신 h","검증 h","GPU MiB","RAM MiB"],table0,2),
       "한 학습이 선별에서 정식 비교로 이어지면 마지막 기록 한 번만 포함했다. 25% 구성 실험 90개 중 30개는 이미 주 학습 파일에 있어 60개만 추가했다. 0.4.35의 영상 복원용 사전학습 18개는 직접 선 점수를 매기지 않는다. 합성 24개는 검증을 거친 후 첫 시드 8개와 T의 남은 두 시드만 시험했다. RAM은 누적 프로세스 최고 작업 집합이고 GPU는 학습 중 할당 최고치다. 위의 검증 시간은 갱신 사이에 기록된 내부 평가에 한한다.",
       f"영역 쌍 분류기 6개는 별도다. 각 조건에 훈련 720시야를 사용했다. 접촉 정보 추출은 총 {fmt(rx/60,1)}분, 적합은 총 {fmt(refit_s/60,1)}분이었다. 각 파일과 입력의 해시는 별도 목록에 있다.",
       "## 회귀 시험과 실패 기록",
       f"사진 경계 학습의 고정 시험은 81개 조건의 3시드로 243개다. 기본 분할 {terms['primary']}건, 원시 경계 {terms['raw']}건, 공통 문턱 {terms['common']}건, R3 영역 쌍 {terms['pair']}건, 임시 라벨 결합 {terms['mix']}건, V 보강 {terms['add']}건이어서 총 520개 결과와 7,280개 시야 행이다. 같은 사진을 반복해 비교한 것으로 표본 수는 7편이다. 사진 추론기의 예외 기록은 총 {err}건이다.",
       "준비 단계에서 빠진 입력 인수, 결정적 연산과 체크포인트 재개 검사, 선별 집계 중단과 보완, 보간의 역전파, 검수 대상에서 유효 경계를 처리하던 문제는 단계별 기록에 정리했다. 실패한 초기 점검은 정상 학습 건수에 더하지 않았다. 별도로 보관한 작업 기록에는 준비·집계·표시 코드의 실패와 복구도 포함한다.",
       "## 어떤 파일을 보나",
       "- [신경망 393개](../../../target/cu-study/reports/0.4.37-runs.csv)에서 연구 ID, 회차, 시드, 구조, 학습 시간, 메모리, 지문과 run.json을 찾을 수 있다. 이름과 해시를 함께 사용한다. 표의 작은 점수는 0~1 척도다. 작업 폴더에 보관한 체크포인트와 원본 자료는 보고서 묶음에 넣지 않는다.",
       "- [영역 쌍 분류기 6개](../../../target/cu-study/reports/0.4.37-refits.csv), [회귀 시험 원수치](../../../target/cu-study/reports/0.4.37-scores.csv), [개별 시야](../../../target/cu-study/reports/0.4.37-fields.csv), [합성 시야별 수치](../../../target/cu-study/reports/0.4.37-synthetic-fields.csv)를 따로 기록한다.",
       "- [구조별 제원](../v34/RESULTS.md), [학습 방식별 비교](../v35/RESULTS.md), [합성 모델](../v36/RESULTS.md), [현미경 경로 실측](OPERATION.md), [재현 순서](../REPLAY.md)를 함께 읽는다."]
    save_csv(REP/"0.4.37-runs.csv",models)
    save_csv(REP/"0.4.37-refits.csv",refit)
    save(HERE/"v37/RUNS.md",summary)
    put(D/"ledger.json",dict(token=token,inputs=signature(paths),total=len(models),training_s=tot,refit_s=refit_s,extract_s=rx,
         types=dict(counts),actual_events=err,regression=dict(terms),verified=now()))
    print(dict(counts),round(tot/3600,4),round(refit_s/60,2),flush=True)


if __name__=="__main__":main()
