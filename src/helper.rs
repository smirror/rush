pub type DynError = Box<dyn std::error::Error + Send + Sync + 'static>;

// A consumer can close its pipe at any point. Report the failure through
// the normal built-in status path rather than panicking in print!/println!.
pub fn output(args: std::fmt::Arguments<'_>) -> Result<(), String> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    out.write_fmt(args)
        .and_then(|()| out.flush())
        .map_err(|e| format!("stdout: {e}"))
}

macro_rules! outln {
    ($($arg:tt)*) => {
        $crate::helper::output(format_args!("{}\n", format_args!($($arg)*)))
    };
}
pub(crate) use outln;
