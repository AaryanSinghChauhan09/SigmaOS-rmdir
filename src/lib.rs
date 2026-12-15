// SPDX-License-Identifier: GPL-3.0-or-later
//! Faithful port of the GNU groups(1) core: group-list printing
//! (src/group-list.c print_group/print_group_list), gnulib
//! mgetgroups/getugroups/getgrouplist group enumeration, NSS
//! getpwnam/getpwuid/getgrgid lookups, and quotearg locale quoting
//! for diagnostics.
#![warn(missing_docs)]

use std::sync::OnceLock;

// ------------------------------------------------------------------
// Locale detection (gnulib gettext_quote / MB_CUR_MAX)
// ------------------------------------------------------------------

/// Whether the locale codeset is UTF-8 (single-byte locales get ''
/// quotes and per-byte isprint checks, like MB_CUR_MAX == 1).
pub fn is_utf8_locale() -> bool {
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        // SAFETY: one-time locale probe at first use.
        unsafe {
            libc::setlocale(libc::LC_ALL, c"".as_ptr());
            let cs = libc::nl_langinfo(libc::CODESET);
            if cs.is_null() {
                return false;
            }
            let v = std::ffi::CStr::from_ptr(cs).to_string_lossy();
            let u = v.to_ascii_uppercase();
            u.contains("UTF-8") || u.contains("UTF8")
        }
    })
}

fn unibyte_locale() -> bool {
    !is_utf8_locale()
}

// ------------------------------------------------------------------
// quotearg: faithful port of quotearg_buffer_restyled for the styles
// pathchk needs (shell_escape+colon, shell_escape_always, locale).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style (all shell styles resolve
    /// to this inside quotearg_buffer_restyled).
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if is_utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

extern "C" {
    /// POSIX iswprint(3); wint_t is u32 on Linux.
    fn iswprint(wc: u32) -> i32;
}

/// gnulib c32isprint on glibc/Linux resolves to the system iswprint(3)
/// under the (already set) locale.
fn is_c32print(ch: char) -> bool {
    // SAFETY: iswprint is always safe to call; the locale was set by
    // is_utf8_locale() before any multibyte scan.
    unsafe { iswprint(ch as u32) != 0 }
}

