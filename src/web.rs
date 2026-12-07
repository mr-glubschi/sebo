use axum::{
    Router,
    body::Body,
    http::{HeaderValue, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::get,
};
use rust_embed::Embed;
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;

use crate::{api, security, state::AppState};

/// Das gebaute Svelte-Frontend, eingebettet ins Programm.
/// During development (debug build) files are read straight from disk.
#[derive(Embed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Assets;

pub async fn run(state: AppState) -> std::io::Result<()> {
    let config = state.config.clone();
    let app = router(state);

    let listener = TcpListener::bind(("0.0.0.0", config.port)).await?;
    tracing::info!(
        "SEBO {} running on port {}, data in {}",
        env!("CARGO_PKG_VERSION"),
        config.port,
        config.data_dir.display()
    );

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    tracing::info!("SEBO stopped");
    Ok(())
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .nest("/api", api::router())
        .fallback_service(get(static_file).layer(CompressionLayer::new()))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::csrf,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::allowed_host,
        ))
        .layer(middleware::from_fn(security::headers))
        .with_state(state)
}

/// Serves the frontend files. Unknown paths without a file extension
/// get `index.html` so routing in the browser works.
async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');

    if let Some(file) = Assets::get(path) {
        return file_response(path, file);
    }

    let looks_like_file = path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'));
    if !looks_like_file
        && !path.starts_with("api/")
        && let Some(index) = Assets::get("index.html")
    {
        return file_response("index.html", index);
    }

    StatusCode::NOT_FOUND.into_response()
}

fn file_response(path: &str, file: rust_embed::EmbeddedFile) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    // Vite puts a hash into the names of files under assets/, so they
    // may be cached forever. Everything else is always revalidated.
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    let mut response = Response::new(Body::from(file.data.into_owned()));
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

/// Waits for Ctrl+C or SIGTERM (`docker stop`) so running requests
/// finish cleanly.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("Shutting down SEBO …");
}
