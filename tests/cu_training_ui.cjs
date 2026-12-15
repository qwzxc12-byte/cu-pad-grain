// cu_workflow_ui.cjs의 training 모드 전용. 합성 검수 자료만 임시 폴더에서 1회 학습한다.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {createHash} = require("node:crypto");
const JSZip = require("jszip");

const sha = bytes => createHash("sha256").update(bytes).digest("hex");
const ratio = (n,d) => Number.isFinite(n) ? (n*100).toFixed(d)+"%" : "—";
const score = (n,d) => Number.isFinite(n) ? n.toFixed(d) : "—";
const data = async (p,route) => p.evaluate(async route=>{
    const {createApi,readToken} = await import("/js/lib/api.js");
    return createApi({token:readToken()}).get(route);
},route);

async function request(p,id,route) {
    const [response] = await Promise.all([
        p.waitForResponse(r=>new URL(r.url()).pathname===route && r.request().method()==="POST",{timeout:90000}),
        p.locator(id).click({timeout:45000})
    ]);
    assert(response.ok(), (await response.text()).slice(0,300));
    const body = response.request().postDataBuffer();
    return JSON.parse(body.subarray(4,4+body.readUInt32LE(0)).toString("utf8"));
}

async function download(p,id,route,query,name) {
    const [response,dl] = await Promise.all([
        p.waitForResponse(r=>new URL(r.url()).pathname===route,{timeout:60000}),
        p.waitForEvent("download",{timeout:60000}),
        p.locator(id).click()
    ]);
    assert(response.ok());
    assert.deepEqual(Object.fromEntries(new URL(response.url()).searchParams),query);
    assert.equal(dl.suggestedFilename(),name);
    assert.equal(await dl.failure(),null);
    return fs.readFileSync(await dl.path());
}

async function complete(p,kind) {
    const route="/api/"+kind+"/status";
    await p.waitForFunction(kind=>{
        const visible=id=>document.getElementById(id)?.offsetWidth>0;
        return kind==="learning" ? visible("result-table") || visible("error") ||
            document.getElementById("state").textContent.includes("실패") :
            visible("eval-result") || visible("eval-error");
    },kind,{timeout:240000});
    const state=await data(p,route);
    assert.equal(state.state,"done",state.log?.slice(-650));
    return state;
}

async function preview(p,id,archive,entry,view,change) {
    const [response] = await Promise.all([
        p.waitForResponse(r=>new URL(r.url()).pathname==="/api/evaluation/preview"),
        change()
    ]);
    assert.deepEqual(Object.fromEntries(new URL(response.url()).searchParams),{id,view,index:String(entry.index)});
    await p.locator("#eval-image").waitFor();
    assert((await p.locator("#eval-image").getAttribute("alt")).includes(entry.die));
    const folder=view==="contours"?"overlays":view;
    const file=folder+"/field-"+String(entry.index).padStart(4,"0")+".png";
    assert.equal(sha(await response.body()),sha(await archive.file(file).async("nodebuffer")));
}

