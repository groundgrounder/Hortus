use super::sse::{Delta, MAX_BYTES, Reply, SseDecoder};
use super::{ApiConnectionConfig, ApiError, ApiFormat, ApiResult, model::redact};
use crate::ProxyPolicy;
#[cfg(any(test, feature = "test-mocks"))]
use futures_util::stream;
use futures_util::{Stream, StreamExt};
use reqwest::{
    Url,
    header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT},
};
#[cfg(any(test, feature = "test-mocks"))]
use serde::Deserialize;
use serde_json::Value;
#[cfg(any(test, feature = "test-mocks"))]
use std::collections::VecDeque;
#[cfg(any(test, feature = "test-mocks"))]
use std::sync::Mutex;
use std::{
    collections::hash_map::RandomState,
    future::Future,
    hash::{BuildHasher, Hasher},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};
use tokio::{runtime, sync::watch, time::timeout};

// Swift links the Rust static archive directly. Preserve the native framework
// dependency in its Mach-O objects so consumers also link SystemConfiguration.
#[cfg(target_os = "macos")]
core::arch::global_asm!(".linker_option \"-framework\", \"SystemConfiguration\"");

/// Clone before starting a synchronous operation to cancel it from another thread.
#[derive(Clone)]
pub struct ApiCancellation {
    inner: Arc<Cancellation>,
}

struct Cancellation {
    flag: AtomicBool,
    signal: watch::Sender<bool>,
}

impl Default for ApiCancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiCancellation {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Cancellation {
                flag: AtomicBool::new(false),
                signal: watch::channel(false).0,
            }),
        }
    }

    pub fn cancel(&self) {
        self.inner.flag.store(true, Ordering::Release);
        self.inner.signal.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag().load(Ordering::Acquire)
    }

    pub(super) fn flag(&self) -> &AtomicBool {
        &self.inner.flag
    }

    pub(super) async fn cancelled(&self) {
        let mut receiver = self.inner.signal.subscribe();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

pub(super) fn runtime() -> ApiResult<runtime::Runtime> {
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| ApiError::NetworkError)
}

type Body = Pin<Box<dyn Stream<Item = ApiResult<Vec<u8>>> + Send>>;
type ResponseFuture<'a> = Pin<Box<dyn Future<Output = ApiResult<Response>> + Send + 'a>>;

struct Response {
    status: u16,
    body: Body,
}

struct Request {
    url: Url,
    headers: HeaderMap,
    json: Option<Value>,
}

trait ApiHttpTransport: Send + Sync {
    fn send(&self, request: Request) -> ResponseFuture<'_>;
}

struct ReqwestTransport(reqwest::Client);

impl ApiHttpTransport for ReqwestTransport {
    fn send(&self, request: Request) -> ResponseFuture<'_> {
        Box::pin(async move {
            let builder = match request.json {
                Some(json) => self.0.post(request.url).json(&json),
                None => self.0.get(request.url),
            };
            let response = builder
                .headers(request.headers)
                .send()
                .await
                .map_err(network_error)?;
            Ok(Response {
                status: response.status().as_u16(),
                body: Box::pin(
                    response
                        .bytes_stream()
                        .map(|result| result.map(|bytes| bytes.to_vec()).map_err(network_error)),
                ),
            })
        })
    }
}

fn network_error(error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        ApiError::Timeout
    } else {
        ApiError::NetworkError
    }
}

#[derive(Clone, Default)]
pub(super) struct TransportFactory {
    #[cfg(any(test, feature = "test-mocks"))]
    mock: Option<Arc<MockApiTransport>>,
}

#[cfg(any(test, feature = "test-mocks"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MockReply {
    #[serde(default = "success")]
    status: u16,
    #[serde(default)]
    body: String,
    #[serde(default)]
    chunk_bytes: Option<usize>,
    #[serde(default)]
    delay_ms: u64,
    #[serde(default)]
    chunk_delay_ms: u64,
    #[serde(default)]
    expect_path: Option<String>,
    #[serde(default)]
    expect_headers: std::collections::BTreeMap<String, Option<String>>,
    #[serde(default)]
    expect_json: Option<Value>,
}

