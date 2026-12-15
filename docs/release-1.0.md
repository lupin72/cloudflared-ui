# Collaudo di Cloudflared UI 1.0.0

Registro per [#17](https://github.com/lupin72/cloudflared-ui/issues/17). La versione dell’app è indipendente da quella di cloudflared (2026.12.0). I due eseguibili Cloudflare dichiarano macOS 15.0 come minimo in `LC_BUILD_VERSION`.

## Esiti del 16 dicembre 2026

Build locale su Intel con macOS 26.7.3, Rust 1.100.1, CLI Tauri 2.13.1 e strumenti da riga di comando di Xcode. Nessuna pubblicazione. La firma ad hoc protegge il contenuto del bundle ma non certifica l’identità dello sviluppatore.

| Verifica | Intel x86_64 | Apple Silicon arm64 |
| --- | --- | --- |
| App 1.0.0, librerie di sistema e firma ad hoc | Verifica statica | Verifica statica della sezione arm64 su Intel |
| cloudflared 2026.12.0, SHA-256, architettura e firma Cloudflare | Verifica statica e avvio nativo | Verifica statica su Intel |
| DMG, collegamento ad Applicazioni e copia con `ditto` | Immagine verificata e montata in sola lettura, copia in una cartella Applications temporanea, volume espulso | Da ripetere sul Mac di destinazione |
| Avvio della copia con `PATH` vuoto | Modalità isolata, finestra nascosta, icona e versioni nella WebView | Non eseguito |
| Suite Rust e WebView | 73 test superati e 1 ignorato, più `lifecycle`, `localization` e `tunnel_form` | Non eseguita. La selezione di arm64 è simulata nella suite Intel |

Su Intel i test nativi esercitano apertura, chiusura e riapertura, eventi di sessione, menu in italiano e inglese, preferenze tra riavvii e cambio di sfondo chiaro/scuro limitato all’app di test. Il comando di uscita lascia attiva una copia temporanea di `sleep` chiamata `cloudflared`, creata e poi terminata dal test. Nessun servizio reale coinvolto.

Le simulazioni coprono avvio selettivo e login disabilitato, credenziali e accesso negato, tentativi e ritorno della rete, risveglio, avviso unico dopo cinque minuti, diagnostica e oscuramento, destinazioni di copia ed esportazione, aggiornamenti, errori e ripristino. Il test ignorato è `mac_keychain_round_trip`, che scriverebbe nel Portachiavi dell’utente. Nessun tunnel reale, cambio di rete, sospensione, notifica di sistema o modifica agli appunti. La copia automatica non verifica il gesto nel Finder né il comportamento di Gatekeeper su file scaricati.

## Procedura dopo ogni modifica

Genera un nuovo DMG come indicato nel [README](../README.md#generare-il-dmg-su-macos). Per ripetere la verifica sullo stesso file su un secondo Mac, controlla il digest, monta l’immagine, copia l’app in una cartella vuota ed espelli il volume. Dalla radice del progetto, adattando il percorso della copia, esegui

```sh
app="/Applications/Cloudflared UI.app"
codesign --verify --deep --strict --all-architectures "$app"
./scripts/cloudflared.sh "$app"
bin="$app/Contents/MacOS/cloudflared-ui"
lipo -archs "$bin"
env PATH='' "$bin" --verify-bundle
```

Usa il percorso fisico della copia. Se la directory passa per un collegamento simbolico come `/var`, risolvila prima con `pwd -P`. In questa prova Tauri non trovava le risorse attraverso il collegamento. La preparazione nella cartella temporanea di sistema evita anche i metadati Finder che hanno fatto fallire la verifica rigorosa della firma su una copia in Documenti.

La modalità di verifica usa una directory temporanea vuota, nessun elemento di login, nessun processo preesistente e una sorgente di aggiornamenti offline. Esegue il cloudflared nativo con `--version` e termina da sola. L’avvio ordinario ha effetti persistenti.

## Prove manuali ancora necessarie su entrambe le CPU

Usa un account macOS di prova e annota per ogni Mac CPU, versione di sistema, digest del DMG ed esito. Non allegare token, comandi reali, nomi, indirizzi o log grezzi.

1. Installa dal Finder, verifica la prima apertura con le normali protezioni del Mac e controlla che la nuvola apra una sola finestra. Cambia tema e lingua, chiudi e riapri la finestra, poi riavvia l’app e verifica la preferenza.
2. Con un tunnel di prova autorizzato, verifica salvataggio, lettura, accesso negato e rimozione nel Portachiavi. Verifica gli elementi di login e l’avvio silenzioso dopo un vero nuovo accesso con un tunnel selezionato e uno escluso.
3. Controlla la raggiungibilità del servizio da un altro dispositivo. In una rete di prova interrompi la connessione per oltre cinque minuti, verifica una sola notifica, ripristina la rete e ripeti il controllo di raggiungibilità. Prova anche un risveglio e un arresto volontario.
4. Filtra la diagnostica, controlla oscuramento, copia, esportazione e cancellazione. Prova controllo manuale, annullamento, installazione con consenso e ripristino di un aggiornamento ufficiale quando disponibile.
5. Con un processo esterno dedicato alla prova, verifica che sia in sola lettura e sopravviva a **Ferma tutti** ed **Esci**. Controlla che i processi gestiti siano terminati. Rimuovi i dati e l’elemento di login dell’account di prova.
