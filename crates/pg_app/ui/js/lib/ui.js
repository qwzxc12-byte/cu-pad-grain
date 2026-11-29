// 화면 모듈에 ctx.ui로 넘기는 공통 부품 묶음. 화면은 여기서 꺼내 쓰거나 각 lib 파일을 직접 import해도 된다.

import { dialog } from "./dialog.js";
import { toast } from "./toast.js";
import * as controls from "./controls.js";
import { tabs } from "./tabs.js";
import { progressBar } from "./progress.js";
import { statusChip, chip, chipRow } from "./chips.js";
import { dataTable } from "./table.js";
import { emptyState } from "./empty.js";
import { dropZone } from "./dropzone.js";
import { conditionBoard } from "./board.js";
import { createViewer, legend } from "./viewer.js";
import { icon } from "./icons.js";
import { screenHeader, section, notice, split, row, facts } from "./layout.js";

export const ui = {
    dialog,
    toast,
    button: controls.button,
    buttonState: controls.buttonState,
    iconButton: controls.iconButton,
    textField: controls.textField,
    numberField: controls.numberField,
    select: controls.select,
    toggle: controls.toggle,
    checkbox: controls.checkbox,
    radioGroup: controls.radioGroup,
    slider: controls.slider,
    collapsible: controls.collapsible,
    helpTip: controls.helpTip,
    tabs,
    progressBar,
    statusChip,
    chip,
    chipRow,
    dataTable,
    emptyState,
    dropZone,
    conditionBoard,
    createViewer,
    legend,
    icon,
    screenHeader,
    section,
    notice,
    split,
    row,
    facts
};
