"""Spawn a fresh process per model and device. Includes the copy to host."""
from time import perf_counter
START=perf_counter()
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
import argparse
import subprocess
import statistics
import traceback

D=OUT/"v34"
P=D/"profiles"


def child(folder,device):
    from predict import load_model,settings,process_memory,sync,torch,np,cv2,batches,tiled,write_npz,grow
    settings(SEEDS[0])
    dev=np.load(DATA/"tune.npy",allow_pickle=False)[:,0]
    test=np.tile(dev[0],(3,4))[:512,:768]
    large=np.tile(dev[1],(11,16))[:2048,:3072]
    tag=folder.name+"-"+device
    out=P/(tag+".json")
    a=perf_counter()
    r=get(folder/"run.json")
    m,cut=load_model(folder,device)
    sync(device)
    b=perf_counter()
    first=batches(m,dev[:1])
    sync(device)
    c=perf_counter()
    if device=="cuda":first_peak=torch.cuda.max_memory_allocated()
    else:first_peak=0
    result=dict(id=folder.name,device=device,sha256=r["sha256"],cut=cut,threads=2,
        init_s=a-START,load_s=b-a,first_s=c-b,inside_s=c-START,setup_mem_mib=process_memory(),
        first_cuda_mib=first_peak/2**20,weights_mib=(folder/"model.pt").stat().st_size/2**20)
    def timed(op,n=1,warmup=False):
        if warmup:op()
        seconds=[]
        for i in range(n):
            sync(device)
            t=perf_counter()
            v=op()
            sync(device)
            seconds.append(perf_counter()-t)
        return v,dict(median=statistics.median(seconds),duration=seconds)
    for n in [1,4]:
        values,stat=timed(lambda:batches(m,dev[:n]),7,True)
        result["batch"+str(n)]=dict(images_per_s=n/stat["median"],**stat)
        if n==1:np.testing.assert_allclose(values,first,atol=2e-6)
    if device=="cuda":torch.cuda.reset_peak_memory_stats()
    events=[]
    field,result["medium"]=timed(lambda:tiled(m,test,events=events),3)
    labels,result["watershed"]=timed(lambda:grow(field[0],np.ones(test.shape,bool),cut),3)
    if device=="cuda":
        large_map,result["large"]=timed(lambda:tiled(m,large,events=events))
        assert large_map.shape==(1,*large.shape)
        result["cuda_mib"]=torch.cuda.max_memory_allocated()/2**20
        result["reserved_mib"]=torch.cuda.max_memory_reserved()/2**20
    result.update(medium_shape=test.shape,high_shape=large.shape if device=="cuda" else None,
                  peak_rss_mib=process_memory(),events=events,updated=now())
    write_npz(P/(tag+".npz"),medium=field[0],labels=labels,small=first[0,0])
    put(out,result)
    print(tag,"1x",round(result["batch1"]["median"]*1000,2),
          "4x",round(result["batch4"]["images_per_s"],2),
          "512",round(result["medium"]["median"],3),"s",len(events),"recoveries",flush=True)


def run():
    P.mkdir(exist_ok=True,parents=True)
    study=get(D/"summary.json")
    checked(get(D/"design.json")["files"])
    inputs=signature([D/"summary.json",HERE/"v34/profile.py",HERE/"v34/field-plan.md",HERE/"predict.py"])
    ids=[study["rows"][a]["ids"][0] for a in study["ranking"]]
    import random
    work=[(k,d) for k in ids for d in ["cpu","cuda"]]
    random.Random(584712).shuffle(work)
    times={}
    for ident,device in work:
        k=ident+"-"+device
        p=P/(k+".time.json")
        if p.exists():
            r=get(p)
            assert r["inputs"]==inputs
            assert sha(P/(k+".json"))==r["metrics"]
            assert sha(P/(k+".npz"))==r["outputs"]
            times[k]=r
            continue
        start=perf_counter()
        begun=now()
        cmd=[sys.executable,"-I","-B","-X","utf8","-u",str(Path(__file__)),ident,device]
        proc=subprocess.run(cmd)
        if proc.returncode:
            log(P/"errors.jsonl",dict(id=k,time=now(),code=proc.returncode))
            raise RuntimeError("Failed measurement "+k)
        duration=perf_counter()-start
        row=dict(inputs=inputs,begun=begun,ended=now(),total_s=duration,
                 metrics=sha(P/(k+".json")),outputs=sha(P/(k+".npz")))
        put(p,row)
        times[k]=row
    import numpy as np
    report={}
    for ident in ids:
        item={d:get(P/(ident+"-"+d+".json")) for d in ["cpu","cuda"]}
        with np.load(P/(ident+"-cpu.npz")) as cpu,np.load(P/(ident+"-cuda.npz")) as gpu:
            delta=np.abs(cpu["medium"]-gpu["medium"])
            item.update(max_abs=float(delta.max()),mean_abs=float(delta.mean()),
                        labels_differ=int((cpu["labels"]!=gpu["labels"]).sum()))
            def border(a):
                e=np.zeros(a.shape,bool)
                e[:-1,:]|=a[:-1,:]!=a[1:,:]
                e[:,:-1]|=a[:,:-1]!=a[:,1:]
                return e
            item["edge_diff"]=int((border(cpu["labels"])!=border(gpu["labels"])).sum())
        report[ident]=item
    put(P/"summary.json",dict(inputs=inputs,profiles=report,processes=times))


if __name__=="__main__":
    if len(sys.argv)>1:
        child(D/sys.argv[1],sys.argv[2])
    else:
        run()
