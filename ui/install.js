const { invoke } = window.__TAURI__.core;
const messages = {
  it: {
    install: "Installa", restore: "Ripristina", cancel: "Annulla",
    question: "Installare", rollback: "Ripristinare",
    interrupt: "Questi tunnel verranno interrotti e riavviati",
    idle: "Nessun tunnel da interrompere.",
    restart: "Conferma e riavvia i tunnel",
    working: "Verifica e cambio di versione in corso…",
    done: "Versione attivata.", network: "Download non riuscito. Controlla la rete.",
    consent: "I tunnel attivi sono cambiati. Controlla l’elenco e conferma di nuovo.",
    changed: "Versione cambiata. Verifica gli aggiornamenti e riprova.",
    signature: "Firma Cloudflare non valida.",
    integrity: "Origine, integrità o architettura non valida.",
    startup: "Avvio fallito. La versione precedente resta attiva.",
    recovery: "Riavvio non riuscito. Verifica lo stato dei tunnel.",
    storage: "Impossibile leggere o salvare la versione.",
    failed: "Impossibile cambiare versione."
  },
  en: {
    install: "Install", restore: "Restore", cancel: "Cancel",
    question: "Install", rollback: "Restore",
    interrupt: "These tunnels will be interrupted and restarted",
    idle: "No tunnels will be interrupted.",
    restart: "Confirm and restart tunnels",
    working: "Verifying and switching versions…",
    done: "Version activated.", network: "Download failed. Check your network.",
    consent: "Active tunnels changed. Review the list and confirm again.",
    changed: "Version changed. Check for updates and try again.",
    signature: "Invalid Cloudflare signature.",
    integrity: "Invalid source, integrity check or architecture.",
    startup: "Startup failed. The previous version remains active.",
    recovery: "Restart failed. Check tunnel status.",
    storage: "Unable to read or save the version.",
    failed: "Couldn’t switch versions."
  }
};
const install = document.querySelector("#install-update");
const restore = document.querySelector("#restore-update");
const result = document.querySelector("#install-result");
const dialog = document.querySelector("#confirm-update");
const cancel = document.querySelector("#cancel-update");
const apply = document.querySelector("#apply-update");
let latest, previous, pending, status;

export function showRelease(tag) {
  latest = tag;
  render();
}

function render() {
  const text = messages[document.documentElement.lang] ?? messages.en;
  install.hidden = !latest;
  restore.hidden = !previous;
  install.disabled = restore.disabled = status === "working";
  install.textContent = latest ? `${text.install} ${latest}` : "";
  restore.textContent = previous ? `${text.restore} ${previous}` : "";
  result.textContent = status ? text[status] ?? text.failed : "";
  if (!pending) return;
  const { target, rollback, running } = pending;
  dialog.querySelector("h3").textContent =
    `${rollback ? text.rollback : text.question} cloudflared ${target}?`;
  dialog.querySelector("p").textContent = running.length ? text.interrupt : text.idle;
  dialog.querySelector("ul").replaceChildren(...running.map(({ name, version }) => {
    const item = document.createElement("li");
    item.textContent = version ? `${name} · ${version}` : name;
    return item;
  }));
  cancel.textContent = text.cancel;
  apply.textContent = running.length ? text.restart : rollback ? text.restore : text.install;
}

async function confirmChange(rollback) {
  try {
    const { running, previous: saved } = await invoke("cloudflared_plan");
    const target = rollback ? saved : latest;
    if (!target || (rollback && saved !== previous)) throw "changed";
    pending = { running, target, rollback };
    render();
    dialog.showModal();
  } catch (error) {
    status = error;
    render();
  }
}

async function loadPrevious() {
  try {
    previous = (await invoke("cloudflared_plan")).previous;
  } catch {
    status = "storage";
  }
  render();
}

apply.addEventListener("click", async () => {
  const { target, rollback, running } = pending;
  dialog.close();
  status = "working";
  render();
  try {
    await invoke("change_cloudflared", {
      target, rollback, confirmed: true, interrupt: running.map(t => t.id)
    });
    status = "done";
  } catch (error) {
    status = error;
  }
  await loadPrevious();
});
cancel.addEventListener("click", () => dialog.close());
dialog.addEventListener("close", () => { pending = null; });
install.addEventListener("click", () => confirmChange(false));
restore.addEventListener("click", () => confirmChange(true));
window.addEventListener("language-changed", render);
loadPrevious();
