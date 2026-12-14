"""Explicit, local-only research commands. No service is started. No existing model is replaced."""
from pathlib import Path
import os
import sys
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from local.records import (local,inspect,combine,local_audit,sample,windows,batches,FILES,identity,TRUSTED)
from common import *
import argparse
from time import perf_counter
from collections import defaultdict
from learn import (torch,settings,pack,augment,normalize,update,supervised,atomic_save,reload,save_snapshot,resume,build)
from predict import tiled,views,calibrated,load_model
from score import aggregate,stats
from domain import edges
from v35.objectives import ema,reconstruction
from v35.encoders import transfer
import copy
import numpy as np
import cv2

FORMAT="cu-offline-study/1"


def network_barrier(event,args):
    if event in ("socket.connect","socket.getaddrinfo","socket.gethostbyname","socket.sendto","socket.sendmsg"):
        raise RuntimeError("이 연구 명령에서는 네트워크 연결을 사용할 수 없습니다.")


def output(folder,resume_mode=False):
    root=local(folder)
    if resume_mode:
        if not (root/"resume.pt").is_file():raise ValueError("재개 스냅샷 없음")
        if (root/"run.json").exists():raise ValueError("이미 정상 완료한 실행입니다.")
    else:
        if root.exists() and any(root.iterdir()):raise FileExistsError("새 출력 폴더를 지정하세요.")
        root.mkdir(parents=True,exist_ok=True)
    return root


def verify_source(folder):
    folder=local(folder)
    for f in ("run.json","model.pt"):local(folder/f)
    r=get(folder/"run.json")
    if sha(folder/"model.pt")!=r["sha256"]:raise ValueError("모델 지문 불일치")
    cfg=r["cfg"]
    if cfg["arch"] not in ("hybrid","attention","plain","ds","segformer","nested"):
        raise ValueError("이 실행기가 지원하지 않는 모델 구조입니다.")
    if r.get("format")==FORMAT:
        if "history" not in r or "lineage" not in r["history"]:raise ValueError("모델 출처 누락")
    elif not (r["sha256"] in research_hashes()):
        raise ValueError("별도 연구 목록에서 확인되지 않은 모델입니다.")
    return r


def research_hashes():
    d=OUT/"v34"
    result=set()
    for folder in (d,OUT/"v35/jobs"):
        for r in folder.glob("*/run.json"):
            v=get(r)
            if v["epoch"]==32:result.add(v["sha256"])
    return result


