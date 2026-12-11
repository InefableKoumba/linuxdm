use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

const MAX_LOG_SIZE_BYTES: u64 = 5 * 1024 * 1024; // 5 MB (NFR-M4)
const MAX_ROTATED_FILES: usize = 5; // 5 x 5 MB (NFR-M4)

/// Default log directory: `~/.local/state/linuxdm/` (NFR-M4).
pub fn default_log_dir() -> PathBuf {
    dirs::state_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("linuxdm")
}

struct RotatingState {
    dir: PathBuf,
    base_name: String,
    file: File,
    written: u64,
}

impl RotatingState {
    fn open(dir: &Path, base_name: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(base_name);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            dir: dir.to_path_buf(),
            base_name: base_name.to_string(),
            file,
            written,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        let _ = self.file.flush();
        for i in (1..MAX_ROTATED_FILES).rev() {
            let src = self.dir.join(format!("{}.{i}", self.base_name));
            let dst = self.dir.join(format!("{}.{}", self.base_name, i + 1));
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let current = self.dir.join(&self.base_name);
        let first_backup = self.dir.join(format!("{}.1", self.base_name));
        if current.exists() {
            let _ = fs::rename(&current, &first_backup);
        }
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&current)?;
        self.written = 0;
        Ok(())
    }
}

#[derive(Clone)]
pub struct RotatingFileWriter {
    inner: Arc<Mutex<RotatingState>>,
}

impl RotatingFileWriter {
    pub fn new(dir: &Path, base_name: &str) -> io::Result<Self> {
        Ok(Self {
            inner: Arc::new(Mutex::new(RotatingState::open(dir, base_name)?)),
        })
    }
}

pub struct RotatingGuard(Arc<Mutex<RotatingState>>);

impl Write for RotatingGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if st.written.saturating_add(buf.len() as u64) > MAX_LOG_SIZE_BYTES {
            let _ = st.rotate();
        }
        let n = st.file.write(buf)?;
        st.written = st.written.saturating_add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        st.file.flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = RotatingGuard;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingGuard(self.inner.clone())
    }
}

/// Initialize global tracing subscriber with 5x5MB rotating file logs in `~/.local/state/linuxdm/`.
pub fn init_logging(component: &str, also_stderr: bool) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,linuxdm_core=debug,hyper=warn,reqwest=warn"));

    let log_dir = default_log_dir();
    let log_file = format!("{component}.log");

    if let Ok(writer) = RotatingFileWriter::new(&log_dir, &log_file) {
        let file_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer);

        if also_stderr {
            let stderr_layer = tracing_subscriber::fmt::layer().with_writer(io::stderr);
            let _ = tracing_subscriber::registry()
                .with(filter)
                .with(file_layer)
                .with(stderr_layer)
                .try_init();
        } else {
            let _ = tracing_subscriber::registry()
                .with(filter)
                .with(file_layer)
                .try_init();
        }
    } else if also_stderr {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(io::stderr)
            .try_init();
    }
}
