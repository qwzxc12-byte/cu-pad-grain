"""Score sealed sources and predefined local contacts after inference. Never fit a threshold."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contexts import sources,ROOT37,location,by_id,HOLD
from v37.contrasts import *
from audit_cu_probes import inputs as point_inputs,relation,summarize
from bench import paired as paired_counts
from score import aggregate,stats,rule
from domain import edges
from collections import Counter
from statistics import mean

MAIN="unseen-sources"
KNOWN="known-source"
CAMERA="low-angle"
CATS=("clear","weak","same","band")
NEW_NAMES=dict(clear="뚜렷한 분리",weak="약한 분리",same="같은 영역",band="띠 양쪽",different="두 분리 합계")
REPORT=OUT/"reports"


def meta():
    return get(HOLD/"package.json")["manifest"]


def current_points():
    tiles=get(HERE/"heldout.json")["tiles"]
    limits=meta()
    out={}
    for k,t in tiles.items():
        out[k]=[]
        h,w=limits[k]["shape"]
        assert set(t["pairs"])<=set(CATS)
        for kind,allpairs in t["pairs"].items():
            for j,xy in enumerate(allpairs):
                a,b,c,d=xy
                assert min(a,b,c,d,w-1-a,w-1-c,h-1-b,h-1-d)>=1
                out[k].append(dict(id=f"{k}-{kind}-{j+1}",key=k,category=kind,xyxy=xy))
    assert Counter(t["category"]for ps in out.values() for t in ps)=={"clear":83,"weak":7,"same":82,"band":33}
    assert len({t["id"]for ps in out.values() for t in ps})==205
    return out


def pair_scores(y,k,points):
    rows=[]
    h,w=y.shape
    for v in points:
        a,b,c,d=v["xyxy"]
        assert 0<=a<w and 0<=b<h and 0<=c<w and 0<=d<h
        label=relation(y,v["xyxy"],0)
        majority=relation(y,v["xyxy"],1)
        xa,xb=int(y[b,a]),int(y[d,c])
        assert label==("unknown" if not xa or not xb else "same" if xa==xb else "different")
        rows.append(dict(id=v["id"],key=k,category=v["category"],center=label,majority=majority))
    return rows


def counts(rows,kind,mode):
    use=[v for v in rows if v["category"]in ("weak","clear","strong")]if kind=="different" else [v for v in rows if v["category"]==kind]
    expected="same" if kind=="same" else "different"
    n=len(use)
    c=sum(r[mode]==expected for r in use)
    zero=sum(r[mode]=="unknown"for r in use)
    return dict(n=n,correct=c,errors=n-c-zero,unknown=zero,fraction=c/n if n else None)


def group(rows,kinds):
    return {mode:{k:counts(rows,k,mode)for k in kinds}for mode in ("center","majority")}


def summarize_pairs(historic,current):
    roles=get(OUT/"hold/lock.json")
    groups={"history":list(historic),"main":roles["local_primary"],"zoom":roles["local_zoom"],"all":list(current)}
    summary={}
    for level,keys in groups.items():
        data=historic if level=="history"else current
        unit=[r for k in keys for r in data[k]]
        kinds=("same","strong","weak","different")if level=="history"else(*CATS,"different")
        outcome=group(unit,kinds)
        if level=="history":
            for mode in ("center","majority"):assert summarize(unit,mode)==outcome[mode]
        assert len(unit)=={"history":201,"main":168,"zoom":37,"all":205}[level]
        summary[level]=dict(n=len(unit),**outcome,by_field={k:group(data[k],kinds)for k in keys})
    return summary


def ci_contacts(stats,ref,key,method="center",mode="errors"):
    entries=stats["by_field"]
    doi={k:meta()[k]["doi"]for k in entries}if all(k in meta()for k in entries)else {
          k:get(BOOK/"sources.json")["fields"][k]["doi"]for k in entries}
    ids=sorted(set(doi.values()))
    def collect(obj,what):
        return [sum(r[method][key][what]for k,r in obj["by_field"].items()if doi[k]==d)for d in ids]
    x,y=collect(stats,mode),collect(ref,mode)
    weights=collect(stats,"n")
    assert weights==collect(ref,"n")
    if sum(v>0 for v in weights)<2:return None
    return paired_counts(x,y,weights,weights)


def cameras(y):
    active=edges(y)[1:-1,1:-1]
    v,n=np.unique(y,return_counts=True)
    return dict(area=int(y.size),interior=int(active.size),line=int(active.sum()),rate=float(active.mean()),
        pieces=int(np.count_nonzero(v)),unassigned=float((y==0).mean()),largest=float(n[v>0].max()/y.size)if (v>0).any()else 0.)


def field(k):
    h=meta()[k];p=HOLD/"references"/(k+".npz")
    verify(p)
    with np.load(p,allow_pickle=False)as z:g={n:z[n]for n in z.files}
    with np.load(HOLD/"signals"/(k+".npz"),allow_pickle=False)as z:raw=z["raw"]
    assert not (g["valid"]&g["uncertain"]).any()
    return dict(key=k,doi=h["doi"],raw=raw,tiles=h["tiles"],roi=np.ones_like(raw,bool),**g)


def dense(y,f):
    mask=edges(y)
    s=stats(mask,f["truth"],f["valid"],f["weak"],f["core"],True)
    snap=rule.counts(mask,f["initial"],f["valid"],np.zeros_like(f["valid"]),f["core"])
    return dict(**s,key=f["key"],tiles=len(f["tiles"]),doi=f["doi"],before=snap.tolist())


def before(rows):
    o=[]
    for doi in sorted({t["doi"]for t in rows}):
        c=np.sum([v["before"]for v in rows if v["doi"]==doi],axis=0)
        o.append(rule.metrics(c)["f1"])
    return mean(o)


def run():
    plan,token=locked()
    seal=get(ROOT37/"support.json")
    assert seal["spec"]["token"]==token
    checked(seal["inputs"])
    base=get(OLD/"probes/contacts.json")["results"]
    locations=meta()
    records=point_inputs(get(BOOK/"sources.json"),get(BOOK/"contacts.json"))
    batch=current_points()
    results={}
    packed=[]
    lines=[]
    camera=[]
    for method in METHODS:
        oldpoints={}
        newpoints={}
        trace={}
        dense_results=defaultdict(list)
        other={}
        for group0 in ("probe","external"):
            cache=get(ROOT37/group0/method/"summary.json")
            checked(cache["files"])
            for k in cache["cases"]:
                data,r=by_id(group0,method,k)
                y=data["labels"]
                trace[k]=r
                if group0=="probe":
                    oldpoints[k]=pair_scores(y,k,records[k])
                else:
                    h=locations[k]
                    if h["pairs"]:newpoints[k]=pair_scores(y,k,batch[k])
                    if h["group"]in (MAIN,KNOWN):
                        f=field(k)
                        dense_results[h["group"]].append(dense(y,f))
                    if h["group"]==CAMERA:
                        other[k]=cameras(y)
                        camera.append(dict(name=method,key=k,route=r["route"],**other[k]))
        for rows in (oldpoints,newpoints):
            for k,tags in rows.items():
                for t in tags:packed.append(dict(name=method,kind="201"if rows is oldpoints else"205",**t))
        scores=summarize_pairs(oldpoints,newpoints)
        if method in base:
            # The earlier paper scores were read with the same definition.
            prev=base[method]
            for mode in ("center","majority"):
                assert prev[mode]==scores["history"][mode],(method,mode)
            expected={p["id"]:p for p in prev["rows"]}
            assert all(t==expected[t["id"]]for rows in oldpoints.values()for t in rows)
        partitions={}
        for scope in (MAIN,KNOWN):
            v=dense_results[scope]
            q=aggregate(v)
            recompute(q,6 if scope==MAIN else 2)
            support=tuple(sum(t["counts"][i]for t in v)for i in (3,5,6))
            assert support==((11033,4664,280789)if scope==MAIN else(7303,2680,136198)),support
            q["before_f1"]=before(v)
            partitions[scope]=q
            for r in v:
                lines.append(dict(model=method,group=scope,key=r["key"],doi=r["doi"],valid=r["counts"][6],
                              reference=r["counts"][3],weak=r["counts"][5],**derive([r])))
        assert len(other)==6
        results[method]=dict(scores=scores,lines=partitions,camera=other,traces=trace)
        print(method,pct(partitions[MAIN]["macro"]["f1"]),pct(partitions[KNOWN]["macro"]["f1"]),flush=True)
    ref=results["cu33"]
    for method,r in results.items():
        r["paired"]={k:pairset(s,ref["lines"][k])for k,s in r["lines"].items()}
        r["point_pairs"]={name:{q:ci_contacts(src,ref["scores"][name],q)for q in ("different","same","weak")}
                           for name,src in r["scores"].items()}
    save_csv(REPORT/"0.4.37-supplement.csv",lines)
    save_csv(REPORT/"0.4.37-contacts.csv",packed)
    save_csv(REPORT/"0.4.37-camera.csv",camera)
    put(ROOT37/"assessed.json",dict(inputs=signature([Path(__file__).resolve(),ROOT37/"support.json",HOLD/"package.json"]),
            token=token,results=results))
    return results


def check():
    p=point_inputs(get(BOOK/"sources.json"),get(BOOK/"contacts.json"))
    rows=get(OLD/"probes/contacts.json")["results"]
    new=current_points()
    story={}
    for method,prev in rows.items():
        old={}
        for k,tags in p.items():
            with np.load(OLD/"probes"/(method+"-"+k+".npz")) as z:old[k]=pair_scores(z["labels"],k,tags)
        create={k:pair_scores(np.ones(meta()[k]["shape"],"u4"),k,q)for k,q in new.items()}
        record=summarize_pairs(old,create)
        assert record["history"]["center"]==prev["center"]
        assert record["all"]["center"]["same"]["correct"]==82
        assert record["all"]["center"]["different"]["errors"]==90
        story[method]=record["history"]
    pairs=ci_contacts(story["cu32"],story["cu33"],"different")
    print("Known center and majority checks, old and new denominators. cu32 vs cu33 merge",pairs["diff"])
    for k,m in meta().items():
        if m["group"] in (MAIN,KNOWN):
            a=field(k)
            assert np.all(a["valid"]<=a["core"])
    print("All eight sealed masks verified",flush=True)


if __name__=="__main__":
    if "--check"in sys.argv:check()
    else:run()
