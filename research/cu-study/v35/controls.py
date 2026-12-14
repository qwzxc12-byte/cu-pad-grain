"""Run the two new deterministic controls before the locked first screen is aggregated."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.run import *

def ensure_design(root,env):
    # On a fresh workspace the screen has not yet created design.json. Match run.py's schema.
    file=root/"design.json"
    lock=training_signature()
    if not file.exists():
        put(file,dict(at=now(),env=env(),inputs=lock,seeds=SEEDS,draw=DRAW,
                      main=CORE,models=TRANSFER,percentages=BUDGETS))
    actual=get(file)
    if actual["inputs"]!=lock:raise ValueError("Different training plan")
    checked(actual["inputs"])
    for k,value in [("seeds",SEEDS),("draw",DRAW),("main",CORE),("models",TRANSFER),("percentages",BUDGETS)]:
        if actual[k]!=json.loads(json.dumps(value)):raise ValueError("Different plan property "+k)
    return actual


if __name__=="__main__":
    pools.verify()
    pools.prepare_sim()
    checked(get(ARCH/"verification.json")["files"])
    proof=get(D/"smoke.json")
    assert proof["inputs"]==training_signature() and proof["success"]
    ensure_design(D,environment)
    if not (D/"stage-1.json").exists():
        blocked(1,screen_jobs(),8)
    blocked(0,[Experiment(a,"supervised",SEEDS[0]) for a in CORE])
    print("Deterministic controls prepared for stage 1 selection",flush=True)
