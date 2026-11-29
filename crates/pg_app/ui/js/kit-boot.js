// 시연 페이지 시작 점검(일반 스크립트). JS 모듈을 읽지 못하는 열기 방식이면 무엇을 하라고 알려 준다.
// 브라우저는 file:// 로 연 페이지에서 JS 모듈(import)을 막는다.
(function () {
    "use strict";
    function show(text) {
        var note = document.getElementById("kit-boot-note");
        if (!note) return;
        note.hidden = false;
        note.textContent = text;
    }
    var how = "cu-pad-grain.exe --ui-dir <ui 폴더> 로 열거나, ui 폴더에서 'python -m http.server 8765 --bind 127.0.0.1' 을 실행한 뒤 http://127.0.0.1:8765/kit.html 로 여세요.";
    if (location.protocol === "file:") {
        show("이 페이지는 파일로 바로 열면 동작하지 않습니다(브라우저가 file:// 에서 JS 모듈을 막습니다). " + how);
        return;
    }
    setTimeout(function () {
        if (!window.__kitReady) show("시연 스크립트를 불러오지 못했습니다. 개발자 도구의 콘솔에서 오류를 확인하세요. " + how);
    }, 4000);
})();
