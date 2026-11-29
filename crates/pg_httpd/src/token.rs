//! 세션 토큰 만들기와, 걸리는 시간이 내용에 좌우되지 않는 비교.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 토큰마다 다른 입력을 만들어 주는 프로세스 전역 일련번호.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// 32자 16진수(128비트) 세션 토큰을 만든다. 부를 때마다 다른 값이 나온다.
///
/// # 난수를 어디서 얻는가
///
/// 외부 crate를 쓰지 않으므로 운영체제 난수를 직접 부를 수 없다. 대신 표준 라이브러리의
/// [`RandomState`]를 쓴다.
///
/// - `RandomState`는 스레드마다 처음 한 번 운영체제 난수 발생기에서 128비트 키 `(k0, k1)`을 받는다
///   (`HashMap`의 해시 충돌 공격을 막으려는 장치다).
/// - 같은 스레드에서 `RandomState::new()`를 다시 부르면 운영체제에 다시 묻지 않고 **`k0`만 1 늘린**
///   키를 돌려준다. 곧 "새로 만들 때마다 새 난수"가 아니다. 여러 개를 새로 만들어 하나씩 해시해도
///   비밀은 처음 받은 128비트 하나뿐이고, 키끼리는 1씩만 다르다.
/// - 그래서 여기서는 `RandomState`를 한 번만 만들고, 그 키 하나로 **서로 다른 입력** 두 개를 해시한
///   64비트 값 두 개를 이어 붙인다. 해시 함수(SipHash)는 키를 모르면 출력을 맞힐 수 없는
///   함수이므로, 입력만 다르면 두 값은 서로 상관없는 난수처럼 보인다.
/// - 입력에는 프로세스 전역 일련번호를 넣는다. 같은 스레드에서 같은 키로 연달아 불러도 입력이
///   달라서 토큰이 겹치지 않는다. 표준 라이브러리가 키를 1씩 늘리는 동작에는 기대지 않는다.
/// - 시각, 프로세스 번호, 스레드 번호, 스택 주소도 입력에 섞는다. 이 값들을 비밀로 치지는 않지만
///   섞어서 손해 볼 것은 없다.
///
/// 운영체제 난수를 쓰는 플랫폼(Windows, Linux, macOS)을 전제로 한다.
pub fn random_token() -> String {
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    // 키는 이 스레드가 처음 받은 운영체제 난수에서 나온다. 한 번만 만든다(위 설명 참고).
    let keyed = RandomState::new();
    let salt = Salt::collect(serial);
    // 앞 절반과 뒤 절반은 구분값이 달라 서로 다른 입력이 된다.
    let high = salt.digest(&keyed, 0x7067_5f68_7474_7064);
    let low = salt.digest(&keyed, 0x746f_6b65_6e5f_6c6f);
    format!("{high:016x}{low:016x}")
}

/// 토큰 한 개를 만들 때 해시에 넣는 입력.
struct Salt {
    serial: u64,
    nanos: u128,
    process: u32,
    stack: usize,
}

impl Salt {
    fn collect(serial: u64) -> Salt {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let marker = 0u8;
        Salt {
            serial,
            nanos,
            process: std::process::id(),
            // 지역 변수의 주소. 실행할 때마다 달라지는 값을 하나 더 섞는 용도다.
            stack: std::ptr::from_ref(&marker).addr(),
        }
    }

    fn digest(&self, keyed: &RandomState, domain: u64) -> u64 {
        let mut hasher = keyed.build_hasher();
        domain.hash(&mut hasher);
        self.serial.hash(&mut hasher);
        self.nanos.hash(&mut hasher);
        self.process.hash(&mut hasher);
        std::thread::current().id().hash(&mut hasher);
        self.stack.hash(&mut hasher);
        hasher.finish()
    }
}

/// 받은 값이 비밀 값과 같은지 본다. 걸리는 시간이 **내용**에 좌우되지 않는다.
///
/// 처음 다른 글자에서 멈추지 않고 비밀 값의 모든 바이트를 끝까지 본다. 길이가 다르면 `false`다.
/// 길이는 비밀이 아니므로(토큰은 늘 32자) 길이에 따라 시간이 달라지는 것은 괜찮다.
pub(crate) fn constant_time_eq(given: &[u8], secret: &[u8]) -> bool {
    let mut diff = given.len() ^ secret.len();
    for (index, &expected) in secret.iter().enumerate() {
        let got = given.get(index).copied().unwrap_or(0);
        diff |= usize::from(got ^ expected);
    }
    // 컴파일러가 중간에 빠져나가는 코드로 바꾸지 못하게 값을 감춘다.
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// 토큰 글자 수(16진수 32자 = 128비트).
    const TOKEN_LEN: usize = 32;

    #[test]
    fn token_is_32_lowercase_hex_chars() {
        for _ in 0..50 {
            let token = random_token();
            assert_eq!(token.len(), TOKEN_LEN, "{token}");
            assert!(
                token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{token}"
            );
        }
    }

    #[test]
    fn thousand_tokens_in_a_row_are_all_different() {
        let tokens: BTreeSet<String> = (0..1000).map(|_| random_token()).collect();
        assert_eq!(tokens.len(), 1000);
    }

    #[test]
    fn tokens_from_other_threads_are_different_too() {
        let mut all = BTreeSet::new();
        let handles: Vec<_> = (0..8)
            .map(|_| std::thread::spawn(|| (0..100).map(|_| random_token()).collect::<Vec<_>>()))
            .collect();
        for handle in handles {
            for token in handle.join().expect("토큰 스레드") {
                all.insert(token);
            }
        }
        assert_eq!(all.len(), 800);
    }

    #[test]
    fn both_halves_vary_and_bits_are_not_stuck() {
        // 1,000개를 모으면 128비트의 모든 자리에서 0과 1이 둘 다 나와야 한다.
        let mut ones = [0u32; 128];
        let mut highs = BTreeSet::new();
        let mut lows = BTreeSet::new();
        for _ in 0..1000 {
            let token = random_token();
            let value = u128::from_str_radix(&token, 16).expect("16진수");
            for (bit, count) in ones.iter_mut().enumerate() {
                *count += u32::from((value >> bit) & 1 == 1);
            }
            highs.insert(token[..16].to_string());
            lows.insert(token[16..].to_string());
        }
        assert_eq!(highs.len(), 1000);
        assert_eq!(lows.len(), 1000);
        for (bit, count) in ones.iter().enumerate() {
            // 고른 난수라면 500 근처다. 350~650 밖으로 나갈 확률은 무시할 만큼 작다.
            assert!(
                (350..=650).contains(count),
                "{bit}번 비트가 1인 횟수: {count}"
            );
        }
    }

    #[test]
    fn constant_time_eq_compares_whole_value() {
        assert!(constant_time_eq(b"abc123", b"abc123"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"abc124", b"abc123"));
        assert!(!constant_time_eq(b"xbc123", b"abc123"));
        assert!(!constant_time_eq(b"abc12", b"abc123"));
        assert!(!constant_time_eq(b"abc1234", b"abc123"));
        assert!(!constant_time_eq(b"", b"abc123"));
        assert!(!constant_time_eq(b"abc123", b""));
        // 끝에 0을 덧붙인 값이 같은 것으로 통과하면 안 된다.
        assert!(!constant_time_eq(b"abc123\0", b"abc123"));
        assert!(!constant_time_eq(b"abc12", b"abc12\0"));
    }
}
