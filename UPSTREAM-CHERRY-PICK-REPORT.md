# Upstream Cherry-Pick Report — sandbox/upstream-cherry-pick

**Date:** 2026-03-28
**Base branch:** blake/vaapi-fix
**Upstream version:** v0.4.81 (923 commits ahead of fork)
**Cherry-picked:** 10 commits (safe, non-conflicting subset)

## What changed

7 files modified, +236 / -110 lines across 10 commits.

### Editor Playback (crates/editor/src/playback.rs)

These are the most impactful changes. All are tuning constants and additive methods — no architectural changes to the playback loop or audio re-sync logic.

| Change | Before | After | Why it matters |
|--------|--------|-------|----------------|
| PARALLEL_DECODE_TASKS | 4 | 6 | More frames decoded concurrently |
| INITIAL_PARALLEL_DECODE_TASKS | 4 | 8 | Faster warmup burst |
| PREFETCH_BUFFER_SIZE | 60 | 90 | Larger lookahead buffer |
| MAX_PREFETCH_AHEAD | 60 | 90 | Wider prefetch window |
| PREFETCH_BEHIND | 15 | 10 | Less backward prefetch, more forward |
| FRAME_CACHE_SIZE | 60 | 90 | Larger frame cache |
| RAMP_UP_FRAME_COUNT | 5 | 15 | Longer initial burst period |
| aggressive_skip_threshold | 10 | 6 | Skip sooner when falling behind |
| warmup_target_frames | 20 | 10 | Start playback sooner |
| warmup_after_first_timeout | 1000ms | 500ms | Half the warmup wait |
| max_wait (in-flight frames) | 200ms | 100ms | Less blocking on slow frames |
| Audio sync threshold (pre-rendered) | 100ms | 50ms | Tighter AV sync |
| Audio sync threshold (macOS) | 120ms | 80ms | Tighter macOS sync |
| Audio sync threshold (Windows) | 200ms | 100ms | Tighter Windows sync |

New method `FrameCache::evict_far_from()` — evicts frames distant from the current playhead rather than oldest-first. Improves memory under heavy scrubbing.

New tracing instrumentation — logs prefetch queue depth, cache hits, skip events. Visible in console when running debug builds. Useful for diagnosing playback hitches.

### What was NOT changed in playback

- The in-flight frame tracking / wait-loop architecture (fork-specific) is untouched
- Audio re-computation after cuts is untouched
- IN/OUT marker system is untouched
- All keyboard shortcuts (h/l/w/b/i/o/m/c etc.) are untouched
- The audio `compute_timeline_hash()` cache invalidation is untouched

### Rendering (crates/rendering/src/decoder/frame_converter.rs)

BGRA→RGBA color conversion optimized with an unrolled loop and tight-stride memcpy. This is called on every frame during both playback and export. Pure performance — no behavioral change.

### Encoder (crates/enc-ffmpeg/src/video/h264.rs)

macOS H264 encoder probe order shortened: previously tried 6 encoders, now tries 2 (VideoToolbox first, libx264 fallback). Faster codec selection on Mac. Linux VAAPI priority list is completely untouched.

### GIF Encoder (crates/enc-gif/src/lib.rs)

Bulk RGBA extraction in `add_frame` — batch pixel conversion instead of per-pixel. Only affects GIF exports.

### Desktop UI

- **ExportPage.tsx**: Back-to-editor button added on the export page (previously no way to go back without closing)
- **Editor.tsx**: Timeline auto-expands height when a track is added (overlay, zoom, etc.)
- **lib.rs (Tauri)**: Two `unwrap()` calls replaced with `?` error propagation in `open_editor` and `open_feedback` commands — prevents potential panics

## What to test on Mac

### Priority 1: Editor Playback Speed

This is where 80% of the changes live. Test with recordings of different lengths.

1. **Open a medium recording** (~2-5 min) in the editor
   - Does playback start faster than before? (warmup_target halved to 10 frames)
   - Is there any stutter in the first second?

2. **Scrub aggressively** back and forth on the timeline
   - Frame cache eviction should handle this better
   - Watch for dropped frames or blank flashes

3. **Play through a cut point** where you've deleted a segment
   - Audio must stay in sync across the cut boundary
   - The tighter 50ms sync threshold should make drift more noticeable if broken

4. **Use keyboard shortcuts** for your full editing workflow
   - h/l frame stepping
   - i/o IN/OUT markers
   - c to cut
   - Playback after cut (audio re-sync)
   - Verify nothing regressed

5. **Long recording** (10+ min) — scrub to the end and play
   - Tests the larger prefetch buffer (90 frames)
   - Tests parallel decode with 6 tasks

### Priority 2: Export

6. **Export a recording on Mac**
   - Should select VideoToolbox immediately (shortened probe order)
   - Export should not be slower
   - Verify output video is correct (no color shifts from BGRA→RGBA change)

7. **Export a recording with overlays** (split-screen or text)
   - Overlay rendering pipeline was not touched, but verify it still works

### Priority 3: UX

8. **Back-to-editor button** — after starting an export, verify you can go back
9. **Add a track** (zoom, overlay) — timeline should auto-expand

### Priority 4: Regression Checks

10. **Open editor → close → reopen** — no crash (unwrap→? change)
11. **GIF export** if you ever use it — verify output quality

## How to run

```bash
git fetch origin
git checkout sandbox/upstream-cherry-pick
pnpm run dev:desktop
```

Or build release:
```bash
cd apps/desktop && pnpm tauri:build
```

## If something breaks

The branch is 10 clean commits on top of blake/vaapi-fix. To bisect:

```bash
git log --oneline sandbox/upstream-cherry-pick ^blake/vaapi-fix
```

Each commit is isolated. If a specific change causes issues, it can be reverted individually without affecting the others. The most likely candidate for regressions is the playback tuning (first 2 commits) — the constants are interconnected.

## Commits (in order applied)

```
7ea3a3fec upstream: optimize playback prefetch and decode parallelism (4438a5a01)
923f00867 upstream: tighten audio-video sync thresholds (c7d49d3b3)
24006a291 upstream: add smart frame cache eviction for memory (c262261ad)
5eb200c18 upstream: improve: add playback performance instrumentation logging (53e315924)
0207c4788 upstream: perf(enc-ffmpeg): shorten macOS H264 encoder probe order (e31761786)
923608733 upstream: perf(enc-gif): bulk RGBA extraction in add_frame (68d6d441b)
9b59f73b9 upstream: perf(rendering): unroll BGRA to RGBA and memcpy tight RGBA stride (6c5046db5)
04d2edd58 upstream: feat(editor): add back-to-editor button on export page (cc28be83e)
fe83b4f57 upstream: feat(editor): auto-expand timeline height on track addition (96c7a78d6)
45b359028 upstream: fix(desktop): replace unwrap with error propagation in editor commands (8601e08d2)
```
