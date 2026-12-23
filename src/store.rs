use crate::{
    codec::Codec,
    model::{Log, Snapshot, View},
    tools::Request,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Client, StatusCode, Url,
    header::{ETAG, IF_MATCH},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

struct Loaded {
    snapshot: Arc<Snapshot>,
    snapshot_hash: [u8; 32],
    view: View,
    log: Log,
    revision: String,
    compressed: bool,
}
pub struct Store {
    client: Client,
    url: Url,
    user: String,
    pass: Zeroizing<String>,
    client_id: String,
    codec: Codec,
    loaded: Option<Loaded>,
}
impl Store {
    pub fn new(
        url: Url,
        user: String,
        pass: String,
        client_id: String,
        secret: String,
    ) -> Result<Self> {
        ensure!(
            url.scheme() == "https"
                || url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
            "HTTPS required"
        );
        ensure!(
            url.path().ends_with('/')
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            "use a folder URL ending in /"
        );
        ensure!(
            (5..=32).contains(&client_id.len())
                && client_id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
            "invalid client id"
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(25))
            .no_proxy()
            .build()?;
        Ok(Self {
            client,
            url,
            user,
            pass: Zeroizing::new(pass),
            client_id,
            codec: Codec::new(secret),
            loaded: None,
        })
    }
    async fn fetch(&self, name: &str) -> Result<(Vec<u8>, Option<String>)> {
        let mut res = self
            .client
            .get(self.url.join(name)?)
            .basic_auth(&self.user, Some(self.pass.as_str()))
            .send()
            .await?;
        ensure!(
            res.status() == StatusCode::OK,
            "WebDAV GET {name}: {}",
            res.status()
        );
        let tag = res
            .headers()
            .get("x-sp-commit")
            .filter(|v| *v == "cas-v1")
            .and_then(|_| res.headers().get(ETAG))
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut body = vec![];
        while let Some(chunk) = res.chunk().await? {
            ensure!(body.len() + chunk.len() <= 32 << 20, "oversized file");
            body.extend(chunk)
        }
        Ok((body, tag))
    }
    async fn refresh(&mut self) -> Result<Option<String>> {
        let (body, etag) = self.fetch("sync-ops.json").await?;
        let revision = format!("{:x}", Sha256::digest(&body));
        if self.loaded.as_ref().is_some_and(|c| c.revision == revision) {
            return Ok(etag);
        }
        let log: Log = self.codec.decode(&body)?;
        log.validate()?;
        let cached = self
            .loaded
            .as_ref()
            .filter(|c| c.log.snapshot_ref == log.snapshot_ref);
        let (snapshot, snapshot_hash) =
            if let Some(c) = cached.filter(|_| log.snapshot_ref.file.is_some()) {
                (c.snapshot.clone(), c.snapshot_hash)
            } else {
                let (data, _) = self.fetch(log.snapshot_ref.name()?).await?;
                let hash: [u8; 32] = Sha256::digest(&data).into();
                let snap = match cached.filter(|c| c.snapshot_hash == hash) {
                    Some(c) => c.snapshot.clone(),
                    None => Arc::new(self.codec.decode::<Snapshot>(&data)?),
                };
                (snap, hash)
            };
        let view = log.replay(&snapshot)?;
        self.loaded = Some(Loaded {
            snapshot,
            snapshot_hash,
            view,
            log,
            revision,
            compressed: body.starts_with(b"pf_C"),
        });
        Ok(etag)
    }
    // Imports can reference a mutable compatibility file. Pin exactly the
    // validated ciphertext before publishing a pointer. A losing writer can
    // leave an unreferenced copy, never a pointer to an unfinished upload.
    async fn pin_snapshot(&self, log: &mut Log, expected: [u8; 32]) -> Result<()> {
        if log.snapshot_ref.file.is_some() {
            return Ok(());
        }
        let (data, _) = self.fetch("sync-state.json").await?;
        ensure!(
            <[u8; 32]>::from(Sha256::digest(&data)) == expected,
            "snapshot changed during write, sync SP first"
        );
        let file = format!(
            "sync-state__{}__{}.json",
            log.snapshot_ref.sync_version,
            &uuid::Uuid::new_v4().simple().to_string()[..16]
        );
        let res = self
            .client
            .put(self.url.join(&file)?)
            .basic_auth(&self.user, Some(self.pass.as_str()))
            .header(reqwest::header::IF_NONE_MATCH, "*")
            .header("Content-Type", "application/octet-stream")
            .body(data)
            .send()
            .await?;
        ensure!(
            res.status().is_success(),
            "snapshot pin failed: {}",
            res.status()
        );
        let (copy, _) = self.fetch(&file).await?;
        ensure!(
            <[u8; 32]>::from(Sha256::digest(&copy)) == expected,
            "snapshot verification failed"
        );
        log.snapshot_ref.pin(file);
        Ok(())
    }
    async fn execute(&mut self, r: Request) -> Result<Value> {
        let etag = self.refresh().await?;
        let c = self.loaded.as_ref().context("not loaded")?;
        let (revision, cmd) = match r {
            Request::Read(query) => {
                return Ok(
                    json!({"revision":c.revision,"syncVersion":c.log.sync_version,"result":c.view.query(&query,&c.snapshot)?}),
                );
            }
            Request::Write(rev, cmd) => (rev, cmd),
        };
        ensure!(
            c.revision == revision,
            "conflict: read again and reconsider changes"
        );
        let etag = etag
            .filter(|v| *v == format!("\"{revision}\""))
            .context("writes require sp-commit and matching content ETag")?;
        let now = chrono::Utc::now().timestamp_millis();
        let event = c.view.plan(cmd, now)?;
        let target = event.target.clone();
        // Stage on an independent log. A failed PUT must never mutate the cached view.
        let mut log = c.log.clone();
        let id = log.append(&self.client_id, event, now)?;
        log.validate()?;
        log.replay(&c.snapshot)?;
        self.pin_snapshot(&mut log, c.snapshot_hash).await?;
        let out = self.codec.encode(&log, c.compressed)?;
        ensure!(out.len() <= 32 << 20, "operation log too large");
        let res = self
            .client
            .put(self.url.join("sync-ops.json")?)
            .basic_auth(&self.user, Some(self.pass.as_str()))
            .header(IF_MATCH, etag)
            .header("Content-Type", "application/octet-stream")
            .body(out)
            .send()
            .await;
        if let Ok(ref resp) = res {
            if resp.status() == StatusCode::PRECONDITION_FAILED {
                bail!("conflict: read again")
            }
            if resp.status().is_client_error() {
                bail!("write rejected: {}", resp.status())
            }
        }
        let uncertain =
            || format!("commit unconfirmed for op {id}, target {target}; check before retry");
        self.refresh().await.with_context(uncertain)?;
        let current = self.loaded.as_ref().context("no result")?;
        ensure!(current.log.contains(&id), "{}", uncertain());
        Ok(
            json!({"revision":current.revision,"syncVersion":current.log.sync_version,"operation":id,"id":target}),
        )
    }
    pub fn start(mut self) -> Sender {
        let (tx, mut rx) = mpsc::channel::<Job>(16);
        tokio::spawn(async move {
            while let Some(Job(req, reply)) = rx.recv().await {
                if !reply.is_closed() {
                    let _ = reply.send(self.execute(req).await);
                }
            }
        });
        tx
    }
}
pub struct Job(pub Request, pub oneshot::Sender<Result<Value>>);
pub type Sender = mpsc::Sender<Job>;
