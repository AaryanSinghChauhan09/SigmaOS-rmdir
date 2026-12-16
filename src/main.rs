// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI for the SigmaOS `rmdir` port — faithful to GNU coreutils
//! rmdir: getopt_long "pv" (permuting), unique-prefix long options,
//! --ignore-fail-on-non-empty/--parents/--path/--verbose, verbatim
//! argv[0] diagnostics, GNU-exact --help/--version.
#![forbid(unsafe_code)]

use sigmaos_rmdir::{lc_messages_is_en, run_rmdir, RmdirOpts};
use std::env;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn prog() -> Vec<u8> {
    env::args_os()
        .next()
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_else(|| b"rmdir".to_vec())
}

fn stderr_write(b: &[u8]) {
    let _ = std::io::stderr().write_all(b);
}

const HELP: &str = r#"Usage: %s [OPTION]... DIRECTORY...
Remove the DIRECTORY(ies), if they are empty.

      --ignore-fail-on-non-empty
                    ignore each failure to remove a non-empty directory
  -p, --parents     remove DIRECTORY and its ancestors;
                    e.g., 'rmdir -p a/b' is similar to 'rmdir a/b a'

  -v, --verbose     output a diagnostic for every directory processed
      --help        display this help and exit
      --version     output version information and exit

GNU coreutils online help: <https://www.gnu.org/software/coreutils/>
"#;

const HELP_TAIL: &str = "Full documentation <https://www.gnu.org/software/coreutils/rmdir>\nor available locally via: info '(coreutils) rmdir invocation'\n";

const TRANSLATION_BUGS: &str =
    "Report any translation bugs to <https://translationproject.org/team/>\n";

const VERSION: &str = "rmdir (GNU coreutils) 9.4\n\
Copyright (C) 2023 Free Software Foundation, Inc.\n\
License GPLv3+: GNU GPL version 3 or later <https://gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by David MacKenzie.\n";

fn usage_success() -> ! {
    let p = prog();
    let mut out = Vec::new();
    let mut rest = HELP.as_bytes();
    if let Some(i) = rest.windows(2).position(|w| w == b"%s") {
        out.extend_from_slice(&rest[..i]);
        out.extend_from_slice(&p);
        rest = &rest[i + 2..];
    }
    out.extend_from_slice(rest);
    if !lc_messages_is_en() {
        out.extend_from_slice(TRANSLATION_BUGS.as_bytes());
    }
    out.extend_from_slice(HELP_TAIL.as_bytes());
    let _ = std::io::stdout().write_all(&out);
    std::process::exit(0);
}

fn try_help() -> ! {
    let mut m = b"Try '".to_vec();
    m.extend_from_slice(&prog());
    m.extend_from_slice(b" --help' for more information.\n");
    stderr_write(&m);
    std::process::exit(1);
}

fn getopt_error(msg: &[u8]) -> ! {
    let mut m = prog();
    m.extend_from_slice(b": ");
    m.extend_from_slice(msg);
    m.push(b'\n');
    stderr_write(&m);
    try_help();
}

const IGNORE_FAIL_OPT: i32 = i32::MAX; // CHAR_MAX + 1 pseudo-option

struct LongOpt {
    name: &'static [u8],
    code: i32,
}

// Order matches rmdir.c longopts[].
const LONGOPTS: &[LongOpt] = &[
    LongOpt {
        name: b"ignore-fail-on-non-empty",
        code: IGNORE_FAIL_OPT,
    },
    LongOpt {
        name: b"path",
        code: b'p' as i32,
    },
    LongOpt {
        name: b"parents",
        code: b'p' as i32,
    },
    LongOpt {
        name: b"verbose",
        code: b'v' as i32,
    },
    LongOpt {
        name: b"help",
        code: -2,
    },
    LongOpt {
        name: b"version",
        code: -3,
    },
];

