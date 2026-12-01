# Reverse-engineering findings

Investigation date: 2026-11-30. Target: CaptureAge (CA:DE) 1.26.0, AoE2:DE build 188329.

## Headline: CaptureAge is a thin client. The game does the simulation.

AoE2:DE ships its **own gRPC server for CaptureAge**, built into `AoE2DE_s.exe`:

```
service cade_api.rpc.CadeRemote      // 127.0.0.1:4341, gRPC 1.51.1
```

Recovered from the binary (`strings AoE2DE_s.exe`):

```
Failed to start CaptureAge Api server. Is something already running on port 4341?
ApiServer::OnGameCommand / ProcessChangeScreen / SendSynchronizeMessage
localhost:4341
```

This changes the whole project. We do **not** need to reimplement the AoE2
simulation (which is what makes projects like openage a decade-long effort).
We need to write our own client of an API the game already exposes.

## The RPC surface (complete)

From mangled C++ symbols in `AoE2DE_s.exe`, the full service:

| RPC | Kind | Purpose |
|---|---|---|
| `Info` | unary | base dir, user dir, language, enabled/disabled mod dirs |
| `Frames` | **server stream** → `FrameSequence` | the game state / scene feed |
| `Oracle` | **bidi stream** `OraclePrayer` ↔ `OracleMessage` | lobby info, chat, modals, pause events, installer actions |
| `LoadGame` | unary | `LoadReplay{filePath}`, `SpectateLobby{lobbyId}`, `RestartAsReplay`, `Cancel` |
| `SetDesiredGame` | unary | tells the engine which game/time state the client wants |
| `SetPerspective` | unary | whose POV to render |
| `SetFogOfWar` | unary | **full-map vision** |
| `SetGameSpeed` | unary | playback speed (also used for fast-forward seeking) |
| `Pause` | unary | pause/resume |
| `ChangeScreen` | unary | drive the game's UI screens |
| `ChangeWindowState` | unary | minimise/restore the game window |
| `AccessFlag` | unary | feature/access gating |

Raw method paths: [`re/cade_api_methods.txt`](re/cade_api_methods.txt).

## Recovered message types

184 protobuf full-names recovered — see [`re/cade_api_symbols.txt`](re/cade_api_symbols.txt).
Top-level: `Frame`, `FrameSequence`, `Event`, `Command`, `Modal`, `ScreenState`,
`WindowState`, `CurrentReplay`, `SelectedGameInfo`, `StoredPatchTimeEntry`.

`Command` has **91 nested subtypes** — the complete player-action vocabulary
(`Build`, `BuildWall`, `Make`, `Research`, `Move`, `AttackMove`, `Garrison`,
`Flare`, `Diplomacy`, `BuyCommodity`, `GoBackToWork`, `DeleteObjects`, …).
This is the engine's own command enumeration, i.e. everything needed for
build-order and APM analysis arrives over the wire already parsed.

`FramesRequest` has `ResolutionEntry` and `particleDefinitionWhitelist` fields —
confirming the stream carries a **scene description** (what to draw), not video.

## How CaptureAge consumes it

`resources/app/` (unpacked, no asar) — `package.json` is intact:

- `@grpc/grpc-js` + `google-protobuf`, plus private workspace packages
  `@captureage/cade-api-cpp` and `@captureage/cade-api-typescript`
- `cade.node` — 16 MB native N-API addon, the actual gRPC client
- **`pixi.js` 5.3.3** + custom HLSL shaders in `fx/`:
  `simple_terrain_renderer`, `simple_multi_unit_renderer`,
  `simple_particle_renderer`, `terrain_texture_renderer`, `texture_merging_renderer`
- Electron shell, React, `chart.js` for the graphs

So CaptureAge renders the game itself from the streamed scene, using the game's
own art. Its log confirms an asset-preprocessing pipeline keyed to game version:

```
Last Used Game Version: 188329
Loading file_metadata from ...\CaptureAge\smx_metadata_cache.dat
(worker) Atlas config: enhancedGraphics=false size=15488MiB
Game version did not match last used (185872), setting new game version: 188329
```

## How rewind works

There is **no seek in the engine** — I grepped for it; the only replay control
is `dialogconfirmrestartreplay` and `LoadGameRequest.RestartAsReplay`. So:

- **Scrubbing** = client-side. The client buffers the `FrameSequence` history it
  already received and replays it from memory. (Hence a stream of *sequences*.)
- **Jumping outside the buffer** = `RestartAsReplay` + `SetDesiredGame` +
  `SetGameSpeed` at max, i.e. restart and fast-forward.

Rewind is therefore entirely ours to own in the client — and it is the one
feature we can make strictly better than CaptureAge (larger buffer, persist the
frame index to disk, precompute the whole game on first load).

## The one real unknown: message field layouts

Both `AoE2DE_s.exe` and `cade.node` use **protobuf-lite**, so neither embeds
`FileDescriptorProto` data, and the gRPC server has **no reflection service**
registered (checked both binaries). We therefore know every message and nested
type name, and the names of every *string* field (protobuf emits those as
UTF-8-verification literals, e.g. `cade_api.rpc.LoadGameRequest.LoadReplay.filePath`),
but not field numbers or wire types.

Two recovery routes, best used together:

- **R1 — live traffic capture.** Run the game + real CaptureAge and capture
  loopback :4341. Proton uses the host network stack, so plain `tcpdump` on `lo`
  works. Protobuf wire format is self-describing for field numbers and wire
  types; repeated observation across situations gives semantics. Fastest route
  to a working subset.
