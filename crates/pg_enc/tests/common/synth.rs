//! 시험용 합성 자료. 테스트와 개발 도구(`examples/enc_tool.rs`)가 함께 쓴다.
//!
//! 회사 이미지를 쓸 수 없으므로 FIB 채널링 콘트라스트 영상과 비슷한 성질(밝기가 서로 다른 grain,
//! 약한 번짐, 화소 잡음)을 가진 영상과, 보고서에 들어갈 법한 글·XML을 고정 시드로 만든다.
//! 정수 연산만 쓰므로 어느 PC에서나 같은 자료가 나온다.

/// 고정 시드 난수(xorshift64*). 시드가 같으면 늘 같은 수열이 나온다.
pub struct Rng(u64);

impl Rng {
    /// 시드로 시작한다. 시드를 한 번 섞어 0이나 비슷한 시드끼리도 서로 다른 수열이 나오게 한다.
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Rng((z ^ (z >> 31)) | 1)
    }

    /// 다음 64비트 난수.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// 0 이상 `n` 미만의 난수(`n`은 1 이상).
    pub fn below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * u64::from(n)) >> 32) as u32
    }

    /// 난수 바이트 `n`개. 압축되지 않는 자료로 쓴다.
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 8);
        while out.len() < n {
            out.extend_from_slice(&self.next_u64().to_le_bytes());
        }
        out.truncate(n);
        out
    }
}

/// grain 지도: 화소마다 가장 가까운 씨앗의 번호. 씨앗은 한 변이 `cell`인 격자 칸마다 하나씩 무작위 위치에 둔다.
/// 돌려주는 값은 (화소별 번호, 번호별 밝기 40~215).
pub fn grain_map(w: usize, h: usize, cell: usize, seed: u64) -> (Vec<u32>, Vec<u8>) {
    let cell = cell.max(4);
    let gw = w / cell + 3;
    let gh = h / cell + 3;
    let mut rng = Rng::new(seed);
    let mut sx = vec![0i64; gw * gh];
    let mut sy = vec![0i64; gw * gh];
    let mut level = vec![0u8; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let i = gy * gw + gx;
            // 격자를 한 칸 바깥에서 시작해 영상 가장자리의 화소도 사방에 씨앗을 갖게 한다.
            sx[i] = (gx as i64 - 1) * cell as i64 + i64::from(rng.below(cell as u32));
            sy[i] = (gy as i64 - 1) * cell as i64 + i64::from(rng.below(cell as u32));
            level[i] = 40 + rng.below(176) as u8;
        }
    }
    let mut labels = vec![0u32; w * h];
    for y in 0..h {
        let gy = y / cell + 1;
        for x in 0..w {
            let gx = x / cell + 1;
            let mut best = i64::MAX;
            let mut best_i = 0usize;
            for ny in gy - 1..=gy + 1 {
                for nx in gx - 1..=gx + 1 {
                    let i = ny * gw + nx;
                    let dx = sx[i] - x as i64;
                    let dy = sy[i] - y as i64;
                    let d = dx * dx + dy * dy;
                    if d < best {
                        best = d;
                        best_i = i;
                    }
                }
            }
            labels[y * w + x] = best_i as u32;
        }
    }
    (labels, level)
}

/// FIB 채널링 콘트라스트 영상과 비슷한 8비트 회색 영상: grain마다 다른 밝기, 완만한 밝기 기울기,
/// 화소 잡음(번짐 뒤 표준편차 약 5), 약한 번짐.
pub fn photo(w: usize, h: usize, seed: u64) -> Vec<u8> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let (labels, level) = grain_map(w, h, 96, seed);
    let mut rng = Rng::new(seed ^ 0x5EED_F00D);
    let mut noisy = vec![0i32; w * h];
    for y in 0..h {
        for x in 0..w {
            let base = i32::from(level[labels[y * w + x] as usize]);
            let shade = ((x * 24) / w) as i32 - ((y * 16) / h) as i32;
            // 고른 난수 넷을 더해 종 모양에 가까운 잡음을 만든다(범위 -44~44).
            let r = rng.next_u64();
            let mut noise = -44i32;
            for k in 0..4 {
                noise += ((((r >> (16 * k)) & 0xFFFF) * 23) >> 16) as i32;
            }
            noisy[y * w + x] = base + shade + noise;
        }
    }
    // [1 2 1]/4 번짐을 가로와 세로로 한 번씩(가장자리는 복제).
    let mut tmp = vec![0i32; w * h];
    for y in 0..h {
        for x in 0..w {
            let l = noisy[y * w + x.saturating_sub(1)];
            let c = noisy[y * w + x];
            let r = noisy[y * w + (x + 1).min(w - 1)];
            tmp[y * w + x] = l + 2 * c + r;
        }
    }
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let u = tmp[y.saturating_sub(1) * w + x];
            let c = tmp[y * w + x];
            let d = tmp[(y + 1).min(h - 1) * w + x];
            out[y * w + x] = ((u + 2 * c + d + 8) >> 4).clamp(0, 255) as u8;
        }
    }
    out
}

