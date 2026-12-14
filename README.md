# Cloudflared UI

Cloudflared UI è un progetto per gestire dal menu di macOS i tunnel già configurati su Cloudflare.

La prima versione prevede un DMG universale per Mac Intel e Apple Silicon, con Tauri, Rust e `cloudflared` integrato. Ogni tunnel potrà avviarsi automaticamente al login. I token saranno custoditi nel Portachiavi di macOS.

## Stato del progetto

La build di sviluppo include il menu e la finestra di gestione. La gestione dei tunnel e il DMG arriveranno nelle attività successive.

Le specifiche e le attività sono raccolte in [GitHub Issues](https://github.com/lupin72/cloudflared-ui/issues). Evita di pubblicare token, comandi di installazione reali o log con dati personali.

## Avvio su macOS

Servono gli strumenti da riga di comando di Xcode e Rust stabile. Se hai installato Rust con rustup senza modificare il profilo della shell, esegui `source "$HOME/.cargo/env"` nel terminale corrente.

Dalla radice del progetto esegui

```sh
cd src-tauri
cargo run --locked
```

La nuvola compare nella barra dei menu. All’avvio la finestra è nascosta e l’app non mantiene un’icona nel Dock.

## Verifica del ciclo di vita

In una sessione grafica macOS esegui `cargo test --locked` da `src-tauri`. Il test apre una WebView reale, invoca i comandi Tauri e verifica gli eventi di sessione, la visibilità e l’identità della finestra nativa.

Per ripetere la verifica dal menu con l’app in esecuzione

1. Scegli **Apri Cloudflared UI** due volte e verifica che compaia una sola finestra.
2. Chiudila con il pulsante rosso. La nuvola deve rimanere nella barra dei menu.
3. Riapri la finestra dalla nuvola e verifica che l’app sia ancora assente dal Dock.
4. Scegli **Esci** e verifica che la nuvola scompaia e il comando nel terminale termini.

## Lingua e aspetto

In **Preferenze → Lingua** scegli **Come macOS**, **Italiano** o **English**. La scelta vale per la finestra e il menu della nuvola, anche al riavvio. La modalità automatica legge la lingua principale del Mac all’avvio e quando viene selezionata. Per le lingue non supportate usa l’inglese. La finestra segue l’aspetto chiaro o scuro di macOS.

Per verificare il menu, passa da italiano a inglese e controlla che **Apri Cloudflared UI** e **Esci** diventino **Open Cloudflared UI** e **Quit**. Cambia aspetto nelle impostazioni di macOS con la finestra aperta e controlla la leggibilità delle etichette.

### Aggiungere una sezione

Inserisci la sezione in `main` prima delle preferenze. Per il testo statico aggiungi la stessa chiave nei due dizionari di `ui/language.js` e applica `data-i18n` al solo elemento di testo. Per contenuti dinamici leggi `document.documentElement.lang` e ascolta `language-changed` su `window` con `event.detail.locale` (`it` o `en`). Lascia i messaggi originali dei log fuori dalla traduzione.
