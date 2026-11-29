//! 손으로 맞춘 ROI를 정답으로 두고, 자동 ROI가 정답과 가장 많이 겹치는 설정을 찾는다.
//!
//! - 점수는 겹치는 비율이다: (둘 다 든 화소) / (둘 중 하나라도 든 화소). 1이면 완전히 같다.
//! - 값 하나씩 차례로 바꿔 보고, 평균 점수가 [`MIN_GAIN`] 넘게 오를 때만 받는다. 더 받을 것이 없을 때까지 되풀이한다.
//! - 조정에 쓴 이미지에만 맞는 설정(과적합)을 알 수 있게, 이미지를 한 장씩 빼고 고른 설정을 그 뺀 이미지에 대 본
//!   점수([`TuneReport::held_out`])를 함께 낸다.
//! - 이 파일은 점수만 낸다. 설정을 쓰는 것은 부르는 쪽이 한다.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;
use crate::roi::settings::ITEMS;

/// 받아들이는 최소 이득(평균 점수). 이보다 작은 차이는 우연으로 보고 기본값 쪽을 지킨다.
pub const MIN_GAIN: f64 = 0.001;
/// 되풀이하는 최대 횟수.
const MAX_PASSES: usize = 3;
/// 한 번에 다루는 정답 이미지 수의 한도.
pub const MAX_SAMPLES: usize = 20;

/// 값마다 대 보는 후보(차례대로). ROI 모양을 바꾸는 값만 둔다. 후보를 더하려면 여기에 적는다.
const CANDIDATES: &[(&str, &[f64])] = &[
    ("inset_px", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]),
    ("band_sigmas", &[1.5, 2.0, 2.5, 3.0, 4.0]),
    ("flat_factor", &[1.5, 2.0, 2.5, 3.0, 4.0]),
    ("seed_len_frac", &[0.1, 0.15, 0.2, 0.25, 0.35]),
    ("bridge_dark", &[0.0, 1.0]),
    ("bridge_max_gap", &[0.25, 0.5, 0.75, 1.0]),
    ("fit_straight", &[0.0, 1.0]),
    ("fit_min_side", &[2.0, 3.0, 4.0, 6.0]),
    ("close_px", &[0.0, 1.0, 2.0, 3.0]),
    ("open_px", &[1.0, 2.0, 3.0]),
];

/// 정답 이미지 하나.
#[derive(Clone, Copy)]
pub struct TuneSample<'a> {
    /// 영상.
    pub gray: &'a Gray8,
    /// 손으로 맞춘 ROI.
    pub truth: &'a Polygon,
}

/// 받아들인 변경 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct TuneStep {
    /// 값의 이름(설정 파일의 키).
    pub key: &'static str,
    /// 보이는 이름.
    pub name: &'static str,
    /// 바꾸기 전 값.
    pub from: f64,
    /// 바꾼 값.
    pub to: f64,
    /// 바꾼 뒤의 평균 점수.
    pub mean: f64,
}

/// 찾은 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct TuneReport {
    /// 가장 좋은 설정.
    pub params: CuRoiParams,
    /// 처음 설정의 이미지별 점수.
    pub before: Vec<f64>,
    /// 가장 좋은 설정의 이미지별 점수.
    pub after: Vec<f64>,
    /// 이미지를 한 장씩 빼고 고른 설정을 그 이미지에 대 본 점수의 평균(정답이 3장 이상일 때).
    pub held_out: Option<f64>,
    /// 받아들인 변경(차례대로).
    pub steps: Vec<TuneStep>,
    /// 대 본 설정의 수.
    pub tried: usize,
}

/// 점수들의 평균(비었으면 0).
pub fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

/// 자동 ROI와 정답이 겹치는 비율. 구조물이 여럿이라 빠지는 설정이나 못 찾은 설정은 0이다.
fn score(s: &TuneSample<'_>, p: &CuRoiParams) -> f64 {
    let det = detect_cu_roi(s.gray, p);
    if det.structure_count != 1 {
        return 0.0;
    }
    overlap(&det.outline, s.truth, s.gray.w, s.gray.h)
}

/// 두 다각형이 겹치는 비율(0~1). 칠할 수 없으면 0.
pub fn overlap(a: &Polygon, b: &Polygon, w: usize, h: usize) -> f64 {
    let (Ok(a), Ok(b)) = (a.rasterize(w, h), b.rasterize(w, h)) else {
        return 0.0;
    };
    let (mut both, mut any) = (0usize, 0usize);
    for (&x, &y) in a.data.iter().zip(&b.data) {
        both += usize::from(x != 0 && y != 0);
        any += usize::from(x != 0 || y != 0);
    }
    if any == 0 {
        0.0
    } else {
        both as f64 / any as f64
    }
}

