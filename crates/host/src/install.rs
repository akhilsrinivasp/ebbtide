//! Registers this binary with Firefox for the current user.

use std::io;
use std::path::PathBuf;

const NAME: &str = "ebbtide_host";
const EXTENSION: &str = "ebbtide@akhilsrinivasp.github.io";

fn manifest_path() -> io::Result<PathBuf> {
    let dir = if cfg!(target_os = "macos") {
        "Library/Application Support/Mozilla/NativeMessagingHosts"
    } else if cfg!(target_os = "linux") {
        ".mozilla/native-messaging-hosts"
    } else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "install supports macOS and Linux; on Windows register the manifest by hand",
        ));
    };
    let home = std::env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home).join(dir).join(format!("{NAME}.json")))
}

pub fn install() -> io::Result<()> {
    let path = manifest_path()?;
    let manifest = serde_json::json!({
        "name": NAME,
        "description": "Reports memory use to Ebbtide",
        "path": std::env::current_exe()?.canonicalize()?,
        "type": "stdio",
        "allowed_extensions": [EXTENSION],
    });
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&manifest)?)?;
    println!("Installed {}", path.display());
    println!("Keep this binary where it is, and turn on memory pressure in Ebbtide's settings.");
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let path = manifest_path()?;
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => println!("Not installed."),
        r => {
            r?;
            println!("Removed {}", path.display());
        }
    }
    Ok(())
}
