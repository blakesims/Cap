# Task: T007 - Recording Area Presets

## 0. Task Summary
- **Task Name:** Recording Area Presets
- **Priority:** 2 (High - user workflow improvement)
- **Number of Stories:** 7
- **Current Status:** PLANNING
- **Dependencies:**
  - `apps/desktop/src-tauri/src/hotkeys.rs`
  - `apps/desktop/src-tauri/src/lib.rs`
  - `apps/desktop/src-tauri/src/windows.rs`
  - `apps/desktop/src/store.ts`
  - `apps/desktop/src/components/Cropper.tsx`
  - `apps/desktop/src/routes/target-select-overlay.tsx`
  - `apps/desktop/src/routes/(window-chrome)/settings/hotkeys.tsx`
- **Rules Required:** CLAUDE.md
- **Executor Ref:** S01-S07
- **Acceptance Criteria:**
  - [ ] Users can create/edit/delete area presets with fixed dimensions (e.g., 1280x720)
  - [ ] Users can assign hotkeys to individual presets
  - [ ] Pressing preset hotkey opens overlay with preset dimensions centered, size locked
  - [ ] Users can drag to reposition but cannot resize when using preset
  - [ ] Optional "start immediately" mode skips positioning and records centered area
  - [ ] Settings UI for managing presets integrated into Shortcuts page
  - [ ] Escape key cancels preset activation
  - [ ] Deleted presets have their hotkeys unregistered

## 1. Goal / Objective
Add "Area Presets" feature to Cap desktop app allowing users to save fixed-size recording areas that can be activated via hotkey. When activated, the preset area appears centered on screen with size locked - user just positions it and starts recording.

## 2. Overall Status
Planning phase - architecture designed, implementation plan ready for review.

## 3. Stories Breakdown

| Story ID | Story Name / Objective | Status | Deliverable | Link to Details |
| :--- | :--- | :--- | :--- | :--- |
| S01 | Backend Store & Types | Planned | area_presets.rs, type generation | Inline |
| S02 | Frontend Store Integration | Planned | store.ts update | Inline |
| S03 | Cropper Lock Mode | Planned | Cropper.tsx resizeLocked prop | Inline |
| S04 | Overlay Preset Support | Planned | windows.rs, target-select-overlay.tsx | Inline |
| S05 | Hotkey Integration | Planned | hotkeys.rs, lib.rs event handling | Inline |
| S06 | Settings UI | Planned | hotkeys.tsx Area Presets section | Inline |
| S07 | Start Immediately Mode | Planned | Event listener enhancement | Inline |

## 4. Story Details

### S01 - Backend Store & Types
**Acceptance Criteria:**
- [ ] `AreaPreset` struct defined with id, name, width, height, start_immediately, hotkey fields
- [ ] `AreaPresetsStore` struct defined with presets vector
- [ ] Store getter implemented following existing patterns (HotkeysStore, PresetsStore)
- [ ] Types auto-generate to TypeScript correctly
- [ ] Hotkey stored directly in preset (not in global HotkeysStore) to support dynamic presets

**Tasks/Subtasks:**
- [ ] Create `apps/desktop/src-tauri/src/area_presets.rs`
- [ ] Import `Hotkey` type from hotkeys.rs (make it pub if needed)
- [ ] Define `AreaPreset` struct with Serialize, Deserialize, Type derives
- [ ] Define `AreaPresetsStore` struct
- [ ] Implement `AreaPresetsStore::get()` method
- [ ] Add `mod area_presets;` to lib.rs
- [ ] Use `#[serde(default)]` on optional fields for forward compatibility
- [ ] Run cargo build to verify compilation

**Code Structure:**
```rust
use crate::hotkeys::Hotkey;

#[derive(Serialize, Deserialize, Type, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AreaPreset {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub start_immediately: bool,
    #[serde(default)]
    pub hotkey: Option<Hotkey>,
}

#[derive(Serialize, Deserialize, Type, Default)]
pub struct AreaPresetsStore {
    pub presets: Vec<AreaPreset>,
}
```

**Design Decision:** Hotkeys stored in `AreaPreset.hotkey` rather than global `HotkeysStore` because:
- HotkeyAction enum is used as HashMap key (requires Eq, Hash) - doesn't support dynamic indices
- Area presets are dynamic (user creates N presets) vs fixed action types
- Keeps preset data self-contained for easier management

---

### S02 - Frontend Store Integration
**Acceptance Criteria:**
- [ ] `areaPresetsStore` declared in store.ts
- [ ] TypeScript types generated and importable
- [ ] Store supports get/set/createQuery operations

**Tasks/Subtasks:**
- [ ] Add `areaPresetsStore` to `apps/desktop/src/store.ts`
- [ ] Verify types generated in `utils/tauri.ts`
- [ ] Test store operations manually

---

### S03 - Cropper Lock Mode
**Acceptance Criteria:**
- [ ] `resizeLocked` prop added to Cropper component
- [ ] When locked, resize handles are hidden
- [ ] Drag-to-reposition still works when locked
- [ ] Visual indicator shows size is locked
- [ ] Keyboard resize shortcuts disabled when locked

