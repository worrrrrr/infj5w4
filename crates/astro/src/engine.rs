//! Low-precision astronomical calculations (no external ephemeris).
//!
//! * Sun longitude: Meeus/NOAA low-precision algorithm (~0.01°).
//! * Moon longitude/latitude: Paul Schlyter's perturbed lunar model (~0.1°).
//! * Planets Mercury–Neptune: Keplerian elements with Schlyter's epoch
//!   (~0.1–1°, adequate for zodiac positions; not for precise charts).
//! * Moon phase from elongation between Moon and Sun.

use std::time::{SystemTime, UNIX_EPOCH};

pub const SIGN_NAMES: [&str; 12] = [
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

const ELEMENTS: [&str; 4] = ["Fire", "Earth", "Air", "Water"];
const MODALITIES: [&str; 3] = ["Cardinal", "Fixed", "Mutable"];

/// Normalize an angle into `[0, 360)`.
pub fn normalize(degrees: f64) -> f64 {
    let x = degrees % 360.0;
    if x < 0.0 { x + 360.0 } else { x }
}

fn sind(x: f64) -> f64 {
    x.to_radians().sin()
}

fn cosd(x: f64) -> f64 {
    x.to_radians().cos()
}

fn atan2d(y: f64, x: f64) -> f64 {
    y.atan2(x).to_degrees()
}

pub fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

pub fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// Convert a civil date (proleptic Gregorian) plus UT hours to Julian Day.
pub fn julian_day(year: i32, month: u32, day: u32, ut_hours: f64) -> f64 {
    let (y, m) = if month <= 2 {
        (year as f64 - 1.0, month as f64 + 12.0)
    } else {
        (year as f64, month as f64)
    };
    let a = (y / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y + 4716.0)).floor() + (30.6001 * (m + 1.0)).floor() + day as f64 + b - 1524.5
        + ut_hours / 24.0
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's algorithm.
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m, d)
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// A parsed moment in time with its Julian Day and canonical UTC label.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    pub julian_day: f64,
    pub utc: String,
}

/// A parsed birth moment that keeps both the local civil clock time (as written
/// in the input, before any UTC offset) and the UTC Julian Day. Detailed
/// astrology systems (BaZi hour pillars, Human Design design time, house
/// cusps) need both representations.
#[derive(Debug, Clone, PartialEq)]
pub struct BirthMoment {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// Offset written in the input (`+07:00` = +420 minutes). Defaults to 0.
    pub offset_minutes: f64,
    /// Julian Day of the local wall-clock date/time (offset not applied).
    pub local_julian_day: f64,
    /// Julian Day in UTC (offset applied).
    pub julian_day: f64,
    /// Canonical UTC timestamp label.
    pub utc: String,
}

impl BirthMoment {
    /// Local wall-clock hours including fractional minutes/seconds.
    pub fn local_hours(&self) -> f64 {
        self.hour as f64 + self.minute as f64 / 60.0 + self.second as f64 / 3600.0
    }
}

pub fn utc_from_jd(jd: f64) -> String {
    format_utc_from_jd(jd)
}

/// Split a Julian Day into civil date/time components (proleptic Gregorian).
pub fn civil_datetime_from_jd(jd: f64) -> (i32, u32, u32, u32, u32, u32) {
    let z = (jd + 0.5).floor();
    let frac = jd + 0.5 - z;
    let mut secs = (frac * 86_400.0).round() as i64;
    let mut days = z as i64;
    if secs >= 86_400 {
        secs -= 86_400;
        days += 1;
    }
    let (y, m, d) = civil_from_days(days - 2_440_588);
    let h = (secs / 3600) as u32;
    let mi = ((secs % 3600) / 60) as u32;
    let s = (secs % 60) as u32;
    (y, m, d, h, mi, s)
}

