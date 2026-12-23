use crate::config::Config;
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Clone)]
pub struct AppState {
    pub pool: crate::sql::Pool,
    pub cfg: Arc<Config>,
    pub wake: Arc<Notify>,
    /// The import running in the web UI, if any.
    pub import: Arc<crate::api::import::Slot>,
}
