//! A Win32 notification-area icon on the caller's existing message loop.
#![allow(unsafe_code)]
use super::{validate, TrayConfig, TrayEvent};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{io, marker::PhantomData, ptr, rc::Rc, sync::Arc};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 17;
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

struct State {
    data: NOTIFYICONDATAW,
    menu: HMENU,
    icon: HICON,
    taskbar_created: u32,
    ready: AtomicBool,
    alive: AtomicBool,
    emit: Arc<dyn Fn(TrayEvent) + Send + Sync>,
}
impl Drop for State {
    fn drop(&mut self) {
        // These handles are exclusively owned by this state.
        unsafe {
            if !self.menu.is_null() {
                DestroyMenu(self.menu);
            }
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
        }
    }
}
pub struct Tray {
    state: Rc<State>,
    hwnd: HWND,
    class: Vec<u16>,
    // The window and its callbacks belong to the creating UI thread.
    _thread: PhantomData<Rc<()>>,
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn create_icon(config: &TrayConfig) -> io::Result<HICON> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: config.width as i32,
            biHeight: -(config.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = ptr::null_mut();
    // The validated image dimensions bound the DIB allocation and pointer writes.
    unsafe {
        let color = CreateDIBSection(
            ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut pixels,
            ptr::null_mut(),
            0,
        );
        if color.is_null() || pixels.is_null() {
            if !color.is_null() {
                DeleteObject(color);
            }
            return Err(io::Error::last_os_error());
        }
        let dest = std::slice::from_raw_parts_mut(pixels.cast::<u8>(), config.rgba.len());
        for (src, dst) in config
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = u16::from(src[3]);
            let premultiply = |v: u8| ((u16::from(v) * a + 127) / 255) as u8;
            dst.copy_from_slice(&[
                premultiply(src[2]),
                premultiply(src[1]),
                premultiply(src[0]),
                src[3],
            ]);
        }
        // Word-aligned one-bit AND mask. Alpha is carried by the 32-bit DIB.
        let mask_stride = config.width.div_ceil(16) as usize * 2;
        let mask_bits = vec![0u8; mask_stride * config.height as usize];
        let mask = CreateBitmap(
            config.width as i32,
            config.height as i32,
            1,
            1,
            mask_bits.as_ptr().cast(),
        );
        if mask.is_null() {
            DeleteObject(color);
            return Err(io::Error::last_os_error());
        }
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: 1,
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        });
        DeleteObject(mask);
        DeleteObject(color);
        if icon.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(icon)
        }
    }
}

impl Tray {
    pub fn new(
        config: TrayConfig,
        emit: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        validate(&config)?;
        let mut state = State {
            data: NOTIFYICONDATAW::default(),
            menu: ptr::null_mut(),
            icon: create_icon(&config)?,
            taskbar_created: 0,
            ready: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            emit: Arc::new(emit),
        };
        // All HWND and HMENU operations are on the caller's UI thread.
        unsafe {
            state.menu = CreatePopupMenu();
            if state.menu.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            for item in &config.menu {
                let label = wide(&item.label);
                let flags = MF_STRING | if item.enabled { MF_ENABLED } else { MF_GRAYED };
                if AppendMenuW(state.menu, flags, item.id as usize, label.as_ptr()) == 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            state.taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            if state.taskbar_created == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let class = wide(&format!(
                "RemakeLiveTray-{}-{}",
                std::process::id(),
                NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed)
            ));
            let instance = GetModuleHandleW(ptr::null());
            if instance.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            // A hidden top-level window (not HWND_MESSAGE) receives TaskbarCreated.
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if hwnd.is_null() {
                let error = io::Error::last_os_error();
                UnregisterClassW(class.as_ptr(), instance);
                return Err(error.into());
            }
            state.data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            state.data.hWnd = hwnd;
            state.data.uID = 1;
            state.data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            state.data.uCallbackMessage = CALLBACK;
            state.data.hIcon = state.icon;
            // Encode only complete UTF-16 characters; reserve the terminator.
            let mut used = 0;
            for ch in config.title.chars() {
                let mut buf = [0u16; 2];
                let units = ch.encode_utf16(&mut buf);
                if used + units.len() >= state.data.szTip.len() {
                    break;
                }
                state.data.szTip[used..used + units.len()].copy_from_slice(units);
                used += units.len();
            }
            // Publish the immutable state only after the window and icon data exist.
            // Window-procedure entries retain an Rc across nested menu tracking.
            let state = Rc::new(state);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
            let tray = Self {
                state,
                hwnd,
                class,
                _thread: PhantomData,
            };
            tray.state.ready.store(
                Shell_NotifyIconW(NIM_ADD, &tray.state.data) != 0,
                Ordering::Release,
            );
            Ok(tray)
        }
    }
    pub fn is_available(&self) -> bool {
        // Explorer's absence is independently observable even before it restarts.
        self.state.ready.load(Ordering::Acquire)
            && unsafe { !FindWindowW(wide("Shell_TrayWnd").as_ptr(), ptr::null()).is_null() }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            self.state.alive.store(false, Ordering::Release);
            if self.state.ready.swap(false, Ordering::AcqRel) {
                Shell_NotifyIconW(NIM_DELETE, &self.state.data);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), GetModuleHandleW(ptr::null()));
        }
    }
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Win32 stores this instance pointer only until its owning Tray destroys the HWND.
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if !state.is_null() {
            // The window and its owning Tray exist on the same UI thread.
            // Acquire an independent ref before a nested native modal loop.
            Rc::increment_strong_count(state);
            let state = Rc::from_raw(state);
            if msg == state.taskbar_created && !state.data.hWnd.is_null() {
                state.ready.store(
                    Shell_NotifyIconW(NIM_ADD, &state.data) != 0,
                    Ordering::Release,
                );
                return 0;
            }
            if msg == CALLBACK && wp == 1 {
                let event = match lp as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayEvent::Activate),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let mut point = POINT::default();
                        if GetCursorPos(&mut point) == 0 {
                            return 0;
                        }
                        SetForegroundWindow(hwnd);
                        let id = TrackPopupMenu(
                            state.menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                            point.x,
                            point.y,
                            0,
                            hwnd,
                            ptr::null(),
                        );
                        if state.alive.load(Ordering::Acquire) {
                            PostMessageW(hwnd, WM_NULL, 0, 0);
                            (id > 0).then_some(TrayEvent::Menu(id))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(event) = event {
                    // Never unwind Rust across the window procedure ABI.
                    let emit = state.emit.clone();
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| emit(event)));
                }
                return 0;
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    #[test]
    fn native_window_dispatches_and_releases_instance() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let captured = events.clone();
        let tray = Tray::new(
            TrayConfig {
                id: "test".into(),
                title: "Test".into(),
                width: 2,
                height: 2,
                rgba: vec![255; 16],
                menu: vec![],
            },
            move |event| captured.lock().unwrap().push(event),
        )
        .unwrap();
        let hwnd = tray.hwnd;
        // No Explorer interaction is required: use the real callback window
        // and synthetic shell notifications.
        unsafe {
            SendMessageW(hwnd, CALLBACK, 2, WM_LBUTTONUP as isize);
            SendMessageW(hwnd, CALLBACK, 1, WM_LBUTTONUP as isize);
        }
        assert_eq!(*events.lock().unwrap(), vec![TrayEvent::Activate]);
        drop(tray);
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    }
}
