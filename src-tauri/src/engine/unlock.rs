//! Password-protected PDFs: with the password, Ghostscript writes an
//! unprotected copy into the work folder (images untouched or lossless), and
//! everything else (estimates, compressing, splitting) reads that copy. The
//! copy is deleted when the `Unlocked` is dropped, and what Squeeza writes
//! from it carries no password.
//!
//! lopdf is not used here: it cannot read the object streams of an encrypted
//! file before decrypting, which leaves it with almost nothing.

use super::{ghostscript, paths, run_with, Error};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// An unprotected copy of a protected PDF, removed on drop.
pub struct Unlocked {
    pub path: PathBuf,
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Opens `input` with `password` and writes it without protection.
/// `WrongPassword` when the password does not open it.
pub fn unlock(gs: &Path, input: &Path, password: &str, cancel: &AtomicBool) -> Result<Unlocked, Error> {
    let unlocked = Unlocked { path: paths::work_dir()?.join(paths::unique_name("unlocked", "pdf")) };
    match run_with(gs, input, &unlocked.path, |i, o| ghostscript::unlock_args(password, i, o), cancel, |_, _| {}) {
        Ok(_) => Ok(unlocked),
        Err(Error::PasswordProtected) => Err(Error::WrongPassword),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{make_pdf, setup, MIXED_PS};
    use crate::engine::{compress, Level, Outcome};
    use lopdf::Document;

    #[test]
    fn the_right_password_opens_a_protected_file() {
        let Some((gs, d)) = setup("unlock") else { return };
        let input = make_pdf(&gs, &d, "locked.pdf", MIXED_PS, &["-sOwnerPassword=owner", "-sUserPassword=user"]);
        let settings = Level::Medium.settings();
        let cancel = AtomicBool::new(false);

        // Without the password Ghostscript refuses it.
        let out = d.join("locked_c.pdf");
        assert_eq!(compress(&gs, &input, &out, &settings, &cancel, |_| {}), Err(Error::PasswordProtected));

        assert!(matches!(unlock(&gs, &input, "wrong", &cancel), Err(Error::WrongPassword)));
        let copy = unlock(&gs, &input, "user", &cancel).expect("user password opens it");
        let outcome = compress(&gs, &copy.path, &out, &settings, &cancel, |_| {}).unwrap();
        assert!(matches!(outcome, Outcome::Compressed { .. }), "{outcome:?}");
        // The written file opens without a password.
        let written = Document::load(&out).unwrap();
        assert!(!written.is_encrypted());
        assert_eq!(written.get_pages().len(), 2);

        let path = copy.path.clone();
        drop(copy);
        assert!(!path.exists(), "the unprotected copy is removed");
    }
}
