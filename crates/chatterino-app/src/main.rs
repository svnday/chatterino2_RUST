//! Chatterino, rebuilt in Rust with egui.
//!
//! ```sh
//! cargo run -p chatterino-app
//! ```
//!
//! Channel names given as arguments are opened as tabs. To chat, set
//! `TWITCH_LOGIN` and `TWITCH_TOKEN` before starting; without them the app
//! reads chat anonymously. `CHATTERINO_IRC_URL` points the app at another
//! server, such as the offline fake from
//! `cargo run -p chatterino-twitch --example fake_twitch`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chat_view;

use chatterino_twitch::{ClientConfig, Credentials, TwitchClient};

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "chatterino_twitch=warn".into()),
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
    let _guard = runtime.enter();

    let credentials = match (std::env::var("TWITCH_LOGIN"), std::env::var("TWITCH_TOKEN")) {
        (Ok(login), Ok(token)) if !login.is_empty() && !token.is_empty() => {
            Credentials::OAuth { login, token }
        }
        _ => Credentials::Anonymous,
    };
    let login = match &credentials {
        Credentials::OAuth { login, .. } => Some(login.to_lowercase()),
        Credentials::Anonymous => None,
    };
    let mut config = ClientConfig {
        credentials,
        ..ClientConfig::default()
    };
    if let Ok(url) = std::env::var("CHATTERINO_IRC_URL") {
        config.url = url;
    }
    let (client, events) = TwitchClient::connect(config);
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
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = cc.egui_ctx.clone();
            // Forward client events to the UI thread and wake it up.
            tokio::spawn(async move {
                let mut events = events;
                while let Some(event) = events.recv().await {
                    if tx.send(event).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            Ok(Box::new(app::ChatterinoApp::new(
                cc,
                client,
                rx,
                login,
                &extra_channels,
            )))
        }),
    )
}
