//! Thin outbound Telegram Bot API HTTP client.

use std::fmt;
use std::time::Duration;

use ghost_link_core::{ChatKind, MessageUpdate, Redacted};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::{Host, Url};

use crate::error::TelegramError;
use crate::types::{BotCommand, Update};

const DEFAULT_BASE_URL: &str = "https://api.telegram.org/";
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_TIMEOUT_GRACE_SECS: u64 = 10;

/// Thin async client for the outbound Telegram Bot API methods used by GhostLink.
///
/// The bot token is stored in a [`Redacted`] wrapper and is never rendered by
/// the client's [`fmt::Debug`] implementation. Request errors are sanitized so
/// neither `Display` nor `Debug` includes the token or full request URL.
///
/// Create a production client with [`TelegramClient::new`], or use
/// [`TelegramClient::with_base_url`] for tests and loopback proxies.
pub struct TelegramClient {
    base_url: Url,
    token: Redacted<String>,
    http: Client,
}

impl fmt::Debug for TelegramClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl TelegramClient {
    /// Creates a client for `https://api.telegram.org/`.
    pub fn new(token: Redacted<String>) -> Result<Self, TelegramError> {
        let base_url = Url::parse(DEFAULT_BASE_URL).map_err(|_| TelegramError::InvalidBaseUrl)?;
        Self::with_base_url(token, base_url)
    }

    /// Creates a client for a custom base URL.
    ///
    /// The base URL must use HTTPS, or HTTP only for a loopback host
    /// (`127.0.0.0/8`, `::1`, or `localhost`). It must not contain
    /// credentials, a query, a fragment, or a non-root path. Redirects are
    /// disabled so the request path containing the token cannot be forwarded
    /// to another host.
    pub fn with_base_url(token: Redacted<String>, base_url: Url) -> Result<Self, TelegramError> {
        validate_base_url(&base_url)?;
        let http = Client::builder()
            .redirect(Policy::none())
            .build()
            .map_err(|error| sanitize_transport_error(error, token.expose_secret()))?;
        Ok(Self {
            base_url,
            token,
            http,
        })
    }

    /// Calls `deleteWebhook` and returns Telegram's boolean result.
    pub async fn delete_webhook(&self) -> Result<bool, TelegramError> {
        let body = Map::new();
        self.post_json("deleteWebhook", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls `setMyCommands` with the given command menu.
    pub async fn set_my_commands(&self, commands: &[BotCommand]) -> Result<bool, TelegramError> {
        #[derive(Serialize)]
        struct SetMyCommandsRequest<'a> {
            commands: &'a [BotCommand],
        }

        let body = SetMyCommandsRequest { commands };
        self.post_json("setMyCommands", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls `getUpdates` with long-polling parameters and maps the result.
    ///
    /// `offset` is omitted from the JSON body when `None`. The per-request
    /// HTTP timeout is `timeout_secs + 10` seconds, saturating on overflow.
    /// Message updates are reduced to [`Update::Message`]; every other update
    /// type becomes [`Update::Unsupported`] so the caller can advance its
    /// offset.
    pub async fn get_updates(
        &self,
        offset: Option<i64>,
        timeout_secs: u64,
        allowed_updates: &[&str],
    ) -> Result<Vec<Update>, TelegramError> {
        #[derive(Serialize)]
        struct GetUpdatesRequest<'a, 'b> {
            #[serde(skip_serializing_if = "Option::is_none")]
            offset: Option<i64>,
            timeout: u64,
            allowed_updates: &'a [&'b str],
        }

        let body = GetUpdatesRequest {
            offset,
            timeout: timeout_secs,
            allowed_updates,
        };
        let http_timeout = Duration::from_secs(
            timeout_secs
                .saturating_add(POLL_TIMEOUT_GRACE_SECS)
                .max(POLL_TIMEOUT_GRACE_SECS),
        );
        let result: Value = self.post_json("getUpdates", &body, http_timeout).await?;
        parse_updates(&result)
    }

    /// Sends a plain text message to `chat_id`.
    ///
    /// Extra fields in Telegram's returned `Message` object are ignored; the
    /// numeric `message_id` must be present and positive.
    pub async fn send_message(&self, chat_id: i64, text: &str) -> Result<(), TelegramError> {
        #[derive(Serialize)]
        struct SendMessageRequest<'a> {
            chat_id: i64,
            text: &'a str,
        }

        #[derive(Deserialize)]
        struct MessageResult {
            message_id: i64,
        }

        let body = SendMessageRequest { chat_id, text };
        let result: MessageResult = self
            .post_json("sendMessage", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        if result.message_id <= 0 {
            return Err(TelegramError::InvalidResponse(
                "sendMessage returned a non-positive message_id".to_owned(),
            ));
        }
        Ok(())
    }

    fn method_url(&self, method: &str) -> Result<Url, TelegramError> {
        let mut url = self.base_url.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| TelegramError::InvalidBaseUrl)?;
            segments.clear();
            segments.push(&format!("bot{}", self.token.expose_secret()));
            segments.push(method);
        }
        Ok(url)
    }

    fn map_transport_error(&self, error: reqwest::Error) -> TelegramError {
        sanitize_transport_error(error, self.token.expose_secret())
    }

