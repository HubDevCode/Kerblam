//! Lo schermo: animazione di avvio, video a schermo intero (texture YUV
//! scalata dalla GPU), schermate di stato e codice di associazione, barra dei
//! comandi, modifica del nome, audio via SDL.

use crate::art::Painter;
use crate::media::{CHANNELS, SAMPLE_RATE, Shared};
use crate::splash::Splash;
use crate::store::Remember;
use anyhow::{Result, anyhow};
use fontdue::{Font, FontSettings};
use sdl2::audio::{AudioCallback, AudioSpecDesired};
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::Keycode;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Texture};
use sdl2::video::FullscreenType;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// Dalla rete all'interfaccia.
#[derive(Debug, Clone)]
pub enum UiMsg {
    Status {
        title: String,
        detail: String,
    },
    /// Codice da mostrare; `ask`: serve Invio per accettare.
    Pairing {
        device: String,
        code: String,
        ask: bool,
    },
    PairingDone,
    Toast(String),
}

/// Dall'interfaccia alla rete.
#[derive(Debug, Clone)]
pub enum Command {
    AcceptPair,
    RejectPair,
    ToggleMode,
    Resume,
    Fps(FpsMode),
    /// Nuovo nome con cui comparire in Konnekta.
    Rename(String),
    /// Per quanto ricordare un computer scollegato.
    Remember(Remember),
    /// Dimentica subito tutti i computer associati.
    Forget,
}

/// Quante immagini al secondo mostrare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FpsMode {
    /// Ogni immagine appena arriva, senza limite.
    #[default]
    #[serde(rename = "dinamico")]
    Dynamic,
    #[serde(rename = "24")]
    F24,
    #[serde(rename = "30")]
    F30,
    #[serde(rename = "60")]
    F60,
}

impl FpsMode {
    /// Per `--fps`: `dinamico` (o `auto`, `0`) oppure un numero.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "dinamico" | "dinamici" | "dynamic" | "auto" | "0" => Ok(Self::Dynamic),
            n => match n.parse::<u32>() {
                Ok(n) if n < 27 => Ok(Self::F24),
                Ok(n) if n < 50 => Ok(Self::F30),
                Ok(_) => Ok(Self::F60),
                Err(_) => Err("valori ammessi: dinamico, 24, 30, 60".into()),
            },
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dynamic => Self::F24,
            Self::F24 => Self::F30,
            Self::F30 => Self::F60,
            Self::F60 => Self::Dynamic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dynamic => "Fps dinamici",
            Self::F24 => "24 fps",
            Self::F30 => "30 fps",
            Self::F60 => "60 fps",
        }
    }

    /// Immagini al secondo chieste a Konnekta, che ne manda 30 o 60: i 24
    /// li ottiene kerblam! mostrandone meno.
    pub fn request(self) -> u32 {
        match self {
            Self::F24 | Self::F30 => 30,
            Self::Dynamic | Self::F60 => 60,
        }
    }

    /// Tempo minimo fra due immagini mostrate (`None`: nessun limite).
    fn interval(self) -> Option<Duration> {
        let n = match self {
            Self::Dynamic => return None,
            Self::F24 => 24,
            Self::F30 => 30,
            Self::F60 => 60,
        };
        Some(Duration::from_secs(1) / n)
    }
}

pub struct UiOptions {
    pub windowed: bool,
    pub name: String,
    pub display: i32,
    pub fps: FpsMode,
    pub remember: Remember,
    /// L'animazione di avvio.
    pub splash: bool,
    /// I suoni dell'animazione di avvio.
    pub splash_sound: bool,
    /// Dove salvare le scelte fatte dal menu.
    pub data_dir: std::path::PathBuf,
}

const TOAST_TIME: Duration = Duration::from_secs(4);
const MENU_TIME: Duration = Duration::from_secs(6);
/// Il secondo "Dimentica" deve arrivare entro questo tempo.
const FORGET_CONFIRM: Duration = Duration::from_secs(4);

/// I pulsanti della barra dei comandi (tocco, clic o telecomando).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Mode,
    Fps,
    Resume,
    Name,
    Remember,
    Forget,
    Quit,
    Accept,
    Reject,
}

impl Action {
    fn label(self, s: &State) -> &'static str {
        match self {
            Action::Mode => "Modalità",
            Action::Fps => s.fps.label(),
            Action::Resume => "Riprendi",
            Action::Name => "Nome",
            Action::Remember => s.remember.label(),
            Action::Forget => "Dimentica",
            Action::Quit => "Esci",
            Action::Accept => "Accetta",
            Action::Reject => "Rifiuta",
        }
    }
}

fn menu_actions(asking: bool) -> &'static [Action] {
    if asking {
        &[Action::Accept, Action::Reject]
    } else {
        &[
            Action::Mode,
            Action::Fps,
            Action::Resume,
            Action::Name,
            Action::Remember,
            Action::Forget,
            Action::Quit,
        ]
    }
}

