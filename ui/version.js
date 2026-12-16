(() => {
  window.__TAURI__.app.getVersion().then(value => {
    document.getElementById("app-version").textContent = `Cloudflared UI ${value}`;
  });
  const status = document.getElementById("cloudflared-version");
  const messages = {
    it: {
      loading: "Verifica di cloudflared…",
      version: "Versione attiva di cloudflared",
      missing: "cloudflared manca nell’app. Reinstalla l’app.",
      unsupported: "cloudflared non è compatibile con questo Mac.",
      integrity: "Il file di cloudflared è danneggiato. Reinstalla l’app.",
      unexpected: "La versione di cloudflared è diversa da quella prevista.",
      failed: "Impossibile leggere la versione di cloudflared."
    },
    en: {
      loading: "Checking cloudflared…",
      version: "Active cloudflared version",
      missing: "cloudflared is missing. Reinstall the app.",
      unsupported: "cloudflared is incompatible with this Mac.",
      integrity: "The cloudflared file is damaged. Reinstall the app.",
      unexpected: "The cloudflared version differs from the expected version.",
      failed: "Unable to read the cloudflared version."
    }
  };

  let error = "loading";
  let version;
  function render() {
    const lang = document.documentElement.lang.toLowerCase().split("-")[0];
    const text = messages[lang] ?? messages.en;
    status.textContent = version ? `${text.version} ${version}` : text[error] ?? text.failed;
  }

  new MutationObserver(render).observe(document.documentElement, { attributeFilter: ["lang"] });
  render();
  window.__TAURI__.event.listen("cloudflared-changed", ({ payload }) => { version = payload; render(); });
  window.__TAURI__.core.invoke("cloudflared_version").then(
    result => { version = result; },
    reason => { error = reason; }
  ).then(render);
})();
