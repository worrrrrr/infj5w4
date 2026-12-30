//! Astrology computation backend (low-precision astronomical algorithms).
//!
//! Capabilities:
//! * `astro.sun`         - Sun sign and degree for a date
//! * `astro.moon`        - Moon sign and phase for a date
//! * `astro.planets`     - geocentric zodiac positions of Mercury-Neptune
//! * `astro.chart`       - combined snapshot of all of the above
//! * `astro.western`     - detailed tropical natal chart (houses, aspects, dignities)
//! * `astro.vedic`       - detailed sidereal/Jyotish chart (nakshatra, navamsa, Vimshottari)
//! * `astro.bazi`        - detailed Four Pillars of Destiny (Ten Gods, elements, luck pillars)
//! * `astro.humandesign` - detailed Human Design bodygraph (gates, channels, type, authority)
//!
//! Input: `{"date": "YYYY-MM-DD[THH:MM:SSZ]"}` for the basic capabilities, and
//! additionally `latitude` / `longitude` (east positive) and optional options
//! for the detailed reading capabilities. `date` may include a UTC offset such
//! as `+07:00`; when no location is supplied, 0°/0° is assumed.

pub mod bazi;
pub mod engine;
pub mod humandesign;
pub mod reading;
pub mod vedic;
pub mod western;

use engine::{
    BirthMoment, MoonPhase, PlanetPosition, ZodiacPosition, element_of, modality_of, moon_phase,
    moon_position, parse_birth_moment, parse_moment, planet_positions, round2, round4,
    sun_longitude, zodiac_position,
};
use serde_json::{Value, json};
use wor_interface::{Backend, BackendError};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

pub use engine::{
    Moment, SIGN_NAMES, julian_day, moment_from_unix, normalize, parse_moment_text,
    planet_positions as planets_at, sun_longitude as sun_longitude_at,
};

pub const CAP_SUN: &str = "astro.sun";
pub const CAP_MOON: &str = "astro.moon";
pub const CAP_PLANETS: &str = "astro.planets";
pub const CAP_CHART: &str = "astro.chart";
pub const CAP_WESTERN: &str = "astro.western";
pub const CAP_VEDIC: &str = "astro.vedic";
pub const CAP_BAZI: &str = "astro.bazi";
pub const CAP_HUMANDESIGN: &str = "astro.humandesign";
pub const CAP_READING: &str = "astro.reading";

const BASIC_CAPABILITIES: [&str; 4] = [CAP_SUN, CAP_MOON, CAP_PLANETS, CAP_CHART];
const DETAILED_CAPABILITIES: [&str; 5] = [
    CAP_WESTERN,
    CAP_VEDIC,
    CAP_BAZI,
    CAP_HUMANDESIGN,
    CAP_READING,
];

/// Embedded astrology backend.
pub struct AstroBackend {
    descriptor: BackendDescriptor,
}

impl AstroBackend {
    pub fn new() -> Self {
        Self {
            descriptor: BackendDescriptor::new(
                "embedded.astro",
                "Astrology",
                env!("CARGO_PKG_VERSION"),
                BackendKind::Embedded,
                "Western, Vedic, BaZi and Human Design chart calculations plus basic sun/moon/planet positions",
                [
                    CAP_SUN,
                    CAP_MOON,
                    CAP_PLANETS,
                    CAP_CHART,
                    CAP_WESTERN,
                    CAP_VEDIC,
                    CAP_BAZI,
                    CAP_HUMANDESIGN,
                    CAP_READING,
                ]
                .into_iter()
                .map(|c| Capability::new(c).expect("valid built-in capability"))
                .collect(),
            ),
        }
    }
}

