#![deny(missing_docs)]
//! Universal telemetry, logging, in-memory diagnostic buffer, and panic capture system.
//!
//! **Stability: Stable** — semver-guaranteed since v1.0
//!
//! Provides identical structured JSON or ANSI console logs on desktop and mobile,
//! exposes a thread-safe circular `LogRingBuffer` for in-app GUI log viewers,
//! installs panic diagnostic hooks, and directs output to the browser developer console on WASM.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

static GLOBAL_BUFFER: OnceLock<Arc<LogRingBuffer>> = OnceLock::new();

/// Structured record representing an intercepted tracing event.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Timestamp in milliseconds since UNIX epoch.
    pub timestamp_millis: u64,
    /// Tracing severity level string ("ERROR", "WARN", "INFO", "DEBUG", "TRACE").
    pub level: String,
    /// Tracing target or module path.
    pub target: String,
    /// Primary log message.
    pub message: String,
    /// Structured contextual key-value fields.
    pub fields: Vec<(String, String)>,
}

/// Thread-safe circular in-memory buffer storing recent log entries for diagnostic UI viewers.
///
/// # Examples
///
/// ```rust
/// use spodeian_telemetry::{LogRingBuffer, LogEntry};
///
/// let buffer = LogRingBuffer::new(2);
/// buffer.push(LogEntry {
///     timestamp_millis: 1000,
///     level: "INFO".to_string(),
///     target: "app".to_string(),
///     message: "Started".to_string(),
///     fields: vec![],
/// });
/// assert_eq!(buffer.len(), 1);
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug)]
pub struct LogRingBuffer {
    capacity: usize,
    entries: RwLock<VecDeque<LogEntry>>,
}

impl LogRingBuffer {
    /// Creates a new circular ring buffer with the given capacity.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: RwLock::new(VecDeque::with_capacity(capacity.min(500))),
        }
    }

    /// Appends a log entry to the buffer, evicting the oldest entry if capacity is reached.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn push(&self, entry: LogEntry) {
        if let Ok(mut entries) = self.entries.write() {
            if entries.len() >= self.capacity {
                entries.pop_front();
            }
            entries.push_back(entry);
        }
    }

    /// Returns a cloned snapshot of all entries currently stored in the buffer.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.entries
            .read()
            .map(|entries| entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Returns a cloned snapshot of at most the `limit` most recent entries.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn snapshot_recent(&self, limit: usize) -> Vec<LogEntry> {
        self.entries
            .read()
            .map(|entries| {
                let skip = entries.len().saturating_sub(limit);
                entries.iter().skip(skip).cloned().collect()
            })
            .unwrap_or_default()
    }

    /// Invokes a visitor closure on the `limit` most recent entries without intermediate allocations.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn for_each_recent<F: FnMut(&LogEntry)>(&self, limit: usize, mut visitor: F) {
        if let Ok(entries) = self.entries.read() {
            let skip = entries.len().saturating_sub(limit);
            for entry in entries.iter().skip(skip) {
                visitor(entry);
            }
        }
    }

    /// Returns the maximum number of entries the buffer retains.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the number of entries currently stored.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn len(&self) -> usize {
        self.entries.read().map(|e| e.len()).unwrap_or(0)
    }

    /// Returns true if the buffer contains zero entries.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clears all stored log entries.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn clear(&self) {
        if let Ok(mut entries) = self.entries.write() {
            entries.clear();
        }
    }
}

/// Returns the shared global in-memory log ring buffer.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn global_ring_buffer() -> Arc<LogRingBuffer> {
    GLOBAL_BUFFER
        .get_or_init(|| Arc::new(LogRingBuffer::new(2000)))
        .clone()
}

static START_MILLIS: OnceLock<u64> = OnceLock::new();

/// Event counters indexed by severity: error, warn, info, debug, trace.
static LEVEL_COUNTS: [AtomicU64; 5] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

#[cfg(not(feature = "server"))]
const fn level_index(level: &tracing::Level) -> usize {
    match *level {
        tracing::Level::ERROR => 0,
        tracing::Level::WARN => 1,
        tracing::Level::INFO => 2,
        tracing::Level::DEBUG => 3,
        tracing::Level::TRACE => 4,
    }
}

