// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the SigmaOS rmdir port — API checks plus a
//! binary-level GNU differential matrix.

use sigmaos_rmdir::{run_rmdir, RmdirOpts};
use std::path::PathBuf;
use std::process::Command;

fn opts() -> RmdirOpts {
    RmdirOpts::default()
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sigrmdir-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn removes_empty_dir() {
    let base = tmpdir("a");
    let t = base.join("empty");
    std::fs::create_dir(&t).unwrap();
    let r = run_rmdir(
        b"rmdir",
        &[t.as_os_str().as_encoded_bytes().to_vec()],
        &opts(),
    );
    assert_eq!(r.code, 0);
    assert!(!t.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fails_on_nonempty() {
    let base = tmpdir("b");
    let t = base.join("full");
    std::fs::create_dir(&t).unwrap();
    std::fs::write(t.join("f"), b"x").unwrap();
    let r = run_rmdir(
        b"rmdir",
        &[t.as_os_str().as_encoded_bytes().to_vec()],
        &opts(),
    );
    assert_eq!(r.code, 1);
    assert!(String::from_utf8_lossy(&r.err).contains("failed to remove"));
    assert!(t.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ignore_fail_on_nonempty() {
    let base = tmpdir("c");
    let t = base.join("full");
    std::fs::create_dir(&t).unwrap();
    std::fs::write(t.join("f"), b"x").unwrap();
    let o = RmdirOpts {
        ignore_fail: true,
        ..Default::default()
    };
    let r = run_rmdir(b"rmdir", &[t.as_os_str().as_encoded_bytes().to_vec()], &o);
    assert_eq!(r.code, 0);
    assert!(t.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn parents_removes_ancestors() {
    // -p climbs ancestors until the first failure; a single-component
    // relative path stops cleanly after removing "rmdtmp-<pid>" itself.
    let tag = format!("rmdtmp-{}", std::process::id());
    let deep = std::path::PathBuf::from(&tag).join("x/y/z");
    std::fs::create_dir_all(&deep).unwrap();
    let o = RmdirOpts {
        parents: true,
        ..Default::default()
    };
    let rel = format!("{tag}/x/y/z").into_bytes();
    let r = run_rmdir(b"rmdir", &[rel], &o);
    assert_eq!(r.code, 0, "stderr: {}", String::from_utf8_lossy(&r.err));
    assert!(!std::path::Path::new(&tag).exists());
    let _ = std::fs::remove_dir_all(&tag);
}

#[test]
fn verbose_goes_to_stdout() {
    let base = tmpdir("e");
    let t = base.join("v");
    std::fs::create_dir(&t).unwrap();
    let o = RmdirOpts {
        verbose: true,
        ..Default::default()
    };
    let r = run_rmdir(b"rmdir", &[t.as_os_str().as_encoded_bytes().to_vec()], &o);
    assert_eq!(r.code, 0);
    assert!(String::from_utf8_lossy(&r.out).contains("removing directory"));
    assert!(r.err.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

// ------------------------------------------------------------------
// Binary-level GNU differential tests (argv[0]-normalized via PATH)
// ------------------------------------------------------------------

fn shim_dir(bin: &std::path::Path, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rmdtest-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _ = std::fs::remove_file(dir.join("rmdir"));
    std::os::unix::fs::symlink(bin, dir.join("rmdir")).unwrap();
    dir
}

fn setup_tree(root: &std::path::Path) {
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root.join("a/b/c")).unwrap();
    std::fs::create_dir_all(root.join("empty")).unwrap();
    std::fs::create_dir_all(root.join("nonempty/sub")).unwrap();
    std::fs::write(root.join("nonempty/f"), b"x").unwrap();
    std::fs::write(root.join("file.txt"), b"x").unwrap();
    let _ = std::os::unix::fs::symlink("empty", root.join("slink"));
    let _ = std::os::unix::fs::symlink("nonempty", root.join("dlink"));
}

fn snapshot(root: &std::path::Path) -> Vec<u8> {
    let mut v = Vec::new();
    for e in walk(root) {
        v.extend_from_slice(e.as_os_str().as_encoded_bytes());
        v.push(0);
    }
    v.sort();
    v
}

fn walk(root: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                out.push(p.as_os_str().to_os_string());
                if p.is_dir() && !p.is_symlink() {
                    stack.push(p);
                }
            }
        }
    }
    out
}

fn assert_identical(root: &std::path::Path, args: &[&str]) {
    let exe = env!("CARGO_BIN_EXE_rmdir");
    let ours_dir = shim_dir(std::path::Path::new(exe), "ours");
    let gnu_dir = shim_dir(std::path::Path::new("/usr/bin/rmdir"), "gnu");

    setup_tree(root);
    let g = Command::new("rmdir")
        .args(args)
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", gnu_dir.display()))
        .output()
        .unwrap();
    let gsnap = snapshot(root);

    setup_tree(root);
    let o = Command::new("rmdir")
        .args(args)
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", ours_dir.display()))
        .output()
        .unwrap();
    let osnap = snapshot(root);

    assert_eq!(g.status.code(), o.status.code(), "exit code for {args:?}");
    assert_eq!(g.stdout, o.stdout, "stdout for {args:?}");
    assert_eq!(g.stderr, o.stderr, "stderr for {args:?}");
    assert_eq!(gsnap, osnap, "filesystem state for {args:?}");
}

#[test]
fn differential_matrix() {
    let root = std::env::temp_dir().join(format!("rmdcase-{}", std::process::id()));
    for args in [
        &["empty"][..],
        &["-v", "empty"],
        &["nonempty"],
        &["-v", "nonempty"],
        &["--ignore-fail-on-non-empty", "nonempty"],
        &["file.txt"],
        &["nonexist"],
        &["slink/"],
        &["dlink/"],
        &["-p", "a/b/c"],
        &["-pv", "a/b/c"],
        &["--parents", "a/b/c"],
        &["--path", "a/b/c"],
        &["-p", "nonempty/sub"],
        &["-pv", "nonempty"],
        &["empty", "nonexist", "empty"],
        &["--", "-v"],
        &["-"],
        &["."],
        &["a//b//c"],
        &["-p", "a//b//c"],
        &["empty/"],
        &["nonempty/"],
        &["-p", "empty/"],
        &["--pa"],
        &["--p"],
        &["--v"],
        &["--bogus"],
        &["-x"],
        &["--ignore-fail-on-non-empty", "-p", "nonempty/sub"],
    ] {
        assert_identical(&root, args);
    }
    let _ = std::fs::remove_dir_all(&root);
}
