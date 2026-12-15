//! EdgeSync — native Linux desktop app for syncing Garmin Edge FIT activities
//! to Garmin Connect and Strava, built with `crmne/fastframe` and live Omarchy theme support.

mod activity_icons;
mod app;
mod archive;
mod device;
mod fit;
mod icon;
mod ledger;
mod map_tiles;
mod onepassword;
mod theme;
mod ui;
mod uploader;
mod workflows;

use std::path::PathBuf;
use std::sync::Mutex;

use fastframe_dirs::App as DirsApp;
use fastframe_instance::{Claim, Slot};
use fastframe_shell::{Held, Shell, StallWatch, Waker};

use crate::app::{EdgeSyncApp, ExternalCommand};
use crate::theme::APP_SLUG;

const APP_ID_PROD: &str = "dev.edgesync.EdgeSync";
const APP_ID_DEV: &str = "dev.edgesync.EdgeSync.Dev";
const DIRS: DirsApp = DirsApp {
    not_copied: &["instance", "edgesync.log", "panic.log"],
    ..DirsApp::new(APP_SLUG, "dev", "edgesync", APP_SLUG)
};
const DIRS_DEV: DirsApp = DirsApp {
    not_copied: &["instance", "edgesync.log", "panic.log"],
    ..DirsApp::new("edgesync-dev", "dev", "edgesync", "edgesync-dev")
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("edgesync {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // Handle Omarchy `theme-set` hook invocation: notify any running production
    // and dev copies and exit quietly.
    if args.first().map(String::as_str) == Some("reload-themes") {
        let _ = Slot::new(APP_ID_PROD).send("reload-themes");
        let _ = Slot::new(APP_ID_DEV).send("reload-themes");
        return Ok(());
    }

    let isolated = args.iter().any(|a| a == "--isolated");
    let dev_mode = cfg!(debug_assertions) || isolated || args.iter().any(|a| a == "--dev");
    let app_id = if dev_mode { APP_ID_DEV } else { APP_ID_PROD };
    let window_title = if dev_mode {
        "EdgeSync (Dev)"
    } else {
        "EdgeSync"
    };
    let slot = Slot::new(app_id);

    let start_hidden = args.iter().any(|a| a == "--hidden" || a == "--tray");
    let waker = Waker::default();

    // Deferred command queue until `EdgeSyncApp` constructs its channel.
    let pending_tx: std::sync::Arc<Mutex<Option<std::sync::mpsc::Sender<ExternalCommand>>>> =
        std::sync::Arc::new(Mutex::new(None));
    let pending_cmds: std::sync::Arc<Mutex<Vec<ExternalCommand>>> =
        std::sync::Arc::new(Mutex::new(Vec::new()));

    let ipc_tx = pending_tx.clone();
    let ipc_pending = pending_cmds.clone();
    let ipc_waker = waker.clone();

    let initial_request = if start_hidden { "ping" } else { "show" };
    let _instance_guard = match slot.claim(initial_request, move |request| {
        let cmd = match request {
            "show" => ExternalCommand::Show,
            "reload-themes" => ExternalCommand::ReloadThemes,
            "ping" => return Some("ok".to_owned()),
            _ => return None,
        };
        if let Ok(guard) = ipc_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(cmd);
        } else if let Ok(mut queue) = ipc_pending.lock() {
            queue.push(cmd);
        }
        ipc_waker.wake();
        Some("ok".to_owned())
    }) {
        Claim::First(guard) => Some(guard),
        Claim::Running(_) | Claim::Declined | Claim::Unanswered => return Ok(()),
        _ => return Ok(()),
    };

    let dirs_app = if isolated { &DIRS_DEV } else { &DIRS };
    let dirs = dirs_app
        .discover(|_, _| Ok(()))
        .dirs
        .unwrap_or_else(|| fallback_dirs(isolated));

    install_panic_hook(dirs.state.join("panic.log"));

    let (app, ext_tx) = EdgeSyncApp::new(dirs, waker.clone());
    if let Ok(mut slot_tx) = pending_tx.lock() {
        *slot_tx = Some(ext_tx.clone());
    }
    if let Ok(mut queue) = pending_cmds.lock() {
        for cmd in queue.drain(..) {
            let _ = ext_tx.send(cmd);
        }
    }

    Shell::new(app, &waker)
        .start_hidden(start_hidden)
        .run(|lease| {
            let geometry: fastframe_shell::window::Geometry =
                lease.peek(|app| app.settings.geometry.into());
            let viewport = egui::ViewportBuilder::default()
                .with_title(window_title)
                .with_app_id(APP_SLUG)
                .with_icon(icon::window_icon())
                .with_inner_size([1120.0, 740.0])
                .with_min_inner_size([840.0, 560.0]);
            let viewport = geometry.apply(viewport);

            let options = eframe::NativeOptions {
                viewport,
                persist_window: false,
                ..Default::default()
            };

            eframe::run_native(
                "EdgeSync",
                options,
                Box::new(move |cc| {
                    egui_extras::install_image_loaders(&cc.egui_ctx);
                    icon::install_ui_icons(&cc.egui_ctx);

                    let mut fonts = fastframe_fonts::FontSetup::default().definitions();
                    let rendering = fastframe_text::detect();
                    rendering.apply_to(&mut fonts);
                    cc.egui_ctx.set_fonts(fonts);
                    cc.egui_ctx.all_styles_mut(|style| {
                        rendering.apply_to_visuals(&mut style.visuals);
                    });

                    let mut app = lease.take(&cc.egui_ctx);
                    app.attach_window(&cc.egui_ctx);

                    Ok(Box::new(EdgeSyncWindow {
                        app,
                        recovery_checked: false,
                        stalls: StallWatch::default(),
                    }))
                }),
            )
        })?;

    Ok(())
}

