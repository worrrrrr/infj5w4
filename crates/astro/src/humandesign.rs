//! Human Design bodygraph calculations.
//!
//! Computes Personality (birth) and Design (Sun 88° of solar arc earlier)
//! activations for the 13 HD bodies, maps longitudes onto the 64 gates with
//! line/color/tone/base, finds complete channels and defined centers, then
//! derives type, strategy, authority, profile, definition, incarnation cross
//! and the not-self theme.

use crate::engine::{
    BirthMoment, all_body_positions, angle_diff, normalize, round2, sun_longitude, utc_from_jd,
};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet, VecDeque};

const GATE_WHEEL: [u8; 64] = [
    41, 19, 13, 49, 30, 55, 37, 63, 22, 36, 25, 17, 21, 51, 42, 3, 27, 24, 2, 23, 8, 20, 16, 35,
    45, 12, 15, 52, 39, 53, 62, 56, 31, 33, 7, 4, 29, 59, 40, 64, 47, 6, 46, 18, 48, 57, 32, 50,
    28, 44, 1, 43, 14, 34, 9, 5, 26, 11, 10, 58, 38, 54, 61, 60,
];
const GATE_START_DEG: f64 = 302.0; // 2° Aquarius = start of Gate 41
const GATE_SPAN: f64 = 360.0 / 64.0;

const CENTERS: [&str; 9] = [
    "Head",
    "Ajna",
    "Throat",
    "G Center",
    "Heart",
    "Sacral",
    "Solar Plexus",
    "Spleen",
    "Root",
];

fn center_index(name: &str) -> usize {
    CENTERS.iter().position(|&c| c == name).unwrap_or(0)
}

fn center_of_gate(gate: u8) -> &'static str {
    match gate {
        64 | 61 | 63 => "Head",
        47 | 24 | 4 | 17 | 43 | 11 => "Ajna",
        62 | 23 | 56 | 35 | 12 | 45 | 33 | 8 | 31 | 20 | 16 => "Throat",
        7 | 1 | 13 | 10 | 25 | 15 | 46 | 2 => "G Center",
        21 | 40 | 26 | 51 => "Heart",
        5 | 14 | 29 | 59 | 9 | 3 | 42 | 27 | 34 => "Sacral",
        6 | 37 | 22 | 36 | 30 | 55 | 49 => "Solar Plexus",
        48 | 57 | 44 | 50 | 32 | 28 | 18 => "Spleen",
        53 | 60 | 52 | 54 | 38 | 58 | 19 | 39 | 41 => "Root",
        _ => "Unknown",
    }
}

/// The 36 Human Design channels: (gate A, gate B, name).
const CHANNELS: [(u8, u8, &str); 36] = [
    (1, 8, "Inspiration"),
    (2, 14, "The Beat"),
    (3, 60, "Mutation"),
    (4, 63, "Logic"),
    (5, 15, "Rhythm"),
    (6, 59, "Intimacy"),
    (7, 31, "The Alpha"),
    (9, 52, "Concentration"),
    (10, 20, "Awakening"),
    (10, 34, "Exploration"),
    (10, 57, "Perfected Form"),
    (11, 56, "Curiosity"),
    (12, 22, "Openness"),
    (13, 33, "The Prodigal"),
    (16, 48, "The Wave"),
    (17, 62, "Acceptance"),
    (18, 58, "Judgment"),
    (19, 49, "Synthesis"),
    (20, 34, "Charisma"),
    (20, 57, "The Brainwave"),
    (21, 45, "Money"),
    (23, 43, "Structuring"),
    (24, 61, "Awareness"),
    (25, 51, "Initiation"),
    (26, 44, "Surrender"),
    (27, 50, "Preservation"),
    (28, 38, "Struggle"),
    (29, 46, "Discovery"),
    (30, 41, "Recognition"),
    (32, 54, "Transformation"),
    (34, 57, "Power"),
    (35, 36, "Transitoriness"),
    (37, 40, "Community"),
    (39, 55, "Emoting"),
    (42, 53, "Maturation"),
    (47, 64, "Abstraction"),
];

/// A gate activation with line, color, tone and base.
#[derive(Debug, Clone, PartialEq)]
pub struct GateActivation {
    pub gate: u8,
    pub line: u8,
    pub color: u8,
    pub tone: u8,
    pub base: u8,
}