impl Default for AstroBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for AstroBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        let capability = task.capability.as_str();
        if !BASIC_CAPABILITIES.contains(&capability) && !DETAILED_CAPABILITIES.contains(&capability)
        {
            return Err(BackendError::unsupported(format!(
                "{} does not support {capability}",
                self.descriptor.id
            )));
        }
        let date = date_arg(&task.input)?;
        if DETAILED_CAPABILITIES.contains(&capability) {
            let reading = parse_reading_input(date, &task.input)?;
            let value = match capability {
                CAP_BAZI => bazi::compute(&reading.moment, &task.input, reading.longitude_opt),
                CAP_VEDIC => vedic::compute(
                    &reading.moment,
                    reading.latitude,
                    reading.longitude,
                    &task.input,
                ),
                CAP_WESTERN => western::compute(
                    &reading.moment,
                    reading.latitude,
                    reading.longitude,
                    &task.input,
                ),
                CAP_HUMANDESIGN => {
                    humandesign::compute(&reading.moment, reading.latitude, reading.longitude)
                }
                CAP_READING => reading::compute(
                    &reading.moment,
                    reading.latitude,
                    reading.longitude,
                    reading.longitude_opt,
                    &task.input,
                ),
                _ => unreachable!("detailed capability validated above"),
            }
            .map_err(BackendError::invalid_input)?;
            let mut value = value;
            if reading.location_assumed
                && matches!(
                    capability,
                    CAP_VEDIC | CAP_WESTERN | CAP_HUMANDESIGN | CAP_READING
                )
                && let Some(location) = value.get_mut("location").and_then(Value::as_object_mut)
            {
                location.insert("assumed".into(), Value::Bool(true));
            }
            return Ok(value);
        }
        let moment = parse_moment(date).map_err(BackendError::invalid_input)?;
        let jd = moment.julian_day;

        let value = match capability {
            CAP_SUN => {
                let sun = position_value(sun_longitude(jd));
                json!({
                    "julian_day": round_jd(jd),
                    "utc": moment.utc,
                    "sun": sun,
                })
            }
            CAP_MOON => {
                let (moon_lon, _) = moon_position(jd);
                let phase = moon_phase(jd);
                json!({
                    "julian_day": round_jd(jd),
                    "utc": moment.utc,
                    "moon": position_value(moon_lon),
                    "moon_phase": phase_value(&phase),
                })
            }
            CAP_PLANETS => {
                let planets = planet_values(jd);
                json!({
                    "julian_day": round_jd(jd),
                    "utc": moment.utc,
                    "planets": planets,
                })
            }
            CAP_CHART => {
                let sun = position_value(sun_longitude(jd));
                let (moon_lon, _) = moon_position(jd);
                let moon = position_value(moon_lon);
                let phase = moon_phase(jd);
                let planets = planet_values(jd);
                json!({
                    "julian_day": round_jd(jd),
                    "utc": moment.utc,
                    "sun": sun,
                    "moon": moon,
                    "moon_phase": phase_value(&phase),
                    "planets": planets,
                })
            }
            _ => unreachable!("capability validated above"),
        };
        Ok(value)
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("ephemeris ready")
    }
}

fn round_jd(jd: f64) -> f64 {
    (jd * 1_000_000.0).round() / 1_000_000.0
}

/// Convert a longitude to JSON, carrying a degree that rounds to 30.0 into
/// the next sign so output always reads like "0.0° next-sign".
fn position_value(longitude: f64) -> Value {
    let pos: ZodiacPosition = zodiac_position(longitude);
    let mut sign_index = pos.sign_index;
    let mut degree = round2(pos.degree);
    if degree >= 30.0 {
        sign_index = (sign_index + 1) % 12;
        degree = 0.0;
    }
    let mut lon = round2(pos.longitude);
    if lon >= 360.0 {
        lon = 0.0;
    }
    json!({
        "sign": SIGN_NAMES[sign_index],
        "degree": degree,
        "element": element_of(sign_index),
        "modality": modality_of(sign_index),
        "longitude": lon,
    })
}

fn phase_value(phase: &MoonPhase) -> Value {
    json!({
        "name": phase.name,
        "elongation": round2(phase.elongation),
        "illumination": round4(phase.illumination),
        "waxing": phase.waxing,
    })
}

fn planet_values(jd: f64) -> Vec<Value> {
    planet_positions(jd)
        .into_iter()
        .map(|PlanetPosition { name, longitude }| {
            let mut value = position_value(longitude);
            if let Value::Object(map) = &mut value {
                map.insert("name".to_string(), Value::String(name.to_string()));
            }
            value
        })
        .collect()
}

struct ReadingInput {
    moment: BirthMoment,
    latitude: f64,
    longitude: f64,
    longitude_opt: Option<f64>,
    location_assumed: bool,
}

