use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::*,
};

/// Apply the screenshot settings to the app's open windows for the duration of the capture.
pub struct CaptureWindows {
    changed: Vec<(HWND, u32)>,
    include_pins: bool,
    include_app: bool,
}

impl CaptureWindows {
    pub fn prepare() -> Self {
        let config = crate::settings::directory()
            .and_then(|dir| crate::settings::read_json(&dir.join("settings.json")))
            .unwrap_or_default();
        let mut state = Self {
            changed: Vec::new(),
            include_pins: config["IncludePinsInScreenshots"]
                .as_bool()
                .unwrap_or(false),
            include_app: config["AllowSelfCapture"].as_bool().unwrap_or(false),
        };
        unsafe {
            EnumWindows(Some(prepare_window), (&mut state as *mut Self) as isize);
        }
        state
    }
}

unsafe extern "system" fn prepare_window(window: HWND, param: LPARAM) -> i32 {
    let mut pid = 0;
    GetWindowThreadProcessId(window, &mut pid);
    if pid != GetCurrentProcessId() || IsWindowVisible(window) == 0 {
        return 1;
    }
    let state = &mut *(param as *mut CaptureWindows);
    let mut class = [0u16; 100];
    let count = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
    let class = String::from_utf16_lossy(&class[..count.max(0) as usize]);
    let include = if class == "TapSnap.Rust.Pin" {
        state.include_pins
    } else {
        state.include_app
    };
    if include {
        return 1;
    }
    let mut previous = 0;
    if GetWindowDisplayAffinity(window, &mut previous) != 0
        && previous == WDA_NONE
        && SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) != 0
    {
        state.changed.push((window, previous));
    }
    1
}

impl Drop for CaptureWindows {
    fn drop(&mut self) {
        unsafe {
            for (window, previous) in self.changed.drain(..) {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                if pid == GetCurrentProcessId() {
                    SetWindowDisplayAffinity(window, previous);
                }
            }
        }
    }
}
