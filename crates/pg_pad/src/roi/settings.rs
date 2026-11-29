//! ROI를 조절하는 값. **ROI를 맞출 때는 이 값들만 바꾸면 된다.**
//!
//! 두 가지 방법이 있다.
//!
//! 1. **다시 빌드하지 않고**: 실행 파일과 같은 폴더의 `roi-settings.txt`에 `키 = 값`을 적는다
//!    ([`CuRoiParams::from_text`]가 읽는다). 틀은 [`CuRoiParams::template`]이 만든다.
//! 2. **기본값을 바꿔 빌드**: 아래 [`CuRoiParams`]의 `Default`를 고친다.
//!
//! 값을 하나 더 만들려면 (1) [`CuRoiParams`]에 칸을 더하고, (2) `Default`에 기본값을, (3) [`ITEMS`]에 한 줄을 더하면
//! 설정 파일·범위 검사·보고서 기록에 저절로 들어간다.

/// Cu 자동 ROI 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct CuRoiParams {
    /// 영상 테두리에서 이만큼(화소) 안쪽만 쓴다.
    pub margin_px: u32,
    /// 배경 씨앗으로 보는 가로 구간의 길이(영상 폭에 대한 비율). 기본 0.25.
    /// Cu가 아닌 재질은 어딘가에서 이 길이만큼 가로로 고르게 이어져야 하고, grain은 이보다 작아야 한다.
    pub seed_len_frac: f64,
    /// 구간의 밝기 퍼짐이 잡음 수준의 몇 배 이하면 고르다고 볼지. 기본 2.
    pub flat_factor: f64,
    /// 배경 밝기 띠의 반폭(잡음 시그마의 배수). 기본 3. 크면 배경이 어두운 grain까지 번지고, 작으면 배경이 Cu로 남는다.
    pub band_sigmas: f64,
    /// 닫기 반지름(작업 화소). Cu 안의 가는 틈(접합면의 어두운 선 등)을 메운다. 기본 1.
    pub close_px: u32,
    /// 열기 반지름(작업 화소). Cu 밖에 남은 가는 선과 점을 지운다. 기본 2.
    pub open_px: u32,
    /// 찾은 Cu 경계에서 윤곽을 안으로 들이는 거리(화소). 기본 3.
    /// 경계에 걸친 화소(barrier·절연막이 섞인 화소)를 분석 영역에서 빼기 위한 값이다.
    pub inset_px: f64,
    /// 윤곽을 곧은 변 다각형으로 맞출지. 기본 참. 거짓이면 찾은 경계를 그대로 따라간다.
    pub fit_straight: bool,
    /// 변으로 치는 구간의 최소 길이(허용 오차의 배수). 기본 4. 양 끝에서 허용 오차만큼씩 빼고도(뭉개진 모서리)
    /// 그 2배가 남아야 방향을 잴 수 있다. 이보다 짧은 구간은 양옆 변이 만나는 모서리의 일부로 본다.
    pub fit_min_side: f64,
    /// 배경만큼 어두운 grain이 빠진 자리를 이을지. 기본 참.
    pub bridge_dark: bool,
    /// 잇는 길이의 한도: 그 줄에서 양쪽에 보이는 Cu 길이의 합에 대한 비율. 기본 0.5(변의 3분의 1까지).
    pub bridge_max_gap: f64,
    /// 떨어진 덩어리의 grain 무늬 넓이가 가장 큰 덩어리의 이 비율 이상이면 또 하나의 구조물로 센다. 기본 0.25.
    pub count_ratio: f64,
    /// ROI 안에서 무늬 없이 고른 곳이 이 비율 이상이면 확인을 청한다. 기본 0.25.
    pub flat_inside_ratio: f64,
    /// 영역 넓이가 "가로줄·세로줄마다 한 토막이 되게 메운 모양"의 넓이의 이 비율에 못 미치면(깊게 파였으면) 확인을
    /// 청한다. 기본 0.8.
    pub solidity_min: f64,
}

impl Default for CuRoiParams {
    fn default() -> Self {
        CuRoiParams {
            margin_px: 0,
            seed_len_frac: 0.25,
            flat_factor: 2.0,
            band_sigmas: 3.0,
            close_px: 1,
            open_px: 2,
            inset_px: 3.0,
            fit_straight: true,
            fit_min_side: 4.0,
            bridge_dark: true,
            bridge_max_gap: 0.5,
            count_ratio: 0.25,
            flat_inside_ratio: 0.25,
            solidity_min: 0.8,
        }
    }
}

