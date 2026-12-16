# Cloudflared UI 1.0

Gestisci i tunnel già configurati su Cloudflare dalla barra dei menu di macOS. Un unico DMG per Mac Intel e Apple Silicon include entrambe le versioni di `cloudflared`. Per usare l’app serve **macOS 15 o successivo**. Non occorre installare strumenti da terminale.

## Installazione e prima apertura

1. Procurati `Cloudflared-UI-1.0.0-universal.dmg` e il relativo `.sha256` da una fonte fidata. Per controllare la copia, nella stessa cartella esegui `shasum -a 256 -c Cloudflared-UI-1.0.0-universal.dmg.sha256`. Il confronto rileva errori di copia, ma da solo non identifica l’autore.
2. Apri il DMG, trascina **Cloudflared UI** sul collegamento **Applications** e attendi la fine della copia. Espelli l’immagine prima di aprire l’app da Applicazioni.
3. La build personale usa una firma ad hoc, senza Developer ID dell’app né notarizzazione. Se macOS blocca la prima apertura per lo sviluppatore non verificato, verifica la provenienza e usa **Impostazioni di Sistema → Privacy e sicurezza → Apri comunque** per questa app. Se la firma o il checksum non tornano, interrompi l’installazione.
4. Cerca la nuvola nella barra dei menu e scegli **Apri Cloudflared UI**. In Preferenze controlla le versioni dell’app e di cloudflared. L’avvio normale tenta la registrazione al login e il controllo degli aggiornamenti. Il Portachiavi può chiedere conferma anche dopo una nuova firma locale.

