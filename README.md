# voxel-game

> Working title · Rust + wgpu (Metal) + winit · survival voxel game on its own engine

<!-- TODO: hero screenshot or GIF. Put it in docs/images/ (e.g. hero.png or hero.gif) and show it here with a Markdown image link. -->

A survival voxel game in the spirit of classic block-building games, built on a custom engine
rather than as a mod or on top of an existing game engine. Single-player and co-op with
friends (2–4 players).

## Highlights

- **Own engine on `wgpu` (Metal)** — no game engine: windowing with `winit`, rendering
  through `wgpu` with WGSL shaders, all world, simulation and UI code written from scratch.
- **Procedural world, deterministic on every OS** — generation is a pure function of seed
  and coordinates; transcendental math goes through `libm`, so the same seed yields the same
  world on any platform.
- **Rendering** — greedy meshing with per-vertex ambient occlusion, distant-terrain LOD,
  cascaded sun shadow maps, SSAO, and MetalFX upscaling on macOS.
- **Multiplayer on a custom protocol over TCP** (`serde` + `postcard`); single-player runs
  through the same embedded server, so every mechanic is multiplayer-ready.
- **World saves in region files**, block data compressed with RLE + `zstd`.

## Platform and stack

Developed on macOS (Apple Silicon); other platforms via `wgpu`, untested.

| Component | Technology |
|-----------|------------|
| Language | Rust, edition 2024, single binary crate |
| Graphics | `wgpu 30.0.1` → Metal, WGSL shaders (`shaders/`) |
| Window and input | `winit 0.30.13` (`ApplicationHandler`) |
| Math | `glam 0.34.1`; `libm` for cross-platform deterministic generation |
| Networking | custom protocol: `serde` + `postcard` over TCP |
| Saves | custom region format, RLE + `zstd` |
| Audio | `rodio` (Vorbis/MP3/FLAC), manifest in `serde_json` |

Built with AI coding agents; I own architecture, invariants and docs-as-code rules (see [AGENTS.md](AGENTS.md)).

## Build and run

```bash
cargo run --release
```

Without arguments the game opens the main menu (single-player worlds in `saves/`,
multiplayer, settings). A few useful arguments:

| Argument | Effect |
|----------|--------|
| `--seed <u64>` / `--world <name>` | open a world directly, skipping the menu |
| `--server --world <name> --port 24680` | headless dedicated server |
| `--connect <host[:port]> --name <name>` | join a server directly |

A running single-player world can also be opened to the network from the pause menu.
The full list of arguments is in [docs/app.md](docs/app.md#аргументы-командной-строки-mainrs).

```bash
cargo test
```

Tests, benchmarks and preview images: [docs/testing-and-tools.md](docs/testing-and-tools.md).

## Controls

| Key | Action |
|-----|--------|
| `WASD`, `Space`, `Control` | move, jump, sprint |
| Left / right mouse | mine or attack / place block, use item |
| `1`–`9`, mouse wheel | hotbar slot |
| `E` | inventory |
| `Esc` | pause and settings |
| `F3` | debug overlay |

Full key table, including creative mode and debug keys: [docs/app.md](docs/app.md#ввод-inputrs-обработчики-в-appinputrs).

## Documentation

Internal design docs are in Russian.

| What | Where |
|------|-------|
| What is done, deferred and next | [docs/status.md](docs/status.md) |
| Engine overview: layers, threads, data flow, invariants | [docs/architecture.md](docs/architecture.md) |
| Subsystem docs; which doc covers which file | [docs/README.md](docs/README.md) |
| Active plans | [docs/plans/](docs/plans/) |
| Rules for AI agents (and humans) working on the code | [AGENTS.md](AGENTS.md) |

## License

Code: [MIT](LICENSE). Textures and sounds are third-party assets under CC0 / CC BY /
CC BY-SA — authors and licenses in [CREDITS.md](CREDITS.md).
