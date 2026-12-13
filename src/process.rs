use crate::rewrite::{rewrite_body, should_rewrite_body};
use crate::xml_config::{load_config, ProxyConfig};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::any,
    Router,
};
use bytes::Bytes;
use http_body_util::BodyExt;
use reqwest::Client;
use std::net::SocketAddr;
use std::sync::Arc;
use std::thread;
use tower_http::trace::TraceLayer;

#[derive(Clone)]
struct RuntimeConfig {
    backend: String,
    request_path: String,
    client: Client,
}

pub fn run_all_proxies() {
    let config = load_config("config.xml");
    if config.proxies.is_empty() {
        eprintln!("Keine Proxies in config.xml gefunden!");
        return;
    }
    let mut handles = Vec::new();
    for proxy in config.proxies {
        let name = proxy.name.clone().unwrap_or_else(|| "unnamed".to_string());
        println!("[*] Starte Proxy '{}' --> {}  (listen {})", name, proxy.backend, proxy.listen);
        let handle = thread::spawn(move || {
            run_proxy(proxy);
        });
        handles.push(handle);
    }
    for h in handles {
        h.join().expect("Proxy-Thread panic");
    }
}

fn run_proxy(cfg: ProxyConfig) {
    let rt = tokio::runtime::Runtime::new().expect("Tokio Runtime");
    rt.block_on(async move {
        let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .use_rustls_tls()
        .build()
        .expect("reqwest Client (rustls)");
        let request_path = normalize_path(&cfg.path);
        let runtime_cfg = Arc::new(RuntimeConfig {
            backend: cfg.backend.trim_end_matches('/').to_string(),
                                   request_path: request_path.clone(),
                                   client,
        });
        let app = Router::new()
        .route("/*path", any(proxy_handler))
        .route("/", any(proxy_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(runtime_cfg.clone());
        let addr: SocketAddr = cfg.listen.parse().expect("ungültige listen-Adresse");
        tracing::info!("Reverse-Proxy läuft auf http://{}", addr);
        tracing::info!("Backend:      {}", runtime_cfg.backend);
        tracing::info!("Path-Prefix:  {}", runtime_cfg.request_path);
        let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
        axum::serve(listener, app).await.unwrap();
    });
}

async fn proxy_handler(State(cfg): State<Arc<RuntimeConfig>>, req: Request) -> Result<Response, StatusCode> {
    let original_uri = req.uri().clone();
    let method = req.method().clone();
    let headers = req.headers().clone();
    let path = original_uri.path();
    let stripped_path = {
        let path = path.trim_end_matches('/');
        let prefix = cfg.request_path.trim_end_matches('/');
        if !prefix.is_empty() && prefix != "/" {
            if path == prefix {
                "/"
            } else if path.starts_with(&format!("{}/", prefix)) {
                let rest = &path[prefix.len()..];
                if rest.is_empty() { "/" } else { rest }
            } else {
                if path.is_empty() { "/" } else { path }
            }
        } else if path.is_empty() {
            "/"
        } else {
            path
        }
    };
    let query = original_uri
    .query()
    .map(|q| format!("?{}", q))
    .unwrap_or_default();
    let backend_url = format!("{}{}{}", cfg.backend, stripped_path, query);
    tracing::debug!("{} {}  -->  {}", method, original_uri, backend_url);
    let public_base = compute_public_base(&headers);
    let content_base = if cfg.request_path.is_empty() || cfg.request_path == "/" {
        public_base.clone()
    } else {
        format!("{}{}", public_base.trim_end_matches('/'), cfg.request_path)
    };
    let mut backend_req = cfg.client.request(method, &backend_url);
    for (key, value) in headers.iter() {
        if key == header::HOST || key == header::CONTENT_LENGTH {
            continue;
        }
        if let Ok(v) = value.to_str() {
            backend_req = backend_req.header(key.as_str(), v);
        }
    }
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        backend_req = backend_req.header("X-Forwarded-Host", host);
    }
    backend_req = backend_req.header(
        "X-Forwarded-Proto",
        headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http"),
    );
    let body_bytes = req
    .into_body()
    .collect()
    .await
    .map_err(|_| StatusCode::BAD_REQUEST)?
    .to_bytes();
    if !body_bytes.is_empty() {
        backend_req = backend_req.body(body_bytes);
    }
    let backend_res = backend_req.send().await.map_err(|e| {
        tracing::error!("Backend-Fehler: {}", e);
        StatusCode::BAD_GATEWAY
    })?;
    let status = backend_res.status();
    let mut response_headers = HeaderMap::new();
    for (key, value) in backend_res.headers().iter() {
        if key == header::CONTENT_LENGTH || key == header::TRANSFER_ENCODING {
            continue;
        }
        if key == header::LOCATION {
            if let Ok(loc) = value.to_str() {
                let rewritten = make_location_relative(loc, &cfg.backend);
                if let Ok(hv) = HeaderValue::from_str(&rewritten) {
                    response_headers.insert(header::LOCATION, hv);
                }
                continue;
            }
        }
        response_headers.insert(key.clone(), value.clone());
    }
    let body_bytes = backend_res
    .bytes()
    .await
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let content_type = response_headers
    .get(header::CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .unwrap_or("");
    let new_body = if should_rewrite_body(content_type) {
        let text = String::from_utf8_lossy(&body_bytes);
        let rewritten = rewrite_body(&text, &content_base, &cfg.backend);
        Bytes::from(rewritten)
    } else {
        body_bytes
    };
    response_headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&new_body.len().to_string()).unwrap(),
    );
    let mut response = Response::builder()
    .status(status)
    .body(Body::from(new_body))
    .unwrap();
    *response.headers_mut() = response_headers;
    Ok(response)
}

fn make_location_relative(loc: &str, backend: &str) -> String {
    if loc.starts_with(backend) {
        let rest = &loc[backend.len()..];
        if rest.is_empty() {
            "/".to_string()
        } else if rest.starts_with('/') {
            rest.to_string()
        } else {
            format!("/{}", rest)
        }
    } else if loc.starts_with('/') {
        loc.to_string()
    } else {
        loc.to_string()
    }
}

fn compute_public_base(headers: &HeaderMap) -> String {
    let scheme = headers
    .get("x-forwarded-proto")
    .and_then(|v| v.to_str().ok())
    .unwrap_or("http");
    let host = headers
    .get("x-forwarded-host")
    .or_else(|| headers.get(header::HOST))
    .and_then(|v| v.to_str().ok())
    .unwrap_or("127.0.0.1");
    format!("{}://{}", scheme, host)
}

fn normalize_path(p: &str) -> String {
    let p = p.trim();
    if p.is_empty() || p == "/" {
        "/".to_string()
    } else if p.starts_with('/') {
        p.trim_end_matches('/').to_string()
    } else {
        format!("/{}", p.trim_end_matches('/'))
    }
}
