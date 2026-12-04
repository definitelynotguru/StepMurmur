//! StepMurmur desktop binary: Rune dashboard window, Wayland layer-shell floating pill,
//! system tray, single-instance CLI commands, and headless scene rendering.

use std::sync::{Arc, OnceLock, Weak};

use rune::{
    Align, App, AppSpec, KeyPolicy, OverlayInput, OverlayLevel, OverlayOptions, OverlayPlacement,
    OverlaySpec, RunOptions, ScreenEdge, WaylandLayer, WindowSpec,
};
use stepmurmur_app::controller::{
    Controller, PillLiveHandles, build_initial_dashboard_state, code_to_hotkey, theme_to_color_scheme,
};
use stepmurmur_app::platform::ipc::{self, IpcCommand};
use stepmurmur_app::ui::dashboard::view_dashboard;
use stepmurmur_app::ui::model::{DashboardState, Hotkey, NavTab, PillState, ThemeMode};
use stepmurmur_app::ui::pill::view_pill;
use stepmurmur_core::config::{AppConfig, db_path};
use stepmurmur_core::store::Store;

const APP_ID: &str = "ai.stepmurmur.app";
const WINDOW_SIZE: (f32, f32) = (1040.0, 650.0);
const WINDOW_MIN_SIZE: (f32, f32) = (820.0, 520.0);
const PILL_OVERLAY_SIZE: (f32, f32) = (440.0, 260.0);

const RUNE_TOOLING_FLAGS: &[&str] = &[
    "--snap",
    "--tree",
    "--script",
    "--strip",
    "--video",
    "--trace",
    "--frames",
    "--first-pixels",
    "--list-scenes",
    "--list-windows",
    "--scene",
    "--html",
];

fn is_headless_invocation(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let flag = arg.split('=').next().unwrap_or(arg);
        RUNE_TOOLING_FLAGS.contains(&flag)
    })
}

fn headless_spec() -> AppSpec<DashboardState> {
    AppSpec {
        min_size: Some(WINDOW_MIN_SIZE),
        scenes: &[
            ("history-light", |s| {
                s.tab = NavTab::History;
                s.settings.theme = ThemeMode::Light;
            }),
            ("history-dark", |s| {
                s.tab = NavTab::History;
                s.settings.theme = ThemeMode::Dark;
            }),
            ("voice-edit", |s| {
                s.tab = NavTab::VoiceEdit;
                s.settings.theme = ThemeMode::Light;
            }),
            ("dictionary", |s| {
                s.tab = NavTab::Dictionary;
                s.settings.theme = ThemeMode::Light;
            }),
            ("presets", |s| {
                s.tab = NavTab::Presets;
                s.settings.theme = ThemeMode::Light;
            }),
            ("settings-dark", |s| {
                s.tab = NavTab::Settings;
                s.settings.theme = ThemeMode::Dark;
            }),
            ("settings-light", |s| {
                s.tab = NavTab::Settings;
                s.settings.theme = ThemeMode::Light;
            }),
        ],
        ..AppSpec::new("StepMurmur", WINDOW_SIZE, DashboardState::demo, view_dashboard)
    }
}

fn print_usage() {
    println!(
        "\
StepMurmur: Native Linux voice dictation for StepFun AI

Usage:
  stepmurmur [OPTIONS]

Options:
  --background     Start hidden in the system tray (shows floating pill if enabled)
  --toggle         Toggle hands-free dictation on a running StepMurmur instance
  --voice-edit     Start or stop Voice Edit (Hey Step) on a running instance
  --show-pill      Show the floating dictation pill on a running instance
  --hide-pill      Hide the floating dictation pill on a running instance
  -h, --help       Show this help message"
    );
}

