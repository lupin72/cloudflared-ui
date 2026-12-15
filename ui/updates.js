import { showRelease } from "./install.js";
const messages = {
  it: {
    checking: "Ricerca aggiornamenti…",
    current: "cloudflared è aggiornato.",
    available: "Versione disponibile",
    network: "GitHub non raggiungibile. Controlla la rete e riprova.",
    incompatible: "La release non è compatibile con questo Mac.",
    storage: "Impossibile salvare il controllo.",
    failed: "Impossibile verificare gli aggiornamenti.",
    last: "Ultimo controllo",
  },
  en: {
    checking: "Checking for updates…",
    current: "cloudflared is up to date.",
    available: "Version available",
    network: "GitHub is unreachable. Check your network and try again.",
    incompatible: "The release is incompatible with this Mac.",
    storage: "Couldn’t save the update check.",
    failed: "Couldn’t check for updates.",
    last: "Last checked",
  },
};

const button = document.querySelector("#check-update");
const result = document.querySelector("#update-result");
const last = document.querySelector("#last-check");
let check = { status: "checking" };

function render() {
  const locale = document.documentElement.lang;
  const text = messages[locale] ?? messages.en;
  showRelease(check.status === "available" ? check.latest : null);
  result.dataset.status = check.status;
  result.textContent = check.status === "available"
    ? `${text.available} ${check.latest}`
    : text[check.status] ?? text.failed;
  last.textContent = check.checkedAt == null ? "" :
    `${text.last} · ${new Date(check.checkedAt * 1000).toLocaleString(locale)}`;
}

async function refresh(manual) {
  button.disabled = true;
  check = { status: "checking" };
  render();
  try {
    check = await window.__TAURI__.core.invoke("check_cloudflared_update", { manual });
  } catch (error) {
    check = { status: error === "storage" ? "storage" : "failed" };
  }
  render();
  button.disabled = false;
}

button.addEventListener("click", () => refresh(true));
window.addEventListener("language-changed", render);
window.__TAURI__.event.listen("cloudflared-update", ({ payload }) => {
  check = payload;
  render();
}).finally(() => refresh(false));

window.__TAURI__.event.listen("cloudflared-changed", () => refresh(false));
