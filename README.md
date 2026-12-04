# kerblam!

**Uno schermo in più per [Konnekta](#cosè-konnekta), con l'audio.**

kerblam! trasforma qualsiasi computer, telefono, tablet o TV in uno schermo per il tuo PC:
si presenta sulla rete come un dispositivo Konnekta di tipo `tv`, si associa con il codice di
sicurezza di Konnekta e mostra **a schermo intero** lo schermo del computer, **con l'audio**.
Può fare da **monitor in più** (il computer vede un nuovo monitor virtuale) oppure **duplicare**
lo schermo che hai già.

Konnekta non va modificato: kerblam! parla il suo protocollo nativo (versione 1) e usa i flussi
che Konnekta offre già.

[![Release](https://img.shields.io/github/v/release/HubDevCode/Kerblam)](https://github.com/HubDevCode/Kerblam/releases/latest)
![Piattaforme](https://img.shields.io/badge/piattaforme-Linux%20%7C%20Windows%20%7C%20macOS%20%7C%20Android-informational)
![Rust](https://img.shields.io/badge/Rust-1.88%2B-orange)

---

## Indice

- [Cosa fa](#cosa-fa)
- [Cos'è Konnekta](#cosè-konnekta)
- [Download e installazione](#download-e-installazione)
- [Primo avvio](#primo-avvio)
- [Android e Android TV](#android-e-android-tv)
- [Modalità video e audio](#modalità-video-e-audio)
- [Opzioni da riga di comando](#opzioni-da-riga-di-comando)
- [Comandi: tastiera, mouse, tocco, telecomando](#comandi-tastiera-mouse-tocco-telecomando)
- [Dati salvati](#dati-salvati)
- [Rete e firewall](#rete-e-firewall)
- [Risoluzione dei problemi](#risoluzione-dei-problemi)
- [Compilare dai sorgenti](#compilare-dai-sorgenti)
- [Come funziona](#come-funziona)
- [Sicurezza](#sicurezza)
- [Struttura del progetto](#struttura-del-progetto)
- [Pubblicare una release](#pubblicare-una-release)
- [Limiti noti](#limiti-noti)
- [Licenze di terze parti](#licenze-di-terze-parti)

---

## Cosa fa

- **Monitor in più o schermo duplicato**: in modalità `extend` Konnekta crea un monitor virtuale
  delle dimensioni di kerblam! (Hyprland o Sway); se non è possibile kerblam! passa da solo alla
  modalità `mirror` e duplica lo schermo del computer.
- **Audio del computer**: ciò che il computer sta suonando, oppure un'uscita audio dedicata solo a
  kerblam!, come un monitor con le casse.
- **Zero configurazione**: Konnekta trova kerblam! da solo sulla rete locale (annunci UDP e mDNS).
  Funziona anche attraverso VPN come Tailscale con `--connect`.
- **Associazione sicura**: TLS reciproco e lo stesso codice di 16 caratteri che Konnekta mostra
  per ogni dispositivo; dopo l'associazione il certificato del computer viene fissato.
- **Si ricollega da solo**: il computer associato viene richiamato a ogni riavvio.
- **Tempo reale**: decodifica H.264 su un thread dedicato, immagine scalata dalla GPU, audio con
  un buffer corto che scarta il ritardo invece di accumularlo.
- **Ovunque**: Linux, Windows, macOS e Android (telefoni, tablet e Android TV), con comandi da
  tastiera, mouse, tocco e telecomando.

## Cos'è Konnekta

Konnekta è l'applicazione che collega tra loro i dispositivi (computer, telefoni, TV) sulla stessa
rete: associazione con codice, permessi per dispositivo, condivisione dello schermo e dell'audio.
kerblam! è un dispositivo Konnekta "schermo": sul computer deve girare Konnekta, su kerblam! basta
avviare il programma.

---

## Download e installazione

Le versioni pronte sono nella pagina delle
**[release](https://github.com/HubDevCode/Kerblam/releases/latest)**:

| Sistema | File | Note |
|---|---|---|
| Linux x86_64 | `kerblam-vX.Y.Z-linux-x86_64.tar.gz` | serve SDL2 installato |
| Linux ARM 64 bit (Raspberry Pi 4/5…) | `kerblam-vX.Y.Z-linux-aarch64.tar.gz` | serve SDL2 installato |
| Windows 10/11 x86_64 | `kerblam-vX.Y.Z-windows-x86_64.zip` | SDL2 incluso |
| macOS Apple Silicon | `kerblam-vX.Y.Z-macos-aarch64.tar.gz` | SDL2 incluso |
| macOS Intel | `kerblam-vX.Y.Z-macos-x86_64.tar.gz` | SDL2 incluso |
| Android 7+ (arm64, armv7, x86_64) | `kerblam-vX.Y.Z-android.apk` | telefoni, tablet, Android TV |

`SHA256SUMS.txt` contiene le impronte di tutti i file: `sha256sum -c --ignore-missing SHA256SUMS.txt`.

### Linux

Installa SDL2 (o `sdl2-compat`, che lo sostituisce sulle distribuzioni più recenti):

```sh
# Arch / CachyOS / Manjaro
sudo pacman -S sdl2-compat        # oppure: sdl2
# Debian / Ubuntu / Raspberry Pi OS
sudo apt install libsdl2-2.0-0
# Fedora
sudo dnf install SDL2
```

Poi:

```sh
tar xzf kerblam-vX.Y.Z-linux-x86_64.tar.gz
cd kerblam-vX.Y.Z-linux-x86_64
./kerblam
```

Per avere le scritte a schermo serve un carattere di sistema (Noto Sans o DejaVu Sans, presenti
quasi ovunque; kerblam! li cerca con `fc-match`).

### Windows

Estrai lo zip e avvia `kerblam.exe`. Al primo avvio Windows SmartScreen può avvisare che il
programma non è firmato: *Ulteriori informazioni* → *Esegui comunque*. Quando Windows chiede
l'accesso alla rete, consenti almeno le **reti private**.

### macOS

```sh
tar xzf kerblam-vX.Y.Z-macos-aarch64.tar.gz
cd kerblam-vX.Y.Z-macos-aarch64
xattr -d com.apple.quarantine kerblam   # il programma non è firmato da Apple
./kerblam
```

In alternativa: tasto destro sul file → *Apri*. Alla richiesta di macOS consenti le connessioni
in entrata e l'accesso alla rete locale.

### Android

Vedi [Android e Android TV](#android-e-android-tv).

---

## Primo avvio

1. **Avvia Konnekta sul computer** e kerblam! sul dispositivo che farà da schermo, sulla stessa
   rete.
2. **kerblam! trova il computer** da solo (o viene trovato) e chiede l'associazione. A schermo
   compare un codice di 16 caratteri, per esempio `3F9A 0C1D 77B2 E450`.
3. **In Konnekta accetta la richiesta** e controlla che il codice sia **lo stesso** su entrambi gli
   schermi. Se è diverso, rifiuta: qualcuno si sta mettendo in mezzo.
4. Dopo l'associazione kerblam! chiede a Konnekta i permessi **"Remote desktop"** e
   **"System audio"**. Konnekta li applica con la sincronizzazione dei permessi e lo segnala come
   avviso di sicurezza. Con `--no-grant` vanno concessi a mano nelle impostazioni del dispositivo
   in Konnekta.
5. **Lo schermo compare**, con l'audio.

Ai riavvii successivi non serve fare niente: il computer associato si ricollega da solo.

Per **dimenticare un computer** cancellane la voce da `trusted.json` (vedi
[Dati salvati](#dati-salvati)) e dissocia kerblam! anche in Konnekta.

---

## Android e Android TV

1. Scarica `kerblam-vX.Y.Z-android.apk` dalle release sul telefono, sul tablet o sulla TV.
2. Consenti l'installazione da "origini sconosciute" per il browser o il file manager che usi.
3. Apri **kerblam!**: la prima volta segui il [primo avvio](#primo-avvio).

Sulle TV senza browser puoi installarlo dal computer con
`adb connect <ip-della-tv> && adb install kerblam-vX.Y.Z-android.apk`.

Come si comporta:

- Resta **in orizzontale** e tiene lo **schermo acceso** finché è aperto.
- Chiede a Konnekta la risoluzione dello schermo del dispositivo, ridotta se serve a
  **1920x1080 al massimo**, per una decodifica leggera.
- Tiene attivo il Wi-Fi ad alte prestazioni e accetta gli annunci multicast, che molti telefoni
  altrimenti scartano.
- Compare tra le app anche su **Android TV** (Google TV, box e chiavette Android).
- Non ha opzioni da riga di comando: usa i valori predefiniti (`extend`, audio `system`, fps
  dinamici, nome `kerblam!`). Gli fps si cambiano dalla barra dei comandi e restano salvati.

Comandi:

| Azione | Cosa fa |
|---|---|
| Tocco sullo schermo, **OK** o **Menu** sul telecomando | apre la barra con **Modalità**, **Fps**, **Riprendi**, **Associa**, **Esci** |
| Frecce | scelgono un pulsante della barra |
| **OK** / Invio | conferma il pulsante scelto |
| **Indietro** | chiude la barra; se la barra è chiusa esce dall'app |

La barra si chiude da sola dopo 6 secondi. Per i log: `adb logcat -s kerblam`.

Se un aggiornamento non si installa sopra la versione precedente (firma diversa), disinstalla
prima la vecchia app: l'associazione andrà rifatta.

---

## Modalità video e audio

| `--mode` | Cosa fa |
|---|---|
| `extend` (predefinita) | Konnekta crea un **monitor virtuale** delle dimensioni di kerblam!: il computer lo vede come un monitor in più, su cui spostare finestre. Serve Hyprland o Sway sul computer; altrimenti kerblam! passa da solo a `mirror` e lo dice a schermo. |
| `mirror` | Lo schermo del computer così com'è (duplicato). |

Si cambia anche mentre si guarda, con **M** o con il pulsante **Modalità**.

| `--audio` | Cosa fa |
|---|---|
| `system` (predefinita) | Ciò che il computer sta suonando. |
| `screen` | Un'uscita audio nuova, solo per kerblam!: sul computer compare un dispositivo audio in più, come un monitor con le casse. |
| `off` | Niente audio. |

Formato: video H.264, audio PCM 16 bit 48 kHz stereo.

### Immagini al secondo (fps)

| `--fps` | Cosa fa |
|---|---|
| `dinamico` (predefinito) | Chiede 60 fps al computer e mostra ogni immagine appena arriva: se la rete o il computer rallentano, gli fps scendono da soli. |
| `24` | Al massimo 24 immagini al secondo. Konnekta ne manda 30, kerblam! ne mostra 24. |
| `30` | Al massimo 30 immagini al secondo. |
| `60` | Al massimo 60 immagini al secondo, a ritmo regolare. |

Si cambia anche mentre si guarda, con **V** o con il pulsante degli fps nella barra dei comandi
(passa in ordine: dinamici, 24, 30, 60). La scelta resta salvata in `settings.json` e vale alla
prossima apertura; `--fps` ha la precedenza. Passando fra 30 e 60 immagini chieste al computer
(per esempio da 60 a dinamici a 24) il video riparte, e ci mette un attimo.

In tutti i casi lo schermo si ridisegna solo quando arriva un'immagine nuova, a tempo con il
monitor (vsync), e mostra sempre la più recente: le immagini non si accumulano e il ritardo resta
basso.

---

## Opzioni da riga di comando

```text
kerblam [OPZIONI]
```

| Opzione | Predefinito | Descrizione |
|---|---|---|
| `--name <NOME>` | `kerblam!` | Nome con cui kerblam! compare in Konnekta (1–64 caratteri). |
| `--mode <extend\|mirror>` | `extend` | Modalità video, vedi sopra. |
| `--audio <system\|screen\|off>` | `system` | Modalità audio, vedi sopra. |
| `--connect <HOST[:PORTA]>` | — | Computer da chiamare direttamente, oltre alla scoperta automatica (per esempio un indirizzo Tailscale). Porta predefinita 17160. Ripetibile. |
| `--no-discovery` | spento | Niente annunci UDP/mDNS e nessuna chiamata ai computer che si annunciano: solo `--connect` e i computer già associati. |
| `--size <LxA>` | risoluzione dello schermo | Risoluzione chiesta a Konnekta, per esempio `1920x1080` (da 320x240 a 7680x4320; viene arrotondata a valori pari). |
| `--fps <dinamico\|24\|30\|60>` | ultima scelta, all'inizio `dinamico` | Immagini al secondo, vedi [Immagini al secondo](#immagini-al-secondo-fps). |
| `--display <N>` | `0` | Schermo su cui aprirsi, se ce n'è più di uno (0 = il primo). |
| `--windowed` | spento | In finestra invece che a schermo intero. |
| `--confirm` | spento | Per completare l'associazione serve anche **Invio** su kerblam! (o *Accetta* nella barra). |
| `--no-grant` | spento | Non chiede a Konnekta i permessi "Remote desktop" e "System audio": vanno concessi a mano. |
| `--data-dir <CARTELLA>` | vedi [Dati salvati](#dati-salvati) | Dove tenere identità e computer associati. |
| `-h`, `--help` | | Aiuto. |
| `-V`, `--version` | | Versione. |

Esempi:

```sh
# Un monitor in più da 1920x1080 a 30 fps, senza audio
kerblam --size 1920x1080 --fps 30 --audio off

# Duplica lo schermo di un PC raggiungibile via Tailscale, senza annunci in rete
kerblam --mode mirror --connect mio-pc.tailnet.ts.net --no-discovery

# Due istanze sulla stessa macchina (per esempio due monitor), con nomi e dati separati
kerblam --name "Sala" --display 0 --data-dir ~/.config/kerblam-sala
kerblam --name "Cucina" --display 1 --data-dir ~/.config/kerblam-cucina
```

Log dettagliati: `RUST_LOG=kerblam=debug kerblam`.

---

## Comandi: tastiera, mouse, tocco, telecomando

| Tasto | Cosa fa |
|---|---|
| **M** | Cambia modalità (monitor in più ↔ duplica). |
| **V** | Cambia gli fps: dinamici → 24 → 30 → 60. |
| **R** | Riprende la condivisione fermata dal computer. |
| **P** | Chiede di nuovo l'associazione. |
| **Invio** / **Y** | Accetta l'associazione (con `--confirm`). |
| **N** / Backspace | Rifiuta l'associazione. |
| **F**, **F11** | Schermo intero sì/no. |
| **Q**, **Esc** | Esce (Esc rifiuta l'associazione se ne è in corso una con conferma). |
| **Clic** / tocco | Apre la barra dei comandi; un clic su un pulsante lo esegue, fuori la chiude. |
| **OK** / **Menu** (telecomando) | Apre la barra dei comandi; frecce per scegliere, OK per confermare. |
| **Indietro** (Android) | Chiude la barra o esce. |

---

## Dati salvati

kerblam! salva due file nella sua cartella dei dati:

| File | Contenuto |
|---|---|
| `identity.json` | L'identità di kerblam!: `deviceId` casuale, certificato autofirmato e chiave privata ECDSA P-256. Scritto con permessi `600` su Linux e macOS. |
| `trusted.json` | I computer associati: nome, certificato fissato, ultimo indirizzo e porta, permessi chiesti. |
| `settings.json` | Le scelte fatte dalla barra dei comandi (per ora gli fps). |

| Sistema | Cartella predefinita |
|---|---|
| Linux | `~/.config/kerblam/` |
| macOS | `~/Library/Application Support/kerblam/` |
| Windows | `%APPDATA%\kerblam\config\` |
| Android | memoria interna dell'app (si cancella con *Impostazioni → App → kerblam! → Cancella dati*) |

Cancellando `identity.json` kerblam! diventa un dispositivo nuovo e va riassociato.

---

## Rete e firewall

| Porta | Protocollo | Uso |
|---|---|---|
| 17160 | UDP | Annunci di scoperta (broadcast in rete locale). |
| 5353 | UDP | mDNS, servizio `_konnekta._tcp`. |
| 17160–17168 | TCP | Connessioni TLS da Konnekta (kerblam! usa la prima libera). |

Il computer e kerblam! devono stare nella stessa rete locale perché la scoperta funzioni; reti
"ospiti" o con isolamento dei client spesso bloccano broadcast e multicast. In quei casi, o
attraverso una VPN, usa `--connect` con l'indirizzo del computer. Dopo la prima associazione
kerblam! richiama da solo l'ultimo indirizzo noto.

Su Linux con un firewall attivo apri le porte, per esempio con `ufw`:

```sh
sudo ufw allow 17160:17168/tcp
sudo ufw allow 17160/udp
sudo ufw allow 5353/udp
```

---

## Risoluzione dei problemi

| A schermo / sintomo | Cosa fare |
|---|---|
| **In attesa di Konnekta** e non succede niente | Controlla che Konnekta sia aperto sul computer e che i due dispositivi siano nella stessa rete; controlla il firewall; prova `--connect <ip-del-computer>`. |
| **Nessuna risposta per ora: nuova richiesta tra 35 secondi** | Konnekta non ha ancora accettato: guarda le notifiche sul computer. Puoi premere **P** per richiedere subito. |
| **Associazione rifiutata** | Il computer ha rifiutato, o gli orologi dei due dispositivi sono troppo diversi (più di 30 minuti): sistema data e ora e premi **P**. |
| **Certificato diverso** | Il computer si presenta con un certificato diverso da quello associato (per esempio Konnekta reinstallato): cancella la sua voce da `trusted.json` e riassocia. |
| **Associazione rimossa** | Il computer ha dissociato kerblam!: premi **P** per chiedere di nuovo. |
| **… non condivide lo schermo** / richiesta del permesso "Remote desktop" | In Konnekta, nel dispositivo kerblam!, attiva i permessi "Remote desktop" e "System audio". |
| **Manca qualcosa sul computer** | Sul computer manca un componente per catturare schermo o audio: il messaggio dice quale e come installarlo. kerblam! riprova da solo ogni 30 secondi. |
| **Monitor virtuale non disponibile: duplico lo schermo** | Il computer non usa Hyprland o Sway: kerblam! è passato da solo a `mirror`. |
| **Condivisione fermata** | La condivisione è stata fermata dal computer: premi **R** per riprenderla. |
| Immagine a scatti | Prova 30 fps (tasto **V** o pulsante nella barra) o una `--size` più piccola; preferisci la rete via cavo o il Wi-Fi a 5 GHz. |
| Audio in ritardo o a scatti | kerblam! scarta l'audio oltre 160 ms di ritardo: se senti salti, la rete perde pacchetti. Prova `--audio off` per verificare il video da solo. |
| Nessuna scritta a schermo | Manca un carattere di sistema: installa `noto-fonts` o `ttf-dejavu` (Linux). |

Per capire cosa succede: `RUST_LOG=kerblam=debug kerblam` (desktop) o
`adb logcat -s kerblam` (Android).

---

## Compilare dai sorgenti

### Desktop

Serve **Rust 1.88 o più recente** ([rustup](https://rustup.rs)), un compilatore C/C++
(OpenH264 viene compilato dai sorgenti) e, consigliato, `nasm` per le ottimizzazioni x86.

```sh
git clone https://github.com/HubDevCode/Kerblam.git
cd Kerblam
cargo build --release
./target/release/kerblam
```

SDL2:

- **Linux**: la libreria di sviluppo di sistema (`libsdl2-dev` su Debian/Ubuntu, `sdl2-compat` o
  `sdl2` su Arch, `SDL2-devel` su Fedora).
- **Windows e macOS**: più semplice compilare SDL2 dai sorgenti e includerlo nel programma con la
  feature `bundled-sdl` (serve CMake):

  ```sh
  cargo build --release --features bundled-sdl
  ```

  Con CMake 4 serve anche `CMAKE_POLICY_VERSION_MINIMUM=3.5` nell'ambiente.

Test: `cargo test`.

### Android

L'APK si costruisce **senza Gradle**, con lo script [`android/build.sh`](android/build.sh):
cargo-ndk per la parte nativa, poi aapt2, javac, d8, zipalign e apksigner dell'Android SDK.

Serve:

- Android SDK con `platforms;android-34` e i build-tools;
- **NDK r26** (con la r28 SDL 2.26 non compila);
- `cargo install cargo-ndk` e i target Rust:
  `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`;
- JDK 17, CMake, `zip`.

```sh
export ANDROID_HOME=~/Android/Sdk
export ANDROID_NDK_HOME=~/Android/Sdk/ndk/26.1.10909125
android/build.sh                 # tutte le architetture
android/build.sh x86_64          # solo una (per esempio per l'emulatore)
adb install -r target/android/kerblam-*.apk
```

Firma: con `KERBLAM_KEYSTORE`, `KERBLAM_KEYSTORE_PASS` e `KERBLAM_KEY_ALIAS` (predefinito
`kerblam`) l'APK è firmato con la tua chiave; altrimenti con la chiave di debug di Android
(`~/.android/debug.keystore`, creata se manca).

---

## Come funziona

```mermaid
flowchart LR
    subgraph PC["Computer"]
        K["Konnekta"]
    end
    subgraph KB["kerblam!"]
        N["Rete (tokio + rustls)"]
        D["Decoder H.264 (OpenH264)"]
        U["Schermo e audio (SDL2)"]
    end
    K -- "annunci UDP / mDNS" --> N
    N -- "annunci UDP / mDNS" --> K
    K <== "TLS: identità, associazione, permessi" ==> N
    K == "canale TLS: video H.264" ==> N
    K == "canale TLS: audio PCM" ==> N
    N --> D --> U
    N -- "audio" --> U
```

1. **Scoperta**: kerblam! si annuncia via broadcast UDP sulla porta 17160 e via mDNS
   (`_konnekta._tcp`) come dispositivo di tipo `tv`, e ascolta gli annunci dei computer. Accetta
   connessioni TLS sulle porte 17160–17168 e, se serve, chiama lui il computer (annunci ricevuti,
   indirizzi `--connect`, ultimo indirizzo noto).
2. **Connessione**: TLS 1.3/1.2 **reciproco** con certificati autofirmati (`CN = deviceId`).
   L'identità viene scambiata solo dentro il canale cifrato.
3. **Associazione**: entrambi mostrano il codice
   `hex(SHA-256(max(pkA, pkB) ‖ min(pkA, pkB) ‖ timestamp))[0..16]`, calcolato dalle due chiavi
   pubbliche. Dopo l'accettazione il certificato del computer viene **fissato** in `trusted.json`.
4. **Permessi**: kerblam! chiede "Remote desktop" e "System audio" (oltre ai permessi non
   sensibili che Konnekta concede di norma).
5. **Flussi**: kerblam! chiede `konnekta.extend` (monitor virtuale) o `konnekta.desktop` (schermo
   così com'è) e `konnekta.systemaudio`. Konnekta li offre su canali TLS laterali, con lo stesso
   certificato fissato, in frame binari:

   ```text
   u8 kind | u8 flags | u32 seq | u64 pts_us | u32 len | payload
   ```

   `kind`: 1 audio (PCM s16le 48 kHz stereo), 2 video (H.264 Annex B), 3 controllo.
6. **Schermo**: il video viene decodificato da OpenH264 su un thread dedicato; l'ultima immagine
   pronta va in una texture YUV che la GPU scala a tutto schermo mantenendo le proporzioni. Le
   schermate di stato sono disegnate in software (fontdue) su una texture trasparente sopra il
   video.
7. **Audio**: SDL2 lo riproduce da un buffer corto; oltre 160 ms di ritardo il vecchio viene
   scartato (se ne tengono 60 ms), così l'audio resta allineato al video.

Su **Android** lo stesso codice Rust è compilato come libreria (`libkerblam.so`) e avviato da
`SDLActivity` di SDL2; una piccola Activity Java (`KerblamActivity`) aggiunge il MulticastLock e il
WifiLock per la scoperta e lo streaming via Wi-Fi.

---

## Sicurezza

- Nessuna connessione viene accettata come "fidata" senza il **codice di associazione** confermato
  sul computer (e su kerblam!, con `--confirm`). Prima dell'associazione i messaggi sono limitati a
  64 KiB.
- Dopo l'associazione il computer è riconosciuto solo dal suo **certificato fissato**: un
  dispositivo che usa lo stesso nome o lo stesso `deviceId` con un certificato diverso viene
  rifiutato ("Certificato diverso").
- Il codice dipende dalle chiavi pubbliche di entrambi e dall'ora: le richieste con orologi
  sfasati di oltre 30 minuti vengono rifiutate.
- La chiave privata di kerblam! resta in `identity.json` (permessi `600` su Linux e macOS, memoria
  privata dell'app su Android).
- kerblam! **riceve** soltanto: non controlla il computer e non manda input. I permessi che chiede
  servono a Konnekta per mandargli schermo e audio.

---

## Struttura del progetto

```text
.
├── src/
│   ├── main.rs        # programma desktop: chiama kerblam::main_desktop()
│   ├── lib.rs         # opzioni, avvio di rete, decoder e interfaccia
│   ├── net.rs         # scoperta, connessioni, associazione, permessi, flussi
│   ├── proto.rs       # pacchetti JSON di Konnekta e frame binari dei flussi
│   ├── crypto.rs      # identità, certificati, TLS reciproco, codice di associazione
│   ├── store.rs       # identity.json, trusted.json e settings.json
│   ├── media.rs       # decoder H.264 e buffer audio
│   ├── ui.rs          # finestra SDL2, schermate, barra dei comandi, audio
│   └── android.rs     # ingresso SDL_main, log su logcat, cartella dati (solo Android)
├── android/
│   ├── build.sh             # costruisce l'APK senza Gradle
│   ├── AndroidManifest.xml
│   ├── sdl-armv7.cmake      # toolchain CMake per SDL2 su armeabi-v7a
│   ├── java/                # SDLActivity (SDL 2.26.4) e KerblamActivity
│   └── res/                 # icona, banner per Android TV, stringhe
├── build.rs           # su Android collega libc++ statica e pagine da 16 KB
└── .github/workflows/release.yml   # compila e pubblica le release
```

Dipendenze principali: [SDL2](https://www.libsdl.org) (finestra, GPU, audio),
[OpenH264](https://github.com/cisco/openh264) (decodifica video),
[tokio](https://tokio.rs) e [rustls](https://github.com/rustls/rustls) (rete e TLS),
[mdns-sd](https://crates.io/crates/mdns-sd) (scoperta),
[fontdue](https://crates.io/crates/fontdue) (testo), [clap](https://crates.io/crates/clap)
(opzioni).

---

## Pubblicare una release

Il workflow [`release.yml`](.github/workflows/release.yml) parte a ogni tag `v*` (o a mano da
*Actions → Release → Run workflow*): compila le cinque versioni desktop e l'APK, calcola
`SHA256SUMS.txt` e pubblica tutto nella release del tag.

```sh
# aggiorna "version" in Cargo.toml, poi
git commit -am "Versione X.Y.Z"
git tag vX.Y.Z
git push origin main vX.Y.Z
```

Per firmare l'APK con una chiave fissa, così che gli aggiornamenti si installino sopra la versione
precedente, imposta nel repository i secret `ANDROID_KEYSTORE_BASE64` (il keystore in base64) e
`ANDROID_KEYSTORE_PASSWORD`; senza, l'APK è firmato con una chiave di debug creata a ogni
compilazione.

---

## Limiti noti

- La modalità `extend` (monitor virtuale) funziona solo se il computer usa **Hyprland** o
  **Sway**; negli altri casi kerblam! duplica lo schermo.
- La decodifica video è **software** (OpenH264): su dispositivi molto lenti conviene
  `--fps 30` o una `--size` più piccola. Su Android la risoluzione è limitata a 1920x1080.
- kerblam! mostra lo schermo ma **non manda input** al computer (niente mouse o tastiera remoti).
- I programmi per Windows e macOS non sono firmati: al primo avvio il sistema chiede conferma.
- Su Android non ci sono opzioni: nome, modalità e audio sono quelli predefiniti (modalità e fps
  si cambiano dalla barra dei comandi).

---

## Licenze di terze parti

- I file Java in [`android/java/org/libsdl/app/`](android/java/org/libsdl/app/) vengono da
  SDL 2.26.4 e sono distribuiti con la [licenza zlib](android/java/org/libsdl/app/LICENSE.txt).
- SDL2 (zlib), OpenH264 (BSD 2-clause) e le librerie Rust usate hanno le proprie licenze, indicate
  nei rispettivi progetti.
