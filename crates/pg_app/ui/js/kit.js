// 공통 부품 시연(개발용). 모든 부품과 이미지 보기를 가짜 자료로 보여 준다.
// 시연용 회색 영상은 이 파일이 캔버스로 그린다(ui/ 안에 그림 파일을 두지 않는다). 난수는 시드를 고정해 늘 같은 그림이다.

import { h } from "./lib/dom.js";
import { icon, iconNames } from "./lib/icons.js";
import { button, iconButton, textField, numberField, select, toggle, checkbox, radioGroup, slider, collapsible, helpTip } from "./lib/controls.js";
import { tabs } from "./lib/tabs.js";
import { dialog } from "./lib/dialog.js";
import { toast } from "./lib/toast.js";
import { progressBar } from "./lib/progress.js";
import { statusChip, chip, chipRow, STATUS } from "./lib/chips.js";
import { dataTable } from "./lib/table.js";
import { emptyState } from "./lib/empty.js";
import { dropZone } from "./lib/dropzone.js";
import { conditionBoard } from "./lib/board.js";
import { stepIndicator } from "./lib/steps.js";
import { normalize } from "./lib/store.js";
import { createViewer } from "./lib/viewer.js";
import { screenHeader, section, notice, facts } from "./lib/layout.js";
import { fmtBytes } from "./lib/format.js";

const main = document.getElementById("kit-main");
const nav = document.getElementById("kit-nav");
const navList = h("ul");
nav.appendChild(navList);

function demo(id, title, lead, ...kids) {
    navList.appendChild(h("li", {}, h("a", { href: "#" + id, text: title })));
    const sec = section({ title, lead, id }, kids);
    main.appendChild(sec);
    return sec;
}

main.appendChild(screenHeader({
    title: "공통 부품 시연",
    lead: "화면 담당이 쓰는 공통 부품을 모두 가짜 자료로 보여 줍니다. 눌러 보고 키보드(Tab, 화살표, Esc)로도 써 보세요.",
    steps: ["부품을 고른다", "눌러 보고 키보드로도 써 본다", "ui/README.md에서 쓰는 법을 본다"]
}));

// ── 단계 표시와 상태 줄 ──
{
    const s = stepIndicator({ onSelect: (id) => { toast.info("'" + id + "' 단계로 갑니다(시연)."); paint(id); } });
    const fake = {
        stage: "tuning",
        stages: [
            { id: "upload", state: "done" },
            { id: "tuning", state: "current" },
            { id: "confirm", state: "locked", reason: "표시된 이미지 3장(CD 불일치 2, 접합선 확인 필요 1)을 먼저 처리해야 합니다." },
            { id: "results", state: "locked", reason: "설정을 확정해야 열립니다(확정 전에는 수치를 가립니다)." },
            { id: "report", state: "locked", reason: "설정을 확정해야 열립니다." }
        ],
        jobs: { running: true, done: 5, total: 12 }
    };
    const n = normalize(fake);
    function paint(viewing) { s.update(n.steps, viewing); }
    paint("tuning");
    const pb = progressBar({ label: "분석 진행", size: "small" });
    pb.setMax(12);
    pb.set(5, n.jobs.text);
    const bar = h("div", { class: "app-status" },
        h("div", { class: "app-status-job" }, h("span", { class: "app-status-job-label" }, icon("clock"), h("span", { text: "분석 중" })), pb.el),
        h("p", { class: "app-status-note", text: "올린 이미지와 분석 결과는 이 PC의 메모리에만 있고, 프로그램을 끝내면 사라집니다." }));
    demo("k-steps", "단계 표시와 상태 줄", "끝난 단계(✓), 지금 단계, 아직 갈 수 없는 단계(자물쇠와 이유). 잠긴 단계를 누르면 이유가 나옵니다.",
        h("div", { class: "kit-shell-demo" }, h("div", { class: "app-steps" }, s.el), bar));
}

// ── 단추 ──
demo("k-buttons", "단추", "주 단추는 한 화면에 하나만 씁니다. 위험한 일(빼기, 끝내기)은 빨간 단추로.",
    h("div", { class: "kit-demo-row" },
        button("설정 확정", () => toast.success("눌렀습니다."), { kind: "primary" }),
        button("보통 단추", () => {}),
        button("조용한 단추", () => {}, { kind: "quiet" }),
        button("테두리 없는 단추", () => {}, { kind: "ghost" }),
        button("비교에서 빼기", () => {}, { kind: "danger" }),
        button("못 누름", () => {}, { disabled: true }),
        button("아이콘과 글자", () => {}, { icon: "upload" }),
        iconButton("trash", "지우기", () => toast.info("지우기")),
        button("작은 단추", () => {}, { size: "small" }),
        button("큰 단추", () => {}, { size: "big", kind: "primary", icon: "file" })
    ),
    h("div", { class: "kit-demo-row" }, (() => {
        const b = button("이름 보기", () => { const on = b.getAttribute("aria-pressed") !== "true"; b.setAttribute("aria-pressed", String(on)); }, { pressed: false });
        return b;
    })(), h("span", { class: "ui-muted", text: "누름 상태 단추(aria-pressed): 켜지면 ✓가 붙습니다." }))
);

