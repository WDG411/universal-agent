//! PSTN outbound AI phone call orchestration, HITL safety policy, persona persistence,
//! 4-layer prompt assembly, and Bluetooth pairing domain.

pub mod bridge_client;
pub mod call_control_http;
pub mod http;
pub mod persona_http;
pub mod policy;
pub mod prompt;
pub mod store;
pub mod summary;
