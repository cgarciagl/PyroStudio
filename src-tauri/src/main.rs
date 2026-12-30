// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // A browser starts this same executable to hand over a query (see browser_link.rs).
    let first_argument = std::env::args().nth(1);
    if pyro_studio_lib::browser_link::is_host_call(first_argument.as_deref()) {
        pyro_studio_lib::browser_link::run_host(&first_argument.unwrap_or_default());
        return;
    }
    pyro_studio_lib::run()
}
