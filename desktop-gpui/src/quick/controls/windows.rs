use super::{Entry, Event, Receiver, Sender, Summary};
use std::{
    cell::RefCell,
    collections::VecDeque,
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{OnceLock, mpsc},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const TRAY: u32 = WM_APP + 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

// Queue callbacks without borrowing the live menu. Explorer can call back
// synchronously during a shell request or while the popup runs its own pump.
thread_local! {
    static CALLBACKS: RefCell<VecDeque<(u32, WPARAM, LPARAM)>> = RefCell::default();
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe { PostQuitMessage(0) };
    } else if matches!(msg, TRAY | WM_HOTKEY | WM_TIMER)
        || (msg != 0 && TASKBAR_CREATED.get() == Some(&msg))
    {
        CALLBACKS.with_borrow_mut(|queue| queue.push_back((msg, w, l)));
        unsafe {
            PostMessageW(hwnd, WM_NULL, 0, 0);
        }
    } else {
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    0
}

fn window() -> HWND {
    let class = w!("CloakDevT.QuickControls");
    // This window is never shown. It must be top level to receive the
    // TaskbarCreated broadcast after Explorer restarts.
    unsafe {
        let instance = GetModuleHandleW(null());
        TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated")));
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            ..zeroed()
        });
        CreateWindowExW(
            0,
            class,
            w!("Cloak Dev T"),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    }
}

fn icon(hwnd: HWND, privacy: &str) -> NOTIFYICONDATAW {
    unsafe {
        let mut image = LoadIconW(GetModuleHandleW(null()), 1usize as _);
        if image.is_null() {
            image = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let text = format!("Cloak Dev T  ·  {privacy}");
        let mut tip = [0; 128];
        for (slot, ch) in tip[..127].iter_mut().zip(text.encode_utf16()) {
            *slot = ch;
        }
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY,
            hIcon: image,
            szTip: tip,
            Anonymous: NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            },
            ..zeroed()
        }
    }
}

fn popup(data: &NOTIFYICONDATAW, summary: &Summary, pos: Option<WPARAM>) -> Option<Event> {
    let mut entries = summary.entries();
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (index, row) in entries.iter().enumerate() {
            match row {
                Entry::Divider => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                Entry::Item(title, event) => {
                    let label: Vec<u16> =
                        title.replace('&', "&&").encode_utf16().chain([0]).collect();
                    let flags = if event.is_some() {
                        MF_STRING
                    } else {
                        MF_GRAYED
                    };
                    AppendMenuW(menu, flags, index + 1, label.as_ptr());
                }
            }
        }
        let mut point = POINT { x: -1, y: -1 };
        if let Some(n) = pos {
            point.x = n as i16 as i32;
            point.y = (n >> 16) as i16 as i32;
        }
        if point.x == -1 && point.y == -1 {
            GetCursorPos(&mut point);
        }
        SetForegroundWindow(data.hWnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            data.hWnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(data.hWnd, WM_NULL, 0, 0);
        Shell_NotifyIconW(NIM_SETFOCUS, data);
        let row = entries.get_mut((choice as usize).checked_sub(1)?)?;
        match row {
            Entry::Item(_, event) => event.take(),
            Entry::Divider => None,
        }
    }
}

struct Controls {
    hwnd: HWND,
    events: Sender<Event>,
    summary: Option<Summary>,
    visible: bool,
    v4: bool,
    bar: bool,
    wheel: bool,
}

impl Controls {
    fn bind(&mut self, next: &Summary) {
        let key = match next.key {
            "controlOptionK" => Some((MOD_CONTROL | MOD_ALT, b'K', "Ctrl+Alt+K")),
            "optionSpace" => Some((MOD_ALT, b' ', "Alt+Space")),
            "commandShiftK" => Some((MOD_CONTROL | MOD_SHIFT, b'K', "Ctrl+Shift+K")),
            _ => None,
        };
        let bind = |id, old, target: Option<(u32, u8, &str)>| unsafe {
            if old {
                UnregisterHotKey(self.hwnd, id);
            }
            let (mods, vk, name) = target?;
            (RegisterHotKey(self.hwnd, id, mods | MOD_NOREPEAT, vk.into()) != 0)
                .then(|| name.to_owned())
        };
        let bar = bind(1, self.bar, key);
        let wheel = bind(
            2,
            self.wheel,
            next.wheel
                .then_some((MOD_ALT | MOD_SHIFT, b' ', "Alt+Shift+Space")),
        );
        self.bar = bar.is_some();
        self.wheel = wheel.is_some();
        next.confirm(&self.events, bar, wheel);
    }

