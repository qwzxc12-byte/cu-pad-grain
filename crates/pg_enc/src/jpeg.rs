//! 기본(baseline, 순차 DCT, Huffman) JPEG 쓰기.
//!
//! - 8비트 회색(성분 1개)과 8비트 RGB(YCbCr로 바꿔 4:4:4 또는 4:2:0으로 저장)를 쓴다.
//! - 품질 1~100은 IJG(libjpeg) 방식으로 표준 양자화 표(ITU-T T.81 부록 K.1·K.2)를 조정한다.
//! - Huffman 표는 표준 표(부록 K.3)를 그대로 쓴다. 머리는 JFIF 1.01이고 화소 밀도는 "단위 없음 1:1"로 적는다.
//! - 8의 배수가 아닌 크기는 가장자리 화소를 복제해 블록을 채운다. 4:2:0에서 MCU(16x16)를 채우려고 넣는
//!   영상 밖의 밝기 블록은 앞 블록과 DC가 같은 평평한 블록으로 쓴다.
//! - DCT, 양자화, 색 변환을 모두 정수로 계산하므로 어느 PC에서나 바이트까지 같은 결과가 나온다.
//!   DCT는 Loeffler·Ligtenberg·Moschytz의 정수 알고리즘(libjpeg의 기본 "느리지만 정확한" DCT와 같은 계열)이다.
//! - 재시작 표시(DRI), 주석(COM), EXIF는 넣지 않는다.
//!
//! 계산 순서와 반올림을 libjpeg에 맞췄다. `tools/check_enc.py`로 견주어 보면 Pillow(libjpeg-turbo)가 같은 품질·
//! 같은 색차 표본 방식으로 만든 파일과 바이트까지 같다(회색, RGB 4:4:4, RGB 4:2:0, 8·16의 배수가 아닌 크기 포함).
//! 이것은 확인해 둔 사실일 뿐 약속은 아니다. 약속하는 것은 "같은 입력이면 같은 출력"이다.

use crate::EncError;

/// RGB를 저장할 때 색차(Cb·Cr) 성분을 얼마나 줄일지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Subsampling {
    /// 4:4:4. 색차를 줄이지 않는다. 가는 색 선(경계 겹쳐 그리기)이 번지지 않는다.
    S444,
    /// 4:2:0. 색차를 가로·세로 절반으로 줄인다. 사진류에서 파일이 더 작다.
    #[default]
    S420,
}

/// 8비트 회색 영상을 기본 JPEG로 쓴다.
///
/// - `data`: 화소마다 1바이트, 길이는 `w * h`(행 우선).
/// - `quality`: 1(가장 작고 거칠다)~100(가장 크고 곱다). 보통 75~90을 쓴다.
/// - 오류: 가로나 세로가 0이거나 65535를 넘으면 [`EncError::BadSize`], 길이가 맞지 않으면 [`EncError::BadLength`],
///   품질이 1~100 밖이면 [`EncError::BadParam`].
pub fn encode_gray_jpeg(w: u32, h: u32, data: &[u8], quality: u8) -> Result<Vec<u8>, EncError> {
    let (width, height) = check_input(w, h, 1, data.len(), quality)?;
    let luma_q = scaled_table(&BASE_LUMA_Q, quality);
    let divisors = divisors(&luma_q);
    let dc = EncodeTable::new(&DC_LUMA);
    let ac = EncodeTable::new(&AC_LUMA);

    let mut out = Vec::with_capacity(data.len() / 4 + 1024);
    push_soi_and_jfif(&mut out);
    push_dqt(&mut out, 0, &luma_q);
    push_sof0(&mut out, w, h, &[(1, 0x11, 0)]);
    push_dht(&mut out, 0, 0, &DC_LUMA);
    push_dht(&mut out, 1, 0, &AC_LUMA);
    push_sos(&mut out, &[(1, 0x00)]);

    let plane = Plane {
        data,
        width,
        height,
    };
    let mut sink = BitSink::new(out);
    let mut block = [0i32; 64];
    let mut pred = 0i32;
    for by in 0..height.div_ceil(8) {
        for bx in 0..width.div_ceil(8) {
            plane.load_block(bx * 8, by * 8, &mut block);
            fdct(&mut block);
            let zz = quantize(&block, &divisors);
            encode_block(&mut sink, &zz, &mut pred, &dc, &ac);
        }
    }
    Ok(sink.finish())
}

