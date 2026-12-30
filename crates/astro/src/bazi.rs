//! BaZi (Four Pillars of Destiny) calculations.
//!
//! Implements the sexagenary year/month/day/hour pillars using the 12 Chinese
//! solar-term boundaries (jie), hidden stems, Ten Gods, Na Yin, five-element
//! balance and optional 10-year luck pillars. Month boundaries use the Sun's
//! apparent longitude, so they stay aligned with Li Chun and the other jie.

use crate::engine::{
    BirthMoment, civil_datetime_from_jd, find_solar_term, normalize, round2, sun_longitude,
};
use serde_json::{Value, json};

const STEMS: [&str; 10] = ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"];
const STEM_PINYIN: [&str; 10] = [
    "Jia", "Yi", "Bing", "Ding", "Wu", "Ji", "Geng", "Xin", "Ren", "Gui",
];
const BRANCHES: [&str; 12] = [
    "子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥",
];
const BRANCH_PINYIN: [&str; 12] = [
    "Zi", "Chou", "Yin", "Mao", "Chen", "Si", "Wu", "Wei", "Shen", "You", "Xu", "Hai",
];
const ANIMALS: [&str; 12] = [
    "Rat", "Ox", "Tiger", "Rabbit", "Dragon", "Snake", "Horse", "Goat", "Monkey", "Rooster", "Dog",
    "Pig",
];
const ELEMENTS: [&str; 5] = ["Wood", "Fire", "Earth", "Metal", "Water"];
/// Hidden stems (principal, middle, residual qi) for each Earthly Branch.
const HIDDEN_STEMS: [&[usize]; 12] = [
    &[9],
    &[5, 9, 7],
    &[0, 2, 4],
    &[1],
    &[4, 1, 9],
    &[2, 6, 4],
    &[3, 5],
    &[5, 3, 1],
    &[6, 8, 4],
    &[7],
    &[4, 7, 3],
    &[8, 0],
];
/// 30 Na Yin pairs covering the 60-day cycle.
const NA_YIN: [&str; 30] = [
    "海中金 Sea Gold",
    "炉中火 Furnace Fire",
    "大林木 Great Forest Wood",
    "路旁土 Roadside Earth",
    "剑锋金 Sword Edge Metal",
    "山头火 Mountain Top Fire",
    "涧下水 Stream Water",
    "城头土 City Wall Earth",
    "白蜡金 White Wax Metal",
    "杨柳木 Willow Wood",
    "泉中水 Spring Water",
    "屋上土 Roof Earth",
    "霹雳火 Thunderbolt Fire",
    "松柏木 Pine Wood",
    "长流水 Long Flowing Water",
    "沙中金 Sand Metal",
    "山下火 Foot of Mountain Fire",
    "平地木 Plain Wood",
    "壁上土 Wall Earth",
    "金箔金 Gold Foil Metal",
    "覆灯火 Lamp Fire",
    "天河水 Heavenly River Water",
    "大驿土 Highway Earth",
    "钗钏金 Hairpin Metal",
    "桑柘木 Mulberry Wood",
    "大溪水 Great Stream Water",
    "沙中土 Sand Earth",
    "天上火 Heavenly Fire",
    "石榴木 Pomegranate Wood",
    "大海水 Sea Water",
];

fn stem_element(stem: usize) -> usize {
    stem / 2
}

fn stem_yang(stem: usize) -> bool {
    stem.is_multiple_of(2)
}

fn branch_element(branch: usize) -> usize {
    [4, 2, 0, 0, 2, 1, 1, 2, 3, 3, 2, 4][branch]
}

