# World scene: the race's world on the GPU (design)

2026-12-13. Status: draft, for the user's approval.

## Intent

The race should get modern lighting: real shadows first, then ambient occlusion, bloom,
dynamic lights, and in the end reflections and maybe ray or path tracing. All of these but
bloom need what the Glide stream never carries: the whole world in world coordinates, with
normals, including what is outside the picture. The game hands Glide only projected,
already culled, depth-sorted screen triangles.

So the foundation is a **world scene**: the track and every object and car, held by the port
on the GPU in world space, kept in step with the game each picture. Effects are built on it.
This document covers the scene and the first effect on it, sun shadows.

## Goals

1. The whole track (all its geometry, also far outside the view) and all cars as GPU meshes in
   world space, with normals, loaded once at a race's start from the game's own loaded data
   in memory (the user's choice, approach B below).
2. Each picture: the cars' world matrices (interpolated as `pictures.rs` interpolates them),
   the camera, moving track objects if any.
3. Glide's fragment shader can turn each 3D pixel back into a world position (from its depth
   and the camera) and look up the scene's results (first: a shadow map).
4. First effect: sun shadows of cars and track objects on the track and on cars, softened
   (PCF), with an F10 Display switch (off / on, maybe quality steps).
5. The scene is a faithful copy of the game's data: every structure field used is found and
   named (`data/symbols.txt`), no guessed geometry.
6. Works on both versions (reference and 1.0), as every hook does.

## Non-goals (for this step)

- AO, bloom, dynamic lights, reflections, ray tracing: later steps, each its own design. The
  scene's format must not block them (complete world, normals, materials, per-object ids).
- Changing what the game draws: the game's own picture stays as it is; effects only modulate
  it in the shader.
- Parsing the track files on disk (.MYW, .MYO, packed): the game's loaded memory is the
  source, unless the stop after the reverse engineering shows it is incomplete (see Order).

## Anti-goals (a failure even if it works)

- Shadows that pop, swim or flicker as the camera moves, or a shadow that appears only once
  an object has been in view.
- Double darkening where the track already has light baked into its vertex colours, so that
  the result looks worse than the original.
- Lower picture quality to suit weak GPUs without the player choosing it. Off must cost
  nothing; Low/Medium are the player's way to trade quality for speed.
- Anything derived from the EXE or the game files in the repo.

## Constraints

- The race's picture comes from the game's code through Glide (`glide.rs`), at any resolution,
  wide, MSAA, interpolated pictures between 60 Hz logic frames (`frames.rs`, `pictures.rs`).
- Depth: Glide's 3D is drawn with a depth buffer (DEPTH_COMPONENT32F; w- or z-buffer as the
  game sets it). Some things may be drawn without depth (sky, halos, HUD, sprites): those get
  no effect.
- Camera: 0x739f80 (focal length, near, far, aspect, rotation +0x1c, place +0x40). Cars:
  0x7499a9 + i x 0x2c00, Car_Matrix 0x49dad0. Render_Polygons 0x456d4c knows an object's
  layout: matrix +0x34, points +0x8c (12 bytes), normals +0x94, faces (points' indices u16
  +8, normals +0xc, colours +0x10, texture +0x14, uvs +0x18).
- The track's files define no sun (no lights in the .lws). The game has point lights (halos
  and lens flares, list at 0x52107c, tested by 0x4be458): not a sun, but the base for dynamic
  lights later. The game shades by normals (0x455e40, 0x455fb8): it may keep a light
  direction in memory.
- GPU budget: the Iris Xe laptop is GPU bound at 1080p (~80 fps). The 5800X3D is CPU bound
  (280-1000 fps).