#[cfg(any(test, feature = "test-mocks"))]
fn success() -> u16 {
    200
}

#[cfg(any(test, feature = "test-mocks"))]
struct MockApiTransport {
    responses: Mutex<VecDeque<MockReply>>,
}

#[cfg(any(test, feature = "test-mocks"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct RecordedRequest {
    pub(super) host: String,
    pub(super) path: String,
    pub(super) headers: HeaderMap,
}

#[cfg(any(test, feature = "test-mocks"))]
#[cfg_attr(not(test), allow(dead_code))]
static RECORDED_REQUESTS: Mutex<Vec<RecordedRequest>> = Mutex::new(Vec::new());

#[cfg(any(test, feature = "test-mocks"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn take_recorded_requests(host: &str) -> Vec<RecordedRequest> {
    let mut recorded = RECORDED_REQUESTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (matching, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *recorded)
        .into_iter()
        .partition(|request| request.host == host);
    *recorded = rest;
    matching
}

#[cfg(any(test, feature = "test-mocks"))]
impl ApiHttpTransport for MockApiTransport {
    fn send(&self, request: Request) -> ResponseFuture<'_> {
        RECORDED_REQUESTS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(RecordedRequest {
                host: request.url.host_str().unwrap_or_default().to_owned(),
                path: request.url.path().to_owned(),
                headers: request.headers.clone(),
            });
        let reply = self
            .responses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_front();
        Box::pin(async move {
            let reply = reply.ok_or(ApiError::ProtocolError)?;
            if reply
                .expect_path
                .as_deref()
                .is_some_and(|path| request.url.path() != path)
                || reply
                    .expect_json
                    .as_ref()
                    .is_some_and(|json| request.json.as_ref() != Some(json))
                || reply.expect_headers.iter().any(|(name, expected)| {
                    request
                        .headers
                        .get(name)
                        .and_then(|value| value.to_str().ok())
                        != expected.as_deref()
                })
            {
                return Err(ApiError::ProtocolError);
            }
            if reply.delay_ms != 0 {
                tokio::time::sleep(Duration::from_millis(reply.delay_ms)).await;
            }
            let body = stream::unfold(
                (reply.body.into_bytes(), 0),
                move |(bytes, start)| async move {
                    if start == bytes.len() {
                        return None;
                    }
                    if reply.chunk_delay_ms != 0 {
                        tokio::time::sleep(Duration::from_millis(reply.chunk_delay_ms)).await;
                    }
                    let end = bytes
                        .len()
                        .min(start.saturating_add(reply.chunk_bytes.unwrap_or(usize::MAX).max(1)));
                    Some((Ok(bytes[start..end].to_vec()), (bytes, end)))
                },
            );
            Ok(Response {
                status: reply.status,
                body: Box::pin(body),
            })
        })
    }
}

impl TransportFactory {
    #[cfg(any(test, feature = "test-mocks"))]
    pub(super) fn mock(script: &str) -> ApiResult<Self> {
        if script.len() > 32 * 1024 * 1024 {
            return Err(ApiError::InvalidConfig);
        }
        let responses = serde_json::from_str(script).map_err(|_| ApiError::InvalidConfig)?;
        Ok(Self {
            mock: Some(Arc::new(MockApiTransport {
                responses: Mutex::new(responses),
            })),
        })
    }

