//! Vedic (sidereal / Jyotish) calculations.
//!
//! Provides sidereal positions using an approximate Lahiri ayanamsa, rashis,
//! 27 nakshatras with padas, navamsa (D9), whole-sign bhavas from the sidereal
//! Ascendant, dignity and a Vimshottari dasha timeline with the current
//! mahadasha/antardasha.

use crate::engine::{
    BirthMoment, all_body_positions, ascendant_longitude, normalize, parse_birth_moment, round2,
    utc_from_jd,
};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const RASHIS: [(&str, &str, &str); 12] = [
    ("Mesha", "Aries", "Mars"),
    ("Vrishabha", "Taurus", "Venus"),
    ("Mithuna", "Gemini", "Mercury"),
    ("Karka", "Cancer", "Moon"),
    ("Simha", "Leo", "Sun"),
    ("Kanya", "Virgo", "Mercury"),
    ("Tula", "Libra", "Venus"),
    ("Vrishchika", "Scorpio", "Mars"),
    ("Dhanu", "Sagittarius", "Jupiter"),
    ("Makara", "Capricorn", "Saturn"),
    ("Kumbha", "Aquarius", "Saturn"),
    ("Meena", "Pisces", "Jupiter"),
];
const NAKSHATRAS: [&str; 27] = [
    "Ashwini",
    "Bharani",
    "Krittika",
    "Rohini",
    "Mrigashira",
    "Ardra",
    "Punarvasu",
    "Pushya",
    "Ashlesha",
    "Magha",
    "Purva Phalguni",
    "Uttara Phalguni",
    "Hasta",
    "Chitra",
    "Swati",
    "Vishakha",
    "Anuradha",
    "Jyeshtha",
    "Mula",
    "Purva Ashadha",
    "Uttara Ashadha",
    "Shravana",
    "Dhanishta",
    "Shatabhisha",
    "Purva Bhadrapada",
    "Uttara Bhadrapada",
    "Revati",
];
const DASHA_LORDS: [&str; 9] = [
    "Ketu", "Venus", "Sun", "Moon", "Mars", "Rahu", "Jupiter", "Saturn", "Mercury",
];
const DASHA_YEARS: [f64; 9] = [7.0, 20.0, 6.0, 10.0, 7.0, 18.0, 16.0, 19.0, 17.0];
const YEAR_DAYS: f64 = 365.2425;
const NAKSHATRA_SPAN: f64 = 360.0 / 27.0;

/// Approximate Lahiri ayanamsa in degrees.
pub fn lahiri_ayanamsa(jd: f64) -> f64 {
    // Lahiri was ~23.85° at J2000 and precesses ~50.29"/year.
    23.85 + (jd - 2_451_545.0) / 365.2422 * (50.288_27 / 3600.0)
}

fn now_jd() -> f64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    crate::engine::moment_from_unix(secs).julian_day
}

fn navamsa_sign(rashi: usize, degree_in_sign: f64) -> usize {
    let part = (degree_in_sign / (30.0 / 9.0)).floor() as usize;
    (rashi * 9 + part.min(8)) % 12
}

fn dignity(planet: &str, rashi: usize) -> &'static str {
    let exalted = match planet {
        "Sun" => Some(0),
        "Moon" => Some(1),
        "Mars" => Some(9),
        "Mercury" => Some(5),
        "Jupiter" => Some(3),
        "Venus" => Some(11),
        "Saturn" => Some(6),
        "Rahu" => Some(1),
        "Ketu" => Some(7),
        _ => None,
    };
    let own: &[usize] = match planet {
        "Sun" => &[4],
        "Moon" => &[3],
        "Mars" => &[0, 7],
        "Mercury" => &[2, 5],
        "Jupiter" => &[8, 11],
        "Venus" => &[1, 6],
        "Saturn" => &[9, 10],
        _ => &[],
    };
    if own.contains(&rashi) {
        "own_sign"
    } else if exalted == Some(rashi) {
        "exalted"
    } else if exalted.map(|e| (e + 6) % 12) == Some(rashi) {
        "debilitated"
    } else {
        "neutral"
    }
}

