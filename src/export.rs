//! Finds the cars in the opened game files and puts one together: body, cockpit, wheels on their axles.
use crate::carbin::{norm, Game, Kind, Model, Part, Vertex};
use crate::db::{self, CarData};
use crate::glb::{Geometry, Glb};
use crate::material::{self, Look, Place};
use crate::paint::{self, Paint, Paints};
use crate::vfs::Files;
use crate::xds::Image;
use crate::zip::Zip;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Options {
    /// Level of detail: 0 is the closest (FM2 starts at 1).
    pub lod: u32,
    /// Body kit: "stock", "race", or a kit letter.
    pub variant: String,
    pub wheels: bool,
    pub brakes: bool,
    pub paint: Paints,
    pub interior: bool,
    /// Pop-up headlamps (and other moving parts) raised instead of closed.
    pub raised: bool,
    /// Keep the game's material names instead of the Revisited games' role names.
    pub raw_names: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { lod: 0, variant: "stock".into(), wheels: true, brakes: true, paint: Paints::All, interior: true, raised: false, raw_names: false }
    }
}

/// One game's files: its disc and content packs. Games keep apart, because they use the same paths and database IDs.
pub struct Set {
    pub files: Files,
    data: HashMap<String, CarData>,
    title: Option<u32>,
}

pub struct Library {
    pub sets: Vec<Set>,
    pub cars: Vec<Car>,
    pub notes: Vec<String>,
}

#[derive(Clone)]
pub struct Car {
    key: String,
    /// The game's own name for it.
    name: String,
    /// The name with the game, `fer_f40_87_fm4`: several games have the same cars. Forza Motorsport 2 has no ending.
    pub id: String,
    set: usize,
    /// `FM2`, `FM4`...
    pub game: &'static str,
}

/// Short name of the game a set of files is from: by its title ID, else by a car model in it.
fn game_tag(title: Option<u32>, files: &Files, cars: &[(String, String)]) -> &'static str {
    match title {
        Some(0x4D53_07EA) => return "FM2",
        Some(0x4D53_0910) => return "FM4",
        Some(0x4D53_09C9) => return "FH1",
        Some(0x4D53_0AA4) => return "FH2",
        _ => {}
    }
    let model = cars.iter().take(5).find_map(|(key, _)| {
        let z = files.archive(key)?.ok()?;
        z.entries.iter().filter(|e| e.name.to_lowercase().ends_with(".carbin")).find_map(|e| Model::parse(&z.read(e).ok()?).ok())
    });
    match model.map(|m| m.game) {
        Some(Game::Fm3) => "FM3",
        Some(Game::Fm4) => "FM4",
        Some(Game::Horizon) => "FH",
        _ => "FM2",
    }
}

const MAKES: &str = "acu Acura,alf Alfa Romeo,asc Ascari,ast Aston Martin,aud Audi,aus Austin,ben Bentley,bmw BMW,bug Bugatti,bui Buick,\
cad Cadillac,che Chevrolet,chr Chrysler,cit Citroen,dod Dodge,eag Eagle,fer Ferrari,fia Fiat,for Ford,gmc GMC,gum Gumpert,hen Hennessey,\
hon Honda,hyu Hyundai,inf Infiniti,jag Jaguar,koe Koenigsegg,lam Lamborghini,lan Lancia,lex Lexus,lot Lotus,lr Land Rover,mas Maserati,\
maz Mazda,mcl McLaren,mer Mercedes-Benz,min MINI,mit Mitsubishi,nis Nissan,nob Noble,ope Opel,pag Pagani,pan Panoz,peu Peugeot,ply Plymouth,\
pon Pontiac,por Porsche,pro Proto,rad Radical,ren Renault,ruf RUF,saa Saab,sal Saleen,sat Saturn,sci Scion,sea SEAT,she Shelby,ssc SSC,\
sub Subaru,toy Toyota,tvr TVR,ult Ultima,vau Vauxhall,vol Volvo,vw Volkswagen,\
ah Austin-Healey,amc AMC,ber Bertone,bun Bungie,del DeLorean,det De Tomaso,dev Devon,hol Holden,hum HUMMER,jee Jeep,jos Joss,kia Kia,mor Morgan,\
mos Mosler,mrc Mercury,old Oldsmobile,ros Rossion,sma smart,spa Spada,spy Spyker,suz Suzuki,tes Tesla,wie Wiesmann,\
eae Eagle,hud Hudson,ken Kenworth,lin Lincoln,mg MG,tri Triumph,vip SRT,bow Bowler,pg Playground";

impl Car {
    /// The maker from the file name's prefix, e.g. `Toyota` for `toy_suprarz_98`.
    pub fn make(&self) -> &'static str {
        let code = self.name.split('_').next().unwrap_or("").to_lowercase();
        MAKES.split(',').find_map(|m| m.trim().split_once(' ').filter(|(c, _)| *c == code)).map_or("", |m| m.1)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub path: PathBuf,
    pub game: String,
    pub lod: u32,
    pub parts: usize,
    pub triangles: usize,
    pub size: [f32; 3],
    pub wheelbase: f32,
    pub kits: Vec<String>,
    /// Names of the colours written, besides white.
    pub paints: Vec<String>,
    pub warnings: Vec<String>,
}