def take(a,n,rng):
    idx=np.concatenate([rng.permutation(len(a)) for _ in range((n+len(a)-1)//len(a))])[:n]
    return a[idx]


def record_state(d,history):
    put(d/"origin.json",history)


def train(args,interrupt_after=None):
    if args.epochs<1 or args.batch<1 or not 0<args.cut<1 or not 0<args.lr<=1:raise ValueError("학습 설정을 확인하세요.")
    device=args.device
    if device=="cuda" and not torch.cuda.is_available():raise ValueError("명시한 CUDA 장치가 없습니다.")
    settings(args.seed)
    torch.use_deterministic_algorithms(True)
    # Read pixel fingerprints for leakage checks. Only train rows go into a batch.
    rows,history=inspect(args.manifest,content={"train"})
    if args.initial:
        initial=verify_source(args.initial)
        if initial["cfg"]["arch"]!=args.arch:raise ValueError("구조가 다른 체크포인트입니다.")
        history=combine(history,initial.get("history") if initial.get("format")==FORMAT else None)
    else:initial=None
    labels,raw,_,support=batches(rows,include_labels=args.mode!="mask",masks=True)
    if args.mode!="mask" and labels is None:raise ValueError("검수한 훈련 라벨이 필요합니다.")
    if args.mode in ("mask","teacher") and raw is None:raise ValueError("훈련 전용 미표시 영상이 필요합니다.")
    if labels is not None:labels=pack(labels)
    root=output(args.out,args.resume)
    model=build(args.arch)
    if initial:
        state=reload(local(args.initial)/"model.pt")
        encoder=initial["cfg"].get("mode") in ("mask","coco-mask")
        transfer(model,args.arch,state["model"],encoder)
        del state
    model=model.to(device,memory_format=torch.channels_last)
    opt=torch.optim.AdamW(model.parameters(),lr=args.lr,weight_decay=.005,foreach=False)
    sched=torch.optim.lr_scheduler.CosineAnnealingLR(opt,T_max=args.epochs,eta_min=.06*args.lr)
    teacher=copy.deepcopy(model).eval().requires_grad_(False) if args.mode=="teacher" else None
    cfg=dict(arch=args.arch,seed=args.seed,batch=args.batch,device=device,epochs=args.epochs,lr=args.lr,mode=args.mode,
             cut=args.cut,lineage=history["identity"],source=initial["sha256"] if initial else None,
             recipe=signature([HERE/n for n in ("local/records.py","local/workflow.py","learn.py","models.py",
                      "v35/objectives.py","v35/encoders.py","score.py","predict.py")]))
    snap=root/"resume.pt"
    if args.resume:
        run,t=resume_cpu_safe(snap,model,opt,sched,cfg,device)
        if teacher is not None:teacher.load_state_dict(t,strict=True)
    else:
        run=dict(cfg=cfg,format=FORMAT,history=history,started=now(),epoch=0,step=0,loss=[],
                 params=sum(p.numel()for p in model.parameters()),labeled=0 if labels is None else len(labels),
                 unlabeled=0 if raw is None else len(raw))
        record_state(root,history)
    count=len(raw) if args.mode=="mask" else len(labels)
    n=args.batch*((count+args.batch-1)//args.batch)
    for ep in range(run["epoch"]+1,args.epochs+1):
        rng=np.random.default_rng([args.seed,ep,91])
        model.train()
        losses=[]
        if labels is not None:
            annotated=augment(take(labels,n,rng),args.seed,ep)
        if args.mode!="supervised":
            sel=take(np.arange(len(raw)),n,rng)
            joined=np.stack([raw[sel].astype("f")/255,support[sel].astype("f")],axis=1)
            both=augment(joined,args.seed+7,ep)
            source,weights=both[:,:1],both[:,1:2]
        for j in range(0,n,args.batch):
            sl=slice(j,j+args.batch)
            opt.zero_grad(set_to_none=True)
            if args.mode=="mask":
                original=normalize(torch.from_numpy(source[sl]).to(device))
                m=rng.random((args.batch,1,24,24))<.55
                mask=torch.from_numpy(m.repeat(8,2).repeat(8,3).astype("f")).to(device)
                mask=mask*torch.from_numpy(weights[sl]).to(device)
                pred=model(original*(1-mask)+.5*mask)
                loss=reconstruction(pred,original,mask)
            else:
                b=torch.from_numpy(annotated[sl]).to(device)
                loss=supervised(model(normalize(b[:,:1])),b)
                if teacher is not None:
                    x=source[sl]
                    with torch.no_grad():target=teacher(normalize(torch.from_numpy(x).to(device)))
                    noise=rng.normal(0,.02,x.shape).astype("f")
                    drift=rng.uniform(-.05,.05,(args.batch,1,1,1)).astype("f")
                    perturb=torch.from_numpy(np.clip(x+noise+drift,0.,1.)).to(device)
                    proposal=model(normalize(perturb))
                    weight=(.2+.8*torch.nn.functional.max_pool2d(target,5,1,2))*torch.from_numpy(weights[sl]).to(device)
                    extra=3*((proposal-target).square()*weight).sum()/weight.sum().clamp_min(1.)
                    loss=loss+.55*min(1,ep/8)*extra
            update(loss,model,opt)
            run["step"]+=1
            if teacher is not None:ema(teacher,model,run["step"])
            losses.append(loss.detach().item())
        run.update(epoch=ep)
        run["loss"].append(float(np.mean(losses)))
        state=None if teacher is None else teacher.state_dict()
        if device=="cuda":
            save_snapshot(snap,model,opt,sched,run,state)
        else:
            atomic_save(dict(model=model.state_dict(),optimizer=opt.state_dict(),sched=sched.state_dict(),
                             cpu_rng=torch.get_rng_state(),run=run,extra=state),snap)
            put(snap.with_suffix(".sha.json"),dict(sha256=sha(snap)))
        log(root/"events.jsonl",dict(epoch=ep,loss=run["loss"][-1],at=now()))
        if ep==interrupt_after:return dict(paused=ep)
    f=root/"model.pt"
    cut=None if args.mode=="mask" else args.cut
    atomic_save(dict(arch=args.arch,seed=args.seed,model=model.state_dict(),cut=cut,epoch=args.epochs,mode=args.mode),f)
    run.update(sha256=sha(f),status="complete",ended=now(),dev=dict(cut=cut))
    put(root/"run.json",run)
    return dict(status=run["status"],epoch=run["epoch"],sha256=run["sha256"],labeled=run["labeled"],unlabeled=run["unlabeled"])


def resume_cpu_safe(snap,model,opt,sched,cfg,device):
    if device=="cuda":return resume(snap,model,opt,sched,cfg)
    if sha(snap)!=get(snap.with_suffix(".sha.json"))["sha256"]:raise ValueError("재개 스냅샷 지문 불일치")
    data=reload(snap)
    if data["run"]["cfg"]!=cfg:raise ValueError("처음과 동일한 설정·자료로 재개하세요.")
    model.load_state_dict(data["model"],strict=True)
    opt.load_state_dict(data["optimizer"])
    sched.load_state_dict(data["sched"])
    torch.set_rng_state(data["cpu_rng"])
    return data["run"],data["extra"]


def score_or_queue(args):
    mode=args.command
    roles=["train"] if mode=="rank" else [args.split]
    src=verify_source(args.model)
    if src["dev"]["cut"] is None:raise ValueError("영상 복원 사전학습은 경계 모델로 미세조정한 후 사용하세요.")
    rows,meta=inspect(args.manifest,content=set(roles) if mode!="lock" else set())
    combine(meta,src.get("history") if src.get("format")==FORMAT else None)
    cfg=src["cfg"]
    settings(cfg["seed"])
    target=local(args.model)
    model,cut=load_model(target,args.device)
    if mode=="evaluate" and args.split=="test":
        if not args.lock:raise ValueError("시험은 먼저 고정한 체크포인트·자료로만 평가하세요.")
        lock=get(local(args.lock))
        if lock["model"]!=src["sha256"] or lock["data"]!=meta["identity"] or lock["cut"]!=cut:
            raise ValueError("고정 후 체크포인트·자료·문턱이 달라졌습니다.")
    if mode=="lock":
        dest=local(args.out)
        if dest.exists():raise FileExistsError(dest.name)
        return write_new(dest,dict(model=src["sha256"],data=meta["identity"],cut=cut,at=now()))
    results=[]
    for row in rows:
        if row["split"] not in roles:continue
        a=sample(row)
        if mode=="rank":
            # No truth goes into inference. Keep partially marked fields, but exclude already reviewed pixels.
            wanted=a["wanted"]
            if not wanted.any():continue
            p,sd=views(model,a["raw"],4,batch=args.batch)
            u=sd[0]+.25*(1-np.abs(p[0]-.5)*2)
            for w in windows(a):
                x,y,width,height=w["rect"]
                sl=np.s_[y:y+height,x:x+width]
                vals=u[sl][wanted[sl]]
                if len(vals)<4:continue
                results.append(dict(id=a["id"],xywh=w["rect"],priority=float(np.percentile(vals,95)),
                                    unreviewed=int(len(vals)),condition=a["condition"],status="review_requested"))
        else:
            if not a["reviewed"]:raise ValueError("검증·시험 자료에는 독립 검수 라벨이 필요합니다.")
            events=[]
            start=perf_counter()
            p=tiled(model,a["raw"],batch=args.batch,events=events)[0]
            ids=calibrated(p,a["roi"],cut)
            seconds=perf_counter()-start
            grade=stats(edges(ids),a["truth"],a["valid"],a["weak"],full=True)
            d=dict(key=a["id"],die=a["die"],condition=a["condition"],seconds=seconds,events=events,**grade)
            if a["instance"] is not None and a["sx"] is not None:
                import grain_nn as nn
                d["size"]=nn.region_metrics(ids,a["instance"],a["valid"],a["sx"]*a["sy"],weak=a["weak"])
            results.append(d)
    if not results:raise ValueError("이 용도에 맞는 유효 샘플이 없습니다.")
    if mode=="rank":
        results.sort(key=lambda item:(-item["priority"],item["id"],item["xywh"]))
        value=dict(kind="unreviewed-queue",items=results)
    else:
        def group(fields):
            scored=aggregate([dict(x,doi=x["die"]) for x in fields])
            return dict(dies=scored["papers"],summary=scored["macro"])
        value=dict(kind="local-evaluation",per_field=results,split=args.split,**group(results),
                   by_condition={c:group([x for x in results if x["condition"]==c])
                                 for c in sorted(set(r["condition"] for r in results))})
    return write_new(local(args.out),dict(**value,model=src["sha256"],data=meta["identity"],at=now()))


def write_new(dest,data):
    dest.parent.mkdir(exist_ok=True,parents=True)
    with dest.open("x",encoding="utf8") as f:json.dump(data,f,ensure_ascii=False,indent=2,allow_nan=False)
    return dict(saved=dest.name,sha=sha(dest))


def parser():
    p=argparse.ArgumentParser(description="Cu Grain · 오프라인 연구")
    commands=p.add_subparsers(dest="command",required=True)
    for name in ("audit","train","rank","evaluate","lock"):
        q=commands.add_parser(name)
        q.add_argument("manifest")
        if name=="audit":
            q.add_argument("--geometry",action="store_true")
            continue
        q.add_argument("--out",required=True)
        q.add_argument("--device",choices=["cpu","cuda"],default="cpu")
        q.add_argument("--batch",type=int,default=2)
        if name=="train":
            q.add_argument("--arch",choices=["plain","attention","hybrid","ds","segformer","nested"],default="hybrid")
            q.add_argument("--mode",choices=["mask","supervised","teacher"],default="supervised")
            q.add_argument("--initial")
            q.add_argument("--lr",type=float,default=.0006)
            q.add_argument("--epochs",type=int,default=32)
            q.add_argument("--seed",type=int,default=20261214)
            q.add_argument("--cut",type=float,default=.18)
            q.add_argument("--resume",action="store_true")
        else:
            q.add_argument("--model",required=True)
            q.add_argument("--split",choices=["tune","test"],default="tune")
            q.add_argument("--lock")
    return p


def main():
    sys.addaudithook(network_barrier)
    args=parser().parse_args()
    if args.command=="audit":
        result=local_audit(args.manifest)
        if args.geometry:
            from local.records import geometry_flags
            result["geometry"]=geometry_flags(args.manifest)
    elif args.command=="train":result=train(args)
    else:result=score_or_queue(args)
    print(json.dumps(result,ensure_ascii=False,allow_nan=False))


if __name__=="__main__":main()