struct EdgeSyncWindow {
    app: Held<EdgeSyncApp>,
    recovery_checked: bool,
    stalls: StallWatch,
}

impl eframe::App for EdgeSyncWindow {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.stalls.logic(|| {
            if !std::mem::replace(&mut self.recovery_checked, true) {
                fastframe_shell::window::recover_offscreen(ctx, frame);
            }
            self.app.window_logic(ctx);
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.stalls.ui(|| {
            self.app.draw_ui(ui);
        });
    }
}

fn install_panic_hook(panic_log: PathBuf) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let report = format!(
            "EdgeSync {} panic at {:?}\n{info}\n\nBacktrace:\n{bt}\n",
            env!("CARGO_PKG_VERSION"),
            std::time::SystemTime::now()
        );
        if let Some(parent) = panic_log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&panic_log, &report);
        eprintln!("{report}");
        default_hook(info);
    }));
}

fn fallback_dirs(isolated: bool) -> fastframe_dirs::Dirs {
    let slug = if isolated { "edgesync-dev" } else { "edgesync" };
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    fastframe_dirs::Dirs {
        config: base.join(".config").join(slug),
        state: base.join(".local/state").join(slug),
        cache: base.join(".cache").join(slug),
    }
}

fn print_help() {
    println!(
        "EdgeSync {} — Sync Garmin Edge FIT activities to Garmin Connect & Strava\n\n\
         USAGE:\n  \
           edgesync [OPTIONS] [COMMAND]\n\n\
         OPTIONS:\n  \
           --tray, --hidden Start minimized in the system tray\n  \
           --dev            Run alongside a production instance using a separate IPC slot\n  \
           --isolated       Like --dev, plus isolated edgesync-dev config/state/cache dirs\n  \
           -h, --help       Show this help message\n  \
           -V, --version    Show version\n\n\
         COMMANDS:\n  \
           reload-themes    Notify running EdgeSync instance(s) to reload Omarchy themes",
        env!("CARGO_PKG_VERSION")
    );
}
