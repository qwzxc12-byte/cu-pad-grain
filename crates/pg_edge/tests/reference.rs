//! 기준 구현(OpenCV 4.13, 이 PC의 cv2)과의 비교, 스레드 무관성, 속도 측정.
//!
//! 기준 자료는 `tools/gen_edge_reference.py`가 만든 `tests/fixtures/`의 세 파일이고, 컴파일할 때 테스트
//! 실행 파일에 넣는다(실행 중에 파일을 읽지 않는다). 입력 영상은 `common`의 생성기로 다시 만들고
//! manifest의 SHA-256으로 Python 쪽과 같은지 확인한다.
//!
//! 차이 통계는 표준 출력에 적는다. `cargo test -p pg_edge -- --nocapture`로 볼 수 있다.

mod common;

use common::{Case, ImageCache, cases, sha256_hex};
use pg_edge::{canny, clahe, magnitude_l1, sobel_3x3, thresholds_from_sensitivity};
use pg_img::{Gray8, Image};
use std::time::Instant;

const MANIFEST: &str = include_str!("fixtures/manifest.txt");
const CANNY_FULL: &[u8] = include_bytes!("fixtures/canny_full.bin");
const CLAHE_FULL: &[u8] = include_bytes!("fixtures/clahe_full.bin");

/// CLAHE 합격선: 기준과의 차이가 화소마다 이 값(DN) 이하.
const CLAHE_MAX_DN: u8 = 1;
/// CLAHE 합격선: 다른 화소의 비율이 이 값 이하(0.1%).
const CLAHE_MAX_DIFF_FRACTION: f64 = 0.001;

