//! `nl_means`를 이 PC의 OpenCV 4.13(`cv2.fastNlMeansDenoising`) 기준 출력과 화소 단위로 비교한다.
//!
//! 기준 자료는 `tools/gen_nlm_reference.py`가 만든 묶음 파일이고, 형식은 그 스크립트 머리 주석에 있다.
//! 시험은 다른 화소 수와 최대 차를 출력한다(`cargo test -p pg_filter -- --nocapture`로 볼 수 있다).

use pg_filter::nl_means;
use pg_img::Gray8;

const SMALL: &[u8] = include_bytes!("fixtures/nlm_small.bin");
const LARGE: &[u8] = include_bytes!("fixtures/nlm_large.bin");

/// 묶음에 든 시험 하나.
struct Case {
    image: usize,
    h: f32,
    template: u32,
    search: u32,
    crc: u32,
    expected: Option<Vec<u8>>,
}

/// 묶음 파일 내용.
struct Pack {
    images: Vec<(String, Gray8)>,
    cases: Vec<Case>,
}

/// 범위를 확인하며 읽는 커서.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .expect("기준 자료가 중간에 끊겼습니다");
        let out = &self.data[self.pos..end];
        self.pos = end;
        out
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().expect("2바이트"))
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("4바이트"))
    }
}

fn parse(data: &[u8]) -> Pack {
    let mut r = Reader { data, pos: 0 };
    assert_eq!(r.take(8), b"PGNLM1\0\0", "기준 자료의 머리 표시가 다릅니다");
    let mut images = Vec::new();
    for _ in 0..r.u32() {
        let name_len = usize::from(r.u16());
        let name = String::from_utf8(r.take(name_len).to_vec()).expect("영상 이름");
        let w = r.u32() as usize;
        let h = r.u32() as usize;
        let pixels = r.take(w * h).to_vec();
        images.push((name, Gray8 { w, h, data: pixels }));
    }
    let mut cases = Vec::new();
    for _ in 0..r.u32() {
        let image = r.u32() as usize;
        let h = f32::from_bits(r.u32());
        let template = r.u32();
        let search = r.u32();
        let crc = r.u32();
        let expected = if r.u8() != 0 {
            let (w, hh) = (images[image].1.w, images[image].1.h);
            Some(r.take(w * hh).to_vec())
        } else {
            None
        };
        cases.push(Case {
            image,
            h,
            template,
            search,
            crc,
            expected,
        });
    }
    assert_eq!(r.pos, data.len(), "기준 자료 끝에 남는 바이트가 있습니다");
    Pack { images, cases }
}

/// CRC-32(IEEE 802.3, zlib과 같은 값).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// 비교 결과 합계.
#[derive(Default)]
struct Totals {
    cases: usize,
    pixels: usize,
    different: usize,
    max_diff: u8,
    crc_mismatch: usize,
}

/// 묶음의 모든 시험을 돌려 차이를 센다. 조합마다 한 줄씩 출력한다.
fn run_pack(pack: &Pack, threads: usize) -> Totals {
    let mut totals = Totals::default();
    for case in &pack.cases {
        let (name, image) = &pack.images[case.image];
        let got =
            nl_means(image, case.h, case.template, case.search, threads).expect("nl_means 실패");
        assert_eq!((got.w, got.h), (image.w, image.h));
        let crc_ok = crc32(&got.data) == case.crc;
        let (different, max_diff) = match &case.expected {
            Some(expected) => {
                assert_eq!(crc32(expected), case.crc, "기준 자료의 CRC가 맞지 않습니다");
                let different = got
                    .data
                    .iter()
                    .zip(expected)
                    .filter(|(a, b)| a != b)
                    .count();
                let max_diff = got
                    .data
                    .iter()
                    .zip(expected)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                (Some(different), max_diff)
            }
            None => (None, 0),
        };
        totals.cases += 1;
        totals.pixels += got.data.len();
        totals.different += different.unwrap_or(0);
        totals.max_diff = totals.max_diff.max(max_diff);
        totals.crc_mismatch += usize::from(!crc_ok);
        let detail = match different {
            Some(d) => format!("다른 화소 {d}, 최대 차 {max_diff}"),
            None => "화소 비교 없음(CRC만)".to_string(),
        };
        println!(
            "{name} h={} template={} search={}: {detail}, CRC {}",
            case.h,
            case.template,
            case.search,
            if crc_ok { "일치" } else { "불일치" }
        );
    }
    println!(
        "합계: 시험 {}건, 화소 {}개 가운데 다른 화소 {}개, 최대 차 {} DN, CRC 불일치 {}건",
        totals.cases, totals.pixels, totals.different, totals.max_diff, totals.crc_mismatch
    );
    totals
}

#[test]
fn small_and_medium_images_match_opencv_exactly() {
    let pack = parse(SMALL);
    assert!(pack.images.len() >= 15 && pack.cases.len() >= 200);
    let totals = run_pack(&pack, 4);
    assert_eq!(
        totals.different, 0,
        "OpenCV 기준 출력과 다른 화소가 있습니다"
    );
    assert_eq!(totals.max_diff, 0);
    assert_eq!(totals.crc_mismatch, 0);
}

#[test]
fn large_image_matches_opencv_exactly() {
    let pack = parse(LARGE);
    assert_eq!(pack.images.len(), 1);
    assert_eq!((pack.images[0].1.w, pack.images[0].1.h), (1024, 768));
    let totals = run_pack(&pack, 0);
    assert_eq!(
        totals.different, 0,
        "OpenCV 기준 출력과 다른 화소가 있습니다"
    );
    assert_eq!(totals.max_diff, 0);
    assert_eq!(totals.crc_mismatch, 0);
}

#[test]
fn even_window_sizes_act_like_the_next_odd_size() {
    let pack = parse(SMALL);
    let (_, image) = pack
        .images
        .iter()
        .find(|(name, _)| name == "grain_160x120")
        .expect("grain_160x120");
    let odd = nl_means(image, 10.0, 7, 21, 2).unwrap();
    assert_eq!(nl_means(image, 10.0, 6, 20, 2).unwrap(), odd);
    assert_eq!(nl_means(image, 10.0, 7, 20, 2).unwrap(), odd);
    assert_eq!(nl_means(image, 10.0, 6, 21, 2).unwrap(), odd);
}

#[test]
fn thread_count_does_not_change_the_result() {
    let small = parse(SMALL);
    let large = parse(LARGE);
    let (_, medium) = small
        .images
        .iter()
        .find(|(name, _)| name == "grain_160x120")
        .expect("grain_160x120");
    let (_, big) = &large.images[0];
    // 큰 영상은 위쪽 200행만 잘라 쓴다(띠 4개, 조각 16개). 시험 시간을 줄이려는 것이다.
    let cropped = Gray8 {
        w: big.w,
        h: 200,
        data: big.data[..big.w * 200].to_vec(),
    };
    for (label, image, h, template, search) in [
        ("grain_160x120", medium, 10.0f32, 7u32, 21u32),
        ("grain_1024x200", &cropped, 15.0, 5, 15),
    ] {
        let reference = nl_means(image, h, template, search, 1).unwrap();
        for threads in [2, 3, 8, 16, 0] {
            let got = nl_means(image, h, template, search, threads).unwrap();
            let different = got
                .data
                .iter()
                .zip(&reference.data)
                .filter(|(a, b)| a != b)
                .count();
            println!("{label}: 스레드 1과 {threads}의 다른 화소 {different}");
            assert_eq!(different, 0, "{label}: 스레드 {threads}의 결과가 다릅니다");
        }
    }
}
