// node --permission --allow-fs-read=. tests/evaluation_ui.mjs
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { baselineKey, sampleSummary } from "../crates/pg_app/ui/js/evaluation.js";
import { boundaryIssue, checkpointChoices, checkpointIssue, checkpointLabel, DEFAULT_R3, FINAL_CU, preferredCheckpoint } from "../crates/pg_app/ui/js/screens/shared/edge-sensitivity.js";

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

test("영역 쌍을 처음 선택하면 R3 DS를 쓰고 누락 시 대체 파일을 임의로 정하지 않는다", () => {
    const alternatives = [FINAL_CU, "local/selected.pt"];
    assert.equal(DEFAULT_R3, "r3-ds384.pt");
    assert.equal(preferredCheckpoint([...alternatives, DEFAULT_R3], true), DEFAULT_R3);
    assert.equal(preferredCheckpoint(alternatives, true), "");
    assert.equal(preferredCheckpoint([], true), "");
    assert.equal(preferredCheckpoint(["local/selected.pt", DEFAULT_R3], false), "local/selected.pt");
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

test("GPU와 배포 가중치 오류를 분리하고 쓸 수 있는 모델은 유지한다", () => {
    const status = {gpu:"ready", r3Failed:"true", finalFailed:"false"};
    const r3 = {method:"r3_ds_pair", checkpoint:DEFAULT_R3};
    assert.match(boundaryIssue(r3,status), /r3-ds384/);
    assert.equal(boundaryIssue({...r3, checkpoint:FINAL_CU},status), "");
    assert.equal(boundaryIssue({...r3, file:{name:DEFAULT_R3}},status), "");
    assert.equal(checkpointIssue("local/any",status), "");
    assert.match(checkpointIssue(FINAL_CU,{finalFailed:"true"}),/0\.4\.33/);
    assert.match(boundaryIssue(r3,{gpu:"checking"}), /확인/);
    assert.match(boundaryIssue(r3,{gpu:"unavailable"}), /GPU/);
    assert.equal(boundaryIssue({method:"canny"},{gpu:"unavailable"}), "");
});