/// 8비트 RGB 영상을 기본 JPEG(YCbCr)로 쓴다.
///
/// - `data`: 화소마다 (R, G, B) 3바이트, 길이는 `w * h * 3`(행 우선).
/// - `quality`: 1~100. 밝기 성분과 색차 성분의 양자화 표에 함께 적용한다.
/// - `subsampling`: 색차를 줄이는 정도.
/// - 오류는 [`encode_gray_jpeg`]과 같다.
pub fn encode_rgb_jpeg(
    w: u32,
    h: u32,
    data: &[u8],
    quality: u8,
    subsampling: Subsampling,
) -> Result<Vec<u8>, EncError> {
    let (width, height) = check_input(w, h, 3, data.len(), quality)?;
    let luma_q = scaled_table(&BASE_LUMA_Q, quality);
    let chroma_q = scaled_table(&BASE_CHROMA_Q, quality);
    let luma_div = divisors(&luma_q);
    let chroma_div = divisors(&chroma_q);
    let dc_luma = EncodeTable::new(&DC_LUMA);
    let ac_luma = EncodeTable::new(&AC_LUMA);
    let dc_chroma = EncodeTable::new(&DC_CHROMA);
    let ac_chroma = EncodeTable::new(&AC_CHROMA);

    // 색 변환: JFIF의 YCbCr(BT.601, 0~255 전 범위). 16비트 고정소수점으로 계산한다.
    let pixels = width * height;
    let mut y_plane = vec![0u8; pixels];
    let mut cb_full = vec![0u8; pixels];
    let mut cr_full = vec![0u8; pixels];
    // 길이가 3의 배수임은 위에서 확인했으므로 남는 바이트는 없다.
    for (((rgb, y), cb), cr) in data
        .as_chunks::<3>()
        .0
        .iter()
        .zip(y_plane.iter_mut())
        .zip(cb_full.iter_mut())
        .zip(cr_full.iter_mut())
    {
        let (r, g, b) = (i32::from(rgb[0]), i32::from(rgb[1]), i32::from(rgb[2]));
        *y = ((19_595 * r + 38_470 * g + 7_471 * b + 32_768) >> 16) as u8;
        // 색차의 반올림 값은 0.5보다 아주 조금 작게 주어 결과가 255를 넘지 않게 한다.
        *cb = ((-11_059 * r - 21_709 * g + 32_768 * b + (128 << 16) + 32_767) >> 16) as u8;
        *cr = ((32_768 * r - 27_439 * g - 5_329 * b + (128 << 16) + 32_767) >> 16) as u8;
    }

    let h420 = subsampling == Subsampling::S420;
    // MCU 하나가 덮는 밝기 블록 수(가로·세로).
    let step = if h420 { 2 } else { 1 };
    let y_blocks_w = width.div_ceil(8);
    let y_blocks_h = height.div_ceil(8);
    let mcus_w = y_blocks_w.div_ceil(step);
    let mcus_h = y_blocks_h.div_ceil(step);
    let (cw, ch, cb_plane, cr_plane) = if h420 {
        // 줄인 평면의 가로는 MCU 경계까지 채운 폭으로 만든다(영상 폭의 절반보다 최대 7화소 넓다).
        let cw = mcus_w * 8;
        let ch = height.div_ceil(2);
        (
            cw,
            ch,
            downsample_2x2(&cb_full, width, height, cw),
            downsample_2x2(&cr_full, width, height, cw),
        )
    } else {
        (width, height, cb_full, cr_full)
    };

    let mut out = Vec::with_capacity(data.len() / 8 + 1024);
    push_soi_and_jfif(&mut out);
    push_dqt(&mut out, 0, &luma_q);
    push_dqt(&mut out, 1, &chroma_q);
    let y_sampling = if h420 { 0x22 } else { 0x11 };
    push_sof0(
        &mut out,
        w,
        h,
        &[(1, y_sampling, 0), (2, 0x11, 1), (3, 0x11, 1)],
    );
    push_dht(&mut out, 0, 0, &DC_LUMA);
    push_dht(&mut out, 1, 0, &AC_LUMA);
    push_dht(&mut out, 0, 1, &DC_CHROMA);
    push_dht(&mut out, 1, 1, &AC_CHROMA);
    push_sos(&mut out, &[(1, 0x00), (2, 0x11), (3, 0x11)]);

    let y = Plane {
        data: &y_plane,
        width,
        height,
    };
    let cb = Plane {
        data: &cb_plane,
        width: cw,
        height: ch,
    };
    let cr = Plane {
        data: &cr_plane,
        width: cw,
        height: ch,
    };
    let mut sink = BitSink::new(out);
    let mut block = [0i32; 64];
    let (mut pred_y, mut pred_cb, mut pred_cr) = (0i32, 0i32, 0i32);
    for my in 0..mcus_h {
        for mx in 0..mcus_w {
            for iy in 0..step {
                for ix in 0..step {
                    let bx = mx * step + ix;
                    let by = my * step + iy;
                    if bx < y_blocks_w && by < y_blocks_h {
                        y.load_block(bx * 8, by * 8, &mut block);
                        fdct(&mut block);
                        let zz = quantize(&block, &luma_div);
                        encode_block(&mut sink, &zz, &mut pred_y, &dc_luma, &ac_luma);
                    } else {
                        // 영상 밖에 놓여 MCU를 채우기만 하는 블록: 앞 블록과 같은 밝기의 평평한 블록으로 쓴다.
                        let mut flat = [0i16; 64];
                        flat[0] = pred_y as i16;
                        encode_block(&mut sink, &flat, &mut pred_y, &dc_luma, &ac_luma);
                    }
                }
            }
            for (plane, pred) in [(&cb, &mut pred_cb), (&cr, &mut pred_cr)] {
                plane.load_block(mx * 8, my * 8, &mut block);
                fdct(&mut block);
                let zz = quantize(&block, &chroma_div);
                encode_block(&mut sink, &zz, pred, &dc_chroma, &ac_chroma);
            }
        }
    }
    Ok(sink.finish())
}