    fn tray(&mut self, next: &Summary) {
        let data = icon(self.hwnd, next.privacy);
        unsafe {
            if !next.menu {
                if self.visible {
                    Shell_NotifyIconW(NIM_DELETE, &data);
                }
                self.visible = false;
                KillTimer(self.hwnd, 1);
                return;
            }
            if !self.visible || Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                self.visible = Shell_NotifyIconW(NIM_ADD, &data) != 0;
                self.v4 = self.visible && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0;
            }
            if self.visible {
                SetTimer(self.hwnd, 1, 5000, None);
            } else {
                KillTimer(self.hwnd, 1);
            }
        }
        let result = if self.visible {
            "trayReady"
        } else {
            "trayMissing"
        };
        let _ = self.events.try_send(Event::new(result, ""));
    }

    fn update(&mut self, next: Summary) {
        if self
            .summary
            .as_ref()
            .is_none_or(|s| s.keys() != next.keys())
        {
            self.bind(&next);
        }
        if self.summary.as_ref().is_none_or(|s| {
            (s.menu, s.privacy, s.attempt) != (next.menu, next.privacy, next.attempt)
        }) {
            self.tray(&next);
        }
        self.summary = Some(next);
    }

    fn callback(&mut self, (msg, w, l): (u32, WPARAM, LPARAM)) {
        let Some(summary) = &self.summary else {
            return;
        };
        let action = match msg {
            WM_HOTKEY if w == 1 && self.bar => Some(summary.shortcut("quick")),
            WM_HOTKEY if w == 2 && self.wheel => Some(summary.shortcut("wheel")),
            TRAY if self.visible => match l as u16 as u32 {
                NIN_SELECT | NIN_KEYSELECT if self.v4 => Some(Event::new("home", "")),
                WM_LBUTTONUP if !self.v4 => Some(Event::new("home", "")),
                WM_CONTEXTMENU if self.v4 => {
                    popup(&icon(self.hwnd, summary.privacy), summary, Some(w))
                }
                WM_RBUTTONUP if !self.v4 => popup(&icon(self.hwnd, summary.privacy), summary, None),
                _ => None,
            },
            WM_TIMER if self.visible && unsafe { GetShellWindow().is_null() } => {
                // If Explorer exits without restarting, bring Cloak back on screen.
                self.tray(&summary.clone());
                None
            }
            _ if TASKBAR_CREATED.get() == Some(&msg) && summary.menu => {
                self.tray(&summary.clone());
                None
            }
            _ => None,
        };
        if let Some(event) = action {
            let _ = self.events.try_send(event);
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        unsafe {
            if self.visible {
                Shell_NotifyIconW(NIM_DELETE, &icon(self.hwnd, ""));
            }
            if self.bar {
                UnregisterHotKey(self.hwnd, 1);
            }
            if self.wheel {
                UnregisterHotKey(self.hwnd, 2);
            }
            DestroyWindow(self.hwnd);
        }
        CALLBACKS.with_borrow_mut(VecDeque::clear);
    }
}

fn pump(ready: Sender<usize>, updates: mpsc::Receiver<Summary>, events: Sender<Event>) {
    let hwnd = window();
    if hwnd.is_null() {
        return;
    }
    let mut controls = Controls {
        hwnd,
        events,
        summary: None,
        visible: false,
        v4: false,
        bar: false,
        wheel: false,
    };
    if ready.try_send(hwnd as usize).is_err() {
        return;
    }
    let mut message: MSG = unsafe { zeroed() };
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        unsafe {
            DispatchMessageW(&message);
        }
        if let Some(next) = updates.try_iter().last() {
            controls.update(next);
        }
        while let Some(action) = CALLBACKS.with_borrow_mut(VecDeque::pop_front) {
            controls.callback(action);
        }
    }
}

pub(super) async fn run(input: Receiver<Summary>, events: Sender<Event>) {
    let (ready, started) = smol::channel::bounded(1);
    let (updates, commands) = mpsc::channel();
    let mut worker = tokio::task::spawn_blocking(move || pump(ready, commands, events));
    let Ok(hwnd) = started.recv().await else {
        return;
    };
    loop {
        tokio::select! {
            _ = &mut worker => return,
            next = input.recv() => {
                let Ok(summary) = next else {break;};
                if updates.send(summary).is_err() { return; }
                if unsafe { PostMessageW(hwnd as HWND, WM_NULL, 0, 0) }==0 {break;}
            }
        }
    }
    unsafe {
        PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
    }
    let _ = worker.await;
}
