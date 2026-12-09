use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem,
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString,
        ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Controller2,
        COREWEBVIEW2_COLOR, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    },
    take_pwstr, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::{
    core::{Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HWND as WinHwnd, RECT as WinRect},
        System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{GetClientRect, IsWindow},
};

struct HostEntry {
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    nav_ready: bool,
    pending: Vec<String>,
    on_message: Box<dyn Fn(HWND, &str)>,
}

thread_local! {
    static COM_INIT: Cell<bool> = const { Cell::new(false) };
    static HOSTS: RefCell<HashMap<usize, HostEntry>> = RefCell::new(HashMap::new());
}

fn ensure_sta_com() {
    COM_INIT.with(|done| {
        if !done.get() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            done.set(true);
        }
    });
}

/// Returns `true` when the system Edge WebView2 Runtime is available on this machine.
pub fn is_available() -> bool {
    ensure_sta_com();
    unsafe {
        let mut version = PWSTR::null();
        let ok = GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version).is_ok();
        let text = take_pwstr(version);
        ok && !text.trim().is_empty()
    }
}

fn user_data_folder() -> HSTRING {
    let path = crate::settings::directory()
        .map(|d| d.join("WebView2"))
        .unwrap_or_else(|_| std::env::temp_dir().join("TapSnap-WebView2"));
    let _ = std::fs::create_dir_all(&path);
    HSTRING::from(path.as_os_str())
}

fn backdrop_color() -> COREWEBVIEW2_COLOR {
    if crate::ui_theme::is_dark_mode() {
        COREWEBVIEW2_COLOR {
            A: 255,
            R: 24,
            G: 26,
            B: 32,
        }
    } else {
        COREWEBVIEW2_COLOR {
            A: 255,
            R: 245,
            G: 246,
            B: 250,
        }
    }
}

/// Attaches an embedded Edge WebView2 view filling `hwnd` and loads `html`.
/// Returns `false` if WebView2 Runtime is unavailable or initialization cannot start,
/// allowing callers to gracefully keep/show native Win32 controls as fallback.
pub unsafe fn attach(
    hwnd: HWND,
    html: String,
    on_message: Box<dyn Fn(HWND, &str)>,
) -> bool {
    if hwnd.is_null() || !is_available() {
        return false;
    }
    let key = hwnd as usize;
    HOSTS.with(|map| {
        if let Some(old) = map.borrow_mut().remove(&key) {
            if let Some(ctrl) = old.controller {
                let _ = ctrl.Close();
            }
        }
        map.borrow_mut().insert(
            key,
            HostEntry {
                controller: None,
                webview: None,
                nav_ready: false,
                pending: Vec::new(),
                on_message,
            },
        );
    });

    let data_dir = user_data_folder();
    let html_cell = RefCell::new(Some(html));
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |res, env| {
            res?;
            let Some(env) = env else {
                return Ok(());
            };
            let alive =
                IsWindow(key as HWND) != 0 && HOSTS.with(|map| map.borrow().contains_key(&key));
            if !alive {
                return Ok(());
            }
            let initial_html = html_cell.borrow_mut().take().unwrap_or_default();
            let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |res, ctrl| {
                    res?;
                    let Some(ctrl) = ctrl else {
                        return Ok(());
                    };
                    let still_alive = IsWindow(key as HWND) != 0
                        && HOSTS.with(|map| map.borrow().contains_key(&key));
                    if !still_alive {
                        let _ = ctrl.Close();
                        return Ok(());
                    }
                    if let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
                        let _ = ctrl2.SetDefaultBackgroundColor(backdrop_color());
                    }
                    let mut rc: RECT = mem::zeroed();
                    GetClientRect(key as HWND, &mut rc);
                    let _ = ctrl.SetBounds(WinRect {
                        left: rc.left,
                        top: rc.top,
                        right: rc.right.max(1),
                        bottom: rc.bottom.max(1),
                    });
                    let _ = ctrl.SetIsVisible(true);

                    let Ok(wv) = ctrl.CoreWebView2() else {
                        let _ = ctrl.Close();
                        return Ok(());
                    };
                    if let Ok(settings) = wv.Settings() {
                        let _ = settings.SetAreDevToolsEnabled(false);
                        let _ = settings.SetIsStatusBarEnabled(false);
                        let _ = settings.SetIsZoomControlEnabled(false);
                        let _ = settings.SetAreDefaultScriptDialogsEnabled(false);
                        let _ = settings.SetIsBuiltInErrorPageEnabled(false);
                    }

                    let mut msg_token = Default::default();
                    let msg_handler = WebMessageReceivedEventHandler::create(Box::new(
                        move |_sender, args| {
                            let Some(args) = args else {
                                return Ok(());
                            };
                            let mut raw = PWSTR::null();
                            if args.TryGetWebMessageAsString(&mut raw).is_ok() {
                                let text = take_pwstr(raw);
                                dispatch_message(key, &text);
                            } else {
                                let mut raw_json = PWSTR::null();
                                if args.WebMessageAsJson(&mut raw_json).is_ok() {
                                    let text = take_pwstr(raw_json);
                                    dispatch_message(key, &text);
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = wv.add_WebMessageReceived(&msg_handler, &mut msg_token);

                    let mut nav_token = Default::default();
                    let nav_handler = NavigationCompletedEventHandler::create(Box::new(
                        move |_sender, _args| {
                            flush_pending(key);
                            Ok(())
                        },
                    ));
                    let _ = wv.add_NavigationCompleted(&nav_handler, &mut nav_token);

                    let _ = wv.NavigateToString(&HSTRING::from(&initial_html));

                    HOSTS.with(|map| {
                        if let Some(entry) = map.borrow_mut().get_mut(&key) {
                            entry.controller = Some(ctrl);
                            entry.webview = Some(wv);
                        }
                    });
                    Ok(())
                },
            ));
            let _ = env.CreateCoreWebView2Controller(WinHwnd(key as *mut _), &ctrl_handler);
            Ok(())
        },
    ));

    let hr = CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        PCWSTR(data_dir.as_ptr()),
        None,
        &env_handler,
    );
    if hr.is_err() {
        HOSTS.with(|map| {
            map.borrow_mut().remove(&key);
        });
        return false;
    }
    true
}

