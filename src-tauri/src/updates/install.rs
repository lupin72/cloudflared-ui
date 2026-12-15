mod artifact;
use super::{version, Updates};
use crate::{
    cloudflared::{Bundle, VERSION},
    tunnels::{controls::switching, Store},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager, Runtime};

type Result<T> = std::result::Result<T, &'static str>;
type Download = dyn Fn(&str) -> Result<Vec<u8>> + Send + Sync;
pub(crate) struct Installer {
    dir: PathBuf,
    cpu: &'static str,
    busy: Mutex<()>,
    pub(crate) download: Box<Download>,
    pub(crate) verify: fn(&Path, &str, &str) -> Result<()>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Build {
    pub(super) version: String,
    digest: Option<String>,
}

impl Build {
    fn validate(&self) -> Result<()> {
        match &self.digest {
            None if self.version == VERSION.trim() => Ok(()),
            Some(hash) if version(&self.version).is_some() && artifact::valid_digest(hash) => {
                Ok(())
            }
            _ => Err("integrity"),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Selection {
    pub(super) active: Build,
    previous: Option<Build>,
}

impl Installer {
    pub(crate) fn native(dir: PathBuf, cpu: &'static str) -> Self {
        Self {
            dir: dir.join(format!("versions-{cpu}")),
            cpu,
            busy: Mutex::new(()),
            download: Box::new(artifact::download),
            verify: artifact::verify,
        }
    }

    pub(super) fn selection(&self) -> Result<Selection> {
        match fs::read(self.dir.join("active.json")) {
            Ok(bytes) => {
                let selection: Selection = serde_json::from_slice(&bytes).map_err(|_| "storage")?;
                // The active version is also used in the update cache filename.
                selection.active.validate()?;
                Ok(selection)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Selection {
                active: Build {
                    version: VERSION.trim().into(),
                    digest: None,
                },
                previous: None,
            }),
            _ => Err("storage"),
        }
    }

    fn save(&self, selection: &Selection) -> Result<()> {
        let file = tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| "storage")?;
        serde_json::to_writer(&file, selection).map_err(|_| "storage")?;
        file.persist(self.dir.join("active.json"))
            .map_err(|_| "storage")?;
        Ok(())
    }
}

pub(crate) fn verified(app: &AppHandle<impl Runtime>) -> Result<(PathBuf, String)> {
    let bundle = app.state::<Bundle>();
    match app.try_state::<Installer>() {
        Some(i) => i.resolve(&bundle, &i.selection()?.active),
        None => bundle.verified(),
    }
}

#[tauri::command]
pub(crate) async fn change_cloudflared<R: Runtime>(
    app: AppHandle<R>,
    confirmed: bool,
    interrupt: Vec<String>,
    target: String,
    rollback: bool,
) -> Result<()> {
    if !confirmed {
        return Err("cancelled");
    }
    tauri::async_runtime::spawn_blocking(move || {
        let store = app.state::<Store>();
        switching::check(&store, &interrupt)?;
        let installer = app.state::<Installer>();
        let _busy = installer.busy.try_lock().map_err(|_| "busy")?;
        let old = installer.selection()?;
        let bundle = app.state::<Bundle>();
        let active = if rollback {
            old.previous
                .filter(|b| b.version == target)
                .ok_or("changed")?
        } else {
            if version(&target) <= version(&old.active.version) {
                return Err("changed");
            }
            installer.stage(&app.state::<Updates>(), &target)?
        };
        let executable = installer.resolve(&bundle, &active)?;
        switching::activate(&app, &interrupt, executable, || {
            installer.save(&Selection {
                active,
                previous: Some(old.active),
            })
        })?;
        let _ = app.emit("cloudflared-changed", target);
        Ok(())
    })
    .await
    .map_err(|_| "failed")?
}

#[derive(Serialize)]
pub(crate) struct Plan {
    previous: Option<String>,
    running: Vec<switching::Running>,
}

#[tauri::command]
pub(crate) fn cloudflared_plan(
    store: tauri::State<'_, Store>,
    installer: tauri::State<'_, Installer>,
) -> Result<Plan> {
    Ok(Plan {
        previous: installer.selection()?.previous.map(|b| b.version),
        running: switching::running(store)?,
    })
}
