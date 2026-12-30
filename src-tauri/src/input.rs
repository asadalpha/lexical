use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::SyncSender,
    },
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub static ARMED: AtomicBool = AtomicBool::new(false);
pub static BUSY: AtomicBool = AtomicBool::new(false);
static SKIPPED: AtomicBool = AtomicBool::new(false);
static HELD: AtomicUsize = AtomicUsize::new(0);
pub static TRIGGER: AtomicUsize = AtomicUsize::new(VK_RCONTROL as usize);
static GENERATION: AtomicUsize = AtomicUsize::new(0);
pub enum Edge {
    Warm(Option<crate::local::Model>, bool),
    TestMic(Option<String>),
    StopMicTest,
    Start(usize, usize),
    Stop(std::time::Instant),
    Cancel,
}
thread_local! { static QUEUE:RefCell<Option<SyncSender<Edge>>>=const {RefCell::new(None)}; }
fn send(edge: Edge) {
    QUEUE.with(|q| {
        if let Some(tx) = q.borrow().as_ref() {
            if tx.try_send(edge).is_err() {
                GENERATION.fetch_add(1, SeqCst);
            }
        }
    });
}
pub fn cancel() {
    GENERATION.fetch_add(1, SeqCst);
}
pub fn valid(id: usize) -> bool {
    ARMED.load(SeqCst) && GENERATION.load(SeqCst) == id
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let key = &*(l as *const KBDLLHOOKSTRUCT);
        if key.flags & LLKHF_INJECTED == 0 {
            let down = matches!(w as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if key.vkCode == VK_ESCAPE as u32 && down && ARMED.load(SeqCst) {
                cancel();
                send(Edge::Cancel);
            }
            let vk = key.vkCode as usize;
            if !down && HELD.compare_exchange(vk, 0, SeqCst, SeqCst).is_ok() {
                send(Edge::Stop(std::time::Instant::now()));
                return 1;
            }
            if vk == TRIGGER.load(SeqCst) {
                if SKIPPED.load(SeqCst) {
                    if !down {
                        SKIPPED.store(false, SeqCst);
                    }
                    return 1;
                }
                if down && BUSY.load(SeqCst) && ARMED.load(SeqCst) && HELD.load(SeqCst) == 0 {
                    SKIPPED.store(true, SeqCst);
                    return 1;
                }
                if down && ARMED.load(SeqCst) {
                    if HELD.compare_exchange(0, vk, SeqCst, SeqCst).is_ok() {
                        let id = GENERATION.fetch_add(1, SeqCst).wrapping_add(1);
                        send(Edge::Start(id, GetForegroundWindow() as usize));
                    }
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}

pub fn listen(tx: SyncSender<Edge>) -> Result<(), String> {
    QUEUE.with(|q| *q.borrow_mut() = Some(tx));
    unsafe {
        let handle = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(hook),
            GetModuleHandleW(std::ptr::null()),
            0,
        );
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(handle);
    }
    Err("Shortcut stopped. Restart Lexical.".into())
}

#[derive(PartialEq, Debug)]
pub struct Target(usize, usize, u32);
pub fn target() -> Option<Target> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(hwnd, &mut pid);
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        if tid == 0
            || pid == std::process::id()
            || GetGUIThreadInfo(tid, &mut info) == 0
            || info.hwndFocus.is_null()
        {
            return None;
        }
        Some(Target(hwnd as usize, info.hwndFocus as usize, pid))
    }
}
pub fn capture_target(window: usize) -> Result<Target, String> {
    target()
        .filter(|t| t.0 == window)
        .ok_or("Focus an external editor first.".into())
}
impl Target {
    pub fn app_name(&self) -> Option<String> {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.2);
            if process.is_null() {
                return None;
            }
            let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
            CloseHandle(process);
            if ok == 0 {
                return None;
            }
        }
        std::path::Path::new(&String::from_utf16_lossy(&path[..len as usize]))
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
    }
}
pub fn deliver(id: usize, original: Target, text: &str) -> Result<(), String> {
    let mut events = Vec::new();
    unsafe {
        for unit in text.encode_utf16() {
            for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                let mut event: INPUT = zeroed();
                event.r#type = INPUT_KEYBOARD;
                event.Anonymous.ki.wScan = unit;
                event.Anonymous.ki.dwFlags = flags;
                events.push(event);
            }
        }
        if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .iter()
            .any(|k| GetAsyncKeyState(*k as i32) < 0)
        {
            return Err("Modifier held. Nothing sent.".into());
        }
        if target() != Some(original) || !valid(id) {
            return Err("Target changed or canceled. Nothing sent.".into());
        }
        let count = SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        );
        if count != events.len() as u32 {
            return Err("Input blocked or incomplete. Check the editor.".into());
        }
    }
    Ok(())
}
