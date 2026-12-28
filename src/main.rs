mod helper;
mod language;
mod live;
mod parser;
mod runtime;
mod shell;
mod workspace;

use helper::DynError;

fn main() -> Result<std::process::ExitCode, DynError> {
    let mut args = std::env::args_os().skip(1);
    if args.len() > 1 {
        return Err("usage: rush [script.rush]".into());
    }
    let script = args.next().map(std::fs::read_to_string).transpose()?;
    let history = dirs::home_dir().map(|home| home.join(".rush_history"));
    let status = shell::Shell::new(history).run(script.as_deref())?;
    Ok(std::process::ExitCode::from(status as u8))
}