// ── 입력 ──
{
    const t = textField({ label: "보고서 제목", value: "조건 A·B grain size 비교", hint: "보고서 첫 쪽 맨 위에 들어갑니다.", width: "long" });
    const n = numberField({ label: "픽셀 크기", unit: "nm/px", min: 0.01, max: 1000, value: "", hint: "장비 정보에 축척이 없을 때만 넣습니다. 예: 2.5", onChange: (v) => toast.success("픽셀 크기 " + v + " nm/px") });
    const sel = select({ label: "CASE", options: [{ value: "", label: "고르세요" }, { value: "1", label: "CASE 1 (정면 90°)" }, { value: "2", label: "CASE 2 (52° 비스듬히)" }], hint: "장비 정보가 없을 때만 묻습니다." });
    const tg = toggle({ label: "이름 보기", hint: "켜면 조정 중에도 조건·파일 이름을 보입니다. 켠 사실과 시각이 보고서에 남습니다.", onChange: (v) => toast.info(v ? "이름을 보입니다." : "이름을 가립니다.") });
    const ck = checkbox({ label: "장비가 높이를 보정했는지 모름" });
    const rg = radioGroup({
        label: "pad 유형", value: "single", options: [
            { value: "single", label: "단독 pad", desc: "접합 전 pad 하나" },
            { value: "bonded", label: "접합된 pad 한 쌍", desc: "위 pad와 아래 pad로 나눠 잽니다" }]
    });
    const errBtn = button("오류 보이기", () => n.setError("0.01~1000 사이로 넣어 주세요."), { size: "small" });
    demo("k-inputs", "입력칸·선택·켜고 끄기", "모든 입력에는 보이는 이름표가 있고, 설명은 아래 줄에 씁니다.",
        h("div", { class: "kit-grid" }, t.el, h("div", { class: "u-stack" }, n.el, errBtn), sel.el, tg.el, h("div", {}, ck.el), rg.el));
}

// ── 슬라이더 ──
{
    const out = h("p", { class: "ui-muted" });
    const s1 = slider({
        label: "경계 민감도", hint: "높이면 약한 경계까지 찾습니다. 너무 높으면 grain 안의 얼룩도 경계로 잡습니다.",
        min: 0, max: 1, step: 0.05, value: 0.6, reference: { value: 0.5, label: "합격 설정" },
        describe: (v) => (v < 0.35 ? "뚜렷한 경계만 찾습니다" : v < 0.7 ? "보통" : "약한 경계까지 찾습니다"),
        help: "Canny 경계 찾기의 두 문턱값을 정한 비율로 함께 움직입니다. 고급 칸에서 두 값을 따로 볼 수 있습니다.",
        onInput: (v) => { out.textContent = "끄는 중: " + v; },
        onChange: (v) => { out.textContent = "확정(다시 분석할 때): " + v; }
    });
    const s2 = slider({ label: "최소 grain 크기", hint: "이보다 작은 조각은 grain으로 세지 않습니다.", min: 4, max: 400, step: 1, value: 30, unit: "px²" });
    demo("k-slider", "슬라이더", "끌거나, 화살표·PageUp·Home/End로, 숫자 칸에 직접 넣어 바꿉니다. 합격 설정과 다르면 왼쪽 띠가 보라색이 됩니다.",
        h("div", { class: "kit-grid" }, s1.el, s2.el), out);
}

