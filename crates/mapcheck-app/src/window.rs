//! MapCheck in a window of its own.
//!
//! The page is shown by the web view that comes with the operating system and
//! read straight out of this binary, so there is no server and no browser.

use std::borrow::Cow;
use std::path::PathBuf;

use serde::Deserialize;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::http::{header, Request, Response};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

use crate::find_asset;

/// Address of the embedded app. Saved plats are stored against it, so changing
/// it would hide everyone's library.
const APP_URL: &str = "mapcheck://localhost/";

/// How Windows spells [`APP_URL`] internally.
const APP_URL_WINDOWS: &str = "http://mapcheck.localhost/";

/// Something the page asks the program to do.
#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Command {
    /// Offer to save `text`, suggesting `name`.
    Save {
        name: String,
        text: String,
    },
    Print,
}

enum AppEvent {
    Page(Command),
    /// Where a file was saved, or why it could not be.
    Saved(Result<String, String>),
}

/// Runs the app until its window is closed, which ends the process. Returns
/// only if the window could not be opened, with the reason.
pub fn run() -> String {
    #[cfg(target_os = "linux")]
    prepare_linux();
    #[cfg(target_os = "linux")]
    if !has_display() {
        return "there is no graphical display".into();
    }

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();

    let builder = WindowBuilder::new()
        .with_title("MapCheck")
        .with_inner_size(LogicalSize::new(1280.0, 860.0))
        .with_min_inner_size(LogicalSize::new(640.0, 480.0));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::IconExtWindows;
        // The icon build.rs put in the executable.
        builder.with_window_icon(tao::window::Icon::from_resource(1, None).ok())
    };
    let window = match builder.build(&event_loop) {
        Ok(window) => window,
        Err(error) => return error.to_string(),
    };

    let mut context = WebContext::new(data_dir());
    let webview = match build_webview(&window, &mut context, event_loop.create_proxy()) {
        Ok(webview) => webview,
        Err(error) => return error.to_string(),
    };

    #[cfg(target_os = "macos")]
    let menu = mac_menu();

    let proxy = event_loop.create_proxy();
    event_loop.run(move |event, _, control_flow| {
        // Held here so they live as long as the window does.
        let _ = &context;
        #[cfg(target_os = "macos")]
        let _ = &menu;

        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(AppEvent::Page(Command::Save { name, text })) => {
                save_file(&window, name, text, proxy.clone());
            }
            Event::UserEvent(AppEvent::Page(Command::Print)) => {
                let _ = webview.print();
            }
            Event::UserEvent(AppEvent::Saved(result)) => {
                let (path, error) = match result {
                    Ok(path) => (Some(path), None),
                    Err(error) => (None, Some(error)),
                };
                let _ = webview.evaluate_script(&format!(
                    "window.mapcheckSaved({}, {})",
                    serde_json::json!(path),
                    serde_json::json!(error)
                ));
            }
            _ => {}
        }
    })
}

fn build_webview(
    window: &Window,
    context: &mut WebContext,
    proxy: EventLoopProxy<AppEvent>,
) -> wry::Result<WebView> {
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol("mapcheck".into(), |_, request| serve(&request))
        .with_initialization_script(format!(
            "window.MAPCHECK_DESKTOP = {:?};",
            std::env::consts::OS
        ))
        .with_ipc_handler(move |request: Request<String>| {
            if let Ok(command) = serde_json::from_str(request.body()) {
                let _ = proxy.send_event(AppEvent::Page(command));
            }
        })
        // Dropping a file on the window would otherwise replace the app.
        .with_navigation_handler(|url| url.starts_with(APP_URL) || url.starts_with(APP_URL_WINDOWS))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_background_color((0x0b, 0x0f, 0x19, 0xff))
        .with_url(APP_URL);

    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("window has a layout box"))
    }
    #[cfg(not(target_os = "linux"))]
    builder.build(window)
}

fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let (status, mime, body): (u16, &str, &'static [u8]) = match find_asset(request.uri().path()) {
        Some(asset) => (200, asset.mime, asset.bytes),
        None => (404, "text/plain; charset=utf-8", b"Not found"),
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Cow::Borrowed(body))
        .expect("valid response")
}

/// Asks where to save, then writes the file.
fn save_file(window: &Window, name: String, text: String, proxy: EventLoopProxy<AppEvent>) {
    let dialog = rfd::FileDialog::new()
        .set_title("Save plat")
        .set_file_name(name)
        .add_filter("MapCheck plat", &["MAP", "map"]);
    #[cfg(not(target_os = "linux"))]
    let dialog = dialog.set_parent(window);
    #[cfg(target_os = "linux")]
    let _ = window;

    let work = move || {
        // None means the user pressed Cancel.
        if let Some(path) = dialog.save_file() {
            let result = std::fs::write(&path, text)
                .map(|()| path.display().to_string())
                .map_err(|error| error.to_string());
            let _ = proxy.send_event(AppEvent::Saved(result));
        }
    };

    // macOS only allows dialogs on the main thread; elsewhere, waiting there
    // would freeze the window.
    if cfg!(target_os = "macos") {
        work();
    } else {
        std::thread::spawn(work);
    }
}

/// Where the web view keeps saved plats. On macOS the system decides.
fn data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("MapCheck"))
    } else if cfg!(target_os = "linux") {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
            .map(|dir| dir.join("mapcheck"))
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// WebKit's fast drawing path shows a blank window with NVIDIA's driver.
#[cfg(target_os = "linux")]
fn prepare_linux() {
    const FLAG: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if std::path::Path::new("/proc/driver/nvidia").exists() && std::env::var_os(FLAG).is_none() {
        std::env::set_var(FLAG, "1");
    }
}

/// On macOS, Cmd+Q and even Cmd+C and Cmd+V only work if a menu offers them.
#[cfg(target_os = "macos")]
fn mac_menu() -> muda::Menu {
    use muda::{Menu, PredefinedMenuItem as Item, Submenu};

    let menu = Menu::new();
    let app = Submenu::new("MapCheck", true);
    let edit = Submenu::new("Edit", true);
    let window = Submenu::new("Window", true);
    let _ = app.append_items(&[
        &Item::about(None, None),
        &Item::separator(),
        &Item::hide(None),
        &Item::hide_others(None),
        &Item::show_all(None),
        &Item::separator(),
        &Item::quit(None),
    ]);
    let _ = edit.append_items(&[
        &Item::undo(None),
        &Item::redo(None),
        &Item::separator(),
        &Item::cut(None),
        &Item::copy(None),
        &Item::paste(None),
        &Item::select_all(None),
    ]);
    let _ = window.append_items(&[&Item::minimize(None), &Item::close_window(None)]);
    let _ = menu.append_items(&[&app, &edit, &window]);
    menu.init_for_nsapp();
    menu
}
