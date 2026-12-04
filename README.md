# kerblam!

Uno schermo per Konnekta: kerblam! si presenta sulla rete
come un dispositivo Konnekta (tipo `tv`) e mostra **a schermo intero** lo schermo del computer,
**con l'audio**. Konnekta non va modificato: kerblam! parla il suo protocollo nativo (versione 1).

## Download

Le versioni compilate sono nelle [release](https://github.com/HubDevCode/Kerblam/releases):
Linux (x86_64, aarch64), Windows (x86_64), macOS (Apple Silicon, Intel) e **Android** (APK per
telefoni, tablet e Android TV). Su Linux serve SDL2 installato (`libsdl2` / `sdl2-compat`); su
Windows, macOS e Android SDL2 è già incluso.

Una nuova release si pubblica con un tag: `git tag v1.0.1 && git push origin v1.0.1`.

## Compilare dai sorgenti

```sh
cargo build --release
./target/release/kerblam
```

## Uso

1. Konnekta sul computer vede kerblam! da solo (annunci UDP sulla porta 17160 e mDNS `_konnekta._tcp`)
   e si collega.
2. kerblam! chiede l'associazione e mostra il codice a 16 caratteri: in Konnekta accetta e controlla
   che il codice sia lo stesso.
3. Dopo l'associazione kerblam! chiede i permessi "Remote desktop" e "System audio" (Konnekta li
   applica con la sincronizzazione dei permessi e lo segnala come avviso di sicurezza), poi lo
   schermo e l'audio.

Il computer associato si ricollega da solo ai riavvii successivi.

## Android

Installa `kerblam-…-android.apk` (Android 7 o più recente; arm64, armv7 e x86_64), aprilo con il
telefono o la TV sulla stessa rete Wi-Fi del computer: il resto è come sopra. L'app resta in
orizzontale, tiene lo schermo acceso e non ha opzioni da riga di comando: chiede a Konnekta la
risoluzione dello schermo, al massimo 1920x1080.

Comandi: **tocca lo schermo** (o premi **OK** / **Menu** sul telecomando) per la barra con
Modalità, Riprendi, Associa ed Esci; frecce per scegliere, OK per confermare. **Indietro** chiude
l'app (o rifiuta l'associazione, se ne è in corso una con conferma). Log con
`adb logcat -s kerblam`.

Per costruire l'APK da sé (senza Gradle): Android SDK con `platforms;android-34`, NDK r26 (con la
r28 SDL 2.26 non compila), `cargo install cargo-ndk`, JDK 17, poi

```sh
ANDROID_HOME=~/Android/Sdk ANDROID_NDK_HOME=~/Android/Sdk/ndk/26.1.10909125 android/build.sh
```

Firma con `KERBLAM_KEYSTORE`, `KERBLAM_KEYSTORE_PASS` e `KERBLAM_KEY_ALIAS` (default `kerblam`),
altrimenti con la chiave di debug di Android. Nelle release la chiave arriva dai secret
`ANDROID_KEYSTORE_BASE64` e `ANDROID_KEYSTORE_PASSWORD`.

## Modalità

| `--mode` | Cosa fa |
|---|---|
| `extend` (default) | Konnekta crea un **monitor virtuale** delle dimensioni di kerblam! (Hyprland o Sway): il computer lo vede come un monitor in più. Se non è possibile, kerblam! passa da solo a `mirror`. |
| `mirror` | Lo schermo del computer così com'è. |

| `--audio` | Cosa fa |
|---|---|
| `system` (default) | Ciò che il computer sta suonando. |
| `screen` | Un'uscita audio nuova, solo per kerblam!, come un monitor con le casse. |
| `off` | Niente audio. |

Altre opzioni: `--name`, `--connect host[:porta]` (per esempio un indirizzo Tailscale),
`--size 1920x1080`, `--fps 30|60`, `--display N`, `--windowed`, `--confirm` (Invio su kerblam! per
completare l'associazione), `--no-grant` (i permessi si concedono a mano in Konnekta),
`--no-discovery` (niente annunci: solo `--connect` e computer già associati), `--data-dir`.

## Tasti

| Tasto | |
|---|---|
| M | cambia modalità (monitor in più / duplica) |
| R | riprendi la condivisione fermata dal computer |
| P | chiedi di nuovo l'associazione |
| Invio / N | accetta / rifiuta l'associazione (con `--confirm`) |
| F, F11 | schermo intero sì/no |
| Q, Esc | esci |
| clic | barra dei comandi |

## Come funziona

- **Rete**: TLS reciproco con certificati autofirmati (`CN = deviceId`), identità solo dentro TLS,
  certificato del computer fissato dopo l'associazione; codice
  `hex(SHA-256(max(pkA,pkB) ‖ min(pkA,pkB) ‖ timestamp))[0..16]`.
- **Flussi**: `konnekta.extend` / `konnekta.desktop` (H.264 Annex B) e `konnekta.systemaudio`
  (PCM s16le 48 kHz stereo) su canali TLS laterali, con i frame
  `u8 kind | u8 flags | u32 seq | u64 pts_us | u32 len | payload`.
- **Schermo**: decodifica H.264 con OpenH264 su un thread dedicato, texture YUV scalata dalla GPU
  (SDL2), audio con un buffer corto che scarta il ritardo (tempo reale).

Dati in `~/.config/kerblam/` (`identity.json`, `trusted.json`). Per dimenticare un computer
cancellane la voce da `trusted.json` (e dissocia kerblam! in Konnekta).

Requisiti: SDL2 (o sdl2-compat) e un compilatore C++ (OpenH264 viene compilato dai sorgenti).
Log dettagliati con `RUST_LOG=kerblam=debug`.
