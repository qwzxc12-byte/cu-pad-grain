// 실제 실행 파일과 make_test_set으로 만든 합성 TIFF만 사용한다.
// node tests/cu_workflow_ui.cjs <실행 파일> <합성 폴더> [case2|joint|gpu|training]
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { spawn, execFileSync } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const readline = require("node:readline");
const { chromium } = require("playwright");
const JSZip = require("jszip");

const [app, synthetic, mode = "case2"] = process.argv.slice(2);
assert(app && synthetic && ["case2", "joint", "gpu", "training"].includes(mode));
const exe = path.resolve(app);
const fixture = (...parts) => path.resolve(synthetic, ...parts);
const joint = mode === "joint";
const gpu = mode === "gpu" || mode === "training";
const button = (root, name) => root.getByRole("button", { name, exact: typeof name === "string" });
const paint = p => p.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)))));
const reply = (p, route, method = "GET", status = 200) => p.waitForResponse(r =>
    new URL(r.url()).pathname === route && r.request().method() === method && r.status() === status, { timeout: 180000 });
const view = p => p.evaluate(async () => {
    const { createApi, readToken } = await import("/js/lib/api.js");
    return createApi({token:readToken()}).get("/api/view");
});

async function download(p, name) {
    const file = p.waitForEvent("download", {timeout:45000});
    await button(p, name).click();
    const dl = await file;
    assert.equal(await dl.failure(), null);
    return fs.readFileSync(await dl.path());
}

async function widths(p) {
    for (const width of [320, 390, 768, 1024, 1366]) {
        await p.setViewportSize({width, height:768});
        await paint(p);
        assert.equal(await p.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0, p.url()+" · "+width);
        for (const dialog of await p.locator("dialog[open]").all()) {
            assert.equal(await dialog.evaluate(el => el.scrollWidth - el.clientWidth), 0, "대화상자 · "+width);
        }
    }
}

async function fibAngles(p, baseline) {
    const first=baseline.images[0];
    const panel=p.locator(".in-fib");
    const common=panel.locator(":scope > .in-angle-row input");
    const row=panel.locator('.in-angles [data-ref="'+first.ref+'"]');
    const modify=async (control,value)=>{
        await control.fill(String(value));
        const [resp]=await Promise.all([reply(p,"/api/fib-angle","POST"),control.press("Enter")]);
        const data=await resp.json();
        await paint(p);
        return data.view;
    };
    assert.equal(await common.inputValue(),"52");
    for(const bad of ["0","91","-1",""]) {
        await common.fill(bad);
        assert.equal(await common.getAttribute("aria-invalid"),"true");
        assert(await button(panel.locator(":scope > .in-angle-row"),"적용").isDisabled());
    }
    await button(p,"다음").click();
    assert.equal((await view(p)).stage,"collect");
    assert(await common.evaluate(i=>i===document.activeElement));
    await common.press("Escape");
    assert.equal(await common.inputValue(),"52");
    await p.route("**/api/fib-angle", route=>route.fulfill({
        status:503,json:{error:{code:"unavailable",message:"합성 관찰각 저장 장애"}}
    }),{times:1});
    await common.fill("30");
    await Promise.all([reply(p,"/api/fib-angle","POST",503),common.press("Enter")]);
    await panel.getByText(/저장되지 않았습니다/).waitFor();
    assert.equal((await view(p)).fib_angle_deg,52);
    assert.equal(await common.inputValue(),"30");
    const changed=await modify(common,30);
    assert(changed.images.every(im=>Math.abs(im.pixel.h_nm/im.pixel.w_nm-2)<1e-12));
    await panel.locator("summary").click();
    const own=await modify(row.locator("input"),90);
    const image=v=>v.images.find(im=>im.ref===first.ref);
    assert.equal(image(own).pixel.h_nm,first.pixel.w_nm);
    assert.equal(image(own).correction.individual,true);
    const next=await modify(common,45.5);
    assert.equal(image(next).correction.view_angle_deg,90);
    assert(next.images.filter(im=>im.ref!==first.ref).every(im=>im.correction.view_angle_deg===45.5));
    const [restored]=await Promise.all([reply(p,"/api/fib-angle","POST"),button(row,"공통값 사용").click()]);
    assert.equal(image((await restored.json()).view).correction.individual,false);
    const reset=await Promise.all([reply(p,"/api/fib-angle","POST"),button(panel,"52° 기본값").click()]);
    assert.equal((await reset[0].json()).view.fib_angle_deg,52);
    await modify(row.locator("input"),30);
    assert((await row.innerText()).includes("세로 적용 ×2.0000"));
    await widths(p);
    await panel.locator("summary").click();
    // [다음]에 미적용 공통값도 저장하되 이미 별도 지정한 사진은 보존한다.
    await common.fill("60");
    return first.ref;
}

