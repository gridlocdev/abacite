//! Abacite desktop (PRD §12): one window running the web build. The page reaches this side only through
//! `abaciteNative` (bridge.js), which calls the commands below.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(debug_assertions)]
mod checks;
mod electron_import;
mod files;
mod menu;
mod paths;
mod session_folder;
#[cfg(test)]
mod testing;
mod updates;
mod window;
mod window_state;

use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use paths::DataFolder;
use session_folder::SessionFolder;
use updates::Release;

/// How long closing waits for the page to keep its unsaved work.
const CLOSE_WAIT: Duration = Duration::from_millis(1500);
/// How long WebKit may take to put the page's last `localStorage` writes on disk (it gathers them for half a second).
/// They are lost if the app ends first: a setting changed just before, or the copy of unsaved work.
const STORAGE_WAIT: Duration = Duration::from_millis(1000);
/// The widest layout the page may ask the window to fit.
const MAX_FIT: f64 = 2000.0;

/// Native UI a headless run would have shown, for the checks to read instead.
#[derive(Default, Serialize)]
pub struct HeadlessLog {
    /// Links that would have opened in the browser.
    pub opened_links: Vec<String>,
    /// Dialogs that would have been shown; each is answered with Cancel.
    pub dialogs: Vec<String>,
}

pub struct Desktop {
    pub headless: bool,
    data: DataFolder,
    /// The session folder in use, once the page has one (PRD §8.2).
    folder: Mutex<Option<Arc<SessionFolder>>>,
    pub log: Mutex<HeadlessLog>,
    pub window: window::WindowMemory,
    closing: AtomicBool,
}

/// A lock that another thread's panic doesn't poison for good.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desktop {
    fn file(&self, name: &str) -> PathBuf {
        self.data.folder.join(name)
    }

    fn parent(&self, app: &AppHandle) -> Result<paths::DefaultParent, String> {
        let home = app.path().home_dir().map_err(|e| e.to_string())?;
        let documents = app.path().document_dir().unwrap_or_else(|_| home.join("Documents"));
        let mac = cfg!(target_os = "macos");
        Ok(paths::default_parent(mac, &home, &documents, &self.data, |p| p.exists()))
    }

    /// Makes `dir` the session folder and remembers it.
    fn use_folder(&self, dir: PathBuf) -> Result<String, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = dir.to_string_lossy().into_owned();
        files::write_json(&self.file("folder.json"), &json!({ "folder": name }))
            .map_err(|e| e.to_string())?;
        *lock(&self.folder) = Some(Arc::new(SessionFolder::new(dir)));
        Ok(name)
    }
}

/// Runs JavaScript in the page. It only fails when the window is going away.
fn tell_page(window: &WebviewWindow, script: String) {
    if let Err(e) = window.eval(script) {
        eprintln!("Could not reach the page: {e}");
    }
}

#[tauri::command(async)]
fn folder_info(app: AppHandle, desktop: State<Desktop>) -> Result<Value, String> {
    let saved = files::read_json(&desktop.file("folder.json"))
        .and_then(|v| v["folder"].as_str().map(PathBuf::from))
        .filter(|folder| folder.is_absolute());
    // A drive may be unplugged.
    let missing = saved.as_ref().is_some_and(|folder| !folder.is_dir());
    *lock(&desktop.folder) = saved.clone().filter(|_| !missing).map(|f| Arc::new(SessionFolder::new(f)));
    let parent = desktop.parent(&app)?;
    Ok(json!({
        "folder": saved,
        "missing": missing,
        "defaultFolder": parent.folder.join("Abacite"),
        "defaultLabel": format!("{}/Abacite", parent.label),
    }))
}

#[tauri::command(async)]
fn use_default_folder(app: AppHandle, desktop: State<Desktop>) -> Result<String, String> {
    desktop.use_folder(desktop.parent(&app)?.folder.join("Abacite"))
}

#[tauri::command(async)]
fn choose_folder(window: WebviewWindow, desktop: State<Desktop>) -> Result<Option<String>, String> {
    if desktop.headless {
        lock(&desktop.log).dialogs.push("Choose Session Folder".into());
        return Ok(None);
    }
    let dialog = window.dialog().file().set_parent(&window).set_title("Choose Session Folder");
    match dialog.set_can_create_directories(true).blocking_pick_folder() {
        None => Ok(None),
        Some(picked) => desktop.use_folder(picked.into_path().map_err(|e| e.to_string())?).map(Some),
    }
}

/// One call in the session folder: `list`, `read`, `write` or `move`.
#[tauri::command(async)]
fn folder(desktop: State<Desktop>, op: String, args: Vec<Value>) -> Value {
    let folder = lock(&desktop.folder).clone();
    session_folder::folder_call(folder.as_deref(), &op, &args)
}

