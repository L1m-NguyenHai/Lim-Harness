#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started by Chrome or Edge for the extension: pass its messages on and leave.
    if lim_harness_lib::native_host() {
        return;
    }
    lim_harness_lib::run();
}