/// The folder of a car that is not zipped, from the key of its main model: `cars/x` for `cars/x/x.carbin`.
fn loose_car(k: &str) -> Option<&str> {
    let (dir, f) = k.rsplit_once('/')?;
    let (cars, name) = dir.rsplit_once('/')?;
    ((cars == "cars" || cars.ends_with("/cars")) && f.strip_suffix(".carbin") == Some(name)).then_some(dir)
}

/// (key, name) of every car in a game's files.
fn car_list(files: &Files) -> Vec<(String, String)> {
    let mut cars: Vec<(String, String)> = files
        .list(|k| {
            let Some((dir, f)) = k.rsplit_once('/') else { return false };
            // FM4's *_slod.zip are second copies of cars that are in the list anyway, and the database does not know them
            (dir == "cars" || dir.ends_with("/cars")) && f.ends_with(".zip") && !dir.contains("audio") && !f.ends_with("_slod.zip")
                && !matches!(f, "shared.zip" | "driver.zip" | "appearancepresets.zip" | "nul_car_00.zip")
        })
        .into_iter()
        .map(|(key, f)| (key[..key.len() - 4].to_string(), f[..f.len() - 4].to_string()))
        .collect();
    // content packs keep a car as a folder: cars/NAME/name.carbin
    for (key, f) in files.list(|k| loose_car(k).is_some()) {
        let dir = loose_car(&key).unwrap_or_default();
        let name = f[..f.len() - 7].to_string();
        if !cars.iter().any(|c| c.1.eq_ignore_ascii_case(&name)) {
            cars.push((dir.to_string(), name));
        }
    }
    cars
}

impl Library {
    pub fn open(paths: &[PathBuf]) -> Result<Library> {
        let mut sets: Vec<Set> = Vec::new();
        for p in paths {
            let files = Files::open(std::slice::from_ref(p))?;
            let title = files.title();
            // files that do not say which game they are from (a lone car or wheel) join the first one
            match sets.iter_mut().find(|s| s.title == title || s.title.is_none() || title.is_none()) {
                Some(s) => {
                    s.files.merge(files);
                    s.title = s.title.or(title);
                }
                None => sets.push(Set { files, data: HashMap::new(), title }),
            }
        }
        let (mut cars, mut notes) = (Vec::new(), Vec::new());
        for (i, s) in sets.iter_mut().enumerate() {
            notes.append(&mut s.files.notes);
            s.data = db::load_all(&s.files, &mut notes);
            let list = car_list(&s.files);
            let game = game_tag(s.title, &s.files, &list);
            if s.data.is_empty() && !list.is_empty() {
                notes.push(format!("{game}: no gamedb.slt with car data: wheels cannot be placed"));
            }
            cars.extend(list.into_iter().map(|(key, name)| {
                let id = if game == "FM2" { name.clone() } else { format!("{name}_{}", game.to_lowercase()) };
                Car { key, name, id, set: i, game }
            }));
        }
        cars.sort_by_key(|c| c.id.to_lowercase());
        if cars.is_empty() {
            bail!("no cars found (looked for Media/cars/*.zip and car folders). Track and other packs have none");
        }
        Ok(Library { sets, cars, notes })
    }

    /// A car by its id, or by the game's own name when only one opened game has it.
    pub fn find(&self, name: &str) -> Option<&Car> {
        self.cars.iter().find(|c| c.id.eq_ignore_ascii_case(name)).or_else(|| {
            let mut all = self.cars.iter().filter(|c| c.name.eq_ignore_ascii_case(name));
            all.next().filter(|_| all.next().is_none())
        })
    }

    fn files(&self, car: &Car) -> &Files {
        &self.sets[car.set].files
    }

    pub fn data(&self, car: &Car) -> Option<&CarData> {
        self.sets[car.set].data.get(&car.name.to_lowercase())
    }

    /// Writes the car in the wanted colours and, when the game lists its factory colours, `<car>.paints.toml`.
    pub fn export(&self, car: &Car, out: &Path, opt: &Options) -> Result<Report> {
        let list = self.data(car).map(|d| d.paints.clone()).unwrap_or_default();
        let names = paint::names(&list);
        let file = |i: usize| format!("{}_{}_{}", car.id, i + 1, names[i].to_lowercase().replace(' ', "_"));
        let mut rep = match opt.paint {
            Paints::White | Paints::All => self.export_one(car, out, opt, None, &car.id)?,
            Paints::Custom(rgb) => {
                let p = Paint { rgb, ..Default::default() };
                self.export_one(car, out, opt, Some(&p), &format!("{}_{rgb:06x}", car.id))?
            }
            Paints::Factory(n) => {
                let p = list.get(n - 1).with_context(|| format!("this car has {} factory colours", list.len()))?;
                let mut r = self.export_one(car, out, opt, Some(p), &file(n - 1))?;
                r.paints.push(names[n - 1].clone());
                r
            }
        };
        if opt.paint == Paints::All {
            for (i, p) in list.iter().enumerate() {
                self.export_one(car, out, opt, Some(p), &file(i))?;
                rep.paints.push(names[i].clone());
            }
        }
        if !list.is_empty() {
            std::fs::write(out.join(format!("{}.paints.toml", car.id)), paint::toml(&car.id, &list))?;
        }
        Ok(rep)
    }

