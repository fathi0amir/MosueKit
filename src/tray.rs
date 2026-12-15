use std::{mem, os::windows::ffi::OsStrExt, ptr, sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed}};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub static GUI_HWND: AtomicIsize = AtomicIsize::new(0);
pub const QUIT_APP: u32 = WM_APP + 2;

static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

const TRAY_MSG: u32 = WM_APP + 10;
const OPEN_MSG: u32 = WM_APP + 11;
const QUIT_MSG: u32 = WM_APP + 12;
static MUTEX: AtomicIsize = AtomicIsize::new(0);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
const CLASS: *const u16 = w!("mousekit_tray");

/// False if mousekit is already running; that copy is asked to show its window.
pub unsafe fn single_instance() -> bool {
    let handle = CreateMutexW(ptr::null(), 0, w!("mousekit_single_instance"));
    // Access is denied when the running copy is elevated and this one is not.
    let error = GetLastError();
    if error != ERROR_ALREADY_EXISTS && error != ERROR_ACCESS_DENIED {
        MUTEX.store(handle as isize, Relaxed);
        return true;
    }
    let other = FindWindowW(CLASS, ptr::null());
    if !other.is_null() {
        PostMessageW(other, OPEN_MSG, 0, 0);
    }
    false
}

pub unsafe fn is_running() -> bool {
    !FindWindowW(CLASS, ptr::null()).is_null()
}

/// Starts a copy of this program through the UAC prompt. False if refused.
pub unsafe fn launch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let result = ShellExecuteW(ptr::null_mut(), w!("runas"), path.as_ptr(),
        ptr::null(), ptr::null(), SW_SHOWNORMAL);
    result as isize > 32
}

/// Replaces the running app with an elevated copy.
pub unsafe fn restart_elevated() -> bool {
    // Free the single-instance lock first so the new copy can take it.
    CloseHandle(MUTEX.swap(0, Relaxed) as HANDLE);
    if !launch_elevated() {
        single_instance();
        return false;
    }
    PostMessageW(TRAY_HWND.load(Relaxed) as HWND, QUIT_MSG, 0, 0);
    true
}

unsafe fn quit(hwnd: HWND) {
    Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
    PostThreadMessageW(HOOK_THREAD.load(Relaxed), QUIT_APP, 0, 0);
}

unsafe fn open_gui() {
    let hwnd = GUI_HWND.load(Relaxed) as HWND;
    if !hwnd.is_null() {
        ShowWindowAsync(hwnd, SW_SHOW);
        ShowWindowAsync(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    }
}

unsafe fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = mem::zeroed();
    d.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = TRAY_MSG;
    d.hIcon = LoadIconW(GetModuleHandleW(ptr::null()), 1 as *const u16);
    for (slot, c) in d.szTip.iter_mut().zip("mousekit".encode_utf16()) {
        *slot = c;
    }
    d
}

unsafe fn show_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, 1, w!("Open settings"));
    AppendMenuW(menu, MF_STRING, 2, w!("Quit"));
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd); // lets the menu close when clicking elsewhere
    let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, ptr::null());
    DestroyMenu(menu);
    match choice {
        1 => open_gui(),
        2 => quit(hwnd),
        _ => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        TRAY_MSG => {
            match lp as u32 {
                WM_RBUTTONUP => show_menu(hwnd),
                WM_LBUTTONUP => open_gui(),
                _ => {}
            }
            0
        }
        QUIT_MSG => {
            quit(hwnd);
            0
        }
        OPEN_MSG => {
            open_gui();
            0
        }
        // Explorer restarted: put the icon back.
        m if m == TASKBAR_CREATED.load(Relaxed) => {
            Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Own thread, so the popup menu never blocks the hooks.
pub fn spawn(hook_thread: u32) {
    HOOK_THREAD.store(hook_thread, Relaxed);
    std::thread::spawn(|| unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        let mut class: WNDCLASSW = mem::zeroed();
        class.lpfnWndProc = Some(proc);
        class.hInstance = GetModuleHandleW(ptr::null());
        class.lpszClassName = CLASS;
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(0, CLASS, CLASS, 0, 0, 0, 0, 0,
            ptr::null_mut(), ptr::null_mut(), class.hInstance, ptr::null());
        TRAY_HWND.store(hwnd as isize, Relaxed);
        // Let Explorer and non-elevated copies reach us when we run elevated.
        for m in [TRAY_MSG, OPEN_MSG, TASKBAR_CREATED.load(Relaxed)] {
            ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, ptr::null_mut());
        }
        Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    });
}
