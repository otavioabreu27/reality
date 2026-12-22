use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Value};

use super::TestEnv;

/// One HTTP request observed by the fake SkillMD server.
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub target: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == needle)
            .map(|(_, value)| value.as_str())
    }
}

/// Canned HTTP response returned by the fake SkillMD server.
#[derive(Debug, Clone)]
pub struct FakeResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl FakeResponse {
    pub fn json(value: serde_json::Value) -> Self {
        Self::json_status(200, value)
    }

    pub fn json_status(status: u16, value: serde_json::Value) -> Self {
        Self {
            status,
            content_type: "application/json".to_string(),
            body: serde_json::to_vec(&value).expect("serialize fake JSON response"),
            headers: Vec::new(),
        }
    }

    pub fn bytes(body: impl Into<Vec<u8>>) -> Self {
        Self::status_bytes(200, body)
    }

    pub fn status_bytes(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "application/octet-stream".to_string(),
            body: body.into(),
            headers: Vec::new(),
        }
    }

    pub fn not_found() -> Self {
        Self::json_status(404, serde_json::json!({"error": "not_found"}))
    }

    pub fn redirect(status: u16, location: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain".to_string(),
            body: Vec::new(),
            headers: vec![("Location".to_string(), location.into())],
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Hermetic loopback fake SkillMD HTTP server using only std networking/threads.
pub struct FakeSkillmdServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeSkillmdServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest) -> FakeResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake SkillMD server");
        listener
            .set_nonblocking(true)
            .expect("set fake SkillMD listener nonblocking");
        let addr = listener.local_addr().expect("fake SkillMD server addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(handler);
        let requests_clone = Arc::clone(&requests);
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        if let Some(request) = read_request(&mut stream) {
                            let response = handler(&request);
                            requests_clone
                                .lock()
                                .expect("lock fake SkillMD requests")
                                .push(request);
                            let _ = write_response(&mut stream, &response);
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .expect("lock fake SkillMD requests")
            .clone()
    }
}

