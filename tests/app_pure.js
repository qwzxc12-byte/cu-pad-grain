// src/app.js의 순수 함수(PG 묶음) 점검. tests/app_js.rs가 node로 돌린다(node가 없으면 건너뛴다).
// 사용법: node tests/app_pure.js <src/app.js 경로>
"use strict";

const assert = require("assert");
const path = require("path");

const PG = require(path.resolve(process.argv[2] || path.join(__dirname, "..", "src", "app.js")));

let passed = 0;
function test(name, fn) {
    try {
        fn();
        passed++;
    } catch (e) {
        console.error("실패: " + name);
        console.error(e && e.stack ? e.stack : e);
        process.exitCode = 1;
    }
}

function sampleReport(transcribe) {
    return {
        file: { name: "a.tif", size: 10, synthetic: false },
        tiff: { structure_line: "TIFF(II) 1쪽" },
        databar: { meta_height: 140, pixel: null, agree: null },
        decode: { ok: true },
        facts: { case: { code: "case1", label: "CASE 1(정면 90° 관찰)" } },
        transcribe_lines: transcribe
    };
}

const CD_FOUND = { label: "CD", required: true, requirement: "필수", wanted: "[User] UserText", status: "found", copy: "[User] UserText=SAMPLE synthetic CD=512.3nm", source: { label: "FEI_HELIOS(34682) [User] UserText · 5번째 줄" }, note: null, kind: "cd" };
const CD_MISSING = { label: "CD", required: true, requirement: "필수", wanted: "CD", status: "missing", copy: null, source: null, note: "아직 찾지 못함", kind: "cd" };
const STAGE = { label: "스테이지 기울기", required: true, requirement: "필수", wanted: "[Stage] StageT", status: "found", copy: "[Stage] StageT=0.907571211037051", source: null, note: null, kind: "line" };
const REC = { label: "가로 화소 수", required: false, requirement: "권장", wanted: "[Image] ResolutionX", status: "found", copy: "[Image] ResolutionX=3072", source: null, note: null, kind: "line" };
const TA_MISSING = { label: "스테이지 기울기(빔 구역)", required: true, requirement: "필수", wanted: "[IBeam] StageTa", status: "missing", copy: null, source: null, note: "빔 구역([IBeam])에는 없음 · 다른 구역에서 찾음: [Stage]", kind: "line" };

function numberedLines(text) {
    return text.split("\n").filter(function (l) { return /^\d+\. /.test(l); });
}

test("CD 줄이 목록 맨 앞이고 복사 글의 첫 번호 줄이다", function () {
    const report = sampleReport([CD_FOUND, STAGE, REC]);
    const lines = PG.initialLines(report);
    assert.strictEqual(lines[0].kind, "cd");
    assert.strictEqual(lines[0].req, "필수");
    const text = PG.buildCopyText({ report: report, name: "a.tif" }, lines, {});
    const first = numberedLines(text)[0];
    assert.strictEqual(first, "1. [User] UserText=SAMPLE synthetic CD=512.3nm");
    // 필수 줄이 권장 줄보다 앞에 온다.
    const reqIdx = lines.findIndex(function (l) { return l.copy === STAGE.copy; });
    const recIdx = lines.findIndex(function (l) { return l.copy === REC.copy; });
    assert.ok(reqIdx < recIdx);
    // 권장 줄도 기본으로 복사에 들어간다.
    assert.ok(text.indexOf("[Image] ResolutionX=3072") >= 0);
});

test("값이 빈 줄은 '(빈 값)'을 단 채 찾은 줄로 남는다", function () {
    const empty = { label: "기울기 보정 켜짐 여부", required: true, requirement: "필수", wanted: "[IBeam] TiltCorrectionIsOn", status: "found", copy: "[IBeam] TiltCorrectionIsOn= (빈 값)", empty: true, source: null, note: null, kind: "line" };
    const lines = PG.initialLines(sampleReport([CD_FOUND, empty, STAGE]));
    const line = lines.filter(function (l) { return l.copy === empty.copy; })[0];
    assert.ok(line, "빈 값 줄이 목록에 있어야 한다");
    assert.strictEqual(line.missing, false);
    assert.strictEqual(line.empty, true);
    const stage = lines.filter(function (l) { return l.copy === STAGE.copy; })[0];
    assert.strictEqual(stage.empty, false);
    const text = PG.buildCopyText({ report: sampleReport([]), name: "a.tif" }, lines, {});
    assert.ok(text.indexOf("[IBeam] TiltCorrectionIsOn= (빈 값)") >= 0, text);
});

