//! How automated checks drive a headless run (debug builds only): each line on stdin is a request,
//! `{"id":1,"op":"eval","arg":"1+1"}`, and each line on stdout its answer, `{"id":1,"value":2}`.

use serde_json::{Value, json};
use std::io::{BufRead, Write, stdin, stdout};
use std::sync::Once;
use std::time::Duration;
use tauri::{AppHandle, Manager};

use crate::{Desktop, lock, run_menu_item, window};

fn answer(id: &Value, result: Result<Value, String>) {
    let line = match result {
        Ok(value) => json!({ "id": id, "value": value }),
        Err(error) => json!({ "id": id, "error": error }),
    };
    let mut out = stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Reads requests until stdin closes, which ends the run, so a check that dies leaves no app behind. Called when the
/// page has loaded: the web view drops the answers to scripts it is sent before that.
pub fn listen(app: &AppHandle) {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| spawn_listener(app.clone()));
}

fn spawn_listener(app: AppHandle) {
    std::thread::spawn(move || {
        for line in stdin().lock().lines().map_while(Result::ok) {
            let request: Value = serde_json::from_str(&line).unwrap_or_default();
            let id = request["id"].clone();
            let arg = request["arg"].as_str().unwrap_or_default().to_string();
            match request["op"].as_str() {
                Some("eval") => evaluate(&app, id, &arg),
                #[cfg(target_os = "macos")]
                Some("snapshot") => snapshot(&app, id, arg.into()),
                #[cfg(target_os = "macos")]
                Some("mouse") => mouse(&app, id, &arg),
                Some(op) => answer(&id, native(&app, op, &arg)),
                None => answer(&id, Err("No op.".into())),
            }
        }
        app.exit(0);
    });
}

fn evaluate(app: &AppHandle, id: Value, script: &str) {
    let Some(window) = window::main(app) else { return answer(&id, Err("No window.".into())) };
    let reply_id = id.clone();
    let sent = window.eval_with_callback(script, move |json| {
        answer(&reply_id, Ok(serde_json::from_str(&json).unwrap_or_default()));
    });
    if let Err(e) = sent {
        answer(&id, Err(e.to_string()));
    }
}

fn native(app: &AppHandle, op: &str, arg: &str) -> Result<Value, String> {
    let window = window::main(app).ok_or("No window.")?;
    let desktop = app.state::<Desktop>();
    let failed = |e: tauri::Error| e.to_string();
    match op {
        "window" => {
            let b = window::bounds(&window).map_err(failed)?;
            #[cfg(target_os = "macos")]
            let lights = window::lights_middle(&window).map_err(failed)?;
            #[cfg(not(target_os = "macos"))]
            let lights = None::<f64>;
            Ok(json!({
                "lights": lights,
                "visible": window.is_visible().map_err(failed)?,
                "x": b.x, "y": b.y, "width": b.width, "height": b.height,
            }))
        }
        "log" => Ok(json!(*lock(&desktop.log))),
        "checked" => Ok(json!(check_item(app, arg)?.is_checked().map_err(failed)?)),
        // As a click does: the system flips the tick, then the app hears about it.
        "click" => {
            if let Ok(item) = check_item(app, arg) {
                item.set_checked(!item.is_checked().map_err(failed)?).map_err(failed)?;
            }
            run_menu_item(app, arg);
            Ok(Value::Null)
        }
        "close" => {
            window.close().map_err(failed)?;
            std::thread::sleep(Duration::from_millis(1));
            Ok(Value::Null)
        }
        // Quit from the Dock: the app ends without its window closing first. The system asks from its own run loop,
        // not from inside one of the app's event handlers, so this does too.
        #[cfg(target_os = "macos")]
        "terminate" => app
            .run_on_main_thread(|| {
                let main = objc2::MainThreadMarker::new().expect("the main thread");
                let shared = objc2_app_kit::NSApplication::sharedApplication(main);
                // SAFETY: `terminate:` takes one object, which may be nil.
                unsafe {
                    let _: () = objc2::msg_send![
                        &*shared,
                        performSelector: objc2::sel!(terminate:),
                        withObject: None::<&objc2::runtime::AnyObject>,
                        afterDelay: 0.0f64,
                    ];
                }
            })
            .map(|()| Value::Null)
            .map_err(failed),
        #[cfg(target_os = "macos")]
        "crash" => window.with_webview(end_page).map(|()| Value::Null).map_err(failed),
        _ => Err(format!("Unknown op {op}.")),
    }
}

