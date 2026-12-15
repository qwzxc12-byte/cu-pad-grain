import { h } from "./lib/dom.js";
import { errorText } from "./lib/api.js";

const el = id => document.getElementById(id);
const missing = "—";
const percent = n => Number.isFinite(n) ? (n*100).toFixed(2)+"%" : missing;
const score = n => Number.isFinite(n) ? n.toFixed(4) : missing;
const nm = n => Number.isFinite(n) ? n.toLocaleString("ko-KR", {minimumFractionDigits:2, maximumFractionDigits:2}) : missing;
const pairs = ["before", "after"];
const names = {reviewed:"검수", before:"기준", after:"후보"};
const direction = {better:"개선", worse:"악화", mixed:"지표 엇갈림", same:"동일", incomplete:"측정 불완전"};
const measures = [
    ["mean_count_size_error","개수·직경 평균 오차", percent],
    ["count_error","결정립 개수 오차", percent],
    ["size_error","중앙 ECD 오차", percent],
    ["instance_f1_50","결정립 F1 · IoU ≥ 0.50", score],
    ["boundary_f1_2px","경계 F1 · 2 px 허용", score]
];
const errorKeys = [
    ["reviewed_count","검수 결정립"], ["predicted_count","예측 결정립"], ["matched","대응 성공"],
    ["unmatched_reviewed","미대응 검수"], ["unmatched_predicted","미대응 예측"], ["over_split","과분할"], ["merged","과병합"],
    ["uncovered_reviewed","완전 미검출"]
];

function table(id, caption, columns, rows) {
    const values = rows.map(row => h("tr",{},row.map((value,i) =>
        i ? h("td",{}, value ?? missing) : h("th",{scope:"row"},value))));
    const wrap = h("div",{class:"ev-table-scroll", role:"region",tabIndex:0,"aria-label":caption},
        h("table",{class:"wiz-table"}, h("caption",{text:caption}),
            h("thead",{},h("tr",{},columns.map(text => h("th",{scope:"col",text})))), h("tbody",{},values)));
    el(id).replaceChildren(wrap);
}

function change(value, format) {
    if (!Number.isFinite(value)) return missing;
    const n = format===percent ? 100*value : value;
    const precision = format===percent ? 2 : 4;
    const magnitude = Math.abs(n) < 10**(-precision) ? Math.abs(n).toExponential(1) : Math.abs(n).toFixed(precision);
    const label = Math.abs(value)<=1e-12 ? "0" : (value>0 ? "+" : "−")+magnitude;
    return label + (format===percent ? "%p" : "");
}

function trendText(key) {
    return h("span", {class:"ev-trend is-"+key,text:direction[key] ?? missing});
}

function showBoundaryGoal(r) {
    const goal=r.boundary_goal;
    for (const id of ["eval-boundary-goal","eval-boundaries","eval-weak-scope"]) el(id).hidden=!goal;
    if (!goal) return;
    const state = goal.passed === null ? "판단 보류" : goal.passed ? "달성" : "미달";
    el("eval-boundary-goal").textContent = "경계 F1 0.90 초과 목표 "+state+" · 후보 "+score(goal.score)
        +" · 검수 경계가 있는 영상만 "+score(goal.edge_only_score);
    const values = [
        ["boundary_precision_2px","경계 정밀도 · 2화소",percent],
        ["boundary_recall_2px","경계 재현율 · 2화소",percent],
        ["final_weak_recall","약한 경계 재현율 · 2화소",percent],
        ["boundary_f1_1px","경계 F1 · 1화소",score],
        ["boundary_one_to_one_f1_2px","일대일 경계 F1 · 2화소",score]
    ];
    table("eval-boundaries","경계 위치와 검출 · 일대일 점수는 같은 경계 화소를 중복 사용하지 않습니다.",
        ["평가 항목","기준","후보","차이"], values.map(([key,name,format])=>[
            name,...pairs.map(m=>format(r.die_macro[m][key])),change(r.delta[key],format)]));
    const weak = goal.weak_pixels ? "약한 경계 "+goal.weak_pixels.toLocaleString("ko-KR")+"화소 · "+goal.weak_images+"장 · "+goal.weak_dies+" Die."
        : "유효한 약한 경계 표식이 없어 해당 재현율은 판단하지 않습니다.";
    el("eval-weak-scope").textContent = weak+" 목표는 전체와 검수 경계가 있는 영상의 2화소 F1이 모두 반올림 전 0.90을 넘어야 달성합니다. 결정립 F1과 별개입니다.";
}