// ── 탭과 접는 칸 ──
{
    const t = tabs({
        label: "결과 보기",
        items: [
            { id: "sum", label: "조건 요약", content: h("p", { text: "조건 요약 표가 들어갈 자리입니다." }) },
            { id: "img", label: "이미지별", badge: "2", content: h("p", { text: "이미지별 표가 들어갈 자리입니다." }) },
            { id: "ecd", label: "ECD 분포", content: h("p", { text: "ECD 분포 그래프가 들어갈 자리입니다." }) }
        ]
    });
    const adv = collapsible({
        title: "고급", hint: "보통은 바꾸지 않습니다. 보고서에는 모든 값이 남습니다.",
        content: [
            slider({ label: "CLAHE clip limit", hint: "국소 대비를 얼마나 높일지. 높이면 어두운 grain도 잘 보입니다.", min: 0.5, max: 8, step: 0.1, value: 2 }).el,
            slider({ label: "watershed 씨앗 간격", hint: "grain을 나누는 씨앗 점 사이의 최소 거리.", min: 1, max: 40, step: 1, value: 6, unit: "px" }).el,
            toggle({ label: "쌍정 띠 남기기", checked: true, hint: "얇은 쌍정 띠의 양쪽 경계를 모두 남깁니다." }).el
        ]
    });
    demo("k-tabs", "탭과 접는 칸(고급)", "탭은 ←/→로 옮깁니다. 접는 칸은 Enter나 스페이스로 엽니다.", t.el, adv.el);
}

// ── 대화 상자 ──
demo("k-dialogs", "대화 상자", "Esc를 누르면 취소로 닫힙니다. 닫히면 누르던 단추로 초점이 돌아옵니다.",
    h("div", { class: "kit-demo-row" },
        button("확인 창", async () => {
            const ok = await dialog.confirm({ title: "설정을 확정할까요?", message: ["확정하면 조건 이름과 grain size 결과가 열립니다.", "확정한 뒤에 설정을 바꾸면 새 버전으로 기록됩니다."], okText: "확정" });
            toast.info("답: " + (ok ? "확정" : "취소"));
        }),
        button("위험 확인", async () => {
            const ok = await dialog.confirm({ title: "이 이미지를 비교에서 뺄까요?", message: "뺀 이미지도 보고서에 사유와 함께 남습니다.", okText: "빼기", danger: true });
            toast.info("답: " + ok);
        }),
        button("글 입력", async () => {
            const v = await dialog.prompt({ title: "조건 칸 이름", label: "새 이름", value: "조건 A", hint: "보고서와 Excel에 이 이름이 들어갑니다.", validate: (t) => (!t ? "이름을 넣어 주세요." : t.length > 40 ? "40자 안으로 넣어 주세요." : null) });
            toast.info(v === null ? "취소했습니다." : "새 이름: " + v);
        }),
        button("사유 고르기", async () => {
            const r = await dialog.chooseReason({
                title: "비교에서 빼기", message: "뺀 이미지는 보고서와 Excel에 값·사유·뺀 시점과 함께 남습니다.", okText: "빼기", danger: true,
                reasons: [
                    { value: "pad_fail", label: "pad 인식 실패", desc: "윤곽을 고쳐도 pad 영역을 맞출 수 없음" },
                    { value: "focus", label: "초점 불량", desc: "경계가 흐려 grain을 나눌 수 없음" },
                    { value: "scale", label: "배율 다름", desc: "다른 배율로 찍어 같은 설정이 맞지 않음" },
                    { value: "other", label: "그 밖의 사유", desc: "메모에 사유를 꼭 적습니다", needsNote: true }
                ]
            });
            toast.info(r ? "사유 " + r.reason + (r.note ? ", 메모 " + r.note : "") : "취소했습니다.");
        }),
        button("넓은 창", () => dialog.open({ title: "넓은 창(자유 내용)", size: "wide", body: [h("p", { text: "표나 그림을 넣는 넓은 창입니다." }), facts([["CASE", "CASE 1"], ["픽셀 크기", "2.50 nm/px"], ["CD", "1.20 µm"]])] })),
        button("옆 칸", () => dialog.open({ title: "도움말(옆 칸)", size: "sheet", body: h("p", { text: "머리의 [도움말]이 이 모양으로 열립니다." }) }))
    )
);

// ── 알림 ──
demo("k-toasts", "알림", "완료·알림은 잠시 뒤 사라지고, 오류는 닫을 때까지 남습니다. 마우스를 올리면 멈춥니다.",
    h("div", { class: "kit-demo-row" },
        button("완료", () => toast.success("설정을 확정했습니다.")),
        button("알림", () => toast.info("12장 분석을 시작했습니다.")),
        button("주의", () => toast.warn("CD와 맞지 않는 이미지가 2장 있습니다.", { action: { label: "보기", onClick: () => toast.info("표시된 이미지로 갑니다(시연).") } })),
        button("오류", () => toast.error("파일을 읽지 못했습니다: TIFF가 아닙니다(die3.tif)."))
    )
);

