//! 합성 예시 TIFF.
//!
//! FEI Helios의 공개된 INI 배치를 본떠, 회사 이미지 없이도 확인 exe와 본 프로그램의 입력 단계를 시험할 수 있는
//! "합성 예시" TIFF를 만든다. 실제 장비가 만든 파일이 아니며, `[System] SystemType`에 `(synthetic sample)`을
//! 붙여 그 사실을 밝힌다. 값의 단위는 공개 자료대로 각도는 라디안, 길이는 미터다(잠정).
//!
//! 같은 [`SampleSpec`]에는 언제나 같은 바이트가 나온다(고정 시드 난수, 현재 시각을 쓰지 않음).

use crate::rng::SplitMix64;
use crate::write::{ExtraTag, Palette, PixelData, Resolution, WriteOptions, write_tiff};

/// 예시의 픽셀 크기(피코미터). 3.37nm/px.
const PIXEL_PM: u64 = 3370;
/// 예시 크기의 한도(한 변).
const MIN_SIDE: u32 = 64;
const MAX_SIDE: u32 = 8192;
/// CASE 1의 스테이지 기울기(라디안). 52°.
const TILT_52_RAD: &str = "0.907571211037051";
/// 데이터 바 맨 윗줄 구분선의 밝기(8비트). 공개된 실제 FEI TIFF의 값과 같다.
pub const SEPARATOR_8BIT: u16 = 252;

/// 예시의 측정 CASE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleCase {
    /// CASE 1(정면 90° 관찰): 이온빔, 스테이지 기울기 52°.
    Case1,
    /// CASE 2(52° 비스듬히 관찰): 이온빔, 스테이지 기울기 0°. pad가 세로로 sin 52°(약 0.79배)만큼 눌려 보인다.
    Case2,
}

/// 예시 TIFF의 구성.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleSpec {
    /// 측정 CASE.
    pub case: SampleCase,
    /// TIFF 폭(화소). 64~8192로 맞춘다.
    pub width: u32,
    /// TIFF 높이(화소, 데이터 바 포함). 64~8192로 맞춘다.
    pub height: u32,
    /// 아래에 데이터 바를 붙일지. 붙이면 `[Image] ResolutionY`가 그만큼 작아진다.
    pub with_databar: bool,
    /// 표본당 비트 수: 8 또는 16(그 밖의 값은 8로 본다).
    pub bits: u8,
    /// 회색 팔레트(PhotometricInterpretation=3)로 쓸지. 8비트에서만 적용하고 16비트에서는 무시한다.
    pub palette: bool,
}

impl Default for SampleSpec {
    /// 3072x2188, 8비트 회색 팔레트, 데이터 바 있음, CASE 1.
    fn default() -> Self {
        SampleSpec {
            case: SampleCase::Case1,
            width: 3072,
            height: 2188,
            with_databar: true,
            bits: 8,
            palette: true,
        }
    }
}

impl SampleSpec {
    /// 범위를 벗어난 값을 맞춘 구성.
    pub fn normalized(&self) -> SampleSpec {
        let bits = if self.bits == 16 { 16 } else { 8 };
        SampleSpec {
            case: self.case,
            width: self.width.clamp(MIN_SIDE, MAX_SIDE),
            height: self.height.clamp(MIN_SIDE, MAX_SIDE),
            with_databar: self.with_databar,
            bits,
            palette: self.palette && bits == 8,
        }
    }

    /// 데이터 바 높이(행). 데이터 바가 없으면 0.
    ///
    /// 폭 768마다 35행(3072 폭이면 140행)으로 잡는다. 다만 8행 이상이고 높이의 3% 이상, 1/5 이하가 되게 맞춘다.
    pub fn databar_height(&self) -> u32 {
        let spec = self.normalized();
        if !spec.with_databar {
            return 0;
        }
        let least = (spec.height * 3).div_ceil(100).max(8);
        ((spec.width * 35 + 384) / 768).clamp(least, spec.height / 5)
    }

