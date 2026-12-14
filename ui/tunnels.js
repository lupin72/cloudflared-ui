(() => {
  const { invoke } = window.__TAURI__.core;
  const section = document.querySelector("#tunnels");
  const form = section.querySelector("form");
  const name = form.querySelector("#tunnel-name");
  const token = form.querySelector("#tunnel-token");
  const toggle = form.querySelector("button[type=button]");
  const submit = form.querySelector("button[type=submit]");
  const messages = {
    it: {
      title: "Tunnel", name: "Nome", token: "Token o comando di installazione Cloudflare",
      show: "Mostra", hide: "Nascondi", add: "Aggiungi tunnel", saved: "Tunnel salvato.",
      invalidName: "Inserisci un nome.", invalidToken: "Controlla il token o il comando.",
      duplicate: "Questo tunnel è già presente.", keychain: "Impossibile salvare nel Portachiavi.",
      storage: "Impossibile accedere ai dati dei tunnel.",
      cleanup: "Salvataggio fallito. Verifica la voce nel Portachiavi."
    },
    en: {
      title: "Tunnels", name: "Name", token: "Token or Cloudflare installation command",
      show: "Show", hide: "Hide", add: "Add tunnel", saved: "Tunnel saved.",
      invalidName: "Enter a name.", invalidToken: "Check the token or command.",
      duplicate: "This tunnel already exists.", keychain: "Could not save to Keychain.",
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
    token.labels[0].textContent = text.token;
    toggle.textContent = token.type === "password" ? text.show : text.hide;
    submit.textContent = text.add;
    form.querySelector("[role=status]").textContent = status ? text[status] : "";
  }
  new MutationObserver(translate).observe(document.documentElement, { attributeFilter: ["lang"] });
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

  function appendTunnel(tunnel) {
    const row = document.createElement("li");
    row.textContent = tunnel.name;
    const id = document.createElement("small");
    id.textContent = tunnel.id;
    row.append(id);
    section.querySelector("ul").append(row);
  }

  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (submit.disabled) return;
    status = "";
    mask();
    submit.disabled = name.disabled = token.disabled = true;
    try {
      appendTunnel(await invoke("add_tunnel", { name: name.value, token: token.value }));
      form.reset();
      status = "saved";
    } catch (error) {
      status = Object.hasOwn(messages.en, error) ? error : "storage";
    } finally {
      submit.disabled = name.disabled = token.disabled = false;
      translate();
    }
  });

  invoke("list_tunnels").then(tunnels => {
    tunnels.forEach(appendTunnel);
    submit.disabled = false;
  }).catch(() => {
    status = "storage";
    translate();
  });
})();
