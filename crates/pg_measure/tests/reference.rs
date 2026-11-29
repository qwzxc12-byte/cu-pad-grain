//! Python(numpy·scipy·scikit-image)으로 따로 계산한 기준 자료와 견준다.
//!
//! 기준 자료는 `tools/gen_measure_reference.py`가 만들어 `tests/fixtures/`에 둔 것이다.
//! 파일은 컴파일할 때 테스트 실행 파일 안에 넣으므로 실행 중에 디스크를 읽지 않는다.
//! Python 쪽은 np.diff, regionprops, binary_dilation, 점과 직선 사이 거리 공식처럼
//! 이 crate와 다른 방법으로 같은 값을 계산한다. 실수 비교는 상대 오차 1e-12다.

mod common;

use std::collections::BTreeMap;

use common::{assert_all_close, assert_close};
use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, CutPiece, Dir, EndKind, Scale, Side, bond_metrics, cut_labels_at_line, ecd,
    intercepts, split_mask_at_line, test_lines,
};

const SINGLE: &str = include_str!("fixtures/ref_single.txt");
const PAIR: &str = include_str!("fixtures/ref_pair.txt");

/// 기준 자료 파일 하나.
struct Fixture {
    w: usize,
    h: usize,
    /// 격자가 아닌 줄(공백으로 나눈 낱말 목록).
    rows: Vec<Vec<String>>,
    /// `grid <이름>` 다음에 오는 `h`줄 x `w`개의 정수.
    grids: BTreeMap<String, Vec<u32>>,
}

fn parse(text: &str) -> Fixture {
    let mut fx = Fixture {
        w: 0,
        h: 0,
        rows: Vec::new(),
        grids: BTreeMap::new(),
    };
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let tokens: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        match tokens[0].as_str() {
            "size" => {
                fx.w = tokens[1].parse().unwrap();
                fx.h = tokens[2].parse().unwrap();
            }
            "grid" => {
                let mut data = Vec::with_capacity(fx.w * fx.h);
                for _ in 0..fx.h {
                    let row = lines.next().expect("격자 줄이 모자랍니다");
                    let before = data.len();
                    data.extend(row.split_whitespace().map(|t| t.parse::<u32>().unwrap()));
                    assert_eq!(data.len() - before, fx.w, "격자 줄의 길이가 다릅니다");
                }
                fx.grids.insert(tokens[1].clone(), data);
            }
            _ => fx.rows.push(tokens),
        }
    }
    fx
}

impl Fixture {
    /// 앞 낱말들이 `prefix`와 같은 줄을 모두 찾아, 그 뒤의 낱말들을 돌려준다.
    fn all(&self, prefix: &[&str]) -> Vec<&[String]> {
        self.rows
            .iter()
            .filter(|row| row.len() >= prefix.len() && row.iter().zip(prefix).all(|(a, b)| a == b))
            .map(|row| &row[prefix.len()..])
            .collect()
    }

    /// 그런 줄이 정확히 하나 있어야 한다.
    fn one(&self, prefix: &[&str]) -> &[String] {
        let found = self.all(prefix);
        assert_eq!(found.len(), 1, "{prefix:?} 줄이 {}개 있습니다", found.len());
        found[0]
    }

    fn grid(&self, name: &str) -> &[u32] {
        &self.grids[name]
    }

    fn labels(&self) -> Labels {
        Labels::from_vec(self.w, self.h, self.grid("labels").to_vec()).unwrap()
    }

    /// zone 격자에서 값이 `value`인 화소만 1인 마스크.
    fn zone(&self, value: u32) -> Mask {
        let data = self
            .grid("zone")
            .iter()
            .map(|&z| u8::from(z == value))
            .collect();
        Mask::from_vec(self.w, self.h, data).unwrap()
    }

    fn scale(&self) -> Scale {
        let row = self.one(&["scale"]);
        Scale {
            px_w_nm: f(&row[0]),
            px_h_nm: f(&row[1]),
        }
    }
}

fn f(token: &str) -> f64 {
    token.parse().unwrap()
}