    /// 영상 영역의 높이(행): TIFF 높이 − 데이터 바 높이. `[Image] ResolutionY`에 적히는 값이다.
    pub fn image_rows(&self) -> u32 {
        self.normalized().height - self.databar_height()
    }
}

/// 예시 영상의 화소.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleImage {
    /// 폭(화소).
    pub width: u32,
    /// 높이(화소, 데이터 바 포함).
    pub height: u32,
    /// 표본당 비트 수(8 또는 16).
    pub bits: u8,
    /// 데이터 바 높이(행). 없으면 0.
    pub databar_height: u32,
    /// 화소 값. 행 우선. 8비트면 0~255.
    pub data: Vec<u16>,
}

/// 예시 영상의 화소를 만든다.
///
/// 어두운 절연막 사이에 Cu pad 사각형이 있고, pad 안은 밝기가 다른 다각형 조각(Voronoi 모양) 수십 개와
/// 약한 잡음으로 채운다. 데이터 바는 맨 윗줄이 밝은 구분선(8비트 252, 폭 전체)이고, 그 아래 검은 띠에
/// 글자처럼 보이는 밝은 작은 막대들이 있다.
pub fn sample_pixels(spec: &SampleSpec) -> SampleImage {
    let spec = spec.normalized();
    let width = spec.width as usize;
    let height = spec.height as usize;
    let bar = spec.databar_height() as usize;
    let image_rows = height - bar;
    let case_code: u64 = match spec.case {
        SampleCase::Case1 => 1,
        SampleCase::Case2 => 2,
    };
    let mut rng = SplitMix64::new(
        0x00C0_FFEE_0000_0000 ^ (case_code << 40) ^ ((width as u64) << 20) ^ height as u64,
    );

    // pad 사각형. CASE 2는 비스듬히 봐서 세로가 sin 52°(0.788)배로 눌린다.
    let pad_x0 = width * 22 / 100;
    let pad_x1 = width * 78 / 100;
    let pad_rows = match spec.case {
        SampleCase::Case1 => image_rows * 46 / 100,
        SampleCase::Case2 => image_rows * 46 / 100 * 788 / 1000,
    }
    .max(4);
    let pad_y0 = (image_rows - pad_rows) / 2;
    let pad_y1 = pad_y0 + pad_rows;

    // grain 씨앗: pad 안의 임의 위치와 밝기.
    const SEEDS: usize = 48;
    let seeds: Vec<(i64, i64, i32)> = (0..SEEDS)
        .map(|_| {
            let x = pad_x0 + rng.below((pad_x1 - pad_x0) as u32) as usize;
            let y = pad_y0 + rng.below(pad_rows as u32) as usize;
            let gray = 85 + rng.below(151) as i32;
            (x as i64, y as i64, gray)
        })
        .collect();

    // 8비트 밝기에 곱해 16비트 범위로 옮기는 배수.
    let scale: u32 = if spec.bits == 16 { 180 } else { 1 };
    let mut data: Vec<u16> = Vec::with_capacity(width * height);
    for y in 0..image_rows {
        let in_pad_rows = y >= pad_y0 && y < pad_y1;
        for x in 0..width {
            let (base, noise) = if in_pad_rows && x >= pad_x0 && x < pad_x1 {
                let mut nearest = i64::MAX;
                let mut gray = 0;
                for &(sx, sy, sg) in &seeds {
                    let dx = sx - x as i64;
                    let dy = sy - y as i64;
                    let distance = dx * dx + dy * dy;
                    if distance < nearest {
                        nearest = distance;
                        gray = sg;
                    }
                }
                (gray, 8)
            } else {
                (42, 6)
            };
            let level =
                (base + rng.below(2 * noise + 1) as i32 - noise as i32).clamp(1, 254) as u32;
            let value = if scale == 1 {
                level
            } else {
                level * scale + rng.below(scale)
            };
            data.push(value as u16);
        }
    }

    // 데이터 바: 맨 윗줄은 폭 전체가 한 값(8비트 252)인 밝은 구분선이고, 그 아래는 검은 바탕에 두 줄의
    // 글자 같은 막대와 축척 막대. 실제 FEI 데이터 바(Helios 600i·660)도 ResolutionY 행이 252인 구분선이고
    // DatabarHeight에 그 행이 들어간다.
    let ink: u16 = if spec.bits == 16 { u16::MAX } else { 255 };
    let separator: u16 = if spec.bits == 16 {
        SEPARATOR_8BIT * 257
    } else {
        SEPARATOR_8BIT
    };
    let cell = (bar / 7).max(2);
    let stroke = (cell / 2).max(1);
    let line_a = (bar * 20 / 100, bar * 45 / 100);
    let line_b = (bar * 55 / 100, bar * 80 / 100);
    let text_x0 = width * 2 / 100;
    let text_x1 = width * 78 / 100;
    let scale_x0 = width * 84 / 100;
    let scale_x1 = width * 94 / 100;
    for row in 0..bar {
        if row == 0 {
            data.extend(std::iter::repeat_n(separator, width));
            continue;
        }
        let line = if row >= line_a.0 && row < line_a.1 {
            Some(0_usize)
        } else if row >= line_b.0 && row < line_b.1 {
            Some(1)
        } else {
            None
        };
        for x in 0..width {
            let lit = match line {
                None => false,
                Some(which) => {
                    if x >= text_x0 && x < text_x1 {
                        let index = (x - text_x0) / cell;
                        // 낱말 사이는 두 칸 비우고, 글자 일부는 건너뛰어 고르지 않게 한다.
                        let in_word = index % 8 < 6;
                        let skipped = (index * 7 + which * 3).is_multiple_of(5);
                        in_word && !skipped && (x - text_x0) % cell < stroke
                    } else {
                        which == 1 && x >= scale_x0 && x < scale_x1
                    }
                }
            };
            data.push(if lit { ink } else { 0 });
        }
    }

    SampleImage {
        width: spec.width,
        height: spec.height,
        bits: spec.bits,
        databar_height: bar as u32,
        data,
    }
}