/// Point-in-time summary of telemetry activity, suitable for diagnostic dashboards.
///
/// Counts cover every event recorded since telemetry was initialised, including
/// events that have since been evicted from the ring buffer.
///
/// # Examples
///
/// ```rust
/// let metrics = spodeian_telemetry::metrics_snapshot();
/// assert_eq!(
///     metrics.total_events(),
///     metrics.errors + metrics.warnings + metrics.infos + metrics.debugs + metrics.traces
/// );
/// ```
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TelemetryMetrics {
    /// Milliseconds since telemetry was initialised; 0 if it never was.
    pub uptime_millis: u64,
    /// Events recorded at ERROR level.
    pub errors: u64,
    /// Events recorded at WARN level.
    pub warnings: u64,
    /// Events recorded at INFO level.
    pub infos: u64,
    /// Events recorded at DEBUG level.
    pub debugs: u64,
    /// Events recorded at TRACE level.
    pub traces: u64,
    /// Entries currently held in the global ring buffer.
    pub buffered_entries: usize,
    /// Maximum entries the global ring buffer holds.
    pub buffer_capacity: usize,
}

impl TelemetryMetrics {
    /// Total events recorded across all levels.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
    #[must_use]
    pub const fn total_events(&self) -> u64 {
        self.errors + self.warnings + self.infos + self.debugs + self.traces
    }
}

/// Returns a snapshot of event counts, uptime and global ring buffer usage.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.1"]
pub fn metrics_snapshot() -> TelemetryMetrics {
    let count = |i: usize| LEVEL_COUNTS[i].load(Ordering::Relaxed);
    let buffer = global_ring_buffer();
    TelemetryMetrics {
        uptime_millis: START_MILLIS
            .get()
            .map(|start| current_time_millis().saturating_sub(*start))
            .unwrap_or(0),
        errors: count(0),
        warnings: count(1),
        infos: count(2),
        debugs: count(3),
        traces: count(4),
        buffered_entries: buffer.len(),
        buffer_capacity: buffer.capacity(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn current_time_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_arch = "wasm32")]
fn current_time_millis() -> u64 {
    js_sys::Date::now() as u64
}

#[cfg(not(feature = "server"))]
struct RingBufferLayer {
    buffer: Arc<LogRingBuffer>,
}

#[cfg(not(feature = "server"))]
struct FieldVisitor {
    message: String,
    fields: Vec<(String, String)>,
}

#[cfg(not(feature = "server"))]
impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let s = format!("{value:?}");
            self.message = if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
                s[1..s.len() - 1].to_string()
            } else {
                s
            };
        } else {
            self.fields
                .push((field.name().to_string(), format!("{value:?}")));
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.fields
                .push((field.name().to_string(), value.to_string()));
        }
    }
}

#[cfg(not(feature = "server"))]
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RingBufferLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut visitor = FieldVisitor {
            message: String::new(),
            fields: Vec::new(),
        };
        event.record(&mut visitor);

        LEVEL_COUNTS[level_index(event.metadata().level())].fetch_add(1, Ordering::Relaxed);

        let entry = LogEntry {
            timestamp_millis: current_time_millis(),
            level: event.metadata().level().to_string(),
            target: event.metadata().target().to_string(),
            message: visitor.message,
            fields: visitor.fields,
        };
        self.buffer.push(entry);
    }
}

/// Installs a crash diagnostic panic hook.
///
/// On desktop and mobile, catches panics, prints a formatted error message, and
/// records a crash log. On WebAssembly, installs `console_error_panic_hook`.
#[allow(clippy::missing_const_for_fn)] // Not const in every cfg.
#[allow(clippy::print_stderr)] // A crash report has to show with no subscriber.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn install_panic_hook(app_name: &'static str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::panic::set_hook(Box::new(move |panic_info| {
            let timestamp = current_time_millis();
            let thread = std::thread::current();
            let thread_name = thread.name().unwrap_or("unnamed");

            let location = panic_info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown location".to_string());

            let msg = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
                s.to_string()
            } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "Unknown panic payload".to_string()
            };

            let diagnostic = format!(
                "=== CRASH REPORT [{app_name}] ===\nTimestamp: {timestamp}\nThread: {thread_name}\nLocation: {location}\nMessage: {msg}\n"
            );

            eprintln!("{diagnostic}");

            // Attempt to write crash dump to current directory
            let filename = format!("crash_{app_name}_{timestamp}.log");
            let _ = std::fs::write(&filename, &diagnostic);
        }));
    }

    #[cfg(target_arch = "wasm32")]
    {
        let _ = app_name;
        #[cfg(feature = "web")]
        console_error_panic_hook::set_once();
    }
}