fn position_fields(sidereal_lon: f64) -> Value {
    let rashi = ((sidereal_lon / 30.0).floor() as usize) % 12;
    let degree = sidereal_lon - rashi as f64 * 30.0;
    let nak = ((sidereal_lon / NAKSHATRA_SPAN).floor() as usize) % 27;
    let nak_pos = sidereal_lon - nak as f64 * NAKSHATRA_SPAN;
    let pada = ((nak_pos / (NAKSHATRA_SPAN / 4.0)).floor() as usize).min(3) + 1;
    let nav = navamsa_sign(rashi, degree);
    let mut object = json!({
        "longitude": round2(sidereal_lon),
        "rashi": RASHIS[rashi].0,
        "western_sign": RASHIS[rashi].1,
        "rashi_degree": round2(degree),
        "nakshatra": NAKSHATRAS[nak],
        "pada": pada,
        "nakshatra_lord": DASHA_LORDS[nak % 9],
        "navamsa": RASHIS[nav].0,
        "navamsa_western_sign": RASHIS[nav].1,
    });
    if let Value::Object(map) = &mut object {
        map.insert("rashi_index".into(), json!(rashi));
    }
    object
}

/// Compute a detailed Vedic chart.
pub fn compute(
    moment: &BirthMoment,
    latitude: f64,
    longitude: f64,
    input: &Value,
) -> Result<Value, String> {
    let jd = moment.julian_day;
    let ayanamsa = lahiri_ayanamsa(jd);

    let tropical_asc = ascendant_longitude(jd, latitude, longitude);
    let sidereal_asc = normalize(tropical_asc - ayanamsa);
    let asc_rashi = ((sidereal_asc / 30.0).floor() as usize) % 12;

    let mut planets = Vec::new();
    let mut moon_sidereal = 0.0;
    for body in all_body_positions(jd) {
        let name = match body.name {
            "North Node" => "Rahu",
            "South Node" => "Ketu",
            "Sun" | "Moon" | "Mercury" | "Venus" | "Mars" | "Jupiter" | "Saturn" => body.name,
            _ => continue, // Vedic navagrahas only; outer planets are optional in Western
        };
        let sidereal = normalize(body.longitude - ayanamsa);
        if name == "Moon" {
            moon_sidereal = sidereal;
        }
        let rashi = ((sidereal / 30.0).floor() as usize) % 12;
        let mut value = position_fields(sidereal);
        value["name"] = json!(name);
        value["retrograde"] = json!(body.retrograde);
        value["speed"] = json!(round2(body.speed));
        value["house"] = json!(((rashi + 12 - asc_rashi) % 12) + 1);
        value["dignity"] = json!(dignity(name, rashi));
        planets.push(value);
    }

    let mut ascendant = position_fields(sidereal_asc);
    ascendant["name"] = json!("Ascendant");
    ascendant["tropical_longitude"] = json!(round2(tropical_asc));
    ascendant["house"] = json!(1);
    let asc_nak_idx = ((sidereal_asc / NAKSHATRA_SPAN).floor() as usize) % 27;

    let mut houses = Vec::new();
    for house in 0..12 {
        let rashi = (asc_rashi + house) % 12;
        houses.push(json!({
            "house": house + 1,
            "rashi": RASHIS[rashi].0,
            "western_sign": RASHIS[rashi].1,
            "sign_lord": RASHIS[rashi].2,
            "longitude": round2(rashi as f64 * 30.0),
        }));
    }

    // Vimshottari dasha from the Moon's nakshatra.
    let moon_nak_idx = ((moon_sidereal / NAKSHATRA_SPAN).floor() as usize) % 27;
    let first_lord_idx = moon_nak_idx % 9;
    let nak_fraction = (moon_sidereal % NAKSHATRA_SPAN) / NAKSHATRA_SPAN;
    let balance_years = DASHA_YEARS[first_lord_idx] * (1.0 - nak_fraction);

    let as_of_jd = match input.get("as_of").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => parse_birth_moment(Some(text))?.julian_day,
        _ => now_jd(),
    };

    let mut periods = Vec::new();
    let mut cursor = jd;
    for index in 0..9 {
        let lord_idx = (first_lord_idx + index) % 9;
        let duration_years = if index == 0 {
            balance_years
        } else {
            DASHA_YEARS[lord_idx]
        };
        let end = cursor + duration_years * YEAR_DAYS;
        periods.push((
            lord_idx,
            duration_years,
            cursor,
            end,
            json!({
                "lord": DASHA_LORDS[lord_idx],
                "years": round2(duration_years),
                "start_utc": utc_from_jd(cursor),
                "end_utc": utc_from_jd(end),
            }),
        ));
        cursor = end;
    }

    let current_period = periods
        .iter()
        .find(|(_, _, start, end, _)| as_of_jd >= *start && as_of_jd < *end)
        .or_else(|| periods.last());
    let current = match current_period {
        Some((lord_idx, duration_years, md_start, _md_end, _)) => {
            let lord_idx = *lord_idx;
            let duration_years = *duration_years;
            let md_start = *md_start;
            let full_years = DASHA_YEARS[lord_idx];
            let scale = if full_years > 0.0 {
                duration_years / full_years
            } else {
                1.0
            };
            let mut ad_cursor = md_start;
            let mut current_ad = None;
            let mut antardashas = Vec::new();
            for ad_offset in 0..9 {
                let ad_idx = (lord_idx + ad_offset) % 9;
                let ad_years = full_years * DASHA_YEARS[ad_idx] / 120.0 * scale;
                let ad_end = ad_cursor + ad_years * YEAR_DAYS;
                antardashas.push(json!({
                    "lord": DASHA_LORDS[ad_idx],
                    "start_utc": utc_from_jd(ad_cursor),
                    "end_utc": utc_from_jd(ad_end),
                }));
                if current_ad.is_none()
                    && ((as_of_jd >= ad_cursor && as_of_jd < ad_end)
                        || ad_offset == 8 && as_of_jd >= md_start)
                {
                    current_ad = Some(json!({
                        "lord": DASHA_LORDS[ad_idx],
                        "start_utc": utc_from_jd(ad_cursor),
                        "end_utc": utc_from_jd(ad_end),
                    }));
                }
                ad_cursor = ad_end;
            }
            json!({
                "as_of_utc": utc_from_jd(as_of_jd),
                "mahadasha": DASHA_LORDS[lord_idx],
                "mahadasha_start_utc": utc_from_jd(md_start),
                "antardasha": current_ad,
                "antardashas": antardashas,
            })
        }
        None => Value::Null,
    };

    let mahadashas: Vec<Value> = periods.into_iter().map(|p| p.4).collect();

    Ok(json!({
        "system": "vedic",
        "utc": moment.utc,
        "ayanamsa": {
            "name": "Lahiri (approximate)",
            "degrees": round2(ayanamsa),
        },
        "location": {
            "latitude": latitude,
            "longitude": longitude,
        },
        "ascendant": ascendant,
        "ascendant_nakshatra": NAKSHATRAS[asc_nak_idx],
        "moon_nakshatra": {
            "name": NAKSHATRAS[moon_nak_idx],
            "lord": DASHA_LORDS[first_lord_idx],
            "pada": position_fields(moon_sidereal)["pada"],
            "balance_at_birth_years": round2(balance_years),
        },
        "planets": planets,
        "houses": houses,
        "vimshottari": {
            "system": "Vimshottari",
            "total_years": 120,
            "mahadashas": mahadashas,
            "current": current,
        },
    }))
}