/// 크기, 자료 길이, 품질을 검사하고 (가로, 세로)를 `usize`로 돌려준다.
fn check_input(
    w: u32,
    h: u32,
    channels: u64,
    actual: usize,
    quality: u8,
) -> Result<(usize, usize), EncError> {
    if w == 0 || h == 0 {
        return Err(EncError::BadSize(format!(
            "영상의 가로와 세로는 1 이상이어야 합니다(받은 크기: {w}x{h})."
        )));
    }
    if w > 65_535 || h > 65_535 {
        return Err(EncError::BadSize(format!(
            "JPEG는 가로·세로가 65535 화소를 넘을 수 없습니다(받은 크기: {w}x{h})."
        )));
    }
    if !(1..=100).contains(&quality) {
        return Err(EncError::BadParam(format!(
            "JPEG 품질은 1~100이어야 합니다(받은 값: {quality})."
        )));
    }
    let expected = u64::from(w) * u64::from(h) * channels;
    if expected != actual as u64 {
        return Err(EncError::BadLength {
            expected,
            actual: actual as u64,
        });
    }
    // 길이가 맞으므로 가로·세로는 usize에 들어간다(둘 다 65535 이하).
    Ok((w as usize, h as usize))
}

// ---------------------------------------------------------------------------
// 표준 표
// ---------------------------------------------------------------------------

/// 지그재그 순서 k번째 계수의 행 우선 위치.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// 밝기 성분의 표준 양자화 표(부록 K.1, 행 우선).
const BASE_LUMA_Q: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// 색차 성분의 표준 양자화 표(부록 K.2, 행 우선).
const BASE_CHROMA_Q: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// Huffman 표의 정의: 길이별 코드 수(1~16비트)와 코드 순서대로 늘어놓은 기호.
struct HuffSpec {
    counts: [u8; 16],
    symbols: &'static [u8],
}

/// 밝기 DC 표(부록 K.3.1).
const DC_LUMA: HuffSpec = HuffSpec {
    counts: [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
    symbols: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
};

/// 색차 DC 표(부록 K.3.1).
const DC_CHROMA: HuffSpec = HuffSpec {
    counts: [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
    symbols: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
};

/// 밝기 AC 표(부록 K.3.2).
const AC_LUMA: HuffSpec = HuffSpec {
    counts: [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D],
    symbols: &[
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52,
        0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64,
        0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
        0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6,
        0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3,
        0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8,
        0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ],
};

/// 색차 AC 표(부록 K.3.2).
const AC_CHROMA: HuffSpec = HuffSpec {
    counts: [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
    symbols: &[
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33,
        0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18,
        0x19, 0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63,
        0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
        0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4,
        0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA,
        0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7,
        0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ],
};

/// 기호 → (코드, 비트 수) 표. 표에 없는 기호의 비트 수는 0이다.
struct EncodeTable {
    code: [u16; 256],
    size: [u8; 256],
}

impl EncodeTable {
    /// 표 정의에서 코드를 만든다(부록 C의 절차: 짧은 코드부터 차례로 번호를 준다).
    fn new(spec: &HuffSpec) -> Self {
        let mut table = EncodeTable {
            code: [0; 256],
            size: [0; 256],
        };
        let mut code = 0u32;
        let mut k = 0usize;
        for (i, &count) in spec.counts.iter().enumerate() {
            for _ in 0..count {
                if let Some(&sym) = spec.symbols.get(k) {
                    table.code[usize::from(sym)] = code as u16;
                    table.size[usize::from(sym)] = (i + 1) as u8;
                }
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        table
    }
}

/// 품질에 맞춰 표준 양자화 표를 조정한다(IJG 방식). 결과는 행 우선이고 값은 1~255다.
fn scaled_table(base: &[u16; 64], quality: u8) -> [u16; 64] {
    let q = u32::from(quality.clamp(1, 100));
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let mut table = [0u16; 64];
    for (t, &b) in table.iter_mut().zip(base) {
        *t = ((u32::from(b) * scale + 50) / 100).clamp(1, 255) as u16;
    }
    table
}

/// DCT 결과(참값의 8배)를 나눌 값: 양자화 값 × 8.
fn divisors(table: &[u16; 64]) -> [i32; 64] {
    let mut d = [0i32; 64];
    for (d, &q) in d.iter_mut().zip(table) {
        *d = i32::from(q) * 8;
    }
    d
}

// ---------------------------------------------------------------------------
// 머리 쓰기
// ---------------------------------------------------------------------------

fn push_marker(out: &mut Vec<u8>, marker: u8, body_len: usize) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&((body_len + 2) as u16).to_be_bytes());
}

/// SOI와 JFIF 1.01 APP0(밀도 단위 없음, 1:1, 미리보기 없음).
fn push_soi_and_jfif(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0xFF, 0xD8]);
    push_marker(out, 0xE0, 14);
    out.extend_from_slice(b"JFIF\0");
    out.extend_from_slice(&[1, 1, 0, 0, 1, 0, 1, 0, 0]);
}

/// 양자화 표 하나(8비트 정밀도). 값은 지그재그 순서로 적는다.
fn push_dqt(out: &mut Vec<u8>, id: u8, table: &[u16; 64]) {
    push_marker(out, 0xDB, 65);
    out.push(id);
    for &pos in &ZIGZAG {
        out.push(table[pos] as u8);
    }
}

/// 기본 DCT 프레임 머리. `components`는 (번호, 가로·세로 표본 비율, 양자화 표 번호).
fn push_sof0(out: &mut Vec<u8>, w: u32, h: u32, components: &[(u8, u8, u8)]) {
    push_marker(out, 0xC0, 6 + 3 * components.len());
    out.push(8);
    out.extend_from_slice(&(h as u16).to_be_bytes());
    out.extend_from_slice(&(w as u16).to_be_bytes());
    out.push(components.len() as u8);
    for &(id, sampling, table) in components {
        out.extend_from_slice(&[id, sampling, table]);
    }
}

/// Huffman 표 하나. `class`는 0이면 DC, 1이면 AC.
fn push_dht(out: &mut Vec<u8>, class: u8, id: u8, spec: &HuffSpec) {
    push_marker(out, 0xC4, 17 + spec.symbols.len());
    out.push((class << 4) | id);
    out.extend_from_slice(&spec.counts);
    out.extend_from_slice(spec.symbols);
}

/// 스캔 머리. `components`는 (번호, DC·AC 표 번호).
fn push_sos(out: &mut Vec<u8>, components: &[(u8, u8)]) {
    push_marker(out, 0xDA, 4 + 2 * components.len());
    out.push(components.len() as u8);
    for &(id, tables) in components {
        out.extend_from_slice(&[id, tables]);
    }
    // 계수 0~63 전부, 연속 근사 없음.
    out.extend_from_slice(&[0, 63, 0]);
}

// ---------------------------------------------------------------------------
// 화소 → 계수
// ---------------------------------------------------------------------------

/// 한 성분의 화소 평면.
struct Plane<'a> {
    data: &'a [u8],
    width: usize,
    height: usize,
}

