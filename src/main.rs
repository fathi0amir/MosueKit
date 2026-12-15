#![windows_subsystem = "windows"]

mod gui;
mod tray;

use gui::*;
use tray::QUIT_APP;
use std::{cell::Cell, mem, ptr, sync::atomic::Ordering::Relaxed, sync::mpsc};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM},
    System::{SystemInformation::GetTickCount, Threading::GetCurrentThreadId},
    UI::{Shell::IsUserAnAdmin, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq)]
enum Right {
    Up,
    Pending(i32, i32, u32), // x, y, press time: a chord is still possible
    Passed,                 // chords cancelled, behaves as a normal right button
    Desktop,                // used to switch desktops, more scrolling allowed
    Switcher,               // opened the switcher, clicks pass through
}

#[derive(Clone, Copy)]
struct State {
    right: Right,
    eat_left_up: bool,
    normal_speed: i32, // Windows pointer speed to restore, 0 when not slowed
}

thread_local! {
    static STATE: Cell<State> = Cell::new(State {
        right: Right::Up, eat_left_up: false, normal_speed: 0,
    });
}

// Input is injected from the message loop, never from inside a hook.
const RIGHT_DOWN: usize = 1;
const RIGHT_CLICK: usize = 2;
const ALT_TAB: usize = 3;
const DESK_LEFT: usize = 5;
const DESK_RIGHT: usize = 6;

