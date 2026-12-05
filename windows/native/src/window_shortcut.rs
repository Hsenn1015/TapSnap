use std::{cell::RefCell, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Default)]
struct DoubleTap {
    down: bool,
    interrupted: bool,
    last: Option<u32>,
}
impl DoubleTap {
    fn event(&mut self, same_modifier: bool, down: bool, time: u32) -> bool {
        if !same_modifier {
            if down {
                self.interrupted = true;
                self.last = None;
            }
            return false;
        }
        if down {
            if !self.down {
                self.down = true;
                self.interrupted = false;
            }
            return false;
        }
        if !std::mem::take(&mut self.down) || self.interrupted {
            return false;
        }
        if self
            .last
            .take()
            .is_some_and(|prev| time.wrapping_sub(prev) <= 400)
        {
            return true;
        }
        self.last = Some(time);
        false
    }
}

struct Binding {
    hook: HHOOK,
    tray: HWND,
    keys: [u16; 3],
    state: DoubleTap,
}
impl Drop for Binding {
    fn drop(&mut self) {
        unsafe {
            UnhookWindowsHookEx(self.hook);
        }
    }
}
thread_local! { static BINDING:RefCell<Option<Binding>>=const{RefCell::new(None)}; }

pub(super) unsafe fn change(tray: HWND, name: &str) -> Result<(), String> {
    let keys = match name {
        "DoubleCtrl" => [VK_CONTROL, VK_LCONTROL, VK_RCONTROL],
        "DoubleShift" => [VK_SHIFT, VK_LSHIFT, VK_RSHIFT],
        "DoubleAlt" => [VK_MENU, VK_LMENU, VK_RMENU],
        _ => {
            clear();
            return Ok(());
        }
    };
    let hook = SetWindowsHookExW(
        WH_KEYBOARD_LL,
        Some(event),
        GetModuleHandleW(ptr::null()),
        0,
    );
    if hook.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    BINDING.with(|b| {
        b.replace(Some(Binding {
            hook,
            tray,
            keys,
            state: DoubleTap::default(),
        }))
    });
    Ok(())
}

pub(super) fn clear() {
    BINDING.with(|b| b.borrow_mut().take());
}

unsafe extern "system" fn event(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && l != 0 {
        let input = &*(l as *const KBDLLHOOKSTRUCT);
        if input.flags & LLKHF_INJECTED == 0 {
            let down = matches!(w as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            BINDING.with(|b| {
                if let Some(binding) = b.borrow_mut().as_mut() {
                    let selected = binding.keys.contains(&(input.vkCode as u16));
                    if binding.state.event(selected, down, input.time) {
                        PostMessageW(binding.tray, WM_HOTKEY, 10, 0);
                    }
                }
            });
        }
    }
    CallNextHookEx(ptr::null_mut(), code, w, l)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn double_modifier_ignores_chords_repeats_and_slow_taps() {
        let mut s = DoubleTap::default();
        assert!(!s.event(true, true, 90));
        assert!(!s.event(true, true, 98));
        assert!(!s.event(true, false, 100));
        assert!(!s.event(true, true, 160));
        assert!(s.event(true, false, 200));
        s.event(true, true, 400);
        s.event(false, true, 435);
        assert!(!s.event(true, false, 445));
        s.event(true, true, 500);
        assert!(!s.event(true, false, 505));
        s.event(true, true, 1000);
        assert!(!s.event(true, false, 1010));
    }
}
