//! The `nux` command: [`nux_cli::run`] with the program's arguments and
//! standard output, its exit code the process's.

use std::io::Write as _;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let code = nux_cli::run(&args, &mut out);
    let _ = out.flush();
    std::process::exit(code);
}