    fn export_one(&self, car: &Car, out: &Path, opt: &Options, paint: Option<&Paint>, file: &str) -> Result<Report> {
        let zip = self.files(car).archive(&car.key).context("car file is gone")??;
        let mut rep = Report::default();
        let mut models: Vec<(Place, Model)> = Vec::new();
        let mut brakes: Vec<(String, Model)> = Vec::new();
        for e in &zip.entries {
            let n = e.name.to_lowercase();
            if !n.ends_with(".carbin") || n.contains("stripped_") || n.contains('/') {
                continue;
            }
            let m = match zip.read(e).and_then(|d| Model::parse(&d)) {
                Ok(m) => m,
                Err(x) => {
                    rep.warnings.push(format!("{}: {x:#}", e.name));
                    continue;
                }
            };
            if m.kind == Kind::Brake {
                if let Some(c) = ["lf", "rf", "lr", "rr"].iter().find(|c| n.contains(&format!("{c}_lod0"))) {
                    brakes.push((c.to_string(), m));
                }
            } else if m.kind == Kind::Body {
                let place = if n.contains("_cockpit") { Place::Cockpit } else if n.contains("_lod0") { Place::Lod0 } else { Place::Main };
                models.push((place, m));
            }
        }
        let game = models.first().context("no readable car model in the zip")?.1.game;
        rep.game = game.name().into();
        let has0 = models.iter().any(|(p, _)| *p == Place::Lod0);
        let lod = if opt.lod == 0 && !has0 { 1 } else { opt.lod };
        rep.lod = lod;
        // the close-up files first, then whatever only the main file has
        models.sort_by_key(|(p, _)| match p { Place::Lod0 => 0, Place::Cockpit => 1, _ => 2 });
        let mut chosen: Vec<(Place, &Part, u32)> = Vec::new();
        let mut have = HashSet::new();
        for (place, m) in &models {
            if lod > 0 && *place != Place::Main {
                continue;
            }
            let want = if *place == Place::Main { lod.max(1) } else { 0 };
            for p in &m.parts {
                let lods: BTreeSet<u32> = p.meshes.iter().filter(|m| !m.tris.is_empty()).map(|m| m.lod).collect();
                let Some(l) = lods.iter().copied().filter(|l| *l <= want).max().filter(|l| *l == want) else { continue };
                if p.name.eq_ignore_ascii_case("wheel") || !have.insert(p.name.to_lowercase()) {
                    continue;
                }
                chosen.push((*place, p, l));
            }
        }
        rep.kits = kits(chosen.iter().map(|c| c.1.name.as_str()));
        let keep = pick_variant(chosen.iter().map(|c| c.1.name.as_str()).collect(), &opt.variant);
        let parts = skip_parts(&chosen.iter().map(|c| c.1.name.as_str()).collect::<Vec<_>>(), opt.raised);
        chosen.retain(|c| !parts.contains(&c.1.name) && !stub(c.1) && keep.contains(&c.1.name) && !gauge_copy(&c.1.name) && (opt.interior || !interior_part(&c.1.name)));
        if chosen.is_empty() {
            bail!("the car has no geometry at LOD {lod}");
        }

        let data = self.data(car);
        let placed = data.filter(|d| d.wheelbase > 0.5 && d.track_outer[0] > 0.5 && d.tire[0][2] > 5.0);
        // Game frame: +Y up, nose at -Z. glTF for the Revisited games: nose at +Z, ground at 0, origin mid-wheelbase.
        let (cz, ground) = placed.map_or((0.0, 0.0), |d| (d.center_z, -(d.ride_height[0] + d.ride_height[1]) / 2.0));
        let frame = |p: [f32; 3]| [-p[0], p[1] - ground, -(p[2] - cz)];
        let turn = |n: [f32; 3]| [-n[0], n[1], -n[2]];

        let mut b = Builder { glb: Glb::new(), files: self.files(car), game, mats: HashMap::new(), images: HashMap::new(), raw: opt.raw_names, paint: paint.cloned(), tint: None, lo: [f32::MAX; 3], hi: [f32::MIN; 3], tris: 0 };
        for (place, part, l) in &chosen {
            b.part(&part.name, part, *l, &zip, *place, &|v| (frame(v.pos), turn(v.normal)), false, &|_| true);
        }
        rep.parts = chosen.len();
        if opt.wheels {
            match placed {
                Some(d) => {
                    if let Err(e) = self.wheels(car, d, &mut b, &brakes, &zip, lod, opt.brakes, &frame) {
                        rep.warnings.push(format!("wheels: {e:#}"));
                    }
                }
                None => rep.warnings.push("wheels left out: the game database has no measurements for this car".into()),
            }
        }
        rep.size = [0, 1, 2].map(|i| b.hi[i] - b.lo[i]);
        rep.triangles = b.tris;
        rep.wheelbase = placed.map_or(0.0, |d| d.wheelbase);
        let extras = json!({"source": game.name(), "car": car.name, "lod": lod, "variant": opt.variant, "paint": paint.map(|p| format!("#{:06X}", p.rgb)), "wheelbase_m": rep.wheelbase,
            "note": "Extracted from a game disc for personal use. The model belongs to the game's owners."});
        let bytes = b.glb.finish(&car.name, extras)?;
        std::fs::create_dir_all(out)?;
        rep.path = out.join(format!("{file}.glb"));
        std::fs::write(&rep.path, bytes).with_context(|| format!("writing {}", rep.path.display()))?;
        Ok(rep)
    }