// ── 진행 막대 ──
{
    const p1 = progressBar({ label: "분석 진행", max: 12, value: 0 });
    const p2 = progressBar({ label: "준비" });
    let n = 0;
    const run = button("12장 분석 흉내", () => {
        n = 0;
        run.disabled = true;
        const t = setInterval(() => {
            n += 1;
            p1.set(n, "12장 중 " + n + "장 분석 끝");
            if (n >= 12) { clearInterval(t); run.disabled = false; toast.success("12장 분석을 마쳤습니다."); }
        }, 250);
    });
    p1.set(0, "12장 중 0장 분석 끝");
    demo("k-progress", "진행 막대", "값을 알면 채움, 모르면 줄무늬가 오갑니다.", p1.el, p2.el, h("div", { class: "kit-demo-row" }, run));
}

// ── 상태 칩 ──
demo("k-chips", "상태 칩", "아이콘·글자·선 모양이 종류마다 달라 색을 구분하지 못해도 읽힙니다. 마우스를 올리면 설명이 나옵니다.",
    h("div", { class: "kit-demo-row" }, Object.keys(STATUS).map((k) => statusChip(k))),
    h("div", { class: "kit-demo-row" }, statusChip("bond_confirm", { detail: "한쪽만 찾음" }), chip("CASE 1", "info"), chip("위 pad", "plain"), chip("합격 설정", "strong", "check"), chip("잠정", "warn"))
);

// ── 표 ──
{
    const rows = [
        { id: "a", no: 3, name: "조건B/die2.tif", flags: ["cd_mismatch"], px: 2.5, size: 12582912 },
        { id: "b", no: 1, name: "조건A/die1.tif", flags: [], px: 2.5, size: 12582950 },
        { id: "c", no: 2, name: "조건A/하위/die10.tif", flags: ["bond_confirm", "manual_edit"], px: 2.62, size: 12583100 },
        { id: "d", no: 4, name: "조건B/die11.tif", flags: ["excluded"], px: null, size: 99 }
    ];
    const pick = h("p", { class: "ui-muted", text: "줄을 누르거나 Enter로 고릅니다." });
    const t = dataTable({
        caption: "이미지 목록(시연)",
        columns: [
            { key: "no", label: "번호", numeric: true, width: "narrow" },
            { key: "name", label: "파일 이름" },
            { key: "flags", label: "표시", sortable: false, render: (r) => (r.flags.length ? chipRow(r.flags.map((f) => statusChip(f))) : "—") },
            { key: "px", label: "픽셀 크기 (nm/px)", numeric: true, format: (v) => v.toFixed(2) },
            { key: "size", label: "파일 크기", numeric: true, format: (v) => fmtBytes(v) }
        ],
        rows, rowKey: (r) => r.id, sort: { key: "no", dir: "asc" },
        onRowClick: (r) => { pick.textContent = "고른 줄: " + r.name; }
    });
    demo("k-table", "표", "머리 칸을 눌러 정렬합니다(다시 누르면 반대로). 숫자는 오른쪽 정렬, 빈 값(—)은 늘 맨 뒤.", t.el, pick,
        dataTable({ columns: [{ key: "a", label: "빈 표" }], rows: [], empty: "아직 분석한 이미지가 없습니다." }).el);
}

// ── 빈 상태·안내 상자·도움말 풍선 ──
demo("k-empty", "빈 상태·안내 상자·도움말 풍선", "빈 화면에는 왜 비었는지와 다음에 할 일을 함께 씁니다.",
    h("div", { class: "kit-grid" },
        emptyState({ icon: "upload", title: "아직 올린 이미지가 없습니다", body: "TIFF 파일이나 조건 폴더를 끌어 놓으세요.", actions: [button("파일 고르기", () => {}, { kind: "primary" })], compact: true }),
        emptyState({ icon: "error", tone: "error", title: "분석하지 못했습니다", body: "이미지 3번: pad를 찾지 못했습니다.", compact: true })
    ),
    notice({ tone: "info", title: "수치는 설정을 확정한 뒤에 열립니다", body: "조정하는 동안에는 grain size 수치와 조건·파일 이름을 가립니다. 결과를 보고 설정을 고르는 일을 막기 위해서입니다." }),
    notice({ tone: "warn", title: "다른 CASE의 이미지가 섞였습니다", body: "CASE 1 8장, CASE 2 2장. 비교는 같은 CASE끼리만 합니다.", actions: [button("CASE별로 보기", () => {}, { size: "small" })] }),
    notice({ tone: "error", title: "접합선을 찾지 못한 이미지가 있습니다", body: "선을 끌어 지정하거나 비교에서 빼야 설정을 확정할 수 있습니다." }),
    notice({ tone: "ok", title: "표시된 이미지를 모두 처리했습니다", body: "이제 설정을 확정할 수 있습니다." }),
    h("p", {}, h("span", { text: "경계 민감도 " }), helpTip("높이면 약한 경계까지 찾습니다. 너무 높으면 grain 안의 얼룩도 경계가 됩니다.", "경계 민감도"), h("span", { class: "ui-muted", text: "  ← ? 를 누르면 설명이 뜹니다. Esc나 바깥을 누르면 닫힙니다." }))
);