async function input(p) {
    const paths = joint
        ? [1,2,3,4].map(k => fixture("CASE1 십자 접합 void", k < 3 ? "조건 A void 적음" : "조건 B void 많음", "die "+k+".tif"))
        : ["조건 C","조건 D"].flatMap(c => [1,2].map(i => fixture("CASE2 단독 pad", c, "단면 "+i+".tif")));
    await p.locator("input[type=file]:not([webkitdirectory])").first().setInputFiles(paths);
    await p.getByText(/4개 넣음/).first().waitFor();
    const before = await view(p);
    const items = p.locator(".in-file");
    await p.locator(".in-inventory summary").click();
    const titles = await items.locator("div:first-child > strong:first-child").allTextContents();
    assert.equal(new Set(titles).size, 4, "같은 파일 이름도 구별할 수 있어야 한다");
    const preview=items.first().locator(".in-thumb");
    await preview.locator("img").evaluate(el=>el.decode());
    const [picture]=await Promise.all([
        p.waitForResponse(r=>{
            const u=new URL(r.url());
            return u.pathname==="/api/image" && u.searchParams.get("kind")==="base";
        }),
        preview.click()
    ]);
    assert.equal(new URL(picture.url()).searchParams.get("ref"),before.images[0].ref);
    const popup=p.locator("dialog[open]");
    await popup.locator("img").evaluate(el=>el.decode());
    assert((await popup.innerText()).includes(titles[0]));
    await widths(p);
    await p.keyboard.press("Escape");
    await popup.waitFor({state:"hidden"});
    assert(await preview.evaluate(el=>document.activeElement===el));
    const other=mode==="case2"?await p.context().newPage():null;
    if (other) {
        await other.goto(p.url());
        await other.locator(".in-inventory summary").click();
        await other.locator(".in-file").first().getByRole("textbox").last().fill("다른 창의 초안");
    }
    const expected = new Map();
    for (let i=0; i<4; i++) {
        const row = items.nth(i);
        const name = i < 2 ? "공정 A" : "공정 B";
        const die = "W1-D0"+(i+1);
        expected.set(before.images[i].ref, [name, die]);
        await row.getByRole("textbox").first().fill(name);
        await row.getByRole("textbox").last().fill(die);
    }
    // 두 번째 사진만 실패시켜 재정렬 뒤에도 실패한 초안과 참조가 유지되는지 본다.
    let changes = 0;
    await p.route("**/api/image/assign", route => ++changes !== 2 ? route.continue() :
        route.fulfill({status:503,json:{error:{code:"unavailable",message:"합성 저장 장애"}}}));
    await button(p, "수정한 사진 4장 모두 적용").click();
    await button(p, "수정한 사진 1장 모두 적용").waitFor();
    assert.equal((await view(p)).images.filter(im => im.die_id).length, 3);
    await button(p, "다음").click();
    assert.equal((await view(p)).stage, "collect");
    await button(p, "수정한 사진 1장 모두 적용").click();
    await p.locator(".in-inventory > button").waitFor({state:"hidden"});
    assert.equal(changes, 5);
    const after = await view(p);
    for (const im of after.images) assert.deepEqual([im.condition_name, im.die_id], expected.get(im.ref));
    if (other) {
        const [old]=await Promise.all([reply(other,"/api/image/assign","POST",409),button(other,"수정한 사진 1장 모두 적용").click()]);
        assert.equal(old.request().postDataJSON().input_key,before.input_key);
        const row=other.locator('.in-file[data-ref="'+before.images[0].ref+'"]');
        await row.locator(".in-file-conflict").waitFor();
        assert((await row.innerText()).includes("W1-D01"));
        assert.equal(await row.getByRole("textbox").last().inputValue(),"다른 창의 초안");
        assert(await other.locator(".in-inventory > button").isDisabled());
        await button(row,"저장된 값 사용").click();
        assert.equal(await row.getByRole("textbox").last().inputValue(),"W1-D01");
        assert.equal((await view(other)).input_key,after.input_key);
        await other.close();
        console.log("오래된 입력 저장 차단 · 변경된 Die와 내 초안 분리 통과");
    }
    let own;
    if (!joint) {
        await p.locator(".in-correction summary").click();
        const item = after.images[0];
        const row = p.locator('.in-scale-row[data-ref="'+item.ref+'"]');
        for (const [answer, height] of [["보정함",item.pixel.w_nm],["모름",item.pixel.h_nm]]) {
            const [updated] = await Promise.all([
                reply(p, "/api/device-correction", "POST"),
                row.getByRole("radio", {name:answer, exact:true}).check()
            ]);
            const data = (await updated.json()).view;
            const actual = data.images.find(im => im.ref === item.ref);
            assert.equal(actual.pixel.h_nm, height);
            assert.equal(actual.device.unverified, answer === "모름");
            if (answer === "보정함") {
                assert.equal(actual.correction.factor,1);
                assert.equal(actual.correction.target,actual.correction.device_factor);
                await p.locator(".in-fib > .in-angle-warning").filter({hasText:/장비 보정 상태가 다른 사진/}).waitFor();
            }
            assert.equal(data.images[1].pixel.h_nm, after.images[1].pixel.h_nm);
        }
        if (!gpu) own=await fibAngles(p,after);
    } else assert(await p.locator(".in-fib").isHidden());
    await widths(p);
    const move = reply(p,"/api/stage","POST");
    await button(p,"다음").click();
    const roi = (await (await move).json()).view;
    await p.locator(".roi-card").first().waitFor();
    assert.equal(roi.stage, "roi");
    for (const im of roi.images) {
        assert.deepEqual([im.condition_name,im.die_id],expected.get(im.ref));
        const angle=joint?90:gpu?52:im.ref===own?30:60;
        assert.equal(im.correction.view_angle_deg,angle);
        assert(Math.abs(im.px_h_nm/im.px_w_nm-1/Math.sin(angle*Math.PI/180))<1e-12);
    }
    if (own) assert((await p.locator(".roi-card").allTextContents()).some(t=>t.includes("관찰각 30°")));
    return roi;
}

