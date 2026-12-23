//! Single-resource WebDAV handler for the SP V3 commit point.
//! Caddy authenticates clients, strips user-supplied X-SP-Proxy, and inserts
//! a private credential. All writes to this path must go through this service.
use anyhow::{Context, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode as Code, header},
    response::{IntoResponse, Response},
    routing::any,
};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
};
use uuid::Uuid;
#[derive(Clone)]
struct Gate {
    dir: PathBuf,
    secret: String,
    route: String,
}
fn tag(data: &[u8]) -> String {
    format!("\"{:x}\"", Sha256::digest(data))
}
impl Gate {
    fn access(&self, method: Method, h: HeaderMap, body: Bytes) -> std::io::Result<Response> {
        let write = method == Method::PUT;
        let path = self.dir.join("sync-ops.json");
        // Lock the directory's stable inode, never the head inode replaced by rename.
        // Competing processes use the same lock. All blocking work is one non-cancellable job.
        let dir = File::open(&self.dir)?;
        if write {
            dir.lock()?
        }
        let old = match fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let etag = old.as_deref().map(tag);
        if !write {
            let (Some(data), Some(etag)) = (old, etag) else {
                return Ok(Code::NOT_FOUND.into_response());
            };
            if method.as_str() == "PROPFIND" {
                let xml = format!(
                    r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>{}</d:href><d:propstat><d:prop><d:getetag>{etag}</d:getetag><d:getcontentlength>{}</d:getcontentlength><d:resourcetype/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#,
                    self.route,
                    data.len()
                );
                return Ok((
                    Code::MULTI_STATUS,
                    [(header::CONTENT_TYPE, "application/xml")],
                    xml,
                )
                    .into_response());
            }
            return Ok((
                [
                    (header::ETAG, etag),
                    (
                        header::HeaderName::from_static("x-sp-commit"),
                        "cas-v1".into(),
                    ),
                    (header::CACHE_CONTROL, "no-store".into()),
                ],
                data,
            )
                .into_response());
        }
        if !body.starts_with(b"pf_CE3__") && !body.starts_with(b"pf_E3__") {
            return Ok(Code::UNSUPPORTED_MEDIA_TYPE.into_response());
        }
        match (
            h.get(header::IF_MATCH),
            h.get(header::IF_NONE_MATCH),
            etag.as_ref(),
        ) {
            (Some(v), None, Some(actual)) if v.as_bytes() == actual.as_bytes() => {}
            (None, Some(v), None) if v == "*" => {}
            (None, None, None) => {}
            (None, None, Some(_)) => return Ok(Code::PRECONDITION_REQUIRED.into_response()),
            _ => return Ok(Code::PRECONDITION_FAILED.into_response()),
        }
        let tmp = self.dir.join(format!(".pending-{}", Uuid::new_v4()));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        if let Err(e) = f
            .write_all(&body)
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(&tmp, &path))
        {
            let _ = fs::remove_file(tmp);
            return Err(e);
        }
        dir.sync_all()?;
        Ok((
            if old.is_some() {
                Code::NO_CONTENT
            } else {
                Code::CREATED
            },
            [(header::ETAG, tag(&body))],
        )
            .into_response())
    }
}
async fn handle(State(g): State<Arc<Gate>>, method: Method, h: HeaderMap, body: Bytes) -> Response {
    if h.get("x-sp-proxy").map(|v| v.as_bytes()) != Some(g.secret.as_bytes()) {
        return Code::FORBIDDEN.into_response();
    }
    if !matches!(method.as_str(), "GET" | "HEAD" | "PUT" | "PROPFIND") {
        return Code::METHOD_NOT_ALLOWED.into_response();
    }
    tokio::task::spawn_blocking(move || g.access(method, h, body))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| Code::INTERNAL_SERVER_ERROR.into_response())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let addr: SocketAddr = env::var("SP_GATE_ADDR")?.parse()?;
    ensure!(addr.ip().is_loopback(), "loopback required");
    let secret = fs::read_to_string(env::var("SP_GATE_SECRET_FILE")?)?
        .trim()
        .to_owned();
    ensure!(secret.len() >= 32);
    let dir = PathBuf::from(env::var("SP_GATE_DIR")?)
        .canonicalize()
        .context("sync folder")?;
    let route = env::var("SP_GATE_PATH").unwrap_or_else(|_| "/dav/tasks/sync-ops.json".into());
    ensure!(
        route.starts_with('/')
            && route.ends_with("/sync-ops.json")
            && !route.contains("//")
            && !route.contains("..")
            && route
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)),
        "SP_GATE_PATH must be a literal path ending in /sync-ops.json"
    );
    let app = Router::new()
        .route(&route, any(handle))
        .layer(DefaultBodyLimit::max(32 << 20))
        .with_state(Arc::new(Gate { dir, secret, route }));
    axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
    Ok(())
}