fn ten_god(day_stem: usize, target_stem: usize) -> &'static str {
    let d = stem_element(day_stem);
    let t = stem_element(target_stem);
    let same_polarity = stem_yang(day_stem) == stem_yang(target_stem);
    if t == d {
        if same_polarity {
            "Friend (比肩)"
        } else {
            "Rob Wealth (劫财)"
        }
    } else if t == (d + 1) % 5 {
        if same_polarity {
            "Eating God (食神)"
        } else {
            "Hurting Officer (伤官)"
        }
    } else if t == (d + 2) % 5 {
        if same_polarity {
            "Indirect Wealth (偏财)"
        } else {
            "Direct Wealth (正财)"
        }
    } else if t == (d + 3) % 5 {
        if same_polarity {
            "Seven Killings (七杀)"
        } else {
            "Direct Officer (正官)"
        }
    } else if same_polarity {
        "Indirect Resource (偏印)"
    } else {
        "Direct Resource (正印)"
    }
}

fn sexagenary_index(stem: usize, branch: usize) -> usize {
    (0..60)
        .find(|i| i % 10 == stem && i % 12 == branch)
        .unwrap_or(0)
}

fn hidden_stems_value(branch: usize, day_stem: Option<usize>) -> (Vec<Value>, Vec<(usize, f64)>) {
    let stems = HIDDEN_STEMS[branch];
    let weights: &[f64] = match stems.len() {
        1 => &[1.0],
        2 => &[0.7, 0.3],
        _ => &[0.6, 0.3, 0.1],
    };
    let mut values = Vec::new();
    let mut weighted = Vec::new();
    for (index, &stem) in stems.iter().enumerate() {
        let weight = weights.get(index).copied().unwrap_or(0.1);
        weighted.push((stem, weight));
        let mut object = json!({
            "stem": STEMS[stem],
            "pinyin": STEM_PINYIN[stem],
            "element": ELEMENTS[stem_element(stem)],
            "yin_yang": if stem_yang(stem) { "Yang" } else { "Yin" },
            "weight": weight,
        });
        if let Some(day) = day_stem {
            object["ten_god"] = Value::String(ten_god(day, stem).to_string());
        }
        values.push(object);
    }
    (values, weighted)
}

fn pillar_value(stem: usize, branch: usize, day_stem: Option<usize>, is_day: bool) -> Value {
    let cycle = sexagenary_index(stem, branch);
    let (hidden, _) = hidden_stems_value(branch, day_stem);
    let ten_god_value = match day_stem {
        Some(_) if is_day => "Day Master (日主)".to_string(),
        Some(day) => ten_god(day, stem).to_string(),
        None => "Day Master (日主)".to_string(),
    };
    json!({
        "stem": STEMS[stem],
        "stem_pinyin": STEM_PINYIN[stem],
        "stem_element": ELEMENTS[stem_element(stem)],
        "stem_yin_yang": if stem_yang(stem) { "Yang" } else { "Yin" },
        "branch": BRANCHES[branch],
        "branch_pinyin": BRANCH_PINYIN[branch],
        "branch_element": ELEMENTS[branch_element(branch)],
        "animal": ANIMALS[branch],
        "hidden_stems": hidden,
        "ten_god": ten_god_value,
        "na_yin": NA_YIN[cycle / 2],
        "cycle_index": cycle,
    })
}

fn parse_gender(input: &Value) -> Option<&'static str> {
    let raw = input
        .get("gender")
        .or_else(|| input.get("sex"))
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_ascii_lowercase);
    match raw.as_deref() {
        Some("male" | "m" | "man" | "ชาย") => Some("male"),
        Some("female" | "f" | "woman" | "หญิง") => Some("female"),
        _ => None,
    }
}