async function recovery(p) {
    await p.locator(".roi-card").first().click();
    const vertex = p.locator(".v-vert").last();
    const original = await vertex.getAttribute("aria-label");
    const other = await p.context().newPage();
    await other.goto(p.url());
    await other.locator(".roi-card").first().click();
    const older = other.locator(".v-vert").last();
    await older.waitFor();
    assert.equal(await older.getAttribute("aria-label"),original);
    await p.route("**/api/roi", route=>route.fulfill({
        status:503, json:{error:{code:"unavailable",message:"합성 ROI 저장 장애"}}
    }),{times:1});
    await vertex.focus();
    await p.keyboard.press("Shift+ArrowRight");
    await button(p,"목록으로").click();
    await p.getByText("저장하지 못했습니다",{exact:true}).first().waitFor();
    assert(await button(p,"완료").isDisabled());
    await button(p,"목록으로").click();
    assert(await p.locator(".roi-edit").isVisible());
    const sent = reply(p,"/api/roi","POST");
    await button(p,"다시 시도").first().click();
    const saved = await sent;
    assert(saved.request().postDataJSON().roi_key);
    const body = saved.request().postDataJSON();
    const im = (await saved.json()).view.images.find(i=>i.ref===body.ref);
    assert.deepEqual(im.shape.roi,body.points);
    // 다른 탭의 오래된 편집은 서버에서 거절한다. 버리기를 눌렀을 때에도 새 좌표를 확인한다.
    await older.focus();
    await other.keyboard.press("Shift+ArrowLeft");
    await button(other,"목록으로").click();
    await other.getByText(/다른 창에서 분석 대상이나 설정을 변경/).first().waitFor();
    const discard = button(other,"수정 버리고 저장된 값 사용");
    await other.route("**/api/view",route=>route.fulfill({status:503,
        json:{error:{code:"unavailable",message:"합성 새로고침 저장 장애"}}}),{times:1});
    await discard.click();
    await other.getByText(/저장된 값을 읽지 못했습니다/).first().waitFor();
    assert(await button(other,"완료").isDisabled());
    // 재조회 중에도 오류 버튼은 숨겨진다. 실제 응답과 편집 가능 상태를 모두 기다린다.
    const [loaded]=await Promise.all([reply(other,"/api/view"),discard.click()]);
    assert.deepEqual((await loaded.json()).images.find(i=>i.ref===body.ref).shape.roi,body.points);
    await other.waitForFunction(()=>!document.querySelector(".roi-edit-done button")?.disabled &&
        document.querySelector(".roi-edit-done button") && !document.querySelector(".roi-edit-msgs .roi-busy"));
    await paint(other);
    assert(await discard.isHidden());
    assert.notEqual(await older.getAttribute("aria-label"),original);
    assert.equal(await older.getAttribute("aria-label"),await vertex.getAttribute("aria-label"));
    assert.deepEqual((await view(other)).images.find(i=>i.ref===body.ref).shape.roi,body.points);
    await other.close();
    await button(p,"목록으로").click();
    const card = p.locator('.roi-card[data-ref="'+im.ref+'"]');
    await card.waitFor();
    assert(await card.evaluate(el=>document.activeElement===el));
    await card.press("Enter");
    assert.notEqual(await vertex.getAttribute("aria-label"), original);
    const reset = reply(p,"/api/roi/reset","POST");
    await button(p,"자동 ROI로").click();
    await reset;
    await button(p,"목록으로").click();
    await card.waitFor();
}

