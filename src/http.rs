//! Small, isolated HTTP/1.1 GET client with rustls-backed TLS.
//!
//! Both Skill Provider adapters and the auto-updater consume this module. It intentionally
//! supports only read-only `GET` requests with bounded timeouts, bounded redirect following,
//! and bounded response sizes, no authentication headers, and no runtime dependency on
//! external tools such as curl.

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 5;

/// Minimal HTTP response returned by [`get`] after redirects are resolved.
pub(crate) struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

struct RawHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// Perform a bounded HTTP/HTTPS `GET` request, following at most five redirects.
pub(crate) fn get(url: &str, max_body_bytes: usize) -> Result<HttpResponse> {
    let mut current = url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        let response = get_once(&current, max_body_bytes)?;
        if is_redirect(response.status) {
            if hop == MAX_REDIRECTS {
                bail!("too many HTTP redirects while fetching {url}");
            }
            let location = response
                .headers
                .iter()
                .find(|(key, _)| key == "location")
                .map(|(_, value)| value.as_str())
                .ok_or_else(|| {
                    anyhow!(
                        "HTTP redirect {} from {current} is missing a Location header",
                        response.status
                    )
                })?;
            current = resolve_redirect_url(&current, location)?;
            continue;
        }
        return Ok(HttpResponse {
            status: response.status,
            body: response.body,
        });
    }
    unreachable!("redirect loop either returns a response or fails")
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn resolve_redirect_url(current: &str, location: &str) -> Result<String> {
    let location = location.trim();
    if location.is_empty() {
        bail!("empty HTTP redirect Location from {current}");
    }
    if location
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        bail!("invalid HTTP redirect Location from {current}");
    }
    let has_scheme = |prefix: &str| {
        location
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    if has_scheme("http://") || has_scheme("https://") {
        ParsedUrl::parse(location)?;
        return Ok(location.to_string());
    }
    if location.starts_with('/') && !location.starts_with("//") {
        let base = ParsedUrl::parse(current)?;
        return Ok(format!(
            "{}://{}{}",
            base.scheme, base.host_header, location
        ));
    }
    bail!("unsupported HTTP redirect Location '{location}' from {current}");
}

