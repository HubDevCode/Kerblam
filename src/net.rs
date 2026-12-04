//! kerblam! sulla rete di Konnekta.
//!
//! kerblam! si comporta come un dispositivo Konnekta di tipo `tv`:
//! - si annuncia via UDP (porta 17160) e mDNS (`_konnekta._tcp`), così il
//!   computer lo vede e si collega da solo;
//! - accetta connessioni TLS (porte 17160–17168) e, se serve, chiama lui il
//!   computer (annunci ricevuti, indirizzi `--connect`, ultimo indirizzo noto);
//! - si associa con il codice a 64 bit di Konnekta, mostrato a schermo intero;
//! - una volta associato chiede i flussi `konnekta.extend` (monitor virtuale)
//!   o `konnekta.desktop` (lo schermo così com'è) e `konnekta.systemaudio`,
//!   e li riceve sui canali TLS laterali con il certificato fissato.

use crate::crypto::{self, Expect, LocalIdentity};
use crate::media::{Shared, VideoMsg};
use crate::proto::{self, Identity, Packet, StreamMessage, StreamParams};
use crate::store::Store;
use crate::ui::{Command, UiMsg};
use anyhow::{Context, Result, bail};
use rustls_pki_types::ServerName;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const PAIR_TIMEOUT: Duration = Duration::from_secs(30);
/// Konnekta aspetta 30 s prima di accettare una nuova richiesta dopo una
/// scaduta o ritirata.
const PAIR_RETRY: Duration = Duration::from_secs(35);
const MAX_CLOCK_SKEW: u64 = 1800;
/// Senza risposta a una richiesta di flusso entro questo tempo, si avvisa.
const OFFER_TIMEOUT: Duration = Duration::from_secs(8);
const DIAL_INTERVAL: Duration = Duration::from_secs(5);

/// Permessi non sensibili, concessi di default da Konnekta.
const DEFAULT_PERMISSIONS: &[&str] = &[
    "ping",
    "battery",
    "clipboard",
    "files",
    "notifications",
    "telephony",
    "mediaControl",
    "presenter",
    "doNotDisturb",
    "screenshots",
    "findMyPhone",
];
const PERM_DESKTOP: &str = "desktop";
const PERM_AUDIO: &str = "systemAudio";

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum VideoMode {
    /// Konnekta crea un monitor virtuale delle dimensioni di kerblam!.
    Extend,
    /// Lo schermo del computer così com'è.
    Mirror,
}

