//! SFTP for Hexa (PRD 6.4): listings on both sides, remote file
//! operations, the transfer queue, and the two-pane dock tab.

pub mod fs;
pub mod transfer;
mod view;

pub use fs::{Entry, Remote};
pub use transfer::{Direction, TransferInfo, TransferQueue, TransferState};
pub use view::{
    ConnectHost, ExtraItem, ExtraPicked, PickHost, PickedFile, PickerHost, SftpPanel, Side,
    format_size,
};
