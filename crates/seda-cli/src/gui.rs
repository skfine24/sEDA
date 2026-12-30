//! `seda-gui`: native Windows desktop window for the sEDA Web editor.
//!
//! Starts the embedded HTTP editor server in-process (background thread) and shows it
//! inside a native Win32 window hosting Microsoft Edge WebView2 (via tao + wry). No
//! console window is shown in release builds (Windows subsystem). Project selection:
//! an explicit `--project <dir|file>` (or positional path) when given, otherwise the
//! project in the current directory when present, else the default demo project under
//! `SEDA_HOME/demo` (created on first use).
//!
//! If the window or WebView2 cannot be created (for example WebView2 Runtime missing),
//! a native message box explains the problem and the editor is opened in the default
//! browser instead.
//!
//! Environment switches:
//! - `SEDA_LAUNCH_PORT`: base TCP port to probe (default 8765; next free port is used).
//! - `SEDA_GUI_AUTO_CLOSE_MS`: close the window automatically after N ms (automation/tests).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("seda-gui (native window) is available on Windows only; use `seda serve` or `seda` on this platform.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    std::process::exit(gui::run());
}

#[cfg(windows)]
mod gui {
    use std::path::PathBuf;

    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::{Icon, WindowBuilder};
    use wry::{WebContext, WebViewBuilder};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn message_box(msg: &str, error: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
        };
        let flags = MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION };
        let msg_w = wide(msg);
        let cap_w = wide("sEDA");
        unsafe {
            MessageBoxW(std::ptr::null_mut(), msg_w.as_ptr(), cap_w.as_ptr(), flags);
        }
    }

    /// Message-box texts in the Windows UI language (Korean / Spanish / English).
    struct GuiText {
        open_failed: &'static str,
        server_failed: &'static str,
        window_failed_before: &'static str,
        window_failed_after: &'static str,
        webview_failed_before: &'static str,
        webview_failed_after: &'static str,
    }

    fn gui_text() -> GuiText {
        // Primary language id of the Windows UI language: 0x12 = Korean, 0x0A = Spanish.
        let langid = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        match langid & 0x03ff {
            0x12 => GuiText {
                open_failed: "sEDA가 프로젝트를 열 수 없습니다:\n\n",
                server_failed: "sEDA가 편집기 서버를 시작할 수 없습니다:\n\n",
                window_failed_before: "sEDA가 애플리케이션 창을 만들 수 없습니다:\n\n",
                window_failed_after: "\n\n대신 기본 브라우저에서 웹 편집기를 열었습니다.",
                webview_failed_before: "sEDA가 내장 WebView2 뷰를 만들 수 없습니다:\n\n",
                webview_failed_after: "\n\n네이티브 창에는 Microsoft Edge WebView2 런타임이 필요합니다(Windows 10/11 기본 탑재).\n대신 기본 브라우저에서 웹 편집기를 열었습니다.",
            },
            0x0a => GuiText {
                open_failed: "sEDA no pudo abrir el proyecto:\n\n",
                server_failed: "sEDA no pudo iniciar el servidor del editor:\n\n",
                window_failed_before: "sEDA no pudo crear la ventana de la aplicación:\n\n",
                window_failed_after: "\n\nEl editor web se ha abierto en el navegador predeterminado.",
                webview_failed_before: "sEDA no pudo crear la vista WebView2 integrada:\n\n",
                webview_failed_after: "\n\nLa ventana nativa requiere Microsoft Edge WebView2 Runtime (preinstalado en Windows 10/11).\nEl editor web se ha abierto en el navegador predeterminado.",
            },
            _ => GuiText {
                open_failed: "sEDA could not open a project:\n\n",
                server_failed: "sEDA could not start the editor server:\n\n",
                window_failed_before: "sEDA could not create the application window:\n\n",
                window_failed_after: "\n\nThe Web editor has been opened in your default browser instead.",
                webview_failed_before: "sEDA could not create the embedded WebView2 view:\n\n",
                webview_failed_after: "\n\nMicrosoft Edge WebView2 Runtime is required for the native window (preinstalled on Windows 10/11).\nThe Web editor has been opened in your default browser instead.",
            },
        }
    }

    fn pick_port(start: u16) -> u16 {
        for p in start..start.saturating_add(32) {
            if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
                return p;
            }
        }
        0
    }

    fn webview_data_dir() -> PathBuf {
        let base = if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            PathBuf::from(local).join("sEDA").join("WebView2")
        } else if let Some(home) = std::env::var_os("SEDA_HOME") {
            PathBuf::from(home).join("webview2")
        } else {
            std::env::temp_dir().join("sEDA-webview2")
        };
        let _ = std::fs::create_dir_all(&base);
        base
    }

    fn env_u64(name: &str) -> Option<u64> {
        std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok())
    }

    const USAGE: &str = "sEDA - native PCB / schematic editor\n\nUsage: seda-gui.exe [OPTIONS] [PROJECT]\n\nArguments:\n  PROJECT              project directory or .seda.json file\n\nOptions:\n  -p, --project <PATH> open the specified project (no demo fallback)\n  -h, --help           show this help\n  -V, --version        show the version\n";

    #[derive(Debug, PartialEq)]
    enum LaunchAction {
        Project(Option<PathBuf>),
        Help,
        Version,
    }

    fn parse_launch_args(args: impl IntoIterator<Item = String>) -> Result<LaunchAction, String> {
        let mut project: Option<PathBuf> = None;
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            if arg == "-h" || arg == "--help" {
                return Ok(LaunchAction::Help);
            } else if arg == "-V" || arg == "--version" {
                return Ok(LaunchAction::Version);
            } else if arg == "-p" || arg == "--project" {
                let val = it.next().ok_or_else(|| format!("missing path after {arg}"))?;
                project = Some(PathBuf::from(val));
            } else if let Some(val) = arg.strip_prefix("--project=") {
                if val.is_empty() {
                    return Err("missing path after --project=".into());
                }
                project = Some(PathBuf::from(val));
            } else if arg.starts_with('-') {
                return Err(format!("unknown option: {arg}"));
            } else if project.is_none() {
                project = Some(PathBuf::from(arg));
            } else {
                return Err(format!("unexpected extra argument: {arg}"));
            }
        }
        Ok(LaunchAction::Project(project))
    }

    /// Fallback when the native window / WebView2 cannot be created: explain with a
    /// native message box and open the editor in the default browser. Keeps serving
    /// until killed (or exits after SEDA_GUI_AUTO_CLOSE_MS for automation).
    fn fallback_browser(url: &str, msg: &str) -> i32 {
        message_box(msg, true);
        seda_cli::serve::open_browser(url);
        if let Some(ms) = env_u64("SEDA_GUI_AUTO_CLOSE_MS") {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            return 0;
        }
        loop {
            std::thread::park();
        }
    }

    pub fn run() -> i32 {
        let text = gui_text();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let action = match parse_launch_args(args) {
            Ok(a) => a,
            Err(e) => {
                message_box(&format!("{e}\n\n{USAGE}"), true);
                return 2;
            }
        };
        let explicit_project = match action {
            LaunchAction::Help => {
                message_box(USAGE, false);
                return 0;
            }
            LaunchAction::Version => {
                message_box(&format!("sEDA {}", env!("CARGO_PKG_VERSION")), false);
                return 0;
            }
            LaunchAction::Project(p) => p,
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let project_dir = match explicit_project {
            Some(path) => match seda_cli::project::load_project(&path) {
                Ok(ctx) => ctx.dir,
                Err(e) => {
                    message_box(&format!("{}{e}", text.open_failed), true);
                    return 1;
                }
            },
            None => match seda_cli::resolve_launcher_project(&cwd) {
                Ok(d) => d,
                Err(e) => {
                    message_box(&format!("{}{e}", text.open_failed), true);
                    return 1;
                }
            },
        };
        let name = seda_cli::project::load_project(&project_dir)
            .map(|c| c.project.name)
            .unwrap_or_else(|_| "project".to_string());
        let base_port: u16 = std::env::var("SEDA_LAUNCH_PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .unwrap_or(8765);
        let port = pick_port(base_port);
        let url = match seda_cli::serve::spawn_server(&project_dir, "127.0.0.1", port) {
            Ok(u) => u,
            Err(e) => {
                message_box(&format!("{}{e}", text.server_failed), true);
                return 1;
            }
        };

        let event_loop: EventLoop<()> = EventLoop::new();
        let icon = Icon::from_rgba(include_bytes!("../assets/seda_64.rgba").to_vec(), 64, 64).ok();
        let window = match WindowBuilder::new()
            .with_title(format!("sEDA - {name}"))
            .with_inner_size(LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(LogicalSize::new(900.0, 600.0))
            .with_window_icon(icon)
            .build(&event_loop)
        {
            Ok(w) => w,
            Err(e) => {
                return fallback_browser(
                    &url,
                    &format!("{}{e}{}", text.window_failed_before, text.window_failed_after),
                );
            }
        };

        let mut web_context = WebContext::new(Some(webview_data_dir()));
        let builder = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(&url)
            .with_navigation_handler(|target: String| {
                let allowed = target.starts_with("http://127.0.0.1")
                    || target.starts_with("http://localhost")
                    || target.starts_with("about:")
                    || target.starts_with("data:")
                    || target.starts_with("blob:");
                if allowed {
                    true
                } else if target.starts_with("http://") || target.starts_with("https://") {
                    // External links open in the default browser.
                    seda_cli::serve::open_browser(&target);
                    false
                } else {
                    true
                }
            });
        let builder = builder.with_devtools(cfg!(debug_assertions));
        let webview = match builder.build(&window) {
            Ok(w) => w,
            Err(e) => {
                return fallback_browser(
                    &url,
                    &format!("{}{e}{}", text.webview_failed_before, text.webview_failed_after),
                );
            }
        };

        if let Some(ms) = env_u64("SEDA_GUI_AUTO_CLOSE_MS") {
            let proxy = event_loop.create_proxy();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(());
            });
        }

        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(()) => {
                    *control_flow = ControlFlow::Exit;
                }
                _ => {}
            }
            let _ = (&webview, &web_context);
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn parse(args: &[&str]) -> Result<LaunchAction, String> {
            parse_launch_args(args.iter().map(|s| s.to_string()))
        }

        #[test]
        fn parse_gui_args_supports_project_and_info_options() {
            assert_eq!(parse(&[]).unwrap(), LaunchAction::Project(None));
            assert_eq!(
                parse(&["--project", "C:/p"]).unwrap(),
                LaunchAction::Project(Some(PathBuf::from("C:/p")))
            );
            assert_eq!(
                parse(&["--project=C:/p"]).unwrap(),
                LaunchAction::Project(Some(PathBuf::from("C:/p")))
            );
            assert_eq!(
                parse(&["-p", "demo.seda.json"]).unwrap(),
                LaunchAction::Project(Some(PathBuf::from("demo.seda.json")))
            );
            assert_eq!(
                parse(&["C:/positional"]).unwrap(),
                LaunchAction::Project(Some(PathBuf::from("C:/positional")))
            );
            assert_eq!(parse(&["--help"]).unwrap(), LaunchAction::Help);
            assert_eq!(parse(&["-h"]).unwrap(), LaunchAction::Help);
            assert_eq!(parse(&["--version"]).unwrap(), LaunchAction::Version);
            assert_eq!(parse(&["-V"]).unwrap(), LaunchAction::Version);
            assert!(parse(&["--project"]).is_err());
            assert!(parse(&["--project="]).is_err());
            assert!(parse(&["--bogus"]).is_err());
            assert!(parse(&["a", "b"]).is_err());
        }
    }
}
