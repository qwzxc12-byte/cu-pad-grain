//! 예시 자료("예시 이미지로 해 보기")와 시험용 합성 TIFF.
//!
//! 합성 이미지(pg_synth)를 장비 정보(pg_tiff의 합성 예시 INI)가 든 TIFF로 만든다. 장비 정보의 `SystemType`에
//! `(synthetic sample)`이 들어 있어 화면과 보고서에 합성 예시로 표시된다. 실제 장비가 만든 파일이 아니다.
//! 같은 입력이면 늘 같은 바이트가 나온다.
//!
//! 예시 묶음: CASE 1 접합 쌍, 조건 2개(grain 크기가 다름) x 3장.

use pg_synth::{Layout, Preset, SynthSpec, generate};
use pg_tiff::sample::{SampleCase, SampleSpec, sample_ini};
use pg_tiff::write::{ExtraTag, PixelData, WriteOptions, write_tiff};

use crate::error::{SessionError, SessionResult};
use crate::session::Session;

/// 예시 조건 이름(폴더 이름).
pub const EXAMPLE_CONDITIONS: [&str; 2] = ["예시 조건 A", "예시 조건 B"];
/// 조건마다 장수.
pub const EXAMPLE_PER_CONDITION: usize = 3;

/// 장비 정보를 어떻게 넣을지(시험용).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaMode {
    /// 모두 넣는다.
    Full,
    /// 장비 정보 태그를 넣지 않는다(다른 프로그램으로 다시 저장한 경우).
    None,
    /// 스테이지 기울기 줄을 뺀다(CASE를 물어야 한다).
    NoTilt,
    /// 화소 크기·시야 줄을 뺀다(화소 크기를 물어야 한다).
    NoPixel,
    /// 전자빔으로 찍은 것으로 적는다(촬영 조건 다름으로 빠진다).
    ElectronBeam,
}

/// 합성 TIFF 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct SynthTiffSpec {
    /// CASE.
    pub case2: bool,
    /// 접합 쌍인지(아니면 단독 pad).
    pub bonded: bool,
    /// 난수 씨앗.
    pub seed: u64,
    /// 평균 grain 크기(nm).
    pub grain_nm: f64,
    /// 폭(화소).
    pub width: u32,
    /// TIFF 높이(데이터 바 포함).
    pub total_height: u32,
    /// 촬영 날짜(장비 정보 `[User] Date`).
    pub date: String,
    /// 촬영 시각(`[User] Time`).
    pub time: String,
    /// 장비 정보.
    pub meta: MetaMode,
}

impl Default for SynthTiffSpec {
    fn default() -> Self {
        SynthTiffSpec {
            case2: false,
            bonded: true,
            seed: 1,
            grain_nm: 300.0,
            width: 768,
            total_height: 547,
            date: "11/27/2026".to_string(),
            time: "10:15:30 AM".to_string(),
            meta: MetaMode::Full,
        }
    }
}

/// 만든 합성 TIFF와 그 답(시험에서 윤곽·접합선을 맞출 때 쓴다).
#[derive(Debug, Clone, PartialEq)]
pub struct SynthTiff {
    /// TIFF 바이트.
    pub bytes: Vec<u8>,
    /// 답의 Cu 윤곽(화소 좌표, 데이터 바를 잘라 낸 영상 기준).
    pub outline: Vec<(f64, f64)>,
    /// 답의 접합선 `(y0, slope)`(접합 쌍만).
    pub bond: Option<(f64, f64)>,
    /// 가로 화소 크기(nm).
    pub px_nm: f64,
}

/// 미터 값을 장비 정보 꼴의 지수 표기로.
fn meters(v: f64) -> String {
    format!("{v:e}")
}

