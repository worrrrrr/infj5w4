//! Detailed Western tropical natal chart calculations.
//!
//! Includes ten planets plus the lunar nodes, Ascendant/MC/IC/DSC, Porphyry
//! (default), Equal or Whole-Sign houses, essential dignity, house placement,
//! major and minor aspects with orbs and applying/separating phase, element,
//! modality and hemisphere balance, chart ruler and the Moon phase.

use crate::engine::{
    BirthMoment, all_body_positions, ascendant_longitude, midheaven_longitude, moon_phase,
    normalize, round2, round4, zodiac_position,
};
use serde_json::{Value, json};

const SIGN_NAMES: [&str; 12] = [
    "Aries",
    "Taurus",
    "Gemini",
    "Cancer",
    "Leo",
    "Virgo",
    "Libra",
    "Scorpio",
    "Sagittarius",
    "Capricorn",
    "Aquarius",
    "Pisces",
];
const SIGN_RULERS: [&str; 12] = [
    "Mars", "Venus", "Mercury", "Moon", "Sun", "Mercury", "Venus", "Pluto", "Jupiter", "Saturn",
    "Uranus", "Neptune",
];

fn position_object(
    name: &str,
    longitude: f64,
    retrograde: Option<bool>,
    speed: Option<f64>,
) -> Value {
    let pos = zodiac_position(longitude);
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
    let mut value = json!({
        "name": name,
        "longitude": lon,
        "sign": SIGN_NAMES[sign_index],
        "degree": degree,
        "element": pos.element,
        "modality": pos.modality,
    });
    if let Some(retro) = retrograde {
        value["retrograde"] = json!(retro);
    }
    if let Some(speed) = speed {
        value["speed"] = json!(round2(speed));
    }
    value
}

fn dignity(planet: &str, sign: usize) -> &'static str {
    let domicile: &[usize] = match planet {
        "Sun" => &[4],
        "Moon" => &[3],
        "Mercury" => &[2, 5],
        "Venus" => &[1, 6],
        "Mars" => &[0, 7],
        "Jupiter" => &[8, 11],
        "Saturn" => &[9, 10],
        "Uranus" => &[10],
        "Neptune" => &[11],
        "Pluto" => &[7],
        _ => &[],
    };
    let exaltation: Option<usize> = match planet {
        "Sun" => Some(0),
        "Moon" => Some(1),
        "Mercury" => Some(5),
        "Venus" => Some(11),
        "Mars" => Some(9),
        "Jupiter" => Some(3),
        "Saturn" => Some(6),
        "Uranus" => Some(7),
        "Neptune" => Some(4),
        "Pluto" => Some(10),
        _ => None,
    };
    let detriment = domicile.iter().any(|&d| (d + 6) % 12 == sign);
    let fall = exaltation.map(|e| (e + 6) % 12) == Some(sign);
    if domicile.contains(&sign) {
        "domicile"
    } else if exaltation == Some(sign) {
        "exaltation"
    } else if detriment {
        "detriment"
    } else if fall {
        "fall"
    } else {
        "peregrine"
    }
}

fn porphyry_cusps(asc: f64, mc: f64) -> [f64; 12] {
    let dsc = normalize(asc + 180.0);
    let ic = normalize(mc + 180.0);
    let arc_mc_asc = normalize(asc - mc);
    let arc_asc_ic = normalize(ic - asc);
    let arc_ic_dsc = normalize(dsc - ic);
    let arc_dsc_mc = normalize(mc - dsc);
    [
        asc,
        normalize(asc + arc_asc_ic / 3.0),
        normalize(asc + 2.0 * arc_asc_ic / 3.0),
        ic,
        normalize(ic + arc_ic_dsc / 3.0),
        normalize(ic + 2.0 * arc_ic_dsc / 3.0),
        dsc,
        normalize(dsc + arc_dsc_mc / 3.0),
        normalize(dsc + 2.0 * arc_dsc_mc / 3.0),
        mc,
        normalize(mc + arc_mc_asc / 3.0),
        normalize(mc + 2.0 * arc_mc_asc / 3.0),
    ]
}

fn house_of(longitude: f64, cusps: &[f64; 12]) -> usize {
    for index in 0..12 {
        let start = cusps[index];
        let end = cusps[(index + 1) % 12];
        let span = normalize(end - start);
        let offset = normalize(longitude - start);
        if offset < span || span == 0.0 {
            return index + 1;
        }
    }
    1
}

const ASPECTS: [(&str, f64, f64); 9] = [
    ("Conjunction", 0.0, 8.0),
    ("Opposition", 180.0, 8.0),
    ("Trine", 120.0, 7.0),
    ("Square", 90.0, 7.0),
    ("Sextile", 60.0, 5.0),
    ("Quincunx", 150.0, 3.0),
    ("Semi-sextile", 30.0, 2.0),
    ("Semi-square", 45.0, 2.0),
    ("Sesquiquadrate", 135.0, 2.0),
];

