//! 1~5단계: 작업 영상, 잡음, 배경 씨앗과 번지기. Cu가 아닌 곳(가로로 고른 곳)을 가린다.

use super::*;

/// 작업 영상과 화소별 상태.
pub(super) struct Field {
    /// 폭.
    pub(super) w: usize,
    /// 높이.
    pub(super) h: usize,
    /// 줄무늬·잡음을 줄인 밝기(1/16 DN 단위, 0..=4080).
    pub(super) t: Vec<u16>,
    /// 0: 배경 아님, 1: 배경, 2: 고르지만 그 행의 배경과 밝기가 다른 곳(Cu 안의 섬),
    /// 4: 배경이지만 번지지 않는 씨앗(번지기가 끝나면 1로 바꾼다).
    pub(super) bg: Vec<u8>,
    /// 배경 화소가 물려받은 밝기 띠의 아래 끝(1/16 DN).
    pub(super) lo: Vec<u16>,
    /// 밝기 띠의 위 끝(1/16 DN).
    pub(super) hi: Vec<u16>,
}

/// 메모리가 모자라면 `None`을 돌려주는 버퍼 할당.
pub(super) fn try_vec<T: Copy>(n: usize, value: T) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, value);
    Some(v)
}

/// 작업 배율: 작업 영상의 폭과 화소 수가 한도 안에 드는 가장 작은 정수 배율.
pub(super) fn work_scale(w: usize, h: usize) -> usize {
    let mut s = w.div_ceil(WORK_MAX_W).max(1);
    while w.div_ceil(s).saturating_mul(h.div_ceil(s)) > WORK_MAX_PX {
        s += 1;
    }
    s
}

/// 작업 영상을 만든다: 원본 해상도에서 가로 중앙값(폭 5) → `s`x`s` 평균 → 가로·세로 1-2-1 평균.
pub(super) fn prepare(gray: &Gray8, s: usize) -> Option<Field> {
    let (w, h) = (gray.w, gray.h);
    let (ww, wh) = (w.div_ceil(s), h.div_ceil(s));
    let n = ww.checked_mul(wh)?;
    let mut mean = try_vec(n, 0u16)?;
    let mut acc = try_vec(ww, 0u64)?;
    let mut med = try_vec(w, 0u8)?;
    for wy in 0..wh {
        acc.fill(0);
        let (y0, y1) = (wy * s, ((wy + 1) * s).min(h));
        for y in y0..y1 {
            let src = &gray.data[y * w..(y + 1) * w];
            for (x, m) in med.iter_mut().enumerate() {
                let at = |k: usize| src[(x + k).saturating_sub(2).min(w - 1)];
                let mut v = [at(0), at(1), at(2), at(3), at(4)];
                v.sort_unstable();
                *m = v[2];
            }
            for (x, &v) in med.iter().enumerate() {
                acc[x / s] += u64::from(v);
            }
        }
        for (wx, &sum) in acc.iter().enumerate() {
            let cols = ((wx + 1) * s).min(w) - wx * s;
            let count = ((y1 - y0) * cols) as u64;
            mean[wy * ww + wx] = ((sum * 16 + count / 2) / count) as u16;
        }
    }
    // 가로 1-2-1.
    let mut tmp = try_vec(n, 0u16)?;
    for y in 0..wh {
        let row = &mean[y * ww..(y + 1) * ww];
        for x in 0..ww {
            let (l, r) = (row[x.saturating_sub(1)], row[(x + 1).min(ww - 1)]);
            tmp[y * ww + x] = (l + 2 * row[x] + r + 2) / 4;
        }
    }
    // 세로 1-2-1.
    let mut t = mean;
    for y in 0..wh {
        let (up, down) = (y.saturating_sub(1) * ww, (y + 1).min(wh - 1) * ww);
        for x in 0..ww {
            t[y * ww + x] = (tmp[up + x] + 2 * tmp[y * ww + x] + tmp[down + x] + 2) / 4;
        }
    }
    drop(tmp);
    Some(Field {
        w: ww,
        h: wh,
        t,
        bg: try_vec(n, 0u8)?,
        lo: try_vec(n, 0u16)?,
        hi: try_vec(n, 0u16)?,
    })
}