unsafe fn queue(action: usize) {
    PostThreadMessageW(GetCurrentThreadId(), WM_APP, action, 0);
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    if matches!(vk, VK_LEFT | VK_RIGHT | VK_LWIN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn button(flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

unsafe fn send(inputs: &[INPUT]) {
    SendInput(inputs.len() as u32, inputs.as_ptr(), mem::size_of::<INPUT>() as i32);
}

unsafe fn perform(action: usize) {
    let desktop = |arrow| {
        [key(VK_LCONTROL, false), key(VK_LWIN, false), key(arrow, false),
         key(arrow, true), key(VK_LWIN, true), key(VK_LCONTROL, true)]
    };
    match action {
        RIGHT_DOWN => send(&[button(MOUSEEVENTF_RIGHTDOWN)]),
        RIGHT_CLICK => send(&[button(MOUSEEVENTF_RIGHTDOWN), button(MOUSEEVENTF_RIGHTUP)]),
        // Ctrl+Alt+Tab keeps the switcher open until you pick a window.
        ALT_TAB => send(&[key(VK_LCONTROL, false), key(VK_LMENU, false), key(VK_TAB, false),
                          key(VK_TAB, true), key(VK_LMENU, true), key(VK_LCONTROL, true)]),
        DESK_LEFT => send(&desktop(VK_LEFT)),
        DESK_RIGHT => send(&desktop(VK_RIGHT)),
        _ => {}
    }
}

fn expired(since: u32, now: u32) -> bool {
    now.wrapping_sub(since) > TIMEOUT_MS.load(Relaxed)
}

/// Gives up on chording and presses the real right button.
unsafe fn cancel_chord(s: &mut State) {
    s.right = Right::Passed;
    queue(RIGHT_DOWN);
}

/// Returns true if the event must be swallowed.
unsafe fn on_mouse(s: &mut State, msg: u32, m: &MSLLHOOKSTRUCT) -> bool {
    if let Right::Pending(x, y, t) = s.right {
        let (dx, dy) = ((m.pt.x - x) as i64, (m.pt.y - y) as i64);
        let limit = MOVE_PX.load(Relaxed) as i64;
        let moved = msg == WM_MOUSEMOVE && dx * dx + dy * dy > limit * limit;
        if moved || (msg != WM_RBUTTONUP && expired(t, m.time)) {
            cancel_chord(s);
        }
    }
    let chording = matches!(s.right, Right::Pending(..) | Right::Desktop);
    match msg {
        WM_RBUTTONDOWN if ALT_TAB_ON.load(Relaxed) || DESKTOP_ON.load(Relaxed) => {
            s.right = Right::Pending(m.pt.x, m.pt.y, m.time);
            true
        }
        WM_RBUTTONUP => match mem::replace(&mut s.right, Right::Up) {
            Right::Pending(..) => {
                queue(RIGHT_CLICK);
                true
            }
            Right::Desktop | Right::Switcher => true,
            _ => false,
        },
        WM_LBUTTONDOWN if chording && ALT_TAB_ON.load(Relaxed) => {
            s.right = Right::Switcher;
            s.eat_left_up = true;
            queue(ALT_TAB);
            true
        }
        WM_LBUTTONUP => mem::take(&mut s.eat_left_up),
        WM_MOUSEWHEEL if chording && DESKTOP_ON.load(Relaxed) => {
            s.right = Right::Desktop;
            let delta = (m.mouseData >> 16) as i16;
            queue(if (delta > 0) != INVERT.load(Relaxed) { DESK_LEFT } else { DESK_RIGHT });
            true
        }
        _ => false,
    }
}

thread_local! {
    // Lock mode in effect and the screen line the pointer is held on.
    static CLIP: Cell<(u8, i32)> = Cell::new((UNLOCKED, 0));
}

/// Confines the pointer to a one-pixel line. Reapplied on every tick because
/// Windows drops the clip when the focused window or desktop changes.
unsafe fn apply_lock() {
    let lock = LOCK.load(Relaxed);
    let (mut mode, mut line) = CLIP.get();
    if lock != mode {
        ClipCursor(ptr::null());
        let mut cur = POINT { x: 0, y: 0 };
        if lock != UNLOCKED && GetCursorPos(&mut cur) == 0 {
            return;
        }
        mode = lock;
        line = if lock == HORIZONTAL { cur.y } else { cur.x };
        CLIP.set((mode, line));
    }
    if mode == UNLOCKED {
        return;
    }
    let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let mut area = RECT {
        left,
        top,
        right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
        bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
    };
    if mode == HORIZONTAL {
        (area.top, area.bottom) = (line, line + 1);
    } else {
        (area.left, area.right) = (line, line + 1);
    }
    ClipCursor(&area);
}

unsafe fn restore_speed(s: &mut State) {
    if s.normal_speed != 0 {
        SystemParametersInfoW(SPI_SETMOUSESPEED, 0, s.normal_speed as usize as *mut _, 0);
        s.normal_speed = 0;
    }
}

/// Runs every 10 ms: polls the slow key and expires pending chords.
unsafe fn tick() {
    apply_lock();
    let mut s = STATE.get();
    let held = GetAsyncKeyState(SLOW_KEY.load(Relaxed) as i32) < 0;
    if held && s.normal_speed == 0 {
        let mut now = 0i32;
        if SystemParametersInfoW(SPI_GETMOUSESPEED, 0, &mut now as *mut i32 as *mut _, 0) != 0 {
            s.normal_speed = now;
            let slow = (SLOW_SPEED.load(Relaxed) as i32).min(now);
            SystemParametersInfoW(SPI_SETMOUSESPEED, 0, slow as usize as *mut _, 0);
        }
    } else if !held {
        restore_speed(&mut s);
    }
    if let Right::Pending(_, _, t) = s.right {
        if expired(t, GetTickCount()) {
            cancel_chord(&mut s);
        }
    }
    STATE.set(s);
}

unsafe fn shutdown() {
    let mut s = STATE.get();
    restore_speed(&mut s);
    STATE.set(s);
    ClipCursor(ptr::null());
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = &*(lp as *const MSLLHOOKSTRUCT);
        if m.flags & LLMHF_INJECTED == 0 {
            let mut s = STATE.get();
            let eat = on_mouse(&mut s, wp as u32, m);
            STATE.set(s);
            if eat {
                return 1;
            }
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wp, lp)
}

unsafe fn register_hotkeys() {
    let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    let keys = [(1, KEY_H.load(Relaxed)), (2, KEY_V.load(Relaxed)), (3, b'Q')];
    let mut ok = true;
    for (id, c) in keys {
        UnregisterHotKey(ptr::null_mut(), id);
        ok &= RegisterHotKey(ptr::null_mut(), id, mods, c as u32) != 0;
    }
    HOTKEYS_OK.store(ok, Relaxed);
}

/// Hooks live on their own thread so GUI redraws never delay the mouse.
unsafe fn hook_thread(ready: mpsc::Sender<u32>) {
    let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), ptr::null_mut(), 0);
    let mut msg: MSG = mem::zeroed();
    PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE); // create the queue
    register_hotkeys();
    HOOKS_OK.store(!mouse.is_null(), Relaxed);
    SetTimer(ptr::null_mut(), 0, 10, None);
    let _ = ready.send(GetCurrentThreadId());

    while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
        match msg.message {
            WM_TIMER => tick(),
            WM_APP => perform(msg.wParam),
            REHOTKEY => register_hotkeys(),
            QUIT_APP => {
                shutdown();
                std::process::exit(0);
            }
            WM_HOTKEY if msg.wParam == 3 => {
                shutdown();
                std::process::exit(0);
            }
            WM_HOTKEY => {
                let want = if msg.wParam == 1 { HORIZONTAL } else { VERTICAL };
                let new = if LOCK.load(Relaxed) == want { UNLOCKED } else { want };
                LOCK.store(new, Relaxed);
            }
            _ => {}
        }
    }
    shutdown();
    UnhookWindowsHookEx(mouse);
}

fn main() -> eframe::Result {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    load();
    unsafe {
        // If the UAC prompt is refused, carry on without elevation.
        if RUN_AS_ADMIN.load(Relaxed) && IsUserAnAdmin() == 0
            && !tray::is_running() && tray::launch_elevated()
        {
            return Ok(());
        }
        if !tray::single_instance() {
            return Ok(());
        }
    }
    let (tx, rx) = mpsc::channel();
    let hooks = std::thread::spawn(move || unsafe { hook_thread(tx) });
    let id = rx.recv().expect("hook thread failed");
    tray::spawn(id);
    let result = gui::run(id);
    unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
    let _ = hooks.join();
    result
}
