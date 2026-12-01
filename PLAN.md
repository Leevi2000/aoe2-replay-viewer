# Implementation plan

## Direction after the mTLS block (spike result, 2026-12-01)

Phase 0 proved the live gRPC feed requires a CaptureAge-issued client cert we
can't legitimately obtain. We then spiked the game's mod/spectator route as an
alternative live-data source. Findings:

- **widgetui JSON mods — no.** The UI is pure presentation: the engine pushes
  values into widgets *by name*; the JSON only restyles/repositions. It cannot
  read game state or send anything out.
- **Telemetry JSON — no.** `telemetry/*.json` holds lifecycle/session events
  (start, resume, build id), not live match stats.
- **XS scripting — yes, but scoped.** XS has a full all-player **god-view query
  API** (`xsGetTechState`, `xsGetPlayerUnitIds`, `xsGetObjectCount`,
  `xsGetUnitProperty`/attributes for positions and HP, resources, victory
  state) **and file I/O** (`xsCreateFile`, `xsWriteInt/Float/String`,
  `xsCloseFile`). A trigger script genuinely can dump complete state to a file
  that a native Linux viewer tails — a legitimate channel using the game's own
  documented API, no CaptureAge credentials.

  **The catch that decides it:** XS triggers only run in **games that embed the
  script** — a custom scenario, or a skirmish AI. They do **not** run during
  playback of an arbitrary recorded `.aoe2record`, and you cannot inject a
  script into a ranked/matchmade game or into someone else's replay. So XS
  serves "analyse a practice game I set up myself with the observer script," not
  "watch any replay," which is the actual goal.

### Resulting architecture

The **`.aoe2record` parser is the backbone** — it is the only route that serves
arbitrary replay review, and it also works **live** by tailing the growing rec
file the game writes during any game (including ranked), giving near-real-time
command-level stats with no engine hook and no cert. What the parser alone does
not give is engine-computed running stockpiles and exact unit positions between
commands; those come either from our own lightweight simulation later, or — only
for games you host — from the optional XS observer script below.

- **Backbone (all games, all the time):** `cade-rec` replay parser + `cade-assets`
  renderer + `cade-stats` + UI with rewind. Covers the stated requirement.
- **Optional add-on (your own practice games only):** an XS observer-script
  "mod" that writes god-view state to a file; the viewer ingests it for richer
  live data (true stockpiles, positions) when present. Pure bonus, built last,
  and only if you want it.

Phase order below is unchanged except Phase 0/1 (live gRPC) are retired and
replaced by `cade-rec` as the data backbone.

---

# Original plan (stack + phases)

## Decisions (2026-11-30)

- **Stack:** Rust + `wgpu` + `egui`, as recommended below.
- **Scope:** full parity, including the isometric map view — all phases 0-5.
- **Protocol capture:** no launching the game unattended. Capture tooling gets
  written up front; the actual run happens when l2t is free and says go.
  (Also: never put a window on DP-3, that is the gaming display.)

## Status

- Phase 0/1 — **blocked** on the capture session above.
- `crates/cade-wire` — **done**: schema-less protobuf decoder, 17 tests,
  validated against real data (CaptureAge's `smx_metadata_cache.dat`, where the
  inferred size and mtime fields match the real files exactly).
- `crates/cade-probe` — **done**: Phase 0 TLS probe (6 tests). Used to prove the
  mTLS block.
- `crates/cade-rec` — **done (container + body)**: parses the `.aoe2record`
  container and full operation stream; 14 tests; **167/167 real replays parse
  cleanly** (7845 minutes of games). Gives duration, APM, command histogram,
  chat. Next layer (not done): per-command decoding for per-player APM and
  build orders.
- `crates/cade-rec` command/analysis/postgame — **done**: per-player APM/eAPM,
  build-order timeline, age/resign timings, and leaderboard ratings. Postgame
  world-time matches sync-duration within 1 tick across 161/161 files. CLI:
  `summary`, `players`, `timeline`. (Decoded ids verified: villager 83, house
  70, mill 562.)
- `crates/cade-assets` SLD — **done (structural + pixel decode)**: parses
  header/frames/layers (97.1% of 7743 sprites to exact EOF) **and** decodes
  pixels — BC1/BC4 blocks + command arrays, compositing main + player-colour
  (JASC-PAL ramps) + shadow to RGBA/PNG. Batch-validated: 663/700 random sprites
  pixel-decode frame 0 cleanly; failures are the known frame variant or
  shadow-only frame-0 sprites. Visually verified (docs/sld-samples/). CLI: `sld`,
  `render [palette]`, `verify`.

### Open next steps (need a decision or are larger)

- **id → name mapping** — **DONE**: parsed `AoE2DE.dat` (via genieutils) +
  strings file into bundled tables; timelines now read in names. See
  `crates/cade-rec/data/README.md` and `tools/datdump/`.