impl Plane<'_> {
    /// (x0, y0)에서 시작하는 8x8 블록을 읽어 128을 뺀다. 평면 밖은 가장자리 화소를 복제한다.
    /// `x0 < width`, `y0 < height`여야 한다.
    fn load_block(&self, x0: usize, y0: usize, block: &mut [i32; 64]) {
        let inside = x0 + 8 <= self.width;
        for (dy, row) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let y = (y0 + dy).min(self.height - 1);
            let line = &self.data[y * self.width..(y + 1) * self.width];
            if inside {
                for (dst, &src) in row.iter_mut().zip(&line[x0..x0 + 8]) {
                    *dst = i32::from(src) - 128;
                }
            } else {
                for (dx, dst) in row.iter_mut().enumerate() {
                    let x = (x0 + dx).min(self.width - 1);
                    *dst = i32::from(line[x]) - 128;
                }
            }
        }
    }
}

/// 평면을 가로·세로 절반으로 줄인다(2x2 화소의 평균).
///
/// - 결과의 가로는 `out_width`(1 이상), 세로는 `ceil(height / 2)`다. `out_width`가 `ceil(width / 2)`보다 크면
///   남는 칸은 원본의 마지막 열을 복제한 것으로 보고 평균한다. 즉 "줄인 뒤 복제"가 아니라 "복제한 뒤 줄인" 값이다.
///   홀수 높이의 마지막 행도 같은 식으로 복제해 짝을 맞춘다. libjpeg가 가장자리를 다루는 방식과 같다.
/// - 반올림 치우침이 한쪽으로 쌓이지 않도록 더하는 값을 열마다 1, 2로 번갈아 쓴다(이것도 libjpeg와 같다).
fn downsample_2x2(src: &[u8], width: usize, height: usize, out_width: usize) -> Vec<u8> {
    let cw = out_width.max(1);
    let ch = height.div_ceil(2);
    let mut out = vec![0u8; cw * ch];
    for (cy, dst_row) in out.chunks_exact_mut(cw).enumerate() {
        let y0 = cy * 2;
        let y1 = (y0 + 1).min(height - 1);
        let top = &src[y0 * width..(y0 + 1) * width];
        let bottom = &src[y1 * width..(y1 + 1) * width];
        for (cx, dst) in dst_row.iter_mut().enumerate() {
            let x0 = (cx * 2).min(width - 1);
            let x1 = (cx * 2 + 1).min(width - 1);
            let bias = 1 + (cx as u32 & 1);
            let sum = u32::from(top[x0])
                + u32::from(top[x1])
                + u32::from(bottom[x0])
                + u32::from(bottom[x1])
                + bias;
            *dst = (sum >> 2) as u8;
        }
    }
    out
}