- **R2 — static recovery.** protobuf-lite generated code contains `TcParseTable`
  structures encoding field number → wire type → struct offset. Extracting those
  yields exact and complete schemas, including fields CaptureAge never exercises.

Do R1 to get moving, R2 to harden.

## Open risk: the API may be TLS with client-cert auth

`AoE2DE_s.exe` embeds a pinned **CaptureAge certificate**:

```
subject = O=CaptureAge BV, CN=ca-game-api
issuer  = O=CaptureAge BV, CN=CaptureAge Root Certificate
valid   = 2020-11-13 .. 2040-11-08     (no SAN, no extensions)
```

No private key is present in either `AoE2DE_s.exe` or `cade.node` (searched for
PEM private-key headers in both: zero hits). That is the useful clue, because a
TLS *server* must hold a private key — so the local server on :4341 is probably
**not** what this cert is for.

The likelier reading: this cert pins CaptureAge's **cloud** "game-api" service.
Supporting evidence — the game has non-RPC structs in the `cade_api` namespace
for the match-advertisement path (`MatchAdvertisement`, `MatchAdvertisementOptions`,
`MatchAdvertisementCached`, `AdvertisementStartObserving`, `ObserverStateInLobby`)
plus the URLs `captureage.com/spectate/` and the `captureage://spectate/` scheme.
That is the game advertising lobbies to CaptureAge's spectate service, which is a
separate concern from the local gRPC server.

### RESOLVED 2026-12-01 — it is the blocking branch: mutual TLS.

Ran the probe against the live server (game launched under Proton, `:4341`
came up after ~15s). My cloud-service hypothesis was **wrong**: the local
server itself speaks TLS.

```
TLSv1.3, ALPN h2, cipher TLS_AES_256_GCM_SHA384
server cert: O=CaptureAge BV, CN=ca-game-api   (so the game holds that key)
server requests a client cert; acceptable CA = "CaptureAge Root Certificate"
```

It does not merely *request* a client cert, it *requires and verifies* one:

- No client cert → handshake proceeds then the server sends a fatal alert and
  closes with zero application bytes.
- A self-signed client cert **not** chaining to the CaptureAge root → same fatal
  close (alert `decode_error`/`certificate` family, encrypted under TLS 1.3).
- The game's own strings confirm the mechanism:
  `grpc_ssl_server_credentials_create_ex(..., client_certificate_request=%d, ...)`,
  `require_client_certificate=%s`, and
  `client certificate required but no certificate provider instance specified`.

So the server is configured
`GRPC_SSL_REQUEST_AND_REQUIRE_CLIENT_CERTIFICATE_AND_VERIFY` against a private
CaptureAge root CA. No launch flag to disable it was found in the binary.

**Consequence:** an independent client cannot connect without a certificate
chaining to CaptureAge's root CA. The only such material on the machine is
CaptureAge's own shipped client identity. Minting our own would need the root
CA's private key, which is not present (only the public root cert is embedded in
the game, as the trust anchor).

I will not extract and reuse CaptureAge's private client key to impersonate
their application — that is using someone else's credential to pass an access
control, which is the line drawn in "Scope guardrails" below. That leaves the
legitimate fallbacks (see `PLAN.md` → "Direction after the mTLS block").

On that third branch: extracting and using CaptureAge's private key to
impersonate their client is not something I'll do — that is using someone else's
credential to get past an access control, not interoperability. If we land
there, the honest fallbacks are (a) the replay-file-only architecture — parse
`.aoe2record` ourselves with no engine in the loop, which gives build orders,
APM, timings and full command history but not engine-authoritative resource
counts or unit positions, or (b) asking CaptureAge / World's Edge for API
access. Worth knowing before investing in the renderer.

Everything in Phases 2-4 below (asset pipeline, renderer, replay parsing) is
useful under all three branches, which is why it is safe to build now.

## Assets we must decode (for the map view)

In `resources/_common/`:

- **7743 `.sld`** sprites (current DE format), 35 `.slp`, 19 `.smp`
  — SLD is fully documented by openage (`doc/media/sld-files.md`): per-frame
  layers, 4×4 block command streams, BC1 colour, BC4 shadow + player-colour mask
- `dat/blendomatic_x1.dat` — terrain blending
- `AoE2DE.dat` — genie data (unit/tech/civ metadata)

Bonus: the game ships **genieutils source** at
`Tools_Builds/docs/Source.7z` alongside `AdvancedGenieEditor3.exe` — an official
reference for parsing `AoE2DE.dat`.

## Constraints and risks

- **The game still needs Proton.** There is no native AoE2:DE. "Linux native"
  means the *viewer* is native, which removes the second Proton layer (CaptureAge
  itself) and its gimmicks. Worth being explicit about up front.
- **Protocol drift.** CaptureAge version-gates and rebuilds atlases per game
  build; our client needs the same version tolerance and a clear failure mode.
- **Access gating.** `AccessFlag` exists in the API. Unknown whether the game
  restricts anything; needs an empirical check in Phase 1.

## Scope guardrails

This is interoperability work: an independent client for an API the game exposes
on localhost, plus independent reimplementation of features. Concretely —
no CaptureAge code or art copied into this project, nothing touching their
servers, accounts, or licensing, and the schema reconstructed from the *game's*
API and our own observation of traffic on our own machine. The paywall question
resolves by itself: our client has no server in the loop.
