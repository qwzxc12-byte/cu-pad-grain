//! 명령줄 인수 읽기. 한글·공백 경로를 그대로 받도록 `OsString`으로 다룬다.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// 실행 방식.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// 도움말을 쓰고 끝낸다.
    Help,
    /// 버전을 쓰고 끝낸다.
    Version,
    /// 서버를 띄운다. `files`는 미리 읽어 화면에 올려 둘 파일, `port` 0은 임의 포트.
    Serve {
        /// 미리 올릴 파일.
        files: Vec<PathBuf>,
        /// 브라우저를 열지.
        browser: bool,
        /// 포트(0은 임의).
        port: u16,
    },
    /// 텍스트 보고를 표준 출력(또는 `out` 파일)에 쓰고 끝낸다.
    Cli {
        /// 읽을 파일.
        files: Vec<PathBuf>,
        /// 장비 정보 전체 텍스트도 쓸지.
        raw: bool,
        /// 보고를 쓸 파일(UTF-8 BOM). `None`이면 표준 출력.
        out: Option<PathBuf>,
    },
    /// 합성 예시 TIFF를 폴더에 쓰고 끝낸다.
    WriteSamples {
        /// 쓸 폴더.
        dir: PathBuf,
    },
}

/// 도움말 글.
pub fn help_text() -> String {
    format!(
        "fib-tiff-inspector {version} — FIB TIFF 장비 정보 확인 프로그램
Windows 10/11 64비트용입니다(그보다 옛 Windows에서는 열리지 않습니다).

TIFF에 저장된 장비 정보(빔 종류, 스테이지 기울기, 픽셀 크기, 기울기 보정, 스캔 회전, CD 후보,
데이터 바)를 보여 줍니다. 이 PC 안(127.0.0.1)에서만 동작하며 PC 밖으로 아무것도 보내지 않습니다.

사용법:
  fib-tiff-inspector.exe                        확인 화면을 브라우저에 엽니다.
  fib-tiff-inspector.exe TIFF...                파일을 미리 읽어 올린 채로 확인 화면을 엽니다.
                                                (탐색기에서 TIFF를 exe 위로 끌어 놓아도 됩니다)
  fib-tiff-inspector.exe --cli [--raw] TIFF...  화면 없이 보고를 이 창에 쓰고 끝냅니다.
  fib-tiff-inspector.exe --cli TIFF... --out 파일  화면 없이 보고를 파일에 쓰고 끝냅니다.
  fib-tiff-inspector.exe --write-samples 폴더    합성 예시 TIFF를 폴더에 쓰고 끝냅니다.

선택지:
  --cli               서버·브라우저 없이 텍스트 보고를 씁니다(모두 성공 0, 하나라도 실패 1).
  --raw               --cli와 함께: 태그 표와 장비 정보 전체 텍스트도 씁니다.
  --out 파일          --cli와 함께: 보고를 이 파일에 씁니다(UTF-8, 메모장으로 열 수 있음).
                      이미 있는 파일은 덮어쓰지 않습니다.
  --no-browser        서버만 띄우고 브라우저는 열지 않습니다.
  --port N            포트를 정합니다(0은 비어 있는 아무 포트, 기본값). 쓸 수 없으면 다른 포트를 씁니다.
  --write-samples 폴더 합성 예시(CASE 1·2, 데이터 바 있음·없음, 8·16비트)를 씁니다.
  --version           버전을 씁니다.
  --help, -h, /?      이 도움말을 씁니다.
  --                  이 뒤의 인수는 모두 파일 경로로 봅니다.

사용 예:
  fib-tiff-inspector.exe \"D:\\측정 자료\\CASE1 대표.tif\"
  fib-tiff-inspector.exe --cli \"D:\\측정 자료\\CASE1 대표.tif\" \"D:\\측정 자료\\CASE2 대표.tif\"
  fib-tiff-inspector.exe --cli --raw \"CASE1 대표.tif\" --out 장비정보.txt
    ('>'로 받으면 PowerShell에서 한글이 깨질 수 있습니다. 파일로 받을 때는 --out을 쓰세요)
  fib-tiff-inspector.exe --no-browser --port 8080
  fib-tiff-inspector.exe --write-samples \"D:\\예시 TIFF\"
",
        version = env!("CARGO_PKG_VERSION")
    )
}

