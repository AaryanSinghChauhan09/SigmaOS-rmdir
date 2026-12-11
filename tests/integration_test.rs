use pretty_assertions::assert_eq;
use sigmaos_rmdir::{rmdir, RmdirOpts};
use std::fs;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sigrmdir-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn removes_empty_dir() {
    let base = tmpdir("a");
    let t = base.join("empty");
    fs::create_dir(&t).unwrap();
    let removed = rmdir(t.to_str().unwrap(), &RmdirOpts::default()).unwrap();
    assert_eq!(removed.len(), 1);
    assert!(!t.exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn fails_on_nonempty() {
    let base = tmpdir("b");
    let t = base.join("full");
    fs::create_dir(&t).unwrap();
    fs::write(t.join("f"), b"x").unwrap();
    assert!(rmdir(t.to_str().unwrap(), &RmdirOpts::default()).is_err());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parents_removes_ancestors() {
    let base = tmpdir("c");
    let deep = base.join("p/q/r");
    fs::create_dir_all(&deep).unwrap();
    let o = RmdirOpts {
        parents: true,
        ..Default::default()
    };
    let removed = rmdir(deep.to_str().unwrap(), &o).unwrap();
    assert!(removed.len() >= 3);
    assert!(!base.join("p").exists());
    let _ = fs::remove_dir_all(&base);
}
