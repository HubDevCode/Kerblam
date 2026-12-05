//! L'animazione di avvio, un omaggio al teletrasporto e ai viaggi nel tempo.
//!
//! 1. Il vortice: una galleria a spirale che gira e corre verso chi guarda,
//!    con un occhio di luce al centro.
//! 2. La materializzazione: il pacco compare e scompare quattro volte, ogni
//!    volta più solido (come le macchine del tempo dei film), a righe da
//!    ologramma, con i tre colori sfasati che si ricompongono e qualche riga
//!    che scatta di lato. Il vortice intanto si avvolge e viene risucchiato.
//! 3. L'arrivo: il pacco si fa solido, un'onda sola, un piccolo scossone e
//!    una pozza di luce sotto di lui.
//! 4. Il nome: le onde del segnale si accendono una per una, le lettere di
//!    "kerblam!" salgono da una linea come in una titolazione, il "!" scatta
//!    per ultimo; sotto, il nome dello schermo si scrive a macchina.
//! 5. Tre secondi di composizione ferma ma viva: il pacco galleggia, le onde
//!    pulsano, sale polvere di pixel, un riflesso di luce passa sulla scritta.
//!    Poi tutto sfuma nella schermata d'attesa.
//!
//! Ogni momento ha il suo suono (`sfx.rs`), a tempo con `cue`. Le immagini
//! si preparano una volta (la geometria dell'icona di `art.rs`); ogni
//! fotogramma la GPU le sposta, scala, ruota, ritaglia e sfuma.

use crate::art::{self, ICON_CENTER, ICON_VIEW, Painter, Part, WAVE_CENTER};
use crate::media::Shared;
use crate::ui::{Face, TextRenderer};
use anyhow::{Result, anyhow};
use rand::{Rng, SeedableRng};
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::{FPoint, FRect, Rect};
use sdl2::render::{BlendMode, Canvas, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// I momenti dell'animazione, in secondi: li usano anche i suoni.
pub mod cue {
    /// Inizio della materializzazione.
    pub const MAT: f32 = 1.0;
    /// Una pulsazione del pacco (e un respiro del suono).
    pub const PULSE: f32 = 0.45;
    pub const PULSES: usize = 4;
    /// Il pacco è solido.
    pub const LAND: f32 = MAT + PULSE * PULSES as f32;
    pub const WAVES: f32 = LAND + 0.25;
    pub const WAVE_STEP: f32 = 0.12;
    pub const LETTERS: f32 = LAND + 0.4;
    pub const LETTER_STEP: f32 = 0.05;
    /// Il "!" scatta.
    pub const BANG: f32 = LETTERS + LETTER_STEP * 7.0 + 0.17;
    pub const SUBTITLE: f32 = BANG + 0.15;
    /// Il nome si scrive a macchina, una lettera ogni `NAME_STEP`.
    pub const NAME: f32 = SUBTITLE + 0.2;
    pub const NAME_STEP: f32 = 0.035;
    /// Lettere del nome per cui suonare un tasto.
    pub const NAME_CHARS: usize = 12;
    /// Tutto al suo posto: da qui tre secondi di composizione.
    pub const HOLD: f32 = NAME + NAME_STEP * NAME_CHARS as f32;
    pub const SHEEN: f32 = HOLD + 0.35;
    pub const SHEEN_DUR: f32 = 0.8;
    pub const EXIT: f32 = HOLD + 3.0;
    pub const END: f32 = EXIT + 0.6;
}
use cue::*;

/// Il pacco occupa questa frazione del lato corto dello schermo.
const ICON_SIZE: f32 = 0.34;
const VIOLET: [u8; 3] = [124, 92, 255];
const INDIGO: [u8; 3] = [52, 70, 190];
const CYAN: [u8; 3] = [art::CYAN[0], art::CYAN[1], art::CYAN[2]];
const AMBER: [u8; 3] = [art::AMBER[0], art::AMBER[1], art::AMBER[2]];

struct Sprite<'a> {
    tex: Texture<'a>,
    w: f32,
    h: f32,
}

pub struct Splash<'a> {
    start: Instant,
    offset: f32,
    /// Il lato corto (16:9) con cui sono state preparate le immagini.
    unit: f32,
    backdrop: Sprite<'a>,
    parcel: Sprite<'a>,
    waves: Vec<Sprite<'a>>,
    glow: Sprite<'a>,
    ring: Sprite<'a>,
    dot: Sprite<'a>,
    pixel: Sprite<'a>,
    letters: Vec<(Sprite<'a>, f32)>,
    subtitle: Sprite<'a>,
    name: Sprite<'a>,
    name_chars: usize,
    stars: Vec<[f32; 4]>,
    sound: Option<(Arc<Shared>, Arc<AtomicBool>)>,
}