// ── 끌어다 놓는 영역 ──
{
    const out = h("pre", { class: "kit-log", text: "(아직 받은 것이 없습니다)" });
    const dz = dropZone({
        onFiles: ({ files, skipped, truncated }) => {
            out.textContent = "받은 TIFF " + files.length + "개" + (truncated ? " (상한에서 자름)" : "") + "\n" +
                files.map((f) => "  " + f.path + "  (" + fmtBytes(f.file.size) + ")").join("\n") +
                (skipped.length ? "\n받지 않은 파일 " + skipped.length + "개:\n" + skipped.map((p) => "  " + p).join("\n") : "");
        }
    });
    demo("k-drop", "끌어다 놓는 영역", "파일이나 폴더를 끌어 놓거나 단추로 고릅니다. 폴더는 하위 폴더까지 읽어 상대 경로를 얻습니다(이름은 글자로만 보입니다).", dz.el, out);
}

// ── 조건 칸 ──
{
    let buckets = [
        { id: "none", title: "아직 안 묶음", fixed: true, note: "조건 칸으로 옮겨 주세요." },
        { id: "A", title: "조건 A" },
        { id: "B", title: "조건 B (기준 후보)" }
    ];
    let items = [
        { id: "1", bucket: "none", title: "die1.tif", sub: "lot7/die1.tif", chips: [statusChip("case_needed")] },
        { id: "2", bucket: "none", title: "die2.tif", sub: "lot7/die2.tif" },
        { id: "3", bucket: "A", title: "die3.tif", sub: "A/die3.tif" },
        { id: "4", bucket: "A", title: "die4.tif", sub: "A/하위/die4.tif", chips: [statusChip("duplicate")] },
        { id: "5", bucket: "B", title: "die5.tif", sub: "B/die5.tif" }
    ];
    let nextId = 1;
    const board = conditionBoard({
        buckets, items, label: "조건 칸(시연)",
        onMove(ids, to) {
            items = items.map((it) => (ids.includes(it.id) ? Object.assign({}, it, { bucket: to }) : it));
            board.update(buckets, items);
        },
        async onRename(id) {
            const b = buckets.find((x) => x.id === id);
            const v = await dialog.prompt({ title: "조건 칸 이름 바꾸기", label: "새 이름", value: b.title });
            if (v) { buckets = buckets.map((x) => (x.id === id ? Object.assign({}, x, { title: v }) : x)); board.update(buckets, items); }
        },
        async onRemove(id) {
            const b = buckets.find((x) => x.id === id);
            if (!(await dialog.confirm({ title: "'" + b.title + "' 칸을 지울까요?", message: "안의 이미지는 '아직 안 묶음'으로 갑니다.", okText: "지우기", danger: true }))) return;
            buckets = buckets.filter((x) => x.id !== id);
            items = items.map((it) => (it.bucket === id ? Object.assign({}, it, { bucket: "none" }) : it));
            board.update(buckets, items);
        },
        async onAdd() {
            const v = await dialog.prompt({ title: "새 조건 칸", label: "조건 이름", placeholder: "예: 어닐 300°C 30분" });
            if (v) { buckets = buckets.concat([{ id: "n" + nextId++, title: v }]); board.update(buckets, items); }
        }
    });
    demo("k-board", "조건 칸", "카드를 다른 칸으로 끌어 옮깁니다. 키보드: 카드에서 Enter(옮길 칸 목록), 스페이스(고르기), Alt+←/→(옆 칸으로). 여러 장을 고르면 함께 옮겨집니다.", board.el);
}

// ── 아이콘 ──
demo("k-icons", "아이콘", "아이콘은 늘 글자와 함께 씁니다. 그림 파일이 아닌 선 그림(SVG)이라 외부 자원이 없습니다.",
    h("div", { class: "kit-icons" }, iconNames().map((n) => h("span", { class: "kit-icon" }, icon(n), h("span", { text: n })))));

