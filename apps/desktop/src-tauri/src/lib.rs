//! Strata desktop backend. Thin layer over the engine crates: every database
//! call goes through `strata-pg-connector` (read-only, guarded). The UI never
//! receives passwords and never receives raw row values.
#![forbid(unsafe_code)]

mod commands;
mod demo;
mod digsite;
mod error;
mod evidence;
mod logs;
mod migrate;
mod seance;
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
        // Local OS notifications only (errors, finished work); nothing is sent off the machine.
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let path = strata_core::env::var("STORE")
                .map(std::path::PathBuf::from)
                .or_else(strata_store::default_path)
                .ok_or("cannot determine the app-data directory")?;
            let store = strata_store::Store::open(&path)?;
            app.manage(state::AppState::new(store));
            app.manage(logs::LogsState::default());
            app.manage(digsite::DigState::default());
            app.manage(migrate::MigState::default());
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
            digsite::era_scan,
            digsite::era_cancel,
            digsite::era_reports,
            digsite::era_report,
            digsite::era_demo,
            digsite::era_report_html,
            digsite::era_report_save,
            digsite::era_reveal,
            seance::seance_tables,
            seance::seance_summon,
            seance::seance_reveal,
            seance::seance_checkup,
            seance::seance_find,
            evidence::ev_query,
            evidence::ev_correlate,
            demo::demo_schema,
            demo::demo_logs,
            demo::demo_correlate,
            logs::aws_profiles,
            logs::cw_sources,
            logs::cw_source_save,
            logs::cw_source_delete,
            logs::cw_parse_keys,
            logs::cw_source_set_keys,
            logs::cw_validate,
            logs::cw_log_groups,
            logs::cw_query,
            logs::cw_cancel,
            logs::cw_page,
            logs::cw_event,
            logs::cw_release,
            logs::cw_insights_estimate,
            logs::cw_insights_templates,
            logs::cw_insights_run,
            logs::cw_follow_start,
            logs::cw_follow_poll,
            logs::cw_follow_stop,
            migrate::mig_discover,
            migrate::mig_cancel,
            migrate::mig_profile,
            migrate::mig_samples,
            migrate::mig_selfcheck,
            migrate::mig_suggest,
            migrate::mig_plan,
            migrate::mig_export,
            migrate::mig_scripts,
            migrate::spider_columns,
            migrate::spider_run,
            migrate::spider_samples,
            migrate::spider_suggest,
            migrate::spider_plan,
            migrate::spider_scripts,
            migrate::spider_export,
            migrate::spider_report_save,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("Strata failed to start: {e}");
        std::process::exit(1);
    }
}
