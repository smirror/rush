mod helper;
mod live;
mod parser;
mod runtime;
mod shell;

use helper::DynError;

fn main() -> Result<(), DynError> {
    let history = dirs::home_dir().map(|home| home.join(".rush_history"));
    shell::Shell::new(history).run()
}
