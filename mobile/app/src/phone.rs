//! What the app needs from the phone around it. Android implements it in `android.rs`; tests bring their own.
use anyhow::Result;
use std::{
    fs::File,
    path::{Path, PathBuf},
};
use whitepaper_mobile_core::{backup::Folder, sync::Connection};

/// A file another app or the file picker gave us, copied to where we can read it.
#[derive(Clone, Debug)]
pub struct Incoming {
    pub path: PathBuf,
    pub name: String,
    pub mime: String,
}

/// What the scanner is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    /// Any number of pages, one after the other. Those after x.jpg are x.2.jpg, x.3.jpg, …, each beside
    /// a file with the corners seen (x.jpg.corners) if there were any.
    Pages,
    /// One page only.
    Page,
    /// A QR code.
    Code,
}

/// What a finger is told by a tremble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feel {
    /// It stayed on something.
    Held,
    /// Letting go now does something.
    Far,
}

/// Answers to the requests below, and things that happen by themselves.
#[derive(Debug)]
pub enum Event {
    /// The scanner was closed; whether it took photos shows in the files.
    Photo,
    /// Chosen or shared files to upload.
    Files(Vec<Incoming>),
    /// Chosen pictures for the scan.
    Pictures(Vec<Incoming>),
    /// A place for a backup was chosen.
    BackupTo(String),
    /// A backup to restore was chosen.
    RestoreFrom(String),
    /// A folder for automatic backups was chosen; its name.
    Folder(String),
    /// Chosen notes to file as memos.
    Notes(Vec<Incoming>),
    /// A place for a file to be saved was chosen.
    SaveTo(String),
    /// An archive of paperless-ngx was chosen: how to open it, and its name.
    ImportFrom(String, String),
    /// The app is no longer in front.
    Paused,
    /// The user showed finger, face or PIN, or did not.
    Unlocked(bool),
    /// The connection changed.
    Network,
    /// The app came to the front.
    Resumed,
    Back,
    /// Chosen in the menu of the app's icon: scan, files or search.
    Shortcut(String),
    /// The phone switched between light and dark.
    Dark,
    /// A request could not be carried out.
    Problem(String),
}

pub trait Phone: Send + Sync {
    /// `None`: not connected to any network.
    fn network(&self) -> Option<Connection>;
    fn dark(&self) -> bool;
    fn take_photo(&self, to: &Path, what: Shot) -> Result<()>;
    fn pick_files(&self, pictures: bool) -> Result<()>;
    fn pick_backup_target(&self, name: &str) -> Result<()>;
    fn pick_backup(&self) -> Result<()>;
    fn pick_folder(&self) -> Result<()>;
    /// Open what `BackupTo` or `RestoreFrom` named.
    fn open_chosen(&self, handle: &str, write: bool) -> Result<File>;
    fn delete_chosen(&self, handle: &str);
    fn folder(&self) -> Option<Box<dyn Folder>>;
    /// Let another app show or receive the file.
    fn hand_over(&self, file: &Path, name: &str, mime: &str, share: bool) -> Result<()>;
    /// Ask the system to run a sync when there is a connection, even if the app is closed.
    fn schedule(&self, waiting: bool, backups: bool);
    /// How often to look at the server in the background, in hours; 0: not at all.
    fn refresh_every(&self, _hours: u32) {}
    fn pick_notes(&self) -> Result<()>;
    fn pick_save(&self, name: &str) -> Result<()>;
    /// One large file, read where it is; the answer is `ImportFrom`.
    fn pick_import(&self) -> Result<()>;
    /// Give a text to another app, or copy it.
    fn send_text(&self, text: &str) -> Result<()>;
    /// Whether the phone has a PIN or the like that `unlock` can ask for.
    fn can_unlock(&self) -> bool {
        true
    }
    /// Ask for finger, face or PIN; the answer is `Unlocked`. An error if the phone has no lock itself.
    fn unlock(&self) -> Result<()>;
    /// Forbid screenshots and the picture among the recent apps.
    fn secure(&self, _on: bool) {}
    /// Offer the documents in the system's file picker.
    fn picker(&self, _on: bool) {}
    /// Ask to be allowed to notify, where the system wants that.
    fn allow_notify(&self) {}
    fn notify(&self, _title: &str, _text: &str, _doc: i64) {}
    /// What the widget shows, as JSON.
    fn widget(&self, _data: &str) {}
    fn open_link(&self, url: &str) -> Result<()>;
    /// End the app and start it again, for another library.
    fn restart(&self) {}
    /// A short tremble under the finger: it stayed long enough, or came far enough.
    fn feel(&self, _what: Feel) {}
    /// Back was pressed on the first screen.
    fn leave(&self);
}