async function analyze(p) {
    const group = p.locator(".roi-reference select");
    assert.equal(await group.inputValue(), "공정 A");
    await group.selectOption("공정 B");
    if (!gpu) {
        const detail = p.locator(".roi-model-detail");
        if (!await detail.evaluate(el=>el.open)) await detail.locator("summary").click();
        await p.locator("select").filter({has:p.locator('option[value="r3_ds_pair"]')}).selectOption("canny");
        await detail.locator("summary").click();
    }
    await widths(p);
    const latest = await view(p);
    const response = reply(p,"/api/results");
    await p.locator(".roi-plan-actions button").click({timeout:90000});
    if (latest.summary.to_check) await button(p,"그대로 분석").click();
    const result = await (await response).json();
    assert(result.ready && result.images.every(i=>i.state.state==="done"));
    const key = joint ? "case1" : "case2";
    assert.equal(result.edge_sensitivity.methods[key],gpu?"r3_ds_pair":"canny");
    if (gpu) assert.equal(result.edge_sensitivity.checkpoints[key], "r3-ds384.pt");
    await p.locator(".res-counts").waitFor();
    const table = p.locator(".res-table:not(.ui-table--compact)");
    const overview=p.locator(".res-comparisons");
    for(const [key,label] of [["ecd","평균 ECD"],["area_weighted_ecd","면적 가중 ECD"],["intercept","평균 절편 길이"]]) {
        await overview.getByRole("radio",{name:label,exact:true}).check();
        const text=await overview.locator(".res-contrast > span").allTextContents();
        const expected=result.conditions.flatMap(c=>c.parts.filter(pt=>pt.comparison)
            .map(pt=>pt.comparison[key].text.replaceAll("-","−")+" nm"));
        assert.deepEqual(text,expected);
    }
    for (const c of result.conditions) {
        for (const part of c.parts) {
            const values = result.images.filter(im => im.condition_name===c.name)
                .map(im=>im.parts.find(pt=>pt.position===part.position).intercept.value);
            assert.equal(part.n, values.length);
            assert(Math.abs(part.intercept.value-values.reduce((a,b)=>a+b)/values.length) < 1e-9);
            assert.equal(part.is_reference,c.name === "공정 B");
            const weighted=result.images.filter(im=>im.condition_name===c.name)
                .map(im=>im.parts.find(pt=>pt.position===part.position).area_weighted_ecd?.value).filter(Number.isFinite);
            assert.equal(part.area_weighted_ecd_n,weighted.length);
            assert(Math.abs(part.area_weighted_ecd.value-weighted.reduce((a,b)=>a+b)/weighted.length)<1e-9);
            assert((await table.innerText()).includes(part.area_weighted_ecd.text));
            if (part.comparison) {
                const reference = result.conditions.find(other=>other.name==="공정 B").parts.find(pt=>pt.position===part.position);
                const diff=part.comparison.intercept;
                assert.equal(part.comparison.reference,"공정 B");
                assert(Math.abs(diff.value-(part.intercept.value-reference.intercept.value))<1e-9);
                assert((await p.locator(".res-comparisons").innerText()).includes(diff.text.replaceAll("-", "−")+" nm"));
                const area=part.comparison.area_weighted_ecd;
                assert(Math.abs(area.value-(part.area_weighted_ecd.value-reference.area_weighted_ecd.value))<1e-9);
                const rows=await p.locator(".res-diff-table tbody tr").filter({hasText:"면적 가중 ECD"}).allTextContents();
                assert(rows.some(t=>t.includes(area.text.replaceAll("-", "−")+" nm")));
            }
            assert((await table.innerText()).includes(part.intercept.text));
        }
    }
    await widths(p);
    return result;
}