**Tasks/Subtasks:**
- [ ] Add `resizeLocked?: boolean` prop to Cropper.tsx
- [ ] Skip rendering resize handles when locked (lines 1108-1225 in existing code)
- [ ] Preserve drag functionality (`onRegionPointerDown` handler)
- [ ] Disable overlay resize creation (`onOverlayPointerDown` returns early when locked)
- [ ] Disable keyboard resize (skip Meta+arrow handling in `keyboardActionLoop`)
- [ ] Add subtle visual indicator (dashed border or "Size locked" tooltip)

**Specific Code Locations to Modify:**
- `handleResizePointerMove` (lines ~696-774): skip when locked
- Resize handles render block (lines ~1108-1225): skip when locked
- `onOverlayPointerDown` (lines ~829-875): return early when locked
- `keyboardActionLoop` meta key handling (lines ~893-935): skip resize when locked

---

### S04 - Overlay Preset Support
**Acceptance Criteria:**
- [ ] TargetSelectOverlay window accepts preset dimensions via URL params
- [ ] Cropper initializes centered on display with preset dimensions
- [ ] Cropper resizeLocked is true when preset provided
- [ ] Dimensions badge shows "1280×720 locked"
- [ ] All existing TargetSelectOverlay call sites updated

**Tasks/Subtasks:**
- [ ] Modify `windows.rs` ShowCapWindow::TargetSelectOverlay to add optional fields:
  ```rust
  TargetSelectOverlay {
      display_id: DisplayId,
      target_mode: Option<RecordingTargetMode>,
      preset_width: Option<u32>,   // NEW
      preset_height: Option<u32>,  // NEW
  }
  ```
- [ ] Update URL generation in windows.rs to include preset params when provided
- [ ] Update ALL existing call sites to pass `preset_width: None, preset_height: None`:
  - `target_select_overlay.rs::open_target_select_overlays()`
  - `target_select_overlay.rs::prewarm_overlays()`
  - Any other callers
- [ ] Modify `target-select-overlay.tsx` to parse presetWidth/presetHeight from URL params
- [ ] Calculate centered position using `CursorMonitorInfo::get()` pattern from windows.rs
- [ ] Pass `resizeLocked={true}` to Cropper when preset active
- [ ] Add dimensions badge UI (e.g., "1280×720 locked")

---

### S05 - Hotkey Integration
**Acceptance Criteria:**
- [ ] Area preset hotkeys registered independently from HotkeyAction system
- [ ] Pressing preset hotkey loads preset and emits event
- [ ] `RequestOpenAreaPreset` event defined and handled
- [ ] Event listener opens overlay with preset params
- [ ] Hotkeys are registered on app init and when presets change
- [ ] Hotkeys are unregistered when presets are deleted

**Design Note:** Area preset hotkeys are stored in `AreaPreset.hotkey` and registered separately from the main `HotkeyAction` system because:
- HotkeyAction is used as HashMap key (requires static, hashable variants)
- Presets are dynamic (user can create N presets)
- Avoids polluting HotkeyAction enum with numbered variants

**Tasks/Subtasks:**
- [ ] Add `init_area_preset_hotkeys(app: &AppHandle)` function in area_presets.rs
- [ ] Register all preset hotkeys from store during app init (called from hotkeys::init or lib.rs setup)
- [ ] Add command to re-register preset hotkeys when store changes (called from frontend after save)
- [ ] Global shortcut handler checks if pressed key matches any preset hotkey
- [ ] When matched, emit `RequestOpenAreaPreset { preset }` event
- [ ] Define `RequestOpenAreaPreset { preset: AreaPreset }` event in lib.rs
- [ ] Add `RequestOpenAreaPreset::listen_any_spawn` in lib.rs setup block
- [ ] Listener checks `start_immediately` flag and either:
  - Opens TargetSelectOverlay with preset params, OR
  - Calculates centered bounds and calls startRecording directly

**Event Flow:**
```
Hotkey press → global_shortcut handler
  → Check if matches any preset hotkey (iterate AreaPresetsStore.presets)
  → If match: emit RequestOpenAreaPreset { preset }
  → Listener in lib.rs receives event
  → Check preset.start_immediately:
      - false: open_target_picker with preset_width/preset_height
      - true: calculate centered bounds, call commands.startRecording()
```

**Hotkey Registration:**
```rust
pub fn register_area_preset_hotkeys(app: &AppHandle) -> Result<(), String> {
    let store = AreaPresetsStore::get(app)?.unwrap_or_default();
    let global_shortcut = app.global_shortcut();

    for preset in &store.presets {
        if let Some(hotkey) = &preset.hotkey {
            global_shortcut.register(Shortcut::from(*hotkey)).ok();
        }
    }
    Ok(())
}
```

---

### S06 - Settings UI
**Acceptance Criteria:**
- [ ] "Area Presets" section appears in Settings > Shortcuts page
- [ ] Users can add new presets with name and dimensions
- [ ] Users can edit existing presets
- [ ] Users can delete presets (with hotkey unregistration)
- [ ] Users can assign hotkey per preset (reusing HotkeyText pattern)
- [ ] "Start immediately" toggle per preset
- [ ] Input validation: name non-empty, dimensions >= 150, dimensions positive integers