// ── 이미지 보기 ──
{
    const log = h("pre", { class: "kit-log", "aria-label": "이벤트 기록" });
    const state = h("pre", { class: "kit-log", "aria-label": "지금 값" });
    const lines = [];
    function addLog(t) {
        lines.unshift(t);
        lines.length = Math.min(lines.length, 12);
        log.textContent = lines.join("\n");
    }
    const host = h("div");
    const modeGroup = radioGroup({
        label: "해 볼 것", inline: true, value: "outline",
        options: [
            { value: "view", label: "보기만" },
            { value: "outline", label: "윤곽 고치기" },
            { value: "bond", label: "접합선 고치기" },
            { value: "count", label: "수동 세기" }
        ],
        onChange: (v) => setMode(v)
    });
    const sizeSel = select({
        label: "시연 영상", value: "full",
        options: [{ value: "full", label: "3072 x 2048 (원본 크기)" }, { value: "half", label: "서버가 반으로 줄인 영상(ratio 0.5)" }],
        onChange: () => loadImages()
    });
    const kbd = h("ul", { class: "kit-kbd-list" },
        ["휠 / + - : 확대·축소, 0 : 맞춤, 1 : 100%", "빈 곳 끌기 : 화면 옮기기", "스페이스(누르고 있기) : 겹침 숨기기", "꼭짓점 끌기, 변 두 번 누르기 : 꼭짓점 넣기",
            "꼭짓점 고르고 Delete : 지우기, I : 다음 변에 넣기", "Tab으로 손잡이 고르고 화살표 : 1픽셀(Shift 10픽셀)", "Ctrl+Z / Ctrl+Y : 되돌리기 / 다시 하기",
            "수동 세기: 주황 선 위를 눌러 표식, 표식을 누르면 지움, N / P : 다음·앞 구간"].map((t) => h("li", { text: t })));
    const side = h("div", { class: "kit-viewer-side" }, modeGroup.el, sizeSel.el, h("h4", { text: "조작" }), kbd, h("h4", { text: "지금 값" }), state, h("h4", { text: "이벤트" }), log);
    demo("k-viewer", "이미지 보기", "합성 영상(캔버스로 그린 grain 무늬, 3072 x 2048)에 경계 겹침·pad 윤곽·접합선 후보·시험선을 얹었습니다. 좌표는 원본 화소입니다.",
        h("div", { class: "kit-viewer-layout" }, host, side));

    const viewer = createViewer(host, { label: "합성 Cu pad 영상", height: "tall" });
    const geo = padGeometry();
    let mode = "outline";

    function showState() {
        const ol = viewer.getOutline();
        const b = viewer.getBond();
        const m = viewer.getMarks();
        state.textContent = "윤곽 꼭짓점 " + (ol ? ol.length : 0) + "개\n" + (ol ? ol.map((p, i) => "  " + (i + 1) + ": " + p.x.toFixed(1) + ", " + p.y.toFixed(1)).join("\n") : "") +
            "\n접합선 " + (b ? "y0 " + b.y0.toFixed(2) + ", 기울기 " + b.slope.toFixed(5) + ", " + b.state : "없음") +
            "\n표식 " + (m ? m.length + "개" : "없음");
    }

    function setMode(m) {
        mode = m;
        viewer.setOutline({
            points: geo.outline, auto: geo.autoOutline, editable: m === "outline",
            onChange: () => showState(),
            onCommit: (pts) => { addLog("윤곽 onCommit: 꼭짓점 " + pts.length + "개"); showState(); }
        });
        viewer.setBond(m === "count" ? null : {
            y0: geo.bond.y0, slope: geo.bond.slope, x0: geo.bond.x0, x1: geo.bond.x1, state: "candidate", editable: m === "bond",
            onChange: () => showState(),
            onCommit: (v) => { addLog("접합선 onCommit: " + v.state + " y0=" + v.y0); showState(); },
            onAccept: () => { addLog("접합선 수락"); toast.success("접합선 후보를 수락했습니다(시연)."); }
        });
        viewer.setTestLines(m === "count" ? null : geo.tests);
        viewer.setMarkers(m === "view" ? [{ x1: geo.cd.x1, y1: geo.cd.y, x2: geo.cd.x2, y2: geo.cd.y, label: "CD 폭을 잰 곳", legend: "CD 폭을 잰 곳" }] : null);
        viewer.setLayer("boundary", { visible: m !== "count" }); // 수동 세기 중에는 자동 경계를 가린다
        viewer.setCount(m === "count" ? {
            dir: "h", pos: geo.countLine.pos, runs: geo.countLine.runs, marks: [], follow: true, followZoom: 3,
            onChange: () => showState(),
            onCommit: (marks) => { addLog("표식 onCommit: " + marks.length + "개"); showState(); }
        } : null);
        if (m !== "count") viewer.fit();
        showState();
        addLog("모드: " + m);
    }

    let made = null;
    async function loadImages() {
        if (!made) {
            viewer.say("합성 영상을 만드는 중입니다…");
            await new Promise((r) => setTimeout(r, 30));
            const t0 = performance.now();
            made = makeSynthetic(geo);
            addLog("합성 영상 " + geo.W + "x" + geo.H + " 만듦: " + Math.round(performance.now() - t0) + " ms");
        }
        const half = sizeSel.get() === "half";
        const base = half ? await scaleCanvas(made.base, 0.5, "image/jpeg") : await toBlob(made.base, "image/jpeg");
        const bnd = half ? await scaleCanvas(made.boundary, 0.5, "image/png") : await toBlob(made.boundary, "image/png");
        viewer.setSize(geo.W, geo.H);
        await viewer.setBase(base, { ratio: half ? 0.5 : 1 });
        await viewer.addLayer("boundary", { src: bnd, label: "grain 경계", kind: "boundary", ratio: half ? 0.5 : 1 });
        viewer.say(half ? "줄인 영상(ratio 0.5)을 원본 좌표에 맞춰 보입니다. 좌표는 그대로 원본 화소입니다." : "원본 크기 영상입니다.");
        setMode(mode);
    }
    loadImages().catch((e) => { toast.error("시연 영상을 만들지 못했습니다: " + e.message); });
}

