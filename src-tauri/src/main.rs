#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    photon_login_tauri_lib::run();
}
