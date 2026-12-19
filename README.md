# Forza Car Export

Exports cars from the Xbox 360 Forza games (Motorsport 2, 3, 4, Horizon 1, 2) to GLB, as source models for
GT3 Revisited and GT4 Revisited car mods. Written in Rust for Linux, Windows and macOS. Needs no Xbox SDK files.

No game data is included: you need your own copy of the games.

## Use

Start `forza-car-export` for the window: open a disc image (.iso) or a game folder, tick cars, Export. Or:

```
forza-car-export list   "Forza Motorsport 2.iso"
forza-car-export export "Forza Motorsport 2.iso" --car fer_f40_87 -o out [--kit race] [--lod 1] [--no-interior]
```

DLC packages (the long file names without an ending) open as they are. Give the game's disc too, since DLC cars use
wheels, brakes and textures from it: `forza-car-export list "Forza Motorsport 2.iso" 59C9301E...`. In the window, pick both files.
A downloaded `.zip` with the package inside opens too, without unpacking it.

Discs of different games can be open together. Each game keeps to its own database, wheels and textures, and cars from every game
but Motorsport 2 get an ending, also in the file names: `fer_f40_87` is Motorsport 2's, `fer_f40_87_fm4` Motorsport 4's.

Each GLB holds the whole car: one object per part, wheels in place (`rim_FL`, `tire_FL`...), textures embedded, metres,
ground at 0, nose at +Z (`front = "-y"` for carkit). Materials get names whose words GT3R and GT4R
read as roles (`paint_`, `glass_`, `tail_`...); the game's own name is in the material's extras.

Only what the game itself paints is named `paint_`: Forza's own paint mask splits badges, vents and trim off as `trim_bdy`
(`*_edge` are the triangles that hold both, as cut-outs), so a new colour in the Revisited games leaves them alone.

By default a car is written in plain white (`<car>.glb`, for the Revisited games, which add the paint themselves) and once per
factory colour (`<car>_1_blue.glb`...). `<car>.paints.toml` holds those colours as carkit's `[paints]` table. `--color` picks
one. Brake discs and calipers follow the car's stock size, type, caliper angle and caliper colour from the game's database.

## Tested

| Game | State |
| --- | --- |
| Forza Motorsport 2 | disc image: all 310 cars export; 4 looked at in Blender. 3 aftermarket wheels do not read. |
| Forza Horizon | extracted folder: 7 cars exported, not looked at yet |
| Motorsport 2 DLC | all four car packs, both the LIVE and the PIRS copies: September (11 cars), December (11), March / February (13), Nissan Tournament / Nissan and Peugeot (4). All 39 cars export without warnings; 21 looked at in Blender. Limited Edition Cars and the Pre-Order Car only unlock cars already on the disc; Motegi and Road America are tracks |
| Forza Motorsport 4 | disc 1: all 312 cars and their wheels read; a few exported and looked at in Blender |
| Motorsport 4 DLC | all 15 car packs, the Porsche Expansion included: all 176 cars export without warnings; 13 looked at in Blender |
| Forza Horizon 2 | disc image: all 215 cars and their wheels read; 2 exported and looked at in Blender |
| Forza Motorsport 3 | Ultimate Collection disc 1: all 310 cars read; 2 exported and looked at in Blender |
| Motorsport 3 DLC | all 16 car packs, 218 cars: every model reads, all exported without warnings, 14 looked at in Blender. The American, Asian and European Car Packs need disc 1, whose database holds their measurements; the other 13 packs open on their own. Some rear windows show a pattern instead of tinted glass |
| The DLC of Horizon 1 and Horizon 2 | written from the format notes, never run on real files |

Builds run on GitHub Actions only, with `sccache` as the compiler cache: Linux on every push, Windows and macOS on a
`v*` tag or a manual run with "all platforms" ticked.

## Licence and credits

GPL-3.0. The file formats follow [ForzaStudio EVO](https://github.com/gandaina/ForzaStudio-EVO) (GPL-3.0) by FMdangaina,
derived from Forza Studio 4.6, Copyright (C) 2012 Mike Davis (MIT), with the carbin object tree by Draff.
