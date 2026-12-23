//! The Hexa vault: identities (passwords and private keys) sealed with a
//! key kept on this device for the Windows account, and the views that
//! manage them. There is no master password.

mod crypto;
mod device;
mod keys;
mod model;
mod view;

pub use hexa_store::IdentityKind;
pub use keys::fingerprint;
pub use model::{Identity, Secret, Vault, VaultEvent};
pub use view::VaultView;
