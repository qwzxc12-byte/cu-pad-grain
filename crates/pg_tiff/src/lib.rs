//! TIFF·BigTIFF 구조 읽기, 화소 디코드, FEI(Thermo Fisher) 장비 정보 읽기, 시험용 TIFF 쓰기.
//!
//! 외부 crate 없이 표준 라이브러리와 `pg_codec`(압축 해제)만 쓴다. 확인 exe(`fib-tiff-inspector`)와
//! 본 프로그램이 같은 코드를 쓴다.
//!
//! 입력은 언제나 파일 전체 바이트(`&[u8]`)다. 어떤 바이트열에도 panic하지 않고, 입력 길이에 비례하는
//! 수준을 넘는 메모리를 쓰지 않는다. 같은 입력에는 같은 결과가 나온다.
//!
//! # 쓰는 순서
//!
//! ```
//! use pg_tiff::sample::{SampleSpec, sample_fei_tiff};
//!
//! // 회사 이미지 대신 합성 예시를 쓴다.
//! let bytes = sample_fei_tiff(&SampleSpec { width: 256, height: 192, ..SampleSpec::default() });
//!
//! // 1) 구조: 쪽, 태그, 경고.
//! let file = pg_tiff::parse(&bytes).unwrap();
//! assert_eq!(file.structure_line(), "TIFF(II) 1쪽 · 256x192 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개");
//!
//! // 2) 장비 정보: 메타 블록, 값과 출처, CASE 잠정 추정, 픽셀 크기.
//! let fei = pg_tiff::fei::read_fei(&file);
//! assert_eq!(fei.case.guess, pg_tiff::fei::CaseGuess::Case1);
//!
//! // 3) 화소: 주 영상을 디코드해 8비트 회색으로.
//! let raster = pg_tiff::decode_page(&bytes, &file, file.main_page_index()).unwrap();
//! let gray = raster.to_u8_percentile(pg_tiff::DEFAULT_LO_PERCENT, pg_tiff::DEFAULT_HI_PERCENT);
//!
//! // 4) 데이터 바: 화소로 본 추정과 장비 정보로 본 높이.
//! let bar = pg_tiff::estimate_databar(&gray.image).unwrap();
//! assert_eq!(Some(bar.height as u64), fei.databar.height);
//! ```

pub mod databar;
pub mod decode;
pub mod error;
pub mod fei;
pub mod parse;
pub mod rng;
pub mod sample;
pub mod tags;
pub mod text;
pub mod write;

pub use databar::{DatabarEstimate, estimate_databar};
pub use decode::{
    DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, DecodeOptions, Gray8, MAX_PIXELS, MAX_RASTER_BYTES,
    PaletteScale, Raster, RasterInfo, Windowed8, decode_ifd, decode_ifd_with, decode_page,
    decode_page_with,
};
pub use error::TiffError;
pub use parse::{
    ByteOrder, ChunkLayout, Entry, IfdKind, Limits, Page, TiffFile, Value, parse, parse_with_limits,
};
pub use text::{DecodedText, TextEncoding, decode_text};