/// Map a tropical longitude onto the Human Design gate wheel.
pub fn gate_at(longitude: f64) -> GateActivation {
    let offset = normalize(longitude - GATE_START_DEG);
    let gate_idx = ((offset / GATE_SPAN).floor() as usize).min(63);
    let within = offset - gate_idx as f64 * GATE_SPAN;
    let line_size = GATE_SPAN / 6.0;
    let line_idx = ((within / line_size).floor() as usize).min(5);
    let within_line = within - line_idx as f64 * line_size;
    let color_size = line_size / 6.0;
    let color_idx = ((within_line / color_size).floor() as usize).min(5);
    let within_color = within_line - color_idx as f64 * color_size;
    let tone_size = color_size / 6.0;
    let tone_idx = ((within_color / tone_size).floor() as usize).min(5);
    let within_tone = within_color - tone_idx as f64 * tone_size;
    let base_size = tone_size / 5.0;
    let base_idx = ((within_tone / base_size).floor() as usize).min(4);
    GateActivation {
        gate: GATE_WHEEL[gate_idx],
        line: line_idx as u8 + 1,
        color: color_idx as u8 + 1,
        tone: tone_idx as u8 + 1,
        base: base_idx as u8 + 1,
    }
}

fn activation(name: &str, longitude: f64) -> (Value, GateActivation) {
    let act = gate_at(longitude);
    let value = json!({
        "body": name,
        "longitude": round2(longitude),
        "gate": act.gate,
        "line": act.line,
        "color": act.color,
        "tone": act.tone,
        "base": act.base,
        "gate_line": format!("{}.{}", act.gate, act.line),
        "center": center_of_gate(act.gate),
    });
    (value, act)
}

fn body_longitudes(jd: f64) -> Vec<(&'static str, f64)> {
    let bodies = all_body_positions(jd);
    let lon = |name: &str| {
        bodies
            .iter()
            .find(|body| body.name == name)
            .map(|body| body.longitude)
            .unwrap_or(0.0)
    };
    let sun = normalize(sun_longitude(jd));
    vec![
        ("Sun", sun),
        ("Earth", normalize(sun + 180.0)),
        ("Moon", lon("Moon")),
        ("North Node", lon("North Node")),
        ("South Node", lon("South Node")),
        ("Mercury", lon("Mercury")),
        ("Venus", lon("Venus")),
        ("Mars", lon("Mars")),
        ("Jupiter", lon("Jupiter")),
        ("Saturn", lon("Saturn")),
        ("Uranus", lon("Uranus")),
        ("Neptune", lon("Neptune")),
        ("Pluto", lon("Pluto")),
    ]
}

/// Julian Day when the Sun was 88° of solar arc before `birth_jd`.
pub fn design_time_jd(birth_jd: f64) -> f64 {
    let target = normalize(sun_longitude(birth_jd) - 88.0);
    let mut jd = birth_jd - 88.0;
    for _ in 0..30 {
        let diff = angle_diff(sun_longitude(jd), target);
        jd -= diff / 0.9856;
        if diff.abs() < 1e-8 {
            break;
        }
    }
    jd
}

fn compute_activations(jd: f64) -> (Vec<Value>, Vec<GateActivation>) {
    let mut values = Vec::new();
    let mut acts = Vec::new();
    for (name, longitude) in body_longitudes(jd) {
        let (value, act) = activation(name, longitude);
        values.push(value);
        acts.push(act);
    }
    (values, acts)
}

fn activation_named<'a>(activations: &'a [Value], body: &str) -> &'a Value {
    activations
        .iter()
        .find(|value| value["body"] == body)
        .expect("body activation present")
}

fn type_details(hd_type: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match hd_type {
        "Manifestor" => ("To inform", "Peace", "Anger", "Closed and repelling"),
        "Projector" => (
            "To wait for the invitation",
            "Success",
            "Bitterness",
            "Focused and absorbing",
        ),
        "Reflector" => (
            "To wait a lunar cycle",
            "Surprise",
            "Disappointment",
            "Resistant and sampling",
        ),
        "Manifesting Generator" => (
            "To respond, then inform",
            "Satisfaction",
            "Frustration",
            "Open and enveloping",
        ),
        _ => (
            "To respond",
            "Satisfaction",
            "Frustration",
            "Open and enveloping",
        ),
    }
}

