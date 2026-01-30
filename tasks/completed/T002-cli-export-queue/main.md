# Task: [T002] - CLI Export Queue System

## 0. Task Summary
-  **Task Name:** CLI Export Queue System
-  **Priority:** 3
-  **Number of Stories:** 5 + bonus interactive CLI
-  **Current Status:** COMPLETED
-  **Dependencies:** `apps/cli/`, `crates/export/`, `cap-project`
-  **Rules Required:** CLAUDE.md
-  **Executor Ref:** Deliverable: S01-S05
-  **Acceptance Criteria:**
   - [x] `cap queue add` command adds recordings to a JSON queue file
   - [x] `cap queue run` processes queue sequentially with progress output
   - [x] Machine stays awake during export via `caffeinate`
   - [x] Successful exports can auto-delete originals after size validation
   - [x] Queue state persists across CLI invocations
   - [x] Interactive multi-select UI for adding recordings (bonus)
   - [x] CLI config system for defaults (bonus)

## 1. Goal / Objective
Build a queue-based CLI export system that allows batch exporting of Cap recordings without requiring the desktop UI, with support for keeping the machine awake, custom output naming, and optional cleanup of originals after successful export.

## 2. Overall Status
COMPLETED - All stories implemented plus bonus interactive CLI with rich UI.

## 3. Stories Breakdown

| Story ID | Story Name / Objective | Status | Deliverable | Link to Details |
| :--- | :--- | :--- | :--- | :--- |
| S01 | Queue data structure and persistence | ✅ Done | Queue JSON file and types | Inline |
| S02 | `cap queue add` command | ✅ Done | CLI subcommand | Inline |
| S03 | `cap queue run` with sequential processing | ✅ Done | CLI subcommand | Inline |
| S04 | Caffeinate integration and progress output | ✅ Done | Keep-awake wrapper | Inline |
| S05 | Post-export validation and cleanup | ✅ Done | Size check + delete | Inline |
| S06 | Interactive CLI with rich UI (bonus) | ✅ Done | Multi-select, config | Inline |

## 4. Implementation Summary

### Files Created
- `apps/cli/src/queue.rs` - Queue data structures, persistence, atomic saves
- `apps/cli/src/config.rs` - CLI configuration system

### Files Modified
- `apps/cli/Cargo.toml` - Added dependencies (chrono, dirs, walkdir, inquire, colored, indicatif)
- `apps/cli/src/main.rs` - Queue commands, interactive UI, config commands
- `crates/export/src/mp4.rs` - Added Serialize derive
- `crates/export/src/gif.rs` - Added Serialize derive

### CLI Commands Implemented
```
cap queue add [project_path]     # Add to queue (interactive if no path)
cap queue list                   # List queue status
cap queue run [--dry-run] [--force] [--no-caffeinate]
cap queue remove <job_id>        # Remove job from queue
cap queue clear                  # Clear completed/failed jobs

cap config show                  # Show current config
cap config set-recordings-dir <path>
cap config set-output-dir <path>
cap config set-fps <fps>
cap config set-compression <level>
cap config set-format <mp4|gif>
cap config set-delete-original <true|false>
```

### Features
- **Queue persistence**: JSON file at platform-appropriate location
- **Atomic saves**: Temp file + rename pattern for crash safety
- **Processing lock**: Prevents concurrent queue runs
- **Stale lock detection**: Checks if locking PID is still running
- **Crash resilience**: Queue saved after each job status change
- **Caffeinate integration**: Keeps Mac awake during exports
- **Size validation**: Configurable minimum output size check
- **Interactive confirmation**: For original deletion (with --force override)
- **Rich interactive UI**:
  - Multi-select with checkboxes (inquire)
  - Colored output (colored crate)
  - Recording titles from recording-meta.json
  - Status indicators (queued, exported, failed, incomplete)
  - Vim-style navigation (j/k keys)

## 5. Usage Examples

### Quick Start
```bash
# Configure defaults
cap config set-recordings-dir "/Users/blake/Library/Application Support/so.cap.desktop.dev/recordings"
cap config set-output-dir /Volumes/BackupArchive/cap-exports
cap config set-fps 30
cap config set-compression Potato

# Interactive selection
cap queue add

# Run exports
cap queue run
```

### Direct Add
```bash
cap queue add /path/to/recording.cap --fps 60 --compression Maximum
cap queue add /path/to/recording.cap --delete-original --force
```

## 6. Technical Details

### Queue File Location
- macOS: `~/Library/Application Support/so.cap.cli/export-queue.json`
- Windows: `%LOCALAPPDATA%/so.cap.cli/export-queue.json`
- Linux: `~/.config/cap/export-queue.json`

### Config File Location
- Same directory as queue file: `config.json`

### Queue File Format
```json
{
  "version": 1,
  "jobs": [...],
  "lastModified": "2026-01-30T...",
  "processingLock": null
}
```

### Export Settings Support
- MP4: fps, resolution, compression (Maximum/Social/Web/Potato), custom_bpp, force_ffmpeg_decoder
- GIF: fps, resolution, quality
