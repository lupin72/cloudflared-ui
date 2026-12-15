use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    process::Command,
};

const MAX_ARCHIVE: u64 = 64 << 20;
const MAX_BINARY: u64 = 128 << 20;

fn hash(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn download(url: &str) -> Result<Vec<u8>> {
    let file = tempfile::NamedTempFile::new().map_err(|_| "storage")?;
    let mut url = url.to_owned();
    for _ in 0..=3 {
        let response = Command::new("/usr/bin/curl")
            .env_clear()
            .args([
                "-q",
                "--silent",
                "--fail",
                "--proto",
                "=https",
                "--max-time",
                "120",
                "--max-filesize",
                &MAX_ARCHIVE.to_string(),
                "--write-out",
                "%{http_code} %{redirect_url}",
                "--output",
            ])
            .arg(file.path())
            .arg(&url)
            .output()
            .map_err(|_| "network")?;
        if !response.status.success() {
            return Err("network");
        }
        let report = String::from_utf8(response.stdout).map_err(|_| "network")?;
        let (code, next) = report.split_once(' ').ok_or("network")?;
        match code {
            "200" => return fs::read(file.path()).map_err(|_| "storage"),
            "301" | "302" | "303" | "307" | "308"
                if next.starts_with("https://release-assets.githubusercontent.com/") =>
            {
                url = next.into()
            }
            _ => return Err("integrity"),
        }
    }
    Err("network")
}

// Decode exactly one ordinary file. No archive paths or modes reach the filesystem.
fn unpack(data: &[u8]) -> Result<Vec<u8>> {
    let mut gzip = flate2::bufread::GzDecoder::new(data);
    let mut archive = Vec::new();
    (&mut gzip)
        .take(MAX_BINARY + 65537)
        .read_to_end(&mut archive)
        .map_err(|_| "integrity")?;
    if archive.len() < 1536 || archive.len() % 512 != 0 || !gzip.into_inner().is_empty() {
        return Err("integrity");
    }
    let header = tar::Header::from_byte_slice(&archive[..512]);
    let size = header.size().map_err(|_| "integrity")?;
    let mut checked = header.clone();
    checked.set_cksum();
    if size == 0
        || size > MAX_BINARY
        || !header.entry_type().is_file()
        || header.path_bytes().as_ref() != b"cloudflared"
        || header.mode().unwrap_or_default() & 0o111 == 0
        || checked.cksum().ok() != header.cksum().ok()
    {
        return Err("integrity");
    }
    let end = 512 + size as usize;
    if archive.len() < end + 1024 || archive[end..].iter().any(|&b| b != 0) {
        return Err("integrity");
    }
    Ok(archive[512..end].to_vec())
}

impl Installer {
    pub(super) fn stage(&self, updates: &Updates, target: &str) -> Result<Build> {
        let bytes = (updates.fetch)().ok_or("network")?;
        let (tag, asset, body) = updates.release(&bytes).ok_or("integrity")?;
        if tag != target {
            return Err("changed");
        }
        let size = asset
            .size
            .filter(|n| (1..=MAX_ARCHIVE).contains(n))
            .ok_or("integrity")?;
        let prefix = format!("{}: ", asset.name);
        let body = body.ok_or("integrity")?;
        let mut lines = body
            .lines()
            .filter_map(|line| line.trim().strip_prefix(&prefix));
        let digest = lines.next().ok_or("integrity")?;
        if lines.next().is_some() || !valid_digest(digest) {
            return Err("integrity");
        }
        let data = (self.download)(&asset.browser_download_url)?;
        if data.len() as u64 != size || asset.digest != Some(format!("sha256:{}", hash(&data))) {
            return Err("integrity");
        }
        let binary = unpack(&data)?;
        if hash(&binary) != digest {
            return Err("integrity");
        }
        fs::create_dir_all(&self.dir).map_err(|_| "storage")?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700)).map_err(|_| "storage")?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| "storage")?;
        file.write_all(&binary).map_err(|_| "storage")?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|_| "storage")?;
        let path = file.into_temp_path();
        (self.verify)(&path, self.cpu, &tag)?;
        path.persist(self.dir.join(digest)).map_err(|_| "storage")?;
        Ok(Build {
            version: tag,
            digest: Some(digest.into()),
        })
    }

    pub(super) fn resolve(&self, bundle: &Bundle, build: &Build) -> Result<(PathBuf, String)> {
        let Some(digest) = &build.digest else {
            return bundle.verified();
        };
        if !valid_digest(digest) {
            return Err("integrity");
        }
        let path = self.dir.join(digest);
        if path.is_symlink()
            || !path.is_file()
            || fs::metadata(&path).map_err(|_| "storage")?.len() > MAX_BINARY
            || hash(&fs::read(&path).map_err(|_| "storage")?) != *digest
        {
            return Err("integrity");
        }
        (self.verify)(&path, self.cpu, &build.version)?;
        Ok((path, build.version.clone()))
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn verify(path: &Path, cpu: &str, tag: &str) -> Result<()> {
    let arch = match cpu {
        "amd64" => "x86_64",
        "arm64" => "arm64",
        _ => return Err("integrity"),
    };
    let output = Command::new("/usr/bin/lipo")
        .env_clear()
        .arg("-archs")
        .arg(path)
        .output()
        .map_err(|_| "integrity")?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != arch {
        return Err("integrity");
    }
    let requirement = r#"anchor apple generic and identifier "cloudflared" and certificate leaf[subject.OU] = "68WVV388M8""#;
    let signed = Command::new("/usr/bin/codesign")
        .env_clear()
        .args(["--verify", "--strict", &format!("-R={requirement}")])
        .arg(path)
        .output()
        .map_err(|_| "signature")?;
    if !signed.status.success() {
        return Err("signature");
    }
    let home = tempfile::tempdir().map_err(|_| "storage")?;
    let output = Command::new(path)
        .env_clear()
        .current_dir(home.path())
        .env("HOME", home.path())
        .arg("--version")
        .output()
        .map_err(|_| "startup")?;
    let line = String::from_utf8_lossy(&output.stdout);
    if !output.status.success()
        || line
            .strip_prefix("cloudflared version ")
            .and_then(|s| s.split_whitespace().next())
            != Some(tag)
    {
        return Err("startup");
    }
    Ok(())
}