fn u(token: &str) -> usize {
    token.parse().unwrap()
}

fn opt_f(token: &str) -> Option<f64> {
    if token == "none" {
        None
    } else {
        Some(f(token))
    }
}

#[track_caller]
fn assert_opt_close(got: Option<f64>, want: Option<f64>) {
    match (got, want) {
        (Some(g), Some(w)) => assert_close(g, w),
        (None, None) => {}
        _ => panic!("한쪽만 값이 있습니다: 얻은 값 {got:?}, 기대 값 {want:?}"),
    }
}

/// 영역 하나의 시험선 위치·절편·ECD를 기준 자료와 견준다.
fn check_region(fx: &Fixture, name: &str, labels: &Labels, region: &Mask, cut: &Mask) {
    let scale = fx.scale();
    let min_run = u(&fx.one(&["min_run_px"])[0]);
    let per_dir = u(&fx.one(&["lines_per_dir"])[0]);
    let dirs = [("h", Dir::Horizontal), ("v", Dir::Vertical)];

    let mut lines = test_lines(region, Dir::Horizontal, per_dir);
    lines.extend(test_lines(region, Dir::Vertical, per_dir));
    for (tag, dir) in dirs {
        let want: Vec<usize> = fx.one(&["lines", name, tag])[1..]
            .iter()
            .map(|t| u(t))
            .collect();
        let got: Vec<usize> = lines
            .iter()
            .filter(|l| l.dir == dir)
            .map(|l| l.pos)
            .collect();
        assert_eq!(got, want, "{name} {tag} 시험선 위치");
        assert!(!want.is_empty());
    }

    let r = intercepts(labels, region, Some(cut), &scale, &lines, min_run).unwrap();
    for (tag, dir) in dirs {
        let d = r.dir(dir);
        // dir 줄: 길이 합(화소), 경계 수, 잘린 끝 수, 구간 수, 유효 시험선 수, 가중 절편 수, 평균 절편(nm)
        let want = fx.one(&["dir", name, tag]);
        assert_eq!(
            d.total_length_px,
            u(&want[0]) as u64,
            "{name} {tag} 길이 합"
        );
        assert_eq!(d.boundaries, u(&want[1]) as u64, "{name} {tag} 경계 수");
        assert_eq!(d.cut_ends, u(&want[2]) as u64, "{name} {tag} 잘린 끝 수");
        assert_eq!(d.runs, u(&want[3]), "{name} {tag} 구간 수");
        assert_eq!(d.valid_lines, u(&want[4]), "{name} {tag} 유효 시험선 수");
        assert_eq!(d.weighted_count, f(&want[5]), "{name} {tag} 가중 절편 수");
        assert_opt_close(d.mean_nm, opt_f(&want[6]));

        // complete 줄: 양 끝이 잘리지 않은 조각의 길이(nm), 시험선·구간·조각 순서
        let want: Vec<f64> = fx.one(&["complete", name, tag])[1..]
            .iter()
            .map(|t| f(t))
            .collect();
        assert_all_close(&d.complete_lengths_nm, &want);

        // run 줄: 위치, 시작, 끝, k, 시작이 잘린 끝인지, 끝이 잘린 끝인지
        let want: Vec<Vec<usize>> = fx
            .all(&["run", name, tag])
            .iter()
            .map(|row| row.iter().map(|t| u(t)).collect())
            .collect();
        let got: Vec<Vec<usize>> = r
            .lines
            .iter()
            .filter(|rec| rec.line.dir == dir)
            .flat_map(|rec| {
                rec.runs.iter().map(|run| {
                    assert_eq!(run.k, run.boundaries.len());
                    vec![
                        rec.line.pos,
                        run.start,
                        run.end,
                        run.k,
                        usize::from(run.start_kind == EndKind::Cut),
                        usize::from(run.end_kind == EndKind::Cut),
                    ]
                })
            })
            .collect();
        assert_eq!(got, want, "{name} {tag} 구간 기록");
    }
    let want = fx.one(&["mean", name]);
    assert_opt_close(r.mean_nm, opt_f(&want[0]));
    assert_opt_close(r.v_over_h, opt_f(&want[1]));

    // grain 줄: 번호, 넓이(화소), 잘림, ECD(nm), 무게중심 x, y  (skimage regionprops)
    let e = ecd(labels, region, Some(cut), &scale).unwrap();
    let want = fx.all(&["grain", name]);
    assert_eq!(e.grains.len(), want.len(), "{name} grain 수");
    for (g, row) in e.grains.iter().zip(&want) {
        assert_eq!(g.label as usize, u(&row[0]));
        assert_eq!(g.area_px, u(&row[1]) as u64, "grain {} 넓이", g.label);
        assert_eq!(g.cut, u(&row[2]) == 1, "grain {} 잘림 여부", g.label);
        assert_close(g.ecd_nm, f(&row[3]));
        assert_close(g.centroid_x, f(&row[4]));
        assert_close(g.centroid_y, f(&row[5]));
    }
    let want = fx.one(&["ecd", name]);
    assert_eq!(e.uncut_count, u(&want[0]), "{name} 잘리지 않은 grain 수");
    assert_opt_close(e.mean_ecd_nm, opt_f(&want[1]));
}

