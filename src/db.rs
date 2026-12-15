//! The car's measurements and stock wheel from the game's own database (gamedb.slt, SQLite).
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
    for r in rows(&c, "SELECT * FROM Data_Car")? {
        let (Some(id), Some(name)) = (r.get("id"), r.get("medianame")) else { continue };
        let body = bodies.get(&format!("{id}000")).or_else(|| bodies.get(id)).unwrap_or(&r);
        let num = |row: &Row, names: &[&str]| names.iter().find_map(|n| row.get(*n)?.parse::<f32>().ok()).unwrap_or(0.0);
        out.entry(name.to_lowercase()).or_insert(CarData {
            year: num(&r, &["year"]) as i64,
            wheel: r.get("stockwheelid").and_then(|w| wheels.get(w)).cloned(),
            wheelbase: num(body, &["modelwheelbase"]),
            center_z: num(body, &["bottomcenterwheelbaseposz"]),
            track_outer: [num(body, &["modelfronttrackouter"]), num(body, &["modelreartrackouter"])],
            ride_height: [num(body, &["modelfrontstockrideheight"]), num(body, &["modelrearstockrideheight"])],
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
