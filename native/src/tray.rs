use windows::{
    core::w,
    Win32::{
        Foundation::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub const TRAY: u32 = WM_APP + 4;

pub struct Tray(NOTIFYICONDATAW);

pub fn icon() -> windows::core::Result<HICON> {
    let ico = include_bytes!("../../assets/branding/icon.ico");
    let pos = 6 + 3 * 16;
    let read =
        |index: usize| u32::from_le_bytes(ico[index..index + 4].try_into().unwrap()) as usize;
    let start = read(pos + 12);
    let end = start + read(pos + 8);
    unsafe { CreateIconFromResourceEx(&ico[start..end], true, 0x00030000, 32, 32, LR_DEFAULTCOLOR) }
}

impl Tray {
    pub fn new(hwnd: HWND, icon: HICON) -> windows::core::Result<Self> {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: icon,
            ..Default::default()
        };
        data.szTip[..4].copy_from_slice(&[76, 117, 109, 97]);
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &data).ok()?;
        }
        Ok(Self(data))
    }
    pub fn menu(&self) -> windows::core::Result<i32> {
        unsafe {
            let mut at = POINT::default();
            GetCursorPos(&mut at)?;
            let menu = CreatePopupMenu()?;
            let choice = (|| {
                AppendMenuW(menu, MF_STRING, 1, w!("Open Luma"))?;
                AppendMenuW(menu, MF_STRING, 2, w!("Exit Luma"))?;
                let _ = SetForegroundWindow(self.0.hWnd);
                Ok(TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    at.x,
                    at.y,
                    None,
                    self.0.hWnd,
                    None,
                )
                .0)
            })();
            let _ = DestroyMenu(menu);
            choice
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.0);
        }
    }
}
