//! 공용 기본 기능: JSON 값(직렬화·파싱), 글자 처리, 인코딩, 결정적 난수.
//!
//! 외부 crate 없이 표준 라이브러리만 쓴다. 이 crate의 모든 공개 함수는
//!
//! - 어떤 입력에도 panic하지 않고(잘못된 입력은 `Err`나 `None`으로 돌려준다),
//! - 같은 입력이면 플랫폼·스레드 수·실행 횟수에 상관없이 같은 결과를 낸다.
//!
//! | 모듈 | 내용 |
//! |------|------|
//! | [`json`] | JSON 값 [`Value`], 엄격한 파서, HTML에 넣어도 안전한 직렬화, 객체 빌더 [`Obj`] |
//! | [`text`] | HTML·URL 이스케이프, 쿼리 문자열, 유효 숫자 표기, 숫자 읽기·뽑기 |
//! | [`encode`] | base64, 16진수 |
//! | [`rng`] | 시험과 합성 이미지에 쓰는 결정적 난수(SplitMix64, Xoshiro256**) |
//!
//! ```
//! use pg_base::{Obj, Value};
//!
//! let reply = Obj::new()
//!     .put("width", 1024)
//!     .put("beam", "IBeam")
//!     .put_opt("cd_nm", None::<f64>) // None이면 이 키를 아예 넣지 않는다
//!     .build();
//! assert_eq!(reply.to_json(), r#"{"width":1024,"beam":"IBeam"}"#);
//!
//! let parsed = Value::parse(r#"{"tilt": 0.907571, "ok": true}"#).unwrap();
//! assert_eq!(parsed.get("tilt").and_then(Value::as_f64), Some(0.907571));
//! ```

pub mod encode;
pub mod json;
pub mod rng;
pub mod text;

pub use json::{JsonError, JsonErrorKind, Obj, Value};
