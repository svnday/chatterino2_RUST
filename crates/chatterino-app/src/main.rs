//! Chatterino, rebuilt in Rust with egui.
//!
//! ```sh
//! cargo run -p chatterino-app
//! ```
//!
//! Channel names given as arguments are opened as tabs. Log in from the
//! account button in the top right; the token is kept in the OS keychain.
//! `TWITCH_LOGIN`/`TWITCH_TOKEN`, if set, override the saved account.
//! `CHATTERINO_IRC_URL` points the app at another server, such as the
//! offline fake from `cargo run -p chatterino-twitch --example fake_twitch`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod app;
mod chat_view;
mod emote_popup;
mod emotes;
mod fonts;
mod images;
mod settings_dialog;
mod split_input;
mod twitch_services;
mod user_card;

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "chatterino_twitch=warn,chatterino=warn".into()),
        )
        .init();

    // Networking runs on a tokio runtime in the background; egui owns the
    // main thread.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .thread_name("chatterino-net")
        .build()
        .expect("failed to start the network runtime");
    let handle = runtime.handle().clone();
    let extra_channels: Vec<String> = std::env::args().skip(1).collect();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Chatterino")
            .with_inner_size([420.0, 640.0])
            .with_min_inner_size([240.0, 200.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Chatterino",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::ChatterinoApp::new(
                cc,
                handle,
                &extra_channels,
            )))
        }),
    )
}