Consulta [collaudo e limiti per CPU](docs/release-1.0.md) prima di distribuire una copia. Le specifiche sono nelle [GitHub Issues](https://github.com/lupin72/cloudflared-ui/issues). Evita di pubblicare token, comandi di installazione reali o log con dati personali.

## Generare il DMG su macOS

Servono una sessione grafica, gli strumenti da riga di comando di Xcode, Rust stabile con rustup, Node e npm. Dalla radice del progetto esegui

```sh
source "$HOME/.cargo/env"
rustup target add x86_64-apple-darwin aarch64-apple-darwin
./scripts/cloudflared.sh
(cd src-tauri && cargo test --locked)
./scripts/release.sh
```

La destinazione predefinita è `.scratch/release/`, ignorata da Git. Puoi indicare una nuova cartella con `./scripts/release.sh /percorso/nuovo`. Lo script conserva i file esistenti. Usa la CLI Tauri 2.13.1 e Cargo.lock, firma l’app, crea il DMG e ne verifica la copia installata in una cartella temporanea. La procedura è ripetibile, ma metadati del volume, date e toolchain possono cambiare il digest tra build. Usa sempre il checksum prodotto insieme all’immagine.

## Avvio di sviluppo su macOS

Servono gli strumenti da riga di comando di Xcode e Rust stabile. Se hai installato Rust con rustup senza modificare il profilo della shell, esegui `source "$HOME/.cargo/env"` nel terminale corrente.

Dalla radice del progetto esegui

```sh
./scripts/cloudflared.sh
cd src-tauri
cargo run --locked
```

La nuvola compare nella barra dei menu. All’avvio la finestra è nascosta. L’icona dell’app compare nel Dock quando apri la finestra e scompare quando la chiudi.

## Avviare e fermare un tunnel

Inserisci il nome e il token di un tunnel già configurato oppure incolla il comando di installazione Cloudflare nel campo del token. L’app estrae il token senza eseguire il comando e lo salva nel Portachiavi. Seleziona **Avvia subito** per connetterti dopo il salvataggio. Questa scelta vale solo per il nuovo tunnel nella sessione corrente.

Usa **Avvia** e **Ferma** nella riga del tunnel. **Connesso** e la durata si basano sulla conferma di almeno una connessione a Cloudflare da parte del processo avviato dall’app. La raggiungibilità del servizio di origine va verificata separatamente. **In verifica** indica una risposta incerta. **In riconnessione** indica che tutte le connessioni confermate sono cadute. Chiudendo la finestra i tunnel rimangono attivi. **Esci** arresta i processi gestiti dall’app.

### Modificare o rimuovere un tunnel

Con **Modifica** puoi cambiare il nome e mantenere il token lasciando vuoto il campo facoltativo. Un nuovo token deve appartenere allo stesso tunnel. L’app conserva la preferenza di avvio e riavvia il tunnel se attivo, in attesa di un tentativo o bloccato per un token rifiutato. Un tunnel fermato manualmente resta fermo.

**Rimuovi dal Mac** interrompe il processo gestito, annulla i tentativi e cancella la configurazione e la credenziale locale. La risorsa su Cloudflare rimane disponibile. La cronologia segue le impostazioni dei log. Se il tunnel è attivo in un’altra sessione, fermalo da quella sessione prima di modificarlo o rimuoverlo.

### Riconnessione e notifiche

Al risveglio del Mac o al ritorno della rete, l’app anticipa i tentativi in attesa. Se il processo è ancora attivo, l’app continua a verificarne la connessione e lascia che sia cloudflared a riconnettersi. I tunnel fermati volontariamente e quelli con token rifiutato restano fermi.

Dopo cinque minuti consecutivi senza connessione, l’app invia un solo avviso per tunnel nella lingua selezionata. Il conteggio parte anche al primo avvio se il tunnel non riesce a connettersi. Una connessione confermata azzera il conteggio. **Ferma** annulla l’avviso in attesa.

Per ricevere gli avvisi, apri la versione `.app` e autorizza le notifiche alla prima richiesta, quando scatta il primo avviso. Puoi cambiare il permesso in **Impostazioni di Sistema → Notifiche → Cloudflared UI**. L’eseguibile avviato con `cargo run` non invia notifiche di sistema.

### Processi esterni

La finestra mostra in sola lettura i processi `cloudflared` visibili a macOS. Il PID identifica il processo locale. La sua presenza da sola non conferma una connessione a Cloudflare. L’app non legge gli argomenti o l’ambiente dei processi esterni e non richiede privilegi aggiuntivi.

Quando un’altra sessione dell’app usa gli stessi dati locali, l’app confronta il PID e l’ora di avvio registrati per il tunnel con quelli di macOS e impedisce un secondo avvio. Nel menu il tunnel appare come **Esterno (sola lettura)**. **Avvia tutti** lo salta senza segnalare un errore e avvia gli altri tunnel disponibili. Per i servizi e i processi da terminale senza questa registrazione indica **Tunnel non identificato** e lascia disponibile **Avvia**. In questo caso controlla quale tunnel è già attivo prima di avviarlo. I comandi di arresto e **Esci** agiscono solo sui processi avviati nella sessione corrente.

## Avvio al login

Apri una volta Cloudflared UI da Applicazioni. L’app usa `SMAppService` per registrarsi tra gli elementi di login dell’utente. Il bundle è configurato per la firma locale ad hoc. Se macOS richiede l’approvazione o l’avvio al login non è attivo, la finestra mostra un avviso. Controlla **Impostazioni di Sistema → Generali → Elementi login**. L’eseguibile di sviluppo avviato con `cargo run` non viene registrato.

Seleziona **Avvio automatico** nel modulo di aggiunta o nella riga di un tunnel. A ogni nuova esecuzione, anche manuale, l’app avvia solo i tunnel selezionati e lascia la finestra nascosta. **Ferma** vale per la sessione corrente. Riaprire la finestra non riattiva il tunnel. Per verificare il ripristino senza disconnetterti, scegli **Esci** e riavvia l’app.

## Verifica del ciclo di vita

In una sessione grafica macOS esegui `cargo test --locked` da `src-tauri`. Il test apre una WebView reale, invoca i comandi Tauri e verifica gli eventi di sessione, la modalità di attivazione di macOS, la visibilità e l’identità della finestra nativa.

Per ripetere la verifica dal menu con l’app in esecuzione

1. Scegli **Apri Cloudflared UI** due volte e verifica che compaiano una sola finestra in primo piano e l’icona nel Dock.
2. Chiudila con il pulsante rosso. L’icona deve scomparire dal Dock e la nuvola deve rimanere nella barra dei menu.
3. Riapri la finestra dalla nuvola e verifica che l’icona ricompaia nel Dock.
4. Scegli **Esci** e verifica che la nuvola scompaia e il comando nel terminale termini.

## Log locali

In **Log in tempo reale** scegli **Storico** per consultare le righe salvate e accedere alle azioni di copia, esportazione e cancellazione. Per tutti i tunnel insieme l’app conserva fino a **sette giorni** dalla ricezione e **256 KiB** di eventi JSON Lines (UTF-8, metadati inclusi) in `history.jsonl` nella cartella dati dell’app. Quando si supera il limite escono prima le righe meno recenti. La scadenza viene applicata alla lettura e alla scrittura, inclusa la lettura alla riapertura. La rotazione può usare un secondo file temporaneo fino a 256 KiB durante la sostituzione atomica.

Rust oscura le credenziali prima di inviare e salvare le righe. **Copia** ed **Esporta** usano entrambi i filtri attivi e includono l’ID del tunnel, il livello, lo stream, il testo e l’ora di ricezione in secondi Unix. L’esportazione crea un nuovo file `cloudflared-*.jsonl` in Download. Prima di condividerlo controlla comunque eventuali dati personali, nomi host e indirizzi.

**Cancella tutto** rimuove lo storico locale di tutti i tunnel anche se sono attivi dei filtri. I tunnel attivi possono generare nuovi eventi. Le copie già esportate e gli appunti rimangono indipendenti.

## Lingua e aspetto

In **Preferenze → Lingua** scegli **Come macOS**, **Italiano** o **English**. La scelta vale per la finestra e il menu della nuvola, anche al riavvio. La modalità automatica legge la lingua principale del Mac all’avvio e quando viene selezionata. Per le lingue non supportate usa l’inglese. La finestra segue l’aspetto chiaro o scuro di macOS.

Per verificare il menu, passa da italiano a inglese e controlla che **Apri Cloudflared UI** e **Esci** diventino **Open Cloudflared UI** e **Quit**. Cambia aspetto nelle impostazioni di macOS con la finestra aperta e controlla la leggibilità delle etichette.

### Aggiornamenti di cloudflared

In **Preferenze** trovi la versione attiva, l’esito e la data dell’ultimo controllo. **Verifica aggiornamenti** interroga subito [l’ultima release ufficiale](https://api.github.com/repos/cloudflare/cloudflared/releases/latest). L’app controlla al primo avvio e poi ogni sette giorni, anche con la finestra chiusa. Se la scadenza passa mentre l’app è chiusa, il controllo avviene al prossimo avvio. Anche un tentativo senza rete viene ricordato e puoi riprovare subito dal pulsante.

Il controllo scarica solo i metadati. Scegli **Installa** per esaminare la versione e i tunnel gestiti da riavviare. **Annulla** lascia tutto invariato. Dopo la conferma, l’app verifica la release stabile, il download GitHub per la CPU del Mac, i due SHA-256, la firma Cloudflare e la versione dichiarata dall’eseguibile. Se nel frattempo è partito un altro tunnel, occorre confermare di nuovo. I tunnel fermati volontariamente restano fermi.

**Ripristina** riattiva la versione precedente senza scaricarla di nuovo. I file aggiornati restano nella directory dati dell’app, separati dal bundle. Durante il cambio, ogni tunnel riavviato ha 30 secondi per annunciare il connettore e le metriche. Se l’avvio fallisce l’app mantiene la selezione precedente e tenta di riavviare i tunnel con quella versione. Lo stato **Connesso** richiede comunque la verifica di disponibilità. Senza tunnel attivi il controllo di avvio è limitato a `--version`.

I test usano risposte simulate e non contattano GitHub.

### Aggiungere una sezione

Inserisci la sezione in `main` prima delle preferenze. Per il testo statico aggiungi la stessa chiave nei due dizionari di `ui/language.js` e applica `data-i18n` al solo elemento di testo. Per contenuti dinamici leggi `document.documentElement.lang` e ascolta `language-changed` su `window` con `event.detail.locale` (`it` o `en`). Lascia i messaggi originali dei log fuori dalla traduzione.

## cloudflared incluso

Prima di usare Cargo direttamente, esegui `./scripts/cloudflared.sh` dalla radice. La CLI Tauri esegue questo passaggio automaticamente per `dev` e `build`. Alla prima esecuzione serve la rete. Le successive verificano i file locali. Se un file non supera i controlli, rimuovi solo la copia indicata in `src-tauri/cloudflared/` e ripeti il comando.

La [release Cloudflare 2026.12.0](https://github.com/cloudflare/cloudflared/releases/tag/2026.12.0) è fissata per entrambe le CPU. Per aggiornare i riferimenti, confronta i digest degli archivi nello script con `assets[].digest` dell’[API GitHub](https://api.github.com/repos/cloudflare/cloudflared/releases/tags/2026.12.0). I checksum nel testo della release corrispondono invece agli eseguibili estratti e sono fissati nei file `.sha256` insieme alla versione in `src-tauri/cloudflared/`. Lo script verifica anche il tipo di CPU e la firma Developer ID di Cloudflare (68WVV388M8). I binari generati sono esclusi da Git.

Con Node e npm, per creare e controllare una build locale per la CPU corrente

```sh
npx --yes @tauri-apps/cli@2.13.1 build --debug --bundles app -- --locked
./scripts/cloudflared.sh "$PWD/src-tauri/target/debug/bundle/macos/Cloudflared UI.app"
```

Per verificare una copia installata, passa allo script il percorso assoluto della sua `.app`. In questa modalità lo script verifica entrambe le risorse senza scaricare o modificare file. Avvia la copia e apri la finestra dalla nuvola. Controlla che mostri la versione prevista anche senza cloudflared nel PATH.
