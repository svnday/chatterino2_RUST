//! A Twitch IRC client over WebSocket that keeps itself connected.
//!
//! The client runs as a tokio task. You talk to it through a cloneable
//! [`TwitchClient`] handle and receive [`ClientEvent`]s on a channel, which
//! keeps it easy to drive from a GUI thread.

use std::collections::{BTreeSet, VecDeque};
use std::time::Duration;

use chatterino_irc::IrcMessage;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::events::TwitchEvent;

/// Twitch's WebSocket IRC endpoint.
pub const TWITCH_IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

/// How the client logs in.
#[derive(Clone, PartialEq, Eq)]
pub enum Credentials {
    /// Read-only access as a random `justinfanNNNN` user.
    Anonymous,
    /// A logged-in user. `token` is the OAuth access token without `oauth:`.
    OAuth { login: String, token: String },
}

impl std::fmt::Debug for Credentials {
    // Never print the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Anonymous => f.write_str("Anonymous"),
            Self::OAuth { login, .. } => f
                .debug_struct("OAuth")
                .field("login", login)
                .finish_non_exhaustive(),
        }
    }
}

/// Settings for [`TwitchClient::connect`].
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub url: String,
    pub credentials: Credentials,
    /// Minimum delay between JOINs. Twitch allows 20 joins per 10 seconds
    /// for normal accounts, so the default is 500 ms.
    pub join_interval: Duration,
    /// How often we send our own PING to detect dead connections.
    pub ping_interval: Duration,
    /// How long to wait for a PONG before reconnecting.
    pub pong_timeout: Duration,
    /// Longest wait between reconnect attempts.
    pub max_backoff: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            url: TWITCH_IRC_URL.to_owned(),
            credentials: Credentials::Anonymous,
            join_interval: Duration::from_millis(500),
            ping_interval: Duration::from_secs(60),
            pong_timeout: Duration::from_secs(10),
            max_backoff: Duration::from_secs(60),
        }
    }
}

/// Something that happened on the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // Moved through a channel once; boxing buys nothing.
pub enum ClientEvent {
    /// Logged in and ready (Twitch sent the `001` welcome).
    Connected { login: String },
    /// The connection dropped; the client will retry after `retry_in`.
    Disconnected { reason: String, retry_in: Duration },
    /// Twitch rejected the credentials. The client stops.
    AuthFailed { reason: String },
    /// A chat event.
    Event(TwitchEvent),
}

/// Errors from [`TwitchClient`] methods.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error("the client task has stopped")]
    Closed,
    #[error("sending messages requires logging in")]
    NotLoggedIn,
}

#[derive(Debug)]
enum Command {
    Join(String),
    Part(String),
    Send(IrcMessage),
    Shutdown,
}

/// A handle to a running client. Cloning it gives another handle to the
/// same connection. The connection closes when every handle is dropped or
/// [`TwitchClient::shutdown`] is called.
#[derive(Debug, Clone)]
pub struct TwitchClient {
    commands: mpsc::UnboundedSender<Command>,
    anonymous: bool,
}

impl TwitchClient {
    /// Starts the client on the current tokio runtime and returns a handle
    /// plus the receiver for its events.
    pub fn connect(config: ClientConfig) -> (Self, mpsc::UnboundedReceiver<ClientEvent>) {
        install_crypto_provider();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let anonymous = config.credentials == Credentials::Anonymous;
        tokio::spawn(run(config, cmd_rx, event_tx));
        (
            Self {
                commands: cmd_tx,
                anonymous,
            },
            event_rx,
        )
    }

    /// Joins a channel. Channels are remembered and re-joined on reconnect.
    pub fn join(&self, channel: &str) -> Result<(), ClientError> {
        self.command(Command::Join(normalize_channel(channel)))
    }

    /// Leaves a channel.
    pub fn part(&self, channel: &str) -> Result<(), ClientError> {
        self.command(Command::Part(normalize_channel(channel)))
    }

    /// Sends a chat message to a channel.
    pub fn send_message(&self, channel: &str, text: &str) -> Result<(), ClientError> {
        self.send_privmsg(channel, text, None)
    }

    /// Sends a chat message as a reply to `parent_message_id`.
    pub fn reply(
        &self,
        channel: &str,
        parent_message_id: &str,
        text: &str,
    ) -> Result<(), ClientError> {
        self.send_privmsg(channel, text, Some(parent_message_id))
    }

    /// Sends a raw IRC message. Use with care.
    pub fn send_raw(&self, msg: IrcMessage) -> Result<(), ClientError> {
        self.command(Command::Send(msg))
    }

    /// Closes the connection and stops the client task.
    pub fn shutdown(&self) {
        let _ = self.commands.send(Command::Shutdown);
    }

