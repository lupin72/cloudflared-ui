(() => {
  const { invoke } = window.__TAURI__.core;
  const section = document.querySelector("#tunnels");
  const form = section.querySelector("form");
  const name = form.querySelector("#tunnel-name");
  const token = form.querySelector("#tunnel-token");
  const toggle = form.querySelector("button[type=button]");
  const submit = form.querySelector("button[type=submit]");
  const startNow = form.querySelector("#start-now");
  const cancel = form.querySelector(".cancel");
  const dialog = section.querySelector("dialog");
  const confirm = dialog.querySelector(".confirm");
  let editing = null;
  let removing = null;
  const rows = new Map();
  const messages = {
    it: {
      edit: "Modifica", save: "Salva modifiche", cancel: "Annulla", remove: "Rimuovi",
      replacement: "Nuovo token o comando (facoltativo). La sostituzione riavvia il tunnel se attivo.",
      wrongTunnel: "Il token appartiene a un altro tunnel.",
      confirm: "Rimuovi dal Mac", removed: "Tunnel rimosso dal Mac.",
      warning: "Il tunnel verrà fermato e i dati locali e il token saranno eliminati. Il tunnel resterà su Cloudflare.",
      startNow: "Avvia subito", start: "Avvia", stop: "Ferma", stopped: "Fermo",
      starting: "In avvio", checking: "In verifica", connected: "Connesso", reconnecting: "In riconnessione",
      error: "Errore di avvio o connessione", unknown: "Stato non disponibile",
      title: "Tunnel", name: "Nome", token: "Token o comando di installazione Cloudflare",
      show: "Mostra", hide: "Nascondi", add: "Aggiungi tunnel", saved: "Tunnel salvato.",
      invalidName: "Inserisci un nome.", invalidToken: "Controlla il token o il comando.",
      duplicate: "Questo tunnel è già presente.", keychain: "Impossibile accedere al Portachiavi.",
      storage: "Impossibile accedere ai dati dei tunnel.",
      cleanup: "Salvataggio fallito. Verifica la voce nel Portachiavi."
    },
    en: {
      edit: "Edit", save: "Save changes", cancel: "Cancel", remove: "Remove",
      replacement: "New token or command (optional). Replacing it restarts the tunnel if active.",
      wrongTunnel: "This token belongs to another tunnel.",
      confirm: "Remove from Mac", removed: "Tunnel removed from this Mac.",
      warning: "This stops the tunnel and deletes its local settings and token. The tunnel stays on Cloudflare.",
      startNow: "Start now", start: "Start", stop: "Stop", stopped: "Stopped",
      starting: "Starting", checking: "Checking connection", connected: "Connected", reconnecting: "Reconnecting",
      error: "Start or connection failed", unknown: "Status unavailable",
      title: "Tunnels", name: "Name", token: "Token or Cloudflare installation command",
      show: "Show", hide: "Hide", add: "Add tunnel", saved: "Tunnel saved.",
      invalidName: "Enter a name.", invalidToken: "Check the token or command.",
      duplicate: "This tunnel already exists.", keychain: "Could not access Keychain.",
      storage: "Could not access tunnel data.",
      cleanup: "Save failed. Check the Keychain entry."
    }
  };
  let status = "";
  let timer;

  function translate() {
    const text = document.documentElement.lang.startsWith("it") ? messages.it : messages.en;
    section.querySelector("h2").textContent = text.title;
    name.labels[0].textContent = text.name;
    token.labels[0].textContent = editing ? text.replacement : text.token;
    toggle.textContent = token.type === "password" ? text.show : text.hide;
    submit.textContent = editing ? text.save : text.add;
    cancel.textContent = dialog.querySelector(".cancel").textContent = text.cancel;
    confirm.textContent = text.confirm;
    dialog.querySelector("p").textContent = text.warning;
    startNow.labels[0].textContent = text.startNow;
    rows.forEach(row => render(row, text));
    form.querySelector("[role=status]").textContent = status ? text[status] : "";
  }
  new MutationObserver(translate).observe(document.documentElement, { attributeFilter: ["lang"] });
  window.addEventListener("language-changed", translate);
  translate();

  function mask() {
    clearTimeout(timer);
    token.type = "password";
    translate();
  }
  toggle.addEventListener("click", () => {
    if (token.type === "text") return mask();
    token.type = "text";
    translate();
    timer = setTimeout(mask, 10000);
  });
  window.addEventListener("blur", mask);
  document.addEventListener("visibilitychange", mask);

  function render(row, text = messages[document.documentElement.lang] ?? messages.en) {
    const { state, seconds } = row;
    const duration = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
      .map(value => String(value).padStart(2, "0")).join(":");
    row.label.textContent = text[state] + (state === "connected" ? " · " + duration : "");
    row.label.dataset.state = state;
    row.active = ["starting", "connected", "reconnecting", "checking"].includes(state);
    row.button.textContent = row.active ? text.stop : text.start;
    row.edit.textContent = text.edit;
    row.remove.textContent = text.remove;
    row.edit.disabled = row.remove.disabled = row.pending || !!editing || submit.disabled;
    row.button.disabled = row.pending || state === "unknown";
  }

  let revision = 0;
  async function refresh() {
    const request = ++revision;
    try {
      const states = await invoke("tunnel_status");
      if (request !== revision) return;
      for (const { id, state, seconds } of states) {
        const row = rows.get(id);
        if (row) render(Object.assign(row, { state, seconds }));
      }
    } catch {
      if (request === revision) rows.forEach(row => render(Object.assign(row, { state: "unknown" })));
    }
  }

  async function control(id) {
    const row = rows.get(id);
    row.pending = true;
    render(row);
    try {
      await invoke(row.active ? "stop_tunnel" : "start_tunnel", { id });
    } catch (error) {
      if (error === "storage") {
        status = "storage";
        translate();
      }
    } finally {
      row.pending = false;
      await refresh();
    }
  }

  window.__TAURI__.event.listen("tunnel-state", refresh).catch(() => {});
  window.addEventListener("focus", refresh);
  setInterval(() => { if (rows.size && !document.hidden) refresh(); }, 1000);

  function editTunnel(tunnel) {
    editing = tunnel;
    form.reset();
    token.required = !editing;
    startNow.parentElement.hidden = !!editing;
    cancel.hidden = !editing;
    status = "";
    mask();
    if (editing) {
      name.value = editing.name;
      name.focus();
    }
  }

  cancel.addEventListener("click", () => editTunnel(null));
  dialog.querySelector(".cancel").addEventListener("click", () => dialog.close());
  confirm.addEventListener("click", async () => {
    const id = removing;
    dialog.close();
    submit.disabled = true;
    translate();
    try {
      await invoke("remove_tunnel", { id });
      rows.get(id).element.remove();
      rows.delete(id);
      status = "removed";
    } catch (error) {
      status = Object.hasOwn(messages.en, error) ? error : "storage";
    } finally {
      submit.disabled = false;
      translate();
      refresh();
    }
  });

  function appendTunnel(tunnel) {
    const row = document.createElement("li");
    const identity = document.createElement("div");
    const title = document.createTextNode(tunnel.name);
    identity.append(title);
    const id = document.createElement("small");
    id.textContent = tunnel.id;
    identity.append(id);
    const label = document.createElement("span");
    const button = document.createElement("button");
    button.type = "button";
    button.addEventListener("click", () => control(tunnel.id));
    const edit = document.createElement("button");
    const remove = document.createElement("button");
    edit.className = "edit";
    remove.className = "remove";
    edit.addEventListener("click", () => editTunnel(tunnel));
    remove.addEventListener("click", () => {
      removing = tunnel.id;
      dialog.querySelector("strong").textContent = tunnel.name + " · " + tunnel.id;
      dialog.showModal();
    });
    row.append(identity, label, button, edit, remove);
    const item = { element: row, title, edit, remove, label, button, state: "stopped", seconds: 0 };
    rows.set(tunnel.id, item);
    window.dispatchEvent(new CustomEvent("tunnel-listed", { detail: tunnel }));
    render(item);
    section.querySelector("ul").append(row);
  }

  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (submit.disabled) return;
    status = "";
    mask();
    const start = !editing && startNow.checked;
    startNow.disabled = toggle.disabled = true;
    cancel.disabled = submit.disabled = name.disabled = token.disabled = true;
    translate();
    try {
      const input = { name: name.value, token: token.value };
      const tunnel = editing
        ? await invoke("edit_tunnel", { ...input, id: editing.id })
        : await invoke("add_tunnel", input);
      if (editing) {
        editing.name = tunnel.name;
        rows.get(tunnel.id).title.data = tunnel.name;
        refresh();
      } else {
        appendTunnel(tunnel);
      }
      editTunnel(null);
      status = "saved";
      if (start) await control(tunnel.id);
    } catch (error) {
      status = Object.hasOwn(messages.en, error) ? error : "storage";
    } finally {
      startNow.disabled = toggle.disabled = false;
      cancel.disabled = submit.disabled = name.disabled = token.disabled = false;
      translate();
    }
  });

  invoke("list_tunnels").then(tunnels => {
    submit.disabled = false;
    tunnels.forEach(appendTunnel);
    refresh();
  }).catch(() => {
    status = "storage";
    translate();
  });
})();
