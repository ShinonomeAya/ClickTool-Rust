#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use eframe::egui;
use rand::Rng;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    RegisterHotKey, ReleaseCapture, UnregisterHotKey, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, ShowWindow, SW_MINIMIZE, WM_HOTKEY, WM_NCLBUTTONDOWN, HTCAPTION,
};

const HOTKEY_ID_START: i32 = 0x233;
const HOTKEY_ID_STOP: i32 = 0x234;

static HOTKEY_START: std::sync::LazyLock<Arc<AtomicBool>> =
    std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(false)));
static HOTKEY_STOP: std::sync::LazyLock<Arc<AtomicBool>> =
    std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(false)));

unsafe extern "system" fn subclass_proc(
    _hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
    _uidsubclass: usize,
    _dwrefdata: usize,
) -> LRESULT {
    if msg == WM_HOTKEY {
        let id = wparam.0 as i32;
        if id == HOTKEY_ID_START {
            HOTKEY_START.store(true, Ordering::Relaxed);
        } else if id == HOTKEY_ID_STOP {
            HOTKEY_STOP.store(true, Ordering::Relaxed);
        }
        return LRESULT(0);
    }
    DefSubclassProc(_hwnd, msg, wparam, _lparam)
}

fn get_hwnd(frame: &eframe::Frame) -> Option<HWND> {
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

fn load_system_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let font_paths = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyhbd.ttc",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
    ];
    for path in &font_paths {
        if let Ok(data) = std::fs::read(path) {
            fonts.font_data.insert(
                "system_chinese".to_string(),
                std::sync::Arc::new(egui::FontData::from_owned(data)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push("system_chinese".to_string());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

struct ClickToolApp {
    interval_text: String,
    mode_index: usize,
    jitter: bool,
    click_count_text: String,
    running: Arc<AtomicBool>,
    stop_sender: Option<mpsc::Sender<()>>,
    clicker_thread: Option<thread::JoinHandle<()>>,
    hotkey_initialized: bool,
    hwnd: Option<HWND>,
    count: u64,
}

impl ClickToolApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let mut app = Self {
            interval_text: "100".to_string(),
            mode_index: 0,
            jitter: false,
            click_count_text: "0".to_string(),
            running: Arc::new(AtomicBool::new(false)),
            stop_sender: None,
            clicker_thread: None,
            hotkey_initialized: false,
            hwnd: None,
            count: 0,
        };
        app.load_config();
        app
    }

    fn config_path() -> Option<std::path::PathBuf> {
        directories::ProjectDirs::from("", "", "ClickTool")
            .map(|d| d.config_dir().join("config.ini"))
    }

    fn load_config(&mut self) {
        if let Some(path) = Self::config_path() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                for line in content.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    if let Some((key, val)) = line.split_once('=') {
                        let key = key.trim();
                        let val = val.trim();
                        match key {
                            "interval" => self.interval_text = val.to_string(),
                            "mode" => self.mode_index = val.parse().unwrap_or(0),
                            "jitter" => self.jitter = val.parse().unwrap_or(false),
                            "count" => self.click_count_text = val.to_string(),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn save_config(&self) {
        if let Some(path) = Self::config_path() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let content = format!(
                "interval={}\nmode={}\njitter={}\ncount={}\n",
                self.interval_text, self.mode_index, self.jitter, self.click_count_text
            );
            let _ = std::fs::write(path, content);
        }
    }

    fn setup_hotkey(&mut self, hwnd: HWND) {
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(subclass_proc), 0, 0);
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_ID_START, MOD_NOREPEAT, 0x70);
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_ID_STOP, MOD_NOREPEAT, 0x71);
        }
        self.hwnd = Some(hwnd);
    }

    fn start(&mut self) {
        if self.running.load(Ordering::Relaxed) {
            return;
        }

        let interval: u64 = self.interval_text.parse().unwrap_or(100);
        if interval == 0 {
            return;
        }

        let max_count: u64 = self.click_count_text.parse().unwrap_or(0);
        let mode = self.mode_index;
        let jitter = self.jitter;

        self.running.store(true, Ordering::Relaxed);
        self.count = 0;
        let running = self.running.clone();

        let (tx, rx) = mpsc::channel::<()>();
        self.stop_sender = Some(tx);

        self.clicker_thread = Some(thread::spawn(move || {
            let mut input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: MOUSEEVENTF_LEFTDOWN,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };

            let (down_flag, up_flag) = match mode {
                1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            };

            let is_wheel = mode == 4 || mode == 5;
            let wheel_data: u32 = if mode == 5 { 0xFFFF_FFFFu32 - 119 } else { 120 };
            let is_long_press = mode == 2 || mode == 3;

            let mut count = 0u64;
            let mut rng = rand::thread_rng();

            while running.load(Ordering::Relaxed) {
                if max_count > 0 && count >= max_count && !is_long_press {
                    break;
                }

                if is_wheel {
                    input.Anonymous.mi.dwFlags = MOUSEEVENTF_WHEEL;
                    input.Anonymous.mi.mouseData = wheel_data;
                } else {
                    input.Anonymous.mi.dwFlags = down_flag;
                }

                unsafe {
                    let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                }

                if !is_long_press && !is_wheel {
                    input.Anonymous.mi.dwFlags = up_flag;
                    unsafe {
                        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                    }
                }

                count += 1;

                let mut delay = interval;
                if jitter {
                    let factor = rng.gen_range(0.8f64..1.2f64);
                    delay = (interval as f64 * factor).round() as u64;
                    if delay < 1 {
                        delay = 1;
                    }
                }

                if delay > 0 {
                    match rx.recv_timeout(Duration::from_millis(delay)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }

                if !running.load(Ordering::Relaxed) {
                    break;
                }
            }

            if is_long_press && !is_wheel {
                input.Anonymous.mi.dwFlags = up_flag;
                unsafe {
                    let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                }
            }

            running.store(false, Ordering::Relaxed);
        }));
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.clicker_thread.take() {
            let _ = handle.join();
        }
    }
}

