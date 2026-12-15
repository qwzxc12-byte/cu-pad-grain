//! Immutable, pixel-aligned exports for manual S4 boundary supervision.
pub mod exchange;
use std::sync::Arc;

use pg_base::{Obj, Value};
use pg_enc::zip::{ZipMethod, ZipWriter};
use pg_img::Gray8;
use pg_pad::BondVoidDetection;
use pg_pipeline::ImageAnalysis;

use crate::{Session, SessionError, SessionResult, Stage};

pub struct TrainingImage {
    gray: Arc<Gray8>,
    analysis: Option<Arc<ImageAnalysis>>,
    scale: (Option<f64>, Option<f64>),
    correction: Option<Value>,
    voids: Option<Arc<BondVoidDetection>>,
    revision: String,
    analysis_method: Option<String>,
    fingerprint: String,
    filename: String,
    condition: String,
    synthetic: bool,
    version: String,
}

impl Session {
    pub fn training_image(&self, reference: &str) -> SessionResult<TrainingImage> {
        if self.stage() != Stage::Results {
            return Err(SessionError::wrong_stage("분석 결과 화면에서 교정할 수 있습니다."));
        }
        let id = self.resolve_ref(reference)?;
        let entry = self.entry(&id)?;
        let unavailable = || SessionError::not_ready("현재 설정으로 분석이 끝난 이미지를 선택하세요.");
        let revision = self.desired_key(entry).ok_or_else(unavailable)?;
        let analysis = entry.done_analysis(&revision).ok_or_else(unavailable)?.clone();
        Ok(TrainingImage {
            gray: entry.gray.clone(),
            scale: (Some(analysis.scale.px_w_nm), Some(analysis.scale.px_h_nm)),
            correction: Some(entry.correction_json()),
            analysis: Some(analysis),
            voids: entry.current_voids().cloned(),
            revision,
            analysis_method: entry.case().map(|case| self.settings(case).edge_method.id().to_owned()),
            fingerprint: entry.fingerprint.clone(),
            filename: entry.path.file.clone(),
            condition: self.condition_name_of(entry.condition.as_deref()).unwrap_or_default(),
            synthetic: entry.loaded.meta.synthetic_sample,
            version: self.program_version().to_owned(),
        })
    }
}

#[derive(Clone, Copy)]
struct Crop {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl TrainingImage {
    pub fn from_original(bytes: &[u8], name: &str, version: &str) -> SessionResult<Self> {
        let options = pg_input::LoadOptions { max_pixels:crate::SessionLimits::default().max_image_pixels,
            ..Default::default() };
        let image = pg_input::load(bytes, name, &options)
            .map_err(|e| SessionError::unreadable(e.message()))?;
        let decision = pg_input::decide(&image.meta, &Default::default(), &Default::default());
        let revision = pg_input::sha256_hex(format!("manual-cu-v1/{}", image.fingerprint).as_bytes());
        Ok(Self { gray: Arc::new(image.image), scale: (decision.scale.px_w_nm,decision.scale.px_h_nm),
            analysis:None, correction:None, voids:None, analysis_method:None, revision, fingerprint:image.fingerprint, filename:name.to_owned(),
            condition:String::new(), synthetic:image.meta.synthetic_sample, version:version.to_owned() })
    }

    pub fn reference(&self) -> String { format!("raw-{}",self.fingerprint) }

    // Use the full decoded field, before cropping, to recognise lossless re-exports.
    fn pixel_identity(&self) -> String {
        let hash = pg_input::sha256_hex(&self.gray.data);
        pg_input::sha256_hex(format!("gray8/{}/{}/{hash}", self.gray.w, self.gray.h).as_bytes())
    }

    pub fn descriptor(&self) -> Value {
        Obj::new().put("ref",self.reference()).put("file_name",&self.filename)
            .put("width",self.gray.w).put("height",self.gray.h).put("manual",true)
            .put("synthetic",self.synthetic).build()
    }

    pub fn overview(&self) -> SessionResult<crate::Picture> {
        crate::render::gray_picture(&self.gray,1600,crate::Format::Png)
    }

    fn crop(&self, values: [usize; 4]) -> SessionResult<Crop> {
        let [x, y, w, h] = values;
        if w == 0 || h == 0 || w > self.gray.w || h > self.gray.h
            || x > self.gray.w - w || y > self.gray.h - h {
            return Err(SessionError::bad_request("검토 범위가 영상 밖에 있습니다."));
        }
        Ok(Crop { x, y, w, h })
    }

    fn label_row(&self, crop: Crop, y: usize, row: &mut Vec<u32>) {
        row.clear();
        let Some(analysis) = &self.analysis else { row.resize(crop.w,1); return; };
        let mut left = 0;
        for &(id, count) in analysis.labels_rle.row_runs(y) {
            let right = left + count as usize;
            let length = right.min(crop.x + crop.w).saturating_sub(left.max(crop.x));
            row.resize(row.len() + length, id);
            left = right;
            if left >= crop.x + crop.w { break; }
        }
    }

