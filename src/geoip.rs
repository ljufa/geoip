use axum::http::HeaderMap;
use axum::{extract::ConnectInfo, response::Response};

use chrono::{Datelike, Timelike, Utc};
use chrono_tz::Tz;
use log::debug;
use maxminddb::geoip2::City;
use serde::Serialize;

use axum::{
    extract::{Path, State},
    response::IntoResponse,
    Json,
};
use serde_json::json;
use std::net::IpAddr;
use std::str::FromStr;
use std::{hash::Hash, net::SocketAddr};

use crate::{find_ip, ApiErrors, AppState, IpParam};

pub async fn handler_datetime_get(
    Path(ip): Path<IpParam>,
    State(app_state): State<AppState>,
    ConnectInfo(conn_info): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let ip_addr = find_ip(ip, conn_info, headers).await;
    match get_location_data(&app_state.geo_db, &ip_addr) {
        Ok(geo) => {
            let tz = Tz::from_str(&geo.time_zone).expect("Internal error");
            let now_at_tz = Utc::now().with_timezone(&tz);
            let result = json!({
                    "year": now_at_tz.year(),
                    "month": now_at_tz.month(),
                    "day": now_at_tz.day(),
                    "day_of_week": now_at_tz.weekday().number_from_monday(),
                    "hour": now_at_tz.hour(),
                    "minute": now_at_tz.minute(),
                    "second": now_at_tz.second(),
                    "timezone": tz.name()
            });
            Json(result).into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub async fn handler_geodata_get(
    ConnectInfo(conn_info): ConnectInfo<SocketAddr>,
    Path(ip): Path<IpParam>,
    State(app_state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let ip_address_str = find_ip(ip, conn_info, headers).await;
    match get_location_data(&app_state.geo_db, &ip_address_str) {
        Ok(data) => Json(data).into_response(),
        Err(e) => e.into_response(),
    }
}

pub fn get_location_data(
    reader: &maxminddb::Reader<Vec<u8>>,
    ip_addres: &str,
) -> Result<GeoResponse, ApiErrors> {
    let ip_address = IpAddr::from_str(ip_addres).map_err(|_| ApiErrors::InvalidIp)?;
    debug!("Getting geo data for ip:{}", ip_addres);
    match reader.lookup::<City>(ip_address) {
        Ok(city) => {
            // Prefer the English name; fall back to any non-empty name.
            let city_name = city
                .city
                .as_ref()
                .and_then(|c| c.names.as_ref())
                .and_then(|names| {
                    names
                        .get("en")
                        .filter(|n| !n.is_empty())
                        .or_else(|| names.values().find(|n| !n.is_empty()))
                })
                .copied()
                .unwrap_or("Unknown");

            let Some(country_iso) = city.country.as_ref().and_then(|f| f.iso_code) else {
                return Err(ApiErrors::MissingCountryForIp);
            };
            let Some(lon) = city.location.as_ref().and_then(|l| l.longitude) else {
                return Err(ApiErrors::MissingLongitudeForIp);
            };
            let Some(lat) = city.location.as_ref().and_then(|l| l.latitude) else {
                return Err(ApiErrors::MissingLatitudeForIp);
            };
            let Some(tz) = city.location.as_ref().and_then(|l| l.time_zone) else {
                return Err(ApiErrors::MissingTimezoneForIp);
            };
            Ok(GeoResponse {
                ip_address: String::from_str(ip_addres).unwrap(),
                country_iso_code: country_iso.to_owned(),
                city_name: city_name.to_owned(),
                longitude: lon as f32,
                latitude: lat as f32,
                time_zone: tz.to_owned(),
            })
        }
        Err(_) => Err(ApiErrors::MissingGeoDataForIp),
    }
}
#[derive(Serialize, PartialEq, Clone)]
pub struct GeoResponse {
    pub ip_address: String,
    pub country_iso_code: String,
    pub longitude: f32,
    pub latitude: f32,
    pub city_name: String,
    pub time_zone: String,
}
impl Eq for GeoResponse {}
impl Hash for GeoResponse {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.ip_address.hash(state);
        self.country_iso_code.hash(state);
        self.longitude.to_string().hash(state);
        self.latitude.to_string().hash(state);
        self.city_name.hash(state);
    }
}