    fn build(&self, config: &ApiConnectionConfig) -> ApiResult<Arc<dyn ApiHttpTransport>> {
        #[cfg(any(test, feature = "test-mocks"))]
        if let Some(mock) = &self.mock {
            return Ok(mock.clone());
        }
        let builder = reqwest::Client::builder()
            .use_rustls_tls()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(config.timeouts.connect);
        let builder = match &config.proxy {
            ProxyPolicy::Follow => builder,
            ProxyPolicy::ForceDirect => builder.no_proxy(),
            ProxyPolicy::ForceProxy(endpoint) => {
                let url = endpoint.url().to_str().ok_or(ApiError::InvalidConfig)?;
                builder.proxy(reqwest::Proxy::all(url).map_err(|_| ApiError::InvalidConfig)?)
            }
        };
        let client = builder.build().map_err(network_error)?;
        Ok(Arc::new(ReqwestTransport(client)))
    }
}

pub(super) struct Client {
    config: ApiConnectionConfig,
    base: Url,
    headers: HeaderMap,
    session_id: HeaderValue,
    transport: Arc<dyn ApiHttpTransport>,
}

const MAX_ERROR_BODY_BYTES: usize = 8 * 1024;
const FIRST_CHUNK_TIMEOUT_FLOOR: Duration = Duration::from_secs(1);
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

fn session_id() -> HeaderValue {
    #[cfg(unix)]
    if let Some(bytes) = random_session_bytes()
        && let Ok(value) = HeaderValue::from_str(&session_id_hex(&bytes))
    {
        return value;
    }
    let counter = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let nanos = elapsed.as_nanos();
    let mut low = RandomState::new().build_hasher();
    low.write_u128(nanos);
    low.write_u32(std::process::id());
    low.write_u64(counter);
    let mut high = RandomState::new().build_hasher();
    high.write_u64(low.finish());
    high.write_u64(elapsed.as_secs());
    high.write_u64(nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) as u64);
    high.write_u64(counter);
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&low.finish().to_be_bytes());
    bytes[8..].copy_from_slice(&high.finish().to_be_bytes());
    HeaderValue::from_str(&session_id_hex(&bytes))
        .unwrap_or_else(|_| HeaderValue::from_static("ses_00000000000000000000000000000000"))
}

fn session_id_hex(bytes: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut id = String::with_capacity(36);
    id.push_str("ses_");
    for byte in bytes {
        id.push(HEX[usize::from(byte >> 4)] as char);
        id.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    id
}

#[cfg(unix)]
fn random_session_bytes() -> Option<[u8; 16]> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    Some(bytes)
}

impl Client {
    pub(super) fn new(config: ApiConnectionConfig, factory: &TransportFactory) -> ApiResult<Self> {
        let url = config.base_url.trim();
        let base = Url::parse(url).map_err(|_| ApiError::InvalidConfig)?;
        if !matches!(base.scheme(), "http" | "https")
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || url.contains(['\r', '\n', '\0'])
            || config.api_key.trim() != config.api_key
            || (!config.api_key.is_empty() && url.contains(&config.api_key))
            || config.timeouts.connect.is_zero()
            || config.timeouts.first_byte.is_zero()
            || config.timeouts.idle.is_zero()
        {
            return Err(ApiError::InvalidConfig);
        }
        let local = match base.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        if !config.api_key.trim().is_empty() && base.scheme() == "http" && !local {
            return Err(ApiError::InvalidConfig);
        }
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(concat!("Hortus/", env!("CARGO_PKG_VERSION"))),
        );
        if config.api_key.is_empty() {
            if config.format != ApiFormat::OpenAi || !local {
                return Err(ApiError::AuthRequired);
            }
        } else {
            let (name, value) = match config.format {
                ApiFormat::OpenAi => (AUTHORIZATION, format!("Bearer {}", config.api_key)),
                ApiFormat::Anthropic => (
                    reqwest::header::HeaderName::from_static("x-api-key"),
                    config.api_key.clone(),
                ),
            };
            let mut value = HeaderValue::from_str(&value).map_err(|_| ApiError::InvalidConfig)?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        if config.format == ApiFormat::Anthropic {
            headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        }
        let transport = factory.build(&config)?;
        Ok(Self {
            config,
            base,
            headers,
            session_id: session_id(),
            transport,
        })
    }

