//! What a Forza material (a shader technique's name) looks like, and the name the Revisited games' loaders give a role.
use crate::carbin::Game;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Paint,
    Glass,
    GlossBlack,
    Chrome,
    Metal,
    Lamp,
    Rubber,
    Carbon,
    Grille,
    Tire,
    Plain,
}

/// Which file a mesh comes from: it decides the texture set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Main,
    Lod0,
    Cockpit,
    Wheel(u32),
    Brake,
}

/// Helper geometry the game draws only in special passes, or not at all.
pub fn hidden(m: &str) -> bool {
    let m = m.to_lowercase();
    m.contains("blur_") || m.contains("shadow") || m.starts_with("ghost") || m.contains("reserved") || m.contains("deprecated")
        || m == "zonly" || m == "unwrapchecker" || m.starts_with("debug") || m.starts_with("material__")
}

pub fn look(material: &str) -> Look {
    let m = material.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| m.contains(w));
    if m.starts_with("body") || m.contains("paint") {
        Look::Paint
    } else if has(&["black_glass"]) {
        Look::GlossBlack
    } else if has(&["tail_light", "taillight", "head_light", "headlight", "reverse_light", "hidhead", "oldhead", "xenonhead", "fullbeam",
        "indicator", "detail_glass", "lights_gls", "lights_glass", "drl", "fogred", "fogwhite", "brkreverse", "linred", "rinred", "brinl", "brinr",
        "lindtail", "rindtail", "sidelight", "lights_amber", "lights_red"]) || (m.starts_with("sl") && m.contains("orange")) {
        Look::Lamp
    } else if has(&["reflector"]) {
        Look::Chrome
    } else if has(&["glass", "window"]) {
        Look::Glass
    } else if has(&["chrome", "mirror"]) {
        Look::Chrome
    } else if has(&["grille"]) {
        Look::Grille
    } else if has(&["carbon"]) {
        Look::Carbon
    } else if has(&["tire", "tread", "sidewall"]) {
        Look::Tire
    } else if m == "black" || has(&["rubber", "weatherstrip", "undercarriage", "bottom", "wheel_black"]) {
        Look::Rubber
    } else if has(&["metal", "rim", "caliper", "rotor", "brake", "hub"]) && !has(&["trim"]) {
        Look::Metal
    } else {
        Look::Plain
    }
}

/// Texture files to try, best first: (file, from the shared folder).
pub fn textures(material: &str, game: Game, place: Place) -> Vec<(String, bool)> {
    let m = material.to_lowercase();
    let lod0 = matches!(place, Place::Lod0 | Place::Cockpit | Place::Brake) && game != Game::Fm2;
    if place == Place::Brake && game == Game::Fm2 {
        return vec![("rotor0.xds".into(), true)];
    }
    let own = |n: &str| {
        let mut v = Vec::new();
        if lod0 {
            v.push((format!("{n}_lod0.xds"), false));
        }
        v.push((format!("{n}.xds"), false));
        v
    };
    let shared = |n: &[&str]| n.iter().flat_map(|n| [(format!("{n}.xds"), false), (format!("{n}.xds"), true)]).collect::<Vec<_>>();
    if let Place::Wheel(lod) = place {
        return match look(material) {
            Look::Tire | Look::Chrome => vec![],
            _ if m == "wheel_black" || m == "black" => vec![],
            _ if lod == 0 => vec![("wheel_lod0.xds".into(), false), ("wheel.xds".into(), false)],
            _ => vec![("wheel.xds".into(), false)],
        };
    }
    match look(material) {
        Look::Lamp => own("lights"),
        Look::Glass | Look::GlossBlack | Look::Tire => vec![],
        Look::Chrome if m.contains("reflector") => own("lights"),
        Look::Chrome => vec![],
        Look::Grille if m.contains('2') => shared(&["grille2_alpha", "grille2"]),
        Look::Grille => shared(&["grille1_alpha", "grille1"]),
        Look::Carbon => shared(&["carbonfiber"]),
        _ if m == "black" || m == "badge_chrome" || m == "bottom" || m == "solid" => vec![],
        _ if m == "badge2" => own("badge2"),
        _ if m == "wood" => own("wood"),
        _ if m.contains("numplate") || m.contains("numberplate") => vec![],
        _ if m.starts_with("undercarriage") => shared(&["undercarriage"]),
        _ if m == "bumper_frame" => shared(&["bumper_frame"]),
        _ if place == Place::Cockpit && cockpit_only(&m) => own("interior"),
        _ => own("nodamage"),
    }
}

