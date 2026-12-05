//! Disegno in software e l'icona di kerblam!.
//!
//! L'icona è un pacco (i dati che viaggiano dal computer allo schermo) visto
//! in prospettiva, con il punto esclamativo sul fronte e le onde del segnale
//! che partono dall'angolo. La geometria sta qui, in un riquadro 108x108: la
//! stessa serve per l'icona della finestra, per l'animazione di avvio e per i
//! file `assets/kerblam.svg` e `android/res/drawable/*.xml` (rigenerati dal
//! test `icon_files_are_up_to_date` con `KERBLAM_WRITE_ICONS=1`).

pub type Pt = (f32, f32);

/// Un'immagine RGBA in memoria, con fusione "sopra" e antialiasing.
pub struct Painter {
    pub w: usize,
    pub h: usize,
    pub buf: Vec<u8>,
}

impl Painter {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            buf: vec![0; w * h * 4],
        }
    }

    pub fn blend(&mut self, x: usize, y: usize, c: [u8; 4], cover: f32) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = (y * self.w + x) * 4;
        let a = (c[3] as f32 / 255.0) * cover;
        let d = &mut self.buf[i..i + 4];
        let da = d[3] as f32 / 255.0;
        let oa = a + da * (1.0 - a);
        if oa <= 0.0 {
            return;
        }
        for k in 0..3 {
            d[k] = ((c[k] as f32 * a + d[k] as f32 * da * (1.0 - a)) / oa) as u8;
        }
        d[3] = (oa * 255.0) as u8;
    }

    pub fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, c: [u8; 4]) {
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                self.blend(xx, yy, c, 1.0);
            }
        }
    }

    /// Riempie i contorni con la regola pari-dispari (un contorno dentro un
    /// altro fa un buco), con antialiasing: copertura esatta in orizzontale,
    /// 5 sottorighe in verticale.
    pub fn fill_path(&mut self, contours: &[Vec<Pt>], c: [u8; 4]) {
        const SS: usize = 5;
        let pts = contours.iter().flatten();
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in pts {
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
        }
        if minx > maxx {
            return;
        }
        let x0 = minx.floor().max(0.0) as usize;
        let x1 = (maxx.ceil().max(0.0) as usize + 1).min(self.w);
        let y0 = miny.floor().max(0.0) as usize;
        let y1 = (maxy.ceil().max(0.0) as usize).min(self.h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let mut cov = vec![0f32; x1 - x0 + 1];
        let mut xs: Vec<f32> = Vec::new();
        for py in y0..y1 {
            cov.fill(0.0);
            for s in 0..SS {
                let sy = py as f32 + (s as f32 + 0.5) / SS as f32;
                xs.clear();
                for c in contours {
                    for i in 0..c.len() {
                        let (a, b) = (c[i], c[(i + 1) % c.len()]);
                        if (a.1 <= sy) != (b.1 <= sy) {
                            xs.push(a.0 + (sy - a.1) / (b.1 - a.1) * (b.0 - a.0));
                        }
                    }
                }
                xs.sort_by(f32::total_cmp);
                for pair in xs.as_chunks::<2>().0 {
                    let l = pair[0].max(x0 as f32) - x0 as f32;
                    let r = pair[1].min(x1 as f32) - x0 as f32;
                    if r > l {
                        span(&mut cov, l, r, 1.0 / SS as f32);
                    }
                }
            }
            for (i, &v) in cov.iter().enumerate() {
                if v > 0.0 {
                    self.blend(x0 + i, py, c, v.min(1.0));
                }
            }
        }
    }

    /// Debug: l'immagine su sfondo nero, in PPM.
    pub fn save_ppm(&self, path: &std::path::Path) {
        let mut out = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        for px in self.buf.as_chunks::<4>().0 {
            let a = px[3] as u32;
            out.extend(px[..3].iter().map(|&c| (c as u32 * a / 255) as u8));
        }
        if let Err(e) = std::fs::write(path, out) {
            tracing::warn!("salvataggio dell'immagine: {e}");
        }
    }
}

