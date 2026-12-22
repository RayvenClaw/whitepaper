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

/// Answers to the requests below, and things that happen by themselves.
#[derive(Debug)]
pub enum Event {
    /// The camera app was closed; whether it took a photo shows in the file.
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
    fn take_photo(&self, to: &Path) -> Result<()>;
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
    /// Back was pressed on the first screen.
    fn leave(&self);
}