/// grain 경계 마스크(0 또는 1): 오른쪽이나 아래 화소와 grain 번호가 다르면 1. 폭 1화소의 경계선이 된다.
/// `cell`은 grain 하나의 대략적인 크기(화소)다. [`photo`]와 같은 시드, `cell` 96이면 그 영상의 경계와 겹친다.
pub fn boundary_mask(w: usize, h: usize, cell: usize, seed: u64) -> Vec<u8> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let (labels, _) = grain_map(w, h, cell, seed);
    let mut mask = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let here = labels[y * w + x];
            let right = labels[y * w + (x + 1).min(w - 1)];
            let below = labels[(y + 1).min(h - 1) * w + x];
            mask[y * w + x] = u8::from(here != right || here != below);
        }
    }
    mask
}

/// 회색 영상 위에 경계선을 빨갛게 겹쳐 그린 RGB 영상(화면에 보여 줄 겹침 그림과 비슷하다).
pub fn overlay_rgb(w: usize, h: usize, seed: u64) -> Vec<u8> {
    let gray = photo(w, h, seed);
    let mask = boundary_mask(w, h, 96, seed);
    let mut out = Vec::with_capacity(w * h * 3);
    for (&g, &m) in gray.iter().zip(&mask) {
        if m != 0 {
            out.extend_from_slice(&[230, 40, 30]);
        } else {
            out.extend_from_slice(&[g, g, g]);
        }
    }
    out
}

const SUBJECTS: [&str; 12] = [
    "조건 A",
    "조건 B",
    "기준 조건",
    "pad 위쪽",
    "pad 아래쪽",
    "접합선 근처",
    "CASE 1 이미지",
    "CASE 2 이미지",
    "die 3번",
    "시료 12번",
    "annealing 300℃",
    "annealing 400℃",
];

const PHRASES: [&str; 14] = [
    "평균 절편 길이는",
    "grain 수는",
    "ECD 중앙값은",
    "기준 대비 차이는",
    "95% 신뢰구간은",
    "경계 길이의 합은",
    "픽셀 크기는",
    "스테이지 기울기는",
    "the mean intercept length is",
    "the number of grains is",
    "the boundary fraction is",
    "pad 폭은",
    "쌍정 경계 비율은",
    "제외한 이미지는",
];

const UNITS: [&str; 8] = ["nm", "µm", "개", "%", "nm/px", "°", "장", "px"];

const TAILS: [&str; 8] = [
    "입니다.",
    "로 계산되었습니다.",
    "(ASTM E112 절편법).",
    "이며 기준과 통계적으로 다르지 않습니다.",
    "이고, 설정은 전체 이미지에 같이 적용했습니다.",
    "as measured on the ion channelling contrast image.",
    "(수동 수정 없음).",
    "으로 보고서와 Excel에 같은 값이 들어갑니다.",
];

/// 보고서 본문과 비슷한 한국어·영어 글. 꼭 `bytes`바이트를 돌려준다(끝 글자가 잘릴 수 있다).
pub fn report_text(bytes: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut out = String::with_capacity(bytes + 256);
    let mut line = 0u32;
    while out.len() < bytes {
        let subject = SUBJECTS[rng.below(SUBJECTS.len() as u32) as usize];
        let phrase = PHRASES[rng.below(PHRASES.len() as u32) as usize];
        let unit = UNITS[rng.below(UNITS.len() as u32) as usize];
        let tail = TAILS[rng.below(TAILS.len() as u32) as usize];
        let whole = rng.below(2000);
        let frac = rng.below(1000);
        out.push_str(&format!(
            "{subject}의 {phrase} {whole}.{frac:03} {unit}{tail}"
        ));
        line += 1;
        out.push(if line.is_multiple_of(5) { '\n' } else { ' ' });
    }
    let mut data = out.into_bytes();
    data.truncate(bytes);
    data
}

/// Excel 시트 XML과 비슷한 자료(행마다 문자열 칸 하나와 숫자 칸 다섯). 꼭 `bytes`바이트를 돌려준다.
pub fn sheet_xml(bytes: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut out = String::with_capacity(bytes + 512);
    out.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    let mut row = 1u32;
    while out.len() < bytes {
        let subject = SUBJECTS[rng.below(SUBJECTS.len() as u32) as usize];
        out.push_str(&format!(
            "<row r=\"{row}\"><c r=\"A{row}\" t=\"inlineStr\"><is><t>{subject}</t></is></c>"
        ));
        for col in ['B', 'C', 'D', 'E', 'F'] {
            let whole = rng.below(900);
            let frac = rng.below(10_000);
            out.push_str(&format!("<c r=\"{col}{row}\"><v>{whole}.{frac:04}</v></c>"));
        }
        out.push_str("</row>");
        row += 1;
    }
    let mut data = out.into_bytes();
    data.truncate(bytes);
    data
}
