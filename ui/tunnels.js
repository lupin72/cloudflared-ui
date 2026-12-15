(() => {
  const { invoke } = window.__TAURI__.core;
  const section = document.querySelector("#tunnels");
  const form = section.querySelector("form");
  const name = form.querySelector("#tunnel-name");
  const token = form.querySelector("#tunnel-token");
  const toggle = form.querySelector("button[type=button]");
  const submit = form.querySelector("button[type=submit]");
  const startNow = form.querySelector("#start-now");
  const autoStart = form.querySelector("#auto-start");
  const rows = new Map();
  const external = section.querySelector("#external");
  const externalList = external.querySelector("#external-list");
  let processes = [];
  const messages = {
    it: {
      externalTitle: "Processi esterni (sola lettura)", unidentified: "Tunnel non identificato",
      external: "Tunnel già avviato da un’altra sessione.",
      login: "Avvio al login non attivo. Verifica Cloudflared UI in Impostazioni di Sistema → Generali → Elementi login.",
      automatic: "Avvio automatico", startNow: "Avvia subito", start: "Avvia", stop: "Ferma", stopped: "Fermo",
      starting: "In avvio", checking: "In verifica", connected: "Connesso", reconnecting: "In riconnessione",
      retrying: "Nuovo tentativo tra", rejected: "Token rifiutato. Sostituiscilo per riprovare.",
      error: "Errore di avvio o connessione", unknown: "Stato non disponibile",
      title: "Tunnel", name: "Nome", token: "Token o comando di installazione Cloudflare",
      show: "Mostra", hide: "Nascondi", add: "Aggiungi tunnel", saved: "Tunnel salvato.",
      invalidName: "Inserisci un nome.", invalidToken: "Controlla il token o il comando.",
      duplicate: "Questo tunnel è già presente.", keychain: "Impossibile salvare nel Portachiavi.",
      storage: "Impossibile accedere ai dati dei tunnel.",
      cleanup: "Salvataggio fallito. Verifica la voce nel Portachiavi."
    },
    en: {
      externalTitle: "External processes (read-only)", unidentified: "Unidentified tunnel",
      external: "Tunnel already started by another session.",
      login: "Launch at login is off. Check Cloudflared UI in System Settings → General → Login Items.",
      automatic: "Auto-start", startNow: "Start now", start: "Start", stop: "Stop", stopped: "Stopped",
      starting: "Starting", checking: "Checking connection", connected: "Connected", reconnecting: "Reconnecting",
      retrying: "Retrying in", rejected: "Token rejected. Replace it to retry.",
      error: "Start or connection failed", unknown: "Status unavailable",
      title: "Tunnels", name: "Name", token: "Token or Cloudflare installation command",
      show: "Show", hide: "Hide", add: "Add tunnel", saved: "Tunnel saved.",
      invalidName: "Enter a name.", invalidToken: "Check the token or command.",
      duplicate: "This tunnel already exists.", keychain: "Could not save to Keychain.",
      storage: "Could not access tunnel data.",
      cleanup: "Save failed. Check the Keychain entry."
    }
  };
  const warning = section.querySelector("#login-warning");
  async function checkLogin() {
    warning.hidden = await invoke("login_enabled").catch(() => false);
  }
  window.addEventListener("focus", checkLogin);
  checkLogin();
  let status = "";
  let timer;

  function translate() {
    const text = document.documentElement.lang.startsWith("it") ? messages.it : messages.en;
    warning.textContent = text.login;
    section.querySelector("h2").textContent = text.title;
    name.labels[0].textContent = text.name;
    token.labels[0].textContent = text.token;
    toggle.textContent = token.type === "password" ? text.show : text.hide;
    submit.textContent = text.add;
    autoStart.labels[0].textContent = text.automatic;
    startNow.labels[0].textContent = text.startNow;
    renderExternal(text);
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

  function renderExternal(text = messages[document.documentElement.lang] ?? messages.en) {
    external.hidden = processes.length === 0;
    external.querySelector("h3").textContent = text.externalTitle;
    externalList.replaceChildren(...processes.map(({ pid, id }) => {
      const item = document.createElement("li");
      item.textContent = (rows.get(id)?.name ?? id ?? text.unidentified) + " · PID " + pid;
      return item;
    }));
  }

  function render(row, text = messages[document.documentElement.lang] ?? messages.en) {
    const { state, seconds } = row;
    const duration = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
      .map(value => String(value).padStart(2, "0")).join(":");
    row.label.textContent = text[state] + (state === "connected" ? " · " + duration : "");
    if (state === "retrying") row.label.textContent += ` ${row.retryIn} s`;
    row.label.dataset.state = state;
    row.active = ["starting", "connected", "reconnecting", "checking", "retrying"].includes(state);
    row.automatic.textContent = text.automatic;
    row.button.textContent = row.active ? text.stop : text.start;
    const elsewhere = !row.active && processes.some(process => process.id === row.id);
    row.button.hidden = elsewhere;
    row.button.disabled = elsewhere || row.pending || state === "unknown";
    if (elsewhere) row.label.textContent = text.external;
  }

  let revision = 0;
  async function refresh() {
    const request = ++revision;
    try {
      const [states, observed] = await Promise.all([
        invoke("tunnel_status"), invoke("external_processes").catch(() => [])
      ]);
      if (request !== revision) return;
      processes = observed;
      renderExternal();
      for (const { id, state, seconds, retryIn } of states) {
        const row = rows.get(id);
        if (row) render(Object.assign(row, { state, seconds, retryIn }));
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
      if (error === "storage" || error === "external") {
        status = error;
        translate();
      }
    } finally {
      row.pending = false;
      await refresh();
    }
  }

  window.__TAURI__.event.listen("tunnel-state", refresh).catch(() => {});
  window.addEventListener("focus", refresh);
  setInterval(() => { if (!document.hidden) refresh(); }, 1000);

  function appendTunnel(tunnel) {
    const row = document.createElement("li");
    const identity = document.createElement("div");
    identity.textContent = tunnel.name;
    const id = document.createElement("small");
    id.textContent = tunnel.id;
    identity.append(id);
    const label = document.createElement("span");
    const button = document.createElement("button");
    button.type = "button";
    button.addEventListener("click", () => control(tunnel.id));
    const preference = document.createElement("label");
    preference.className = "start-now";
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.checked = tunnel.autoStart;
    const automatic = document.createElement("span");
    preference.append(checkbox, automatic);
    checkbox.addEventListener("change", async () => {
      checkbox.disabled = true;
      try {
        await invoke("set_auto_start", { id: tunnel.id, enabled: checkbox.checked });
      } catch {
        checkbox.checked = !checkbox.checked;
        status = "storage";
        translate();
      } finally {
        checkbox.disabled = false;
      }
    });
    identity.append(preference);
    row.append(identity, label, button);
    const item = { id: tunnel.id, name: tunnel.name, automatic, label, button, state: "stopped", seconds: 0 };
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
    const start = startNow.checked;
    autoStart.disabled = startNow.disabled = toggle.disabled = true;
    submit.disabled = name.disabled = token.disabled = true;
    try {
      const tunnel = await invoke("add_tunnel", { name: name.value, token: token.value, autoStart: autoStart.checked });
      appendTunnel(tunnel);
      form.reset();
      status = "saved";
      if (start) await control(tunnel.id);
    } catch (error) {
      status = Object.hasOwn(messages.en, error) ? error : "storage";
    } finally {
      autoStart.disabled = startNow.disabled = toggle.disabled = false;
      submit.disabled = name.disabled = token.disabled = false;
      translate();
    }
  });

  invoke("list_tunnels").then(tunnels => {
    tunnels.forEach(appendTunnel);
    refresh();
    submit.disabled = false;
  }).catch(() => {
    status = "storage";
    translate();
  });
})();