fn sprite<'a>(tc: &'a TextureCreator<WindowContext>, p: &Painter, add: bool) -> Result<Sprite<'a>> {
    let mut tex = tc
        .create_texture_static(
            PixelFormatEnum::RGBA32,
            p.w.max(1) as u32,
            p.h.max(1) as u32,
        )
        .map_err(|e| anyhow!("{e}"))?;
    tex.update(None, &p.buf, p.w * 4)
        .map_err(|e| anyhow!("{e}"))?;
    tex.set_blend_mode(if add {
        BlendMode::Add
    } else {
        BlendMode::Blend
    });
    Ok(Sprite {
        tex,
        w: p.w as f32,
        h: p.h as f32,
    })
}

/// Un'immagine che sfuma dal centro: `f(d)` dà colore e opacità alla
/// distanza `d` (0 al centro, 1 al bordo).
fn radial(size: usize, f: impl Fn(f32) -> [u8; 4]) -> Painter {
    let mut p = Painter::new(size, size);
    let c = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - c).hypot(y as f32 + 0.5 - c) / c).min(1.0);
            let i = (y * size + x) * 4;
            p.buf[i..i + 4].copy_from_slice(&f(d));
        }
    }
    p
}

fn white(a: f32) -> [u8; 4] {
    [255, 255, 255, (a.clamp(0.0, 1.0) * 255.0) as u8]
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn smooth(x: f32) -> f32 {
    let x = clamp01(x);
    x * x * (3.0 - 2.0 * x)
}

fn ease_out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - clamp01(x)).powi(3)
}

fn ease_out_expo(x: f32) -> f32 {
    let x = clamp01(x);
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * x)
    }
}

/// Supera un po' l'arrivo e torna indietro.
fn ease_out_back(x: f32) -> f32 {
    let x = clamp01(x);
    let (c1, c3) = (1.70158, 2.70158);
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix3(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = clamp01(t);
    [0, 1, 2].map(|i| lerp(a[i] as f32, b[i] as f32, t) as u8)
}

/// Un numero fisso in 0..1 per ogni `i` (per variare senza memoria).
fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    x as f32 / u32::MAX as f32
}

/// Quanto è solido il pacco durante la materializzazione: pulsa
/// (compare e scompare) e ogni pulsazione lascia il fondo più alto.
fn solidity(t: f32) -> f32 {
    if t <= MAT {
        return 0.0;
    }
    if t >= LAND {
        return 1.0;
    }
    let prog = (t - MAT) / (LAND - MAT);
    let p = (t - MAT) / PULSE;
    let trough = prog.powf(1.5);
    let peak = (0.45 + 0.6 * prog).min(1.0);
    trough + (peak - trough) * (0.5 - 0.5 * (std::f32::consts::TAU * p).cos())
}

