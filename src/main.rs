mod completion;
mod helper;
mod language;
mod live;
mod navigation;
mod parser;
mod runtime;
mod settings;
mod shell;
mod timeline;
mod workspace;

use helper::DynError;

fn main() -> Result<std::process::ExitCode, DynError> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(std::ffi::OsStr::new(runtime::STREAM_GUARD)) {
        use std::io::Read;
        // The parent only closes its end; never treat input as a command.
        std::io::copy(&mut std::io::stdin().take(1), &mut std::io::sink())?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    if first.as_deref() == Some(std::ffi::OsStr::new(runtime::STAGE)) {
        return Ok(runtime::exec_stage(args)?);
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("--check")) {
        use std::{io::Read, os::unix::fs::OpenOptionsExt};
        let [file] =
            <[_; 1]>::try_from(args.collect::<Vec<_>>()).map_err(|_| "usage: rush --check FILE")?;
        let mut input = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW)
            .open(file)?;
        if !input.metadata()?.is_file() {
            return Err("--check: 通常ファイルを指定してください".into());
        }
        let mut source = String::new();
        input.read_to_string(&mut source)?;
        return Ok(match language::check(&source, 0, parser::check) {
            Ok(()) => {
                println!("構文 OK（未実行・値と外部コマンドは未判定）");
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("rush: {}", e.replace(char::is_control, " "));
                std::process::ExitCode::from(2)
            }
        });
    }
    let argv = args
        .map(|s| {
            s.into_string()
                .map_err(|_| "スクリプト引数には UTF-8 が必要です")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let script = first.map(std::fs::read_to_string).transpose()?;
    let history = dirs::home_dir().map(|home| home.join(".rush_history"));
    let status = shell::Shell::new(history).run(script.as_deref(), argv)?;
    Ok(std::process::ExitCode::from(status as u8))
}
