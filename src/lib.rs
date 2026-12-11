//! rmdir — remove empty directories.
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::Path;

/// Options for rmdir.
#[derive(Debug, Default, Clone)]
pub struct RmdirOpts {
    pub parents: bool,
    pub verbose: bool,
    pub ignore_fail: bool,
}

/// Remove directory `path`; with parents, remove empty ancestors too.
/// Returns list of directories removed.
pub fn rmdir(path: &str, opts: &RmdirOpts) -> io::Result<Vec<String>> {
    let mut removed = Vec::new();
    fs::remove_dir(path)?;
    removed.push(path.to_string());
    if opts.parents {
        let mut cur = Path::new(path).parent();
        while let Some(p) = cur {
            if p.as_os_str().is_empty() || p == Path::new(".") || p == Path::new("/") {
                break;
            }
            match fs::remove_dir(p) {
                Ok(()) => removed.push(p.to_string_lossy().into_owned()),
                Err(_) => break,
            }
            cur = p.parent();
        }
    }
    Ok(removed)
}
