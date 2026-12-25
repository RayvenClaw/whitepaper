//! What the app does, without screens and without Android: the library on the phone, following the
//! server, the upload queue, scanning paper, and backup files.
pub mod api;
pub mod backup;
pub mod compose;
mod creases;
pub mod desk;
pub mod door;
pub mod export;
pub mod gate;
pub mod live;
pub mod names;
pub mod places;
pub mod render;
pub mod scan;
pub mod scene;
pub mod store;
pub mod sync;
pub mod tls;
pub mod util;
pub mod views;

pub use reqwest::Url;
pub use serde::{Serialize, de::DeserializeOwned};
pub use store::Store;
pub use sync::Engine;
