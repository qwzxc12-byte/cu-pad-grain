//! 주입할 수 있는 시계. 현재 시각은 기록용 표시(확정 시각, 뺀 시각 등)에만 쓰고 수치에는 쓰지 않는다.
//!
//! 시험에서는 [`FixedClock`]으로 시각을 고정해 결과 JSON이 실행마다 같게 한다.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pg_base::{Obj, Value};

/// 한 시점. 1970-01-01 00:00:00 UTC부터의 밀리초.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp {
    /// 1970-01-01 UTC부터의 밀리초.
    pub unix_ms: i64,
}

impl Timestamp {
    /// UTC 표기 `2026-11-27T01:15:30Z`.
    pub fn utc_text(self) -> String {
        let secs = self.unix_ms.div_euclid(1000);
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
            rem / 3600,
            (rem % 3600) / 60,
            rem % 60
        )
    }

    /// JSON: `{"unix_ms": 1795..., "utc": "2026-11-27T01:15:30Z"}`. 화면은 `unix_ms`로 이 PC의 지역 시각을 보인다.
    pub fn to_json(self) -> Value {
        Obj::new()
            .put("unix_ms", self.unix_ms)
            .put("utc", self.utc_text())
            .build()
    }
}

/// 날짜 수(1970-01-01부터)를 그레고리력 (년, 월, 일)로 바꾼다(Howard Hinnant의 civil_from_days).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 시계.
pub trait Clock: Send + Sync {
    /// 지금 시각.
    fn now(&self) -> Timestamp;
}

/// 이 PC의 시계.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        Timestamp { unix_ms: ms }
    }
}

/// 시험용 시계: 정한 시각에서 시작해 부를 때마다 `step_ms`씩 나아간다(0이면 멈춘 시계).
#[derive(Debug)]
pub struct FixedClock {
    next: AtomicI64,
    step_ms: i64,
}

impl FixedClock {
    /// `start_ms`에서 멈춘 시계.
    pub fn new(start_ms: i64) -> FixedClock {
        FixedClock::stepping(start_ms, 0)
    }

    /// `start_ms`에서 시작해 부를 때마다 `step_ms`씩 나아가는 시계.
    pub fn stepping(start_ms: i64, step_ms: i64) -> FixedClock {
        FixedClock {
            next: AtomicI64::new(start_ms),
            step_ms,
        }
    }
}

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        Timestamp {
            unix_ms: self.next.fetch_add(self.step_ms, Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_text_is_correct() {
        assert_eq!(Timestamp { unix_ms: 0 }.utc_text(), "1970-01-01T00:00:00Z");
        // 2026-11-27 01:15:30 UTC
        assert_eq!(
            Timestamp {
                unix_ms: 1_795_742_130_000
            }
            .utc_text(),
            "2026-11-27T01:15:30Z"
        );
        assert_eq!(
            Timestamp {
                unix_ms: 951_782_400_000
            }
            .utc_text(),
            "2000-02-29T00:00:00Z"
        );
        assert_eq!(
            Timestamp { unix_ms: -1000 }.utc_text(),
            "1969-12-31T23:59:59Z"
        );
    }

    #[test]
    fn fixed_clock_steps() {
        let c = FixedClock::stepping(10, 5);
        assert_eq!(c.now().unix_ms, 10);
        assert_eq!(c.now().unix_ms, 15);
        let s = FixedClock::new(7);
        assert_eq!(s.now(), s.now());
    }
}
