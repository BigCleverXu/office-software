use crate::db::Db;
use crate::models::now_ms;
use crate::state::AppState;
use chrono::Datelike;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

pub const MAX_CITIES: usize = 12;
pub const FORECAST_ENDPOINT: &str = "https://api.open-meteo.com/v1/forecast";
pub const CITY_SEARCH_ENDPOINT: &str = "https://geocoding-api.open-meteo.com/v1/search";
const CITY_SEARCH_LIMIT: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherCity {
    pub id: String,
    pub name: String,
    pub admin1: String,
    pub country: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub district: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentWeather {
    pub temperature: f64,
    pub apparent_temperature: f64,
    pub humidity: f64,
    pub precipitation: f64,
    pub weather_code: i64,
    pub wind_speed: f64,
    pub wind_direction: f64,
    pub pressure: f64,
    pub is_day: bool,
    pub sunrise: String,
    pub sunset: String,
    pub time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HourlyPoint {
    pub time: String,
    pub temperature: f64,
    pub precipitation_probability: f64,
    pub weather_code: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyPoint {
    pub date: String,
    pub weekday: String,
    pub weather_code: i64,
    pub temperature_max: f64,
    pub temperature_min: f64,
    pub precipitation_probability: f64,
    pub precipitation_sum: f64,
    pub sunrise: String,
    pub sunset: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherSnapshot {
    pub city: WeatherCity,
    pub current: CurrentWeather,
    pub hourly: Vec<HourlyPoint>,
    pub daily: Vec<DailyPoint>,
    pub updated_at: i64,
    pub timezone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherViewState {
    pub cities: Vec<WeatherCity>,
    pub current_city: WeatherCity,
    pub snapshot: Option<WeatherSnapshot>,
    pub status: String,
    pub error: Option<String>,
}

fn default_city() -> WeatherCity {
    WeatherCity {
        id: "beijing".to_string(),
        name: "北京".to_string(),
        admin1: "北京市".to_string(),
        country: "中国".to_string(),
        city: None,
        district: None,
        latitude: 39.9075,
        longitude: 116.39723,
    }
}

fn valid_coordinate(value: f64, limit: f64) -> bool {
    value.is_finite() && (-limit..=limit).contains(&value)
}

fn normalize_city(value: &Value) -> Option<WeatherCity> {
    let record = value.as_object()?;
    let name = record
        .get("name")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return None;
    }
    let latitude = record.get("latitude").and_then(|value| value.as_f64())?;
    let longitude = record.get("longitude").and_then(|value| value.as_f64())?;
    if !valid_coordinate(latitude, 90.0) || !valid_coordinate(longitude, 180.0) {
        return None;
    }
    let id = record
        .get("id")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{latitude:.4},{longitude:.4}"));
    let city = record
        .get("city")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let district = record
        .get("district")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    Some(WeatherCity {
        id,
        name,
        admin1: record
            .get("admin1")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        country: record
            .get("country")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        city,
        district,
        latitude,
        longitude,
    })
}

fn normalize_cities(value: &Value) -> Vec<WeatherCity> {
    let Some(items) = value.as_array() else {
        return vec![default_city()];
    };
    let mut cities = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        if let Some(city) = normalize_city(item) {
            if seen.insert(city.id.clone()) {
                cities.push(city);
            }
        }
        if cities.len() >= MAX_CITIES {
            break;
        }
    }
    cities
}

fn clock_from_iso(value: &str) -> Option<String> {
    let position = value.find('T').or_else(|| value.find(' '))?;
    let clock = value.get(position + 1..position + 6)?;
    if clock.len() == 5 && clock.as_bytes()[2] == b':' {
        Some(clock.to_string())
    } else {
        None
    }
}

fn weekday_of(date: &str) -> Option<String> {
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let names = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
    Some(names[parsed.weekday().num_days_from_sunday() as usize].to_string())
}

fn number_at(values: &[Value], index: usize) -> Option<f64> {
    values.get(index).and_then(|value| value.as_f64())
}

fn string_at(values: &[Value], index: usize) -> Option<String> {
    values
        .get(index)
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

async fn request_forecast(city: &WeatherCity) -> Result<WeatherSnapshot, String> {
    let client = reqwest::Client::new();
    let response = client
        .get(FORECAST_ENDPOINT)
        .query(&[
            ("latitude", city.latitude.to_string()),
            ("longitude", city.longitude.to_string()),
            (
                "current",
                "temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m,wind_direction_10m,surface_pressure,is_day".to_string(),
            ),
            (
                "hourly",
                "temperature_2m,precipitation_probability,weather_code".to_string(),
            ),
            (
                "daily",
                "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,precipitation_sum,sunrise,sunset".to_string(),
            ),
            ("timezone", "auto".to_string()),
            ("forecast_days", "7".to_string()),
        ])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                "请求超时，请稍后重试".to_string()
            } else {
                "天气数据获取失败，请检查网络".to_string()
            }
        })?;
    if !response.status().is_success() {
        return Err("天气数据获取失败，请检查网络".to_string());
    }
    let payload: Value = response
        .json()
        .await
        .map_err(|_| "天气数据解析失败".to_string())?;
    let root = payload.as_object().ok_or("天气数据解析失败")?;
    let current = root
        .get("current")
        .and_then(|value| value.as_object())
        .ok_or("天气数据解析失败")?;
    let daily = root
        .get("daily")
        .and_then(|value| value.as_object())
        .ok_or("天气数据解析失败")?;
    let hourly = root
        .get("hourly")
        .and_then(|value| value.as_object())
        .ok_or("天气数据解析失败")?;
    let times = daily
        .get("time")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let codes = daily
        .get("weather_code")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let maxes = daily
        .get("temperature_2m_max")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let mins = daily
        .get("temperature_2m_min")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let probabilities = daily
        .get("precipitation_probability_max")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let sums = daily
        .get("precipitation_sum")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let sunrises = daily
        .get("sunrise")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let sunsets = daily
        .get("sunset")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let count = times.len().min(7);
    if count == 0 {
        return Err("天气数据解析失败".to_string());
    }
    let mut days = Vec::new();
    for index in 0..count {
        let date = string_at(times, index).ok_or("天气数据解析失败")?;
        let weekday = weekday_of(&date).ok_or("天气数据解析失败")?;
        let sunrise = string_at(sunrises, index)
            .and_then(|value| clock_from_iso(&value))
            .ok_or("天气数据解析失败")?;
        let sunset = string_at(sunsets, index)
            .and_then(|value| clock_from_iso(&value))
            .ok_or("天气数据解析失败")?;
        days.push(DailyPoint {
            date,
            weekday,
            weather_code: number_at(codes, index).ok_or("天气数据解析失败")? as i64,
            temperature_max: number_at(maxes, index).ok_or("天气数据解析失败")?,
            temperature_min: number_at(mins, index).ok_or("天气数据解析失败")?,
            precipitation_probability: number_at(probabilities, index).ok_or("天气数据解析失败")?,
            precipitation_sum: number_at(sums, index).ok_or("天气数据解析失败")?,
            sunrise,
            sunset,
        });
    }
    let time = current
        .get("time")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .ok_or("天气数据解析失败")?;
    let read = |key: &str| {
        current
            .get(key)
            .and_then(|value| value.as_f64())
            .ok_or("天气数据解析失败")
    };
    let current_weather = CurrentWeather {
        temperature: read("temperature_2m")?,
        apparent_temperature: read("apparent_temperature")?,
        humidity: read("relative_humidity_2m")?,
        precipitation: read("precipitation")?,
        weather_code: read("weather_code")? as i64,
        wind_speed: read("wind_speed_10m")?,
        wind_direction: read("wind_direction_10m")?,
        pressure: read("surface_pressure")?,
        is_day: read("is_day")? == 1.0,
        sunrise: days[0].sunrise.clone(),
        sunset: days[0].sunset.clone(),
        time: time.to_string(),
    };
    let hourly_times = hourly
        .get("time")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let hourly_temps = hourly
        .get("temperature_2m")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let hourly_probs = hourly
        .get("precipitation_probability")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let hourly_codes = hourly
        .get("weather_code")
        .and_then(|value| value.as_array())
        .ok_or("天气数据解析失败")?;
    let hour_key = time.get(0..13).map(|value| format!("{value}:00"));
    let mut start = 0usize;
    if let Some(key) = hour_key {
        if let Some(found) = hourly_times.iter().position(|item| {
            item.as_str()
                .map(|value| value >= key.as_str())
                .unwrap_or(false)
        }) {
            start = found;
        }
    }
    let end = (start + 24).min(hourly_times.len());
    let mut hourly_points = Vec::new();
    for index in start..end {
        let clock = string_at(hourly_times, index)
            .and_then(|value| clock_from_iso(&value))
            .ok_or("天气数据解析失败")?;
        hourly_points.push(HourlyPoint {
            time: clock,
            temperature: number_at(hourly_temps, index).ok_or("天气数据解析失败")?,
            precipitation_probability: number_at(hourly_probs, index).ok_or("天气数据解析失败")?,
            weather_code: number_at(hourly_codes, index).ok_or("天气数据解析失败")? as i64,
        });
    }
    Ok(WeatherSnapshot {
        city: city.clone(),
        current: current_weather,
        hourly: hourly_points,
        daily: days,
        updated_at: now_ms(),
        timezone: root
            .get("timezone")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .unwrap_or("auto")
            .to_string(),
    })
}

fn text_field(record: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    record
        .get(key)
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 解析 Open-Meteo Geocoding 响应为城市列表；字段缺失或坐标越界的条目直接丢弃。
fn parse_city_search_results(payload: &Value) -> Vec<WeatherCity> {
    let Some(items) = payload.get("results").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    let mut cities = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let Some(record) = item.as_object() else {
            continue;
        };
        let Some(name) = text_field(record, "name") else {
            continue;
        };
        let Some(latitude) = record.get("latitude").and_then(|value| value.as_f64()) else {
            continue;
        };
        let Some(longitude) = record.get("longitude").and_then(|value| value.as_f64()) else {
            continue;
        };
        if !valid_coordinate(latitude, 90.0) || !valid_coordinate(longitude, 180.0) {
            continue;
        }
        let id = record
            .get("id")
            .and_then(|value| match value {
                Value::Number(number) => number.as_i64().map(|id| format!("om:{id}")),
                Value::String(text) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(format!("om:{trimmed}"))
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| format!("{latitude:.4},{longitude:.4}"));
        let candidate = serde_json::json!({
            "id": id,
            "name": name,
            "admin1": text_field(record, "admin1").unwrap_or_default(),
            "country": text_field(record, "country").unwrap_or_default(),
            "city": text_field(record, "admin2"),
            "district": text_field(record, "admin3"),
            "latitude": latitude,
            "longitude": longitude
        });
        if let Some(city) = normalize_city(&candidate) {
            if seen.insert(city.id.clone()) {
                cities.push(city);
            }
        }
        if cities.len() >= CITY_SEARCH_LIMIT {
            break;
        }
    }
    cities
}

async fn search_cities(keyword: &str) -> Result<Vec<WeatherCity>, String> {
    let trimmed = keyword.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let client = reqwest::Client::new();
    let response = client
        .get(CITY_SEARCH_ENDPOINT)
        .query(&[
            ("name", trimmed.to_string()),
            ("count", CITY_SEARCH_LIMIT.to_string()),
            ("language", "zh".to_string()),
            ("format", "json".to_string()),
        ])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| "城市搜索失败，请检查网络".to_string())?;
    if !response.status().is_success() {
        return Err("城市搜索失败，请检查网络".to_string());
    }
    let payload: Value = response
        .json()
        .await
        .map_err(|_| "城市搜索失败，请检查网络".to_string())?;
    Ok(parse_city_search_results(&payload))
}

// ---------------- 服务与持久化 ----------------

struct WeatherInner {
    cities: Vec<WeatherCity>,
    current_city: WeatherCity,
    snapshot: Option<WeatherSnapshot>,
    status: String,
    error: Option<String>,
    request_id: u64,
}

pub struct WeatherService {
    db: Arc<Db>,
    inner: Mutex<WeatherInner>,
}

impl WeatherService {
    pub fn new(db: Arc<Db>) -> Self {
        let cities = db
            .read_setting("weatherCities")
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|value| normalize_cities(&value))
            .unwrap_or_else(|| vec![default_city()]);
        let current_id = db.read_setting("weatherCurrentCity").unwrap_or_default();
        let current = cities
            .iter()
            .find(|city| city.id == current_id)
            .cloned()
            .unwrap_or_else(|| cities.first().cloned().unwrap_or_else(default_city));
        Self {
            db,
            inner: Mutex::new(WeatherInner {
                cities,
                current_city: current,
                snapshot: None,
                status: "loading".to_string(),
                error: None,
                request_id: 0,
            }),
        }
    }

    fn persist(&self, cities: &[WeatherCity], current: &WeatherCity) {
        let _ = self.db.write_setting(
            "weatherCities",
            &serde_json::to_string(cities).unwrap_or_else(|_| "[]".into()),
        );
        let _ = self.db.write_setting("weatherCurrentCity", &current.id);
    }

    pub fn state(&self) -> WeatherViewState {
        let inner = self.inner.lock();
        WeatherViewState {
            cities: inner.cities.clone(),
            current_city: inner.current_city.clone(),
            snapshot: inner.snapshot.clone(),
            status: inner.status.clone(),
            error: inner.error.clone(),
        }
    }

    async fn load_and_emit(&self, app: &AppHandle) -> WeatherViewState {
        let (city, token, snapshot_exists) = {
            let mut inner = self.inner.lock();
            inner.request_id += 1;
            inner.status = if inner.snapshot.is_some() {
                "refreshing"
            } else {
                "loading"
            }
            .to_string();
            (
                inner.current_city.clone(),
                inner.request_id,
                inner.snapshot.is_some(),
            )
        };
        let _ = snapshot_exists;
        let _ = app.emit("weather:state-changed", self.state());
        let result = request_forecast(&city).await;
        {
            let mut inner = self.inner.lock();
            if inner.request_id != token {
                return self.build_locked(&inner);
            }
            match result {
                Ok(snapshot) => {
                    inner.snapshot = Some(snapshot);
                    inner.status = "ok".to_string();
                    inner.error = None;
                }
                Err(error) => {
                    inner.status = "failed".to_string();
                    inner.error = Some(error);
                }
            }
        }
        let state = self.state();
        let _ = app.emit("weather:state-changed", state.clone());
        state
    }

    fn build_locked(&self, inner: &WeatherInner) -> WeatherViewState {
        WeatherViewState {
            cities: inner.cities.clone(),
            current_city: inner.current_city.clone(),
            snapshot: inner.snapshot.clone(),
            status: inner.status.clone(),
            error: inner.error.clone(),
        }
    }

    pub async fn select_city(&self, city_id: &str, app: &AppHandle) -> WeatherViewState {
        let selected = {
            let mut inner = self.inner.lock();
            match inner.cities.iter().find(|city| city.id == city_id).cloned() {
                Some(city) => {
                    inner.current_city = city.clone();
                    inner.error = None;
                    Some(city)
                }
                None => {
                    inner.error = Some("城市不存在".to_string());
                    None
                }
            }
        };
        if selected.is_none() {
            let state = self.state();
            let _ = app.emit("weather:state-changed", state.clone());
            return state;
        }
        let (cities, current) = {
            let inner = self.inner.lock();
            (inner.cities.clone(), inner.current_city.clone())
        };
        self.persist(&cities, &current);
        self.load_and_emit(app).await
    }

    pub async fn add_city(&self, city: Value, app: &AppHandle) -> WeatherViewState {
        let Some(normalized) = normalize_city(&city) else {
            let mut inner = self.inner.lock();
            inner.error = Some("城市信息不合法".to_string());
            let state = self.build_locked(&inner);
            let _ = app.emit("weather:state-changed", state.clone());
            return state;
        };
        let existing = {
            let inner = self.inner.lock();
            inner
                .cities
                .iter()
                .find(|entry| entry.id == normalized.id)
                .cloned()
        };
        if let Some(existing) = existing {
            return self.select_city(&existing.id, app).await;
        }
        let too_many = {
            let mut inner = self.inner.lock();
            if inner.cities.len() >= MAX_CITIES {
                inner.error = Some("最多固定 12 个城市".to_string());
                true
            } else {
                inner.cities.push(normalized.clone());
                inner.current_city = normalized.clone();
                false
            }
        };
        if too_many {
            let state = self.state();
            let _ = app.emit("weather:state-changed", state.clone());
            return state;
        }
        let (cities, current) = {
            let inner = self.inner.lock();
            (inner.cities.clone(), inner.current_city.clone())
        };
        self.persist(&cities, &current);
        self.load_and_emit(app).await
    }

    pub async fn remove_city(&self, city_id: &str, app: &AppHandle) -> WeatherViewState {
        let (removed_current, successor) = {
            let mut inner = self.inner.lock();
            let Some(index) = inner.cities.iter().position(|city| city.id == city_id) else {
                return self.build_locked(&inner);
            };
            let removing_current = inner.current_city.id == city_id;
            inner.cities.remove(index);
            if inner.cities.is_empty() {
                inner.current_city = default_city();
                inner.snapshot = None;
                inner.status = "ok".to_string();
                inner.error = None;
                inner.request_id += 1;
                (false, None)
            } else if removing_current {
                let successor = inner
                    .cities
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| inner.cities.last().unwrap().clone());
                inner.current_city = successor.clone();
                (true, Some(successor))
            } else {
                (false, None)
            }
        };
        let (cities, current) = {
            let inner = self.inner.lock();
            (inner.cities.clone(), inner.current_city.clone())
        };
        self.persist(&cities, &current);
        if successor.is_some() {
            self.load_and_emit(app).await
        } else {
            let state = self.state();
            let _ = app.emit("weather:state-changed", state.clone());
            let _ = removed_current;
            state
        }
    }

    pub async fn refresh(&self, app: &AppHandle) -> WeatherViewState {
        self.load_and_emit(app).await
    }
}