function showHeadline(status) {
    const r = status.result;
    const {before,after} = r.die_macro;
    showBoundaryGoal(r);
    const m = r.checkpoints;
    const method = r.mode==="pair" ? "Cu 분석 · 영역 쌍 병합 문턱 "+r.pair_threshold.toFixed(2) :
        "S5 · 문턱 "+m.before.s5_threshold.toFixed(2)+" / "+m.after.s5_threshold.toFixed(2);
    el("eval-info").textContent = [r.source==="synthetic" ? "합성" : "실측", "최종 평가 "+before.images+"장",
        "Die "+before.dies+"개", method, r.device.toUpperCase(), "평가 기록 "+status.id].join(" · ");
    function modelDetail(key) {
        const routes = r.inference_routes?.[key];
        if (routes?.cu_microscope || routes?.cu_affinities) {
            return " · 현미경 경계 "+(routes.cu_microscope || 0)+"장 · 인접 화소 "+(routes.cu_affinities || 0)+"장";
        }
        return m[key].pair_refinement && m[key].pair_refinement!=="none" ? " · 인접 화소 경계 보정" : "";
    }
    el("eval-model-names").replaceChildren(...pairs.map(key =>
        h("div",{},h("b",{text:names[key]}),h("span",{text:m[key].file+modelDetail(key)}),h("code",{text:m[key].sha256.slice(0,10)}))));
    el("eval-notice").classList.toggle("is-review", r.decision.status==="review");
    const trend = direction[r.decision.trend];
    el("eval-verdict").textContent = "전체 지표 "+trend+" · "+(r.decision.status==="review" ?
        "후보 채택 검토 가능" : "채택 판단 보류");
    el("eval-warnings").replaceChildren(...r.warnings.map(text => h("li",{text})));
    el("eval-warnings").hidden = !r.warnings.length;
    const rows = measures.map(([key,label,format]) => {
        const d = r.delta[key];
        const good = format===percent ? d<0 : d>0;
        const state = !Number.isFinite(d) ? "incomplete" : Math.abs(d)<=1e-12 ? "same" : good ? "better" : "worse";
        return [label,format(before[key]),format(after[key]),change(d,format),trendText(state)];
    });
    rows.push(["ECD 측정 성공",...[before,after].map(x=>x.ecd_measured+" / "+x.images),missing,missing],
              ["미검출 영상",before.no_detection,after.no_detection,missing,missing]);
    table("eval-metrics","Die별 평균 · 오차는 낮을수록, F1은 높을수록 좋습니다.",
        ["평가 항목","기준","후보","차이","변화"],rows);
    const e = r.paired_ecd;
    el("eval-paired").textContent = "공통 ECD 측정 "+e.common_images+" / "+e.images+"장 · "+e.common_dies+" Die · 중앙 직경 오차 "
        +percent(e.before)+" → "+percent(e.after)+(e.complete ? "" : " · 일부 영상만 비교한 참고값입니다.");
    table("eval-errors","전체 결정립 수와 오류 합계 · 단위 개",["모델",...errorKeys.map(x=>x[1])],
        pairs.map(k=>[names[k],...errorKeys.map(([key])=>r.totals[k][key])]));
    const per100 = value => Number.isFinite(value) ? (value*100).toFixed(2) : missing;
    if (r.totals.before.merge_excess_rate != null) {
        table("eval-severity","과병합과 과분할 · 초과 수는 검수 결정립 100개당 집계",
            ["모델","과병합 / 예측","과분할 / 검수","병합 초과","분할 초과"],
            pairs.map(k=>{
                const m=r.totals[k];
                return [names[k],percent(m.merged_rate),percent(m.over_split_rate),per100(m.merge_excess_rate),per100(m.split_excess_rate)];
            }));
    } else el("eval-severity").replaceChildren();
}