#[test]
fn sha256_known_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // 블록 경계(55, 56, 64바이트)를 지나는 길이.
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        sha256_hex(&[b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn sobel_matches_opencv() {
    let list = cases(MANIFEST, "sobel");
    assert!(!list.is_empty(), "manifest에 sobel 경우가 없습니다");
    let mut cache = ImageCache::default();
    let mut pixels = 0usize;
    for case in &list {
        let img = cache.get(case);
        let (dx, dy) = sobel_3x3(img).expect("sobel_3x3 실패");
        let le_bytes =
            |v: &[i16]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>() };
        assert_eq!(
            sha256_hex(&le_bytes(&dx.data)),
            case.text("dx"),
            "dx {}",
            case.image_name()
        );
        assert_eq!(
            sha256_hex(&le_bytes(&dy.data)),
            case.text("dy"),
            "dy {}",
            case.image_name()
        );
        pixels += img.data.len();
    }
    println!(
        "[pg_edge] Sobel 기준 비교: 영상 {}개, 화소 {pixels}개의 dx·dy가 cv2.Sobel과 같음(SHA-256)",
        list.len()
    );
}

/// 비트로 묶은 마스크(높은 비트 먼저)에서 `i`번째 화소 값을 꺼낸다.
fn packed_bit(packed: &[u8], i: usize) -> u8 {
    (packed[i / 8] >> (7 - i % 8)) & 1
}

fn canny_params(case: &Case) -> (f64, f64, bool) {
    (case.num("low"), case.num("high"), case.num::<u8>("l2") == 1)
}

#[test]
fn canny_matches_opencv() {
    let list = cases(MANIFEST, "canny");
    assert!(!list.is_empty(), "manifest에 canny 경우가 없습니다");
    let mut cache = ImageCache::default();
    let (mut full_cases, mut digest_cases) = (0usize, 0usize);
    let (mut full_pixels, mut digest_pixels) = (0usize, 0usize);
    let mut diff_pixels = 0usize;
    let mut expected_edges = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for case in &list {
        let img = cache.get(case);
        let (low, high, l2) = canny_params(case);
        let got = canny(img, low, high, l2).expect("canny 실패");
        assert_eq!((got.w, got.h), (img.w, img.h));
        assert!(
            got.data.iter().all(|&v| v <= 1),
            "마스크는 0 또는 1이어야 합니다"
        );
        let name = format!("{} low={low} high={high} l2={l2}", case.image_name());
        let edges = got.data.iter().filter(|&&v| v == 1).count();
        let want_edges: usize = case.num("edges");
        expected_edges += want_edges;

        match case.blob() {
            Some((start, len)) => {
                // 기대 출력이 통째로 있다: 화소마다 견줘 다른 화소를 센다.
                let packed = &CANNY_FULL[start..start + len];
                assert_eq!(len, got.data.len().div_ceil(8), "{name}: blob 길이");
                let diff = got
                    .data
                    .iter()
                    .enumerate()
                    .filter(|&(i, &v)| v != packed_bit(packed, i))
                    .count();
                full_cases += 1;
                full_pixels += got.data.len();
                diff_pixels += diff;
                if diff > 0 {
                    failures.push(format!(
                        "{name}: 다른 화소 {diff}개 (경계 {edges}개, 기준 {want_edges}개)"
                    ));
                }
            }
            None => {
                digest_cases += 1;
                digest_pixels += got.data.len();
            }
        }
        // 모든 경우에 요약값(SHA-256, 경계 화소 수)도 견준다.
        if sha256_hex(&got.data) != case.text("out") || edges != want_edges {
            failures.push(format!(
                "{name}: SHA-256 또는 경계 수가 다름 (경계 {edges}개, 기준 {want_edges}개)"
            ));
        }
    }

    println!(
        "[pg_edge] Canny 기준 비교: 경우 {}개 = 화소별 비교 {full_cases}개({full_pixels}화소) + 요약값 비교 {digest_cases}개({digest_pixels}화소)",
        list.len()
    );
    println!(
        "[pg_edge]   화소별 비교에서 다른 화소 {diff_pixels}개, 기준 경계 화소 합 {expected_edges}개, 어긋난 경우 {}개",
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "cv2.Canny와 다른 경우:\n{}",
        failures.join("\n")
    );
    assert!(
        expected_edges > 100_000,
        "비교가 의미 있으려면 경계가 충분히 있어야 합니다"
    );
}

/// CLAHE 한 무리(영상 종류)의 차이 통계.
#[derive(Default)]
struct ClaheStats {
    cases: usize,
    full_cases: usize,
    full_pixels: usize,
    diff_pixels: usize,
    max_dn: u8,
    worst_fraction: f64,
    digest_cases: usize,
    digest_mismatch: usize,
}

/// 모든 CLAHE 경우를 돌려 `(전체 통계, 종류별 통계, 합격선을 넘은 경우)`를 돌려준다.
fn run_clahe_cases() -> (ClaheStats, Vec<(String, ClaheStats)>, Vec<String>) {
    let list = cases(MANIFEST, "clahe");
    assert!(!list.is_empty(), "manifest에 clahe 경우가 없습니다");
    let mut cache = ImageCache::default();
    let mut total = ClaheStats::default();
    let mut groups: Vec<(String, ClaheStats)> = Vec::new();
    let mut over_tolerance: Vec<String> = Vec::new();

    for case in &list {
        let img = cache.get(case);
        let (clip, tx, ty): (f64, u32, u32) = (case.num("clip"), case.num("tx"), case.num("ty"));
        let got = clahe(img, clip, tx, ty).expect("clahe 실패");
        assert_eq!((got.w, got.h), (img.w, img.h));
        let name = format!("{} clip={clip} tiles={tx}x{ty}", case.image_name());
        let same_digest = sha256_hex(&got.data) == case.text("out");
        let sum: u64 = got.data.iter().map(|&v| u64::from(v)).sum();
        let same_sum = sum == case.num::<u64>("sum");

        let group_name = format!(
            "{} {}x{}",
            case.text("kind"),
            case.text("w"),
            case.text("h")
        );
        if groups.last().map(|g| g.0.as_str()) != Some(group_name.as_str()) {
            groups.push((group_name, ClaheStats::default()));
        }
        let group = &mut groups.last_mut().expect("방금 넣었습니다").1;

        let record = |stats: &mut ClaheStats, diff: usize, max_dn: u8, full: bool| {
            stats.cases += 1;
            if full {
                stats.full_cases += 1;
                stats.full_pixels += got.data.len();
                stats.diff_pixels += diff;
                stats.max_dn = stats.max_dn.max(max_dn);
                stats.worst_fraction = stats
                    .worst_fraction
                    .max(diff as f64 / got.data.len() as f64);
            } else {
                stats.digest_cases += 1;
                stats.digest_mismatch += usize::from(!(same_digest && same_sum));
            }
        };

        match case.blob() {
            Some((start, len)) => {
                let want = &CLAHE_FULL[start..start + len];
                assert_eq!(len, got.data.len(), "{name}: blob 길이");
                let mut diff = 0usize;
                let mut max_dn = 0u8;
                for (&g, &w) in got.data.iter().zip(want) {
                    let d = g.abs_diff(w);
                    diff += usize::from(d != 0);
                    max_dn = max_dn.max(d);
                }
                // 통째로 견준 결과와 요약값 비교가 서로 맞아야 한다(기준 자료 자체의 점검).
                assert_eq!(
                    diff == 0,
                    same_digest,
                    "{name}: blob과 SHA-256이 서로 어긋납니다"
                );
                record(&mut total, diff, max_dn, true);
                record(group, diff, max_dn, true);
                let fraction = diff as f64 / got.data.len() as f64;
                if max_dn > CLAHE_MAX_DN || fraction > CLAHE_MAX_DIFF_FRACTION {
                    over_tolerance.push(format!(
                        "{name}: 다른 화소 {diff}개({:.4}%), 최대 차이 {max_dn} DN",
                        fraction * 100.0
                    ));
                }
            }
            None => {
                record(&mut total, 0, 0, false);
                record(group, 0, 0, false);
                if !(same_digest && same_sum) {
                    // 기대 출력이 요약값뿐이라 차이의 크기를 잴 수 없다. 합격선을 확인할 수 없으므로 실패로 본다.
                    over_tolerance.push(format!(
                        "{name}: 출력이 기준과 다름(요약값만 있어 크기는 알 수 없음, 화소 합 {sum})"
                    ));
                }
            }
        }
    }
    (total, groups, over_tolerance)
}

#[test]
fn clahe_matches_opencv() {
    let (total, groups, over_tolerance) = run_clahe_cases();
    println!(
        "[pg_edge] CLAHE 기준 비교: 경우 {}개 = 화소별 비교 {}개({}화소) + 요약값 비교 {}개",
        total.cases, total.full_cases, total.full_pixels, total.digest_cases
    );
    println!(
        "[pg_edge]   화소별 비교: 다른 화소 {}개({:.4}%), 최대 차이 {} DN, 한 경우의 다른 화소 비율 최대 {:.4}%",
        total.diff_pixels,
        total.diff_pixels as f64 / total.full_pixels as f64 * 100.0,
        total.max_dn,
        total.worst_fraction * 100.0
    );
    println!(
        "[pg_edge]   요약값 비교(SHA-256과 화소 합): {}개 가운데 다른 경우 {}개",
        total.digest_cases, total.digest_mismatch
    );
    for (name, g) in &groups {
        println!(
            "[pg_edge]   {name:<22} 경우 {:>3}개: 화소별 {:>3}개(다른 화소 {}개, 최대 {} DN), 요약값 {:>3}개(다른 경우 {}개)",
            g.cases, g.full_cases, g.diff_pixels, g.max_dn, g.digest_cases, g.digest_mismatch
        );
    }
    // 합격선: 최대 1 DN 차이, 다른 화소 0.1% 이하.
    assert!(
        over_tolerance.is_empty(),
        "합격선을 넘은 경우:\n{}",
        over_tolerance.join("\n")
    );
    // 목표: 완전 일치. 지금 구현은 모든 경우에서 화소 하나까지 같으므로 이것도 지킨다.
    assert_eq!(total.diff_pixels, 0, "기준과 완전히 같아야 합니다(목표)");
    assert_eq!(
        total.digest_mismatch, 0,
        "기준과 완전히 같아야 합니다(목표)"
    );
    assert!(total.full_pixels > 500_000 && total.digest_cases > 100);
}

/// 여러 스레드에서 동시에 같은 계산을 시켜 결과가 한 스레드에서 낸 것과 비트까지 같은지 본다.
#[test]
fn results_do_not_depend_on_thread_count() {
    let list = cases(MANIFEST, "canny");
    let case = list
        .iter()
        .find(|c| c.text("kind") == "grain" && c.text("w") == "321")
        .expect("manifest에 321x241 grain 영상이 있어야 합니다");
    let img = case.make_image();
    let run = |img: &Gray8| {
        let enhanced = clahe(img, 2.0, 8, 8).expect("clahe 실패");
        let (dx, dy) = sobel_3x3(&enhanced).expect("sobel 실패");
        let mag = magnitude_l1(&dx, &dy).expect("magnitude 실패");
        let edges_l1 = canny(&enhanced, 40.0, 100.0, false).expect("canny 실패");
        let edges_l2 = canny(&enhanced, 40.0, 100.0, true).expect("canny 실패");
        (enhanced, dx, dy, mag, edges_l1, edges_l2)
    };
    let reference = run(&img);
    assert!(reference.4.data.contains(&1), "경계가 하나는 나와야 합니다");
    for threads in [1usize, 2, 3, 8, 16] {
        let results = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads).map(|_| scope.spawn(|| run(&img))).collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("계산 스레드가 죽었습니다"))
                .collect::<Vec<_>>()
        });
        for (i, result) in results.iter().enumerate() {
            assert!(
                *result == reference,
                "스레드 {threads}개 중 {i}번째 결과가 다릅니다"
            );
        }
    }
}

