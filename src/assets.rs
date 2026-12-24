use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use include_dir::{Dir, include_dir};

static SITE: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/web/dist");
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().fallback(static_file)
}
async fn static_file(req: Request) -> Response {
    if !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = match req.uri().path() {
        "/" => "index.html",
        other => other.trim_start_matches('/'),
    };
    let mime = match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let Some(file) = SITE.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    ([(header::CONTENT_TYPE, mime)], file.contents()).into_response()
}

pub async fn view(path: std::path::PathBuf, port: u16) -> Result<(), Box<dyn std::error::Error>> {
    use axum::{body::Bytes, http::HeaderMap};
    use subtle::ConstantTimeEq;
    let input = Bytes::from(std::fs::read(path)?);
    serde_json::from_slice::<serde::de::IgnoredAny>(&input)?;
    let secret = crate::store::random_key()?;
    let auth = format!("Bearer {secret}");
    let app = routes()
        .route(
            "/view-data",
            axum::routing::get(move |headers: HeaderMap| async move {
                if !headers
                    .get(header::AUTHORIZATION)
                    .is_some_and(|v| bool::from(v.as_bytes().ct_eq(auth.as_bytes())))
                {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                ([(header::CONTENT_TYPE, "application/json")], input).into_response()
            }),
        )
        .layer(axum::middleware::from_fn(crate::api::protect));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    eprintln!(
        "Local view (keep this URL private)  http://{}/#view={secret}",
        listener.local_addr()?
    );
    crate::serve(listener, app).await
}