/// Rettangoli `(x, y, w, h)` degli `n` pulsanti su uno schermo `ww`x`wh`:
/// una riga, o due se sono più di cinque.
fn menu_rects(ww: u32, wh: u32, n: usize) -> Vec<(f32, f32, f32, f32)> {
    let (w, h) = (ww as f32, wh as f32);
    let unit = h.min(w * 9.0 / 16.0);
    let per_row = if n > 5 { n.div_ceil(2) } else { n.max(1) };
    let rows = n.div_ceil(per_row).max(1);
    let (bh, gap) = (unit * if rows > 1 { 0.095 } else { 0.11 }, unit * 0.025);
    let gaps = gap * (per_row - 1) as f32;
    let bw = ((w * 0.92 - gaps) / per_row as f32).min(unit * 0.42);
    let bottom = h - unit * 0.16 - bh;
    (0..n)
        .map(|i| {
            let (row, col) = (i / per_row, i % per_row);
            let in_row = (n - row * per_row).min(per_row);
            let x0 = (w - (bw * in_row as f32 + gap * (in_row - 1) as f32)) / 2.0;
            let y = bottom - (rows - 1 - row) as f32 * (bh + gap);
            (x0 + col as f32 * (bw + gap), y, bw, bh)
        })
        .collect()
}

struct Menu {
    sel: usize,
    since: Instant,
}

struct Player {
    shared: Arc<Shared>,
}

impl AudioCallback for Player {
    type Channel = i16;

    fn callback(&mut self, out: &mut [i16]) {
        let mut q = self.shared.audio.lock().unwrap();
        let mut fx = self.shared.sfx.lock().unwrap();
        for s in out.iter_mut() {
            let a = q.pop_front().unwrap_or(0);
            *s = a.saturating_add(fx.pop_front().unwrap_or(0));
        }
    }
}

#[derive(Default)]
struct State {
    title: String,
    detail: String,
    pairing: Option<(String, String, bool)>,
    toast: Option<(String, Instant)>,
    menu: Option<Menu>,
    fps: FpsMode,
    remember: Remember,
    /// Il nome con cui kerblam! compare in Konnekta.
    name: String,
    /// Il nome che si sta scrivendo.
    editing: Option<String>,
    /// Quando è stato premuto il primo "Dimentica".
    forget_armed: Option<Instant>,
}

impl State {
    fn asking(&self) -> bool {
        self.pairing.as_ref().is_some_and(|p| p.2)
    }

    fn toast(&mut self, t: impl Into<String>) {
        self.toast = Some((t.into(), Instant::now()));
    }
}

/// Passa all'opzione degli fps successiva, la salva e la manda alla rete.
fn cycle_fps(state: &mut State, cmd: &UnboundedSender<Command>, opts: &UiOptions) {
    state.fps = state.fps.next();
    tracing::info!(fps = ?state.fps, "immagini al secondo");
    let fps = state.fps;
    crate::store::update_settings(&opts.data_dir, |s| s.fps = Some(fps));
    state.toast(format!("Immagini al secondo: {}", state.fps.label()));
    let _ = cmd.send(Command::Fps(state.fps));
}

/// Per quanto ricordare un computer scollegato: 5, 10, 30, 60 min, sempre.
fn cycle_remember(state: &mut State, cmd: &UnboundedSender<Command>, opts: &UiOptions) {
    state.remember = state.remember.next();
    let r = state.remember;
    tracing::info!(remember = ?r, "ricorda i computer scollegati");
    crate::store::update_settings(&opts.data_dir, |s| s.remember = Some(r));
    state.toast(match r.millis() {
        Some(ms) => format!(
            "Un computer scollegato da più di {} min dovrà rifare l'associazione",
            ms / 60_000
        ),
        None => "I computer associati vengono ricordati sempre".to_string(),
    });
    let _ = cmd.send(Command::Remember(r));
}

/// "Dimentica" va premuto due volte: dopo serve di nuovo il codice.
fn forget(state: &mut State, cmd: &UnboundedSender<Command>) {
    if state
        .forget_armed
        .is_some_and(|t| t.elapsed() < FORGET_CONFIRM)
    {
        state.forget_armed = None;
        let _ = cmd.send(Command::Forget);
    } else {
        state.forget_armed = Some(Instant::now());
        state.toast("Premi di nuovo Dimentica (o D) per dimenticare i computer associati");
    }
}

fn start_editing(state: &mut State, video: &sdl2::VideoSubsystem) {
    state.menu = None;
    state.editing = Some(state.name.clone());
    video.text_input().start();
}

/// Fine della modifica del nome: con `save` il nuovo nome (vuoto: uno
/// casuale nuovo) viene salvato e mandato a Konnekta.
fn finish_editing(
    state: &mut State,
    save: bool,
    video: &sdl2::VideoSubsystem,
    canvas: &mut sdl2::render::Canvas<sdl2::video::Window>,
    cmd: &UnboundedSender<Command>,
    opts: &UiOptions,
) {
    video.text_input().stop();
    let Some(text) = state.editing.take() else {
        return;
    };
    if !save {
        return;
    }
    let name = match text.trim() {
        "" => crate::store::random_name(),
        n => n.to_owned(),
    };
    if !crate::store::valid_name(&name) || name == state.name {
        return;
    }
    tracing::info!(%name, "nome cambiato dal menu");
    state.name = name.clone();
    let n = name.clone();
    crate::store::update_settings(&opts.data_dir, |s| s.name = Some(n));
    let _ = canvas.window_mut().set_title(&name);
    state.toast(format!(
        "Ora ti chiami «{name}»: Konnekta lo vede tra un attimo"
    ));
    let _ = cmd.send(Command::Rename(name));
}