/// 속도 측정. 평소 테스트에서는 건너뛴다.
/// `cargo test -p pg_edge --release -- --ignored --nocapture speed` 로 돌린다.
#[test]
#[ignore = "속도 측정용. --ignored 로 따로 돌린다"]
fn speed_3072x2048() {
    // 실제 촬영 크기(3072x2048)의 합성 grain 영상 두 장. 큰 기준 영상과 같은 생성기를 쓴다.
    // "잡음 없음"은 잡음 제거를 거친 영상에, "잡음 있음"(잡음 폭 ±28 DN)은 거치지 않은 영상에 가깝다.
    let grain = |amp: u32| -> Gray8 {
        let text = format!("canny kind=grain w=3072 h=2048 seed=901 a=64 b={amp}\n");
        cases(&text, "canny")[0].make_image()
    };
    let (low, high) = thresholds_from_sensitivity(50.0).expect("민감도 50");

    let best_ms = |f: &dyn Fn() -> usize| -> (f64, usize) {
        let mut best = f64::INFINITY;
        let mut check = 0;
        for _ in 0..9 {
            let start = Instant::now();
            check = f();
            best = best.min(start.elapsed().as_secs_f64() * 1000.0);
        }
        (best, check)
    };
    let count = |m: &Image<u8>| m.data.iter().filter(|&&v| v == 1).count();

    println!(
        "[pg_edge] 속도: 3072x2048(6.29 MP), 한 스레드, 9번 가운데 가장 빠른 값, 문턱 ({low}, {high})"
    );
    for (name, amp) in [("잡음 없음", 0), ("잡음 있음", 14)] {
        let img = grain(amp);
        let (t_clahe, _) = best_ms(&|| clahe(&img, 2.0, 8, 8).expect("clahe").data.len());
        let enhanced = clahe(&img, 2.0, 8, 8).expect("clahe");
        let (t_sobel, _) = best_ms(&|| sobel_3x3(&enhanced).expect("sobel").0.data.len());
        let (t_raw, e_raw) = best_ms(&|| count(&canny(&img, low, high, false).expect("canny")));
        let (t_l1, e_l1) = best_ms(&|| count(&canny(&enhanced, low, high, false).expect("canny")));
        let (t_l2, e_l2) = best_ms(&|| count(&canny(&enhanced, low, high, true).expect("canny")));
        println!(
            "[pg_edge]   {name}: clahe(clip 2.0, 타일 8x8) {t_clahe:.2} ms, sobel_3x3 {t_sobel:.2} ms"
        );
        println!("[pg_edge]   {name}: canny L1, 원래 영상     {t_raw:7.2} ms (경계 {e_raw}개)");
        println!("[pg_edge]   {name}: canny L1, CLAHE 뒤 영상 {t_l1:7.2} ms (경계 {e_l1}개)");
        println!("[pg_edge]   {name}: canny L2, CLAHE 뒤 영상 {t_l2:7.2} ms (경계 {e_l2}개)");
    }
}
