//! Local, versioned interchange for a reviewed crop in progress.
use pg_base::Value;
use pg_enc::png::{encode_gray8, encode_rgb8, PngOptions};
use crate::SessionLimits;

pub const JOB_SCHEMA: &str = "cu-grain-job/v1";
pub const PROPOSAL_SCHEMA: &str = "cu-grain-proposal/v1";
pub const MAX_HEADER: usize = 8192;
pub const MAX_PROPOSAL: usize = 1024 * 1024;

pub struct LabelJob<'a> {
    pub target: Value,
    pub agent_assisted: bool,
    pub width: usize,
    pub height: usize,
    pub gray: &'a [u8],
    pub labels: &'a [u8],
    pub flags: &'a [u8],
}

impl<'a> LabelJob<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let size = bytes.get(..4).and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_le_bytes).ok_or("작업 파일 머리말이 없습니다.")? as usize;
        if size > MAX_HEADER { return Err("작업 파일 머리말이 너무 큽니다.".into()); }
        let header = bytes.get(4..4 + size).ok_or("작업 파일 머리말이 잘렸습니다.")?;
        let header = Value::parse(std::str::from_utf8(header).map_err(|_| "머리말은 UTF-8이어야 합니다.")?)
            .map_err(|e| e.to_string())?;
        if header.get("schema").and_then(Value::as_str) != Some(JOB_SCHEMA) {
            return Err("지원하지 않는 경계 작업 파일입니다.".into());
        }
        let agent_assisted = header.get("agent_assisted").and_then(Value::as_bool)
            .ok_or("작업 파일에 라벨 출처가 없습니다.")?;
        let target = header.get("target").ok_or("작업 대상이 없습니다.")?;
        for key in ["revision", "original_sha256", "base_sha256"] {
            let hash = target.get(key).and_then(Value::as_str).unwrap_or("");
            if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
                return Err(format!("작업 지문을 확인하세요 ({key})."));
            }
        }
        let rect = target.get("crop_xywh").and_then(Value::as_array).ok_or("작업 범위가 없습니다.")?;
        let dimensions: Vec<u32> = rect.iter().map(|v| v.as_u64().and_then(|x| u32::try_from(x).ok())
            .ok_or("작업 범위 좌표가 올바르지 않습니다.")).collect::<Result<_,_>>()?;
        let [_, _, width, height] = dimensions[..] else { return Err("작업 범위는 네 값이어야 합니다.".into()); };
        let n = u64::from(width) * u64::from(height);
        if n == 0 || n > SessionLimits::default().max_image_pixels {
            return Err("작업 영상 크기가 지원 범위를 벗어났습니다.".into());
        }
        let n = n as usize;
        let pixels = &bytes[4 + size..];
        if pixels.len() != n*6 { return Err("작업 파일 길이와 픽셀 수가 다릅니다.".into()); }
        let digest = pg_input::sha256_hex(pixels);
        if Some(digest.as_str()) != target.get("base_sha256").and_then(Value::as_str) {
            return Err("작업 픽셀 또는 라벨이 내보낸 뒤 바뀌었습니다.".into());
        }
        let (gray, rest) = pixels.split_at(n);
        let (labels, flags) = rest.split_at(n*4);
        for (&flag, word) in flags.iter().zip(labels.as_chunks::<4>().0) {
            let id = u32::from_le_bytes(*word);
            if id as usize > n || flag > 2 || (id == 0 && flag != 0) {
                return Err("작업 파일에 올바르지 않은 grain 번호 또는 표시가 있습니다.".into());
            }
        }
        Ok(Self { target:target.clone(), agent_assisted, width:width as usize, height:height as usize, gray, labels, flags })
    }

    pub fn image_png(&self, overlay: bool) -> Result<Vec<u8>, String> {
        let (w,h) = (self.width as u32, self.height as u32);
        let opts = PngOptions::default();
        if !overlay { return encode_gray8(w,h,self.gray,&opts).map_err(|e| e.to_string()); }
        let words = self.labels.as_chunks::<4>().0;
        let mut rgb = Vec::with_capacity(self.gray.len()*3);
        for (i,&value) in self.gray.iter().enumerate() {
            let id = u32::from_le_bytes(words[i]);
            let other = |j: usize| words[j] != [0;4] && words[j] != words[i];
            let edge = id != 0 && ((i % self.width + 1 < self.width && other(i+1))
                || (i+self.width < words.len() && other(i+self.width)));
            let color = match (id,self.flags[i],edge) {
                (0,_,_) => [value/2;3],
                (_,1,_) => [255,157,0],
                (_,2,true) => [50,172,255],
                (_,_,true) => [22,226,157],
                _ => [value;3],
            };
            rgb.extend_from_slice(&color);
        }
        encode_rgb8(w,h,&rgb,&opts).map_err(|e| e.to_string())
    }

    pub fn validate_operations(&self, operations: &Value) -> Result<(), String> {
        let ops = operations.as_array().ok_or("교정 동작은 JSON 배열이어야 합니다.")?;
        if ops.is_empty() || ops.len() > 64 { return Err("교정 동작은 1~64개여야 합니다.".into()); }
        let point = |v: &Value| match v.as_array() {
            Some([x,y]) => x.as_u64().is_some_and(|n| n < self.width as u64)
                && y.as_u64().is_some_and(|n| n < self.height as u64),
            _ => false,
        };
        for (i, op) in ops.iter().enumerate() {
            let valid_point = |k| op.get(k).is_some_and(&point);
            let path = op.get("points").and_then(Value::as_array).unwrap_or(&[]);
            let path_ok = |min| (min..=2048).contains(&path.len()) && path.iter().all(&point);
            let valid = match op.get("op").and_then(Value::as_str) {
                Some("merge") => valid_point("a") && valid_point("b"),
                Some("split") => valid_point("seed") && path_ok(2),
                Some("uncertain" | "weak" | "erase") => path_ok(1) && op.get("radius").and_then(Value::as_u64)
                    .is_some_and(|r| (1..=24).contains(&r)),
                _ => false,
            };
            if !valid { return Err(format!("{}번째 동작의 종류, 좌표 또는 반경을 확인하세요.",i+1)); }
        }
        Ok(())
    }
}
