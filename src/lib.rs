//! kerblam!: uno schermo per Konnekta.
//!
//! Si presenta sulla rete come un dispositivo Konnekta (tipo `tv`), aspetta
//! che in Konnekta si prema "Associa", mostra il codice e poi mostra a schermo
//! intero lo schermo del computer, con l'audio. Non serve nessuna modifica a
//! Konnekta: usa il suo protocollo e i suoi flussi `extend`/`desktop` e
//! `systemaudio`.

#[cfg(target_os = "android")]
mod android;
mod art;
mod crypto;
mod media;
mod net;
mod proto;
mod sfx;
mod splash;
mod store;
mod ui;

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(version, about = "Schermo a schermo intero per Konnekta, con audio")]
pub struct Args {
    /// Nome con cui kerblam! compare in Konnekta. Senza questa opzione vale
    /// quello scelto dal menu (all'inizio `kerblam-` e quattro cifre a caso).
    #[arg(long)]
    name: Option<String>,

    /// extend: Konnekta crea un monitor virtuale delle dimensioni di
    /// kerblam! (Hyprland/Sway); mirror: mostra lo schermo del computer.
    /// Se il monitor virtuale non è disponibile si passa da soli a mirror.
    #[arg(long, value_enum, default_value_t = net::VideoMode::Extend)]
    mode: net::VideoMode,

    /// system: ciò che suona il computer; screen: un'uscita audio nuova
    /// solo per kerblam!; off: niente audio.
    #[arg(long, value_enum, default_value_t = net::AudioMode::System)]
    audio: net::AudioMode,

    /// Indirizzo del computer da chiamare (host o host:porta), oltre alla
    /// scoperta automatica. Ripetibile.
    #[arg(long)]
    connect: Vec<String>,

    /// Non annunciarsi (UDP e mDNS) e non chiamare i computer che si
    /// annunciano: solo `--connect` e i computer già associati.
    #[arg(long)]
    no_discovery: bool,

    /// Risoluzione chiesta a Konnekta, LxA (default: quella dello schermo).
    #[arg(long)]
    size: Option<String>,

    /// Immagini al secondo: dinamico (ogni immagine appena arriva), 24, 30
    /// o 60. Si cambia anche dal menu o con V; senza questa opzione vale
    /// l'ultima scelta fatta (all'inizio: dinamico).
    #[arg(long, value_parser = ui::FpsMode::parse)]
    fps: Option<ui::FpsMode>,

    /// Per quanti minuti ricordare un computer scollegato: 5, 10, 30, 60 o
    /// sempre. Passato il tempo serve di nuovo il codice di associazione. Si
    /// cambia anche dal menu o con T; senza questa opzione vale l'ultima
    /// scelta fatta (all'inizio: 10).
    #[arg(long, value_parser = store::Remember::parse)]
    remember: Option<store::Remember>,

    /// Senza l'animazione di avvio.
    #[arg(long)]
    no_splash: bool,

    /// L'animazione di avvio senza i suoni.
    #[arg(long)]
    no_splash_sound: bool,

    /// Schermo su cui aprirsi (0 = il primo).
    #[arg(long, default_value_t = 0)]
    display: i32,

    /// In finestra invece che a schermo intero.
    #[arg(long)]
    windowed: bool,

    /// Chiede Invio su kerblam! per completare l'associazione.
    #[arg(long)]
    confirm: bool,

    /// Non chiede a Konnekta i permessi "Remote desktop" e "System audio":
    /// vanno concessi a mano in Konnekta.
    #[arg(long)]
    no_grant: bool,

    /// Cartella dei dati (identità e computer associati).
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

fn parse_size(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .context("formato atteso LxA, per esempio 1920x1080")?;
    let (w, h): (u32, u32) = (w.trim().parse()?, h.trim().parse()?);
    if !(320..=7680).contains(&w) || !(240..=4320).contains(&h) {
        bail!("risoluzione fuori dai limiti");
    }
    Ok((w, h))
}

/// Il programma dal desktop: log su stderr e opzioni dalla riga di comando.
pub fn main_desktop() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "kerblam=info".into()),
        )
        .init();
    run(Args::parse())
}

