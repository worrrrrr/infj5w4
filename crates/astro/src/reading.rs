//! Combined detailed fortune-telling reading across four systems:
//! Western tropical astrology, Vedic/Jyotish, BaZi and Human Design.
//!
//! Returns the full structured charts plus Thai human-readable interpretation
//! sections so the CLI, web UI and desktop app can present a complete reading
//! without implementing interpretation logic in each frontend.

use crate::engine::{BirthMoment, round2};
use crate::{bazi, humandesign, vedic, western};
use serde_json::{Value, json};

fn thai_sign(sign: &str) -> &'static str {
    match sign {
        "Aries" => "เมษ",
        "Taurus" => "พฤษภ",
        "Gemini" => "เมถุน",
        "Cancer" => "กรกฎ",
        "Leo" => "สิงห์",
        "Virgo" => "กันย์",
        "Libra" => "ตุล",
        "Scorpio" => "พิจิก",
        "Sagittarius" => "ธนู",
        "Capricorn" => "มังกร",
        "Aquarius" => "กุมภ์",
        "Pisces" => "มีน",
        _ => "ไม่ทราบ",
    }
}

fn thai_rashi(rashi: &str) -> &'static str {
    match rashi {
        "Mesha" => "เมษ (Mesha)",
        "Vrishabha" => "พฤษภ (Vrishabha)",
        "Mithuna" => "เมถุน (Mithuna)",
        "Karka" => "กรกฎ (Karka)",
        "Simha" => "สิงห์ (Simha)",
        "Kanya" => "กันย์ (Kanya)",
        "Tula" => "ตุล (Tula)",
        "Vrishchika" => "พิจิก (Vrishchika)",
        "Dhanu" => "ธนู (Dhanu)",
        "Makara" => "มังกร (Makara)",
        "Kumbha" => "กุมภ์ (Kumbha)",
        "Meena" => "มีน (Meena)",
        _ => "ไม่ทราบ",
    }
}

fn thai_planet(name: &str) -> &'static str {
    match name {
        "Sun" => "อาทิตย์",
        "Moon" => "จันทร์",
        "Mercury" => "พุธ",
        "Venus" => "ศุกร์",
        "Mars" => "อังคาร",
        "Jupiter" => "พฤหัสบดี",
        "Saturn" => "เสาร์",
        "Uranus" => "ยูเรนัส",
        "Neptune" => "เนปจูน",
        "Pluto" => "พลูโต",
        "North Node" | "Rahu" => "ราหู (/node)",
        "South Node" | "Ketu" => "เกตุ (node)",
        "Ascendant" => "ลัคนา",
        "Midheaven" => "เมดิום (MC)",
        "Earth" => "โลก (Earth)",
        _ => "จุดคำนวณ",
    }
}

fn planet_role(name: &str) -> &'static str {
    match name {
        "Sun" => "ตัวตน พลังชีวิต เจตนาหลัก และทิศทางที่อยากเป็น",
        "Moon" => "อารมณ์ ความต้องการภายใน สัญชาตญาณ และความรู้สึกปลอดภัย",
        "Mercury" => "การคิด การสื่อสาร การเรียนรู้ และวิธีจัดการข้อมูล",
        "Venus" => "ความรัก คุณค่า ศิลปะ รสนิยม และสิ่งดึงดูด",
        "Mars" => "แรงขับ การลงมือทำ ความกล้า และวิธีเผชิญการแข่งขัน",
        "Jupiter" => "การเติบโต โชค การขยายโอกาส และความเชื่อ",
        "Saturn" => "วินัย ความรับผิดชอบ บทเรียน และขอบเขตที่ต้องสร้าง",
        "Uranus" => "อิสรภาพ การเปลี่ยนแปลง ความคิดนอกกรอบ และนวัตกรรม",
        "Neptune" => "จินตนาการ จิตวิญญาณ ความฝัน และความละเอียดอ่อน",
        "Pluto" => "พลังลึก การเปลี่ยนผ่าน การควบคุม และการเกิดใหม่",
        "North Node" | "Rahu" => "ทิศทางบทเรียนกรรมที่ต้องเดินไปข้างหน้า",
        "South Node" | "Ketu" => "พรสวรรค์เดิมที่คุ้นเคยและควรปล่อยวางเมื่อถึงเวลา",
        _ => "พลังงานประกอบดวง",
    }
}