/// Asks where to save a copy of the session and writes it; false when the user cancels.
#[tauri::command(async)]
fn export_session(
    window: WebviewWindow,
    desktop: State<Desktop>,
    name: String,
    text: String,
) -> Result<bool, String> {
    if desktop.headless {
        lock(&desktop.log).dialogs.push("Export Session".into());
        return Ok(false);
    }
    let dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Export Session")
        .set_directory(desktop.parent(window.app_handle())?.folder)
        .set_file_name(format!("{name}.txt"))
        .add_filter("Text", &["txt"]);
    let Some(picked) = dialog.blocking_save_file() else { return Ok(false) };
    let file = picked.into_path().map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A newer release, or null (PRD §12). A headless run never goes online: it reports the release in
/// ABACITE_TEST_RELEASE (GitHub's JSON), if any, so the checks can see the notice.
#[tauri::command(async)]
fn latest_release(app: AppHandle, desktop: State<Desktop>) -> Option<Release> {
    let current = app.package_info().version.to_string();
    if desktop.headless {
        let raw = std::env::var("ABACITE_TEST_RELEASE").ok()?;
        let release = updates::parse_release(&serde_json::from_str(&raw).ok()?)?;
        return updates::is_newer(&release.version, &current).then_some(release);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    updates::check_for_update(&desktop.file("updates.json"), &current, now, updates::fetch_latest_release)
        // Offline, or GitHub is down: the app works the same, and tomorrow's start asks again.
        .unwrap_or_else(|e| {
            eprintln!("Could not check for updates: {e}");
            None
        })
}

#[tauri::command]
fn set_menu(app: AppHandle, items: Vec<Value>) -> Result<(), String> {
    show_menu(&app, menu::page_items(&items)).map_err(|e| e.to_string())
}

fn show_menu(app: &AppHandle, page: Vec<menu::Item>) -> tauri::Result<()> {
    let menus = menu::with_standard_menus(page, cfg!(target_os = "macos"), cfg!(debug_assertions));
    // A bad accelerator, say, leaves the menu bar there is.
    app.set_menu(menu::build(app, &menus)?)?;
    Ok(())
}

/// Resizes the window when the page's layout goes from `from` to `to` CSS pixels wide (PRD §9.1).
#[tauri::command]
fn resize_window(window: WebviewWindow, desktop: State<Desktop>, from: f64, to: f64) -> Result<(), String> {
    let fits = |w: f64| (0.0..=MAX_FIT).contains(&w);
    if !fits(from) || !fits(to) {
        return Err("That width can't be right.".into());
    }
    window::fit(&window, &desktop.window, from.round(), to.round()).map_err(|e| e.to_string())
}

#[tauri::command]
fn drag_window(window: WebviewWindow, desktop: State<Desktop>) -> Result<(), String> {
    if desktop.headless { Ok(()) } else { window.start_dragging().map_err(|e| e.to_string()) }
}

#[tauri::command]
fn title_bar_double_click(window: WebviewWindow) -> Result<(), String> {
    window::toggle_maximized(&window).map_err(|e| e.to_string())
}

/// A menu item was chosen: the app's own, or a command for the page.
pub fn run_menu_item(app: &AppHandle, id: &str) {
    let Some(window) = window::main(app) else { return };
    let desktop = app.state::<Desktop>();
    let done = match id {
        menu::QUIT => window.close(),
        menu::ZOOM_RESET => window::zoom(&window, &desktop.window, |_| 1.0),
        menu::ZOOM_IN => window::zoom(&window, &desktop.window, |z| z * window::ZOOM_STEP),
        menu::ZOOM_OUT => window::zoom(&window, &desktop.window, |z| z / window::ZOOM_STEP),
        menu::FULL_SCREEN => window.is_fullscreen().and_then(|on| window.set_fullscreen(!on)),
        menu::MAXIMIZE => window::toggle_maximized(&window),
        menu::UNDO => window.eval("document.execCommand('undo')"),
        menu::REDO => window.eval("document.execCommand('redo')"),
        #[cfg(debug_assertions)]
        menu::DEV_TOOLS => {
            if window.is_devtools_open() {
                window.close_devtools();
            } else {
                window.open_devtools();
            }
            Ok(())
        }
        id => window.eval(format!("__abaciteHost.command({})", json!(id))),
    };
    if let Err(e) = done {
        eprintln!("{id} failed: {e}");
    }
}

/// Opens a link from the page in the browser or the mail app; anything else is refused.
fn open_link(app: &AppHandle, url: &tauri::Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return;
    }
    let desktop = app.state::<Desktop>();
    if desktop.headless {
        lock(&desktop.log).opened_links.push(url.to_string());
    } else if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
        eprintln!("Could not open {url}: {e}");
    }
}

