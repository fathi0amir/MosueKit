use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU16, AtomicU32, AtomicU8, Ordering::Relaxed};
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::tray::{restart_elevated, GUI_HWND};
use windows_sys::Win32::UI::Shell::IsUserAnAdmin;

pub const UNLOCKED: u8 = 0;
pub const HORIZONTAL: u8 = 1;
pub const VERTICAL: u8 = 2;
pub const REHOTKEY: u32 = WM_APP + 1;

// Settings shared with the hook thread
pub static SLOW_KEY: AtomicU16 = AtomicU16::new(VK_RCONTROL);
pub static SLOW_SPEED: AtomicU32 = AtomicU32::new(3); // Windows scale, 1..=20
pub static MOVE_PX: AtomicI32 = AtomicI32::new(10);
pub static TIMEOUT_MS: AtomicU32 = AtomicU32::new(500);
pub static ALT_TAB_ON: AtomicBool = AtomicBool::new(true);
pub static DESKTOP_ON: AtomicBool = AtomicBool::new(true);
pub static INVERT: AtomicBool = AtomicBool::new(false);
pub static KEY_H: AtomicU8 = AtomicU8::new(b'H');
pub static KEY_V: AtomicU8 = AtomicU8::new(b'V');
pub static LOCK: AtomicU8 = AtomicU8::new(UNLOCKED);
pub static RUN_AS_ADMIN: AtomicBool = AtomicBool::new(false);
pub static HOOKS_OK: AtomicBool = AtomicBool::new(false);
pub static HOTKEYS_OK: AtomicBool = AtomicBool::new(true);

const SLOW_KEYS: [(u16, &str); 6] = [
    (VK_LCONTROL, "Left Ctrl"),
    (VK_RCONTROL, "Right Ctrl"),
    (VK_RMENU, "Right Alt"),
    (VK_RSHIFT, "Right Shift"),
    (VK_CAPITAL, "Caps Lock"),
    (VK_SCROLL, "Scroll Lock"),
];

fn config_path() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_default().with_extension("cfg")
}

pub fn load() {
    let Ok(text) = std::fs::read_to_string(config_path()) else { return };
    for (name, v) in text.lines().filter_map(|l| l.split_once('=')) {
        let Ok(n) = v.trim().parse::<i32>() else { continue };
        let letter = (n as u8).is_ascii_uppercase() && n != b'Q' as i32;
        match name {
            "slow_key" if SLOW_KEYS.iter().any(|k| k.0 as i32 == n) => SLOW_KEY.store(n as u16, Relaxed),
            "slow_speed" => SLOW_SPEED.store(n.clamp(1, 10) as u32, Relaxed),
            "timeout_ms" => TIMEOUT_MS.store(n.clamp(100, 2000) as u32, Relaxed),
            "move_px" => MOVE_PX.store(n.clamp(1, 100), Relaxed),
            "alt_tab" => ALT_TAB_ON.store(n != 0, Relaxed),
            "desktop" => DESKTOP_ON.store(n != 0, Relaxed),
            "admin" => RUN_AS_ADMIN.store(n != 0, Relaxed),
            "invert" => INVERT.store(n != 0, Relaxed),
            "key_h" if letter => KEY_H.store(n as u8, Relaxed),
            "key_v" if letter => KEY_V.store(n as u8, Relaxed),
            _ => {}
        }
    }
}

fn save() -> std::io::Result<()> {
    let text = format!(
        "slow_key={}\nslow_speed={}\nmove_px={}\ntimeout_ms={}\nalt_tab={}\ndesktop={}\ninvert={}\nadmin={}\nkey_h={}\nkey_v={}\n",
        SLOW_KEY.load(Relaxed), SLOW_SPEED.load(Relaxed), MOVE_PX.load(Relaxed), TIMEOUT_MS.load(Relaxed),
        ALT_TAB_ON.load(Relaxed) as u8, DESKTOP_ON.load(Relaxed) as u8,
        INVERT.load(Relaxed) as u8, RUN_AS_ADMIN.load(Relaxed) as u8, KEY_H.load(Relaxed), KEY_V.load(Relaxed),
    );
    std::fs::write(config_path(), text)
}

fn checkbox(ui: &mut egui::Ui, flag: &AtomicBool, label: &str) -> bool {
    let mut v = flag.load(Relaxed);
    let changed = ui.checkbox(&mut v, label).changed();
    flag.store(v, Relaxed);
    changed
}

fn letter(ui: &mut egui::Ui, key: &AtomicU8, label: &str) -> bool {
    let mut v = key.load(Relaxed);
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text((v as char).to_string())
            .width(50.0)
            .show_ui(ui, |ui| {
                for c in (b'A'..=b'Z').filter(|&c| c != b'Q') {
                    ui.selectable_value(&mut v, c, (c as char).to_string());
                }
            });
    });
    key.swap(v, Relaxed) != v
}