fn sign_trait(sign: &str) -> &'static str {
    match sign {
        "Aries" => "กล้าได้กล้าเสีย เริ่มก่อน ตรงไปตรงมา และชอบอิสระ",
        "Taurus" => "มั่นคง เน้นความจริง จับต้องได้ และให้ความสำคัญกับความสบาย",
        "Gemini" => "ช่างคิด ช่างสื่อสาร ปรับตัวไว และอยากรู้หลายเรื่อง",
        "Cancer" => "ใส่ใจความรู้สึก ผูกพันกับบ้าน/ครอบครัว และปกป้องคนของตน",
        "Leo" => "มั่นใจ สร้างสรรค์ ต้องการการยอมรับ และมีภาวะผู้นำ",
        "Virgo" => "ละเอียด วิเคราะห์เก่ง รับผิดชอบ และมุ่งพัฒนาสิ่งให้ใช้งานได้จริง",
        "Libra" => "เน้นความสัมพันธ์ ความยุติธรรม ความสมดุล และการเจรจา",
        "Scorpio" => "ลึกซึ้ง เข้มข้น จับประเด็นเก่ง และกล้าเผชิญความจริง",
        "Sagittarius" => "มองภาพใหญ่ รักอิสระ เรียนรู้ผ่านประสบการณ์ และมองโลกในแง่ดี",
        "Capricorn" => "มีเป้าหมาย รับผิดชอบ อดทน และสร้างผลลัพธ์ระยะยาว",
        "Aquarius" => "คิดต่าง มองอนาคต ให้ความสำคัญกับชุมชนและอิสรภาพทางความคิด",
        "Pisces" => "เห็นอกเห็นใจ จินตนาการสูง เชื่อมโยงจิตวิญญาณและศิลปะ",
        _ => "",
    }
}

fn thai_house(house: u64) -> &'static str {
    match house {
        1 => "เรือนตน (ตัวตน รูปลักษณ์ การเริ่มต้น)",
        2 => "เรือนทรัพย์ (เงิน ความมั่นคง คุณค่า)",
        3 => "เรือนสื่อสาร (การเรียนรู้ พี่น้อง การเดินทางสั้น)",
        4 => "เรือนบ้าน (ครอบครัว รากเหง้า ความปลอดภัยภายใน)",
        5 => "เรือนสร้างสรรค์ (ความรัก งานอดิเรก ลูก บันเทิง)",
        6 => "เรือนสุขภาพ/งานประจำ (วินัย การบริการ นิสัย)",
        7 => "เรือนคู่ (คู่ครอง หุ้นส่วน การเผชิญหน้า)",
        8 => "เรือนร่วมทรัพย์ (การเปลี่ยนแปลง ความลึก วิกฤตและการเกิดใหม่)",
        9 => "เรือนปรัชญา (การศึกษาสูง การเดินทางไกล ความเชื่อ)",
        10 => "เรือนอาชีพ (ชื่อเสียง เป้าหมายทางสังคม ผู้ใหญ่)",
        11 => "เรือนเพื่อน/เครือข่าย (ชุมชน ความฝันระยะยาว ผลตอบแทน)",
        12 => "เรือนจิตใต้สำนึก (การพักผ่อน จิตวิญญาณ สิ่งที่ซ่อนอยู่)",
        _ => "",
    }
}

fn thai_aspect(aspect: &str) -> &'static str {
    match aspect {
        "Conjunction" => "ร่วมทับ (Conjunction)",
        "Opposition" => "ตรงข้าม (Opposition)",
        "Trine" => "ตรีโกณ (Trine)",
        "Square" => "สี่เหลี่ยม (Square)",
        "Sextile" => "เซ็กติล (Sextile)",
        "Quincunx" => "ควินคังก์ (Quincunx)",
        "Semi-sextile" => "กึ่งเซ็กติล",
        "Semi-square" => "กึ่งสี่เหลี่ยม",
        "Sesquiquadrate" => "เซสควิกวอเดรต (Sesquiquadrate)",
        _ => "มุมสัมพันธ์",
    }
}

fn dignity_thai(dignity: &str) -> &'static str {
    match dignity {
        "domicile" => " domicile (ประจำราศี)",
        "exaltation" => " exalted (ยกย่อง)",
        "detriment" => " detriment (เสียเปรียบ)",
        "fall" => " fall (ตกต่ำ)",
        "own_sign" => " own sign (ประจำราศี)",
        "exalted" => " exalted (ยกย่อง)",
        "debilitated" => " debilitated (อ่อนกำลัง)",
        "neutral" | "peregrine" => " neutral",
        _ => "",
    }
}

fn strip_paren(value: &str) -> &str {
    value.split(" (").next().unwrap_or(value)
}