fn format_utc_from_jd(jd: f64) -> String {
    let (y, m, d, h, mi, s) = civil_datetime_from_jd(jd);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Build a moment from Unix seconds (UTC).
pub fn moment_from_unix(unix_secs: i64) -> Moment {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let jd = julian_day(y, m, d, secs as f64 / 3600.0);
    Moment {
        julian_day: jd,
        utc: format_utc_from_jd(jd),
    }
}

/// Parse a date/datetime string (`YYYY-MM-DD`, optionally `THH:MM[:SS]`,
/// optional `Z` or `±HH:MM` offset). A date without a time is evaluated at
/// 12:00 UT. `None`/empty means the current UTC instant.
pub fn parse_moment(input: Option<&str>) -> Result<Moment, String> {
    let birth = parse_birth_moment(input)?;
    Ok(Moment {
        julian_day: birth.julian_day,
        utc: birth.utc,
    })
}

/// Parse an explicit date/datetime string (see [`parse_moment`]).
pub fn parse_moment_text(text: &str) -> Result<Moment, String> {
    let birth = parse_birth_moment_text(text)?;
    Ok(Moment {
        julian_day: birth.julian_day,
        utc: birth.utc,
    })
}

/// Parse a date/datetime string keeping the local wall-clock components.
/// `None`/empty means the current UTC instant (offset 0).
pub fn parse_birth_moment(input: Option<&str>) -> Result<BirthMoment, String> {
    match input {
        Some(s) if !s.trim().is_empty() => parse_birth_moment_text(s),
        _ => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let days = secs.div_euclid(86_400);
            let day_secs = secs.rem_euclid(86_400);
            let (year, month, day) = civil_from_days(days);
            let hour = (day_secs / 3600) as u32;
            let minute = ((day_secs % 3600) / 60) as u32;
            let second = (day_secs % 60) as u32;
            let local_julian_day = julian_day(year, month, day, day_secs as f64 / 3600.0);
            Ok(BirthMoment {
                year,
                month,
                day,
                hour,
                minute,
                second,
                offset_minutes: 0.0,
                local_julian_day,
                julian_day: local_julian_day,
                utc: format_utc_from_jd(local_julian_day),
            })
        }
    }
}

/// Parse an explicit date/datetime string into local components plus UTC JD.
pub fn parse_birth_moment_text(text: &str) -> Result<BirthMoment, String> {
    let text = text.trim();
    let (date_part, time_part) = match text.find(['T', 't', ' ']) {
        Some(idx) => (text[..idx].trim(), Some(text[idx + 1..].trim())),
        None => (text, None),
    };
    let date_bits: Vec<&str> = date_part.split('-').collect();
    if date_bits.len() != 3 || date_bits[0].len() != 4 {
        return Err(format!(
            "invalid date '{text}': expected YYYY-MM-DD (optionally THH:MM:SSZ)"
        ));
    }
    if !date_bits
        .iter()
        .all(|b| !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!(
            "invalid date '{text}': expected numeric YYYY-MM-DD"
        ));
    }
    let year: i32 = date_bits[0]
        .parse()
        .map_err(|_| format!("invalid year in '{text}'"))?;
    let month: u32 = date_bits[1]
        .parse()
        .map_err(|_| format!("invalid month in '{text}'"))?;
    let day: u32 = date_bits[2]
        .parse()
        .map_err(|_| format!("invalid day in '{text}'"))?;
    if !(1..=12).contains(&month) {
        return Err(format!("invalid month {month} in '{text}': expected 1-12"));
    }
    let max_day = days_in_month(year, month);
    if day == 0 || day > max_day {
        return Err(format!(
            "invalid day {day} in '{text}': {year:04}-{month:02} has {max_day} days"
        ));
    }

    let (hour_f, minute_f, second_f, offset_minutes) = match time_part.filter(|t| !t.is_empty()) {
        Some(tp) => parse_time(tp)?,
        None => (12.0, 0.0, 0.0, 0.0),
    };
    let local_hours = hour_f + minute_f / 60.0 + second_f / 3600.0;
    let local_julian_day = julian_day(year, month, day, local_hours);
    let utc_jd = julian_day(year, month, day, local_hours - offset_minutes / 60.0);
    let hour = (local_hours.floor() as u32) % 24;
    let minute_total = ((local_hours * 60.0).round() as u32) % 1440;
    let minute = minute_total % 60;
    let second = ((local_hours * 3600.0).round() as u32) % 60;
    Ok(BirthMoment {
        year,
        month,
        day,
        hour,
        minute,
        second,
        offset_minutes,
        local_julian_day,
        julian_day: utc_jd,
        utc: format_utc_from_jd(utc_jd),
    })
}