/// Ends the page's process, as the system may on a busy Mac.
#[cfg(target_os = "macos")]
pub fn end_page(webview: tauri::webview::PlatformWebview) {
    // SAFETY: Tauri hands over its WKWebView on the main thread, and the process is this view's own.
    let pid: i32 = unsafe {
        let view = &*webview.inner().cast::<objc2_web_kit::WKWebView>();
        objc2::msg_send![view, _webProcessIdentifier]
    };
    // 0 and below would reach other processes.
    if pid > 1 {
        let _ = std::process::Command::new("/bin/kill").args(["-9", &pid.to_string()]).status();
    }
}

fn check_item(app: &AppHandle, id: &str) -> Result<tauri::menu::CheckMenuItem<tauri::Wry>, String> {
    let menu = app.menu().ok_or("No menu.")?;
    let menus = menu.items().map_err(|e| e.to_string())?;
    let found = menus.iter().filter_map(|m| m.as_submenu()).find_map(|m| m.get(id));
    found.and_then(|i| i.as_check_menuitem().cloned()).ok_or_else(|| format!("No checkbox {id}."))
}

/// Clicks the page at "x,y" as the mouse does. A script's click isn't a user's, so it can't open a link.
#[cfg(target_os = "macos")]
fn mouse(app: &AppHandle, id: Value, arg: &str) {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSResponder};
    use objc2_foundation::NSPoint;
    let place = arg.split_once(',').and_then(|(x, y)| Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?)));
    let (Some(window), Some((x, y))) = (window::main(app), place) else {
        return answer(&id, Err("No window or place.".into()));
    };
    let reply_id = id.clone();
    let asked = window.with_webview(move |webview| {
        // SAFETY: Tauri hands over its WKWebView on the main thread, inside its window.
        let view = unsafe { &*webview.inner().cast::<objc2_web_kit::WKWebView>() };
        let at = view.convertPoint_toView(NSPoint::new(x, y), None);
        let number = view.window().map_or(0, |w| w.windowNumber());
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, at, NSEventModifierFlags::empty(), 0.0, number, None, 0, 1, 1.0,
            );
            let Some(event) = event else { return answer(&reply_id, Err("No event.".into())) };
            let responder: &NSResponder = view;
            if kind == NSEventType::LeftMouseDown { responder.mouseDown(&event) } else { responder.mouseUp(&event) }
        }
        answer(&reply_id, Ok(Value::Null));
    });
    if let Err(e) = asked {
        answer(&id, Err(e.to_string()));
    }
}

/// Saves a PNG of the page, which the web view can draw without the window being on the screen.
#[cfg(target_os = "macos")]
fn snapshot(app: &AppHandle, id: Value, file: std::path::PathBuf) {
    use block2::RcBlock;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    let Some(window) = window::main(app) else { return answer(&id, Err("No window.".into())) };
    let reply_id = id.clone();
    let asked = window.with_webview(move |webview| {
        let done = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            // SAFETY: WebKit passes an image or null, valid during this call, on the main thread.
            let png = unsafe { image.as_ref() }
                .and_then(|image| image.TIFFRepresentation())
                .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
                .and_then(|rep| unsafe {
                    rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
                });
            let saved = png.ok_or("No picture.".to_string()).and_then(|png| {
                std::fs::write(&file, png.to_vec()).map(|()| Value::Null).map_err(|e| e.to_string())
            });
            answer(&reply_id, saved);
        });
        // SAFETY: Tauri hands over its WKWebView on the main thread.
        unsafe {
            let view = &*webview.inner().cast::<objc2_web_kit::WKWebView>();
            view.takeSnapshotWithConfiguration_completionHandler(None, &done);
        }
    });
    if let Err(e) = asked {
        answer(&id, Err(e.to_string()));
    }
}
