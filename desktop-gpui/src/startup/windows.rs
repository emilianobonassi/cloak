use std::{
    env,
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ,
        },
        UI::{
            Shell::{
                FOLDERID_Programs, FOLDERID_Startup, IShellLinkW, KF_FLAG_DONT_VERIFY,
                SHGetKnownFolderPath, SLGP_RAWPATH, ShellLink,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{GUID, HSTRING, Interface},
};

const NAME: &str = "Cloak Dev T.lnk";
const DESCRIPTION: &str = "Open Cloak Dev T when you sign in";
const INSTALL: &str = "Run Register.ps1 in this copy’s app folder, then retry.";
const CONFLICT: &str = "There’s a different Cloak shortcut in your Startup folder. Review it before changing this setting.";
const UNAVAILABLE: &str = "Cloak couldn’t access your Windows Startup folder.";

fn folder(id: &GUID) -> windows::core::Result<PathBuf> {
    unsafe {
        let value = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?;
        let dir = OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        Ok(PathBuf::from(dir))
    }
}

// Inspect the shortcut without asking Explorer to resolve or launch its target.
fn points_here(path: &Path, exe: &Path, login: bool) -> windows::core::Result<bool> {
    let mut target = vec![0u16; 32768];
    let mut args = [0u16; 1024];
    let mut note = [0u16; 256];
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(path), STGM_READ)?;
        link.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32)?;
        link.GetArguments(&mut args)?;
        link.GetDescription(&mut note)?;
        let length = target.iter().position(|v| *v == 0).unwrap_or(target.len());
        let target = OsString::from_wide(&target[..length]);
        let ours = note
            .iter()
            .copied()
            .take_while(|v| *v != 0)
            .eq(DESCRIPTION.encode_utf16());
        Ok(target.eq_ignore_ascii_case(exe.as_os_str())
            && args[0] == 0
            && (!login || (ours && link.GetShowCmd()? == SW_SHOWNORMAL)))
    }
}

fn add(exe: &Path, dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    let temp = tempfile::Builder::new()
        .suffix(".lnk")
        .tempfile_in(dir)?
        .into_temp_path();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        if let Some(parent) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(parent))?;
        }
        link.SetDescription(&HSTRING::from(DESCRIPTION))?;
        link.SetShowCmd(SW_SHOWNORMAL)?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(temp.as_os_str()), true)?;
    }
    temp.persist_noclobber(dir.join(NAME))?;
    Ok(())
}

fn update(change: Option<bool>) -> Result<bool, String> {
    let exe = env::current_exe().map_err(|_| INSTALL)?;
    if !exe.with_file_name("manifest.json").is_file() {
        return Err(INSTALL.into());
    }
    let menu = folder(&FOLDERID_Programs).map_err(|_| INSTALL)?.join(NAME);
    if !points_here(&menu, &exe, false).unwrap_or(false) {
        return Err(INSTALL.into());
    }
    let dir = folder(&FOLDERID_Startup).map_err(|_| UNAVAILABLE)?;
    let path = dir.join(NAME);
    let active = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(UNAVAILABLE.into()),
        Ok(info) if info.is_file() && points_here(&path, &exe, true).unwrap_or(false) => true,
        Ok(_) => return Err(CONFLICT.into()),
    };
    match change {
        Some(true) if !active => {
            add(&exe, &dir).map_err(|_| UNAVAILABLE)?;
            Ok(true)
        }
        Some(false) if active => {
            fs::remove_file(path).map_err(|_| UNAVAILABLE)?;
            Ok(false)
        }
        _ => Ok(active),
    }
}

pub(super) fn status(change: Option<bool>) -> Result<bool, String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| UNAVAILABLE)?;
    }
    let result = update(change);
    unsafe {
        CoUninitialize();
    }
    result
}