fn parse_time(raw: &str) -> Result<(f64, f64, f64, f64), String> {
    let mut s = raw.trim();
    let mut offset_minutes = 0.0;
    if let Some(stripped) = s.strip_suffix(['Z', 'z']) {
        s = stripped;
    } else if let Some(pos) = s.rfind(['+', '-'])
        && pos > 0
    {
        let offset = &s[pos..];
        let sign = if offset.starts_with('-') { -1.0 } else { 1.0 };
        let body = &offset[1..];
        let mut parts = body.split(':');
        let oh: f64 = parts
            .next()
            .ok_or_else(|| format!("invalid UTC offset '{offset}'"))?
            .parse()
            .map_err(|_| format!("invalid UTC offset '{offset}'"))?;
        let om: f64 = match parts.next() {
            Some(v) => v
                .parse()
                .map_err(|_| format!("invalid UTC offset '{offset}'"))?,
            None => 0.0,
        };
        if parts.next().is_some() || !(0.0..=14.0).contains(&oh) || !(0.0..=59.0).contains(&om) {
            return Err(format!("invalid UTC offset '{offset}'"));
        }
        offset_minutes = sign * (oh * 60.0 + om);
        s = &s[..pos];
    }
    let mut parts = s.split(':');
    let hour: f64 = parts
        .next()
        .ok_or_else(|| format!("invalid time '{raw}': expected HH:MM"))?
        .parse()
        .map_err(|_| format!("invalid time '{raw}': expected HH:MM"))?;
    let minute: f64 = parts
        .next()
        .ok_or_else(|| format!("invalid time '{raw}': expected HH:MM"))?
        .parse()
        .map_err(|_| format!("invalid time '{raw}': expected HH:MM"))?;
    let second: f64 = match parts.next() {
        Some(v) => v
            .parse()
            .map_err(|_| format!("invalid seconds in time '{raw}'"))?,
        None => 0.0,
    };
    if parts.next().is_some() {
        return Err(format!("invalid time '{raw}': too many components"));
    }
    if !(0.0..24.0).contains(&hour)
        || !(0.0..60.0).contains(&minute)
        || !(0.0..60.0).contains(&second)
    {
        return Err(format!(
            "invalid time '{raw}': expected HH 0-23, MM 0-59, SS 0-59"
        ));
    }
    Ok((hour, minute, second, offset_minutes))
}

/// A zodiac placement derived from an ecliptic longitude.
#[derive(Debug, Clone, PartialEq)]
pub struct ZodiacPosition {
    pub sign_index: usize,
    pub sign: &'static str,
    pub degree: f64,
    pub longitude: f64,
    pub element: &'static str,
    pub modality: &'static str,
}

pub fn element_of(sign_index: usize) -> &'static str {
    ELEMENTS[sign_index % 4]
}

pub fn modality_of(sign_index: usize) -> &'static str {
    MODALITIES[sign_index % 3]
}

pub fn zodiac_position(longitude: f64) -> ZodiacPosition {
    let lon = normalize(longitude);
    let sign_index = ((lon / 30.0).floor() as usize) % 12;
    ZodiacPosition {
        sign_index,
        sign: SIGN_NAMES[sign_index],
        degree: lon - (sign_index as f64) * 30.0,
        longitude: lon,
        element: element_of(sign_index),
        modality: modality_of(sign_index),
    }
}

/// Apparent geocentric ecliptic longitude of the Sun in degrees.
pub fn sun_longitude(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let mean_longitude = 280.46646 + 36_000.769_83 * t + 0.0003032 * t * t;
    let mean_anomaly = 357.52911 + 35_999.050_29 * t - 0.0001537 * t * t;
    let equation_of_center = (1.914602 - 0.004817 * t - 0.000014 * t * t) * sind(mean_anomaly)
        + (0.019993 - 0.000101 * t) * sind(2.0 * mean_anomaly)
        + 0.000289 * sind(3.0 * mean_anomaly);
    let omega = 125.04 - 1934.136 * t;
    normalize(mean_longitude + equation_of_center - 0.00569 - 0.00478 * sind(omega))
}

/// Solve Kepler's equation for eccentric anomaly (degrees).
fn kepler(m_deg: f64, e: f64) -> f64 {
    let m = normalize(m_deg);
    let e_deg = e.to_degrees();
    let mut e0 = m + e_deg * sind(m) * (1.0 + e * cosd(m));
    for _ in 0..20 {
        let delta = (e0 - e_deg * sind(e0) - m) / (1.0 - e * cosd(e0));
        e0 -= delta;
        if delta.abs() < 1e-9 {
            break;
        }
    }
    e0
}