async function inspectPhoto(p, result) {
    const rows = p.locator(".res-table--images tr.is-click[tabindex]");
    for (const im of result.images) {
        const row = p.locator('.res-table--images tr[data-ref="'+im.ref+'"]').first();
        await row.focus();
        await row.press("Enter");
        assert.equal(await row.getAttribute("aria-current"), "true");
        const title = await p.locator(".res-view-title").textContent();
        assert(title.includes(im.die_id) && title.includes(im.condition_name) && title.includes(im.file_name));
        const details = await p.locator(".res-selected-metrics").evaluate(dl=>
            Object.fromEntries([...dl.querySelectorAll("dt")].map(k=>[k.textContent,k.nextElementSibling.textContent])));
        for (const part of im.parts) {
            assert.equal(details[part.label+" 평균 절편 (nm)"],part.intercept.text);
            assert.equal(details[part.label+" 평균 ECD (nm)"],part.ecd.text);
            assert.equal(details[part.label+" 면적 가중 ECD (nm)"],part.area_weighted_ecd.text);
            assert.equal(details[part.label+" ECD에 쓴 결정립 수"],String(part.grain_count));
        }
        if (!joint) assert(details["FIB 세로 보정"].includes("관찰각 "+im.correction.view_angle_deg+"°"));
    }
    await p.locator(".res-figures > [role=status]").waitFor({state:"hidden"});
    const panes=p.locator(".res-pair .ui-viewer");
    await p.waitForFunction(()=>[...document.querySelectorAll(".res-pair .ui-viewer-zoom")]
        .filter(e=>e.textContent.endsWith("%")).length===2);
    await paint(p);
    const zoom=()=>panes.locator(".ui-viewer-zoom").allTextContents();
    const initial=await zoom();
    assert.equal(initial[0],initial[1]);
    assert.equal(await panes.first().locator(".ui-viewer-hold").count(),0);
    await button(panes.first(),"영상 전체 보기 (9)").click();
    await paint(p);
    const whole=await zoom();
    assert.equal(whole[0],whole[1]);
    assert.notEqual(whole[0],initial[0]);
    await button(panes.first(),"pad에 맞춤 (0)").click();
    await paint(p);
    assert.deepEqual(await zoom(),initial);
    await p.locator(".res-sync input").uncheck();
    await button(panes.first(),"확대 (+)").click();
    await paint(p);
    const different=await zoom();
    assert.notEqual(different[0],different[1]);
    await p.locator(".res-sync input").check();
    await paint(p);
    assert.deepEqual(await zoom(),[different[0],different[0]]);
    if (!gpu) {
        await p.locator(".res-process summary").click();
        await p.waitForFunction(()=>document.querySelectorAll(".res-stage-frame img").length===7);
        await p.locator(".res-stage-frame img").evaluateAll(imgs=>Promise.all(imgs.map(i=>i.decode())));
    } else assert.equal(await p.locator(".res-process").count(),0);
    const choice=p.locator(".res-manual select");
    await choice.selectOption("10");
    await rows.first().click();
    assert.equal(await choice.inputValue(),"10");
    await choice.selectOption("5");
}

