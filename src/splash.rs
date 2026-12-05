//! L'animazione di avvio: il pacco dei dati arriva per teletrasporto (un
//! raggio di luce, l'immagine che si compone riga per riga mentre le stelle
//! sfrecciano), atterra con un'onda d'urto e una pioggia di pixel, le onde
//! del segnale si accendono e il nome "kerblam!" piomba lettera per lettera.
//! Poi tutto sale e sfuma nella schermata d'attesa.
//!
//! Le immagini si preparano una volta (in software, con la geometria
//! dell'icona di `art.rs`); ogni fotogramma la GPU le sposta, scala, ruota e
//! sfuma, a tempo con il monitor.

use crate::art::{self, ICON_CENTER, ICON_VIEW, Painter, Part, WAVE_CENTER};
use crate::ui::{Face, TextRenderer};
use anyhow::{Result, anyhow};
use rand::{Rng, SeedableRng};
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::{FPoint, FRect, Rect};
use sdl2::render::{BlendMode, Canvas, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};
use std::time::Instant;

/// Da qui tutto sale e sfuma; la schermata d'attesa compare sotto.
const EXIT: f32 = 2.75;
const END: f32 = 3.45;
/// Quando il pacco tocca terra.
const IMPACT: f32 = 1.0;
/// Il pacco occupa questa frazione del lato corto dello schermo.
const ICON_SIZE: f32 = 0.36;

struct Sprite<'a> {
    tex: Texture<'a>,
    w: f32,
    h: f32,
}

struct Star {
    /// Direzione dal centro e distanza iniziale (0..1 della mezza diagonale).
    angle: f32,
    dist: f32,
    size: f32,
    phase: f32,
}

struct Spark {
    angle: f32,
    speed: f32,
    size: f32,
    spin: f32,
    color: [u8; 4],
}

