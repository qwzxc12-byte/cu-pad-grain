//! 6단계: 고른 덩어리를 안으로 들이고 곧은 변 다각형으로 맞춘다.

use super::*;

/// 마스크의 켜진 화소 수.
pub(super) fn count(m: &Mask) -> usize {
    m.data.iter().filter(|&&v| v != 0).count()
}

/// 마스크를 "어느 가로줄·세로줄로 잘라도 켜진 화소가 한 토막"이 되게 메웠을 때의 화소 수.
///
/// 근거: pad와 via를 쌓은 구조는 계단이 져도(T자·십자형) 가로줄·세로줄마다 Cu가 한 토막이다. 그래서 이 모양과
/// 넓이가 같으면 파인 곳이 없는 것이고, 모자라면 그만큼 홈이 있는 것이다. 볼록 껍질에 견주면 계단진 모양이
/// 모두 파인 것으로 보인다.
/// 가로줄마다 첫 화소와 끝 화소 사이를 메우고, 세로줄마다 같은 일을 하고, 더 메울 곳이 없을 때까지 되풀이한다.
pub(super) fn ortho_filled_px(m: &Mask) -> Option<usize> {
    let (w, h) = (m.w, m.h);
    let mut on = try_vec(w * h, 0u8)?;
    for (o, &v) in on.iter_mut().zip(&m.data) {
        *o = u8::from(v != 0);
    }
    let mut top = try_vec(w, usize::MAX)?;
    let mut bot = try_vec(w, 0usize)?;
    for _ in 0..ORTHO_FILL_PASSES {
        let mut changed = false;
        for row in on.chunks_exact_mut(w) {
            let Some(a) = row.iter().position(|&v| v != 0) else {
                continue;
            };
            let b = row.iter().rposition(|&v| v != 0).unwrap_or(a);
            for v in &mut row[a..=b] {
                changed |= *v == 0;
                *v = 1;
            }
        }
        top.fill(usize::MAX);
        bot.fill(0);
        for (y, row) in on.chunks_exact(w).enumerate() {
            for (x, &v) in row.iter().enumerate() {
                if v != 0 {
                    top[x] = top[x].min(y);
                    bot[x] = y;
                }
            }
        }
        for x in 0..w {
            if top[x] > bot[x] {
                continue;
            }
            for y in top[x]..=bot[x] {
                changed |= on[y * w + x] == 0;
                on[y * w + x] = 1;
            }
        }
        if !changed {
            break;
        }
    }
    Some(on.iter().filter(|&&v| v != 0).count())
}

/// 윤곽에 비스듬한 긴 변이 있는지(`min_len`은 원본 화소). 대상 구조의 변은 거의 가로이거나 거의 세로다.
/// 비스듬한 변이 모서리를 잘라 낸 세모의 넓이(두 변의 곱의 절반)가 영역의 [`SLANT_AREA`]를 넘을 때만 센다
/// (모서리 하나가 몇 화소 뭉개진 것까지 묻지 않는다).
pub(super) fn has_slanted_side(outline: &Polygon, min_len: f64) -> bool {
    let n = outline.pts.len();
    (0..n).any(|i| {
        let (a, b) = (outline.pts[i], outline.pts[(i + 1) % n]);
        let len = a.dist(b);
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        len >= min_len
            && dx.min(dy) > SLANT_SIN * len
            && 0.5 * dx * dy > SLANT_AREA * outline.area()
    })
}

/// 곧은 변 하나: 지나는 점과 방향(길이 1, 윤곽이 도는 쪽).
#[derive(Clone, Copy)]
pub(super) struct Side {
    pub(super) c: Pt,
    pub(super) d: Pt,
}

impl Side {
    /// 두 점을 잇는 변. 두 점이 같으면 `None`.
    pub(super) fn through(a: Pt, b: Pt) -> Option<Side> {
        let len = a.dist(b);
        (len.is_finite() && len > 0.0).then(|| Side {
            c: a,
            d: Pt::new((b.x - a.x) / len, (b.y - a.y) / len),
        })
    }

