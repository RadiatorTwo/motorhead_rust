# World Scene and Sun Shadows Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The race's whole world (track, objects, cars) as a port-side GPU scene in world space, and sun shadows from it drawn into the game's Glide picture.

**Architecture:** `src/scene.rs` reads the track's and cars' meshes from the game's loaded memory once at a race's start (approach B) and hands them to `win32::platform::scene` (GPU buffers, matrices, camera, sun). A shadow pass (cascaded shadow maps) runs before Glide's 3D each picture; `glide.rs`' fragment shader turns each 3D pixel back into a world position from its depth and darkens it by the shadow.

**Tech Stack:** Rust, glow (OpenGL 3.3 core as `glide.rs` uses it), the recomp runtime (`Us` addresses, hooks, `guest_call`), `rtools` for disassembly.

**Spec:** `docs/superpowers/specs/2026-12-13-world-scene-design.md`

## Global Constraints

- Nothing derived from the EXE or the game files goes into the repo (no dumped meshes, no .obj, no tables of game data). Dumps go to the scratchpad only.
- Every game address is a `Us(0x...)` of the reference version and goes into `data/symbols.txt` with a short description.
- Shadows setting: F10 Display row "Shadows", Off / Low / Medium / High, REG_DWORD `Shadows` (0..3), default 3 (High). No automatic lowering for weak GPUs.
- Off costs nothing: no shadow pass, the shader's way as before (frame rate on rec8 equal to before within noise).
- The game's picture is not changed except by the shadow's darkening of 3D pixels; HUD and 2D untouched.
- Savestates, replays and race logs unaffected (the scene lives outside guest memory).
- Order: reference version first, stop after the .obj check, then shadows, then 1.0.
- Commits: local, no `Co-Authored-By` or other AI lines (`git log -1 --format=%B` before any push); push only after asking the user.
- Test runs of the game: `Start-Process -Wait` with `MOTORHEAD_BACKGROUND=1`.

## Review Focus

- A camera inside or very close to a caster (in-car view, a car beside the camera): no shadow acne, no whole-screen darkening. Test in Task 6 (`shadow_bias_no_self_shadow`).
- Pixels without depth (sky, halos, HUD, 2D drawn with depth off): never shadowed. Test in Task 6 (`depth_off_unshadowed`).
- Wide and high resolutions and MSAA (the depth is multisampled): the world position must use the same sample's depth. Checked in Task 6 by screenshots at 1920x1080, MSAA 8x.
- Interpolated pictures between logic frames: the cars' shadows must follow the drawn (interpolated) cars, not the logic frame's. Task 5 takes the matrices from `pictures.rs`' interpolation.
- A second race, another track, or a restart from the race's menu: the old scene freed, the new one built; no shadows of the previous track. Test in Task 3 (`scene_replaced_on_new_race`).

---

### Task 1: Reverse engineering the loaded world (reference version)

No product code. The deliverable is knowledge, written down.

