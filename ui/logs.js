(() => {
  const section = document.querySelector("#logs");
  const tunnel = section.querySelector("#log-tunnel");
  const level = section.querySelector("#log-level");
  const list = section.querySelector("ol");
  const empty = section.querySelector("p");
  const { invoke } = window.__TAURI__.core;
  const toggle = section.querySelector("#log-history");
  const actions = section.querySelector("#log-actions");
  const copy = section.querySelector("#log-copy");
  const save = section.querySelector("#log-export");
  const clear = section.querySelector("#log-clear");
  const cancel = section.querySelector("#log-cancel");
  const status = section.querySelector('[role="status"]');
  const messages = {
    it: {
      history: "Storico", heading: "Storico · 7 giorni · 256 KiB", live: "Tempo reale",
      copy: "Copia", export: "Esporta", clear: "Cancella tutto", cancel: "Annulla",
      confirm: "Conferma per tutti i tunnel", copied: "Log copiati.", cleared: "Storico cancellato.",
      exported: "Salvato in Download", failed: "Operazione non riuscita. Riprova.",
      storage: "Impossibile salvare tutti i log.", title: "Log in tempo reale", tunnels: "Tutti i tunnel", level: "Livello", all: "Tutti",
      info: "Informazione", warning: "Avviso", error: "Errore",
      empty: "Nessun evento da mostrare.", unavailable: "Log non disponibili."
    },
    en: {
      history: "History", heading: "History · 7 days · 256 KiB", live: "Live",
      copy: "Copy", export: "Export", clear: "Clear all", cancel: "Cancel",
      confirm: "Confirm for all tunnels", copied: "Logs copied.", cleared: "History cleared.",
      exported: "Saved in Downloads", failed: "Couldn’t complete the action. Try again.",
      storage: "Some logs could not be saved.", title: "Live logs", tunnels: "All tunnels", level: "Level", all: "All",
      info: "Info", warning: "Warning", error: "Error",
      empty: "No events to show.", unavailable: "Logs unavailable."
    }
  };
  const names = new Map();
  const lines = [];
  let unavailable = false;
  let labels;
  let history = [];
  let showingHistory = false;
  let confirming = false;
  let busy = false;
  let message = "";
  let filename = "";
  let readVersion = 0;
  let refreshTimer;
  let storageError = false;

  function register(id, name) {
    if (!names.has(id)) tunnel.add(new Option(id, id));
    names.set(id, name || id);
    if (name) Array.from(tunnel.options).find(option => option.value === id).text = name + " · " + id;
  }

  function matches(line) {
    return (!tunnel.value || tunnel.value === line.id) && (!level.value || level.value === line.level);
  }

  function append(line) {
    if (!matches(line)) return;
    const { id, stream, level: severity, text } = line;
    const row = document.createElement("li");
    row.dataset.level = severity;
    const tag = document.createElement("strong");
    tag.textContent = labels[severity];
    const code = document.createElement("code");
    code.textContent = text;
    const name = names.get(id);
    const identity = name === id ? id : name + " · " + id.slice(0, 8);
    row.title = id;
    if (line.timestamp != null) {
      row.append(new Date(line.timestamp * 1000).toLocaleString(document.documentElement.lang) + " · ");
    }
    row.append(tag, " · " + identity + " · " + stream, code);
    list.append(row);
    empty.hidden = true;
  }

  function controls() {
    toggle.textContent = showingHistory ? labels.live : labels.history;
    toggle.disabled = tunnel.disabled = level.disabled = busy;
    actions.hidden = !showingHistory;
    copy.textContent = labels.copy;
    save.textContent = labels.export;
    clear.textContent = confirming ? labels.confirm : labels.clear;
    cancel.textContent = labels.cancel;
    cancel.hidden = !confirming;
    copy.disabled = save.disabled = busy || confirming || !history.some(matches);
    clear.disabled = busy || (!history.length && !storageError && !lines.length);
    status.textContent = message ? labels[message] + (filename ? " · " + filename : "")
      : storageError ? labels.storage : "";
  }

  function render(follow = true) {
    const top = list.scrollTop;
    labels = messages[document.documentElement.lang] ?? messages.en;
    section.querySelector("h2").textContent = showingHistory ? labels.heading : labels.title;
    tunnel.options[0].text = labels.tunnels;
    level.labels[0].textContent = labels.level;
    for (const option of level.options) option.text = labels[option.value || "all"];
    empty.textContent = unavailable ? labels.unavailable : labels.empty;
    empty.hidden = false;
    list.replaceChildren();
    (showingHistory ? history : lines).forEach(append);
    list.scrollTop = follow ? list.scrollHeight : top;
    controls();
  }

  async function refresh() {
    const version = ++readVersion;
    try {
      const rows = await invoke("log_history");
      if (version !== readVersion) return;
      history = rows;
      for (const row of rows) if (!names.has(row.id)) register(row.id);
      if (showingHistory) render(list.scrollHeight - list.clientHeight - list.scrollTop < 4);
    } catch {
      if (version !== readVersion) return;
      history = [];
      storageError = true;
      render();
    }
  }

  function reset() {
    confirming = false;
    message = filename = "";
    render();
  }

  toggle.onclick = () => {
    showingHistory = !showingHistory;
    reset();
    if (showingHistory) refresh();
  };
  cancel.onclick = reset;
  async function run(action) {
    busy = true;
    confirming = false;
    message = filename = "";
    controls();
    try {
      if (action === "clear") {
        await invoke("clear_logs");
        ++readVersion;
        lines.length = history.length = 0;
        storageError = false;
        message = "cleared";
        await refresh();
      } else {
        filename = await invoke("share_logs", { destination: action, id: tunnel.value, level: level.value });
        message = action === "copy" ? "copied" : "exported";
      }
    } catch (error) {
      message = error === "empty" ? "empty" : "failed";
    } finally {
      busy = false;
      render();
    }
  }
  clear.onclick = () => {
    if (confirming) return run("clear");
    confirming = true;
    controls();
  };
  copy.onclick = () => run("copy");
  save.onclick = () => run("export");

  window.addEventListener("tunnel-listed", ({ detail }) => {
    const previous = names.get(detail.id);
    register(detail.id, detail.name);
    if (previous && previous !== detail.name) render(false);
  });
  window.addEventListener("language-changed", render);
  tunnel.addEventListener("change", reset);
  level.addEventListener("change", reset);
  render();
  refresh();
  setInterval(() => {
    const cutoff = Date.now() / 1000 - 7 * 86400;
    const start = lines.length;
    while (lines.length && lines[0].timestamp <= cutoff) lines.shift();
    if (!showingHistory && lines.length !== start) render();
    refresh();
  }, 60000);
  window.__TAURI__.event.listen("log-storage-error", () => {
    storageError = true;
    controls();
  });
  window.__TAURI__.event.listen("tunnel-log", ({ payload }) => {
    if (!names.has(payload.id)) register(payload.id);
    const follow = list.scrollHeight - list.clientHeight - list.scrollTop < 4;
    payload.timestamp = Math.floor(Date.now() / 1000);
    lines.push(payload);
    if (showingHistory) {
      if (lines.length > 500) lines.shift();
      refreshTimer ??= setTimeout(() => {
        refreshTimer = undefined;
        refresh();
      }, 300);
      return;
    }
    if (lines.length > 500) {
      const oldest = lines.shift();
      if (matches(oldest)) list.firstElementChild?.remove();
    }
    append(payload);
    empty.hidden = Boolean(list.childElementCount);
    if (follow) list.scrollTop = list.scrollHeight;
  }).catch(() => {
    unavailable = true;
    render();
  });
})();
