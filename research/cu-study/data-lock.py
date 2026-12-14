"""Make an immutable selection file. This step uses no predictions or test outcomes."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *

def main():
    folder=OUT/"hold"
    review=get(folder/"review.json")
    checked(review["inputs"])
    checked(get(folder/"screen.json")["inputs"])
    checked(get(DATA/"manifest.json")["inputs"])
    sel=[i for i in review["accepted"] if i!=182]
    assert len(sel)==178
    sites=get(HERE/"heldout.json")["tiles"]
    metadata=get(DATA/"index.json")
    group=review["budgets"]
    primary=next(k for k,v in group.items() if len(v["10"]["papers"])>=3)
    others=[k for k in group if k!=primary]
    files=signature([HERE/f for f in ["data-lock.py","heldout.json","QUALITY.md"]]+[
        folder/"review.json",folder/"screen.json",DATA/"manifest.json"])
    result=dict(files=files,unlabeled=sel,support_sources=len({metadata["unlabeled"][i]["key"] for i in sel}),
                budget=primary,additional=others,local_primary=[k for k in sites if k not in ["OnC","OnD"]],
                local_zoom=["OnC","OnD"])
    name=folder/"lock.json"
    if name.is_file():assert result==get(name)
    else:put(name,result)
    print("Data selection",sha(name),len(sel),result["support_sources"],primary)


if __name__=="__main__":main()
