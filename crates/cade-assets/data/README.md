# Bundled unit→sprite table

`unit_sprites.tsv` maps a game unit/building id (as used in replay commands,
e.g. 83 = Villager) to the base name of its standing-graphic `.sld` sprite.
Embedded into `cade-assets` at build time (`src/sprites.rs`).

## Provenance

Generated from the game's genie data (same `datdump` tool as the name tables —
see `tools/datdump/`):

1. For each `Civs[*].Units[]`, read `StandingGraphic.first` (its idle graphic id).
2. Look up that id in `Graphics[]` and read `Graphic.FileName` — the sprite's
   base name (e.g. `u_vil_male_villager_idleA_x1`).
3. Keep rows whose file name exists as a `.sld` under
   `resources/_common/drs/graphics/`.

2205 of 2642 units resolve. The rest are projectiles, abstract/placeholder
units with no standing sprite, or legacy entries whose graphics are not `.sld`.

Validated: 83 → `u_vil_male_villager_idleA_x1`, 70 → `b_dark_house_age1_x1`,
38 → `u_cav_knight_idleC_x1`, etc.
