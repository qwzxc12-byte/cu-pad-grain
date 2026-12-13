// node --permission --allow-fs-read=. tests/evaluation_ui.mjs
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { baselineKey, sampleSummary } from "../crates/pg_app/ui/js/evaluation.js";

const files = ["r3-ds384.pt","r3-convnext384.pt","local/selected.pt"];
const trained = {state:"done",result:{checkpoint_architecture:"GrainBoundaryDS"}};

test("final evaluation requires all splits and counts unique normalized Dies",()=>{
    const rows = ["train","tune","test","test","test"].map((split,i)=>({
        split,die:["A","B","Ｄ３"," d3 ","D4"][i],source:"synthetic"
    }));
    assert.equal(sampleSummary([]).complete,false);
    for (const role of ["train","tune","test"]) {
        assert.equal(sampleSummary(rows.filter(item=>item.split!==role)).complete,false);
    }
    assert.deepEqual(sampleSummary(rows),{complete:true,text:"합성 · 훈련 1장 · 검증 1장 · 최종 평가 3장 (2 Die)"});
});

test("a new comparison recommends the matching deployment family when installed",()=>{
    assert.equal(baselineKey({state:"idle"},files,true),"catalog:r3-ds384.pt");
    assert.equal(baselineKey({state:"idle"},files,false),"catalog:r3-convnext384.pt");
    assert.equal(baselineKey({state:"idle"},[],true),"");
});

test("a completed training run cannot silently switch to a different baseline",()=>{
    assert.equal(baselineKey(trained,files,false),"");
    assert.equal(baselineKey({...trained,checkpoint:"missing.pt"},files,true),"");
    assert.equal(baselineKey({...trained,checkpoint:"local/selected.pt"},files,true),"catalog:local/selected.pt");
});