impl eframe::App for ClickToolApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.hotkey_initialized {
            if let Some(hwnd) = get_hwnd(frame) {
                self.setup_hotkey(hwnd);
                self.hotkey_initialized = true;
            }
        }

        if HOTKEY_START.swap(false, Ordering::Relaxed) {
            if self.running.load(Ordering::Relaxed) {
                self.stop();
            } else {
                self.start();
            }
        }
        if HOTKEY_STOP.swap(false, Ordering::Relaxed) {
            self.stop();
        }

        let is_running = self.running.load(Ordering::Relaxed);

        let bg = egui::Color32::from_rgb(250, 250, 252);
        let panel = egui::Frame::NONE
            .fill(bg)
            .inner_margin(egui::Margin::same(10));

        egui::CentralPanel::default().frame(panel).show(ctx, |ui| {
            let top = ui.available_rect_before_wrap();
            let drag_rect = egui::Rect::from_min_size(top.min, egui::vec2(top.width(), 28.0));
            let drag = ui.interact(drag_rect, egui::Id::new("drag"), egui::Sense::drag());
            if drag.drag_started() {
                if let Some(hwnd) = self.hwnd {
                    unsafe {
                        let _ = ReleaseCapture();
                        let _ = SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            Some(WPARAM(HTCAPTION as usize)),
                            Some(LPARAM(0)),
                        );
                    }
                }
            }

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("ClickTool").size(14.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(egui::RichText::new("\u{00d7}").size(16.0)).clicked() {
                        self.save_config();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button(egui::RichText::new("\u{2212}").size(14.0)).clicked() {
                        if let Some(hwnd) = self.hwnd {
                            unsafe {
                                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                            }
                        }
                    }
                });
            });

            ui.add_space(4.0);
            ui.add(egui::Separator::default().spacing(2.0));

            ui.horizontal(|ui| {
                ui.label("\u{95f4}\u{9694}(ms):");
                ui.add(
                    egui::TextEdit::singleline(&mut self.interval_text).desired_width(55.0),
                );
                ui.label("\u{6a21}\u{5f0f}:");
                let mode_text = match self.mode_index {
                    0 => "\u{5de6}\u{952e}",
                    1 => "\u{53f3}\u{952e}",
                    2 => "\u{5de6}\u{952e}\u{957f}\u{6309}",
                    3 => "\u{53f3}\u{952e}\u{957f}\u{6309}",
                    4 => "\u{6eda}\u{8f6e}\u{4e0a}",
                    5 => "\u{6eda}\u{8f6e}\u{4e0b}",
                    _ => "\u{5de6}\u{952e}",
                };
                egui::ComboBox::from_id_salt("mode")
                    .selected_text(mode_text)
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.mode_index, 0, "\u{5de6}\u{952e}");
                        ui.selectable_value(&mut self.mode_index, 1, "\u{53f3}\u{952e}");
                        ui.selectable_value(&mut self.mode_index, 2, "\u{5de6}\u{952e}\u{957f}\u{6309}");
                        ui.selectable_value(&mut self.mode_index, 3, "\u{53f3}\u{952e}\u{957f}\u{6309}");
                        ui.selectable_value(&mut self.mode_index, 4, "\u{6eda}\u{8f6e}\u{4e0a}");
                        ui.selectable_value(&mut self.mode_index, 5, "\u{6eda}\u{8f6e}\u{4e0b}");
                    });
            });

            ui.horizontal(|ui| {
                ui.label("\u{6b21}\u{6570}:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.click_count_text).desired_width(55.0),
                );
                ui.label("(0=\u{65e0}\u{9650})");
            });

            let btn_text = if is_running {
                "\u{505c}\u{6b62} (F2)"
            } else {
                "\u{5f00}\u{59cb} (F1)"
            };
            let btn_color = if is_running {
                egui::Color32::from_rgb(180, 60, 60)
            } else {
                egui::Color32::from_rgb(60, 150, 60)
            };
            if ui
                .add_sized(
                    [ui.available_width(), 38.0],
                    egui::Button::new(egui::RichText::new(btn_text).size(15.0).strong())
                        .fill(btn_color),
                )
                .clicked()
            {
                if is_running {
                    self.stop();
                } else {
                    self.start();
                }
            }

            ui.horizontal(|ui| {
                ui.checkbox(&mut self.jitter, "\u{968f}\u{673a}\u{6270}\u{52a8} (\u{00b1}20%)");
                if is_running && self.count > 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(format!("\u{6b21}\u{6570}: {}", self.count));
                    });
                }
            });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.small("F1 \u{5f00}\u{59cb}  F2 \u{505c}\u{6b62}");
            });
        });

        if self.hotkey_initialized {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop();
        self.save_config();
        if let Some(hwnd) = self.hwnd {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_START);
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_STOP);
            }
        }
    }
}

fn main() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([320.0, 240.0])
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        "ClickTool",
        options,
        Box::new(|cc| {
            load_system_fonts(&cc.egui_ctx);
            Ok(Box::new(ClickToolApp::new(cc)))
        }),
    )
    .unwrap_or_else(|e| eprintln!("Failed to start ClickTool: {}", e));
}
