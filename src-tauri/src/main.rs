// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    if let Some(code) = std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(meetup_lib::native_diagnostic)
    {
        return code;
    }
    meetup_lib::run();
    std::process::ExitCode::SUCCESS
}