/// 피코미터 정수를 미터 단위 지수 표기로 적는다. 예: 3370 → "3.37e-09", 10352640 → "1.035264e-05".
fn meters_from_pm(picometers: u64) -> String {
    if picometers == 0 {
        return "0".to_string();
    }
    let digits = picometers.to_string();
    let exponent = digits.len() as i64 - 1 - 12;
    let mantissa = digits.trim_end_matches('0');
    let (head, tail) = mantissa.split_at(1);
    let sign = if exponent < 0 { '-' } else { '+' };
    if tail.is_empty() {
        format!("{head}e{sign}{:02}", exponent.abs())
    } else {
        format!("{head}.{tail}e{sign}{:02}", exponent.abs())
    }
}

/// UTF-16LE 바이트를 16진수로 적는다(`UserTextUnicode`의 알려진 꼴 — 잠정).
fn hex_utf16le(text: &str) -> String {
    text.encode_utf16()
        .flat_map(u16::to_le_bytes)
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// 예시의 장비 정보(INI) 텍스트. 줄 끝은 `\r\n`이다.
///
/// 구역과 키의 순서는 FEI Helios의 공개된 배치를 따른다. CASE 1 예시에만 `[IBeam]`에
/// `TiltCorrectionIsOn=no`, `TiltCorrectionAngle=0`이 있고, CASE 2 예시에는 없다("키 없음" 경로 시험용).
pub fn sample_ini(spec: &SampleSpec) -> String {
    let spec = spec.normalized();
    let bar = spec.databar_height();
    let image_rows = spec.height - bar;
    let tilt = match spec.case {
        SampleCase::Case1 => TILT_52_RAD,
        SampleCase::Case2 => "0",
    };
    let pixel = meters_from_pm(PIXEL_PM);
    let hfw = meters_from_pm(PIXEL_PM * u64::from(spec.width));
    let vfw = meters_from_pm(PIXEL_PM * u64::from(image_rows));
    let user_text = "SAMPLE synthetic CD=512.3nm";
    let user_text_hex = hex_utf16le(user_text);
    let databar_selected = if bar > 0 {
        "DateTime dwell HV HFW Label MicronBar"
    } else {
        ""
    };

    let mut ini = String::new();
    let mut section = |name: &str, pairs: &[(&str, &str)]| {
        if !ini.is_empty() {
            ini.push_str("\r\n");
        }
        ini.push('[');
        ini.push_str(name);
        ini.push_str("]\r\n");
        for (key, value) in pairs {
            ini.push_str(key);
            ini.push('=');
            ini.push_str(value);
            ini.push_str("\r\n");
        }
    };

    section(
        "User",
        &[
            ("Date", "11/27/2026"),
            ("Time", "10:15:30 AM"),
            ("User", "sample"),
            ("UserText", user_text),
            ("UserTextUnicode", &user_text_hex),
        ],
    );
    section(
        "System",
        &[
            ("Type", "DualBeam"),
            ("Dnumber", "0000000"),
            ("Software", "0.0.0.0"),
            ("BuildNr", "0"),
            ("Source", "FEG"),
            ("Column", "Elstar"),
            ("FinalLens", "Elstar"),
            ("Chamber", "xT-SDB"),
            ("Stage", "150 x 150"),
            ("Pump", "TMP"),
            ("ESEM", "no"),
            ("Aperture", "AVA"),
            ("Scan", "PIA 2.0"),
            ("Acq", "PIA 2.0"),
            ("EucWD", "0.004"),
            ("SystemType", "Helios 5 (synthetic sample)"),
            ("DisplayWidth", "0.32"),
            ("DisplayHeight", "0.18"),
        ],
    );
    section(
        "Beam",
        &[
            ("HV", "30000"),
            ("Spot", ""),
            ("StigmatorX", "0"),
            ("StigmatorY", "0"),
            ("BeamShiftX", "0"),
            ("BeamShiftY", "0"),
            ("ScanRotation", "0"),
            ("ImageMode", "Normal"),
            ("FineStageBias", "0"),
            ("Beam", "IBeam"),
            ("Scan", "IScan"),
        ],
    );
    let mut ibeam: Vec<(&str, &str)> = vec![
        ("Source", "LMIS"),
        ("ColumnType", "Tomahawk"),
        ("FinalLens", "Tomahawk"),
        ("Acq", "PIA 2.0"),
        ("Aperture", ""),
        ("ApertureDiameter", "2e-05"),
        ("HV", "30000"),
        ("HFW", &hfw),
        ("VFW", &vfw),
        ("WD", "0.0165"),
        ("BeamCurrent", "4e-11"),
        ("ScanRotation", "0"),
        ("StageX", "0.001"),
        ("StageY", "-0.002"),
        ("StageZ", "0.004"),
        ("StageR", "0"),
        ("StageTa", tilt),
        ("StageTb", "0"),
        ("StigmatorX", "0"),
        ("StigmatorY", "0"),
        ("BeamShiftX", "0"),
        ("BeamShiftY", "0"),
        ("EucWD", "0.0165"),
        ("ImageMode", "Normal"),
    ];
    if spec.case == SampleCase::Case1 {
        ibeam.push(("TiltCorrectionIsOn", "no"));
        ibeam.push(("TiltCorrectionAngle", "0"));
    }
    section("IBeam", &ibeam);
    section("GIS", &[("Number", "0")]);
    section(
        "Scan",
        &[
            ("InternalScan", "true"),
            ("Dwelltime", "1e-06"),
            ("PixelWidth", &pixel),
            ("PixelHeight", &pixel),
            ("HorFieldsize", &hfw),
            ("VerFieldsize", &vfw),
            ("Average", "0"),
            ("Integrate", "0"),
            ("FrameTime", "6.72"),
        ],
    );
    section(
        "IScan",
        &[
            ("Scan", "PIA 2.0"),
            ("InternalScan", "true"),
            ("Dwell", "1e-06"),
            ("PixelWidth", &pixel),
            ("PixelHeight", &pixel),
            ("HorFieldsize", &hfw),
            ("VerFieldsize", &vfw),
            ("FrameTime", "6.72"),
            ("LineTime", "0.0031"),
            ("Mainslock", "Off"),
            ("LineIntegration", "1"),
            ("ScanInterlacing", "1"),
        ],
    );
    section(
        "Stage",
        &[
            ("StageX", "0.001"),
            ("StageY", "-0.002"),
            ("StageZ", "0.004"),
            ("StageR", "0"),
            ("StageT", tilt),
            ("StageTb", "0"),
            ("SpecTilt", "0"),
            ("WorkingDistance", "0.0165"),
        ],
    );
    let resolution_x = spec.width.to_string();
    let resolution_y = image_rows.to_string();
    section(
        "Image",
        &[
            ("DigitalContrast", "1"),
            ("DigitalBrightness", "0"),
            ("DigitalGamma", "1"),
            ("Average", "0"),
            ("Integrate", "0"),
            ("ResolutionX", &resolution_x),
            ("ResolutionY", &resolution_y),
            ("DriftCorrected", "Off"),
            ("ZoomFactor", "1"),
            ("ZoomPanX", "0"),
            ("ZoomPanY", "0"),
            ("MagCanvasRealWidth", "0.32"),
            ("MagnificationMode", "3"),
            ("ScreenMagCanvasRealWidth", "0.32"),
            ("ScreenMagnificationMode", "3"),
        ],
    );
    section(
        "Vacuum",
        &[
            ("ChPressure", "0.0002"),
            ("Gas", ""),
            ("UserMode", "High vacuum"),
        ],
    );
    section("Specimen", &[("Temperature", ""), ("SpecimenCurrent", "0")]);
    section(
        "Detectors",
        &[("Number", "1"), ("Name", "CDEM"), ("Mode", "SE")],
    );
    section(
        "CDEM",
        &[
            ("Contrast", "50"),
            ("Brightness", "45"),
            ("Signal", "SE"),
            ("ContrastDB", "30"),
            ("BrightnessDB", "45"),
            ("Setting", "1500"),
            ("MinimumDwellTime", "2.5e-08"),
        ],
    );
    section("Accessories", &[("Number", "0")]);
    let databar_rows = bar.to_string();
    section(
        "PrivateFei",
        &[
            ("BitShift", "0"),
            ("DataBarSelected", databar_selected),
            (
                "DataBarAvailable",
                "Beam DateTime dwell HV HFW Label MicronBar WD mag det tilt",
            ),
            ("TimeOfCreation", "27.11.2026 10:15:30"),
            ("DatabarHeight", &databar_rows),
        ],
    );
    ini
}

/// 합성 예시 TIFF의 바이트를 만든다.
///
/// 리틀 엔디안 클래식 TIFF, 압축 없는 스트립 하나, 8비트(회색 또는 회색 팔레트) 또는 16비트 회색,
/// 태그 34682(FEI_HELIOS)에 [`sample_ini`]의 장비 정보가 들어 있다.
pub fn sample_fei_tiff(spec: &SampleSpec) -> Vec<u8> {
    let spec = spec.normalized();
    let image = sample_pixels(&spec);
    let ini = sample_ini(&spec);
    // 해상도 태그: 1cm ÷ 픽셀 크기(화소/cm).
    let per_cm = (10_000_000_000_u64 / PIXEL_PM) as u32;
    let options = WriteOptions {
        rows_per_strip: None,
        palette: spec.palette.then_some(Palette::GrayRamp),
        white_is_zero: false,
        resolution: Some(Resolution {
            x: (per_cm, 1),
            y: (per_cm, 1),
            unit: 3,
        }),
        extra_tags: vec![ExtraTag::ascii(crate::fei::TAG_FEI_HELIOS, &ini)],
    };
    let written = if spec.bits == 16 {
        write_tiff(
            spec.width,
            spec.height,
            PixelData::Gray16(&image.data),
            &options,
        )
    } else {
        let bytes: Vec<u8> = image.data.iter().map(|&v| v as u8).collect();
        write_tiff(spec.width, spec.height, PixelData::Gray8(&bytes), &options)
    };
    // 맞춘 구성으로는 쓰기가 실패하지 않는다. 만에 하나 실패하면 빈 바이트를 돌려준다.
    written.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meters_are_written_in_exponent_form() {
        assert_eq!(meters_from_pm(3370), "3.37e-09");
        assert_eq!(meters_from_pm(3370 * 3072), "1.035264e-05");
        assert_eq!(meters_from_pm(3370 * 2048), "6.90176e-06");
        assert_eq!(meters_from_pm(1), "1e-12");
        assert_eq!(meters_from_pm(1_000_000_000_000), "1e+00");
        assert_eq!(meters_from_pm(0), "0");
        // 표준 실수 읽기로 되돌려도 같은 값이다.
        assert_eq!(
            meters_from_pm(3370 * 3072).parse::<f64>().unwrap(),
            1.035264e-05
        );
    }

    #[test]
    fn spec_is_normalized_and_databar_follows_the_fei_proportion() {
        let default = SampleSpec::default();
        assert_eq!(default.databar_height(), 140);
        assert_eq!(default.image_rows(), 2048);
        let spec = SampleSpec {
            width: 1536,
            height: 1094,
            ..default
        };
        assert_eq!((spec.databar_height(), spec.image_rows()), (70, 1024));
        let none = SampleSpec {
            with_databar: false,
            ..default
        };
        assert_eq!((none.databar_height(), none.image_rows()), (0, 2188));
        let odd = SampleSpec {
            width: 1,
            height: 1_000_000,
            bits: 12,
            palette: true,
            ..default
        }
        .normalized();
        assert_eq!(
            (odd.width, odd.height, odd.bits, odd.palette),
            (64, 8192, 8, true)
        );
        let sixteen = SampleSpec {
            bits: 16,
            ..default
        }
        .normalized();
        assert!(!sixteen.palette);
        // 아주 작거나 길쭉한 크기에서도 데이터 바는 높이의 3~20% 안이다.
        for (w, h) in [(64, 64), (8192, 64), (64, 8192), (300, 200)] {
            let s = SampleSpec {
                width: w,
                height: h,
                ..default
            };
            let bar = s.databar_height();
            assert!(bar * 100 >= h * 3, "{w}x{h}: {bar}");
            assert!(bar * 5 <= h, "{w}x{h}: {bar}");
        }
    }

    #[test]
    fn ini_follows_the_public_layout_order() {
        let ini = sample_ini(&SampleSpec::default());
        let sections: Vec<&str> = ini
            .lines()
            .filter(|l| l.starts_with('['))
            .map(|l| l.trim_matches(['[', ']']))
            .collect();
        assert_eq!(
            sections,
            vec![
                "User",
                "System",
                "Beam",
                "IBeam",
                "GIS",
                "Scan",
                "IScan",
                "Stage",
                "Image",
                "Vacuum",
                "Specimen",
                "Detectors",
                "CDEM",
                "Accessories",
                "PrivateFei"
            ]
        );
        assert!(ini.contains("SystemType=Helios 5 (synthetic sample)\r\n"));
        assert!(ini.contains("UserText=SAMPLE synthetic CD=512.3nm\r\n"));
        assert!(ini.contains("StageT=0.907571211037051\r\n"));
        assert!(ini.contains("PixelWidth=3.37e-09\r\n"));
        assert!(ini.contains("HFW=1.035264e-05\r\n"));
        assert!(ini.contains("ResolutionY=2048\r\n"));
        assert!(ini.contains("DatabarHeight=140\r\n"));
        assert!(ini.contains("TiltCorrectionIsOn=no\r\n"));
        assert!(ini.ends_with("\r\n"));
        // 실제 CD 항목 이름은 아직 모른다. CD라는 이름의 키를 지어내지 않는다.
        assert!(
            !ini.lines()
                .any(|l| l.to_ascii_lowercase().starts_with("cd"))
        );

        let case2 = sample_ini(&SampleSpec {
            case: SampleCase::Case2,
            ..SampleSpec::default()
        });
        assert!(case2.contains("\r\nStageT=0\r\n"));
        assert!(case2.contains("\r\nStageTa=0\r\n"));
        assert!(!case2.contains("TiltCorrection"));
    }

    #[test]
    fn pixels_are_deterministic_and_differ_between_cases() {
        let spec = SampleSpec {
            width: 200,
            height: 160,
            ..SampleSpec::default()
        };
        let a = sample_pixels(&spec);
        let b = sample_pixels(&spec);
        assert_eq!(a, b);
        assert_eq!(a.data.len(), 200 * 160);
        assert!(a.data.iter().all(|&v| v <= 255));
        let other = sample_pixels(&SampleSpec {
            case: SampleCase::Case2,
            ..spec
        });
        assert_ne!(a.data, other.data);
        assert_eq!(sample_fei_tiff(&spec), sample_fei_tiff(&spec));
    }

    #[test]
    fn databar_starts_with_a_bright_separator_row() {
        for bits in [8_u8, 16] {
            let spec = SampleSpec {
                width: 320,
                height: 240,
                bits,
                ..SampleSpec::default()
            };
            let image = sample_pixels(&spec);
            let top = spec.image_rows() as usize;
            let want = if bits == 16 {
                SEPARATOR_8BIT * 257
            } else {
                SEPARATOR_8BIT
            };
            let row = &image.data[top * 320..(top + 1) * 320];
            assert!(row.iter().all(|&v| v == want), "{bits}비트 구분선");
            // 구분선 바로 아래 행은 검은 바탕이다.
            assert!(image.data[(top + 1) * 320..(top + 2) * 320].contains(&0));
        }
    }

    #[test]
    fn pad_is_brighter_than_dielectric_and_has_many_grain_levels() {
        let spec = SampleSpec {
            width: 400,
            height: 300,
            with_databar: false,
            ..SampleSpec::default()
        };
        let image = sample_pixels(&spec);
        let at = |x: usize, y: usize| image.data[y * 400 + x];
        // 모서리는 절연막(42 ± 6), 가운데는 pad(85 이상 − 잡음 8).
        assert!((36..=48).contains(&at(5, 5)));
        assert!((36..=48).contains(&at(395, 295)));
        assert!(at(200, 150) >= 77);
        let mut levels: Vec<u16> = (100..300).map(|x| at(x, 150) / 16).collect();
        levels.sort_unstable();
        levels.dedup();
        assert!(levels.len() >= 4, "{levels:?}");
    }

    #[test]
    fn sixteen_bit_sample_uses_the_wide_range() {
        let spec = SampleSpec {
            width: 128,
            height: 128,
            bits: 16,
            ..SampleSpec::default()
        };
        let image = sample_pixels(&spec);
        assert_eq!(image.bits, 16);
        assert!(image.data.iter().any(|&v| v > 20_000));
        assert!(image.data.contains(&u16::MAX));
        assert!(image.data.contains(&0));
    }
}
