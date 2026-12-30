//! Astrology computation backend (low-precision astronomical algorithms).
//!
//! Capabilities:
//! * `astro.sun`     – Sun sign and degree for a date
//! * `astro.moon`    – Moon sign and phase for a date
//! * `astro.planets` – geocentric zodiac positions of Mercury–Neptune
//! * `astro.chart`   – combined snapshot of all of the above
//!
//! Input: `{"date": "YYYY-MM-DD[THH:MM:SSZ]"}` (optional; defaults to now).

pub mod engine;

use engine::{
    MoonPhase, PlanetPosition, ZodiacPosition, element_of, modality_of, moon_phase, moon_position,
    parse_moment, planet_positions, round2, round4, sun_longitude, zodiac_position,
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
                "Low-precision sun, moon, phase and planetary zodiac calculations",
                [CAP_SUN, CAP_MOON, CAP_PLANETS, CAP_CHART]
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
        if ![CAP_SUN, CAP_MOON, CAP_PLANETS, CAP_CHART].contains(&capability) {
            return Err(BackendError::unsupported(format!(
                "{} does not support {capability}",
                self.descriptor.id
            )));
        }
        let date = match task.input.get("date") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(other) => {
                return Err(BackendError::invalid_input(format!(
                    "'date' must be a string, got {other}"
                )));
            }
        };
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
        assert_eq!(names, vec![CAP_SUN, CAP_MOON, CAP_PLANETS, CAP_CHART]);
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
}
