//! Ponte JNI do core da La Craia para o app Android (ticket #91).
//!
//! Crate fina: nenhuma lógica de produto aqui. O start/stop delega para
//! o bootstrap compartilhado da lib do core (`lacraia_core::bootstrap`),
//! o mesmo caminho do binário servidor e do embarcado desktop.
//!
//! Superfície JNI (classe `in.twolp.lacraia.app.CoreBridge`):
//! - `nativeStart(filesDir, cacheDir, port, masterKey) -> Int`
//!   porta real em que o core subiu, ou `-1` em erro. `cacheDir` é
//!   aceito por simetria com o Android, mas o cache de mídia fica em
//!   `filesDir/cache` (armazenamento persistente do app), não no cache
//!   temporário que o sistema pode limpar.
//! - `nativeStop()`
//! - `nativeStatus() -> Int` — `0` parado, `1` rodando.
//!
//! A chave master chega do app (ele gera, guarda em armazenamento
//! privado e injeta no cockpit) e nunca é registrada em log.

// Reexport só para a dependência Android de unificação de features
// (bindgen do rquickjs-sys) não ser tratada como não usada.
#[cfg(target_os = "android")]
#[allow(unused_imports)]
use rquickjs as _rquickjs_bindgen_unification;

use jni::objects::{JClass, JString};
use jni::sys::{jint, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use lacraia_core::{start_core, CoreConfig, CoreHandle};
use std::path::PathBuf;
use std::sync::{Mutex, Once, OnceLock};
use tokio::runtime::Runtime;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static CORE: Mutex<Option<CoreHandle>> = Mutex::new(None);
static LOG_INIT: Once = Once::new();

/// Inicializa o `tracing` uma única vez (ticket #102). Sem isto,
/// todo o log do core e do oxipipe era descartado no Android e
/// nenhuma falha de resolução deixava rastro. No Android o destino
/// é o logcat (tag `lacraia`); fora dele, stderr.
fn init_logging() {
    LOG_INIT.call_once(|| {
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "lacraia_core=info,info".into());
        #[cfg(target_os = "android")]
        {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(android_log::LogcatMakeWriter)
                .try_init();
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .try_init();
        }
    });
}

/// Escritor do `tracing` para o logcat via `__android_log_write`
/// (liblog), sem crate extra: cada evento vira uma linha no logcat.
#[cfg(target_os = "android")]
mod android_log {
    use std::ffi::CString;
    use std::io::{self, Write};
    use std::os::raw::{c_char, c_int};

    const ANDROID_LOG_INFO: c_int = 4;

    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    pub struct LogcatWriter {
        buf: Vec<u8>,
    }

    impl Write for LogcatWriter {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.buf.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for LogcatWriter {
        fn drop(&mut self) {
            let text = String::from_utf8_lossy(&self.buf);
            let text = text.trim_end();
            if text.is_empty() {
                return;
            }
            if let (Ok(tag), Ok(msg)) = (CString::new("lacraia"), CString::new(text)) {
                unsafe {
                    __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), msg.as_ptr());
                }
            }
        }
    }

    #[derive(Clone, Copy)]
    pub struct LogcatMakeWriter;

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogcatMakeWriter {
        type Writer = LogcatWriter;

        fn make_writer(&'a self) -> Self::Writer {
            LogcatWriter { buf: Vec::new() }
        }
    }
}

fn runtime() -> Option<&'static Runtime> {
    // Multi-thread: o core tem tarefas de fundo de longa duração.
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("lacraia-core")
            .build()
            .expect("runtime tokio do core")
    });
    RUNTIME.get()
}

fn jstring(env: &mut JNIEnv, value: &JString) -> Option<String> {
    env.get_string(value).ok().map(|s| s.into())
}

#[no_mangle]
pub extern "system" fn Java_in_twolp_lacraia_app_CoreBridge_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    files_dir: JString,
    _cache_dir: JString,
    port: jint,
    master_key: JString,
) -> jint {
    init_logging();

    let Some(files_dir) = jstring(&mut env, &files_dir) else {
        return -1;
    };
    let key = jstring(&mut env, &master_key).filter(|k| !k.trim().is_empty());

    let mut slot = match CORE.lock() {
        Ok(slot) => slot,
        Err(_) => return -1,
    };
    if let Some(handle) = slot.as_ref() {
        if handle.is_running() {
            return handle.port() as jint;
        }
    }
    *slot = None;

    let mut config = CoreConfig::embedded(&PathBuf::from(files_dir), port.max(0) as u16);
    config.master_key = key;

    let Some(rt) = runtime() else { return -1 };
    match rt.block_on(start_core(config)) {
        Ok(handle) => {
            let actual = handle.port() as jint;
            *slot = Some(handle);
            actual
        }
        Err(e) => {
            eprintln!("lacraia-jni: falha ao subir o core: {}", e);
            -1
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_in_twolp_lacraia_app_CoreBridge_nativeStop(
    _env: JNIEnv,
    _class: JClass,
) {
    let handle = match CORE.lock() {
        Ok(mut slot) => slot.take(),
        Err(_) => None,
    };
    if let Some(handle) = handle {
        if let Some(rt) = runtime() {
            rt.block_on(handle.stop());
        }
    }
}

#[cfg(test)]
mod tests {
    /// Ticket #102 / fase 7: `init_logging` precisa de fato instalar
    /// o subscriber global — sem ele, o log do core some no Android.
    #[test]
    fn init_logging_installs_global_subscriber() {
        super::init_logging();
        assert!(
            tracing::dispatcher::has_been_set(),
            "após init_logging deve existir um dispatcher global"
        );
        // Segunda chamada é no-op seguro (Once).
        super::init_logging();
    }
}

#[no_mangle]
pub extern "system" fn Java_in_twolp_lacraia_app_CoreBridge_nativeStatus(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    match CORE.lock() {
        Ok(slot) => match slot.as_ref() {
            Some(handle) if handle.is_running() => JNI_TRUE as jint,
            _ => JNI_FALSE as jint,
        },
        Err(_) => JNI_FALSE as jint,
    }
}