#[test]
fn single_pad_matches_python_reference() {
    let fx = parse(SINGLE);
    assert_eq!(fx.one(&["kind"])[0], "single");
    let labels = fx.labels();
    let region = fx.zone(1);
    let cut = fx.zone(3);
    check_region(&fx, "pad", &labels, &region, &cut);

    // 이 자료가 끝 규칙을 실제로 시험하는지 확인한다: 오른쪽은 영상 테두리, 윗변 일부는 cut 마스크.
    assert!(
        u(&fx.one(&["dir", "pad", "h"])[2]) > 0,
        "가로 구간에 잘린 끝이 있어야 합니다"
    );
    assert!(
        u(&fx.one(&["dir", "pad", "v"])[2]) > 0,
        "세로 구간에 잘린 끝이 있어야 합니다"
    );
    let cut_grains = fx
        .all(&["grain", "pad"])
        .iter()
        .filter(|row| row[2] == "1")
        .count();
    assert!(
        cut_grains > 10,
        "잘린 grain이 충분히 있어야 합니다: {cut_grains}"
    );
}

#[test]
fn bonded_pair_matches_python_reference() {
    let fx = parse(PAIR);
    assert_eq!(fx.one(&["kind"])[0], "pair");
    let labels = fx.labels();
    let upper = fx.zone(1);
    let lower = fx.zone(2);
    let cut = fx.zone(3);
    let scale = fx.scale();
    let row = fx.one(&["line"]);
    let line = BondLine {
        y0: f(&row[0]),
        slope: f(&row[1]),
    };
    let min_bridge = f(&fx.one(&["min_bridge_nm"])[0]);

    // 도우미: 합친 마스크를 접합선에서 가르면 Python이 화소 중심으로 가른 것과 같다.
    let pair_data: Vec<u8> = upper
        .data
        .iter()
        .zip(&lower.data)
        .map(|(a, b)| a | b)
        .collect();
    let pair = Mask::from_vec(fx.w, fx.h, pair_data).unwrap();
    let (got_upper, got_lower) = split_mask_at_line(&pair, &line).unwrap();
    assert_eq!(got_upper, upper);
    assert_eq!(got_lower, lower);

    // 도우미: 접합선에서 자른 번호 지도와 조각의 출처.
    let cut_map = cut_labels_at_line(&labels, &line).unwrap();
    assert_eq!(cut_map.labels.data.as_slice(), fx.grid("cut_labels"));
    let row = fx.one(&["cut_pieces"]);
    let want: Vec<CutPiece> = row[1..]
        .chunks(2)
        .map(|p| CutPiece {
            source: p[0].parse().unwrap(),
            side: if p[1] == "0" {
                Side::Upper
            } else {
                Side::Lower
            },
        })
        .collect();
    assert_eq!(want.len(), u(&row[0]));
    assert_eq!(cut_map.pieces, want);

    // pad별 시험선·절편·ECD
    check_region(&fx, "upper", &labels, &upper, &cut);
    check_region(&fx, "lower", &labels, &lower, &cut);
    // 자른 번호 지도로 재도 같은 기준값이 나온다(번호만 달라지므로 grain 줄은 빼고 본다).
    let scale_row = fx.scale();
    for (name, pad) in [("upper", &upper), ("lower", &lower)] {
        let a = ecd(&labels, pad, Some(&cut), &scale_row).unwrap();
        let b = ecd(&cut_map.labels, pad, Some(&cut), &scale_row).unwrap();
        assert_eq!(a.mean_ecd_nm, b.mean_ecd_nm, "{name}");
        assert_eq!(a.uncut_count, b.uncut_count, "{name}");
    }

    // 접합면 지표
    let m = bond_metrics(
        &labels,
        &upper,
        &lower,
        Some(&cut),
        &line,
        &scale,
        min_bridge,
    )
    .unwrap();
    // bond 줄: 겹침 열 수, 겹침 길이, 다리 열 수, 다리 길이, BIF, 열 하나의 접합선 길이
    let want = fx.one(&["bond"]);
    assert_eq!(m.overlap_cols, u(&want[0]));
    assert_close(m.overlap_length_nm, f(&want[1]));
    assert_eq!(m.bridge_cols, u(&want[2]));
    assert_close(m.bridge_length_nm, f(&want[3]));
    assert_opt_close(m.bif, opt_f(&want[4]));
    assert_close(m.col_length_nm, f(&want[5]));
    // bridge·narrow 줄: 번호, 시작 열, 끝 열, 폭(nm)
    for (key, got) in [("bridge", &m.bridges), ("narrow", &m.narrow_candidates)] {
        let want = fx.all(&[key]);
        assert_eq!(got.len(), want.len(), "{key} 수");
        for (b, row) in got.iter().zip(&want) {
            assert_eq!(
                (b.label as usize, b.x_start, b.x_end),
                (u(&row[0]), u(&row[1]), u(&row[2]))
            );
            assert_close(b.width_nm, f(&row[3]));
        }
    }
    assert!(m.bridges.len() >= 5 && !m.narrow_candidates.is_empty());
    // straddler 줄: 번호, 반대쪽(0 = 위, 1 = 아래), 깊이(nm), 위 넓이, 아래 넓이
    let want = fx.all(&["straddler"]);
    assert_eq!(m.straddlers.len(), want.len());
    for (s, row) in m.straddlers.iter().zip(&want) {
        assert_eq!(s.label as usize, u(&row[0]));
        assert_eq!(
            s.opposite,
            if row[1] == "0" {
                Side::Upper
            } else {
                Side::Lower
            }
        );
        assert_close(s.depth_nm, f(&row[2]));
        assert_eq!(
            (s.upper_area_px, s.lower_area_px),
            (u(&row[3]) as u64, u(&row[4]) as u64)
        );
    }
    // 두 쪽이 모두 나와야 "먼 쪽 모서리"의 두 경우를 다 시험한 것이다.
    assert!(m.straddlers.iter().any(|s| s.opposite == Side::Upper));
    assert!(m.straddlers.iter().any(|s| s.opposite == Side::Lower));
    // gpd 줄: 깊이 합, 걸친 grain 수, 위 평균 ECD, 아래 평균 ECD, 위 grain 수, 아래 grain 수, D_max, GPD
    let want = fx.one(&["gpd"]);
    assert_close(m.depth_sum_nm, f(&want[0]));
    assert_eq!(m.depth_count, u(&want[1]));
    assert_opt_close(m.upper_mean_ecd_nm, opt_f(&want[2]));
    assert_opt_close(m.lower_mean_ecd_nm, opt_f(&want[3]));
    assert_eq!(
        (m.upper_ecd_count, m.lower_ecd_count),
        (u(&want[4]), u(&want[5]))
    );
    assert_opt_close(m.d_max_nm, opt_f(&want[6]));
    assert_opt_close(m.gpd, opt_f(&want[7]));
}
