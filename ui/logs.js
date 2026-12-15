(() => {
  const section = document.querySelector("#logs");
  const tunnel = section.querySelector("#log-tunnel");
  const level = section.querySelector("#log-level");
  const list = section.querySelector("ol");
  const empty = section.querySelector("p");
  const messages = {
    it: {
      title: "Log in tempo reale", tunnels: "Tutti i tunnel", level: "Livello", all: "Tutti",
      info: "Informazione", warning: "Avviso", error: "Errore",
      empty: "Nessun evento da mostrare.", unavailable: "Log non disponibili."
    },
    en: {
      title: "Live logs", tunnels: "All tunnels", level: "Level", all: "All",
      info: "Info", warning: "Warning", error: "Error",
      empty: "No events to show.", unavailable: "Logs unavailable."
    }
  };
  const names = new Map();
  const lines = [];
  let unavailable = false;
  let labels;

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
    row.append(tag, " · " + identity + " · " + stream, code);
    list.append(row);
    empty.hidden = true;
  }

  function render() {
    labels = messages[document.documentElement.lang] ?? messages.en;
    section.querySelector("h2").textContent = labels.title;
    tunnel.options[0].text = labels.tunnels;
    level.labels[0].textContent = labels.level;
    for (const option of level.options) option.text = labels[option.value || "all"];
    empty.textContent = unavailable ? labels.unavailable : labels.empty;
    empty.hidden = false;
    list.replaceChildren();
    lines.forEach(append);
    list.scrollTop = list.scrollHeight;
  }

  window.addEventListener("tunnel-listed", ({ detail }) => register(detail.id, detail.name));
  window.addEventListener("language-changed", render);
  tunnel.addEventListener("change", render);
  level.addEventListener("change", render);
  render();
  window.__TAURI__.event.listen("tunnel-log", ({ payload }) => {
    if (!names.has(payload.id)) register(payload.id);
    const follow = list.scrollHeight - list.clientHeight - list.scrollTop < 4;
    lines.push(payload);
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
