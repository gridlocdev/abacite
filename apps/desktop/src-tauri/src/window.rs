//! The app's one window: making it, where it goes, and how it grows with the page (PRD §9.1, §12).

use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Monitor, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::window_state::{Rect, SavedWindow, outer_width, parse_saved_window, place_window, resized};
use crate::{Desktop, electron_import, files, lock, open_link};

const LABEL: &str = "main";
/// The compact Basic window, and the smallest it may be (PRD §9.1).
const DEFAULT_SIZE: (f64, f64) = (400.0, 620.0);
const MIN_SIZE: (f64, f64) = (300.0, 460.0);
/// One step of Zoom In and Zoom Out, and how far they go.
pub const ZOOM_STEP: f64 = 1.2;
const ZOOM_RANGE: (f64, f64) = (0.5, 3.0);
/// How long the window has to stay put before its place is saved.
const SETTLE: Duration = Duration::from_millis(500);

/// A window that is never shown draws no frames, so a check's page gets them from a timer.
const HEADLESS_FRAMES: &str =
    "globalThis.requestAnimationFrame = (fn) => setTimeout(() => fn(performance.now()), 16);
globalThis.cancelAnimationFrame = clearTimeout;";

/// Where the window is, kept in `window-state.json`.
pub struct WindowMemory {
    file: PathBuf,
    /// The place last known, with the size it has when not maximized.
    last: Mutex<Option<SavedWindow>>,
    zoom: Mutex<f64>,
    full_screen: AtomicBool,
    /// Wakes the thread that saves once the window settles.
    moved: Mutex<Option<Sender<()>>>,
    keep: bool,
}

impl WindowMemory {
    /// A headless run opens at the default size and remembers nothing.
    pub fn load(file: PathBuf, headless: bool) -> Self {
        let last = files::read_json(&file).filter(|_| !headless).and_then(parse_saved_window);
        let zoom = last.map_or(1.0, |w| w.zoom).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        Self {
            file,
            last: Mutex::new(last),
            zoom: Mutex::new(zoom),
            full_screen: AtomicBool::new(false),
            moved: Mutex::default(),
            keep: !headless,
        }
    }
}

pub fn main(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

fn work_area(monitor: &Monitor) -> Rect {
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let position = area.position.to_logical::<f64>(scale);
    let size = area.size.to_logical::<f64>(scale);
    Rect { x: position.x, y: position.y, width: size.width, height: size.height }
}

/// The window's outer bounds, in logical pixels.
pub fn bounds(window: &WebviewWindow) -> tauri::Result<Rect> {
    let scale = window.scale_factor()?;
    let position = window.outer_position()?.to_logical::<f64>(scale);
    let size = window.outer_size()?.to_logical::<f64>(scale);
    Ok(Rect { x: position.x, y: position.y, width: size.width, height: size.height })
}

/// The window's outer size less its content's.
fn frame(window: &WebviewWindow) -> tauri::Result<LogicalSize<f64>> {
    let scale = window.scale_factor()?;
    let (outer, inner) = (window.outer_size()?, window.inner_size()?);
    Ok(LogicalSize::new(
        f64::from(outer.width.saturating_sub(inner.width)) / scale,
        f64::from(outer.height.saturating_sub(inner.height)) / scale,
    ))
}

/// How far down the middle of the close button is, for the checks.
#[cfg(all(debug_assertions, target_os = "macos"))]
pub fn lights_middle(window: &WebviewWindow) -> tauri::Result<Option<f64>> {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    let (sender, middle) = channel();
    let target = window.clone();
    window.run_on_main_thread(move || {
        // SAFETY: Tauri's window is an NSWindow that lives as long as `target`, and this is the main thread.
        let found = target.ns_window().ok().and_then(|pointer| unsafe {
            let native = &*pointer.cast::<NSWindow>();
            let button = native.standardWindowButton(NSWindowButton::CloseButton)?;
            let place = button.convertRect_toView(button.bounds(), None);
            Some(native.frame().size.height - place.origin.y - place.size.height / 2.0)
        });
        let _ = sender.send(found);
    })?;
    Ok(middle.recv().ok().flatten())
}

fn set_bounds(window: &WebviewWindow, to: Rect) -> tauri::Result<()> {
    let frame = frame(window)?;
    window.set_size(LogicalSize::new(to.width - frame.width, to.height - frame.height))?;
    window.set_position(LogicalPosition::new(to.x, to.y))
}

/// Grows or shrinks the window to `to`, in one smooth step.
#[cfg(target_os = "macos")]
fn animate_bounds(window: &WebviewWindow, from: Rect, to: Rect) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(pointer) = target.ns_window() else { return };
        // SAFETY: Tauri's window is an NSWindow that lives as long as `target`, and this is the main thread.
        let native = unsafe { &*pointer.cast::<objc2_app_kit::NSWindow>() };
        let mut frame = native.frame();
        // AppKit measures up from the bottom of the screen; only the sides move here.
        frame.origin.x += to.x - from.x;
        frame.size.width += to.width - from.width;
        let visible = native.isVisible();
        native.setFrame_display_animate(frame, true, visible);
    })
}

