// node --permission --allow-fs-read=. tests/evaluation_ui.mjs
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { baselineKey, sampleSummary } from "../crates/pg_app/ui/js/evaluation.js";
import { checkpointChoices, checkpointLabel, FINAL_CU } from "../crates/pg_app/ui/js/screens/shared/edge-sensitivity.js";

test("분석과 최종 평가의 가중치 후보는 같은 규칙을 쓰고 입력 목록은 유지한다", () => {
    const local = "local/" + "a".repeat(64) + "--paper-unet.pt";
    const old = ["r3-convnext384.pt", "add900-e17.pt", "label192-real109.pt", "paper-unet.pt"];
    const catalog = Object.freeze([...old, "r3-ds384.pt", local, FINAL_CU]);
    assert.deepEqual(checkpointChoices(catalog, true), ["r3-ds384.pt", local, FINAL_CU]);
    assert.deepEqual(checkpointChoices(catalog, false), [...old, "r3-ds384.pt", local]);
    assert.deepEqual(checkpointChoices(old, true), []);
    assert.deepEqual(checkpointChoices([FINAL_CU], false), []);
    assert.equal(checkpointLabel(local), "paper-unet.pt · aaaaaaaa");
});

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
