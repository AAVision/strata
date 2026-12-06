//! StrataDB desktop backend. Thin layer over the engine crates: every database
//! call goes through `stratadb-pg-connector` (read-only, guarded). The UI never
//! receives passwords and never receives raw row values.
#![forbid(unsafe_code)]

mod commands;
mod error;
mod state;

use tauri::Manager;

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .try_init();

    let result = tauri::Builder::default()
        .setup(|app| {
            let path = std::env::var_os("STRATADB_STORE")
                .map(std::path::PathBuf::from)
                .or_else(stratadb_store::default_path)
                .ok_or("cannot determine the app-data directory")?;
            let store = stratadb_store::Store::open(&path)?;
            app.manage(state::AppState::new(store));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::preview_url,
            commands::list_connections,
            commands::save_connection,
            commands::delete_connection,
            commands::connect,
            commands::disconnect,
            commands::run_doctor,
            commands::discover_schema,
            commands::check_sql,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("StrataDB failed to start: {e}");
        std::process::exit(1);
    }
}
