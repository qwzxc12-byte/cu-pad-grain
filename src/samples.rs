//! 합성 예시 TIFF(`pg_tiff::sample`)를 고르고 폴더에 쓴다.
//!
//! 회사 이미지 없이 프로그램이 동작하는지 볼 때 쓴다. 실제 장비 파일이 아니며 `[System] SystemType`에
//! `(synthetic sample)`이 붙어 있다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};

/// `--write-samples`가 쓰는 예시 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleFile {
    /// 파일 이름.
    pub name: &'static str,
    /// 구성.
    pub spec: SampleSpec,
    /// 한국어 설명.
    pub description: &'static str,
}

const SMALL_WIDTH: u32 = 1536;
const SMALL_HEIGHT: u32 = 1094;

/// `--write-samples`가 쓰는 예시 목록.
pub fn sample_files() -> Vec<SampleFile> {
    let default = SampleSpec::default();
    let small = |case, bits, with_databar| SampleSpec {
        case,
        width: SMALL_WIDTH,
        height: SMALL_HEIGHT,
        with_databar,
        bits,
        palette: false,
    };
    vec![
        SampleFile {
            name: "sample_case1_8bit_databar.tif",
            spec: SampleSpec {
                case: SampleCase::Case1,
                ..default
            },
            description: "CASE 1(스테이지 52°) · 3072x2188 · 8비트 회색 팔레트 · 데이터 바 있음",
        },
        SampleFile {
            name: "sample_case2_8bit_databar.tif",
            spec: SampleSpec {
                case: SampleCase::Case2,
                ..default
            },
            description: "CASE 2(스테이지 0°) · 3072x2188 · 8비트 회색 팔레트 · 데이터 바 있음",
        },
        SampleFile {
            name: "sample_case1_8bit_nodatabar.tif",
            spec: small(SampleCase::Case1, 8, false),
            description: "CASE 1 · 1536x1094 · 8비트 회색 · 데이터 바 없음",
        },
        SampleFile {
            name: "sample_case2_16bit_databar.tif",
            spec: small(SampleCase::Case2, 16, true),
            description: "CASE 2 · 1536x1094 · 16비트 회색 · 데이터 바 있음",
        },
        SampleFile {
            name: "sample_case1_16bit_nodatabar.tif",
            spec: small(SampleCase::Case1, 16, false),
            description: "CASE 1 · 1536x1094 · 16비트 회색 · 데이터 바 없음",
        },
    ]
}

/// 예시를 `dir`에 쓴다(폴더가 없으면 만든다). 쓴 파일 경로와 설명을 돌려준다.
pub fn write_samples(dir: &Path) -> io::Result<Vec<(PathBuf, &'static str)>> {
    fs::create_dir_all(dir)?;
    let mut written = Vec::new();
    for sample in sample_files() {
        let path = dir.join(sample.name);
        fs::write(&path, sample_fei_tiff(&sample.spec))?;
        written.push((path, sample.description));
    }
    Ok(written)
}

/// `/api/sample?kind=`의 값으로 예시를 만든다: (파일 이름, 바이트). 모르는 값이면 `None`.
pub fn sample_for_kind(kind: &str) -> Option<(String, Vec<u8>)> {
    let case = match kind.trim().to_ascii_lowercase().as_str() {
        "case1" => SampleCase::Case1,
        "case2" => SampleCase::Case2,
        _ => return None,
    };
    let name = match case {
        SampleCase::Case1 => "합성예시_CASE1.tif",
        SampleCase::Case2 => "합성예시_CASE2.tif",
    };
    let spec = SampleSpec {
        case,
        ..SampleSpec::default()
    };
    Some((name.to_string(), sample_fei_tiff(&spec)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_list_covers_cases_bits_and_databar() {
        let list = sample_files();
        let has = |case, bits, bar| {
            list.iter().any(|s| {
                let spec = s.spec.normalized();
                spec.case == case && spec.bits == bits && spec.with_databar == bar
            })
        };
        assert!(has(SampleCase::Case1, 8, true));
        assert!(has(SampleCase::Case2, 8, true));
        assert!(has(SampleCase::Case1, 8, false));
        assert!(has(SampleCase::Case2, 16, true));
        assert!(has(SampleCase::Case1, 16, false));
        let mut names: Vec<&str> = list.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.len());
    }

    #[test]
    fn kinds_are_case_insensitive_and_unknown_is_none() {
        assert_eq!(
            sample_for_kind("CASE1").map(|s| s.0).as_deref(),
            Some("합성예시_CASE1.tif")
        );
        assert!(sample_for_kind("case3").is_none());
        assert!(sample_for_kind("").is_none());
    }
}
