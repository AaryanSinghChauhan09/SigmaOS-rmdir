#![forbid(unsafe_code)]
use sigmaos_rmdir::{rmdir, RmdirOpts};
use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        println!("Usage: rmdir [OPTION]... DIRECTORY...\n\nRemove the DIRECTORY(ies), if they are empty.\n\n  -p, --parents     remove DIRECTORY and its ancestors; e.g., 'rmdir -p a/b/c'\n                    is similar to 'rmdir a/b/c a/b a'\n  --ignore-fail-on-non-empty\n                    ignore each failure that is solely because a directory\n                    is non-empty\n  -v, --verbose     output a diagnostic for every directory processed\n      --help        display this help and exit\n      --version     output version information and exit");
        return ExitCode::SUCCESS;
    }
    let mut o = RmdirOpts::default();
    let mut dirs: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-p" | "--parents" => o.parents = true,
            "-v" | "--verbose" => o.verbose = true,
            "--ignore-fail-on-non-empty" => o.ignore_fail = true,
            s if s.starts_with('-') && s.len() > 1 => {
                for c in s[1..].chars() {
                    match c {
                        'p' => o.parents = true,
                        'v' => o.verbose = true,
                        _ => {
                            eprintln!("rmdir: invalid option -- '{c}'");
                            eprintln!("Try 'rmdir --help' for more information.");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            _ => dirs.push(a.clone()),
        }
        i += 1;
    }
    if dirs.is_empty() {
        eprintln!("rmdir: missing operand");
        eprintln!("Try 'rmdir --help' for more information.");
        return ExitCode::from(1);
    }
    let mut status = ExitCode::SUCCESS;
    for d in &dirs {
        match rmdir(d, &o) {
            Ok(removed) => {
                if o.verbose {
                    for r in removed {
                        let _ = writeln!(io::stdout(), "rmdir: removing directory, '{r}'");
                    }
                }
            }
            Err(e) => {
                if !(o.ignore_fail && e.kind() == io::ErrorKind::DirectoryNotEmpty) {
                    let _ = writeln!(io::stderr(), "rmdir: failed to remove '{d}': {e}");
                    status = ExitCode::from(1);
                }
            }
        }
    }
    status
}