/// Compute a detailed Human Design bodygraph.
pub fn compute(moment: &BirthMoment, latitude: f64, longitude: f64) -> Result<Value, String> {
    let birth_jd = moment.julian_day;
    let design_jd = design_time_jd(birth_jd);

    let (personality, personality_acts) = compute_activations(birth_jd);
    let (design, design_acts) = compute_activations(design_jd);

    let mut active_gates: BTreeSet<u8> = BTreeSet::new();
    for act in personality_acts.iter().chain(design_acts.iter()) {
        active_gates.insert(act.gate);
    }
    let gate_set: HashSet<u8> = active_gates.iter().copied().collect();

    let mut channels = Vec::new();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); CENTERS.len()];
    let mut defined = [false; CENTERS.len()];
    let mut connected_gates: HashSet<u8> = HashSet::new();
    for &(a, b, name) in &CHANNELS {
        if gate_set.contains(&a) && gate_set.contains(&b) {
            let center_a = center_of_gate(a);
            let center_b = center_of_gate(b);
            let ia = center_index(center_a);
            let ib = center_index(center_b);
            defined[ia] = true;
            defined[ib] = true;
            adjacency[ia].push(ib);
            adjacency[ib].push(ia);
            connected_gates.insert(a);
            connected_gates.insert(b);
            channels.push(json!({
                "gates": [a, b],
                "name": name,
                "centers": [center_a, center_b],
            }));
        }
    }

    let hanging_gates: Vec<u8> = active_gates
        .iter()
        .copied()
        .filter(|gate| !connected_gates.contains(gate))
        .collect();

    // Motor-to-throat connectivity over complete channels.
    let throat = center_index("Throat");
    let motors = [
        center_index("Heart"),
        center_index("Solar Plexus"),
        center_index("Root"),
    ];
    let mut visited = [false; CENTERS.len()];
    let mut queue = VecDeque::new();
    visited[throat] = true;
    queue.push_back(throat);
    while let Some(current) = queue.pop_front() {
        for &next in &adjacency[current] {
            if !visited[next] {
                visited[next] = true;
                queue.push_back(next);
            }
        }
    }
    let motor_to_throat = motors.iter().any(|&m| visited[m]);

    let sacral_defined = defined[center_index("Sacral")];
    let some_defined = defined.iter().any(|&d| d);
    let hd_type = if !some_defined {
        "Reflector"
    } else if sacral_defined {
        if motor_to_throat {
            "Manifesting Generator"
        } else {
            "Generator"
        }
    } else if motor_to_throat {
        "Manifestor"
    } else {
        "Projector"
    };

    let authority = if hd_type == "Reflector" {
        "Lunar (Reflector)"
    } else if defined[center_index("Solar Plexus")] {
        "Emotional (Solar Plexus)"
    } else if sacral_defined {
        "Sacral"
    } else if defined[center_index("Spleen")] {
        "Splenic"
    } else if defined[center_index("Heart")] {
        "Ego (Heart)"
    } else if defined[center_index("G Center")] {
        "Self-Projected (G Center)"
    } else {
        "Mental / Environmental (Projector)"
    };

    // Definition: number of connected components of defined centers.
    let mut component_seen = [false; CENTERS.len()];
    let mut components = 0usize;
    for start in 0..CENTERS.len() {
        if !defined[start] || component_seen[start] {
            continue;
        }
        components += 1;
        let mut queue = VecDeque::new();
        component_seen[start] = true;
        queue.push_back(start);
        while let Some(current) = queue.pop_front() {
            for &next in &adjacency[current] {
                if defined[next] && !component_seen[next] {
                    component_seen[next] = true;
                    queue.push_back(next);
                }
            }
        }
    }
    let definition = match components {
        0 => "No Definition",
        1 => "Single Definition",
        2 => "Split Definition",
        3 => "Triple Split Definition",
        4 => "Quadruple Split Definition",
        _ => "Complex Definition",
    };

    let p_sun = activation_named(&personality, "Sun");
    let d_sun = activation_named(&design, "Sun");
    let profile = format!(
        "{}/{}",
        p_sun["line"].as_u64().unwrap_or(0),
        d_sun["line"].as_u64().unwrap_or(0)
    );

    let p_earth = activation_named(&personality, "Earth");
    let d_earth = activation_named(&design, "Earth");
    let incarnation_cross = json!({
        "personality_sun": p_sun["gate_line"],
        "personality_earth": p_earth["gate_line"],
        "design_sun": d_sun["gate_line"],
        "design_earth": d_earth["gate_line"],
        "label": format!(
            "{}/{} | {}/{}",
            p_sun["gate"], p_earth["gate"], d_sun["gate"], d_earth["gate"]
        ),
    });

    let (strategy, signature, not_self, aura) = type_details(hd_type);

    let centers: Vec<Value> = CENTERS
        .iter()
        .enumerate()
        .map(|(index, &name)| {
            let active_here: Vec<u8> = active_gates
                .iter()
                .copied()
                .filter(|&gate| center_of_gate(gate) == name)
                .collect();
            json!({
                "center": name,
                "index": index,
                "defined": defined[index],
                "active_gates": active_here,
            })
        })
        .collect();

    Ok(json!({
        "system": "humandesign",
        "birth_utc": moment.utc,
        "design_utc": utc_from_jd(design_jd),
        "design_sun_arc_degrees": 88.0,
        "location": {
            "latitude": latitude,
            "longitude": longitude,
        },
        "type": hd_type,
        "strategy": strategy,
        "authority": authority,
        "profile": profile,
        "definition": definition,
        "signature": signature,
        "not_self_theme": not_self,
        "aura": aura,
        "incarnation_cross": incarnation_cross,
        "centers": centers,
        "channels": channels,
        "active_gates": active_gates.into_iter().collect::<Vec<u8>>(),
        "hanging_gates": hanging_gates,
        "personality": personality,
        "design": design,
        "notes": {
            "zodiac": "tropical",
            "gate_wheel_start": "Gate 41 at 2°00' Aquarius (302°)",
            "node_type": "mean lunar node",
            "design_definition": "Sun 88° of solar arc before birth",
        },
    }))
}
