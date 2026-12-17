use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

const ENTRY: &str = "sh.regents.cloak.dev.t.desktop";
const INSTALL: &str = "Run ./register in this copy’s app folder, then retry.";
const CONFLICT: &str =
    "The existing login entry is different. Review it in your desktop’s startup settings.";
const UNAVAILABLE: &str = "Cloak couldn’t access your desktop’s startup settings.";

fn folder(var: &str, fallback: &str) -> Result<PathBuf, String> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(fallback))
        })
        .ok_or_else(|| UNAVAILABLE.into())
}

// Match ./register. Desktop entries unescape the value before parsing
// quoted command arguments. A literal percent must survive field expansion.
fn command(launcher: &Path) -> Result<String, String> {
    let path = launcher
        .to_str()
        .ok_or("Move Cloak to a folder with a UTF-8 name and run ./register again.")?;
    let mut exec = String::from("Exec=/bin/sh \"");
    for ch in path.chars() {
        match ch {
            '\\' => exec.push_str(r"\\\\"),
            '"' | '\x60' | '$' => {
                exec.push_str(r"\\");
                exec.push(ch);
            }
            '\n' => exec.push_str(r"\n"),
            '\t' => exec.push_str(r"\t"),
            '\r' => exec.push_str(r"\r"),
            '%' => exec.push_str("%%"),
            other => exec.push(other),
        }
    }
    exec.push('"');
    Ok(exec)
}

pub(super) fn status(change: Option<bool>) -> Result<bool, String> {
    let exe = env::current_exe().map_err(|_| INSTALL)?;
    let root = exe.parent().and_then(Path::parent).ok_or(INSTALL)?;
    let launcher = root.join("AppRun");
    if !launcher.is_file() || !root.join("bin/manifest.json").is_file() {
        return Err(INSTALL.into());
    }
    let exec = command(&launcher)?;
    let menu = folder("XDG_DATA_HOME", ".local/share")?
        .join("applications")
        .join(ENTRY);
    let registered = fs::read_to_string(menu).map_err(|_| INSTALL)?;
    let installed = registered.lines().find(|line| line.starts_with("Exec="));
    if !matches!(
        installed.and_then(|line| line.strip_prefix(&exec)),
        Some(" %U" | " %u")
    ) {
        return Err(INSTALL.into());
    }

    let dir = folder("XDG_CONFIG_HOME", ".config")?.join("autostart");
    let target = dir.join(ENTRY);
    let contents =
        format!("[Desktop Entry]\nType=Application\nName=Cloak Dev T\n{exec}\nTerminal=false\n");
    let active = match fs::symlink_metadata(&target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(UNAVAILABLE.into()),
        Ok(meta)
            if meta.is_file()
                && fs::read(&target).is_ok_and(|data| data == contents.as_bytes()) =>
        {
            true
        }
        Ok(_) => return Err(CONFLICT.into()),
    };
    match change {
        Some(true) if !active => {
            fs::create_dir_all(&dir).map_err(|_| UNAVAILABLE)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| UNAVAILABLE)?;
            temp.write_all(contents.as_bytes())
                .map_err(|_| UNAVAILABLE)?;
            temp.persist_noclobber(target).map_err(|_| UNAVAILABLE)?;
            Ok(true)
        }
        Some(false) if active => {
            fs::remove_file(target).map_err(|_| UNAVAILABLE)?;
            Ok(false)
        }
        _ => Ok(active),
    }
}
