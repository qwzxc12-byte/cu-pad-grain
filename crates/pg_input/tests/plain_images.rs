//! PNG·JPEG 입력: 장비 정보 없는 TIFF와 같은 길(CASE·픽셀 크기 묻기, 화소로만 데이터 바 추정)로 가는지 본다.
//! 시험 그림은 모두 `pg_tiff::sample`의 합성 화소를 `pg_enc`로 PNG·JPEG로 쓴 것이다.

mod common;

use common::{spec, tiff_with};
use pg_enc::png::PngOptions;
use pg_input::{
    CaseStatus, DatabarBasis, InputError, LoadOptions, NeededInput, Overrides, Rules, SourceFormat,
    decide, detect_format, load, read_meta,
};
use pg_tiff::sample::{SampleCase, SampleSpec, sample_pixels};

fn gray8(spec: &SampleSpec) -> (u32, u32, Vec<u8>) {
    let img = sample_pixels(spec);
    (
        img.width,
        img.height,
        img.data.iter().map(|&v| v as u8).collect(),
    )
}

#[test]
fn png_takes_the_same_path_as_tiff_without_metadata() {
    let spec = spec(SampleCase::Case2);
    let tiff = tiff_with(&spec, None);
    let (w, h, px) = gray8(&spec);
    let png = pg_enc::png::encode_gray8(w, h, &px, &PngOptions::default()).unwrap();
    assert_eq!(detect_format(&png), Ok(SourceFormat::Png));

    let opts = LoadOptions::default();
    let a = load(&tiff, "a.tif", &opts).unwrap();
    let b = load(&png, "a.png", &opts).unwrap();
    assert_eq!(a.image, b.image);
    assert_eq!(a.databar.rows, b.databar.rows);
    assert_eq!(b.databar.basis, DatabarBasis::PixelsOnly);
    assert!(b.databar.needs_check);
    assert_eq!(b.databar.rows, spec.databar_height() as usize);
    assert_eq!(b.meta.format, SourceFormat::Png);
    assert_eq!(a.meta.format, SourceFormat::Tiff);
    assert!(
        b.meta
            .structure_line
            .starts_with("PNG · 256x192 · 8비트 회색")
    );
    assert!(
        b.warnings
            .iter()
            .any(|x| x.starts_with("PNG 파일에는 장비 정보가 없습니다")),
        "{:?}",
        b.warnings
    );
    assert_eq!(b.pixels.label, "8비트 값을 그대로 씀");
    assert!(b.meta.fei.blocks.is_empty());

    // 장비 정보 없는 TIFF와 같은 질문: CASE와 픽셀 크기.
    let d = decide(&b.meta, &Overrides::default(), &Rules::default());
    assert_eq!(d.case.status, CaseStatus::NeedsInput);
    assert_eq!(d.needs, vec![NeededInput::Case, NeededInput::PixelSize]);
    let da = decide(&a.meta, &Overrides::default(), &Rules::default());
    assert_eq!(da.needs, d.needs);
    let o = Overrides {
        case: Some(pg_input::Case::Case1),
        pixel_size_nm: Some(4.0),
        ..Overrides::default()
    };
    let d = decide(&b.meta, &o, &Rules::default());
    assert!(d.ready && d.needs.is_empty());
    assert_eq!(d.scale.px_w_nm, Some(4.0));

    // 머리만 읽기.
    let m = read_meta(&png, &opts).unwrap();
    assert_eq!((m.width, m.height, m.format), (256, 192, SourceFormat::Png));
}

#[test]
fn png16_uses_the_same_percentile_window_as_tiff16() {
    let spec = SampleSpec {
        bits: 16,
        ..spec(SampleCase::Case1)
    };
    let tiff = tiff_with(&spec, None);
    let img = sample_pixels(&spec);
    let png = pg_enc::png::encode_gray16(img.width, img.height, &img.data, &PngOptions::default())
        .unwrap();
    let opts = LoadOptions::default();
    let a = load(&tiff, "a.tif", &opts).unwrap();
    let b = load(&png, "a.png", &opts).unwrap();
    assert!(b.pixels.converted_to_8bit);
    assert_eq!(b.pixels.file_bits, 16);
    assert_eq!(
        (a.pixels.window_lo, a.pixels.window_hi),
        (b.pixels.window_lo, b.pixels.window_hi)
    );
    assert_eq!(a.image, b.image);
    assert_eq!(a.databar.rows, b.databar.rows);
}

