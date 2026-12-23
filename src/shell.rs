use crate::media::EXTENSIONS;
use std::{env, io, ptr};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ},
};

fn key(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{ext}\shell\Cropee.VideoTrim")
}
fn command() -> io::Result<String> {
    Ok(format!("\"{}\" \"%1\"", env::current_exe()?.display()))
}
fn managed(cmd: &str) -> bool {
    let installed = env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| {
            format!(
                "\"{}\" \"%1\"",
                p.join(r"Programs\Cropee\Cropee.exe").display()
            )
        });
    command().is_ok_and(|s| s == cmd) || installed.as_deref() == Some(cmd)
}
pub fn installed() -> bool {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    root.open_subkey(format!(r"{}\command", key("mp4")))
        .and_then(|r| r.get_value::<String, _>(""))
        .is_ok_and(|s| managed(&s))
}
pub fn set_menu(enable: bool) -> io::Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let cmd = command()?;
    let icon = format!("\"{}\",0", env::current_exe()?.display());
    for ext in EXTENSIONS {
        let path = key(ext);
        if enable {
            let (k, _) = root.create_subkey(&path)?;
            k.set_value("", &"Cropee")?;
            k.set_value("Icon", &icon)?;
            k.set_value("MultiSelectModel", &"Single")?;
            k.create_subkey("command")?.0.set_value("", &cmd)?;
        } else if let Ok(k) = root.open_subkey_with_flags(&path, KEY_READ) {
            if k.open_subkey("command")
                .and_then(|r| r.get_value::<String, _>(""))
                .is_ok_and(|s| managed(&s))
            {
                drop(k);
                root.delete_subkey_all(&path)?;
            }
        }
    }
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            ptr::null(),
            ptr::null(),
        );
    }
    Ok(())
}