fn get_once(url: &str, max_body_bytes: usize) -> Result<RawHttpResponse> {
    let parsed = ParsedUrl::parse(url)?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: rlt/{}\r\nAccept: application/json, */*\r\nConnection: close\r\n\r\n",
        parsed.path_and_query,
        parsed.host_header,
        env!("CARGO_PKG_VERSION"),
    );

    let addresses: Vec<_> = (parsed.host.as_str(), parsed.port)
        .to_socket_addrs()
        .with_context(|| format!("failed to resolve host '{}' for {url}", parsed.host))?
        .collect();
    if addresses.is_empty() {
        bail!("failed to resolve host '{}' for {url}", parsed.host);
    }

    let mut last_error: Option<std::io::Error> = None;
    let mut stream: Option<TcpStream> = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let stream = stream.ok_or_else(|| {
        let detail = last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "no addresses".to_string());
        anyhow!("failed to connect to {url}: {detail}")
    })?;
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .with_context(|| format!("failed to configure read timeout for {url}"))?;
    stream
        .set_write_timeout(Some(IO_TIMEOUT))
        .with_context(|| format!("failed to configure write timeout for {url}"))?;

    if parsed.scheme == "https" {
        let config = tls_config()?;
        let server_name = rustls::pki_types::ServerName::try_from(parsed.host.clone())
            .with_context(|| format!("invalid TLS server name '{}' in {url}", parsed.host))?;
        let connection = rustls::ClientConnection::new(config, server_name)
            .with_context(|| format!("failed to initialize TLS connection to {url}"))?;
        let mut tls_stream = rustls::StreamOwned::new(connection, stream);
        send_and_read(&mut tls_stream, request.as_bytes(), max_body_bytes, url)
    } else {
        let mut plain_stream = stream;
        send_and_read(&mut plain_stream, request.as_bytes(), max_body_bytes, url)
    }
}

fn send_and_read<S: Read + Write>(
    stream: &mut S,
    request: &[u8],
    max_body_bytes: usize,
    url: &str,
) -> Result<RawHttpResponse> {
    stream
        .write_all(request)
        .with_context(|| format!("failed to write HTTP request to {url}"))?;
    stream
        .flush()
        .with_context(|| format!("failed to flush HTTP request to {url}"))?;

    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(end) = find_header_end(&buffer) {
            break end;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            bail!(
                "HTTP response headers from {url} exceed the maximum of {} bytes",
                MAX_HEADER_BYTES
            );
        }
        let read = stream
            .read(&mut chunk)
            .with_context(|| format!("failed to read HTTP response from {url}"))?;
        if read == 0 {
            bail!("connection closed before receiving HTTP response headers from {url}");
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let prefetched = buffer[header_end..].to_vec();
    let (status, headers) = parse_head(&head, url)?;

    if let Some(encoding) = headers
        .iter()
        .find(|(key, _)| key == "content-encoding")
        .map(|(_, value)| value.as_str())
    {
        if !encoding.eq_ignore_ascii_case("identity") {
            bail!("unsupported HTTP content-encoding '{encoding}' from {url}");
        }
    }

    let is_chunked = headers
        .iter()
        .find(|(key, _)| key == "transfer-encoding")
        .map(|(_, value)| value.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let content_length =
        match headers
            .iter()
            .find(|(key, _)| key == "content-length")
            .map(|(_, value)| value.trim())
        {
            Some(value) => Some(value.parse::<usize>().with_context(|| {
                format!("invalid Content-Length '{value}' in response from {url}")
            })?),
            None => None,
        };

    let body = if is_chunked {
        decode_chunked(stream, prefetched, max_body_bytes, url)?
    } else if let Some(length) = content_length {
        if length > max_body_bytes {
            bail!("HTTP response body from {url} exceeds the limit of {max_body_bytes} bytes");
        }
        let mut body = Vec::with_capacity(length);
        let mut chain = Cursor::new(prefetched).chain(stream);
        chain
            .by_ref()
            .take(length as u64)
            .read_to_end(&mut body)
            .with_context(|| format!("failed to read HTTP response body from {url}"))?;
        if body.len() != length {
            bail!(
                "truncated HTTP response body from {url}: expected {length} bytes, got {}",
                body.len()
            );
        }
        body
    } else {
        let mut body = Vec::new();
        let mut chain = Cursor::new(prefetched).chain(stream);
        loop {
            if body.len() > max_body_bytes {
                bail!("HTTP response body from {url} exceeds the limit of {max_body_bytes} bytes");
            }
            let read = chain
                .read(&mut chunk)
                .with_context(|| format!("failed to read HTTP response body from {url}"))?;
            if read == 0 {
                break;
            }
            if body.len() + read > max_body_bytes {
                bail!("HTTP response body from {url} exceeds the limit of {max_body_bytes} bytes");
            }
            body.extend_from_slice(&chunk[..read]);
        }
        body
    };

    Ok(RawHttpResponse {
        status,
        headers,
        body,
    })
}

fn decode_chunked<S: Read>(
    stream: &mut S,
    prefetched: Vec<u8>,
    max_body_bytes: usize,
    url: &str,
) -> Result<Vec<u8>> {
    let chain = Cursor::new(prefetched).chain(stream);
    let mut reader = BufReader::new(chain);
    let mut body = Vec::new();
    loop {
        let mut line = Vec::new();
        let read = reader
            .read_until(b'\n', &mut line)
            .with_context(|| format!("failed to read chunked HTTP response from {url}"))?;
        if read == 0 {
            bail!("truncated chunked HTTP response from {url}");
        }
        let line_text = String::from_utf8_lossy(&line);
        let size_part = line_text.trim().split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_part, 16)
            .with_context(|| format!("invalid chunk size '{size_part}' from {url}"))?;
        if size == 0 {
            loop {
                let mut trailer = Vec::new();
                let read = reader
                    .read_until(b'\n', &mut trailer)
                    .with_context(|| format!("failed to read chunked trailer from {url}"))?;
                if read == 0 || trailer.iter().all(|b| b.is_ascii_whitespace()) {
                    break;
                }
            }
            break;
        }
        if body.len().saturating_add(size) > max_body_bytes {
            bail!("HTTP response body from {url} exceeds the limit of {max_body_bytes} bytes");
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader
            .read_exact(&mut body[start..])
            .with_context(|| format!("truncated chunked HTTP response from {url}"))?;
        let mut terminator = [0u8; 2];
        reader
            .read_exact(&mut terminator)
            .with_context(|| format!("truncated chunked HTTP response from {url}"))?;
        if &terminator != b"\r\n" {
            bail!("malformed chunk terminator in HTTP response from {url}");
        }
    }
    Ok(body)
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
        return Some(pos + 4);
    }
    buffer
        .windows(2)
        .position(|window| window == b"\n\n")
        .map(|pos| pos + 2)
}

fn parse_head(head: &str, url: &str) -> Result<(u16, Vec<(String, String)>)> {
    let mut lines = head.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| anyhow!("empty HTTP response from {url}"))?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/") {
        bail!("malformed HTTP status line from {url}: '{status_line}'");
    }
    let status = parts
        .next()
        .ok_or_else(|| anyhow!("missing HTTP status code from {url}"))?
        .parse::<u16>()
        .with_context(|| format!("invalid HTTP status code from {url}"))?;

    let mut headers = Vec::new();
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            bail!("malformed HTTP header line from {url}: '{line}'");
        };
        headers.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    Ok((status, headers))
}

struct ParsedUrl {
    scheme: String,
    host: String,
    port: u16,
    host_header: String,
    path_and_query: String,
}

impl ParsedUrl {
    fn parse(url: &str) -> Result<Self> {
        let Some((scheme, rest)) = url.split_once("://") else {
            bail!("unsupported URL '{url}': expected http:// or https://");
        };
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            bail!("unsupported URL scheme '{scheme}' in '{url}'");
        }
        if rest.is_empty() {
            bail!("invalid URL '{url}': missing host");
        }
        if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!("invalid URL '{url}': contains whitespace or control characters");
        }

        let (authority, path_and_query) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        if authority.is_empty() || authority.contains('@') {
            bail!("invalid URL authority in '{url}'");
        }

        let default_port = if scheme == "https" { 443 } else { 80 };
        let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
            let Some(end) = stripped.find(']') else {
                bail!("invalid IPv6 host in '{url}'");
            };
            let host = &stripped[..end];
            let remainder = &stripped[end + 1..];
            let port = if remainder.is_empty() {
                default_port
            } else if let Some(port_str) = remainder.strip_prefix(':') {
                parse_port(port_str, url)?
            } else {
                bail!("invalid IPv6 authority in '{url}'");
            };
            (format!("[{host}]"), port)
        } else if let Some((host, port_str)) = authority.rsplit_once(':') {
            if host.contains(':') {
                bail!("invalid host in '{url}'; wrap IPv6 addresses in brackets");
            }
            (host.to_string(), parse_port(port_str, url)?)
        } else {
            (authority.to_string(), default_port)
        };
        if host.is_empty() {
            bail!("invalid URL '{url}': missing host");
        }

        let host_header = if port == default_port {
            host.clone()
        } else {
            format!("{host}:{port}")
        };
        Ok(Self {
            scheme,
            host: host.trim_matches(['[', ']']).to_string(),
            port,
            host_header,
            path_and_query: path_and_query.to_string(),
        })
    }
}

fn parse_port(value: &str, url: &str) -> Result<u16> {
    if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()) {
        bail!("invalid port '{value}' in '{url}'");
    }
    value
        .parse::<u16>()
        .with_context(|| format!("invalid port '{value}' in '{url}'"))
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<std::result::Result<Arc<rustls::ClientConfig>, String>> =
        OnceLock::new();
    let result = CONFIG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // rustls 0.23.48+ deprecates the ring-only default provider in favour of aws-lc-rs,
        // but rlt deliberately uses ring for small static musl/macOS builds.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|err| err.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(config))
    });
    result
        .clone()
        .map_err(|err| anyhow!("failed to initialize TLS client: {err}"))
}