const CONST_BITS: i32 = 13;
const PASS1_BITS: i32 = 2;
// 아래 상수는 cos·sin 값에 2^13을 곱해 반올림한 것이다(이름의 숫자가 원래 값).
const FIX_0_298631336: i32 = 2446;
const FIX_0_390180644: i32 = 3196;
const FIX_0_541196100: i32 = 4433;
const FIX_0_765366865: i32 = 6270;
const FIX_0_899976223: i32 = 7373;
const FIX_1_175875602: i32 = 9633;
const FIX_1_501321110: i32 = 12299;
const FIX_1_847759065: i32 = 15137;
const FIX_1_961570560: i32 = 16069;
const FIX_2_053119869: i32 = 16819;
const FIX_2_562915447: i32 = 20995;
const FIX_3_072711026: i32 = 25172;

/// 2^n으로 나누며 반올림한다.
#[inline(always)]
fn descale(x: i32, n: i32) -> i32 {
    (x + (1 << (n - 1))) >> n
}

/// 8점 1차원 DCT의 짝수·홀수 부분을 계산한다. 결과는 (짝수 0·2·4·6 번째에 들어갈 중간값, 홀수 1·3·5·7).
/// 짝수 0·4는 아직 자리올림 전의 합·차이고, 나머지는 2^13배 된 값이다.
#[inline(always)]
fn dct_1d(d: [i32; 8]) -> ([i32; 4], [i32; 4]) {
    let tmp0 = d[0] + d[7];
    let tmp7 = d[0] - d[7];
    let tmp1 = d[1] + d[6];
    let tmp6 = d[1] - d[6];
    let tmp2 = d[2] + d[5];
    let tmp5 = d[2] - d[5];
    let tmp3 = d[3] + d[4];
    let tmp4 = d[3] - d[4];

    // 짝수 부분
    let tmp10 = tmp0 + tmp3;
    let tmp13 = tmp0 - tmp3;
    let tmp11 = tmp1 + tmp2;
    let tmp12 = tmp1 - tmp2;
    let z1 = (tmp12 + tmp13) * FIX_0_541196100;
    let even = [
        tmp10 + tmp11,
        z1 + tmp13 * FIX_0_765366865,
        tmp10 - tmp11,
        z1 - tmp12 * FIX_1_847759065,
    ];

    // 홀수 부분
    let z1 = tmp4 + tmp7;
    let z2 = tmp5 + tmp6;
    let z3 = tmp4 + tmp6;
    let z4 = tmp5 + tmp7;
    let z5 = (z3 + z4) * FIX_1_175875602;
    let t4 = tmp4 * FIX_0_298631336;
    let t5 = tmp5 * FIX_2_053119869;
    let t6 = tmp6 * FIX_3_072711026;
    let t7 = tmp7 * FIX_1_501321110;
    let z1 = -z1 * FIX_0_899976223;
    let z2 = -z2 * FIX_2_562915447;
    let z3 = -z3 * FIX_1_961570560 + z5;
    let z4 = -z4 * FIX_0_390180644 + z5;
    let odd = [t7 + z1 + z4, t6 + z2 + z3, t5 + z2 + z4, t4 + z1 + z3];
    (even, odd)
}

/// 8x8 블록의 정방향 DCT(정수). 결과는 참값의 8배다(양자화할 때 함께 나눈다).
fn fdct(block: &mut [i32; 64]) {
    // 1단계: 행. 결과를 2^PASS1_BITS배로 남겨 2단계의 정밀도를 지킨다.
    for row in block.as_chunks_mut::<8>().0 {
        let (even, odd) = dct_1d(*row);
        row[0] = even[0] << PASS1_BITS;
        row[4] = even[2] << PASS1_BITS;
        row[2] = descale(even[1], CONST_BITS - PASS1_BITS);
        row[6] = descale(even[3], CONST_BITS - PASS1_BITS);
        row[1] = descale(odd[0], CONST_BITS - PASS1_BITS);
        row[3] = descale(odd[1], CONST_BITS - PASS1_BITS);
        row[5] = descale(odd[2], CONST_BITS - PASS1_BITS);
        row[7] = descale(odd[3], CONST_BITS - PASS1_BITS);
    }
    // 2단계: 열. 1단계에서 남긴 배율을 여기서 없앤다.
    for x in 0..8 {
        let (even, odd) = dct_1d([
            block[x],
            block[8 + x],
            block[16 + x],
            block[24 + x],
            block[32 + x],
            block[40 + x],
            block[48 + x],
            block[56 + x],
        ]);
        block[x] = descale(even[0], PASS1_BITS);
        block[32 + x] = descale(even[2], PASS1_BITS);
        block[16 + x] = descale(even[1], CONST_BITS + PASS1_BITS);
        block[48 + x] = descale(even[3], CONST_BITS + PASS1_BITS);
        block[8 + x] = descale(odd[0], CONST_BITS + PASS1_BITS);
        block[24 + x] = descale(odd[1], CONST_BITS + PASS1_BITS);
        block[40 + x] = descale(odd[2], CONST_BITS + PASS1_BITS);
        block[56 + x] = descale(odd[3], CONST_BITS + PASS1_BITS);
    }
}

