// Pixel indices and grain IDs always refer to the native-resolution review rectangle.
export function boundary(ids, i, w) {
    const id = ids[i];
    return id !== 0 && ((i % w + 1 < w && ids[i + 1] && ids[i + 1] !== id)
        || (i + w < ids.length && ids[i + w] && ids[i + w] !== id));
}

function walkLine(points, visit) {
    let [x, y] = points[0];
    visit(x, y);
    for (const [toX, toY] of points.slice(1)) {
        const dx = Math.abs(toX - x), dy = -Math.abs(toY - y);
        const sx = x < toX ? 1 : -1, sy = y < toY ? 1 : -1;
        let error = dx + dy;
        while (x !== toX || y !== toY) {
            const e = 2 * error;
            if (e >= dy) { error += dy; x += sx; }
            if (e <= dx) { error += dx; y += sy; }
            visit(x, y);
        }
    }
}

export class GrainEdits {
    constructor(w, h, buffer) {
        const view = new DataView(buffer);
        const size = view.getUint32(0, true), start = 4 + size, n = w * h;
        if (buffer.byteLength !== start + n * 5) throw Error("교정용 영상과 라벨의 크기가 다릅니다.");
        this.meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 4, size)));
        this.w = w;
        this.h = h;
        this.gray = new Uint8Array(buffer, start, n).slice();
        this.ids = new Uint32Array(n);
        this.flags = new Uint8Array(n);
        this.nextId = 1;
        this.agentAssisted = false;
        this.cnnSeen = false;
        this.cnnApplied = false;
        const compact = new Map();
        for (let i = 0; i < n; i++) {
            const id = view.getUint32(start + n + i * 4, true);
            if (!id) continue;
            if (!compact.has(id)) compact.set(id, this.nextId++);
            this.ids[i] = compact.get(id);
        }
        if (!compact.size) throw Error("선택 범위에 Cu grain이 없습니다. 다른 범위를 선택하세요.");
        this.history = [];
        this.historyBytes = 0;
    }

    // Store contiguous runs of identical prior values. An edit is committed as a single undo step.
    recordChanges(array, apply, transaction) {
        const spans = [];
        let end = -1, previous = -1;
        for (let i = 0; i < array.length; i++) {
            const old = array[i], value = apply(i, old);
            if (value === old) continue;
            if (i === end && old === previous) spans[spans.length - 2] = i + 1;
            else spans.push(i, i + 1, old);
            end = i + 1;
            previous = old;
            array[i] = value;
        }
        if (!spans.length) return false;
        const runs = Uint32Array.from(spans);
        transaction.push({ array, runs });
        this.historyBytes += runs.byteLength;
        return true;
    }

    commit(transaction) {
        if (!transaction.length) return false;
        transaction.previousOrigin = this.agentAssisted;
        transaction.previousCnn = this.cnnApplied;
        this.history.push(transaction);
        while (this.history.length > 1 && (this.history.length > 30 || this.historyBytes > 32000000)) {
            for (const step of this.history.shift()) this.historyBytes -= step.runs.byteLength;
        }
        return true;
    }

    change(array, apply) {
        const transaction = [];
        if (!this.recordChanges(array, apply, transaction)) return false;
        if (array === this.ids) {
            this.recordChanges(this.flags, (i, old) =>
                !this.ids[i] || (old === 2 && !boundary(this.ids, i, this.w)) ? 0 : old, transaction);
        }
        return this.commit(transaction);
    }

    acceptDraft(draft, origin="agent") {
        const transaction = [];
        this.recordChanges(this.ids, i => draft.ids[i], transaction);
        this.recordChanges(this.flags, i => draft.flags[i], transaction);
        if (!this.commit(transaction)) return false;
        this.nextId = Math.max(this.nextId,draft.nextId);
        if (origin === "cnn") this.cnnApplied = true;
        else this.agentAssisted = true;
        return true;
    }

    undo() {
        const transaction = this.history.pop();
        if (!transaction) return false;
        this.agentAssisted = transaction.previousOrigin;
        this.cnnApplied = transaction.previousCnn;
        for (const { array, runs } of transaction.reverse()) {
            this.historyBytes -= runs.byteLength;
            for (let j = 0; j < runs.length; j += 3) array.fill(runs[j + 2], runs[j], runs[j + 1]);
        }
        return true;
    }

    merge(keep, remove) {
        if (!keep || !remove || keep === remove) throw Error("서로 다른 두 grain의 안쪽을 선택하세요.");
        const { ids, w } = this;
        const pair = (a, b) => (a === keep && b === remove) || (a === remove && b === keep);
        const adjacent = ids.some((a, i) => (i % w + 1 < w && pair(a, ids[i + 1])) || pair(a, ids[i + w]));
        if (!adjacent) throw Error("두 grain이 경계를 공유하지 않습니다. 맞닿은 grain을 선택하세요.");
        return this.change(ids, (_, id) => id === remove ? keep : id);
    }

    brush(points, radius, value) {
        const { ids, w, h } = this;
        const touched = new Uint8Array(ids.length);
        walkLine(points, (x, y) => {
            for (let yy = Math.max(0, y-radius); yy <= Math.min(h-1, y+radius); yy++) {
                const dx = Math.floor(Math.sqrt(radius*radius - (yy-y)*(yy-y)));
                const base = yy*w;
                touched.fill(1, base + Math.max(0, x-dx), base + Math.min(w-1, x+dx) + 1);
            }
        });
        if (value === "outside") return this.change(ids,(i,id) => touched[i] ? 0 : id);
        return this.change(this.flags, (i, old) => touched[i] && ids[i]
            && (value !== 2 || boundary(ids, i, w)) ? value : old);
    }

    split(seed, points) {
        const { ids, w, h } = this, id = ids[seed];
        if (!id) throw Error("나눌 grain의 안쪽을 먼저 선택하세요.");
        let left = w, right = 0, top = h, bottom = 0;
        for (let i = 0; i < ids.length; i++) {
            if (ids[i] !== id) continue;
            const x = i % w, y = Math.floor(i / w);
            left = Math.min(left,x); right = Math.max(right,x);
            top = Math.min(top,y); bottom = Math.max(bottom,y);
        }
        const width = right-left+1, size = width*(bottom-top+1);
        const cells = new Uint8Array(size), queue = new Uint32Array(size);
        const local = (x,y) => (y-top)*width + x-left;
        const eachNeighbor = (i, fn) => {
            if (i % width) fn(i-1);
            if (i % width + 1 < width) fn(i+1);
            if (i >= width) fn(i-width);
            if (i + width < size) fn(i+width);
        };
        for (let y=top; y<=bottom; y++) for (let x=left; x<=right; x++) {
            if (ids[y*w+x] === id) cells[local(x,y)] = 1;
        }
        function flood(start, from, to) {
            cells[start] = to;
            queue[0] = start;
            let tail = 1;
            for (let head=0; head<tail; head++) eachNeighbor(queue[head], j => {
                if (cells[j] === from) { cells[j] = to; queue[tail++] = j; }
            });
            return tail;
        }
        // Isolate the selected connected component before cutting. A crop may clip a grain twice.
        flood(local(seed % w, Math.floor(seed/w)), 1, 2);
        walkLine(points, (x,y) => {
            if (x < left || x > right || y < top || y > bottom) return;
            const i = local(x,y);
            if (cells[i] === 2) cells[i] = 3;
        });
        let parts = 0;
        const areas = [];
        for (let i=0; i<size; i++) if (cells[i] === 2) {
            if (++parts > 2) throw Error("선이 grain을 세 조각 이상으로 나눕니다. 한 경계씩 그리세요.");
            areas.push(flood(i, 2, 3+parts));
        }
        if (parts !== 2) throw Error("grain이 나뉘지 않았습니다. 한쪽 기존 경계 밖에서 반대쪽 경계 밖까지 그리세요.");
        // Restore every pixel on the stroke by distance to the two sides. No Cu pixels become holes.
        let tail = 0;
        for (let i=0; i<size; i++) if (cells[i] === 4 || cells[i] === 5) queue[tail++] = i;
        for (let head=0; head<tail; head++) {
            const i = queue[head];
            eachNeighbor(i, j => {
                if (cells[j] === 3) { cells[j] = cells[i]; queue[tail++] = j; }
            });
        }
        const changeSide = areas[0] <= areas[1] ? 4 : 5;
        const next = this.nextId++;
        return this.change(ids, (i, old) => old === id && cells[local(i%w, Math.floor(i/w))] === changeSide ? next : old);
    }

    labelBytes() {
        const data = new DataView(new ArrayBuffer(this.ids.length * 4));
        const compact = new Map();
        for (let i=0; i<this.ids.length; i++) {
            const id = this.ids[i];
            if (id && !compact.has(id)) compact.set(id, compact.size + 1);
            data.setUint32(i*4, compact.get(id) || 0, true);
        }
        return new Uint8Array(data.buffer);
    }

    exportBody(header) {
        return framedBlob(header, [this.labelBytes(), this.flags]);
    }

    copyForPreview() {
        const copy = Object.create(GrainEdits.prototype);
        return Object.assign(copy, this, {ids:this.ids.slice(), flags:this.flags.slice(), history:[], historyBytes:0});
    }
}

export function framedBlob(header, parts) {
    const meta = new TextEncoder().encode(JSON.stringify(header));
    const prefix = new DataView(new ArrayBuffer(4));
    prefix.setUint32(0, meta.length, true);
    return new Blob([prefix.buffer, meta, ...parts], {type:"application/octet-stream"});
}
