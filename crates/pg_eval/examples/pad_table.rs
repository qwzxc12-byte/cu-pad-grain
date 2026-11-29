//! pad 윤곽·접합선 찾기를 합성 조건 격자로 돌려 표를 찍는다.
//!
//! ```text
//! cargo run -p pg_eval --release --example pad_table -- [옵션]
//! ```
//! 옵션(모두 생략할 수 있다):
//! - `--seeds 1-6` 또는 `--seeds 1,2,5`: 기본 격자의 시드(기본 1-6).
//! - `--vseeds 4,5`: 변형 묶음의 시드(기본: 4,5). 사전 설정마다 이 시드로 변형 목록을 만든다.
//! - `--shake-seed 20 --shake-count 24`: 흔든 변형의 첫 시드와 개수(사전 설정마다. 시드는 첫 시드부터 하나씩 는다).
//! - `--hseeds 7,8`: 어려운 조건의 시드(기본 7,8).
//! - `--set base|var|shaken|hard|all`: 돌릴 묶음(기본 all). 쉼표로 여러 개.
//! - `--set judge`: 1차 판정이 쓴 변형 격자(변형 x 사전 설정 x 배치 x CASE x 시드, equiaxed)만 돌린다.
//!   `--variants 기본,barrier:225:3`으로 변형을, `--presets clean,normal`로 사전 설정을 고른다.
//!   무조건 기준과 '자동' 조건부 기준을 나란히 적은 표를 찍는다. `all`에는 들어가지 않는다.
//! - `--why`: 윤곽이 '자동'이 아닌 결과의 사유별 집계(그 사유가 붙은 수, 그 가운데 정확한 수,
//!   그 사유 하나만 붙은 수, 그 가운데 정확한 수)를 찍는다.
//! - `--size 1536x1024`: 기본 격자의 영상 크기.
//! - `--filter 글자`: 이름에 이 글자가 든 조건만.
//! - `--rows`: 조건마다 한 줄씩 찍는다(없으면 집계와 합격선을 어긴 줄만).
//! - `--reasons`: 줄마다 상태 사유도 찍는다.
//! - `--out 폴더`: 겹쳐 그린 PNG를 쓴다(압축하지 않은 PNG). `--out-bad 폴더`는 합격선을 어긴 것과 자동이 아닌 것만.
//! - `--gray`: `--out`과 함께 쓰면 겹쳐 그리지 않은 원본 PNG도 쓴다. `--detail`은 찾은 벽·면·접합선과 답의 수치를,
//!   `--points`는 벽 위치 점까지 찍는다.
//! - `--threads N`: 스레드 수(기본 8 이하).
//!
//! 조정 단계는 시드 1~999만 쓴다(1000 이상은 판정용이다).

use pg_eval::pad_eval::{
    CondGroup, PadCondition, PadLimits, PadOutcome, SPEC_VARIANTS, base_grid, hard_conditions,
    is_accurate, outcome_header, outcome_row, overlay_rgb, png_rgb_stored, reason_key,
    run_condition, run_conditions, shaken, strict_header, strict_row, strict_tally, tally,
    tally_header, tally_row, variant_grid, variants, violations,
};
use pg_pad::{OutlineStatus, PadParams};
use pg_synth::{Look, Preset};
use std::collections::BTreeMap;

/// "1-6" 또는 "1,2,5"를 시드 목록으로 바꾼다. 잘못된 조각은 건너뛴다.
fn parse_seeds(s: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for part in s.split(',') {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<u64>(), b.trim().parse::<u64>())
                && a <= b
                && b - a < 10_000
            {
                out.extend(a..=b);
            }
        } else if let Ok(v) = part.trim().parse::<u64>() {
            out.push(v);
        }
    }
    out
}