/// Compute a detailed Western tropical natal chart.
pub fn compute(
    moment: &BirthMoment,
    latitude: f64,
    longitude: f64,
    input: &Value,
) -> Result<Value, String> {
    let jd = moment.julian_day;
    let house_system = input
        .get("house_system")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "porphyry".to_string());

    let asc = ascendant_longitude(jd, latitude, longitude);
    let mc = midheaven_longitude(jd, longitude);
    let cusps: [f64; 12] = match house_system.as_str() {
        "porphyry" => porphyry_cusps(asc, mc),
        "equal" => std::array::from_fn(|i| normalize(asc + i as f64 * 30.0)),
        "whole_sign" | "whole-sign" => {
            let pos = zodiac_position(asc);
            let start = pos.sign_index as f64 * 30.0;
            std::array::from_fn(|i| normalize(start + i as f64 * 30.0))
        }
        other => {
            return Err(format!(
                "unsupported house_system '{other}': expected 'porphyry', 'equal' or 'whole_sign'"
            ));
        }
    };

    let bodies = all_body_positions(jd);
    let mut planets = Vec::new();
    let mut element_counts = [0usize; 4];
    let mut modality_counts = [0usize; 3];
    let mut houses_occupied: Vec<Vec<String>> = vec![Vec::new(); 12];
    let mut east = 0usize;
    let mut west = 0usize;
    let mut above = 0usize;
    let mut below = 0usize;
    let mut points: Vec<(String, f64, f64)> = Vec::new();

    for body in &bodies {
        let house = house_of(body.longitude, &cusps);
        let pos = zodiac_position(body.longitude);
        let mut value = position_object(
            body.name,
            body.longitude,
            Some(body.retrograde),
            Some(body.speed),
        );
        value["house"] = json!(house);
        value["dignity"] = json!(dignity(body.name, pos.sign_index));
        if body.name == "Moon" {
            value["latitude"] = json!(round2(body.latitude));
        }
        let sign_idx = pos.sign_index;
        if !matches!(body.name, "North Node" | "South Node") {
            element_counts[sign_idx % 4] += 1;
            modality_counts[sign_idx % 3] += 1;
            if matches!(house, 10 | 11 | 12 | 1 | 2 | 3) {
                east += 1;
            } else {
                west += 1;
            }
            if house >= 7 {
                above += 1;
            } else {
                below += 1;
            }
        }
        if (1..=12).contains(&house) {
            houses_occupied[house - 1].push(body.name.to_string());
        }
        points.push((body.name.to_string(), body.longitude, body.speed));
        planets.push(value);
    }

    let asc_obj = position_object("Ascendant", asc, None, None);
    let mc_obj = position_object("Midheaven", mc, None, None);
    let dsc = normalize(asc + 180.0);
    let ic = normalize(mc + 180.0);
    points.push(("Ascendant".into(), asc, 0.0));
    points.push(("Midheaven".into(), mc, 0.0));

    // Houses with cusp positions and occupants.
    let mut houses = Vec::new();
    for (index, &cusp) in cusps.iter().enumerate() {
        let mut value = position_object(&format!("House {}", index + 1), cusp, None, None);
        value["house"] = json!(index + 1);
        value["occupants"] = json!(houses_occupied[index]);
        houses.push(value);
    }

    // Aspects among planets, nodes and angles.
    let mut aspects = Vec::new();
    for i in 0..points.len() {
        for j in (i + 1)..points.len() {
            let (ref a_name, a_lon, a_speed) = points[i];
            let (ref b_name, b_lon, b_speed) = points[j];
            if matches!(a_name.as_str(), "North Node" | "South Node")
                && matches!(b_name.as_str(), "North Node" | "South Node")
            {
                continue;
            }
            let separation = crate::engine::angle_diff(a_lon, b_lon).abs();
            for &(aspect_name, exact, max_orb) in &ASPECTS {
                let orb = (separation - exact).abs();
                if orb <= max_orb {
                    let dt = 0.05;
                    let future_a = a_lon + a_speed * dt;
                    let future_b = b_lon + b_speed * dt;
                    let future_sep = crate::engine::angle_diff(future_a, future_b).abs();
                    let future_orb = (future_sep - exact).abs();
                    let applying = if (a_speed - b_speed).abs() > 1e-6 {
                        Some(future_orb < orb)
                    } else {
                        None
                    };
                    aspects.push(json!({
                        "body1": a_name,
                        "body2": b_name,
                        "aspect": aspect_name,
                        "exact_angle": exact,
                        "separation": round2(separation),
                        "orb": round2(orb),
                        "applying": applying,
                    }));
                    break;
                }
            }
        }
    }
    aspects.sort_by(|a, b| {
        a["orb"]
            .as_f64()
            .partial_cmp(&b["orb"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let asc_sign = zodiac_position(asc).sign_index;
    let phase = moon_phase(jd);

    Ok(json!({
        "system": "western",
        "zodiac": "tropical",
        "house_system": if house_system == "whole-sign" { "whole_sign" } else { house_system.as_str() },
        "utc": moment.utc,
        "julian_day": round4(jd),
        "location": {
            "latitude": latitude,
            "longitude": longitude,
        },
        "ascendant": asc_obj,
        "midheaven": mc_obj,
        "descendant": position_object("Descendant", dsc, None, None),
        "imum_coeli": position_object("Imum Coeli", ic, None, None),
        "chart_ruler": SIGN_RULERS[asc_sign],
        "planets": planets,
        "houses": houses,
        "aspects": aspects,
        "moon_phase": {
            "name": phase.name,
            "elongation": round2(phase.elongation),
            "illumination": round4(phase.illumination),
            "waxing": phase.waxing,
        },
        "balance": {
            "elements": {
                "Fire": element_counts[0],
                "Earth": element_counts[1],
                "Air": element_counts[2],
                "Water": element_counts[3],
            },
            "modalities": {
                "Cardinal": modality_counts[0],
                "Fixed": modality_counts[1],
                "Mutable": modality_counts[2],
            },
            "hemispheres": {
                "east": east,
                "west": west,
                "above_horizon": above,
                "below_horizon": below,
            },
        },
    }))
}