test("FEI 장비 정보 상태를 태그 상태로 가른다", function () {
    const ini = { tag: 34682, kind_code: "ini" };
    assert.strictEqual(PG.feiStatus({ meta_blocks: [ini], fei_tags: [{ tag: 34680, state: "base64_xml" }, { tag: 34682, state: "ini" }] }), "ini");
    assert.strictEqual(PG.feiStatus({ meta_blocks: [], fei_tags: [] }), "missing");
    assert.strictEqual(PG.feiStatus({ meta_blocks: [], fei_tags: [{ tag: 34682, state: "empty" }] }), "empty");
    assert.strictEqual(PG.feiStatus({ meta_blocks: [{ tag: 34680, kind_code: "base64_xml" }], fei_tags: [{ tag: 34680, state: "base64_xml" }] }), "base64");
    assert.strictEqual(PG.feiStatus({ meta_blocks: [{ tag: 34682, kind_code: "text" }], fei_tags: [{ tag: 34682, state: "other" }] }), "other");
    // fei_tags가 없는 옛 보고.
    assert.strictEqual(PG.feiStatus({ meta_blocks: [ini] }), "ini");
    assert.strictEqual(PG.feiStatus({ meta_blocks: [] }), "missing");
    assert.ok(/라디안\(공개된 실제 전자빔 TIFF로 확인, 이온빔은 잠정\)/.test(PG.UNIT_NOTE));
    assert.strictEqual(PG.breakXmlTags("<?xml?><a><b>1</b></a>"), "<?xml?>\n<a>\n<b>1</b>\n</a>");
    assert.strictEqual(PG.breakXmlTags("a > < b"), "a > < b");
});

test("CD 후보가 없으면 '아직 찾지 못함' 자리가 첫 줄이다", function () {
    const report = sampleReport([CD_MISSING, STAGE]);
    const lines = PG.initialLines(report);
    assert.strictEqual(lines[0].kind, "cd");
    assert.strictEqual(lines[0].cdState, "pending");
    const text = PG.buildCopyText({ report: report, name: "a.tif" }, lines, {});
    assert.strictEqual(numberedLines(text)[0], "1. " + PG.CD_PENDING_COPY);
});

test("서버가 CD 줄을 주지 않아도 CD 자리는 남는다", function () {
    const lines = PG.initialLines(sampleReport([STAGE]));
    assert.strictEqual(lines[0].kind, "cd");
    assert.strictEqual(lines[0].copy, PG.CD_PENDING_COPY);
});

test("CD 찾기에서 고른 줄과 '찾지 못함'이 CD 자리를 바꾼다", function () {
    const report = sampleReport([CD_FOUND, Object.assign({}, CD_FOUND, { copy: "[Annot] MeasuredCD=512nm" }), STAGE]);
    let lines = PG.initialLines(report);
    assert.strictEqual(lines.filter(function (l) { return l.kind === "cd"; }).length, 2);
    lines = PG.setCdSlot(lines, "[User] UserTextUnicode(풀어 쓴 글)=CD=1", "picked", "CD 숫자 찾기에서 고름");
    const cd = lines.filter(function (l) { return l.kind === "cd"; });
    assert.strictEqual(cd.length, 1);
    assert.strictEqual(lines[0].copy, "[User] UserTextUnicode(풀어 쓴 글)=CD=1");
    assert.strictEqual(lines[0].checked, true);
    lines = PG.setCdSlot(lines, PG.CD_NOT_FOUND_COPY, "notfound");
    const text = PG.buildCopyText({ report: report, name: "a.tif" }, lines, {});
    assert.strictEqual(numberedLines(text)[0], "1. CD: 찾지 못함");
});

test("CD 줄을 모두 빼면 복사 글에 'CD: 찾지 못함'이 따로 들어간다", function () {
    const report = sampleReport([CD_FOUND, STAGE]);
    const lines = PG.initialLines(report);
    lines[0].checked = false;
    const text = PG.buildCopyText({ report: report, name: "a.tif" }, lines, {});
    assert.ok(text.indexOf("[CD] CD: 찾지 못함") >= 0, text);
});