#[cfg(not(target_os = "macos"))]
fn animate_bounds(window: &WebviewWindow, _from: Rect, to: Rect) -> tauri::Result<()> {
    set_bounds(window, to)
}

/// Where the window opens: where it was, or near the top of the screen the pointer is on.
fn opening_place(app: &AppHandle, saved: Option<Rect>) -> tauri::Result<Rect> {
    let pointer = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten());
    let screen = match pointer {
        Some(monitor) => Some(monitor),
        None => app.primary_monitor()?,
    };
    let area =
        screen.map_or(Rect { x: 0.0, y: 0.0, width: 1280.0, height: 800.0 }, |monitor| work_area(&monitor));
    let fallback = Rect {
        x: area.x + ((area.width - DEFAULT_SIZE.0) / 2.0).round(),
        y: area.y + ((area.height - DEFAULT_SIZE.1) / 3.0).round(),
        width: DEFAULT_SIZE.0.min(area.width),
        height: DEFAULT_SIZE.1.min(area.height),
    };
    let areas: Vec<Rect> = app.available_monitors()?.iter().map(work_area).collect();
    Ok(place_window(saved, &areas, fallback, MIN_SIZE))
}

/// The page's own address: `tauri://localhost` on macOS and Linux, `http://tauri.localhost` on Windows.
fn is_own_page(url: &tauri::Url) -> bool {
    url.scheme() == "tauri" || (cfg!(windows) && url.host_str() == Some("tauri.localhost"))
}

/// Text fields underline misspelled words and change nothing by themselves, as in a browser. The web view would
/// otherwise follow the system's keyboard settings: no underlines, but straight quotes and words changed while typing.
/// These are defaults for this run, so a choice made in the Edit or right-click menu still wins.
#[cfg(target_os = "macos")]
fn spell_as_a_browser_does() {
    use objc2_foundation::{NSDictionary, NSNumber, NSString, NSUserDefaults, ns_string};

    let on = [ns_string!("WebContinuousSpellCheckingEnabled")];
    let off = [
        ns_string!("WebAutomaticSpellingCorrectionEnabled"),
        ns_string!("WebAutomaticQuoteSubstitutionEnabled"),
        ns_string!("WebAutomaticDashSubstitutionEnabled"),
        ns_string!("WebAutomaticTextReplacementEnabled"),
    ];
    let names: Vec<&NSString> = on.iter().chain(&off).copied().collect();
    let values: Vec<_> = names.iter().map(|name| NSNumber::new_bool(on.contains(name))).collect();
    let defaults = NSDictionary::from_retained_objects(&names, &values);
    // SAFETY: every value is a number, which a defaults domain may hold.
    unsafe {
        let _: () = objc2::msg_send![&*NSUserDefaults::standardUserDefaults(), registerDefaults: &*defaults];
    }
}