async function verifyLabels(p, result) {
    const im=result.images[0];
    await button(p,"학습 데이터 생성").click();
    const editor=p.locator("dialog.grain-editor[open]");
    await editor.locator(".ge-status").filter({hasText:"원본 미리보기를 불러오는 중입니다."}).waitFor({state:"hidden"});
    const [request] = await Promise.all([reply(p,"/api/training/sample"),button(editor,"영상 전체로 시작").click()]);
    assert.equal(request.request().headers()["x-result-version"],String(result.result_version));
    assert.equal(new URL(request.url()).searchParams.get("ref"), im.ref);
    const footer = editor.locator(".ge-footer");
    await footer.waitFor();
    assert.equal(await footer.getByRole("textbox").inputValue(), im.die_id);
    const split = footer.getByRole("combobox");
    assert(await split.locator('option[value="test"]').evaluate(option=>option.disabled));
    await split.selectOption("train");
    await footer.getByRole("checkbox",{name:/모든 경계/}).check();
    const [saved, bytes] = await Promise.all([reply(p,"/api/training/sample","POST"),download(p,"학습 샘플 ZIP 저장")]);
    assert.equal(saved.request().headers()["x-result-version"],String(result.result_version));
    const zip=await JSZip.loadAsync(bytes,{checkCRC32:true});
    const row=JSON.parse(await zip.file(/\/manifest-entry\.json$/)[0].async("string"));
    const meta=JSON.parse(await zip.file(/\/sample\.json$/)[0].async("string"));
    assert.deepEqual(meta.correction,im.correction);
    assert.equal(meta.px_h_nm,im.correction.px_h_nm);
    assert.equal(meta.px_w_nm,im.correction.px_w_nm);
    assert.equal(row.die, im.die_id);
    assert.equal(row.split,"train");
    await button(editor,"ZIP 파일을 확인했습니다").click();
    await button(editor,"완료하고 닫기").click();
    await editor.waitFor({state:"hidden"});
}

async function verifyCount(p, result) {
    const im = result.images[0], part=im.parts[0];
    await button(p,part.label+" 수동 세기").click();
    const dlg=p.locator("dialog.manual-count");
    const submit=button(dlg,"대조 결과 반영");
    await dlg.locator(".manual-actions:visible").waitFor();
    assert(await submit.isDisabled());
    assert(!(await dlg.innerText()).includes(im.condition_name));
    assert(!(await dlg.innerText()).includes(im.file_name));
    const hit=dlg.locator(".v-count-hit").first();
    const point=await hit.evaluate(el=>{const b=el.getBoundingClientRect();return [b.x+b.width/2,b.y+b.height/2];});
    await p.mouse.click(...point);
    await dlg.getByText(/교차점 합계 1개/).waitFor();
    await widths(p);
    let n=0;
    while (await submit.isDisabled() && n<10) {
        await dlg.locator(".manual-actions button").nth(1).click();
        n++;
    }
    assert.equal(n,10);
    const [sent] = await Promise.all([reply(p,"/api/intercept-review","POST"),submit.click()]);
    const newer=(await sent.json()).view;
    assert.equal(newer.result_version,result.result_version+1);
    await p.locator(".res-review summary").click();
    const review=JSON.parse(await download(p,"대조 기록 JSON 저장"));
    assert.equal(review.version,newer.result_version);
    assert.equal(review.rows[0].source_version,result.result_version);
    assert.equal(review.rows[0].ref,im.ref);
    assert.equal(review.rows[0].position,part.position);
    assert.equal(review.rows[0].die,im.die_id);
    assert.equal(review.rows[0].manual_crossings,1);
    assert.equal(review.rows[0].counts.flat().reduce((a,b)=>a+b),1);
    assert.equal(review.rows[0].counts.length,n);
    assert.deepEqual(review.inactive,[]);
    return newer.result_version;
}