/// 값들의 `q`(0~1) 분위수. 값들의 순서는 바뀐다. 비어 있으면 0.
pub(super) fn pick(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let i = ((q * (values.len() - 1) as f64).round() as usize).min(values.len() - 1);
    *values.select_nth_unstable_by(i, f64::total_cmp).1
}

/// 잡음 시그마(DN)를 잰다. `row`는 한 행의 한 구간, `other`는 몇 줄 떨어진 행의 같은 구간이다(1/16 DN).
///
/// 같은 행에서 `lag`만큼 옆과의 차이, 떨어진 행의 같은 자리와의 차이(행 사이의 고른 밝기 차는 뺀다)를
/// 각각 중앙값으로 재서 작은 쪽을 쓴다. 잡음은 방향을 가리지 않지만 무늬는 한쪽으로 촘촘할 수 있고
/// (가로로 촘촘한 쌍정 띠, 세로로 촘촘한 나노쌍정), 무늬가 끼면 값이 커지기만 하기 때문이다.
/// grain 경계를 걸친 쌍은 일부뿐이라 Cu 안에서도 중앙값에는 잡음만 남는다.
pub(super) fn noise_sigma(row: &[u16], other: &[u16], lag: usize, buf: &mut Vec<f64>) -> f64 {
    // 차이의 절댓값의 중앙값 = 0.6745 * sqrt(2) * 시그마.
    const SCALE: f64 = 16.0 * 0.6745 * std::f64::consts::SQRT_2;
    buf.clear();
    buf.extend(
        row.iter()
            .zip(row.iter().skip(lag))
            .map(|(&p, &q)| f64::from(q.abs_diff(p))),
    );
    let side = pick(buf, 0.5);
    buf.clear();
    buf.extend(
        row.iter()
            .zip(other)
            .map(|(&p, &q)| f64::from(q) - f64::from(p)),
    );
    let shift = pick(buf, 0.5);
    buf.iter_mut().for_each(|v| *v = (*v - shift).abs());
    let down = pick(buf, 0.5);
    side.min(down) / SCALE
}

/// 영상 전체에서 잰 밝기별 잡음 분산. 밝기 띠의 폭을 정하는 데 쓴다.
///
/// 구간 하나에서 잰 잡음은 그 구간이 촘촘한 무늬(쌍정 띠 등)가 있는 Cu면 무늬만큼 부풀어 있다. 띠를 그 값으로
/// 잡으면 Cu 안에서 번진 것이 Cu 면을 넘어 바깥 배경과 이어진다. 그래서 띠는 영상에서 가장 조용한 곳의
/// 흔들림(검출기 잡음)으로 잡는다. 잡음 분산은 밝기에 따라 거의 직선으로 늘므로(shot noise), 밝기 칸마다 잰
/// 값 가운데 낮은 것들을 이은 아래쪽 볼록 껍질을 쓴다. 무늬로 부푼 칸은 껍질 위에 놓여 버려진다.
pub(super) struct NoiseCurve {
    /// (밝기 DN, 분산 DN²) 꼭짓점. 밝기 순이고 아래로 볼록하다.
    pub(super) pts: Vec<(f64, f64)>,
}

impl NoiseCurve {
    /// 밝기 칸 수(칸 하나는 8 DN).
    const BINS: usize = 32;
    /// 차이를 세는 칸 수(칸 하나는 1/16 DN, 32 DN까지).
    const LEVELS: usize = 512;