    /// 점 `p`가 변에서 바깥쪽으로 떨어진 거리(안쪽이면 음수).
    /// 윤곽은 화면에서 시계 방향으로 돌므로 진행 방향의 오른쪽 `(-dy, dx)`가 안쪽이다.
    pub(super) fn outward(&self, p: Pt) -> f64 {
        (p.x - self.c.x) * self.d.y - (p.y - self.c.y) * self.d.x
    }

    /// 점 `p`에서 변의 직선에 내린 수선의 발.
    pub(super) fn foot(&self, p: Pt) -> Pt {
        let t = (p.x - self.c.x) * self.d.x + (p.y - self.c.y) * self.d.y;
        Pt::new(self.c.x + t * self.d.x, self.c.y + t * self.d.y)
    }

    /// 다른 변의 직선과 만나는 점. 거의 나란하면 `None`.
    pub(super) fn meet(&self, other: &Side) -> Option<Pt> {
        let cross = self.d.x * other.d.y - self.d.y * other.d.x;
        if cross.abs() < FIT_PARALLEL_SIN {
            return None;
        }
        let (ex, ey) = (other.c.x - self.c.x, other.c.y - self.c.y);
        let t = (ex * other.d.y - ey * other.d.x) / cross;
        Some(Pt::new(self.c.x + t * self.d.x, self.c.y + t * self.d.y))
    }
}

/// 윤곽 점 `pts`(닫힌 고리)에서 번호 `from`부터 `to`까지(고리를 따라 앞으로)의 점이 두 끝을 이은 선분에서
/// 가장 멀리 떨어진 거리.
pub(super) fn arc_deviation(pts: &[Pt], from: usize, to: usize) -> f64 {
    let n = pts.len();
    let seg = Segment::new(pts[from], pts[to]);
    let len = (to + n - from) % n;
    (1..len)
        .map(|k| seg.distance(pts[(from + k) % n]))
        .fold(0.0, f64::max)
}

