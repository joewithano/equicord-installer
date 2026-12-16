//! Windows-only plumbing: the window handle, single-instance check, tray icon, rounded
//! corners and the crash dialog. On other platforms these are no-ops (used for previews).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;

/// Things the tray icon or a second launch of the app ask the UI to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // CheckUpdates and Exit come from the Windows tray menu
pub enum TrayAction {
    Show,
    CheckUpdates,
    Exit,
}

static HWND: AtomicIsize = AtomicIsize::new(0);

pub fn set_hwnd(h: isize) {
    if h != 0 && HWND.swap(h, Ordering::SeqCst) == 0 {
        style_window(h);
    }
}

#[cfg(windows)]
mod win {
    pub use windows_sys::Win32::Foundation::*;
    pub use windows_sys::Win32::Graphics::Dwm::*;
    pub use windows_sys::Win32::System::Threading::*;
    pub use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
fn style_window(h: isize) {
    use win::*;
    // SAFETY: h is the app's own top-level window; the attributes are plain u32 values.
    unsafe {
        let round: u32 = 2; // DWMWCP_ROUND
        DwmSetWindowAttribute(h as HWND, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &round as *const u32 as _, 4);
        let dark: u32 = 1;
        DwmSetWindowAttribute(h as HWND, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &dark as *const u32 as _, 4);
    }
}
#[cfg(not(windows))]
fn style_window(_h: isize) {}

/// Shows the window directly through Win32. Works even while eframe isn't drawing frames
/// (it stops while the window is hidden), so the tray and second launches can always bring
/// the window back.
pub fn show_window() {
    #[cfg(windows)]
    {
        use win::*;
        let h = HWND.load(Ordering::SeqCst);
        if h != 0 {
            // SAFETY: plain window-state calls on the app's own window handle.
            unsafe {
                ShowWindow(h as HWND, if IsIconic(h as HWND) != 0 { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(h as HWND);
            }
        }
    }
}

pub fn hide_window() {
    #[cfg(windows)]
    {
        use win::*;
        let h = HWND.load(Ordering::SeqCst);
        if h != 0 {
            // SAFETY: as above.
            unsafe { ShowWindow(h as HWND, SW_HIDE) };
        }
    }
}

#[allow(dead_code)]
pub fn window_visible() -> bool {
    #[cfg(windows)]
    {
        use win::*;
        let h = HWND.load(Ordering::SeqCst);
        // SAFETY: as above.
        return h == 0 || unsafe { IsWindowVisible(h as HWND) != 0 && IsIconic(h as HWND) == 0 };
    }
    #[allow(unreachable_code)]
    true
}

/// Holds the single-instance mutex for the life of the app.
pub struct Instance {
    #[cfg(windows)]
    _mutex: isize,
}

/// Returns None if another copy is already running (after asking that copy to show itself).
/// Uses the same names as the earlier versions so old and new never run side by side.
pub fn claim_single_instance(tray_start: bool) -> Option<Instance> {
    #[cfg(windows)]
    {
        use win::*;
        // SAFETY: named kernel objects; handles are kept for the app's lifetime.
        unsafe {
            let mutex = CreateMutexW(std::ptr::null(), 1, wide("EquicordManager.SingleInstance").as_ptr());
            let already = GetLastError() == ERROR_ALREADY_EXISTS;
            if already {
                if !tray_start {
                    let ev = CreateEventW(std::ptr::null(), 0, 0, wide("EquicordManager.Show").as_ptr());
                    if !ev.is_null() {
                        SetEvent(ev);
                        CloseHandle(ev);
                    }
                }
                return None;
            }
            return Some(Instance { _mutex: mutex as isize });
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = tray_start;
        Some(Instance {
            #[cfg(windows)]
            _mutex: 0,
        })
    }
}

/// Waits for "show yourself" signals from later launches.
pub fn listen_for_show(on_show: impl Fn() + Send + 'static) {
    #[cfg(windows)]
    {
        use win::*;
        // SAFETY: the event handle lives as long as this background thread.
        let ev = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide("EquicordManager.Show").as_ptr()) } as isize;
        if ev == 0 {
            return;
        }
        std::thread::spawn(move || loop {
            // SAFETY: waiting on our own event handle.
            unsafe { WaitForSingleObject(ev as HANDLE, INFINITE) };
            show_window();
            on_show();
        });
    }
    #[cfg(not(windows))]
    let _ = on_show;
}

pub fn error_box(title: &str, text: &str) {
    #[cfg(windows)]
    {
        use win::*;
        // SAFETY: null owner; both strings are NUL-terminated UTF-16.
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), MB_ICONERROR) };
    }
    #[cfg(not(windows))]
    eprintln!("{title}: {text}");
}

// ---------------- tray ----------------

#[cfg(windows)]
pub struct Tray {
    _icon: tray_icon::TrayIcon,
}
#[cfg(not(windows))]
pub struct Tray;

#[cfg(windows)]
pub fn create_tray(rgba: Vec<u8>, w: u32, h: u32, actions: Sender<TrayAction>, wake: impl Fn() + Send + Sync + 'static) -> Option<Tray> {
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open = MenuItem::new("Open Equicord Installer", true, None);
    let check = MenuItem::new("Check for Updates", true, None);
    let exit = MenuItem::new("Exit", true, None);
    let menu = Menu::with_items(&[&open, &check, &PredefinedMenuItem::separator(), &exit]).ok()?;
    let (open_id, check_id, exit_id) = (open.id().clone(), check.id().clone(), exit.id().clone());

    let wake = Arc::new(wake);
    {
        let actions = actions.clone();
        let wake = wake.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let action = if e.id == open_id {
                TrayAction::Show
            } else if e.id == check_id {
                TrayAction::CheckUpdates
            } else if e.id == exit_id {
                TrayAction::Exit
            } else {
                return;
            };
            if action != TrayAction::Exit {
                show_window();
            }
            let _ = actions.send(action);
            wake();
        })));
    }
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        let open = match e {
            TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => true,
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => true,
            _ => false,
        };
        if open {
            show_window();
            let _ = actions.send(TrayAction::Show);
            wake();
        }
    }));

    let icon = Icon::from_rgba(rgba, w, h).ok()?;
    let tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("Equicord Installer")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .ok()?;
    Some(Tray { _icon: tray })
}

#[cfg(not(windows))]
pub fn create_tray(_rgba: Vec<u8>, _w: u32, _h: u32, _actions: Sender<TrayAction>, _wake: impl Fn() + Send + Sync + 'static) -> Option<Tray> {
    None
}

/// The raw window handle of the eframe window, if it's a Win32 window.
pub fn hwnd_of(handle: &impl raw_window_handle_compat::HasHandle) -> isize {
    handle.hwnd()
}

pub mod raw_window_handle_compat {
    pub trait HasHandle {
        fn hwnd(&self) -> isize;
    }

    #[cfg(windows)]
    impl<T: raw_window_handle::HasWindowHandle> HasHandle for T {
        fn hwnd(&self) -> isize {
            match self.window_handle().map(|h| h.as_raw()) {
                Ok(raw_window_handle::RawWindowHandle::Win32(w)) => w.hwnd.get(),
                _ => 0,
            }
        }
    }

    #[cfg(not(windows))]
    impl<T> HasHandle for T {
        fn hwnd(&self) -> isize {
            0
        }
    }
}