async function verifyReport(p, result, version, directory) {
    await button(p,"보고서 만들기").click();
    await p.locator(".rep-condition").first().waitFor();
    const overview=await p.locator(".rep-review").innerText();
    assert(overview.includes("기록 "+version));
    for (const group of result.conditions) {
        const row=p.locator(".rep-condition").filter({hasText:group.name});
        const text=await row.innerText();
        assert.equal(text.includes("기준 조건"), group.name==="공정 B");
        for (const part of group.parts) assert(text.includes(part.label+" "+part.intercept.text+" nm"));
    }
    await widths(p);
    const title="합성 비교 · "+mode;
    await p.locator(".screen-report input").fill(title);
    const html=(await download(p,"HTML 저장")).toString("utf8");
    const xlsx=await download(p,"Excel 저장");
    assert(html.includes(title) && html.includes("결과 기록 "+version));
    assert(html.includes("기준 조건: 공정 B"));
    if (!gpu) assert(html.includes("동일 시험선 대조 1건"));
    const records=await p.evaluate(source=>{
        const doc=new DOMParser().parseFromString(source,"text/html");
        return Array.from(doc.querySelectorAll("tr[data-pos][data-cond]"),tr=>({
            ...tr.dataset, fields:Object.fromEntries(Array.from(tr.querySelectorAll("[data-f]"),e=>[e.dataset.f,e.textContent.trim()]))
        }));
    },html);
    for(const im of result.images) for (const part of im.parts) {
        const row=records.find(r=>r.img===im.ref&&r.pos===part.position);
        assert.equal(row.cond,im.condition_name);
        for (const [key,metric] of [["combined","intercept"],["astm","astm"],["ecd","ecd"],["area_weighted_ecd","area_weighted_ecd"]]) {
            assert.equal(row.fields[key],part[metric].text);
        }
        assert.equal(row.fields.angle,im.correction.view_angle_deg+"°");
        assert(Math.abs(Number(row.fields.vertical_factor)-im.correction.factor)<0.001);
        assert.equal(row.fields.grains,String(part.grain_count));
        if (im.bond && part.position==="upper") {
            assert.equal(row.fields.bif,im.bond.bif.text+"%");
            assert.equal(row.fields.gpd,im.bond.gpd.text);
            assert(row.fields.ivl.startsWith(im.bond.ivl.text+"%"));
        }
    }
    for(const c of result.conditions) for(const part of c.parts) {
        const row=records.find(r=>!r.img && r.case===c.case && r.cond===c.name && r.pos===part.position && r.fields.mean);
        assert.equal(row.fields.mean,part.intercept.text);
        assert.equal(row.fields.ecd,part.ecd.text);
        assert.equal(row.fields.area_weighted_ecd,part.area_weighted_ecd.text);
        assert((await p.locator(".rep-condition").allTextContents()).some(t=>t.includes("면적 가중 ECD "+part.area_weighted_ecd.text+" nm")));
    }
    fs.writeFileSync(path.join(directory,"result.json"),JSON.stringify({result,version,title}));
    fs.writeFileSync(path.join(directory,"report.xlsx"),xlsx);
    execFileSync(process.env.CU_CHECK_PYTHON || "python",["-B","-X","utf8",path.join(__dirname,"cu_workbook.py"),directory],
        {stdio:"inherit",windowsHide:true});
}

async function crossTab(p, result, version) {
    const other=await p.context().newPage();
    const [opened]=await Promise.all([reply(other,"/api/results"),other.goto(new URL("#/results",p.url()).href)]);
    assert.equal((await opened.json()).result_version,version);
    await other.locator(".res-counts").waitFor();
    await button(other,/CASE 2.*Canny/).first().click();
    const editor=other.locator("dialog[open]");
    await editor.getByText(/수동 대조 1건/).waitFor();
    const slider=editor.locator('input[type="range"]');
    const before=Number(await slider.inputValue());
    await slider.press("ArrowRight");
    const after=Number(await slider.inputValue());
    assert(after>before);
    const [request, response]=await Promise.all([reply(other,"/api/settings/edge-sensitivity","POST"),
        reply(other,"/api/results"),button(editor,"적용하고 다시 분석").click()]);
    const post=request.request().postDataJSON();
    assert.equal(post.version,String(version));
    assert.equal(post.value,after);
    const current=await response.json();
    assert(current.result_version>version && current.ready);
    assert.equal(current.edge_sensitivity.cases.case2,after);
    await other.locator(".res-history").waitFor();
    await other.locator(".res-review summary").click();
    const archive=JSON.parse(await download(other,"대조 기록 JSON 저장"));
    assert.deepEqual(archive.rows,[]);
    assert.equal(archive.inactive.length,1);
    assert.equal(archive.inactive[0].ref,result.images[0].ref);
    assert.equal(archive.inactive[0].manual_crossings,1);
    assert.equal(archive.inactive[0].source_version,result.result_version);
    const files=[];
    p.on("download",dl=>files.push(dl.suggestedFilename()));
    const [stale]=await Promise.all([reply(p,"/api/report.html","GET",409),button(p,"HTML 저장").click()]);
    assert.equal(stale.request().headers()["x-result-version"],String(version));
    await button(p,"변경된 결과 확인").waitFor();
    assert(await button(p,"Excel 저장").isDisabled());
    assert.deepEqual(files,[]);
    await button(p,"변경된 결과 확인").click();
    await p.locator(".res-counts").waitFor();
    assert((await p.locator(".res-counts").innerText()).includes("결과 기록 "+current.result_version));
    await button(p,"보고서 만들기").click();
    await p.locator(".rep-condition").first().waitFor();
    assert((await p.locator(".rep-review").innerText()).includes("이전 설정의 대조 1건"));
    const updated=(await download(p,"HTML 저장")).toString("utf8");
    assert(updated.includes("결과 기록 "+current.result_version));
    assert(!updated.includes("동일 시험선 대조 1건"));
    await other.close();
    console.log("다른 창의 재분석 · 이전 대조 분리와 저장 차단 통과");
}

