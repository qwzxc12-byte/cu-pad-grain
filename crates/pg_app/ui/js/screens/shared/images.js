// 화면들이 함께 쓰는 그림 받기 도우미.
// /api/image는 토큰 머리말이 있어야 하므로 <img src>로 바로 부를 수 없다. Blob으로 받아 ObjectURL로 쓴다.

// 이름이 같으면 폴더를, 경로까지 같으면 보고서와 같은 이미지 ID를 보인다.
export function imageNames(images, fullPath = false) {
    const names = new Map(), paths = new Map();
    for (const im of images) {
        const path = im.path || im.file_name;
        names.set(im.file_name, (names.get(im.file_name) || 0) + 1);
        paths.set(path, (paths.get(path) || 0) + 1);
    }
    return new Map(images.map(im => {
        const path = im.path || im.file_name;
        const name = fullPath || names.get(im.file_name) > 1 ? path : im.file_name;
        return [im.ref, paths.get(path) > 1 ? name + " · " + im.ref : name];
    }));
}

export function resultHeaders(version) {
    return version == null ? {} : { "X-Result-Version": String(version) };
}

/** 그림 주소. kind: base | thumb | boundaries | voids */
export function imageUrl(ref, kind, max) {
    return "/api/image?ref=" + encodeURIComponent(ref) + "&kind=" + kind + (max ? "&max=" + max : "");
}

/**
 * 그림 하나를 받는다.
 * @returns {Promise<{blob: Blob, ratio: number}>} ratio = 그림 화소 / 분석용 영상 화소(보기 부품 setBase의 ratio)
 */
export async function loadImage(api, ref, kind, max, headers) {
    const res = await api.raw(imageUrl(ref, kind, max), { method: "GET", headers });
    const scale = Number(res.headers.get("X-Image-Scale"));
    const blob = await res.blob();
    return { blob, ratio: scale > 0 ? 1 / scale : 1 };
}

/**
 * 작은 그림 모음(같은 그림을 다시 받지 않는다). 화면을 떠날 때 release()로 주소를 놓는다.
 * get(key, ref, kind, max) -> Promise<string|null> (ObjectURL, 못 받으면 null)
 */
export function createImageCache(api, { version, onStale } = {}) {
    const urls = new Map(); // key -> Promise<string|null>
    const owned = new Set();
    let released = false;
    return {
        get(key, ref, kind, max) {
            if (urls.has(key)) return urls.get(key);
            const p = (async () => {
                try {
                    const { blob } = await loadImage(api, ref, kind, max, resultHeaders(version));
                    if (released) return null;
                    const u = URL.createObjectURL(blob);
                    owned.add(u);
                    return u;
                } catch (e) {
                    urls.delete(key); // 다음에 다시 받아 본다
                    if (!released && e.status === 409) onStale?.();
                    return null;
                }
            })();
            urls.set(key, p);
            return p;
        },
        release() {
            released = true;
            for (const u of owned) URL.revokeObjectURL(u);
            owned.clear();
            urls.clear();
        }
    };
}
