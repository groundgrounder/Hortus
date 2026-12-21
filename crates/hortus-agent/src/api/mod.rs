//! Synchronous entry points for built-in API note agents.
mod client;
mod guide;
mod model;
mod session;
mod sse;
mod tools;

pub use client::ApiCancellation;
pub use model::*;
pub use session::{
    ApiAgentRuntime, ApiSessionControl, ApiSessionHandle, list_api_models, probe_api,
};

#[cfg(test)]
mod tests;
