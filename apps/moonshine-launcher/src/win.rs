//! The few Windows calls the launcher makes itself: the folder and file
//! pickers, a message box, running a command as Administrator, and the
//! local time for log names.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

/// Asks for a folder (`filter` none) or a file of `filter` (`(name, "*.exe")`),
/// starting in `start`. None when cancelled.
pub fn pick(
    owner: isize,
    title: &str,
    start: Option<&Path>,
    filter: Option<(&str, &str)>,
) -> Option<PathBuf> {
    // SAFETY: COM is initialised on this (the window's) thread by the window
    // library; every pointer handed over outlives its call.
    unsafe {
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options = dlg.GetOptions().ok()?;
        options |= FOS_FORCEFILESYSTEM;
        if filter.is_none() {
            options |= FOS_PICKFOLDERS;
        }
        dlg.SetOptions(options).ok()?;
        dlg.SetTitle(&HSTRING::from(title)).ok()?;
        if let Some(dir) = start.filter(|d| d.is_dir())
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                &HSTRING::from(dir.as_os_str()),
                None,
            )
        {
            let _ = dlg.SetFolder(&item);
        }
        let (name, spec);
        if let Some((n, s)) = filter {
            (name, spec) = (HSTRING::from(n), HSTRING::from(s));
            let types = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            }];
            dlg.SetFileTypes(&types).ok()?;
        }
        dlg.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dlg.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// An error box (before or without the page).
pub fn error_box(text: &str) {
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Moonshine Launcher"),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Runs `file params` as Administrator (Windows asks first). False if it
/// could not be started (or the player said no).
pub fn run_as_admin(file: &str, params: &str, dir: &Path) -> bool {
    // SAFETY: every string outlives the call.
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &HSTRING::from(file),
            &HSTRING::from(params),
            &HSTRING::from(dir.as_os_str()),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

/// The local time as `yyyyMMdd-HHmmss` (log names).
pub fn stamp() -> String {
    // SAFETY: no arguments.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// The SHA-256 of the file at `path`, lower-case hex (Windows' own CNG).
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let bytes =
        std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let mut digest = [0u8; 32];
    // SAFETY: the pseudo-handle needs no opening; both buffers outlive the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &bytes, &mut digest) };
    if status.is_err() {
        return Err(format!(
            "Could not hash {} ({:#x}).",
            path.display(),
            status.0
        ));
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_matches_the_standard_vector() {
        let p = std::env::temp_dir().join(format!("moonshine-launcher-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            super::sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(&p).ok();
    }
}
