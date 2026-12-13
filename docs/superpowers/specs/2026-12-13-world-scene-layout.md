# The loaded world: layout (reference version)

2026-12-13. Task 1 of `docs/superpowers/plans/2026-12-13-world-scene-shadows.md`. Addresses of
the reference version; field offsets only, no game data. "Checked": seen in the code and at
run time (`MOTORHEAD_SCENE_PROBE=1`, `src/scene.rs`). "Inferred": from the code only.

## How the race's 3D is drawn

- Race_Draw 0x4775d8 calls the renderer's +0x30 (Glide: 0x4bc2b4) with ecx = the object list
  0x77d984, edx = the world `W` = [[0x73aed0] + 0x1e84], ebx = [[0x73aed0] + 0x1e88], and
  on the stack 0x77fa54, 0x79ee84, 0x77e5bc, the view 0x73a118 (a copy of the camera
  0x739f80). 0x4bc2b4 passes them on to Scene_Build 0x450794. Checked (code).
- Scene_Build 0x450794 keeps them: [0x521214] = W, [0x521210] = the list, [0x52120c] = the
  view, then Track_Draw 0x44f438 and Objects_Draw 0x44f82c. Both build polygon lists through
  Object_Draw 0x458bec (Glide, Direct3D: renderer kind [0x520fe8] 2..4) or 0x44b4e4 (kind 1);
  Glide_Scene 0x4bc2f8 draws the lists. Checked (code).