/// Esegue un pulsante; `true` se si deve uscire.
fn act(
    a: Action,
    state: &mut State,
    cmd: &UnboundedSender<Command>,
    opts: &UiOptions,
    video: &sdl2::VideoSubsystem,
) -> bool {
    let c = match a {
        Action::Quit => {
            tracing::info!("uscita dalla barra dei comandi");
            return true;
        }
        Action::Fps => {
            cycle_fps(state, cmd, opts);
            return false;
        }
        Action::Remember => {
            cycle_remember(state, cmd, opts);
            return false;
        }
        Action::Forget => {
            forget(state, cmd);
            return false;
        }
        Action::Name => {
            start_editing(state, video);
            return false;
        }
        Action::Mode => Command::ToggleMode,
        Action::Resume => Command::Resume,
        Action::Accept => Command::AcceptPair,
        Action::Reject => Command::RejectPair,
    };
    let _ = cmd.send(c);
    false
}

pub fn run(
    sdl: sdl2::Sdl,
    video: sdl2::VideoSubsystem,
    shared: Arc<Shared>,
    rx: std::sync::mpsc::Receiver<UiMsg>,
    cmd: UnboundedSender<Command>,
    opts: UiOptions,
) -> Result<()> {
    sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "1");
    sdl2::hint::set("SDL_VIDEO_MINIMIZE_ON_FOCUS_LOSS", "0");
    // Android: il tasto Indietro arriva come AC_BACK invece di chiudere l'app.
    sdl2::hint::set("SDL_ANDROID_TRAP_BACK_BUTTON", "1");
    let bounds = video
        .display_bounds(opts.display)
        .map_err(|e| anyhow!("display: {e}"))?;
    let mut wb = if opts.windowed {
        video.window(
            &opts.name,
            (bounds.width() / 2).max(640),
            (bounds.height() / 2).max(360),
        )
    } else {
        video.window(&opts.name, bounds.width(), bounds.height())
    };
    wb.position(bounds.x(), bounds.y());
    if opts.windowed {
        wb.resizable().position_centered();
    } else {
        wb.fullscreen_desktop();
    }
    let mut window = wb.build()?;
    // L'icona della finestra: il pacco dei dati.
    let mut icon = crate::art::render_icon(128, |_| true);
    if let Ok(surface) =
        sdl2::surface::Surface::from_data(&mut icon.buf, 128, 128, 128 * 4, PixelFormatEnum::RGBA32)
    {
        window.set_icon(surface);
    }
    // Il testo si scrive solo mentre si modifica il nome (su Android apre la
    // tastiera).
    video.text_input().stop();
    let mut canvas = window.into_canvas().accelerated().present_vsync().build()?;
    let tc = canvas.texture_creator();
    sdl.mouse().show_cursor(opts.windowed);

    let audio = sdl.audio().map_err(|e| anyhow!("audio: {e}"))?;
    let spec = AudioSpecDesired {
        freq: Some(SAMPLE_RATE),
        channels: Some(CHANNELS),
        samples: Some(512),
    };
    let device = audio
        .open_playback(None, &spec, |_| Player {
            shared: shared.clone(),
        })
        .map_err(|e| anyhow!("uscita audio: {e}"))?;
    device.resume();

    let mut text = TextRenderer::new();
    let mut pump = sdl.event_pump().map_err(|e| anyhow!("{e}"))?;
    let mut state = State {
        title: "kerblam!".into(),
        detail: "Avvio…".into(),
        fps: opts.fps,
        remember: opts.remember,
        name: opts.name.clone(),
        ..Default::default()
    };
    let mut splash = if opts.splash {
        let (ww, wh) = canvas.output_size().unwrap_or((1280, 720));
        let sound = opts.splash_sound.then(|| shared.clone());
        match Splash::new(&tc, &mut text, ww, wh, &opts.name, sound) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!("animazione di avvio: {e:#}");
                None
            }
        }
    } else {
        None
    };
    let mut video_tex: Option<(Texture, usize, usize)> = None;
    let mut overlay: Option<Texture> = None;
    let mut dirty = true;
    let mut last_size = (0, 0);
    let mut was_live = false;
    // Quando si può mostrare la prossima immagine (fps a limite fisso).
    let mut next_show = Instant::now();

    'main: loop {
        for ev in pump.poll_iter() {
            match ev {
                Event::Quit { .. } => {
                    tracing::info!("finestra chiusa");
                    break 'main;
                }
                Event::Window {
                    win_event: WindowEvent::SizeChanged(..) | WindowEvent::Exposed,
                    ..
                } => dirty = true,
                // Android può perdere il contesto GL (app in secondo piano):
                // le texture vanno rifatte.
                Event::RenderTargetsReset { .. } | Event::RenderDeviceReset { .. } => {
                    video_tex = None;
                    overlay = None;
                    splash = None;
                    dirty = true;
                }
                // Un tasto o un tocco salta l'animazione di avvio.
                Event::KeyDown { .. } | Event::MouseButtonDown { .. } if splash.is_some() => {
                    if let Some(s) = splash.as_mut() {
                        s.skip();
                    }
                }
                // Modifica del nome: il testo arriva da TextInput.
                Event::TextInput { text: t, .. } if state.editing.is_some() => {
                    let e = state.editing.as_mut().unwrap();
                    for c in t.chars().filter(|c| !c.is_control()) {
                        if e.chars().count() < 64 {
                            e.push(c);
                        }
                    }
                    dirty = true;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } if state.editing.is_some() => {
                    match k {
                        Keycode::Backspace => {
                            state.editing.as_mut().unwrap().pop();
                        }
                        Keycode::Return | Keycode::KpEnter => {
                            finish_editing(&mut state, true, &video, &mut canvas, &cmd, &opts)
                        }
                        Keycode::Escape | Keycode::AcBack => {
                            finish_editing(&mut state, false, &video, &mut canvas, &cmd, &opts)
                        }
                        _ => {}
                    }
                    dirty = true;
                }
                // Un tocco riapre la tastiera, se Android l'ha chiusa.
                Event::MouseButtonDown { .. } if state.editing.is_some() => {
                    video.text_input().start();
                }
                // Clic o tocco (su Android i tocchi arrivano anche come clic).
                Event::MouseButtonDown { x, y, .. } => {
                    let (ow, oh) = canvas.output_size().unwrap_or((1, 1));
                    let (sw, sh) = canvas.window().size();
                    let (x, y) = (
                        x as f32 * ow as f32 / sw.max(1) as f32,
                        y as f32 * oh as f32 / sh.max(1) as f32,
                    );
                    if state.menu.is_some() {
                        let actions = menu_actions(state.asking());
                        let hit = menu_rects(ow, oh, actions.len()).iter().position(
                            |&(bx, by, bw, bh)| x >= bx && x < bx + bw && y >= by && y < by + bh,
                        );
                        state.menu = None;
                        if let Some(i) = hit
                            && act(actions[i], &mut state, &cmd, &opts, &video)
                        {
                            break 'main;
                        }
                    } else {
                        state.menu = Some(Menu {
                            sel: 0,
                            since: Instant::now(),
                        });
                    }
                    dirty = true;
                }
                // Barra dei comandi aperta: frecce, Invio/OK, Indietro.
                Event::KeyDown {
                    keycode: Some(k), ..
                } if state.menu.is_some()
                    && matches!(
                        k,
                        Keycode::Left
                            | Keycode::Right
                            | Keycode::Up
                            | Keycode::Down
                            | Keycode::Return
                            | Keycode::KpEnter
                            | Keycode::Select
                            | Keycode::Escape
                            | Keycode::AcBack
                            | Keycode::Menu
                    ) =>
                {
                    let actions = menu_actions(state.asking());
                    let n = actions.len();
                    let m = state.menu.as_mut().unwrap();
                    m.since = Instant::now();
                    m.sel = m.sel.min(n - 1);
                    match k {
                        Keycode::Left | Keycode::Up => m.sel = (m.sel + n - 1) % n,
                        Keycode::Right | Keycode::Down => m.sel = (m.sel + 1) % n,
                        Keycode::Return | Keycode::KpEnter | Keycode::Select => {
                            let a = actions[m.sel];
                            state.menu = None;
                            if act(a, &mut state, &cmd, &opts, &video) {
                                break 'main;
                            }
                        }
                        _ => state.menu = None,
                    }
                    dirty = true;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } => {
                    let asking = state.asking();
                    match k {
                        // Telecomando: OK o Menu apre la barra dei comandi.
                        Keycode::Select | Keycode::Menu => {
                            state.menu = Some(Menu {
                                sel: 0,
                                since: Instant::now(),
                            });
                            dirty = true;
                        }
                        Keycode::AcBack if asking => {
                            let _ = cmd.send(Command::RejectPair);
                        }
                        Keycode::AcBack => {
                            tracing::info!("uscita con Indietro");
                            break 'main;
                        }
                        Keycode::Q => {
                            tracing::info!("uscita con Q");
                            break 'main;
                        }
                        Keycode::Escape if asking => {
                            let _ = cmd.send(Command::RejectPair);
                        }
                        Keycode::Escape => {
                            tracing::info!("uscita con Esc");
                            break 'main;
                        }
                        Keycode::F | Keycode::F11 => {
                            let w = canvas.window_mut();
                            let fs = if w.fullscreen_state() == FullscreenType::Off {
                                FullscreenType::Desktop
                            } else {
                                FullscreenType::Off
                            };
                            let _ = w.set_fullscreen(fs);
                            sdl.mouse().show_cursor(fs == FullscreenType::Off);
                            dirty = true;
                        }
                        Keycode::Return | Keycode::KpEnter | Keycode::Y => {
                            let _ = cmd.send(Command::AcceptPair);
                        }
                        Keycode::N | Keycode::Backspace => {
                            let _ = cmd.send(Command::RejectPair);
                        }
                        Keycode::E => {
                            start_editing(&mut state, &video);
                            dirty = true;
                        }
                        Keycode::T => {
                            cycle_remember(&mut state, &cmd, &opts);
                            dirty = true;
                        }
                        Keycode::D => {
                            forget(&mut state, &cmd);
                            dirty = true;
                        }
                        Keycode::M => {
                            let _ = cmd.send(Command::ToggleMode);
                        }
                        Keycode::V => {
                            cycle_fps(&mut state, &cmd, &opts);
                            dirty = true;
                        }
                        Keycode::R => {
                            let _ = cmd.send(Command::Resume);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        while let Ok(m) = rx.try_recv() {
            match m {
                UiMsg::Status { title, detail } => {
                    state.title = title;
                    state.detail = detail;
                }
                UiMsg::Pairing { device, code, ask } => {
                    // Il codice va mostrato subito.
                    if let Some(s) = splash.as_mut() {
                        s.skip();
                    }
                    state.pairing = Some((device, code, ask));
                }
                UiMsg::PairingDone => state.pairing = None,
                UiMsg::Toast(t) => state.toast(t),
            }
            dirty = true;
        }
        if state
            .menu
            .as_ref()
            .is_some_and(|m| m.since.elapsed() > MENU_TIME)
        {
            state.menu = None;
            dirty = true;
        }
        if state
            .toast
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > TOAST_TIME)
        {
            state.toast = None;
            dirty = true;
        }
        let live = shared.video_live.load(Ordering::Relaxed);
        if live != was_live {
            was_live = live;
            dirty = true;
        }

        // Nuova immagine? Con un limite fisso si aspetta il suo turno: intanto
        // il decoder la sostituisce con quelle più nuove, si mostra l'ultima.
        let now = Instant::now();
        let turn = match state.fps.interval() {
            None => true,
            // Un po' di margine: il vsync non batte mai preciso al millisecondo.
            Some(_) => now + Duration::from_millis(3) >= next_show,
        };
        let new_frame = if turn {
            shared.frame.lock().unwrap().take()
        } else {
            None
        };
        if let Some(gap) = state.fps.interval()
            && new_frame.is_some()
        {
            next_show += gap;
            // Rimasti indietro (pausa, scatto della rete): si riparte da ora.
            if next_show + gap < now {
                next_show = now + gap;
            }
        }
        let fresh = new_frame.is_some();
        if let Some(f) = new_frame {
            let recreate =
                !matches!(&video_tex, Some((_, w, h)) if *w == f.width && *h == f.height);
            if recreate {
                video_tex = tc
                    .create_texture_streaming(
                        PixelFormatEnum::IYUV,
                        f.width as u32,
                        f.height as u32,
                    )
                    .ok()
                    .map(|t| (t, f.width, f.height));
            }
            if let Some((t, _, _)) = video_tex.as_mut() {
                let _ = t.update_yuv(None, &f.y, f.y_stride, &f.u, f.uv_stride, &f.v, f.uv_stride);
            }
        }

        let (ww, wh) = canvas.output_size().unwrap_or((1280, 720));
        if (ww, wh) != last_size {
            last_size = (ww, wh);
            dirty = true;
        }
        if splash.as_ref().is_some_and(|s| s.done()) {
            splash = None;
            dirty = true;
        }
        if !dirty && !fresh && splash.is_none() {
            // Niente di nuovo da mostrare: si aspetta un po' senza ridisegnare.
            std::thread::sleep(Duration::from_millis(if live { 2 } else { 15 }));
            continue;
        }
        if dirty {
            dirty = false;
            let show_screen = !live || state.pairing.is_some() || state.editing.is_some();
            overlay = if show_screen || state.toast.is_some() || state.menu.is_some() {
                let mut p = Painter::new(ww as usize, wh as usize);
                if show_screen {
                    draw_screen(&mut p, &mut text, &state);
                }
                if let Some(m) = &state.menu {
                    draw_menu(
                        &mut p,
                        &mut text,
                        menu_actions(state.asking()),
                        m.sel,
                        &state,
                    );
                }
                if let Some((t, _)) = &state.toast {
                    draw_toast(&mut p, &mut text, t);
                }
                if let Some(path) = std::env::var_os("KERBLAM_DUMP_OVERLAY") {
                    p.save_ppm(std::path::Path::new(&path));
                }
                tc.create_texture_streaming(PixelFormatEnum::RGBA32, ww, wh)
                    .ok()
                    .map(|mut t| {
                        let _ = t.update(None, &p.buf, ww as usize * 4);
                        t.set_blend_mode(BlendMode::Blend);
                        t
                    })
            } else {
                None
            };
        }

        if let Some(s) = splash.as_mut() {
            // L'animazione, con la schermata d'attesa che compare alla fine.
            s.draw(&mut canvas, ww, wh);
            let reveal = s.reveal();
            if let Some(o) = overlay.as_mut()
                && reveal > 0.0
            {
                o.set_alpha_mod((reveal * 255.0) as u8);
                let _ = canvas.copy(o, None, None);
                o.set_alpha_mod(255);
            }
            canvas.present();
            continue;
        }
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        if live && let Some((t, w, h)) = &video_tex {
            let _ = canvas.copy(t, None, fit(*w as u32, *h as u32, ww, wh));
        }
        if let Some(o) = &overlay {
            let _ = canvas.copy(o, None, None);
        }
        canvas.present();
    }
    drop(device);
    Ok(())
}

/// Rettangolo centrato che mantiene le proporzioni.
fn fit(w: u32, h: u32, ww: u32, wh: u32) -> Rect {
    if w == 0 || h == 0 {
        return Rect::new(0, 0, ww, wh);
    }
    let scale = (ww as f64 / w as f64).min(wh as f64 / h as f64);
    let (dw, dh) = ((w as f64 * scale) as u32, (h as f64 * scale) as u32);
    Rect::new(
        ((ww - dw.min(ww)) / 2) as i32,
        ((wh - dh.min(wh)) / 2) as i32,
        dw.max(1),
        dh.max(1),
    )
}

// --- disegno ------------------------------------------------------------------

const BG: [u8; 4] = [10, 12, 18, 255];
const FG: [u8; 4] = [240, 242, 248, 255];
const DIM: [u8; 4] = [150, 156, 172, 255];
const ACCENT: [u8; 4] = [255, 196, 64, 255];

fn draw_screen(p: &mut Painter, t: &mut TextRenderer, s: &State) {
    let (w, h) = (p.w as f32, p.h as f32);
    p.fill(0, 0, p.w, p.h, BG);
    let unit = h.min(w * 9.0 / 16.0);
    draw_header(p, t, &s.name, unit);
    if let Some(e) = &s.editing {
        let mut y = h * 0.30;
        y += t.draw_centered(p, Face::Sans, "Nome dello schermo", unit / 16.0, y, FG) * 1.5;
        // Il campo: il testo con il cursore, in un riquadro.
        let px = unit / 13.0;
        let field = format!("{e}|");
        let tw = t.width(Face::Sans, &field, px).min(w * 0.88);
        let bw = (tw + px * 1.6).max(unit * 0.9).min(w * 0.94);
        let bh = px * 1.9;
        p.fill(
            ((w - bw) / 2.0) as usize,
            y as usize,
            bw as usize,
            bh as usize,
            [28, 31, 42, 255],
        );
        p.fill(
            ((w - bw) / 2.0) as usize,
            (y + bh) as usize - 3,
            bw as usize,
            3,
            ACCENT,
        );
        t.draw_centered(p, Face::Sans, &field, px, y + px * 0.3, FG);
        y += bh + unit * 0.06;
        for l in [
            "È il nome che vedi in Konnekta e sugli altri dispositivi.",
            "Invio per salvare, Esc per annullare. Vuoto: un nome casuale nuovo.",
            "Konnekta lo riconosce comunque: cambia solo il nome, lo schermo è lo stesso.",
        ] {
            y += t.draw_centered(p, Face::Sans, l, unit / 30.0, y, DIM) * 1.35;
        }
    } else if let Some((device, code, ask)) = &s.pairing {
        let mut y = h * 0.24;
        y += t.draw_centered(
            p,
            Face::Sans,
            &format!("Associazione con {device}"),
            unit / 16.0,
            y,
            FG,
        ) * 1.6;
        y += t.draw_centered(p, Face::Mono, code, unit / 7.0, y, ACCENT) * 1.4;
        let lines: Vec<String> = if *ask {
            vec![
                "Controlla che sul computer compaia lo stesso codice.".into(),
                "Invio per accettare, N per rifiutare.".into(),
            ]
        } else {
            vec![
                format!("Su {device}, in Konnekta, controlla che il codice sia lo stesso"),
                "e conferma: lo schermo comparirà da solo.".into(),
            ]
        };
        for l in lines {
            y += t.draw_centered(p, Face::Sans, &l, unit / 30.0, y, DIM) * 1.35;
        }
    } else {
        let mut y = h * 0.34;
        y += t.draw_centered(p, Face::Sans, &s.title, unit / 13.0, y, FG) * 1.7;
        for l in s.detail.lines() {
            y += t.draw_centered(p, Face::Sans, l, unit / 30.0, y, DIM) * 1.4;
        }
    }
    let hint = if cfg!(target_os = "android") {
        "Tocca lo schermo o premi OK sul telecomando per i comandi"
    } else {
        "M modalità  V fps  R riprendi  E nome  T ricorda  D dimentica  F schermo intero  Q esci  clic: comandi"
    };
    t.draw_centered(
        p,
        Face::Sans,
        hint,
        unit / 48.0,
        h - unit * 0.07,
        [90, 96, 112, 255],
    );
}

/// In alto: il pacco e il nome dello schermo.
fn draw_header(p: &mut Painter, t: &mut TextRenderer, name: &str, unit: f32) {
    let px = unit / 22.0;
    let icon = (px * 1.5) as usize;
    let tw = t.width(Face::Sans, name, px);
    let gap = px * 0.45;
    let x = (p.w as f32 - (icon as f32 + gap + tw)) / 2.0;
    let y = unit * 0.07;
    let ic = crate::art::render_icon(icon.max(1), |part| {
        matches!(part, crate::art::Part::Parcel | crate::art::Part::Wave(_))
    });
    let (ix, iy) = (
        x.max(0.0) as usize,
        (y + px * 0.62 - icon as f32 / 2.0).max(0.0) as usize,
    );
    for yy in 0..ic.h {
        for xx in 0..ic.w {
            let i = (yy * ic.w + xx) * 4;
            let a = ic.buf[i + 3];
            if a > 0 {
                let c = [ic.buf[i], ic.buf[i + 1], ic.buf[i + 2], 255];
                p.blend(ix + xx, iy + yy, c, a as f32 / 255.0);
            }
        }
    }
    t.draw(p, Face::Sans, name, px, x + icon as f32 + gap, y, DIM);
}

fn draw_menu(p: &mut Painter, t: &mut TextRenderer, actions: &[Action], sel: usize, s: &State) {
    // Lo sfondo si scurisce: i pulsanti si leggono sopra qualsiasi cosa.
    p.fill(0, 0, p.w, p.h, [6, 7, 11, 190]);
    let rects = menu_rects(p.w as u32, p.h as u32, actions.len());
    for (i, (&a, &(x, y, w, h))) in actions.iter().zip(&rects).enumerate() {
        let on = i == sel.min(actions.len() - 1);
        let (bg, fg) = if on {
            (ACCENT, BG)
        } else {
            ([20, 22, 30, 230], FG)
        };
        p.fill(x as usize, y as usize, w as usize, h as usize, bg);
        let label = a.label(s);
        // Il testo si rimpicciolisce se non sta nel pulsante (schermi stretti).
        let mut px = h * 0.38;
        let mut tw = t.width(Face::Sans, label, px);
        if tw > w * 0.9 {
            px *= w * 0.9 / tw;
            tw = t.width(Face::Sans, label, px);
        }
        t.draw(
            p,
            Face::Sans,
            label,
            px,
            x + (w - tw) / 2.0,
            y + (h - px * 1.2) / 2.0,
            fg,
        );
    }
}

fn draw_toast(p: &mut Painter, t: &mut TextRenderer, text: &str) {
    let unit = (p.h as f32).min(p.w as f32 * 9.0 / 16.0);
    let px = unit / 34.0;
    let tw = t.width(Face::Sans, text, px);
    let (bw, bh) = (tw + px * 2.0, px * 2.2);
    let x = (p.w as f32 - bw) / 2.0;
    let y = p.h as f32 - unit * 0.14 - bh;
    p.fill(
        x.max(0.0) as usize,
        y.max(0.0) as usize,
        bw as usize,
        bh as usize,
        [20, 22, 30, 220],
    );
    t.draw(p, Face::Sans, text, px, x + px, y + px * 0.45, FG);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Face {
    Sans,
    Mono,
}

pub(crate) struct TextRenderer {
    sans: Option<Font>,
    mono: Option<Font>,
    cache: HashMap<(Face, char, u32), (fontdue::Metrics, Vec<u8>)>,
}

fn find_font(pattern: &str, fallbacks: &[&str]) -> Option<Font> {
    let from_fc = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .filter(|s| !s.is_empty());
    let candidates = from_fc
        .into_iter()
        .chain(fallbacks.iter().map(|s| s.to_string()));
    for path in candidates {
        if let Ok(data) = std::fs::read(&path)
            && let Ok(f) = Font::from_bytes(data, FontSettings::default())
        {
            tracing::debug!(font = %path, "carattere");
            return Some(f);
        }
    }
    None
}

impl TextRenderer {
    pub(crate) fn new() -> Self {
        let sans = find_font(
            "sans:bold",
            &[
                "/usr/share/fonts/noto/NotoSans-Bold.ttf",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/system/fonts/Roboto-Bold.ttf",
                "/system/fonts/Roboto-Regular.ttf",
                "/system/fonts/NotoSans-Regular.ttf",
                "C:\\Windows\\Fonts\\segoeuib.ttf",
                "C:\\Windows\\Fonts\\arialbd.ttf",
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                "/Library/Fonts/Arial Bold.ttf",
            ],
        );
        let mono = find_font(
            "monospace:bold",
            &[
                "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                "/system/fonts/DroidSansMono.ttf",
                "C:\\Windows\\Fonts\\consolab.ttf",
                "C:\\Windows\\Fonts\\courbd.ttf",
                "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                "/Library/Fonts/Courier New Bold.ttf",
            ],
        );
        if sans.is_none() {
            tracing::warn!("nessun carattere trovato: le scritte non saranno visibili");
        }
        Self {
            mono: mono.or_else(|| sans.clone()),
            sans,
            cache: HashMap::new(),
        }
    }

    fn font(&self, f: Face) -> Option<&Font> {
        match f {
            Face::Sans => self.sans.as_ref(),
            Face::Mono => self.mono.as_ref(),
        }
    }

    fn glyph(&mut self, f: Face, c: char, px: f32) -> Option<&(fontdue::Metrics, Vec<u8>)> {
        let key = (f, c, px.to_bits());
        if !self.cache.contains_key(&key) {
            let g = self.font(f)?.rasterize(c, px);
            self.cache.insert(key, g);
        }
        self.cache.get(&key)
    }

    /// `s` su un'immagine tutta sua, larga quanto il testo e alta una riga.
    pub(crate) fn render(&mut self, f: Face, s: &str, px: f32, c: [u8; 4]) -> Painter {
        let w = self.width(f, s, px).ceil() as usize + 4;
        let lh = self
            .font(f)
            .and_then(|fo| fo.horizontal_line_metrics(px))
            .map(|m| m.new_line_size)
            .unwrap_or(px * 1.2);
        let mut p = Painter::new(w.max(1), lh.ceil() as usize + 2);
        self.draw(&mut p, f, s, px, 2.0, 1.0, c);
        p
    }

    pub(crate) fn width(&mut self, f: Face, s: &str, px: f32) -> f32 {
        s.chars()
            .filter_map(|c| self.glyph(f, c, px).map(|g| g.0.advance_width))
            .sum()
    }

    /// Disegna `s` con l'angolo in alto a sinistra in (x, y); restituisce
    /// l'altezza della riga.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        p: &mut Painter,
        f: Face,
        s: &str,
        px: f32,
        x: f32,
        y: f32,
        c: [u8; 4],
    ) -> f32 {
        let Some(lm) = self.font(f).and_then(|fo| fo.horizontal_line_metrics(px)) else {
            return px;
        };
        let baseline = y + lm.ascent;
        let mut pen = x;
        for ch in s.chars() {
            let Some((m, bitmap)) = self.glyph(f, ch, px).cloned() else {
                continue;
            };
            let gx = pen + m.xmin as f32;
            let gy = baseline - m.height as f32 - m.ymin as f32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let cov = bitmap[row * m.width + col];
                    if cov == 0 {
                        continue;
                    }
                    let (px_, py_) = (gx as i64 + col as i64, gy as i64 + row as i64);
                    if px_ >= 0 && py_ >= 0 {
                        p.blend(px_ as usize, py_ as usize, c, cov as f32 / 255.0);
                    }
                }
            }
            pen += m.advance_width;
        }
        lm.new_line_size
    }

    fn draw_centered(
        &mut self,
        p: &mut Painter,
        f: Face,
        s: &str,
        px: f32,
        y: f32,
        c: [u8; 4],
    ) -> f32 {
        // Riduce le righe troppo lunghe per lo schermo.
        let mut px = px;
        let max = p.w as f32 * 0.92;
        let w = self.width(f, s, px);
        if w > max {
            px *= max / w;
        }
        let w = self.width(f, s, px);
        self.draw(p, f, s, px, (p.w as f32 - w) / 2.0, y, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect() {
        let r = fit(1920, 1080, 3840, 2160);
        assert_eq!((r.x(), r.y(), r.width(), r.height()), (0, 0, 3840, 2160));
        let r = fit(1080, 1920, 1920, 1080);
        assert_eq!(r.height(), 1080);
        assert_eq!(r.y(), 0);
        assert!(r.x() > 0);
    }

    #[test]
    fn menu_two_rows() {
        let r = menu_rects(1920, 1080, 7);
        assert_eq!(r.len(), 7);
        // Quattro sopra, tre sotto, centrati e senza sovrapporsi.
        assert!(r[0].1 < r[4].1);
        assert_eq!(r[0].1, r[3].1);
        assert_eq!(r[4].1, r[6].1);
        let mid = |b: (f32, f32, f32, f32)| b.0 + b.2 / 2.0;
        assert!((mid(r[5]) - 960.0).abs() < 1.0);
        assert!(r[3].0 + r[3].2 <= 1920.0 && r[0].0 >= 0.0);
        let one = menu_rects(1920, 1080, 2);
        assert_eq!(one[0].1, one[1].1);
    }

    #[test]
    fn fps_mode() {
        assert_eq!(FpsMode::parse("dinamico"), Ok(FpsMode::Dynamic));
        assert_eq!(FpsMode::parse("24"), Ok(FpsMode::F24));
        assert_eq!(FpsMode::parse("30"), Ok(FpsMode::F30));
        assert_eq!(FpsMode::parse("60"), Ok(FpsMode::F60));
        assert!(FpsMode::parse("veloce").is_err());
        // Il pulsante fa il giro completo.
        let mut f = FpsMode::Dynamic;
        for _ in 0..4 {
            f = f.next();
        }
        assert_eq!(f, FpsMode::Dynamic);
        // Konnekta manda solo 30 o 60.
        assert_eq!(FpsMode::F24.request(), 30);
        assert_eq!(FpsMode::Dynamic.request(), 60);
        assert_eq!(serde_json::to_string(&FpsMode::F24).unwrap(), "\"24\"");
        assert_eq!(
            serde_json::from_str::<FpsMode>("\"dinamico\"").unwrap(),
            FpsMode::Dynamic
        );
    }
}