impl Drop for FakeSkillmdServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(end) = find_header_end(&buffer) {
            break end;
        }
        if buffer.len() > 64 * 1024 {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            Err(_) => return None,
        }
    };

    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (key, value) = line.split_once(':')?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        if key == "content-length" {
            content_length = value.parse().unwrap_or(0);
        }
        headers.push((key, value));
    }

    let mut body = buffer[header_end..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => body.extend_from_slice(&chunk[..read]),
            Err(_) => break,
        }
    }
    body.truncate(content_length);

    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (target.clone(), None),
    };

    Some(RecordedRequest {
        method,
        target,
        path,
        query,
        headers,
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &FakeResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Response",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        reason,
        response.content_type,
        response.body.len()
    );
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()?;
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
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

pub fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

/// Mutable route table shared with a [`FakeSkillmdServer`].
pub type Routes = Arc<Mutex<HashMap<String, FakeResponse>>>;

/// Start a fake SkillMD server whose routes can be registered and mutated by tests.
pub fn dynamic_server() -> (FakeSkillmdServer, Routes) {
    let routes: Routes = Arc::new(Mutex::new(HashMap::new()));
    let handler_routes = Arc::clone(&routes);
    let server = FakeSkillmdServer::start(move |request| {
        if request.method != "GET" {
            return FakeResponse::status_bytes(405, "method not allowed");
        }
        handler_routes
            .lock()
            .expect("lock routes")
            .get(&request.target)
            .cloned()
            .unwrap_or_else(FakeResponse::not_found)
    });
    (server, routes)
}

pub fn set_route(routes: &Routes, target: &str, response: FakeResponse) {
    routes
        .lock()
        .expect("lock routes")
        .insert(target.to_string(), response);
}

pub fn metadata_json(
    slug: &str,
    verified: bool,
    license: Option<&str>,
    flags: &[&str],
    verdict: Option<&str>,
    deps: &[&str],
) -> Value {
    let mut value = json!({
        "slug": slug,
        "verified": verified,
        "license": license,
        "source_repo": "https://github.com/acme/skills/tree/main/skills",
        "commit_sha": "0123456789abcdef0123456789abcdef01234567",
        "security_flags": flags,
        "deps": deps,
    });
    if let Some(verdict) = verdict {
        value["ai_audit_verdict"] = json!(verdict);
    }
    value
}

pub fn safe_metadata(slug: &str) -> Value {
    metadata_json(slug, true, Some("MIT"), &[], Some("pass"), &[])
}

pub fn skill_md_bytes(name: &str, description: &str, body: &str) -> Vec<u8> {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n").into_bytes()
}

pub fn inline_entry(path: &str, bytes: &[u8]) -> Value {
    json!({
        "path": path,
        "content_base64": base64_encode(bytes),
        "storage": "r2",
    })
}

pub fn inline_entry_with_sha(path: &str, bytes: &[u8]) -> Value {
    json!({
        "path": path,
        "content_base64": base64_encode(bytes),
        "sha256": sha256_hex(bytes),
        "size_bytes": bytes.len(),
        "storage": "r2",
    })
}

pub fn bundle_json(slug: &str, files: Vec<Value>) -> Value {
    json!({"slug": slug, "files": files})
}

pub fn register_skill(routes: &Routes, locator: &str, metadata: Value, bundle: Value) {
    let base = format!("/api/skills/{locator}");
    set_route(routes, &base, FakeResponse::json(metadata));
    set_route(
        routes,
        &format!("{base}/bundle?format=json"),
        FakeResponse::json(bundle),
    );
}

pub fn register_single(
    routes: &Routes,
    locator: &str,
    name: &str,
    description: &str,
    body: &str,
    metadata: Value,
) -> Vec<u8> {
    let skill_md = skill_md_bytes(name, description, body);
    register_skill(
        routes,
        locator,
        metadata,
        bundle_json(locator, vec![inline_entry("SKILL.md", &skill_md)]),
    );
    skill_md
}

pub fn assert_only_get_requests(requests: &[RecordedRequest]) {
    assert!(
        !requests.is_empty(),
        "expected the fake SkillMD server to receive requests"
    );
    for request in requests {
        assert_eq!(
            request.method, "GET",
            "provider must only issue GET requests, saw {} {}",
            request.method, request.target
        );
        assert_eq!(
            request.header("authorization"),
            None,
            "provider must not send authentication headers"
        );
    }
}

pub fn request_targets(requests: &[RecordedRequest]) -> Vec<String> {
    requests
        .iter()
        .map(|request| request.target.clone())
        .collect()
}

/// Run an `rlt` command pointed at the fake SkillMD base URL.
pub fn provider_command(env: &TestEnv, base: &str) -> assert_cmd::Command {
    let mut cmd = env.rlt();
    cmd.env("RLT_SKILLMD_API_BASE", base);
    cmd
}

/// Run an `rlt` command pointed at the fake SkillMD base URL in a specific directory.
pub fn provider_command_in(
    env: &TestEnv,
    base: &str,
    dir: &std::path::Path,
) -> assert_cmd::Command {
    let mut cmd = provider_command(env, base);
    cmd.current_dir(dir);
    cmd
}

/// Create the `work` Reality and shift a fresh Git Workspace to it, returning the Workspace.
pub fn setup_reality(env: &TestEnv) -> PathBuf {
    let ws = env.create_git_workspace("app");
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    ws
}

/// Resolve the immutable Skill Store directory for a content hash.
pub fn store_dir_for(env: &TestEnv, skill: &str, content_hash: &str) -> PathBuf {
    let hex = content_hash
        .strip_prefix("sha256:")
        .expect("sha256 content hash");
    env.data_home
        .join("reality/store/skills")
        .join(skill)
        .join(hex)
}