    fn send_privmsg(
        &self,
        channel: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<(), ClientError> {
        if self.anonymous {
            return Err(ClientError::NotLoggedIn);
        }
        // IRC lines can't contain line breaks.
        let text = text.replace(['\r', '\n'], " ");
        let mut msg = IrcMessage::new(
            "PRIVMSG",
            [format!("#{}", normalize_channel(channel)), text],
        );
        if let Some(parent) = reply_to {
            msg.tags.insert("reply-parent-msg-id", parent);
        }
        self.command(Command::Send(msg))
    }

    fn command(&self, cmd: Command) -> Result<(), ClientError> {
        self.commands.send(cmd).map_err(|_| ClientError::Closed)
    }
}

/// rustls needs a process-wide crypto provider for `wss://`. Install `ring`
/// unless the application already installed one, so the client keeps working
/// even if another dependency later enables a second provider. `ring` is used
/// over `aws-lc-rs` because it builds on Windows without CMake or NASM.
#[allow(deprecated)] // rustls marks ring as lacking post-quantum key exchange.
pub(crate) fn install_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Losing a race with another installer is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

fn normalize_channel(channel: &str) -> String {
    channel.trim().trim_start_matches('#').to_lowercase()
}

/// Why a single connection ended.
enum SessionEnd {
    /// Reconnect after the usual backoff.
    Dropped(String),
    /// Twitch asked us to reconnect; do it right away.
    Reconnect,
    AuthFailed(String),
    /// The user asked to stop, or every handle was dropped.
    Shutdown,
}

/// State that survives reconnects.
struct State {
    channels: BTreeSet<String>,
}

async fn run(
    config: ClientConfig,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<ClientEvent>,
) {
    let mut state = State {
        channels: BTreeSet::new(),
    };
    let mut failures: u32 = 0;
    loop {
        let (end, welcomed) = session(&config, &mut state, &mut commands, &events).await;
        if welcomed {
            failures = 0;
        }
        let reason = match end {
            SessionEnd::Shutdown => return,
            SessionEnd::AuthFailed(reason) => {
                let _ = events.send(ClientEvent::AuthFailed { reason });
                return;
            }
            SessionEnd::Reconnect => {
                tracing::info!("server requested reconnect");
                continue;
            }
            SessionEnd::Dropped(reason) => reason,
        };

        let retry_in = backoff(failures, config.max_backoff);
        failures = failures.saturating_add(1);
        tracing::warn!(%reason, ?retry_in, "disconnected");
        if events
            .send(ClientEvent::Disconnected { reason, retry_in })
            .is_err()
        {
            return;
        }

        // Keep handling commands while we wait so joins are not lost.
        let wake = sleep(retry_in);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                () = &mut wake => break,
                cmd = commands.recv() => match cmd {
                    None | Some(Command::Shutdown) => return,
                    Some(Command::Join(c)) => { state.channels.insert(c); }
                    Some(Command::Part(c)) => { state.channels.remove(&c); }
                    Some(Command::Send(_)) => tracing::warn!("dropping message sent while disconnected"),
                },
            }
        }
    }
}

/// Exponential backoff with jitter: about 1s, 2s, 4s ... capped at `max`.
fn backoff(failures: u32, max: Duration) -> Duration {
    let base = Duration::from_secs(1).saturating_mul(1 << failures.min(10));
    let base = base.min(max);
    let jitter = Duration::from_millis(fastrand::u64(0..=base.as_millis() as u64 / 4));
    (base + jitter).min(max)
}

/// Runs one connection until it ends. Returns how it ended and whether we
/// got as far as the welcome message.
async fn session(
    config: &ClientConfig,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<ClientEvent>,
) -> (SessionEnd, bool) {
    let mut welcomed = false;
    let end = session_inner(config, state, commands, events, &mut welcomed).await;
    (end, welcomed)
}

