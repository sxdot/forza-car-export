mod carbin;
mod rd;
mod zip;
use std::collections::BTreeMap;
fn main() -> anyhow::Result<()> {
    let verbose = std::env::var("V").is_ok();
    let (mut ok, mut bad) = (0, 0);
    let mut mats: BTreeMap<String, usize> = BTreeMap::new();
    for a in std::env::args().skip(1) {
        let z = match zip::Zip::parse(std::fs::read(&a)?) { Ok(z) => z, Err(e) => { println!("{a}: {e}"); continue } };
        for e in &z.entries {
            let d = match z.read(e) { Ok(d) => d, Err(x) => { println!("{a}: {x:#}"); bad += 1; continue } };
            if !e.name.to_lowercase().ends_with(".carbin") { continue }
            match carbin::Model::parse(&d) {
                Ok(m) => {
                    ok += 1;
                    if m.trailing != 0 { println!("{a} {}: {} trailing", e.name, m.trailing) }
                    if e.name.starts_with("stripped") { continue }
                    if verbose { println!("{} {:?} {:?} tire {:?}", e.name, m.game, m.kind, m.tire) }
                    for p in &m.parts {
                        let mut lods: BTreeMap<u32, usize> = BTreeMap::new();
                        for s in &p.meshes { *lods.entry(s.lod).or_default() += s.tris.len(); *mats.entry(s.material.clone()).or_default() += s.tris.len(); }
                        if verbose {
                            let b = p.buffer(*lods.keys().next().unwrap_or(&0));
                            let mut lo=[9f32;3]; let mut hi=[-9f32;3];
                            for v in b { for k in 0..3 { lo[k]=lo[k].min(v.pos[k]); hi[k]=hi[k].max(v.pos[k]); } }
                            println!("  {:22} org {:.3?} lo {:.2?} hi {:.2?} lods {:?} {}", p.name, p.origin, lo, hi, lods, p.meshes.iter().map(|m| m.material.as_str()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(","));
                        }
                    }
                }
                Err(x) => { bad += 1; println!("{a} {}: {x:#}", e.name) }
            }
        }
    }
    println!("ok {ok} bad {bad}");
    println!("{mats:?}");
    Ok(())
}
