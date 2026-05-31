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
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MOUSE_EVENT_FLAGS, RegisterHotKey, ReleaseCapture, UnregisterHotKey, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SendMessageW, ShowWindow, SM_CXSCREEN, SM_CYSCREEN, SW_MINIMIZE,
    WM_HOTKEY, WM_NCLBUTTONDOWN, HTCAPTION,
};

#[derive(Debug, Clone)]
enum ScriptCommand {
    Delay(u64),
    LeftClick(Option<(i32, i32)>),
    RightClick(Option<(i32, i32)>),
    LeftClickLong(Option<(i32, i32)>, bool),
    RightClickLong(Option<(i32, i32)>, bool),
    MouseWheel(i32),
    CreateProcess(String),
    Title(String),
    Once,
    Exit,
}

fn parse_script(content: &str) -> Vec<ScriptCommand> {
    let mut commands = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(r_index) = line.rfind(')') else { continue };
        let Some(l_index) = line.find('(') else { continue };
        let cmd = line[..l_index].trim();
        let args_str = &line[l_index + 1..r_index];
        let args: Vec<&str> = args_str.split(',').map(|s| s.trim()).collect();

        match cmd.to_lowercase().as_str() {
            "delay" | "sleep" => {
                if let Ok(ms) = args_str.parse::<u64>() {
                    commands.push(ScriptCommand::Delay(ms));
                }
            }
            "left_click" => {
                commands.push(ScriptCommand::LeftClick(parse_coords(&args)));
            }
            "right_click" => {
                commands.push(ScriptCommand::RightClick(parse_coords(&args)));
            }
            "left_click_long" => {
                if args.len() >= 3 {
                    let press = args[2] == "1";
                    commands.push(ScriptCommand::LeftClickLong(parse_coords(&args[..2]), press));
                }
            }
            "right_click_long" => {
                if args.len() >= 3 {
                    let press = args[2] == "1";
                    commands.push(ScriptCommand::RightClickLong(parse_coords(&args[..2]), press));
                }
            }
            "mouse_wheel" => {
                if let Ok(v) = args_str.parse::<i32>() {
                    commands.push(ScriptCommand::MouseWheel(v));
                }
            }
            "create_process" => {
                commands.push(ScriptCommand::CreateProcess(args_str.trim_matches('"').to_string()));
            }
            "title" => {
                commands.push(ScriptCommand::Title(args_str.trim_matches('"').to_string()));
            }
            "once" => commands.push(ScriptCommand::Once),
            "exit" | "quit" => commands.push(ScriptCommand::Exit),
            _ => {}
        }
    }
    commands
}

fn parse_coords(args: &[&str]) -> Option<(i32, i32)> {
    if args.len() >= 2 {
        let x = args[0].trim();
        let y = args[1].trim();
        if !x.eq_ignore_ascii_case("null") && !y.eq_ignore_ascii_case("null") {
            if let (Ok(xv), Ok(yv)) = (x.parse::<i32>(), y.parse::<i32>()) {
                return Some((xv, yv));
            }
        }
    }
    None
}

fn parse_schedule_time(time_str: &str) -> Result<std::time::SystemTime, ()> {
    let parts: Vec<&str> = time_str.split(':').collect();
    if parts.len() != 2 {
        return Err(());
    }
    let hour: u64 = parts[0].parse().map_err(|_| ())?;
    let minute: u64 = parts[1].parse().map_err(|_| ())?;
    if hour > 23 || minute > 59 {
        return Err(());
    }
    let now = std::time::SystemTime::now();
    let since_epoch = now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let total_secs = since_epoch.as_secs();
    let days = total_secs / 86400;
    let target_secs = days * 86400 + hour * 3600 + minute * 60;
    let target = std::time::UNIX_EPOCH + std::time::Duration::from_secs(target_secs);
    Ok(target)
}

fn move_mouse_to(coords: Option<(i32, i32)>, input_size: i32) {
    if let Some((x, y)) = coords {
        unsafe {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let dx = (x * 65535) / sw;
            let dy = (y * 65535) / sh;
            let _ = SendInput(
                &[INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                }],
                input_size,
            );
        }
    }
}

fn send_mouse_click(coords: Option<(i32, i32)>, down_flag: MOUSE_EVENT_FLAGS, up_flag: MOUSE_EVENT_FLAGS, input_size: i32) {
    move_mouse_to(coords, input_size);
    unsafe {
        let _ = SendInput(
            &[INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: down_flag,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }],
            input_size,
        );
        let _ = SendInput(
            &[INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: up_flag,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }],
            input_size,
        );
    }
}

const HOTKEY_ID_TOGGLE: i32 = 0x233;