impl VideoMode {
    fn label(self) -> &'static str {
        match self {
            Self::Extend => "monitor in più",
            Self::Mirror => "duplica lo schermo",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum AudioMode {
    /// Ciò che il computer sta suonando.
    System,
    /// Un'uscita audio nuova, solo per kerblam! (come un monitor con casse).
    Screen,
    /// Niente audio.
    Off,
}

pub struct Options {
    pub name: String,
    pub video: VideoMode,
    pub audio: AudioMode,
    pub connect: Vec<String>,
    /// Annunci UDP e mDNS (e chiamate ai computer che si annunciano).
    pub discovery: bool,
    pub confirm: bool,
    pub grant: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

struct LinkSlot {
    link_id: u64,
    outgoing: bool,
    paired: Arc<AtomicBool>,
    cmd: mpsc::UnboundedSender<LinkCmd>,
}

#[derive(Debug, Clone, Copy)]
enum LinkCmd {
    AcceptPair,
    RejectPair,
    RequestPair,
    Restart,
    Resume,
    Close,
}

pub struct Net {
    local: LocalIdentity,
    opts: Options,
    store: Mutex<Store>,
    ui: std::sync::mpsc::Sender<UiMsg>,
    shared: Arc<Shared>,
    video_tx: mpsc::Sender<VideoMsg>,
    links: Mutex<HashMap<String, LinkSlot>>,
    /// Il computer che sta usando lo schermo: (id, link).
    active: Mutex<Option<(String, u64)>>,
    next_link: AtomicU64,
    tcp_port: AtomicU16,
    mode: Mutex<VideoMode>,
    /// Immagini al secondo chieste a Konnekta (30 o 60), cambiano dal menu.
    fps: AtomicU32,
    dialing: Mutex<HashMap<String, Instant>>,
}

impl Net {
    pub fn new(
        local: LocalIdentity,
        opts: Options,
        store: Store,
        ui: std::sync::mpsc::Sender<UiMsg>,
        shared: Arc<Shared>,
        video_tx: mpsc::Sender<VideoMsg>,
    ) -> Arc<Self> {
        let mode = opts.video;
        let fps = opts.fps;
        Arc::new(Self {
            local,
            opts,
            store: Mutex::new(store),
            ui,
            shared,
            video_tx,
            links: Mutex::default(),
            active: Mutex::default(),
            next_link: AtomicU64::new(1),
            tcp_port: AtomicU16::new(0),
            mode: Mutex::new(mode),
            fps: AtomicU32::new(fps),
            dialing: Mutex::default(),
        })
    }

    fn tcp_port(&self) -> u16 {
        self.tcp_port.load(Ordering::Relaxed)
    }

    fn ui(&self, m: UiMsg) {
        let _ = self.ui.send(m);
    }

    fn status(&self, title: impl Into<String>, detail: impl Into<String>) {
        self.ui(UiMsg::Status {
            title: title.into(),
            detail: detail.into(),
        });
    }

    fn toast(&self, text: impl Into<String>) {
        self.ui(UiMsg::Toast(text.into()));
    }

    fn idle_status(&self) {
        let port = self.tcp_port();
        let addrs: Vec<String> = local_ipv4s()
            .into_iter()
            .map(|ip| format!("{ip}:{port}"))
            .collect();
        let paired: Vec<String> = self
            .store
            .lock()
            .unwrap()
            .devices
            .values()
            .map(|d| d.name.clone())
            .collect();
        let mut detail =
            String::from("Apri Konnekta sul computer: kerblam! compare da solo tra i dispositivi.");
        if !paired.is_empty() {
            detail.push_str(&format!("\nAssociato a: {}", paired.join(", ")));
        }
        if !addrs.is_empty() {
            detail.push_str(&format!("\nIndirizzo: {}", addrs.join("  ")));
        }
        self.status("In attesa di Konnekta", detail);
    }

    // --- avvio -------------------------------------------------------------------

    pub async fn run(self: Arc<Self>, mut cmds: mpsc::UnboundedReceiver<Command>) {
        let listener = match bind_tcp().await {
            Ok(l) => l,
            Err(e) => {
                self.status("Errore di rete", format!("{e:#}"));
                return;
            }
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        self.tcp_port.store(port, Ordering::Relaxed);
        tracing::info!(port, device = %self.local.device_id, "in ascolto");
        self.idle_status();

        tokio::spawn(self.clone().accept_loop(listener));
        let _mdns = if self.opts.discovery {
            tokio::spawn(self.clone().udp_loop());
            match self.clone().start_mdns() {
                Ok(m) => Some(m),
                Err(e) => {
                    tracing::warn!("mDNS non disponibile: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        tokio::spawn(self.clone().redial_loop());

        while let Some(c) = cmds.recv().await {
            let lc = match c {
                Command::AcceptPair => LinkCmd::AcceptPair,
                Command::RejectPair => LinkCmd::RejectPair,
                Command::RequestPair => LinkCmd::RequestPair,
                Command::Resume => LinkCmd::Resume,
                Command::ToggleMode => {
                    let mut m = self.mode.lock().unwrap();
                    *m = match *m {
                        VideoMode::Extend => VideoMode::Mirror,
                        VideoMode::Mirror => VideoMode::Extend,
                    };
                    let label = m.label();
                    drop(m);
                    self.toast(format!("Modalità: {label}"));
                    LinkCmd::Restart
                }
                // Il flusso riparte solo se cambia ciò che si chiede a
                // Konnekta (30 o 60); il resto lo limita lo schermo.
                Command::Fps(f) => {
                    if self.fps.swap(f.request(), Ordering::Relaxed) == f.request() {
                        continue;
                    }
                    LinkCmd::Restart
                }
            };
            for s in self.links.lock().unwrap().values() {
                let _ = s.cmd.send(lc);
            }
        }
    }

    async fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        loop {
            let (tcp, addr) = match listener.accept().await {
                Ok(c) => c,
                Err(e) => {
                    tracing::debug!("accept: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let this = self.clone();
            tokio::spawn(async move {
                tune_socket(&tcp);
                let acceptor = match crypto::server_config(&this.local, Expect::Deferred) {
                    Ok(c) => TlsAcceptor::from(c),
                    Err(e) => return tracing::warn!("TLS: {e:#}"),
                };
                let tls = match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await
                {
                    Ok(Ok(t)) => tokio_rustls::TlsStream::Server(t),
                    Ok(Err(e)) => return tracing::debug!(%addr, "TLS in ingresso fallito: {e}"),
                    Err(_) => return tracing::debug!(%addr, "TLS in ingresso: tempo scaduto"),
                };
                if let Err(e) = this.clone().run_link(tls, false, addr, None).await {
                    tracing::info!(%addr, "collegamento chiuso: {e:#}");
                }
            });
        }
    }

    fn should_dial(&self, key: &str) -> bool {
        let mut d = self.dialing.lock().unwrap();
        if d.get(key).is_some_and(|t| t.elapsed() < DIAL_INTERVAL) {
            return false;
        }
        d.insert(key.to_owned(), Instant::now());
        true
    }

    fn is_linked(&self, id: &str) -> bool {
        self.links.lock().unwrap().contains_key(id)
    }

    /// Chiama un computer (noi siamo client TLS).
    async fn dial(self: Arc<Self>, addr: SocketAddr, expected: Option<String>) -> Result<()> {
        let pinned = expected
            .as_deref()
            .and_then(|id| self.store.lock().unwrap().get(id).map(|t| t.cert_der()));
        let expect = match pinned {
            Some(c) => Expect::Pinned(c),
            None => Expect::Deferred,
        };
        let tcp = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpStream::connect(addr))
            .await
            .context("connessione: tempo scaduto")??;
        tune_socket(&tcp);
        let connector = TlsConnector::from(crypto::client_config(&self.local, expect)?);
        let tls = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            connector.connect(ServerName::IpAddress(addr.ip().into()), tcp),
        )
        .await
        .context("TLS: tempo scaduto")??;
        self.run_link(tokio_rustls::TlsStream::Client(tls), true, addr, expected)
            .await
    }

    fn spawn_dial(self: &Arc<Self>, addr: SocketAddr, expected: Option<String>) {
        // Lo stesso indirizzo può arrivare da più parti (associato, --connect).
        if !self.should_dial(&format!("addr:{addr}")) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            if let Err(e) = this.dial(addr, expected).await {
                tracing::debug!(%addr, "chiamata non riuscita: {e:#}");
            }
        });
    }

    /// Annunci UDP: i nostri (spesso finché nessun computer è collegato) e
    /// quelli dei computer, che chiamiamo se non sono già collegati.
    async fn udp_loop(self: Arc<Self>) {
        let sock = match bind_udp(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            proto::UDP_PORT,
        )) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                tracing::warn!("UDP {}: {e}", proto::UDP_PORT);
                return;
            }
        };
        let tx = sock.clone();
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                let ann = proto::identity_packet(
                    &this.local.device_id,
                    &this.opts.name,
                    this.tcp_port(),
                    false,
                )
                .to_line();
                for ip in broadcast_targets() {
                    let _ = tx.send_to(&ann, SocketAddr::new(ip, proto::UDP_PORT)).await;
                }
                let linked = !this.links.lock().unwrap().is_empty();
                tokio::time::sleep(Duration::from_secs(if linked { 60 } else { 5 })).await;
            }
        });
        let mut buf = vec![0u8; proto::MAX_IDENTITY_LEN];
        loop {
            let (n, from) = match sock.recv_from(&mut buf).await {
                Ok(r) => r,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            if let Some((id, addr)) = parse_announcement(&buf[..n], from) {
                self.on_announcement(id, addr);
            }
        }
    }

    fn on_announcement(self: &Arc<Self>, id: String, addr: SocketAddr) {
        if id == self.local.device_id || self.is_linked(&id) || !self.should_dial(&id) {
            return;
        }
        tracing::debug!(%addr, device = %id, "computer Konnekta trovato");
        self.spawn_dial(addr, Some(id));
    }

    fn start_mdns(self: Arc<Self>) -> Result<mdns_sd::ServiceDaemon> {
        use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
        let daemon = ServiceDaemon::new()?;
        let id = self.local.device_id.clone();
        let host = format!("{id}.local.");
        let props = [
            ("id", id.as_str()),
            ("name", self.opts.name.as_str()),
            ("type", "tv"),
            ("v", "1"),
        ];
        let info = ServiceInfo::new(
            proto::MDNS_SERVICE,
            &id,
            &host,
            "",
            self.tcp_port(),
            &props[..],
        )?
        .enable_addr_auto();
        daemon.register(info)?;
        let rx = daemon.browse(proto::MDNS_SERVICE)?;
        let rt = tokio::runtime::Handle::current();
        let this = self.clone();
        std::thread::Builder::new()
            .name("kerblam-mdns".into())
            .spawn(move || {
                while let Ok(ev) = rx.recv() {
                    let ServiceEvent::ServiceResolved(info) = ev else {
                        continue;
                    };
                    let get = |k: &str| info.get_property_val_str(k).map(str::to_owned);
                    let Some(id) = get("id") else { continue };
                    let ty = get("type").unwrap_or_default();
                    if !proto::is_valid_device_id(&id)
                        || !matches!(ty.as_str(), "desktop" | "laptop")
                    {
                        continue;
                    }
                    if let Some(ip) = info.get_addresses().iter().find(|a| a.is_ipv4()) {
                        let addr = SocketAddr::new(*ip, info.get_port());
                        let this = this.clone();
                        rt.spawn(async move { this.on_announcement(id, addr) });
                    }
                }
            })?;
        Ok(daemon)
    }

    /// I computer associati e gli indirizzi `--connect`, finché non sono
    /// collegati.
    async fn redial_loop(self: Arc<Self>) {
        loop {
            let trusted: Vec<(String, IpAddr, u16)> = self
                .store
                .lock()
                .unwrap()
                .devices
                .iter()
                .filter_map(|(id, d)| Some((id.clone(), d.last_address?, d.last_port?)))
                .collect();
            for (id, ip, port) in trusted {
                if !self.is_linked(&id) && self.should_dial(&format!("paired:{id}")) {
                    self.spawn_dial(SocketAddr::new(ip, port), Some(id));
                }
            }
            if self.links.lock().unwrap().is_empty() {
                for a in &self.opts.connect {
                    let (host, port) = parse_host_port(a);
                    if let Ok(addrs) = tokio::net::lookup_host((host.as_str(), port)).await {
                        for addr in addrs.take(1) {
                            self.spawn_dial(addr, None);
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    }

    // --- collegamento --------------------------------------------------------

    async fn run_link<S>(
        self: Arc<Self>,
        tls: tokio_rustls::TlsStream<S>,
        outgoing: bool,
        addr: SocketAddr,
        expected: Option<String>,
    ) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let peer_cert = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|c| c.first())
            .map(|c| c.as_ref().to_vec())
            .context("il computer non ha presentato un certificato")?;
        let mut stream = BufReader::new(tls);
        let me = proto::identity_packet(
            &self.local.device_id,
            &self.opts.name,
            self.tcp_port(),
            true,
        );
        stream.get_mut().write_all(&me.to_line()).await?;
        stream.get_mut().flush().await?;
        let line = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            proto::read_line_limited(&mut stream, proto::MAX_IDENTITY_LEN),
        )
        .await
        .context("identità: tempo scaduto")??
        .context("chiuso durante lo scambio delle identità")?;
        let p = Packet::from_line(&line)?;
        if p.packet_type != proto::IDENTITY {
            bail!("atteso {}, ricevuto {}", proto::IDENTITY, p.packet_type);
        }
        let ident: Identity = p.body_as()?;
        ident.validate()?;
        let id = ident.device_id.clone();
        if expected.as_ref().is_some_and(|e| *e != id) {
            bail!("il dispositivo ha risposto con un'altra identità");
        }
        if id == self.local.device_id {
            bail!("collegamento con noi stessi");
        }
        if crypto::cert_common_name(&peer_cert).ok().as_deref() != Some(id.as_str()) {
            bail!("il certificato non corrisponde all'identità");
        }
        let pinned = self.store.lock().unwrap().get(&id).map(|t| t.cert_der());
        if let Some(pin) = &pinned
            && *pin != peer_cert
        {
            self.status(
                "Certificato diverso",
                format!(
                    "{} si presenta con un certificato diverso da quello associato.\n\
                     Se Konnekta è stato reinstallato, cancella {} da trusted.json e riassocia.",
                    ident.device_name, id
                ),
            );
            bail!("certificato diverso da quello fissato");
        }

        // Due collegamenti con lo stesso computer: come Konnekta, entrambi
        // tengono quello aperto dal dispositivo con l'id minore.
        let link_id = self.next_link.fetch_add(1, Ordering::Relaxed);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let paired_flag = Arc::new(AtomicBool::new(pinned.is_some()));
        {
            let mut links = self.links.lock().unwrap();
            if let Some(old) = links.get(&id) {
                let dialer = |out: bool| {
                    if out {
                        self.local.device_id.as_str()
                    } else {
                        id.as_str()
                    }
                };
                let (od, nd) = (dialer(old.outgoing), dialer(outgoing));
                if od != nd && od < nd {
                    tracing::debug!(device = %ident.device_name, "tengo il collegamento esistente");
                    return Ok(());
                }
                let _ = old.cmd.send(LinkCmd::Close);
            }
            links.insert(
                id.clone(),
                LinkSlot {
                    link_id,
                    outgoing,
                    paired: paired_flag.clone(),
                    cmd: cmd_tx,
                },
            );
        }
        tracing::info!(device = %ident.device_name, %addr, outgoing, paired = pinned.is_some(), "computer collegato");

        let (rd, mut wr) = tokio::io::split(stream);
        let (out_tx, mut out_rx) = mpsc::channel::<Packet>(256);
        let writer = tokio::spawn(async move {
            while let Some(p) = out_rx.recv().await {
                if wr.write_all(&p.to_line()).await.is_err() || wr.flush().await.is_err() {
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });
        let (pkt_tx, pkt_rx) = mpsc::channel::<Packet>(64);
        let pf = paired_flag.clone();
        let reader = tokio::spawn(async move {
            let mut rd = BufReader::new(rd);
            loop {
                let max = if pf.load(Ordering::Relaxed) {
                    proto::MAX_PAIRED_LINE
                } else {
                    proto::MAX_UNPAIRED_LINE
                };
                match proto::read_line_limited(&mut rd, max).await {
                    Ok(Some(line)) => {
                        if line.iter().all(u8::is_ascii_whitespace) {
                            continue;
                        }
                        match Packet::from_line(&line) {
                            Ok(p) => {
                                if pkt_tx.send(p).await.is_err() {
                                    break;
                                }
                            }
                            Err(e) => tracing::debug!("pacchetto non valido: {e}"),
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        tracing::debug!("lettura: {e}");
                        break;
                    }
                }
            }
        });

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let mut link = Link {
            net: self.clone(),
            id: id.clone(),
            name: ident.device_name.clone(),
            cert: peer_cert,
            addr,
            tcp_port: ident.tcp_port,
            link_id,
            out: out_tx,
            ev_tx,
            paired_flag,
            pair: if pinned.is_some() {
                Pair::Paired
            } else {
                Pair::NotPaired
            },
            pair_retry_at: None,
            video: None,
            audio: None,
            video_mode: *self.mode.lock().unwrap(),
            video_retry: Retry::default(),
            audio_retry: Retry::default(),
            video_held: false,
            hint_shown: false,
        };
        link.run(pkt_rx, cmd_rx, ev_rx).await;
        reader.abort();
        writer.abort();

        {
            let mut links = self.links.lock().unwrap();
            if links.get(&id).is_some_and(|s| s.link_id == link_id) {
                links.remove(&id);
            }
        }
        tracing::info!(device = %ident.device_name, "computer scollegato");
        if self.links.lock().unwrap().is_empty() {
            self.idle_status();
        }
        Ok(())
    }

    fn claim_screen(&self, id: &str, link_id: u64) -> bool {
        let mut a = self.active.lock().unwrap();
        // Libera lo schermo di un collegamento che non esiste più.
        if let Some((aid, alid)) = a.as_ref()
            && !self
                .links
                .lock()
                .unwrap()
                .get(aid)
                .is_some_and(|s| s.link_id == *alid && s.paired.load(Ordering::Relaxed))
        {
            *a = None;
        }
        if a.is_none() {
            *a = Some((id.to_owned(), link_id));
        }
        a.as_ref().is_some_and(|(i, l)| i == id && *l == link_id)
    }

    fn release_screen(&self, id: &str, link_id: u64) -> bool {
        let mut a = self.active.lock().unwrap();
        if a.as_ref().is_some_and(|(i, l)| i == id && *l == link_id) {
            *a = None;
            true
        } else {
            false
        }
    }
}

// --- un collegamento --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pair {
    NotPaired,
    /// Abbiamo chiesto noi; Konnekta deve accettare.
    RequestedByUs {
        ts: u64,
        since: Instant,
    },
    /// Konnekta ha accettato; aspettiamo la conferma locale (`--confirm`).
    Confirm {
        ts: u64,
        since: Instant,
    },
    /// Ha chiesto Konnekta; aspettiamo la conferma locale (`--confirm`).
    RequestedByPeer {
        ts: u64,
        since: Instant,
    },
    Paired,
}

impl Pair {
    fn since(&self) -> Option<Instant> {
        match self {
            Self::RequestedByUs { since, .. }
            | Self::Confirm { since, .. }
            | Self::RequestedByPeer { since, .. } => Some(*since),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Desktop,
    Extend,
    Audio,
}

impl Kind {
    fn packet_type(self) -> &'static str {
        match self {
            Self::Desktop => proto::DESKTOP,
            Self::Extend => proto::EXTEND,
            Self::Audio => proto::SYSTEM_AUDIO,
        }
    }

    fn from_type(t: &str) -> Option<Self> {
        Some(match t {
            proto::DESKTOP => Self::Desktop,
            proto::EXTEND => Self::Extend,
            proto::SYSTEM_AUDIO => Self::Audio,
            _ => return None,
        })
    }

    fn is_video(self) -> bool {
        self != Self::Audio
    }
}

struct Session {
    id: String,
    kind: Kind,
    since: Instant,
    offered: bool,
    live: bool,
    task: Option<tokio::task::AbortHandle>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

/// Quando richiedere di nuovo un flusso, con attesa crescente.
#[derive(Default)]
struct Retry {
    at: Option<Instant>,
    failures: u32,
}

impl Retry {
    fn now(&mut self) {
        self.at = Some(Instant::now());
    }

    fn after(&mut self, d: Duration) {
        self.at = Some(Instant::now() + d);
    }

    fn backoff(&mut self) {
        self.failures += 1;
        let secs = (2u64 << self.failures.min(4)).min(30);
        self.after(Duration::from_secs(secs));
    }

    fn due(&self) -> bool {
        self.at.is_some_and(|t| Instant::now() >= t)
    }
}

enum LinkEvent {
    Live {
        session: String,
    },
    Ended {
        session: String,
        error: Option<String>,
    },
}

struct Link {
    net: Arc<Net>,
    id: String,
    name: String,
    cert: Vec<u8>,
    addr: SocketAddr,
    tcp_port: Option<u16>,
    link_id: u64,
    out: mpsc::Sender<Packet>,
    ev_tx: mpsc::UnboundedSender<LinkEvent>,
    paired_flag: Arc<AtomicBool>,
    pair: Pair,
    pair_retry_at: Option<Instant>,
    video: Option<Session>,
    audio: Option<Session>,
    video_mode: VideoMode,
    video_retry: Retry,
    audio_retry: Retry,
    /// Il computer ha fermato la condivisione: si riprende con R.
    video_held: bool,
    hint_shown: bool,
}

impl Link {
    async fn run(
        &mut self,
        mut pkts: mpsc::Receiver<Packet>,
        mut cmds: mpsc::UnboundedReceiver<LinkCmd>,
        mut events: mpsc::UnboundedReceiver<LinkEvent>,
    ) {
        if self.pair == Pair::Paired {
            self.on_paired().await;
        } else {
            // Konnekta registra il collegamento subito dopo le identità:
            // la richiesta parte un attimo dopo per non andare persa.
            self.pair_retry_at = Some(Instant::now() + Duration::from_millis(700));
            self.net.status(
                format!("{} trovato", self.name),
                "Richiesta di associazione in arrivo…",
            );
        }
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                p = pkts.recv() => match p {
                    Some(p) => self.on_packet(p).await,
                    None => break,
                },
                Some(c) = cmds.recv() => {
                    if matches!(c, LinkCmd::Close) {
                        break;
                    }
                    self.on_command(c).await;
                }
                Some(e) = events.recv() => self.on_event(e).await,
                _ = tick.tick() => self.tick().await,
            }
        }
        if self.pair.since().is_some() {
            self.net.ui(UiMsg::PairingDone);
        }
        self.stop_all(false).await;
    }

    async fn send(&self, p: Packet) {
        let _ = self.out.send(p).await;
    }

    async fn send_pair(&self, pair: bool, ts: Option<u64>) {
        let mut body = json!({ "pair": pair });
        if let Some(ts) = ts {
            body["timestamp"] = json!(ts);
        }
        self.send(Packet::new(proto::PAIR, body)).await;
    }

    fn code(&self, ts: u64) -> String {
        crypto::verification_key(&self.net.local.cert_der, &self.cert, ts)
            .map(|k| crypto::format_key(&k))
            .unwrap_or_default()
    }

    // --- associazione ----------------------------------------------------------

    async fn request_pair(&mut self) {
        let ts = proto::now_secs();
        self.send_pair(true, Some(ts)).await;
        self.pair = Pair::RequestedByUs {
            ts,
            since: Instant::now(),
        };
        tracing::info!(device = %self.name, "richiesta di associazione inviata");
        self.net.ui(UiMsg::Pairing {
            device: self.name.clone(),
            code: self.code(ts),
            ask: false,
        });
    }

    async fn on_pair(&mut self, p: &Packet) {
        let pair = p.body.get("pair").and_then(Value::as_bool).unwrap_or(false);
        let ts = p.body.get("timestamp").and_then(Value::as_u64);
        if pair {
            match self.pair {
                Pair::RequestedByUs { ts, .. } => {
                    if self.net.opts.confirm {
                        self.pair = Pair::Confirm {
                            ts,
                            since: Instant::now(),
                        };
                        self.net.ui(UiMsg::Pairing {
                            device: self.name.clone(),
                            code: self.code(ts),
                            ask: true,
                        });
                    } else {
                        self.pin().await;
                    }
                }
                Pair::Confirm { .. } => {}
                Pair::Paired => {
                    // Il computer ha perso il certificato: rispondiamo solo a
                    // una richiesta nuova, mai a una risposta.
                    if ts.is_some() {
                        self.send_pair(true, None).await;
                    }
                }
                Pair::NotPaired | Pair::RequestedByPeer { .. } => {
                    let Some(ts) = ts else {
                        self.send_pair(false, None).await;
                        return;
                    };
                    if matches!(self.pair, Pair::RequestedByPeer { ts: t, .. } if t == ts) {
                        return;
                    }
                    if ts.abs_diff(proto::now_secs()) > MAX_CLOCK_SKEW {
                        self.send_pair(false, None).await;
                        self.net.status(
                            "Associazione rifiutata",
                            "Gli orologi del computer e di kerblam! sono troppo diversi.",
                        );
                        return;
                    }
                    self.pair = Pair::RequestedByPeer {
                        ts,
                        since: Instant::now(),
                    };
                    if self.net.opts.confirm {
                        self.net.ui(UiMsg::Pairing {
                            device: self.name.clone(),
                            code: self.code(ts),
                            ask: true,
                        });
                    } else {
                        // kerblam! è uno schermo: accetta e mostra il codice,
                        // che l'utente confronta su Konnekta prima di confermare.
                        self.net.ui(UiMsg::Pairing {
                            device: self.name.clone(),
                            code: self.code(ts),
                            ask: false,
                        });
                        self.accept_peer().await;
                    }
                }
            }
        } else {
            match self.pair {
                Pair::RequestedByUs { since, .. }
                    if since.elapsed() < Duration::from_secs(2)
                        || since.elapsed() > PAIR_TIMEOUT - Duration::from_secs(3) =>
                {
                    // Troppo presto per essere una persona: Konnekta limita le
                    // richieste ravvicinate (30 s dopo una scaduta o interrotta).
                    self.pair = Pair::NotPaired;
                    self.net.ui(UiMsg::PairingDone);
                    self.pair_retry_at = Some(Instant::now() + PAIR_RETRY);
                    self.net.status(
                        format!("{} trovato", self.name),
                        "Nessuna risposta per ora: nuova richiesta tra 35 secondi (o premi P).",
                    );
                }
                Pair::RequestedByUs { .. } | Pair::Confirm { .. } => {
                    self.pair = Pair::NotPaired;
                    self.net.ui(UiMsg::PairingDone);
                    self.net.status(
                        "Associazione rifiutata",
                        format!(
                            "{} ha rifiutato l'associazione.\nPremi P per chiederla di nuovo.",
                            self.name
                        ),
                    );
                }
                Pair::RequestedByPeer { .. } => {
                    self.pair = Pair::NotPaired;
                    self.net.ui(UiMsg::PairingDone);
                }
                Pair::Paired => {
                    tracing::info!(device = %self.name, "associazione rimossa dal computer");
                    self.unpair().await;
                }
                Pair::NotPaired => {}
            }
        }
    }

    /// Konnekta ha chiesto: fissiamo il certificato e rispondiamo.
    async fn accept_peer(&mut self) {
        self.store_pin();
        self.send_pair(true, None).await;
        self.set_paired().await;
    }

    /// Konnekta ha accettato la nostra richiesta.
    async fn pin(&mut self) {
        self.store_pin();
        self.set_paired().await;
    }

    fn store_pin(&self) {
        let mut store = self.net.store.lock().unwrap();
        store.pin(
            &self.id,
            &self.name,
            &self.cert,
            self.addr.ip(),
            self.tcp_port,
        );
        // I permessi di cui kerblam! ha bisogno: Konnekta li applica grazie
        // alla sincronizzazione dei permessi (la modifica più recente vince)
        // e li mostra come avviso di sicurezza.
        let mut perms: BTreeSet<String> =
            DEFAULT_PERMISSIONS.iter().map(|s| s.to_string()).collect();
        let at = if self.net.opts.grant {
            perms.insert(PERM_DESKTOP.into());
            if self.net.opts.audio != AudioMode::Off {
                perms.insert(PERM_AUDIO.into());
            }
            proto::now_millis()
        } else {
            0
        };
        store.update(&self.id, |d| {
            d.permissions = perms;
            d.permissions_changed_at = at;
        });
    }

    async fn set_paired(&mut self) {
        self.pair = Pair::Paired;
        tracing::info!(device = %self.name, "associato");
        self.net.ui(UiMsg::PairingDone);
        self.net.toast(format!("Associato a {}", self.name));
        self.on_paired().await;
    }

    async fn on_paired(&mut self) {
        self.paired_flag.store(true, Ordering::Relaxed);
        self.net.store.lock().unwrap().update(&self.id, |d| {
            d.name = self.name.clone();
            d.last_address = Some(self.addr.ip());
            if self.tcp_port.is_some() {
                d.last_port = self.tcp_port;
            }
        });
        self.send_permissions().await;
        self.video_retry.after(Duration::from_millis(800));
        self.audio_retry.after(Duration::from_millis(800));
        self.net.status(
            format!("Collegato a {}", self.name),
            "Avvio della condivisione dello schermo…",
        );
    }

    async fn unpair(&mut self) {
        self.net.store.lock().unwrap().remove(&self.id);
        self.paired_flag.store(false, Ordering::Relaxed);
        self.pair = Pair::NotPaired;
        self.stop_all(false).await;
        self.net.status(
            "Associazione rimossa",
            format!(
                "{} ha rimosso kerblam!.\nPremi P per chiedere di nuovo l'associazione.",
                self.name
            ),
        );
    }

    // --- permessi ---------------------------------------------------------------

    fn permissions(&self) -> (BTreeSet<String>, i64) {
        self.net
            .store
            .lock()
            .unwrap()
            .get(&self.id)
            .map(|d| (d.permissions.clone(), d.permissions_changed_at))
            .unwrap_or_default()
    }

    fn allowed(&self, perm: &str) -> bool {
        self.permissions().0.contains(perm)
    }

    async fn send_permissions(&self) {
        let (perms, at) = self.permissions();
        self.send(Packet::new(
            proto::PERMISSIONS,
            json!({ "permissions": perms, "changedAt": at }),
        ))
        .await;
    }

    /// Stesse regole di Konnekta: vince la modifica più recente; se nessuno
    /// dei due ha mai modificato, l'unione.
    async fn on_permissions(&mut self, p: &Packet) {
        let theirs_at = p.body.get("changedAt").and_then(Value::as_i64).unwrap_or(0);
        let theirs: BTreeSet<String> = p
            .body
            .get("permissions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let (mine, mine_at) = self.permissions();
        if mine == theirs {
            if theirs_at > mine_at {
                self.net
                    .store
                    .lock()
                    .unwrap()
                    .update(&self.id, |d| d.permissions_changed_at = theirs_at);
            }
            return;
        }
        let (set, at) = match (mine_at, theirs_at) {
            (0, 0) => (&mine | &theirs, proto::now_millis()),
            (a, b) if b > a => (theirs, b),
            _ => {
                self.send_permissions().await;
                return;
            }
        };
        let had_desktop = mine.contains(PERM_DESKTOP);
        self.net.store.lock().unwrap().update(&self.id, |d| {
            d.permissions = set.clone();
            d.permissions_changed_at = at;
        });
        tracing::info!(device = %self.name, ?set, "permessi aggiornati dal computer");
        if mine_at == 0 && theirs_at == 0 {
            self.send_permissions().await;
        }
        if had_desktop && !set.contains(PERM_DESKTOP) {
            self.stop_video(true).await;
        }
        if !set.contains(PERM_AUDIO) {
            self.stop_audio(true).await;
        }
        self.hint_shown = false;
        if self.video.is_none() {
            self.video_retry.now();
        }
        if self.audio.is_none() {
            self.audio_retry.now();
        }
    }

    // --- flussi -----------------------------------------------------------------

    fn current_video_kind(&self) -> Kind {
        match self.video_mode {
            VideoMode::Extend => Kind::Extend,
            VideoMode::Mirror => Kind::Desktop,
        }
    }

    async fn request(&mut self, kind: Kind) {
        let o = &self.net.opts;
        let params = match kind {
            Kind::Desktop | Kind::Extend => StreamParams {
                codec: "h264".into(),
                width: o.width,
                height: o.height,
                fps: self.net.fps.load(Ordering::Relaxed),
                ..Default::default()
            },
            Kind::Audio => StreamParams {
                codec: "pcm_s16le".into(),
                sample_rate: crate::media::SAMPLE_RATE as u32,
                channels: crate::media::CHANNELS,
                source: (o.audio == AudioMode::Screen).then(|| "screen".into()),
                ..Default::default()
            },
        };
        let session = uuid::Uuid::new_v4().simple().to_string();
        let msg = StreamMessage {
            action: "request".into(),
            session: session.clone(),
            port: None,
            params,
            reason: None,
            missing: vec![],
            fix: vec![],
        };
        tracing::info!(device = %self.name, ?kind, "richiesta del flusso");
        self.send(Packet::new(kind.packet_type(), &msg)).await;
        let s = Session {
            id: session,
            kind,
            since: Instant::now(),
            offered: false,
            live: false,
            task: None,
        };
        if kind.is_video() {
            self.video = Some(s);
            self.video_retry.at = None;
        } else {
            self.audio = Some(s);
            self.audio_retry.at = None;
        }
    }

    async fn send_stop(&self, kind: Kind, session: &str) {
        let msg = StreamMessage {
            action: "stop".into(),
            session: session.into(),
            port: None,
            params: StreamParams::default(),
            reason: Some("stopped by user".into()),
            missing: vec![],
            fix: vec![],
        };
        self.send(Packet::new(kind.packet_type(), &msg)).await;
    }

    async fn stop_video(&mut self, notify: bool) {
        if let Some(s) = self.video.take() {
            if notify {
                self.send_stop(s.kind, &s.id).await;
            }
            let _ = self.net.video_tx.send(VideoMsg::End).await;
        }
    }

    async fn stop_audio(&mut self, notify: bool) {
        if let Some(s) = self.audio.take() {
            if notify {
                self.send_stop(s.kind, &s.id).await;
            }
            self.net.shared.clear_audio();
        }
    }

    async fn stop_all(&mut self, notify: bool) {
        self.stop_video(notify).await;
        self.stop_audio(notify).await;
        if self.net.release_screen(&self.id, self.link_id) {
            let _ = self.net.video_tx.send(VideoMsg::End).await;
            self.net.shared.clear_audio();
        }
    }

    async fn on_stream(&mut self, kind: Kind, p: &Packet) {
        let Ok(m) = p.body_as::<StreamMessage>() else {
            return;
        };
        let slot = if kind.is_video() {
            &mut self.video
        } else {
            &mut self.audio
        };
        let matches = slot
            .as_ref()
            .is_some_and(|s| s.id == m.session && s.kind == kind);
        match m.action.as_str() {
            "offer" => {
                if !matches {
                    tracing::debug!(?kind, "offerta per una sessione sconosciuta");
                    return;
                }
                let Some(port) = m.port else { return };
                let s = slot.as_mut().unwrap();
                s.offered = true;
                let addr = SocketAddr::new(self.addr.ip(), port);
                let task = tokio::spawn(stream_task(
                    self.net.clone(),
                    addr,
                    self.cert.clone(),
                    kind,
                    m.session.clone(),
                    self.ev_tx.clone(),
                ));
                s.task = Some(task.abort_handle());
                tracing::info!(?kind, codec = %m.params.codec, port, "flusso offerto");
            }
            "stop" => {
                if !matches {
                    return;
                }
                let was_live = slot.as_ref().is_some_and(|s| s.live);
                *slot = None;
                if kind.is_video() {
                    let _ = self.net.video_tx.send(VideoMsg::End).await;
                } else {
                    self.net.shared.clear_audio();
                }
                let reason = m.reason.clone().unwrap_or_default();
                tracing::info!(?kind, %reason, "flusso fermato dal computer");
                if !m.missing.is_empty() {
                    let mut detail = format!("Sul computer manca: {}", m.missing.join(", "));
                    if !m.fix.is_empty() {
                        detail.push_str(&format!("\nPer installarlo: {}", m.fix.join("  ;  ")));
                    }
                    self.net.status("Manca qualcosa sul computer", detail);
                    self.retry_for(kind).after(Duration::from_secs(30));
                    return;
                }
                if reason == "stopped by user" {
                    if kind.is_video() {
                        self.video_held = true;
                        self.net.status(
                            "Condivisione fermata",
                            format!(
                                "{} ha fermato la condivisione.\nPremi R per riprenderla.",
                                self.name
                            ),
                        );
                    }
                    return;
                }
                if kind == Kind::Extend && !was_live {
                    // Il monitor virtuale serve Hyprland o Sway: altrimenti
                    // si mostra lo schermo così com'è.
                    self.video_mode = VideoMode::Mirror;
                    self.net.toast(format!(
                        "Monitor virtuale non disponibile ({}): duplico lo schermo",
                        short(&reason)
                    ));
                    self.video_retry.after(Duration::from_secs(1));
                    return;
                }
                if !reason.is_empty() && kind.is_video() {
                    self.net
                        .status("Condivisione interrotta", short(&reason).to_string());
                }
                self.retry_for(kind).backoff();
            }
            _ => {}
        }
    }

    fn retry_for(&mut self, kind: Kind) -> &mut Retry {
        if kind.is_video() {
            &mut self.video_retry
        } else {
            &mut self.audio_retry
        }
    }

    async fn on_event(&mut self, e: LinkEvent) {
        match e {
            LinkEvent::Live { session } => {
                for (s, r) in [
                    (&mut self.video, &mut self.video_retry),
                    (&mut self.audio, &mut self.audio_retry),
                ] {
                    if let Some(s) = s.as_mut()
                        && s.id == session
                    {
                        s.live = true;
                        r.failures = 0;
                        if s.kind.is_video() {
                            self.hint_shown = false;
                        }
                    }
                }
            }
            LinkEvent::Ended { session, error } => {
                let kind = if self.video.as_ref().is_some_and(|s| s.id == session) {
                    Kind::Desktop
                } else if self.audio.as_ref().is_some_and(|s| s.id == session) {
                    Kind::Audio
                } else {
                    return;
                };
                if let Some(e) = &error {
                    tracing::info!("flusso terminato: {e}");
                }
                if kind.is_video() {
                    self.stop_video(true).await;
                    if let Some(e) = error {
                        self.net.status("Video interrotto", short(&e).to_string());
                    }
                    self.video_retry.backoff();
                } else {
                    self.stop_audio(true).await;
                    self.audio_retry.backoff();
                }
            }
        }
    }

    async fn on_command(&mut self, c: LinkCmd) {
        match c {
            LinkCmd::AcceptPair => match self.pair {
                Pair::Confirm { .. } => self.pin().await,
                Pair::RequestedByPeer { .. } => self.accept_peer().await,
                _ => {}
            },
            LinkCmd::RejectPair => {
                if self.pair.since().is_some() {
                    self.send_pair(false, None).await;
                    self.pair = Pair::NotPaired;
                    self.net.ui(UiMsg::PairingDone);
                    self.net
                        .status("Associazione rifiutata", "Premi P per chiederla di nuovo.");
                }
            }
            LinkCmd::RequestPair => {
                if self.pair == Pair::NotPaired {
                    self.request_pair().await;
                }
            }
            LinkCmd::Restart => {
                self.video_mode = *self.net.mode.lock().unwrap();
                if self.pair == Pair::Paired {
                    self.stop_video(true).await;
                    self.video_held = false;
                    self.video_retry.failures = 0;
                    self.video_retry.after(Duration::from_millis(500));
                }
            }
            LinkCmd::Resume => {
                if self.pair == Pair::Paired {
                    self.video_held = false;
                    self.hint_shown = false;
                    self.video_retry.failures = 0;
                    self.audio_retry.failures = 0;
                    if self.video.is_none() {
                        self.video_retry.now();
                    }
                    if self.audio.is_none() {
                        self.audio_retry.now();
                    }
                }
            }
            LinkCmd::Close => {}
        }
    }

    async fn on_packet(&mut self, p: Packet) {
        match p.packet_type.as_str() {
            proto::PAIR => return self.on_pair(&p).await,
            proto::IDENTITY => return,
            _ => {}
        }
        if self.pair != Pair::Paired {
            return;
        }
        match p.packet_type.as_str() {
            proto::PERMISSIONS => self.on_permissions(&p).await,
            t => {
                if let Some(kind) = Kind::from_type(t) {
                    self.on_stream(kind, &p).await;
                } else {
                    tracing::trace!(packet = %t, "ignorato");
                }
            }
        }
    }

    async fn tick(&mut self) {
        // Associazione.
        if let Some(since) = self.pair.since()
            && since.elapsed() > PAIR_TIMEOUT
        {
            let ours = matches!(self.pair, Pair::RequestedByUs { .. });
            self.send_pair(false, None).await;
            self.pair = Pair::NotPaired;
            self.net.ui(UiMsg::PairingDone);
            if ours {
                self.pair_retry_at = Some(Instant::now() + PAIR_RETRY);
                self.net.status(
                    "Associazione scaduta",
                    format!(
                        "Nessuna risposta da {}: nuova richiesta tra poco (o premi P).",
                        self.name
                    ),
                );
            }
        }
        if self.pair == Pair::NotPaired && self.pair_retry_at.is_some_and(|t| Instant::now() >= t) {
            self.pair_retry_at = None;
            self.request_pair().await;
        }
        if self.pair != Pair::Paired {
            return;
        }
        if !self.net.claim_screen(&self.id, self.link_id) {
            return;
        }

        // Richieste senza risposta: probabilmente manca un permesso.
        let mut unanswered = Vec::new();
        for s in [&self.video, &self.audio].into_iter().flatten() {
            if !s.offered && s.since.elapsed() > OFFER_TIMEOUT {
                unanswered.push(s.kind);
            }
        }
        for kind in unanswered {
            if kind.is_video() {
                self.video = None;
            } else {
                self.audio = None;
            }
            self.retry_for(kind).after(Duration::from_secs(15));
            if !self.hint_shown && kind.is_video() {
                self.hint_shown = true;
                self.net.status(
                    format!("{} non condivide lo schermo", self.name),
                    format!(
                        "In Konnekta apri {} e attiva i permessi \"Remote desktop\" e \"System audio\".",
                        self.net.opts.name
                    ),
                );
            }
        }

        if self.video.is_none() && !self.video_held && self.video_retry.due() {
            if self.allowed(PERM_DESKTOP) {
                let kind = self.current_video_kind();
                self.request(kind).await;
                if !self.net.shared.video_live.load(Ordering::Relaxed) {
                    self.net.status(
                        format!("Collegato a {}", self.name),
                        format!("Richiesta dello schermo ({})…", self.video_mode.label()),
                    );
                }
            } else {
                self.video_retry.after(Duration::from_secs(5));
                if !self.hint_shown {
                    self.hint_shown = true;
                    self.net.status(
                        format!("Collegato a {}", self.name),
                        format!(
                            "Per vedere lo schermo, in Konnekta concedi a {} il permesso \"Remote desktop\".",
                            self.net.opts.name
                        ),
                    );
                }
            }
        }
        if self.net.opts.audio != AudioMode::Off
            && self.audio.is_none()
            && !self.video_held
            && self.audio_retry.due()
        {
            if self.allowed(PERM_AUDIO) {
                self.request(Kind::Audio).await;
            } else {
                self.audio_retry.after(Duration::from_secs(5));
            }
        }
    }
}

/// Riceve un flusso sul canale TLS laterale annunciato dal computer.
async fn stream_task(
    net: Arc<Net>,
    addr: SocketAddr,
    cert: Vec<u8>,
    kind: Kind,
    session: String,
    ev: mpsc::UnboundedSender<LinkEvent>,
) {
    let r: Result<()> = async {
        let tcp = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpStream::connect(addr))
            .await
            .context("canale: tempo scaduto")??;
        let _ = tcp.set_nodelay(true);
        let connector =
            TlsConnector::from(crypto::client_config(&net.local, Expect::Pinned(cert))?);
        let mut tls = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            connector.connect(ServerName::IpAddress(addr.ip().into()), tcp),
        )
        .await
        .context("canale TLS: tempo scaduto")??;
        if kind.is_video() {
            let _ = net.video_tx.send(VideoMsg::Reset).await;
        }
        let mut live = false;
        while let Some(f) = proto::read_frame(&mut tls).await? {
            if !live {
                live = true;
                let _ = ev.send(LinkEvent::Live {
                    session: session.clone(),
                });
            }
            match f.kind {
                proto::FRAME_VIDEO => {
                    if net.video_tx.send(VideoMsg::Data(f.data)).await.is_err() {
                        break;
                    }
                }
                proto::FRAME_AUDIO => net.shared.push_audio(&f.data),
                proto::FRAME_CONTROL => {
                    if let Ok(v) = serde_json::from_slice::<Value>(&f.data)
                        && let Some(q) = v.get("quality")
                    {
                        tracing::info!(quality = %q, "qualità del video");
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    .await;
    let _ = ev.send(LinkEvent::Ended {
        session,
        error: r.err().map(|e| format!("{e:#}")),
    });
}

// --- utilità di rete ---------------------------------------------------------

fn short(s: &str) -> &str {
    let s = s.trim();
    match s.char_indices().nth(160) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

async fn bind_tcp() -> Result<TcpListener> {
    for port in proto::TCP_PORTS {
        if let Ok(l) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            return Ok(l);
        }
    }
    Ok(TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?)
}

fn bind_udp(addr: SocketAddr) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.set_broadcast(true)?;
    s.set_nonblocking(true)?;
    s.bind(&addr.into())?;
    UdpSocket::from_std(s.into())
}

fn tune_socket(tcp: &TcpStream) {
    let _ = tcp.set_nodelay(true);
    let ka = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(5));
    let _ = socket2::SockRef::from(tcp).set_tcp_keepalive(&ka);
}

fn local_ipv4s() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) => Some(a.ip),
            _ => None,
        })
        .collect()
}

/// Broadcast globale più quello di ogni interfaccia.
fn broadcast_targets() -> Vec<IpAddr> {
    let mut out = vec![IpAddr::V4(Ipv4Addr::BROADCAST)];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = &i.addr
            && !i.is_loopback()
            && let Some(b) = a.broadcast
            && !out.contains(&IpAddr::V4(b))
        {
            out.push(IpAddr::V4(b));
        }
    }
    out
}

/// Un annuncio di un computer Konnekta: (id, indirizzo TCP).
fn parse_announcement(data: &[u8], from: SocketAddr) -> Option<(String, SocketAddr)> {
    if data.len() > proto::MAX_IDENTITY_LEN {
        return None;
    }
    let p = Packet::from_line(data).ok()?;
    if p.packet_type != proto::IDENTITY {
        return None;
    }
    let id: Identity = p.body_as().ok()?;
    id.validate().ok()?;
    if !matches!(id.device_type.as_str(), "desktop" | "laptop") {
        return None;
    }
    let port = id.tcp_port?;
    if port < 1024 {
        return None;
    }
    Some((id.device_id, SocketAddr::new(from.ip(), port)))
}

fn parse_host_port(s: &str) -> (String, u16) {
    let default = *proto::TCP_PORTS.start();
    if let Ok(a) = s.parse::<SocketAddr>() {
        return (a.ip().to_string(), a.port());
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_owned(), p.parse().unwrap_or(default)),
        _ => (s.trim_matches(['[', ']']).to_owned(), default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port() {
        assert_eq!(parse_host_port("pc.local"), ("pc.local".into(), 17160));
        assert_eq!(
            parse_host_port("10.0.0.2:17161"),
            ("10.0.0.2".into(), 17161)
        );
        assert_eq!(parse_host_port("[::1]:17162"), ("::1".into(), 17162));
    }

    #[test]
    fn announcements_of_computers_only() {
        let from: SocketAddr = "192.168.1.9:5000".parse().unwrap();
        let pc = Packet::new(
            proto::IDENTITY,
            json!({"deviceId":"0123456789abcdef0123456789abcdef","deviceName":"PC","deviceType":"desktop","protocolVersion":1,"tcpPort":17160}),
        );
        let (id, addr) = parse_announcement(&pc.to_line(), from).unwrap();
        assert_eq!(id, "0123456789abcdef0123456789abcdef");
        assert_eq!(addr.port(), 17160);
        let phone = Packet::new(
            proto::IDENTITY,
            json!({"deviceId":"0123456789abcdef0123456789abcdef","deviceName":"P","deviceType":"phone","protocolVersion":1,"tcpPort":17160}),
        );
        assert!(parse_announcement(&phone.to_line(), from).is_none());
    }

    #[test]
    fn retry_backoff_grows_and_caps() {
        let mut r = Retry::default();
        r.backoff();
        r.backoff();
        r.backoff();
        r.backoff();
        r.backoff();
        r.backoff();
        let wait = r.at.unwrap() - Instant::now();
        assert!(wait <= Duration::from_secs(30));
        assert!(wait > Duration::from_secs(25));
    }
}