    /// Little-endian JSON length, UTF-8 metadata, gray8 pixels, then little-endian u32 IDs.
    pub fn pixels(&self, bounds: [usize; 4]) -> SessionResult<Vec<u8>> {
        let crop = self.crop(bounds)?;
        let meta = Obj::new().put("revision", &self.revision)
            .put("manual",self.analysis.is_none()).put("px_w_nm",self.scale.0).put("px_h_nm",self.scale.1)
            .put_opt("correction", self.correction.clone())
            .put("original_sha256", &self.fingerprint)
            .put("image_pixels_sha256", self.pixel_identity())
            .put("condition", &self.condition).put("synthetic", self.synthetic)
            .build().to_json();
        let mut data = Vec::with_capacity(4 + meta.len() + crop.w * crop.h * 5);
        data.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        data.extend_from_slice(meta.as_bytes());
        for y in crop.y..crop.y + crop.h {
            let start = y * self.gray.w + crop.x;
            data.extend_from_slice(&self.gray.data[start..start + crop.w]);
        }
        let mut row = Vec::with_capacity(crop.w);
        for y in crop.y..crop.y + crop.h {
            self.label_row(crop, y, &mut row);
            for &id in &row { data.extend_from_slice(&id.to_le_bytes()); }
        }
        Ok(data)
    }

