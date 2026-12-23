//! What the app does, without screens and without Android: the library on the phone, following the
//! server, the upload queue, scanning paper, and backup files.
pub mod api;
pub mod backup;
pub mod door;
pub mod render;
pub mod scan;
pub mod store;
pub mod sync;
pub mod tls;
pub mod util;
pub mod views;

pub use store::Store;
pub use sync::Engine;