struct App {
    hook_thread: u32,
    save_error: Option<String>,
    admin_error: Option<&'static str>,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        // Lock state can change from a hotkey, so refresh regularly.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        // Closing the window only hides it; quit from the tray menu.
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            unsafe { ShowWindow(GUI_HWND.load(Relaxed) as _, SW_HIDE) };
        }
        egui::CentralPanel::default().show(ui, |ui| {
            let mut changed = false;
            if !HOOKS_OK.load(Relaxed) {
                ui.colored_label(egui::Color32::RED, "Could not install the hooks.");
            }

            ui.heading("Axis lock");
            let mut lock = LOCK.load(Relaxed);
            let before = lock;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut lock, UNLOCKED, "Off");
                ui.selectable_value(&mut lock, HORIZONTAL, "Horizontal");
                ui.selectable_value(&mut lock, VERTICAL, "Vertical");
            });
            if lock != before {
                LOCK.store(lock, Relaxed);
            }
            let mut rehotkey = letter(ui, &KEY_H, "Horizontal: Ctrl+Alt+");
            rehotkey |= letter(ui, &KEY_V, "Vertical: Ctrl+Alt+");
            if rehotkey {
                changed = true;
                unsafe { PostThreadMessageW(self.hook_thread, REHOTKEY, 0, 0) };
            }
            if !HOTKEYS_OK.load(Relaxed) {
                ui.colored_label(egui::Color32::RED, "A hotkey is already taken. Pick another letter.");
            }

            ui.separator();
            ui.heading("Slow pointer");
            let mut key = SLOW_KEY.load(Relaxed);
            let name = SLOW_KEYS.iter().find(|k| k.0 == key).map_or("?", |k| k.1);
            egui::ComboBox::from_label("Hold key").selected_text(name).show_ui(ui, |ui| {
                for (vk, name) in SLOW_KEYS {
                    ui.selectable_value(&mut key, vk, name);
                }
            });
            changed |= SLOW_KEY.swap(key, Relaxed) != key;
            let mut pct = SLOW_SPEED.load(Relaxed);
            changed |= ui.add(egui::Slider::new(&mut pct, 1..=10).text("pointer speed while held")).changed();
            SLOW_SPEED.store(pct, Relaxed);

            ui.separator();
            ui.heading("Right button chords");
            changed |= checkbox(ui, &ALT_TAB_ON, "Right + left click: window switcher");
            changed |= checkbox(ui, &DESKTOP_ON, "Right + scroll: switch virtual desktop");
            changed |= checkbox(ui, &INVERT, "Reverse scroll direction");
            let mut drag = MOVE_PX.load(Relaxed);
            changed |= ui.add(egui::Slider::new(&mut drag, 1..=100).text("cancel if moved (px)")).changed();
            MOVE_PX.store(drag, Relaxed);
            let mut ms = TIMEOUT_MS.load(Relaxed);
            changed |= ui.add(egui::Slider::new(&mut ms, 100..=2000).text("chord timeout (ms)")).changed();
            TIMEOUT_MS.store(ms, Relaxed);

            ui.separator();
            ui.heading("Permissions");
            let admin = unsafe { IsUserAnAdmin() } != 0;
            let toggled = checkbox(ui, &RUN_AS_ADMIN, "Run as administrator");
            ui.label(if admin { "Currently: administrator" } else { "Currently: standard user" });
            if toggled {
                self.admin_error = None;
                // Saved before restarting so the new copy reads it.
                self.save_error = save().err().map(|e| format!("Settings not saved: {e}"));
                if RUN_AS_ADMIN.load(Relaxed) && !admin {
                    if self.save_error.is_some() || !unsafe { restart_elevated() } {
                        RUN_AS_ADMIN.store(false, Relaxed);
                        changed = true;
                        self.admin_error = Some("Could not restart as administrator.");
                    }
                }
            }
            if let Some(e) = self.admin_error {
                ui.colored_label(egui::Color32::RED, e);
            }

            if changed {
                self.save_error = save().err().map(|e| format!("Settings not saved: {e}"));
            }
            if let Some(e) = &self.save_error {
                ui.colored_label(egui::Color32::RED, e);
            }
            ui.separator();
            ui.label("Closing hides to the tray. Right-click the icon to quit.");
        });
    }
}

pub fn run(hook_thread: u32) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([400.0, 570.0])
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    eframe::run_native(
        "mousekit",
        options,
        Box::new(move |cc| {
            if let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) {
                GUI_HWND.store(h.hwnd.get(), Relaxed);
                unsafe {
                    let icon = LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16);
                    for size in [ICON_SMALL, ICON_BIG] {
                        SendMessageW(h.hwnd.get() as _, WM_SETICON, size as usize, icon as isize);
                    }
                }
            }
            Ok(Box::new(App { hook_thread, save_error: None, admin_error: None }))
        }),
    )
}