/// 모든 이미지의 점수. 이미지마다 나눠 돌리고 결과는 이미지 차례대로 둔다(스레드 수와 상관없이 같다).
fn scores(samples: &[TuneSample<'_>], p: &CuRoiParams, threads: usize) -> Vec<f64> {
    let next = AtomicUsize::new(0);
    let workers = threads.clamp(1, samples.len().max(1));
    let mut out = vec![0.0; samples.len()];
    let parts: Vec<Vec<(usize, f64)>> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                sc.spawn(|| {
                    let mut got = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(s) = samples.get(i) else {
                            return got;
                        };
                        got.push((i, score(s, p)));
                    }
                })
            })
            .collect();
        // 한 스레드가 panic하면 그 이미지의 점수는 0으로 남는다.
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (i, v) in parts.into_iter().flatten() {
        out[i] = v;
    }
    out
}

/// 가장 좋은 설정을 찾는다. `progress(끝낸 수, 전체 수의 어림)`을 설정 하나를 대 볼 때마다 부르고, `cancel`이 켜지면
/// 그만두고 `None`을 돌려준다. 정답이 없으면 `None`. 같은 입력이면 늘 같은 결과다.
pub fn tune(
    samples: &[TuneSample<'_>],
    start: &CuRoiParams,
    threads: usize,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Option<TuneReport> {
    let samples = &samples[..samples.len().min(MAX_SAMPLES)];
    if samples.is_empty() {
        return None;
    }
    let per_pass: usize = CANDIDATES.iter().map(|c| c.1.len() - 1).sum();
    let total = 1 + per_pass * MAX_PASSES;
    // 대 본 설정과 점수(차례대로).
    let mut seen: Vec<(CuRoiParams, Vec<f64>)> = Vec::new();
    let mut done = 0usize;
    let start = start.sanitized();
    let before = scores(samples, &start, threads);
    seen.push((start.clone(), before.clone()));
    done += 1;
    progress(done, total);
    let mut best = start;
    let mut after = before.clone();
    let mut steps = Vec::new();
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (key, values) in CANDIDATES {
            let Some(it) = ITEMS.iter().find(|it| it.key == *key) else {
                continue;
            };
            let now = (it.get)(&best);
            let mut pick: Option<(f64, CuRoiParams, Vec<f64>)> = None;
            for &v in values.iter().filter(|&&v| v != now) {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let mut p = best.clone();
                (it.set)(&mut p, v);
                let got = match seen.iter().find(|(q, _)| *q == p) {
                    Some((_, s)) => s.clone(),
                    None => {
                        let s = scores(samples, &p, threads);
                        seen.push((p.clone(), s.clone()));
                        s
                    }
                };
                done += 1;
                progress(done.min(total), total);
                let floor = pick
                    .as_ref()
                    .map_or(mean(&after) + MIN_GAIN, |x| mean(&x.2));
                if mean(&got) > floor {
                    pick = Some((v, p, got));
                }
            }
            if let Some((v, p, got)) = pick {
                steps.push(TuneStep {
                    key: it.key,
                    name: it.name,
                    from: now,
                    to: v,
                    mean: mean(&got),
                });
                best = p;
                after = got;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // 여러 번 바뀐 값은 처음과 끝만 남긴다(차례는 처음 바뀐 차례).
    let mut merged: Vec<TuneStep> = Vec::new();
    for s in steps {
        match merged.iter_mut().find(|m| m.key == s.key) {
            Some(m) => {
                m.to = s.to;
                m.mean = s.mean;
            }
            None => merged.push(s),
        }
    }
    merged.retain(|m| m.from != m.to);
    progress(total, total);
    Some(TuneReport {
        held_out: held_out(&seen, samples.len()),
        params: best,
        before,
        after,
        steps: merged,
        tried: seen.len(),
    })
}

/// 이미지를 한 장씩 빼고, 나머지에서 평균이 가장 높은 설정을 골라 그 이미지에 대 본 점수의 평균.
/// 처음 설정보다 [`MIN_GAIN`] 넘게 낫지 않으면 처음 설정을 고른 것으로 친다.
fn held_out(seen: &[(CuRoiParams, Vec<f64>)], n: usize) -> Option<f64> {
    if n < 3 {
        return None;
    }
    let rest = |s: &[f64], i: usize| {
        let sum: f64 = s
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != i)
            .map(|x| x.1)
            .sum();
        sum / (n - 1) as f64
    };
    let first = &seen.first()?.1;
    let picked: Vec<f64> = (0..n)
        .map(|i| {
            let mut best = (first, rest(first, i) + MIN_GAIN);
            for (_, s) in &seen[1..] {
                let m = rest(s, i);
                if m > best.1 {
                    best = (s, m);
                }
            }
            best.0[i]
        })
        .collect();
    Some(mean(&picked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(seed: u64) -> Gray8 {
        use pg_synth::{Case, Layout, Preset, SynthSpec, generate};
        let s = SynthSpec::preset(Preset::Normal, Layout::Single, Case::Case1, seed, 480, 320);
        generate(&s).unwrap().gray8
    }

    fn run(images: &[Gray8], truths: &[Polygon], threads: usize) -> TuneReport {
        let samples: Vec<TuneSample<'_>> = images
            .iter()
            .zip(truths)
            .map(|(gray, truth)| TuneSample { gray, truth })
            .collect();
        let mut last = (0, 0);
        let r = tune(
            &samples,
            &CuRoiParams::default(),
            threads,
            &AtomicBool::new(false),
            &mut |a, b| last = (a, b),
        )
        .unwrap();
        assert_eq!(last.0, last.1, "진행은 끝에서 꽉 찬다");
        r
    }

    #[test]
    fn finds_the_inset_the_user_drew_and_is_deterministic() {
        let images: Vec<Gray8> = [3, 5, 9].into_iter().map(image).collect();
        let drawn = CuRoiParams {
            inset_px: 6.0,
            ..CuRoiParams::default()
        };
        let truths: Vec<Polygon> = images
            .iter()
            .map(|g| detect_cu_roi(g, &drawn).outline)
            .collect();
        let a = run(&images, &truths, 1);
        assert_eq!(a.params.inset_px, 6.0, "{:?}", a.steps);
        assert!(mean(&a.after) > 0.99 && mean(&a.after) > mean(&a.before));
        assert!(a.held_out.unwrap() > mean(&a.before));
        assert_eq!(a, run(&images, &truths, 3), "스레드 수와 상관없이 같다");
    }

    #[test]
    fn already_good_settings_are_left_alone() {
        let images: Vec<Gray8> = [3, 5].into_iter().map(image).collect();
        let truths: Vec<Polygon> = images
            .iter()
            .map(|g| detect_cu_roi(g, &CuRoiParams::default()).outline)
            .collect();
        let r = run(&images, &truths, 2);
        assert_eq!(r.params, CuRoiParams::default());
        assert!(r.steps.is_empty());
        assert_eq!(r.held_out, None, "정답이 두 장이면 빼고 볼 수 없다");
        assert_eq!(mean(&r.before), 1.0);
    }

    #[test]
    fn cancel_and_empty_input_return_none() {
        let start = CuRoiParams::default();
        let none = tune(&[], &start, 1, &AtomicBool::new(false), &mut |_, _| {});
        assert!(none.is_none());
        let g = image(3);
        let truth = detect_cu_roi(&g, &start).outline;
        let s = [TuneSample {
            gray: &g,
            truth: &truth,
        }];
        assert!(tune(&s, &start, 1, &AtomicBool::new(true), &mut |_, _| {}).is_none());
    }

    #[test]
    fn candidates_are_known_items_within_range() {
        for (key, values) in CANDIDATES {
            let it = ITEMS.iter().find(|it| it.key == *key).expect(key);
            let d = (it.get)(&CuRoiParams::default());
            assert!(values.contains(&d), "{key}: 기본값이 후보에 있어야 한다");
            for v in *values {
                assert!(it.range.0 <= *v && *v <= it.range.1, "{key} {v}");
            }
        }
    }

    #[test]
    fn overlap_is_intersection_over_union() {
        let a = Polygon::rect(0.0, 0.0, 10.0, 10.0);
        let b = Polygon::rect(5.0, 0.0, 15.0, 10.0);
        assert_eq!(overlap(&a, &a, 20, 20), 1.0);
        assert!((overlap(&a, &b, 20, 20) - 50.0 / 150.0).abs() < 1e-12);
    }
}
