//! Session-oriented ACP and Codex app-server clients over bounded stdio.
pub mod api;
mod environment;
mod model;
mod protocol;
mod runtime;
mod transport;
mod wire;

pub use environment::{Environment, EnvironmentSummary, build_environment};
pub use model::*;
pub use runtime::{AgentRuntime, Clock, SessionControl, SessionHandle};
pub use transport::{ProcessTransport, Transport, TransportEvent, TransportFactory};