/// 인수(프로그램 이름 제외)를 읽는다. 잘못되면 한국어 설명을 돌려준다.
pub fn parse_args<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = OsString>,
{
    let mut files: Vec<PathBuf> = Vec::new();
    let mut help = false;
    let mut version = false;
    let mut cli = false;
    let mut raw = false;
    let mut no_browser = false;
    let mut port: Option<u16> = None;
    let mut samples: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut only_files = false;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if only_files {
            files.push(PathBuf::from(arg));
            continue;
        }
        // Windows 사용자가 흔히 쓰는 도움말 표기. '--' 뒤에서는 파일 이름으로 본다.
        if arg == "/?" || arg == "-?" {
            help = true;
            continue;
        }
        let Some(text) = arg.to_str().filter(|t| t.starts_with('-') && t.len() > 1) else {
            files.push(PathBuf::from(arg));
            continue;
        };
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (text, None),
        };
        let takes_value = matches!(name, "--port" | "--write-samples" | "--out");
        if inline.is_some() && !takes_value {
            return Err(format!(
                "{name}에는 값을 붙일 수 없습니다. --help를 보세요."
            ));
        }
        match name {
            "--" => only_files = true,
            "--help" | "-h" => help = true,
            "--version" | "-V" => version = true,
            "--cli" => cli = true,
            "--raw" => raw = true,
            "--no-browser" => no_browser = true,
            "--port" => {
                if port.is_some() {
                    return Err("--port를 두 번 적었습니다.".to_string());
                }
                let value = value_of(name, inline, &mut iter)?;
                let value = value.to_str().unwrap_or("");
                port = Some(value.trim().parse::<u16>().map_err(|_| {
                    format!("--port 뒤에는 0~65535 사이의 숫자를 적어 주세요(받은 값: {value}).")
                })?);
            }
            "--write-samples" => {
                if samples.is_some() {
                    return Err("--write-samples를 두 번 적었습니다.".to_string());
                }
                samples = Some(PathBuf::from(value_of(name, inline, &mut iter)?));
            }
            "--out" => {
                if out.is_some() {
                    return Err("--out을 두 번 적었습니다.".to_string());
                }
                out = Some(PathBuf::from(value_of(name, inline, &mut iter).map_err(
                    |_| {
                        "--out 뒤에 보고를 쓸 파일 이름을 적어 주세요. 예: --out 장비정보.txt"
                            .to_string()
                    },
                )?));
            }
            _ => {
                return Err(format!(
                    "모르는 선택지입니다: {text}. 쓸 수 있는 선택지는 --help로 볼 수 있습니다."
                ));
            }
        }
    }

    if help {
        return Ok(Command::Help);
    }
    if version {
        return Ok(Command::Version);
    }
    if out.is_some() && !cli {
        return Err(
            "--out은 --cli와 함께 씁니다. 예: --cli \"CASE1 대표.tif\" --out 장비정보.txt"
                .to_string(),
        );
    }
    if let Some(dir) = samples {
        if cli || raw || no_browser || port.is_some() || !files.is_empty() {
            return Err(
                "--write-samples는 폴더 하나만 받으며 다른 선택지·파일과 함께 쓸 수 없습니다."
                    .to_string(),
            );
        }
        return Ok(Command::WriteSamples { dir });
    }
    if cli {
        if no_browser || port.is_some() {
            return Err(
                "--cli는 서버를 띄우지 않으므로 --no-browser, --port와 함께 쓸 수 없습니다."
                    .to_string(),
            );
        }
        if files.is_empty() {
            return Err(
                "--cli 뒤에 확인할 TIFF 파일 경로를 적어 주세요. 예: --cli \"CASE1 대표.tif\""
                    .to_string(),
            );
        }
        return Ok(Command::Cli { files, raw, out });
    }
    if raw {
        return Err("--raw는 --cli와 함께 씁니다. 예: --cli --raw \"CASE1 대표.tif\"".to_string());
    }
    Ok(Command::Serve {
        files,
        browser: !no_browser,
        port: port.unwrap_or(0),
    })
}

fn value_of<I>(name: &str, inline: Option<&str>, iter: &mut I) -> Result<OsString, String>
where
    I: Iterator<Item = OsString>,
{
    if let Some(v) = inline {
        if v.is_empty() {
            return Err(format!("{name} 뒤에 값을 적어 주세요."));
        }
        return Ok(OsString::from(v));
    }
    match iter.next() {
        Some(v) if !v.is_empty() && !starts_with_dash(&v) => Ok(v),
        _ => Err(format!("{name} 뒤에 값을 적어 주세요.")),
    }
}