/// The page keeps its unsaved work, a write under way finishes, and then the window goes, which quits the app.
fn close(window: &WebviewWindow) {
    let desktop = window.state::<Desktop>();
    window::remember(window, &desktop.window);
    let finish = {
        let window = window.clone();
        move || {
            let folder = lock(&window.state::<Desktop>().folder).clone();
            if let Some(folder) = folder {
                folder.finish_writing();
            }
            // The user is done; only the storage isn't.
            let _ = window.hide();
            std::thread::sleep(STORAGE_WAIT);
            let _ = window.destroy();
        }
    };
    // A page that doesn't answer doesn't keep the window open.
    let late = finish.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLOSE_WAIT);
        late();
    });
    let asked = window.eval_with_callback("__abaciteHost.closing(), true", move |_| {
        std::thread::spawn(finish.clone());
    });
    if let Err(e) = asked {
        eprintln!("The page could not be asked to save: {e}");
    }
}

fn on_window_event(window: &WebviewWindow, event: &WindowEvent) {
    let desktop = window.state::<Desktop>();
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if !desktop.closing.swap(true, Ordering::SeqCst) {
                close(window);
            }
        }
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            // Full screen hides the traffic lights, so the page drops the room it keeps for them.
            if let Some(on) = window::full_screen_changed(window, &desktop.window) {
                tell_page(window, format!("__abaciteHost.fullScreen({on})"));
            }
            window::note(window, &desktop.window);
        }
        _ => {}
    }
}

/// Quit from the Dock, or the system shutting down, ends the app without closing its window. The page still keeps
/// its unsaved work, and a write under way finishes.
#[cfg(target_os = "macos")]
fn finish_at_exit(window: &WebviewWindow) {
    use std::time::Instant;
    let desktop = window.state::<Desktop>();
    if desktop.closing.swap(true, Ordering::SeqCst) {
        return;
    }
    let (answer, answered) = std::sync::mpsc::channel();
    let asked = window.eval_with_callback("__abaciteHost.closing(), true", move |_| {
        let _ = answer.send(());
    });
    // The answer arrives on this thread, which goes back to the system for good after this.
    let deadline = Instant::now() + CLOSE_WAIT;
    while asked.is_ok() && answered.try_recv().is_err() && Instant::now() < deadline {
        window::run_events(Duration::from_millis(10));
    }
    let folder = lock(&desktop.folder).clone();
    if let Some(folder) = folder {
        folder.finish_writing();
    }
    // The user is done; only the storage isn't.
    let _ = window.hide();
    let deadline = Instant::now() + STORAGE_WAIT;
    while Instant::now() < deadline {
        window::run_events(Duration::from_millis(10));
    }
}

fn main() {
    let env = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect::<paths::Env>();
    let headless = paths::is_headless(
        &std::env::args_os().filter_map(|a| a.into_string().ok()).collect::<Vec<_>>(),
        &env,
    );

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // Its own click handler would take every link and call a command the page may not: `open_link` opens them.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        // The app builds its own menu bar; until the page sends its part, it has only the standard one.
        .enable_macos_default_menu(false);
    #[cfg(target_os = "macos")]
    {
        builder = builder.on_web_content_process_terminate(window::load_again);
    }
    // A check never meets the owner's running copy.
    if !headless && !env.contains_key("ABACITE_USER_DATA") {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = window::main(app) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }));
    }
    builder
        .invoke_handler(tauri::generate_handler![
            folder_info,
            use_default_folder,
            choose_folder,
            folder,
            export_session,
            latest_release,
            set_menu,
            resize_window,
            drag_window,
            title_bar_double_click,
        ])
        .on_menu_event(|app, event| run_menu_item(app, event.id().as_ref()))
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            if headless {
                app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
            }
            let data = paths::data_folder(&env, headless, &app.path().config_dir()?, || {
                let temp = std::env::temp_dir();
                paths::remove_stale_profiles(&temp, SystemTime::now());
                temp.join(format!("{}{}", paths::HEADLESS_PREFIX, std::process::id()))
            });
            std::fs::create_dir_all(&data.folder)?;
            let imported = electron_import::old_storage(&data.folder);
            app.manage(Desktop {
                headless,
                window: window::WindowMemory::load(data.folder.join("window-state.json"), headless),
                data,
                folder: Mutex::default(),
                log: Mutex::default(),
                closing: AtomicBool::new(false),
            });
            show_menu(app.handle(), Vec::new())?;
            let window = window::create(app.handle(), &imported)?;
            let for_events = window.clone();
            window.on_window_event(move |event| on_window_event(&for_events, event));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Abacite could not start")
        .run(|app, event| {
            if let RunEvent::Exit = event
                && let Some(window) = window::main(app)
            {
                window::remember(&window, &app.state::<Desktop>().window);
                #[cfg(target_os = "macos")]
                finish_at_exit(&window);
            }
        });
}