- Object_Draw 0x458bec (eax the object, ebx 1 for the track, edx the object's light list):
  each face to Render_Polygons 0x456d4c. Checked (code and run time: the probe's objects are
  Render_Polygons' edx).

## (a) The track: a grid of cells

`W` = [[0x73aed0] + 0x1e84] (checked):

| offset | what |
|---|---|
| +0x00 | cells across (x), u32 |
| +0x04 | cells deep (z), u32 |
| +0x08, +0x0c | a cell's size in x, z (f32) |
| +0x10, +0x14, +0x18 | the world box's low corner x, y, z (f32); +0x10/+0x18 the grid's origin |
| +0x1c, +0x20, +0x24 | the box's high corner x, y, z (f32) |
| +0x28..+0x2a, +0x2c | ambient colour (3 bytes), its strength (f32) |
| +0x30..+0x32, +0x34 | the sun's colour (3 bytes), its strength (f32) |
| +0x38, +0x3c, +0x40 | the direction towards the sun, world space, unit length (f32): see (f) |
| +0x44 | the cells: `cells across x cells deep` records of 0x18 bytes, index z * across + x |

A cell (0x18 bytes, checked +0 and +0x10/+0x14 in code, +0 at run time):

| offset | what |
|---|---|
| +0x00 | the cell's track object (0: none); one object per cell |
| +0x08 | the cell's light list (point lights, see (f)): used for moving objects in the cell |
| +0x10, +0x14 | count and array of 0x78-byte light records (halos, lens flares) |

Track_Draw 0x44f438 walks only the cells under the view's corners, but the grid holds every
cell of the track: the probe found all of it at the race's first frame (see (e)).

## (b) An object (track parts, cars, moving objects)

From Object_Draw 0x458bec and Render_Polygons (checked at run time for the counts and
pointers):

| offset | what |
|---|---|
| +0x04..+0x24 | rotation 3x3 (f32, rows), object to world (moving objects; Car_Matrix 0x49dad0) |
| +0x28..+0x30 | place x, y, z (f32) |
| +0x34..+0x60 | world to camera, written each time the object is drawn (garbage before) |
| +0x64..+0x6c | the camera's place in object space, written each draw |
| +0x70..+0x7c | bounding sphere: centre x, y, z, radius (f32); tested against the view (0x44f3d8) |
| +0x80 | points, u16 |
| +0x82 | normals, u16 |
| +0x86 | faces, u16 |
| +0x8c | points: x, y, z f32 each (12 bytes) |
| +0x90 | face planes (16 bytes each), the face's +2 indexes them: back-face test 0x414b68 |
| +0x94 | normals: 12 bytes each |
| +0x98 | texture coordinates (4 bytes each), a textured face's +0x12/+0x1a/+0x1e indexes them |
| +0x9c | faces (see below) |
| +0xa0, +0xa4 | count and array of 0x78-byte light records (head and rear lights) |
| +0xa8 | set from the player record each frame (cars) |
| +0xac | non-zero: the object gets the game's car shadow (see (g)) |
| +0xb0 | the car's shadow points record (0: the default 0x4dc084) |
| +0xb8..+0xc0 | a colour tint (f32 x 3) |
| +0xd0 | LOD: the distance factor at which the next LOD is taken |
| +0xd4 | LOD: the next (lower detail) object, 0 none. The object itself is the most detailed. |
| +0xd8 | the first child (wheels and other parts), 0 none |
| +0xdc | a child's next sibling |

The track's objects keep their points in world space: Track_Draw writes the camera's matrix
(0x521244) into +0x34 unchanged and the camera's world place into +0x64 (0x44f76c). Their
+0x04..+0x30 are not used (inferred: the probe shows 0xcdcdcdcd there).

A child's +0x04..+0x30 is its placement relative to its parent (the drawn LOD): Objects_Draw
composes it with the parent's (0x442244) for the draw and puts the child's own back after
(0x4504c4..0x450588). One level only. Checked (code).

### Faces

A face starts with its kind (byte +0, 0..9), flags (+1), the plane's index (u16 +2), its
colour bytes' pointer or the colour (+4). Its points' indices (u16, object's +0x8c):

| kind | bytes | corners | points at |
|---|---|---|---|
| 0 | 0x10 | 3 | +0x08 |
| 1 | 0x14 | 4 | +0x08 |
| 2 | 0x18 | 3 | +0x08 (textured: uv +0x12, texture +0x14) |
| 3 | 0x18 | 4 | +0x08 (textured: uv +0x12, texture +0x14) |
| 4 | 0x18 | 3 | +0x10 (a colour per corner from +0x04) |
| 5 | 0x20 | 4 | +0x14 (a colour per corner from +0x04) |
| 6 | 0x20 | 3 | +0x10 (colours, textured: uv +0x1a, texture +0x1c) |
| 7 | 0x24 | 4 | +0x14 (colours, textured: uv +0x1e, texture +0x20) |
| 8 | 0x14 | 3 | +0x08 (reflecting with flags 0x60) |
| 9 | 0x18 | 4 | +0x08 (reflecting with flags 0x60) |

The kind's bits: 1 a quad (Render_Polygons: 4 corners), 2 textured, 4 a colour per corner,
8 reflecting. Checked (code: the jump table at 0x458bc4 read from the EXE, each way's
`add esi`; run time: the .obj dump).

## (c) Cars and moving objects

- The objects Objects_Draw draws, rebuilt each logic frame in Race_Frame (0x4766e9..0x476ca4):
  0x77d984, a null-terminated array of object pointers: each player's car object
  [0x7499a9 + i x 0x2c00] (8 players, those in the race), then the [0x4e3c28] moving objects
  of the array 0x77faf4, then one from 0x4650b8 in some views. Checked (code).
- A car's object: +0x04..+0x30 its world matrix (Car_Matrix 0x49dad0 copies it), LODs and
  children as above. The .MYO files' OBJ0..3 are, inferred, the LOD chain.
- The wheels (checked): each logic frame, with [0x73add4] != 0, Race_Frame
  (0x47636d..0x47647b) hangs four wheel objects on the car's object as its children: the
  player record (0x747e2c + i x 0x2c00) holds sets of four wheel pointers at +0x1b81 (16 bytes
  a set); the front pair from the set [+0x27f], the rear pair from the set [+0x283] (the
  set changes with the wheel's speed: blurred wheels). +0xd8 of the car = front left, then
  +0xdc. The LOD +0xd4 gets the same chain. Each wheel's +0x04..+0x30 is its place on the
  car (turning with the wheel). So the wheels are read each picture from the car's +0xd8
  chain, not kept by object.

## (d) Sky and what is drawn without depth

- No sky mesh in the world. The background (option Background, [0x73adcc]) is an image
  (inferred: not followed further; it casts nothing).
- Halos and lens flares (0x78-byte light records, cells' +0x14 and objects' +0xa4; options
  Halos [0x73adbc] -> [0x4dc23c]/[0x4dc240], LensFlares [0x73adb0] -> [0x4dc234]/[0x4dc238])
  are sprites drawn by 0x453a48: no casters.
- Skid marks (Skidmarks [0x73adc0] -> [0x4dc258], 0x452ecc) and the game's car shadows (g)
  are flat decals on the road: no casters.

## (e) Is the whole world in memory for the whole race?

Yes (checked). The probe (`MOTORHEAD_SCENE_PROBE=1`) on three demo races (idle in the menu;
two tracks): every object Render_Polygons drew over 3000 logic frames (a lap and more, up to
1065 objects) was reachable from the grid's cells or from the cars and movers (each with its
LODs and children, walked each frame). The grids held 733..1208 track objects (20 000..25 000
points), all present at the race's first frame. Nothing is loaded on the way.

## (f) The light: a sun exists

- W+0x38..+0x40 is a unit vector towards the light, in world space; W+0x30..+0x34 its colour
  and strength, W+0x28..+0x2c the ambient. Scene_Build copies the vector to 0x521114
  (0x450af5..0x450b27), each object's draw turns it into object space at 0x521120 (0x441e10).
- Only the software renderer's shading (0x443564, its polygon drawers 0x444618..0x447a00)
  uses it: lit = normal . 0x521120 > 0. Glide's shading (0x455e40, 0x455fb8) uses the
  ambient [0x5210e4..] and the cell's point lights only. So the Glide picture has no sun
  shading on cars; the track's light is baked in its colours.
- The cells' light lists (+0x08): point lights (a node: [+0] the light, [+4] the next; a
  light: +0x04 world place, +0x1c..+0x24 colour, +0x28 strength, +0x2c range); 0x44b818
  turns each into a direction in object space (+0x84) and a falloff for the object.
- Result: the sun for the shadows is W+0x38 (the game's own data), no table by hand.
  Which way is up in world space: inferred y (W's y range is small against x and z), to be
  checked against the sun's shadows in Task 4.

## (g) The game's own car shadows

- Option Shadow ("Off/On Shadow under cars", config +0xae0, the race's [0x73adc4]) ->
  0x45d138 -> [0x4dc248] (0x4733e6).
- Objects_Draw: for an object with +0xac != 0 and [0x4dc248] != 0, with Glide (renderer kind
  4) Car_Shadow 0x452784 (eax = the object): a shape under the car from its shadow points
  (+0xb0, the car file's shadowpoints1..4; default 0x4dc084), into the polygon lists. Kinds
  2..3 first smooth +0xe4..+0xf0 (0x44f911). Checked (code).
- 0x452784 saves ebx, ecx, edx, esi, edi, ebp and leaves through 0x450663 (the same pops):
  a hook that returns at once keeps every register but eax (not used by the caller after).
