//! Twitch EventSub over WebSocket.
//!
//! Ported from `providers/twitch/eventsub/Controller.cpp` (subscription
//! states, retries with a 500 ms to 16 s backoff plus jitter, resubscribing
//! after a lost connection, following `session_reconnect`),
//! `eventsub/Connection.cpp` (session ID, one Twitch user per connection)
//! and `lib/twitch-eventsub-ws` `Session` (message types, keepalive
//! timeout of twice what Twitch announces).
//!
//! The caller says which subscriptions it wants with
//! [`EventSub::subscribe`] and [`EventSub::unsubscribe`]; notifications
//! arrive on the receiver returned by [`EventSub::start`].

mod protocol;

use std::collections::BTreeMap;
use std::time::Duration;

use chatterino_helix::{ErrorKind, Helix, SubscriptionRequest};
use futures_util::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as WsMessage;

pub use protocol::{Frame, Notification, parse};

/// `getEventSubHost()`.
pub const URL: &str = "wss://eventsub.wss.twitch.tv/ws";

/// `ExponentialBackoff<6>{500ms}`: 0.5, 1, 2, 4, 8, 16 s.
#[derive(Debug, Clone, Default)]
struct Backoff {
    step: u32,
}

impl Backoff {
    const STEPS: u32 = 6;

    fn next(&mut self) -> Duration {
        let delay = Duration::from_millis(500) * 2u32.pow(self.step);
        if self.step + 1 < Self::STEPS {
            self.step += 1;
        }
        delay
    }

    fn reset(&mut self) {
        self.step = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Subscribing,
    Retrying,
    Subscribed,
    Failed,
}

#[derive(Debug)]
struct Subscription {
    state: State,
    id: Option<String>,
    backoff: Backoff,
    retry_at: Option<Instant>,
}

enum Command {
    Subscribe(SubscriptionRequest),
    Unsubscribe(SubscriptionRequest),
}

enum Internal {
    Frame {
        generation: u64,
        frame: Frame,
    },
    Closed {
        generation: u64,
    },
    Subscribed {
        request: SubscriptionRequest,
        session_id: String,
        result: Result<String, chatterino_helix::Error>,
    },
}

/// A handle to the EventSub task. Cheap to clone.
#[derive(Clone)]
pub struct EventSub {
    tx: UnboundedSender<Command>,
}

impl EventSub {
    /// Starts the EventSub task. Must be called inside a tokio runtime.
    pub fn start(url: &str, helix: Helix) -> (Self, UnboundedReceiver<Notification>) {
        chatterino_twitch::install_crypto_provider();
        let (tx, rx) = unbounded_channel();
        let (out, notifications) = unbounded_channel();
        let (internal_tx, internal_rx) = unbounded_channel();
        let controller = Controller {
            url: url.to_owned(),
            helix,
            subscriptions: BTreeMap::new(),
            connection: None,
            generation: 0,
            out,
            internal: internal_tx,
        };
        tokio::spawn(controller.run(rx, internal_rx));
        (Self { tx }, notifications)
    }

    /// `Controller::subscribe`. Subscribing twice is the same as once.
    pub fn subscribe(&self, request: SubscriptionRequest) {
        let _ = self.tx.send(Command::Subscribe(request));
    }

    /// Drops a subscription (`SubscriptionHandle` going away).
    pub fn unsubscribe(&self, request: SubscriptionRequest) {
        let _ = self.tx.send(Command::Unsubscribe(request));
    }
}

struct Connection {
    generation: u64,
    session_id: Option<String>,
    /// `Connection::twitchUserID`: whose subscriptions it carries.
    owner: Option<String>,
    keepalive: Option<Duration>,
    received: bool,
    keepalive_at: Option<Instant>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

struct Controller {
    url: String,
    helix: Helix,
    subscriptions: BTreeMap<SubscriptionRequest, Subscription>,
    connection: Option<Connection>,
    generation: u64,
    out: UnboundedSender<Notification>,
    internal: UnboundedSender<Internal>,
}

impl Controller {
    async fn run(
        mut self,
        mut commands: UnboundedReceiver<Command>,
        mut internal: UnboundedReceiver<Internal>,
    ) {
        loop {
            let deadline = self.next_deadline();
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Command::Subscribe(request)) => self.add(request),
                    Some(Command::Unsubscribe(request)) => self.remove(&request),
                    None => return,
                },
                Some(event) = internal.recv() => self.handle(event),
                () = sleep_until(deadline) => self.on_timer(),
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let retries = self.subscriptions.values().filter_map(|s| s.retry_at);
        let keepalive = self.connection.as_ref().and_then(|c| c.keepalive_at);
        retries.chain(keepalive).min()
    }

