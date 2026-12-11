//! Drives the client against a local fake Twitch server.

use std::time::Duration;

use chatterino_twitch::{
    ClientConfig, ClientError, ClientEvent, Credentials, TwitchClient, TwitchEvent,
};
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

type Ws = WebSocketStream<TcpStream>;

const WAIT: Duration = Duration::from_secs(5);

async fn accept(listener: &TcpListener) -> Ws {
    let (tcp, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(tcp).await.unwrap()
}

/// Reads frames until one contains a line starting with `prefix`.
async fn expect_line(ws: &mut Ws, prefix: &str) -> String {
    loop {
        let frame = timeout(WAIT, ws.next())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {prefix:?}"))
            .expect("client closed")
            .unwrap();
        if let Message::Text(text) = frame {
            for line in text.split("\r\n") {
                if line.starts_with(prefix) {
                    return line.to_owned();
                }
            }
        }
    }
}

async fn send(ws: &mut Ws, line: &str) {
    ws.send(Message::text(format!("{line}\r\n"))).await.unwrap();
}

async fn next_event(events: &mut UnboundedReceiver<ClientEvent>) -> ClientEvent {
    timeout(WAIT, events.recv()).await.unwrap().unwrap()
}

fn config(listener: &TcpListener, credentials: Credentials) -> ClientConfig {
    ClientConfig {
        url: format!("ws://{}", listener.local_addr().unwrap()),
        credentials,
        join_interval: Duration::from_millis(10),
        ..ClientConfig::default()
    }
}

#[tokio::test]
async fn anonymous_read_join_and_server_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, Credentials::Anonymous));
    client.join("#Pajlada").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "CAP REQ").await;
    let nick = expect_line(&mut ws, "NICK").await;
    assert!(nick.starts_with("NICK justinfan"), "{nick}");

    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #pajlada");

    send(&mut ws, "PING :tmi.twitch.tv").await;
    assert_eq!(expect_line(&mut ws, "PONG").await, "PONG tmi.twitch.tv");

    send(
        &mut ws,
        "@display-name=Bob;color=#FF0000 :bob!bob@bob.tmi.twitch.tv PRIVMSG #pajlada :hello",
    )
    .await;
    match next_event(&mut events).await {
        ClientEvent::Event(TwitchEvent::Message(m)) => {
            assert_eq!(m.display_name, "Bob");
            assert_eq!(m.text, "hello");
        }
        other => panic!("unexpected {other:?}"),
    }

    assert_eq!(
        client.send_message("pajlada", "hi"),
        Err(ClientError::NotLoggedIn)
    );

    // Twitch asks us to reconnect: the client should come back and rejoin.
    send(&mut ws, ":tmi.twitch.tv RECONNECT").await;
    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #pajlada");

    client.part("pajlada").unwrap();
    assert_eq!(expect_line(&mut ws, "PART").await, "PART #pajlada");

    client.shutdown();
    assert!(timeout(WAIT, events.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn oauth_login_sends_messages_and_replies() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let creds = Credentials::OAuth {
        login: "Me".into(),
        token: "abc123".into(),
    };
    let (client, mut events) = TwitchClient::connect(config(&listener, creds));

    let mut ws = accept(&listener).await;
    assert_eq!(expect_line(&mut ws, "PASS").await, "PASS oauth:abc123");
    assert_eq!(expect_line(&mut ws, "NICK").await, "NICK me");
    send(&mut ws, ":tmi.twitch.tv 001 me :Welcome, GLHF!").await;
    assert_eq!(
        next_event(&mut events).await,
        ClientEvent::Connected { login: "me".into() }
    );

    client.send_message("chan", "hello\nworld").unwrap();
    assert_eq!(
        expect_line(&mut ws, "PRIVMSG").await,
        "PRIVMSG #chan :hello world"
    );
    client.reply("chan", "parent-1", "yes").unwrap();
    assert_eq!(
        expect_line(&mut ws, "@reply-parent-msg-id").await,
        "@reply-parent-msg-id=parent-1 PRIVMSG #chan yes"
    );
}

#[tokio::test]
async fn auth_failure_stops_the_client() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let creds = Credentials::OAuth {
        login: "me".into(),
        token: "bad".into(),
    };
    let (_client, mut events) = TwitchClient::connect(config(&listener, creds));

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(
        &mut ws,
        ":tmi.twitch.tv NOTICE * :Login authentication failed",
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        ClientEvent::AuthFailed {
            reason: "Login authentication failed".into()
        }
    );
    assert!(timeout(WAIT, events.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn dropped_connection_retries_with_backoff() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, Credentials::Anonymous));
    client.join("chan").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    drop(ws);

    match next_event(&mut events).await {
        ClientEvent::Disconnected { retry_in, .. } => {
            assert!(retry_in <= Duration::from_millis(1250), "{retry_in:?}");
        }
        other => panic!("unexpected {other:?}"),
    }
    // Joined while disconnected: should be joined after the reconnect.
    client.join("other").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #chan");
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #other");
}

/// Regression test: a `wss://` URL must reach the TLS handshake instead of
/// panicking because rustls has no crypto provider.
#[tokio::test]
async fn tls_connect_does_not_panic() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("wss://localhost:{}", listener.local_addr().unwrap().port());
    let (_client, mut events) = TwitchClient::connect(ClientConfig {
        url,
        ..ClientConfig::default()
    });
    // Accept and immediately drop: the TLS handshake fails cleanly.
    let (tcp, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    drop(tcp);
    match next_event(&mut events).await {
        ClientEvent::Disconnected { reason, .. } => {
            assert!(reason.contains("connect failed"), "{reason}")
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn parses_validate_response() {
    // Shape documented at https://dev.twitch.tv/docs/authentication/validate-tokens/
    let info: chatterino_twitch::TokenInfo = serde_json::from_str(
        r#"{"client_id":"wbmytr93xzw8zbg0p1izqyzzc5mbiz","login":"twitchdev","scopes":["channel:read:subscriptions","chat:read","chat:edit"],"user_id":"141981764","expires_in":5520838}"#,
    )
    .unwrap();
    assert_eq!(info.login, "twitchdev");
    assert!(info.can_chat());
    assert_eq!(info.expires_in, Some(5_520_838));
}

#[tokio::test]
async fn sends_the_whole_message() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let creds = Credentials::OAuth {
        login: "me".into(),
        token: "abc".into(),
    };
    let (client, mut events) = TwitchClient::connect(config(&listener, creds));
    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 me :Welcome").await;
    next_event(&mut events).await;
    for text in [
        "testing rust chatterino build @iDIni OkayChamp",
        "OkayChamp",
        "a :colon in the middle",
    ] {
        client.send_message("chan", text).unwrap();
        let line = expect_line(&mut ws, "PRIVMSG").await;
        let parsed = chatterino_twitch::irc::IrcMessage::parse(&line).unwrap();
        assert_eq!(parsed.trailing(), Some(text), "sent line: {line}");
    }
}