- GL as `glide.rs` uses it now (glow, the present thread's shared context); Linux as Windows.

## Approaches

- **A: capture per picture from Render_Polygons.** Every face passing 0x456d4c turned back
  into world space. Fast to a first shadow, but only what the game has not culled: no casters
  behind the camera, and a dead end for ray tracing. Not chosen.
- **B: the whole world from the game's loaded memory, once at a race's start** (chosen by the
  user). Find the structures the track loader fills (world, objects, LODs, materials), build
  the GPU scene from them; cars from their objects and Car_Matrix. Complete from the first
  picture; the natural base for AO and ray tracing. Costs reverse engineering up front before
  anything is seen.
- **C: collect objects as they first pass 0x456d4c and keep them.** Quick start, grows towards
  B, but the world is incomplete until seen (the anti-goal above). Not chosen.

## The design

### 1. Reverse engineering (first, before any rendering)

- From the track loader (the path [0x79eebc] passed to 0x4706d8) to the structures it fills:
  the world's object list, each object's mesh (points, normals, faces, LODs), its placement
  (static matrix or a place in a motion path, `*_move.lws`), its material (texture, colour
  mode, flags such as reflection, alpha).
- How Glide_Scene 0x4bc2f8 / Race_Draw reach those objects (what is culled where), so we know
  every object kind (track parts, objects, sky, halos, cars and their LODs and parts such as
  wheels).
- Results by address in `data/symbols.txt`; a test tool (`rtools` or a switch) that dumps the
  loaded scene as an .obj in the scratchpad to check it by eye against the race.
- The same on 1.0 (CLAUDE.md "Two versions": vermatch, pairs by hand).

### 2. The scene (Rust, `src/scene/`, the GL part in `win32`)

- At a race's start (after the track is loaded, before its first picture): walk the
  structures, build one vertex buffer per mesh in world space (or object space + a matrix),
  normals, an object id, a material index.
- Each picture: the cars' matrices (the same interpolation as the picture), the camera, moving
  objects.
- Kept beside the game, never written into guest memory. Savestates and replays unaffected.

### 3. Shadows (the first effect)

- A sun direction per track (see "Left to the builder"), a shadow map (cascaded: the track is
  large, the camera low) rendered from the scene each picture, before Glide's 3D.
- `glide.rs`' fragment shader: for 3D pixels with depth, world position from depth and the
  camera, the shadow map looked up (PCF), the colour darkened by a share (the shadow's
  strength). Only for the race's 3D, not the HUD or 2D.
- F10 Display: "Shadows" Off / Low / Medium / High (REG_DWORD `Shadows`), default High; off:
  no shadow pass, the shader's way as now. The user's decision: no picture quality given up
  for weaker machines by default; only the player lowers it, by this setting. Low/Medium
  change map sizes, cascades and the PCF kernel, nothing else.
- The static track's shadow (sun and track do not move) is rendered once and kept, only cars
  and moving objects each picture: the same picture, less work (not a quality step).
- The game's own car shadows, if it draws any (to be found): replaced while Shadows is on,
  the original's with Shadows off (the user's decision).

### Order (the user's decisions)

1. Reverse engineering on the reference version, then a stop: the loaded scene dumped as .obj
   and compared with the race. If memory does not hold the whole world (sections loaded on
   the way, raw meshes freed), the scene is read from the track's files (.MYW, .MYO) instead:
   still approach B, from disk.
2. Scene and shadows on the reference version.
3. Then 1.0 (CLAUDE.md "Two versions").

### 4. Checks

- The .obj dump against the race by eye (all of it there, in the right place).
- Screenshots (`MOTORHEAD_SHOT`) of replays with shadows on and off; frame rate with
  `MOTORHEAD_VSYNC=0` on rec8 before and after, off must equal before.
- Both versions.

## Left to the builder

- Module layout, buffer formats, the cascade count and sizes, PCF kernel.
- The sun direction: my call: the reverse engineering looks for the light direction the
  game's shading (0x455e40, 0x455fb8) uses; if there is one, it is the sun (shadows then
  agree with the cars' shading). Else one per track by hand (a small table, chosen by looking
  at the baked lighting).
- The baked-light question: how strong the shadow darkens where the track's vertex colours
  are already dark (my call: start with a fixed share and tune by screenshots with the user).