const KEY_OPTIONS: &[(&str, u16)] = &[
    ("A", 0x41), ("B", 0x42), ("C", 0x43), ("D", 0x44), ("E", 0x45), ("F", 0x46),
    ("G", 0x47), ("H", 0x48), ("I", 0x49), ("J", 0x4A), ("K", 0x4B), ("L", 0x4C),
    ("M", 0x4D), ("N", 0x4E), ("O", 0x4F), ("P", 0x50), ("Q", 0x51), ("R", 0x52),
    ("S", 0x53), ("T", 0x54), ("U", 0x55), ("V", 0x56), ("W", 0x57), ("X", 0x58),
    ("Y", 0x59), ("Z", 0x5A),
    ("0", 0x30), ("1", 0x31), ("2", 0x32), ("3", 0x33), ("4", 0x34),
    ("5", 0x35), ("6", 0x36), ("7", 0x37), ("8", 0x38), ("9", 0x39),
    ("F1", 0x70), ("F2", 0x71), ("F3", 0x72), ("F4", 0x73),
    ("F5", 0x74), ("F6", 0x75), ("F7", 0x76), ("F8", 0x77),
    ("F9", 0x78), ("F10", 0x79), ("F11", 0x7A), ("F12", 0x7B),
    ("Space", 0x20), ("Enter", 0x0D), ("Esc", 0x1B), ("Tab", 0x09),
    ("Backspace", 0x08), ("Up", 0x26), ("Down", 0x28), ("Left", 0x25), ("Right", 0x27),
    ("Ctrl", 0x11), ("Shift", 0x10), ("Alt", 0x12),
];

static HOTKEY_TOGGLE: std::sync::LazyLock<Arc<AtomicBool>> =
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
        if id == HOTKEY_ID_TOGGLE {
            HOTKEY_TOGGLE.store(true, Ordering::Relaxed);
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
    key_index: usize,
    capturing_key: bool,
    capture_after: Option<std::time::Instant>,
    running: Arc<AtomicBool>,
    stop_sender: Option<mpsc::Sender<()>>,
    clicker_thread: Option<thread::JoinHandle<()>>,
    hotkey_initialized: bool,
    hwnd: Option<HWND>,
    count: u64,
    script_path: String,
    use_schedule: bool,
    schedule_time: String,
}