module.exports=async function training(p,file,root,widths) {
    const input=await JSZip.loadAsync(fs.readFileSync(file),{checkCRC32:true});
    const manifest=JSON.parse(await input.file("manifest.json").async("string"));
    assert.equal(manifest.source,"synthetic");
    assert.deepEqual(["train","tune","test"].map(s=>manifest.samples.filter(row=>row.split===s).length),[1,2,3]);
    const locator=id=>p.locator("#"+id);
    await locator("existing-files").setInputFiles(file);
    await locator("p4-title").waitFor();
    await p.locator('#ai-diagnostics[data-state="ready"]').waitFor({timeout:90000});
    await p.locator('#w-model option[value="checkpoint:r3-ds384.pt"]').waitFor({state:"attached"});
    const initial=await data(p,"/api/learning/status");
    assert.equal(initial.state,"idle");
    if (initial.legacy_ds===false) {
        assert(await p.locator('#w-model option[value="ds-unet"]').isDisabled());
        assert(await locator("start").isDisabled());
    }
    await locator("w-model").selectOption("checkpoint:r3-ds384.pt");
    await locator("w-epochs").fill("1");
    if (initial.public_cu) {
        await locator("w-model-public").check();
        assert((await locator("public-patch-count").innerText()).includes("최대 2개"));
        await locator("w-model-public").uncheck();
        assert((await locator("public-patch-count").innerText()).includes("추가하지 않습니다"));
    }
    await widths(p);
    const post=await request(p,"#start","/api/learning/start");
    assert.equal(post.epochs,1);
    assert.equal(post.checkpoint,"r3-ds384.pt");
    assert(!post.public_cu);
    assert.equal(post.sizes.length,3,"훈련과 검증만 전송");
    const job=await complete(p,"learning");
    const result=job.result;
    assert.equal(path.resolve(job.dir),path.join(root,"CuPadGrain","training-runs",job.id));
    assert.equal(result.source,"synthetic");
    assert.equal(result.train_count,1);
    assert.equal(result.validation.count,2);
    assert.equal(result.validation.dies,2);
    assert.equal(result.best_epoch,1);
    assert((await locator("model-fingerprint").innerText()).includes(result.model_sha256));
    const row=await p.locator("#result-rows .is-trained td").allTextContents();
    const m=result.validation.methods.trained;
    assert.deepEqual(row,[ratio(m.count_error,1),ratio(m.size_error,1),m.ecd_measured+" / "+m.images,
        String(m.no_detection),score(m.instance_f1_50,3),score(m.final_f1,3),score(m.final_weak_recall,3)]);
    await locator("result-image").waitFor();
    await widths(p);
    assert.equal(sha(await download(p,"#model","/api/learning/model",{id:job.id},"Cu-grain-"+job.id+".pt")),result.model_sha256);
    console.log("합성 1회 학습 · 전송 분할 및 검증 7개 지표 · 내려받은 가중치 SHA-256 일치");

    await locator("eval-from-training").click();
    await locator("eval-history").waitFor();
    assert.equal(await locator("eval-before").inputValue(),"catalog:r3-ds384.pt");
    assert.equal(await locator("eval-after").inputValue(),"training:"+job.id);
    assert((await locator("eval-counts").innerText()).includes("최종 평가 3장 (2 Die)"));
    await widths(p);
    const req=await request(p,"#eval-start","/api/evaluation/start");
    assert.deepEqual(req.before,{kind:"catalog",key:"r3-ds384.pt"});
    assert.deepEqual(req.after,{kind:"training",id:job.id});
    assert.equal(req.sizes.length,6);
    const run=await complete(p,"evaluation");
    const {id,result:r}=run;
    assert.equal(r.previous_test_overlap,false);
    assert.equal(r.checkpoints.before.sha256,result.starting_checkpoint_sha256);
    assert.equal(r.checkpoints.after.sha256,result.model_sha256);
    assert((await locator("eval-info").innerText()).includes(id));
    const fields=["mean_count_size_error","count_error","size_error","instance_f1_50","boundary_f1_2px"];
    for (const [i,key] of fields.entries()) {
        const cols=await p.locator("#eval-metrics tbody tr").nth(i).locator("td").allTextContents();
        for (const [j,side] of ["before","after"].entries()) {
            const value=r.die_macro[side][key];
            assert.equal(cols[j],i<3?ratio(value,2):score(value,4));
        }
    }
    await widths(p);
    const zip=await download(p,"#eval-report","/api/evaluation/report",{id},"Cu-grain-evaluation-"+id+".zip");
    const archive=await JSZip.loadAsync(zip,{checkCRC32:true});
    assert.deepEqual(JSON.parse(await archive.file("comparison.json").async("string")),r);
    assert(!Object.keys(archive.files).some(name=>/\.pt$|test-keys\.json$|\.pgm$|\.u32$/.test(name)));
    assert.equal(sha(zip),sha(fs.readFileSync(path.join(root,"CuPadGrain","evaluation-runs",id,"report","report.zip"))));
    const samples=r.per_sample;
    await preview(p,id,archive,samples[1],"contours",()=>locator("eval-next").click());
    await preview(p,id,archive,samples[1],"errors",()=>locator("eval-view").selectOption("errors"));
    await preview(p,id,archive,samples[0],"errors",()=>locator("eval-prev").click());
    await preview(p,id,archive,samples[0],"weak",()=>locator("eval-view").selectOption("weak"));
    await locator("eval-zoom").click();
    assert.equal(await locator("eval-zoom").getAttribute("aria-pressed"),"true");
    for (const side of ["before","after"]) {
        const hash=r.checkpoints[side].sha256;
        const bytes=await download(p,"#eval-save-"+side,"/api/evaluation/model",{id,side},side+"-"+hash.slice(0,12)+".pt");
        assert.equal(sha(bytes),hash);
    }
    console.log("평가 10개 값 · 4개 미리보기 · 보고서 ZIP · 기준과 후보 가중치 일치");
    await p.locator("#eval-setup > summary").click();
    await request(p,"#eval-start","/api/evaluation/start");
    const rerun=await complete(p,"evaluation");
    assert.notEqual(rerun.id,id);
    assert(rerun.result.previous_test_overlap);
    assert(rerun.result.decision.reasons.includes("reused"));
    assert.equal(rerun.result.decision.status,"hold");
    assert((await locator("eval-warnings").innerText()).includes("이전 평가에 사용된"));
    assert((await locator("eval-info").innerText()).includes(rerun.id));
    console.log("중복 최종 평가 이력 · 채택 판단 보류 확인");

    // 실제 완료 작업 위에 연결 오류와 다른 창의 새 학습 상태만 모의한다. 추가 학습은 시작하지 않는다.
    let connecting=true;
    await p.route("**/api/learning/status",route=>connecting ?
        route.fulfill({status:503,json:{error:{code:"unavailable",message:"합성 연결 오류"}}}) :
        route.fulfill({json:{state:"running",id:"test-next",dir:"test-next",log:"epoch 1/2"}}));
    await p.locator("#eval-setup > summary").click();
    await p.waitForFunction(()=>document.getElementById("eval-why").textContent.includes("합성 연결 오류"));
    assert(await locator("eval-start").isDisabled());
    assert.equal(await locator("eval-after").inputValue(),"training:"+job.id);
    assert.equal(await locator("model-fingerprint").textContent(),"");
    assert.equal(await locator("result-rows").textContent(),"");
    assert(await locator("model").isDisabled());
    await locator("training-link").click();
    assert(await locator("result-image").isHidden());
    connecting=false;
    await locator("p4-title").waitFor();
    assert.equal(await locator("directory").textContent(),"test-next");
    assert.equal(await locator("result-rows").textContent(),"");
    assert(await locator("next-4").isDisabled());
    console.log("연결 끊김 중 후보 보존과 평가 차단 · 새 작업 중 이전 점수 숨김 확인");
};
