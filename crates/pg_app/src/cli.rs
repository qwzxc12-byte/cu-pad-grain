//! 명령줄 인수.

use std::ffi::OsString;
use std::path::PathBuf;

/// 실행 방법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// 도움말.
    Help,
    /// 버전.
    Version,
    /// ROI 설정 파일의 틀을 실행 파일 폴더에 만든다.
    WriteRoiSettings,
    /// Run the offline label exchange CLI.
    Labels(Vec<OsString>),
    Train(Vec<OsString>),
    /// 서버를 띄운다.
    Serve(ServeOptions),
    Training(ServeOptions),
}

/// 서버 옵션.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServeOptions {
    /// 브라우저를 열지 않는다.
    pub no_browser: bool,
    /// 포트(0이면 비어 있는 아무 포트).
    pub port: u16,
    /// 개발용 화면 폴더.
    pub ui_dir: Option<PathBuf>,
    /// 분석 스레드 수(0이면 자동).
    pub threads: usize,
    /// ROI 설정 파일(없으면 기본값으로 찾는다).
    pub roi_settings: Option<PathBuf>,
}

/// 도움말 글.
pub fn help_text() -> String {
    format!(
        "cu-pad-grain {} — FIB 채널링 콘트라스트 Cu pad grain size 분석기

쓰는 법: cu-pad-grain.exe [옵션]
  cu-pad-grain.exe train check     로컬 Python·CUDA·전처리와 합성 영상의 R3 병합 및 기본 DS 추론을 확인합니다.
  cu-pad-grain.exe train run DATASET [--epochs N] [--batch N] [--checkpoint MODEL.pt] [--existing-dataset ZIP]
                                   데이터셋 ZIP 또는 manifest.json으로 재학습합니다.
                                   --checkpoint는 전체 DS / ConvNeXt .pt 경로 또는 목록의 파일명입니다.
                                   --existing-dataset을 주면 기존 학습 데이터 ZIP의 train 패치를
                                   훈련에만 함께 쓰고, 검증은 DATASET의 tune 샘플로만 합니다.
  cu-pad-grain.exe train compare --dataset DATASET --before BASE.pt --after MODEL.pt --mode pair|s5 --output DIR
                                   회사 검증 데이터에서 기준과 학습 가중치를 비교합니다.
  cu-pad-grain.exe labels help     코드 에이전트용 로컬 라벨 명령과 좌표 예시를 JSON으로 표시합니다.
  인수 없이 실행하면 이 PC 안(127.0.0.1)에서만 열리는 분석 화면을 브라우저에 엽니다.

옵션:
  --training          GPU 학습 창을 바로 엽니다.
  --no-browser        브라우저를 열지 않습니다(첫 줄의 주소를 직접 여세요).
  --port N            포트를 정합니다(0은 비어 있는 아무 포트, 기본값). 쓸 수 없으면 다른 포트를 씁니다.
  --ui-dir 폴더       개발용: 화면 파일을 이 폴더에서 바로 읽습니다.
  --threads N         분석 스레드 수(0은 이 PC의 코어 수, 기본값). 몇을 주든 결과는 같습니다.
  --roi-settings 파일 ROI 설정 파일을 정합니다(기본은 실행 파일 폴더의 roi-settings.txt).
  --write-roi-settings
                      ROI 설정 파일의 틀(설명과 기본값)을 실행 파일 폴더에 만듭니다.
  --version           버전을 보입니다.
  --help              이 도움말을 보입니다.

올린 이미지와 결과는 메모리에만 있고, 프로그램 창을 닫으면 사라집니다.
",
        env!("CARGO_PKG_VERSION")
    )
}

fn value_of(
    name: &str,
    inline: Option<String>,
    rest: &mut impl Iterator<Item = OsString>,
) -> Result<String, String> {
    match inline {
        Some(v) => Ok(v),
        None => rest
            .next()
            .and_then(|v| v.into_string().ok())
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| format!("{name} 뒤에 값을 적어 주세요.")),
    }
}

/// 인수를 읽는다.
pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut it = args.into_iter();
    let mut o = ServeOptions::default();
    let mut training = false;
    let mut seen: Vec<String> = Vec::new();
    while let Some(raw) = it.next() {
        let arg = raw
            .into_string()
            .map_err(|_| "인수를 읽을 수 없습니다(글자가 깨졌습니다).".to_string())?;
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        if seen.contains(&name) {
            return Err(format!("{name}를 두 번 적었습니다."));
        }
        seen.push(name.clone());
        match name.as_str() {
            "labels" if seen.len() == 1 => return Ok(Command::Labels(it.collect())),
            "train" if seen.len() == 1 => return Ok(Command::Train(it.collect())),
            "--help" | "-h" | "/?" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--write-roi-settings" => return Ok(Command::WriteRoiSettings),
            "--roi-settings" => {
                o.roi_settings = Some(PathBuf::from(value_of(&name, inline, &mut it)?));
            }
            "--no-browser" => o.no_browser = true,
            "--training" => training = true,
            "--port" => {
                let v = value_of(&name, inline, &mut it)?;
                o.port = v.trim().parse::<u16>().map_err(|_| {
                    format!("--port 뒤에는 0~65535 사이의 숫자를 적어 주세요(받은 값: {v}).")
                })?;
            }
            "--threads" => {
                let v = value_of(&name, inline, &mut it)?;
                o.threads = v
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n <= 256)
                    .ok_or_else(|| {
                        format!("--threads 뒤에는 0~256 사이의 숫자를 적어 주세요(받은 값: {v}).")
                    })?;
            }
            "--ui-dir" => o.ui_dir = Some(PathBuf::from(value_of(&name, inline, &mut it)?)),
            other => {
                return Err(format!(
                    "모르는 인수입니다: {other}. --help로 쓸 수 있는 옵션을 보세요."
                ));
            }
        }
    }
    Ok(if training { Command::Training(o) } else { Command::Serve(o) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Result<Command, String> {
        parse_args(a.iter().map(OsString::from))
    }

    #[test]
    fn options_are_read() {
        assert_eq!(parse(&[]), Ok(Command::Serve(ServeOptions::default())));
        assert_eq!(parse(&["--help"]), Ok(Command::Help));
        assert_eq!(parse(&["--version"]), Ok(Command::Version));
        let c = parse(&[
            "--no-browser",
            "--port",
            "8080",
            "--threads=4",
            "--ui-dir=ui",
        ])
        .unwrap();
        assert_eq!(
            c,
            Command::Serve(ServeOptions {
                no_browser: true,
                port: 8080,
                ui_dir: Some(PathBuf::from("ui")),
                threads: 4,
                roi_settings: None,
            })
        );
        assert_eq!(
            parse(&["--write-roi-settings"]),
            Ok(Command::WriteRoiSettings)
        );
        assert_eq!(
            parse(&["--roi-settings", "r.txt"]),
            Ok(Command::Serve(ServeOptions {
                roi_settings: Some(PathBuf::from("r.txt")),
                ..ServeOptions::default()
            }))
        );
        for bad in [
            &["--port"][..],
            &["--port", "abc"],
            &["--port", "70000"],
            &["--port", "1", "--port", "2"],
            &["--threads", "1000"],
            &["--data-dir", "D:\\자료"],
            &["a.tif"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
