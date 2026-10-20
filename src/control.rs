//! File-based control requests for the running monitor.

use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;

use crate::status;

pub fn request_break() -> Result<(), Box<dyn Error>> {
    let snapshot = status::running_snapshot()?;
    if snapshot.phase == "break" {
        println!("break already active");
        return Ok(());
    }

    let path = status::runtime_dir().join("break.request");
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => {
            println!("break requested");
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            println!("break already requested");
            Ok(())
        }
        Err(e) => Err(format!("failed to request break: {e}").into()),
    }
}

pub fn take_break_request() -> Result<bool, Box<dyn Error>> {
    let path = status::runtime_dir().join("break.request");
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("failed to consume break request: {e}").into()),
    }
}
