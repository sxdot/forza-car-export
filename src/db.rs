//! The car's measurements and stock wheel from the game's own database (gamedb.slt, SQLite).
use crate::paint::Paint;
use crate::vfs::Files;
use rusqlite::{types::ValueRef, Connection};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct CarData {
    pub year: i64,
    pub wheel: Option<String>,
    pub wheelbase: f32,
    /// z of the wheelbase's middle in the model
    pub center_z: f32,
    /// front, rear: distance between the tyres' outer faces
    pub track_outer: [f32; 2],
    pub ride_height: [f32; 2],
    /// front, rear: width mm, aspect %, rim inches
    pub tire: [[f32; 3]; 2],
    pub paints: Vec<Paint>,
    /// front, rear
    pub brakes: [Option<Brake>; 2],
}

#[derive(Clone, Debug)]
pub struct Brake {
    /// disc diameter, inches
    pub size: u32,
    /// `drum`, `rotor_steel`...: the middle of the model's file name
    pub kind: String,
    pub pistons: u32,
    /// where the caliper sits around the axle, radians from the top towards the nose
    pub angle: f32,
    /// 0xRRGGBB
    pub color: u32,
}

impl CarData {
    pub fn tire_radius(&self, axle: usize) -> f32 {
        let [w, a, r] = self.tire[axle];
        r * 0.0127 + w * a / 100_000.0
    }
}

type Row = HashMap<String, String>;

fn rows(c: &Connection, sql: &str) -> rusqlite::Result<Vec<Row>> {
    let mut st = c.prepare(sql)?;
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_lowercase()).collect();
    let mut q = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = q.next()? {
        let mut m = Row::new();
        for (i, n) in names.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Integer(v) => v.to_string(),
                ValueRef::Real(v) => v.to_string(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).to_string(),
                _ => continue,
            };
            m.insert(n.clone(), v);
        }
        out.push(m);
    }
    Ok(out)
}

fn load(data: &[u8], out: &mut HashMap<String, CarData>) -> rusqlite::Result<()> {
    let mut c = Connection::open_in_memory()?;
    c.deserialize_read_exact("main", data, data.len(), true)?;
    let wheels: HashMap<String, String> = rows(&c, "SELECT ID AS id, MediaName AS name FROM List_Wheels")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| Some((r.get("id")?.clone(), r.get("name")?.clone())))
        .collect();
    // FM2 keeps the body's measurements in Data_Car itself
    let bodies: HashMap<String, Row> = rows(&c, "SELECT * FROM Data_CarBody")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| Some((r.get("id")?.clone(), r)))
        .collect();
    let mut paints: HashMap<String, Vec<Paint>> = HashMap::new();
    for r in rows(&c, "SELECT * FROM Combo_Colors ORDER BY Ordinal, Sequence").unwrap_or_default() {
        let (Some(car), Some(rgb)) = (r.get("ordinal"), r.get("rgb").and_then(|v| v.parse::<i64>().ok())) else { continue };
        let tex = r.get("basetexture").map(|t| t.trim().to_lowercase()).and_then(|t| t.rsplit_once('.').map(|(a, _)| a.to_string()));
        paints.entry(car.clone()).or_default().push(Paint {
            rgb: rgb as u32 & 0xff_ffff,
            metallic: r.get("metallic").is_some_and(|m| m == "1"),
            texture: tex.filter(|t| t != "nodamage" && !t.is_empty()),
        });
    }
    let kinds: HashMap<String, String> = rows(&c, "SELECT BrakeTypeID AS id, PartName AS name FROM List_BrakeType")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| Some((r.get("id")?.clone(), r.get("name")?.to_lowercase())))
        .collect();
    let brakes: HashMap<String, Row> = rows(&c, "SELECT * FROM List_UpgradeBrakes WHERE IsStock = 1")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| Some((r.get("ordinal")?.clone(), r)))
        .collect();
    for r in rows(&c, "SELECT * FROM Data_Car")? {
        let (Some(id), Some(name)) = (r.get("id"), r.get("medianame")) else { continue };
        let body = bodies.get(&format!("{id}000")).or_else(|| bodies.get(id)).unwrap_or(&r);
        let num = |row: &Row, names: &[&str]| names.iter().find_map(|n| row.get(*n)?.parse::<f32>().ok()).unwrap_or(0.0);
        let brake = |end: &str| {
            let b = brakes.get(id)?;
            Some(Brake {
                size: num(b, &[&format!("{end}brakesize")]) as u32,
                kind: kinds.get(b.get(&format!("{end}braketypeid"))?)?.clone(),
                pistons: num(b, &[&format!("{end}caliperpistons")]) as u32,
                angle: num(&r, &[&format!("caliperangle{end}")]),
                color: r.get(&format!("caliperrgb{end}")).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0x808080) as u32 & 0xff_ffff,
            })
        };
        out.entry(name.to_lowercase()).or_insert(CarData {
            year: num(&r, &["year"]) as i64,
            wheel: r.get("stockwheelid").and_then(|w| wheels.get(w)).cloned(),
            wheelbase: num(body, &["modelwheelbase"]),
            center_z: num(body, &["bottomcenterwheelbaseposz"]),
            track_outer: [num(body, &["modelfronttrackouter"]), num(body, &["modelreartrackouter"])],
            ride_height: [num(body, &["modelfrontstockrideheight"]), num(body, &["modelrearstockrideheight"])],
            paints: paints.get(id).cloned().unwrap_or_default(),
            brakes: [brake("front"), brake("rear")],
            tire: [
                [
                    num(&r, &["fronttirewidthmm", "stocktire-frontwidth-mm"]),
                    num(&r, &["fronttireaspect", "stocktire-frontaspect-pct"]),
                    num(&r, &["frontwheeldiameterin", "stocktire-frontwheel-in"]),
                ],
                [
                    num(&r, &["reartirewidthmm", "stocktire-rearwidth-mm"]),
                    num(&r, &["reartireaspect", "stocktire-rearaspect-pct"]),
                    num(&r, &["rearwheeldiameterin", "stocktire-rearwheel-in"]),
                ],
            ],
        });
    }
    Ok(())
}

pub fn load_all(files: &Files, notes: &mut Vec<String>) -> HashMap<String, CarData> {
    let mut out = HashMap::new();
    for (k, _) in files.list(|k| k.ends_with(".slt")) {
        if let Some(Ok(d)) = files.read(&k) {
            if let Err(e) = load(&d, &mut out) {
                if k.ends_with("gamedb.slt") {
                    notes.push(format!("{k}: {e}"));
                }
            }
        }
    }
    out
}