    pub fn archive(&self, bounds: [usize; 4], body: &[u8]) -> SessionResult<Vec<u8>> {
        let crop = self.crop(bounds)?;
        let invalid = || SessionError::bad_request("교정 데이터 형식이나 크기가 올바르지 않습니다.");
        let size = u32::from_le_bytes(body.get(..4).ok_or_else(invalid)?
            .try_into().map_err(|_| invalid())?) as usize;
        if size > 8192 { return Err(invalid()); }
        let header = body.get(4..4 + size).ok_or_else(invalid)?;
        let header = Value::parse(std::str::from_utf8(header).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        let field = |key: &str| header.get(key).and_then(Value::as_str).unwrap_or("").trim();
        if field("revision") != self.revision {
            return Err(SessionError::not_ready("분석 결과가 달라졌습니다. 최신 결과에서 다시 교정하세요."));
        }
        let die = field("die");
        let split = field("split");
        let agent_assisted = header.get("agent_assisted").and_then(Value::as_bool).unwrap_or(false);
        let cnn_seen = header.get("cnn_seen").and_then(Value::as_bool).unwrap_or(false);
        let cnn_applied = header.get("cnn_applied").and_then(Value::as_bool).unwrap_or(false);
        if (agent_assisted || cnn_seen || cnn_applied || self.analysis.is_some()) && split == "test" {
            return Err(SessionError::bad_request("최종 평가에는 원본에서 초안 없이 직접 그린 라벨이 필요합니다."));
        }
        if die.is_empty() || die.len() > 256 || !matches!(split, "train" | "tune" | "test")
            || header.get("reviewed").and_then(Value::as_bool) != Some(true) {
            return Err(SessionError::bad_request("Die ID, 자료 용도와 검토 완료 여부를 확인하세요."));
        }
        let n = crop.w * crop.h;
        let payload = &body[4 + size..];
        if payload.len() != n * 5 { return Err(invalid()); }
        let (labels, flags) = payload.split_at(n * 4);
        let label = |i: usize| {
            let k = i * 4;
            u32::from_le_bytes([labels[k], labels[k+1], labels[k+2], labels[k+3]])
        };
        let sample_id = format!("cu-{}-{}-{}-{}-{}", &self.fingerprint[..16], crop.x, crop.y, crop.w, crop.h);
        let mut zip = ZipWriter::new();
        let encode_err = |e: pg_enc::EncError| SessionError::internal(e.to_string());
        let mut add = |name: &str, data: &[u8]| zip.add(&format!("{sample_id}/{name}"), data, ZipMethod::Stored).map_err(encode_err);
        let pgm = format!("P5\n{} {}\n255\n", crop.w, crop.h).into_bytes();
        let mut image = pgm.clone();
        let mut roi = pgm.clone();
        let mut uncertain = pgm.clone();
        let mut weak = pgm.clone();
        let mut voids = pgm.clone();
        let mut row = Vec::with_capacity(crop.w);
        let mut valid_interior = false;
        let mut boundaries = 0usize;
        let mut excluded = 0usize;
        for y in 0..crop.h {
            let start = (crop.y + y) * self.gray.w + crop.x;
            image.extend_from_slice(&self.gray.data[start..start + crop.w]);
            if let Some(v) = &self.voids {
                voids.extend_from_slice(&v.grades.data[start..start + crop.w]);
            }
            self.label_row(crop, crop.y + y, &mut row);
            for (x, &original) in row.iter().enumerate() {
                let i = y * crop.w + x;
                let id = label(i);
                let f = flags[i];
                if (self.analysis.is_some() && (original == 0) != (id == 0)) || id as usize > n || f > 2 || (id == 0 && f != 0) {
                    return Err(invalid());
                }
                let edge_to = |j| label(j) != 0 && label(j) != id && flags[j] != 1;
                let edge = id != 0 && ((x + 1 < crop.w && edge_to(i + 1))
                    || (y + 1 < crop.h && edge_to(i + crop.w)));
                boundaries += usize::from(edge && f != 1);
                excluded += usize::from(id == 0 || f == 1);
                roi.push(if id != 0 { 255 } else { 0 });
                uncertain.push(if f == 1 { 255 } else { 0 });
                weak.push(if f == 2 && edge { 255 } else { 0 });
                // Existing training code erodes the ROI by two four-connected pixels.
                if !valid_interior && f != 1 && x >= 2 && x + 2 < crop.w && y >= 2 && y + 2 < crop.h {
                    valid_interior = (0usize..5).all(|dy| {
                        let radius = 2usize - dy.abs_diff(2);
                        let mid = (y + dy - 2) * crop.w + x;
                        (mid - radius..=mid + radius).all(|j| label(j) != 0)
                    });
                }
            }
        }
        if !valid_interior {
            return Err(SessionError::bad_request("학습에 사용할 수 있는 Cu 내부 픽셀이 없습니다. 검토 범위와 불확실 표시를 확인하세요."));
        }
        if boundaries == 0 && header.get("no_boundary_confirmed").and_then(Value::as_bool) != Some(true) {
            return Err(SessionError::bad_request("검수할 경계가 없습니다. 경계가 없는 범위인지 확인해 주세요."));
        }
        add("image.pgm", &image)?;
        add("roi.pgm", &roi)?;
        add("labels.u32", labels)?;
        add("uncertain.pgm", &uncertain)?;
        add("weak.pgm", &weak)?;
        if self.voids.is_some() { add("voids.pgm", &voids)?; }
        let bond = self.analysis.as_ref().and_then(|a| a.bond_line).map(|b| Obj::new()
            .put("y0", b.y0 + crop.x as f64 * b.slope - crop.y as f64).put("slope", b.slope).build());
        let source = if self.synthetic { "synthetic" } else { "real" };
        let axis = |key, known: Option<f64>| known.or_else(|| header.get(key).and_then(Value::as_f64))
            .filter(|n| n.is_finite() && *n > 0.0 && *n <= 1e6)
            .ok_or_else(|| SessionError::bad_request("보정된 가로·세로 화소 크기(nm/px)를 입력하세요."));
        let origin = if cnn_applied { "human_reviewed_ds_unet" } else if agent_assisted { "human_reviewed_agent" }
            else if self.analysis.is_none() { "human_manual" }
            else if self.analysis_method.as_deref() == Some("r3_ds_pair") { "human_reviewed_r3" }
            else { "human_reviewed_s5" };
        let metadata = Obj::new().put("source", source).put("file_name", &self.filename)
            .put("image_pixels_sha256", self.pixel_identity())
            .put("original_sha256", &self.fingerprint).put("image_size", vec![self.gray.w, self.gray.h])
            .put("crop_xywh", bounds.to_vec()).put("reviewed", true)
            .put("boundary_pixels", boundaries).put("excluded_pixels", excluded)
            .put("no_boundary_confirmed", boundaries == 0)
            .put_opt("analysis_method", self.analysis_method.as_deref())
            .put("edit_actions", header.get("edit_actions").and_then(Value::as_u64).unwrap_or(0))
            .put("labels_sha256", pg_input::sha256_hex(labels))
            .put("label_origin",origin).put("cnn_preview_seen",cnn_seen).put("agent_assisted",agent_assisted)
            .put_opt("cnn_model", (cnn_seen || cnn_applied).then_some("ZPR19 DS U-Net / synthetic adaptation epoch 6 / threshold 0.65"))
            .put("annotation_protocol","cu-ion-manual-v1").put("reference_doi","10.3390/nano16211424")
            .put("label_target", "grain_boundaries")
            .put("px_w_nm",axis("px_w_nm",self.scale.0)?).put("px_h_nm",axis("px_h_nm",self.scale.1)?)
            .put_opt("correction", self.correction.clone())
            .put_opt("bond", bond).put("void_mask_from_analysis", self.voids.is_some())
            .put("analysis_revision", &self.revision).put("app_version", &self.version).build();
        add("sample.json", metadata.to_json_pretty().as_bytes())?;
        let group = if self.condition.is_empty() { "ungrouped" } else { &self.condition };
        let entry = Obj::new().put("id", &sample_id).put("dir", &sample_id).put("die", die)
            .put("split", split).put("group", group).put("condition", &self.condition)
            .put("original", &self.fingerprint).build();
        add("manifest-entry.json", entry.to_json_pretty().as_bytes())?;
        zip.finish().map_err(encode_err)
    }
}
