//! Event subscription commands: the engine's SSE fan-out forwarded to the webview over a
//! `Channel<EngineEventFrame>`.
//!
//! Architecture §2.3 / research §3.4: the shell — not the webview — owns reconnection and the
//! `Last-Event-ID` cursor. The UI receives one ordered channel of typed frames and an explicit
//! **end** when the subscription stops (the channel is dropped), so a resolved `invoke` is never
//! mistaken for "the stream finished" (the measured Tauri trap, research E42).
//!
//! Gap frames pass through unchanged as [`EngineEventFrame::Gap`]; the view-model's rule is that a
//! gap always means "refresh the affected state" (never pretend continuity).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::ipc::Channel;
use tokio::task::JoinHandle;

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::engine::{EngineClient, EngineEventFrame};
use crate::error::{ShellError, codes};

/// Reconnect delay after an SSE disconnect. The engine's own ring/replay makes a reconnect cheap and
/// lossless when the cursor is still retained; the shell retries promptly rather than waiting for the
/// supervisor (an engine restart ends the stream and the supervisor handles that case separately).
const RECONNECT_DELAY: Duration = Duration::from_millis(500);

/// `events_subscribe` request: the same filter vocabulary as `GET /v1/events`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EventsSubscribeRequest {
    /// Only stream events for this workspace (absent = the whole engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace: Option<String>,
    /// Only stream these event types (absent = all). Closed vocabulary engine-side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub types: Option<Vec<String>>,
}

/// `events_subscribe` response: the id used by `events_unsubscribe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EventsSubscribeResponse {
    /// The subscription id.
    #[ts(type = "number")]
    pub subscription_id: u64,
}

/// The set of live SSE subscriptions. One hub per app state.
#[derive(Debug, Default)]
pub struct EventHub {
    subscriptions: Mutex<HashMap<u64, JoinHandle<()>>>,
}

impl EventHub {
    /// An empty hub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register and start a subscription.
    ///
    /// The task owns the `Channel`; when the webview goes away, `send` fails and the task stops.
    /// Unsubscribing aborts the task, which drops the channel — the explicit end-of-stream signal.
    pub fn spawn(
        &self,
        id: u64,
        client: EngineClient,
        channel: Channel<EngineEventFrame>,
        request: EventsSubscribeRequest,
    ) {
        let query = query_pairs(&request);
        let handle = tokio::spawn(async move {
            let mut cursor: Option<String> = None;
            loop {
                if let Ok(mut stream) = client.open_events(&query, cursor.as_deref()).await {
                    loop {
                        match stream.next().await {
                            Ok(Some(frame)) => {
                                match &frame {
                                    EngineEventFrame::Event { event } => {
                                        cursor = Some(event.id.clone());
                                    }
                                    EngineEventFrame::Gap { gap } => {
                                        cursor = Some(gap.id.clone());
                                    }
                                }
                                if channel.send(frame).is_err() {
                                    // The webview dropped the channel: explicit end.
                                    return;
                                }
                            }
                            Ok(None) => break,
                            Err(_) => break,
                        }
                    }
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        });
        if let Ok(mut subscriptions) = self.subscriptions.lock() {
            subscriptions.insert(id, handle);
        }
    }

    /// Stop one subscription. Returns false when the id is unknown.
    pub fn unsubscribe(&self, id: u64) -> bool {
        let handle = self
            .subscriptions
            .lock()
            .ok()
            .and_then(|mut subscriptions| subscriptions.remove(&id));
        match handle {
            Some(handle) => {
                handle.abort();
                true
            }
            None => false,
        }
    }

    /// Stop every subscription (app shutdown).
    pub fn cancel_all(&self) {
        if let Ok(mut subscriptions) = self.subscriptions.lock() {
            for (_, handle) in subscriptions.drain() {
                handle.abort();
            }
        }
    }

    /// The number of live subscriptions (diagnostics).
    #[must_use]
    pub fn len(&self) -> usize {
        self.subscriptions
            .lock()
            .map(|subscriptions| subscriptions.len())
            .unwrap_or(0)
    }

    /// True when no subscription is live.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn query_pairs(request: &EventsSubscribeRequest) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Some(workspace) = &request.workspace {
        pairs.push(("workspace".to_string(), workspace.clone()));
    }
    if let Some(types) = &request.types
        && !types.is_empty()
    {
        // The query wire form is a comma-separated list (serde_urlencoded cannot build a Vec from
        // repeated parameters — schema revision 3).
        pairs.push(("types".to_string(), types.join(",")));
    }
    pairs
}

/// `events_subscribe` — start forwarding the engine's SSE stream to this channel.
#[tauri::command]
pub async fn events_subscribe(
    state: State<'_, AppState>,
    channel: Channel<EngineEventFrame>,
    request: EventsSubscribeRequest,
) -> CommandResult<EventsSubscribeResponse> {
    if let Some(workspace) = &request.workspace
        && codedon_model::WorkspaceId::parse(workspace).is_err()
    {
        return Err(
            ShellError::new(codes::INVALID_ARGUMENT, "`workspace` is not a workspace id")
                .with_details(serde_json::json!({ "field": "workspace" })),
        );
    }
    if let Some(types) = &request.types {
        for event_type in types {
            if codedon_model::EventType::parse(event_type).is_err() {
                return Err(ShellError::new(
                    codes::INVALID_ARGUMENT,
                    format!("`types` contains an unknown event type: {event_type}"),
                )
                .with_details(serde_json::json!({ "field": "types" })));
            }
        }
    }
    let client = state.client().await?;
    let id = state.next_subscription_id();
    state.events().spawn(id, client, channel, request);
    Ok(EventsSubscribeResponse {
        subscription_id: id,
    })
}

/// `events_unsubscribe` — stop forwarding; the channel is dropped (the UI sees the explicit end).
#[tauri::command]
pub async fn events_unsubscribe(
    state: State<'_, AppState>,
    subscription_id: u64,
) -> CommandResult<()> {
    if state.events().unsubscribe(subscription_id) {
        Ok(())
    } else {
        Err(ShellError::new(
            codes::EVENT_SUBSCRIPTION_UNKNOWN,
            format!("no event subscription {subscription_id} is live"),
        ))
    }
}

/// Keeps the atomic import used by the state (subscription ids are atomic in `AppState`).
#[allow(dead_code)]
fn _subscription_id_is_atomic(value: u64) -> u64 {
    let counter = std::sync::atomic::AtomicU64::new(value);
    counter.fetch_add(1, Ordering::Relaxed)
}