    #[allow(clippy::too_many_arguments)]
    fn wheels(&self, car: &Car, d: &CarData, b: &mut Builder, brakes: &[(String, Model)], car_zip: &Zip, lod: u32, with_brakes: bool, frame: &dyn Fn([f32; 3]) -> [f32; 3]) -> Result<()> {
        let name = d.wheel.clone().unwrap_or_else(|| car.name.clone());
        let zip = self.files(car).archive(&format!("wheels/{name}")).with_context(|| format!("wheel {name} is not in the opened files (a DLC car may need the game disc opened too)"))??;
        let e = zip.entries.iter().find(|e| e.name.to_lowercase().ends_with(".carbin") && !e.name.to_lowercase().contains("stripped")).context("no wheel model")?;
        let model = Model::parse(&zip.read(e)?)?;
        let part = model.parts.iter().find(|p| p.name.eq_ignore_ascii_case("wheel")).or(model.parts.first()).context("empty wheel model")?;
        let lods: BTreeSet<u32> = part.meshes.iter().map(|m| m.lod).collect();
        let rim_lod = if lods.contains(&lod) { lod } else { *lods.iter().find(|l| **l >= 1).unwrap_or(&1) };
        let tire_lod = rim_lod.max(1);
        let is_tire = |m: &str| material::look(m) == Look::Tire;
        // the tyre as modelled, and the rim inside it
        let tire_r = reach(part, tire_lod, &|m| is_tire(m), None).or_else(|| reach(part, tire_lod, &|m| !material::hidden(m), None)).unwrap_or((0.3, -0.1, 0.1));
        let rim1 = reach(part, tire_lod, &|m| !is_tire(m) && !material::hidden(m), None).unwrap_or(tire_r);
        // LOD 0 rims are stored at a 15 inch reference with a morph to the largest size
        let mut close = None;
        if rim_lod == 0 && part.morph0.len() == part.verts0.len() && !part.morph0.is_empty() {
            let a = reach(part, 0, &|m| !material::hidden(m), None).map_or(0.0, |r| r.0);
            let c = reach(part, 0, &|m| !material::hidden(m), Some(&part.morph0)).map_or(0.0, |r| r.0);
            if c > a + 0.005 {
                let t = (rim1.0 - a) / (c - a);
                let mut p = clone_shape(part);
                for (v, m) in p.verts0.iter_mut().zip(&part.morph0) {
                    for i in 0..3 {
                        v.pos[i] += (m[i] - v.pos[i]) * t;
                    }
                }
                close = Some(p);
            }
        }
        let rim_part = close.as_ref().unwrap_or(part);
        // the innermost point of the spokes in front of the brakes
        let spokes = {
            let buf = rim_part.buffer(rim_lod);
            let r = rim1.0 * 0.25..rim1.0 * 0.7;
            rim_part.meshes.iter().filter(|m| m.lod == rim_lod && !is_tire(&m.material) && !material::hidden(&m.material) && !m.material.eq_ignore_ascii_case("inner_rim"))
                .flat_map(|m| m.tris.iter().flatten()).map(|i| &buf[*i as usize].pos).filter(|p| r.contains(&p[1].hypot(p[2])))
                .map(|p| p[0]).fold(tire_r.1, f32::max)
        };
        let mut missing = BTreeSet::new();
        for (axle, side, tag) in [(0, -1.0f32, "FL"), (0, 1.0, "FR"), (1, -1.0, "RL"), (1, 1.0, "RR")] {
            let width = d.tire[axle][0] / 1000.0;
            let radius = d.tire_radius(axle);
            let rim = (d.tire[axle][2] * 0.0127 + 0.018).min(radius * 0.97);
            let center = [side * (d.track_outer[axle] - width) / 2.0, radius - d.ride_height[axle], d.center_z + if axle == 0 { -d.wheelbase } else { d.wheelbase } / 2.0];
            let (mx, sx) = ((tire_r.1 + tire_r.2) / 2.0, width / (tire_r.2 - tire_r.1).max(0.01));
            // Modelled with the outer face at -X (every FM2 and Horizon wheel), the left side of the car;
            // the right side is the same wheel turned round, so logos stay readable.
            let shape = |v: &Vertex| {
                let r = (v.pos[1] * v.pos[1] + v.pos[2] * v.pos[2]).sqrt();
                let to = if r <= rim1.0 { r * rim / rim1.0 } else { rim + (r - rim1.0) * (radius - rim) / (tire_r.0 - rim1.0).max(0.001) };
                let k = if r > 1e-5 { to / r } else { 1.0 };
                let p = [(v.pos[0] - mx) * sx * -side + center[0], v.pos[1] * k + center[1], v.pos[2] * k * -side + center[2]];
                let n = norm([v.normal[0] / sx * -side, v.normal[1], v.normal[2] * -side]);
                (frame(p), [-n[0], n[1], -n[2]])
            };
            b.part(&format!("rim_{tag}"), rim_part, rim_lod, &zip, Place::Wheel(rim_lod), &shape, false, &|m| !is_tire(m));
            b.part(&format!("tire_{tag}"), part, tire_lod, &zip, Place::Wheel(tire_lod), &shape, false, &|m| is_tire(m));
            if !with_brakes {
                continue;
            }
            if brakes.is_empty() {
                // FM2: the game's generic discs and calipers, by the car's stock brakes. Outer face at -X like the wheels.
                let Some(k) = &d.brakes[axle] else { continue };
                let behind = -(spokes - mx) * sx; // how far out the spokes' backs are
                let shift = (CALIPER_OUT - behind).clamp(0.0, 0.08);
                let drum = k.kind == "drum";
                let disc_r = k.size as f32 * 0.0127;
                for (what, kind) in [("brake_disc", k.kind.clone()), ("caliper", format!("caliper_{}", k.pistons))] {
                    if drum && what == "caliper" {
                        continue;
                    }
                    let Some(m) = generic_brake(self.files(car), k.size, &kind) else {
                        missing.insert(format!("{}_{kind}", k.size));
                        continue;
                    };
                    let turn = if what == "caliper" { -k.angle } else { 0.0 };
                    let (sin, cos) = turn.sin_cos();
                    let put = |v: &Vertex| {
                        let rot = |p: [f32; 3]| [p[0] * -side, p[1] * cos - p[2] * sin, p[1] * sin + p[2] * cos];
                        let (p, n) = (rot([v.pos[0] + shift, v.pos[1], v.pos[2]]), rot(v.normal));
                        (frame([0, 1, 2].map(|i| p[i] + center[i])), [-n[0], n[1], -n[2]])
                    };
                    b.tint = (what == "caliper").then_some(k.color);
                    for mut p in m.parts {
                        // the disc files carry a large dark plate that stops the player seeing through the wheel
                        let far: Vec<bool> = p.verts.iter().map(|v| v.pos[1].hypot(v.pos[2]) > disc_r * 1.3).collect();
                        let lod = p.meshes.iter().map(|m| m.lod).min().unwrap_or(1);
                        if what == "brake_disc" {
                            p.meshes.iter_mut().for_each(|m| m.tris.retain(|t| t.iter().all(|i| !far[*i as usize])));
                        }
                        b.part(&format!("{what}_{tag}"), &p, lod, car_zip, Place::Brake, &put, side > 0.0, &|_| true);
                    }
                    b.tint = None;
                }
                continue;
            }
            let corner = ["lf", "rf", "lr", "rr"][axle * 2 + (side > 0.0) as usize];
            for (_, m) in brakes.iter().filter(|(c, _)| c == corner) {
                for p in &m.parts {
                    let kind = if p.name.to_lowercase().contains("caliper") { "caliper" } else { "brake_disc" };
                    let put = |v: &Vertex| (frame([0, 1, 2].map(|i| v.pos[i] + center[i])), [-v.normal[0], v.normal[1], -v.normal[2]]);
                    b.part(&format!("{kind}_{tag}"), p, 0, car_zip, Place::Brake, &put, false, &|_| true);
                }
            }
        }
        if !missing.is_empty() {
            bail!("no brake model for {}", missing.into_iter().collect::<Vec<_>>().join(", "));
        }
        Ok(())
    }
}

