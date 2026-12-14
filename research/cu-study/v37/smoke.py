"""Read-only, CPU-only interface checks on fixed public test inputs, after freeze."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contexts import *
from v37.simulation import cases,cut_bound,split_graph,vintage_map
from domain import edges
from v36.separate import support_tiny
from v36.multi import probability,decode_model
from v36.refit import reclassify,load_cost


def main():
    assert not torch.cuda.is_available()
    config()
    doc,token=locked()
    name,f=next((k,v)for k,v in sources("external")if k=="OnA")
    base=open_legacy("cu33","cpu")
    ext,cut=open_single("V","cpu")
    out,tr=original(base,f,"cu33")
    assert tr["route"]==active(base,f)[0]
    events=[]
    blobs,ts=predict_single(ext,f,"V",cut,events)
    y,_=join(out,tr["route"],blobs["prob"],f,"v36")
    z,_=standalone(base,ext,f,events)
    assert np.array_equal(y["labels"],z)
    assert not events
    for method in ("r3","cu32"):
        m=open_legacy(method,"cpu")
        x,r=original(m,f,method)
        assert x["labels"].shape==f["raw"].shape
        del m
    print("Small public field and both product paths executed on CPU",f["raw"].shape,flush=True)
    case=next(cases("original",True))
    y,t,h=vintage_map("original","cu33",case["id"])
    links=link_scores(base.grain_links,case["raw"])
    y0=split_graph(case["roi"],links)
    abc=cut_bound(case,links,y0)
    print("CPU graph difference from GPU in one smoke check",int((edges(y)^edges(y0)).sum()),flush=True)
    name=f"links-T-s{FIRST}"
    arm=decode_model(Path(doc["synthetic"][name]["path"]),"cpu")
    p=probability(arm,case["raw"])
    h=support_tiny(p[:8],p[12])
    pred=split_graph(case["roi"],h)
    info=cut_bound(case,h,pred)
    assert abc["all"]["n"]==info["all"]["n"]
    coeff=V36/"refit"/name/"parameters.json"
    verify(coeff)
    y1=reclassify(case["roi"],p[:8],load_cost(get(coeff)))
    assert np.array_equal(y1>0,case["roi"])
    print("CPU smoke checks complete. No effect on selection or report.",flush=True)

if __name__=="__main__":main()