fn starts_with_dash(value: &OsStr) -> bool {
    value.to_str().is_some_and(|t| t.starts_with("--"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn no_arguments_serve_with_browser_on_any_port() {
        assert_eq!(
            parse(&[]),
            Ok(Command::Serve {
                files: vec![],
                browser: true,
                port: 0
            })
        );
    }

    #[test]
    fn file_arguments_keep_korean_and_spaces() {
        let path = r"C:\측정 자료\CASE1 대표.tif";
        assert_eq!(
            parse(&[path]),
            Ok(Command::Serve {
                files: vec![PathBuf::from(path)],
                browser: true,
                port: 0
            })
        );
        assert_eq!(
            parse(&["--cli", "--raw", path, "b.tif"]),
            Ok(Command::Cli {
                files: vec![PathBuf::from(path), PathBuf::from("b.tif")],
                raw: true,
                out: None
            })
        );
        assert_eq!(
            parse(&["--", "--cli"]),
            Ok(Command::Serve {
                files: vec![PathBuf::from("--cli")],
                browser: true,
                port: 0
            })
        );
    }

    #[test]
    fn server_options() {
        assert_eq!(
            parse(&["--no-browser", "--port", "0"]),
            Ok(Command::Serve {
                files: vec![],
                browser: false,
                port: 0
            })
        );
        assert_eq!(
            parse(&["--port=8080"]),
            Ok(Command::Serve {
                files: vec![],
                browser: true,
                port: 8080
            })
        );
        for bad in [
            &["--port"][..],
            &["--port", "abc"],
            &["--port", "70000"],
            &["--port", "1", "--port", "2"],
            &["--port", "--no-browser"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn other_modes_and_errors() {
        assert_eq!(parse(&["--help"]), Ok(Command::Help));
        assert_eq!(parse(&["-h", "--cli"]), Ok(Command::Help));
        assert_eq!(parse(&["--version"]), Ok(Command::Version));
        assert_eq!(
            parse(&["--write-samples", r"D:\예시 폴더"]),
            Ok(Command::WriteSamples {
                dir: PathBuf::from(r"D:\예시 폴더")
            })
        );
        for bad in [
            &["--unknown"][..],
            &["-x"],
            &["--cli"],
            &["--raw", "a.tif"],
            &["--cli", "--no-browser", "a.tif"],
            &["--cli", "--port", "1", "a.tif"],
            &["--write-samples"],
            &["--write-samples", "d", "a.tif"],
            &["--cli=1", "a.tif"],
        ] {
            let err = parse(bad).unwrap_err();
            assert!(!err.is_empty(), "{bad:?}");
        }
        assert!(help_text().contains("사용 예:"));
    }

    #[test]
    fn slash_question_is_help_unless_after_double_dash() {
        assert_eq!(parse(&["/?"]), Ok(Command::Help));
        assert_eq!(parse(&["-?"]), Ok(Command::Help));
        assert_eq!(parse(&["--no-browser", "/?"]), Ok(Command::Help));
        assert_eq!(
            parse(&["--", "/?"]),
            Ok(Command::Serve {
                files: vec![PathBuf::from("/?")],
                browser: true,
                port: 0
            })
        );
    }

    #[test]
    fn out_option_goes_with_cli_only() {
        let path = r"D:\측정 자료\장비 정보.txt";
        assert_eq!(
            parse(&["--cli", "--raw", "a.tif", "--out", path]),
            Ok(Command::Cli {
                files: vec![PathBuf::from("a.tif")],
                raw: true,
                out: Some(PathBuf::from(path))
            })
        );
        assert_eq!(
            parse(&["--cli", "--out=b.txt", "a.tif"]),
            Ok(Command::Cli {
                files: vec![PathBuf::from("a.tif")],
                raw: false,
                out: Some(PathBuf::from("b.txt"))
            })
        );
        for bad in [
            &["--out", "b.txt"][..],
            &["--out", "b.txt", "a.tif"],
            &["--cli", "a.tif", "--out"],
            &["--cli", "a.tif", "--out", "--raw"],
            &["--cli", "a.tif", "--out", "x", "--out", "y"],
            &["--write-samples", "d", "--out", "x"],
        ] {
            let err = parse(bad).unwrap_err();
            assert!(
                err.contains("--out") || err.contains("--write-samples"),
                "{bad:?}: {err}"
            );
        }
    }

    #[test]
    fn help_names_windows_and_the_out_option() {
        let text = help_text();
        let second = text.lines().nth(1).unwrap();
        assert!(second.contains("Windows 10/11 64비트용"), "{second}");
        assert!(text.contains("--out 장비정보.txt"));
        assert!(!text.contains("> 장비정보.txt"));
        assert!(text.contains("PowerShell에서 한글이 깨질 수 있습니다"));
    }
}