    fn url(&self, endpoint: &str) -> Url {
        let mut url = self.base.clone();
        let mut path = url.path().trim_end_matches('/');
        let mut had_endpoint_suffix = false;
        if let Some(base) = ["/chat/completions", "/messages", "/models"]
            .iter()
            .find_map(|suffix| path.strip_suffix(suffix))
        {
            path = base;
            had_endpoint_suffix = true;
        }
        let path = if path.is_empty() {
            "/v1".to_owned()
        } else if self.config.format == ApiFormat::Anthropic
            && !had_endpoint_suffix
            && !path.ends_with("/v1")
            && !path.ends_with("/v1beta")
        {
            format!("{path}/v1")
        } else {
            path.to_owned()
        };
        let result = format!("{path}/{endpoint}");
        url.set_path(&result);
        url
    }

    async fn request(
        &self,
        endpoint: &str,
        json: Option<Value>,
        cancel: &ApiCancellation,
    ) -> ApiResult<Response> {
        let mut headers = self.headers.clone();
        let accepts = if json.is_some() {
            "text/event-stream"
        } else {
            "application/json"
        };
        headers.insert(ACCEPT, HeaderValue::from_static(accepts));
        if json.is_some() {
            headers.insert("x-session-id", self.session_id.clone());
        }
        let tools = json
            .as_ref()
            .and_then(|json| json["tools"].as_array())
            .is_some_and(|tools| !tools.is_empty());
        let request = Request {
            url: self.url(endpoint),
            headers,
            json,
        };
        let response = interrupt(
            cancel,
            self.config.timeouts.first_byte,
            self.transport.send(request),
        )
        .await?;
        match response.status {
            200..=299 => Ok(response),
            401 | 403 => Err(ApiError::AuthRequired),
            429 => Err(ApiError::RateLimited),
            400 | 422 => {
                let body = self.read_error_body(response, cancel).await?;
                if tools && error_body_indicates_tools_unsupported(&body) {
                    Err(ApiError::ToolsUnsupported)
                } else if error_body_indicates_rate_limited(&body) {
                    Err(ApiError::RateLimited)
                } else {
                    Err(ApiError::InvalidConfig)
                }
            }
            404 => Err(ApiError::InvalidConfig),
            _ => Err(ApiError::NetworkError),
        }
    }

    async fn read_error_body(
        &self,
        mut response: Response,
        cancel: &ApiCancellation,
    ) -> ApiResult<Vec<u8>> {
        let mut body = Vec::new();
        let timeout_budget = self.config.timeouts.idle.min(Duration::from_secs(2));
        while body.len() < MAX_ERROR_BODY_BYTES {
            match next(&mut response, cancel, timeout_budget).await {
                Ok(Some(chunk)) => {
                    let remaining = MAX_ERROR_BODY_BYTES - body.len();
                    let take = chunk.len().min(remaining);
                    body.extend_from_slice(&chunk[..take]);
                }
                Ok(None) => break,
                Err(ApiError::Cancelled) => return Err(ApiError::Cancelled),
                Err(_) => break,
            }
        }
        // Only inspect bounded bytes in memory; never echo raw response text.
        Ok(body)
    }