#[tauri::command]
pub fn weather_get_state(state: State<'_, AppState>) -> WeatherViewState {
    state.weather.state()
}

#[tauri::command]
pub async fn weather_search(keyword: String) -> Result<Value, String> {
    let trimmed = keyword.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({ "ok": false, "error": "请输入要搜索的地区" }));
    }
    Ok(match search_cities(trimmed).await {
        Ok(cities) => serde_json::json!({ "ok": true, "cities": cities }),
        Err(error) => serde_json::json!({ "ok": false, "error": error }),
    })
}

#[tauri::command]
pub async fn weather_select_city(
    app: AppHandle,
    state: State<'_, AppState>,
    city_id: String,
) -> Result<WeatherViewState, String> {
    Ok(state.weather.select_city(&city_id, &app).await)
}

#[tauri::command]
pub async fn weather_add_city(
    app: AppHandle,
    state: State<'_, AppState>,
    city: Value,
) -> Result<WeatherViewState, String> {
    Ok(state.weather.add_city(city, &app).await)
}

#[tauri::command]
pub async fn weather_remove_city(
    app: AppHandle,
    state: State<'_, AppState>,
    city_id: String,
) -> Result<WeatherViewState, String> {
    Ok(state.weather.remove_city(&city_id, &app).await)
}