/// `brakes/12_rotor_steel.rmb.carbin`, or the nearest size there is.
fn generic_brake(files: &Files, size: u32, kind: &str) -> Option<Model> {
    [0i32, -1, 1, -2, 2].iter().find_map(|d| {
        let data = files.read(&format!("brakes/{}_{kind}.rmb.carbin", size as i32 + d))?.ok()?;
        Model::parse(&data).ok()
    })
}

/// How far the generic calipers stand out from the wheel's middle plane, with a little air.
const CALIPER_OUT: f32 = 0.032;

/// Largest radius and the x range of the vertices the wanted materials use.
fn reach(p: &Part, lod: u32, want: &dyn Fn(&str) -> bool, other: Option<&[[f32; 3]]>) -> Option<(f32, f32, f32)> {
    let buf = p.buffer(lod);
    let mut r = (0.0f32, f32::MAX, f32::MIN);
    for m in p.meshes.iter().filter(|m| m.lod == lod && want(&m.material)) {
        for &i in m.tris.iter().flatten() {
            let v = other.map_or(buf[i as usize].pos, |o| o[i as usize]);
            r = (r.0.max((v[1] * v[1] + v[2] * v[2]).sqrt()), r.1.min(v[0]), r.2.max(v[0]));
        }
    }
    (r.0 > 0.0).then_some(r)
}