/// 윤곽 점 `pts`의 `from`부터 `to`까지(고리를 따라 앞으로)에 직선을 맞춘다.
///
/// - 양 끝에서 `trim`개씩은 뺀다(모서리가 둥글게 뭉개진 곳).
/// - 직선은 점들과의 수직 거리 제곱의 합이 가장 작은 것이다(가로·세로·비스듬한 변을 같은 식으로 다룬다).
/// - 맞춘 뒤, 점들의 절반이 직선의 안쪽에, 절반이 바깥쪽에 놓이도록 나란히 옮긴다(수직 거리의 중앙값).
///   한쪽으로 튄 곳(가장자리 grain 하나가 빠진 자국)에 직선이 끌려가지 않게 한다.
/// - 다만 가장 깊이 파인 점에서 `slack` 넘게 바깥으로 나가지는 않게 한다. `slack`은 윤곽을 Cu 경계에서 안으로
///   들인 거리다. 그러면 변은 어디서도 들이기 전의 Cu 경계를 넘지 않는다(정밀도가 먼저다).
///
/// 돌려주는 것: 직선과, 점들이 직선의 수직 방향으로 퍼진 폭(가장 바깥 점과 가장 안쪽 점의 차이).
pub(super) fn fit_side(
    pts: &[Pt],
    from: usize,
    to: usize,
    (trim, slack): (usize, f64),
    buf: &mut Vec<f64>,
) -> Option<(Side, f64)> {
    let n = pts.len();
    let len = (to + n - from) % n;
    let chord = Side::through(pts[from], pts[to])?;
    let trim = trim.min(len / 4);
    let used = || (trim..=len - trim).map(|k| pts[(from + k) % n]);
    let count = (len + 1 - 2 * trim) as f64;
    let (mx, my) = used().fold((0.0, 0.0), |a, p| (a.0 + p.x, a.1 + p.y));
    let c = Pt::new(mx / count, my / count);
    let (mut sxx, mut syy, mut sxy) = (0.0f64, 0.0f64, 0.0f64);
    for p in used() {
        let (dx, dy) = (p.x - c.x, p.y - c.y);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    // 점들이 가장 길게 퍼진 방향. 퍼짐이 없으면(점이 한두 개) 두 끝을 이은 방향을 쓴다.
    let mut side = if sxx + syy > 1e-9 {
        let angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        let mut d = Pt::new(angle.cos(), angle.sin());
        if d.x * chord.d.x + d.y * chord.d.y < 0.0 {
            d = Pt::new(-d.x, -d.y);
        }
        Side { c, d }
    } else {
        chord
    };
    buf.clear();
    buf.extend(used().map(|p| side.outward(p)));
    let deepest = pick(buf, 0.0);
    let spread = pick(buf, 1.0) - deepest;
    let shift = pick(buf, 0.5).min(deepest + slack);
    // 바깥쪽 법선은 `(dy, -dx)`다.
    side.c = Pt::new(side.c.x + shift * side.d.y, side.c.y - shift * side.d.x);
    (side.c.is_finite() && side.d.is_finite() && spread.is_finite()).then_some((side, spread))
}

/// 화소 가장자리를 따라 딴 윤곽 `raw`(작업 화소, 시계 방향)를 곧은 변 다각형으로 맞춘다.
///
/// 근거: 대상은 식각한 홈에 도금해 만든 pad·via라서 옆벽이 곧고 윗면·아랫면·턱이 평평하다. 찾은 윤곽이
/// 들쭉날쭉한 것은 가장자리 grain의 밝기와 잡음 때문이지 구조물의 모양이 아니다.
///
/// 1. 윤곽을 허용 오차 `tol` 안에서 꺾은선으로 줄여 변의 끝점 후보를 얻는다.
/// 2. **같은 직선에 놓이는 구간끼리 묶는다**: 끝점 하나를 지워도 그 양옆 구간의 윤곽 점이 모두 한 선분에서 `tol`
///    안이면 그 끝점은 변의 중간이다. 가장 덜 벗어나는 끝점부터 지운다.
/// 3. 남은 구간마다 직선을 맞춘다([`fit_side`]). 방향을 잴 수 없이 짧은 구간은 건너뛴다.
///    이웃한 두 변의 윤곽 점이 한 직선 둘레의 폭 2·`tol` 띠에 모두 들면 한 변으로 합친다.
/// 4. 이웃한 두 직선이 만나는 점이 꼭짓점이다. 구간이 바뀌는 곳이 모서리와 계단이 된다.
///
/// `tol`과 `slack`은 윤곽을 Cu 경계에서 안으로 들인 거리로 준다(`tol`은 화소 턱보다 크게). 그러면 변이 윤곽에서
/// 그만큼 벗어나도 찾은 Cu 안이다.
/// 맞출 수 없으면(윤곽 점이 너무 많다, 꼭짓점이 셋에 못 미친다, 변끼리 엇갈린다) `None`.
pub(super) fn straight_outline(
    raw: &Polygon,
    tol: f64,
    slack: f64,
    (max_points, min_side): (usize, f64),
) -> Option<Polygon> {
    let nv = raw.pts.len();
    let perimeter = raw.perimeter();
    if nv < 4 || !perimeter.is_finite() || perimeter > max_points as f64 {
        return None;
    }
    // 윤곽 점: 화소 가장자리마다 하나(변의 길이만큼 고르게 센다). `start[i]`는 꼭짓점 `i`의 점 번호다.
    let mut pts: Vec<Pt> = Vec::new();
    pts.try_reserve_exact(perimeter as usize + nv).ok()?;
    let mut start: Vec<usize> = Vec::with_capacity(nv);
    for i in 0..nv {
        let (a, b) = (raw.pts[i], raw.pts[(i + 1) % nv]);
        start.push(pts.len());
        let steps = (a.dist(b).round() as usize).max(1);
        for k in 0..steps {
            let t = k as f64 / steps as f64;
            pts.push(Pt::new(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y)));
        }
    }
    // 1. 끝점 후보: 남은 꼭짓점을 윤곽의 꼭짓점 번호로 되찾는다(순서와 도는 방향이 같다).
    let kept = simplify_polygon(raw, tol).ok()?;
    let mut ends: Vec<usize> = Vec::with_capacity(kept.pts.len());
    let mut at = raw.pts.iter().position(|p| Some(p) == kept.pts.first())?;
    for q in &kept.pts {
        let step = (0..nv).find(|k| raw.pts[(at + k) % nv] == *q)?;
        at = (at + step) % nv;
        ends.push(start[at]);
    }
    // 2. 같은 직선에 놓이는 구간끼리 묶는다.
    let dev_at = |ends: &[usize], j: usize| {
        let m = ends.len();
        arc_deviation(&pts, ends[(j + m - 1) % m], ends[(j + 1) % m])
    };
    let mut dev: Vec<f64> = (0..ends.len()).map(|j| dev_at(&ends, j)).collect();
    while ends.len() > 3 {
        let mut best = 0;
        for j in 1..ends.len() {
            if dev[j] < dev[best] {
                best = j;
            }
        }
        if dev[best] > tol {
            break;
        }
        ends.remove(best);
        dev.remove(best);
        let m = ends.len();
        for j in [(best + m - 1) % m, best % m] {
            dev[j] = dev_at(&ends, j);
        }
    }
    // 묶고도 끝점이 아주 많으면 곧은 변 몇 개로 된 모양이 아니다(계산도 끝점 수의 제곱으로 는다).
    if ends.len() > MAX_VERTICES {
        return None;
    }
    // 3. 구간마다 직선. 너무 짧은 구간은 방향을 잴 수 없으므로 변으로 치지 않는다(양옆 변의 모서리가 된다).
    let (n, m) = (pts.len(), ends.len());
    let (trim, min_len) = (
        (tol.ceil() as usize, slack),
        (min_side * tol).ceil() as usize,
    );
    let mut buf: Vec<f64> = Vec::new();
    // (맞춘 직선, 구간의 첫 점 번호, 끝 점 번호)
    let mut sides: Vec<(Side, usize, usize)> = Vec::with_capacity(m);
    for e in 0..m {
        let (from, to) = (ends[e], ends[(e + 1) % m]);
        if (to + n - from) % n >= min_len {
            sides.push((fit_side(&pts, from, to, trim, &mut buf)?.0, from, to));
        }
    }
    // 이웃한 두 변(사이에 건너뛴 짧은 구간이 있어도 된다)의 윤곽 점이 모두 폭 2·`tol`의 띠 하나에 들면 같은 직선이다.
    // 2번은 끝점을 이은 선분에 견주므로 끝점(뭉개진 모서리)이 조금 어긋나면 같은 직선을 놓친다. 여기서는 맞춘 직선에 견준다.
    let mut k = 0;
    let mut tried = 0;
    while sides.len() > 3 && tried < sides.len() {
        let m = sides.len();
        let (from, to) = (sides[k].1, sides[(k + 1) % m].2);
        match fit_side(&pts, from, to, trim, &mut buf) {
            Some((side, spread)) if spread <= 2.0 * tol => {
                sides[k] = (side, from, to);
                sides.remove((k + 1) % m);
                k %= sides.len();
                tried = 0;
            }
            _ => {
                k = (k + 1) % m;
                tried += 1;
            }
        }
    }
    let m = sides.len();
    if m < 3 {
        return None;
    }
    // 4. 꼭짓점: 앞 변과 뒤 변의 직선이 만나는 점. 두 변 사이의 윤곽(모서리, 또는 건너뛴 짧은 구간)의 가운데 점에서
    //    멀지 않아야 한다. 거의 나란하거나 멀리서 만나면(나란한 두 벽 사이의 작은 턱) 그 점을 두 직선에 내린 발
    //    둘을 차례로 꼭짓점으로 삼아, 두 변을 짧은 턱으로 잇는다.
    let reach = FIT_CORNER_REACH * tol;
    let mut corners: Vec<Pt> = Vec::with_capacity(2 * m);
    for e in 0..m {
        let ((before, _, to), (after, from, _)) = (&sides[(e + m - 1) % m], &sides[e]);
        let corner = pts[(to + (from + n - to) % n / 2) % n];
        match before.meet(after) {
            Some(p) if p.is_finite() && p.dist(corner) <= reach => corners.push(p),
            _ => corners.extend([before.foot(corner), after.foot(corner)]),
        }
    }
    // 변의 중간에 남은 꼭짓점(같은 직선의 두 구간 사이)을 지운다.
    let mut k = 0;
    while corners.len() > 3 && k < corners.len() {
        let c = corners.len();
        let seg = Segment::new(corners[(k + c - 1) % c], corners[(k + 1) % c]);
        if seg.distance(corners[k]) < FIT_FLAT_PX {
            corners.remove(k);
        } else {
            k += 1;
        }
    }
    let poly = Polygon::new(corners).cleaned();
    (poly.len() >= 3 && poly.is_finite() && poly.is_simple()).then_some(poly)
}