/// 조절 값 하나의 이름·범위와 읽고 쓰는 법.
pub struct RoiItem {
    /// 설정 파일에 적는 이름.
    pub key: &'static str,
    /// 보이는 이름.
    pub name: &'static str,
    /// 설명(무엇이 어떻게 바뀌는지).
    pub help: &'static str,
    /// 범위(양 끝 포함).
    pub range: (f64, f64),
    /// 정수만 받는지(켬·끔은 1·0).
    pub whole: bool,
    pub(super) get: fn(&CuRoiParams) -> f64,
    pub(super) set: fn(&mut CuRoiParams, f64),
}

/// 설정 파일에 적을 수 있는 값들(파일의 차례).
pub const ITEMS: &[RoiItem] = &[
    RoiItem {
        key: "inset_px",
        name: "안으로 들이는 거리(화소)",
        help: "ROI를 Cu 경계에서 안으로 들이는 거리. 줄이면 ROI가 경계에 붙고, 늘리면 안으로 들어간다.",
        range: (0.0, 64.0),
        whole: false,
        get: |p| p.inset_px,
        set: |p, v| p.inset_px = v,
    },
    RoiItem {
        key: "margin_px",
        name: "영상 테두리 여백(화소)",
        help: "영상 가장자리에서 이만큼은 쓰지 않는다.",
        range: (0.0, 10000.0),
        whole: true,
        get: |p| f64::from(p.margin_px),
        set: |p, v| p.margin_px = v as u32,
    },
    RoiItem {
        key: "fit_straight",
        name: "곧은 변으로 맞추기(1 켬, 0 끔)",
        help: "끄면 곧은 변으로 다듬지 않고 찾은 경계를 그대로 따라간다(둥근 범프 등).",
        range: (0.0, 1.0),
        whole: true,
        get: |p| f64::from(u8::from(p.fit_straight)),
        set: |p, v| p.fit_straight = v != 0.0,
    },
    RoiItem {
        key: "fit_min_side",
        name: "변의 최소 길이(들이는 거리의 배수)",
        help: "이보다 짧은 변은 모서리로 본다. 줄이면 짧은 계단이 살아나고, 늘리면 모양이 단순해진다.",
        range: (1.0, 50.0),
        whole: false,
        get: |p| p.fit_min_side,
        set: |p, v| p.fit_min_side = v,
    },
    RoiItem {
        key: "bridge_dark",
        name: "어두운 grain 자리 잇기(1 켬, 0 끔)",
        help: "배경만큼 어두운 grain이 빠져 변이 끊긴 자리를 잇는다.",
        range: (0.0, 1.0),
        whole: true,
        get: |p| f64::from(u8::from(p.bridge_dark)),
        set: |p, v| p.bridge_dark = v != 0.0,
    },
    RoiItem {
        key: "bridge_max_gap",
        name: "잇는 길이의 한도(보이는 Cu 길이의 비율)",
        help: "0.5면 변의 3분의 1까지 잇는다. 늘리면 더 넓은 자리도 잇지만 진짜 홈을 메울 수 있다.",
        range: (0.0, 2.0),
        whole: false,
        get: |p| p.bridge_max_gap,
        set: |p, v| p.bridge_max_gap = v,
    },
    RoiItem {
        key: "band_sigmas",
        name: "배경 밝기 띠(잡음의 배수)",
        help: "줄이면 어두운 grain이 덜 빠지지만 배경이 Cu로 남을 수 있다. 늘리면 그 반대다.",
        range: (1.0, 10.0),
        whole: false,
        get: |p| p.band_sigmas,
        set: |p, v| p.band_sigmas = v,
    },
    RoiItem {
        key: "flat_factor",
        name: "배경으로 보는 고른 정도(잡음의 배수)",
        help: "늘리면 얼룩진 배경도 배경으로 본다. 너무 늘리면 밝기가 비슷한 Cu가 배경이 된다.",
        range: (1.0, 20.0),
        whole: false,
        get: |p| p.flat_factor,
        set: |p, v| p.flat_factor = v,
    },
    RoiItem {
        key: "seed_len_frac",
        name: "배경을 찾는 가로 길이(영상 폭의 비율)",
        help: "구조물이 영상을 거의 채워 양옆 배경이 좁으면 줄인다. grain보다는 커야 한다.",
        range: (0.05, 1.0),
        whole: false,
        get: |p| p.seed_len_frac,
        set: |p, v| p.seed_len_frac = v,
    },
    RoiItem {
        key: "close_px",
        name: "틈 메우기(작업 화소)",
        help: "Cu 안의 가는 어두운 틈을 메운다.",
        range: (0.0, 20.0),
        whole: true,
        get: |p| f64::from(p.close_px),
        set: |p, v| p.close_px = v as u32,
    },
    RoiItem {
        key: "open_px",
        name: "잔 점 지우기(작업 화소)",
        help: "Cu 밖의 가는 선과 점을 지운다.",
        range: (0.0, 20.0),
        whole: true,
        get: |p| f64::from(p.open_px),
        set: |p, v| p.open_px = v as u32,
    },
    RoiItem {
        key: "count_ratio",
        name: "또 하나의 구조물로 세는 크기(가장 큰 것의 비율)",
        help: "구조물이 하나인데 여럿으로 빠지면 늘린다.",
        range: (0.01, 1.0),
        whole: false,
        get: |p| p.count_ratio,
        set: |p, v| p.count_ratio = v,
    },
    RoiItem {
        key: "flat_inside_ratio",
        name: "'확인 필요'로 보는 무늬 없는 넓이(비율)",
        help: "ROI 안에 무늬 없는 곳이 이 비율 이상이면 확인을 청한다. ROI 모양은 바뀌지 않는다.",
        range: (0.01, 1.0),
        whole: false,
        get: |p| p.flat_inside_ratio,
        set: |p, v| p.flat_inside_ratio = v,
    },
    RoiItem {
        key: "solidity_min",
        name: "'확인 필요'로 보는 파인 정도(비율)",
        help: "늘리면 조금 파인 것도 확인을 청한다. ROI 모양은 바뀌지 않는다.",
        range: (0.1, 1.0),
        whole: false,
        get: |p| p.solidity_min,
        set: |p, v| p.solidity_min = v,
    },
];