- **SLD pixel decode** — **DONE** (BC1/BC4 + command arrays + main/player-colour/
  shadow compositing, visually verified). Remaining SLD polish: ??? and
  damage-mask compositing, the "reuse previous frame" flag (animation
  in-between frames), and shadow-intensity tuning.
- **SLD animal/shadow frame variant** — the ~3% that fail structural parse.
- **unit/graphic → sprite-file mapping** — **DONE**: `cade-assets::sprites`
  (unit id → `.sld`), 2205/2642 units; CLI `render-unit`.
- **The renderer + UI** (wgpu + egui, rewind) — the big remaining epic toward
  full parity. Best done interactively (GPU window, visual iteration). All the
  pieces it needs now exist: replay parse + positions, sprite decode + player
  colour, and unit→sprite resolution.
- **Header player struct** (names, civs, map) — fragile/version-sensitive;
  player *names* extract cleanly via the `60 0a` string marker, civs do not.


Prerequisite reading: [FINDINGS.md](FINDINGS.md). The short version: the game
exposes a gRPC API (`cade_api.rpc.CadeRemote` on `127.0.0.1:4341`) that streams
authoritative game state. CaptureAge is a client of it. We write our own client.

## Recommended stack

| Concern | Choice | Why |
|---|---|---|
| Language | **Rust** | one static binary, Linux + Windows from one source, no runtime to ship |
| gRPC | `tonic` + `prost` | we hand-write the reconstructed `.proto`; prost generates from it |
| Rendering | **`wgpu`** | Vulkan on Linux, D3D12 on Windows — the cross-platform requirement comes free |
| UI / panels | `egui` + `egui_plot` | dense stats panels and live graphs, integrates with wgpu directly |
| Replay file parsing | own `nom` parser | for command-level stats without the engine running |
| Asset decode | own SLD/SMX/SLP/DRS decoders | spec from openage docs; atlas-pack and cache to disk |

Not Electron — that is what CaptureAge does, and "native" is the point.

## Phases

Each phase ends with something runnable and useful on its own.

### Phase 0 — Harness
- Launch AoE2:DE under Proton headlessly from a script; confirm `:4341` listens.
- Verify a plaintext gRPC connection from native Linux into the Proton-hosted
  server (loopback crosses the boundary fine, but confirm it).
- Establish whether `AccessFlag` gates anything.

**Gate:** if `:4341` does not come up or refuses our client, the whole approach
changes. This is the first thing to test, and it is cheap.

### Phase 1 — Protocol
- Capture loopback :4341 while real CaptureAge drives the game (route R1).
- HTTP/2 frame reassembly + generic protobuf wire decode → infer field numbers
  and types; cross-reference the 184 recovered names to label them.
- Hand-write `proto/cade_api.proto`; generate the Rust client.
- Deliverable: a CLI that connects, calls `Info`, loads a replay via
  `LoadGame.LoadReplay`, streams `Frames`, and dumps decoded frames to disk.
- Then harden with route R2 (static `TcParseTable` extraction) for fields
  CaptureAge never sends.

**This phase is the project's real risk.** Everything else is ordinary work.

### Phase 2 — Stats viewer (no map)
Entirely on top of the frame stream + replay-file parse. No renderer yet.
- Timeline with scrubbing, driven by a disk-backed frame index
- Resources, score, villager allocation, population, military value over time
- Tech/age timings, build order, APM / eAPM, idle-TC time
- Full rewind over the buffered index, plus fast-forward seek via
  `RestartAsReplay` + `SetGameSpeed`

At this point the tool is already more useful than CaptureAge's free tier, and
rewind — the headline requirement — is done.

### Phase 3 — Asset pipeline
- DRS container reader; SLD, SMX, SLP decoders
- `AoE2DE.dat` metadata via a genieutils-informed parser
- Atlas packer + on-disk cache keyed to game build, with rebuild-on-version-change
- Deliverable: `extract` subcommand dumping any sprite to PNG — independently
  testable, no gRPC involved

### Phase 4 — Renderer
- Isometric terrain with blendomatic blending
- Unit/building sprite batching, player colour mask, shadows
- Fog of war, and the full-map vision toggle via `SetFogOfWar`
- Minimap, selection, camera follow

### Phase 5 — Polish
- Hotkeys, layout/skin config, clip recording
- Windows build in CI
- Version-tolerance handling and clear errors on protocol drift

## Honest scoping note

Phases 0–2 are a few weekends of focused work and deliver the features you
actually named (all statistics + rewind). Phases 3–4 are the long tail: a
sprite-accurate isometric renderer is the single biggest chunk of work in the
whole project, and it is cosmetic relative to the analysis features. I would
build 0–2 first and decide about the map view once you are using the thing.