fn date_arg(input: &Value) -> Result<Option<&str>, BackendError> {
    match input.get("date") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(other) => Err(BackendError::invalid_input(format!(
            "'date' must be a string, got {other}"
        ))),
    }
}

fn coordinate(
    input: &Value,
    keys: &[&str],
    min: f64,
    max: f64,
    label: &str,
) -> Result<Option<f64>, BackendError> {
    let value = keys.iter().find_map(|key| input.get(*key));
    let number = match value {
        None | Some(Value::Null) => None,
        Some(Value::Number(number)) => number.as_f64(),
        Some(other) => {
            return Err(BackendError::invalid_input(format!(
                "'{label}' must be a number, got {other}"
            )));
        }
    };
    match number {
        Some(number) if (min..=max).contains(&number) => Ok(Some(number)),
        Some(number) => Err(BackendError::invalid_input(format!(
            "'{label}' must be between {min} and {max}, got {number}"
        ))),
        None => Ok(None),
    }
}

fn parse_reading_input(date: Option<&str>, input: &Value) -> Result<ReadingInput, BackendError> {
    let moment = parse_birth_moment(date).map_err(BackendError::invalid_input)?;
    let latitude = coordinate(input, &["latitude", "lat"], -90.0, 90.0, "latitude")?;
    let longitude = coordinate(
        input,
        &["longitude", "lon", "lng"],
        -180.0,
        180.0,
        "longitude",
    )?;
    let location_assumed = latitude.is_none() || longitude.is_none();
    Ok(ReadingInput {
        moment,
        latitude: latitude.unwrap_or(0.0),
        longitude: longitude.unwrap_or(0.0),
        longitude_opt: longitude,
        location_assumed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wor_model::{TaskRequest, TaskStatus};

    fn task(capability: &str, input: Value) -> Task {
        let request = TaskRequest::new(Capability::new(capability).unwrap(), input);
        Task {
            id: "t".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: None,
            status: TaskStatus::Running,
            backend_id: None,
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    #[test]
    fn descriptor_lists_all_capabilities() {
        let backend = AstroBackend::new();
        let descriptor = backend.descriptor();
        assert_eq!(descriptor.id, "embedded.astro");
        let names: Vec<&str> = descriptor.capabilities.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            names,
            vec![
                CAP_SUN,
                CAP_MOON,
                CAP_PLANETS,
                CAP_CHART,
                CAP_WESTERN,
                CAP_VEDIC,
                CAP_BAZI,
                CAP_HUMANDESIGN,
                CAP_READING,
            ]
        );
        assert_eq!(backend.health().state, wor_model::HealthState::Healthy);
    }

    #[test]
    fn computes_sun_sign() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(CAP_SUN, json!({"date": "2000-01-01T12:00:00Z"})))
            .unwrap();
        assert_eq!(output["utc"], "2000-01-01T12:00:00Z");
        assert_eq!(output["sun"]["sign"], "Capricorn");
        let degree = output["sun"]["degree"].as_f64().unwrap();
        assert!((degree - 10.37).abs() < 0.2, "degree = {degree}");
        assert_eq!(output["sun"]["element"], "Earth");
        assert_eq!(output["julian_day"], 2_451_545.0);
    }

    #[test]
    fn computes_moon_phase() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(CAP_MOON, json!({"date": "2024-04-08T18:21:00Z"})))
            .unwrap();
        assert_eq!(output["moon"]["sign"], "Aries");
        assert_eq!(output["moon_phase"]["name"], "New Moon");
        assert!(output["moon_phase"]["illumination"].as_f64().unwrap() < 0.01);
        assert_eq!(output["moon_phase"]["waxing"], true);
    }

    #[test]
    fn computes_planets_and_chart() {
        let backend = AstroBackend::new();
        let planets = backend
            .execute(&task(CAP_PLANETS, json!({"date": "2024-04-08T18:00:00Z"})))
            .unwrap();
        let list = planets["planets"].as_array().unwrap();
        assert_eq!(list.len(), 7);
        let jupiter = list.iter().find(|p| p["name"] == "Jupiter").unwrap();
        assert_eq!(jupiter["sign"], "Taurus");
        assert!(
            list.iter()
                .all(|p| p.get("degree").is_some() && p.get("sign").is_some())
        );

        let chart = backend
            .execute(&task(CAP_CHART, json!({"date": "2024-04-08T18:00:00Z"})))
            .unwrap();
        assert_eq!(chart["sun"]["sign"], "Aries");
        assert_eq!(chart["moon"]["sign"], "Aries");
        assert_eq!(chart["moon_phase"]["name"], "New Moon");
        assert_eq!(chart["planets"].as_array().unwrap().len(), 7);
        assert_eq!(chart["utc"], "2024-04-08T18:00:00Z");
    }

    #[test]
    fn defaults_to_current_time_and_validates_input() {
        let backend = AstroBackend::new();
        let output = backend.execute(&task(CAP_SUN, json!({}))).unwrap();
        assert!(output["julian_day"].as_f64().unwrap() > 2_450_000.0);
        assert!(output["sun"]["sign"].is_string());

        let err = backend
            .execute(&task(CAP_SUN, json!({"date": "2024-02-31"})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        assert!(err.message.contains("invalid day"));

        let err = backend
            .execute(&task(CAP_SUN, json!({"date": 12345})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);

        let err = backend
            .execute(&task("astro.rising", json!({})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Unsupported);
    }

    #[test]
    fn handles_degree_rounding_at_sign_boundary() {
        // 29.999° Aries should display as 0.0° Taurus, not 30.0° Aries.
        let value = position_value(29.999);
        assert_eq!(value["sign"], "Taurus");
        assert_eq!(value["degree"], 0.0);
    }

    #[test]
    fn computes_detailed_bazi_chart() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(
                CAP_BAZI,
                json!({
                    "date": "2024-02-10T12:00:00+08:00",
                    "gender": "male",
                    "latitude": 31.23,
                    "longitude": 121.47
                }),
            ))
            .unwrap();
        let pillars = &output["pillars"];
        assert_eq!(pillars["year"]["stem"], "甲");
        assert_eq!(pillars["year"]["branch"], "辰");
        assert_eq!(pillars["month"]["stem"], "丙");
        assert_eq!(pillars["month"]["branch"], "寅");
        assert_eq!(pillars["day"]["stem"], "甲");
        assert_eq!(pillars["day"]["branch"], "辰");
        assert_eq!(pillars["hour"]["stem"], "庚");
        assert_eq!(pillars["hour"]["branch"], "午");
        assert_eq!(output["day_master"]["element"], "Wood");
        assert_eq!(output["luck_pillars"]["direction"], "forward");
        assert_eq!(
            output["luck_pillars"]["periods"].as_array().unwrap().len(),
            8
        );
        assert_eq!(
            output["pillars"]["year"]["hidden_stems"][1]["ten_god"],
            "Rob Wealth (劫财)"
        );

        // Before Li Chun the solar year is still the previous year.
        let before = backend
            .execute(&task(
                CAP_BAZI,
                json!({"date": "2024-02-01T12:00:00+08:00"}),
            ))
            .unwrap();
        assert_eq!(before["pillars"]["year"]["stem"], "癸");
        assert_eq!(before["pillars"]["year"]["branch"], "卯");
    }

    #[test]
    fn computes_detailed_vedic_chart() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(
                CAP_VEDIC,
                json!({
                    "date": "2000-01-01T12:00:00Z",
                    "latitude": 13.75,
                    "longitude": 100.5,
                    "as_of": "2026-12-30"
                }),
            ))
            .unwrap();
        assert_eq!(output["system"], "vedic");
        assert_eq!(output["ascendant"]["rashi"], "Karka");
        assert_eq!(output["planets"].as_array().unwrap().len(), 9);
        assert_eq!(output["houses"].as_array().unwrap().len(), 12);
        let sun = output["planets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "Sun")
            .unwrap();
        assert_eq!(sun["rashi"], "Dhanu");
        assert_eq!(sun["nakshatra"], "Purva Ashadha");
        assert_eq!(sun["pada"], 1);
        assert_eq!(
            output["vimshottari"]["mahadashas"]
                .as_array()
                .unwrap()
                .len(),
            9
        );
        assert!(output["vimshottari"]["current"]["mahadasha"].is_string());
        assert!(output["vimshottari"]["current"]["antardasha"]["lord"].is_string());
    }

    #[test]
    fn computes_detailed_western_chart() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(
                CAP_WESTERN,
                json!({
                    "date": "1990-05-15T14:30:00+07:00",
                    "latitude": 13.75,
                    "longitude": 100.5
                }),
            ))
            .unwrap();
        assert_eq!(output["system"], "western");
        assert_eq!(output["house_system"], "porphyry");
        assert_eq!(output["planets"].as_array().unwrap().len(), 12);
        assert_eq!(output["houses"].as_array().unwrap().len(), 12);
        assert!(!output["aspects"].as_array().unwrap().is_empty());
        assert_eq!(output["ascendant"]["sign"], "Virgo");
        assert_eq!(output["chart_ruler"], "Mercury");
        let balance = &output["balance"]["elements"];
        let total = balance["Fire"].as_u64().unwrap()
            + balance["Earth"].as_u64().unwrap()
            + balance["Air"].as_u64().unwrap()
            + balance["Water"].as_u64().unwrap();
        assert_eq!(total, 10);

        for system in ["equal", "whole_sign"] {
            let chart = backend
                .execute(&task(
                    CAP_WESTERN,
                    json!({"date": "2000-01-01T12:00:00Z", "house_system": system}),
                ))
                .unwrap();
            assert_eq!(chart["house_system"], system);
            assert_eq!(chart["location"]["assumed"], true);
        }
        let err = backend
            .execute(&task(
                CAP_WESTERN,
                json!({"date": "2000-01-01T12:00:00Z", "house_system": "placidus"}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
    }

    #[test]
    fn computes_detailed_human_design_chart() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(
                CAP_HUMANDESIGN,
                json!({
                    "date": "1990-05-15T14:30:00+07:00",
                    "latitude": 13.75,
                    "longitude": 100.5
                }),
            ))
            .unwrap();
        assert_eq!(output["system"], "humandesign");
        assert_eq!(output["personality"].as_array().unwrap().len(), 13);
        assert_eq!(output["design"].as_array().unwrap().len(), 13);
        assert_eq!(output["centers"].as_array().unwrap().len(), 9);
        assert_eq!(output["type"], "Projector");
        assert_eq!(output["profile"], "6/2");
        assert_eq!(output["authority"], "Emotional (Solar Plexus)");
        assert_eq!(output["definition"], "Split Definition");
        assert!(!output["channels"].as_array().unwrap().is_empty());

        // Gate wheel anchors: 0° Aries falls in Gate 25, line 2.
        let gate = humandesign::gate_at(0.0);
        assert_eq!(gate.gate, 25);
        assert_eq!(gate.line, 2);
        let gate = humandesign::gate_at(302.0);
        assert_eq!(gate.gate, 41);
        assert_eq!(gate.line, 1);
    }

    #[test]
    fn computes_combined_detailed_reading() {
        let backend = AstroBackend::new();
        let output = backend
            .execute(&task(
                CAP_READING,
                json!({
                    "date": "1990-05-15T14:30:00+07:00",
                    "gender": "male",
                    "latitude": 13.75,
                    "longitude": 100.5
                }),
            ))
            .unwrap();
        assert_eq!(output["system"], "reading");
        let sections = output["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 4);
        assert!(sections.iter().all(|s| s["title"].is_string()));
        assert!(
            sections
                .iter()
                .all(|s| s["details"].as_array().unwrap().len() >= 4)
        );
        assert!(
            output["overview"]
                .as_str()
                .unwrap()
                .contains("ภาพรวมดวงชะตา")
        );
        assert_eq!(output["charts"]["bazi"]["system"], "bazi");
        assert_eq!(output["charts"]["western"]["system"], "western");
        assert_eq!(output["charts"]["vedic"]["system"], "vedic");
        assert_eq!(output["charts"]["humandesign"]["system"], "humandesign");
    }

    #[test]
    fn rejects_invalid_reading_coordinates() {
        let backend = AstroBackend::new();
        let err = backend
            .execute(&task(
                CAP_WESTERN,
                json!({"date": "2000-01-01T12:00:00Z", "latitude": 95.0, "longitude": 0.0}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        let err = backend
            .execute(&task(
                CAP_WESTERN,
                json!({"date": "2000-01-01T12:00:00Z", "latitude": "north", "longitude": 0.0}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
    }
}