/// 덩어리 하나로 만든 분석 영역.
pub(super) struct Shape {
    /// 윤곽(원본 화소 좌표).
    pub(super) outline: Polygon,
    /// 영역의 화소 수(작업 화소).
    pub(super) roi_px: usize,
    /// 그 가운데 무늬 없이 고른(밝기 띠 안에 든) 화소 수.
    pub(super) flat_px: usize,
    /// 영역을 가로줄·세로줄마다 한 토막이 되게 메웠을 때의 화소 수(작업 화소). 파인 정도를 재는 데 쓴다.
    pub(super) ortho_px: usize,
}

/// 윤곽이 영상(`w` x `h`) 테두리에 닿았는지.
pub(super) fn touches_border(outline: &Polygon, w: usize, h: usize) -> bool {
    let (wf, hf) = (w as f64, h as f64);
    outline
        .pts
        .iter()
        .any(|p| p.x <= 0.0 || p.y <= 0.0 || p.x >= wf || p.y >= hf)
}

/// 작업 영상의 덩어리 `main`을 분석 영역으로 만든다: 구멍을 메우고(바깥 윤곽을 따서 다시 칠한다)
/// 안으로 `inset_r`(작업 화소)만큼 들인 뒤 단순한 다각형으로 만든다. `s`는 작업 배율, `(w, h)`는 원본 영상 크기다.
pub(super) fn shape_of(
    main: &Mask,
    f: &Field,
    s: usize,
    inset_r: usize,
    (w, h): (usize, usize),
    p: &CuRoiParams,
) -> Result<Shape, &'static str> {
    let (ww, wh) = (f.w, f.h);
    let hull = op(trace_outline(main))?.ok_or(NOT_FOUND)?;
    let filled = hull.rasterize(ww, wh).map_err(|_| NO_MEMORY)?;
    let mut body = op(mask_erode(&filled, inset_r, Outside::One))?;
    let mut found = None;
    for _ in 0..4 {
        let Some(piece) = op(largest_component(&body))? else {
            break;
        };
        let Some(poly) = op(trace_outline(&piece))? else {
            break;
        };
        if poly.is_simple() {
            found = Some((poly, piece));
            break;
        }
        // 대각으로만 닿은 곳이 있어 윤곽이 한 점을 두 번 지난다. 한 화소 더 깎아 떼어 낸다.
        body = op(mask_erode(&piece, 1, Outside::One))?;
    }
    let (raw, piece) = found.ok_or(NOT_FOUND)?;
    // ROI 안에서 무늬 없이 고른(밝기 띠 안에 든) 화소의 비율을 재는 데 쓴다.
    let roi_px = count(&piece);
    let flat_px = (0..ww * wh)
        .filter(|&i| piece.data[i] != 0 && f.bg[i] != 0 && f.lo[i] <= f.t[i] && f.t[i] <= f.hi[i])
        .count();
    let ortho_px = ortho_filled_px(&piece).ok_or(NO_MEMORY)?;

    // 작업 화소의 다각형을 원본 화소로 옮긴다. 쓸 수 없는 윤곽이면 `None`.
    let (wf, hf) = (w as f64, h as f64);
    let to_image = |poly: &Polygon| {
        let at = |v: f64, max: f64| (v * s as f64).clamp(0.0, max);
        let outline = Polygon::new(
            poly.pts
                .iter()
                .map(|p| Pt::new(at(p.x, wf), at(p.y, hf)))
                .collect(),
        );
        check_outline(&outline, w, h, MIN_AREA_PX)
            .is_ok()
            .then_some(outline)
    };

    // 곧은 변 다각형으로 맞춘다. 허용 오차는 윤곽을 안으로 들인 거리다: 변이 윤곽에서 그만큼 벗어나도 찾은 Cu 안이다.
    // (들인 거리가 화소 턱보다 작으면 허용 오차만 화소 턱 크기로 올린다. 변이 밖으로 나가도 되는 거리는 그대로다.)
    let tol = (inset_r as f64).max(FIT_TOL_MIN);
    let limits = (FIT_MAX_PERIMETER * (ww + wh), p.fit_min_side);
    let straight = p
        .fit_straight
        .then(|| straight_outline(&raw, tol, inset_r as f64, limits))
        .flatten()
        .filter(|poly| fit_agrees(poly, &filled, &piece, tol))
        .and_then(|poly| to_image(&poly));
    drop((piece, filled));
    if let Some(outline) = straight {
        return Ok(Shape {
            outline,
            roi_px,
            flat_px,
            ortho_px,
        });
    }

    // 곧은 변으로 맞지 않는 모양(둥근 범프 등)은 윤곽을 그대로 쓴다.
    // 단순화: 자기 교차가 생기면 허용 오차를 줄이고, 꼭짓점이 너무 많으면 키운다.
    let mut eps = SIMPLIFY_EPS;
    let mut poly = raw.clone();
    for _ in 0..8 {
        let cand = simplify_polygon(&raw, eps).map_err(|_| NOT_FOUND)?;
        if !cand.is_simple() {
            eps *= 0.5;
            continue;
        }
        let many = cand.len() > MAX_VERTICES;
        poly = cand;
        if !many {
            break;
        }
        eps *= 2.0;
    }
    let outline = to_image(&poly).ok_or(NOT_FOUND)?;
    Ok(Shape {
        outline,
        roi_px,
        flat_px,
        ortho_px,
    })
}

