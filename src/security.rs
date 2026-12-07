//! Security headers, CSRF protection and delays after failed attempts.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{api::ApiError, state::AppState};

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
    connect-src 'self'; font-src 'self'; manifest-src 'self'; object-src 'none'; \
    base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Sets security headers on all responses.
pub async fn headers(request: Request, next: Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();

    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    if is_api {
        // Images set their own caching, everything else is not cached.
        headers
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
    }
    response
}

/// CSRF protection: modifying requests must come from the same origin.
pub async fn csrf(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }

    let headers = request.headers();
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let host = expected_host(headers, state.config.trust_proxy);

    if origin_matches(origin, host) {
        next.run(request).await
    } else {
        tracing::warn!(
            "Request rejected: origin {:?} does not match host {:?}",
            origin,
            host
        );
        ApiError::new(StatusCode::FORBIDDEN, "Invalid request origin").into_response()
    }
}

fn expected_host(headers: &HeaderMap, trust_proxy: bool) -> Option<&str> {
    let forwarded = trust_proxy
        .then(|| headers.get("x-forwarded-host"))
        .flatten()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim);
    forwarded.or_else(|| headers.get(header::HOST).and_then(|v| v.to_str().ok()))
}

fn origin_matches(origin: Option<&str>, host: Option<&str>) -> bool {
    let (Some(origin), Some(host)) = (origin, host) else {
        return false;
    };
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .is_some_and(|authority| authority.eq_ignore_ascii_case(host))
}

/// Did the request come via HTTPS? Only detectable behind a trusted proxy.
pub fn is_https(headers: &HeaderMap, trust_proxy: bool) -> bool {
    trust_proxy
        && headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"))
}

/// Optional list of allowed host names (`ALLOWED_HOSTS`). Protects against
/// DNS rebinding: a foreign domain pointing to SEBO in the home network
/// is rejected. `/healthz` always stays reachable (Docker health check).
pub async fn allowed_host(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let allowed = &state.config.allowed_hosts;
    if allowed.is_empty() || request.uri().path() == "/healthz" {
        return next.run(request).await;
    }
    let host = expected_host(request.headers(), state.config.trust_proxy);
    if host.is_some_and(|host| host_allowed(host, allowed)) {
        next.run(request).await
    } else {
        tracing::warn!("Request rejected: host {host:?} is not in ALLOWED_HOSTS");
        ApiError::new(StatusCode::MISDIRECTED_REQUEST, "Unknown host").into_response()
    }
}

/// An entry matches the host with or without a port.
fn host_allowed(host: &str, allowed: &[String]) -> bool {
    let host = host.to_ascii_lowercase();
    let without_port = strip_port(&host);
    allowed
        .iter()
        .any(|entry| *entry == host || *entry == without_port)
}

