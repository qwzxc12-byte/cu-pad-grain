// 화면들이 함께 쓰는 그림 받기 도우미.
// /api/image는 토큰 머리말이 있어야 하므로 <img src>로 바로 부를 수 없다. Blob으로 받아 ObjectURL로 쓴다.

/** 그림 주소. kind: base | thumb | boundaries | voids */
export function imageUrl(ref, kind, max) {
    return "/api/image?ref=" + encodeURIComponent(ref) + "&kind=" + kind + (max ? "&max=" + max : "");
}

/**
 * 그림 하나를 받는다.
 * @returns {Promise<{blob: Blob, ratio: number}>} ratio = 그림 화소 / 분석용 영상 화소(보기 부품 setBase의 ratio)
 */
export async function loadImage(api, ref, kind, max) {
    const res = await api.raw(imageUrl(ref, kind, max), { method: "GET" });
    const scale = Number(res.headers.get("X-Image-Scale"));
    const blob = await res.blob();
    return { blob, ratio: scale > 0 ? 1 / scale : 1 };
}

/**
 * 작은 그림 모음(같은 그림을 다시 받지 않는다). 화면을 떠날 때 release()로 주소를 놓는다.
 * get(key, ref, kind, max) -> Promise<string|null> (ObjectURL, 못 받으면 null)
 */
export function createImageCache(api) {
    const urls = new Map(); // key -> Promise<string|null>
    const owned = new Set();
    let released = false;
    return {
        get(key, ref, kind, max) {
            if (urls.has(key)) return urls.get(key);
            const p = (async () => {
                try {
                    const { blob } = await loadImage(api, ref, kind, max);
                    if (released) return null;
                    const u = URL.createObjectURL(blob);
                    owned.add(u);
                    return u;
                } catch (e) {
                    urls.delete(key); // 다음에 다시 받아 본다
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
