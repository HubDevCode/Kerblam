//! I suoni dell'animazione di avvio, sintetizzati qui (nessun file audio):
//! leggeri, sotto il livello normale, ognuno a tempo con un momento
//! dell'animazione (`splash::cue`).
//!
//! - il vortice: vento filtrato che gira da un canale all'altro, con un
//!   bordone basso, e che viene risucchiato prima dell'arrivo;
//! - la materializzazione: quattro respiri che salgono e scendono di tono,
//!   uno per ogni pulsazione del pacco;
//! - l'arrivo: un colpo morbido e un riflesso di vetro;
//! - le onde del segnale: tre note brevi che salgono;
//! - il "!": un piccolo rintocco; il nome: tasti battuti piano;
//! - il riflesso di luce sul nome e l'uscita: un soffio.
//!
//! Tutto passa in un riverbero corto che dà spazio senza impastare.

use crate::splash::cue;

const SR: f32 = crate::media::SAMPLE_RATE as f32;
const TAU: f32 = std::f32::consts::TAU;

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Rumore bianco (xorshift), sempre uguale.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Low,
    High,
    Band,
}

/// Filtro biquadratico (formule RBJ).
#[derive(Default, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(kind: Kind, fc: f32, q: f32) -> Self {
        let mut f = Self::default();
        f.set(kind, fc, q);
        f
    }

    fn set(&mut self, kind: Kind, fc: f32, q: f32) {
        let w0 = TAU * fc.clamp(20.0, SR * 0.45) / SR;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let (b0, b1, b2) = match kind {
            Kind::Low => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0),
            Kind::High => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0),
            Kind::Band => (alpha, 0.0, -alpha),
        };
        let a0 = 1.0 + alpha;
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = -2.0 * c / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Guadagno che porta il rumore filtrato passa-banda a un valore efficace
/// di circa 1, qualunque sia la banda.
fn band_gain(fc: f32, q: f32) -> f32 {
    let bw = (fc / q).max(10.0);
    1.0 / (0.577 * (bw / (SR / 2.0)).sqrt())
}

struct Mix {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Mix {
    fn len(&self) -> usize {
        self.l.len()
    }

    /// `pan` da -1 (sinistra) a 1 (destra), a potenza costante.
    fn add(&mut self, i: usize, v: f32, pan: f32) {
        if i < self.l.len() {
            let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            self.l[i] += v * a.cos();
            self.r[i] += v * a.sin();
        }
    }