fn clone_shape(p: &Part) -> Part {
    let meshes = p.meshes.iter().filter(|m| m.lod == 0)
        .map(|m| crate::carbin::Mesh { material: m.material.clone(), lod: 0, tris: m.tris.clone(), uv: m.uv }).collect();
    Part { name: p.name.clone(), origin: p.origin, verts: vec![], verts0: p.verts0.clone(), morph0: vec![], meshes }
}

// --------------------------------------------------------------------------------------------- part choice

/// `bumperFrace` -> (`bumperF`, `race`), `skirtLb` -> (`skirtL`, `b`).
fn split_variant(n: &str) -> Option<(&str, &str)> {
    if let Some(b) = n.strip_suffix("race") {
        return (!b.is_empty()).then_some((b, "race"));
    }
    let c = n.chars().last()?;
    (c.is_ascii_lowercase() && n.len() > 1).then(|| n.split_at(n.len() - 1))
}

/// Part name -> (family, suffix) for the parts that belong to a body kit family. A letter is a kit when the stock
/// part (`bumperFa`, or `taillightL` for `taillightLd`) is there, or when the part is one kits replace: many cars
/// have aftermarket skirts and wings only.
fn families<'a>(names: &[&'a str]) -> BTreeMap<&'a str, (String, &'a str)> {
    let lower: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    names.iter().filter_map(|n| {
        let (base, suffix) = split_variant(n)?;
        let b = base.to_lowercase();
        let kit = suffix == "a" || suffix == "race" || lower.contains(&b) || lower.contains(&format!("{b}a"))
            || ["skirtl", "skirtr", "wing", "bumperf", "bumperr", "hood", "taillightl", "taillightr", "glassltl", "glassrtl"].iter().any(|k| b.ends_with(k));
        (kit && !["interior", "antenna"].contains(&n.to_lowercase().as_str())).then_some((*n, (b, suffix)))
    }).collect()
}

fn kits<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let names: Vec<&str> = names.collect();
    let set: BTreeSet<String> = families(&names).values().filter(|f| f.1 != "a").map(|f| f.1.to_string()).collect();
    set.into_iter().collect()
}

fn pick_variant(names: Vec<&str>, want: &str) -> HashSet<String> {
    let want = if want.eq_ignore_ascii_case("stock") { "a".to_string() } else { want.to_lowercase() };
    let fam = families(&names);
    names.iter().filter(|n| match fam.get(*n) {
        // a stock part without the `a`: hidden by its replacement in the wanted kit
        None => !fam.values().any(|(b, s)| *b == n.to_lowercase() && *s == want),
        Some((base, suffix)) => {
            let there = fam.values().any(|(b, s)| b == base && *s == want);
            *suffix == if there { want.as_str() } else { "a" }
        }
    }).map(|n| n.to_string()).collect()
}

/// Parts the artists left out on purpose, race plexiglass over the normal window, and one of each up / down pair.
fn skip_parts(names: &[&str], raised: bool) -> HashSet<String> {
    let lower: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let (want, other) = if raised { ("up", "down") } else { ("down", "up") };
    names.iter().filter(|n| {
        let n = n.to_lowercase();
        ["exclude", "remove", "xxx", "original_", "old_"].iter().any(|p| n.starts_with(p)) || n.contains("damage_")
            || n.strip_prefix("lexan").is_some_and(|r| lower.contains(&format!("glass{r}")) || lower.contains(&format!("glass{}", r.trim_end_matches('b'))))
            || n.strip_suffix(other).is_some_and(|b| lower.contains(&format!("{b}{want}")))
    }).map(|n| n.to_string()).collect()
}

/// A leftover of a few vertices with no usable place (its bounds are empty).
fn stub(p: &Part) -> bool {
    !p.origin.iter().all(|v| v.abs() < 100.0)
}

/// speed_min / _mid / _max mark a needle's travel: keep the first only.
fn gauge_copy(n: &str) -> bool {
    let n = n.to_lowercase();
    n.ends_with("_mid") || n.ends_with("_max")
}

fn interior_part(n: &str) -> bool {
    let n = n.to_lowercase();
    n.starts_with("interior") || n.starts_with("seat") || n.starts_with("steering") || n.starts_with("cage") || n.ends_with("_min")
}

// --------------------------------------------------------------------------------------------- meshes and materials

struct Builder<'a> {
    glb: Glb,
    files: &'a Files,
    game: Game,
    mats: HashMap<(String, Place2), usize>,
    images: HashMap<String, Option<Image>>,
    raw: bool,
    paint: Option<Paint>,
    /// colour of the caliper being added
    tint: Option<u32>,
    lo: [f32; 3],
    hi: [f32; 3],
    tris: usize,
}

/// Which side of the paint mask a surface is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layer {
    /// The whole surface, or the triangles with paint only.
    Whole,
    Trim,
    /// Triangles with paint and trim are drawn twice, each cut out where the other shows.
    PaintCut,
    TrimCut,
}

impl Layer {
    fn suffix(self) -> &'static str {
        match self {
            Layer::Whole => "",
            Layer::Trim => "_trim",
            Layer::PaintCut => "_paintcut",
            Layer::TrimCut => "_trimcut",
        }
    }
}