impl<'a> Splash<'a> {
    pub fn new(
        tc: &'a TextureCreator<WindowContext>,
        text: &mut TextRenderer,
        ww: u32,
        wh: u32,
        name: &str,
        sound: Option<Arc<Shared>>,
    ) -> Result<Self> {
        let unit = (wh as f32).min(ww as f32 * 9.0 / 16.0).max(240.0);
        let n = (unit * ICON_SIZE * 1.15).round().clamp(64.0, 1400.0) as usize;
        let parcel = sprite(tc, &art::render_icon(n, |p| p == Part::Parcel), false)?;
        let waves = (0..3)
            .map(|i| sprite(tc, &art::render_icon(n, |p| p == Part::Wave(i)), false))
            .collect::<Result<Vec<_>>>()?;
        // Lo sfondo: blu notte al centro, il nero dell'interfaccia ai bordi.
        let backdrop = sprite(
            tc,
            &radial(256, |d| {
                let c = mix3(
                    [22, 26, 54],
                    [art::BG[0], art::BG[1], art::BG[2]],
                    d.powf(0.7),
                );
                [c[0], c[1], c[2], 255]
            }),
            false,
        )?;
        let glow = sprite(tc, &radial(256, |d| white((1.0 - d).powf(2.4))), true)?;
        let ring = sprite(
            tc,
            &radial(512, |d| white((-((d - 0.93) / 0.03).powi(2)).exp())),
            true,
        )?;
        let dot = sprite(tc, &radial(32, |d| white((1.0 - d).powf(1.8))), true)?;
        let mut px = Painter::new(4, 4);
        px.fill(0, 0, 4, 4, [255; 4]);
        let pixel = sprite(tc, &px, false)?;

        let letter_px = unit * 0.14;
        let letters = "kerblam!"
            .chars()
            .map(|c| {
                let color = if c == '!' { art::AMBER } else { art::LIGHT };
                let s = c.to_string();
                let adv = text.width(Face::Sans, &s, letter_px);
                Ok((
                    sprite(tc, &text.render(Face::Sans, &s, letter_px, color), false)?,
                    adv,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let subtitle = sprite(
            tc,
            &text.render(
                Face::Sans,
                "uno schermo in più per Konnekta",
                unit * 0.032,
                [170, 178, 196, 255],
            ),
            false,
        )?;
        let name_sprite = sprite(
            tc,
            &text.render(Face::Mono, name, unit * 0.026, art::CYAN),
            false,
        )?;

        let mut rng = rand::rngs::StdRng::seed_from_u64(0x6b62_6c6d);
        let stars = (0..90)
            .map(|_| {
                [
                    rng.gen_range(0.0..1.0),
                    rng.gen_range(0.0..1.0),
                    rng.gen_range(0.5..1.6),
                    rng.gen_range(0.0..std::f32::consts::TAU),
                ]
            })
            .collect();

        // Il suono si prepara su un altro thread e parte a tempo con
        // l'animazione (saltando quello che è già passato).
        let start = Instant::now();
        let sound = sound.map(|shared| {
            let cancel = Arc::new(AtomicBool::new(false));
            let (sh, c) = (shared.clone(), cancel.clone());
            let _ = std::thread::Builder::new()
                .name("kerblam-sfx".into())
                .spawn(move || {
                    let pcm = crate::sfx::soundtrack();
                    if !c.load(Ordering::Relaxed) {
                        let late = start.elapsed().as_secs_f32();
                        let skip = (late * crate::media::SAMPLE_RATE as f32) as usize * 2;
                        sh.play_sfx(pcm, skip);
                    }
                });
            (shared, cancel)
        });

        Ok(Self {
            start,
            offset: 0.0,
            unit,
            backdrop,
            parcel,
            waves,
            glow,
            ring,
            dot,
            pixel,
            letters,
            subtitle,
            name: name_sprite,
            name_chars: name.chars().count().max(1),
            stars,
            sound,
        })
    }

    fn t(&self) -> f32 {
        self.start.elapsed().as_secs_f32() + self.offset
    }

    pub fn done(&self) -> bool {
        self.t() >= END
    }

    /// Salta alla fine (tasto, clic, o c'è un codice da mostrare); il suono
    /// sfuma.
    pub fn skip(&mut self) {
        let t = self.t();
        if t < EXIT {
            self.offset += EXIT - t;
            if let Some((shared, cancel)) = &self.sound {
                cancel.store(true, Ordering::Relaxed);
                shared.fade_sfx();
            }
        }
    }

    /// Quanto mostrare la schermata d'attesa sopra l'animazione (0..1).
    pub fn reveal(&self) -> f32 {
        smooth((self.t() - EXIT - 0.3) / (END - EXIT - 0.3))
    }

    pub fn draw(&mut self, canvas: &mut Canvas<Window>, ww: u32, wh: u32) {
        let t = self.t();
        let (w, h) = (ww as f32, wh as f32);
        let u = h.min(w * 9.0 / 16.0);
        let k = u / self.unit;
        let exit = smooth((t - EXIT) / 0.35);
        let fade = 1.0 - exit;
        let solid = solidity(t);
        let since_land = t - LAND;

        // Un piccolo scossone all'arrivo; poi il pacco galleggia.
        let (mut shx, mut shy) = (0.0, 0.0);
        if since_land > 0.0 {
            let a = u * 0.006 * (-since_land * 11.0).exp();
            shx = a * (since_land * 71.0).sin();
            shy = a * (since_land * 53.0).cos();
        }
        let float = if since_land > 0.0 {
            -u * 0.007 * smooth(since_land / 0.8) * ((since_land - 0.8) * 1.7).sin()
        } else {
            0.0
        };
        let (cx, cy) = (w / 2.0 + shx, h * 0.40 + shy - u * 0.07 * exit);
        let size = u * ICON_SIZE * lerp(1.0, 0.97, exit);
        let vs = size / ICON_VIEW;
        let at = |vx: f32, vy: f32| {
            (
                cx + (vx - ICON_CENTER.0) * vs,
                cy + (vy - ICON_CENTER.1) * vs,
            )
        };
        let (pcx, pcy) = at(43.0, 57.0);

        // Sfondo.
        canvas.set_draw_color(Color::RGB(art::BG[0], art::BG[1], art::BG[2]));
        canvas.clear();
        let side = w.max(h) * 1.5;
        self.backdrop
            .tex
            .set_alpha_mod((fade * smooth(t / 0.8) * 255.0) as u8);
        let _ = canvas.copy_f(
            &self.backdrop.tex,
            None,
            FRect::new(w / 2.0 - side / 2.0, h * 0.42 - side / 2.0, side, side),
        );

        // Stelle lontane, che girano piano con il vortice.
        let spin = 0.05 * t + 0.25 * smooth(t / LAND);
        for (i, s) in self.stars.iter().enumerate() {
            let (dx, dy) = ((s[0] - 0.5) * w, (s[1] - 0.5) * h);
            let (sn, cs) = spin.sin_cos();
            let (x, y) = (w / 2.0 + dx * cs - dy * sn, h / 2.0 + dx * sn + dy * cs);
            let tw = 0.55 + 0.45 * (t * (1.3 + hash(i as u32) * 2.0) + s[3]).sin();
            let a = fade * smooth((t - 0.2) / 0.8) * tw * 150.0;
            let d = s[2] * u / 500.0;
            blit(
                &mut self.dot,
                canvas,
                x,
                y,
                d * 3.0,
                d * 3.0,
                0.0,
                a as u8,
                [200, 215, 255],
            );
        }

        self.draw_vortex(canvas, t, u, pcx, pcy, fade);

        // La luce dentro il pacco: pulsa con lui, poi lampo all'arrivo.
        let flash = if since_land > 0.0 {
            (-since_land * 6.0).exp()
        } else {
            0.0
        };
        let settle = 1.0 - smooth((t - LAND) / 0.6);
        let core = ((smooth(t / 1.0) * 0.3 + solid * 0.12) * settle + flash * 0.5) * fade;
        if core > 0.0 {
            let g = size * (1.1 + 0.6 * flash + 0.25 * solid);
            let col = mix3(CYAN, [255, 236, 200], flash);
            blit(
                &mut self.glow,
                canvas,
                pcx,
                pcy,
                g,
                g,
                0.0,
                (clamp01(core) * 255.0) as u8,
                col,
            );
        }
        // La pozza di luce sotto il pacco, dopo l'arrivo: più tenue quando
        // il pacco sale.
        let pool = smooth(since_land / 0.5) * fade * (0.42 + 0.06 * (float / (u * 0.007)));
        if pool > 0.0 {
            let (bx, by) = at(43.0, 89.0);
            blit(
                &mut self.glow,
                canvas,
                bx,
                by,
                size * 1.5,
                size * 0.28,
                0.0,
                (clamp01(pool) * 255.0) as u8,
                [255, 170, 70],
            );
        }

        // Il pacco.
        let (ox, oy) = (cx - ICON_CENTER.0 * vs, cy - ICON_CENTER.1 * vs);
        if t > MAT && t < LAND {
            self.draw_hologram(canvas, t, u, ox, oy, ICON_VIEW * vs, solid);
        } else if t >= LAND {
            // Schiacciato all'arrivo, poi rimbalza (molla smorzata).
            let sq = 0.07 * (-since_land * 9.0).exp() * (since_land * 30.0).cos();
            let (sx, sy) = (1.0 + sq, 1.0 - sq);
            let anchor = (43.0, 88.0);
            let (ax, ay) = at(anchor.0, anchor.1);
            self.parcel.tex.set_color_mod(255, 255, 255);
            self.parcel.tex.set_alpha_mod((fade * 255.0) as u8);
            let _ = canvas.copy_f(
                &self.parcel.tex,
                None,
                FRect::new(
                    ax - anchor.0 * vs * sx,
                    ay + float - anchor.1 * vs * sy,
                    ICON_VIEW * vs * sx,
                    ICON_VIEW * vs * sy,
                ),
            );
        }

        // Un'onda sola, sottile, che corre sul pavimento.
        if since_land > 0.0 && since_land < 1.0 {
            let d = since_land;
            let (rx, ry) = at(43.0, 88.0);
            let r = u * (0.06 + 0.42 * ease_out_expo(d / 0.9));
            let a = ((1.0 - d).powf(2.0) * 110.0 * fade) as u8;
            blit(
                &mut self.ring,
                canvas,
                rx,
                ry,
                r * 2.0,
                r * 0.5,
                0.0,
                a,
                mix3([255, 240, 220], CYAN, d * 1.5),
            );
        }

        // Polvere di pixel che sale dal pacco, piano, finché si resta.
        if since_land > 0.0 {
            for i in 0..36u32 {
                let life = 2.4;
                let local = since_land - hash(i) * life;
                if local < 0.0 {
                    continue;
                }
                let age = (local % life) / life;
                let generation = (local / life) as u32;
                let hx = hash(i * 31 + generation * 7919);
                let x = pcx + (hx - 0.5) * size * 0.6;
                let y = pcy + size * 0.1 - age * u * 0.22;
                let sz = u * (0.004 + 0.004 * hash(i * 17 + generation));
                let a = (age * (1.0 - age) * 4.0).powf(1.5) * 150.0 * fade;
                let c = if hash(i * 5 + generation) > 0.5 {
                    AMBER
                } else {
                    CYAN
                };
                self.pixel.tex.set_color_mod(c[0], c[1], c[2]);
                self.pixel.tex.set_alpha_mod(a as u8);
                let _ = canvas.copy_f(
                    &self.pixel.tex,
                    None,
                    FRect::new(
                        x + (age * 9.0 + hx * 6.0).sin() * u * 0.008,
                        y + float,
                        sz,
                        sz,
                    ),
                );
            }
        }

        // Le onde del segnale si accendono una per una, poi pulsano in fila.
        let (wx, wy) = at(WAVE_CENTER.0, WAVE_CENTER.1);
        for (i, wave) in self.waves.iter_mut().enumerate() {
            let start = WAVES + i as f32 * WAVE_STEP;
            let p = clamp01((t - start) / 0.35);
            if p <= 0.0 {
                continue;
            }
            let pulse = if t > HOLD {
                let cycle = ((t - HOLD) * 1.1 - i as f32 * 0.22).rem_euclid(1.6);
                let beat = (1.0 - smooth(cycle / 0.9)) * smooth(cycle / 0.12);
                (0.55 + 0.45 * beat + 0.45 * (1.0 - smooth((t - HOLD) / 0.2))).min(1.0)
            } else {
                1.0
            };
            let m = 0.6 + 0.4 * ease_out_back(p);
            let a = (clamp01(p * 2.5) * pulse * fade * 255.0) as u8;
            wave.tex.set_alpha_mod(a);
            let side = ICON_VIEW * vs * m;
            let _ = canvas.copy_f(
                &wave.tex,
                None,
                FRect::new(
                    wx - WAVE_CENTER.0 * vs * m,
                    wy + float - WAVE_CENTER.1 * vs * m,
                    side,
                    side,
                ),
            );
        }

        self.draw_title(canvas, t, u, k, cx, at(0.0, 92.0).1, fade, w);
        self.draw_flash(canvas, flash, fade, w, h);
    }

    /// La galleria del tempo: bracci a spirale di scie luminose che corrono
    /// verso chi guarda, e anelli che si allargano; alla fine si avvolge e
    /// viene risucchiata nel pacco. Dopo ne resta un'ombra, lentissima.
    fn draw_vortex(
        &mut self,
        canvas: &mut Canvas<Window>,
        t: f32,
        u: f32,
        cx: f32,
        cy: f32,
        fade: f32,
    ) {
        let collapse = smooth((t - (LAND - 0.45)) / 0.45);
        let strength = smooth(t / 0.9) * (1.0 - collapse) + 0.10 * smooth((t - LAND) / 1.2);
        let a_all = strength * fade;
        if a_all <= 0.003 {
            return;
        }
        // Si stringe nel risucchio; dopo l'arrivo l'ombra si riallarga piano.
        let radius = if t > LAND {
            u * 1.15 * (0.15 + 0.85 * smooth((t - LAND) / 1.5))
        } else {
            u * 1.15 * (1.0 - 0.85 * collapse)
        };
        // Gira sempre più veloce verso il risucchio, poi quasi si ferma.
        let rot = 0.9 * t.min(LAND) + 2.2 * collapse * collapse + 0.15 * (t - LAND).max(0.0);
        let travel = t.min(LAND) * 0.32 + collapse * 0.6 + 0.04 * (t - LAND).max(0.0);

        // Si viaggia nella galleria: il fondo ondeggia più del davanti.
        let sway = 1.0 - collapse;
        let (offx, offy) = (
            (t * 0.8).sin() * u * 0.05 * sway,
            (t * 0.6).cos() * u * 0.035 * sway,
        );
        let center = |s: f32| (cx + offx * (1.0 - s), cy + offy * (1.0 - s));

        // Nuvole di luce lungo i bracci: il fumo del vortice.
        for arm in 0..3 {
            for j in 0..26 {
                let id = 5000 + (arm * 26 + j) as u32;
                let s = (j as f32 / 26.0 + hash(id) * 0.04 + travel * 0.6).fract();
                let r = radius * s.powf(1.6);
                let angle = arm as f32 * std::f32::consts::TAU / 3.0 + (1.0 - s) * 4.2 + rot * 0.85;
                let (ccx, ccy) = center(s);
                let (x, y) = (ccx + r * angle.cos(), ccy + r * angle.sin());
                let size = u * (0.07 + 0.38 * s) * (0.7 + 0.6 * hash(id * 3));
                let a = a_all * 0.13 * (4.0 * s * (1.0 - s)).powf(1.2);
                let c = if hash(id * 11) > 0.8 {
                    mix3(INDIGO, CYAN, 0.5)
                } else {
                    mix3(INDIGO, VIOLET, hash(id * 5))
                };
                blit(
                    &mut self.glow,
                    canvas,
                    x,
                    y,
                    size * 1.6,
                    size,
                    angle.to_degrees() + 90.0,
                    (a * 255.0) as u8,
                    c,
                );
            }
        }

        // Anelli della galleria, appena accennati.
        for j in 0..6 {
            let s = (j as f32 / 6.0 + travel).fract();
            let r = radius * s * s;
            let a = a_all * smooth(s * 4.0) * (1.0 - s) * 0.16;
            let c = mix3(VIOLET, INDIGO, s);
            let (ccx, ccy) = center(s);
            blit(
                &mut self.ring,
                canvas,
                ccx,
                ccy,
                r * 2.0,
                r * 2.0,
                0.0,
                (a * 255.0) as u8,
                c,
            );
        }

        // Scie a spirale.
        let arms = 5;
        let per_arm = 90;
        for arm in 0..arms {
            for j in 0..per_arm {
                let id = (arm * per_arm + j) as u32;
                let s = (j as f32 / per_arm as f32 + hash(id) * 0.02 + travel).fract();
                let depth = s * s;
                let r = radius * depth;
                let angle = arm as f32 * std::f32::consts::TAU / arms as f32
                    + (1.0 - s) * 4.2
                    + rot
                    + (hash(id * 3) - 0.5) * 0.25;
                let (ccx, ccy) = center(s);
                let (x, y) = (ccx + r * angle.cos(), ccy + r * angle.sin());
                let thick = u * (0.003 + 0.016 * depth);
                let len = thick * (3.0 + 5.0 * s);
                let a = a_all
                    * smooth(s * 5.0)
                    * (1.0 - smooth((s - 0.8) / 0.2))
                    * (0.35 + 0.65 * hash(id * 7));
                let c = mix3(VIOLET, CYAN, s * 1.2);
                // La scia segue la spirale (tangente inclinata verso fuori).
                let dir = angle.to_degrees() + 90.0 - 28.0;
                blit(
                    &mut self.dot,
                    canvas,
                    x,
                    y,
                    len,
                    thick,
                    dir,
                    (a * 255.0) as u8,
                    c,
                );
            }
        }
    }

    /// Il pacco che si materializza: righe da ologramma, i tre colori
    /// sfasati che si ricompongono, qualche riga che scatta di lato.
    #[allow(clippy::too_many_arguments)]
    fn draw_hologram(
        &mut self,
        canvas: &mut Canvas<Window>,
        t: f32,
        u: f32,
        ox: f32,
        oy: f32,
        side: f32,
        solid: f32,
    ) {
        let prog = clamp01((t - MAT) / (LAND - MAT));
        let p = (t - MAT) / PULSE;
        let wobble = 0.5 + 0.5 * (std::f32::consts::TAU * p).sin();
        let split = (1.0 - prog).powf(1.3) * u * 0.028 * (0.35 + 0.65 * wobble);
        let pitch = (u / 230.0).max(3.0);
        let lines = ((side / pitch) as i32).max(1);
        let fill = lerp(0.45, 1.0, prog * prog);
        let th = self.parcel.h as i32;
        let alpha = (clamp01(solid) * 255.0) as u8;
        // Leggermente più grande quando è più solido, come un respiro.
        let m = 0.97 + 0.03 * solid;
        let (ox, oy) = (ox + side * (1.0 - m) / 2.0, oy + side * (1.0 - m) / 2.0);
        let side = side * m;
        let frame = (t * 24.0) as u32;
        self.parcel.tex.set_blend_mode(BlendMode::Add);
        self.parcel.tex.set_alpha_mod(alpha);
        for (ch, (r, g, b), dx) in [
            (0u32, (255, 0, 0), -split),
            (1, (0, 255, 0), 0.0),
            (2, (0, 0, 255), split),
        ] {
            self.parcel.tex.set_color_mod(r, g, b);
            for i in 0..lines {
                let (y0, y1) = (i * th / lines, (i + 1) * th / lines);
                if y1 <= y0 {
                    continue;
                }
                // Ogni tanto una fascia di righe scatta di lato.
                let band = i as u32 / 5;
                let glitch = if hash(band * 131 + frame * 977) > 0.975 {
                    (hash(band + frame * 13 + ch) - 0.5) * u * 0.07 * (1.0 - prog)
                } else {
                    0.0
                };
                let y = oy + y0 as f32 / self.parcel.h * side;
                let hgt = (y1 - y0) as f32 / self.parcel.h * side;
                let _ = canvas.copy_f(
                    &self.parcel.tex,
                    Rect::new(0, y0, self.parcel.w as u32, (y1 - y0) as u32),
                    FRect::new(ox + dx + glitch, y, side, hgt * fill),
                );
            }
        }
        self.parcel.tex.set_blend_mode(BlendMode::Blend);
        self.parcel.tex.set_color_mod(255, 255, 255);
    }

    /// "kerblam!" che sale da una linea, il "!" che scatta, il riflesso di
    /// luce; sottotitolo e nome scritto a macchina.
    #[allow(clippy::too_many_arguments)]
    fn draw_title(
        &mut self,
        canvas: &mut Canvas<Window>,
        t: f32,
        u: f32,
        k: f32,
        cx: f32,
        icon_bottom: f32,
        fade: f32,
        w: f32,
    ) {
        if t < LETTERS {
            return;
        }
        let total: f32 = self.letters.iter().map(|(_, adv)| adv * k).sum();
        let lh = self
            .letters
            .first()
            .map(|(l, _)| l.h * k)
            .unwrap_or(u * 0.14);
        let top = icon_bottom + u * 0.035;
        let left = cx - total / 2.0;
        let n = self.letters.len();
        let alpha = (fade * 255.0) as u8;

        // Le lettere salgono da sotto la linea di base, che le nasconde.
        canvas.set_clip_rect(Rect::new(
            0,
            (top - lh) as i32,
            w as u32 + 1,
            (lh * 2.0) as u32,
        ));
        let mut x = left;
        for (i, (l, adv)) in self.letters.iter_mut().enumerate() {
            let adv = *adv * k;
            let (lw, lhh) = (l.w * k, l.h * k);
            if i == n - 1 {
                // Il "!" scatta per ultimo.
                let p = clamp01((t - BANG) / 0.35);
                if p > 0.0 {
                    let d = t - BANG;
                    let s = ease_out_back(p) * (1.0 + 0.15 * (-d * 9.0).exp());
                    let ang = -14.0 * (-d * 7.0).exp() * (d * 22.0).cos();
                    l.tex.set_alpha_mod((clamp01(p * 3.0) * fade * 255.0) as u8);
                    let _ = canvas.copy_ex_f(
                        &l.tex,
                        None,
                        FRect::new(
                            x + adv / 2.0 - lw * s / 2.0,
                            top + lhh * (1.0 - s) * 0.85,
                            lw * s,
                            lhh * s,
                        ),
                        ang as f64,
                        FPoint::new(lw * s / 2.0, lhh * s * 0.85),
                        false,
                        false,
                    );
                }
            } else {
                let p = clamp01((t - LETTERS - i as f32 * LETTER_STEP) / 0.6);
                if p > 0.0 {
                    let rise = (1.0 - ease_out_expo(p)) * lhh * 0.95;
                    l.tex.set_alpha_mod(alpha);
                    let _ = canvas.copy_f(
                        &l.tex,
                        None,
                        FRect::new(x + (adv - lw) / 2.0, top + rise, lw, lhh),
                    );
                }
            }
            x += adv;
        }

        // Il riflesso: una fascia di luce che attraversa le lettere (le
        // stesse lettere, più chiare, ritagliate in una fascia che corre).
        let sp = (t - SHEEN) / SHEEN_DUR;
        if (0.0..1.0).contains(&sp) {
            let band = lh * 0.55;
            let bx = lerp(left - band * 2.0, left + total + band, ease_out_cubic(sp));
            // Un alone inclinato che passa: sulle lettere già chiare si vede
            // soprattutto attorno a loro.
            canvas.set_clip_rect(Rect::new(
                (left - lh * 0.2) as i32,
                (top - lh * 0.1) as i32,
                (total + lh * 0.4) as u32,
                (lh * 1.2) as u32,
            ));
            let glint = (std::f32::consts::PI * sp).sin();
            blit(
                &mut self.dot,
                canvas,
                bx + band / 2.0,
                top + lh / 2.0,
                band * 0.9,
                lh * 1.6,
                18.0,
                (glint * 0.16 * fade * 255.0) as u8,
                [210, 235, 255],
            );
            for (width, a) in [(band, 0.22f32), (band * 0.6, 0.3), (band * 0.25, 0.45)] {
                let x0 = bx + (band - width) / 2.0;
                canvas.set_clip_rect(Rect::new(
                    x0 as i32,
                    top as i32,
                    width.max(1.0) as u32,
                    lh as u32 + 1,
                ));
                let mut x = left;
                for (l, adv) in self.letters.iter_mut() {
                    let adv = *adv * k;
                    let (lw, lhh) = (l.w * k, l.h * k);
                    l.tex.set_blend_mode(BlendMode::Add);
                    l.tex.set_alpha_mod((a * fade * 255.0) as u8);
                    let _ =
                        canvas.copy_f(&l.tex, None, FRect::new(x + (adv - lw) / 2.0, top, lw, lhh));
                    l.tex.set_blend_mode(BlendMode::Blend);
                    x += adv;
                }
            }
        }
        canvas.set_clip_rect(None);

        // Sottotitolo.
        let mut y = top + lh * 1.02;
        let p = smooth((t - SUBTITLE) / 0.5);
        if p > 0.0 {
            let (sw, sh) = (self.subtitle.w * k, self.subtitle.h * k);
            self.subtitle.tex.set_alpha_mod((p * fade * 255.0) as u8);
            let _ = canvas.copy_f(
                &self.subtitle.tex,
                None,
                FRect::new(
                    cx - sw / 2.0,
                    y + (1.0 - ease_out_cubic(p)) * u * 0.02,
                    sw,
                    sh,
                ),
            );
        }
        y += self.subtitle.h * k * 1.35;

        // Il nome, scritto a macchina, con il cursore che lampeggia.
        if t > NAME {
            let (nw, nh) = (self.name.w * k, self.name.h * k);
            let char_w = (nw - 4.0 * k) / self.name_chars as f32;
            let typed = (((t - NAME) / NAME_STEP) as usize + 1).min(self.name_chars);
            let shown = 2.0 * k + char_w * typed as f32;
            let x0 = cx - nw / 2.0;
            canvas.set_clip_rect(Rect::new(
                x0 as i32,
                y as i32,
                shown.ceil() as u32 + 1,
                nh as u32 + 1,
            ));
            self.name.tex.set_alpha_mod(alpha);
            let _ = canvas.copy_f(&self.name.tex, None, FRect::new(x0, y, nw, nh));
            canvas.set_clip_rect(None);
            let blink = ((t - NAME) * 2.4).fract() < 0.55;
            if blink && t < HOLD + 1.2 {
                self.pixel.tex.set_color_mod(CYAN[0], CYAN[1], CYAN[2]);
                self.pixel.tex.set_alpha_mod((fade * 200.0) as u8);
                let _ = canvas.copy_f(
                    &self.pixel.tex,
                    None,
                    FRect::new(
                        x0 + shown + k,
                        y + nh * 0.18,
                        (u * 0.003).max(1.5),
                        nh * 0.66,
                    ),
                );
            }
        }
    }

    /// Un lampo leggero su tutto lo schermo all'arrivo.
    fn draw_flash(&mut self, canvas: &mut Canvas<Window>, flash: f32, fade: f32, w: f32, h: f32) {
        if flash > 0.02 {
            self.pixel.tex.set_color_mod(255, 240, 220);
            self.pixel.tex.set_alpha_mod((flash * 14.0 * fade) as u8);
            self.pixel.tex.set_blend_mode(BlendMode::Add);
            let _ = canvas.copy_f(&self.pixel.tex, None, FRect::new(0.0, 0.0, w, h));
            self.pixel.tex.set_blend_mode(BlendMode::Blend);
        }
    }
}

/// Disegna `s` centrato in (x, y), largo `w` e alto `h`, ruotato di `angle`
/// gradi, con opacità e colore.
#[allow(clippy::too_many_arguments)]
fn blit(
    s: &mut Sprite,
    canvas: &mut Canvas<Window>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle: f32,
    alpha: u8,
    color: [u8; 3],
) {
    if alpha == 0 {
        return;
    }
    s.tex.set_alpha_mod(alpha);
    s.tex.set_color_mod(color[0], color[1], color[2]);
    let _ = canvas.copy_ex_f(
        &s.tex,
        None,
        FRect::new(x - w / 2.0, y - h / 2.0, w, h),
        angle as f64,
        None,
        false,
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_ends() {
        assert!((ease_out_back(1.0) - 1.0).abs() < 1e-5);
        assert!(ease_out_back(0.0).abs() < 1e-5);
        assert!(ease_out_back(0.7) > 1.0);
        assert_eq!(smooth(-1.0), 0.0);
        assert_eq!(smooth(2.0), 1.0);
        assert_eq!(ease_out_expo(1.0), 1.0);
    }

    #[test]
    fn materialization_pulses_then_holds() {
        assert_eq!(solidity(0.5), 0.0);
        assert_eq!(solidity(LAND), 1.0);
        // Quattro pulsazioni: il pacco torna più trasparente fra l'una e
        // l'altra, ma ogni volta meno.
        let peak = |k: f32| solidity(MAT + PULSE * (k + 0.5));
        let trough = |k: f32| solidity(MAT + PULSE * k);
        for k in 1..4 {
            let k = k as f32;
            assert!(trough(k) < peak(k));
            assert!(trough(k) > trough(k - 1.0));
        }
    }

    #[test]
    fn three_seconds_of_final_composition() {
        assert!((EXIT - HOLD - 3.0).abs() < 1e-5);
        const { assert!(HOLD > BANG && HOLD > SUBTITLE && END > EXIT) };
    }
}
