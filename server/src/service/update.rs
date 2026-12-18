//! Only local artifacts with an independently trusted digest are executable.
//! Hash the staged bytes, never reopen a caller-controlled source by name.
use super::{
    Service,
    files::{read_private, regular},
};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::{self, File, Permissions},
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Stdio,
    time::Duration,
};
use tempfile::{NamedTempFile, TempPath};
use tokio::{process::Command, time::timeout};

pub const COMPATIBILITY: &str = "lil-code service/1 profile/1 api/1";
const PRIOR: &str = "previous";
const HASH: &str = "previous.sha256";

struct Image {
    path: TempPath,
    digest: String,
}

impl Image {
    fn stage(root: &Path, source: &Path, expected: Option<&str>) -> Result<Self> {
        if let Some(hash) = expected {
            ensure!(
                hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "Expected a trusted 64-digit SHA-256 digest"
            );
        }
        let mut file = regular(source)?;
        let mut tmp = NamedTempFile::new_in(root)?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 16384];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            tmp.write_all(&buf[..n])?;
        }
        let mut digest = String::with_capacity(64);
        for byte in hash.finalize() {
            write!(digest, "{byte:02x}")?;
        }
        ensure!(
            expected.is_none_or(|s| s.eq_ignore_ascii_case(&digest)),
            "Artifact SHA-256 mismatch. Service unchanged"
        );
        tmp.as_file()
            .set_permissions(Permissions::from_mode(0o700))?;
        tmp.as_file().sync_all()?;
        Ok(Self {
            path: tmp.into_temp_path(),
            digest,
        })
    }

    async fn check(&self) -> Result<()> {
        let output = timeout(
            Duration::from_secs(8),
            Command::new(&self.path)
                .args(["service", "compatibility"])
                .env_clear()
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await??;
        ensure!(
            output.status.success() && output.stdout == format!("{COMPATIBILITY}\n").as_bytes(),
            "Incompatible service, profile or API version"
        );
        Ok(())
    }

    fn save(self, root: &Path) -> Result<()> {
        let mut hash = NamedTempFile::new_in(root)?;
        hash.write_all(self.digest.as_bytes())?;
        hash.as_file().sync_all()?;
        self.path.persist(root.join(PRIOR))?;
        hash.persist(root.join(HASH))?;
        File::open(root)?.sync_all()?;
        Ok(())
    }
}

impl Service {
    async fn start_image(&self) -> Result<()> {
        File::open(&self.paths.root)?.sync_all()?;
        // A failed candidate may have exhausted the restart budget. An
        // inactive unit may have been discarded and have nothing to reset.
        let _ = self.manage("reset-failed").await;
        self.start().await
    }

    fn prior(&self) -> Result<Image> {
        let root = &self.paths.root;
        let bytes = read_private(&root.join(HASH), 64).context("No verified previous version")?;
        Image::stage(root, &root.join(PRIOR), Some(std::str::from_utf8(&bytes)?))
    }

    pub fn forget_prior(&self) -> Result<()> {
        for name in [PRIOR, HASH] {
            if let Err(e) = fs::remove_file(self.paths.root.join(name))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
        }
        Ok(())
    }

    pub async fn replace(&self, upgrade: Option<(&Path, &str)>) -> Result<()> {
        let root = &self.paths.root;
        let binary = self.paths.binary();
        let candidate = if let Some((source, digest)) = upgrade {
            let image = Image::stage(root, source, Some(digest))?;
            image.check().await?;
            image
        } else {
            self.prior()?
        };
        let current = Image::stage(root, &binary, None)?;
        let state = self.state().await?;
        if upgrade.is_some() {
            ensure!(
                state.state == "active",
                "Start a healthy service before upgrading"
            );
            self.paths
                .healthy(Some(state.pid))
                .await
                .context("Current version is unhealthy")?;
        }
        self.stop().await?;
        // Before changing the executable, persist a fallback and its digest.
        // Keep the profile, unit and encrypted credential untouched.
        let switched = (|| -> Result<()> {
            current.save(root)?;
            candidate.path.persist(&binary)?;
            Ok(())
        })();
        if let Err(error) = switched {
            if state.state == "active" {
                self.start()
                    .await
                    .context("Could not restart the unchanged service")?;
            }
            return Err(error);
        }
        if self.start_image().await.is_err() {
            let state = self.state().await?;
            if state.state == "active" {
                self.stop().await?;
            } else if !state.stopped() {
                // Cancel systemd's automatic retry of a failed start.
                self.manage("stop").await?;
            }
            self.prior()?.path.persist(&binary)?;
            self.start_image().await.context(
                "Original executable restored. Check service diagnostics before retrying",
            )?;
            bail!("New service failed its startup check. Original executable restored and healthy")
        }
        Ok(())
    }
}