    fn add(&mut self, request: SubscriptionRequest) {
        let sub = self
            .subscriptions
            .entry(request.clone())
            .or_insert(Subscription {
                state: State::Failed,
                id: None,
                backoff: Backoff::default(),
                retry_at: None,
            });
        if sub.state != State::Failed {
            return;
        }
        tracing::debug!("Set state to subscribing {request}");
        sub.state = State::Subscribing;
        sub.backoff.reset();
        self.try_subscribe(&request);
    }

    /// `Controller::removeRef` with the last reference gone.
    fn remove(&mut self, request: &SubscriptionRequest) {
        let Some(sub) = self.subscriptions.remove(request) else {
            return;
        };
        if let Some(conn) = &mut self.connection
            && !self
                .subscriptions
                .keys()
                .any(|r| Some(&r.owner_user_id) == conn.owner.as_ref())
        {
            conn.owner = None;
        }
        let Some(id) = sub.id else {
            return;
        };
        tracing::debug!("Unsubscribing from {request}");
        let helix = self.helix.clone();
        tokio::spawn(async move {
            if let Err(err) = helix.delete_eventsub_subscription(&id).await {
                tracing::warn!("An error occurred while attempting to unsubscribe: {err}");
            }
        });
    }

    /// `Controller::subscribe(request, isRetry)`.
    fn try_subscribe(&mut self, request: &SubscriptionRequest) {
        if let Some(sub) = self.subscriptions.get_mut(request) {
            sub.retry_at = None;
        }
        let viable = self.connection.as_ref().and_then(|c| {
            let session = c.session_id.as_ref()?;
            let free = c.owner.is_none() || c.owner.as_ref() == Some(&request.owner_user_id);
            free.then(|| session.clone())
        });
        if let Some(session_id) = viable {
            tracing::debug!("Make helix request for {request}");
            let (helix, tx, request) = (self.helix.clone(), self.internal.clone(), request.clone());
            tokio::spawn(async move {
                let result = helix
                    .create_eventsub_subscription(&request, &session_id)
                    .await;
                let _ = tx.send(Internal::Subscribed {
                    request,
                    session_id,
                    result,
                });
            });
            return;
        }
        if self.connection.is_none() {
            self.connect(self.url.clone());
        }
        self.retry(request);
    }

    /// `Controller::retrySubscription`.
    fn retry(&mut self, request: &SubscriptionRequest) {
        let Some(sub) = self.subscriptions.get_mut(request) else {
            return;
        };
        sub.state = State::Retrying;
        let jitter = Duration::from_millis(fastrand::u64(..256));
        sub.retry_at = Some(Instant::now() + sub.backoff.next() + jitter);
    }

    fn connect(&mut self, url: String) {
        self.generation += 1;
        let generation = self.generation;
        let tx = self.internal.clone();
        let reader = tokio::spawn(async move {
            match tokio_tungstenite::connect_async(url.as_str()).await {
                Ok((mut ws, _)) => {
                    while let Some(message) = ws.next().await {
                        let text = match message {
                            Ok(WsMessage::Text(text)) => text,
                            Ok(WsMessage::Close(_)) | Err(_) => break,
                            Ok(_) => continue,
                        };
                        match parse(&text) {
                            Some(frame) => {
                                if tx.send(Internal::Frame { generation, frame }).is_err() {
                                    return;
                                }
                            }
                            None => tracing::debug!("Unhandled EventSub message: {text}"),
                        }
                    }
                }
                Err(err) => tracing::warn!("Error in EventSub connection: {err}"),
            }
            let _ = tx.send(Internal::Closed { generation });
        });
        let owner = self.connection.as_ref().and_then(|c| c.owner.clone());
        self.connection = Some(Connection {
            generation,
            session_id: None,
            owner,
            keepalive: None,
            received: false,
            keepalive_at: None,
            reader,
        });
    }

