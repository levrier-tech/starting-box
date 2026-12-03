//! Downloading a file of a release, and taking it only if it is the one
//! expected.

use std::path::Path;

use crate::machine::Machine;

/// Downloads `url` to `to`. The file stays there only if its SHA-256 is
/// `sha256`: anything else is removed, and is an error.
pub fn verified(machine: &dyn Machine, url: &str, sha256: &str, to: &Path) -> Result<(), String> {
    let downloaded = machine
        .run(
            "curl",
            &[
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                // A release is served over https, wherever it redirects.
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--output",
                &to.to_string_lossy(),
                url,
            ],
        )?
        .success()
        .map_err(|reason| format!("cannot download {url}: {reason}"));
    let verified = downloaded.and_then(|_| {
        let found = checksum(machine, to)?;
        if found == sha256 {
            Ok(())
        } else {
            Err(format!(
                "{url} is not the file expected: its checksum is {found}, not {sha256}. \
                 Nothing was installed."
            ))
        }
    });
    if verified.is_err() {
        machine.remove(to)?;
    }
    verified
}

/// The SHA-256 of a file, as `sha256sum` prints it.
pub fn checksum(machine: &dyn Machine, path: &Path) -> Result<String, String> {
    let printed = machine
        .run("sha256sum", &[&path.to_string_lossy()])?
        .success()
        .map_err(|reason| format!("cannot read the checksum of {}: {reason}", path.display()))?;
    printed
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| format!("sha256sum printed nothing for {}", path.display()))
}
