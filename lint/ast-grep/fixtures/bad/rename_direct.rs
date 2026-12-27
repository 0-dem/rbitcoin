use std::fs::{rename, rename as mv, self as f, File};
use std::fs::*;
use std::fs::{Metadata, *};
use std::{fs as sfs, io};
use tokio::fs as tfs;
use tokio::fs::rename as tmv;

fn install(tmp: &std::path::Path, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(tmp, path)?;
    Some(tmp).map(|t| fs::rename(t, path));
    let f = fs::rename;
    rename(tmp, path)
}
