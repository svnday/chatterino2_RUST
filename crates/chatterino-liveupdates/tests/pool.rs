//! The pool against a local WebSocket server.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use chatterino_liveupdates::{BttvLiveUpdates, bttv};

/// Accepts connections; forwards each received text with the connection
/// number, and lets the test send to the latest connection or drop it.
async fn server() -> (
    String,
    mpsc::UnboundedReceiver<(usize, String)>,
    mpsc::UnboundedSender<Option<String>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (seen_tx, seen) = mpsc::unbounded_channel();
    let (send, mut send_rx) = mpsc::unbounded_channel::<Option<String>>();
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            n += 1;
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            loop {
                tokio::select! {
                    msg = ws.next() => match msg {
                        Some(Ok(Message::Text(t))) => { let _ = seen_tx.send((n, t.to_string())); }
                        Some(Ok(_)) => {}
                        _ => break,
                    },
                    out = send_rx.recv() => match out {
                        Some(Some(text)) => { ws.send(Message::text(text)).await.unwrap(); }
                        // Drop the connection.
                        Some(None) | None => break,
                    },
                }
            }
        }
    });
    (url, seen, send)
}

async fn next<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("timed out")
        .expect("closed")
}

#[tokio::test]
async fn subscribes_receives_and_resubscribes_after_a_drop() {
    let (url, mut seen, send) = server().await;
    let (bttv, mut events) = BttvLiveUpdates::start(&url);
    bttv.join_channel("11", "");
    bttv.join_channel("11", ""); // only once

    let mut first: Vec<String> = vec![next(&mut seen).await.1, next(&mut seen).await.1];
    first.sort();
    assert!(first[0].contains("broadcast_me"), "{first:?}");
    assert!(first[1].contains("join_channel") && first[1].contains("twitch:11"));

    send.send(Some(
        r#"{"name":"emote_delete","data":{"channel":"twitch:11","emoteId":"e1"}}"#.into(),
    ))
    .unwrap();
    assert_eq!(
        next(&mut events).await,
        bttv::Event::EmoteRemoved {
            channel_id: "11".into(),
            emote_id: "e1".into()
        }
    );

    // The server drops us: we reconnect and subscribe again.
    send.send(None).unwrap();
    let (conn, text) = next(&mut seen).await;
    assert_eq!(conn, 2);
    let (_, text2) = next(&mut seen).await;
    let both = format!("{text}{text2}");
    assert!(
        both.contains("join_channel") && both.contains("broadcast_me"),
        "{both}"
    );

    bttv.part_channel("11");
    let (_, text) = next(&mut seen).await;
    assert!(text.contains("part_channel"), "{text}");
}
