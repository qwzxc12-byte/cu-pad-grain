// 조건 이름과 자동 경계·개수는 이 창에서 표시하지 않는다.
// 다른 창이나 검토 전 결과 열람까지 막는 독립 눈가림 절차는 아니다.
import { h } from "../../lib/dom.js";
import { errorText, saveBlob } from "../../lib/api.js";

// 사진을 바꾸거나 보고서에서 돌아와도 이 창에서 마지막으로 고른 수를 쓴다.
const limits = new WeakMap();

export function downloadReview(version, data) {
    saveBlob(new Blob([JSON.stringify({version,...data},null,2)], {type:"application/json"}), "Cu-review-"+version+".json");
}

export function reviewPanel(ctx, version) {
    const {ui,api}=ctx;
    const host=h("div",{class:"res-review"});
    const headers={"X-Result-Version":String(version)};
    api.get("/api/intercept-review",{headers}).then(data=>{
        const active = data.rows || [], inactive = data.inactive || [];
        if(!host.isConnected || !(active.length || inactive.length))return;
        const details = (title, rows) => rows.length ? h("details", {},
            h("summary",{text:title+" "+rows.length+"건"}),
            rows.map(r=>h("p",{text:[r.name, r.die && "Die "+r.die, r.condition, r.ref,
                "방향별 최대 "+r.lines_per_direction+"선", r.note].filter(Boolean).join(" · ")}))) : null;
        const save=ui.button("대조 기록 JSON 저장",()=>downloadReview(version, data));
        host.append(ui.section({title:"동일 시험선 대조"},
            data.memo ? h("p",{class:"review-memo",text:data.memo}) : null,
            details("사진별 수동 대조", active),
            inactive.length ? ui.notice({tone:"warn", title:"현재 대조에서 제외한 이전 기록 "+inactive.length+"건",
                body:"입력·포함 여부·분석 설정이 달라졌습니다. 이전 기록은 JSON의 inactive에만 남습니다. 같은 사진과 부위를 다시 제출하면 교체됩니다."}) : null,
            details("이전 기록", inactive), save));
    }).catch(e=>{
        if(host.isConnected)host.append(ui.notice({tone:"warn",title:"수동 대조 내역을 읽지 못했습니다",body:errorText(e)}));
    });
    return host;
}

export function reviewControls(ctx, im, record) {
    const {ui}=ctx;
    const lines=h("select",{class:"ui-input","aria-label":"방향별 최대 시험선 수"},
        ...[5,10,20,64].map(n=>h("option",{value:String(n),text:"가로·세로 각 최대 "+n+"선"})));
    lines.value = String(limits.get(ctx.store) || 5);
    lines.addEventListener("change", () => limits.set(ctx.store, Number(lines.value)));
    const open=part=>openCount(ctx,im,part,Number(lines.value));
    return h("div",{class:"res-manual"},
        h("div",{},h("strong",{text:"동일 시험선 수동 대조"}),
            h("p",{text:"같은 CASE·부위·시험선 수 설정끼리 비교합니다. 전체 시험선 평균과 다를 수 있습니다."}),
            record.review_count ? h("p",{text:"현재 대조 "+record.review_count+"건 · 같은 부위를 다시 제출하면 이전 기록이 바뀝니다."}) : null),
        lines,record.parts.map(part=>ui.button(part.label+" 수동 세기",()=>open(part))));
}