fn cockpit_only(m: &str) -> bool {
    !matches!(m, "frame" | "misc" | "misc2" | "matte_colors" | "emblem" | "rubber_trim" | "plastic2" | "weatherstrip" | "race_kit_red" | "engine")
        && !m.starts_with("body")
        // Cockpit copies of body panels (hooda, a_pillar) carry the body's paint and livery stickers.
        && !m.starts_with("paint")
        && !m.contains("livery")
}

/// Colour (linear), metallic, roughness.
pub fn surface(look: Look, material: &str, textured: bool) -> ([f32; 4], f32, f32) {
    let m = material.to_lowercase();
    let g = |v: f32, a: f32| [v, v, v, a];
    match look {
        Look::Paint if textured => (g(1.0, 1.0), 0.0, 0.35),
        Look::Paint => (g(0.6, 1.0), 0.0, 0.35),
        Look::Glass if m.contains("red") => ([0.35, 0.01, 0.01, 0.5], 0.0, 0.05),
        Look::Glass => (g(0.02, 0.45), 0.0, 0.05),
        Look::GlossBlack => (g(0.005, 1.0), 0.0, 0.08),
        Look::Chrome if textured => (g(1.0, 1.0), 0.8, 0.2),
        Look::Chrome => (g(0.75, 1.0), 1.0, 0.12),
        Look::Metal => (g(if textured { 1.0 } else { 0.5 }, 1.0), 0.5, 0.35),
        Look::Lamp => (g(1.0, 1.0), 0.0, 0.2),
        Look::Tire => (g(0.015, 1.0), 0.0, 0.9),
        Look::Rubber if textured => (g(1.0, 1.0), 0.0, 0.8),
        Look::Rubber => (g(0.01, 1.0), 0.0, 0.8),
        Look::Carbon => (g(if textured { 1.0 } else { 0.03 }, 1.0), 0.0, 0.3),
        Look::Grille => (g(if textured { 1.0 } else { 0.02 }, 1.0), 0.0, 0.6),
        Look::Plain => (g(if textured { 1.0 } else { 0.2 }, 1.0), 0.0, 0.6),
    }
}

/// GT3R / GT4R pick a material's role from words in its name (paint/body, glass/window, chrome/metal, brake/tail,
/// head/lamp/light, else plain). This gives every material a name with the right word and no accidental one.
pub fn role_name(material: &str) -> String {
    let m = material.to_lowercase().replace("detail", "dtl");
    let mut plain = m.clone();
    for (from, to) in [("headliner", "roofliner"), ("paint", "pnt"), ("body", "bdy"), ("glass", "gls"), ("window", "wndw"), ("chrome", "shine"),
        ("metal", "alloy"), ("brake", "disc"), ("tail", "rear"), ("head", "front"), ("lamp", "lmp"), ("light", "lit")] {
        plain = plain.replace(from, to);
    }
    match look(material) {
        Look::Paint => format!("paint_{plain}"),
        Look::Glass => format!("glass_{plain}"),
        Look::Chrome => format!("chrome_{plain}"),
        Look::Metal => format!("metal_{plain}"),
        Look::Lamp if ["tail", "red", "brkreverse", "brinl", "brinr"].iter().any(|w| m.contains(w)) => format!("tail_{plain}"),
        Look::Lamp if m.contains("head") || m.contains("xenon") || m.contains("fullbeam") => format!("head_{plain}"),
        _ => plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(n: &str) -> &'static str {
        for (r, words) in [("paint", vec!["paint", "body"]), ("glass", vec!["glass", "window"]), ("chrome", vec!["chrome", "metal"]),
            ("tail", vec!["brake", "tail"]), ("lamp", vec!["head", "lamp", "light"])] {
            if words.iter().any(|w| n.contains(w)) {
                return r;
            }
        }
        "plain"
    }

    #[test]
    fn cockpit_body_materials_use_body_texture() {
        for m in ["liverybadge", "paint_bdy", "matte_colors", "emblem"] {
            assert_eq!(textures(m, Game::Fm4, Place::Cockpit)[0].0, "nodamage_lod0.xds", "{m}");
        }
        assert_eq!(textures("dash", Game::Fm4, Place::Cockpit)[0].0, "interior_lod0.xds");
    }

    #[test]
    fn names_give_the_right_role() {
        for (m, r) in [("body", "paint"), ("window", "glass"), ("chrome_2", "chrome"), ("rim", "chrome"), ("tail_light", "tail"),
            ("head_light", "lamp"), ("detail_glass_red", "tail"), ("detail_glass_clear", "plain"), ("black_glass", "plain"), ("headliner", "plain"),
            ("rubber_trim", "plain"), ("matte_colors", "plain"), ("rotor", "chrome"), ("indicator_left", "plain"), ("grille1", "plain")] {
            assert_eq!(role(&role_name(m)), r, "{m} -> {}", role_name(m));
        }
    }
}