async function run() {
    const temp = fs.mkdtempSync(path.join(os.tmpdir(),"cu-workflow-"));
    const config = path.join(temp,"roi-settings.txt");
    fs.writeFileSync(config, "# 합성 자료 시험용 기본값\n");
    const browser = await chromium.launch({channel:process.env.CU_BROWSER || "chrome", headless:true,
        args:["--disable-background-networking","--disable-component-update","--disable-sync"]});
    let server;
    try {
        const context = await browser.newContext({locale:"ko-KR", serviceWorkers:"block", acceptDownloads:true});
        const env = {...process.env, APPDATA:temp, LOCALAPPDATA:temp, TEMP:temp, TMP:temp, PYTHONDONTWRITEBYTECODE:"1"};
        if (!gpu) env.CU_GRAIN_PYTHON = path.join(temp,"no-python.exe");
        server = spawn(exe, ["--port","0","--no-browser","--threads","2","--roi-settings",config],
            {env, cwd:path.dirname(exe), windowsHide:true, stdio:["ignore","pipe","pipe"]});
        const lines = readline.createInterface({input:server.stdout});
        const url = await new Promise((resolve,reject)=>{
            const timeout=setTimeout(()=>reject(Error("시작 시간 초과")),25000);
            lines.once("line",line=>{clearTimeout(timeout);resolve(line);});
            server.once("error",reject);
            server.once("exit",code=>{clearTimeout(timeout);reject(Error("프로그램 종료 "+code));});
        });
        assert.match(url,/^http:\/\/127\.0\.0\.1:\d+\/$/);
        const errors = [];
        await context.route("**/*",route=>{
            const u=new URL(route.request().url());
            if (u.origin===new URL(url).origin || ["blob:","data:"].includes(u.protocol)) return route.continue();
            errors.push("외부 요청 "+u.protocol);
            return route.abort();
        });
        context.on("page",page=>{
            page.setDefaultTimeout(10000);
            page.on("pageerror",e=>errors.push(e.message));
        });
        const p=await context.newPage();
        await p.goto(url);
        await p.locator(".in-final").waitFor();
        if (mode==="training") {
            const train=await context.newPage();
            await train.goto(new URL("training.html",url).href);
            await require("./cu_training_ui.cjs")(train,fixture("dataset.zip"),temp,widths);
            await train.close();
        } else {
            await verifyAnalysis(p,temp);
        }
        assert.deepEqual(errors, []);
        await p.locator("#app-quit").click();
        const exit=once(server,"exit");
        await button(p.locator("dialog[open]"),"끝내기").click();
        await exit;
    } finally {
        await browser.close();
        if (server?.pid && server.exitCode === null && server.signalCode === null) {
            const exit=once(server,"exit");
            server.kill();
            await exit;
        }
        const dir=fs.realpathSync(temp);
        if (path.dirname(dir)===fs.realpathSync(os.tmpdir()) && path.basename(dir).startsWith("cu-workflow-")) {
            fs.rmSync(dir,{recursive:true,force:true,maxRetries:4});
        }
    }
}

async function verifyAnalysis(p,temp) {
    const roi=await input(p);
    if (joint) await recovery(p);
    const r=await analyze(p);
    for (const im of r.images) assert.deepEqual(im.correction,roi.images.find(item=>item.ref===im.ref).correction);
    await inspectPhoto(p,r);
    if (!gpu) await verifyLabels(p,r);
    const version=gpu?r.result_version:await verifyCount(p,r);
    await verifyReport(p,r,version,temp);
    if (mode==="case2") await crossTab(p,r,version);
    const measures=r.images.map(im=>[im.condition_name,im.die_id,im.parts.map(part=>[
        part.position,part.intercept.value,part.astm.value,part.ecd.value,part.area_weighted_ecd.value,part.grain_count
    ])]);
    const hash=createHash("sha256").update(JSON.stringify(measures)).digest("hex");
    console.log(mode,"입력·ROI·결과 연결 통과",r.images.length,"장", hash);
}

run().catch(error=>{console.error(error);process.exitCode=1;});
