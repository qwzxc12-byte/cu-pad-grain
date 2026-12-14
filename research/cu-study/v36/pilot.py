"""Retrospective CPU check of eight short training pilots, separate from GPU model selection."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]=""
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.development import *
from shutil import copyfile


def main():
    screen=get(BASE/"screen.json")
    assert screen["token"]==sha(BASE/"design.json")
    assert len(screen["records"])==8
    test=BASE/"pilot"
    stamp=digest(json.dumps(signature([*paths(),BASE/"screen.json",Path(__file__).resolve()]),sort_keys=True).encode())
    regs={}
    fields=list(sim_set("tune"))
    for a in TAGS:
        ident=key(a,SEEDS[0])
        src=BASE/"jobs"/ident
        rec=screen["records"][ident]
        state=test/"stage"/ident
        state.mkdir(parents=True,exist_ok=True)
        assert sha(src/"screen.pt")==rec["screen_sha"] and rec["epoch"]==4
        target=state/"model.pt"
        if not target.exists():copyfile(src/"screen.pt",target)
        assert sha(target)==rec["screen_sha"]
        put(state/"run.json",dict(rec,sha256=rec["screen_sha"]))
        choices=options(a,SEEDS[0])
        root=test/"fields"/ident
        report=job(ident,a,SEEDS[0],root,state,"tune",choices,stamp,fields,orig,"cpu")
        regs[ident]=dict(wall=rec["history"][0]["wall_f1"],cond={k:v["scores"]for k,v in report["summaries"].items()},
            secs={k:median(v)for k,v in report["elapsed"].items()})
    put(test/"summary.json",dict(stamp=stamp,runs=regs))
    print("8 early runs, 21 paired conditions, 18 fields",flush=True)

if __name__=="__main__":main()
