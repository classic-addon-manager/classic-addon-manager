//! Self-update: the failure report and, in `checksum`, download verification, shared by the platform updaters that
//! replace the running installation (`windows`: the exe, `appimage`: a Linux AppImage). Other platforms update
//! manually.
#[cfg(target_os = "linux")]
mod appimage;
#[cfg(any(windows, target_os = "linux"))]
mod checksum;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use appimage as platform;
#[cfg(windows)]
use windows as platform;

use std::fs;
use std::path::Path;
#[cfg(any(windows, target_os = "linux"))]
use std::path::PathBuf;

use anyhow::Result;

use super::paths::Paths;

pub use platform::self_update_supported;

#[derive(Clone, Copy, Debug)]
pub enum Progress {
    Downloading { received: u64, total: Option<u64> },
    Verifying,
}

/// The caller owns the verified file throughout the countdown. Dropping it cancels installation.
pub struct PreparedUpdate {
    #[cfg(any(windows, target_os = "linux"))]
    target_path: PathBuf,
    #[cfg(any(windows, target_os = "linux"))]
    source_path: PathBuf,
    #[cfg(any(windows, target_os = "linux"))]
    staging_dir: tempfile::TempDir,
}

/// Download to a private directory on the right filesystem and verify before allowing a restart.
#[cfg(any(windows, target_os = "linux"))]
pub fn prepare_update(url: &str, checksum: &str, mut progress: impl FnMut(Progress)) -> Result<PreparedUpdate> {
    use anyhow::Context;
    let checksum = checksum.trim();
    if !matches!(hex::decode(checksum), Ok(bytes) if bytes.len() == 32) {
        progress(Progress::Verifying);
        anyhow::bail!("No valid SHA-256 checksum was published for this update.");
    }
    let update = platform::stage()?;
    crate::download::download_file(url, &update.source_path, &mut |received, total| {
        progress(Progress::Downloading { received, total });
    })
    .context("error downloading update")?;
    progress(Progress::Verifying);
    checksum::verify_update_checksum(&update.source_path, checksum)?;
    #[cfg(target_os = "linux")]
    appimage::prepare_image(&update)?;
    Ok(update)
}

impl PreparedUpdate {
    /// Start the helper only once the countdown finishes. It takes ownership of the staging directory.
    pub fn install(self, paths: &Paths) -> Result<()> {
        platform::start_update_helper(paths, &self)?;
        log::info!("Update helper started, exiting application.");
        crate::logger::sync();
        std::process::exit(0);
    }
}

#[cfg(not(windows))]
pub const ERR_SELF_UPDATE_UNSUPPORTED: &str =
    "automatic updates require Windows or a Linux AppImage, please update this installation manually";

const UPDATE_FAILURE_FILE_NAME: &str = "update-failed.txt";

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use std::path::PathBuf;

    use anyhow::{Result, anyhow};

    use super::{ERR_SELF_UPDATE_UNSUPPORTED, Paths, UPDATE_FAILURE_FILE_NAME};

    pub fn self_update_supported() -> bool {
        false
    }

    pub(super) fn start_update_helper(_paths: &Paths, _update: &super::PreparedUpdate) -> Result<()> {
        Err(anyhow!(ERR_SELF_UPDATE_UNSUPPORTED))
    }

    pub(super) fn failure_path(_paths: &Paths) -> Result<PathBuf> {
        Ok(std::env::temp_dir().join("ClassicAddonManager").join(UPDATE_FAILURE_FILE_NAME))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn prepare_update(_url: &str, _checksum: &str, _progress: impl FnMut(Progress)) -> Result<PreparedUpdate> {
    anyhow::bail!(ERR_SELF_UPDATE_UNSUPPORTED)
}

/// Returns the report left behind by a failed update, if any, and removes it so it is shown once.
pub fn consume_update_failure(paths: &Paths) -> Result<String> {
    consume_update_failure_at(&platform::failure_path(paths)?)
}

fn consume_update_failure_at(path: &Path) -> Result<String> {
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e.into()),
    };
    if let Err(e) = fs::remove_file(path) {
        log::error!("Error removing update failure report: {e:#}");
    }
    Ok(String::from_utf8_lossy(&data).trim().to_string())
}

#[cfg(test)]
fn test_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("cam-upd-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_report_is_consumed_once() {
        let d = test_dir("fail");
        let f = d.join("update-failed.txt");
        assert_eq!(consume_update_failure_at(&f).unwrap(), "");
        fs::write(&f, "  broke\n").unwrap();
        assert_eq!(consume_update_failure_at(&f).unwrap(), "broke");
        assert!(!f.exists());
        fs::remove_dir_all(d).unwrap();
    }
}
