//! crate 안에서만 쓰는 작은 도우미.

/// `value`로 채운 길이 `n`의 버퍼. 메모리가 모자라면 프로그램을 죽이지 않고 `None`을 돌려준다.
pub(crate) fn try_vec<T: Copy>(n: usize, value: T) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, value);
    Some(v)
}

/// 화소 중심 `i + 0.5` (`i = 0..n`) 가운데 `c`보다 **작은** 것의 개수.
///
/// 곧 `i + 0.5 >= c`인 가장 작은 `i`이며(없으면 `n`), `c`가 NaN이면 0이다.
/// 다각형을 칠할 때 "화소 중심이 경계의 왼쪽(위쪽)인가"를 [`f64`] 비교 한 번과 똑같은 규칙으로
/// 정수 화소 번호로 옮기는 데 쓴다. 뺄셈의 반올림에 기대지 않도록 마지막에 비교로 바로잡는다.
pub(crate) fn centers_below(c: f64, n: usize) -> usize {
    if n == 0 || c.is_nan() || c <= 0.5 {
        return 0;
    }
    if c > (n - 1) as f64 + 0.5 {
        return n;
    }
    // 여기서는 0.5 < c <= n - 0.5 이므로 아래 변환이 넘치지 않는다.
    let mut i = (c - 0.5).ceil() as usize;
    if i > n {
        i = n;
    }
    while i > 0 && (i - 1) as f64 + 0.5 >= c {
        i -= 1;
    }
    while i < n && (i as f64 + 0.5) < c {
        i += 1;
    }
    i
}

/// 중앙값. 개수가 짝수면 가운데 두 값의 평균이다. 빈 조각이면 `None`.
/// 조각 안의 순서는 바뀐다. 값은 `total_cmp` 순서로 고르므로 NaN이 있어도 panic하지 않는다.
pub(crate) fn median_in_place(v: &mut [f64]) -> Option<f64> {
    let n = v.len();
    if n == 0 {
        return None;
    }
    let mid = n / 2;
    let (left, m, _) = v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    let hi = *m;
    if n % 2 == 1 {
        return Some(hi);
    }
    // 왼쪽 조각의 최댓값이 (mid-1)번째 순서 통계량이다.
    let mut lo = left[0];
    for &x in left.iter() {
        if x.total_cmp(&lo).is_gt() {
            lo = x;
        }
    }
    Some(lo + (hi - lo) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_below_matches_comparison() {
        // 정의 그대로 센 값과 같아야 한다.
        let cs = [
            f64::NAN,
            f64::NEG_INFINITY,
            -3.0,
            -0.5,
            0.0,
            0.25,
            0.5,
            0.5 + f64::EPSILON,
            0.75,
            1.0,
            1.5 - 1e-15,
            1.5,
            1.5 + 1e-15,
            2.0,
            6.5,
            7.49,
            7.5,
            7.51,
            8.0,
            1e300,
            f64::INFINITY,
        ];
        for n in [0usize, 1, 2, 8] {
            for &c in &cs {
                let want = (0..n).filter(|&i| (i as f64 + 0.5) < c).count();
                assert_eq!(centers_below(c, n), want, "c={c} n={n}");
            }
        }
    }

    #[test]
    fn median_small_cases() {
        assert_eq!(median_in_place(&mut []), None);
        assert_eq!(median_in_place(&mut [3.0]), Some(3.0));
        assert_eq!(median_in_place(&mut [3.0, 1.0]), Some(2.0));
        assert_eq!(median_in_place(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median_in_place(&mut [4.0, 1.0, 2.0, 8.0]), Some(3.0));
        // NaN이 섞여도 panic하지 않는다.
        assert!(median_in_place(&mut [f64::NAN, 1.0, 2.0]).is_some());
    }

    #[test]
    fn try_vec_reports_failure() {
        assert_eq!(try_vec(3, 7u8), Some(vec![7, 7, 7]));
        assert!(try_vec(usize::MAX, 0u8).is_none());
    }
}
