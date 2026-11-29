// 서버 동작 확인 페이지(/dev.html)의 스크립트. 개발용이다. 파일에서 온 글자는 textContent로만 넣는다.
"use strict";

(function () {
  const token = document.querySelector('meta[name="session-token"]').getAttribute("content");
  const out = document.getElementById("out");
  const status = document.getElementById("status");

  function show(obj) {
    out.textContent = typeof obj === "string" ? obj : JSON.stringify(obj, null, 2);
  }

  function setStatus(text) {
    status.textContent = text;
  }

  async function api(method, path, body, headers) {
    const h = Object.assign({ "X-Session-Token": token }, headers || {});
    let payload = body;
    if (body !== undefined && !(body instanceof Blob) && !(body instanceof ArrayBuffer)) {
      h["Content-Type"] = "application/json";
      payload = typeof body === "string" ? body : JSON.stringify(body);
    }
    const res = await fetch(path, { method: method, headers: h, body: payload });
    const type = res.headers.get("Content-Type") || "";
    if (type.indexOf("application/json") === 0) {
      const json = await res.json();
      if (!res.ok) {
        const msg = json.error && json.error.message ? json.error.message : JSON.stringify(json);
        throw new Error(res.status + " " + msg);
      }
      return json;
    }
    if (!res.ok) {
      throw new Error(res.status + " " + (await res.text()));
    }
    return res.blob();
  }

  async function run(label, fn) {
    setStatus(label + " 중…");
    try {
      const r = await fn();
      if (r !== undefined) {
        show(r);
      }
      setStatus(label + " 끝");
    } catch (e) {
      setStatus(label + " 실패");
      show(String(e.message || e));
    }
  }

  async function thumbs() {
    const view = await api("GET", "/api/view");
    const box = document.getElementById("thumbs");
    box.textContent = "";
    for (const im of (view.images || []).slice(0, 12)) {
      const blob = await api("GET", "/api/image?ref=" + encodeURIComponent(im.ref) + "&kind=thumb&max=160");
      const img = document.createElement("img");
      img.alt = "이미지 " + im.ref;
      img.src = URL.createObjectURL(blob);
      box.appendChild(img);
    }
    return view;
  }

  async function waitIdle() {
    for (let i = 0; i < 600; i++) {
      const v = await api("GET", "/api/view");
      setStatus(v.progress.message);
      if (!v.progress.running) {
        return v;
      }
      await new Promise((ok) => setTimeout(ok, 1000));
    }
    return api("GET", "/api/view");
  }

  async function uploadFiles(list) {
    let n = 0;
    for (const f of list) {
      n += 1;
      setStatus("올리는 중 " + n + "/" + list.length);
      await api("POST", "/api/upload", f, {
        "X-File-Name": encodeURIComponent(f.name),
        "X-Rel-Path": encodeURIComponent(f.webkitRelativePath || ""),
      });
    }
    return thumbs();
  }

  document.getElementById("btn-view").addEventListener("click", () => run("세션 보기", thumbs));
  document.getElementById("btn-example").addEventListener("click", () => run("예시 넣기", async () => { await api("POST", "/api/example"); return thumbs(); }));
  document.getElementById("btn-roi").addEventListener("click", () => run("ROI 확인 시작", async () => { await api("POST", "/api/stage", { to: "roi" }); return waitIdle(); }));
  document.getElementById("btn-analyze").addEventListener("click", () => run("분석 시작", async () => { await api("POST", "/api/stage", { to: "results" }); return waitIdle(); }));
  document.getElementById("btn-results").addEventListener("click", () => run("결과", () => api("GET", "/api/results")));
  document.getElementById("btn-close").addEventListener("click", () => run("종료", () => api("POST", "/api/close")));
  document.getElementById("btn-post").addEventListener("click", () => run("보내기", () => api("POST", document.getElementById("post-path").value, document.getElementById("post-body").value || "{}")));
  document.getElementById("files").addEventListener("change", (e) => run("올리기", () => uploadFiles(Array.from(e.target.files))));
  document.getElementById("folder").addEventListener("change", (e) => run("폴더 올리기", () => uploadFiles(Array.from(e.target.files))));
})();
