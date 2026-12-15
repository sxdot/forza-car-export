//! Factory colours: names, colour space and the `[paints]` list for carkit's car.toml.
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paint {
    /// 0xRRGGBB
    pub rgb: u32,
    pub metallic: bool,
    /// The body texture without extension when this colour has its own, e.g. `nodamagered`.
    pub texture: Option<String>,
}

/// Which paint jobs an export writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Paints {
    /// Plain white: the games' own paint colours it.
    White,
    /// White and every factory colour, one file each.
    All,
    /// One factory colour, counted from 1.
    Factory(usize),
    Custom(u32),
}

impl Paints {
    pub fn parse(s: &str) -> Option<Paints> {
        let l = s.trim().to_lowercase();
        match l.as_str() {
            "white" | "none" => return Some(Paints::White),
            "all" => return Some(Paints::All),
            _ => {}
        }
        let hex = l.strip_prefix('#').unwrap_or(&l);
        if hex.len() == 6 {
            return u32::from_str_radix(hex, 16).ok().map(Paints::Custom);
        }
        l.parse().ok().filter(|n| *n > 0).map(Paints::Factory)
    }
}

pub fn linear(rgb: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| {
        let c = (rgb >> s & 255) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    })
}

/// The database has no colour names, so this describes the colour.
pub fn name(p: &Paint) -> String {
    let [r, g, b] = [16, 8, 0].map(|s| (p.rgb >> s & 255) as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (chroma, sat) = (hi - lo, if hi > 0.0 { (hi - lo) / hi } else { 0.0 });
    if hi < 0.12 || (hi < 0.2 && chroma < 0.06) {
        return "Black".into();
    }
    if sat < 0.1 || chroma < 0.05 {
        return match hi {
            v if v > 0.92 => "White",
            v if v > 0.55 && p.metallic => "Silver",
            v if v > 0.55 => "Light Gray",
            v if v > 0.3 => "Gray",
            _ => "Dark Gray",
        }
        .into();
    }
    let hue = if hi == r { ((g - b) / chroma).rem_euclid(6.0) } else if hi == g { (b - r) / chroma + 2.0 } else { (r - g) / chroma + 4.0 } * 60.0;
    let base = match hue {
        h if !(14.0..345.0).contains(&h) => "Red",
        h if h < 45.0 && sat < 0.45 => "Beige",
        h if h < 40.0 && hi < 0.5 => "Brown",
        h if h < 40.0 => "Orange",
        h if h < 70.0 && sat < 0.35 => "Beige",
        h if h < 70.0 => "Yellow",
        h if h < 165.0 => "Green",
        h if h < 195.0 => "Teal",
        h if h < 255.0 => "Blue",
        h if h < 300.0 => "Purple",
        _ => "Pink",
    };
    let shade = if hi < 0.42 && base != "Brown" { "Dark " } else if sat < 0.4 && hi > 0.7 && base != "Beige" { "Light " } else { "" };
    format!("{shade}{base}")
}

/// Names for a car's list, each one different: `Blue`, `Blue 2`.
pub fn names(list: &[Paint]) -> Vec<String> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    list.iter().map(|p| {
        let n = name(p);
        let c = seen.entry(n.clone()).or_default();
        *c += 1;
        if *c > 1 { format!("{n} {c}") } else { n }
    }).collect()
}

/// The factory colours as carkit's `[paints]` table.
pub fn toml(car: &str, list: &[Paint]) -> String {
    let mut t = format!("# Factory colours of {car} for carkit's car.toml. The names describe the colour; change them as you like.\n[paints]\n");
    for (p, n) in list.iter().zip(names(list)) {
        let mut note = Vec::new();
        if p.metallic {
            note.push("metallic".to_string());
        }
        if let Some(x) = &p.texture {
            note.push(format!("with its own body texture, {x}"));
        }
        t += &format!("\"{n}\" = \"#{:06X}\"{}\n", p.rgb, if note.is_empty() { String::new() } else { format!("   # {}", note.join(", ")) });
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_names() {
        for (rgb, metallic, want) in [(0x1E42B5, true, "Blue"), (0xF5F4F6, false, "White"), (0x0A0A0A, true, "Black"), (0xBEBEC6, true, "Silver"),
            (0xC00000, false, "Red"), (0xFED732, false, "Yellow"), (0x505050, false, "Gray"), (0x0A4A20, true, "Dark Green")] {
            assert_eq!(name(&Paint { rgb, metallic, texture: None }), want, "{rgb:06X}");
        }
        let p = |rgb| Paint { rgb, ..Default::default() };
        assert_eq!(names(&[p(0xC00000), p(0xFF0001)]), ["Red", "Red 2"]);
    }

    #[test]
    fn choices() {
        assert_eq!(Paints::parse("all"), Some(Paints::All));
        assert_eq!(Paints::parse("2"), Some(Paints::Factory(2)));
        assert_eq!(Paints::parse("#1E42b5"), Some(Paints::Custom(0x1E42B5)));
        assert_eq!(Paints::parse("0"), None);
    }
}