/// Makes the window. It stays hidden until the page has loaded, so nobody sees it empty.
pub fn create(app: &AppHandle, imported: &BTreeMap<String, String>) -> tauri::Result<WebviewWindow> {
    #[cfg(target_os = "macos")]
    spell_as_a_browser_does();
    let desktop = app.state::<Desktop>();
    let headless = desktop.headless;
    let saved = *lock(&desktop.window.last);
    let place = opening_place(app, saved.map(|w| w.rect()))?;
    // On macOS the window has no title bar: the page's top row holds the traffic lights, and the window is
    // translucent behind the page (the page's `ab-unified` rules). Other systems keep their own frame.
    let chrome = if cfg!(target_os = "macos") { "unified" } else { "native" };
    let host =
        json!({ "version": app.package_info().version.to_string(), "chrome": chrome, "imported": imported });
    let links = app.clone();

    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Abacite")
        .position(place.x, place.y)
        .inner_size(place.width, place.height)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .visible(false)
        .initialization_script(include_str!("bridge.js").replace("__HOST__", &host.to_string()))
        .initialization_script(if headless { HEADLESS_FRAMES } else { "" })
        // Every page in the window is the app's own.
        .on_navigation(is_own_page)
        .on_new_window(move |url, _| {
            open_link(&links, &url);
            NewWindowResponse::Deny
        })
        .on_page_load(move |window, load| {
            if load.event() == PageLoadEvent::Finished {
                on_loaded(&window, saved.is_some_and(|w| w.maximized));
            }
        });
    if headless {
        builder = builder.focused(false);
    }
    if desktop.data.overridden {
        builder = check_storage(builder, &desktop.data.folder);
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        let material = EffectsBuilder::new().effect(Effect::UnderWindowBackground);
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            // Puts the lights' centre on the middle of the page's 44 px top row (`e2e/desktop.spec.ts` measures it).
            .traffic_light_position(LogicalPosition::new(16.0, 24.0))
            .transparent(true)
            .effects(material.state(EffectState::FollowsWindowActiveState).build())
            .accept_first_mouse(false);
    }
    let window = builder.build()?;
    // Saved sizes include the frame, which the builder adds on Windows and Linux.
    if cfg!(not(target_os = "macos")) {
        set_bounds(&window, place)?;
    }
    let zoom = *lock(&desktop.window.zoom);
    if zoom != 1.0 {
        window.set_zoom(zoom)?;
    }
    save_when_settled(&window, &desktop.window);
    Ok(window)
}

type Builder<'a> = WebviewWindowBuilder<'a, tauri::Wry, AppHandle>;

/// The page's storage for a check's own profile, apart from the owner's: named for the profile's folder, or
/// gone when the run ends if the run made its own.
#[cfg(target_os = "macos")]
fn check_storage<'a>(builder: Builder<'a>, folder: &std::path::Path) -> Builder<'a> {
    use sha2::{Digest, Sha256};
    if std::env::var_os("ABACITE_USER_DATA").is_none() {
        return builder.incognito(true);
    }
    let hash = Sha256::digest(folder.to_string_lossy().as_bytes());
    builder.profile_identifier(std::array::from_fn(|i| hash[i]))
}

#[cfg(not(target_os = "macos"))]
fn check_storage<'a>(builder: Builder<'a>, folder: &std::path::Path) -> Builder<'a> {
    builder.data_directory(folder.join("WebView"))
}

/// Loads the page again after its process ended. On a very busy Mac the process may not even start: a plain reload does
/// nothing then, since no page was loaded yet, and the window, which waits for the page, would never show.
#[cfg(target_os = "macos")]
pub fn load_again(webview: &tauri::Webview) {
    let webview = webview.clone();
    std::thread::spawn(move || {
        // Not at once, so a process that keeps ending doesn't keep the Mac busy.
        std::thread::sleep(Duration::from_millis(500));
        let page = tauri::Url::parse("tauri://localhost").expect("a fixed address");
        if let Err(e) = webview.navigate(page) {
            eprintln!("Could not load the page again: {e}");
        }
    });
}

/// The page has loaded, and has any old settings with it.
fn on_loaded(window: &WebviewWindow, maximized: bool) {
    let desktop = window.state::<Desktop>();
    electron_import::finish(&desktop.data.folder);
    #[cfg(debug_assertions)]
    if desktop.headless {
        crate::checks::listen(window.app_handle());
    }
    if desktop.headless || window.is_visible().unwrap_or(false) {
        return;
    }
    if maximized {
        let _ = window.maximize();
    }
    if let Err(e) = window.show().and_then(|()| window.set_focus()) {
        eprintln!("Could not show the window: {e}");
    }
}

/// Notes where the window is now. Maximized, minimized and full screen keep the size it goes back to.
fn look(window: &WebviewWindow, memory: &WindowMemory) -> tauri::Result<()> {
    if window.is_minimized()? || window.is_fullscreen()? {
        return Ok(());
    }
    let (now, maximized, zoom) = (bounds(window)?, window.is_maximized()?, *lock(&memory.zoom));
    let mut last = lock(&memory.last);
    let Rect { x, y, width, height } = match *last {
        Some(before) if maximized => before.rect(),
        _ => now,
    };
    *last = Some(SavedWindow { x, y, width, height, maximized, zoom });
    Ok(())
}

