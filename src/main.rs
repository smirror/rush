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
    if first.as_deref() == Some(std::ffi::OsStr::new(runtime::STAGE)) {
        return Ok(runtime::exec_stage(args)?);
    }
    if args.len() > 0 {
        return Err("usage: rush [script.rush]".into());
    }
    let script = first.map(std::fs::read_to_string).transpose()?;
    let history = dirs::home_dir().map(|home| home.join(".rush_history"));
    let status = shell::Shell::new(history).run(script.as_deref())?;
    Ok(std::process::ExitCode::from(status as u8))
}
