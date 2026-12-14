"""Investigate the failed CUDA-to-CPU parity assertion on its one tile. Keep both completed full-size timings."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.practical import *

LIMIT=1.e-4


def compare(a,b):
    assert a.shape==b.shape==(1,9,192,192)
    d=np.abs(a-b)
    assert np.isfinite(d).all()
    return dict(maximum=float(d.max()),mean=float(d.mean()),ge_limit=int((d>=LIMIT).sum()),
           maxima=[float(x.max())for x in d[0]],counts=[int((x>=LIMIT).sum())for x in d[0]],
           edge_mean=float(d[0,0].mean()),edge_hist=[int((d[0,0]>=v).sum())for v in (1.e-5,LIMIT,.001,.01)],
           passed=bool(d.max()<LIMIT))


def run():
    _,token=locked()
    directory=PRACTICE/"large"/"cuda"
    out=directory/"recovery.json"
    if out.exists():
        proof=get(out);checked(proof["files"]);checked(proof["diagnostics"])
        print("Checked",out,proof["state"],proof["oom_test"]["opt_delta"]);return
    assert not(directory/"summary.json").exists()
    logpath=OUT/"time37-cuda-high.log"
    failure=read(logpath)
    assert "assert gap<1e-4"in failure and "AssertionError"in failure
    history=[json.loads(x) for x in read(LOG).splitlines() if x.strip()]
    original=[r for r in history if r["task"]=="high"and r["device"]=="cuda"]
    assert [a["event"]for a in original]==["start","failure"]
    assert "assert gap<1e-4"in original[-1]["detail"]
    t0=now()
    spec=dict(device="cuda",token=token,source=signature(files("v36")),shape=list(LARGE))
    stamp=digest(json.dumps(spec,sort_keys=True).encode())
    record={};stored=[]
    for k in ("cu33","v36"):
        path=directory/(k+".npz")
        data=read_npz(path,stamp)
        y=data["labels"];item=json.loads(str(data["metadata"]))
        assert y.shape==LARGE and int(y.max())==item["max_label"]
        assert item["route"]=="cu_microscope"and str(item)in failure
        record[k]=item;stored.append(path)
    config()
    assert torch.cuda.is_available()
    f=large_image()
    raw=f["raw"]
    # Use the same checkpoint, input and batch as practical.recover. No full image recomputation.
    model,_=open_single("V","cuda")
    crops=np.stack([np.ascontiguousarray(np.rot90(raw[:192,:192],i))for i in range(4)])
    reference=batches(model,crops)
    def smaller(m,v):
        if len(v)>1:raise torch.cuda.OutOfMemoryError("injected batch OOM")
        return batches(m,v)
    def unavailable(m,v):
        if next(m.parameters()).is_cuda:raise torch.cuda.OutOfMemoryError("injected GPU unavailable")
        return batches(m,v)
    def one(m,v):raise torch.cuda.OutOfMemoryError("injected final OOM")
    attempts=[]
    split=adaptive(model,crops,attempts,op=smaller)
    batch_delta=float(np.max(np.abs(split-reference)))
    assert [r["batch"]for r in attempts]==[4,2,2]and batch_delta<LIMIT
    stopped=[]
    try:adaptive(model,crops[:1],stopped,op=one)
    except torch.cuda.OutOfMemoryError as ex:assert "Select CPU"in str(ex)
    else:raise AssertionError("Unexpected migration")
    assert len(stopped)==1 and next(model.parameters()).is_cuda
    events=[]
    cpu=adaptive(model,crops[:1],events,op=unavailable,allow_cpu=True)
    assert [e["event"]for e in events]==["oom","cpu_requested"]and not next(model.parameters()).is_cuda
    report=compare(cpu,reference[:1])
    direct,_=open_single("V","cpu")
    baseline=batches(direct,crops[:1])
    cross=compare(cpu,split[:1])
    local=compare(cpu,baseline)
    repeated=compare(cpu,batches(model,crops[:1]))
    tables=dict(cpu_vs_gpu4=report,cpu_vs_gpu1=cross,cpu_vs_direct_cpu=local,cpu_repeat=repeated)
    for k,v in tables.items():print(k,v["maximum"],v["ge_limit"],v["maxima"][0],v["counts"][0],flush=True)
    print("split batch",batch_delta,"parity under 0.0001",report["passed"],"over by channel",report["counts"],flush=True)
    status="parity_failure_reproduced"if not report["passed"]else"failure_not_reproduced"
    control=dict(injected=True,batch=attempts,batch_delta=batch_delta,stopped=stopped,opt_in=events,
              opt_delta=report["maximum"],test_limit=LIMIT,original_passed=False,repeat_passed=report["passed"],details=tables)
    proof=dict(spec=spec,raw=digest(raw.tobytes()),generated="Synthetic mirrored 4 x 4, blur 1 px, contrast=raw, full ROI",
        tiles=int(np.prod([len(window(i)[0])for i in LARGE])),started=original[0]["at"],failed=original[1]["at"],
        diagnostic_started=t0,diagnostic_ended=now(),state=status,results=record,oom_test=control,
        files=signature(stored),diagnostics=signature([Path(__file__).resolve(),logpath]),
        crop=digest(crops.tobytes()),per_tensor_values=int(cpu.size))
    put(out,proof)
    print("Diagnostic recorded, original assertion remains failed",out,flush=True)


if __name__=="__main__":run()
