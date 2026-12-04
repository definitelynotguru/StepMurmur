use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, HeaderValue};
use uuid::Uuid;

use crate::config::{AppConfig, AsrSseModel, DEFAULT_STREAM_ASR_MODEL};

pub const MAX_HOTWORDS: usize = 1000;

#[derive(Debug, Error)]
pub enum StepFunError {
    #[error("StepFun API key is missing")]
    MissingApiKey,
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("StepFun server error ({code}): {message}")]
    ServerError { code: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscribeOptions {
    pub model: String,
    pub language: String,
    pub hotwords: Vec<String>,
    pub prompt: String,
    pub enable_itn: bool,
    pub full_rerun_on_commit: bool,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            model: AsrSseModel::StepAudio25.as_str().to_string(),
            language: String::new(),
            hotwords: Vec::new(),
            prompt: String::new(),
            enable_itn: true,
            full_rerun_on_commit: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptionResult {
    pub text: String,
    pub session_id: String,
    pub usage_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatResult {
    pub text: String,
    pub usage_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountInfo {
    #[serde(rename = "type", default)]
    pub account_type: String,
    #[serde(default)]
    pub balance: f64,
    #[serde(default)]
    pub total_cash_balance: f64,
    #[serde(default)]
    pub total_voucher_balance: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionCheck {
    pub latency_ms: u64,
    pub model_count: usize,
    pub models: Vec<String>,
    pub account: Option<AccountInfo>,
}

impl ConnectionCheck {
    pub fn has_model(&self, model: &str) -> bool {
        let target = model.trim();
        !target.is_empty() && self.models.iter().any(|id| id == target)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamAsrEvent {
    SessionReady { session_id: String },
    Delta { text: String, stash: String },
    Completed { transcript: String, usage_tokens: u64 },
    Error(String),
}

enum WsCommand {
    Append(Vec<u8>),
    Commit,
    Cancel,
}

#[derive(Debug, Clone)]
pub struct StreamAsrSender {
    tx: mpsc::Sender<WsCommand>,
}

impl StreamAsrSender {
    pub async fn send_pcm(&self, pcm_s16le: &[u8]) -> Result<(), StepFunError> {
        if pcm_s16le.is_empty() {
            return Ok(());
        }
        self.tx
            .send(WsCommand::Append(pcm_s16le.to_vec()))
            .await
            .map_err(|_| StepFunError::Network("ASR stream connection is closed".to_string()))
    }

    pub async fn commit(&self) -> Result<(), StepFunError> {
        self.tx
            .send(WsCommand::Commit)
            .await
            .map_err(|_| StepFunError::Network("ASR stream connection is closed".to_string()))
    }

    pub async fn cancel(&self) -> Result<(), StepFunError> {
        let _ = self.tx.send(WsCommand::Cancel).await;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct StepFunClient {
    http: reqwest::Client,
    http_base_url: String,
    ws_url: String,
    api_key: String,
}

impl StepFunClient {
    pub fn new(
        http_base_url: impl Into<String>,
        ws_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Result<Self, StepFunError> {
        let api_key = api_key.into().trim().to_string();
        if api_key.is_empty() {
            return Err(StepFunError::MissingApiKey);
        }
        let http_base_url = http_base_url.into().trim().trim_end_matches('/').to_string();
        let ws_url = ws_url.into().trim().to_string();
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        Ok(Self {
            http,
            http_base_url,
            ws_url,
            api_key,
        })
    }

    pub fn from_config(config: &AppConfig) -> Result<Self, StepFunError> {
        let api_key = config
            .effective_api_key()
            .ok_or(StepFunError::MissingApiKey)?;
        Self::new(
            config.channel.http_base_url(),
            config.channel.ws_url(),
            api_key,
        )
    }

    pub fn http_base_url(&self) -> &str {
        &self.http_base_url
    }

    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    pub async fn transcribe_sse<F>(
        &self,
        pcm_s16le: &[u8],
        opts: &TranscribeOptions,
        mut on_delta: F,
    ) -> Result<TranscriptionResult, StepFunError>
    where
        F: FnMut(&str) + Send,
    {
        let model = if opts.model.trim().is_empty() {
            AsrSseModel::StepAudio25.as_str().to_string()
        } else {
            opts.model.trim().to_string()
        };
        let language = non_empty_trimmed(&opts.language);
        let hotwords = sanitize_hotwords(&opts.hotwords, false);

        let payload = SseAsrRequest {
            audio: SseAudioPayload {
                data: BASE64.encode(pcm_s16le),
                input: SseAudioInput {
                    transcription: SseTranscriptionConfig {
                        model,
                        language,
                        hotwords,
                        enable_itn: opts.enable_itn,
                    },
                    format: PcmFormat::pcm_16k_mono(),
                },
            },
        };

        let url = format!("{}/audio/asr/sse", self.http_base_url);
        let response = self
            .http
            .post(&url)
            .bearer_auth(&self.api_key)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .json(&payload)
            .send()
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(StepFunError::Http {
                status: status.as_u16(),
                body,
            });
        }

        let mut stream = response.bytes_stream();
        let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut state = SseAccumulator::default();

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| StepFunError::Network(e.to_string()))?;
            raw_buf.extend_from_slice(&chunk);

            while let Some(newline_pos) = raw_buf.iter().position(|&b| b == b'\n') {
                let mut line_bytes: Vec<u8> = raw_buf.drain(..=newline_pos).collect();
                // Strip trailing '\n' and optional '\r'.
                line_bytes.pop();
                if line_bytes.last() == Some(&b'\r') {
                    line_bytes.pop();
                }
                let line = String::from_utf8(line_bytes)
                    .map_err(|e| StepFunError::Protocol(format!("invalid UTF-8 in SSE stream: {e}")))?;
                process_sse_line(&line, &mut state, &mut on_delta)?;
            }
        }

        if !raw_buf.is_empty() {
            if raw_buf.last() == Some(&b'\r') {
                raw_buf.pop();
            }
            let line = String::from_utf8(raw_buf)
                .map_err(|e| StepFunError::Protocol(format!("invalid UTF-8 at SSE EOF: {e}")))?;
            process_sse_line(&line, &mut state, &mut on_delta)?;
        }

        if let Some(done_text) = state.done_text {
            Ok(TranscriptionResult {
                text: done_text,
                session_id: state.session_id,
                usage_tokens: state.usage_tokens,
            })
        } else if !state.accumulated.is_empty() {
            Ok(TranscriptionResult {
                text: state.accumulated,
                session_id: state.session_id,
                usage_tokens: state.usage_tokens,
            })
        } else {
            Err(StepFunError::Protocol(
                "SSE stream completed without transcript events".to_string(),
            ))
        }
    }

    pub async fn connect_asr_stream(
        &self,
        opts: &TranscribeOptions,
    ) -> Result<(StreamAsrSender, mpsc::Receiver<StreamAsrEvent>), StepFunError> {
        let mut request = self
            .ws_url
            .as_str()
            .into_client_request()
            .map_err(|e| StepFunError::Protocol(format!("invalid WebSocket URL: {e}")))?;
        let auth_header = HeaderValue::from_str(&format!("Bearer {}", self.api_key))
            .map_err(|e| StepFunError::Protocol(format!("invalid Authorization header: {e}")))?;
        request.headers_mut().insert(AUTHORIZATION, auth_header);

        let (ws_stream, _resp) = connect_async(request)
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;
        let (mut ws_sink, mut ws_rx) = ws_stream.split();

        let model = if opts.model.trim().is_empty() {
            DEFAULT_STREAM_ASR_MODEL.to_string()
        } else {
            opts.model.trim().to_string()
        };
        let session_update = WsSessionUpdate {
            event_id: next_event_id(),
            kind: "session.update",
            session: WsSessionBody {
                audio: WsSessionAudio {
                    input: WsSessionAudioInput {
                        format: PcmFormat::pcm_16k_mono(),
                        transcription: WsTranscriptionConfig {
                            model,
                            language: non_empty_trimmed(&opts.language),
                            hotwords: sanitize_hotwords(&opts.hotwords, true),
                            prompt: non_empty_trimmed(&opts.prompt),
                            full_rerun_on_commit: opts.full_rerun_on_commit,
                            enable_itn: opts.enable_itn,
                        },
                    },
                },
            },
        };

        let update_json = serde_json::to_string(&session_update)
            .map_err(|e| StepFunError::Protocol(e.to_string()))?;
        ws_sink
            .send(Message::Text(update_json.into()))
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        let (cmd_tx, mut cmd_rx) = mpsc::channel::<WsCommand>(128);
        let (evt_tx, evt_rx) = mpsc::channel::<StreamAsrEvent>(128);

        tokio::spawn(async move {
            let mut last_session_id = String::new();
            loop {
                tokio::select! {
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(WsCommand::Append(pcm)) => {
                                let msg = WsAudioAppend {
                                    event_id: next_event_id(),
                                    kind: "input_audio_buffer.append",
                                    audio: BASE64.encode(&pcm),
                                };
                                if let Ok(json) = serde_json::to_string(&msg)
                                    && let Err(err) = ws_sink.send(Message::Text(json.into())).await
                                {
                                    let _ = evt_tx.send(StreamAsrEvent::Error(err.to_string())).await;
                                    break;
                                }
                            }
                            Some(WsCommand::Commit) => {
                                let msg = WsAudioCommit {
                                    event_id: next_event_id(),
                                    kind: "input_audio_buffer.commit",
                                };
                                if let Ok(json) = serde_json::to_string(&msg)
                                    && let Err(err) = ws_sink.send(Message::Text(json.into())).await
                                {
                                    let _ = evt_tx.send(StreamAsrEvent::Error(err.to_string())).await;
                                    break;
                                }
                            }
                            Some(WsCommand::Cancel) | None => {
                                let _ = ws_sink.send(Message::Close(None)).await;
                                break;
                            }
                        }
                    }
                    inbound = ws_rx.next() => {
                        match inbound {
                            Some(Ok(Message::Text(text))) => {
                                if let Some(ev) = parse_ws_server_event(&text, &mut last_session_id)
                                    && evt_tx.send(ev).await.is_err()
                                {
                                    break;
                                }
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                if ws_sink.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            Some(Ok(_)) => {}
                            Some(Err(err)) => {
                                let _ = evt_tx.send(StreamAsrEvent::Error(err.to_string())).await;
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok((StreamAsrSender { tx: cmd_tx }, evt_rx))
    }

    pub async fn chat_complete(
        &self,
        model: &str,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<ChatResult, StepFunError> {
        let mut messages = Vec::with_capacity(2);
        if !system_prompt.trim().is_empty() {
            messages.push(ChatMessage {
                role: "system",
                content: system_prompt,
            });
        }
        messages.push(ChatMessage {
            role: "user",
            content: user_prompt,
        });

        let body = ChatCompletionRequest {
            model,
            messages,
            temperature: 0.2,
        };

        let url = format!("{}/chat/completions", self.http_base_url);
        let response = self
            .http
            .post(&url)
            .bearer_auth(&self.api_key)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(StepFunError::Http {
                status: status.as_u16(),
                body: text,
            });
        }

        let parsed: ChatCompletionResponse = response
            .json()
            .await
            .map_err(|e| StepFunError::Protocol(format!("invalid chat completion JSON: {e}")))?;

        let text = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| {
                StepFunError::Protocol("chat completion returned no message content".to_string())
            })?;
        let usage_tokens = parsed.usage.map(|u| u.total_tokens).unwrap_or(0);

        Ok(ChatResult { text, usage_tokens })
    }

    pub async fn get_account(&self) -> Result<AccountInfo, StepFunError> {
        let primary_url = format!("{}/accounts", self.http_base_url);
        let resp = self
            .http
            .get(&primary_url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        let resp = if resp.status().as_u16() == 404
            && let Some(host_prefix) = self.http_base_url.strip_suffix("/step_plan/v1")
        {
            let fallback_url = format!("{host_prefix}/v1/accounts");
            self.http
                .get(&fallback_url)
                .bearer_auth(&self.api_key)
                .send()
                .await
                .map_err(|e| StepFunError::Network(e.to_string()))?
        } else {
            resp
        };

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(StepFunError::Http {
                status: status.as_u16(),
                body,
            });
        }

        resp.json::<AccountInfo>()
            .await
            .map_err(|e| StepFunError::Protocol(format!("invalid account JSON: {e}")))
    }

    pub async fn check_connection(&self) -> Result<ConnectionCheck, StepFunError> {
        let started = Instant::now();
        let url = format!("{}/models", self.http_base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| StepFunError::Network(e.to_string()))?;

        let latency_ms = started.elapsed().as_millis() as u64;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(StepFunError::Http {
                status: status.as_u16(),
                body,
            });
        }

        let models: ModelsListResponse = resp
            .json()
            .await
            .map_err(|e| StepFunError::Protocol(format!("invalid models JSON: {e}")))?;

        let model_ids: Vec<String> = models
            .data
            .iter()
            .filter_map(|entry| entry.get("id").and_then(|v| v.as_str()).map(str::to_owned))
            .collect();
        let account = self.get_account().await.ok();
        Ok(ConnectionCheck {
            latency_ms,
            model_count: models.data.len(),
            models: model_ids,
            account,
        })
    }
}

#[derive(Default)]
struct SseAccumulator {
    session_id: String,
    accumulated: String,
    done_text: Option<String>,
    usage_tokens: u64,
}

fn process_sse_line<F>(
    line: &str,
    state: &mut SseAccumulator,
    on_delta: &mut F,
) -> Result<(), StepFunError>
where
    F: FnMut(&str),
{
    let Some(raw_data) = line.strip_prefix("data:") else {
        return Ok(());
    };
    let payload = raw_data.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return Ok(());
    }

    let event: SseWireEvent = serde_json::from_str(payload)
        .map_err(|e| StepFunError::Protocol(format!("invalid SSE JSON payload: {e}")))?;

    if let Some(meta) = event.meta
        && !meta.session_id.is_empty()
    {
        state.session_id = meta.session_id;
    }

    match event.kind.as_str() {
        "transcript.text.delta" => {
            if let Some(delta) = event.delta
                && !delta.is_empty()
            {
                state.accumulated.push_str(&delta);
                on_delta(&delta);
            }
        }
        "transcript.text.done" => {
            if let Some(text) = event.text {
                state.done_text = Some(text);
            }
            if let Some(usage) = event.usage {
                state.usage_tokens = usage.total_tokens;
            }
        }
        "error" => {
            let code = event
                .error
                .as_ref()
                .and_then(|e| e.code.clone())
                .or(event.code)
                .unwrap_or_else(|| "server_error".to_string());
            let message = event
                .message
                .or_else(|| event.error.and_then(|e| e.message))
                .unwrap_or_else(|| "unknown StepFun error".to_string());
            return Err(StepFunError::ServerError { code, message });
        }
        _ => {}
    }

    Ok(())
}

fn parse_ws_server_event(raw: &str, last_session_id: &mut String) -> Option<StreamAsrEvent> {
    let parsed: WsServerEvent = match serde_json::from_str(raw) {
        Ok(ev) => ev,
        Err(err) => {
            return Some(StreamAsrEvent::Error(format!(
                "invalid WebSocket event JSON: {err}"
            )));
        }
    };

    if let Some(meta) = parsed.meta
        && !meta.session_id.is_empty()
    {
        *last_session_id = meta.session_id;
    }

    match parsed.kind.as_str() {
        "session.updated" => Some(StreamAsrEvent::SessionReady {
            session_id: last_session_id.clone(),
        }),
        "conversation.item.input_audio_transcription.delta" => Some(StreamAsrEvent::Delta {
            text: parsed.text.unwrap_or_default(),
            stash: parsed.stash.unwrap_or_default(),
        }),
        "conversation.item.input_audio_transcription.completed" => Some(StreamAsrEvent::Completed {
            transcript: parsed.transcript.unwrap_or_default(),
            usage_tokens: parsed.usage.map(|u| u.total_tokens).unwrap_or(0),
        }),
        "error" => {
            let msg = parsed
                .error
                .and_then(|e| match (e.code, e.message) {
                    (Some(code), Some(message)) => Some(format!("{code}: {message}")),
                    (None, Some(message)) => Some(message),
                    (Some(code), None) => Some(code),
                    (None, None) => None,
                })
                .or(parsed.message)
                .unwrap_or_else(|| "unknown streaming ASR error".to_string());
            Some(StreamAsrEvent::Error(msg))
        }
        _ => None,
    }
}

fn sanitize_hotwords(words: &[String], require_multi_char: bool) -> Option<Vec<String>> {
    let cleaned: Vec<String> = words
        .iter()
        .map(|w| w.trim())
        .filter(|w| {
            if require_multi_char {
                w.chars().count() > 1
            } else {
                !w.is_empty()
            }
        })
        .take(MAX_HOTWORDS)
        .map(ToOwned::to_owned)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn non_empty_trimmed(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn next_event_id() -> String {
    format!("evt_{}", Uuid::new_v4().simple())
}

// --- Wire payloads ---

#[derive(Serialize)]
struct PcmFormat {
    #[serde(rename = "type")]
    kind: &'static str,
    codec: &'static str,
    rate: u32,
    bits: u16,
    channel: u8,
}

impl PcmFormat {
    fn pcm_16k_mono() -> Self {
        Self {
            kind: "pcm",
            codec: "pcm_s16le",
            rate: 16000,
            bits: 16,
            channel: 1,
        }
    }
}

#[derive(Serialize)]
struct SseAsrRequest {
    audio: SseAudioPayload,
}

#[derive(Serialize)]
struct SseAudioPayload {
    data: String,
    input: SseAudioInput,
}

#[derive(Serialize)]
struct SseAudioInput {
    transcription: SseTranscriptionConfig,
    format: PcmFormat,
}

#[derive(Serialize)]
struct SseTranscriptionConfig {
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hotwords: Option<Vec<String>>,
    enable_itn: bool,
}

#[derive(Serialize)]
struct WsSessionUpdate {
    event_id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    session: WsSessionBody,
}

#[derive(Serialize)]
struct WsSessionBody {
    audio: WsSessionAudio,
}

#[derive(Serialize)]
struct WsSessionAudio {
    input: WsSessionAudioInput,
}

#[derive(Serialize)]
struct WsSessionAudioInput {
    format: PcmFormat,
    transcription: WsTranscriptionConfig,
}

#[derive(Serialize)]
struct WsTranscriptionConfig {
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hotwords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    full_rerun_on_commit: bool,
    enable_itn: bool,
}

#[derive(Serialize)]
struct WsAudioAppend {
    event_id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    audio: String,
}

#[derive(Serialize)]
struct WsAudioCommit {
    event_id: String,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Deserialize)]
struct WireMeta {
    #[serde(default)]
    session_id: String,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Deserialize)]
struct WireNestedError {
    code: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct SseWireEvent {
    #[serde(rename = "type")]
    kind: String,
    meta: Option<WireMeta>,
    delta: Option<String>,
    text: Option<String>,
    usage: Option<WireUsage>,
    code: Option<String>,
    message: Option<String>,
    error: Option<WireNestedError>,
}

#[derive(Deserialize)]
struct WsServerEvent {
    #[serde(rename = "type")]
    kind: String,
    meta: Option<WireMeta>,
    text: Option<String>,
    stash: Option<String>,
    transcript: Option<String>,
    usage: Option<WireUsage>,
    message: Option<String>,
    error: Option<WireNestedError>,
}

#[derive(Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct ModelsListResponse {
    #[serde(default)]
    data: Vec<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_hdr_async;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String, String) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end;
        loop {
            let n = stream.read(&mut tmp).await.expect("read");
            assert!(n > 0, "unexpected EOF reading headers");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let content_len = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut tmp).await.expect("read body");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let first_line = head.lines().next().unwrap_or("").to_string();
        let body = String::from_utf8_lossy(&buf[header_end..header_end + content_len]).to_string();
        (first_line, head, body)
    }

    #[tokio::test]
    async fn transcribe_sse_streams_deltas_across_fragmented_chunks() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (req_line, headers, body) = read_http_request(&mut sock).await;
            assert!(req_line.starts_with("POST /step_plan/v1/audio/asr/sse "));
            assert!(headers.contains("authorization: Bearer test-sse-key") || headers.contains("Authorization: Bearer test-sse-key"));

            let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(parsed["audio"]["data"], BASE64.encode(b"\x01\x02\x03\x04"));
            assert_eq!(parsed["audio"]["input"]["transcription"]["model"], "stepaudio-2.5-asr");
            assert_eq!(parsed["audio"]["input"]["transcription"]["language"], "en");
            assert_eq!(parsed["audio"]["input"]["transcription"]["enable_itn"], true);
            assert_eq!(parsed["audio"]["input"]["transcription"]["hotwords"][0], "StepMurmur");
            assert_eq!(parsed["audio"]["input"]["format"]["codec"], "pcm_s16le");
            assert_eq!(parsed["audio"]["input"]["format"]["rate"], 16000);

            let sse_body = concat!(
                "data: {\"type\":\"transcript.text.delta\",\"meta\":{\"session_id\":\"sse_42\",\"timestamp\":1},\"delta\":\"Hello \"}\n\n",
                "data: {\"type\":\"transcript.text.delta\",\"meta\":{\"session_id\":\"sse_42\",\"timestamp\":2},\"delta\":\"世界\"}\n\n",
                "data: {\"type\":\"transcript.text.done\",\"meta\":{\"session_id\":\"sse_42\",\"timestamp\":3},\"text\":\"Hello 世界!\",\"usage\":{\"total_tokens\":321}}\n\n"
            );

            let resp_head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                sse_body.len()
            );
            sock.write_all(resp_head.as_bytes()).await.unwrap();
            // Fragment writes into tiny 7-byte chunks to split multi-byte UTF-8 and JSON boundaries.
            for chunk in sse_body.as_bytes().chunks(7) {
                sock.write_all(chunk).await.unwrap();
                sock.flush().await.unwrap();
            }
        });

        let client = StepFunClient::new(
            format!("http://{addr}/step_plan/v1"),
            format!("ws://{addr}/v1/realtime/asr/stream"),
            "test-sse-key",
        )
        .unwrap();

        let opts = TranscribeOptions {
            model: "stepaudio-2.5-asr".into(),
            language: "en".into(),
            hotwords: vec!["StepMurmur".into(), "  ".into()],
            prompt: String::new(),
            enable_itn: true,
            full_rerun_on_commit: false,
        };

        let mut deltas = Vec::new();
        let res = client
            .transcribe_sse(b"\x01\x02\x03\x04", &opts, |d| deltas.push(d.to_string()))
            .await
            .unwrap();

        server.await.unwrap();
        assert_eq!(deltas, vec!["Hello ", "世界"]);
        assert_eq!(
            res,
            TranscriptionResult {
                text: "Hello 世界!".into(),
                session_id: "sse_42".into(),
                usage_tokens: 321,
            }
        );
    }

    #[tokio::test]
    async fn connect_asr_stream_exchanges_wire_protocol_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut seen_auth = String::new();
            let mut ws = accept_hdr_async(sock, |req: &Request, resp: Response| {
                if let Some(auth) = req.headers().get("authorization") {
                    seen_auth = auth.to_str().unwrap_or("").to_string();
                }
                Ok(resp)
            })
            .await
            .unwrap();
            assert_eq!(seen_auth, "Bearer test-ws-key");

            // 1. Expect session.update without turn_detection
            let first = ws.next().await.unwrap().unwrap();
            let update_json: serde_json::Value =
                serde_json::from_str(first.to_text().unwrap()).unwrap();
            assert_eq!(update_json["type"], "session.update");
            assert_eq!(
                update_json["session"]["audio"]["input"]["transcription"]["model"],
                "stepaudio-2.5-asr-stream"
            );
            assert_eq!(
                update_json["session"]["audio"]["input"]["transcription"]["full_rerun_on_commit"],
                true
            );
            assert_eq!(
                update_json["session"]["audio"]["input"]["transcription"]["hotwords"],
                serde_json::json!(["StepFun"])
            );
            assert!(update_json["session"]["audio"]["input"]["turn_detection"].is_null());

            ws.send(Message::Text(
                r#"{"type":"session.created","meta":{"session_id":"ws_sess_7"}}"#.into(),
            ))
            .await
            .unwrap();
            ws.send(Message::Text(
                r#"{"type":"session.updated","meta":{"session_id":"ws_sess_7"}}"#.into(),
            ))
            .await
            .unwrap();

            // 2. Expect audio append
            let second = ws.next().await.unwrap().unwrap();
            let append_json: serde_json::Value =
                serde_json::from_str(second.to_text().unwrap()).unwrap();
            assert_eq!(append_json["type"], "input_audio_buffer.append");
            assert_eq!(append_json["audio"], BASE64.encode([10u8, 20, 30, 40]));

            ws.send(Message::Text(
                r#"{"type":"conversation.item.input_audio_transcription.delta","text":"hello ","stash":"world"}"#.into(),
            ))
            .await
            .unwrap();

            // 3. Expect commit
            let third = ws.next().await.unwrap().unwrap();
            let commit_json: serde_json::Value =
                serde_json::from_str(third.to_text().unwrap()).unwrap();
            assert_eq!(commit_json["type"], "input_audio_buffer.commit");

            ws.send(Message::Text(
                r#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"hello world","usage":{"total_tokens":77}}"#.into(),
            ))
            .await
            .unwrap();

            // Wait for clean close on cancel
            let _ = ws.next().await;
        });

        let client = StepFunClient::new(
            format!("http://{addr}/v1"),
            format!("ws://{addr}/v1/realtime/asr/stream"),
            "test-ws-key",
        )
        .unwrap();

        let opts = TranscribeOptions {
            model: "stepaudio-2.5-asr-stream".into(),
            language: String::new(),
            hotwords: vec!["x".into(), "StepFun".into()],
            prompt: "Technical dictation".into(),
            enable_itn: true,
            full_rerun_on_commit: true,
        };

        let (sender, mut events) = client.connect_asr_stream(&opts).await.unwrap();

        assert_eq!(
            events.recv().await,
            Some(StreamAsrEvent::SessionReady {
                session_id: "ws_sess_7".into()
            })
        );

        sender.send_pcm(&[10, 20, 30, 40]).await.unwrap();
        assert_eq!(
            events.recv().await,
            Some(StreamAsrEvent::Delta {
                text: "hello ".into(),
                stash: "world".into(),
            })
        );

        sender.commit().await.unwrap();
        assert_eq!(
            events.recv().await,
            Some(StreamAsrEvent::Completed {
                transcript: "hello world".into(),
                usage_tokens: 77,
            })
        );

        sender.cancel().await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn transcribe_sse_surfaces_server_error_and_missing_key() {
        assert!(matches!(
            StepFunClient::new("http://127.0.0.1:1/v1", "ws://127.0.0.1:1/ws", "   "),
            Err(StepFunError::MissingApiKey)
        ));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_request(&mut sock).await;
            let sse_err = "data: {\"type\":\"error\",\"meta\":{\"session_id\":\"sse_err\"},\"message\":\"invalid audio format\"}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse_err}",
                sse_err.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = StepFunClient::new(
            format!("http://{addr}/v1"),
            format!("ws://{addr}/ws"),
            "test-key",
        )
        .unwrap();

        let err = client
            .transcribe_sse(b"bad", &TranscribeOptions::default(), |_| {})
            .await
            .unwrap_err();
        server.await.unwrap();

        assert!(matches!(
            err,
            StepFunError::ServerError { message, .. } if message == "invalid audio format"
        ));
    }

    #[tokio::test]
    async fn chat_complete_and_check_connection_with_step_plan_account_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Serve 4 sequential requests:
            // 1. POST /step_plan/v1/chat/completions
            // 2. GET /step_plan/v1/models
            // 3. GET /step_plan/v1/accounts -> 404 (triggers fallback!)
            // 4. GET /v1/accounts -> 200 AccountInfo
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let (req_line, _headers, body) = read_http_request(&mut sock).await;
                let (status, resp_body) = if req_line.starts_with("POST /step_plan/v1/chat/completions ") {
                    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
                    assert_eq!(parsed["model"], "step-3.5-flash");
                    assert_eq!(parsed["messages"][0]["role"], "system");
                    assert_eq!(parsed["messages"][1]["role"], "user");
                    (
                        "200 OK",
                        r#"{"choices":[{"message":{"content":"Polished output."}}],"usage":{"total_tokens":55}}"#,
                    )
                } else if req_line.starts_with("GET /step_plan/v1/models ") {
                    (
                        "200 OK",
                        r#"{"object":"list","data":[{"id":"step-3.5-flash"},{"id":"stepaudio-3-asr-max"}]}"#,
                    )
                } else if req_line.starts_with("GET /step_plan/v1/accounts ") {
                    ("404 Not Found", r#"{"error":"not found on step_plan"}"#)
                } else if req_line.starts_with("GET /v1/accounts ") {
                    (
                        "200 OK",
                        r#"{"object":"account","type":"prepaid","balance":12.5,"total_cash_balance":10.0,"total_voucher_balance":2.5}"#,
                    )
                } else {
                    panic!("unexpected request: {req_line}");
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let client = StepFunClient::new(
            format!("http://{addr}/step_plan/v1"),
            format!("ws://{addr}/v1/realtime/asr/stream"),
            "test-http-key",
        )
        .unwrap();

        let chat = client
            .chat_complete("step-3.5-flash", "Clean this up.", "um hello")
            .await
            .unwrap();
        assert_eq!(
            chat,
            ChatResult {
                text: "Polished output.".into(),
                usage_tokens: 55,
            }
        );

        let check = client.check_connection().await.unwrap();
        assert_eq!(check.model_count, 2);
        assert_eq!(check.models, vec!["step-3.5-flash", "stepaudio-3-asr-max"]);
        assert!(check.has_model("stepaudio-3-asr-max"));
        assert!(!check.has_model("stepaudio-2.5-asr"));
        assert_eq!(
            check.account,
            Some(AccountInfo {
                account_type: "prepaid".into(),
                balance: 12.5,
                total_cash_balance: 10.0,
                total_voucher_balance: 2.5,
            })
        );

        server.await.unwrap();
    }
}
