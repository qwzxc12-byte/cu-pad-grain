// node tests/cu_report_ui.cjs
// 실제 화면 모듈과 합성 서버 응답을 쓴다. 파일을 내려받거나 서버를 열지 않는다.
const assert = require("node:assert/strict");
const path = require("node:path");
const { chromium } = require("playwright");

const root = path.resolve(__dirname, "../crates/pg_app/ui");
const origin = "http://127.0.0.1:18871";
async function check(page) {
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.route("**/*", route => {
        const url = new URL(route.request().url());
        if (url.origin === origin) {
            if (url.pathname === "/") return route.fulfill({
                contentType: "text/html; charset=utf-8",
                body: '<!doctype html><html lang="ko"><meta charset="utf-8">' +
                    '<link rel="stylesheet" href="/css/base.css"><link rel="stylesheet" href="/css/screens/report.css">' +
                    '<body><main class="screen-report"></main></body></html>'
            });
            if (/^\/(js|css)\/[\w/-]+\.(js|css)$/.test(url.pathname)) {
                return route.fulfill({ path: path.join(root, url.pathname) });
            }
        }
        errors.push(url.pathname);
        return route.abort();
    });
    await page.goto(origin);
    await page.evaluate(async () => {
        const { ui } = await import("/js/lib/ui.js");
        const screen = await import("/js/screens/report.js");
        const main = document.querySelector("main");
        const model = window.model = { mode: "ok", posts: [], reads: [], downloads: [] };
        document.addEventListener("click", event => {
            const link = event.target.closest("a[download]");
            if (link) {
                event.preventDefault();
                model.downloads.push(link.download);
            }
        }, true);
        model.open = async title => {
            screen.unmount();
            main.replaceChildren();
            let view = { stage:"results",result_version:7,results_ready:true,report_title:title };
            let paint;
            await screen.mount(main, {
                ui, subscribe: fn => { paint = fn; },
                store: { get: () => view, set: next => { view = next; paint(next); } },
                api: {
                    async get(url,init) {
                        if(init.headers["X-Result-Version"]!=="7")throw Error("결과 버전 누락");
                        if(url==="/api/intercept-review")return {rows:[]};
                        return { ready:true,images:[{ included:true,state:{state:model.mode==="no-success"?"failed":"done"} }],
                            edge_sensitivity:{methods:{case2:"r3_ds_pair"},checkpoints:{case2:"r3-ds384.pt"}},conditions:[] };
                    },
                    async post(url, body) {
                        if(body.version!=="7")throw Error("제목 저장 버전 누락");
                        model.posts.push(body.title);
                        if (model.mode === "fail") throw "합성 저장 장애";
                        if (model.mode === "empty") return {};
                        if (model.mode === "slow") await new Promise(resolve => { model.release = resolve; });
                        return { view: { ...view, report_title: body.title || "조건별 보고서" } };
                    },
                    async raw(url, init) {
                        if(init.headers["X-Result-Version"]!=="7")throw Error("보고서 버전 누락");
                        if(model.mode==="changed")throw {status:409,message:"다른 창에서 분석을 변경했습니다."};
                        model.reads.push(decodeURIComponent(init.headers["X-Report-Title"]));
                        if (model.mode === "slow-file") await new Promise(resolve => { model.release = resolve; });
                        return new Response("합성 응답");
                    }
                }
            });
            model.refresh = () => paint(view);
        };
        await model.open("이전 제목");
    });
    const field = page.locator("main input");
    const buttons = page.locator(".rep-actions button");
    const status = page.locator(".rep-status");
    const mode = value => page.evaluate(v => { model.mode = v; }, value);
    const state = key => page.evaluate(k => model[k], key);
    const idle = () => page.waitForFunction(() => !document.querySelector(".rep-actions button").disabled);

    for (const [index, trigger, edit, expected] of [
        [0, "fail", "수정한 제목", "수정한 제목.html"],
        [1, "empty", "", "조건별 보고서.xlsx"]
    ]) {
        await mode(trigger);
        await field.fill(edit);
        await buttons.nth(index).click();
        await idle();
        assert.match(await status.innerText(), /제목을 저장하지 못했습니다/);
        await page.evaluate(() => model.refresh());
        assert.equal(await field.inputValue(), edit);
        assert.equal((await state("reads")).length, index);
        assert.equal((await state("downloads")).length, index);
        await mode("ok");
        await buttons.nth(index).click();
        await idle();
        assert.equal((await state("downloads")).at(-1), expected);
    }

    await mode("slow");
    await field.fill("앞 제목");
    await field.press("Tab");
    await page.waitForFunction(() => !!model.release);
    await mode("ok");
    await field.fill("최신 제목");
    await buttons.first().click();
    assert.ok(await field.evaluate(input => input.readOnly));
    await page.evaluate(() => { model.release(); model.release = null; });
    await idle();
    assert.deepEqual((await state("posts")).slice(-2), ["앞 제목", "최신 제목"]);
    assert.deepEqual(await state("reads"), ["수정한 제목", "조건별 보고서", "최신 제목"]);
    assert.equal((await state("downloads")).at(-1), "최신 제목.html");

    // 이전 화면의 응답이 늦어도 현재 입력과 내려받기 상태를 바꾸지 않는다.
    for (const trigger of ["slow", "slow-file"]) {
        await mode(trigger);
        await field.fill("늦은 응답 " + trigger);
        await buttons.first().click();
        await page.waitForFunction(() => !!model.release);
        await page.evaluate(async () => {
            await model.open("새 세션");
            model.release();
            model.release = null;
            await new Promise(requestAnimationFrame);
        });
        assert.equal(await field.inputValue(), "새 세션");
        assert.equal((await state("downloads")).length, 3);
        assert.equal(await status.textContent(), "");
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0);
    }
    // 제목이 같아도 다른 분석으로 바뀌었다면 파일을 받지 않고 새 결과를 확인한다.
    await mode("changed");
    await buttons.first().click();
    await page.getByText("변경된 결과 확인",{exact:true}).waitFor();
    assert.equal((await state("downloads")).length,3);
    assert(await buttons.first().isDisabled());
    assert(await buttons.last().isDisabled());
    await mode("no-success");
    await page.evaluate(()=>model.open("실패한 분석"));
    await page.getByText(/측정에 성공한 사진이 없습니다/).first().waitFor();
    assert(await buttons.first().isDisabled());
    assert(await buttons.last().isDisabled());
    assert.deepEqual(errors, []);
    console.log("보고서 제목 오류·빈 값·재시도·연속 편집·화면 전환 검사 통과");
}

(async () => {
    const browser = await chromium.launch({ channel: "chrome", headless: true });
    try {
        const page = await browser.newPage({ serviceWorkers: "block", viewport: { width: 320, height: 780 } });
        page.setDefaultTimeout(7000);
        await check(page);
    } finally {
        await browser.close();
    }
})().catch(error => { console.error(error); process.exitCode = 1; });
