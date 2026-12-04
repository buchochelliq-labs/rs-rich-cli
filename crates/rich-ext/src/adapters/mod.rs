//! Facade adapters with explicit ownership; no global installation.
//! [`EventSink`] is always here; `LogAdapter` needs the `log` feature and
//! `EventLayer` the `tracing` feature.
use crate::event::StructuredEvent;
/// Where an adapter sends each event: a `RichHandler`, a
/// [`ChannelSink`](crate::log_stream::ChannelSink), a file, a test buffer.
///
/// This trait is open: it is meant to be implemented outside rs-rich-ext, by
/// users and plugins. A method added to it later has a default body, so an
/// implementation keeps compiling.
pub trait EventSink: Send + Sync {
    /// Send `event` on.
    fn emit(&self, event: StructuredEvent) -> std::io::Result<()>;
}
#[cfg(feature = "log")]
mod log;
#[cfg(feature = "log")]
#[cfg_attr(docsrs, doc(cfg(feature = "log")))]
pub use log::LogAdapter;
#[cfg(feature = "tracing")]
mod tracing;
#[cfg(feature = "tracing")]
#[cfg_attr(docsrs, doc(cfg(feature = "tracing")))]
pub use tracing::EventLayer;
