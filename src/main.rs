mod carbin;
mod db;
mod export;
mod glb;
mod gui;
mod material;
mod paint;
mod rd;
mod vfs;
mod xds;
mod zip;

use anyhow::{bail, Context, Result};
use export::{Library, Options};
use std::path::PathBuf;

const HELP: &str = "\
Forza Car Export: cars from the Xbox 360 Forza games to GLB

  forza-car-export                         open the window
  forza-car-export list   <source>...
  forza-car-export export <source>... (--car NAME)... | --all  [-o FOLDER] [options]
  forza-car-export check  <source>...      read every car and wheel, report problems

<source>: a disc image (.iso), an extracted game folder, a DLC package or a car's .zip; several can be given,
          also of different games (cars then end in _fm4, _fh1...; Motorsport 2 has no ending).

  --lod N          level of detail: 0 closest (default; FM2 starts at 1) to 5
  --kit NAME       body kit: stock (default), race, b, c... (an export lists what the car has)
  --color WHICH    all (default: white plus one file per factory colour), white, a factory colour's number,
                   or any colour as RRGGBB. <car>.paints.toml lists the factory colours for carkit
  --no-brakes      leave out the discs and calipers
  --no-wheels      body only
  --no-interior    leave out the seats, dashboard and roll cage
  --raised         pop-up headlamps up (default: closed)
  --raw-names      keep the game's material names (default: names GT3R / GT4R understand)
";

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else { return gui::run() };
    let (mut sources, mut cars, mut all, mut out) = (Vec::<PathBuf>::new(), Vec::new(), false, PathBuf::from("."));
    let mut opt = Options::default();
    while let Some(a) = args.next() {
        let mut value = || args.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--car" => cars.push(value()?),
            "--all" => all = true,
            "-o" | "--out" => out = value()?.into(),
            "--lod" => opt.lod = value()?.parse().context("--lod needs a number")?,
            "--kit" => opt.variant = value()?,
            "--no-wheels" => opt.wheels = false,
            "--no-brakes" => opt.brakes = false,
            "--color" | "--colour" => opt.paint = paint::Paints::parse(&value()?).context("--color takes all, white, a number or RRGGBB")?,
            "--no-interior" => opt.interior = false,
            "--raised" => opt.raised = true,
            "--raw-names" => opt.raw_names = true,
            x if x.starts_with("--") => bail!("unknown option {x}\n\n{HELP}"),
            x => sources.push(x.into()),
        }
    }
    if sources.is_empty() || !matches!(command.as_str(), "list" | "export" | "check") {
        print!("{HELP}");
        return Ok(());
    }
    let lib = Library::open(&sources)?;
    for n in &lib.notes {
        eprintln!("note: {n}");
    }
    match command.as_str() {
        "list" => {
            for c in &lib.cars {
                match lib.data(c) {
                    Some(d) => println!("{:40} {} {} {}", c.id, c.game, d.year, c.make()),
                    None => println!("{:40} {}", c.id, c.game),
                }
            }
            eprintln!("{} cars", lib.cars.len());
        }
        "check" => check(&lib)?,
        _ => {
            let list: Vec<_> = if all {
                lib.cars.iter().collect()
            } else {
                if cars.is_empty() {
                    bail!("give --car NAME (see: forza-car-export list) or --all");
                }
                cars.iter().map(|n| lib.find(n).with_context(|| format!("no car named {n}"))).collect::<Result<_>>()?
            };
            let mut failed = 0;
            for c in list {
                match lib.export(c, &out, &opt) {
                    Ok(r) => {
                        println!("{}: {} LOD {}, {} parts, {} triangles, {:.2} x {:.2} x {:.2} m, wheelbase {:.3} m{}", r.path.display(), r.game, r.lod,
                            r.parts, r.triangles, r.size[2], r.size[0], r.size[1], r.wheelbase,
                            if r.kits.is_empty() { String::new() } else { format!(", kits: {}", r.kits.join(" ")) });
                        if !r.paints.is_empty() {
                            println!("  colours: {}", r.paints.join(", "));
                        }
                        for w in r.warnings {
                            println!("  warning: {w}");
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        println!("{}: FAILED: {e:#}", c.id);
                    }
                }
            }
            if failed > 0 {
                bail!("{failed} cars failed");
            }
        }
    }
    Ok(())
}

fn check(lib: &Library) -> Result<()> {
    let (mut ok, mut bad) = (0, 0);
    for files in lib.sets.iter().map(|s| &s.files) {
        // zips, and the folders content packs use instead
        let found = files.list(|k| (k.ends_with(".zip") || k.ends_with(".carbin")) && (k.contains("cars/") || k.contains("wheels/")) && !k.contains("audio"));
        let archives: std::collections::BTreeSet<String> = found.iter().filter_map(|(k, _)| k.strip_suffix(".zip").or_else(|| Some(k.rsplit_once('/')?.0))).map(String::from).collect();
        for k in archives {
            let Some(z) = files.archive(&k) else { continue };
            let z = match z {
                Ok(z) => z,
                Err(e) => {
                    bad += 1;
                    println!("{k}: {e:#}");
                    continue;
                }
            };
            for e in z.entries.iter().filter(|e| e.name.to_lowercase().ends_with(".carbin")) {
                match z.read(e).and_then(|d| carbin::Model::parse(&d)) {
                    Ok(m) if m.trailing == 0 => ok += 1,
                    Ok(m) => {
                        bad += 1;
                        println!("{k} {}: {} bytes not understood", e.name, m.trailing);
                    }
                    Err(x) => {
                        bad += 1;
                        println!("{k} {}: {x:#}", e.name);
                    }
                }
            }
        }
    }
    println!("{ok} models read, {bad} problems");
    Ok(())
}