**Tasks/Subtasks:**
- [ ] Add "Area Presets" section header and description to hotkeys.tsx (after existing hotkey mappings)
- [ ] Reuse existing `HotkeyText` component for displaying hotkey badges
- [ ] Reuse existing keydown capture pattern (`createEventListener`, `listening` signal)
- [ ] Create preset list display showing name, dimensions, hotkey, start_immediately toggle
- [ ] Create "Add Preset" button with inline form or modal:
  - Name input (text)
  - Width input (number, min 150)
  - Height input (number, min 150)
  - Start immediately toggle
- [ ] Implement preset editing (click row to edit inline)
- [ ] Implement preset deletion with confirmation toast
- [ ] On delete: call command to unregister hotkey before removing from store
- [ ] On save: call command to re-register updated hotkeys
- [ ] Wire up `areaPresetsStore.set()` for persistence
- [ ] Generate unique IDs using `crypto.randomUUID()` or similar

**UI Layout:**
```
Area Presets
Create fixed-size recording areas with hotkey triggers.

+------------------------------------------+
| 720p Recording    | 1280×720 | ⌘⌥1 | ⚡ |
| 1080p Recording   | 1920×1080| ⌘⌥2 |   |
+------------------------------------------+
[+ Add Preset]

⚡ = Start immediately enabled
```

**Pattern References:**
- Keydown capture: hotkeys.tsx lines 46-78
- HotkeyText component: hotkeys.tsx lines 208-234
- List rendering: hotkeys.tsx lines 101-202 (Index/Match structure)

---

### S07 - Start Immediately Mode
**Acceptance Criteria:**
- [ ] When preset has `start_immediately: true`, hotkey starts recording directly
- [ ] Recording area is centered on current display
- [ ] No overlay positioning step required
- [ ] Works correctly with current recording mode (studio/instant)

**Tasks/Subtasks:**
- [ ] Modify RequestOpenAreaPreset listener to check start_immediately flag
- [ ] If true: calculate centered bounds, call startRecording directly
- [ ] If false: open overlay for positioning (existing flow)
- [ ] Test with both modes

---

## 5. Technical Considerations

### Multi-Monitor Handling
- Preset should center on the display where cursor is located
- Use existing `scap_targets::Display` APIs to get current display bounds
- Logical pixels used for dimensions (auto-scaled for HiDPI)

### Preset Validation
- Validate preset dimensions don't exceed display size
- Clamp or warn if preset is larger than display
- Minimum size: 150x150 (matching existing MIN_SIZE constant)

### Hotkey Conflicts
- Check for conflicts when assigning preset hotkeys
- Warn user if hotkey already assigned to another action/preset

### Store Migration
- New store key "area_presets" - no migration needed
- Empty store defaults to empty presets array

### Type Generation
- Types auto-generated via tauri_specta
- Frontend types appear in `apps/desktop/src/utils/tauri.ts`
- Run desktop dev to regenerate after Rust changes

## 6. Relevant Rules

- **CLAUDE.md**: No code comments, follow Rust clippy lints, use existing patterns
- **Desktop patterns**: Use tauri_specta events, follow store.ts declareStore pattern
- **UI patterns**: Match existing Settings page styling, use @cap/ui-solid components
- **Hotkey patterns**: Follow existing HotkeyAction enum pattern, use set_hotkey command

## 7. Files to Modify

| File | Change Type | Description |
| :--- | :--- | :--- |
| `apps/desktop/src-tauri/src/area_presets.rs` | NEW | Store types and helpers |
| `apps/desktop/src-tauri/src/lib.rs` | MODIFY | Add module, event, listener |
| `apps/desktop/src-tauri/src/hotkeys.rs` | MODIFY | Add HotkeyAction variant, handler |
| `apps/desktop/src-tauri/src/windows.rs` | MODIFY | Add preset params to overlay window |
| `apps/desktop/src/store.ts` | MODIFY | Add areaPresetsStore |
| `apps/desktop/src/components/Cropper.tsx` | MODIFY | Add resizeLocked prop |
| `apps/desktop/src/routes/target-select-overlay.tsx` | MODIFY | Handle preset initialization |
| `apps/desktop/src/routes/(window-chrome)/settings/hotkeys.tsx` | MODIFY | Add Area Presets UI section |

## 8. Verification Plan

1. **Unit Verification:**
   - Rust types compile without errors
   - TypeScript types generate correctly
   - Store operations work (get/set)

2. **Integration Verification:**
   - Create preset in Settings UI
   - Assign hotkey to preset
   - Press hotkey → verify overlay shows with correct dimensions
   - Verify resize is locked, drag works
   - Click Start → verify recording starts with correct area

3. **Edge Cases:**
   - Preset larger than display → should clamp/warn
   - Multiple presets → each hotkey works independently
   - Start immediately mode → no overlay, recording starts centered
   - Multi-monitor → preset centers on cursor's display
