// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod comment_commands;
mod commands;
mod password_commands;
mod compare_commands;
mod selection_commands;
mod recovery;
mod pipeline_commands;
mod powerquery_commands;
mod report_commands;
mod schedule_commands;
mod connector_commands;
mod ai_commands;
mod transform_jobs;
mod data_jobs;
mod solver_commands;
mod inspect_commands;
mod spell_commands;
mod entry_commands;
mod watch_commands;
mod group_commands;

use std::sync::{Arc, Mutex};

use tauri::Manager;

/// With a console parent (a terminal or the Task Scheduler's cmd), a GUI-subsystem
/// program has no stdout; attach to the parent's so `run` can print.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    unsafe {
        AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
    }
}
#[cfg(not(all(windows, not(debug_assertions))))]
fn attach_parent_console() {}

fn main() {
    // `CellX run <project> …` runs an automatic report without a window.
    // (To open a file named `run`, pass `./run`.)
    let mut argv = std::env::args();
    if argv.nth(1).as_deref() == Some("run") {
        attach_parent_console();
        std::process::exit(cellx_run::cli_main(argv));
    }
    // A file passed on the command line (double-click on a .cellx/.xlsx file) opens at start.
    let initial = std::env::args().nth(1).map(std::path::PathBuf::from);
    let locked = password_commands::LockedFile::default();
    let mut book = match initial.as_deref() {
        Some(path) => commands::Book::open(path).unwrap_or_else(|e| {
            if matches!(e, cellx_core::CellxError::PasswordRequired) {
                if let Ok(mut waiting) = locked.0.lock() {
                    *waiting = Some(path.display().to_string());
                }
            }
            eprintln!("{}: {e}", path.display());
            commands::Book::new().expect("CellX 엔진을 시작하지 못했습니다")
        }),
        None => commands::Book::new().expect("CellX 엔진을 시작하지 못했습니다"),
    };
    book.hold_project();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(commands::AppState(Arc::new(commands::BookLock::new(book))))
        .manage(locked)
        .manage(transform_jobs::JobState::default())
        .manage(report_commands::ReportRunState::default())
        .manage(schedule_commands::SchedulerState::default())
        .manage(data_jobs::DataJobState::default())
        .manage(compare_commands::CompareState::default())
        .manage(spell_commands::SpellState::default())
        .setup(|app| {
            // Working data that an earlier run left behind (a crash or a kill).
            std::thread::spawn(cellx_core::tempdir::sweep);
            // 자동 복구 files live with the app's local data.
            let dir = app
                .path()
                .app_local_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("CellX"))
                .join("recovery");
            app.manage(recovery::RecoveryState(Mutex::new(recovery::Recovery::new(dir))));
            // 자동 보고서: schedules turned on on this computer.
            schedule_commands::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::book_info,
            commands::set_locale,
            recovery::autosave,
            recovery::recovery_list,
            recovery::recovery_open,
            recovery::recovery_discard,
            commands::new_book,
            commands::open_file,
            password_commands::set_file_password,
            password_commands::take_locked_file,
            commands::files_exist,
            commands::save_file,
            commands::save_xlsx_with_data_sheets,
            commands::function_names,
            commands::preview_formula,
            commands::add_sheet,
            commands::rename_sheet,
            commands::delete_sheet,
            commands::layout,
            commands::viewport,
            commands::cell_detail,
            commands::selection_stats,
            commands::navigate_edge,
            commands::current_region,
            commands::autosum_formula,
            commands::find,
            commands::find_all,
            entry_commands::column_entries,
            entry_commands::autocorrect_cell,
            spell_commands::spell_start,
            spell_commands::spell_next,
            spell_commands::spell_act,
            spell_commands::spell_change,
            spell_commands::spell_load_dictionary,
            spell_commands::spell_remove_dictionary,
            spell_commands::spell_license,
            commands::set_cell,
            commands::set_cells,
            commands::set_rich_text,
            commands::calculated_column_offer,
            commands::overwrite_calculated_column,
            commands::fill_range,
            commands::clear,
            commands::copy,
            commands::clear_clipboard,
            commands::paste,
            commands::auto_fill,
            commands::series_defaults,
            commands::fill_series,
            commands::analyze,
            commands::copy_fill,
            commands::set_custom_lists,
            commands::custom_list_from_range,
            commands::file_custom_lists,
            commands::consolidate,
            commands::undo,
            commands::redo,
            commands::insert_rows,
            commands::delete_rows,
            commands::insert_columns,
            commands::delete_columns,
            commands::set_column_width,
            commands::set_row_height,
            commands::set_hidden,
            commands::set_frozen,
            commands::set_show_grid_lines,
            commands::set_style,
            commands::set_border,
            commands::merge,
            commands::unmerge,
            commands::import_data,
            commands::sql_preview,
            commands::sql_explain,
            commands::sql_explain_step,
            commands::sql_to_table,
            commands::sql_functions,
            commands::sql_recipe,
            pipeline_commands::profile_data_table,
            powerquery_commands::power_queries,
            powerquery_commands::apply_power_queries,
            report_commands::list_reports,
            report_commands::save_reports,
            report_commands::preview_report_path,
            report_commands::report_history,
            report_commands::run_report,
            report_commands::cancel_report_run,
            report_commands::set_webhook_address,
            report_commands::has_webhook_address,
            report_commands::delete_webhook_address,
            report_commands::send_webhook_test,
            report_commands::report_os_task,
            report_commands::save_report_os_task,
            report_commands::check_report_os_task,
            schedule_commands::report_schedules,
            schedule_commands::enable_report_schedule,
            schedule_commands::disable_report_schedule,
            pipeline_commands::check_data_quality,
            pipeline_commands::save_quality_failures,
            transform_jobs::start_transform_job,
            data_jobs::data_job_progress,
            commands::import_spreadsheet,
            commands::import_combined,
            commands::spreadsheet_sheets,
            data_jobs::cancel_data_job,
            transform_jobs::get_transform_job,
            transform_jobs::list_transform_jobs,
            transform_jobs::cancel_transform_job,
            pipeline_commands::transform_pipelines,
            pipeline_commands::save_transform_pipeline,
            pipeline_commands::delete_transform_pipeline,
            pipeline_commands::preview_transform,
            pipeline_commands::execute_transform_pipeline,
            connector_commands::data_connectors,
            connector_commands::data_connector_statuses,
            connector_commands::save_data_connector,
            connector_commands::save_api_connector,
            connector_commands::save_db_connector,
            connector_commands::refresh_data_connector,
            connector_commands::delete_data_connector,
            connector_commands::set_connector_refresh,
            connector_commands::cancel_connector_fetch,
            commands::data_page,
            commands::data_page_after_rid,
            commands::data_page_after_sort,
            commands::update_data_cell,
            commands::export_table,
            commands::export_sheet_csv,
            commands::drop_table,
            commands::memos,
            commands::set_memo,
            commands::clear_memos,
            comment_commands::comment_threads,
            comment_commands::add_comment,
            comment_commands::edit_comment,
            comment_commands::delete_comment,
            comment_commands::resolve_comment,
            commands::move_sheet,
            commands::copy_sheet,
            commands::set_sheet_color,
            commands::set_sheet_hidden,
            commands::pictures,
            commands::picture_data,
            commands::add_picture_file,
            commands::add_picture_data,
            commands::update_picture,
            commands::add_range_picture,
            commands::linked_pictures,
            commands::set_picture_snapshot,
            commands::delete_picture,
            commands::formula_dependency_graph,
            commands::trace_precedents,
            commands::trace_dependents,
            commands::formula_steps,
            commands::check_errors,
            commands::scan_errors,
            commands::fix_errors,
            commands::ignore_errors,
            commands::reset_ignored_errors,
            commands::shapes,
            commands::add_shape,
            commands::update_shape,
            commands::delete_shape,
            commands::sparklines,
            commands::sparkline_groups,
            commands::add_sparklines,
            commands::update_sparkline_group,
            commands::delete_sparklines,
            commands::slicers,
            commands::add_slicer,
            commands::add_pivot_slicer,
            commands::update_slicer,
            commands::delete_slicer,
            commands::slicer_select,
            commands::pivot_date_fields,
            commands::add_timeline,
            commands::timeline_select,
            commands::add_data_table,
            commands::delete_data_table,
            commands::data_table_at,
            commands::scenarios,
            commands::set_scenario,
            commands::delete_scenario,
            commands::show_scenario,
            commands::scenario_summary,
            inspect_commands::inspect_document,
            inspect_commands::remove_inspected,
            group_commands::group_edit,
            group_commands::group_tabs,
            watch_commands::watches,
            watch_commands::add_watches,
            watch_commands::delete_watches,
            watch_commands::forecast_info,
            watch_commands::forecast_sheet,
            commands::protect_book,
            commands::set_date1904,
            commands::set_iteration,
            commands::relationships,
            selection_commands::clear_ranges,
            selection_commands::insert_checkboxes,
            selection_commands::toggle_checkboxes,
            selection_commands::go_to_special,
            selection_commands::format_ranges,
            selection_commands::cell_style_gallery,
            selection_commands::apply_cell_style,
            selection_commands::create_cell_style,
            selection_commands::update_cell_style,
            selection_commands::rename_cell_style,
            selection_commands::delete_cell_style,
            selection_commands::fill_ranges,
            selection_commands::selection_stats_of,
            selection_commands::edit_lines,
            selection_commands::move_cells,
            selection_commands::insert_copied,
            selection_commands::edit_table_lines,
            selection_commands::copy_ranges,
            selection_commands::add_conditional_format_to,
            selection_commands::set_validation_of,
            compare_commands::compare_workbooks,
            compare_commands::compare_export,
            compare_commands::compare_cells,
            compare_commands::compare_close,
            compare_commands::audit_formulas,
            commands::suggest_relationships,
            commands::add_relationship,
            commands::delete_relationship,
            commands::measures,
            commands::save_measure,
            commands::delete_measure,
            commands::measure_preview,
            commands::preview_data_file,
            commands::unprotect_book,
            commands::custom_views,
            commands::add_custom_view,
            commands::delete_custom_view,
            commands::show_custom_view,
            commands::charts,
            commands::add_chart,
            commands::update_chart,
            commands::delete_chart,
            commands::chart_data,
            commands::conditional_formats,
            commands::add_conditional_format,
            commands::delete_conditional_format,
            commands::clear_conditional_formats,
            commands::paste_special,
            commands::paste_table,
            commands::paint_format,
            commands::pivot_fields,
            commands::pivot_field_values,
            ai_commands::ai_models,
            ai_commands::ai_ask,
            commands::list_pivots,
            commands::dashboards,
            commands::move_dashboard,
            commands::save_dashboard,
            commands::delete_dashboard,
            commands::dashboard_view,
            commands::dashboard_filter_columns,
            commands::dashboard_filter_values,
            commands::quality_rules,
            commands::set_quality_rules,
            commands::pivot_at,
            commands::save_pivot,
            commands::check_pivot_calculated,
            commands::refresh_pivots,
            commands::delete_pivot,
            commands::pivot_cell,
            commands::pivot_toggles,
            commands::set_pivot_collapsed,
            commands::drill_pivot,
            commands::sort_range,
            commands::toggle_auto_filter,
            commands::auto_filter,
            commands::set_filter_column,
            commands::clear_filters,
            commands::apply_filter,
            commands::filter_values,
            commands::filter_colors,
            commands::range_colors,
            commands::text_to_columns,
            commands::remove_duplicates,
            commands::validation_at,
            commands::set_validation,
            commands::clear_validation,
            commands::validate_input,
            commands::formula_problem,
            commands::list_items,
            commands::flash_fill,
            commands::replace_all,
            commands::replace_in_cell,
            commands::names,
            commands::add_name,
            commands::update_name,
            commands::delete_name,
            commands::link_at,
            commands::set_link,
            commands::delete_link,
            commands::goal_seek,
            solver_commands::solver_model,
            solver_commands::set_solver_model,
            solver_commands::solve_model,
            solver_commands::keep_solution,
            commands::open_link,
            commands::print_page,
            commands::save_png,
            commands::outline,
            commands::group,
            commands::ungroup,
            commands::clear_outline,
            commands::toggle_group,
            commands::show_outline_level,
            commands::subtotal,
            commands::remove_subtotals,
            commands::tables_on,
            commands::create_table,
            commands::update_table,
            commands::convert_table_to_range,
            commands::protection,
            commands::protect_sheet,
            commands::unprotect_sheet,
            commands::set_locked,
            commands::page_setup,
            commands::set_page_setup,
            commands::page_view,
            commands::set_page_view,
            commands::insert_page_break,
            commands::remove_page_break,
            commands::reset_page_breaks,
        ])
        .build(tauri::generate_context!())
        .expect("CellX를 실행하지 못했습니다")
        .run(|app, event| {
            // A clean exit leaves no recovery file behind.
            if let tauri::RunEvent::Exit = event {
                if let Some(book) = app.try_state::<commands::AppState>() {
                    book.0.close();
                }
                if let Some(r) = app.try_state::<recovery::RecoveryState>() {
                    if let Ok(mut r) = r.0.lock() {
                        r.finish();
                    }
                }
            }
        });
}
