use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) const VERSION: &str = include_str!("../cloudflared/version");

pub(crate) fn cpu(arch: &str) -> Result<&'static str, &'static str> {
    match arch {
        "x86_64" => Ok("amd64"),
        "aarch64" => Ok("arm64"),
        _ => Err("unsupported"),
    }
}

pub(crate) struct Bundle {
    resources: PathBuf,
    arch: &'static str,
    probe: fn(&Path) -> Result<String, &'static str>,
}

#[tauri::command]
pub(crate) async fn cloudflared_version(
    bundle: tauri::State<'_, Bundle>,
) -> Result<String, &'static str> {
    let cpu = cpu(bundle.arch)?;
    let path = bundle.resources.join("cloudflared").join(cpu);
    let probe = bundle.probe;
    let output = tauri::async_runtime::spawn_blocking(move || probe(&path))
        .await
        .map_err(|_| "failed")??;
    let version = output
        .strip_prefix("cloudflared version ")
        .and_then(|line| line.split_whitespace().next())
        .ok_or("failed")?;
    if version != VERSION.trim() {
        return Err("unexpected");
    }
    Ok(version.to_owned())
}

#[cfg(test)]
mod tests;

impl Bundle {
    pub(crate) fn native(resources: PathBuf) -> Self {
        Self {
            resources,
            arch: std::env::consts::ARCH,
            probe: probe_version,
        }
    }
}

fn probe_version(path: &Path) -> Result<String, &'static str> {
    if !path.is_absolute() || !path.is_file() {
        return Err("missing");
    }
    let expected = match path.file_name().and_then(|name| name.to_str()) {
        Some("amd64") => include_str!("../cloudflared/amd64.sha256"),
        Some("arm64") => include_str!("../cloudflared/arm64.sha256"),
        _ => return Err("unsupported"),
    };
    let mut file = std::fs::File::open(path).map_err(|_| "failed")?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|_| "failed")?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let mut actual = String::new();
    for byte in hash.finalize() {
        use std::fmt::Write;
        write!(actual, "{byte:02x}").unwrap();
    }
    if path.is_symlink() || actual != expected.trim() {
        return Err("integrity");
    }
    let output = std::process::Command::new(path)
        .env_clear()
        .arg("--version")
        .output()
        .map_err(|_| "failed")?;
    if !output.status.success() {
        return Err("failed");
    }
    String::from_utf8(output.stdout).map_err(|_| "failed")
}
