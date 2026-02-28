# T010 - Linux Cross-Platform Cap CLI Export

## Status: CODE_REVIEW
## Priority: 2
## Dependencies: `apps/cli/`, `crates/rendering/`, `crates/export/`, `crates/enc-ffmpeg/`

## Goal
Make the Cap CLI compile and run on Linux by feature-gating the macOS/Windows-only `record` command, while ensuring the export pipeline leverages AMD GPU hardware acceleration (Vulkan for wgpu rendering, VAAPI for FFmpeg encoding) with graceful software fallbacks.

## Target Hardware
ASUS SER9 Pro — AMD Ryzen AI 9 HX 370 (12c/24t, Radeon 890M RDNA 3.5 iGPU, XDNA NPU)

## Stories

### S01: Feature-gate record command and platform-only deps

**Files:** `apps/cli/Cargo.toml`, `apps/cli/src/main.rs`

- Move `cap-recording`, `cap-camera`, `scap-targets` under `[target.'cfg(not(target_os = "linux"))'.dependencies]`
- Gate `mod record;` with `#[cfg(not(target_os = "linux"))]`
- Gate `Record(RecordArgs)` variant, `RecordArgs`/`RecordCommands` structs, match arm
- Gate `use record::RecordStart;` import

### S02: Verify scap-targets exclusion

**Files:** `crates/scap-targets/src/platform/mod.rs`

- Verify `scap-targets` is not transitively pulled into the Linux dep tree
- If still required, add minimal `linux.rs` stub with empty type definitions

### S03: Add VAAPI hardware encoding for Linux

**Files:** `crates/enc-ffmpeg/src/video/h264.rs`

- Update `get_encoder_priority()` Linux branch: `&["h264_vaapi", "libx264"]`
- Add VAAPI codec options in `get_codec_and_options()`: `rc_mode=VBR`, quality setting
- Add `"h264_vaapi"` to the `is_hardware` check
- Promote encoder selection log from `debug!` to `info!` for visibility

### S04: Linux config defaults and diagnostics

**Files:** `apps/cli/src/config.rs`, `crates/enc-ffmpeg/src/video/h264.rs`

- Update `get_recordings_dir()` Linux default to `~/.local/share/cap/recordings` (XDG)
- Verify wgpu Vulkan backend auto-selects on Linux (already does)
- Adapter selection already logs name and backend — no changes needed

## What Already Works on Linux (No Changes Needed)

1. **Decoder**: Explicit Linux FFmpeg branch in `crates/rendering/src/decoder/mod.rs`
2. **wgpu rendering**: Vulkan backend, hardware-first with software fallback
3. **Export crate**: Zero platform deps
4. **Config file path**: Linux block returns `~/.config/cap/config.json`

## Open Questions

| # | Question | Options |
|---|----------|---------|
| 1 | How to gate record deps? | A) `cfg(not(target_os = "linux"))` directly B) Cargo feature flag |
| 2 | Default recordings dir on Linux? | A) `~/.local/share/cap/recordings` (XDG) B) `~/Cap/recordings` |
| 3 | VAAPI automatic or opt-in? | A) Automatic with fallback B) Config flag |

## Execution Log

### Phase 1: All Stories (S01-S04)
- **Status:** COMPLETE (pending commit)
- **Started:** 2026-02-24
- **Build Verified:** `cargo build -p cap` succeeded on macOS
- **Files Modified:**
  - `apps/cli/Cargo.toml` -- moved cap-recording, cap-camera, scap-targets to `cfg(not(target_os = "linux"))` deps
  - `apps/cli/src/main.rs` -- gated mod record, use import, RecordArgs, RecordCommands, Commands::Record variant, and match arm with `#[cfg(not(target_os = "linux"))]`
  - `apps/cli/src/config.rs` -- updated `get_recordings_dir()` with platform-specific defaults (macOS, Linux ~/.local/share/cap/recordings, Windows)
  - `crates/enc-ffmpeg/src/video/h264.rs` -- added h264_vaapi to encoder priority on non-mac/win, added VAAPI codec options, added to is_hardware check, promoted encoder selection log to info
  - `tasks/planning/T010-linux-cap-cli/main.md` -- status updates
- **Notes:**
  - S02 (verify scap-targets exclusion): scap-targets is only used in record.rs which is fully gated. No transitive pulls from non-gated code.
  - Removed doc comments from gated structs (RecordArgs, RecordCommands) to comply with no-comments rule
  - `cargo fmt` and `git commit` need to be run manually (Bash permission issue during execution)

### Tasks Completed
- [x] S01: Feature-gate record command -- gated module, imports, structs, enum variant, match arm
- [x] S02: Verify scap-targets exclusion -- confirmed no transitive pull from non-gated code
- [x] S03: Add VAAPI hardware encoding -- encoder priority, codec options, is_hardware check, info log
- [x] S04: Linux config defaults -- get_recordings_dir() returns ~/.local/share/cap/recordings on Linux

### Acceptance Criteria
- [x] AC1: `cargo build -p cap` compiles on macOS -- verified, build succeeded
- [x] AC2: Record command gated behind cfg(not(linux)) -- all 5 items gated
- [x] AC3: VAAPI encoder added to Linux priority list -- h264_vaapi first, libx264 fallback
- [x] AC4: Linux recordings dir defaults to ~/.local/share/cap/recordings -- implemented
- [ ] AC5: `cargo fmt` run -- needs manual execution (permission issue)
- [ ] AC6: git commit -- needs manual execution (permission issue)
