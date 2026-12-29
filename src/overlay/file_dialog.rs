use std::path::PathBuf;

use windows::core::{w, HRESULT};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, SIGDN_FILESYSPATH,
};

pub(super) fn pick_mp4(owner: isize) -> Result<Option<PathBuf>, String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| format!("The file window cannot open: {e}"))?;
        let picked = show(owner);
        CoUninitialize();
        match picked {
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
            Err(e) => Err(format!("The file window cannot open: {e}")),
            Ok(path) => Ok(Some(path)),
        }
    }
}

unsafe fn show(owner: isize) -> windows::core::Result<PathBuf> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("MP4 video (*.mp4)"), pszSpec: w!("*.mp4") }])?;
    dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
    dialog.SetTitle(w!("Choose a title video"))?;
    dialog.Show((owner != 0).then_some(HWND(owner as *mut _)))?;
    let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = PathBuf::from(std::ffi::OsString::from(name.to_string().unwrap_or_default()));
    CoTaskMemFree(Some(name.0 as *const _));
    Ok(path)
}
