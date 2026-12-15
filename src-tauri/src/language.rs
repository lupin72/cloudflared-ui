use objc2_foundation::NSLocale;
use serde::{Deserialize, Serialize};
use std::{fs, sync::Mutex};
use tauri::{
    menu::{Menu, MenuBuilder, MenuItem},
    AppHandle, Emitter, Manager, Wry,
};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    System,
    It,
    En,
}

#[derive(Clone, Copy, Serialize)]
pub struct Language {
    preference: Preference,
    pub(crate) locale: &'static str,
}

impl Language {
    fn resolve(preference: Preference) -> Self {
        let locale = match preference {
            Preference::System => {
                let preferred = NSLocale::preferredLanguages()
                    .firstObject()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                match preferred.split(['-', '_']).next() {
                    Some("it") => "it",
                    _ => "en",
                }
            }
            Preference::It => "it",
            Preference::En => "en",
        };
        Self { preference, locale }
    }

    fn labels(self) -> (&'static str, &'static str) {
        match self.locale {
            "it" => ("Apri Cloudflared UI", "Esci"),
            _ => ("Open Cloudflared UI", "Quit"),
        }
    }
}

struct LanguageState {
    current: Mutex<Language>,
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

pub fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let file = app.path().app_config_dir()?.join("language.json");
    let preference = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Preference::System);
    let language = Language::resolve(preference);
    let (open, quit) = language.labels();
    let open = MenuItem::with_id(app, "open", open, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    let menu = MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&quit)
        .build()?;
    app.manage(LanguageState {
        current: Mutex::new(language),
        open,
        quit,
    });
    Ok(menu)
}

#[tauri::command]
pub fn get_language(app: AppHandle) -> Language {
    *app.state::<LanguageState>().current.lock().unwrap()
}

#[tauri::command]
pub fn set_language(app: AppHandle, preference: Preference) -> tauri::Result<Language> {
    let language = Language::resolve(preference);
    let dir = app.path().app_config_dir()?;
    fs::create_dir_all(&dir)?;
    let temp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&temp, &preference)?;
    temp.persist(dir.join("language.json"))
        .map_err(|error| error.error)?;

    let state = app.state::<LanguageState>();
    let (open, quit) = language.labels();
    state.open.set_text(open)?;
    state.quit.set_text(quit)?;
    *state.current.lock().unwrap() = language;
    app.emit("language-changed", language)?;
    Ok(language)
}