pub struct Splash<'a> {
    start: Instant,
    offset: f32,
    /// Il lato corto (16:9) con cui sono state preparate le immagini.
    unit: f32,
    parcel: Sprite<'a>,
    waves: Vec<Sprite<'a>>,
    glow: Sprite<'a>,
    ring: Sprite<'a>,
    dot: Sprite<'a>,
    beam: Sprite<'a>,
    pixel: Sprite<'a>,
    letters: Vec<(Sprite<'a>, f32)>,
    subtitle: Sprite<'a>,
    name: Sprite<'a>,
    stars: Vec<Star>,
    sparks: Vec<Spark>,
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

/// Un'immagine bianca che sfuma dal centro: `f(d)` dà l'opacità alla
/// distanza `d` (0 al centro, 1 al bordo).
fn radial(size: usize, f: impl Fn(f32) -> f32) -> Painter {
    let mut p = Painter::new(size, size);
    let c = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - c).hypot(y as f32 + 0.5 - c) / c).min(1.0);
            let a = (f(d).clamp(0.0, 1.0) * 255.0) as u8;
            let i = (y * size + x) * 4;
            p.buf[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
    p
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

/// Supera un po' l'arrivo e torna indietro.
fn ease_out_back(x: f32) -> f32 {
    let x = clamp01(x);
    let (c1, c3) = (1.70158, 2.70158);
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl<'a> Splash<'a> {
    pub fn new(
        tc: &'a TextureCreator<WindowContext>,
        text: &mut TextRenderer,
        ww: u32,
        wh: u32,
        name: &str,
    ) -> Result<Self> {
        let unit = (wh as f32).min(ww as f32 * 9.0 / 16.0).max(240.0);
        // Un po' più grandi del necessario: il pacco viene ingrandito.
        let icon_px = (unit * ICON_SIZE * 1.3).round().clamp(64.0, 1400.0);
        let n = icon_px as usize;
        let parcel = sprite(tc, &art::render_icon(n, |p| p == Part::Parcel), false)?;
        let waves = (0..3)
            .map(|i| sprite(tc, &art::render_icon(n, |p| p == Part::Wave(i)), false))
            .collect::<Result<Vec<_>>>()?;
        let glow = sprite(tc, &radial(256, |d| (1.0 - d).powf(2.2)), true)?;
        let ring = sprite(
            tc,
            &radial(512, |d| (-((d - 0.92) / 0.035).powi(2)).exp()),
            true,
        )?;
        let dot = sprite(tc, &radial(32, |d| (1.0 - d).powf(1.6)), true)?;
        let mut beam = Painter::new(64, 256);
        for y in 0..256 {
            let v = smooth(y as f32 / 40.0) * smooth((255 - y) as f32 / 40.0);
            for x in 0..64 {
                let u = (x as f32 + 0.5 - 32.0) / 32.0;
                let a = ((-(u * 2.4).powi(2)).exp() * v * 255.0) as u8;
                let i = (y * 64 + x) * 4;
                beam.buf[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
            }
        }
        let beam = sprite(tc, &beam, true)?;
        let mut px = Painter::new(4, 4);
        px.fill(0, 0, 4, 4, [255; 4]);
        let pixel = sprite(tc, &px, false)?;

        let letter_px = unit * 0.15;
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
                unit * 0.036,
                [190, 196, 210, 255],
            ),
            false,
        )?;
        let name = sprite(
            tc,
            &text.render(Face::Mono, name, unit * 0.028, art::CYAN),
            false,
        )?;

        let mut rng = rand::rngs::StdRng::seed_from_u64(0x6b62_6c6d);
        let stars = (0..110)
            .map(|_| Star {
                angle: rng.gen_range(0.0..std::f32::consts::TAU),
                dist: rng.gen_range(0.04f32..1.0).sqrt(),
                size: rng.gen_range(0.6..1.8),
                phase: rng.gen_range(0.0..std::f32::consts::TAU),
            })
            .collect();
        let palette = [art::AMBER, art::CYAN, art::LIGHT, [255, 216, 119, 255]];
        let sparks = (0..56)
            .map(|_| Spark {
                angle: rng.gen_range(0.0..std::f32::consts::TAU),
                speed: rng.gen_range(0.35..1.0),
                size: rng.gen_range(0.008..0.02),
                spin: rng.gen_range(-540.0..540.0),
                color: palette[rng.gen_range(0..palette.len())],
            })
            .collect();

        Ok(Self {
            start: Instant::now(),
            offset: 0.0,
            unit,
            parcel,
            waves,
            glow,
            ring,
            dot,
            beam,
            pixel,
            letters,
            subtitle,
            name,
            stars,
            sparks,
        })
    }

    fn t(&self) -> f32 {
        self.start.elapsed().as_secs_f32() + self.offset
    }

    pub fn done(&self) -> bool {
        self.t() >= END
    }

    /// Salta alla fine (tasto, clic, o c'è un codice da mostrare).
    pub fn skip(&mut self) {
        let t = self.t();
        if t < EXIT {
            self.offset += EXIT - t;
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
        // L'animazione se ne va prima che compaia la schermata d'attesa.
        let exit = smooth((t - EXIT) / 0.45);
        let fade = 1.0 - exit;
        let (cx, cy) = (w / 2.0, h * 0.40 - u * 0.09 * exit);
        let size = u * ICON_SIZE;
        // Dal riquadro 108x108 dell'icona allo schermo.
        let vs = size / ICON_VIEW;
        let at = |vx: f32, vy: f32| {
            (
                cx + (vx - ICON_CENTER.0) * vs,
                cy + (vy - ICON_CENTER.1) * vs,
            )
        };

        canvas.set_draw_color(Color::RGB(art::BG[0], art::BG[1], art::BG[2]));
        canvas.clear();

        // Stelle: sfrecciano durante il teletrasporto, poi vanno piano.
        let half_diag = w.hypot(h) / 2.0;
        let warp = ease_out_cubic(t / 1.3);
        let speed = 3.0 * (1.0 - clamp01(t / 1.3)).powi(2) / 1.3;
        for s in &self.stars {
            let r = s.dist * half_diag * (0.35 + 1.6 * warp + 0.03 * t);
            let (sx, sy) = (cx + r * s.angle.cos(), cy + r * s.angle.sin());
            if sx < -20.0 || sy < -20.0 || sx > w + 20.0 || sy > h + 20.0 {
                continue;
            }
            let tw = 0.55 + 0.45 * (t * 2.6 + s.phase).sin();
            let a = (fade * smooth(t / 0.25) * tw * 200.0) as u8;
            let d = s.size * u / 540.0;
            let len = (s.dist * half_diag * 1.6 * speed * 0.045).max(d * 2.0);
            self.pixel.tex.set_alpha_mod(a / 2);
            self.pixel.tex.set_color_mod(200, 225, 255);
            let _ = canvas.copy_ex_f(
                &self.pixel.tex,
                None,
                FRect::new(sx - len / 2.0, sy - d / 4.0, len, d / 2.0),
                s.angle.to_degrees() as f64,
                None,
                false,
                false,
            );
            blit(
                &mut self.dot,
                canvas,
                sx,
                sy,
                d * 3.0,
                d * 3.0,
                0.0,
                a,
                [210, 230, 255],
            );
        }

        // Il raggio del teletrasporto.
        let beam_a = smooth((t - 0.05) / 0.3) * (1.0 - smooth((t - 0.75) / 0.4));
        if beam_a > 0.0 {
            let (bx, _) = at(43.0, 0.0);
            blit(
                &mut self.beam,
                canvas,
                bx,
                h / 2.0,
                u * 0.30,
                h * 1.1,
                0.0,
                (beam_a * 120.0) as u8,
                art::CYAN[..3].try_into().unwrap(),
            );
            blit(
                &mut self.beam,
                canvas,
                bx,
                h / 2.0,
                u * 0.05,
                h * 1.1,
                0.0,
                (beam_a * 200.0) as u8,
                [220, 255, 255],
            );
        }

        // Il bagliore dietro il pacco, con il lampo dell'atterraggio.
        let flash = if t > IMPACT {
            (-(t - IMPACT) * 5.0).exp()
        } else {
            0.0
        };
        let glow_a =
            (0.32 * smooth((t - 0.45) / 0.55) + 0.55 * flash + 0.04 * (t * 2.0).sin()) * fade;
        if glow_a > 0.0 {
            let (gx, gy) = at(46.0, 58.0);
            let g = size * (1.9 + 0.5 * flash);
            blit(
                &mut self.glow,
                canvas,
                gx,
                gy,
                g,
                g,
                0.0,
                (clamp01(glow_a) * 255.0) as u8,
                [255, 180, 60],
            );
        }

        // Il pacco: si compone a righe (teletrasporto), poi atterra.
        let mat = clamp01((t - 0.15) / 0.8);
        let pa = (fade * 255.0) as u8;
        if t < IMPACT {
            let m = 0.82 + 0.18 * ease_out_back(mat);
            let side = ICON_VIEW * vs * m;
            let (ox, oy) = (cx - ICON_CENTER.0 * vs * m, cy - ICON_CENTER.1 * vs * m);
            let strips = 26;
            let tex_h = self.parcel.h as i32;
            self.parcel.tex.set_color_mod(
                lerp(150.0, 255.0, mat) as u8,
                lerp(235.0, 255.0, mat) as u8,
                255,
            );
            // Quasi composto: tutto in una volta, senza giunture fra le righe.
            let strips = if mat > 0.97 { 1 } else { strips };
            for i in 0..strips {
                let (y0, y1) = (i * tex_h / strips, (i + 1) * tex_h / strips);
                let row = i as f32 / strips as f32;
                let a = clamp01((mat * 1.3 - row) * 5.0);
                if a <= 0.0 || y1 <= y0 {
                    continue;
                }
                let jitter =
                    (1.0 - mat).powi(2) * (i as f32 * 12.9898 + t * 61.0).sin() * size * 0.09;
                self.parcel.tex.set_alpha_mod((a * 255.0) as u8);
                let _ = canvas.copy_f(
                    &self.parcel.tex,
                    Rect::new(0, y0, self.parcel.w as u32, (y1 - y0) as u32),
                    FRect::new(
                        ox + jitter,
                        oy + y0 as f32 / self.parcel.h * side,
                        side,
                        // Un pixel in più: le righe si sovrappongono un poco.
                        (y1 - y0) as f32 / self.parcel.h * side + 1.0,
                    ),
                );
            }
            // La linea che compone il pacco.
            if mat > 0.0 && mat < 1.0 {
                let (_, top) = at(0.0, 22.0);
                let (_, bot) = at(0.0, 92.0);
                let y = lerp(top, bot, (mat * 1.3).min(1.0));
                let lw = size * 0.75;
                blit(
                    &mut self.beam,
                    canvas,
                    cx - 11.0 * vs,
                    y,
                    size * 0.05,
                    lw,
                    90.0,
                    230,
                    [200, 255, 255],
                );
            }
        } else {
            // Schiacciato all'atterraggio, poi rimbalza (molla smorzata).
            let d = t - IMPACT;
            let sq = 0.13 * (-d * 8.0).exp() * (d * 26.0).cos();
            let (sx, sy) = (1.0 + sq, 1.0 - sq);
            let anchor = (ICON_CENTER.0 - 11.0, 88.0);
            let (ax, ay) = at(anchor.0, anchor.1);
            self.parcel.tex.set_color_mod(255, 255, 255);
            self.parcel.tex.set_alpha_mod(pa);
            let _ = canvas.copy_f(
                &self.parcel.tex,
                None,
                FRect::new(
                    ax - anchor.0 * vs * sx,
                    ay - anchor.1 * vs * sy,
                    ICON_VIEW * vs * sx,
                    ICON_VIEW * vs * sy,
                ),
            );
        }

        // Onde d'urto e pioggia di pixel.
        if t > IMPACT {
            let (rx, ry) = at(43.0, 74.0);
            for (delay, color) in [(0.0, [255, 196, 64]), (0.12, [92, 225, 230])] {
                let d = (t - IMPACT - delay) / 0.95;
                if (0.0..1.0).contains(&d) {
                    let r = u * (0.12 + 0.95 * ease_out_cubic(d));
                    let a = ((1.0 - d).powf(1.6) * 230.0 * fade) as u8;
                    blit(
                        &mut self.ring,
                        canvas,
                        rx,
                        ry,
                        r * 2.0,
                        r * 2.0 * 0.55,
                        0.0,
                        a,
                        color,
                    );
                }
            }
            let d = t - IMPACT;
            let (px0, py0) = at(43.0, 60.0);
            for s in &self.sparks {
                let life = 1.25;
                if d > life {
                    break;
                }
                let dist = s.speed * u * 0.75 * (1.0 - (-d * 3.2).exp());
                let x = px0 + dist * s.angle.cos();
                let y = py0 + dist * s.angle.sin() * 0.8 + u * 0.12 * d * d;
                let a = ((1.0 - d / life).powf(1.3) * 255.0 * fade) as u8;
                let sz = s.size * u * (1.0 - 0.5 * d / life);
                self.pixel
                    .tex
                    .set_color_mod(s.color[0], s.color[1], s.color[2]);
                self.pixel.tex.set_alpha_mod(a);
                let _ = canvas.copy_ex_f(
                    &self.pixel.tex,
                    None,
                    FRect::new(x - sz / 2.0, y - sz / 2.0, sz, sz),
                    (s.spin * d) as f64,
                    None,
                    false,
                    false,
                );
                blit(
                    &mut self.dot,
                    canvas,
                    x,
                    y,
                    sz * 3.5,
                    sz * 3.5,
                    0.0,
                    a / 3,
                    s.color[..3].try_into().unwrap(),
                );
            }
        }

        // Le onde del segnale si accendono una dopo l'altra, poi pulsano.
        let (wx, wy) = at(WAVE_CENTER.0, WAVE_CENTER.1);
        for (i, wave) in self.waves.iter_mut().enumerate() {
            let p = clamp01((t - 1.15 - i as f32 * 0.14) / 0.4);
            if p <= 0.0 {
                continue;
            }
            let pulse = if t > 1.9 {
                0.72 + 0.28 * ((t - 1.9) * 4.2 - i as f32 * 0.9).cos()
            } else {
                1.0
            };
            let m = 0.45 + 0.55 * ease_out_back(p);
            let a = (clamp01(p * 2.0) * pulse * fade * 255.0) as u8;
            wave.tex.set_alpha_mod(a);
            let side = ICON_VIEW * vs * m;
            let _ = canvas.copy_f(
                &wave.tex,
                None,
                FRect::new(
                    wx - WAVE_CENTER.0 * vs * m,
                    wy - WAVE_CENTER.1 * vs * m,
                    side,
                    side,
                ),
            );
        }

        // "kerblam!": le lettere piombano dall'alto una alla volta.
        let total: f32 = self.letters.iter().map(|(_, adv)| adv * k).sum();
        let (_, icon_bottom) = at(0.0, 88.0);
        let top = icon_bottom + u * 0.055;
        let mut x = cx - total / 2.0;
        let n = self.letters.len();
        for (i, (l, adv)) in self.letters.iter_mut().enumerate() {
            let adv = *adv * k;
            let p = clamp01((t - 1.22 - i as f32 * 0.065) / 0.5);
            if p > 0.0 {
                let e = ease_out_back(p);
                let scale = lerp(2.1, 1.0, e);
                let (lw, lh) = (l.w * k * scale, l.h * k * scale);
                let lx = x + adv / 2.0;
                let ly = top + l.h * k / 2.0 - (1.0 - ease_out_cubic(p)) * u * 0.06;
                let d = t - 1.22 - i as f32 * 0.065;
                let angle = if i == n - 1 {
                    28.0 * (-d * 5.0).exp() * (d * 18.0).cos()
                } else {
                    0.0
                };
                let a = (clamp01(p * 2.5) * fade * 255.0) as u8;
                l.tex.set_alpha_mod(a);
                let _ = canvas.copy_ex_f(
                    &l.tex,
                    None,
                    FRect::new(lx - lw / 2.0, ly - lh / 2.0, lw, lh),
                    angle as f64,
                    FPoint::new(lw / 2.0, lh * 0.85),
                    false,
                    false,
                );
            }
            x += adv;
        }

        // Sottotitolo e nome dello schermo.
        let line = self
            .letters
            .first()
            .map(|(l, _)| l.h * k)
            .unwrap_or(u * 0.15);
        let mut y = top + line * 0.98;
        for (sp, start) in [(&mut self.subtitle, 1.85f32), (&mut self.name, 2.05)] {
            let p = smooth((t - start) / 0.45);
            if p > 0.0 {
                let (sw, sh) = (sp.w * k, sp.h * k);
                sp.tex.set_alpha_mod((p * fade * 255.0) as u8);
                let _ = canvas.copy_f(
                    &sp.tex,
                    None,
                    FRect::new(cx - sw / 2.0, y + (1.0 - p) * u * 0.025, sw, sh),
                );
            }
            y += sp.h * k * 1.25;
        }

        // Un lampo leggero su tutto lo schermo all'atterraggio.
        if flash > 0.02 {
            self.pixel.tex.set_color_mod(255, 240, 210);
            self.pixel.tex.set_alpha_mod((flash * 38.0) as u8);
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
    }
}
