# Forza Car Export

Exports cars from the Xbox 360 Forza games (Motorsport 2, 3, 4, Horizon 1, 2) to GLB, as source models for
GT3 Revisited and GT4 Revisited car mods. Written in Rust for Linux, Windows and macOS. Needs no Xbox SDK files.

Work in progress. No game data is included: you need your own copy of the games.

Builds run on GitHub Actions only, with `sccache` as the compiler cache: Linux on every push, Windows and macOS on a
`v*` tag or a manual run with "all platforms" ticked.

## Licence and credits

GPL-3.0. The file formats follow [ForzaStudio EVO](https://github.com/gandaina/ForzaStudio-EVO) (GPL-3.0) by FMdangaina,
derived from Forza Studio 4.6, Copyright (C) 2012 Mike Davis (MIT), with the carbin object tree by Draff.
