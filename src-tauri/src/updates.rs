pub(crate) mod install;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{Emitter, Manager};

const WEEK: u64 = 7 * 24 * 60 * 60;

#[cfg(test)]
mod tests;

pub(crate) struct Updates {
    last: Mutex<Option<(String, Check)>>,
    dir: PathBuf,
    cpu: &'static str,
    installed: &'static str,
    now: Box<dyn Fn() -> u64 + Send + Sync>,
    fetch: Box<dyn Fn() -> Option<Vec<u8>> + Send + Sync>,
}

impl Updates {
    pub(crate) fn new(
        dir: PathBuf,
        cpu: &'static str,
        installed: &'static str,
        now: impl Fn() -> u64 + Send + Sync + 'static,
        fetch: impl Fn() -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            last: Mutex::new(None),
            dir,
            cpu,
            installed,
            now: Box::new(now),
            fetch: Box::new(fetch),
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: Option<u64>,
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Check {
    checked_at: u64,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "status", rename_all = "camelCase")]
enum Outcome {
    Available { latest: String },
    Current,
    Incompatible,
    Network,
}

fn version(tag: &str) -> Option<[u32; 3]> {
    let parts: Vec<_> = tag
        .split('.')
        .map(|v| v.parse().ok())
        .collect::<Option<_>>()?;
    let [year, month, patch]: [u32; 3] = parts.try_into().ok()?;
    (matches!(year, 1000..=9999)
        && matches!(month, 1..=12)
        && format!("{year}.{month}.{patch}") == tag)
        .then_some([year, month, patch])
}

impl Updates {
    fn release(&self, bytes: &[u8]) -> Option<(String, Asset, Option<String>)> {
        let release: Release = serde_json::from_slice(bytes).ok()?;
        let tag = release.tag_name;
        version(&tag)?;
        let name = format!("cloudflared-darwin-{}.tgz", self.cpu);
        let mut matches = release
            .assets
            .into_iter()
            .filter(|asset| asset.name == name);
        let asset = matches.next()?;
        if release.draft
            || release.prerelease
            || matches.next().is_some()
            || asset.browser_download_url
                != format!(
                    "https://github.com/cloudflare/cloudflared/releases/download/{tag}/{name}"
                )
        {
            return None;
        }
        Some((tag, asset, release.body))
    }

    fn evaluate(&self, bytes: &[u8], installed: &str) -> Option<Outcome> {
        let (tag, _, _) = self.release(bytes)?;
        Some(if version(&tag)? > version(installed)? {
            Outcome::Available { latest: tag }
        } else {
            Outcome::Current
        })
    }

    fn check<R: tauri::Runtime>(
        &self,
        manual: bool,
        app: &tauri::AppHandle<R>,
    ) -> Result<Check, &'static str> {
        let mut last = self.last.lock().map_err(|_| "failed")?;
        let now = (self.now)();
        let installed = match app.try_state::<install::Installer>() {
            Some(installer) => installer.selection()?.active.version,
            None => self.installed.into(),
        };
        let file = self
            .dir
            .join(format!("update-{}-{installed}.json", self.cpu));
        if last.as_ref().map(|(tag, _)| tag) != Some(&installed) {
            *last = fs::read(&file)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .map(|check| (installed.clone(), check));
        }
        if let Some((_, check)) = last.as_ref() {
            if !manual
                && now
                    .checked_sub(check.checked_at)
                    .is_some_and(|age| age < WEEK)
            {
                return Ok(check.clone());
            }
        }
        let outcome = match (self.fetch)() {
            None => Outcome::Network,
            Some(bytes) => self
                .evaluate(&bytes, &installed)
                .unwrap_or(Outcome::Incompatible),
        };
        let check = Check {
            checked_at: now,
            outcome,
        };
        *last = Some((installed, check.clone()));
        let dir = file.parent().ok_or("storage")?;
        fs::create_dir_all(dir).map_err(|_| "storage")?;
        let temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "storage")?;
        serde_json::to_writer(&temp, &check).map_err(|_| "storage")?;
        temp.persist(&file).map_err(|_| "storage")?;
        let _ = app.emit("cloudflared-update", &check);
        Ok(check)
    }
}

#[tauri::command]
pub(crate) async fn check_cloudflared_update<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    manual: bool,
) -> Result<Check, &'static str> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Updates>().check(manual, &app))
        .await
        .map_err(|_| "failed")?
}

pub(crate) fn github() -> Option<Vec<u8>> {
    // macOS ships curl. Ignore user configuration and never follow redirects.
    let output = std::process::Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--silent",
            "--fail",
            "--max-time",
            "15",
            "--max-filesize",
            "2097152",
            "--user-agent",
            "Cloudflared-UI",
            "--header",
            "Accept: application/vnd.github+json",
            "https://api.github.com/repos/cloudflare/cloudflared/releases/latest",
        ])
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

pub(crate) fn start(app: &tauri::AppHandle, fetch: fn() -> Option<Vec<u8>>) -> tauri::Result<()> {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let cpu = crate::cloudflared::cpu(std::env::consts::ARCH).unwrap_or("unsupported");
    app.manage(install::Installer::native(app.path().app_data_dir()?, cpu));
    app.manage(Updates::new(
        app.path().app_data_dir()?,
        cpu,
        crate::cloudflared::VERSION.trim(),
        || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        },
        fetch,
    ));
    let handle = app.clone();
    std::thread::Builder::new()
        .name("cloudflared-updates".into())
        .spawn(move || loop {
            let _ = handle.state::<Updates>().check(false, &handle);
            // Re-evaluate the wall clock after sleep and clock changes.
            std::thread::sleep(Duration::from_secs(60));
        })?;
    Ok(())
}