fn strip_port(host: &str) -> &str {
    if host.starts_with('[') {
        // IPv6: [::1]:8080
        return host
            .split_once("]:")
            .map_or(host, |(ip, _)| &host[..=ip.len()]);
    }
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

/// Increasing delay after failed logins for a username. Deliberately not
/// per IP: cannot be bypassed with forged proxy headers.
///
/// In addition, failed attempts with the right password but a wrong code
/// are counted for 24 hours. A successful login does not reset this count,
/// so someone who knows the password cannot slowly try out TOTP codes.
#[derive(Debug, Default)]
pub struct Throttle {
    failures: u32,
    code_failures: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

pub const MAX_DELAY: Duration = Duration::from_secs(300);
pub const MAX_CODE_DELAY: Duration = Duration::from_secs(60 * 60);
const CODE_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

impl Throttle {
    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        self.blocked_until
            .and_then(|until| until.checked_duration_since(now))
            .filter(|wait| !wait.is_zero())
    }

    /// Wrong password.
    pub fn record_failure(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.update_block(now);
    }

    /// Right password, wrong code.
    pub fn record_code_failure(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.code_failures.push_back(now);
        self.update_block(now);
    }

    pub fn record_success(&mut self) {
        self.failures = 0;
        self.blocked_until = None;
    }

    /// Can the entry go without losing information?
    fn is_idle(&self, now: Instant) -> bool {
        self.failures == 0 && self.code_failures.is_empty() && self.wait_time(now).is_none()
    }

    fn update_block(&mut self, now: Instant) {
        while self
            .code_failures
            .front()
            .is_some_and(|first| now.duration_since(*first) > CODE_WINDOW)
        {
            self.code_failures.pop_front();
        }
        let delay = delay_for(self.failures, MAX_DELAY)
            .max(delay_for(self.code_failures.len() as u32, MAX_CODE_DELAY));
        self.blocked_until = (!delay.is_zero()).then(|| now + delay);
    }
}

/// Global delay across all usernames: slows down trying many names.
/// Counts failed attempts in the last 15 minutes, the first
/// `GLOBAL_FREE` without delay, then increasing up to `GLOBAL_MAX_DELAY`.
/// Milder than the per-name delay so an attacker cannot lock out all
/// users for long. A successful login does not reset it (otherwise an
/// attacker could clear it with their own account).
#[derive(Debug, Default)]
pub struct GlobalThrottle {
    failures: VecDeque<Instant>,
}

const GLOBAL_WINDOW: Duration = Duration::from_secs(15 * 60);
const GLOBAL_FREE: u32 = 20;
pub const GLOBAL_MAX_DELAY: Duration = Duration::from_secs(60);

impl GlobalThrottle {
    fn prune(&mut self, now: Instant) {
        while self
            .failures
            .front()
            .is_some_and(|first| now.duration_since(*first) > GLOBAL_WINDOW)
        {
            self.failures.pop_front();
        }
    }

    pub fn wait_time(&mut self, now: Instant) -> Option<Duration> {
        self.prune(now);
        let count = self.failures.len() as u32;
        let last = *self.failures.back()?;
        let delay = delay_for(count.saturating_sub(GLOBAL_FREE - 3), GLOBAL_MAX_DELAY);
        (last + delay)
            .checked_duration_since(now)
            .filter(|wait| !wait.is_zero())
    }

    pub fn record_failure(&mut self, now: Instant) {
        self.prune(now);
        self.failures.push_back(now);
    }
}

/// Maximum number of remembered usernames. Above that, entries without a
/// delay and without code failures are dropped.
const MAX_TRACKED_NAMES: usize = 10_000;

/// Delays for login and confirmations in the account: global and per
/// username. Also for unknown names, so the behavior does not reveal
/// whether a name exists.
#[derive(Debug, Default)]
pub struct LoginGuard {
    global: GlobalThrottle,
    names: std::collections::HashMap<String, Throttle>,
}

impl LoginGuard {
    pub fn wait_time(&mut self, username: &str, now: Instant) -> Option<Duration> {
        let user = self.names.get(username).and_then(|t| t.wait_time(now));
        let global = self.global.wait_time(now);
        user.max(global)
    }

    fn entry(&mut self, username: &str, now: Instant) -> &mut Throttle {
        if self.names.len() >= MAX_TRACKED_NAMES && !self.names.contains_key(username) {
            self.names.retain(|_, throttle| {
                !throttle.code_failures.is_empty() || throttle.wait_time(now).is_some()
            });
        }
        self.names.entry(username.to_string()).or_default()
    }

    /// Wrong password or unknown name.
    pub fn record_failure(&mut self, username: &str, now: Instant) {
        self.global.record_failure(now);
        self.entry(username, now).record_failure(now);
    }

    /// Right password, wrong code.
    pub fn record_code_failure(&mut self, username: &str, now: Instant) {
        self.global.record_failure(now);
        self.entry(username, now).record_code_failure(now);
    }

    pub fn record_success(&mut self, username: &str, now: Instant) {
        if let Some(throttle) = self.names.get_mut(username) {
            throttle.record_success();
            if throttle.is_idle(now) {
                self.names.remove(username);
            }
        }
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.names.len()
    }
}

/// The first 3 failed attempts without delay, then 2, 4, 8 … seconds up to `max`.
fn delay_for(failures: u32, max: Duration) -> Duration {
    if failures <= 3 {
        return Duration::ZERO;
    }
    let exponent = (failures - 3).min(16);
    Duration::from_secs(2u64.pow(exponent)).min(max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_failures_remain_after_success() {
        let now = Instant::now();
        let mut throttle = Throttle::default();
        // The attacker knows the password: 3 wrong codes, then a real login.
        for _ in 0..3 {
            throttle.record_code_failure(now);
        }
        throttle.record_success();
        // The next wrong code still causes a delay right away.
        throttle.record_code_failure(now);
        assert_eq!(throttle.wait_time(now), Some(Duration::from_secs(2)));
        // After 24 hours old failed attempts no longer count.
        let later = now + CODE_WINDOW + Duration::from_secs(1);
        throttle.record_success();
        throttle.record_code_failure(later);
        assert_eq!(throttle.wait_time(later), None);
    }

    #[test]
    fn delay_per_username() {
        let now = Instant::now();
        let mut guard = LoginGuard::default();
        for _ in 0..4 {
            guard.record_failure("anna", now);
        }
        assert_eq!(guard.wait_time("anna", now), Some(Duration::from_secs(2)));
        // Another name is not locked (globally only after more failures).
        assert_eq!(guard.wait_time("ben", now), None);
        // Success only resets the own name.
        guard.record_success("anna", now);
        assert_eq!(guard.wait_time("anna", now), None);
        assert_eq!(guard.tracked(), 0);

        // Code failures stay counted for 24 h even after success.
        for _ in 0..3 {
            guard.record_code_failure("ben", now);
        }
        guard.record_success("ben", now);
        guard.record_code_failure("ben", now);
        assert_eq!(guard.wait_time("ben", now), Some(Duration::from_secs(2)));
    }

    #[test]
    fn global_delay_across_all_names() {
        let now = Instant::now();
        let mut guard = LoginGuard::default();
        // Many names with one attempt each: long without delay, then increasing.
        for i in 0..GLOBAL_FREE {
            guard.record_failure(&format!("name{i}"), now);
        }
        assert_eq!(guard.wait_time("new", now), None);
        guard.record_failure("one-more", now);
        assert_eq!(guard.wait_time("new", now), Some(Duration::from_secs(2)));
        for i in 0..50 {
            guard.record_failure(&format!("x{i}"), now);
        }
        assert_eq!(guard.wait_time("new", now), Some(GLOBAL_MAX_DELAY));
        // A successful login does not clear the global count.
        guard.record_success("new", now);
        assert_eq!(guard.wait_time("new", now), Some(GLOBAL_MAX_DELAY));
        // After the time window it is over.
        let later = now + GLOBAL_WINDOW + Duration::from_secs(1);
        assert_eq!(guard.wait_time("new", later), None);
    }

    #[test]
    fn remembered_names_are_limited() {
        let now = Instant::now();
        let mut guard = LoginGuard::default();
        for i in 0..MAX_TRACKED_NAMES + 100 {
            guard.record_failure(&format!("n{i}"), now);
        }
        assert!(guard.tracked() <= MAX_TRACKED_NAMES + 1);
        // Names with code failures are never dropped.
        let mut guard = LoginGuard::default();
        guard.record_code_failure("target", now);
        for i in 0..MAX_TRACKED_NAMES + 100 {
            guard.record_failure(&format!("n{i}"), now);
        }
        assert!(guard.names.contains_key("target"));
    }

    #[test]
    fn allowed_hosts() {
        let allowed = vec!["sebo.example.com".to_string(), "192.168.1.5".to_string()];
        assert!(host_allowed("sebo.example.com", &allowed));
        assert!(host_allowed("SEBO.example.com:443", &allowed));
        assert!(host_allowed("192.168.1.5:8080", &allowed));
        assert!(!host_allowed("evil.example", &allowed));
        assert!(!host_allowed("sebo.example.com.evil.example", &allowed));
        assert_eq!(strip_port("[::1]:8080"), "[::1]");
        assert_eq!(strip_port("[::1]"), "[::1]");
        assert_eq!(strip_port("host"), "host");
    }

    #[test]
    fn delay_increases() {
        assert_eq!(delay_for(1, MAX_DELAY), Duration::ZERO);
        assert_eq!(delay_for(3, MAX_DELAY), Duration::ZERO);
        assert_eq!(delay_for(4, MAX_DELAY), Duration::from_secs(2));
        assert_eq!(delay_for(5, MAX_DELAY), Duration::from_secs(4));
        assert_eq!(delay_for(20, MAX_DELAY), MAX_DELAY);
        assert_eq!(delay_for(u32::MAX, MAX_DELAY), MAX_DELAY);
        assert_eq!(delay_for(20, MAX_CODE_DELAY), MAX_CODE_DELAY);

        let now = Instant::now();
        let mut throttle = Throttle::default();
        for _ in 0..4 {
            throttle.record_failure(now);
        }
        assert_eq!(throttle.wait_time(now), Some(Duration::from_secs(2)));
        assert_eq!(throttle.wait_time(now + Duration::from_secs(3)), None);
        throttle.record_success();
        assert_eq!(throttle.wait_time(now), None);
    }

    #[test]
    fn check_origin() {
        assert!(origin_matches(
            Some("http://192.168.1.5:8080"),
            Some("192.168.1.5:8080")
        ));
        assert!(origin_matches(
            Some("https://sebo.example.com"),
            Some("sebo.example.com")
        ));
        assert!(!origin_matches(
            Some("https://evil.example"),
            Some("sebo.example.com")
        ));
        assert!(!origin_matches(Some("null"), Some("sebo.example.com")));
        assert!(!origin_matches(None, Some("sebo.example.com")));
    }

    #[test]
    fn proxy_headers_only_with_trust_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "internal:8080".parse().unwrap());
        headers.insert("x-forwarded-host", "sebo.example.com".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(expected_host(&headers, false), Some("internal:8080"));
        assert_eq!(expected_host(&headers, true), Some("sebo.example.com"));
        assert!(!is_https(&headers, false));
        assert!(is_https(&headers, true));
    }
}
