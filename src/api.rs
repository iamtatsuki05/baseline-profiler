use crate::{
    model::{Batch, ShareRequest},
    store::{self, Error, Store},
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, delete, get},
};
use serde_json::json;

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .filter(|s| s.len() == 64)
}
async fn admin(State(db): State<Store>, req: Request, next: Next) -> Response {
    if !bearer(req.headers()).is_some_and(|key| db.authorized(key)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (code, msg) = match self {
            Error::Invalid => (StatusCode::BAD_REQUEST, "invalid_input"),
            Error::Missing => (StatusCode::NOT_FOUND, "not_found"),
            Error::Conflict => (StatusCode::CONFLICT, "duplicate"),
            Error::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Error::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Error::SecretIssued => (StatusCode::CONFLICT, "secret_already_issued"),
            Error::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "store_error"),
        };
        (code, Json(json!({"error":msg}))).into_response()
    }
}
async fn add_runs(
    State(db): State<Store>,
    Extension(limit): Extension<ProfileLimit>,
    Json(batch): Json<Batch>,
) -> Result<impl IntoResponse, Error> {
    let ids = db
        .query(move |conn, _| store::insert_with_limit(conn, batch, limit.0))
        .await?;
    Ok((StatusCode::CREATED, Json(json!({"ids":ids}))))
}
async fn list_runs(State(db): State<Store>) -> Result<impl IntoResponse, Error> {
    db.query(|conn, _| store::runs(conn)).await.map(Json)
}
async fn publish(
    State(db): State<Store>,
    Json(request): Json<ShareRequest>,
) -> Result<impl IntoResponse, Error> {
    let created = db
        .query(move |conn, at| store::create(conn, at, request))
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}
async fn list_links(State(db): State<Store>) -> Result<impl IntoResponse, Error> {
    db.query(store::links).await.map(Json)
}
async fn remove(State(db): State<Store>, Path(id): Path<i64>) -> Result<StatusCode, Error> {
    db.query(move |conn, _| store::revoke(conn, id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn read_share(
    State(db): State<Store>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let token = bearer(&headers).ok_or(Error::Missing)?.to_owned();
    db.query(move |conn, at| store::shared(conn, at, &token))
        .await
        .map(Json)
}
pub(crate) async fn protect(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static("default-src 'none'; connect-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
    response
}

#[derive(Clone, Copy)]
pub struct ProfileLimit(pub usize);

#[cfg(test)]
pub fn router(db: Store) -> Router {
    router_with_limit(db, ProfileLimit(4_194_304))
}
pub fn router_with_limit(db: Store, limit: ProfileLimit) -> Router {
    let body_limit = (limit.0 + 1_048_576).max(16_777_216);
    let admin_routes = Router::new()
        .route("/runs", get(list_runs).post(add_runs))
        .route("/shares", get(list_links).post(publish))
        .route("/shares/{id}", delete(remove))
        .route_layer(middleware::from_fn_with_state(db.clone(), admin));
    crate::assets::routes()
        .nest(
            "/api/v1",
            admin_routes
                .route("/shared", get(read_share))
                .layer(DefaultBodyLimit::max(body_limit)),
        )
        .route(
            "/api/v2/{*path}",
            any(crate::v2::handle).layer(DefaultBodyLimit::max(body_limit)),
        )
        .layer(middleware::from_fn(protect))
        .layer(Extension(limit))
        .with_state(db)
}
