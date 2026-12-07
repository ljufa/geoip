use axum::error_handling::HandleErrorLayer;
use axum::http::HeaderMap;
use axum::response::IntoResponse;

use axum::BoxError;
use log::debug;
use axum::http::StatusCode;
use serde::Deserialize;

use axum::{routing::get, Router};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceBuilder;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;
mod geoip;

#[tokio::main]
async fn main() {
    let trace_layer = TraceLayer::new_for_http();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();
    let maxmind_db_path = std::env::var("DB_FILE_PATH").expect("DB_FILE_PATH value is mandatory!");
    let geo_db = Arc::new(
        maxminddb::Reader::open_readfile(&maxmind_db_path)
            .expect("Database file can not be opened"),
    );
    let state = AppState { geo_db };

    let app = Router::new()
        .route("/ip", get(geoip::handler_geodata_get))
        .route("/ip/:ip", get(geoip::handler_geodata_get))
        .layer(
            ServiceBuilder::new()
                .layer(trace_layer)
                .layer(tower_http::catch_panic::CatchPanicLayer::new())
                .layer(HandleErrorLayer::new(|error: BoxError| async move {
                    if error.is::<tower::timeout::error::Elapsed>() {
                        Ok(StatusCode::REQUEST_TIMEOUT)
                    } else {
                        Err((
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("Unhandled internal error: {error}"),
                        ))
                    }
                }))
                .timeout(Duration::from_secs(10))
                .into_inner(),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(
        std::env::var("SERVER_BIND_ADDRESS").unwrap_or_else(|_| "0.0.0.0:8080".to_string()),
    )
    .await
    .unwrap();
    debug!("listening on {}", listener.local_addr().unwrap());
    axum::serve(
        listener,
        // Don't forget to add `ConnectInfo` if you aren't behind a proxy
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .unwrap();
}

async fn find_ip(ip: IpParam, conn_info: SocketAddr, headers: HeaderMap) -> String {
    if let Some(param) = ip.ip {
        if param.len() > 1 {
            return param;
        }
    }
    if let Some(proxy_header_address) = headers
        .get("x-forwarded-for")
        .and_then(|ip| ip.to_str().ok())
        // "client, proxy1, proxy2": the first entry is the original client
        .and_then(|list| list.split(',').next())
        .map(str::trim)
        .filter(|ip| !ip.is_empty())
    {
        return proxy_header_address.to_owned();
    }
    conn_info.ip().to_string()
}

#[derive(Clone)]
struct AppState {
    geo_db: Arc<maxminddb::Reader<Vec<u8>>>,
}

#[derive(Deserialize)]
struct IpParam {
    ip: Option<String>,
}

pub enum ApiErrors {
    MissingGeoDataForIp,
    MissingCityForIp,
    MissingCountryForIp,
    MissingLongitudeForIp,
    MissingLatitudeForIp,
    MissingTimezoneForIp,
    InvalidIp,
}

impl IntoResponse for ApiErrors {
    fn into_response(self) -> axum::response::Response {
        let message = match self {
            ApiErrors::MissingGeoDataForIp => "Geo ip datea for detected IP address not found",
            ApiErrors::MissingCityForIp => "City is not present",
            ApiErrors::MissingCountryForIp => "Country is not present",
            ApiErrors::MissingLongitudeForIp => "Longitude is not present",
            ApiErrors::MissingLatitudeForIp => "Latitude is not present",
            ApiErrors::MissingTimezoneForIp => "Timezone is not present",
            ApiErrors::InvalidIp => "Invalid IP address",
        };
        ((StatusCode::BAD_REQUEST), message).into_response()
    }
}
