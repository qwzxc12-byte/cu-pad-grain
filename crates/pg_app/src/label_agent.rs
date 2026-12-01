//! Offline CLI used by code agents with work files downloaded from the training editor.
use std::borrow::Cow;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use pg_base::{Obj, Value};
use pg_session::SessionLimits;
use pg_session::training::exchange::{JOB_SCHEMA, LabelJob, MAX_HEADER, MAX_PROPOSAL, PROPOSAL_SCHEMA};

fn help() -> Value {
    Obj::new()
        .put("job_schema", JOB_SCHEMA)
        .put("proposal_schema", PROPOSAL_SCHEMA)
        .put("commands", vec![
            "labels inspect JOB",
            "labels extract JOB image|overlay|labels|flags OUTPUT",
            "labels propose JOB OPERATIONS.json PROPOSAL.json",
        ])
        .put("coordinates", "Zero-based integer [x,y] in the exported crop, x right, y down. Operations run in array order.")
        .put("inputs", "Inspect image PNG and overlay PNG at native resolution. labels is row-major u32 little-endian (0 outside Cu). flags is u8: 0 ordinary, 1 uncertain, 2 confirmed weak edge.")
        .put("brush_operations", vec!["uncertain", "weak", "erase"])
        .put("operations_example", vec![
            Obj::new().put("op","merge").put("a",vec![12,18]).put("b",vec![20,18]).build(),
            Obj::new().put("op","split").put("seed",vec![40,40]).put("points",vec![vec![32,30],vec![48,51]]).build(),
            Obj::new().put("op","uncertain").put("points",vec![vec![8,9]]).put("radius",3).build(),
        ])
        .put("limits", "Use a JSON array of 1–64 operations. Radius 1–24 px. Up to 2048 points per stroke. Select adjacent grain interiors for merge. For split, select a grain interior and draw across the full grain.")
        .put("review", "Return the proposal JSON to the local editor for before/after review. Only the reviewer exports a training sample.")
        .build()
}

fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("입력 파일을 열 수 없습니다: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > max { return Err("입력 파일 종류 또는 크기를 확인하세요.".into()); }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max+1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max { return Err("입력 크기 한도를 넘었습니다.".into()); }
    Ok(bytes)
}

fn write_new(path: &Path, data: &[u8]) -> Result<Value, String> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)
        .map_err(|e| format!("새 출력 경로를 확인하세요: {e}"))?;
    if let Err(e) = file.write_all(data).and_then(|()| file.sync_all()) {
        drop(file);
        std::fs::remove_file(path).map_err(|cleanup| format!("파일 쓰기 실패 ({e}), 미완성 파일 정리 실패 ({cleanup})"))?;
        return Err(format!("파일을 쓰지 못했습니다: {e}"));
    }
    Ok(Obj::new().put("output", path.to_string_lossy()).put("bytes", data.len()).build())
}

pub fn run(args: &[OsString]) -> Result<Value, String> {
    let Some((command,rest)) = args.split_first() else { return Ok(help()); };
    let command = command.to_str().unwrap_or("");
    if matches!(command,"help" | "--help" | "-h") && rest.is_empty() { return Ok(help()); }
    let expected = match command {
        "inspect" => 1,
        "extract" | "propose" => 3,
        _ => return Err("labels help에서 지원하는 명령을 확인하세요.".into()),
    };
    if rest.len() != expected { return Err(format!("{command} 명령 인수를 확인하세요. labels help에 사용 예가 있습니다.")); }
    let max = SessionLimits::default().max_image_pixels*6 + MAX_HEADER as u64 + 4;
    let bytes = read_limited(Path::new(&rest[0]),max)?;
    let job = LabelJob::parse(&bytes)?;
    match command {
        "inspect" => Ok(Obj::new().put("schema",JOB_SCHEMA).put("target",job.target)
            .put("width",job.width).put("height",job.height)
            .put("agent_assisted",job.agent_assisted).put("reviewed",false)
            .put("uncertain_pixels",job.flags.iter().filter(|&&v| v == 1).count())
            .put("weak_pixels",job.flags.iter().filter(|&&v| v == 2).count()).build()),
        "extract" => {
            let data: Cow<'_,[u8]> = match rest[1].to_str() {
                Some("image") => Cow::Owned(job.image_png(false)?),
                Some("overlay") => Cow::Owned(job.image_png(true)?),
                Some("labels") => Cow::Borrowed(job.labels),
                Some("flags") => Cow::Borrowed(job.flags),
                _ => return Err("추출 종류는 image, overlay, labels, flags 중 하나입니다.".into()),
            };
            write_new(Path::new(&rest[2]),&data)
        }
        "propose" => {
            let ops = read_limited(Path::new(&rest[1]),MAX_PROPOSAL as u64)?;
            let text = std::str::from_utf8(&ops).map_err(|_| "동작 파일은 UTF-8 JSON이어야 합니다.")?;
            let operations = Value::parse(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
            job.validate_operations(&operations)?;
            let proposal = Obj::new().put("schema",PROPOSAL_SCHEMA).put("target",job.target)
                .put("operations",operations).build().to_json();
            if proposal.len() > MAX_PROPOSAL { return Err("교정안은 1 MiB까지 지원합니다.".into()); }
            write_new(Path::new(&rest[2]),proposal.as_bytes())
        }
        _ => Err("지원하지 않는 명령입니다.".into()),
    }
}
