use crate::error::{LinuxDmError, Result};
use crate::filename::{parse_content_disposition, sanitize_filename};
use crate::models::{DownloadSecrets, ProbeResult, ProxyConfig, ProxyMode};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_RANGE, CONTENT_TYPE, COOKIE, ETAG, LAST_MODIFIED, RANGE, REFERER, USER_AGENT,
};
use reqwest::{Client, Proxy, RequestBuilder, StatusCode};
use std::time::Duration;
use url::Url;

pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) LinuxDM/1.0.0";

/// Build a reqwest HTTP client respecting proxy settings and strict TLS verification (NFR-S4).
pub fn build_http_client(proxy: &ProxyConfig) -> Result<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(45))
        .pool_max_idle_per_host(32)
        .redirect(reqwest::redirect::Policy::limited(10));

    // Note: danger_accept_invalid_certs is intentionally NEVER enabled (NFR-S4).
    match proxy.mode {
        ProxyMode::System => {
            // reqwest uses system env proxies (HTTP_PROXY/HTTPS_PROXY/ALL_PROXY) by default
        }
        ProxyMode::None => {
            builder = builder.no_proxy();
        }
        ProxyMode::Manual => {
            if let Some(ref proxy_url) = proxy.url {
                if !proxy_url.trim().is_empty() {
                    let mut p = Proxy::all(proxy_url.trim())
                        .map_err(|e| LinuxDmError::InvalidUrl(format!("Invalid proxy URL: {e}")))?;
                    if let (Some(u), Some(pw)) = (&proxy.username, &proxy.password) {
                        if !u.is_empty() {
                            p = p.basic_auth(u, pw);
                        }
                    }
                    builder = builder.proxy(p);
                }
            }
        }
    }

    Ok(builder.build()?)
}

/// Apply cookies, referrer, user-agent, custom headers, and Basic auth to a request.
pub fn apply_request_context(
    mut req: RequestBuilder,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> RequestBuilder {
    let mut header_map = HeaderMap::new();

    let ua = secrets
        .and_then(|s| s.user_agent.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    if let Ok(v) = HeaderValue::from_str(ua) {
        header_map.insert(USER_AGENT, v);
    }

    if let Some(r) = referrer.filter(|s| !s.trim().is_empty()) {
        if let Ok(v) = HeaderValue::from_str(r) {
            header_map.insert(REFERER, v);
        }
    }

    if let Some(sec) = secrets {
        if let Some(ref cookies) = sec.cookies {
            if !cookies.trim().is_empty() {
                if let Ok(v) = HeaderValue::from_str(cookies) {
                    header_map.insert(COOKIE, v);
                }
            }
        }
        for (k, v) in &sec.headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                header_map.insert(name, val);
            }
        }
        if let Some(ref auth) = sec.auth {
            req = req.basic_auth(&auth.username, Some(&auth.password));
        }
    }

    req.headers(header_map)
}

/// Probe a URL to learn its final URL, size, range support, ETag, Last-Modified,
/// Content-Disposition filename, and MIME type (ENG-02).
pub async fn probe_url(
    client: &Client,
    raw_url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<ProbeResult> {
    let parsed = Url::parse(raw_url).map_err(|e| LinuxDmError::InvalidUrl(e.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(LinuxDmError::InvalidUrl(format!(
            "Unsupported URL scheme: {}",
            parsed.scheme()
        )));
    }

    // Attempt 1: HEAD request
    let head_req = apply_request_context(client.head(raw_url), referrer, secrets);
    let head_resp = head_req.send().await;

    let mut result_from_head: Option<ProbeResult> = None;

    if let Ok(resp) = head_resp {
        if resp.status().is_success() {
            let probe = extract_probe_from_headers(resp.url().as_str(), resp.headers(), false);
            // If HEAD gave us both size and clear Accept-Ranges, we're done!
            if probe.size.is_some() && probe.resumable {
                return Ok(probe);
            }
            // HTML documents (e.g. video pages handed off to yt-dlp) do not benefit from a
            // second `GET Range: bytes=0-0` round trip.
            if probe.mime.as_deref().is_some_and(|m| {
                m.eq_ignore_ascii_case("text/html")
                    || m.eq_ignore_ascii_case("application/xhtml+xml")
            }) {
                return Ok(probe);
            }
            result_from_head = Some(probe);
        } else if matches!(
            resp.status(),
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::GONE
        ) {
            // Some servers reject HEAD with 403/405 but allow GET; fall through to GET probe
            // only if 405/403; for 404/410 still verify with GET just in case, or let GET report status.
        }
    }

    // Attempt 2: GET with `Range: bytes=0-0` to verify true range support & total size
    let get_req = apply_request_context(client.get(raw_url), referrer, secrets)
        .header(RANGE, "bytes=0-0");
    let resp = get_req.send().await?;
    let status = resp.status();

    if status == StatusCode::PARTIAL_CONTENT {
        let mut probe = extract_probe_from_headers(resp.url().as_str(), resp.headers(), true);
        if let Some(h) = result_from_head {
            merge_probe_fallback(&mut probe, h);
        }
        return Ok(probe);
    }

    if status.is_success() {
        // Server returned 200 OK instead of 206 -> Range requests are NOT supported
        let mut probe = extract_probe_from_headers(resp.url().as_str(), resp.headers(), false);
        probe.resumable = false;
        if let Some(h) = result_from_head {
            merge_probe_fallback(&mut probe, h);
            probe.resumable = false;
        }
        return Ok(probe);
    }

    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        // Could be a 0-byte file; if HEAD succeeded with size=0, return that
        if let Some(h) = result_from_head {
            return Ok(h);
        }
    }

    Err(LinuxDmError::HttpStatus {
        status: status.as_u16(),
        message: status.canonical_reason().unwrap_or("HTTP error").to_string(),
    })
}

fn extract_probe_from_headers(
    final_url: &str,
    headers: &HeaderMap,
    is_partial_content: bool,
) -> ProbeResult {
    let mut size: Option<u64> = None;
    let mut resumable = is_partial_content;

    if let Some(cr) = headers.get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
        // Format: "bytes 0-0/12345" or "bytes 0-0/*"
        if let Some(total_str) = cr.rsplit('/').next() {
            if let Ok(total) = total_str.trim().parse::<u64>() {
                size = Some(total);
                resumable = true;
            }
        }
    }

    if size.is_none() && !is_partial_content {
        size = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
    }

    if !resumable {
        if let Some(ar) = headers.get(ACCEPT_RANGES).and_then(|v| v.to_str().ok()) {
            if ar.to_ascii_lowercase().contains("bytes") {
                resumable = true;
            }
        }
    }

    let etag = headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    let last_modified = headers
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    let suggested_filename = headers
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition)
        .map(|name| sanitize_filename(&name));

    let mime = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).trim().to_string());

    ProbeResult {
        final_url: final_url.to_string(),
        size,
        resumable,
        etag,
        last_modified,
        suggested_filename,
        mime,
    }
}

fn merge_probe_fallback(primary: &mut ProbeResult, fallback: ProbeResult) {
    if primary.size.is_none() {
        primary.size = fallback.size;
    }
    if primary.etag.is_none() {
        primary.etag = fallback.etag;
    }
    if primary.last_modified.is_none() {
        primary.last_modified = fallback.last_modified;
    }
    if primary.suggested_filename.is_none() {
        primary.suggested_filename = fallback.suggested_filename;
    }
    if primary.mime.is_none() {
        primary.mime = fallback.mime;
    }
}
