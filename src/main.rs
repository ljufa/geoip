use axum::error_handling::HandleErrorLayer;
use axum::http::HeaderMap;
use axum::response::IntoResponse;

use axum::BoxError;
use geoip::GeoResponse;
use log::debug;
use moka::future::Cache;
use reqwest::StatusCode;
use serde::Deserialize;

use axum::{routing::get, Router};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceBuilder;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;
use weather::{OpenWatherReadings, WeatherWithForecast};
mod geoip;
mod weather;

#[tokio::main]
async fn main() {
    let trace_layer = TraceLayer::new_for_http();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();
    let maxmind_db_path = std::env::var("DB_FILE_PATH").expect("DB_FILE_PATH value is mandatory!");
    let openweather_api_key =
        std::env::var("OPENWEATHER_API_KEY").expect("OPENWEATHER_API_KEY value is mandatory!");
    let geo_db = Arc::new(
        maxminddb::Reader::open_readfile(&maxmind_db_path)
            .expect("Database file can not be opened"),
    );
    let http_client = reqwest::Client::new();

    // ttl 10 min
    let cache: Cache<GeoResponse, OpenWatherReadings> = Cache::builder()
        .time_to_live(Duration::from_secs(600))
        .build();

    let forecast_cache: Cache<GeoResponse, WeatherWithForecast> = Cache::builder()
        .time_to_live(Duration::from_secs(600))
        .build();

    let state = AppState {
        geo_db,
        cache,
        forecast_cache,
        http_client,
        openweather_api_key,
    };

    let app = Router::new()
        // Deprecated in favor to `/ip`
        .route("/myip", get(geoip::handler_geodata_get))
        .route("/ip", get(geoip::handler_geodata_get))
        .route("/ip/:ip", get(geoip::handler_geodata_get))
        .route("/weather", get(weather::handler_weather_get))
        .route(
            "/weather/forecast",
            get(weather::handler_weather_forecast_get),
        )
        .route(
            "/weather/forecast/:ip",
            get(weather::handler_weather_forecast_get),
        )
        .route("/weather/:ip", get(weather::handler_weather_get))
        .route("/datetime", get(geoip::handler_datetime_get))
        .route("/datetime/:ip", get(geoip::handler_datetime_get))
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
    cache: Cache<GeoResponse, OpenWatherReadings>,
    forecast_cache: Cache<GeoResponse, WeatherWithForecast>,
    http_client: reqwest::Client,
    openweather_api_key: String,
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