/// Result of one quotearg_buffer_restyled pass: output bytes plus the
/// state variables that persist across C's `goto process_input`
/// re-run (pending_shell_escape_end, encountered_single_quote,
/// all_c_and_shell_quote_compat are declared before the label in
/// coreutils 9.4's quotearg.c and therefore carry over).
#[derive(Default)]
pub struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    // quote_string: c/shell styles use "'" (shell) or "\"" (c);
    // locale uses right_quote.
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    // is_shell: C `quoting_style == shell_always_quoting_style` after
    // style resolution — true for both ShellAlways and CQuote? No:
    // CQuote is the literal c_quoting_style, not shell_always.
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    // ---- style-resolution switch ----
    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        // backslash_escapes && style != shell_always && quote_string_len
        // && memeq(arg+i, quote_string)
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                // c = '0' → store_c stores '0' after the escape prefix
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                // trigraph split only for c_quoting_style with
                // QA_SPLIT_TRIGRAPHS — never set for our callers.
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    // goto store_c: raw backslash
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    // isolated → falls into #/~ group → i==0 →
                    // space/special group
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || (!printable) {
                // multibyte sequence or unprintable unibyte char
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        // quote_these_too escape: consulted when
        // ((backslash_escapes && style != shell_always) || elide)
        // && quote_these_too && bit(c).  backslash_escapes and
        // quote_string_len are always true for our styles; only ':'
        // is ever flagged.
        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    // closing quote_string
    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling: a scan pass detects whether every character is compatible
/// with both C and shell quoting; if so the result is restyled to
/// c_quoting_style, otherwise the pass re-runs with
/// pending_shell_escape_end carried over from the scan.
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotef(): shell-escape quoting with ':' in quote_these_too.
/// Used for file-name diagnostics (coreutils quotef).
pub fn quotef(name: &[u8]) -> Vec<u8> {
    match quotearg_pass(name, true, QStyle::ShellAlways, true, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(name, false),
    }
}

/// quoteaf(): shell_escape_always_quoting_style — always '…' quoted,
/// restyled to "…" when a single quote is the only problem.
pub fn quoteaf(name: &[u8]) -> Vec<u8> {
    quotearg_shell_full(name, false)
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(name: &[u8]) -> Vec<u8> {
    quotearg_pass(name, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}
/// Mirrors gnulib `emit_ancillary_info`: returns true when the
/// effective LC_MESSAGES locale name starts with "en_" (English
/// locales suppress the --help translation-bugs line). Applies
/// `setlocale(LC_ALL, "")` first, like `initialize_main`.
pub fn lc_messages_is_en() -> bool {
    // SAFETY: setlocale with valid category and ""/NULL pointers is
    // always safe; the returned pointer is a static C string.
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
        let p = libc::setlocale(libc::LC_MESSAGES, std::ptr::null());
        if p.is_null() {
            return false;
        }
        std::ffi::CStr::from_ptr(p).to_bytes().starts_with(b"en_")
    }
}

use std::ffi::CStr;

fn errno() -> i32 {
    // SAFETY: __errno_location is always available on Linux/glibc.
    unsafe { *libc::__errno_location() }
}

/// strerror(3) text for `errno`, matching error(3) output.
pub fn errno_str(e: i32) -> Vec<u8> {
    // SAFETY: strerror returns a pointer to a static C string.
    unsafe {
        let p = libc::strerror(e);
        if p.is_null() {
            Vec::new()
        } else {
            CStr::from_ptr(p).to_bytes().to_vec()
        }
    }
}

#[allow(dead_code)]
fn c_str(bytes: &[u8]) -> std::ffi::CString {
    std::ffi::CString::new(bytes).expect("argv strings cannot contain NUL")
}

/// Copy a possibly-null C string into owned bytes.
#[allow(dead_code)]
unsafe fn cstr_bytes(p: *const libc::c_char) -> Option<Vec<u8>> {
    if p.is_null() {
        None
    } else {
        Some(CStr::from_ptr(p).to_bytes().to_vec())
    }
}

// ------------------------------------------------------------------

// ------------------------------------------------------------------
// rmdir(1) — faithful port of src/rmdir.c
// ------------------------------------------------------------------

/// Options after getopt_long parsing.
#[derive(Default, Clone, Copy)]
pub struct RmdirOpts {
    /// -p / --parents / --path
    pub parents: bool,
    /// -v / --verbose
    pub verbose: bool,
    /// --ignore-fail-on-non-empty
    pub ignore_fail: bool,
}

/// Result of an rmdir run: stdout bytes, stderr bytes, exit status.
pub struct RmdirResult {
    /// stdout (verbose "removing directory" diagnostics)
    pub out: Vec<u8>,
    /// stderr
    pub err: Vec<u8>,
    /// process exit code
    pub code: i32,
}

/// error(3)-style diagnostic: "prog: msg[: strerror(errno)]\n".
fn diag(err: &mut Vec<u8>, prog: &[u8], errnum: i32, msg: &[u8]) {
    err.extend_from_slice(prog);
    err.extend_from_slice(b": ");
    err.extend_from_slice(msg);
    if errnum != 0 {
        err.extend_from_slice(b": ");
        err.extend_from_slice(&errno_str(errnum));
    }
    err.push(b'\n');
}

/// prog_fprintf(stdout, "removing directory, %s", quoteaf(dir))
fn verbose_removing(out: &mut Vec<u8>, prog: &[u8], dir: &[u8]) {
    out.extend_from_slice(prog);
    out.extend_from_slice(b": removing directory, ");
    out.extend_from_slice(&quoteaf(dir));
    out.push(b'\n');
}

/// errno_rmdir_non_empty: ENOTEMPTY or EEXIST.
fn errno_rmdir_non_empty(e: i32) -> bool {
    e == libc::ENOTEMPTY || e == libc::EEXIST
}

/// errno_may_be_non_empty: EACCES, EPERM, EROFS, EBUSY.
fn errno_may_be_non_empty(e: i32) -> bool {
    e == libc::EACCES || e == libc::EPERM || e == libc::EROFS || e == libc::EBUSY
}

/// directory_status(AT_FDCWD, dir) == DS_NONEMPTY, approximated
/// without O_NOFOLLOW: a symlink fails the open (ELOOP) → not
/// NONEMPTY; a non-directory fails → not NONEMPTY; a directory is
/// NONEMPTY iff it contains an entry other than "." and "..".
fn directory_is_nonempty(dir: &[u8]) -> bool {
    let p = match std::ffi::CString::new(dir) {
        Ok(c) => c,
        Err(_) => return false,
    };
    // O_NOFOLLOW semantics: symlinks cannot be opened as dirs.
    // SAFETY: lstat on a valid path buffer.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(p.as_ptr(), &mut st) } != 0 {
        return false;
    }
    if st.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return false;
    }
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(dir));
    match std::fs::read_dir(path) {
        Ok(rd) => rd.filter_map(|e| e.ok()).any(|e| {
            let n = e.file_name();
            n != "." && n != ".."
        }),
        Err(_) => false,
    }
}

/// ignorable_failure: --ignore-fail-on-non-empty and the failure is
/// known-or-suspected to be a non-empty directory.
fn ignorable_failure(e: i32, dir: &[u8], ignore: bool) -> bool {
    ignore
        && (errno_rmdir_non_empty(e) || (errno_may_be_non_empty(e) && directory_is_nonempty(dir)))
}

