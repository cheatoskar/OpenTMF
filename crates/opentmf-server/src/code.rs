//! Shows a one-time code to whoever owns the machine: on the terminal, or in a file only the server's user (and root) can
//! read. Never through the log, which a service manager keeps for months.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

/// Read by `scripts/server/install.sh` and `docs/SERVER.md`.
const FILE: &str = "one-time-code";

#[derive(Clone, Debug)]
pub struct CodeFile(PathBuf);

impl CodeFile {
    /// In the folder systemd makes for the running service (`RuntimeDirectory=`), else beside the settings. A code left
    /// over from a crash is void and goes.
    pub fn new(config: &Path) -> CodeFile {
        let runtime = std::env::var_os("RUNTIME_DIRECTORY").map(PathBuf::from).filter(|d| d.is_dir());
        let f = CodeFile(runtime.unwrap_or_else(|| config.parent().map(Path::to_path_buf).unwrap_or_default()).join(FILE));
        f.remove();
        f
    }

    #[cfg(unix)]
    pub fn folder(&self) -> &Path {
        self.0.parent().unwrap_or(Path::new(""))
    }

    fn write(&self, code: &str) -> std::io::Result<()> {
        // Always a new file: an existing one could have other rights or lead elsewhere.
        self.remove();
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&self.0)?.write_all(format!("{code}\n").as_bytes())
    }

    pub fn remove(&self) {
        let _ = std::fs::remove_file(&self.0);
    }

    /// `life`: how long it is valid. `launcher`: the parent process reads standard error and keeps it in memory only.
    pub fn show(&self, code: &str, life: &str, launcher: bool, log: fn(&str)) {
        if launcher || std::io::stderr().is_terminal() {
            eprintln!("One-time code, valid {life}: {code}");
            return;
        }
        match self.write(code) {
            Ok(()) => log(&format!("a one-time code, valid {life}, is in {}", self.0.display())),
            Err(e) => log(&format!("no one-time code, {}: {e}", self.0.display())),
        }
    }
}

/// Takes the file away when the server ends, however it does.
pub struct CodeGuard(pub CodeFile);

impl Drop for CodeGuard {
    fn drop(&mut self) {
        self.0.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_for_the_owner_alone_and_goes() {
        let dir = std::env::temp_dir().join(format!("opentmf-code-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = CodeFile(dir.join(FILE));
        std::fs::write(&f.0, "left over").unwrap();
        f.write("aaaa-bbbb-cccc").unwrap();
        f.write("dddd-eeee-ffff").unwrap();
        assert_eq!(std::fs::read_to_string(&f.0).unwrap(), "dddd-eeee-ffff\n");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&f.0).unwrap().permissions()) & 0o777, 0o600);
        let path = f.0.clone();
        drop(CodeGuard(f));
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