fn build_western(chart: &Value) -> Value {
    let mut details = Vec::new();
    let asc = &chart["ascendant"];
    details.push(format!(
        "ลัคนา (Ascendant): ราศี{} {}° — {} | เจ้าเรือนชะตา: {}",
        thai_sign(asc["sign"].as_str().unwrap_or("")),
        asc["degree"].as_f64().unwrap_or(0.0),
        sign_trait(asc["sign"].as_str().unwrap_or("")),
        thai_planet(chart["chart_ruler"].as_str().unwrap_or(""))
    ));
    let mc = &chart["midheaven"];
    details.push(format!(
        "เมดิウム (MC): ราศี{} {}° — ภาพอาชีพและเป้าหมายที่โลกเห็น",
        thai_sign(mc["sign"].as_str().unwrap_or("")),
        mc["degree"].as_f64().unwrap_or(0.0)
    ));
    if let Some(planets) = chart["planets"].as_array() {
        for planet in planets {
            let name = planet["name"].as_str().unwrap_or("");
            let sign = planet["sign"].as_str().unwrap_or("");
            let degree = planet["degree"].as_f64().unwrap_or(0.0);
            let house = planet["house"].as_u64().unwrap_or(0);
            let retro = planet["retrograde"].as_bool().unwrap_or(false);
            let dignity = planet["dignity"].as_str().unwrap_or("");
            details.push(format!(
                "{}: ราศี{} {}° | {} | {} — {}{}{}{}",
                thai_planet(name),
                thai_sign(sign),
                degree,
                thai_house(house),
                planet_role(name),
                sign_trait(sign),
                if retro {
                    " | ถอยหลัง (retrograde) กำลังทบทวนภายใน"
                } else {
                    ""
                },
                dignity_thai(dignity),
                if matches!(name, "North Node" | "South Node" | "Rahu" | "Ketu") {
                    " | บทเรียนกรรม"
                } else {
                    ""
                }
            ));
        }
    }
    if let Some(aspects) = chart["aspects"].as_array() {
        for aspect in aspects.iter().take(10) {
            let applying = match aspect["applying"].as_bool() {
                Some(true) => "กำลังก่อตัว (applying)",
                Some(false) => "กำลังคลาย (separating)",
                None => "มุมคงที่",
            };
            details.push(format!(
                "มุมสัมพันธ์: {} {} {} — orb {}° ({})",
                thai_planet(aspect["body1"].as_str().unwrap_or("")),
                thai_aspect(aspect["aspect"].as_str().unwrap_or("")),
                thai_planet(aspect["body2"].as_str().unwrap_or("")),
                aspect["orb"].as_f64().unwrap_or(0.0),
                applying
            ));
        }
    }
    let balance = &chart["balance"]["elements"];
    let modalities = &chart["balance"]["modalities"];
    let hemi = &chart["balance"]["hemispheres"];
    details.push(format!(
        "สมดุลธาตุ: ไฟ {} / ดิน {} / ลม {} / น้ำ {} | โหมด: การ์ดินัล {} / ฟิกซ์ {} / มิวเทเบิล {}",
        balance["Fire"],
        balance["Earth"],
        balance["Air"],
        balance["Water"],
        modalities["Cardinal"],
        modalities["Fixed"],
        modalities["Mutable"]
    ));
    details.push(format!(
        "ซีกโลก: ตะวันออก {} / ตะวันตก {} | เหนือขอบฟ้า {} / ใต้ขอบฟ้า {} | ดวงจันทร์: {}",
        hemi["east"],
        hemi["west"],
        hemi["above_horizon"],
        hemi["below_horizon"],
        chart["moon_phase"]["name"].as_str().unwrap_or("")
    ));
    let sun_sign = chart["planets"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "Sun"))
        .map(|p| thai_sign(p["sign"].as_str().unwrap_or("")))
        .unwrap_or("");
    let moon_sign = chart["planets"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "Moon"))
        .map(|p| thai_sign(p["sign"].as_str().unwrap_or("")))
        .unwrap_or("");
    json!({
        "system": "western",
        "title": "Western Astrology (โหราศาสตร์ตะวันตก)",
        "summary": format!(
            "อาทิตย์ราศี{} จันทร์ราศี{} ลัคนาราศี{} — ตัวตนแสดงออกแบบ{} อารมณ์ภายในแบบ{} และแนวทางชีวิตที่เด่นคือ{}",
            sun_sign,
            moon_sign,
            thai_sign(asc["sign"].as_str().unwrap_or("")),
            sign_trait(chart["planets"].as_array().and_then(|p| p.iter().find(|p| p["name"] == "Sun")).and_then(|p| p["sign"].as_str()).unwrap_or("")),
            sign_trait(chart["planets"].as_array().and_then(|p| p.iter().find(|p| p["name"] == "Moon")).and_then(|p| p["sign"].as_str()).unwrap_or("")),
            sign_trait(asc["sign"].as_str().unwrap_or(""))
        ),
        "details": details,
    })
}