/// strip_trailing_slashes (gnulib stripslash.c): remove trailing
/// slashes; "///" collapses to "/".
fn strip_trailing_slashes(p: &mut Vec<u8>) {
    while p.len() > 1 && p.last() == Some(&b'/') {
        // Keep a lone root slash: if everything left is slashes, stop at 1.
        if p.iter().all(|&b| b == b'/') {
            p.truncate(1);
            return;
        }
        p.pop();
    }
}

/// rmdir(2) via std; returns raw errno or 0.
fn do_rmdir(dir: &[u8]) -> i32 {
    let p = match std::ffi::CString::new(dir) {
        Ok(c) => c,
        Err(_) => return libc::EINVAL,
    };
    // SAFETY: rmdir on a valid NUL-terminated path.
    if unsafe { libc::rmdir(p.as_ptr()) } == 0 {
        0
    } else {
        errno()
    }
}

/// remove_parents(dir) — strips trailing slashes in place, then
/// removes each ancestor; stops at the first failure.
fn remove_parents(
    dir: &mut Vec<u8>,
    o: &RmdirOpts,
    prog: &[u8],
    out: &mut Vec<u8>,
    err: &mut Vec<u8>,
) -> bool {
    let mut ok = true;
    strip_trailing_slashes(dir);
    while let Some(slash) = dir.iter().rposition(|&b| b == b'/') {
        // while (slash > dir && *slash == '/') --slash;
        // then slash[1] = 0 — i.e. truncate after the first
        // non-slash character scanning left from the last slash.
        let mut j = slash;
        while j > 0 && dir[j] == b'/' {
            j -= 1;
        }
        dir.truncate(j + 1);

        if o.verbose {
            verbose_removing(out, prog, dir);
        }
        let e = do_rmdir(dir);
        if e != 0 {
            if ignorable_failure(e, dir, o.ignore_fail) {
                ok = true;
            } else {
                ok = false;
                let msg = if e != libc::ENOTDIR {
                    b"failed to remove directory ".to_vec()
                } else {
                    b"failed to remove ".to_vec()
                };
                let mut m = msg;
                m.extend_from_slice(&quoteaf(dir));
                diag(err, prog, e, &m);
            }
            break;
        }
    }
    ok
}

/// ENOTDIR trailing-slash symlink check from main(): returns true
/// when the custom "Symbolic link not followed" diagnostic was emitted.
fn symlink_not_followed(dir: &[u8], prog: &[u8], err: &mut Vec<u8>) -> bool {
    // last_unix_slash && *(last+1) == '\0' — dir ends with '/'.
    if !(dir.len() > 1 && dir.last() == Some(&b'/')) {
        return false;
    }
    // stat(dir) follows symlinks.
    let p = match std::ffi::CString::new(dir) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let ret = unsafe { libc::stat(p.as_ptr(), &mut st) };
    let estat = if ret != 0 { errno() } else { 0 };
    if !(ret != 0 && estat != libc::ENOTDIR)
        && !(ret == 0 && st.st_mode & libc::S_IFMT == libc::S_IFDIR)
    {
        return false;
    }
    // lstat on the slash-stripped dir.
    let mut stripped = dir.to_vec();
    strip_trailing_slashes(&mut stripped);
    let sp = match std::ffi::CString::new(stripped.as_slice()) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let mut lst: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(sp.as_ptr(), &mut lst) } == 0
        && lst.st_mode & libc::S_IFMT == libc::S_IFLNK
    {
        let mut m = b"failed to remove ".to_vec();
        m.extend_from_slice(&quoteaf(dir));
        m.extend_from_slice(b": Symbolic link not followed");
        diag(err, prog, 0, &m);
        return true;
    }
    false
}

/// Run rmdir over `dirs` with parsed options; `prog` is argv[0]
/// verbatim. Mirrors main()'s operand loop.
pub fn run_rmdir(prog: &[u8], dirs: &[Vec<u8>], o: &RmdirOpts) -> RmdirResult {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut ok = true;
    for d in dirs {
        if o.verbose {
            verbose_removing(&mut out, prog, d);
        }
        let e = do_rmdir(d);
        if e != 0 {
            if ignorable_failure(e, d, o.ignore_fail) {
                continue;
            }
            if !symlink_not_followed(d, prog, &mut err) {
                let mut m = b"failed to remove ".to_vec();
                m.extend_from_slice(&quoteaf(d));
                diag(&mut err, prog, e, &m);
            }
            ok = false;
        } else if o.parents {
            let mut dd = d.clone();
            ok &= remove_parents(&mut dd, o, prog, &mut out, &mut err);
        }
    }
    RmdirResult {
        out,
        err,
        code: if ok { 0 } else { 1 },
    }
}