    fn range(&self, t0: f32, dur: f32) -> std::ops::Range<usize> {
        let a = ((t0.max(0.0)) * SR) as usize;
        let b = (((t0 + dur) * SR) as usize).min(self.len());
        a.min(b)..b
    }
}

/// Il vortice: vento che gira e un bordone, poi il risucchio.
fn vortex(m: &mut Mix) {
    let mut n = Noise(0x9e37_79b9);
    let mut bp = Biquad::default();
    let mut gain = 1.0;
    let end = cue::LAND;
    for i in m.range(0.0, end) {
        let t = i as f32 / SR;
        let suck = smooth((t - (cue::LAND - 0.55)) / 0.5);
        let env = smooth(t / 1.1)
            * (0.55 + 0.45 * smooth((t - 1.0) / 1.2))
            * (1.0 - smooth((t - (end - 0.12)) / 0.12));
        if i % 32 == 0 {
            let fc = 260.0 + 420.0 * smooth(t / 2.2) + 2400.0 * suck * suck;
            let q = 2.5 + 4.0 * suck;
            bp.set(Kind::Band, fc, q);
            gain = band_gain(fc, q);
        }
        let wind = bp.run(n.next()) * gain * env * (0.026 + 0.03 * suck);
        let pan = 0.75 * (TAU * (0.28 + 0.9 * suck) * t).sin();
        m.add(i, wind, pan);
        let drone = ((TAU * 65.4 * t).sin() * 0.6 + (TAU * 98.0 * t).sin() * 0.3)
            * env
            * (1.0 - suck)
            * 0.018;
        m.add(i, drone, 0.0);
    }
}

/// Un respiro della materializzazione, al culmine in `peak`; `k` da 0 a 3:
/// ognuno un po' più presente e più alto del precedente.
fn breath(m: &mut Mix, peak: f32, k: usize) {
    let dur = cue::PULSE * 1.35;
    let start = peak - dur / 2.0;
    let mut n = Noise(0x1234_5678 + k as u32 * 977);
    let mut bp = Biquad::default();
    let mut gain = 1.0;
    let (mut ph1, mut ph2) = (0.0f32, 0.0f32);
    let amp = 0.075 * (0.55 + 0.45 * k as f32 / 3.0);
    let base = 132.0 * (1.0 + 0.05 * k as f32);
    let pan = if k.is_multiple_of(2) { -0.18 } else { 0.18 };
    for i in m.range(start, dur) {
        let t = i as f32 / SR;
        let x = (t - start) / dur;
        let env = (std::f32::consts::PI * x).sin().powi(2);
        // Sale e scende di tono, come un respiro.
        let f = base * (1.0 + 0.5 * (std::f32::consts::PI * x).sin());
        ph1 = (ph1 + TAU * f * 1.006 / SR) % TAU;
        ph2 = (ph2 + TAU * f * 0.994 / SR) % TAU;
        let tone: f32 = (1..=5)
            .map(|h| ((h as f32 * ph1).sin() + (h as f32 * ph2).sin()) / (h as f32).powf(1.5))
            .sum::<f32>()
            * 0.28;
        if i % 32 == 0 {
            let fc = f * 5.0;
            bp.set(Kind::Band, fc, 4.0);
            gain = band_gain(fc, 4.0);
        }
        let air = bp.run(n.next()) * gain * 0.35;
        let trem = 1.0 - 0.22 * (0.5 + 0.5 * (TAU * 7.5 * t).sin());
        m.add(i, (tone + air) * env * trem * amp, pan);
    }
}

/// L'arrivo: colpo morbido, sbuffo, riflesso di vetro.
fn land(m: &mut Mix) {
    let t0 = cue::LAND;
    let mut n = Noise(0xdead_beef);
    let mut lp = Biquad::new(Kind::Low, 700.0, 0.7);
    let mut ph = 0.0f32;
    for i in m.range(t0, 1.4) {
        let d = i as f32 / SR - t0;
        let attack = smooth(d / 0.004);
        let f = 44.0 + 75.0 * (-d * 14.0).exp();
        ph = (ph + TAU * f / SR) % TAU;
        let body = ph.sin() * (-d * 7.5).exp() * 0.30 * attack;
        let puff = lp.run(n.next()) * (-d * 28.0).exp() * 0.30 * attack;
        let glass = ((TAU * 2093.0 * d).sin() * 0.5
            + (TAU * 3136.0 * d).sin() * 0.32
            + (TAU * 4186.0 * d).sin() * 0.16)
            * (-d * 3.8).exp()
            * 0.018
            * attack;
        m.add(i, body + puff, 0.0);
        m.add(i, glass, 0.25);
    }
}

/// Una nota breve e pulita.
fn blip(m: &mut Mix, t0: f32, f: f32, amp: f32, pan: f32) {
    for i in m.range(t0, 0.4) {
        let d = i as f32 / SR - t0;
        let env = smooth(d / 0.003) * (-d * 15.0).exp();
        let v = ((TAU * f * d).sin() + 0.2 * (TAU * 2.0 * f * d).sin()) * env * amp;
        m.add(i, v, pan);
    }
}

/// Il rintocco del "!".
fn chime(m: &mut Mix, t0: f32) {
    for i in m.range(t0, 1.2) {
        let d = i as f32 / SR - t0;
        let a = smooth(d / 0.002);
        let v = ((TAU * 1318.5 * d).sin() * (-d * 4.5).exp()
            + (TAU * 1975.5 * d).sin() * 0.55 * (-d * 6.0).exp()
            + (TAU * 2637.0 * d).sin() * 0.25 * (-d * 9.0).exp())
            * a
            * 0.03;
        m.add(i, v, 0.05);
    }
}

/// Tasti battuti piano: un clic per lettera del nome.
fn ticks(m: &mut Mix, t0: f32, count: usize, step: f32) {
    let mut n = Noise(0x0bad_cafe);
    let mut hp = Biquad::new(Kind::High, 2500.0, 0.7);
    for k in 0..count {
        let s = t0 + k as f32 * step;
        let amp = 0.035 * (0.75 + 0.25 * ((k * 7 % 5) as f32 / 4.0));
        for i in m.range(s, 0.03) {
            let d = i as f32 / SR - s;
            let v = (hp.run(n.next()) + 0.4 * (TAU * 3400.0 * d).sin()) * (-d * 500.0).exp();
            m.add(i, v * amp, 0.1);
        }
    }
}

/// Un soffio: rumore in una banda che scivola da `f0` a `f1`.
#[allow(clippy::too_many_arguments)]
fn air(m: &mut Mix, t0: f32, dur: f32, f0: f32, f1: f32, q: f32, amp: f32, pan: (f32, f32)) {
    let mut n = Noise(0x5eed_0000 ^ (t0 * 1000.0) as u32);
    let mut bp = Biquad::default();
    let mut gain = 1.0;
    for i in m.range(t0, dur) {
        let x = (i as f32 / SR - t0) / dur;
        if i % 32 == 0 {
            let fc = f0 * (f1 / f0).powf(x);
            bp.set(Kind::Band, fc, q);
            gain = band_gain(fc, q);
        }
        let env = (std::f32::consts::PI * x).sin().max(0.0).powf(1.6);
        let v = bp.run(n.next()) * gain * env * amp;
        m.add(i, v, pan.0 + (pan.1 - pan.0) * x);
    }
}

/// Il tappeto dei tre secondi finali: un accordo caldo, appena udibile, che
/// respira con le onde del segnale e sfuma con l'uscita.
fn pad(m: &mut Mix) {
    let (t0, t1) = (cue::LAND + 0.3, cue::END);
    for i in m.range(t0, t1 - t0) {
        let t = i as f32 / SR;
        let env = smooth((t - t0) / 0.9) * (1.0 - smooth((t - cue::EXIT) / (cue::END - cue::EXIT)));
        let breathe = 0.8 + 0.2 * (TAU * 0.35 * t).sin();
        let v = (TAU * 220.0 * t).sin() * 0.5
            + (TAU * 329.6 * t).sin() * 0.35
            + (TAU * 440.0 * t * 1.002).sin() * 0.15
            + (TAU * 659.3 * t).sin() * 0.06;
        m.add(i, v * env * breathe * 0.014, (TAU * 0.11 * t).sin() * 0.3);
    }
}

/// Riverbero corto (Schroeder/Freeverb: quattro pettini e due passa-tutto
/// per canale).
fn reverb(l: &[f32], r: &[f32], wet: f32) -> (Vec<f32>, Vec<f32>) {
    struct Comb {
        buf: Vec<f32>,
        i: usize,
        filt: f32,
    }
    struct All {
        buf: Vec<f32>,
        i: usize,
    }
    let k = SR / 44_100.0;
    let make = |spread: usize| {
        let combs: Vec<Comb> = [1116usize, 1277, 1422, 1557]
            .iter()
            .map(|&d| Comb {
                buf: vec![0.0; ((d + spread) as f32 * k) as usize],
                i: 0,
                filt: 0.0,
            })
            .collect();
        let alls: Vec<All> = [556usize, 341]
            .iter()
            .map(|&d| All {
                buf: vec![0.0; ((d + spread) as f32 * k) as usize],
                i: 0,
            })
            .collect();
        (combs, alls)
    };
    let (fb, damp) = (0.80, 0.32);
    let run = |input: &[f32], spread: usize| {
        let (mut combs, mut alls) = make(spread);
        input
            .iter()
            .map(|&x| {
                let x = x * 0.25;
                let mut out = 0.0;
                for c in &mut combs {
                    let y = c.buf[c.i];
                    c.filt = y * (1.0 - damp) + c.filt * damp;
                    c.buf[c.i] = x + c.filt * fb;
                    c.i = (c.i + 1) % c.buf.len();
                    out += y;
                }
                for a in &mut alls {
                    let b = a.buf[a.i];
                    a.buf[a.i] = out + b * 0.5;
                    a.i = (a.i + 1) % a.buf.len();
                    out = b - out;
                }
                out * wet
            })
            .collect::<Vec<f32>>()
    };
    let mono: Vec<f32> = l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect();
    (run(&mono, 0), run(&mono, 23))
}

/// La colonna sonora dell'animazione: PCM s16 interleaved, stereo, 48 kHz.
pub fn soundtrack() -> Vec<i16> {
    let len = (cue::END * SR) as usize;
    let mut m = Mix {
        l: vec![0.0; len],
        r: vec![0.0; len],
    };
    vortex(&mut m);
    for k in 0..cue::PULSES {
        breath(&mut m, cue::MAT + cue::PULSE * (k as f32 + 0.5), k);
    }
    // Il risucchio del vortice, che finisce esattamente all'arrivo.
    air(
        &mut m,
        cue::LAND - 0.5,
        0.52,
        500.0,
        5200.0,
        3.0,
        0.03,
        (0.4, 0.0),
    );
    land(&mut m);
    for (k, f) in [880.0, 1174.7, 1568.0].into_iter().enumerate() {
        blip(
            &mut m,
            cue::WAVES + k as f32 * cue::WAVE_STEP,
            f,
            0.045,
            0.35,
        );
    }
    // Le lettere salgono: un fruscio leggero da sinistra a destra.
    air(
        &mut m,
        cue::LETTERS - 0.05,
        cue::LETTER_STEP * 8.0 + 0.35,
        1800.0,
        4200.0,
        1.5,
        0.012,
        (-0.5, 0.5),
    );
    chime(&mut m, cue::BANG);
    ticks(&mut m, cue::NAME, cue::NAME_CHARS, cue::NAME_STEP);
    air(
        &mut m,
        cue::SHEEN,
        cue::SHEEN_DUR,
        5000.0,
        9000.0,
        2.0,
        0.008,
        (-0.4, 0.4),
    );
    air(
        &mut m,
        cue::EXIT,
        cue::END - cue::EXIT,
        2400.0,
        500.0,
        1.8,
        0.01,
        (0.0, 0.0),
    );
    pad(&mut m);
    // Un valore non valido zittirebbe tutto il riverbero da lì in poi.
    for v in m.l.iter_mut().chain(m.r.iter_mut()) {
        if !v.is_finite() {
            *v = 0.0;
        }
    }

    let (wl, wr) = reverb(&m.l, &m.r, 0.9);
    let mut out = Vec::with_capacity(len * 2);
    for i in 0..len {
        // Sfumature di pochi ms a inizio e fine, e niente distorsioni brusche.
        let edge = smooth(i as f32 / (SR * 0.005)) * smooth((len - i) as f32 / (SR * 0.02));
        for v in [m.l[i] + wl[i], m.r[i] + wr[i]] {
            let s = (v * 1.1).tanh() * edge;
            out.push((s * 32767.0 * 0.85) as i16);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soundtrack_is_gentle() {
        let pcm = soundtrack();
        assert_eq!(pcm.len(), (cue::END * SR) as usize * 2);
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
        // Presente ma delicato: sotto -3 dBFS, sopra -30.
        assert!(peak < 23_000, "picco {peak}");
        assert!(peak > 1_000, "picco {peak}");
        // Nessun buco di silenzio assoluto dopo l'inizio (un NaN nel
        // riverbero zittirebbe tutto il resto).
        let sr = SR as usize * 2;
        for k in 1..(cue::END as usize) {
            let seg = &pcm[k * sr - sr / 10..k * sr];
            assert!(seg.iter().any(|&s| s != 0), "silenzio a {k} s");
        }
        // Comincia e finisce nel silenzio.
        assert!(pcm[..20].iter().all(|s| s.unsigned_abs() < 200));
        assert!(pcm[pcm.len() - 20..].iter().all(|s| s.unsigned_abs() < 200));
    }
}
