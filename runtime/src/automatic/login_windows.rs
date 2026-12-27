//! Per-account windows activation. Called only after conflict checks.
use super::*;
use windows_sys::Win32::{Foundation::*, System::Registry::*, UI::WindowsAndMessaging::*};
const ENV: *const u16 = windows_sys::w!("Environment");
const KEY: *const u16 = windows_sys::w!("CUDA_INJECTION64_PATH");

fn existing() -> Result<Option<String>> {
    let mut value = vec![0u16; 32768];
    let mut size = (value.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ENV,
            KEY,
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    ensure!(
        status == ERROR_SUCCESS && size >= 2 && size % 2 == 0,
        "Cannot read the existing CUDA login setting."
    );
    Ok(Some(String::from_utf16(&value[..size as usize / 2 - 1])?))
}
pub fn change(_: &Path, lib: &str, enable: bool) -> Result<()> {
    if let Some(current) = existing()? {
        if enable {
            ensure!(
                current == lib,
                "A CUDA profiler or another installation already owns the user login setting."
            );
            return Ok(());
        }
        if current != lib {
            return Ok(());
        }
    } else if !enable {
        return Ok(());
    }
    let value: Vec<_> = lib.encode_utf16().chain([0]).collect();
    let result = unsafe {
        if enable {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                ENV,
                KEY,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, ENV, KEY)
        }
    };
    ensure!(
        result == ERROR_SUCCESS,
        "Cannot update the current user's CUDA login setting."
    );
    // Explorer picks this up for newly opened programs. Existing terminals
    // and editors retain their copy of the old environment.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            ENV as isize,
            SMTO_ABORTIFHUNG,
            500,
            std::ptr::null_mut(),
        );
    }
    Ok(())
}
