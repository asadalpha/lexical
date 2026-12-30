use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
    sync::atomic::Ordering::Relaxed,
    time::Duration,
};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
#[cfg(test)]
static TEST_WINDOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const WIDTH: i32 = 64;
const HEIGHT: i32 = 24;
const LIVE: u32 = 0x00f9e3d0;
const READY: u32 = 0x00b2eb9c;

pub fn run() {
    // Only this thread owns the pill and its GDI resources.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
            windows_sys::w!("STATIC"),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        #[cfg(test)]
        TEST_WINDOW.store(hwnd as usize, Relaxed);
        let region = CreateRoundRectRgn(0, 0, WIDTH + 1, HEIGHT + 1, HEIGHT, HEIGHT);
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        let bg = CreateSolidBrush(0x00231b15);
        let live = CreateSolidBrush(LIVE);
        let processing = CreateSolidBrush(0x00eeb791);
        let border = CreatePen(PS_SOLID, 1, 0x004d3f33);
        let check = CreatePen(PS_SOLID, 2, READY);
        let mut msg = zeroed();
        let mut envelope = 0.0_f32;
        let mut visible = false;
        let mut tick = 0usize;
        loop {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let (recording, busy, ready) = {
                let state = crate::STATUS.lock().unwrap();
                (state.recording, state.busy, state.ready && !state.busy)
            };
            if !recording && !busy {
                if visible {
                    ShowWindow(hwnd, SW_HIDE);
                    visible = false;
                    envelope = 0.0;
                }
                std::thread::sleep(Duration::from_millis(60));
                continue;
            }
            if !visible {
                let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
                let mut info: MONITORINFO = zeroed();
                info.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(monitor, &mut info) != 0 {
                    let r = info.rcWork;
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        (r.left + r.right - WIDTH) / 2,
                        r.bottom - 50,
                        WIDTH,
                        HEIGHT,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    visible = true;
                }
            }
            let level = crate::audio::LEVEL.load(Relaxed) as f32 / 100.0;
            let response = if level > envelope { 0.46 } else { 0.17 };
            envelope += (level - envelope) * response;
            let dc = GetDC(hwnd);
            if !dc.is_null() {
                let buffer = CreateCompatibleDC(dc);
                let bitmap = CreateCompatibleBitmap(dc, WIDTH, HEIGHT);
                let old = SelectObject(buffer, bitmap);
                let original_brush = SelectObject(buffer, bg);
                let original_pen = SelectObject(buffer, border);
                RoundRect(buffer, 0, 0, WIDTH, HEIGHT, HEIGHT, HEIGHT);
                SelectObject(buffer, GetStockObject(NULL_PEN));
                SelectObject(buffer, if busy { processing } else { live });
                let center = HEIGHT / 2;
                if ready {
                    SelectObject(buffer, check);
                    MoveToEx(buffer, WIDTH / 2 - 5, center, null_mut());
                    LineTo(buffer, WIDTH / 2 - 1, center + 3);
                    LineTo(buffer, WIDTH / 2 + 5, center - 4);
                } else if busy {
                    for i in 0..3 {
                        let pulse = ((tick as f32 * 0.32 - i as f32 * 0.9).sin() + 1.0) / 2.0;
                        let radius = if pulse > 0.65 { 3 } else { 2 };
                        let x = WIDTH / 2 + (i - 1) * 8;
                        Ellipse(
                            buffer,
                            x - radius,
                            center - radius,
                            x + radius + 1,
                            center + radius + 1,
                        );
                    }
                } else {
                    for (i, taper) in [0.46, 0.76, 1.0, 0.8, 0.52].into_iter().enumerate() {
                        let motion = 0.78 + 0.22 * (tick as f32 * 0.39 + i as f32 * 1.6).sin();
                        let half = 2 + (envelope * taper * motion * 7.0).round() as i32;
                        let x = WIDTH / 2 + (i as i32 - 2) * 7 - 2;
                        RoundRect(buffer, x, center - half, x + 4, center + half + 1, 4, 4);
                    }
                }
                SelectObject(buffer, original_pen);
                SelectObject(buffer, original_brush);
                BitBlt(dc, 0, 0, WIDTH, HEIGHT, buffer, 0, 0, SRCCOPY);
                SelectObject(buffer, old);
                DeleteObject(bitmap);
                DeleteDC(buffer);
                ReleaseDC(hwnd, dc);
            }
            tick = tick.wrapping_add(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn overlay_stays_in_background() {
    use windows_sys::Win32::Foundation::HWND;
    unsafe {
        let foreground = GetForegroundWindow();
        assert!(!foreground.is_null());
        crate::audio::LEVEL.store(80, Relaxed);
        crate::STATUS.lock().unwrap().recording = true;
        std::thread::spawn(run);
        std::thread::sleep(Duration::from_millis(450));
        let window = TEST_WINDOW.load(Relaxed) as HWND;
        assert_ne!(IsWindowVisible(window), 0);
        assert_eq!(GetForegroundWindow(), foreground);
        let dc = GetDC(window);
        let color = GetPixel(dc, WIDTH / 2, HEIGHT / 2);
        ReleaseDC(window, dc);
        assert_eq!(color, LIVE);
        crate::STATUS.lock().unwrap().ready = true;
        std::thread::sleep(Duration::from_millis(150));
        let dc = GetDC(window);
        let color = GetPixel(dc, WIDTH / 2 - 1, HEIGHT / 2 + 2);
        ReleaseDC(window, dc);
        assert_eq!(color, READY);
        {
            let mut s = crate::STATUS.lock().unwrap();
            s.busy = true;
            s.ready = false;
            s.recording = false;
        }
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(GetForegroundWindow(), foreground);
        crate::STATUS.lock().unwrap().busy = false;
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(IsWindowVisible(window), 0);
    }
}
