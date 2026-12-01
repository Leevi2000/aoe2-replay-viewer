# datdump — regenerate the id→name tables

A tiny tool that loads a genie `.dat` with **genieutils** and dumps unit/tech
ids with their internal name and `LanguageDLLName` string id as JSON. Its
output is resolved against the game's localised strings file to produce
`crates/cade-rec/data/*.tsv`. See `crates/cade-rec/data/README.md` for the full
pipeline and provenance.

## Build (one-off, needs the game's genieutils source)

1. Extract the genieutils source that ships with the game:
   `7z x "<AoE2DE>/Tools_Builds/docs/Source.7z"` → gives `genieutils/` + `pcrio/`.
2. Patch `pcrio/pcrio.c`: it uses MSVC-only `fopen_s`/`strncpy_s`/`strcpy_s`;
   add POSIX shims (pcrio is unused for dat parsing but must compile/link).
3. Build the library: `cmake -DGUTILS_TOOLS=OFF -DGUTILS_TEST=OFF -B build && cmake --build build -j`.
4. Compile this dumper against it (two sources are missing from the CMake list):
   ```
   g++ -std=c++17 -O2 -I genieutils/include -I . \
       datdump.cpp genieutils/src/dat/ResearchLocation.cpp \
       genieutils/src/dat/unit/TrainLocation.cpp \
       -o datdump -Lbuild -lgenieutils -lboost_iostreams -lz -llz4
   ```
5. Run: `LD_LIBRARY_PATH=build ./datdump <*_TO_MODIFY.dat> names_raw.json`.

Dependencies: g++, cmake, zlib, lz4, boost-iostreams, iconv.