/// Saves where the window is, before returning.
pub fn remember(window: &WebviewWindow, memory: &WindowMemory) {
    if !memory.keep {
        return;
    }
    let saved = look(window, memory).map_err(|e| e.to_string()).and_then(|()| {
        let last = *lock(&memory.last);
        last.map_or(Ok(()), |w| files::write_json(&memory.file, &w).map_err(|e| e.to_string()))
    });
    if let Err(e) = saved {
        eprintln!("Could not remember the window position: {e}");
    }
}

/// The window moved or changed size: its place is saved once it stays put.
pub fn note(_window: &WebviewWindow, memory: &WindowMemory) {
    if let Some(moved) = &*lock(&memory.moved) {
        let _ = moved.send(());
    }
}

fn save_when_settled(window: &WebviewWindow, memory: &WindowMemory) {
    if !memory.keep {
        return;
    }
    let (sender, moved) = channel();
    *lock(&memory.moved) = Some(sender);
    let app = window.app_handle().clone();
    std::thread::spawn(move || {
        while moved.recv().is_ok() {
            loop {
                match moved.recv_timeout(SETTLE) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            if let Some(window) = main(&app) {
                remember(&window, &app.state::<Desktop>().window);
            }
        }
    });
}

/// Whether the window just went in or out of full screen, and which.
pub fn full_screen_changed(window: &WebviewWindow, memory: &WindowMemory) -> Option<bool> {
    let now = window.is_fullscreen().ok()?;
    (memory.full_screen.swap(now, Ordering::SeqCst) != now).then_some(now)
}

/// Resizes the window when the page's layout goes from `from` to `to` CSS pixels wide: showing the session or the
/// Scientific keypad adds its width, and hiding it takes the width away again.
pub fn fit(window: &WebviewWindow, memory: &WindowMemory, from: f64, to: f64) -> tauri::Result<()> {
    if from == to || window.is_maximized()? || window.is_fullscreen()? {
        return Ok(());
    }
    let now = bounds(window)?;
    let Some(monitor) = window.current_monitor()?.or(window.primary_monitor()?) else { return Ok(()) };
    let zoom = *lock(&memory.zoom);
    let change = (to - from).signum() * outer_width((to - from).abs(), zoom, 0.0);
    let at_least = outer_width(to, zoom, frame(window)?.width);
    match resized(now, change, at_least, work_area(&monitor), MIN_SIZE.0) {
        Some(next) => animate_bounds(window, now, next),
        None => Ok(()),
    }
}

pub fn zoom(window: &WebviewWindow, memory: &WindowMemory, change: impl Fn(f64) -> f64) -> tauri::Result<()> {
    let next = {
        let mut zoom = lock(&memory.zoom);
        *zoom = change(*zoom).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        *zoom
    };
    window.set_zoom(next)?;
    note(window, memory);
    Ok(())
}

pub fn toggle_maximized(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_maximized()? { window.unmaximize() } else { window.maximize() }
}

/// Handles what is waiting for the main thread, for at most `time`.
#[cfg(target_os = "macos")]
pub fn run_events(time: Duration) {
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop};
    let until = NSDate::dateWithTimeIntervalSinceNow(time.as_secs_f64());
    // SAFETY: the mode is a constant of the system's.
    NSRunLoop::mainRunLoop().runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &until);
}

#[cfg(all(test, target_os = "macos"))]
mod typing_tests {
    use super::*;
    use objc2_foundation::{NSUserDefaults, ns_string};

    #[test]
    fn nothing_typed_is_changed_by_the_system() {
        spell_as_a_browser_does();
        let defaults = NSUserDefaults::standardUserDefaults();
        assert!(defaults.boolForKey(ns_string!("WebContinuousSpellCheckingEnabled")));
        // Registered, not merely absent: without a value the web view follows the system's keyboard settings.
        for name in [
            ns_string!("WebAutomaticSpellingCorrectionEnabled"),
            ns_string!("WebAutomaticQuoteSubstitutionEnabled"),
            ns_string!("WebAutomaticDashSubstitutionEnabled"),
            ns_string!("WebAutomaticTextReplacementEnabled"),
        ] {
            assert!(defaults.objectForKey(name).is_some(), "{name} has no value");
            assert!(!defaults.boolForKey(name), "{name} is on");
        }
    }
}