async function openCount(ctx,im,part,limit) {
    const {api,ui,store}=ctx;
    const version=String(store.get().result_version);
    const ref=im.ref, position=part.position;
    const headers={"X-Result-Version":version};
    const dlg=h("dialog",{class:"manual-count","aria-label":"시험선 교차점 세기"});
    const stage=h("div",{class:"manual-stage"});
    const status=h("p",{role:"status",text:"원본과 시험선을 준비하고 있습니다."});
    const metrics=h("strong",{class:"manual-metrics","aria-live":"polite"});
    const ac=new AbortController();
    let viewer=null,lines=[],points=[],checked=[],i=0,src="",busy=false,touched=false;
    let replaces = false, threshold = 0;
    const cancel=()=>{
        if(busy)return;
        if(!touched || window.confirm("제출하지 않은 교차점 기록을 버리고 닫을까요?"))dlg.close();
    };
    const close=ui.button("닫기",cancel);
    const previous=ui.button("이전 시험선",()=>show(i-1));
    const advance=ui.button("확인 후 다음",()=>{ checked[i]=true;touched=true;if(i+1<lines.length)show(i+1);else refresh(); });
    const submit=ui.button("대조 결과 반영",send,{kind:"primary"});
    const tools=h("div",{class:"manual-actions",hidden:true},previous,advance,submit);
    dlg.append(h("header",{},h("h2",{text:part.label+" · 시험선 교차점 세기"}),close),
        h("p",{text:"진한 시험선과 결정립 경계가 만나는 곳을 누르세요. 선 끝은 자동 보정합니다. 교차점이 없으면 0개로 확인하세요."}),
        metrics,stage,status,tools);
    const beforeUnload=e=>{if(touched){e.preventDefault();e.returnValue="";}};
    window.addEventListener("beforeunload",beforeUnload);
    dlg.addEventListener("cancel",e=>{e.preventDefault();cancel();});
    dlg.addEventListener("close",()=>{
        ac.abort();viewer?.destroy();if(src)URL.revokeObjectURL(src);
        window.removeEventListener("beforeunload",beforeUnload);dlg.remove();
    },{once:true});
    document.body.append(dlg);
    dlg.showModal();
    function refresh(){
        const line=lines[i], n=points[i].length;
        const total = points.reduce((sum, row) => sum + row.length, 0);
        const same = lines.filter(item => item.dir === line.dir);
        metrics.textContent=(line.dir==="h"?"가로":"세로")+" "+(same.indexOf(line)+1)+" / "+same.length+" · Cu 구간 "+line.runs.length+"개 · 교차점 "+n+"개";
        previous.disabled=busy||i===0;
        advance.textContent=(n?"교차점 "+n+"개":"교차점 없음")+" 확인"+(i+1<lines.length?" 후 다음":"");
        advance.disabled=busy||i===lines.length-1&&checked[i];
        submit.disabled=busy||!checked.every(Boolean);
        close.disabled=busy;
        stage.inert=busy;
        status.textContent="확인한 시험선 "+checked.filter(Boolean).length+" / "+lines.length+
            " · 직접 표시한 교차점 합계 "+total+"개"+
            (busy?" · 반영 중…":total <= threshold ? " · "+threshold+"개 이하는 해석에 주의하세요." : "")+
            (replaces ? " · 제출하면 이 부위의 이전 기록을 교체합니다." : "");
    }
    function show(index){
        if(index<0||index>=lines.length)return;
        viewer.flushEdits();
        i=index;
        const line=lines[index];
        viewer.setCount({...line,marks:points[index],onChange:marks=>{
            points[index]=marks;
            checked[index]=false;
            touched=true;
            refresh();
        }});
        const a=line.runs[0][0], b=line.runs.at(-1)[1];
        const horiz=line.dir==="h";
        const span=horiz?viewer.viewport.clientWidth:viewer.viewport.clientHeight;
        viewer.zoomTo(Math.min(6,span*.86/Math.max(1,b-a)),horiz?(a+b)/2:line.pos+.5,horiz?line.pos+.5:(a+b)/2);
        refresh();
    }
    async function send(){
        if(busy||submit.disabled)return;
        viewer.flushEdits();
        if(!checked.every(Boolean))return;
        if (replaces && !window.confirm("이 부위의 이전 수동 기록을 지금 센 값으로 교체할까요?")) return;
        busy=true;refresh();
        const counts=lines.map((line,j)=>line.runs.map(([a,b])=>points[j].filter(t=>t>=a&&t<b).length));
        try{
            const saved=await api.post("/api/intercept-review",{version,ref,position,lines:limit,counts});
            touched=false;
            dlg.close();
            store.set(saved.view);
            ui.toast.success("수동 기록을 반영했습니다. 결과 화면의 동일 시험선 대조에서 확인하세요.");
        }catch(e){busy=false;refresh();status.textContent="제출하지 못했습니다. "+errorText(e);}
    }
    try{
        const param=new URLSearchParams({ref,position,lines:String(limit)});
        const [plan,file]=await Promise.all([
            api.get("/api/intercept-review?"+param,{headers,signal:ac.signal}),
            api.getBlob("/api/image?"+new URLSearchParams({ref,kind:"base",max:"8192"}),{headers,signal:ac.signal})
        ]);
        if(!dlg.open)return;
        lines=plan.lines; points=lines.map(()=>[]); checked=lines.map(()=>false);
        replaces=!!plan.replaces;
        threshold=plan.low_crossings;
        src=URL.createObjectURL(file);
        viewer=ui.createViewer(stage,{label:"원본과 현재 시험선",sourceWidth:plan.width,sourceHeight:plan.height,legend:false,height:"short"});
        await viewer.setBase(src);
        if(!dlg.open)return;
        tools.hidden=false;
        show(0);
        viewer.focus();
    }catch(e){if(dlg.open)status.textContent=errorText(e);}
}