    /// 작업 영상에서 잰다. 화소마다 `NOISE_LAG`만큼 옆·아래 화소와의 차이를 밝기 칸별로 모으고,
    /// 칸마다 두 방향 중앙값 가운데 작은 쪽을 그 밝기의 잡음으로 본다(무늬는 한쪽으로 촘촘할 수 있다).
    pub(super) fn measure(f: &Field) -> Option<NoiseCurve> {
        let (w, h) = (f.w, f.h);
        let mut hist = try_vec(2 * Self::BINS * Self::LEVELS, 0u32)?;
        for y in 0..h {
            for x in 0..w {
                let v = f.t[y * w + x];
                let mut add = |dir: usize, other: u16| {
                    // 칸은 두 화소의 평균 밝기로 고른다. 한 화소의 밝기로 고르면 드문 밝기의 칸에는
                    // 잡음으로 그쪽에 튄 화소만 모여 차이가 부풀어 보인다.
                    let slot = ((usize::from(v) + usize::from(other)) * Self::BINS / 8192)
                        .min(Self::BINS - 1);
                    let d = usize::from(v.abs_diff(other)).min(Self::LEVELS - 1);
                    // 차이가 정확히 0인 쌍은 세지 않는다. 검출기 신호가 아닌 곳(데이터 바, 글자, 포화된 곳)은
                    // 잡음이 아예 없어서, 세면 그 밝기 둘레의 잡음을 0으로 끌어내린다.
                    if d > 0 {
                        hist[(slot * 2 + dir) * Self::LEVELS + d] += 1;
                    }
                };
                if x + NOISE_LAG < w {
                    add(0, f.t[y * w + x + NOISE_LAG]);
                }
                if y + ROW_LAG < h {
                    add(1, f.t[(y + ROW_LAG) * w + x]);
                }
            }
        }
        // 칸에 든 쌍이 너무 적으면 믿지 않는다.
        let need = (w * h / 500).max(64) as u32;
        let mut pts: Vec<(f64, f64)> = Vec::new();
        // 가장 밝은 칸은 뺀다. 255에서 잘린(포화된) 곳은 잡음이 눌려 있어 다른 밝기의 잡음까지 낮춰 잡게 만든다.
        for bin in 0..Self::BINS - 1 {
            let mut best: Option<f64> = None;
            for dir in 0..2 {
                let levels = &hist[(bin * 2 + dir) * Self::LEVELS..][..Self::LEVELS];
                let total: u32 = levels.iter().sum();
                if total < need {
                    continue;
                }
                let mut acc = 0u32;
                let median = levels
                    .iter()
                    .position(|&c| {
                        acc += c;
                        acc * 2 >= total
                    })
                    .unwrap_or(0);
                // 차이의 절댓값의 중앙값 = 0.6745 * sqrt(2) * 시그마.
                let sigma = median as f64 / 16.0 / (0.6745 * std::f64::consts::SQRT_2);
                best = Some(best.map_or(sigma, |b: f64| b.min(sigma)));
            }
            if let Some(sigma) = best {
                let point = ((bin * 8 + 4) as f64, sigma * sigma);
                // 아래쪽 볼록 껍질: 새 점을 넣기 전에 껍질 위로 솟은 앞 점들을 뺀다.
                while pts.len() >= 2 {
                    let (a, b) = (pts[pts.len() - 2], pts[pts.len() - 1]);
                    let cross = (b.0 - a.0) * (point.1 - a.1) - (b.1 - a.1) * (point.0 - a.0);
                    if cross > 0.0 {
                        break;
                    }
                    pts.pop();
                }
                pts.push(point);
            }
        }
        // 잡음은 어두울수록 작다. 어두운 쪽 끝에서 오히려 큰 값은 무늬(pore 가장자리 등)이므로 버린다.
        let head = (0..pts.len().saturating_sub(1))
            .take_while(|&i| pts[i + 1].1 <= pts[i].1)
            .count();
        pts.drain(..head);
        Some(NoiseCurve { pts })
    }