fn build_vedic(chart: &Value) -> Value {
    let mut details = Vec::new();
    let asc = &chart["ascendant"];
    details.push(format!(
        "ลัคนาเวท (Lagna): {} องศา {}° นักษัตร {} ปทา {} — {}",
        thai_rashi(asc["rashi"].as_str().unwrap_or("")),
        asc["rashi_degree"].as_f64().unwrap_or(0.0),
        asc["nakshatra"].as_str().unwrap_or(""),
        asc["pada"].as_u64().unwrap_or(0),
        asc["navamsa"].as_str().unwrap_or("")
    ));
    details.push(format!(
        "อายันอัมสะ (Ayanamsa): {} {}°",
        chart["ayanamsa"]["name"].as_str().unwrap_or(""),
        chart["ayanamsa"]["degrees"].as_f64().unwrap_or(0.0)
    ));
    let moon_nak = &chart["moon_nakshatra"];
    details.push(format!(
        "จันทร์อยู่ในนักษัตร {} (เจ้าเรือน {} ปทา {}) — ยอดดวงวิมโชตตรีตอนเกิดเหลือประมาณ {} ปี",
        moon_nak["name"].as_str().unwrap_or(""),
        moon_nak["lord"].as_str().unwrap_or(""),
        moon_nak["pada"].as_u64().unwrap_or(0),
        moon_nak["balance_at_birth_years"].as_f64().unwrap_or(0.0)
    ));
    if let Some(planets) = chart["planets"].as_array() {
        for planet in planets {
            let retro = planet["retrograde"].as_bool().unwrap_or(false);
            details.push(format!(
                "{}: {} {}° | นักษัตร {} ปทา {} | นวางศ์ {} | เรือน {} | {}{}",
                thai_planet(planet["name"].as_str().unwrap_or("")),
                thai_rashi(planet["rashi"].as_str().unwrap_or("")),
                planet["rashi_degree"].as_f64().unwrap_or(0.0),
                planet["nakshatra"].as_str().unwrap_or(""),
                planet["pada"].as_u64().unwrap_or(0),
                planet["navamsa"].as_str().unwrap_or(""),
                planet["house"].as_u64().unwrap_or(0),
                dignity_thai(planet["dignity"].as_str().unwrap_or("")),
                if retro { " | พักร์" } else { "" }
            ));
        }
    }
    if let Some(current) = chart["vimshottari"]["current"].as_object() {
        details.push(format!(
            "วิมโชตตรีปัจจุบัน (ณ {}): มหาทศา {} | อันตรทศา {}",
            current
                .get("as_of_utc")
                .and_then(Value::as_str)
                .unwrap_or(""),
            current
                .get("mahadasha")
                .and_then(Value::as_str)
                .unwrap_or(""),
            current
                .get("antardasha")
                .and_then(|a| a.get("lord"))
                .and_then(Value::as_str)
                .unwrap_or("")
        ));
    }
    if let Some(houses) = chart["houses"].as_array() {
        let line: Vec<String> = houses
            .iter()
            .map(|h| {
                format!(
                    "ภพ {}: {} (เจ้าเรือน {})",
                    h["house"].as_u64().unwrap_or(0),
                    thai_rashi(h["rashi"].as_str().unwrap_or("")),
                    thai_planet(h["sign_lord"].as_str().unwrap_or(""))
                )
            })
            .collect();
        details.push(format!("ผังภพ (Whole-sign): {}", line.join(" | ")));
    }
    let moon_lord = chart["moon_nakshatra"]["lord"].as_str().unwrap_or("");
    let current_md = chart["vimshottari"]["current"]["mahadasha"]
        .as_str()
        .unwrap_or("");
    let asc_nak = chart["ascendant"]["nakshatra"].as_str().unwrap_or("");
    json!({
        "system": "vedic",
        "title": "Vedic Astrology / Jyotish (โหราศาสตร์เวท)",
        "summary": format!(
            "ลัคนา {} นักษัตร {} | จันทร์นักษัตร {} เจ้าเรือน {} | มหาทศาปัจจุบัน {} — เน้นบทเรียนกรรมและจังหวะเวลาชีวิตตามดาว",
            thai_rashi(asc["rashi"].as_str().unwrap_or("")),
            asc_nak,
            moon_nak["name"].as_str().unwrap_or(""),
            moon_lord,
            current_md
        ),
        "details": details,
    })
}