    fn handle(&mut self, event: Internal) {
        match event {
            Internal::Frame { generation, frame } => {
                let Some(conn) = self
                    .connection
                    .as_mut()
                    .filter(|c| c.generation == generation)
                else {
                    return;
                };
                conn.received = true;
                match frame {
                    Frame::Welcome {
                        session_id,
                        keepalive_seconds,
                    } => {
                        tracing::debug!("On session welcome: {session_id}");
                        conn.session_id = Some(session_id);
                        // We're graceful with the keepalive timeout.
                        let keepalive = Duration::from_secs(keepalive_seconds.unwrap_or(60) * 2);
                        conn.keepalive = (!keepalive.is_zero()).then_some(keepalive);
                        conn.received = false;
                        conn.keepalive_at = conn.keepalive.map(|k| Instant::now() + k);
                    }
                    Frame::Keepalive | Frame::Revocation { .. } => {}
                    Frame::Reconnect { url } => {
                        // Subscriptions move with the session to the new URL.
                        if let Some(url) = url {
                            tracing::debug!("Using reconnect URL to reconnect");
                            self.connect(url);
                        } else {
                            self.lost_connection();
                        }
                    }
                    Frame::Notification(notification) => {
                        let _ = self.out.send(notification);
                    }
                }
            }
            Internal::Closed { generation } => {
                if self
                    .connection
                    .as_ref()
                    .is_some_and(|c| c.generation == generation)
                {
                    self.lost_connection();
                }
            }
            Internal::Subscribed {
                request,
                session_id,
                result,
            } => self.on_subscribe_result(request, &session_id, result),
        }
    }

    /// `Controller::reconnectConnection` without a URL: subscribe again.
    fn lost_connection(&mut self) {
        tracing::debug!("Resubscribing to topics after connection failure");
        self.connection = None;
        let requests: Vec<_> = self.subscriptions.keys().cloned().collect();
        for request in &requests {
            if let Some(sub) = self.subscriptions.get_mut(request) {
                if sub.state == State::Failed {
                    continue;
                }
                sub.id = None;
                sub.backoff.reset();
                sub.state = State::Subscribing;
            }
            self.try_subscribe(request);
        }
    }

    fn on_subscribe_result(
        &mut self,
        request: SubscriptionRequest,
        session_id: &str,
        result: Result<String, chatterino_helix::Error>,
    ) {
        let current = self
            .connection
            .as_ref()
            .and_then(|c| c.session_id.as_deref());
        let Some(sub) = self.subscriptions.get_mut(&request) else {
            // Unsubscribed while subscribing.
            if let Ok(id) = result {
                let helix = self.helix.clone();
                tokio::spawn(async move {
                    let _ = helix.delete_eventsub_subscription(&id).await;
                });
            }
            return;
        };
        match result {
            Ok(id) => {
                if current != Some(session_id) {
                    // We disconnected meanwhile; resubscribing is underway.
                    return;
                }
                tracing::debug!("Subscription success {request}");
                sub.id = Some(id);
                sub.state = State::Subscribed;
                sub.backoff.reset();
                if let Some(conn) = &mut self.connection {
                    conn.owner = Some(request.owner_user_id.clone());
                }
            }
            Err(err) => {
                let retry = match err.kind {
                    ErrorKind::NoSession => {
                        tracing::debug!("Session expired, retrying {err} {request}");
                        true
                    }
                    ErrorKind::BadRequest
                    | ErrorKind::UserNotAuthorized
                    | ErrorKind::Forbidden
                    | ErrorKind::ConflictingOperation
                    | ErrorKind::Ratelimited => {
                        tracing::debug!("{:?} {err} {request}", err.kind);
                        false
                    }
                    _ => {
                        tracing::warn!("Unhandled error, retrying subscription {err} {request}");
                        true
                    }
                };
                if retry {
                    self.retry(&request);
                } else {
                    tracing::warn!("Request {request} marked as failed");
                    sub.state = State::Failed;
                }
            }
        }
    }

    fn on_timer(&mut self) {
        let now = Instant::now();
        // Session::checkKeepalive
        if let Some(conn) = &mut self.connection
            && conn.keepalive_at.is_some_and(|t| t <= now)
        {
            if conn.received {
                conn.received = false;
                conn.keepalive_at = conn.keepalive.map(|k| now + k);
            } else {
                tracing::debug!("Keepalive timeout, closing");
                self.lost_connection();
                return;
            }
        }
        let due: Vec<_> = self
            .subscriptions
            .iter()
            .filter(|(_, s)| s.retry_at.is_some_and(|t| t <= now))
            .map(|(r, _)| r.clone())
            .collect();
        for request in due {
            tracing::debug!("Retry subscribe request for {request}");
            self.try_subscribe(&request);
        }
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_16s() {
        let mut b = Backoff::default();
        let steps: Vec<u64> = (0..8).map(|_| b.next().as_millis() as u64).collect();
        assert_eq!(steps, [500, 1000, 2000, 4000, 8000, 16000, 16000, 16000]);
        b.reset();
        assert_eq!(b.next(), Duration::from_millis(500));
    }
}
