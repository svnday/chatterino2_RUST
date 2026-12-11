//! A tiny offline stand-in for Twitch chat, for developing the UI without a
//! network connection.
//!
//! ```sh
//! cargo run -p chatterino-twitch --example fake_twitch
//! # then, in another terminal:
//! CHATTERINO_IRC_URL=ws://127.0.0.1:6680 cargo run -p chatterino-app -- demo
//! ```
//!
//! It answers the login, and for every channel joined it plays a short loop
//! of sample messages, subs, timeouts and deletions. Like Twitch, a message
//! sent on one connection is delivered to every connection in that channel,
//! including the sender's other (read) connection, and the sender gets a
//! `USERSTATE` back.

use std::collections::HashSet;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

const USERS: [(&str, &str, &str); 6] = [
    ("Pajlada", "#1E90FF", "broadcaster/1,subscriber/12"),
    ("ModGuy", "#00FF7F", "moderator/1,subscriber/6"),
    ("VipFriend", "#FF69B4", "vip/1"),
    ("lurker42", "", ""),
    ("DarkBlueName", "#0000AA", "subscriber/3"),
    ("Chatter", "#DAA520", ""),
];

const LINES: [&str; 8] = [
    "hello chat",
    "this is the Rust rebuild of Chatterino",
    "\u{1}ACTION waves\u{1}",
    "long message to check wrapping: Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.",
    "Kappa Keepo",
    "unicode works too: 日本語 👋 émotes",
    "gg",
    "what game is this?",
];

#[tokio::main]
async fn main() {
    let listener = TcpListener::bind("127.0.0.1:6680")
        .await
        .expect("port 6680 in use");
    println!("fake Twitch chat on ws://127.0.0.1:6680");
    // (channel, line) for every chat message anyone sends.
    let (chat_tx, _) = broadcast::channel::<(String, String)>(256);
    loop {
        let (tcp, _) = listener.accept().await.unwrap();
        let chat_tx = chat_tx.clone();
        let mut chat_rx = chat_tx.subscribe();
        tokio::spawn(async move {
            let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else {
                return;
            };
            let (mut tx, mut rx) = ws.split();
            let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            tokio::spawn(async move {
                while let Some(line) = out_rx.recv().await {
                    if tx.send(Message::text(format!("{line}\r\n"))).await.is_err() {
                        break;
                    }
                }
            });
            let mut nick = String::new();
            let mut joined = HashSet::new();
            loop {
                let text = tokio::select! {
                    frame = rx.next() => match frame {
                        Some(Ok(Message::Text(text))) => text,
                        _ => break,
                    },
                    chat = chat_rx.recv() => {
                        if let Ok((channel, line)) = chat
                            && joined.contains(&channel)
                        {
                            let _ = out_tx.send(line);
                        }
                        continue;
                    }
                };
                for line in text.lines() {
                    if let Some(n) = line.strip_prefix("NICK ") {
                        nick = n.to_owned();
                        let _ = out_tx.send(format!(":tmi.twitch.tv 001 {nick} :Welcome, GLHF!"));
                    } else if let Some(pong) = line.strip_prefix("PING ") {
                        let _ = out_tx.send(format!("PONG {pong}"));
                    } else if let Some(rest) = line.split_once("PRIVMSG #").map(|(_, r)| r) {
                        println!("received: {line}");
                        let (channel, text) = rest.split_once(' ').unwrap_or((rest, ""));
                        let text = text.strip_prefix(':').unwrap_or(text);
                        let badges = if channel == nick { "broadcaster/1" } else { "" };
                        let _ = out_tx.send(format!(
                            "@badges={badges};mod=0 :tmi.twitch.tv USERSTATE #{channel}"
                        ));
                        let _ = chat_tx.send((
                            channel.to_owned(),
                            format!(
                                "@badges={badges};color=#9ACD32;display-name={nick};id=own{};tmi-sent-ts={} :{nick}!{nick}@{nick}.tmi.twitch.tv PRIVMSG #{channel} :{text}",
                                fastrand::u32(..),
                                now_ms()
                            ),
                        ));
                    } else if let Some(channel) = line.strip_prefix("JOIN #") {
                        joined.insert(channel.to_owned());
                        tokio::spawn(play(channel.to_owned(), out_tx.clone()));
                    }
                }
            }
        });
    }
}

async fn play(channel: String, out: tokio::sync::mpsc::UnboundedSender<String>) {
    let send = |line: String| out.send(line).is_ok();
    send(format!(
        "@room-id=1;slow=0;subs-only=0;emote-only=0 :tmi.twitch.tv ROOMSTATE #{channel}"
    ));
    for i in 0usize.. {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let (name, color, badges) = USERS[i % USERS.len()];
        let login = name.to_lowercase();
        let text = LINES[i % LINES.len()];
        let emotes = if text.starts_with("Kappa") {
            "25:0-4/1902:6-10"
        } else {
            ""
        };
        let ok = match i % 13 {
            5 => send(format!(
                "@msg-id=resub;system-msg={name}\\ssubscribed\\sat\\sTier\\s1.\\sThey've\\ssubscribed\\sfor\\s7\\smonths!;display-name={name};login={login};color={color};badges={badges} :tmi.twitch.tv USERNOTICE #{channel} :7 months already"
            )),
            9 => send(format!(
                "@ban-duration=600 :tmi.twitch.tv CLEARCHAT #{channel} :lurker42"
            )),
            11 => send(format!(
                "@msg-id=slow_on :tmi.twitch.tv NOTICE #{channel} :This room is now in slow mode."
            )),
            _ => send(format!(
                "@id=m{i};display-name={name};color={color};badges={badges};emotes={emotes};tmi-sent-ts={} :{login}!{login}@{login}.tmi.twitch.tv PRIVMSG #{channel} :{text}",
                now_ms()
            )),
        };
        if !ok {
            return;
        }
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
}
