use rbitcoin_store::replace::{move_file, Staged};
use crate::columns::{rename as rename_column, Column};

fn install(tmp: &std::path::Path, path: &std::path::Path) -> std::io::Result<()> {
    Staged::write(tmp, b"x")?.sync()?.rename(path)?.sync_dir()
}

#[cfg(test)]
mod tests {
    fn crash_rig(a: &std::path::Path, b: &std::path::Path) {
        std::fs::rename(a, b).unwrap();
    }
}