/// Aggiunge la copertura `w` da `l` a `r` (in pixel, frazionari).
fn span(cov: &mut [f32], l: f32, r: f32, w: f32) {
    let (li, ri) = (l.floor() as usize, r.floor() as usize);
    if li == ri {
        cov[li] += (r - l) * w;
        return;
    }
    cov[li] += (li as f32 + 1.0 - l) * w;
    for v in &mut cov[li + 1..ri] {
        *v += w;
    }
    if ri < cov.len() {
        cov[ri] += (r - ri as f32) * w;
    }
}

// --- forme ------------------------------------------------------------------------

pub fn circle(cx: f32, cy: f32, r: f32) -> Vec<Pt> {
    let n = 72;
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Pt> {
    let mut out = Vec::new();
    let corners = [
        (x + w - r, y + r, -90.0f32),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
    ];
    for (cx, cy, start) in corners {
        for i in 0..=12 {
            let a = (start + i as f32 * 90.0 / 12.0).to_radians();
            out.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    out
}

/// Un arco spesso con le estremità arrotondate, da `a0` ad `a1` gradi
/// (y verso il basso: -90 è in alto).
pub fn arc_band(cx: f32, cy: f32, r: f32, thick: f32, a0: f32, a1: f32) -> Vec<Pt> {
    let (ro, ri, h) = (r + thick / 2.0, r - thick / 2.0, thick / 2.0);
    let n = 40;
    let at = |rad: f32, deg: f32| {
        let a = deg.to_radians();
        (cx + rad * a.cos(), cy + rad * a.sin())
    };
    let mut out = Vec::new();
    for i in 0..=n {
        out.push(at(ro, a0 + (a1 - a0) * i as f32 / n as f32));
    }
    // Estremità in a1: mezzo cerchio dall'esterno all'interno.
    let (ex, ey) = at(r, a1);
    for i in 1..12 {
        let a = (a1 + 180.0 * i as f32 / 12.0).to_radians();
        out.push((ex + h * a.cos(), ey + h * a.sin()));
    }
    for i in (0..=n).rev() {
        out.push(at(ri, a0 + (a1 - a0) * i as f32 / n as f32));
    }
    let (sx, sy) = at(r, a0);
    for i in 1..12 {
        let a = (a0 + 180.0 + 180.0 * i as f32 / 12.0).to_radians();
        out.push((sx + h * a.cos(), sy + h * a.sin()));
    }
    out
}

// --- l'icona ----------------------------------------------------------------------

pub const ICON_VIEW: f32 = 108.0;
pub const BG: [u8; 4] = [10, 12, 18, 255];
pub const AMBER: [u8; 4] = [255, 196, 64, 255];
pub const CYAN: [u8; 4] = [92, 225, 230, 255];
pub const LIGHT: [u8; 4] = [240, 242, 248, 255];

/// Le parti dell'icona, animate separatamente all'avvio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Background,
    Glow,
    Parcel,
    /// Le onde del segnale, dalla più vicina al pacco.
    Wave(u8),
}

pub struct Shape {
    pub part: Part,
    pub color: [u8; 4],
    pub contours: Vec<Vec<Pt>>,
}

/// Centro delle onde del segnale (riquadro 108x108).
pub const WAVE_CENTER: Pt = (72.5, 34.0);
/// Centro "visivo" dell'icona, che l'animazione mette al centro.
pub const ICON_CENTER: Pt = (54.0, 57.0);

pub fn icon_shapes() -> Vec<Shape> {
    // Il pacco in prospettiva isometrica: faccia sopra, fronte, fianco.
    let (tx, ty, hw, hh, d) = (43.0f32, 26.0f32, 28.0f32, 14.0f32, 34.0f32);
    let t = (tx, ty);
    let r = (tx + hw, ty + hh);
    let b = (tx, ty + 2.0 * hh);
    let l = (tx - hw, ty + hh);
    let down = |p: Pt| (p.0, p.1 + d);
    let lerp = |p: Pt, q: Pt, s: f32| (p.0 + (q.0 - p.0) * s, p.1 + (q.1 - p.1) * s);

    let shape = |part, color, contours| Shape {
        part,
        color,
        contours,
    };
    let mut out = vec![
        shape(
            Part::Background,
            BG,
            vec![rounded_rect(0.0, 0.0, ICON_VIEW, ICON_VIEW, 24.0)],
        ),
        shape(
            Part::Glow,
            [255, 196, 64, 24],
            vec![circle(ICON_CENTER.0 - 5.0, ICON_CENTER.1 + 1.0, 39.0)],
        ),
        // Sopra, fronte, fianco.
        shape(Part::Parcel, [255, 216, 119, 255], vec![vec![t, r, b, l]]),
        shape(Part::Parcel, AMBER, vec![vec![l, b, down(b), down(l)]]),
        shape(
            Part::Parcel,
            [227, 162, 43, 255],
            vec![vec![b, r, down(r), down(b)]],
        ),
    ];

    // Il nastro: sulla faccia sopra e giù per il fianco.
    let (p1, p2) = (lerp(l, t, 0.40), lerp(l, t, 0.60));
    let (p3, p4) = (lerp(b, r, 0.60), lerp(b, r, 0.40));
    out.push(shape(
        Part::Parcel,
        [237, 184, 80, 255],
        vec![vec![p1, p2, p3, p4]],
    ));
    out.push(shape(
        Part::Parcel,
        [204, 138, 26, 255],
        vec![vec![p4, p3, down(p3), down(p4)]],
    ));

    // Il punto esclamativo, inclinato come il fronte del pacco.
    let top = |x: f32| l.1 + (x - l.0) * hh / hw;
    let on_face = |x: f32, dy: f32| (x, top(x) + dy);
    let cx = (l.0 + b.0) / 2.0;
    out.push(shape(
        Part::Parcel,
        BG,
        vec![
            vec![
                on_face(cx - 3.0, 6.0),
                on_face(cx + 3.0, 6.0),
                on_face(cx + 2.2, 20.0),
                on_face(cx - 2.2, 20.0),
            ],
            vec![
                on_face(cx - 2.2, 23.5),
                on_face(cx + 2.2, 23.5),
                on_face(cx + 2.2, 27.5),
                on_face(cx - 2.2, 27.5),
            ],
        ],
    ));

    // Le onde del segnale: lo schermo che arriva.
    let (wx, wy) = WAVE_CENTER;
    for (i, (rad, alpha)) in [(8.0f32, 255u8), (13.5, 210), (19.0, 160)]
        .into_iter()
        .enumerate()
    {
        out.push(shape(
            Part::Wave(i as u8),
            [CYAN[0], CYAN[1], CYAN[2], alpha],
            vec![arc_band(wx, wy, rad, 3.6, -75.0, -15.0)],
        ));
    }
    out
}

/// L'icona (o solo alcune sue parti) disegnata in un quadrato di `size` pixel.
pub fn render_icon(size: usize, parts: impl Fn(Part) -> bool) -> Painter {
    let mut p = Painter::new(size, size);
    let k = size as f32 / ICON_VIEW;
    for s in icon_shapes().into_iter().filter(|s| parts(s.part)) {
        let contours: Vec<Vec<Pt>> = s
            .contours
            .iter()
            .map(|c| c.iter().map(|&(x, y)| (x * k, y * k)).collect())
            .collect();
        p.fill_path(&contours, s.color);
    }
    p
}

// --- file dell'icona --------------------------------------------------------------

#[cfg(test)]
fn path_data(contours: &[Vec<Pt>], dx: f32, dy: f32, k: f32) -> String {
    let mut d = String::new();
    for c in contours {
        for (i, &(x, y)) in c.iter().enumerate() {
            let (x, y) = (x * k + dx, y * k + dy);
            d.push_str(&format!(
                "{}{},{}",
                if i == 0 { "M" } else { "L" },
                num(x),
                num(y)
            ));
        }
        d.push('Z');
    }
    d
}

#[cfg(test)]
fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
fn hex_rgb(c: [u8; 4]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[cfg(test)]
pub fn icon_svg() -> String {
    let mut s = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 108 108\" width=\"512\" height=\"512\">\n\
         <!-- kerblam!: il pacco dei dati con le onde del segnale. Generato da src/art.rs. -->\n",
    );
    for sh in icon_shapes() {
        let op = if sh.color[3] == 255 {
            String::new()
        } else {
            format!(" fill-opacity=\"{}\"", num(sh.color[3] as f32 / 255.0))
        };
        s.push_str(&format!(
            "<path fill=\"#{}\"{op} fill-rule=\"evenodd\" d=\"{}\"/>\n",
            hex_rgb(sh.color),
            path_data(&sh.contours, 0.0, 0.0, 1.0)
        ));
    }
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
/// Vector drawable di Android: l'icona (108x108) o il banner per Android TV
/// (320x180, l'icona senza sfondo su fondo scuro).
pub fn icon_vector_xml(banner: bool) -> String {
    let (w, h) = if banner { (320, 180) } else { (108, 108) };
    let what = if banner {
        "Banner per Android TV (320x180)"
    } else {
        "Icona"
    };
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <!-- {what}: il pacco dei dati con le onde del segnale. Generato da src/art.rs. -->\n\
         <vector xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    \
         android:width=\"{w}dp\" android:height=\"{h}dp\"\n    \
         android:viewportWidth=\"{w}\" android:viewportHeight=\"{h}\">\n"
    );
    let (k, dx, dy) = if banner {
        let k = 1.45;
        (
            k,
            w as f32 / 2.0 - ICON_CENTER.0 * k,
            h as f32 / 2.0 - ICON_CENTER.1 * k,
        )
    } else {
        (1.0, 0.0, 0.0)
    };
    if banner {
        s.push_str(&format!(
            "    <path android:fillColor=\"#FF{}\" android:pathData=\"M0,0h{w}v{h}h-{w}z\" />\n",
            hex_rgb(BG)
        ));
    }
    for sh in icon_shapes() {
        if banner && sh.part == Part::Background {
            continue;
        }
        s.push_str(&format!(
            "    <path android:fillColor=\"#{:02X}{}\" android:fillType=\"evenOdd\"\n        android:pathData=\"{}\" />\n",
            sh.color[3],
            hex_rgb(sh.color),
            path_data(&sh.contours, dx, dy, k)
        ));
    }
    s.push_str("</vector>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_path_covers_area() {
        let mut p = Painter::new(20, 20);
        p.fill_path(
            &[vec![(2.0, 2.0), (12.0, 2.0), (12.0, 12.0), (2.0, 12.0)]],
            [255; 4],
        );
        let alpha: u32 = p.buf.as_chunks::<4>().0.iter().map(|c| c[3] as u32).sum();
        // 10x10 pixel pieni.
        assert!((alpha as f32 / 255.0 - 100.0).abs() < 1.0);
        // Un buco (pari-dispari).
        let mut p = Painter::new(20, 20);
        p.fill_path(
            &[
                vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)],
                vec![(5.0, 5.0), (15.0, 5.0), (15.0, 15.0), (5.0, 15.0)],
            ],
            [255; 4],
        );
        assert_eq!(p.buf[(10 * 20 + 10) * 4 + 3], 0);
        assert_eq!(p.buf[(2 * 20 + 2) * 4 + 3], 255);
    }

    #[test]
    fn icon_files_are_up_to_date() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let files = [
            ("assets/kerblam.svg", icon_svg()),
            (
                "android/res/drawable/ic_launcher.xml",
                icon_vector_xml(false),
            ),
            ("android/res/drawable/banner.xml", icon_vector_xml(true)),
        ];
        let write = std::env::var_os("KERBLAM_WRITE_ICONS").is_some();
        for (path, want) in files {
            let path = root.join(path);
            if write {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &want).unwrap();
            }
            let have = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                have == want,
                "{} non aggiornato: KERBLAM_WRITE_ICONS=1 cargo test",
                path.display()
            );
        }
    }
}