/// Heliocentric ecliptic position (same frame as Schlyter's elements).
fn heliocentric(n: f64, i: f64, w: f64, a: f64, e: f64, m: f64) -> (f64, f64, f64) {
    let eccentric_anomaly = kepler(m, e);
    let xv = a * (cosd(eccentric_anomaly) - e);
    let yv = a * ((1.0 - e * e).sqrt() * sind(eccentric_anomaly));
    let v = atan2d(yv, xv);
    let r = (xv * xv + yv * yv).sqrt();
    let xh = r * (cosd(n) * cosd(v + w) - sind(n) * sind(v + w) * cosd(i));
    let yh = r * (sind(n) * cosd(v + w) + cosd(n) * sind(v + w) * cosd(i));
    let zh = r * (sind(v + w) * sind(i));
    (xh, yh, zh)
}

/// Geocentric ecliptic longitude and latitude of the Moon in degrees.
pub fn moon_position(jd: f64) -> (f64, f64) {
    let d = jd - 2_451_543.5;

    // Solar elements for perturbations.
    let ws = 282.9404 + 4.70935e-5 * d;
    let ms = 356.0470 + 0.9856002585 * d;
    let ls = normalize(ws + ms);

    // Lunar elements (Schlyter).
    let n = 125.1228 - 0.0529538083 * d;
    let i = 5.1454;
    let w = 318.0634 + 0.1643573223 * d;
    let a = 60.2666;
    let e = 0.0549;
    let m = 115.3654 + 13.0649929509 * d;

    let eccentric_anomaly = kepler(m, e);
    let xv = a * (cosd(eccentric_anomaly) - e);
    let yv = a * ((1.0 - e * e).sqrt() * sind(eccentric_anomaly));
    let v = atan2d(yv, xv);
    let r = (xv * xv + yv * yv).sqrt();
    let xh = r * (cosd(n) * cosd(v + w) - sind(n) * sind(v + w) * cosd(i));
    let yh = r * (sind(n) * cosd(v + w) + cosd(n) * sind(v + w) * cosd(i));
    let zh = r * (sind(v + w) * sind(i));
    let lon = atan2d(yh, xh);
    let lat = atan2d(zh, (xh * xh + yh * yh).sqrt());

    let lm = normalize(n + w + m);
    let d_elong = normalize(lm - ls);
    let f = normalize(lm - n);

    let lon_perturbation = -1.274 * sind(m - 2.0 * d_elong) + 0.658 * sind(2.0 * d_elong)
        - 0.186 * sind(ms)
        - 0.059 * sind(2.0 * m - 2.0 * d_elong)
        - 0.057 * sind(m - 2.0 * d_elong + ms)
        + 0.053 * sind(m + 2.0 * d_elong)
        + 0.046 * sind(2.0 * d_elong - ms)
        + 0.041 * sind(m - ms)
        - 0.035 * sind(d_elong)
        - 0.031 * sind(m + ms)
        - 0.015 * sind(2.0 * f - 2.0 * d_elong)
        + 0.011 * sind(m - 4.0 * d_elong);
    let lat_perturbation = -0.173 * sind(f - 2.0 * d_elong)
        - 0.055 * sind(m - f - 2.0 * d_elong)
        - 0.046 * sind(m + f - 2.0 * d_elong)
        + 0.033 * sind(f + 2.0 * d_elong)
        + 0.017 * sind(2.0 * m + f);

    (normalize(lon + lon_perturbation), lat + lat_perturbation)
}

/// Moon phase information derived from the Moon–Sun elongation.
#[derive(Debug, Clone, PartialEq)]
pub struct MoonPhase {
    pub elongation: f64,
    pub illumination: f64,
    pub waxing: bool,
    pub name: &'static str,
}