fn bazi_stem_trait(stem: &str) -> &'static str {
    match stem {
        "甲" => "ไม้หยาง (Jia) — ผู้นำที่เติบโตตรงขึ้น เปิดเผย มีอุดมการณ์ และชอบสร้างเส้นทางใหม่",
        "乙" => "ไม้หยิน (Yi) — ยืดหยุ่น อ่อนหวานแต่ทนทาน ปรับตัวตามสภาพแวดล้อมเก่ง",
        "丙" => "ไฟหยาง (Bing) — ร้อนแรง เปิดเผย ร่าเริง เป็นแหล่งพลังงานให้คนรอบข้าง",
        "丁" => "ไฟหยิน (Ding) — ประณีต อบอุ่น ลึกซึ้ง มีความคิดสร้างสรรค์และสัญชาตญาณดี",
        "戊" => "ดินหยาง (Wu) — มั่นคง หนักแน่น เป็นที่พึ่งพา แต่บางครั้งดื้อและช้า",
        "己" => "ดินหยิน (Ji) — ยืดหยุ่น เอาใจใส่ รอบคอบ และเก่งในการหล่อหลอมผู้คน",
        "庚" => "ทองหยาง (Geng) — เด็ดขาด ตรงไปตรงมา กล้าหาญ มีความยุติธรรมและแรงผลักดันสูง",
        "辛" => "ทองหยิน (Xin) — ละเอียดอ่อน มีรสนิยม ภาคภูมิใจในคุณภาพ และไวต่อรายละเอียด",
        "壬" => "น้ำหยาง (Ren) — คิดกว้าง เคลื่อนไหว มีพลังบุกทะลุ และปรับตัวได้ดี",
        "癸" => "น้ำหยิน (Gui) — อ่อนโยน ลึกซึ้ง มีสัญชาตญาณและจินตนาการ ไม่ชอบเผชิญหน้า",
        _ => "ธาตุประจำวันเกิด",
    }
}