fn send_ipc_or_exit(command: IpcCommand, label: &str) -> ! {
    if ipc::send_command(&command) {
        std::process::exit(0);
    }
    eprintln!("StepMurmur is not running (could not send {label}). Start `stepmurmur` first.");
    std::process::exit(1);
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn load_config_and_store() -> (AppConfig, Store) {
    let config = match AppConfig::load() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!("failed to load config, falling back to defaults: {err}");
            AppConfig::default()
        }
    };
    let store = match db_path().and_then(|p| Store::open(p).map_err(|e| {
        stepmurmur_core::config::ConfigError::Invalid(e.to_string())
    })) {
        Ok(store) => store,
        Err(err) => {
            tracing::warn!("failed to open SQLite store, using in-memory store: {err}");
            Store::open_in_memory().expect("in-memory SQLite store must open")
        }
    };
    (config, store)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Headless Rune tooling (--snap, --tree, --scene, ...): zero hardware/DB/IPC side effects.
    if is_headless_invocation(&args) {
        rune::run(headless_spec());
        return;
    }

    let mut background = false;
    for arg in &args {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return;
            }
            "--toggle" => send_ipc_or_exit(IpcCommand::ToggleDictation, "--toggle"),
            "--voice-edit" => send_ipc_or_exit(IpcCommand::StartVoiceEdit, "--voice-edit"),
            "--show-pill" => send_ipc_or_exit(IpcCommand::ShowPill, "--show-pill"),
            "--hide-pill" => send_ipc_or_exit(IpcCommand::HidePill, "--hide-pill"),
            "--background" => background = true,
            other => {
                eprintln!("Unknown option: {other}\n");
                print_usage();
                std::process::exit(2);
            }
        }
    }

    // Single-instance check: activate an already-running desktop instance unless launched in background.
    if !background && ipc::send_command(&IpcCommand::Activate) {
        return;
    }

    init_tracing();
    rune::set_app_id(APP_ID);
    if let Err(err) = rune::set_app_icon(stepmurmur_app::theme::brand::APP_ICON_PNG) {
        tracing::warn!("failed to set desktop window icon: {err}");
    }

    rune::run_windows_with_args(
        RunOptions::default(),
        std::iter::empty::<String>(),
        move |_displays| {
            let (config, store) = load_config_and_store();
            let color_scheme = theme_to_color_scheme(config.theme);
            let pill_visible = config.pill_visible;
            let hotkey_hint = code_to_hotkey(config.hotkeys.dictate_key, Hotkey::RightAlt)
                .keycap()
                .to_string();

            let ctrl_slot: Arc<OnceLock<Weak<Controller>>> = Arc::new(OnceLock::new());

            let mut dashboard_state = build_initial_dashboard_state(&config, &store);
            let dash_slot = Arc::clone(&ctrl_slot);
            dashboard_state.on_action = Some(Arc::new(move |action| {
                if let Some(ctrl) = dash_slot.get().and_then(Weak::upgrade) {
                    ctrl.handle_ui_action(action);
                }
            }));

            let mut pill_state = PillState::new(hotkey_hint);
            pill_state.reduce_motion = config.reduce_motion;
            let pill_live = PillLiveHandles::from_state(&pill_state);
            let pill_slot = Arc::clone(&ctrl_slot);
            pill_state.on_action = Some(Arc::new(move |action| {
                if let Some(ctrl) = pill_slot.get().and_then(Weak::upgrade) {
                    ctrl.handle_pill_action(action);
                }
            }));

            let spec = AppSpec {
                min_size: Some(WINDOW_MIN_SIZE),
                ..AppSpec::new("StepMurmur", WINDOW_SIZE, DashboardState::demo, view_dashboard)
            };

            let mut app = App::new(spec)
                .init(move || dashboard_state)
                .app_id(APP_ID)
                .color_scheme(color_scheme);

            // Keep the process alive in the system tray when the dashboard window closes.
            app = if background {
                app.windowless()
            } else {
                app.keep_running()
            };

            let app_handle = app.handle();
            let pill_spec = OverlaySpec::new("stepmurmur-pill", PILL_OVERLAY_SIZE, view_pill)
                .options(OverlayOptions {
                    placement: Some(OverlayPlacement::Edge {
                        edge: ScreenEdge::Bottom,
                        margin: 16.0,
                        align: Align::Center,
                        inset: 0.0,
                    }),
                    input: OverlayInput::Regions,
                    level: OverlayLevel::Status,
                    keys: KeyPolicy::None,
                    prewarm: true,
                    ..Default::default()
                })
                .wayland_layer(WaylandLayer::Top);
            let pill_handle = app.overlay(pill_spec, pill_state);
            if pill_visible {
                pill_handle.show();
            }

            let controller = Arc::new(Controller::new(
                config,
                store,
                app_handle,
                pill_handle,
                pill_live,
            ));
            let _ = ctrl_slot.set(Arc::downgrade(&controller));

            if background {
                // Windowless startup never triggers `on_ready` until opened; start services now.
                controller.start_background_services();
            }

            let ready_ctrl = Arc::clone(&controller);
            let close_ctrl = Arc::clone(&controller);
            app = app
                .on_ready(move |_| {
                    ready_ctrl.start_background_services();
                })
                .on_display_close(move || {
                    close_ctrl.shutdown();
                });

            vec![WindowSpec::from_app("dashboard", app)]
        },
    );
}
