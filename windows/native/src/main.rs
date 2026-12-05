#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod capture_windows;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod history;
#[cfg(windows)]
mod longshot;
#[cfg(windows)]
mod ocr;
#[cfg(windows)]
mod pin;
#[cfg(windows)]
mod rapid;
#[cfg(windows)]
mod recognition_process;
#[cfg(windows)]
mod recording;
#[cfg(windows)]
mod review;
#[cfg(any(windows, test))]
mod pixels;
#[cfg(any(windows, test))]
mod privacy;
#[cfg(any(windows, test))]
mod settings;
#[cfg(any(windows, test))]
mod stitching;
#[cfg(any(windows, test))]
mod table;
#[cfg(windows)]
mod translation;

#[cfg(windows)]
fn main() {
    if let Err(error) = desktop::run() {
        use windows_sys::{w, Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK}};
        let message: Vec<u16> = error.encode_utf16().chain(Some(0)).collect();
        unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), w!("TapSnap"), MB_ICONERROR | MB_OK) };
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("TapSnap Windows requires a Windows desktop.");
    std::process::exit(1);
}
