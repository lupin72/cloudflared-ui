const { invoke } = window.__TAURI__.core;

const messages = {
  it: {
    active: "App attiva",
    checkUpdate: "Verifica aggiornamenti",
    preferences: "Preferenze",
    language: "Lingua",
    system: "Come macOS",
    hint: "Se chiudi questa finestra, l’app rimane attiva. Usa la nuvola nella barra dei menu per riaprirla o uscire.",
    error: "Impossibile aggiornare la lingua. Riprova.",
  },
  en: {
    active: "App running",
    checkUpdate: "Check for updates",
    preferences: "Preferences",
    language: "Language",
    system: "System default",
    hint: "Closing this window keeps the app running. Use the cloud in the menu bar to reopen it or quit.",
    error: "Couldn’t update the language. Try again.",
  },
};

const select = document.querySelector("#language");
const alert = document.querySelector('.settings [role="alert"]');
let current;

function render({ locale, preference }) {
  current = preference;
  document.documentElement.lang = locale;
  select.value = preference;
  for (const element of document.querySelectorAll("[data-i18n]")) {
    const text = messages[locale][element.dataset.i18n];
    if (typeof text === "string") element.textContent = text;
  }
  window.dispatchEvent(new CustomEvent("language-changed", { detail: { locale, preference } }));
}

async function update(preference) {
  select.disabled = true;
  alert.hidden = true;
  try {
    render(await (preference ? invoke("set_language", { preference }) : invoke("get_language")));
  } catch {
    select.value = current ?? "system";
    alert.textContent = messages[document.documentElement.lang].error;
    alert.hidden = false;
  } finally {
    select.disabled = false;
  }
}

select.addEventListener("change", () => update(select.value));
update();