test("빔 구역 밖 안내가 '없음' 대신 보인다", function () {
    const lines = PG.initialLines(sampleReport([CD_FOUND, TA_MISSING]));
    const ta = lines.find(function (l) { return l.wanted === "[IBeam] StageTa"; });
    assert.strictEqual(ta.copy, "[IBeam] StageTa → 빔 구역([IBeam])에는 없음 · 다른 구역에서 찾음: [Stage]");
    assert.ok(ta.missing);
});

test("잘린 파일의 데이터 바 줄은 '확인 불가'라고 적는다", function () {
    const whole = PG.initialLines(sampleReport([CD_FOUND]));
    const bar = function (lines) { return lines.find(function (l) { return l.label === "데이터 바(추정)"; }).copy; };
    assert.strictEqual(bar(whole), "데이터 바: 장비 정보 140행 · 화소로 못 찾음");
    const report = sampleReport([CD_FOUND]);
    report.decode = { ok: true, truncated_rows: 98 };
    assert.strictEqual(bar(PG.initialLines(report)), "데이터 바: 장비 정보 140행 · 화소는 파일이 잘려 확인 불가");
});

test("복사 글에 사용자가 아는 CASE와 프로그램 판정이 나란히 들어간다", function () {
    const report = sampleReport([CD_FOUND]);
    const lines = PG.initialLines(report);
    const text = PG.buildCopyText({ report: report, name: "a.tif" }, lines, { userCase: "case2" }, { remaining: 3 });
    const rows = text.split("\n");
    assert.strictEqual(rows[1], "[사용자가 아는 CASE] CASE 2(52° 비스듬히 관찰, 스테이지 0°)");
    assert.strictEqual(rows[2], "[프로그램 잠정 판정] CASE 1(정면 90° 관찰) · 잠정");
    assert.strictEqual(rows[rows.length - 1], "[회사에서 확인해 올 것] 3문항 남음");
    const none = PG.buildCopyText({ report: report, name: "a.tif" }, lines, {});
    assert.ok(none.indexOf("[사용자가 아는 CASE] 아직 고르지 않음") >= 0);
    assert.ok(PG.caseDiffers("case2", "case1"));
    assert.ok(PG.caseDiffers("case1", "undetermined"));
    assert.ok(!PG.caseDiffers("case1", "case1"));
    assert.ok(!PG.caseDiffers("unknown", "case1"));
    assert.ok(!PG.caseDiffers("", "case1"));
});

test("다시 불러온 파일의 상태 줄은 성공과 실패를 나눠 센다", function () {
    const all = PG.preloadStatus(5, 5);
    assert.strictEqual(all.text, "이미 연 파일 5개를 다시 불러왔습니다. 이 가운데 5개는 읽지 못했습니다 — 아래 카드에서 까닭을 확인하세요.");
    assert.strictEqual(all.error, true);
    const some = PG.preloadStatus(3, 1);
    assert.ok(some.text.indexOf("이 가운데 1개는 읽지 못했습니다") >= 0);
    assert.strictEqual(some.error, true);
    const ok = PG.preloadStatus(2, 0);
    assert.strictEqual(ok.text, "이미 연 파일 2개를 다시 불러왔습니다.");
    assert.strictEqual(ok.error, false);
    assert.ok(ok.text.indexOf("끌어 놓은") < 0);
});

test("점검표 남은 문항 수를 센다", function () {
    assert.strictEqual(PG.countRemaining({}), 8);
    assert.strictEqual(PG.countRemaining({ exe: "예", browser: "예", case1: true, case2: true, preview: true, cdHeight: "가운데", cdPad: "위 pad", tilt1: "52", tilt2: "0" }), 0);
    assert.strictEqual(PG.countRemaining({ exe: "예", browser: "예", case1: true, case2: true, preview: true, cdHeight: " ", cdPad: "위 pad", tilt1: "52", tilt2: "" }), 2);
    assert.strictEqual(PG.remainingLine(0), "[회사에서 확인해 올 것] 모두 답함");
});

test("폴더로 보이는 항목을 가린다", function () {
    assert.ok(PG.looksLikeFolder({ name: "측정 자료", size: 0, type: "" }));
    assert.ok(!PG.looksLikeFolder({ name: "a.tif", size: 0, type: "" }));
    assert.ok(!PG.looksLikeFolder({ name: "a", size: 10, type: "" }));
    assert.ok(!PG.looksLikeFolder({ name: "a", size: 0, type: "image/tiff" }));
    assert.strictEqual(PG.sessionKey("a.tif", 10), "pg-answers:a.tif:10");
});

if (!process.exitCode) console.log("app.js 순수 함수 시험 " + passed + "개 통과");