pub fn moon_phase(jd: f64) -> MoonPhase {
    let (moon_lon, _) = moon_position(jd);
    let sun_lon = sun_longitude(jd);
    let elongation = normalize(moon_lon - sun_lon);
    let illumination = (1.0 - cosd(elongation)) / 2.0;
    let waxing = elongation < 180.0;
    let name = if !(22.5..337.5).contains(&elongation) {
        "New Moon"
    } else if elongation < 67.5 {
        "Waxing Crescent"
    } else if elongation < 112.5 {
        "First Quarter"
    } else if elongation < 157.5 {
        "Waxing Gibbous"
    } else if elongation < 202.5 {
        "Full Moon"
    } else if elongation < 247.5 {
        "Waning Gibbous"
    } else if elongation < 292.5 {
        "Last Quarter"
    } else {
        "Waning Crescent"
    };
    MoonPhase {
        elongation,
        illumination,
        waxing,
        name,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanetPosition {
    pub name: &'static str,
    pub longitude: f64,
}

/// Geocentric ecliptic longitudes of Mercury through Neptune.
pub fn planet_positions(jd: f64) -> Vec<PlanetPosition> {
    let d = jd - 2_451_543.5;

    // Geocentric Sun vector (used to convert heliocentric -> geocentric).
    let ws = 282.9404 + 4.70935e-5 * d;
    let ms = 356.0470 + 0.9856002585 * d;
    let e_sun = 0.016709 - 1.151e-9 * d;
    let (xs, ys, _) = heliocentric(0.0, 0.0, ws, 1.0, e_sun, ms);

    // (name, N, i, w, a, e, M)
    let elements: [(&'static str, f64, f64, f64, f64, f64, f64); 7] = [
        (
            "Mercury",
            48.3313 + 3.24587e-5 * d,
            7.0047 + 5.00e-8 * d,
            29.1241 + 1.01444e-5 * d,
            0.387098,
            0.205635 + 5.59e-10 * d,
            168.6562 + 4.0923344368 * d,
        ),
        (
            "Venus",
            76.6799 + 2.46590e-5 * d,
            3.3946 + 2.75e-8 * d,
            54.8910 + 1.38374e-5 * d,
            0.723330,
            0.006773 - 1.302e-9 * d,
            48.0052 + 1.6021302244 * d,
        ),
        (
            "Mars",
            49.5574 + 2.11081e-5 * d,
            1.8497 - 1.78e-8 * d,
            286.5016 + 2.92961e-5 * d,
            1.523688,
            0.093405 + 2.516e-9 * d,
            18.6021 + 0.5240207766 * d,
        ),
        (
            "Jupiter",
            100.4542 + 2.76854e-5 * d,
            1.3030 - 1.557e-7 * d,
            273.8777 + 1.64505e-5 * d,
            5.20256,
            0.048498 + 4.469e-9 * d,
            19.8950 + 0.0830853001 * d,
        ),
        (
            "Saturn",
            113.6634 + 2.38980e-5 * d,
            2.4886 - 1.081e-7 * d,
            339.3939 + 2.97661e-5 * d,
            9.55475,
            0.055546 - 9.499e-9 * d,
            316.9670 + 0.0334442282 * d,
        ),
        (
            "Uranus",
            74.0005 + 1.3978e-5 * d,
            0.7733 + 1.9e-8 * d,
            96.6612 + 3.0565e-5 * d,
            19.18171 - 1.55e-8 * d,
            0.047318 + 7.45e-9 * d,
            142.5905 + 0.011725806 * d,
        ),
        (
            "Neptune",
            131.7806 + 3.0173e-5 * d,
            1.7700 - 2.55e-7 * d,
            272.8461 - 6.027e-6 * d,
            30.05826 + 3.313e-8 * d,
            0.008606 + 2.15e-9 * d,
            260.2471 + 0.005995147 * d,
        ),
    ];

    elements
        .into_iter()
        .map(|(name, n, i, w, a, e, m)| {
            let (xh, yh, _zh) = heliocentric(n, i, w, a, e, m);
            let xg = xh + xs;
            let yg = yh + ys;
            PlanetPosition {
                name,
                longitude: normalize(atan2d(yg, xg)),
            }
        })
        .collect()
}

/// Signed angular difference `a - b` wrapped to `(-180, 180]`.
pub fn angle_diff(a: f64, b: f64) -> f64 {
    let d = (a - b) % 360.0;
    if d > 180.0 {
        d - 360.0
    } else if d <= -180.0 {
        d + 360.0
    } else {
        d
    }
}

/// Mean obliquity of the ecliptic in degrees (IAU 2006 approximation).
pub fn obliquity(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36_525.0;
    23.439_291_1 - 0.013_004_167 * t - 1.64e-7 * t * t + 5.04e-7 * t * t * t
}

/// Greenwich Mean Sidereal Time in degrees.
pub fn gmst_deg(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36_525.0;
    normalize(
        280.460_618_37 + 360.985_647_366_29 * (jd - 2_451_545.0) + 0.000_387_933 * t * t
            - t * t * t / 38_710_000.0,
    )
}

/// Local sidereal time in degrees (east longitude positive).
pub fn local_sidereal_deg(jd: f64, longitude: f64) -> f64 {
    normalize(gmst_deg(jd) + longitude)
}

/// Tropical ecliptic longitude of the Midheaven (MC).
pub fn midheaven_longitude(jd: f64, longitude: f64) -> f64 {
    let lst = local_sidereal_deg(jd, longitude).to_radians();
    normalize(atan2d(
        lst.sin(),
        lst.cos() * obliquity(jd).to_radians().cos(),
    ))
}

/// Tropical ecliptic longitude of the Ascendant.
pub fn ascendant_longitude(jd: f64, latitude: f64, longitude: f64) -> f64 {
    let lst = local_sidereal_deg(jd, longitude).to_radians();
    let eps = obliquity(jd).to_radians();
    let lat = latitude.to_radians();
    let y = lst.cos();
    let x = -(lst.sin() * eps.cos() + lat.tan() * eps.sin());
    normalize(atan2d(y, x))
}

/// Mean longitude of the lunar ascending node (Rahu) in degrees.
pub fn mean_node_longitude(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36_525.0;
    normalize(125.044_52 - 1_934.136_261 * t + 0.002_070_8 * t * t + t * t * t / 450_000.0)
}

/// Low-precision geocentric longitude of Pluto (JPL approximate elements).
pub fn pluto_longitude(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let a = 39.482_116_75 - 0.000_315_96 * t;
    let e = 0.248_827_3 + 0.000_051_7 * t;
    let i = 17.140_012_06 + 0.000_048_18 * t;
    let l = 238.929_038_33 + 145.207_805_15 * t;
    let peri = 224.068_916_29 + 0.004_018_7 * t;
    let node = 110.303_936_84 - 0.011_834_82 * t;
    let m = normalize(l - peri);
    let w = peri - node;
    let (xh, yh, _) = heliocentric(node, i, w, a, e, m);

    let d = jd - 2_451_543.5;
    let ws = 282.9404 + 4.70935e-5 * d;
    let ms = 356.0470 + 0.985_600_258_5 * d;
    let e_sun = 0.016_709 - 1.151e-9 * d;
    let (xs, ys, _) = heliocentric(0.0, 0.0, ws, 1.0, e_sun, ms);
    normalize(atan2d(yh + ys, xh + xs))
}

/// A detailed solar-system body position used by the Western, Vedic and
/// Human Design calculators.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyPosition {
    pub name: &'static str,
    pub longitude: f64,
    pub latitude: f64,
    pub speed: f64,
    pub retrograde: bool,
}

fn body_longitude_at(jd: f64, name: &str) -> f64 {
    match name {
        "Sun" => sun_longitude(jd),
        "Moon" => moon_position(jd).0,
        "North Node" => mean_node_longitude(jd),
        "South Node" => normalize(mean_node_longitude(jd) + 180.0),
        "Pluto" => pluto_longitude(jd),
        other => planet_positions(jd)
            .into_iter()
            .find(|p| p.name == other)
            .map(|p| p.longitude)
            .unwrap_or(0.0),
    }
}

/// Geocentric tropical longitudes, latitudes and daily motion for the Sun,
/// Moon, Mercury through Neptune, Pluto and the mean lunar nodes.
pub fn all_body_positions(jd: f64) -> Vec<BodyPosition> {
    const NAMES: [&str; 12] = [
        "Sun",
        "Moon",
        "Mercury",
        "Venus",
        "Mars",
        "Jupiter",
        "Saturn",
        "Uranus",
        "Neptune",
        "Pluto",
        "North Node",
        "South Node",
    ];
    NAMES
        .into_iter()
        .map(|name| {
            let longitude = normalize(body_longitude_at(jd, name));
            let before = body_longitude_at(jd - 0.5, name);
            let after = body_longitude_at(jd + 0.5, name);
            let speed = angle_diff(normalize(after), normalize(before));
            let latitude = if name == "Moon" {
                moon_position(jd).1
            } else {
                0.0
            };
            let retrograde = speed < 0.0 && !matches!(name, "Sun" | "Moon")
                || matches!(name, "North Node" | "South Node");
            BodyPosition {
                name,
                longitude,
                latitude,
                speed,
                retrograde,
            }
        })
        .collect()
}

/// Find the Julian Day (UT) when the Sun reaches `target_lon` in `year`.
/// `target_lon` follows the 12 Chinese solar-term boundaries starting at
/// 315° (Li Chun). For 285° (Xiao Han) the returned moment is in January of
/// the following year.
pub fn find_solar_term(year: i32, target_lon: f64) -> f64 {
    let (year_offset, month, day) = match target_lon.round() as i32 {
        315 => (0, 2, 4),
        345 => (0, 3, 6),
        15 => (0, 4, 5),
        45 => (0, 5, 6),
        75 => (0, 6, 6),
        105 => (0, 7, 7),
        135 => (0, 8, 8),
        165 => (0, 9, 8),
        195 => (0, 10, 8),
        225 => (0, 11, 7),
        255 => (0, 12, 7),
        285 => (1, 1, 6),
        _ => (0, 2, 4),
    };
    let center = julian_day(year + year_offset, month, day, 12.0);
    let f = |jd: f64| angle_diff(sun_longitude(jd), target_lon);
    let mut lo = center - 8.0;
    let mut hi = center + 8.0;
    let flo = f(lo);
    let fhi = f(hi);
    if flo.signum() == fhi.signum() {
        // Fall back to a wider scan if the rough date was off.
        lo = center - 20.0;
        hi = center + 20.0;
        let mut previous_jd = lo;
        let mut previous_f = f(previous_jd);
        let mut found = false;
        for step in 1..=160 {
            let jd = lo + step as f64 * 0.25;
            let value = f(jd);
            if previous_f.signum() != value.signum() {
                lo = previous_jd;
                hi = jd;
                found = true;
                break;
            }
            previous_jd = jd;
            previous_f = value;
        }
        if !found {
            return center;
        }
    }
    let mut flo = f(lo);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        let fmid = f(mid);
        if flo.signum() != fmid.signum() {
            hi = mid;
        } else {
            lo = mid;
            flo = fmid;
        }
    }
    0.5 * (lo + hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(text: &str) -> Moment {
        parse_moment_text(text).unwrap()
    }

    #[test]
    fn julian_day_reference_values() {
        assert!((julian_day(2000, 1, 1, 12.0) - 2_451_545.0).abs() < 1e-9);
        assert!((julian_day(1970, 1, 1, 0.0) - 2_440_587.5).abs() < 1e-9);
        assert!((julian_day(2024, 4, 8, 12.0) - 2_460_409.0).abs() < 1e-9);
    }

    #[test]
    fn civil_from_days_round_trips_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(moment_from_unix(0).utc, "1970-01-01T00:00:00Z");
        assert_eq!(moment_from_unix(1_712_600_400).utc, "2024-04-08T18:20:00Z");
    }

    #[test]
    fn parses_dates_times_and_offsets() {
        let noon = moment("2024-04-08");
        assert_eq!(noon.utc, "2024-04-08T12:00:00Z");
        assert!((noon.julian_day - 2_460_409.0).abs() < 1e-9);

        let utc = moment("2024-04-08T18:00:00Z");
        assert_eq!(utc.utc, "2024-04-08T18:00:00Z");

        let offset = moment("2024-04-08T20:00:00+02:00");
        assert_eq!(offset.utc, "2024-04-08T18:00:00Z");
        assert!((offset.julian_day - utc.julian_day).abs() < 1e-9);

        let space = moment("2024-04-08 06:30");
        assert_eq!(space.utc, "2024-04-08T06:30:00Z");

        let negative = moment("2024-04-08T10:00-05:00");
        assert_eq!(negative.utc, "2024-04-08T15:00:00Z");
    }

    #[test]
    fn rejects_invalid_dates_and_times() {
        for bad in [
            "",
            "not-a-date",
            "2024-13-01",
            "2024-02-30",
            "2023-02-29",
            "2024-00-10",
            "2024-04-08T25:00:00Z",
            "2024-04-08T12:60:00Z",
            "2024-04-08T12:00:00+99:00",
            "2024-04-08T12",
            "24-04-08",
        ] {
            assert!(parse_moment_text(bad).is_err(), "expected '{bad}' to fail");
        }
        // Leap day is valid.
        assert_eq!(moment("2024-02-29").utc, "2024-02-29T12:00:00Z");
    }

    #[test]
    fn zodiac_positions_map_correctly() {
        let aries = zodiac_position(0.0);
        assert_eq!(aries.sign, "Aries");
        assert_eq!(aries.degree, 0.0);
        assert_eq!(aries.element, "Fire");
        assert_eq!(aries.modality, "Cardinal");

        let capricorn = zodiac_position(280.37);
        assert_eq!(capricorn.sign, "Capricorn");
        assert!((capricorn.degree - 10.37).abs() < 1e-9);
        assert_eq!(capricorn.element, "Earth");
        assert_eq!(capricorn.modality, "Cardinal");

        assert_eq!(zodiac_position(359.9).sign, "Pisces");
        assert_eq!(zodiac_position(-0.1).sign, "Pisces");
        assert_eq!(zodiac_position(720.0).sign, "Aries");
    }

    #[test]
    fn sun_longitude_matches_known_ephemeris() {
        // J2000.0: Sun at ~280.37° (10.4° Capricorn).
        let j2000 = sun_longitude(2_451_545.0);
        assert!((j2000 - 280.37).abs() < 0.2, "J2000 sun = {j2000}");

        // 2024 March equinox (2024-03-20 03:06 UTC): Sun at 0° Aries.
        let equinox = sun_longitude(moment("2024-03-20T03:06:00Z").julian_day);
        let diff = (equinox - 0.0).abs().min((equinox - 360.0).abs());
        assert!(diff < 0.2, "equinox sun = {equinox}");

        // 2024 June solstice (2024-06-20 20:51 UTC): Sun at 90° Cancer.
        let solstice = sun_longitude(moment("2024-06-20T20:51:00Z").julian_day);
        assert!((solstice - 90.0).abs() < 0.2, "solstice sun = {solstice}");

        // 2024-04-08 18:00 UTC: Sun at ~19.2° Aries.
        let april = zodiac_position(sun_longitude(moment("2024-04-08T18:00:00Z").julian_day));
        assert_eq!(april.sign, "Aries");
        assert!((april.degree - 19.2).abs() < 0.3, "april sun = {april:?}");
    }

    #[test]
    fn moon_phase_matches_new_and_full_moons() {
        // New moon 2024-04-08 18:21 UTC.
        let new_moon = moon_phase(moment("2024-04-08T18:21:00Z").julian_day);
        assert_eq!(new_moon.name, "New Moon");
        assert!(
            new_moon.illumination < 0.01,
            "illumination {}",
            new_moon.illumination
        );
        let elong = new_moon.elongation;
        assert!(elong < 3.0 || elong > 357.0, "elongation {elong}");

        // Full moon 2024-03-25 07:00 UTC.
        let full_moon = moon_phase(moment("2024-03-25T07:00:00Z").julian_day);
        assert_eq!(full_moon.name, "Full Moon");
        assert!(
            full_moon.illumination > 0.99,
            "illumination {}",
            full_moon.illumination
        );
        assert!(!full_moon.waxing);

        // First quarter 2024-04-15 19:13 UTC.
        let first_quarter = moon_phase(moment("2024-04-15T19:13:00Z").julian_day);
        assert_eq!(first_quarter.name, "First Quarter");
        assert!(first_quarter.waxing);
        assert!((first_quarter.illumination - 0.5).abs() < 0.05);

        // On the new moon the Moon is in the same sign as the Sun (Aries).
        let (moon_lon, _) = moon_position(moment("2024-04-08T18:21:00Z").julian_day);
        assert_eq!(zodiac_position(moon_lon).sign, "Aries");
    }

    #[test]
    fn planets_are_in_expected_2024_signs() {
        let jd = moment("2024-04-08T18:00:00Z").julian_day;
        let planets = planet_positions(jd);
        assert_eq!(planets.len(), 7);
        let get = |name: &str| {
            planets
                .iter()
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        // Jupiter was in Taurus (~21°), Saturn and Mars in Pisces.
        assert_eq!(zodiac_position(get("Jupiter").longitude).sign, "Taurus");
        assert_eq!(zodiac_position(get("Saturn").longitude).sign, "Pisces");
        assert_eq!(zodiac_position(get("Mars").longitude).sign, "Pisces");
        // Longitudes are normalized and roughly where ephemerides put them.
        let jupiter = normalize(get("Jupiter").longitude - 51.0);
        let jupiter = jupiter.min(360.0 - jupiter);
        assert!(
            jupiter < 4.0,
            "Jupiter longitude {}",
            get("Jupiter").longitude
        );
        let saturn = normalize(get("Saturn").longitude - 344.5);
        let saturn = saturn.min(360.0 - saturn);
        assert!(saturn < 4.0, "Saturn longitude {}", get("Saturn").longitude);
        for planet in &planets {
            assert!((0.0..360.0).contains(&planet.longitude));
        }
    }
}
