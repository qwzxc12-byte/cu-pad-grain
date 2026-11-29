// 상태 칩: 이미지에 붙는 표시. 종류마다 아이콘 + 글자 + 선 모양이 달라 색을 못 봐도 구분된다.
//
// statusChip("cd_mismatch")                     -> [자] CD 불일치
// statusChip("bond_confirm", { detail: "한쪽만 찾음" })
// chip("CASE 1", "info")                        -> 일반 꼬리표
//
// 서버가 쓰는 표시 이름(API.md)이 다르면 ALIASES에 이어 준다.

import { h } from "./dom.js";
import { icon } from "./icons.js";

/** 표시 종류. tone: warn(확인 필요) | error(못 찾음) | info(알림) | edit(사람이 고침) | muted(제외) | ok */
export const STATUS = {
    cd_mismatch: { label: "CD 불일치", icon: "ruler", tone: "warn", desc: "자동으로 찾은 pad 폭이 TIFF의 CD와 많이 다릅니다. 윤곽을 확인해 주세요." },
    bond_confirm: { label: "접합선 확인 필요", icon: "bond", tone: "warn", desc: "접합선 후보가 있지만 확실하지 않습니다. 맞으면 수락하고, 아니면 끌어 맞춰 주세요." },
    bond_missing: { label: "접합선 없음", icon: "bond", tone: "error", desc: "접합선을 찾지 못했습니다. 선을 끌어 지정하거나 비교에서 빼 주세요." },
    type_confirm: { label: "유형 확인 필요", icon: "type", tone: "warn", desc: "단독 pad인지 접합된 pad 한 쌍인지 확실하지 않습니다. 골라 주세요." },
    outline_confirm: { label: "윤곽 확인 필요", icon: "outline", tone: "warn", desc: "pad 윤곽이 확실하지 않습니다. 꼭짓점을 끌어 맞추거나 그대로 써도 되는지 확인해 주세요." },
    scale_diff: { label: "배율 다름", icon: "scale", tone: "info", desc: "픽셀 크기가 합격 설정이나 같은 묶음의 다른 이미지와 5% 넘게 다릅니다." },
    manual_edit: { label: "수동 수정", icon: "edit", tone: "edit", desc: "사람이 pad 윤곽이나 접합선을 고쳤습니다. 보고서에 표시됩니다." },
    excluded: { label: "제외", icon: "ban", tone: "muted", desc: "비교에서 뺀 이미지입니다. 보고서에는 사유와 함께 남습니다." },
    case_needed: { label: "CASE 입력 필요", icon: "info", tone: "warn", desc: "장비 정보로 CASE를 정하지 못했습니다. CASE를 골라 주세요." },
    scale_needed: { label: "픽셀 크기 입력 필요", icon: "ruler", tone: "warn", desc: "축척 정보가 없습니다. 픽셀 크기(nm/px)를 넣어 주세요." },
    duplicate: { label: "같은 파일", icon: "file", tone: "warn", desc: "내용이 같은 파일이 두 번 올라왔습니다." },
    checked: { label: "확인함", icon: "check", tone: "ok", desc: "사용자가 확인했습니다." },
    analyzing: { label: "분석 중", icon: "clock", tone: "info", desc: "분석하고 있습니다." },
    failed: { label: "분석 실패", icon: "error", tone: "error", desc: "이 이미지를 분석하지 못했습니다." },
    // 2 ROI 확인의 확인 표시(API.md flags[].code)
    roi_check: { label: "ROI 확인", icon: "outline", tone: "warn", desc: "ROI가 Cu 영역과 맞는지 봐 주세요." },
    bond_check: { label: "접합선 확인", icon: "bond", tone: "warn", desc: "접합선이 맞는지 봐 주세요." },
    void_check: { label: "void 확인", icon: "target", tone: "warn", desc: "찾은 void가 맞는지 봐 주세요." },
    analysis_failed: { label: "분석 실패", icon: "error", tone: "error", desc: "이 이미지를 분석하지 못했습니다." }
};

/** 다른 이름 -> STATUS 이름. */
const ALIASES = {
    cd: "cd_mismatch",
    bond_needs_confirm: "bond_confirm",
    bond_not_found: "bond_missing",
    kind_confirm: "type_confirm",
    outline_needs_confirm: "outline_confirm",
    pixel_size_diff: "scale_diff",
    manual: "manual_edit",
    exclude: "excluded"
};

/**
 * 상태 칩.
 * @param {string} kind STATUS의 이름(또는 ALIASES)
 * @param {object} [o] { detail: 덧붙일 짧은 글, label: 이름 바꾸기, title: 마우스를 올렸을 때 설명 }
 */
export function statusChip(kind, o) {
    const opt = o || {};
    const key = STATUS[kind] ? kind : ALIASES[kind];
    const def = STATUS[key] || { label: String(kind), icon: "info", tone: "info", desc: "" };
    const text = opt.label || def.label;
    return h("span", {
        class: ["ui-chip", "ui-chip--" + def.tone, opt.class],
        title: opt.title || def.desc || null,
        dataset: { status: key || kind }
    }, icon(def.icon, "ui-chip-icon"), h("span", { text }), opt.detail ? h("span", { class: "ui-chip-detail", text: opt.detail }) : null);
}

/**
 * 일반 꼬리표.
 * @param {string} text
 * @param {"plain"|"info"|"warn"|"error"|"ok"|"edit"|"muted"|"strong"} [tone]
 * @param {string} [iconName]
 */
export function chip(text, tone, iconName) {
    return h("span", { class: ["ui-chip", "ui-chip--" + (tone || "plain")] }, iconName ? icon(iconName, "ui-chip-icon") : null, h("span", { text }));
}

/** 칩 여러 개를 한 줄로. */
export function chipRow(chips) {
    return h("span", { class: "ui-chip-row" }, chips);
}