function showSizes(r) {
    const rows = ["reviewed", ...pairs].map(key => {
        const d = r.distribution[key];
        return [names[key],d.n,...["mean_nm","sd_nm","d10_nm","d50_nm","d90_nm"].map(k=>nm(d[k]))];
    });
    table("eval-distribution", "ECD 분포 · 단위 nm", ["대상","결정립 수","평균","표준편차","D10","D50","D90"], rows);
    const range = el("eval-range");
    range.replaceChildren();
    const data = Object.entries(r.distribution);
    if (data.every(([,v])=>v.n>=20) && r.paired_ecd.complete) {
        const max = Math.max(...data.map(([,v])=>v.d90_nm));
        const pos = v => (v/max*100)+"%";
        range.append(h("p",{class:"ev-muted",text:"D10–D90 범위와 D50 표시 · 0 ~ "+nm(max)+" nm"}));
        for (const [key,v] of data) {
            range.append(h("div",{class:"ev-range-line"},h("span",{text:names[key]}),
                h("div",{class:"ev-track"},
                    h("span",{class:"ev-spread",style:{left:pos(v.d10_nm),width:pos(v.d90_nm-v.d10_nm)}}),
                    h("span",{class:"ev-mid",style:{left:pos(v.d50_nm)}})),
                h("span",{text:nm(v.d50_nm)+" nm"})));
        }
    }
    const ref = r.distribution.reviewed;
    el("eval-band-note").textContent = "검수 D10 ("+nm(ref.d10_nm)+" nm) 미만은 소형, D90 ("+nm(ref.d90_nm)
        +" nm) 초과는 대형입니다. 두 기준값을 포함한 나머지는 중형입니다.";
    const bands = [], counts = [];
    for (const [key,label] of [["small","소형"],["middle","중형"],["large","대형"]]) {
        const group = r.size_bands[key];
        counts.push([label,group.reviewed,...pairs.flatMap(key=>[group[key].predicted,percent(group[key].count_error)])]);
        for (const method of pairs) {
            const d = group[method];
            bands.push([label+" · "+names[method],group.reviewed,d.matched,d.unmatched,percent(d.recall),percent(d.matched_ecd_error)]);
        }
    }
    table("eval-band-counts","각 모델이 측정한 직경으로 분류한 개수와 상대오차",["크기","검수 수","기준 수","기준 오차","후보 수","후보 오차"],counts);
    table("eval-bands","검수 직경으로 분류한 대응 결과",["크기 · 모델","검수 수","대응 수","미대응 수","검출 재현율","대응쌍 직경 오차"],bands);
    el("eval-coverage").replaceChildren();
    if (r.label_coverage) {
        const sets = [["small_complete","소형 · 전체 포함"],["small_partial","소형 · 일부 제외"],
            ["px_1_3","전체 · 1~3 px"],["px_4_15","전체 · 4~15 px"],["px_16_up","전체 · 16 px 이상"]];
        table("eval-coverage","라벨 포함 범위와 유효 면적별 검출 재현율",
            ["검수 구간","검수 수","기준 대응","기준 재현율","후보 대응","후보 재현율"],
            sets.map(([k,label])=>{
                const g = r.label_coverage[k];
                return [label,g.reviewed,...pairs.flatMap(key=>[g[key].matched,percent(g[key].recall)])];
            }));
        el("eval-coverage").append(h("p",{text:"같은 결정립 번호의 일부가 ROI 가장자리나 불확실 영역에서 빠지면 일부 제외로 표시합니다. 마지막 세 행은 모든 검수 결정립을 유효 화소 수로 나눈 결과입니다."}));
    }
}

