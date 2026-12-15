//! Capture belongs to one live viewer. Dropping it stops clipboard access and joins the
//! MP4 writer before the device thread can leave its runtime.
#[cfg(windows)]
mod desktop;
pub mod files;
#[cfg(windows)]
mod live;
#[cfg(any(windows, test))]
mod recording;
mod transfer;

#[cfg(windows)]
pub(crate) use desktop::folder;
#[cfg(windows)]
pub use live::{Capture, Command, Update};