/// 설정 파일에서 읽는 최대 크기(바이트).
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

impl CuRoiParams {
    /// 범위를 벗어났거나 유한하지 않은 값을 쓸 수 있는 값으로 바꾼 사본.
    pub(super) fn sanitized(&self) -> CuRoiParams {
        let d = CuRoiParams::default();
        let mut out = self.clone();
        for it in ITEMS.iter().filter(|it| it.key != "margin_px") {
            let v = (it.get)(self);
            let v = if v.is_finite() {
                v.clamp(it.range.0, it.range.1)
            } else {
                (it.get)(&d)
            };
            (it.set)(&mut out, v);
        }
        out
    }

    /// 설정 파일의 글을 읽는다. 적지 않은 값은 기본값이다. 한 줄이라도 틀리면 아무것도 쓰지 않고 틀린 줄을
    /// 모두 알려 준다(일부만 적용된 채로 모르고 재는 일이 없게).
    pub fn from_text(text: &str) -> Result<CuRoiParams, Vec<String>> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(vec!["설정 파일이 너무 큽니다.".to_string()]);
        }
        let mut out = CuRoiParams::default();
        let mut errors = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let no = i + 1;
            let Some((key, value)) = line.split_once('=') else {
                errors.push(format!("{no}번째 줄: '이름 = 값' 꼴로 적어 주세요."));
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let Some(it) = ITEMS.iter().find(|it| it.key == key) else {
                errors.push(format!("{no}번째 줄: 모르는 이름입니다('{key}')."));
                continue;
            };
            if seen.contains(&it.key) {
                errors.push(format!("{no}번째 줄: '{key}'를 두 번 적었습니다."));
                continue;
            }
            seen.push(it.key);
            match value.parse::<f64>() {
                Ok(v)
                    if v.is_finite()
                        && v >= it.range.0
                        && v <= it.range.1
                        && (!it.whole || v.fract() == 0.0) =>
                {
                    (it.set)(&mut out, v);
                }
                _ => errors.push(format!(
                    "{no}번째 줄: '{key}'는 {}~{} 사이의 {}여야 합니다(받은 값: {value}).",
                    it.range.0,
                    it.range.1,
                    if it.whole { "정수" } else { "수" }
                )),
            }
        }
        if errors.is_empty() {
            Ok(out)
        } else {
            Err(errors)
        }
    }

    /// 설정 파일의 틀(모든 값이 기본값이고, 줄마다 설명이 붙는다).
    pub fn template() -> String {
        CuRoiParams::default().to_text()
    }

    /// 지금 값을 적은 설정 파일의 글(줄마다 설명과 기본값이 붙는다). [`CuRoiParams::from_text`]로 되읽는다.
    pub fn to_text(&self) -> String {
        let d = CuRoiParams::default();
        let mut s = String::from(
            "# Cu pad ROI 설정\n\
             # 실행 파일(cu-pad-grain-….exe)과 같은 폴더에 roi-settings.txt 이름으로 둡니다.\n\
             # 값을 고쳐 저장한 뒤, 프로그램에서 [모두 지우기]를 누르고 이미지를 다시 넣으면 적용됩니다.\n\
             # '#' 뒤는 설명입니다. 지우거나 적지 않은 값은 기본값을 씁니다.\n",
        );
        for it in ITEMS {
            let (lo, hi) = it.range;
            s.push_str(&format!(
                "\n# {} ({lo}~{hi}, 기본 {})\n# {}\n{} = {}\n",
                it.name,
                (it.get)(&d),
                it.help,
                it.key,
                (it.get)(self)
            ));
        }
        s
    }

    /// 기본값과 다른 값(보고서·화면 기록용): "안으로 들이는 거리(화소) 1(기본 3)".
    pub fn changes(&self) -> Vec<String> {
        let d = CuRoiParams::default();
        ITEMS
            .iter()
            .filter(|it| (it.get)(self) != (it.get)(&d))
            .map(|it| format!("{} {}(기본 {})", it.name, (it.get)(self), (it.get)(&d)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_reads_back_as_default() {
        let t = CuRoiParams::template();
        assert_eq!(CuRoiParams::from_text(&t), Ok(CuRoiParams::default()));
        assert_eq!(CuRoiParams::from_text(""), Ok(CuRoiParams::default()));
        assert!(CuRoiParams::default().changes().is_empty());
        let other = CuRoiParams {
            inset_px: 1.5,
            bridge_dark: false,
            ..CuRoiParams::default()
        };
        assert_eq!(CuRoiParams::from_text(&other.to_text()), Ok(other));
        // 조절 값마다 키가 하나씩이고, 기본값이 범위 안이다.
        let d = CuRoiParams::default();
        for (i, it) in ITEMS.iter().enumerate() {
            assert!(ITEMS[..i].iter().all(|o| o.key != it.key), "{}", it.key);
            let v = (it.get)(&d);
            assert!(it.range.0 <= v && v <= it.range.1, "{}", it.key);
            let mut p = d.clone();
            (it.set)(&mut p, it.range.1);
            assert_eq!((it.get)(&p), it.range.1, "{}", it.key);
        }
    }

    #[test]
    fn text_is_read_with_comments_and_bom() {
        let p = CuRoiParams::from_text(
            "\u{feff}# 설명\r\n inset_px = 1.5 # 뒤 설명\r\nbridge_dark=0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(p.inset_px, 1.5);
        assert!(!p.bridge_dark);
        assert_eq!(p.changes().len(), 2);
        assert!(p.changes()[0].contains("1.5(기본 3)"));
    }

    #[test]
    fn any_bad_line_rejects_the_whole_text() {
        for bad in [
            "inset_px",
            "없는이름 = 1",
            "inset_px = 세",
            "inset_px = -1",
            "inset_px = NaN",
            "inset_px = 1000",
            "close_px = 1.5",
            "inset_px = 1\ninset_px = 2",
        ] {
            let e = CuRoiParams::from_text(&format!("flat_factor = 3\n{bad}")).unwrap_err();
            assert!(!e.is_empty(), "{bad}");
        }
        assert!(CuRoiParams::from_text(&"#".repeat(MAX_TEXT_BYTES + 1)).is_err());
        // 틀린 줄은 모두 알려 준다.
        assert_eq!(CuRoiParams::from_text("a\nb\nc").unwrap_err().len(), 3);
    }

    #[test]
    fn sanitized_fixes_out_of_range_values() {
        let p = CuRoiParams {
            inset_px: f64::NAN,
            flat_factor: 1e9,
            ..CuRoiParams::default()
        }
        .sanitized();
        assert_eq!(p.inset_px, 3.0);
        assert_eq!(p.flat_factor, 20.0);
    }
}