impl ClickToolApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let mut app = Self {
            interval_text: "100".to_string(),
            mode_index: 0,
            jitter: false,
            click_count_text: "0".to_string(),
            key_index: 0,
            capturing_key: false,
            capture_after: None,
            running: Arc::new(AtomicBool::new(false)),
            stop_sender: None,
            clicker_thread: None,
            hotkey_initialized: false,
            hwnd: None,
            count: 0,
            script_path: String::new(),
            use_schedule: false,
            schedule_time: "00:00".to_string(),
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
                            "key" => self.key_index = val.parse().unwrap_or(0),
                            "script" => self.script_path = val.to_string(),
                            "schedule" => self.use_schedule = val.parse().unwrap_or(false),
                            "stime" => self.schedule_time = val.to_string(),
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
                "interval={}\nmode={}\njitter={}\ncount={}\nkey={}\nscript={}\nschedule={}\nstime={}\n",
                self.interval_text, self.mode_index, self.jitter, self.click_count_text, self.key_index,
                self.script_path, self.use_schedule, self.schedule_time
            );
            let _ = std::fs::write(path, content);
        }
    }

    fn setup_hotkey(&mut self, hwnd: HWND) {
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(subclass_proc), 0, 0);
            let _ = RegisterHotKey(Some(hwnd), HOTKEY_ID_TOGGLE, MOD_NOREPEAT, 0x70);
        }
        self.hwnd = Some(hwnd);
    }

    fn start(&mut self) {
        if self.running.load(Ordering::Relaxed) {
            return;
        }

        let interval: u64 = self.interval_text.parse().unwrap_or(100);
        if interval == 0 && self.mode_index != 8 {
            return;
        }

        let max_count: u64 = self.click_count_text.parse().unwrap_or(0);
        let mode = self.mode_index;
        let jitter = self.jitter;
        let key_index = self.key_index;
        let use_schedule = self.use_schedule;
        let schedule_time = self.schedule_time.clone();

        let script_cmds: Vec<ScriptCommand> = if mode == 8 {
            let path = self.script_path.trim();
            if path.is_empty() { return; }
            match std::fs::read_to_string(path) {
                Ok(content) => parse_script(&content),
                Err(_) => return,
            }
        } else {
            Vec::new()
        };

        self.running.store(true, Ordering::Relaxed);
        self.count = 0;
        let running = self.running.clone();

        let (tx, rx) = mpsc::channel::<()>();
        self.stop_sender = Some(tx);

        self.clicker_thread = Some(thread::spawn(move || {
            // 定时触发等待
            if use_schedule {
                if let Ok(target) = parse_schedule_time(&schedule_time) {
                    let now = std::time::SystemTime::now();
                    if let Ok(wait_duration) = target.duration_since(now) {
                        match rx.recv_timeout(wait_duration) {
                            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                                running.store(false, Ordering::Relaxed);
                                return;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                    }
                }
            }

            let is_script = mode == 8;
            let is_keyboard = mode >= 6 && mode <= 7;
            let is_key_hold = mode == 7;
            let is_mouse_long_press = mode == 2 || mode == 3;
            let skip_count_limit = is_mouse_long_press || is_key_hold;
            let vk = KEY_OPTIONS
                .get(key_index)
                .map(|(_, v)| *v)
                .unwrap_or(0x41);

            let mut input = if is_keyboard {
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                            wScan: 0,
                            dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                }
            } else {
                let (down_flag, _up_flag) = match mode {
                    1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                };
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: down_flag,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                }
            };

            let is_wheel = mode == 4 || mode == 5;
            let wheel_data: u32 = if mode == 5 { 0xFFFF_FFFFu32 - 119 } else { 120 };
            let (mouse_down_flag, mouse_up_flag) = match mode {
                1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            };

            let mut count = 0u64;
            let mut rng = rand::thread_rng();
            let mut script_index = 0usize;
            let mut script_once = false;
            let input_size = std::mem::size_of::<INPUT>() as i32;

            'main_loop: while running.load(Ordering::Relaxed) {
                if max_count > 0 && count >= max_count && !skip_count_limit && !is_script {
                    break;
                }

                if is_script {
                    if script_cmds.is_empty() {
                        break;
                    }
                    if script_index >= script_cmds.len() {
                        if script_once {
                            break;
                        }
                        script_index = 0;
                    }

                    let cmd = &script_cmds[script_index];
                    script_index += 1;

                    match cmd {
                        ScriptCommand::Delay(ms) => {
                            match rx.recv_timeout(Duration::from_millis(*ms)) {
                                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            }
                        }
                        ScriptCommand::LeftClick(coords) => {
                            send_mouse_click(*coords, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, input_size);
                            count += 1;
                        }
                        ScriptCommand::RightClick(coords) => {
                            send_mouse_click(*coords, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, input_size);
                            count += 1;
                        }
                        ScriptCommand::LeftClickLong(coords, press) => {
                            move_mouse_to(*coords, input_size);
                            let flag = if *press { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP };
                            unsafe {
                                let _ = SendInput(
                                    &[INPUT {
                                        r#type: INPUT_MOUSE,
                                        Anonymous: INPUT_0 {
                                            mi: MOUSEINPUT {
                                                dx: 0, dy: 0, mouseData: 0,
                                                dwFlags: flag, time: 0, dwExtraInfo: 0,
                                            },
                                        },
                                    }],
                                    input_size,
                                );
                            }
                            count += 1;
                        }
                        ScriptCommand::RightClickLong(coords, press) => {
                            move_mouse_to(*coords, input_size);
                            let flag = if *press { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP };
                            unsafe {
                                let _ = SendInput(
                                    &[INPUT {
                                        r#type: INPUT_MOUSE,
                                        Anonymous: INPUT_0 {
                                            mi: MOUSEINPUT {
                                                dx: 0, dy: 0, mouseData: 0,
                                                dwFlags: flag, time: 0, dwExtraInfo: 0,
                                            },
                                        },
                                    }],
                                    input_size,
                                );
                            }
                            count += 1;
                        }
                        ScriptCommand::MouseWheel(value) => {
                            unsafe {
                                let _ = SendInput(
                                    &[INPUT {
                                        r#type: INPUT_MOUSE,
                                        Anonymous: INPUT_0 {
                                            mi: MOUSEINPUT {
                                                dx: 0, dy: 0,
                                                mouseData: *value as u32,
                                                dwFlags: MOUSEEVENTF_WHEEL,
                                                time: 0, dwExtraInfo: 0,
                                            },
                                        },
                                    }],
                                    input_size,
                                );
                            }
                            count += 1;
                        }
                        ScriptCommand::CreateProcess(path) => {
                            let _ = std::process::Command::new("cmd").args(["/c", path]).spawn();
                            count += 1;
                        }
                        ScriptCommand::Title(_text) => {
                            count += 1;
                        }
                        ScriptCommand::Once => {
                            script_once = true;
                        }
                        ScriptCommand::Exit => {
                            break 'main_loop;
                        }
                    }

                    continue;
                }

                // 原有连点逻辑
                if is_wheel {
                    input.Anonymous.mi.dwFlags = MOUSEEVENTF_WHEEL;
                    input.Anonymous.mi.mouseData = wheel_data;
                } else if is_keyboard {
                    input.Anonymous.ki.dwFlags =
                        windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0);
                } else {
                    input.Anonymous.mi.dwFlags = mouse_down_flag;
                }

                unsafe {
                    let _ = SendInput(&[input], input_size);
                }

                if is_keyboard {
                    if !is_key_hold {
                        input.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
                        unsafe {
                            let _ = SendInput(&[input], input_size);
                        }
                    }
                } else if !is_mouse_long_press && !is_wheel {
                    input.Anonymous.mi.dwFlags = mouse_up_flag;
                    unsafe {
                        let _ = SendInput(&[input], input_size);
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

            if is_mouse_long_press && !is_wheel && !is_script {
                input.Anonymous.mi.dwFlags = mouse_up_flag;
                unsafe {
                    let _ = SendInput(&[input], input_size);
                }
            }
            if is_key_hold && !is_script {
                input.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
                unsafe {
                    let _ = SendInput(&[input], input_size);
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

        if HOTKEY_TOGGLE.swap(false, Ordering::Relaxed) {
            if self.running.load(Ordering::Relaxed) {
                self.stop();
            } else {
                self.start();
            }
        }

        if self.capturing_key {
            if let Some(deadline) = self.capture_after {
                if std::time::Instant::now() > deadline {
                    for (i, (_, vk)) in KEY_OPTIONS.iter().enumerate() {
                        unsafe {
                            if GetAsyncKeyState(*vk as i32) < 0 {
                                self.key_index = i;
                                self.capturing_key = false;
                                self.capture_after = None;
                                break;
                            }
                        }
                    }
                }
            } else {
                self.capturing_key = false;
            }
        }

        let is_running = self.running.load(Ordering::Relaxed);

        let bg = egui::Color32::from_rgb(250, 250, 252);
        let panel = egui::Frame::NONE
            .fill(bg)
            .inner_margin(egui::Margin::same(10));

        egui::CentralPanel::default().frame(panel).show(ctx, |ui| {
            let top = ui.available_rect_before_wrap();
            let drag_rect = egui::Rect::from_min_size(
                top.min,
                egui::vec2(top.width() - 80.0, 28.0),
            );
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
                    6 => "\u{6309}\u{952e}\u{8fde}\u{70b9}",
                    7 => "\u{6309}\u{952e}\u{957f}\u{6309}",
                    8 => "\u{811a}\u{672c}",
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
                        ui.selectable_value(&mut self.mode_index, 6, "\u{6309}\u{952e}\u{8fde}\u{70b9}");
                        ui.selectable_value(&mut self.mode_index, 7, "\u{6309}\u{952e}\u{957f}\u{6309}");
                        ui.selectable_value(&mut self.mode_index, 8, "\u{811a}\u{672c}");
                    });
            });

            if self.mode_index >= 6 && self.mode_index != 8 {
                ui.horizontal(|ui| {
                    ui.label("\u{952e}\u{4f4d}:");
                    let key_text = KEY_OPTIONS
                        .get(self.key_index)
                        .map(|(name, _)| *name)
                        .unwrap_or("A");
                    ui.label(egui::RichText::new(key_text).monospace().strong());
                    let btn_label = if self.capturing_key {
                        "\u{8bf7}\u{6309}\u{952e}..."
                    } else {
                        "\u{9009}\u{62e9}"
                    };
                    if ui.button(btn_label).clicked() && !self.capturing_key {
                        self.capturing_key = true;
                        self.capture_after = Some(
                            std::time::Instant::now() + Duration::from_millis(300),
                        );
                    }
                });
            }

            if self.mode_index == 8 {
                ui.horizontal(|ui| {
                    ui.label("\u{811a}\u{672c}:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.script_path).desired_width(160.0),
                    );
                    if ui.button("\u{6d4f}\u{89c8}").clicked() {
                        // TODO: file dialog via Windows API
                    }
                });
            }

            ui.horizontal(|ui| {
                ui.label("\u{6b21}\u{6570}:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.click_count_text).desired_width(55.0),
                );
                ui.label("(0=\u{65e0}\u{9650})");
            });

            ui.horizontal(|ui| {
                ui.checkbox(&mut self.use_schedule, "\u{5b9a}\u{65f6}\u{89e6}\u{53d1}");
                if self.use_schedule {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.schedule_time).desired_width(50.0),
                    );
                    ui.label("(HH:MM)");
                }
            });

            let btn_text = if is_running {
                "\u{505c}\u{6b62} (F1)"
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
                ui.small("F1 \u{5f00}\u{5173}");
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
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_TOGGLE);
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