fn build_bazi(chart: &Value) -> Value {
    let mut details = Vec::new();
    let pillars = &chart["pillars"];
    let pillar_line = |label: &str, key: &str| {
        let p = &pillars[key];
        format!(
            "{}: {}{} ({}) | ธาตุ {}/{} | Hidden: {} | Ten God: {} | Na Yin: {}",
            label,
            p["stem"].as_str().unwrap_or(""),
            p["branch"].as_str().unwrap_or(""),
            p["animal"].as_str().unwrap_or(""),
            p["stem_element"].as_str().unwrap_or(""),
            p["branch_element"].as_str().unwrap_or(""),
            p["hidden_stems"]
                .as_array()
                .map(|items| items
                    .iter()
                    .map(|h| format!(
                        "{}{} ({})",
                        h["stem"].as_str().unwrap_or(""),
                        h["pinyin"].as_str().unwrap_or(""),
                        h["ten_god"].as_str().map(strip_paren).unwrap_or("")
                    ))
                    .collect::<Vec<_>>()
                    .join(", "))
                .unwrap_or_default(),
            strip_paren(p["ten_god"].as_str().unwrap_or("")),
            p["na_yin"].as_str().unwrap_or("")
        )
    };
    details.push(format!(
        "วันเกิด/เวลา (เวลาท้องถิ่น): {}-{:02}-{:02} {:02}:{:02}:{:02} | solar time: {}{}",
        chart["local"]["year"],
        chart["local"]["month"],
        chart["local"]["day"],
        chart["local"]["hour"],
        chart["local"]["minute"],
        chart["local"]["second"],
        if chart["local"]["solar_time_applied"]
            .as_bool()
            .unwrap_or(false)
        {
            "ใช้"
        } else {
            "ไม่ใช้"
        },
        if chart["local"]["solar_time_applied"]
            .as_bool()
            .unwrap_or(false)
        {
            format!(
                " (ชดเชย {} นาที)",
                chart["local"]["solar_time_correction_minutes"]
            )
        } else {
            String::new()
        }
    ));
    details.push(pillar_line("ปี (Year)", "year"));
    details.push(pillar_line("เดือน (Month)", "month"));
    details.push(pillar_line("วัน (Day)", "day"));
    details.push(pillar_line("ชั่วโมง (Hour)", "hour"));
    let dm = &chart["day_master"];
    details.push(format!(
        "Day Master: {}{} ({}) — {}",
        dm["stem"].as_str().unwrap_or(""),
        dm["yin_yang"].as_str().unwrap_or(""),
        dm["element"].as_str().unwrap_or(""),
        bazi_stem_trait(dm["stem"].as_str().unwrap_or(""))
    ));
    details.push(format!(
        "กำลัง Day Master: {} (คะแนนสนับสนุน {}) | ธาตุสมพงษ์ที่ควรเสริม: {}",
        if dm["strength"] == "strong" {
            "แข็ง (strong) — ควรระบาย/ใช้พลังสร้างผลงานหรือควบคุม"
        } else {
            "อ่อน (weak) — ควรเสริมธาตุที่สนับสนุนตนเอง"
        },
        dm["support_ratio"],
        dm["favorable_elements"]
            .as_array()
            .map(|a| a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default()
    ));
    let fe = &chart["five_elements"];
    let total = fe["total"].as_f64().unwrap_or(1.0).max(1.0);
    details.push(format!(
        "สมดุลห้าธาตุ (คะแนน/ร้อยละ): Wood {:.1}% | Fire {:.1}% | Earth {:.1}% | Metal {:.1}% | Water {:.1}% | เด่น {} | อ่อน {}",
        fe["Wood"].as_f64().unwrap_or(0.0) * 100.0 / total,
        fe["Fire"].as_f64().unwrap_or(0.0) * 100.0 / total,
        fe["Earth"].as_f64().unwrap_or(0.0) * 100.0 / total,
        fe["Metal"].as_f64().unwrap_or(0.0) * 100.0 / total,
        fe["Water"].as_f64().unwrap_or(0.0) * 100.0 / total,
        fe["dominant"].as_str().unwrap_or(""),
        fe["weakest"].as_str().unwrap_or("")
    ));
    if let Some(luck) = chart["luck_pillars"].as_object() {
        let periods = luck["periods"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .take(5)
                    .map(|p| {
                        let q = &p["pillar"];
                        format!(
                            "อายุ {}: {}{} ({})",
                            p["start_age"],
                            q["stem"].as_str().unwrap_or(""),
                            q["branch"].as_str().unwrap_or(""),
                            strip_paren(q["ten_god"].as_str().unwrap_or(""))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        details.push(format!(
            "ดวงชะตาช่วง 10 ปี (Luck Pillars): ทิศ{} เริ่มอายุ {} ปี {} เดือน | {}",
            if luck["direction"] == "forward" {
                "ไปข้างหน้า (forward)"
            } else {
                "ย้อนหลัง (backward)"
            },
            luck["start_age_years"],
            luck["start_age_months"],
            periods
        ));
    } else {
        details.push(
            "Luck Pillars: ระบุ gender (male/female) ใน input เพื่อคำนวณรอบ 10 ปีแบบละเอียด".to_string(),
        );
    }
    let year_p = &pillars["year"];
    json!({
        "system": "bazi",
        "title": "BaZi / Four Pillars of Destiny (ปาจื้อ สี่เสาหลัก)",
        "summary": format!(
            "ปี {}{} เดือน {}{} วัน {}{} ชั่วโมง {}{} | Day Master {}{}{} กำลัง{} | ธาตุสมพงษ์: {}",
            year_p["stem"].as_str().unwrap_or(""), year_p["branch"].as_str().unwrap_or(""),
            pillars["month"]["stem"].as_str().unwrap_or(""), pillars["month"]["branch"].as_str().unwrap_or(""),
            pillars["day"]["stem"].as_str().unwrap_or(""), pillars["day"]["branch"].as_str().unwrap_or(""),
            pillars["hour"]["stem"].as_str().unwrap_or(""), pillars["hour"]["branch"].as_str().unwrap_or(""),
            dm["stem"].as_str().unwrap_or(""), dm["element"].as_str().unwrap_or(""), dm["yin_yang"].as_str().unwrap_or(""),
            dm["strength"].as_str().unwrap_or(""),
            dm["favorable_elements"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
        ),
        "details": details,
    })
}

fn center_theme(center: &str, defined: bool) -> &'static str {
    match (center, defined) {
        ("Head", true) => "ศูนย์แรงบันดาลใจที่กำหนด: มีแหล่งความคิดและแรงดันทางจิตที่มั่นคง",
        ("Head", false) => "ศูนย์แรงบันดาลใจเปิด: รับแรงบันดาลใจจากผู้อื่นได้ง่าย ระวังคิดมาก",
        ("Ajna", true) => "ศูนย์คิดวิเคราะห์ที่กำหนด: มีวิธีประมวลผลและกรอบคิดเป็นของตัวเอง",
        ("Ajna", false) => "ศูนย์คิดวิเคราะห์เปิด: ยืดหยุ่นทางความคิด เปิดรับมุมมองหลากหลาย",
        ("Throat", true) => "ศูนย์ลำคอที่กำหนด: แสดงออก/สื่อสารได้มั่นคงและมีพลัง",
        ("Throat", false) => "ศูนย์ลำคอเปิด: ต้องการพื้นที่ในการพูดและอาจปรับการสื่อสารตามผู้ฟัง",
        ("G Center", true) => "ศูนย์ตัวตนที่กำหนด: รู้ทิศทางและตัวตนของตนเองค่อนข้างชัด",
        ("G Center", false) => "ศูนย์ตัวตนเปิด: ค้นหาตัวตนผ่านความสัมพันธ์และสภาพแวดล้อม",
        ("Heart", true) => "ศูนย์เจตจำนงที่กำหนด: มีพลังขับเคลื่อนเป้าหมายและความมุ่งมั่นสูง",
        ("Heart", false) => "ศูนย์เจตจำนงเปิด: ระวังการให้คำมั่นเกินกำลัง ต้องเรียนรู้คุณค่าของตนเอง",
        ("Sacral", true) => "ศูนย์ศักดิ์สิทธิ์ที่กำหนด: มีพลังงานทำงานต่อเนื่องและตอบสนองด้วย instinct",
        ("Sacral", false) => "ศูนย์ศักดิ์สิทธิ์เปิด: ไม่มีแหล่งพลังงานสำรองไม่จำกัด ต้องพักและเลือกงานที่เหมาะ",
        ("Solar Plexus", true) => {
            "ศูนย์อารมณ์ที่กำหนด: คลื่นอารมณ์เป็นจังหวะของตัวเอง ต้องรอความชัดเจนก่อนตัดสินใจ"
        }
        ("Solar Plexus", false) => "ศูนย์อารมณ์เปิด: รับอารมณ์คนอื่นได้ง่าย ระวังการตัดสินใจตามอารมณ์เฉพาะหน้า",
        ("Spleen", true) => "ศูนย์ม้ามที่กำหนด: สัญชาตญาณเอาตัวรอดและ intuition ด้านสุขภาพแม่นยำ",
        ("Spleen", false) => "ศูนย์ม้ามเปิด: ต้องใส่ใจร่างกายและสัญญาณเตือนจากสิ่งแวดล้อมให้ดี",
        ("Root", true) => "ศูนย์รากที่กำหนด: มีแรงผลักดันและความอดทนต่อแรงกดดันสูง",
        ("Root", false) => "ศูนย์รากเปิด: รับความกดดันจากรอบข้างได้ง่าย ต้องมีจังหวะผ่อนคลาย",
        _ => "",
    }
}

fn build_humandesign(chart: &Value) -> Value {
    let mut details = Vec::new();
    details.push(format!(
        "ประเภท (Type): {} | กลยุทธ์ (Strategy): {} | ลายเซ็น (Signature): {} | เงาที่ไม่ใช่ตัวเอง (Not-Self): {} | ออร่า: {}",
        chart["type"].as_str().unwrap_or(""),
        chart["strategy"].as_str().unwrap_or(""),
        chart["signature"].as_str().unwrap_or(""),
        chart["not_self_theme"].as_str().unwrap_or(""),
        chart["aura"].as_str().unwrap_or("")
    ));
    details.push(format!(
        "อำนาจตัดสินใจ (Authority): {} | โปรไฟล์: {} | Definition: {} | Incarnation Cross: {}",
        chart["authority"].as_str().unwrap_or(""),
        chart["profile"].as_str().unwrap_or(""),
        chart["definition"].as_str().unwrap_or(""),
        chart["incarnation_cross"]["label"].as_str().unwrap_or("")
    ));
    details.push(format!(
        "เวลาเกิด {} | เวลา Design {} (ย้อนหลัง 88° สุริยวิถี)",
        chart["birth_utc"].as_str().unwrap_or(""),
        chart["design_utc"].as_str().unwrap_or("")
    ));
    if let Some(centers) = chart["centers"].as_array() {
        let defined: Vec<String> = centers
            .iter()
            .filter(|c| c["defined"].as_bool().unwrap_or(false))
            .map(|c| c["center"].as_str().unwrap_or("").to_string())
            .collect();
        let open: Vec<String> = centers
            .iter()
            .filter(|c| !c["defined"].as_bool().unwrap_or(false))
            .map(|c| c["center"].as_str().unwrap_or("").to_string())
            .collect();
        details.push(format!(
            "ศูนย์ที่กำหนด (Defined): {} | ศูนย์เปิด (Open): {}",
            if defined.is_empty() {
                "ไม่มี".to_string()
            } else {
                defined.join(", ")
            },
            if open.is_empty() {
                "ไม่มี".to_string()
            } else {
                open.join(", ")
            }
        ));
        for center in centers {
            let name = center["center"].as_str().unwrap_or("");
            let is_defined = center["defined"].as_bool().unwrap_or(false);
            let gates: Vec<String> = center["active_gates"]
                .as_array()
                .map(|a| a.iter().map(|g| g.to_string()).collect())
                .unwrap_or_default();
            let theme = center_theme(name, is_defined);
            if !theme.is_empty() {
                details.push(
                    format!(
                        "{}: {} ({}: {})",
                        name,
                        if is_defined { "Defined" } else { "Open" },
                        if gates.is_empty() {
                            "ไม่มีประตูเปิดใช้"
                        } else {
                            "ประตูที่เปิดใช้"
                        },
                        if gates.is_empty() {
                            "-".to_string()
                        } else {
                            gates.join(", ")
                        }
                    ) + &format!(" — {theme}"),
                );
            }
        }
    }
    if let Some(channels) = chart["channels"].as_array() {
        let channel_lines: Vec<String> = channels
            .iter()
            .map(|channel| {
                format!(
                    "{}-{} {} ({})",
                    channel["gates"][0],
                    channel["gates"][1],
                    channel["name"].as_str().unwrap_or(""),
                    channel["centers"]
                        .as_array()
                        .map(|c| c
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ↔ "))
                        .unwrap_or_default()
                )
            })
            .collect();
        details.push(format!(
            "ช่องทางที่สมบูรณ์ (Channels): {}",
            if channel_lines.is_empty() {
                "ไม่มีช่องทางสมบูรณ์".to_string()
            } else {
                channel_lines.join(" | ")
            }
        ));
    }
    let pers_sun = chart["personality"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["body"] == "Sun"))
        .and_then(|p| p["gate_line"].as_str())
        .unwrap_or("");
    let pers_moon = chart["personality"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["body"] == "Moon"))
        .and_then(|p| p["gate_line"].as_str())
        .unwrap_or("");
    let design_sun = chart["design"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["body"] == "Sun"))
        .and_then(|p| p["gate_line"].as_str())
        .unwrap_or("");
    details.push(format!(
        "Personality Sun {} | Personality Moon {} | Design Sun {} | ประตูที่เปิดใช้ทั้งหมด: {} | Hanging gates: {}",
        pers_sun,
        pers_moon,
        design_sun,
        chart["active_gates"]
            .as_array()
            .map(|a| a.iter().map(|g| g.to_string()).collect::<Vec<_>>().join(", "))
            .unwrap_or_default(),
        chart["hanging_gates"]
            .as_array()
            .map(|a| a.iter().map(|g| g.to_string()).collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    ));
    json!({
        "system": "humandesign",
        "title": "Human Design (ระบบออกแบบชีวิตมนุษย์)",
        "summary": format!(
            "Type: {} | Authority: {} | Profile: {} | Definition: {} | Incarnation Cross: {} — {} ใช้ชีวิตตามกลยุทธ์ '{}' เพื่อไปสู่ '{}'",
            chart["type"].as_str().unwrap_or(""),
            chart["authority"].as_str().unwrap_or(""),
            chart["profile"].as_str().unwrap_or(""),
            chart["definition"].as_str().unwrap_or(""),
            chart["incarnation_cross"]["label"].as_str().unwrap_or(""),
            chart["type"].as_str().unwrap_or(""),
            chart["strategy"].as_str().unwrap_or(""),
            chart["signature"].as_str().unwrap_or("")
        ),
        "details": details,
    })
}

/// Compute all four systems plus Thai interpretations.
pub fn compute(
    moment: &BirthMoment,
    latitude: f64,
    longitude: f64,
    longitude_opt: Option<f64>,
    input: &Value,
) -> Result<Value, String> {
    let western_chart = western::compute(moment, latitude, longitude, input)?;
    let vedic_chart = vedic::compute(moment, latitude, longitude, input)?;
    let bazi_chart = bazi::compute(moment, input, longitude_opt)?;
    let hd_chart = humandesign::compute(moment, latitude, longitude)?;

    let western_section = build_western(&western_chart);
    let vedic_section = build_vedic(&vedic_chart);
    let bazi_section = build_bazi(&bazi_chart);
    let hd_section = build_humandesign(&hd_chart);

    let overview = format!(
        "ภาพรวมดวงชะตา ณ {} (พิกัด {:.4}, {:.4})\n• โหราศาสตร์ตะวันตก: {}\n• โหราศาสตร์เวท: {}\n• ปาจื้อ (BaZi): {}\n• Human Design: {}",
        moment.utc,
        latitude,
        longitude,
        western_section["summary"].as_str().unwrap_or(""),
        vedic_section["summary"].as_str().unwrap_or(""),
        bazi_section["summary"].as_str().unwrap_or(""),
        hd_section["summary"].as_str().unwrap_or(""),
    );

    Ok(json!({
        "system": "reading",
        "utc": moment.utc,
        "location": {
            "latitude": latitude,
            "longitude": longitude,
        },
        "overview": overview,
        "sections": [western_section, vedic_section, bazi_section, hd_section],
        "charts": {
            "western": western_chart,
            "vedic": vedic_chart,
            "bazi": bazi_chart,
            "humandesign": hd_chart,
        },
        "meta": {
            "precision": "low-precision astronomical algorithms; suitable for exploration",
            "ayanamsa": "Lahiri (approximate)",
            "houses": "Porphyry by default; equal and whole_sign supported",
            "human_design_nodes": "mean lunar node",
        }
    }))
}

/// Helper used by tests and frontends that want a compact one-line profile.
pub fn compact_profile(value: &Value) -> String {
    let lat = value["location"]["latitude"].as_f64().unwrap_or(0.0);
    let lon = value["location"]["longitude"].as_f64().unwrap_or(0.0);
    format!(
        "{} ({:.2}, {:.2}) {}",
        value["utc"].as_str().unwrap_or(""),
        round2(lat),
        round2(lon),
        value["sections"]
            .as_array()
            .map(|sections| sections.len())
            .unwrap_or(0)
    )
}