fn apply_code(o: &mut RmdirOpts, code: i32) {
    match code {
        c if c == b'p' as i32 => o.parents = true,
        c if c == b'v' as i32 => o.verbose = true,
        IGNORE_FAIL_OPT => o.ignore_fail = true,
        -2 => usage_success(),
        -3 => {
            let _ = std::io::stdout().write_all(VERSION.as_bytes());
            std::process::exit(0);
        }
        _ => unreachable!(),
    }
}

/// getopt_long("pv") — permuting, unique-prefix long options.
fn parse_args(args: &[Vec<u8>]) -> (RmdirOpts, Vec<Vec<u8>>) {
    let mut o = RmdirOpts::default();
    let mut dirs: Vec<Vec<u8>> = Vec::new();
    let mut options = true;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if options && a.as_slice() == b"--" {
            options = false;
        } else if options && a.len() > 2 && a[0] == b'-' && a[1] == b'-' {
            let body = &a[2..];
            let eq = body.iter().position(|&b| b == b'=');
            let (name, inline_arg) = match eq {
                Some(p) => (&body[..p], Some(&body[p + 1..])),
                None => (body, None),
            };
            if name.is_empty() {
                getopt_error(b"unrecognized option '--'");
            }
            let mut found: Option<&LongOpt> = LONGOPTS.iter().find(|o| o.name == name);
            if found.is_none() {
                let matches: Vec<&LongOpt> = LONGOPTS
                    .iter()
                    .filter(|o| o.name.len() > name.len() && o.name.starts_with(name))
                    .collect();
                // glibc getopt_long: prefix candidates that are fully
                // equivalent (same has_arg/flag/val) are not ambiguous —
                // the first match wins (e.g. --pa → "path"/"parents" → 'p').
                if !matches.is_empty() && matches.iter().all(|m| m.code == matches[0].code) {
                    found = Some(matches[0]);
                } else if matches.len() > 1 {
                    let mut msg = b"option '--".to_vec();
                    msg.extend_from_slice(body);
                    msg.extend_from_slice(b"' is ambiguous; possibilities:");
                    for m in &matches {
                        msg.extend_from_slice(b" '--");
                        msg.extend_from_slice(m.name);
                        msg.push(b'\'');
                    }
                    getopt_error(&msg);
                }
            }
            match found {
                None => {
                    let mut msg = b"unrecognized option '--".to_vec();
                    msg.extend_from_slice(body);
                    msg.push(b'\'');
                    getopt_error(&msg);
                }
                Some(lo) => {
                    if inline_arg.is_some() {
                        let mut msg = b"option '--".to_vec();
                        msg.extend_from_slice(lo.name);
                        msg.extend_from_slice(b"' doesn't allow an argument");
                        getopt_error(&msg);
                    }
                    apply_code(&mut o, lo.code);
                }
            }
        } else if options && a.len() > 1 && a[0] == b'-' {
            for &c in &a[1..] {
                match c {
                    b'p' | b'v' => apply_code(&mut o, c as i32),
                    _ => {
                        let mut msg = b"invalid option -- '".to_vec();
                        msg.push(c);
                        msg.push(b'\'');
                        getopt_error(&msg);
                    }
                }
            }
        } else {
            dirs.push(a.clone());
        }
        i += 1;
    }
    (o, dirs)
}

fn main() -> ExitCode {
    let args: Vec<Vec<u8>> = env::args_os()
        .skip(1)
        .map(|s| s.as_bytes().to_vec())
        .collect();
    let (o, dirs) = parse_args(&args);
    if dirs.is_empty() {
        let mut m = prog();
        m.extend_from_slice(b": missing operand\n");
        stderr_write(&m);
        try_help();
    }
    let r = run_rmdir(&prog(), &dirs, &o);
    let _ = io::stdout().write_all(&r.out);
    let _ = io::stderr().write_all(&r.err);
    ExitCode::from(r.code as u8)
}