    async fn post_json<T: DeserializeOwned>(
        &self,
        method: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<T, TelegramError> {
        let url = self.method_url(method)?;
        let response = self
            .http
            .post(url)
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(|error| self.map_transport_error(error))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.map_transport_error(error))?;

        let payload: Value = serde_json::from_slice(&bytes).map_err(|_| {
            TelegramError::InvalidResponse(format!(
                "Telegram API returned a non-JSON response (HTTP {})",
                status.as_u16()
            ))
        })?;
        let object = payload.as_object().ok_or_else(|| {
            TelegramError::InvalidResponse(format!(
                "Telegram API returned a non-object JSON response (HTTP {})",
                status.as_u16()
            ))
        })?;

        let ok = object.get("ok").and_then(Value::as_bool);
        if ok == Some(false) || !status.is_success() {
            if ok == Some(false)
                || object.contains_key("error_code")
                || object.contains_key("description")
            {
                return Err(parse_api_error(object, status));
            }
            return Err(TelegramError::InvalidResponse(format!(
                "Telegram API returned HTTP {} without an error object",
                status.as_u16()
            )));
        }
        if ok != Some(true) {
            return Err(TelegramError::InvalidResponse(
                "Telegram API response is missing the ok flag".to_owned(),
            ));
        }

        let result = object.get("result").ok_or_else(|| {
            TelegramError::InvalidResponse(
                "Telegram API response is missing the result field".to_owned(),
            )
        })?;
        serde_json::from_value::<T>(result.clone()).map_err(|_| {
            TelegramError::InvalidResponse(format!("unexpected Telegram API result for {method}"))
        })
    }
}

fn validate_base_url(url: &Url) -> Result<(), TelegramError> {
    let scheme_and_host_ok = match url.scheme() {
        "https" => url.host().is_some(),
        "http" => url.host().is_some_and(host_is_loopback),
        _ => false,
    };
    let no_credentials = url.username().is_empty() && url.password().is_none();
    let root_path = url.path() == "/";
    let no_query_or_fragment = url.query().is_none() && url.fragment().is_none();

    if scheme_and_host_ok && no_credentials && root_path && no_query_or_fragment {
        Ok(())
    } else {
        Err(TelegramError::InvalidBaseUrl)
    }
}

fn host_is_loopback(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

fn sanitize_transport_error(error: reqwest::Error, token: &str) -> TelegramError {
    let message = scrub_secret(error.without_url().to_string(), token);
    TelegramError::Request(message)
}

fn scrub_secret(message: String, token: &str) -> String {
    if token.is_empty() || !message.contains(token) {
        message
    } else {
        message.replace(token, "[REDACTED]")
    }
}

fn parse_api_error(object: &Map<String, Value>, status: StatusCode) -> TelegramError {
    let error_code = object
        .get("error_code")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| i64::from(status.as_u16()));
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .map_or_else(
            || format!("Telegram API returned HTTP {}", status.as_u16()),
            str::to_owned,
        );
    let retry_after = object
        .get("parameters")
        .and_then(Value::as_object)
        .and_then(|parameters| parameters.get("retry_after"))
        .and_then(Value::as_u64);

    TelegramError::Api {
        error_code,
        description,
        retry_after,
    }
}

fn parse_updates(result: &Value) -> Result<Vec<Update>, TelegramError> {
    let items = result.as_array().ok_or_else(|| {
        TelegramError::InvalidResponse("getUpdates result is not an array".to_owned())
    })?;
    let mut updates = Vec::with_capacity(items.len());
    for item in items {
        updates.push(parse_update(item)?);
    }
    Ok(updates)
}

fn parse_update(value: &Value) -> Result<Update, TelegramError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid_update("update is not an object"))?;
    let update_id = object
        .get("update_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("update_id is missing or not an integer"))?;

    let Some(message_value) = object.get("message") else {
        return Ok(Update::Unsupported { update_id });
    };
    let message = message_value
        .as_object()
        .ok_or_else(|| invalid_update("message is not an object"))?;
    let chat = message
        .get("chat")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid_update("message chat is missing or not an object"))?;
    let chat_id = chat
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("message chat id is missing or not an integer"))?;
    let chat_kind = match chat.get("type").and_then(Value::as_str) {
        Some("private") => ChatKind::Private,
        Some("group") => ChatKind::Group,
        Some("supergroup") => ChatKind::Supergroup,
        Some("channel") => ChatKind::Channel,
        _ => ChatKind::Unknown,
    };
    let from_id = message
        .get("from")
        .and_then(Value::as_object)
        .and_then(|from| from.get("id"))
        .and_then(Value::as_i64)
        .and_then(|id| u64::try_from(id).ok())
        .filter(|id| *id > 0);
    let text = message
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let message_date = message
        .get("date")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("message date is missing or not an integer"))?;

    Ok(Update::Message(MessageUpdate {
        update_id,
        from_id,
        chat_id,
        chat_kind,
        text,
        message_date,
    }))
}

fn invalid_update(reason: &'static str) -> TelegramError {
    TelegramError::InvalidResponse(format!("invalid getUpdates message: {reason}"))
}