function showMetadata(s) {
    const r = s.result;
    const rows = [["평가 버전",r.version],["결과 폴더",s.dir],["기준 SHA-256",r.checkpoints.before.sha256],["후보 SHA-256",r.checkpoints.after.sha256],
        ["평가 자료 SHA-256",r.test_sha256],["전처리 SHA-256",r.runner_sha256],["PyTorch",r.torch_version]];
    el("eval-provenance").replaceChildren(h("dl",{},rows.map(([k,v])=>[h("dt",{text:k}),h("dd",{text:v})])));
}

export function mountEvaluationReport(api) {
    let current = null, controller, imageUrl;
    const picker = el("eval-sample");
    const image = el("eval-image");
    const view = el("eval-view");
    const zoom = el("eval-zoom");
    const saveStatus = el("eval-save-status");

    function releaseImage() {
        controller?.abort();
        if (imageUrl) URL.revokeObjectURL(imageUrl);
        imageUrl = "";
        image.removeAttribute("src");
        image.hidden = true;
    }

    function setZoom(large) {
        el("eval-image-scroll").classList.toggle("is-expanded", large);
        zoom.setAttribute("aria-pressed", String(large));
        zoom.textContent = large ? "화면에 맞추기" : "미리보기 확대";
    }

    async function preview() {
        releaseImage();
        if (!current) return;
        const items = current.result.per_sample;
        const i = picker.selectedIndex;
        const f = items[i];
        if (!f) return;
        el("eval-index").textContent = (i+1)+" / "+items.length;
        el("eval-prev").disabled = i===0;
        el("eval-next").disabled = i===items.length-1;
        const weakChoice = view.querySelector('option[value="weak"]');
        weakChoice.disabled = !f.weak_preview;
        weakChoice.textContent = f.weak_preview ? "약한 경계 검출과 누락" : "약한 경계 표시 없음";
        if (view.value==="weak" && !f.weak_preview) view.value = "contours";
        const errors = view.value==="errors", weak = view.value==="weak";
        image.alt = f.die+" · "+f.sample+(weak ? " 기준과 후보의 약한 경계 검출과 누락" :
            errors ? " 기준과 후보의 오류 중심 위치" : " 원본 및 기준과 후보의 경계");
        el("eval-legend").textContent = weak ?
            "왼쪽 기준 · 오른쪽 후보. 하늘색은 2화소 이내에서 찾은 약한 경계, 굵은 주황색은 놓친 약한 경계입니다. 표시만 확대하며 원본 해상도로 채점합니다." : errors ?
            "왼쪽 기준 · 오른쪽 후보. 하늘색 삼각형은 과분할, 노란 사각형은 과병합, 빨간 원은 미대응 검수, 흰색 +가 함께 있으면 완전 미검출, 보라색 ×는 미대응 예측입니다. 같은 위치의 표시는 겹칠 수 있습니다." :
            "왼쪽부터 원본, 기준, 후보입니다. 하늘색은 검수, 빨간색은 예측, 노란색은 미리보기에서 겹친 경계입니다. F1은 원래 해상도에서 계산합니다.";
        const metrics = [["reviewed_count","검수 결정립",String],["predicted_count","예측 결정립",String],
            ["reviewed_median_ecd_nm","검수 중앙 ECD (nm)",nm],["predicted_median_ecd_nm","예측 중앙 ECD (nm)",nm],
            ...measures.slice(1),...errorKeys.slice(2).map(([key,name])=>[key,name,String])];
        const lines = metrics.map(([key,label,format])=>[label,format(f.before[key]),format(f.after[key])]);
        if ("final_weak_pixels" in f.before) {
            lines.push(["약한 경계 검출 / 검수 (px)",...pairs.map(key=>f[key].final_weak_pixels ?
                f[key].final_weak_hits+" / "+f[key].final_weak_pixels : missing)],
                ["약한 경계 재현율",...pairs.map(key=>percent(f[key].final_weak_recall))]);
        }
        if (f.inference) {
            const routes = {s5:"S5",standard:"기본 R3",multiscale:"경계 보정",reference_texture:"시작 R3 · 밝기 변화",
                reference_fragmentation:"시작 R3 · 과분할 위험"};
            lines.unshift(["영상에 적용한 방법",...pairs.map(key=>routes[f.inference[key]?.route] || missing)]);
        }
        table("eval-field-metrics","선택한 영상의 측정값",["항목","기준","후보"],lines);
        const info = el("eval-image-status");
        info.hidden = false;
        info.textContent = "비교 영상을 불러오는 중입니다.";
        zoom.disabled = true;
        el("eval-image-scroll").scrollTo(0,0);
        controller = new AbortController();
        const signal = controller.signal;
        try {
            const url = "/api/evaluation/preview?"+new URLSearchParams({id:current.id,view:view.value,index:f.index});
            const blob = await api.getBlob(url,{signal});
            if (signal.aborted) return;
            imageUrl = URL.createObjectURL(blob);
            image.src = imageUrl;
            await image.decode();
            if (signal.aborted) return;
            image.hidden = false;
            info.hidden = true;
            zoom.disabled = false;
        } catch (e) {
            if (!signal.aborted) info.textContent = "비교 영상을 열 수 없습니다. "+errorText(e);
        }
    }

    function showDies(dies) {
        table("eval-dies","Die별 개수·직경 오차와 F1",["Die","영상","개수 오차","중앙 ECD 오차","결정립 F1","경계 F1","변화"],
            dies.map(d=>[h("button",{type:"button", class:"ev-die", text:d.die, on:{click:()=>{
                // Match using the stable server-side Die group, including case and Unicode aliases.
                picker.selectedIndex = current.result.per_sample.findIndex(x=>x.die===d.die);
                preview();
                el("eval-preview-title").focus();
            }}}),d.images,...measures.slice(1).map(([key,,format])=>format(d.before[key])+" → "+format(d.after[key])),trendText(d.trend)]));
    }

    async function download(button, side) {
        if (!current) return;
        const status = current;
        const url = side ? "/api/evaluation/model" : "/api/evaluation/report";
        const name = side ? side+"-"+status.result.checkpoints[side].sha256.slice(0,12)+".pt"
            : "Cu-grain-evaluation-"+status.id+".zip";
        const message = side ? saveStatus : el("eval-report-status");
        message.textContent = "저장할 파일을 준비하고 있습니다.";
        button.disabled = true;
        try {
            await api.download(url+"?"+new URLSearchParams({id:status.id,...(side ? {side} : {})}),name);
            if (current===status) message.textContent = "저장 요청 완료 · "+name;
        } catch (e) {
            if (current===status) message.textContent = "파일을 저장할 수 없습니다. "+errorText(e);
        } finally { button.disabled = false; }
    }

    for (const side of pairs) {
        const button = el("eval-save-"+side);
        button.addEventListener("click",()=>download(button,side));
    }
    el("eval-report").addEventListener("click",event=>download(event.currentTarget));
    el("eval-prev").addEventListener("click",()=>{ picker.selectedIndex--; preview(); });
    el("eval-next").addEventListener("click",()=>{ picker.selectedIndex++; preview(); });
    picker.addEventListener("change",preview);
    view.addEventListener("change",preview);
    zoom.addEventListener("click",()=>setZoom(zoom.getAttribute("aria-pressed")!=="true"));
    window.addEventListener("pagehide",event=>{if (!event.persisted) releaseImage();});
    return function show(status, focus=false) {
        if (current?.id===status?.id) return;
        releaseImage();
        current = status;
        el("eval-result").hidden = !status;
        if (!status) return;
        el("eval-report-status").textContent = saveStatus.textContent = "";
        const r = status.result;
        showHeadline(status);
        showSizes(r);
        showMetadata(status);
        showDies(r.per_die);
        picker.replaceChildren(...r.per_sample.map(f=>new Option(f.die+" · "+f.sample, String(f.index))));
        view.value = "contours";
        setZoom(false);
        preview();
        if (focus) el("eval-heading").focus();
    };
}
