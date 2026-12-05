//! Ciò che passa dalla rete allo schermo e agli altoparlanti: decodifica
//! H.264 su un thread dedicato, ultima immagine pronta e buffer audio.

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

/// Audio del computer: PCM s16le, 48 kHz, stereo.
pub const SAMPLE_RATE: i32 = 48_000;
pub const CHANNELS: u8 = 2;
/// Oltre questo ritardo l'audio vecchio viene scartato (tempo reale).
const MAX_AUDIO_MS: usize = 160;
/// Quanto audio tenere quando si scarta.
const KEEP_AUDIO_MS: usize = 60;

/// Un'immagine decodificata, YUV 4:2:0 a piani.
pub struct YuvFrame {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub y_stride: usize,
    pub uv_stride: usize,
}

#[derive(Default)]
pub struct Shared {
    /// L'immagine più recente, presa dall'interfaccia.
    pub frame: Mutex<Option<YuvFrame>>,
    pub frames_decoded: AtomicU64,
    /// Campioni interleaved in attesa di essere suonati.
    pub audio: Mutex<VecDeque<i16>>,
    /// Il video è attivo (nasconde le schermate di stato).
    pub video_live: AtomicBool,
    /// Effetti sonori (l'animazione di avvio), sommati all'audio del
    /// computer.
    pub sfx: Mutex<VecDeque<i16>>,
}

impl Shared {
    pub fn push_audio(&self, pcm: &[u8]) {
        let max = SAMPLE_RATE as usize * CHANNELS as usize * MAX_AUDIO_MS / 1000;
        let keep = SAMPLE_RATE as usize * CHANNELS as usize * KEEP_AUDIO_MS / 1000;
        let mut q = self.audio.lock().unwrap();
        q.extend(
            pcm.as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b)),
        );
        if q.len() > max {
            let mut drop = q.len() - keep;
            drop -= drop % CHANNELS as usize;
            q.drain(..drop);
        }
    }

    pub fn clear_audio(&self) {
        self.audio.lock().unwrap().clear();
    }

    /// Suona `pcm` (interleaved, stereo) saltando i primi `skip` campioni.
    pub fn play_sfx(&self, pcm: Vec<i16>, skip: usize) {
        let skip = skip - skip % CHANNELS as usize;
        let mut q = self.sfx.lock().unwrap();
        q.clear();
        q.extend(pcm.into_iter().skip(skip));
    }

    /// Ferma gli effetti sfumandoli in 25 ms, senza schiocchi.
    pub fn fade_sfx(&self) {
        let mut q = self.sfx.lock().unwrap();
        let keep = (SAMPLE_RATE as usize * CHANNELS as usize * 25 / 1000).min(q.len());
        q.truncate(keep - keep % CHANNELS as usize);
        let n = q.len().max(1) as f32;
        for (i, s) in q.iter_mut().enumerate() {
            *s = (*s as f32 * (1.0 - i as f32 / n)) as i16;
        }
    }
}

pub enum VideoMsg {
    /// Nuova sessione: ricomincia da capo.
    Reset,
    /// Un'immagine completa (Annex B), con SPS/PPS se `config`.
    Data(Vec<u8>),
    /// Fine del video: torna alle schermate di stato.
    End,
}

/// Avvia il thread di decodifica. Il canale è piccolo: se lo schermo non
/// tiene il passo, la rete rallenta e il computer salta da sé le immagini
/// vecchie, senza mai rompere la catena dei riferimenti.
pub fn start_decoder(shared: Arc<Shared>) -> mpsc::Sender<VideoMsg> {
    let (tx, mut rx) = mpsc::channel::<VideoMsg>(4);
    std::thread::Builder::new()
        .name("kerblam-decoder".into())
        .spawn(move || {
            let mut dec: Option<Decoder> = None;
            let mut last_log = Instant::now();
            let mut count = 0u32;
            while let Some(msg) = rx.blocking_recv() {
                match msg {
                    VideoMsg::Reset => {
                        dec = None;
                    }
                    VideoMsg::End => {
                        dec = None;
                        shared.video_live.store(false, Ordering::Relaxed);
                        *shared.frame.lock().unwrap() = None;
                    }
                    VideoMsg::Data(data) => {
                        if dec.is_none() {
                            match Decoder::new() {
                                Ok(d) => dec = Some(d),
                                Err(e) => {
                                    tracing::error!("decoder H.264: {e}");
                                    continue;
                                }
                            }
                        }
                        let d = dec.as_mut().unwrap();
                        match d.decode(&data) {
                            Ok(Some(yuv)) => {
                                let (w, h) = yuv.dimensions();
                                let (ys, us, vs) = yuv.strides();
                                let plane = |p: &[u8], len: usize| p[..len.min(p.len())].to_vec();
                                let ch = h.div_ceil(2);
                                let f = YuvFrame {
                                    width: w,
                                    height: h,
                                    y: plane(yuv.y(), ys * h),
                                    u: plane(yuv.u(), us * ch),
                                    v: plane(yuv.v(), vs * ch),
                                    y_stride: ys,
                                    uv_stride: us.min(vs),
                                };
                                *shared.frame.lock().unwrap() = Some(f);
                                shared.frames_decoded.fetch_add(1, Ordering::Relaxed);
                                shared.video_live.store(true, Ordering::Relaxed);
                                count += 1;
                            }
                            Ok(None) => {}
                            Err(e) => tracing::debug!("immagine non decodificata: {e}"),
                        }
                        if last_log.elapsed().as_secs() >= 10 {
                            tracing::debug!(
                                fps = count as f32 / last_log.elapsed().as_secs_f32(),
                                "video"
                            );
                            count = 0;
                            last_log = Instant::now();
                        }
                    }
                }
            }
        })
        .expect("thread del decoder");
    tx
}