/// 맞춘 곧은 변 다각형 `poly`(작업 화소)가 찾은 영역과 맞는지 본다.
///
/// - 안으로 들이기 전의 Cu 영역 `filled` 밖으로 나간 화소는 꼭짓점마다 `tol` x `tol` 네모 하나까지만 받는다.
///   변은 들인 윤곽에 맞췄으므로 밖으로 나갈 수 있는 곳은 둥근 모서리를 뾰족하게 세운 끝뿐이다.
/// - 들인 영역 `piece`에서 잃은 화소는 둘레를 따라 폭 `tol`의 띠 하나까지만 받는다. 그보다 많이 잃으면
///   모양이 곧은 변으로 설명되지 않는 것이다.
pub(super) fn fit_agrees(poly: &Polygon, filled: &Mask, piece: &Mask, tol: f64) -> bool {
    let (w, h) = (piece.w, piece.h);
    let (wf, hf) = (w as f64, h as f64);
    if poly
        .pts
        .iter()
        .any(|p| p.x < -tol || p.y < -tol || p.x > wf + tol || p.y > hf + tol)
    {
        return false;
    }
    let Ok(mask) = poly.rasterize(w, h) else {
        return false;
    };
    let (mut over, mut lost) = (0usize, 0usize);
    for ((&m, &f), &p) in mask.data.iter().zip(&filled.data).zip(&piece.data) {
        over += usize::from(m != 0 && f == 0);
        lost += usize::from(m == 0 && p != 0);
    }
    over as f64 <= poly.len() as f64 * tol * tol && lost as f64 <= poly.perimeter() * tol
}