/// DCT 결과를 양자화해 지그재그 순서로 늘어놓는다. 나눗셈은 0에서 먼 쪽으로 반올림한다.
fn quantize(block: &[i32; 64], divisors: &[i32; 64]) -> [i16; 64] {
    let mut zz = [0i16; 64];
    for (k, (out, &pos)) in zz.iter_mut().zip(&ZIGZAG).enumerate() {
        let d = divisors[pos].max(1);
        let v = block[pos];
        let q = (v.abs() + (d >> 1)) / d;
        // 8비트 입력에서 AC 계수는 1023을, DC 계수는 1024를 넘지 못한다. 그래도 Huffman 표의 범위를
        // 벗어나는 값이 나가지 않도록 막아 둔다.
        let q = q.min(if k == 0 { 2047 } else { 1023 });
        *out = if v < 0 { -q } else { q } as i16;
    }
    zz
}

// ---------------------------------------------------------------------------
// 엔트로피 부호화
// ---------------------------------------------------------------------------

/// 높은 비트부터 채워 쓰는 비트 출력. 0xFF 바이트 뒤에는 0x00을 끼워 넣는다.
struct BitSink {
    out: Vec<u8>,
    acc: u64,
    /// `acc`의 아래쪽에 쌓인, 아직 내보내지 않은 비트 수(`put`을 마치면 8 미만).
    nbits: u32,
}

impl BitSink {
    fn new(out: Vec<u8>) -> Self {
        BitSink {
            out,
            acc: 0,
            nbits: 0,
        }
    }

    /// `code`의 낮은 `len`비트(len ≤ 32)를 높은 비트부터 쓴다.
    #[inline(always)]
    fn put(&mut self, code: u32, len: u32) {
        debug_assert!(len <= 32 && (len == 32 || code >> len == 0));
        self.acc = (self.acc << len) | u64::from(code);
        self.nbits += len;
        while self.nbits >= 8 {
            let byte = (self.acc >> (self.nbits - 8)) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0x00);
            }
            self.nbits -= 8;
        }
    }

    /// 남은 비트를 1로 채워 바이트를 맞추고 EOI를 붙인다.
    fn finish(mut self) -> Vec<u8> {
        if self.nbits > 0 {
            let pad = 8 - self.nbits;
            self.put((1 << pad) - 1, pad);
        }
        self.out.extend_from_slice(&[0xFF, 0xD9]);
        self.out
    }
}

/// 값의 크기 등급(필요한 비트 수)과 그 비트들을 돌려준다. 음수는 1의 보수 꼴로 적는다.
#[inline(always)]
fn magnitude(v: i32) -> (u32, u32) {
    let size = 32 - v.unsigned_abs().leading_zeros();
    let bits = if v < 0 { v - 1 } else { v };
    (size, (bits as u32) & ((1u32 << size) - 1))
}