/// 합성 TIFF를 만든다.
pub fn synthetic_tiff(t: &SynthTiffSpec) -> SessionResult<SynthTiff> {
    let sample = SampleSpec {
        case: if t.case2 {
            SampleCase::Case2
        } else {
            SampleCase::Case1
        },
        width: t.width,
        height: t.total_height,
        with_databar: true,
        bits: 8,
        palette: false,
    }
    .normalized();
    let bar = sample.databar_height() as usize;
    let rows = sample.image_rows() as usize;
    let w = sample.width as usize;
    let case = if t.case2 {
        pg_synth::Case::Case2
    } else {
        pg_synth::Case::Case1
    };
    let layout = if t.bonded {
        Layout::Bonded
    } else {
        Layout::Single
    };
    let mut spec = SynthSpec::preset(Preset::Normal, layout, case, t.seed, w, rows);
    spec.grain.mean_size_nm = t.grain_nm;
    spec.databar_px = bar;
    let img = generate(&spec)
        .map_err(|e| SessionError::internal(format!("합성 이미지를 만들지 못했습니다: {e}")))?;
    let px_m = spec.px_nm * 1e-9;
    let cd_nm = if t.bonded {
        spec.upper.width_nm.max(spec.lower.width_nm)
    } else {
        spec.single.width_nm
    };
    let ini = sample_ini(&sample);
    let mut text = String::with_capacity(ini.len() + 64);
    for line in ini.split("\r\n") {
        if line.is_empty() {
            text.push_str("\r\n");
            continue;
        }
        let (key, _) = line.split_once('=').unwrap_or((line, ""));
        let drop = match t.meta {
            MetaMode::NoTilt => matches!(key, "StageT" | "StageTa" | "StageTb"),
            MetaMode::NoPixel => matches!(
                key,
                "PixelWidth" | "PixelHeight" | "HFW" | "VFW" | "HorFieldsize" | "VerFieldsize"
            ),
            _ => false,
        };
        if drop {
            continue;
        }
        let replaced = match key {
            "PixelWidth" | "PixelHeight" => Some(meters(px_m)),
            "HFW" | "HorFieldsize" => Some(meters(px_m * w as f64)),
            "VFW" | "VerFieldsize" => Some(meters(px_m * rows as f64)),
            "UserText" => Some(format!("SAMPLE synthetic CD={cd_nm:.0}nm")),
            "Date" => Some(t.date.clone()),
            "Time" => Some(t.time.clone()),
            "Beam" if t.meta == MetaMode::ElectronBeam => Some("EBeam".to_string()),
            _ => None,
        };
        match replaced {
            Some(v) => {
                text.push_str(key);
                text.push('=');
                text.push_str(&v);
            }
            None => text.push_str(line),
        }
        text.push_str("\r\n");
    }
    while text.ends_with("\r\n\r\n") {
        text.truncate(text.len() - 2);
    }
    let options = WriteOptions {
        extra_tags: if t.meta == MetaMode::None {
            Vec::new()
        } else {
            vec![ExtraTag::ascii(pg_tiff::fei::TAG_FEI_HELIOS, &text)]
        },
        ..WriteOptions::default()
    };
    let h = u32::try_from(img.gray8.h)
        .map_err(|_| SessionError::internal("합성 이미지가 너무 큽니다."))?;
    let bytes = write_tiff(sample.width, h, PixelData::Gray8(&img.gray8.data), &options)
        .map_err(|e| SessionError::internal(format!("합성 TIFF를 쓰지 못했습니다: {e}")))?;
    Ok(SynthTiff {
        bytes,
        outline: img.truth.cu_outline.clone(),
        bond: img.truth.bond_line.map(|l| (l.y0, l.slope)),
        px_nm: spec.px_nm,
    })
}

/// 예시 TIFF 하나. 돌려주는 값: (상대 경로, 바이트).
pub fn example_tiff(cond: usize, index: usize) -> SessionResult<(String, Vec<u8>)> {
    let cond = cond.min(EXAMPLE_CONDITIONS.len() - 1);
    let spec = SynthTiffSpec {
        seed: 0x5EED_0000_u64 + (cond as u64) * 100 + index as u64,
        grain_nm: if cond == 0 { 330.0 } else { 230.0 },
        date: format!("11/{:02}/2026", 10 + cond * 5 + index),
        time: format!("{:02}:{:02}:00 AM", 9 + index, 10 * cond),
        ..SynthTiffSpec::default()
    };
    let t = synthetic_tiff(&spec)?;
    let name = format!(
        "{}/예시_{}_{}.tif",
        EXAMPLE_CONDITIONS[cond],
        if cond == 0 { "A" } else { "B" },
        index + 1
    );
    Ok((name, t.bytes))
}

/// 예시 TIFF 묶음(조건 2개 x 3장).
pub fn example_set() -> SessionResult<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for c in 0..EXAMPLE_CONDITIONS.len() {
        for i in 0..EXAMPLE_PER_CONDITION {
            out.push(example_tiff(c, i)?);
        }
    }
    Ok(out)
}

impl Session {
    /// 예시 이미지를 올린 것처럼 넣는다(1 입력 단계만). 돌려주는 값: 넣은 이미지 id.
    pub fn load_example(&mut self) -> SessionResult<Vec<String>> {
        if self.stage != crate::model::Stage::Collect {
            return Err(SessionError::wrong_stage(
                "예시 이미지는 '1 입력' 단계에서만 넣을 수 있습니다.",
            ));
        }
        let set = example_set()?;
        let mut ids = Vec::new();
        for (path, bytes) in set {
            let file = path.rsplit('/').next().unwrap_or(&path).to_string();
            ids.push(self.upload(&bytes, &file, &path)?);
        }
        self.example_loaded = true;
        Ok(ids)
    }

    /// 예시 자료를 넣었다고 표시한다(예시 TIFF를 잠금 밖에서 만들어 [`Session::add_prepared`]로 넣은 경우).
    pub fn mark_example_loaded(&mut self) {
        self.example_loaded = true;
    }
}
