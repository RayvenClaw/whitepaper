//! The whitepaper app: screens in Slint (`ui/`), what they do (`ctl`), and the phone around them (`phone`).
slint::include_modules!();

pub mod ctl;
pub mod docs;
pub mod phone;
pub mod viewer;

#[cfg(target_os = "android")]
mod android;

use std::{path::Path, sync::Arc};
use whitepaper_mobile_core::{Engine, door::PhoneKey};

/// The one engine of this process, telling the screen, if there is one, how a sync goes.
/// Call it once: it also clears away what an interruption left behind.
pub fn engine(dir: &Path, key: Option<Arc<dyn PhoneKey>>) -> Arc<Engine> {
    let dir = &whitepaper_mobile_core::places::active(dir);
    if let Ok(s) = whitepaper_mobile_core::Store::open(dir) {
        let _ = s.sweep();
    }
    let base = whitepaper_mobile_core::places::base(dir);
    // copies of shared files that never made it into the queue; young ones may be on their way
    for f in std::fs::read_dir(base.join("incoming"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let old = f
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > 86400));
        if old {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let mut e = Engine::new(
        dir,
        Box::new(|p| {
            let p = p.clone();
            ctl::on_screen(move |c| c.show_progress(&p));
        }),
    );
    e.key = key;
    Arc::new(e)
}
