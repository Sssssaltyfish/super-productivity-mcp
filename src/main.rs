mod codec;
mod model;
mod store;
mod tools;
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::{
    ErrorData, RoleServer, ServiceExt,
    handler::server::ServerHandler,
    model::*,
    service::RequestContext,
    transport::{
        StreamableHttpService,
        streamable_http_server::{StreamableHttpServerConfig, session::local::LocalSessionManager},
    },
};
use serde_json::{Value, json};
use std::{env, fs, sync::Arc};
use store::{Job, Sender, Store};
use tools::Request as Command;

#[derive(Clone)]
struct Bridge {
    tx: Sender,
    writes: bool,
    tools: Arc<Vec<Tool>>,
}
impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
    }
    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|t| t.name == name).cloned()
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.as_ref().clone()))
    }
    async fn call_tool(
        &self,
        req: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let args = Value::Object(req.arguments.unwrap_or_default());
        let cmd = Command::parse(&req.name, args, self.writes)
            .map_err(|e| ErrorData::invalid_params(e.to_string(), None))?;
        let (reply, rx) = tokio::sync::oneshot::channel();
        self.tx
            .try_send(Job(cmd, reply))
            .map_err(|_| ErrorData::internal_error("bridge unavailable or busy", None))?;
        Ok(
            match rx
                .await
                .map_err(|_| ErrorData::internal_error("bridge stopped", None))?
            {
                Ok(data) => CallToolResult::structured(data),
                Err(e) => CallToolResult::structured_error(json!({"error":e.to_string()})),
            },
        )
    }
}
fn secret(key: &str) -> Result<String> {
    let v = fs::read_to_string(env::var(key).context(key.to_owned())?)?;
    let v = v.trim_end_matches(['\r', '\n']);
    ensure!(!v.is_empty(), "empty {key}");
    Ok(v.into())
}
async fn auth(State(key): State<Arc<String>>, req: Request, next: Next) -> Response {
    if req.headers().contains_key("origin")
        || req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            != Some(key.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let writes = env::var("SP_WRITE").as_deref() == Ok("1");
    let client = if writes {
        env::var("SP_CLIENT_ID")?
    } else {
        "reader".into()
    };
    let tx = Store::new(
        env::var("SP_URL")?.parse()?,
        env::var("SP_USER")?,
        secret("SP_DAV_FILE")?,
        client,
        secret("SP_KEY_FILE")?,
    )?
    .start();
    let bridge = Bridge {
        tx,
        writes,
        tools: Arc::new(tools::catalog(writes)),
    };
    if let Ok(addr) = env::var("SP_LISTEN") {
        let addr: std::net::SocketAddr =
            addr.parse().context("SP_LISTEN must be an IP:port pair")?;
        ensure!(
            addr.ip().is_loopback(),
            "use a loopback address for SP_LISTEN"
        );
        let key = secret("SP_TOKEN_FILE")?;
        ensure!(key.len() >= 32, "short bearer");
        let config = StreamableHttpServerConfig::default()
            .with_stateful_mode(false)
            .with_json_response(true)
            .with_allowed_hosts([addr.to_string()]);
        let service = StreamableHttpService::new(
            move || Ok(bridge.clone()),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let app =
            Router::new()
                .route_service("/mcp", service)
                .layer(middleware::from_fn_with_state(
                    Arc::new(format!("Bearer {key}")),
                    auth,
                ));
        axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
    } else {
        bridge
            .serve(rmcp::transport::stdio())
            .await?
            .waiting()
            .await?;
    }
    Ok(())
}