fn file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |key: &str| -> Option<String> {
        args.iter()
            .position(|a| a == key)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let flag = |key: &str| args.iter().any(|a| a == key);
    let seeds = parse_seeds(&value("--seeds").unwrap_or_else(|| "1-6".to_string()));
    let vseeds = parse_seeds(&value("--vseeds").unwrap_or_else(|| "4,5".to_string()));
    let hseeds = parse_seeds(&value("--hseeds").unwrap_or_else(|| "7,8".to_string()));
    let shake_seed = value("--shake-seed")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(20);
    let shake_count = value("--shake-count")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(24)
        .min(10_000);
    let set = value("--set").unwrap_or_else(|| "all".to_string());
    let judge = set.split(',').any(|s| s == "judge");
    let has = |name: &str| set.split(',').any(|s| s == name || s == "all");
    let variant_names: Vec<String> = match value("--variants") {
        Some(v) => v.split(',').map(|s| s.trim().to_string()).collect(),
        None => SPEC_VARIANTS.iter().map(|s| s.to_string()).collect(),
    };
    let presets: Vec<Preset> = match value("--presets") {
        Some(v) => Preset::all()
            .into_iter()
            .filter(|p| {
                v.split(',')
                    .any(|s| s.trim().eq_ignore_ascii_case(p.name()))
            })
            .collect(),
        None => Preset::all().to_vec(),
    };
    let (w, h) = value("--size")
        .and_then(|v| {
            let (a, b) = v.split_once('x')?;
            Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
        })
        .unwrap_or((1536, 1024));
    let filter = value("--filter").unwrap_or_default();
    let threads = value("--threads")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .min(8)
        });

    let mut conds: Vec<PadCondition> = Vec::new();
    if has("base") {
        conds.extend(base_grid(&seeds, &Preset::all(), &Look::all(), w, h));
    }
    if has("var") {
        for preset in Preset::all() {
            for &s in &vseeds {
                conds.extend(variants(preset, s));
            }
        }
    }
    if has("shaken") {
        for preset in Preset::all() {
            conds.extend(shaken(preset, shake_seed, shake_count));
        }
    }
    if has("hard") {
        for &s in &hseeds {
            conds.extend(hard_conditions(s));
        }
    }
    if judge {
        match variant_grid(&variant_names, &presets, &seeds, w, h) {
            Ok(v) => conds.extend(v),
            Err(e) => {
                eprintln!("{e}");
                return;
            }
        }
    }
    conds.retain(|c| c.name.contains(&filter));
    let params = PadParams::default();
    let lim = PadLimits::default();
    let outcomes: Vec<PadOutcome> = run_conditions(&conds, &params, threads);

    println!("조건 {}개, 영상 크기(기본 격자) {w}x{h}", conds.len());
    println!();
    if judge {
        // 변형 격자: 무조건 기준과 '자동' 조건부 기준을 나란히.
        println!("{}", strict_header());
        for v in &variant_names {
            for &preset in &presets {
                let prefix = format!("{v} {} ", preset.name());
                let sel: Vec<&PadOutcome> = outcomes
                    .iter()
                    .filter(|o| o.group == CondGroup::Variant && o.name.starts_with(&prefix))
                    .collect();
                if !sel.is_empty() {
                    println!(
                        "{}",
                        strict_row(prefix.trim_end(), &strict_tally(&sel, &lim))
                    );
                }
            }
        }
        println!();
    }
    if flag("--why") {
        // 사유별: (붙은 수, 그 가운데 정확, 그 사유 하나만 붙은 수, 그 가운데 정확).
        let mut by: BTreeMap<String, [usize; 4]> = BTreeMap::new();
        let (mut not_auto, mut not_auto_acc) = (0usize, 0usize);
        for o in &outcomes {
            let Some(m) = &o.metrics else { continue };
            if o.outline_status == OutlineStatus::Auto {
                continue;
            }
            let acc = is_accurate(m, &lim);
            not_auto += 1;
            not_auto_acc += usize::from(acc);
            let keys: std::collections::BTreeSet<String> =
                o.outline_reasons.iter().map(|r| reason_key(r)).collect();
            for k in &keys {
                let e = by.entry(k.clone()).or_default();
                e[0] += 1;
                e[1] += usize::from(acc);
                if keys.len() == 1 {
                    e[2] += 1;
                    e[3] += usize::from(acc);
                }
            }
        }
        println!(
            "윤곽이 자동이 아닌 결과 {not_auto}개(그 가운데 정확 {not_auto_acc}개)의 사유별 집계"
        );
        println!(
            "| 붙은 수 | 그중 정확 | 이 사유만 | 그중 정확 | 사유 |
|---|---|---|---|---|"
        );
        let mut rows: Vec<(&String, &[usize; 4])> = by.iter().collect();
        rows.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then(a.0.cmp(b.0)));
        for (k, e) in rows {
            println!("| {} | {} | {} | {} | {k} |", e[0], e[1], e[2], e[3]);
        }
        println!();
    }
    println!("{}", tally_header());
    for group in [
        CondGroup::Base,
        CondGroup::Variant,
        CondGroup::Shaken,
        CondGroup::Hard,
    ] {
        for preset in Preset::all() {
            let sel: Vec<&PadOutcome> = outcomes
                .iter()
                .filter(|o| o.group == group && o.preset == preset)
                .collect();
            if sel.is_empty() {
                continue;
            }
            println!(
                "{}",
                tally_row(
                    &format!("{} {}", group.name(), preset.name()),
                    &tally(&sel, &lim)
                )
            );
            if group == CondGroup::Base {
                for look in Look::all() {
                    let sub: Vec<&PadOutcome> = sel
                        .iter()
                        .copied()
                        .filter(|o| o.name.contains(look.name()))
                        .collect();
                    if !sub.is_empty() && sub.len() != sel.len() {
                        println!(
                            "{}",
                            tally_row(
                                &format!("  {} {} {}", group.name(), preset.name(), look.name()),
                                &tally(&sub, &lim)
                            )
                        );
                    }
                }
                for part in ["접합 C1", "접합 C2", "단독 C1", "단독 C2"] {
                    let sub: Vec<&PadOutcome> = sel
                        .iter()
                        .copied()
                        .filter(|o| o.name.starts_with(part))
                        .collect();
                    if !sub.is_empty() && sub.len() != sel.len() {
                        println!(
                            "{}",
                            tally_row(
                                &format!("  {} {} {part}", group.name(), preset.name()),
                                &tally(&sub, &lim)
                            )
                        );
                    }
                }
            }
        }
    }

    // 어려운 조건: "자동"이 아니라 "확인 필요"가 나오는지.
    let hard: Vec<&PadOutcome> = outcomes.iter().filter(|o| o.expect_not_auto).collect();
    if !hard.is_empty() {
        let auto = hard
            .iter()
            .filter(|o| o.outline_status == OutlineStatus::Auto)
            .count();
        println!();
        println!(
            "어려운 조건 {}개 가운데 윤곽 자동 {auto}개(자동이면 정확해야 한다: 아래 '어긴 것' 참고)",
            hard.len()
        );
    }

    let all_rows = flag("--rows");
    let reasons = flag("--reasons");
    println!();
    println!("{}", outcome_header());
    let mut n_bad = 0;
    for o in &outcomes {
        let bad = !violations(o, &lim).is_empty();
        if bad {
            n_bad += 1;
        }
        if all_rows || bad {
            println!("{}", outcome_row(o, &lim));
            if reasons {
                for r in &o.reasons {
                    println!("    - {r}");
                }
            }
        }
    }
    println!();
    println!("합격선을 어긴 조건: {n_bad}개 / {}개", outcomes.len());

    // 벽마다: 찾은 Cu 면이 답보다 얼마나 안쪽인지(양수 = pad 안쪽, 음수 = 바깥쪽).
    if flag("--walls") {
        for c in &conds {
            if c.crop.is_some() {
                continue;
            }
            let Ok(run) = run_condition(c, &params) else {
                continue;
            };
            if let Some(m) = &run.outcome.metrics {
                println!(
                    "면 {}: 윗면 최대 오차 {:.2}, 아랫면 최대 오차 {:.2} (들이기 전, 화소)",
                    c.name, m.raw_top_max, m.raw_bottom_max
                );
            }
            for sw in &run.truth.sidewalls {
                let side = match sw.side {
                    pg_synth::WallSide::Left => pg_pad::Side::Left,
                    pg_synth::WallSide::Right => pg_pad::Side::Right,
                };
                let part = match sw.pad {
                    pg_synth::PadSide::Single => pg_pad::PadPart::Single,
                    pg_synth::PadSide::Upper => pg_pad::PadPart::Upper,
                    pg_synth::PadSide::Lower => pg_pad::PadPart::Lower,
                };
                let Some(wf) = run
                    .detection
                    .walls
                    .iter()
                    .find(|w| w.side == side && w.part == part)
                else {
                    println!("벽 {} {side:?} {part:?}: 짝 없음", c.name);
                    continue;
                };
                let sgn = if side == pg_pad::Side::Left {
                    1.0
                } else {
                    -1.0
                };
                let at = |f: f64| {
                    let y = sw.near.1 + f * (sw.far.1 - sw.near.1);
                    let x = sw.near.0 + f * (sw.far.0 - sw.near.0);
                    sgn * (wf.x_at(y) - x)
                };
                println!(
                    "벽 {} {side:?} {part:?}: 안쪽으로 {:+.2} / {:+.2} / {:+.2} (5%, 50%, 95%) {:?} barrier {:?} 윤곽 {:?}",
                    c.name,
                    at(0.05),
                    at(0.5),
                    at(0.95),
                    wf.method,
                    wf.barrier_px.map(|v| (v * 100.0).round() / 100.0),
                    run.detection.outline_status
                );
            }
        }
    }

    // 자세히 보기: 찾은 벽·면·접합선과 답의 수치.
    if flag("--detail") {
        for c in &conds {
            let Ok(run) = run_condition(c, &params) else {
                continue;
            };
            let det = &run.detection;
            println!();
            println!("## {}", c.name);
            for r in &run.outcome.reasons {
                println!("  - {r}");
            }
            for wl in &det.walls {
                println!(
                    "  벽 {:?} {:?}: y {:.1}..{:.1} x {:.2}..{:.2} 기울기 {:.4} {:?} 대비 {:.1} barrier {:?}",
                    wl.side,
                    wl.part,
                    wl.y_start,
                    wl.y_end,
                    wl.x_at(wl.y_start),
                    wl.x_at(wl.y_end),
                    wl.slope,
                    wl.method,
                    wl.contrast_dn,
                    wl.barrier_px
                );
            }
            for f in [&det.top, &det.bottom].into_iter().flatten() {
                println!(
                    "  면: y0 {:.2} 기울기 {:.5} x {:.0}..{:.0} {:?} 대비 {:.1} barrier {:?}",
                    f.line.y0,
                    f.line.slope,
                    f.x_start,
                    f.x_end,
                    f.method,
                    f.contrast_dn,
                    f.barrier_px
                );
            }
            println!(
                "  접합선 {:?} {:?} 약한 후보 {:?} 꺾임 {:?} 잔차 {:.2}",
                det.bond.status,
                det.bond.line,
                det.bond.weak_candidate,
                det.bond.kink_y,
                det.bond.max_residual
            );
            println!(
                "  점수(접합, 단독) {:?}, 문턱 {:.1} DN, 격자 {}px, 좌 가는 선 {:?}, 우 가는 선 {:?}",
                det.debug.kind_scores,
                det.debug.edge_threshold_dn,
                det.debug.grid_px,
                det.debug
                    .left_lines
                    .iter()
                    .map(|(p, r)| format!("y {:.1} ({r:+.1})", p.y))
                    .collect::<Vec<_>>(),
                det.debug
                    .right_lines
                    .iter()
                    .map(|(p, r)| format!("y {:.1} ({r:+.1})", p.y))
                    .collect::<Vec<_>>()
            );
            if c.crop.is_none() {
                for sw in &run.truth.sidewalls {
                    let slope = (sw.far.0 - sw.near.0) / (sw.far.1 - sw.near.1);
                    println!(
                        "  답 {:?} {:?}: near ({:.2}, {:.2}) far ({:.2}, {:.2}) 기울기 {:.4}",
                        sw.side, sw.pad, sw.near.0, sw.near.1, sw.far.0, sw.far.1, slope
                    );
                }
                println!(
                    "  답 접합선 {:?}, 윗면 {:?}",
                    run.truth.bond_line, run.truth.surface_line
                );
            }
            if flag("--points") {
                for q in &det.debug.wall_points {
                    println!("    점 y {:.1} x {:.2}", q.y, q.x);
                }
            }
        }
    }

    let out_all = value("--out");
    let out_bad = value("--out-bad");
    if let Some(dir) = out_all.as_ref().or(out_bad.as_ref()) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("{dir}: {e}");
            return;
        }
        for (c, o) in conds.iter().zip(&outcomes) {
            let interesting =
                !violations(o, &lim).is_empty() || o.outline_status != OutlineStatus::Auto;
            if out_all.is_none() && !interesting {
                continue;
            }
            let Ok(run) = run_condition(c, &params) else {
                continue;
            };
            let truth = if c.crop.is_some() {
                None
            } else {
                Some(&run.truth)
            };
            let rgb = overlay_rgb(&run.gray, truth, &run.detection);
            let png = png_rgb_stored(run.gray.w, run.gray.h, &rgb);
            let path = format!("{dir}/{}.png", file_name(&c.name));
            if let Err(e) = std::fs::write(&path, png) {
                eprintln!("{path}: {e}");
            }
            if flag("--gray") {
                // 겹쳐 그리지 않은 원본도 함께 쓴다(화소 값을 따로 들여다볼 때).
                let mut raw = Vec::with_capacity(run.gray.data.len() * 3);
                for &v in &run.gray.data {
                    raw.extend_from_slice(&[v, v, v]);
                }
                let path = format!("{dir}/{}_gray.png", file_name(&c.name));
                if let Err(e) = std::fs::write(&path, png_rgb_stored(run.gray.w, run.gray.h, &raw))
                {
                    eprintln!("{path}: {e}");
                }
            }
        }
    }
}