#[test]
fn color_png_and_jpeg_become_gray() {
    let spec = spec(SampleCase::Case1);
    let (w, h, px) = gray8(&spec);
    // r=g=b인 RGB: 회색 값이 그대로다.
    let rgb: Vec<u8> = px.iter().flat_map(|&v| [v, v, v]).collect();
    let png = pg_enc::png::encode_rgb8(w, h, &rgb, &PngOptions::default()).unwrap();
    let b = load(&png, "c.png", &LoadOptions::default()).unwrap();
    assert!(b.pixels.was_rgb);
    assert!(
        b.pixels.label.contains("모든 화소가 회색"),
        "{}",
        b.pixels.label
    );
    let gray = load(
        &pg_enc::png::encode_gray8(w, h, &px, &PngOptions::default()).unwrap(),
        "g.png",
        &LoadOptions::default(),
    )
    .unwrap();
    assert_eq!(b.image, gray.image);

    // 색이 있는 RGB.
    let tinted: Vec<u8> = px.iter().flat_map(|&v| [v, v / 2, 255 - v]).collect();
    let png = pg_enc::png::encode_rgb8(w, h, &tinted, &PngOptions::default()).unwrap();
    let c = load(&png, "t.png", &LoadOptions::default()).unwrap();
    assert!(
        c.pixels.label.starts_with("RGB를 휘도(BT.601)로"),
        "{}",
        c.pixels.label
    );

    // JPEG(합성 화소, 품질 95): 형식·크기·장비 정보 없음.
    let jpg =
        pg_enc::jpeg::encode_rgb_jpeg(w, h, &rgb, 95, pg_enc::jpeg::Subsampling::S420).unwrap();
    assert_eq!(detect_format(&jpg), Ok(SourceFormat::Jpeg));
    let j = load(&jpg, "j.jpg", &LoadOptions::default()).unwrap();
    assert_eq!(j.meta.format, SourceFormat::Jpeg);
    assert_eq!((j.original_width, j.original_height), (256, 192));
    assert!(
        j.meta
            .structure_line
            .starts_with("JPEG · 256x192 · baseline · YCbCr 4:2:0")
    );
    assert!(
        j.pixels.label.contains("JPEG 압축 손실"),
        "{}",
        j.pixels.label
    );
    let d = decide(&j.meta, &Overrides::default(), &Rules::default());
    assert_eq!(d.needs, vec![NeededInput::Case, NeededInput::PixelSize]);
    // 압축 손실이 있어도 그림은 거의 같다(평균 차이 2 DN 미만).
    let full = load(&png_of(&px, w, h), "p.png", &LoadOptions::default()).unwrap();
    let sum: u64 = j
        .image
        .data
        .iter()
        .zip(&full.image.data)
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    if j.image.data.len() == full.image.data.len() {
        assert!((sum as f64 / j.image.data.len() as f64) < 2.0);
    }
}

fn png_of(px: &[u8], w: u32, h: u32) -> Vec<u8> {
    pg_enc::png::encode_gray8(w, h, px, &PngOptions::default()).unwrap()
}

#[test]
fn webp_and_gif_are_refused_with_guidance() {
    let webp = b"RIFF\x24\0\0\0WEBPVP8 \x18\0\0\0".to_vec();
    let opts = LoadOptions::default();
    let e = load(&webp, "a.webp", &opts).unwrap_err();
    assert!(matches!(e, InputError::Unsupported(_)));
    assert_eq!(
        e.message(),
        "WebP는 지원하지 않습니다. PNG나 TIFF로 바꿔 올려 주세요."
    );
    assert!(read_meta(&webp, &opts).is_err());
    let e = load(b"GIF89a\x01\0\x01\0", "a.gif", &opts).unwrap_err();
    assert!(e.message().starts_with("GIF는 지원하지 않습니다"));
}

#[test]
fn broken_and_huge_images_are_errors() {
    let spec = spec(SampleCase::Case1);
    let (w, h, px) = gray8(&spec);
    let png = png_of(&px, w, h);
    let opts = LoadOptions::default();
    // 잘린 PNG.
    let e = load(&png[..png.len() / 2], "x.png", &opts).unwrap_err();
    assert!(
        matches!(e, InputError::Image { format: "PNG", .. }),
        "{e:?}"
    );
    assert!(e.message().starts_with("PNG 파일을 읽지 못했습니다"), "{e}");
    for n in (0..png.len()).step_by(211) {
        let _ = load(&png[..n], "x.png", &opts);
        let _ = read_meta(&png[..n], &opts);
    }
    // 화소 수 한도: 머리만 보고 거절한다.
    let few = LoadOptions {
        max_pixels: 1000,
        ..LoadOptions::default()
    };
    assert!(matches!(
        load(&png, "x.png", &few),
        Err(InputError::TooManyPixels {
            width: 256,
            height: 192,
            ..
        })
    ));
    assert!(matches!(
        read_meta(&png, &few),
        Err(InputError::TooManyPixels { .. })
    ));
    // 잘린 JPEG.
    let jpg = pg_enc::jpeg::encode_gray_jpeg(w, h, &px, 90).unwrap();
    assert!(load(&jpg, "x.jpg", &opts).is_ok());
    let e = load(&jpg[..jpg.len() * 2 / 3], "x.jpg", &opts).unwrap_err();
    assert!(
        e.message().starts_with("JPEG 파일을 읽지 못했습니다"),
        "{e}"
    );
}

#[test]
fn json_carries_the_format() {
    let spec = spec(SampleCase::Case1);
    let (w, h, px) = gray8(&spec);
    let b = load(&png_of(&px, w, h), "a.png", &LoadOptions::default()).unwrap();
    let v = b.to_json();
    assert_eq!(v.get("format").and_then(|x| x.as_str()), Some("png"));
}
