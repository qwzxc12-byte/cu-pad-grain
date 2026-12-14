"""Read-only CPU checks against the preexisting development ID maps and metrics."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]=""
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.development import *
from tempfile import TemporaryDirectory
from copy import deepcopy


def expectations():
    src=get(ANCHOR)["summaries"]["B2"]
    def same():
        v=src["scores"]
        r=dict(mean=dict(v),seeds=[dict(v) for s in SEEDS],missing=0,first_missing=0)
        return {k:deepcopy(r)for k in (*MAIN,*SUPP)}
    z=same()
    assert decision(z,src)["chosen"]=="cu33"
    demo=MAIN[1]
    z[demo]["mean"]["count_error"]-=.04
    z[demo]["seeds"][0]["count_error"]-=.04
    assert decision(z,src)["chosen"]==demo
    z[demo]["seeds"][0]["merge_excess"]+=.006
    assert decision(z,src)["chosen"]=="cu33"
    z[demo]["mean"]["merge_excess"]+=.006
    assert decision(z,src)["challenger"]!=demo
    z=same()
    z[demo]["missing"]=1
    assert decision(z,src)["challenger"]!=demo
    assert sum(len(options(t,s)) for t,s in product(TAGS,SEEDS))==59
    assert len({(t,m)for t in TAGS for m in options(t,SEEDS[0])})==21


def test():
    check()
    expectations()
    fields=list(sim_set("tune"))
    with TemporaryDirectory(dir=BASE)as tmp:
        raw,ref=refsummary(fields,Path(tmp))
        for a,b in compare_sim(raw,raw).items():
            if b["n"]:assert b["diff"]==0. and b["diff_ci"]==[0.,0.],a
        print("All 18 reference maps and measurements, zero contrasts and exclusion rules verified",flush=True)
        ident=key("T",SEEDS[0])
        parent=BASE/"jobs"/ident
        if not (parent/"screen.json").is_file():raise RuntimeError("Wait for the initial pilot")
        pilot=get(parent/"screen.json")
        assert sha(parent/"screen.pt")==pilot["screen_sha"]
        run=Path(tmp)/"screen"
        from shutil import copyfile
        run.mkdir()
        copyfile(parent/"screen.pt",run/"model.pt")
        put(run/"run.json",dict(pilot,sha256=pilot["screen_sha"]))
        dest=Path(tmp)/"results"
        modes=options("T",SEEDS[0])
        def trial():
            return job(ident,"T",SEEDS[0],dest,run,"tune",modes,"single_development_check",
                       fields[:2],orig,"cpu",True)
        obj=trial()
        assert obj==trial()
        model=decode_model(run,"cpu")
        for f in fields[:2]:
            p=probability(model,f["raw"])
            with np.load(dest/(f["id"]+".npz"),allow_pickle=False)as z:
                assert np.array_equal(p[:8],z["links"])
                for c in modes:assert np.array_equal(z[c],segment(p,f["roi"],c,orig(f)))
        print("Pilot two-case CPU inference, expected risks and all cached masks checked",flush=True)

if __name__=="__main__":test()