/// 지그재그 순서의 양자화 계수 블록 하나를 Huffman 부호로 쓴다. `pred`는 같은 성분의 앞 블록 DC 값이다.
fn encode_block(
    sink: &mut BitSink,
    zz: &[i16; 64],
    pred: &mut i32,
    dc: &EncodeTable,
    ac: &EncodeTable,
) {
    // DC: 앞 블록과의 차. 크기 등급은 표의 범위(0~11) 안으로 막는다.
    let value = i32::from(zz[0]);
    let diff = (value - *pred).clamp(-2047, 2047);
    *pred += diff;
    let (size, bits) = magnitude(diff);
    let s = size as usize;
    sink.put(u32::from(dc.code[s]), u32::from(dc.size[s]));
    sink.put(bits, size);

    // AC: (앞선 0의 수, 크기 등급) 기호와 값 비트.
    let mut run = 0u32;
    for &coef in &zz[1..] {
        if coef == 0 {
            run += 1;
            continue;
        }
        while run >= 16 {
            sink.put(u32::from(ac.code[0xF0]), u32::from(ac.size[0xF0]));
            run -= 16;
        }
        let (size, bits) = magnitude(i32::from(coef));
        let sym = ((run << 4) | size) as usize & 0xFF;
        sink.put(
            (u32::from(ac.code[sym]) << size) | bits,
            u32::from(ac.size[sym]) + size,
        );
        run = 0;
    }
    if run > 0 {
        sink.put(u32::from(ac.code[0x00]), u32::from(ac.size[0x00]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zigzag_is_a_permutation_that_walks_diagonals() {
        let mut seen = [false; 64];
        for &p in &ZIGZAG {
            assert!(!seen[p]);
            seen[p] = true;
        }
        assert!(seen.iter().all(|&s| s));
        // 대각선 번호(행+열)는 줄어들지 않고, 이웃한 두 칸은 같은 대각선이거나 다음 대각선이다.
        for pair in ZIGZAG.windows(2) {
            let d0 = pair[0] / 8 + pair[0] % 8;
            let d1 = pair[1] / 8 + pair[1] % 8;
            assert!(d1 == d0 || d1 == d0 + 1);
        }
        assert_eq!(&ZIGZAG[..6], &[0, 1, 8, 16, 9, 2]);
    }

    #[test]
    fn huffman_specs_are_well_formed() {
        for (spec, is_ac) in [
            (&DC_LUMA, false),
            (&DC_CHROMA, false),
            (&AC_LUMA, true),
            (&AC_CHROMA, true),
        ] {
            let total: usize = spec.counts.iter().map(|&c| usize::from(c)).sum();
            assert_eq!(total, spec.symbols.len());
            assert_eq!(total, if is_ac { 162 } else { 12 });
            // 기호가 겹치지 않는다.
            let mut seen = [false; 256];
            for &s in spec.symbols {
                assert!(!seen[usize::from(s)]);
                seen[usize::from(s)] = true;
            }
            // 코드가 넘치지 않고(Kraft 합 < 1), 모두 1인 코드는 쓰이지 않는다.
            let kraft: u32 = spec
                .counts
                .iter()
                .enumerate()
                .map(|(i, &c)| u32::from(c) << (15 - i))
                .sum();
            assert!(kraft < 1 << 16);
            if is_ac {
                // AC 표는 0~15의 0 개수와 1~10의 크기 등급을 모두 가지며, 블록 끝(0x00)과 0 열여섯(0xF0)이 있다.
                for run in 0..16usize {
                    for size in 1..=10usize {
                        assert!(seen[(run << 4) | size]);
                    }
                }
                assert!(seen[0x00] && seen[0xF0]);
            } else {
                for (size, &present) in seen.iter().enumerate().take(12) {
                    assert!(present, "DC 크기 등급 {size}");
                }
            }
            let table = EncodeTable::new(spec);
            for &s in spec.symbols {
                assert!(table.size[usize::from(s)] > 0);
            }
        }
        // 잘 알려진 코드 몇 개: 밝기 DC 등급 0은 "00", 밝기 AC 블록 끝은 "1010", 0 열여섯은 "11111111001".
        let dc = EncodeTable::new(&DC_LUMA);
        assert_eq!((dc.code[0], dc.size[0]), (0b00, 2));
        assert_eq!((dc.code[11], dc.size[11]), (0b1_1111_1110, 9));
        let ac = EncodeTable::new(&AC_LUMA);
        assert_eq!((ac.code[0x00], ac.size[0x00]), (0b1010, 4));
        assert_eq!((ac.code[0x01], ac.size[0x01]), (0b00, 2));
        assert_eq!((ac.code[0xF0], ac.size[0xF0]), (0b111_1111_1001, 11));
        let acc = EncodeTable::new(&AC_CHROMA);
        assert_eq!((acc.code[0x00], acc.size[0x00]), (0b00, 2));
        assert_eq!((acc.code[0xF0], acc.size[0xF0]), (0b11_1111_1010, 10));
    }

    #[test]
    fn quality_scaling_follows_ijg() {
        // 품질 50은 표준 표 그대로다.
        assert_eq!(scaled_table(&BASE_LUMA_Q, 50), BASE_LUMA_Q);
        // 품질 100은 모두 1, 품질 1은 255에서 잘린다.
        assert!(scaled_table(&BASE_LUMA_Q, 100).iter().all(|&q| q == 1));
        assert!(scaled_table(&BASE_LUMA_Q, 1).iter().all(|&q| q == 255));
        // 품질 75: 배율 50%. 16 → 8, 11 → 6(5.5에서 올림), 99 → 50.
        let t = scaled_table(&BASE_LUMA_Q, 75);
        assert_eq!(&t[..4], &[8, 6, 5, 8]);
        assert_eq!(scaled_table(&BASE_CHROMA_Q, 75)[63], 50);
        // 품질 25: 배율 200%.
        assert_eq!(scaled_table(&BASE_LUMA_Q, 25)[0], 32);
    }

    /// 정의 그대로 계산한 2차원 DCT(부동소수). 비교용이다.
    fn reference_dct(block: &[i32; 64]) -> [f64; 64] {
        let mut out = [0f64; 64];
        for v in 0..8 {
            for u in 0..8 {
                let mut sum = 0.0;
                for y in 0..8 {
                    for x in 0..8 {
                        let cx =
                            ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos();
                        let cy =
                            ((2 * y + 1) as f64 * v as f64 * std::f64::consts::PI / 16.0).cos();
                        sum += f64::from(block[y * 8 + x]) * cx * cy;
                    }
                }
                let cu = if u == 0 { 0.5f64.sqrt() } else { 1.0 };
                let cv = if v == 0 { 0.5f64.sqrt() } else { 1.0 };
                out[v * 8 + u] = 0.25 * cu * cv * sum;
            }
        }
        out
    }

    #[test]
    fn integer_dct_is_close_to_the_definition() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        for round in 0..200 {
            let mut block = [0i32; 64];
            for (i, v) in block.iter_mut().enumerate() {
                *v = match round % 4 {
                    0 => (next() % 256) as i32 - 128,
                    1 => {
                        if next().is_multiple_of(2) {
                            127
                        } else {
                            -128
                        }
                    }
                    2 => ((i % 8) as i32 * 30 - 100) + (next() % 5) as i32,
                    _ => -128 + (round % 256),
                };
            }
            let want = reference_dct(&block);
            let mut got = block;
            fdct(&mut got);
            for i in 0..64 {
                let scaled = f64::from(got[i]) / 8.0;
                assert!(
                    (scaled - want[i]).abs() < 0.3,
                    "round {round} 계수 {i}: {scaled} 대 {}",
                    want[i]
                );
            }
        }
        // 평평한 블록은 DC만 남는다: 참값 8×(v-128), 여기서는 그 8배.
        let mut flat = [100 - 128; 64];
        fdct(&mut flat);
        assert_eq!(flat[0], 8 * 8 * (100 - 128));
        assert!(flat[1..].iter().all(|&c| c == 0));
    }

    #[test]
    fn quantize_rounds_half_away_from_zero() {
        let mut block = [0i32; 64];
        let mut div = [8i32; 64];
        div[0] = 16;
        block[0] = 24; // 1.5 → 2
        block[1] = -12; // -1.5 → -2
        block[8] = 3; // 0.375 → 0
        block[16] = -4; // -0.5 → -1
        let zz = quantize(&block, &div);
        assert_eq!(zz[0], 2);
        assert_eq!(zz[1], -2);
        assert_eq!(zz[2], 0);
        assert_eq!(zz[3], -1);
    }

    #[test]
    fn magnitude_categories() {
        assert_eq!(magnitude(0), (0, 0));
        assert_eq!(magnitude(1), (1, 1));
        assert_eq!(magnitude(-1), (1, 0));
        assert_eq!(magnitude(2), (2, 0b10));
        assert_eq!(magnitude(-2), (2, 0b01));
        assert_eq!(magnitude(-3), (2, 0b00));
        assert_eq!(magnitude(255), (8, 255));
        assert_eq!(magnitude(-255), (8, 0));
        assert_eq!(magnitude(1023), (10, 1023));
        assert_eq!(magnitude(-2047), (11, 0));
    }

    #[test]
    fn bit_sink_stuffs_ff_and_pads_with_ones() {
        let mut sink = BitSink::new(Vec::new());
        sink.put(0xFF, 8);
        sink.put(0b101, 3);
        let out = sink.finish();
        assert_eq!(out, [0xFF, 0x00, 0b1011_1111, 0xFF, 0xD9]);
        // 채움 때문에 생긴 0xFF에도 0x00이 붙는다.
        let mut sink = BitSink::new(Vec::new());
        sink.put(0b111, 3);
        assert_eq!(sink.finish(), [0xFF, 0x00, 0xFF, 0xD9]);
    }

    #[test]
    fn downsample_averages_with_alternating_bias_and_replicates_edges() {
        // 3x3 평면 → 2x2. 오른쪽 열과 아래 행은 복제된다.
        let src = [10u8, 11, 20, 12, 13, 21, 30, 31, 40];
        let out = downsample_2x2(&src, 3, 3, 2);
        // (10+11+12+13+1)>>2 = 11, (20+20+21+21+2)>>2 = 21, (30+31+30+31+1)>>2 = 30, (40*4+2)>>2 = 40
        assert_eq!(out, [11, 21, 30, 40]);
        // 폭을 4로 넓히면 남는 두 칸은 마지막 열(20·21, 40)을 복제해 평균한 값이다. 더하는 값은 1, 2로 번갈아 든다:
        // (20+20+21+21+1)>>2 = 20, (20+20+21+21+2)>>2 = 21.
        let out = downsample_2x2(&src, 3, 3, 4);
        assert_eq!(out, [11, 21, 20, 21, 30, 40, 40, 40]);
        // 짝수 폭: 남는 칸은 마지막 "줄인 값"(= (1+3+1+3+2)>>2 = 2)이 아니라 마지막 열 3을 복제한 값이다.
        let out = downsample_2x2(&[1, 1, 1, 3, 1, 1, 1, 3], 4, 2, 4);
        assert_eq!(out, [1, 2, 3, 3]);
        assert_eq!(downsample_2x2(&[7], 1, 1, 1), [7]);
        assert_eq!(downsample_2x2(&[7], 1, 1, 8), [7; 8]);
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(matches!(
            encode_gray_jpeg(0, 1, &[], 75),
            Err(EncError::BadSize(_))
        ));
        assert!(matches!(
            encode_gray_jpeg(1, 0, &[], 75),
            Err(EncError::BadSize(_))
        ));
        assert!(matches!(
            encode_gray_jpeg(65_536, 1, &[0; 16], 75),
            Err(EncError::BadSize(_))
        ));
        assert_eq!(
            encode_gray_jpeg(4, 4, &[0; 15], 75).err(),
            Some(EncError::BadLength {
                expected: 16,
                actual: 15
            })
        );
        assert!(matches!(
            encode_gray_jpeg(1, 1, &[0], 0),
            Err(EncError::BadParam(_))
        ));
        assert!(matches!(
            encode_gray_jpeg(1, 1, &[0], 101),
            Err(EncError::BadParam(_))
        ));
        assert_eq!(
            encode_rgb_jpeg(2, 2, &[0; 4], 75, Subsampling::S420).err(),
            Some(EncError::BadLength {
                expected: 12,
                actual: 4
            })
        );
    }
}
