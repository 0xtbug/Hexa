//! Port forwarding for Hexa (PRD 6.5): local (-L), remote (-R) and
//! dynamic SOCKS5 (-D) rules over an SSH connection, with live counters.

pub mod runtime;

pub use runtime::{ForwardSpec, ForwardState, ForwardStatus, Running, start};
mod view;

pub use view::{Forwarder, ForwardingEvent, ForwardingView, describe, format_bytes};
