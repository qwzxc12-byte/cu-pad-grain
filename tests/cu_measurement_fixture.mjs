// node --test tests/cu_measurement_fixture.mjs
// 같은 격자로 Rust 측정식과 편집기 출력 양쪽을 대조한다.
// crates/pg_measure/tests/measurement_fixture.rs 참조.
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { GrainEdits } from "../crates/pg_app/ui/js/screens/results/grain-edits.js";

const grid = ["11112222", "13312222", "13312222", "11114400", "55554400", "55554400"];
const width = 8, height = 6;
const original = Array.from(grid.join(""), Number);
function editor() {
    const buffer = new ArrayBuffer(6 + 5 * original.length);
    const data = new DataView(buffer);
    data.setUint32(0, 2, true);
    new Uint8Array(buffer, 4, 2).set([123, 125]); // 빈 메타데이터 {}
    original.forEach((id, i) => data.setUint32(6 + original.length + 4 * i, id, true));
    return new GrainEdits(width, height, buffer);
}

function exported(model) {
    const bytes = model.labelBytes(), data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    return original.map((_, i) => data.getUint32(4 * i, true));
}

function areas(ids) {
    const counts = new Map();
    for (const id of ids) if (id) counts.set(id, (counts.get(id) || 0) + 1);
    return [...counts.values()].sort((a, b) => a - b);
}

// 4이웃의 공유 변 개수다. 허용 거리 기반 경계 F1과 구분한다.
function contacts(ids) {
    let count = 0;
    ids.forEach((id, i) => {
        if (!id) return;
        if ((i + 1) % width && ids[i + 1] && ids[i + 1] !== id) count++;
        if (ids[i + width] && ids[i + width] !== id) count++;
    });
    return count;
}

test("공유 변 한 칸을 지운 경우 면적과 개수의 변화 및 복원", () => {
    const model = editor();
    assert.deepEqual(exported(model), original);
    assert.equal(contacts(original), 20);
    assert.deepEqual(areas(original), [4, 6, 8, 12, 12]);
    assert.throws(() => model.merge(3, 4), /공유/);
    assert.equal(model.merge(1, 4), true);
    assert.equal(contacts(exported(model)), 19);
    assert.deepEqual(areas(exported(model)), [4, 8, 12, 18]);
    assert.equal(model.undo(), true);
    assert.deepEqual(exported(model), original);
    assert.equal(model.undo(), false);
});

test("나누기 뒤 Cu 화소를 남기고, 연속 교정 20단계를 원래대로 되돌린다", () => {
    const model = editor();
    assert.equal(model.split(4, [[5, 0], [5, 2]]), true);
    assert.deepEqual(areas(exported(model)), [4, 6, 6, 6, 8, 12]);
    assert.deepEqual(exported(model).map(Boolean), original.map(Boolean));
    assert.equal(model.undo(), true);
    for (let i = 0; i < 20; ++i) {
        assert.equal(model.brush([[i % width, Math.floor(i / width)]], 0, "outside"), true);
    }
    for (let i = 0; i < 20; ++i) assert.equal(model.undo(), true);
    assert.deepEqual(exported(model), original);
    assert.equal(model.historyBytes, 0);
});
