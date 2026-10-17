use std::collections::BTreeMap;

use axum::http::HeaderMap;
use axum::{extract::ConnectInfo, response::Response};

use chrono::{NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use log::{debug, error};
use serde::Serialize;
use serde_json::Value;

use axum::{
    extract::{Path, State},
    response::IntoResponse,
    Json,
};
use std::net::SocketAddr;
use std::str::FromStr;

use crate::{
    find_ip,
    geoip::{self, GeoResponse},
    AppState, IpParam,
};

pub async fn handler_weather_get(
    Path(ip): Path<IpParam>,
    State(app_state): State<AppState>,
    ConnectInfo(conn_info): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let ip_address_str = find_ip(ip, conn_info, headers).await;
    match geoip::get_location_data(&app_state.maxmind_db_path, &ip_address_str) {
        Ok(geo_data) => {
            let cache = &app_state.cache;
            let weather_data = cache
                .try_get_with(geo_data.clone(), async {
                    get_openweather_data(&app_state, &geo_data).await
                })
                .await
                .unwrap();
            Json(weather_data).into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub async fn handler_weather_forecast_get(
    Path(ip): Path<IpParam>,
    State(app_state): State<AppState>,
    ConnectInfo(conn_info): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let ip_address_str = find_ip(ip, conn_info, headers).await;
    match geoip::get_location_data(&app_state.maxmind_db_path, &ip_address_str) {
        Ok(geo_data) => {
            let cache = &app_state.forecast_cache;
            let forecast_data = cache
                .try_get_with(geo_data.clone(), async {
                    get_forecast_data(&app_state, &geo_data).await
                })
                .await
                .unwrap();
            Json(forecast_data).into_response()
        }
        Err(e) => e.into_response(),
    }
}

async fn get_openweather_data(
    app_state: &AppState,
    geo_data: &GeoResponse,
) -> Result<OpenWatherReadings, reqwest::Error> {
    let url = format!(
        "http://api.openweathermap.org/data/2.5/weather?units=metric&appid={}&lat={}&lon={}",
        app_state.openweather_api_key, geo_data.latitude, geo_data.longitude
    );
    debug!("Openweatherurl: {url}");
    let response = match app_state.http_client.get(url).send().await {
        Ok(res) => res,
        Err(e) => {
            error!("Failed to make response to openweather api: {}", e);
            return Err(e);
        }
    };
    let open_w: Value = serde_json::de::from_slice(&response.bytes().await.unwrap()).unwrap();

    Ok(OpenWatherReadings {
        temp: open_w["main"]["temp"].as_f64().unwrap_or_default() as f32,
        feels_like: open_w["main"]["feels_like"].as_f64().unwrap_or_default() as f32,
        humidity: open_w["main"]["humidity"].as_f64().unwrap_or_default() as f32,
        station_name: open_w["name"].as_str().unwrap_or_default().to_owned(),
        city_name: geo_data.clone().city_name,
    })
}

async fn get_forecast_data(
    app_state: &AppState,
    geo_data: &GeoResponse,
) -> Result<WeatherWithForecast, reqwest::Error> {
    // Current weather
    let weather_url = format!(
        "http://api.openweathermap.org/data/2.5/weather?units=metric&appid={}&lat={}&lon={}",
        app_state.openweather_api_key, geo_data.latitude, geo_data.longitude
    );
    let weather_resp = app_state.http_client.get(&weather_url).send().await?;
    let weather_json: Value =
        serde_json::de::from_slice(&weather_resp.bytes().await.unwrap()).unwrap();
    let current_temp = weather_json["main"]["temp"].as_f64().unwrap_or_default() as f32;

    // 5-day/3-hour forecast
    let forecast_url = format!(
        "http://api.openweathermap.org/data/2.5/forecast?units=metric&appid={}&lat={}&lon={}&cnt=32",
        app_state.openweather_api_key, geo_data.latitude, geo_data.longitude
    );
    debug!("Forecast URL: {forecast_url}");
    let forecast_resp = app_state.http_client.get(&forecast_url).send().await?;
    let forecast_json: Value =
        serde_json::de::from_slice(&forecast_resp.bytes().await.unwrap()).unwrap();

    let tz: Tz = Tz::from_str(&geo_data.time_zone).unwrap_or(Tz::UTC);
    let today = Utc::now().with_timezone(&tz).date_naive();

    // Sunrise/sunset as minutes since local midnight (0 = unknown)
    let sun_minutes = |key: &str| -> u16 {
        weather_json["sys"][key]
            .as_i64()
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|dt| {
                let local = dt.with_timezone(&tz);
                (local.hour() * 60 + local.minute()) as u16
            })
            .unwrap_or(0)
    };
    let sunrise = sun_minutes("sunrise");
    let sunset = sun_minutes("sunset");

    // Group 3-hour intervals by day, track min/max and rain
    let mut day_data: BTreeMap<NaiveDate, (f32, f32, f32)> = BTreeMap::new();
    let mut hours: Vec<HourForecast> = Vec::new();
    let now_local = Utc::now().with_timezone(&tz);

    if let Some(list) = forecast_json["list"].as_array() {
        for item in list {
            let dt = item["dt"].as_i64().unwrap_or(0);
            let Some(dt_utc) = chrono::DateTime::from_timestamp(dt, 0) else {
                continue;
            };
            let dt_local = dt_utc.with_timezone(&tz);
            let date = dt_local.date_naive();

            let icon = weather_icon(item);

            // Collect today's remaining hours
            if date == today && dt_local > now_local && hours.len() < 6 {
                hours.push(HourForecast {
                    h: dt_local.format("%H").to_string(),
                    t: item["main"]["temp"].as_f64().unwrap_or_default().round() as i32,
                    i: icon,
                });
            }

            if date <= today {
                continue;
            }

            let temp_min = item["main"]["temp_min"].as_f64().unwrap_or(999.0) as f32;
            let temp_max = item["main"]["temp_max"].as_f64().unwrap_or(-999.0) as f32;
            let rain_3h = item["rain"]["3h"].as_f64().unwrap_or(0.0) as f32;

            let entry = day_data.entry(date).or_insert((f32::MAX, f32::MIN, 0.0));
            entry.0 = entry.0.min(temp_min);
            entry.1 = entry.1.max(temp_max);
            entry.2 += rain_3h;
        }
    }

    let days: Vec<DayForecast> = day_data
        .iter()
        .take(4)
        .map(|(date, (lo, hi, rain))| DayForecast {
            n: date.format("%a").to_string(),
            lo: lo.round() as i32,
            hi: hi.round() as i32,
            rain: (rain * 10.0).round() / 10.0,
        })
        .collect();

    Ok(WeatherWithForecast {
        city: geo_data.city_name.clone(),
        temp: current_temp,
        sr: sunrise,
        ss: sunset,
        days,
        hours,
    })
}

// Map OpenWeatherMap condition id to icon font character:
// '@'=cloud, 'A'=cloud+rain, 'B'=moon, 'C'=rain, 'D'=star, 'E'=sun
fn weather_icon(item: &Value) -> char {
    let id = item["weather"][0]["id"].as_i64().unwrap_or(800);
    match id {
        200..=531 => 'C', // thunderstorm, drizzle, rain
        600..=622 => 'A', // snow
        701..=781 => '@', // atmosphere (fog, mist, etc)
        800 => 'E',       // clear
        _ => '@',         // clouds
    }
}

#[derive(Serialize, Clone, Default)]
pub struct OpenWatherReadings {
    station_name: String,
    city_name: String,
    temp: f32,
    feels_like: f32,
    humidity: f32,
}

#[derive(Serialize, Clone, Default)]
pub struct DayForecast {
    pub n: String,
    pub lo: i32,
    pub hi: i32,
    pub rain: f32,
}

#[derive(Serialize, Clone, Default)]
pub struct HourForecast {
    pub h: String,
    pub t: i32,
    pub i: char,
}

#[derive(Serialize, Clone, Default)]
pub struct WeatherWithForecast {
    pub city: String,
    pub temp: f32,
    /// Sunrise, minutes since local midnight
    pub sr: u16,
    /// Sunset, minutes since local midnight
    pub ss: u16,
    pub days: Vec<DayForecast>,
    pub hours: Vec<HourForecast>,
}