    /// 밝기 `v`(DN)에서의 잡음 시그마(DN). 잰 범위 밖에서는 가장 가까운 끝의 값이다.
    pub(super) fn sigma(&self, v: f64) -> f64 {
        let Some(&(v0, var0)) = self.pts.first() else {
            return 0.0;
        };
        let mut prev = (v0, var0);
        for &(x, var) in &self.pts {
            if v <= x {
                let t = if x > prev.0 {
                    ((v - prev.0) / (x - prev.0)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                return (prev.1 + t * (var - prev.1)).max(0.0).sqrt();
            }
            prev = (x, var);
        }
        prev.1.max(0.0).sqrt()
    }
}

/// 고른 구간 하나: 구간 안의 밝기 직선과 밝기 띠.
pub(super) struct Flat {
    /// 구간 왼쪽 1/3의 가운데(`xl`)에서의 밝기(DN).
    pub(super) left: f64,
    /// 화소마다의 밝기 변화(DN).
    pub(super) slope: f64,
    /// 왼쪽 1/3의 가운데 자리(구간 안 화소 번호).
    pub(super) xl: f64,
    /// 밝기 띠의 반폭(DN).
    pub(super) half: f64,
    /// 배경 표시: 1이면 번지는 씨앗, 4면 번지지 않는 씨앗.
    pub(super) mark: u8,
}

impl Flat {
    /// 구간 안 `k`번째 화소 자리의 직선 밝기(DN).
    pub(super) fn trend(&self, k: usize) -> f64 {
        self.left + self.slope * (k as f64 - self.xl)
    }
}

/// 행 `y`의 구간 `[a, a + n)`가 가로로 고른지 본다. 고르면 그 구간의 밝기 직선과 띠를 돌려준다.
/// `y2`는 잡음을 재는 데 쓰는 몇 줄 떨어진 행이다.
///
/// 퍼짐은 구간 양 끝 1/3의 중앙값을 이은 직선(천천히 변하는 밝기)을 빼고 남은 값의 10%~90% 폭이다.
/// 구간의 1/10쯤은 다른 것(굵은 커튼 줄, 먼지, 옆 재질)이 섞여도 된다.
/// Cu에서는 이 퍼짐이 잡음보다 훨씬 크고, 고른 재질에서는 둘이 같은 수준(잡음 시그마의 2.56배)이다.
/// 잡음을 그 구간에서 재므로 잔무늬가 고르게 깔린 재질(거친 보호층)도 고른 곳으로 본다.
pub(super) fn flat_fit(
    f: &Field,
    curve: &NoiseCurve,
    buf: &mut Vec<f64>,
    (y, y2): (usize, usize),
    (a, n): (usize, usize),
    p: &CuRoiParams,
) -> Option<Flat> {
    let w = f.w;
    let row = &f.t[y * w + a..y * w + a + n];
    let third = (n / 3).max(1);
    let mut median = |part: &[u16]| {
        buf.clear();
        buf.extend(part.iter().map(|&v| f64::from(v) / 16.0));
        pick(buf, 0.5)
    };
    let (left, right) = (median(&row[..third]), median(&row[n - third..]));
    let (xl, xr) = (
        (third as f64 - 1.0) / 2.0,
        n as f64 - 1.0 - (third as f64 - 1.0) / 2.0,
    );
    let slope = if xr > xl {
        (right - left) / (xr - xl)
    } else {
        0.0
    };
    let mut fit = Flat {
        left,
        slope,
        xl,
        half: 0.0,
        mark: 1,
    };
    buf.clear();
    buf.extend(
        row.iter()
            .enumerate()
            .map(|(k, &v)| f64::from(v) / 16.0 - fit.trend(k)),
    );
    let spread = pick(buf, 0.9) - pick(buf, 0.1);
    let sigma = noise_sigma(row, &f.t[y2 * w + a..y2 * w + a + n], NOISE_LAG, buf);
    if spread > p.flat_factor * 2.563 * sigma + FLAT_FLOOR_DN {
        return None;
    }
    // 밝기 띠: 같은 직선에서 잡음의 몇 배까지. 잡음은 이 구간에서 잰 값을 쓰되 그 밝기의 검출기 잡음을 넘지 않게 한다
    // (촘촘한 무늬가 있는 Cu가 고른 곳으로 잘못 걸렸을 때 띠가 무늬만큼 넓어지지 않도록).
    fit.half = p.band_sigmas * sigma.min(curve.sigma((left + right) / 2.0)) + 1.0;
    // 세로로 밝기가 바뀌는 중인 행(층과 층 사이, 아래로 갈수록 어두워지는 보호층 밑)은 배경으로 표시만 하고
    // 번지게 하지는 않는다(4). 그런 행의 띠는 Cu 옆벽의 흐려진 경계에도 같은 밝기가 있어서, 번지면 옆벽을 타고
    // 내려가 벽 안팎을 이어 버린다.
    let (up, down) = (y.saturating_sub(1), (y + 1).min(f.h - 1));
    buf.clear();
    buf.extend(
        (0..n).map(|k| (f64::from(f.t[down * w + a + k]) - f64::from(f.t[up * w + a + k])) / 16.0),
    );
    if pick(buf, 0.5).abs() > fit.half {
        fit.mark = 4;
    }
    Some(fit)
}

/// 고른 구간 `[a, a + n)`(행 `y`)에서 띠 안에 든 화소를 배경 씨앗으로 표시한다. 여러 구간에 걸친 화소는 띠를 합친다.
pub(super) fn mark_flat(f: &mut Field, y: usize, (a, n): (usize, usize), fit: &Flat) {
    let w = f.w;
    for k in 0..n {
        let t = fit.trend(k);
        let i = y * w + a + k;
        if (f64::from(f.t[i]) / 16.0 - t).abs() > fit.half {
            continue;
        }
        let lo = ((t - fit.half) * 16.0).round().clamp(0.0, 4095.0) as u16;
        let hi = ((t + fit.half) * 16.0).round().clamp(0.0, 4095.0) as u16;
        if f.bg[i] == 0 {
            f.bg[i] = fit.mark;
            f.lo[i] = lo;
            f.hi[i] = hi;
        } else {
            f.bg[i] = f.bg[i].min(fit.mark);
            f.lo[i] = f.lo[i].min(lo);
            f.hi[i] = f.hi[i].max(hi);
        }
    }
}

/// 배경 씨앗을 표시한다.
///
/// - 모든 행을 길이 `len`의 구간으로 훑는다. 구간은 `len / 4`씩 옮기고 마지막 구간은 오른쪽 끝에 맞춘다.
/// - 행의 왼쪽 끝과 오른쪽 끝의 짧은 구간(`MIN_WINDOW`)이 둘 다 고르고 밝기가 같으면 그 둘도 씨앗이다.
///   단면의 층은 가로로 영상 끝까지 이어지므로, 구조물이 영상을 거의 채워 양옆 배경이 `len`보다 좁을 때도
///   같은 층이 양 끝에 보인다. Cu가 영상 끝에 닿은 행에서는 양 끝의 grain 밝기가 서로 달라 걸리지 않는다.
pub(super) fn seed_rows(f: &mut Field, len: usize, p: &CuRoiParams) -> Option<()> {
    let (w, h) = (f.w, f.h);
    let curve = NoiseCurve::measure(f)?;
    let mut buf: Vec<f64> = Vec::new();
    buf.try_reserve_exact(w).ok()?;
    let stride = (len / 4).max(1);
    let end = MIN_WINDOW.min(len);
    for y in 0..h {
        let y2 = if y + ROW_LAG < h {
            y + ROW_LAG
        } else {
            y - ROW_LAG
        };
        let mut a = 0;
        loop {
            let last = a + len >= w;
            let start = if last { w - len } else { a };
            if let Some(fit) = flat_fit(f, &curve, &mut buf, (y, y2), (start, len), p) {
                mark_flat(f, y, (start, len), &fit);
            }
            if last {
                break;
            }
            a += stride;
        }
        if w >= 2 * end {
            let l = flat_fit(f, &curve, &mut buf, (y, y2), (0, end), p);
            let r = flat_fit(f, &curve, &mut buf, (y, y2), (w - end, end), p);
            if let (Some(l), Some(r)) = (l, r) {
                let mid = end / 2;
                if (l.trend(mid) - r.trend(mid)).abs() <= l.half.max(r.half) {
                    mark_flat(f, y, (0, end), &l);
                    mark_flat(f, y, (w - end, end), &r);
                }
            }
        }
    }
    Some(())
}

/// 화소 `p`의 위·아래·왼쪽·오른쪽 이웃.
pub(super) fn around(p: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (p % w, p / w);
    [
        (x > 0).then(|| p - 1),
        (x + 1 < w).then(|| p + 1),
        (y > 0).then(|| p - w),
        (y + 1 < h).then(|| p + w),
    ]
    .into_iter()
    .flatten()
}

/// 배경을 이웃으로 넓힌다. `accept(f, p, q)`가 참이면 배경 화소 `p`의 이웃 `q`를 배경으로 삼고 띠를 물려준다.
/// 화소를 훑는 순서와 이웃을 보는 순서가 정해져 있어 결과가 늘 같다.
pub(super) fn grow<F: Fn(&Field, usize, usize) -> bool>(
    f: &mut Field,
    queue: &mut Vec<u32>,
    accept: F,
) {
    let (w, h) = (f.w, f.h);
    queue.clear();
    queue.extend((0..w * h).filter(|&i| f.bg[i] == 1).map(|i| i as u32));
    let mut head = 0;
    while head < queue.len() {
        let p = queue[head] as usize;
        head += 1;
        for q in around(p, w, h) {
            if f.bg[q] != 1 && accept(f, p, q) {
                f.bg[q] = 1;
                f.lo[q] = f.lo[p];
                f.hi[q] = f.hi[p];
                queue.push(q as u32);
            }
        }
    }
}

/// 행마다 배경을 가려, 배경이 아닌 고른 곳을 섬(2)으로 바꾼다.
///
/// 단면에서 재질은 가로로 긴 층이므로, 어느 높이에서든 영상 왼쪽·오른쪽 끝에 보이는 고른 곳이 그 높이의
/// 배경 재질이다. 같은 행에서 그것과 밝기 띠가 겹치는 고른 곳(pad 사이의 절연막, 굵은 줄 너머의 같은 층)도
/// 배경이다. 그 밖의 고른 곳, 곧 그 행의 배경과 밝기가 다른데 고르게 보이는 곳은 Cu 안에서 밝기가 비슷한
/// grain이 길게 이어진 것이므로 Cu로 되돌린다. 위쪽 층과 밝기가 같아 경계가 안 보이는 Cu도 이렇게 가려진다.
pub(super) fn keep_row_background(f: &mut Field) {
    let (w, h) = (f.w, f.h);
    // 이웃한 두 고른 화소가 한 줄로 이어지는지: 띠의 가운데끼리의 거리가 띠의 반폭(넓은 쪽) 안.
    let joined = |a: (u16, u16), b: (u16, u16)| {
        (u32::from(a.0) + u32::from(a.1)).abs_diff(u32::from(b.0) + u32::from(b.1))
            <= u32::from((a.1 - a.0).max(b.1 - b.0))
    };
    let overlap = |a: (u16, u16), b: (u16, u16)| a.0 <= b.1 && b.0 <= a.1;
    for y in 0..h {
        // 왼쪽에서, 오른쪽에서, 다시 왼쪽에서 훑는다(배경으로 정해진 줄이 그 옆 줄의 기준이 된다).
        for pass in 0..3 {
            let mut carried: Option<(u16, u16)> = None; // 마지막으로 지난 배경 화소의 띠
            let mut prev: Option<(u16, u16)> = None; // 바로 앞 화소가 고른 화소면 그 띠
            let mut is_background = false; // 지금 지나는 줄이 배경인지
            for step in 0..w {
                let x = if pass == 1 { w - 1 - step } else { step };
                let i = y * w + x;
                if f.bg[i] == 0 {
                    prev = None;
                    continue;
                }
                let band = (f.lo[i], f.hi[i]);
                if !prev.is_some_and(|p| joined(p, band)) {
                    // 줄의 시작: 영상 끝(끝에서 몇 화소 안)에서 시작했거나, 이미 배경이거나,
                    // 마지막으로 지난 배경과 띠가 겹치면 배경이다.
                    is_background = step <= EDGE_TOL
                        || f.bg[i] == 3
                        || carried.is_some_and(|c| overlap(c, band));
                }
                if is_background {
                    f.bg[i] = 3;
                    carried = Some(band);
                }
                prev = Some(band);
            }
        }
    }
    for v in f.bg.iter_mut() {
        *v = match *v {
            3 => 1,
            1 => 2,
            other => other,
        };
    }
}

/// 밝기 기울기 크기의 제곱(1/16 DN 단위의 가운데 차분). 테두리에서는 끝 화소를 되풀이한다.
pub(super) fn slope2(f: &Field, p: usize) -> u32 {
    let (w, h) = (f.w, f.h);
    let (x, y) = (p % w, p / w);
    let at = |xx: usize, yy: usize| i32::from(f.t[yy * w + xx]);
    let gx = at((x + 1).min(w - 1), y) - at(x.saturating_sub(1), y);
    let gy = at(x, (y + 1).min(h - 1)) - at(x, y.saturating_sub(1));
    (gx * gx + gy * gy) as u32
}