#[tauri::command]
pub async fn weather_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WeatherViewState, String> {
    Ok(state.weather.refresh(&app).await)
}

pub fn start_refresh_timer(app: AppHandle, service: Arc<WeatherService>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            service.refresh(&app).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_meteo_results() {
        let payload = serde_json::json!({
            "results": [
                {
                    "id": 1808926,
                    "name": "杭州",
                    "latitude": 30.29365,
                    "longitude": 120.16142,
                    "country": "中国",
                    "admin1": "浙江",
                    "admin2": "杭州市",
                    "admin3": null,
                    "feature_code": "PPLA",
                    "timezone": "Asia/Shanghai"
                },
                {
                    "id": 1810676,
                    "name": "甘孜",
                    "latitude": 31.62667,
                    "longitude": 99.99444,
                    "country": "中国",
                    "admin1": "四川",
                    "admin2": "甘孜藏族自治州",
                    "admin3": null
                }
            ]
        });
        let cities = parse_city_search_results(&payload);
        assert_eq!(cities.len(), 2);
        let first = &cities[0];
        assert_eq!(first.name, "杭州");
        assert_eq!(first.admin1, "浙江");
        assert_eq!(first.city.as_deref(), Some("杭州市"));
        assert_eq!(first.country, "中国");
        assert_eq!(first.latitude, 30.29365);
        assert_eq!(first.longitude, 120.16142);
        assert_eq!(first.id, "om:1808926");
    }

    #[test]
    fn empty_or_invalid_payload_returns_no_cities() {
        assert!(parse_city_search_results(&serde_json::json!({})).is_empty());
        assert!(parse_city_search_results(&serde_json::json!({ "results": [] })).is_empty());
        assert!(parse_city_search_results(&serde_json::json!({ "results": "oops" })).is_empty());
    }

    #[test]
    fn skips_invalid_entries() {
        let payload = serde_json::json!({
            "results": [
                { "id": 1, "name": "杭州", "latitude": 30.29365, "longitude": 120.16142 },
                { "id": 2, "latitude": 31.0, "longitude": 121.0 },
                { "id": 3, "name": "上海", "longitude": 121.4737 },
                { "id": 4, "name": "越界", "latitude": 100.0, "longitude": 121.0 },
                { "id": 5, "name": "成都", "latitude": 30.5728, "longitude": 104.0668 }
            ]
        });
        let cities = parse_city_search_results(&payload);
        assert_eq!(cities.len(), 2);
        assert_eq!(cities[0].name, "杭州");
        assert_eq!(cities[1].name, "成都");
    }

    #[test]
    fn deduplicates_by_id_keeping_first() {
        let payload = serde_json::json!({
            "results": [
                { "id": 7, "name": "杭州", "latitude": 30.29365, "longitude": 120.16142 },
                { "id": 7, "name": "重复", "latitude": 30.29365, "longitude": 120.16142 }
            ]
        });
        let cities = parse_city_search_results(&payload);
        assert_eq!(cities.len(), 1);
        assert_eq!(cities[0].name, "杭州");
    }

    #[test]
    fn falls_back_to_coordinate_id() {
        let payload = serde_json::json!({
            "results": [
                { "name": "杭州", "latitude": 30.29366, "longitude": 120.16142 }
            ]
        });
        let cities = parse_city_search_results(&payload);
        assert_eq!(cities.len(), 1);
        assert_eq!(cities[0].id, "30.2937,120.1614");
    }

    #[test]
    fn limits_results_to_city_search_limit() {
        let items: Vec<Value> = (0..15)
            .map(|index| {
                serde_json::json!({
                    "id": index,
                    "name": format!("城市{index}"),
                    "latitude": 30.0 + index as f64 * 0.01,
                    "longitude": 120.0 + index as f64 * 0.01
                })
            })
            .collect();
        let cities = parse_city_search_results(&serde_json::json!({ "results": items }));
        assert_eq!(cities.len(), CITY_SEARCH_LIMIT);
        assert_eq!(cities.len(), 10);
    }
}