/// Compute a complete BaZi chart.
pub fn compute(
    moment: &BirthMoment,
    input: &Value,
    longitude: Option<f64>,
) -> Result<Value, String> {
    let solar_time = input
        .get("solar_time")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let day_boundary = match input
        .get("day_boundary")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("midnight") => "midnight",
        Some("zi" | "23" | "23:00") | None => "zi",
        Some(other) => {
            return Err(format!(
                "invalid day_boundary '{other}': expected 'zi' (23:00) or 'midnight'"
            ));
        }
    };

    let mut local_jd = moment.local_julian_day;
    let mut correction_minutes = 0.0;
    if solar_time {
        let longitude = longitude.ok_or_else(|| {
            "solar_time=true requires 'longitude' (east positive degrees)".to_string()
        })?;
        let standard_meridian = moment.offset_minutes / 4.0;
        correction_minutes = 4.0 * (longitude - standard_meridian);
        local_jd += correction_minutes / 1440.0;
    }
    let (local_year, local_month, local_day, hour, minute, second) =
        civil_datetime_from_jd(local_jd);
    let local_hours = hour as f64 + minute as f64 / 60.0 + second as f64 / 3600.0;

    // Year pillar: the solar year begins at Li Chun (Sun at 315°).
    let lichun = find_solar_term(local_year, 315.0);
    let solar_year = if moment.julian_day < lichun {
        local_year - 1
    } else {
        local_year
    };
    let year_cycle = (solar_year - 1984).rem_euclid(60) as usize;
    let year_stem = year_cycle % 10;
    let year_branch = year_cycle % 12;

    // Month pillar from the 12 jie boundaries (Li Chun = Yin month).
    let targets = [
        315.0, 345.0, 15.0, 45.0, 75.0, 105.0, 135.0, 165.0, 195.0, 225.0, 255.0, 285.0,
    ];
    let mut boundaries = Vec::with_capacity(13);
    for &target in &targets {
        boundaries.push(find_solar_term(solar_year, target));
    }
    boundaries.push(find_solar_term(solar_year + 1, 315.0));
    let month_order = (0..12)
        .find(|&index| {
            moment.julian_day >= boundaries[index] && moment.julian_day < boundaries[index + 1]
        })
        .unwrap_or(0);
    let month_branch = (2 + month_order) % 12;
    let month_stem = ((year_stem % 5) * 2 + 2 + month_order) % 10;

    // Day pillar: continuous 60-day count anchored at 2000-01-01 = 戊午.
    let mut jdn = (local_jd + 0.5).floor() as i64;
    if day_boundary == "zi" && local_hours >= 23.0 {
        jdn += 1;
    }
    let day_cycle = (jdn + 49).rem_euclid(60) as usize;
    let day_stem = day_cycle % 10;
    let day_branch = day_cycle % 12;

    // Hour pillar: two-hour Earthly Branch periods, Zi starting at 23:00.
    let hour_branch = (((local_hours + 1.0) / 2.0).floor() as usize) % 12;
    let hour_stem = (day_stem * 2 + hour_branch) % 10;

    // Five-element balance from stems and hidden stems of branches.
    let mut scores = [0.0_f64; 5];
    for &stem in &[year_stem, month_stem, hour_stem] {
        scores[stem_element(stem)] += 1.0;
    }
    let day_element = stem_element(day_stem);
    scores[day_element] += 1.0;
    for &branch in &[year_branch, month_branch, day_branch, hour_branch] {
        let (_, weighted) = hidden_stems_value(branch, None);
        for (stem, weight) in weighted {
            scores[stem_element(stem)] += weight;
        }
    }
    let total: f64 = scores.iter().sum();
    let resource_element = (day_element + 4) % 5;
    let support = scores[day_element] + scores[resource_element];
    let support_ratio = if total > 0.0 { support / total } else { 0.0 };
    let strength = if support_ratio >= 0.5 {
        "strong"
    } else {
        "weak"
    };
    let favorable_elements: Vec<&str> = if strength == "strong" {
        vec![
            ELEMENTS[(day_element + 1) % 5],
            ELEMENTS[(day_element + 2) % 5],
            ELEMENTS[(day_element + 3) % 5],
        ]
    } else {
        vec![ELEMENTS[resource_element], ELEMENTS[day_element]]
    };

    let year_value = pillar_value(year_stem, year_branch, Some(day_stem), false);
    let month_value = pillar_value(month_stem, month_branch, Some(day_stem), false);
    let day_value = pillar_value(day_stem, day_branch, Some(day_stem), true);
    let hour_value = pillar_value(hour_stem, hour_branch, Some(day_stem), false);

    // Optional 10-year luck pillars (da yun).
    let mut luck_pillars = Value::Null;
    if let Some(gender) = parse_gender(input) {
        let yang_year = stem_yang(year_stem);
        let forward = (gender == "male" && yang_year) || (gender == "female" && !yang_year);
        let next_boundary = if forward {
            boundaries
                .iter()
                .copied()
                .filter(|&jd| jd > moment.julian_day)
                .fold(f64::INFINITY, f64::min)
        } else {
            boundaries
                .iter()
                .copied()
                .filter(|&jd| jd < moment.julian_day)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        // Extend the search into adjacent years if the birth is near a boundary.
        let boundary = if next_boundary.is_finite() {
            next_boundary
        } else if forward {
            find_solar_term(solar_year + 1, 315.0)
        } else {
            find_solar_term(solar_year - 1, 285.0)
        };
        let days_diff = (boundary - moment.julian_day).abs();
        let mut start_age_years = days_diff / 3.0;
        let mut start_age_months = ((days_diff / 3.0 % 1.0) * 12.0).round() as u32;
        if start_age_months >= 12 {
            start_age_years += 1.0;
            start_age_months = 0;
        }
        let month_cycle = sexagenary_index(month_stem, month_branch);
        let step: isize = if forward { 1 } else { -1 };
        let mut periods = Vec::new();
        for index in 0..8 {
            let cycle =
                (month_cycle as isize + step * (index as isize + 1)).rem_euclid(60) as usize;
            let stem = cycle % 10;
            let branch = cycle % 12;
            let age_start = start_age_years + (index as f64) * 10.0;
            periods.push(json!({
                "index": index + 1,
                "start_age": round2(age_start),
                "end_age": round2(age_start + 10.0),
                "pillar": pillar_value(stem, branch, Some(day_stem), false),
            }));
        }
        luck_pillars = json!({
            "direction": if forward { "forward" } else { "backward" },
            "gender": gender,
            "year_stem_yin_yang": if yang_year { "Yang" } else { "Yin" },
            "start_age_years": round2(start_age_years),
            "start_age_months": start_age_months,
            "periods": periods,
        });
    }

    Ok(json!({
        "system": "bazi",
        "utc": moment.utc,
        "local": {
            "year": local_year,
            "month": local_month,
            "day": local_day,
            "hour": hour,
            "minute": minute,
            "second": second,
            "offset_minutes": moment.offset_minutes,
            "solar_time_applied": solar_time,
            "solar_time_correction_minutes": round2(correction_minutes),
        },
        "day_boundary": day_boundary,
        "solar_year": solar_year,
        "lichun_utc": crate::engine::utc_from_jd(lichun),
        "month_start_utc": crate::engine::utc_from_jd(boundaries[month_order]),
        "pillars": {
            "year": year_value,
            "month": month_value,
            "day": day_value,
            "hour": hour_value,
        },
        "day_master": {
            "stem": STEMS[day_stem],
            "pinyin": STEM_PINYIN[day_stem],
            "element": ELEMENTS[day_element],
            "yin_yang": if stem_yang(day_stem) { "Yang" } else { "Yin" },
            "strength": strength,
            "support_ratio": round2(support_ratio),
            "favorable_elements": favorable_elements,
        },
        "five_elements": {
            "Wood": round2(scores[0]),
            "Fire": round2(scores[1]),
            "Earth": round2(scores[2]),
            "Metal": round2(scores[3]),
            "Water": round2(scores[4]),
            "total": round2(total),
            "dominant": ELEMENTS[(0..5).max_by(|&a, &b| scores[a].partial_cmp(&scores[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0)],
            "weakest": ELEMENTS[(0..5).min_by(|&a, &b| scores[a].partial_cmp(&scores[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0)],
        },
        "luck_pillars": luck_pillars,
    }))
}

/// Keep helper exported for tests of solar-term month mapping.
pub fn sun_longitude_at(jd: f64) -> f64 {
    normalize(sun_longitude(jd))
}