async fn session_inner(
    config: &ClientConfig,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<ClientEvent>,
    welcomed: &mut bool,
) -> SessionEnd {
    let ws = match tokio_tungstenite::connect_async(config.url.as_str()).await {
        Ok((ws, _)) => ws,
        Err(err) => return SessionEnd::Dropped(format!("connect failed: {err}")),
    };
    let (mut sink, mut stream) = ws.split();

    let (login, pass) = match &config.credentials {
        Credentials::Anonymous => (format!("justinfan{}", fastrand::u32(10_000..100_000)), None),
        Credentials::OAuth { login, token } => (
            login.to_lowercase(),
            Some(format!("oauth:{}", token.trim_start_matches("oauth:"))),
        ),
    };

    let mut handshake = vec![IrcMessage::new(
        "CAP",
        [
            "REQ",
            "twitch.tv/tags twitch.tv/commands twitch.tv/membership",
        ],
    )];
    if let Some(pass) = pass {
        handshake.push(IrcMessage::new("PASS", [pass]));
    }
    handshake.push(IrcMessage::new("NICK", [login.clone()]));
    for msg in handshake {
        if let Err(err) = sink.send(WsMessage::text(msg.to_string())).await {
            return SessionEnd::Dropped(format!("send failed: {err}"));
        }
    }

    let mut pending_joins: VecDeque<String> = VecDeque::new();
    let mut join_tick = interval(config.join_interval);
    join_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut ping_tick = interval(config.ping_interval);
    ping_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping_tick.reset(); // don't ping immediately
    let mut pong_deadline: Option<Instant> = None;

    loop {
        // Messages to write this iteration.
        let mut outgoing: Vec<IrcMessage> = Vec::new();

        tokio::select! {
            frame = stream.next() => {
                let text = match frame {
                    None => return SessionEnd::Dropped("connection closed".into()),
                    Some(Err(err)) => return SessionEnd::Dropped(format!("read failed: {err}")),
                    Some(Ok(WsMessage::Text(text))) => text,
                    Some(Ok(WsMessage::Close(frame))) => {
                        return SessionEnd::Dropped(format!("closed by server: {frame:?}"));
                    }
                    Some(Ok(_)) => continue,
                };
                // One WebSocket frame can carry several IRC lines.
                for line in text.split("\r\n").filter(|l| !l.is_empty()) {
                    let msg = match IrcMessage::parse(line) {
                        Ok(msg) => msg,
                        Err(err) => {
                            tracing::warn!(%err, line, "unparseable line");
                            continue;
                        }
                    };
                    match msg.command.as_str() {
                        "PING" => {
                            outgoing.push(IrcMessage::new("PONG", msg.params.clone()));
                            continue;
                        }
                        "PONG" => {
                            pong_deadline = None;
                            continue;
                        }
                        "001" => {
                            *welcomed = true;
                            pending_joins = state.channels.iter().cloned().collect();
                            if events.send(ClientEvent::Connected { login: login.clone() }).is_err() {
                                return SessionEnd::Shutdown;
                            }
                            continue;
                        }
                        "NOTICE" if !*welcomed && is_auth_failure(&msg) => {
                            return SessionEnd::AuthFailed(msg.trailing().unwrap_or_default().to_owned());
                        }
                        _ => {}
                    }
                    let event = TwitchEvent::from_irc(msg);
                    if event == TwitchEvent::Reconnect {
                        return SessionEnd::Reconnect;
                    }
                    if events.send(ClientEvent::Event(event)).is_err() {
                        return SessionEnd::Shutdown;
                    }
                }
            }
            cmd = commands.recv() => match cmd {
                None | Some(Command::Shutdown) => {
                    let _ = sink.send(WsMessage::Close(None)).await;
                    return SessionEnd::Shutdown;
                }
                Some(Command::Join(channel)) => {
                    if state.channels.insert(channel.clone()) && *welcomed {
                        pending_joins.push_back(channel);
                    }
                }
                Some(Command::Part(channel)) => {
                    if state.channels.remove(&channel) {
                        pending_joins.retain(|c| *c != channel);
                        if *welcomed {
                            outgoing.push(IrcMessage::new("PART", [format!("#{channel}")]));
                        }
                    }
                }
                Some(Command::Send(msg)) => {
                    if *welcomed {
                        outgoing.push(msg);
                    } else {
                        tracing::warn!("dropping message sent before login finished");
                    }
                }
            },
            _ = join_tick.tick(), if !pending_joins.is_empty() => {
                if let Some(channel) = pending_joins.pop_front() {
                    outgoing.push(IrcMessage::new("JOIN", [format!("#{channel}")]));
                }
            }
            _ = ping_tick.tick() => {
                if pong_deadline.is_none() {
                    outgoing.push(IrcMessage::new("PING", ["chatterino"]));
                    pong_deadline = Some(Instant::now() + config.pong_timeout);
                }
            }
            () = sleep_until(pong_deadline.unwrap_or_else(far_future)), if pong_deadline.is_some() => {
                return SessionEnd::Dropped("ping timeout".into());
            }
        }

        for msg in outgoing {
            tracing::trace!(%msg, "send");
            if let Err(err) = sink.send(WsMessage::text(msg.to_string())).await {
                return SessionEnd::Dropped(format!("send failed: {err}"));
            }
        }
    }
}

fn is_auth_failure(msg: &IrcMessage) -> bool {
    let text = msg.trailing().unwrap_or_default();
    text.contains("Login authentication failed") || text.contains("Improperly formatted auth")
}

fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(86_400 * 365)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let max = Duration::from_secs(60);
        let first = backoff(0, max);
        assert!(first >= Duration::from_secs(1) && first <= Duration::from_millis(1250));
        let fourth = backoff(3, max);
        assert!(fourth >= Duration::from_secs(8) && fourth <= Duration::from_secs(10));
        assert_eq!(backoff(30, max), max);
    }

    #[test]
    fn normalizes_channels() {
        assert_eq!(normalize_channel(" #Pajlada "), "pajlada");
    }

    #[test]
    fn debug_hides_token() {
        let creds = Credentials::OAuth {
            login: "me".into(),
            token: "secret".into(),
        };
        assert!(!format!("{creds:?}").contains("secret"));
    }
}