window.__kitReady = true;

// ── 합성 영상 ──

function mulberry32(seed) {
    let a = seed >>> 0;
    return function () {
        a = (a + 0x6d2b79f5) >>> 0;
        let t = a;
        t = Math.imul(t ^ (t >>> 15), t | 1);
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
}

/** 접합된 pad 한 쌍의 모양(원본 화소 좌표). */
function padGeometry() {
    const W = 3072;
    const H = 2048;
    const top = 260;
    const bondMid = 1030;
    const bottom = 1800;
    const slope = 0.004;
    const bondY = (x) => bondMid + slope * (x - W / 2);
    // 위 pad: 위로 갈수록 좁다. 아래 pad: 아래로 갈수록 좁다.
    const upL = (y) => 980 + ((900 - 980) * (y - top)) / (bondMid - top);
    const upR = (y) => 2090 + ((2170 - 2090) * (y - top)) / (bondMid - top);
    const loL = (y) => 880 + ((960 - 880) * (y - bondMid)) / (bottom - bondMid);
    const loR = (y) => 2190 + ((2110 - 2190) * (y - bondMid)) / (bottom - bondMid);
    const outline = [
        { x: 980, y: top }, { x: 2090, y: top }, { x: 2170, y: bondY(2170) }, { x: 2190, y: bondY(2190) },
        { x: 2110, y: bottom }, { x: 960, y: bottom }, { x: 880, y: bondY(880) }, { x: 900, y: bondY(900) }
    ].map((p) => ({ x: p.x, y: Math.round(p.y * 100) / 100 }));
    // 자동 윤곽은 일부러 오른쪽 아래를 25픽셀 밖으로 잡았다(고쳐 볼 거리).
    const autoOutline = outline.map((p, i) => (i === 4 ? { x: p.x + 25, y: p.y } : p));
    const tests = [];
    for (const y of [420, 620, 820]) tests.push({ dir: "h", pos: y, runs: [[upL(y + 0.5), upR(y + 0.5)]] });
    for (const y of [1220, 1420, 1620]) tests.push({ dir: "h", pos: y, runs: [[loL(y + 0.5), loR(y + 0.5)]] });
    for (const x of [1250, 1530, 1810]) tests.push({ dir: "v", pos: x, runs: [[top, bondY(x + 0.5)], [bondY(x + 0.5), bottom]] });
    return {
        W, H, top, bottom, bondY, upL, upR, loL, loR, outline, autoOutline, tests,
        bond: { y0: bondMid - (slope * W) / 2, slope, x0: 700, x1: 2370 },
        countLine: { pos: 620, runs: [[upL(620.5), upR(620.5)]] },
        cd: { y: 1500, x1: loL(1500), x2: loR(1500) }
    };
}

/** 합성 영상: grain(무늬 지도) + 잡음 + 커튼 줄무늬 + 절연막의 접합선. 경계 겹침도 함께 만든다. */
function makeSynthetic(g) {
    const { W, H } = g;
    const rnd = mulberry32(20261127);
    const cell = 56;
    const gx = Math.ceil(W / cell) + 1;
    const gy = Math.ceil(H / cell) + 1;
    const sx = new Float32Array(gx * gy);
    const sy = new Float32Array(gx * gy);
    const sv = new Uint8Array(gx * gy);
    for (let j = 0; j < gy; j++) {
        for (let i = 0; i < gx; i++) {
            const k = j * gx + i;
            sx[k] = (i + 0.15 + 0.7 * rnd()) * cell;
            sy[k] = (j + 0.15 + 0.7 * rnd()) * cell * 0.82; // 세로로 조금 납작한 grain
            sv[k] = 80 + Math.floor(rnd() * 140);
        }
    }
    const cellY = cell * 0.82;
    const gyy = Math.ceil(H / cellY) + 1;
    const label = new Int32Array(W * H);
    const base = document.createElement("canvas");
    base.width = W;
    base.height = H;
    const bctx = base.getContext("2d");
    const img = bctx.createImageData(W, H);
    const d = img.data;
    const stripe = new Float32Array(W);
    for (let x = 0; x < W; x++) stripe[x] = 5 * Math.sin(x * 0.21) + 3 * Math.sin(x * 0.047 + 1.3) + (rnd() - 0.5) * 3;
    for (let y = 0; y < H; y++) {
        const by = g.bondY(W / 2);
        const upper = y >= g.top && y < by;
        const lower = y >= by && y < g.bottom;
        const xl = upper ? g.upL(y + 0.5) : lower ? g.loL(y + 0.5) : 0;
        const xr = upper ? g.upR(y + 0.5) : lower ? g.loR(y + 0.5) : -1;
        const cj = Math.floor(y / cellY);
        for (let x = 0; x < W; x++) {
            const idx = y * W + x;
            let v;
            const n = (rnd() + rnd() - 1) * 14;
            if (x + 0.5 >= xl && x + 0.5 <= xr) {
                const ci = Math.floor(x / cell);
                let best = 1e18;
                let bk = 0;
                for (let dj = -1; dj <= 1; dj++) {
                    const jj = cj + dj;
                    if (jj < 0 || jj >= gyy || jj >= gy) continue;
                    for (let di = -1; di <= 1; di++) {
                        const ii = ci + di;
                        if (ii < 0 || ii >= gx) continue;
                        const k = jj * gx + ii;
                        const ddx = x - sx[k];
                        const ddy = y - sy[k];
                        const dd = ddx * ddx + ddy * ddy * 1.15;
                        if (dd < best) { best = dd; bk = k; }
                    }
                }
                label[idx] = bk + 1;
                v = sv[bk] + n + stripe[x];
                // barrier: 옆벽 바로 안쪽 5픽셀은 어둡게
                if (x + 0.5 - xl < 5 || xr - (x + 0.5) < 5) v = 38 + n * 0.5;
            } else {
                label[idx] = 0;
                v = 58 + n * 0.8 + stripe[x] * 0.4;
                // 절연막의 접합선: 가는 밝은 줄
                if (Math.abs(y + 0.5 - g.bondY(x + 0.5)) < 1.2 && y > g.top && y < g.bottom) v = 104 + n * 0.5;
                // 위 pad 위의 보호층
                if (y < g.top && y > g.top - 90) v = 120 + n * 0.6;
            }
            const c = v < 0 ? 0 : v > 255 ? 255 : v | 0;
            const p = idx * 4;
            d[p] = c; d[p + 1] = c; d[p + 2] = c; d[p + 3] = 255;
        }
    }
    bctx.putImageData(img, 0, 0);
    const bnd = document.createElement("canvas");
    bnd.width = W;
    bnd.height = H;
    const kctx = bnd.getContext("2d");
    const bimg = kctx.createImageData(W, H);
    const e = bimg.data;
    for (let y = 0; y < H - 1; y++) {
        for (let x = 0; x < W - 1; x++) {
            const idx = y * W + x;
            const a = label[idx];
            if (!a) continue;
            const r = label[idx + 1];
            const b = label[idx + W];
            if ((r && r !== a) || (b && b !== a)) {
                const p = idx * 4;
                e[p] = 255; e[p + 1] = 216; e[p + 2] = 77; e[p + 3] = 255;
            }
        }
    }
    kctx.putImageData(bimg, 0, 0);
    return { base, boundary: bnd };
}

function toBlob(canvas, type) {
    return new Promise((res, rej) => canvas.toBlob((b) => (b ? res(b) : rej(new Error("그림을 만들지 못했습니다."))), type, 0.92));
}

async function scaleCanvas(src, f, type) {
    const c = document.createElement("canvas");
    c.width = Math.round(src.width * f);
    c.height = Math.round(src.height * f);
    const ctx = c.getContext("2d");
    ctx.imageSmoothingEnabled = type !== "image/png"; // 경계 겹침은 줄여도 색이 섞이지 않게
    ctx.drawImage(src, 0, 0, c.width, c.height);
    return toBlob(c, type);
}

