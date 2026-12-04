//! Android: punto d'ingresso chiamato da `SDLActivity`, log su logcat e
//! cartella dei dati nella memoria interna dell'app.

use anyhow::{Result, anyhow};
use clap::Parser;
use std::ffi::{CStr, CString, c_char, c_int};
use std::io::Write;
use std::path::PathBuf;

const ANDROID_LOG_INFO: c_int = 4;
const ANDROID_LOG_ERROR: c_int = 6;

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

unsafe extern "C" {
    fn SDL_AndroidGetInternalStoragePath() -> *const c_char;
}

fn log(prio: c_int, msg: &str) {
    let text = CString::new(msg.replace('\0', " ")).unwrap_or_default();
    unsafe {
        __android_log_write(prio, c"kerblam".as_ptr(), text.as_ptr());
    }
}

/// Le righe di `tracing` vanno su logcat (`adb logcat -s kerblam`).
struct Logcat(Vec<u8>);

impl Write for Logcat {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if !self.0.is_empty() {
            let s = String::from_utf8_lossy(&self.0);
            log(ANDROID_LOG_INFO, s.trim_end());
            self.0.clear();
        }
        Ok(())
    }
}

impl Drop for Logcat {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

pub fn internal_storage() -> Result<PathBuf> {
    let p = unsafe { SDL_AndroidGetInternalStoragePath() };
    if p.is_null() {
        return Err(anyhow!("memoria interna dell'app non disponibile"));
    }
    Ok(PathBuf::from(
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned(),
    ))
}

/// Chiamata da `SDLActivity` sul suo thread, come il `main` di un programma C.
#[unsafe(no_mangle)]
pub extern "C" fn SDL_main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    // `try_init`: se Android riapre l'app nello stesso processo il logger
    // c'è già.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("kerblam=info"))
        .with_ansi(false)
        .without_time()
        .with_writer(|| Logcat(Vec::new()))
        .try_init();
    std::panic::set_hook(Box::new(|info| {
        log(ANDROID_LOG_ERROR, &format!("panic: {info}"));
    }));

    let r = std::panic::catch_unwind(|| crate::run(crate::Args::parse_from(["kerblam"])));
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            log(ANDROID_LOG_ERROR, &format!("errore: {e:#}"));
            1
        }
        Err(_) => 1,
    }
}
