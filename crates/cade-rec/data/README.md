# Bundled name tables

`unit_names.tsv` and `tech_names.tsv` map AoE2:DE unit/building and technology
ids to display names. They are embedded into `cade-rec` at build time
(`src/names.rs`) so name lookups need no game files at runtime.

## Provenance

Generated from the game's own data, not hand-written:

1. **Parse the genie data file** `resources/_common/dat/empires2_x2_p1_TO_MODIFY.dat`
   (raw-DEFLATE → `VER 8.9`) with the **genieutils** library whose source ships
   in the game at `Tools_Builds/docs/Source.7z`. For each unit
   (`Civs[*].Units[].ID`) and research (`Techs[]` index) read its
   `LanguageDLLName` string id.
2. **Resolve the string id** against the localised strings file
   `resources/en/strings/key-value/key-value-strings-utf8.txt`
   (`<id> "<text>"` per line).
3. Emit `id<TAB>name`, preferring the resolved string, falling back to the
   genie internal name.

The `LanguageDLLName` strings are authoritative. The genie *internal* `Name`
field is **not** reliable for the age-up researches — its names are legacy and
shifted by one age (tech 101's internal name is "Middle Age") — but the string
ids resolve correctly (101 → "Feudal Age", 102 → "Castle Age", 103 →
"Imperial Age"), which also matches the age mapping derived independently from
observed research timings in real replays.

## Regenerating after a game update

Ids are stable across patches in practice, but a new build can add units/techs.
To regenerate, rebuild the genieutils dumper (see the project notes), re-run it
against the current `*_TO_MODIFY.dat`, and re-resolve against the current
strings file. Validate a few known ids afterwards (83 = Villager, 70 = House,
101 = Feudal Age).