/// The material set a place uses.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place2 {
    Main,
    Close,
    Cockpit,
    Wheel,
    WheelClose,
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn part(&mut self, name: &str, p: &Part, lod: u32, zip: &Zip, place: Place, map: &dyn Fn(&Vertex) -> ([f32; 3], [f32; 3]), flip: bool, want: &dyn Fn(&str) -> bool) {
        let buf = p.buffer(lod);
        let mut groups: BTreeMap<String, Geometry> = BTreeMap::new();
        for m in p.meshes.iter().filter(|m| m.lod == lod && !m.tris.is_empty() && !material::hidden(&m.material) && want(&m.material)) {
            let g = groups.entry(m.material.clone()).or_default();
            let mut seen: HashMap<u32, u32> = HashMap::new();
            for t in &m.tris {
                let mut t = *t;
                if flip {
                    t.swap(1, 2);
                }
                for i in t {
                    let at = *seen.entry(i).or_insert_with(|| {
                        let v = &buf[i as usize];
                        let (pos, normal) = map(v);
                        for a in 0..3 {
                            self.lo[a] = self.lo[a].min(pos[a]);
                            self.hi[a] = self.hi[a].max(pos[a]);
                        }
                        g.pos.push(pos);
                        g.normal.push(normal);
                        g.uv.push([v.uv[0][0] * m.uv[0][1] + m.uv[0][0], v.uv[0][1] * m.uv[0][3] + m.uv[0][2]]);
                        g.pos.len() as u32 - 1
                    });
                    g.index.push(at);
                }
            }
        }
        let mut prims: Vec<Value> = Vec::new();
        for (mat, g) in &groups {
            self.tris += g.index.len() / 3;
            for (layer, g) in self.paint_layers(mat, g, zip, place) {
                let id = self.material(mat, layer, zip, place);
                prims.push(self.glb.primitive(&g, id));
            }
        }
        if !prims.is_empty() {
            self.glb.node(name, prims);
        }
    }

    /// Splits a painted surface along the texture's paint mask. The Revisited games tint all of a paint material, so
    /// badges, lettering and trim drawn on the body need a material of their own.
    fn paint_layers(&mut self, name: &str, g: &Geometry, zip: &Zip, place: Place) -> Vec<(Layer, Geometry)> {
        let whole = |g: &Geometry| vec![(Layer::Whole, g.clone())];
        if material::look(name) != Look::Paint {
            return whole(g);
        }
        let Some((_, img)) = self.texture(name, zip, place) else { return whole(g) };
        if !img.has_paint_mask() {
            return whole(g);
        }
        let (mut paint, mut trim, mut both) = (vec![], vec![], vec![]);
        for t in g.index.chunks_exact(3) {
            match img.paint_under([0, 1, 2].map(|i| g.uv[t[i] as usize])) {
                (true, true) => both.extend_from_slice(t),
                (false, true) => trim.extend_from_slice(t),
                _ => paint.extend_from_slice(t),
            }
        }
        [(Layer::Whole, &paint), (Layer::Trim, &trim), (Layer::PaintCut, &both), (Layer::TrimCut, &both)]
            .into_iter().filter(|(_, i)| !i.is_empty()).map(|(l, i)| {
                let mut g = g.subset(i);
                if l == Layer::TrimCut {
                    // a hair above the paint: ray tracers (Blender's Cycles) skip one of two surfaces in the same place
                    for (p, n) in g.pos.iter_mut().zip(&g.normal) {
                        (0..3).for_each(|a| p[a] += n[a] * 0.0003);
                    }
                }
                (l, g)
            }).collect()
    }

    /// The first texture there is for a material, in the car's paint: (file without extension, picture).
    fn texture(&mut self, name: &str, zip: &Zip, place: Place) -> Option<(String, Image)> {
        let mut files = material::textures(name, self.game, place);
        if let Some(own) = self.paint.as_ref().and_then(|p| p.texture.as_ref()) {
            // some colours come with their own body texture (stripes, a second tone)
            let swaps: Vec<_> = files.iter().filter(|f| f.0.starts_with("nodamage")).map(|f| (f.0.replace("nodamage", own), f.1)).collect();
            files.splice(0..0, swaps);
        }
        files.into_iter().find_map(|(file, shared)| Some((file.trim_end_matches(".xds").to_string(), self.image(&file, shared, zip)?.clone())))
    }

    fn image(&mut self, file: &str, shared: bool, zip: &Zip) -> Option<&Image> {
        let key = format!("{}{file}", if shared { "shared/" } else if zip.find("wheel.xds").is_some() { "wheel/" } else { "" });
        if !self.images.contains_key(&key) {
            let raw = if shared {
                // FM2, FM3: a loose folder; FM4, Horizon: Shared.zip
                self.files.read(&format!("cars/shared/{file}")).and_then(Result::ok).or_else(|| {
                    let z = Zip::parse(self.files.read("cars/shared.zip")?.ok()?).ok()?;
                    let e = z.find(file)?;
                    z.read(e).ok()
                })
            } else {
                zip.find(file).and_then(|e| zip.read(e).ok())
            };
            self.images.insert(key.clone(), raw.and_then(|d| Image::from_xds(&d).ok()));
        }
        self.images[&key].as_ref()
    }

    fn material(&mut self, name: &str, layer: Layer, zip: &Zip, place: Place) -> usize {
        let set = match place {
            Place::Main => Place2::Main,
            Place::Lod0 | Place::Brake => Place2::Close,
            Place::Cockpit => Place2::Cockpit,
            Place::Wheel(0) => Place2::WheelClose,
            Place::Wheel(_) => Place2::Wheel,
        };
        let cache = self.tint.map_or(name.to_string(), |t| format!("{name}#{t:06x}")) + layer.suffix();
        if let Some(i) = self.mats.get(&(cache.clone(), set)) {
            return *i;
        }
        let trim = matches!(layer, Layer::Trim | Layer::TrimCut);
        let look = if trim { Look::Plain } else { material::look(name) };
        let cut_ok = look == Look::Grille || name.eq_ignore_ascii_case("badge2");
        let mut tex = None;
        if let Some((file, mut img)) = self.texture(name, zip, place) {
            let layered = matches!(layer, Layer::PaintCut | Layer::TrimCut);
            if layer == Layer::PaintCut {
                img = img.inverted_alpha();
            }
            // badges are patches over the paint, clear round the lettering
            let decal = name.to_lowercase().starts_with("badge") && img.has_paint_mask();
            let cut = layered || decal || (cut_ok && img.has_cutout());
            if let Ok(png) = img.png(cut) {
                tex = Some((file + if layered { layer.suffix() } else { "" }, png, cut));
            }
        }
        let (mut color, mut metallic, mut rough) = material::surface(look, name, tex.is_some());
        if let (Look::Paint, Some(p)) = (look, &self.paint) {
            let [r, g, b] = paint::linear(p.rgb);
            color = [r, g, b, 1.0];
            if p.metallic {
                (metallic, rough) = (0.35, 0.3);
            }
        }
        if let Some(t) = self.tint {
            let [r, g, b] = paint::linear(t);
            (color, metallic, rough) = ([r, g, b, 1.0], 0.1, 0.35);
        }
        let mut out = match layer {
            Layer::Whole | Layer::PaintCut if self.raw => name.to_string(),
            Layer::Whole | Layer::PaintCut => material::role_name(name),
            _ => material::role_name(name).replace("paint_", "trim_"),
        };
        if matches!(layer, Layer::PaintCut | Layer::TrimCut) {
            out += "_edge";
        }
        if matches!(place, Place::Wheel(_)) && !out.contains("rim") && !out.contains("tire") {
            out = format!("{out}_rim");
        }
        if set == Place2::Cockpit {
            out += "_cockpit";
        }
        let mut m = json!({"name": out, "extras": {"forza_material": name},
            "pbrMetallicRoughness": {"baseColorFactor": color, "metallicFactor": metallic, "roughnessFactor": rough}});
        if color[3] < 1.0 {
            m["alphaMode"] = json!("BLEND");
        }
        if let Some((file, png, cut)) = tex {
            let key = format!("{file}{}", if cut { "_alpha" } else { "" });
            let t = match self.mats.get(&(format!("tex:{key}"), set)) {
                Some(t) => *t,
                None => {
                    let t = self.glb.texture(&key, &png);
                    self.mats.insert((format!("tex:{key}"), set), t);
                    t
                }
            };
            m["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": t});
            if cut {
                m["alphaMode"] = json!("MASK");
                m["doubleSided"] = json!(layer == Layer::Whole);
            }
        }
        self.glb.materials.push(m);
        let i = self.glb.materials.len() - 1;
        self.mats.insert((cache, set), i);
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants() {
        let n = vec!["body", "bumperFa", "bumperFb", "bumperFrace", "wingrace", "hooda", "trunk", "glassLF", "skirtLa", "skirtLc"];
        let s = pick_variant(n.clone(), "stock");
        for p in ["body", "bumperFa", "hooda", "trunk", "glassLF", "skirtLa"] {
            assert!(s.contains(p), "{p}");
        }
        assert_eq!(s.len(), 6);
        let r = pick_variant(n.clone(), "race");
        assert!(r.contains("bumperFrace") && r.contains("wingrace") && r.contains("skirtLa") && !r.contains("bumperFa"));
        assert_eq!(kits(n.into_iter()), ["b", "c", "race"]);
        // no stock skirt or wing: nothing; a kit lamp replaces the plain one
        let n = vec!["body", "skirtLb", "wingd", "taillightL", "taillightLd", "glassLF", "mirrorL", "antenna"];
        assert_eq!(pick_variant(n.clone(), "stock").len(), 5);
        let d = pick_variant(n, "d");
        assert!(d.contains("taillightLd") && d.contains("wingd") && !d.contains("taillightL") && !d.contains("skirtLb"));
    }

    #[test]
    fn left_out_parts() {
        let n = ["headlightLup", "headlightLdown", "glassF", "lexanF", "lexanRR", "exclude_bumperFrameF", "wingUp", "body"];
        let s = skip_parts(&n, false);
        assert!(s.contains("headlightLup") && s.contains("lexanF") && s.contains("exclude_bumperFrameF"));
        assert_eq!(s.len(), 3);
        assert!(skip_parts(&n, true).contains("headlightLdown"));
    }
}