    pub(super) async fn complete(
        &self,
        json: Value,
        cancel: &ApiCancellation,
        mut emit: impl FnMut(Delta<'_>, &crate::TurnUsage),
    ) -> ApiResult<Reply> {
        let format = self.config.format;
        let endpoint = match format {
            ApiFormat::OpenAi => "chat/completions",
            ApiFormat::Anthropic => "messages",
        };
        let start = tokio::time::Instant::now();
        let mut response = self.request(endpoint, Some(json), cancel).await?;
        let mut decoder = SseDecoder::default();
        let mut reply = Reply::default();
        let mut duration = self
            .config
            .timeouts
            .first_byte
            .saturating_sub(start.elapsed())
            .max(FIRST_CHUNK_TIMEOUT_FLOOR);
        let mut continued = true;
        while let Some(chunk) = next(&mut response, cancel, duration).await? {
            duration = self.config.timeouts.idle;
            let mut usage = false;
            continued = decoder.feed(&chunk, |event, data| {
                let continued = reply.apply(format, event, data, &mut |delta| match delta {
                    Delta::Usage => usage = true,
                    _ => emit(delta, &crate::TurnUsage::empty(crate::UsageScope::Turn)),
                })?;
                if std::mem::take(&mut usage) {
                    emit(Delta::Usage, &reply.usage);
                }
                Ok(continued)
            })?;
            if !continued {
                break;
            }
        }
        if continued {
            let mut usage = false;
            decoder.finish(|event, data| {
                let keep_going = reply.apply(format, event, data, &mut |delta| match delta {
                    Delta::Usage => usage = true,
                    _ => emit(delta, &crate::TurnUsage::empty(crate::UsageScope::Turn)),
                })?;
                if std::mem::take(&mut usage) {
                    emit(Delta::Usage, &reply.usage);
                }
                Ok(keep_going)
            })?;
        }
        reply.finish(format)?;
        Ok(reply)
    }

    pub(super) async fn models(&self, cancel: &ApiCancellation) -> ApiResult<Vec<String>> {
        let start = tokio::time::Instant::now();
        let mut response = self.request("models", None, cancel).await?;
        let mut bytes = Vec::new();
        let mut duration = self
            .config
            .timeouts
            .first_byte
            .saturating_sub(start.elapsed())
            .max(FIRST_CHUNK_TIMEOUT_FLOOR);
        while let Some(chunk) = next(&mut response, cancel, duration).await? {
            duration = self.config.timeouts.idle;
            if bytes.len().saturating_add(chunk.len()) > MAX_BYTES {
                return Err(ApiError::ProtocolError);
            }
            bytes.extend(chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| ApiError::ProtocolError)?;
        let data = value
            .as_array()
            .or_else(|| value.get("data").and_then(Value::as_array))
            .or_else(|| value.get("models").and_then(Value::as_array))
            .ok_or(ApiError::ProtocolError)?;
        let mut models: Vec<_> = data
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .or_else(|| item.get("id").and_then(Value::as_str))
                    .or_else(|| item.get("name").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| redact(id, &self.config.api_key))
            .collect();
        models.sort();
        models.dedup();
        Ok(models)
    }
}

fn error_body_indicates_tools_unsupported(body: &[u8]) -> bool {
    let lower = String::from_utf8_lossy(body).to_ascii_lowercase();
    let mentions_tool = lower.contains("tool") || lower.contains("function");
    let mentions_unsupported = lower.contains("unsupported")
        || lower.contains("not support")
        || lower.contains("not_support")
        || lower.contains("unknown")
        || lower.contains("unrecognized")
        || lower.contains("not allowed");
    mentions_tool && mentions_unsupported
}

const RATE_LIMIT_MARKERS: [&str; 10] = [
    "rate_limit",
    "rate-limited",
    "rate limit",
    "too many requests",
    "quota_exceeded",
    "quota exceeded",
    "usage_limit",
    "usage limit",
    "monthly allowance",
    "allowance exceeded",
];

fn error_body_indicates_rate_limited(body: &[u8]) -> bool {
    let lower = String::from_utf8_lossy(body).to_ascii_lowercase();
    RATE_LIMIT_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

async fn next(
    response: &mut Response,
    cancel: &ApiCancellation,
    duration: Duration,
) -> ApiResult<Option<Vec<u8>>> {
    interrupt(cancel, duration, async {
        response.body.next().await.transpose()
    })
    .await
}

async fn interrupt<T>(
    cancel: &ApiCancellation,
    duration: Duration,
    operation: impl Future<Output = ApiResult<T>>,
) -> ApiResult<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(ApiError::Cancelled),
        result = timeout(duration, operation) => result.map_err(|_| ApiError::Timeout)?,
    }
}
