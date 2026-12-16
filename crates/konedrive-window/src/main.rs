//! `konedrive`: the KOneDrive window and its tray icon (issue #330).

mod account_connection;
mod account_list;
mod account_record;
mod account_status;
mod account_summary;
mod app;
mod app_registration;
mod app_status;
mod autostart;
mod callbacks;
mod daemon_connection;
mod desktop_notifications;
mod data_size;
mod folder_choice;
mod folder_dialog;
mod folder_text;
mod icons;
mod issues_view;
mod konedriverc;
mod notifier;
mod opener;
mod places_entries;
mod plasma_job_view;
mod program;
mod properties;
mod self_restart;
mod service_unit;
mod settings_view;
mod sign_in_wait;
mod single_instance;
mod skip_reason;
mod speed_history;
mod status_view;
mod time_text;
mod transfer_jobs;
mod tray_icons;
mod view;
mod window_view;

slint::include_modules!();

const HELP: &str = "Usage: konedrive [--background]\n\n\
    KOneDrive: OneDrive and Google Drive in your file manager.\n\n\
    Options:\n  --background  Start in the system tray without showing the window.\n  --version     Show the version.\n  --help        Show this help.\n";

fn main() -> std::process::ExitCode {
    let mut background = false;
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--background" => background = true,
            "--version" | "-v" => {
                println!(
                    "{}",
                    konedrive_dbus::version::line("konedrive", konedrive_dbus::version::VERSION, konedrive_dbus::version::COMMIT)
                );
                return std::process::ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                print!("{HELP}");
                return std::process::ExitCode::SUCCESS;
            }
            other => {
                eprint!("konedrive: unknown option {other}\n\n{HELP}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    match program::run(background) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
