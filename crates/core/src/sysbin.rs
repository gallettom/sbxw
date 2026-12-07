//! Host helpers sbxw runs (`osascript`, `sudo`, `caffeinate`, `curl`…),
//! found only in the system's own directories, never through `PATH`.
//!
//! `PATH` often holds a directory a sandbox can write (a workspace's `bin/`,
//! `node_modules/.bin`), and the daemon inherits it: a helper found there would
//! run the sandbox's program on the host with the person's rights. sbx 0.50
//! pins its own helpers the same way. `git`, `node` and `sbx` are the person's
//! own installs and stay on `PATH`.

use std::path::PathBuf;

/// Where a stock macOS or Linux keeps its tools; writable by root only.
pub const TRUSTED_DIRS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// The helper's absolute path in [`TRUSTED_DIRS`]. When it is in none, the
/// first candidate is returned anyway, so the spawn fails as "not found"
/// rather than falling back to `PATH`.
pub fn sys_bin(name: &str) -> PathBuf {
    TRUSTED_DIRS
        .iter()
        .map(|d| PathBuf::from(d).join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(TRUSTED_DIRS[0]).join(name))
}

/// Where a package manager installs `gh`: Homebrew (Apple silicon, Intel,
/// Linux) or the distro. Never `PATH`, as above: sbx runs a `--command`
/// secret's helper unconfined.
pub const GH_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/bin"];

/// The GitHub CLI's absolute path, if one of [`GH_DIRS`] has it.
pub fn gh() -> Option<PathBuf> {
    GH_DIRS.iter().map(|d| PathBuf::from(d).join("gh")).find(|p| p.is_file())
}

/// `uvx` (uv's tool runner), where uv's installer, Homebrew or cargo put it.
/// Never `PATH`, as above: it runs the speech server with the person's rights.
pub fn uvx() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = home.iter().flat_map(|h| [h.join(".local/bin"), h.join(".cargo/bin")]);
    own.chain(GH_DIRS.iter().map(PathBuf::from)).map(|d| d.join("uvx")).find(|p| p.is_file())
}

/// Why sbxw cannot keep a key in the Keychain here, when it cannot.
pub const NO_KEYCHAIN: &str = "The macOS Keychain is not available on this machine: keep the key in 1Password or AWS Secrets Manager and give its reference.";

/// macOS's own `security` (the Keychain's command line), when this is a Mac
/// that has it. Never `PATH`, as above: it is handed a key on stdin.
pub fn security() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(PathBuf::from("/usr/bin/security")).filter(|p| p.is_file())
}

/// The shell command sbx runs to read the token of `gh`'s login: its path
/// single-quoted, so a space in it stays one word.
pub fn gh_token_command(gh: &std::path::Path) -> String {
    format!("'{}' auth token", gh.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_is_always_an_absolute_system_path() {
        let p = sys_bin("sh");
        assert!(TRUSTED_DIRS.iter().any(|d| p.starts_with(d)), "{}", p.display());
        let missing = sys_bin("no-such-helper-sbxw");
        assert_eq!(missing, PathBuf::from("/usr/bin/no-such-helper-sbxw"));
        // The Keychain's tool: macOS's own, and none on another system.
        match security() {
            Some(p) => assert!(cfg!(target_os = "macos") && p == PathBuf::from("/usr/bin/security")),
            None => assert!(!cfg!(target_os = "macos") || !std::path::Path::new("/usr/bin/security").is_file()),
        }
    }

    #[test]
    fn the_gh_command_quotes_its_path() {
        assert_eq!(gh_token_command(std::path::Path::new("/opt/homebrew/bin/gh")), "'/opt/homebrew/bin/gh' auth token");
        assert_eq!(gh_token_command(std::path::Path::new("/a b/it's/gh")), "'/a b/it'\\''s/gh' auth token");
    }
}