fn dispatch_message(key: usize, text: &str) {
    // Borrow briefly to obtain a raw pointer so the callback can re-enter `post_json`/`detach`.
    let callback_ptr: Option<*const dyn Fn(HWND, &str)> = HOSTS.with(|map| {
        map.borrow()
            .get(&key)
            .map(|e| &*e.on_message as *const dyn Fn(HWND, &str))
    });
    if let Some(cb) = callback_ptr {
        unsafe {
            (*cb)(key as HWND, text);
        }
    }
}

fn flush_pending(key: usize) {
    let (wv, queued) = HOSTS.with(|map| {
        let mut borrow = map.borrow_mut();
        let Some(entry) = borrow.get_mut(&key) else {
            return (None, Vec::new());
        };
        entry.nav_ready = true;
        (entry.webview.clone(), mem::take(&mut entry.pending))
    });
    if let Some(wv) = wv {
        for msg in queued {
            unsafe {
                let _ = wv.PostWebMessageAsJson(&HSTRING::from(&msg));
            }
        }
    }
}

/// Sends a JSON payload to the embedded WebView2 page (or queues it until initial navigation completes).
pub unsafe fn post_json(hwnd: HWND, payload: &serde_json::Value) {
    let Ok(serialized) = serde_json::to_string(payload) else {
        return;
    };
    let key = hwnd as usize;
    let ready_wv = HOSTS.with(|map| {
        let mut borrow = map.borrow_mut();
        let Some(entry) = borrow.get_mut(&key) else {
            return None;
        };
        if entry.nav_ready {
            entry.webview.clone()
        } else {
            entry.pending.push(serialized.clone());
            None
        }
    });
    if let Some(wv) = ready_wv {
        let _ = wv.PostWebMessageAsJson(&HSTRING::from(&serialized));
    }
}

pub fn has_host(hwnd: HWND) -> bool {
    HOSTS.with(|map| map.borrow().contains_key(&(hwnd as usize)))
}

pub unsafe fn resize(hwnd: HWND) {
    let key = hwnd as usize;
    let ctrl = HOSTS.with(|map| {
        map.borrow()
            .get(&key)
            .and_then(|entry| entry.controller.clone())
    });
    if let Some(ctrl) = ctrl {
        let mut rc: RECT = mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let _ = ctrl.SetBounds(WinRect {
            left: rc.left,
            top: rc.top,
            right: rc.right.max(1),
            bottom: rc.bottom.max(1),
        });
    }
}

#[allow(dead_code)]
pub unsafe fn focus(hwnd: HWND) {
    let key = hwnd as usize;
    let ctrl = HOSTS.with(|map| {
        map.borrow()
            .get(&key)
            .and_then(|entry| entry.controller.clone())
    });
    if let Some(ctrl) = ctrl {
        let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
}

pub unsafe fn detach(hwnd: HWND) {
    let key = hwnd as usize;
    let removed = HOSTS.with(|map| map.borrow_mut().remove(&key));
    if let Some(entry) = removed {
        if let Some(ctrl) = entry.controller {
            let _ = ctrl.Close();
        }
    }
}

pub fn shutdown() {
    let _ = HOSTS.try_with(|map| {
        if let Ok(mut borrow) = map.try_borrow_mut() {
            for (_, entry) in borrow.drain() {
                if let Some(ctrl) = entry.controller {
                    unsafe {
                        let _ = ctrl.Close();
                    }
                }
            }
        }
    });
}