/// Cartella dei dati di default: `~/.config/kerblam` (o l'equivalente del
/// sistema); su Android la memoria interna dell'app.
fn default_data_dir() -> Result<PathBuf> {
    #[cfg(target_os = "android")]
    {
        android::internal_storage()
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(directories::ProjectDirs::from("", "", "kerblam")
            .context("cartella di configurazione non trovata")?
            .config_dir()
            .to_path_buf())
    }
}

pub fn run(args: Args) -> Result<()> {
    let data_dir = match args.data_dir {
        Some(d) => d,
        None => default_data_dir()?,
    };
    let identity = store::load_or_create_identity(&data_dir)?;
    let trusted = store::Store::load(&data_dir);
    let settings = store::load_settings(&data_dir);
    // Il nome: `--name`, quello scelto dal menu, o uno casuale che resta.
    let name = match args.name {
        Some(n) => {
            if !store::valid_name(&n) {
                bail!("il nome deve avere da 1 a 64 caratteri, senza caratteri di controllo");
            }
            n.trim().to_owned()
        }
        None => match settings.name.filter(|n| store::valid_name(n)) {
            Some(n) => n.trim().to_owned(),
            None => {
                let n = store::random_name();
                store::update_settings(&data_dir, |s| s.name = Some(n.clone()));
                tracing::info!(name = %n, "nome casuale scelto");
                n
            }
        },
    };
    let fps = args.fps.or(settings.fps).unwrap_or_default();
    let remember = args.remember.or(settings.remember).unwrap_or_default();
    tracing::info!(device = %identity.device_id, %name, dir = %data_dir.display(), "kerblam!");

    let sdl = sdl2::init().map_err(|e| anyhow!("SDL: {e}"))?;
    let video = sdl.video().map_err(|e| anyhow!("SDL video: {e}"))?;
    let (width, height) = match &args.size {
        Some(s) => parse_size(s)?,
        None => {
            let m = video
                .desktop_display_mode(args.display)
                .map_err(|e| anyhow!("schermo {}: {e}", args.display))?;
            let (w, h) = (m.w as u32, m.h as u32);
            if cfg!(target_os = "android") {
                // Telefoni e tablet: in orizzontale e al massimo 1920x1080,
                // per una decodifica leggera.
                let (w, h) = (w.max(h), w.min(h));
                let s = (1920.0 / w as f64).min(1080.0 / h as f64).min(1.0);
                ((w as f64 * s) as u32, (h as f64 * s) as u32)
            } else {
                (w, h)
            }
        }
    };
    // Gli encoder H.264 vogliono dimensioni pari.
    let (width, height) = (width & !1, height & !1);
    tracing::info!(width, height, mode = ?args.mode, audio = ?args.audio, fps = ?fps, "schermo");

    let shared = Arc::new(media::Shared::default());
    let (ui_tx, ui_rx) = std::sync::mpsc::channel();
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("kerblam-net")
        .build()?;
    let video_tx = media::start_decoder(shared.clone());
    let net = net::Net::new(
        identity,
        net::Options {
            name: name.clone(),
            remember,
            video: args.mode,
            audio: args.audio,
            connect: args.connect,
            discovery: !args.no_discovery,
            confirm: args.confirm,
            grant: !args.no_grant,
            width,
            height,
            fps: fps.request(),
        },
        trusted,
        ui_tx,
        shared.clone(),
        video_tx,
    );
    runtime.spawn(net.clone().run(cmd_rx));

    let r = ui::run(
        sdl,
        video,
        shared,
        ui_rx,
        cmd_tx,
        ui::UiOptions {
            windowed: args.windowed,
            name,
            display: args.display,
            fps,
            remember,
            splash: !args.no_splash,
            splash_sound: !args.no_splash_sound,
            data_dir,
        },
    );
    net.shutdown();
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    r
}