/// Configures and initializes global tracing subscriber, panic handlers, and in-memory log buffer.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn init_telemetry_with_buffer(
    app_name: &'static str,
    default_filter: &str,
) -> Arc<LogRingBuffer> {
    let _ = default_filter;
    START_MILLIS.get_or_init(current_time_millis);
    let buffer = global_ring_buffer();
    install_panic_hook(app_name);

    #[cfg(not(target_arch = "wasm32"))]
    {
        use tracing_subscriber::{EnvFilter, prelude::*};
        let filter =
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

        #[cfg(not(feature = "server"))]
        let registry = {
            let ring_layer = RingBufferLayer {
                buffer: buffer.clone(),
            };
            tracing_subscriber::registry().with(ring_layer).with(filter)
        };
        #[cfg(feature = "server")]
        let registry = tracing_subscriber::registry().with(filter);

        // Mobile apps have no console: stdout is discarded on Android and hidden on iOS,
        // so logs go to the system log instead (logcat / os_log, tagged with `app_name`).
        #[cfg(target_os = "android")]
        let _ = registry.with(paranoid_android::layer(app_name)).try_init();
        #[cfg(target_os = "ios")]
        let _ = registry
            .with(tracing_oslog::OsLogger::new(app_name, "default"))
            .try_init();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let _ = registry.with(tracing_subscriber::fmt::layer()).try_init();
    }

    #[cfg(target_arch = "wasm32")]
    {
        use tracing_subscriber::{EnvFilter, prelude::*, registry};
        let filter =
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

        // Without `web` there is no console to write to; the ring buffer still records.
        #[cfg(not(feature = "web"))]
        let console_layer = tracing_subscriber::layer::Identity::new();
        #[cfg(feature = "web")]
        let console_layer = tracing_subscriber::fmt::layer()
            .with_writer(tracing_web::MakeConsoleWriter)
            .without_time()
            .with_ansi(false);

        #[cfg(not(feature = "server"))]
        let _ = {
            let ring_layer = RingBufferLayer {
                buffer: buffer.clone(),
            };
            registry()
                .with(console_layer)
                .with(ring_layer)
                .with(filter)
                .try_init()
        };
        #[cfg(feature = "server")]
        let _ = registry().with(console_layer).with(filter).try_init();
    }

    buffer
}

/// Configures and initializes global tracing subscriber and panic handlers.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn init_telemetry(default_filter: &str) {
    let _ = init_telemetry_with_buffer("spodeian_app", default_filter);
}

/// Convenience initializer using standard desktop/egui filter:
/// `"info,wgpu=warn,egui=warn"`
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
pub fn init_default() {
    init_telemetry("info,wgpu=warn,egui=warn");
}

/// Performance metric breakdown for a single subsystem telemetry channel.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TelemetryChannelMetric {
    /// Name of the channel.
    pub name: String,
    /// Operations recorded on it.
    pub count: usize,
    /// Latency in milliseconds.
    pub latency_ms: f64,
    /// Short state label; `Healthy` or `Optimal` draws green, anything else amber.
    pub status: String,
}

/// Shared structured performance telemetry snapshot consumed by UI dashboard modals and exporters.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TelemetryDashboardData {
    /// Heading of the dashboard.
    pub title: String,
    /// When the snapshot was taken, as a Unix timestamp.
    pub timestamp_utc: i64,
    /// Seconds the process has been running.
    pub uptime_secs: u64,
    /// Operations recorded across all channels.
    pub total_operations: usize,
    /// Share of operations that succeeded, as a percentage.
    pub success_rate: f64,
    /// Operations per second.
    pub throughput_ops_sec: f64,
    /// Memory in use, in megabytes.
    pub memory_mb: f64,
    /// Name of the storage backend in use; empty hides the line.
    pub active_backend: String,
    /// Per-channel breakdown.
    pub channels: Vec<TelemetryChannelMetric>,
}

impl Default for TelemetryDashboardData {
    fn default() -> Self {
        Self {
            title: "System Performance Telemetry".to_string(),
            timestamp_utc: 0,
            uptime_secs: 0,
            total_operations: 0,
            success_rate: 100.0,
            throughput_ops_sec: 0.0,
            memory_mb: 0.0,
            active_backend: String::new(),
            channels: Vec::new(),
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod server_tests {
    use super::*;

    #[test]
    fn server_feature_disables_global_ring_buffer_layer() {
        let buffer = init_telemetry_with_buffer("server_test", "info");
        let before = buffer.len();
        tracing::info!("server_feature_disables_global_ring_buffer_layer");
        assert_eq!(buffer.len(), before);
    }
}