**Files:**
- Modify: `data/symbols.txt` (every function and structure found)
- Create: `docs/superpowers/specs/2026-12-13-world-scene-layout.md` (the structures' layouts: fields, sizes, how lists are linked, what is static and what moves; addresses and field offsets only, no game data)

**Interfaces:**
- Produces: the layout document, which Task 2 implements. It must answer: (a) where the list of the track's objects starts and how to walk it; (b) per object: its mesh (points +0x8c, normals +0x94, faces and their count, LODs), its placement (matrix or motion path), material flags (alpha, reflection, texture); (c) the cars' meshes and parts (body, wheels, LODs; the .MYO files OBJ0..3) and how Car_Matrix 0x49dad0 places them; (d) the sky and what is drawn without depth; (e) whether the whole track stays in memory for the whole race; (f) the light direction used by 0x455e40 / 0x455fb8 (the sun, if there is one); (g) any car shadows the game draws itself (a blob or projected shape) and the function that draws them.

- [ ] **Step 1: Make sure the reference version runs.** `game_files` may hold the 1.0 image (CLAUDE.md). The log's version line must say the reference; else install the reference from `game_images/Motorhead (USA)` into a separate game folder (ask the user before replacing `game_files`).
- [ ] **Step 2: Disassemble.** `rtools dis <motor.exe> all > <scratchpad>/ref.dis`. Start points: the track loader 0x4706d8 (path [0x79eebc]), Glide_Scene 0x4bc2f8, Race_Draw 0x4775d8, every caller of Render_Polygons 0x456d4c, the light functions 0x455e40 and 0x455fb8.
- [ ] **Step 3: Probe at run time.** A local-only switch (not committed, or committed as `MOTORHEAD_SCENE_PROBE=1` if it stays useful) in `polygons.rs`' entry: log each distinct object pointer (edx) once with [+0x34..+0xe4] and its face count, on a replay (`MOTORHEAD_INPUT=@rec1.txt`). Then search guest memory (.bss 0x510000.., the heap) for those pointers to find the lists that hold them.
- [ ] **Step 4: Check completeness (e).** Count the objects reachable from the list(s) at the race's start against those the probe sees over a full lap. Every object seen must be reachable at the start.
- [ ] **Step 5: Write the layout document and `data/symbols.txt` entries.** Answer (a)..(g); mark each field as checked (seen in code and at run time) or inferred.
- [ ] **Step 6: Commit** `data/symbols.txt` and the layout document.

### Task 2: Scene reader and .obj dump

**Files:**
- Create: `src/scene.rs`
- Create: `crates/win32/src/platform/scene.rs` (the `Mesh` type and the scene store; GPU parts come in Task 4)
- Modify: `src/lib.rs` (mod scene), `crates/win32/src/platform/mod.rs` (pub mod scene)

**Interfaces:**
- Consumes: the layout document of Task 1.
- Produces, in `win32::platform::scene`:
  ```rust
  pub struct Mesh {
      pub id: u32,                 // the game object's guest address
      pub positions: Vec<[f32; 3]>,// object space
      pub normals: Vec<[f32; 3]>,  // per vertex, object space
      pub indices: Vec<u32>,       // triangles (quads and fans split)
      pub placement: Placement,
      pub casts: bool,             // false: sky, alpha-only faces, what the layout says casts nothing
  }
  pub enum Placement { Static([f32; 12]), Dynamic }  // 3x4 object-to-world, rows as the game keeps them
  pub fn set_world(meshes: Vec<Mesh>);
  pub fn clear();
  pub fn write_obj(meshes: &[Mesh], out: &mut impl std::io::Write) -> std::io::Result<()>;
  ```
- Produces, in `src/scene.rs`: `pub fn read_world() -> Vec<Mesh>` (walks guest memory as Task 1 found) and `pub fn on_race_start()` (called once after the track is loaded and before the first picture: `set_world(read_world())`, and with `MOTORHEAD_SCENE_DUMP=<file.obj>` writes `write_obj` of the world, static placements applied, cars at their start matrices).

- [ ] **Step 1: Write the failing test** `write_obj_applies_static_placement` in `crates/win32/src/platform/scene.rs`: one triangle (0,0,0), (1,0,0), (0,1,0), `Placement::Static` translating by (10, 0, 0); the output's `v` lines are `v 10 0 0`, `v 11 0 0`, `v 10 1 0` and there is one `f 1 2 3`.
- [ ] **Step 2: Run** `cargo test -p win32 write_obj_applies_static_placement`: FAIL (not defined).
- [ ] **Step 3: Implement** `Mesh`, `Placement`, `write_obj` (one `o <id hex>` group per mesh, indices offset across meshes), `set_world`, `clear` (a `Mutex<Vec<Mesh>>` for now).
- [ ] **Step 4: Run the test:** PASS.
- [ ] **Step 5: Implement `read_world` and `on_race_start`** in `src/scene.rs` from the layout document; hook point for `on_race_start` as Task 1 found it (the loader's return or the race's first frame in `frames.rs`).
- [ ] **Step 6: Run a replay with the dump:** `MOTORHEAD_SCENE_DUMP=<scratchpad>/track1.obj`, `MOTORHEAD_INPUT=@rec1.txt`. Expected: the file exists, its vertex count is logged, no crash.
- [ ] **Step 7: Commit** (the code only; never the .obj).

### Task 3: STOP: check the world with the user

- [ ] **Step 1:** Render the .obj (a small script in the scratchpad, top view and a view from the start line, PNG) and put it beside a `MOTORHEAD_SHOT` of the race from the same place.
- [ ] **Step 2:** Show the user. Expected: the whole track, objects in place, cars at the start grid.
- [ ] **Step 3: If anything is missing** (sections not in memory, meshes freed): stop this plan; the reader is rewritten to read `.MYW`/`.MYO` from the track's folder (the spec's fallback); a short plan amendment first.
- [ ] **Step 4: Write the failing test** `scene_replaced_on_new_race` (in `crates/win32/src/platform/scene.rs`): `set_world` with mesh id 1, then `set_world` with mesh id 2; the store holds only id 2. Then a game check: two races on different tracks in one run (scripted input), two dumps, each only its own track.
- [ ] **Step 5:** Make it pass (set_world replaces; `clear` at the race's end, where Task 1 found it).
- [ ] **Step 6:** PLAN.md: a section "World scene" with the state. Commit.

### Task 4: GPU scene, camera and sun

**Files:**
- Modify: `crates/win32/src/platform/scene.rs`
- Modify: `src/scene.rs`, `src/pictures.rs` (hand over the interpolated car matrices)

**Interfaces:**
- Consumes: `Mesh`, `set_world` (Task 2).
- Produces, in `win32::platform::scene`:
  ```rust
  pub struct Camera { pub rotation: [f32; 9], pub place: [f32; 3], pub focal: f32, pub aspect: f32, pub near: f32, pub far: f32 }
  pub fn set_camera(c: Camera);                 // each picture, from 0x739f80 (+0 focal, +4 near, +8 far, +0x18 aspect, +0x1c rotation, +0x40 place) as drawn
  pub fn set_matrix(id: u32, m: [f32; 12]);     // each picture, Dynamic meshes (cars)
  pub fn set_sun(dir: [f32; 3]);                // towards the sun, world space, normalized
  pub fn view_position(px: f32, py: f32, w: f32, screen: Screen) -> [f32; 3];  // a pixel and its w back to camera space
  pub fn world_from_view(c: &Camera, v: [f32; 3]) -> [f32; 3];
  pub struct Screen { pub center: [f32; 2], pub scale: [f32; 2] }  // the projection's 0x521298/0x52129c and 0x4d17c4/0x4d17c8 as the picture used them
  ```
  The GPU side: one VAO per mesh (positions only for the shadow pass), uploaded on `set_world` from the GL thread (`glide.rs`' context), freed on `clear`.

- [ ] **Step 1: Write the failing test** `view_position_inverts_project`: take `project.rs`' formulas (w, screen x, y for a point through a matrix) for five points (near, far, off-centre, at the edges); `view_position` of the projected x, y, w gives the camera-space point back within 1e-4 relative.
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement** `view_position`, `world_from_view`, `Camera`, `Screen`.
- [ ] **Step 4: Run:** PASS. Also `world_from_view_round_trip` (camera turned 30 degrees and moved; world -> view by the game's way -> back).
- [ ] **Step 5: Implement** `set_camera`, `set_matrix`, `set_sun`, the GPU upload. In `src/scene.rs`: the sun from Task 1 (f): the game's light direction if found, else a per-track table `fn sun_for(track: u32) -> [f32; 3]` with one entry per track chosen by screenshot (the values are our choice, not game data).
- [ ] **Step 6:** `cargo build --release`, a replay: no change in the picture, no errors. Commit.

### Task 5: Shadow maps

**Files:**
- Create: `crates/win32/src/platform/shadow.rs`
- Modify: `crates/win32/src/platform/mod.rs`, `crates/win32/src/platform/glide.rs` (call the pass before the race's 3D: at the scene's start, Glide_Scene 0x4bc2f8's first 3D batch)

**Interfaces:**
- Consumes: Task 4's scene (VAOs, matrices, camera, sun).
- Produces:
  ```rust
  pub struct Quality { pub size: u32, pub cascades: u32, pub pcf: u32 }  // pcf: taps per side
  pub const QUALITY: [Quality; 3] = [  // Low, Medium, High
      Quality { size: 1024, cascades: 2, pcf: 2 },
      Quality { size: 2048, cascades: 3, pcf: 3 },
      Quality { size: 4096, cascades: 4, pcf: 5 },
  ];
  pub fn cascade_splits(near: f32, far: f32, n: u32, lambda: f32) -> Vec<f32>; // n+1 values, lambda 0.75 (log/linear mix)
  pub fn light_matrix(sun: [f32; 3], corners: &[[f32; 3]; 8], size: u32) -> [[f32; 4]; 4]; // ortho, snapped to whole texels
  pub fn render(gl: &glow::Context, q: &Quality) -> ShadowMaps;  // depth texture array + matrices + splits, for the shader
  ```
  Static casters are rendered into a per-cascade static map only when that cascade's snapped window moves out of a 25% margin; each picture the static map is copied to the working map and the dynamic casters (cars) drawn over it. Same picture as drawing all each time.

- [ ] **Step 1: Write the failing tests:** `cascade_splits_monotonic` (first = near, last = far, strictly increasing, n+1 values); `light_matrix_contains_corners` (all eight corners inside [-1, 1] in x, y, z); `light_matrix_snaps` (moving the corners by a quarter texel gives the same matrix).
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement** `cascade_splits`, `light_matrix`.
- [ ] **Step 4: Run:** PASS.
- [ ] **Step 5: Implement** `render` (depth-only program, front-face culling off, slope-scaled polygon offset) and the static-cache scheme above.
- [ ] **Step 6:** A debug switch `MOTORHEAD_SHADOW_SHOT=<file.png>` writes cascade 0 as a picture; check on a replay that cars and objects appear. Commit.

### Task 6: Shadows in the Glide shader

**Files:**
- Modify: `crates/win32/src/platform/glide.rs` (fragment shader, uniforms, the batch's state)

**Interfaces:**
- Consumes: `ShadowMaps` (Task 5), `Screen` and `Camera` (Task 4).
- Produces: a uniform `shadow_on` and the shader's way: for a 3D pixel with depth (depth_mode != 0 and the race's 3D), camera-space position from its w (the vertex's oow interpolated, the same value written to gl_FragDepth), world position, cascade by view depth, PCF lookup, `colour.rgb *= mix(1.0, 1.0 - STRENGTH, shadow)`. `const STRENGTH: f32 = 0.45` (to be tuned with the user by screenshots).

- [ ] **Step 1: Write the failing tests** (on the shader's maths, ported as a Rust function `shade(depth_mode, w, in_shadow_depth, map_depth) -> f32`): `depth_off_unshadowed` (depth_mode 0 gives 1.0); `shadow_bias_no_self_shadow` (a surface sampled against its own depth, within the bias, gives 1.0).
- [ ] **Step 2: Run:** FAIL. **Step 3:** Implement the function and the same lines in GLSL. **Step 4:** PASS.
- [ ] **Step 5:** Screenshots of rec1 at the start line, mid-lap and in-car view, Shadows off and High, at 1920x1080 MSAA 8x. Show the user; tune STRENGTH with them (the baked-light question).
- [ ] **Step 6:** Commit.

### Task 7: The Shadows setting

**Files:**
- Modify: `crates/win32/src/platform/shadow.rs` (setting), `crates/win32/src/platform/options.rs` (row), `src/lib.rs` (row on the Display page next to `anti_aliasing()`)

**Interfaces:**
- Produces: `pub fn shadows() -> u32` (REG_DWORD `Shadows`, 0..3, default 3, env `MOTORHEAD_SHADOWS` overrides, as `glide::msaa`), `pub fn set_shadows(n: u32)`, `pub fn shadows_row() -> Row` (`Row::choice("Shadows", "Sun shadows of the track, objects and cars", ...)`, choices Off, Low, Medium, High).

- [ ] **Step 1: Write the failing test** `shadows_default_high` (no registry value: 3; a value of 7: 3; a value of 1: 1), as `glide.rs`' setting tests do.
- [ ] **Step 2: Run:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Off: no `render` call and `shadow_on` 0. Measure rec8 `MOTORHEAD_VSYNC=0`, Shadows Off against the commit before Task 4 (equal within noise), then High (note the numbers in PLAN.md). Commit.

### Task 8: The game's own car shadows

Only if Task 1 (g) found any.

**Files:**
- Modify: `src/hooks.rs` (hook the function Task 1 named), `data/symbols.txt`

- [x] **Step 1:** Hook it: with `shadow::shadows() != 0` return without drawing (registers as the function leaves them, checked against its code); else `call_original`.
- [x] **Step 2:** Screenshots Off and High: one shadow per car in each. Commit.

### Task 9: Version 1.0

**Files:**
- Modify: `data/pairs-v10.txt`, `data/map-v10.txt`, `src/hooks.rs` (`V10`), `src/scene.rs` (`hooks::v10()` differences)

- [x] **Step 1:** Every `Us(0x...)` of Tasks 1-8 into us.txt; `rtools vermatch ref.exe new.exe --seeds us.txt --pairs data/pairs-v10.txt > data/map-v10.txt` (CLAUDE.md "Two versions": each data address checked by hand).
- [x] **Step 2:** The object and car layouts compared in 1.0's code (players 0x2ab4 apart); differences in `src/scene.rs` by `hooks::v10()`.
- [x] **Step 3:** The .obj dump on 1.0 (demo race), compared as in Task 3. Then screenshots with shadows.
- [x] **Step 4:** The reference still works (one replay). PLAN.md updated. Commit; ask the user before pushing.
