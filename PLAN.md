# PLAN — Motorhead

## A race's graphics options forgotten (2026-12-28)

The user: view distance and reflections (Car shading), changed in a race's menu, were gone in
the next race. The game itself: after a race its menu takes car shading, perspective and view
distance from the race's config (0x48d605) and saves them (0x42a0c0), then the DetailMode's
preset sets them again (0x426ee0) unless it is Custom. `src/detail.rs` (hook on Config_Load
0x427740, 1.0 too): a race that changed one of the three turns the DetailMode to Custom, the
other visuals as the preset has them. A window closed in a race still loses them (the game
saves only when its menu is left). Seen by scripted runs with two races each: before, 80% and
Reflection again in the second race; now 100% and Glenz, on 1.0 100%.

## Steady frame rate (2026-12-14): more on the GPU, as in POD and Expendable

The user: over 1000 fps in a race, then again and again down to about 200 with hardly
anything changing in the picture; no single worst place, no reason to be seen. Not the
shadows (it was so before the world scene). Goal as in POD: a high frame rate without drops.
What is known: the rate follows what the game's code works through each picture on the CPU
(rec8: 4730 points a picture 240 fps, 524 points 1000 fps), and every picture between logic
frames runs Race_Draw 0x4775d8 again in full. The game's code is compiled once at the start
(Cranelift, `compiled.bin`): nothing is compiled during a race.
1. A log per picture (`MOTORHEAD_PICTURE_LOG=file`): its time, logic frame or picture
   between, points (0x414e54 calls), Render_Polygons calls, Glide's draws and triangles, the
   time in Race_Draw, waited for the pace, handed over. Slow pictures beside fast ones: what
   the slow ones have in common is the cause. Then the sampler on the slow stretches only.
   Done (2026-12-14, rec1, vsync off, unlimited, 1280x960, 8x MSAA, Shadows High; 12283
   pictures, 89% pictures between): p50 1.9 ms, p90 2.7, p99 3.1. The slow tenth against
   the fast quarter: points 2950 against 1085, Render_Polygons calls 1720 against 667, Glide
   vertices 8900 against 3290, draws 9 against 7; the picture's time is Race_Draw's (2.8
   against 1.1 ms, ~0.95 us a point); waited for the pace 0, handed over 0.01 ms, the logic
   frame's own work ~0.3 ms. So the cause is the geometry the game's drawing works through,
   nothing else. Sampler (350 fps window): spread over the drawing, 0x455e40 (shading by
   normals) 9%, Glide_Scene 5%, 0x414bac/0x414b68 7%, Object_Draw 2%, Car_Shadow 1%, our
   Rust (Render_Polygons, Glide) in many small entries, and an NVIDIA driver call
   (motorhead.exe+0x28cedb, not yet named) 11-17%.
   picture_log.rs and its lines in glide.rs, frames.rs, project.rs, polygons.rs committed
   (2026-12-14). An earlier session's test of the logic rate (`MOTORHEAD_LOGIC_RATE`,
   `car_log.rs`) dropped (the user).
2. Name the driver call (motorhead.exe+0x28cedb, 11-17%: dbghelp on motorhead.pdb, see
   "Measured with" below): if it is a wait our code causes (a read back, a buffer upload,
   a sync), fix it first; small and cheap.
3. Next, steps 2 and 3 of before as one (the decision after the measurement): the geometry
   goes to the GPU unprojected, and pictures between logic frames redraw it without the
   game's code. Render_Polygons 0x456d4c is ours in Rust already and knows each vertex's
   object point and the object's matrix (+0x34): with each Glide vertex it gives the object
   point and an object index; the vertex shader projects (the game's 0x414e54 rounding where
   it matters; check by screenshots against the CPU way). A logic frame records its draws
   (Glide state, vertices, object indices, the objects' matrices, the camera); a picture
   between draws the record again with camera and matrices interpolated (`pictures.rs`'
   interpolation), no Race_Draw. 2D (HUD, sprites, halos, lens flares) drawn again as
   recorded. To find out first: what Race_Draw does besides the 3D that a picture needs
   (blur, halos' depth reads, the game's state it changes: `STATICS`), and which faces the
   game's own code draws (the ways Render_Polygons hands to the game, `Way::Game`; Car_Shadow
   0x452784; the depth-sorted lists in Glide_Scene 0x4bc2f8): those need the same. F10
   switch for A/B. Expected: the CPU works through the geometry 60 times a second only; 89%
   of the pictures become a redraw.
4. Later: the meshes kept on the GPU per object (POD stage B; mind the records the game
   rewrites under an unchanged header, POD's tyre marks), and the light (0x455e40, 9%) in the
   shader, for the logic frames' own cost.
Each step: A/B, 5 runs in turn, the frame times' spread (1% low), not the mean; then 1.0.

## World scene (2026-12-13): the race's world on the GPU, sun shadows

Design `docs/superpowers/specs/2026-12-13-world-scene-design.md`, plan
`docs/superpowers/plans/2026-12-13-world-scene-shadows.md`, layout of the game's data
`docs/superpowers/specs/2026-12-13-world-scene-layout.md`. Branch `world-scene`.
- Done (reference version): the track (a grid of cells, one object each, points in world
  space), the cars (with their wheels, re-hung each frame) and movers read at a race's first
  frame (`src/scene.rs` -> `win32::platform::scene`), cleared at the race's end (0x474250).
  Checked: `MOTORHEAD_SCENE_PROBE=1` (every drawn object reachable, demo races over a lap),
  `MOTORHEAD_SCENE_DUMP=file.obj` rendered against a screenshot (the user: matches).
- Done: Task 4 (GPU scene, camera, sun), Task 5 (cascaded shadow maps, static casters kept
  per cascade), Task 6 (Glide's shader darkens 3D pixels by STRENGTH 0.45), Task 7 (F10
  Display "Shadows" Off/Low/Medium/High, REG_DWORD `Shadows`, default High;
  `MOTORHEAD_SHADOWS=0..3` overrides). Measured rec1 (vsync off, 1280x960, no MSAA; the two
  10 s reports, medians of several runs): before Task 4 397/697 fps, Off 385/683 (equal
  within noise), High about 320/520. Off without a texture on the shadow sampler's unit was
  268/440 on the AMD driver: a 1x1 map is bound then (`shadow::idle_map`). World y is up; W+0x38 points towards the sun (checked:
  cars lit on top, their shadows on the road). An AMD driver picked wrong cascades from a loop
  over a vec4: the shader compares explicitly.
- Sun data per track: Goldbridge (night) colour 143,137,105 x 0.65, ambient x 0.18; the demo
  Bench1 (evening) 255,139,70 x 0.21, ambient x 0.16. The strength does not match the
  pictures (Glide's light is baked in), so it cannot set the shadows' strength.
- Later (the user, 2026-12-14): night tracks (Goldbridge: the light is the street lamps', the
  sun's shadows fall from nowhere): weaker or no shadows there. Needs every track seen; quick
  race offers Goldbridge only (the rest unlocked by the league?). Then a table by track or a
  rule from the fog's/sky's brightness. The track's path [0x79eebc] (a pointer) is empty at
  the race's first frame: find another way to know the track. Street lamp shadows: a project
  of its own.
- Done: Task 8 (2026-12-14): the game's own car shadow (option Shadow, Car_Shadow 0x452784,
  hook `car_shadow`) is left out while the sun shadows are on, drawn as before with Off.
  Checked: rec1 with Off and High, the start grid zoomed: one shadow under the car in each.
- Done: Task 9 (2026-12-14), the world scene and shadows on 1.0: the track's world at
  +0x1d84 (reference +0x1e84; Race_Draw 0x45c9fc), Race_Free 0x459aa0 (vermatch found none),
  Car_Shadow 0x43b988, the movers, the drawn list, the view, the screen's centre and scale
  checked by their uses and written into `data/pairs-v10.txt`; the object layout (+0xd4 LODs,
  +0xd8/+0xdc children, +0xb0) the same in 1.0's Objects_Draw 0x439134. Checked: two demo
  races on 1.0 with `MOTORHEAD_SCENE_PROBE` (every drawn object reached; Goldbridge's sun as
  in the reference), screenshots with the cars' sun shadows, one a car; rec1 on the reference
  as before. The 1.0 test install: an old session's scratchpad (`v10/game_files`, the
  port's exe copied next to it).
- Next: merge the branch (ask the user). Night tracks put off (above).

## Vsync not smooth at 120 Hz (2026-12-28)

- Cause: with vsync the swap paced alone, and each picture showed the race at the time it was
  drawn at, not at the refresh it is shown at: uneven steps (240 Hz, a picture each refresh:
  most between 0.20 and 0.29 logic frames instead of 0.25). A swap interval of 2 (limit 120 on
  240 Hz) was not kept to: 207 pictures a second.
- Done: recomp_kit's pace taken over (its 533224e, b82842b, 127c84f, b4233ee; from POD's issue
  #22): `vblank.rs` (the refreshes from the window's own display), the new `tween.rs` clock and
  `Pacer`, `gl::set_queue` (a picture kept ready in fullscreen from 100 Hz on); gone:
  `set_swap_wait`, `window::vblank`. `frames::pace` / `period_at` keep our settings
  (`VSync`, `FpsLimit`).
- Ours, not in the kit: `Pacer::shown_after`. Race_Draw swaps first, and the time a picture
  shows is worked out before that swap: it is the picture after the pending one (POD asks
  after the swap). `LogicClock::frame` with `swaps_first`: one picture less of delay.
- Measured (fullscreen on the second monitor, 240 Hz, vsync, a race's start):
  unlimited 4668 of 4669 steps 0.25 (240.0 fps), limit 120 2319 of 2324 steps 0.50 (120.1).
- "Locked at 120 but not smooth" (2026-12-28, vsync on and off alike): no fault found in the
  port. Every picture's race step fits its time, camera and cars go on evenly, and 60 finished
  pictures in a row (120 fps, a window) move evenly too (tracked by image). The user's main
  monitor can do 480 Hz and was set to 120 in Windows: most likely that (the user agrees; not
  yet compared at 480 Hz). First ask for the monitor's rate at such reports.
- Open: in two of the runs bursts of pictures of 40 to 160 ms, not in later runs of the same
  drive; cause unknown (perhaps other games' test runs on the PC: seen later the same evening).
- Frame limit "Display" stopped at 240 (`MAX_FPS`): gone, a 480 Hz display gets 480; 480 is a
  choice of its own too. Unit test only. To check on a quiet PC: does the race keep 480 (2.08 ms
  a picture; the one run had other games beside it: median 2.9 ms, not usable).
- To check: what the main monitor really shows (measured on the second one only); a display
  with a variable refresh (no even refreshes: the swap paces).
- Kit: `shown_after` belongs into recomp_kit too (ask the user).

## Issue #28 (2026-12-23): sun shadows on faces lost in the fog

- Report: with the sun shadows far objects stand before the fog, go into it, come back.
- Cause: a face wholly beyond 0.7 of the view's distance (view +8; `polygons.rs` `far`) is
  painted in the bare fog colour [0x521228] with Glide's fog off (lists 0x520f24, textured
  0x520f28) and faded into the sky by alpha. Glide's shader darkened that colour in the
  shadow: dark shapes before the fog, until the face came near enough for Glide's own fog
  (which comes after the shadow and hides it).
- Done: `shadow::takes_shadow`: a batch without fog takes no shadow, but for light added on
  (one + one, the cars' gloss). 1.0's Glide scene (0x48c774) sets the same states.
- Checked (Goldbridge, single race, driving off from the grid): the pixels the rule changes
  marked in magenta: the far trees, bridges and barriers, dark before the fog with the old
  rule. The view reaches 128 units there, so the shadows (300) cover the fog's whole range.
- Open: the report's bright mountains without fog (first picture) are not explained by this;
  1.0 checked in its code only.
- The stuttering sky (2026-12-28; "like it's part of the motion blur"): the motion blur
  (MotionBlur On) mixed each picture with the last logic frame's own (`blur.rs`), so the
  ghosts of the pictures between were nearer: at 120 fps half a frame and a whole one in turn.
  What moves shook at 60 Hz, a sky with clouds most of all. Now the pictures of the last
  logic frame are kept (at most eight, without multisampling), each picture is mixed with the
  one a logic frame before it. Measured at 120 fps in a turn (how far the blurred picture
  moves against the camera): before 0.62 and 1.42 in turn, now 0.87..1.3 without the
  alternation (step to step 0.69 -> 0.10); same frame rate (236 at a limit of 240).
- The sky itself without blur: its place is a sum ([0x731418], turned by the heading since the
  last drawing [0x73141c], 0x45b39c); smooth in every one of 2757 pictures at 120 fps.
- Test runs: Enter every 1.2 s from 0.6 s on (10 times) starts the last race chosen, GO at
  about 18.5 s, then Up*10000.

## Issue #29 (2026-12-28): crash at the end of a league race

- Report: crash after winning the last race (Okkun, one against one), the win not saved
  (0.14.1, reference version): guest memory read at 0x0 in 0x4b3e2c.
- Cause: the hidden copy protection again, nothing to do with the last race. Loading a race's
  sounds asks for Menu\Motor.BMP on a CD drive (0x4b34d0); without it 0x4b3e2c crashes the game
  on purpose at a race's end once more than 3 + rand() % 5 races have ended: by chance from the
  fifth race of a session on, always in the ninth. The report's was the sixth. It runs before
  the points and the saving, so the race counts as not driven.
- Every copy of the check, found by the hidden names (stored inverted): the two of issue #27,
  0x4b34d0, 0x49d3b8 (Motor.ico; without it 3 off a car's value in network races), and
  0x436060, 0x43a944, which nothing calls. 1.0 has the same six.
- Done: 0x4b34d0 and 0x49d3b8 always answered with found, on 1.0 too (0x4833a0, 0x47ac40).
  Probably also the crash on 1.0 after a league race left open in issue #27.
- Checked (both versions, a single race left by its menu, [0x7e9c60] (1.0: 0x757c04) set to
  0x64 by `poke@`): before, the report's crash (1.0: in 0x483a80); now back to the menu and on
  into the next race. Not played: a whole league to its end.
- Then every other crash on purpose looked for (both versions, all code found and the gaps
  between): fixed bad addresses, division by zero, jumps to constants, endless loops, int3/ud2;
  hidden texts (one byte xor or add); drive, serial number, registry and date calls. The null
  read in 0x4b3e2c is the only one of its kind. One more hidden check: Noise_Load 0x4a6e6c
  compares the drive's serial number with the one hidden in Data\noise.tga at the first start;
  another one (a folder already played in Windows, copied to the port) clears [0x4f1504] by
  chance and a race's loading crashes in 0x41f151. The chance hangs on the clock in ms when the
  window opens: here always 0, never a crash (6 of 6 starts); with 1 it comes.
- Done: the flag stays set (`hooks::noise_load`), on 1.0 too. Checked on the reference with a
  foreign number and the seed 1: crash without the hook, the race runs with it. On 1.0 only
  that races still load.

## Issue #27 (2026-12-23): league points taken away

- Report: two first places and a third in the league, 10 points; four wins, 15 points (1.0
  and the USA version).
- Cause: a hidden copy protection. Loading the league looks for Motor.ico and Menu\Motor.BMP
  on a CD drive (0x469a5c, 0x469c80); setup does not copy them. Without the first, 0x46d444
  takes 11 points off the player's score over 20 after every race in divisions 1 and 2;
  without the second, the menu offers fewer tracks (0x48a834).
- Done: both checks hooked, always found (`hooks::cd_file_found`), on 1.0 too
  (0x44feb0, 0x4500c0: read side by side, the same files, sizes and registers).
- Open: the crash on 1.0 after a league race (no log yet).

## Issue #23 (2026-12-14): a dead zone of its own for steering

- Report: a G29 wants ~3% dead zone for its pedals (0%: they count as pressed) but 0-1% for
  steering. Both came through gilrs as sticks' directions, so one dead zone for both.
- Done: Gamepad page `Steering dead zone` (REG_DWORD `PadSteerDeadZone`: Steer left and
  Steer right; none there: `PadDeadZone`'s value, so nothing changes until set) and `Dead zone`
  (`PadDeadZone`: every other binding). Choices 0, 1, 2, 3, 5, 8, 12, 16, 20%. A learned
  `Wheel steering` stays linear without dead zone; learned device pedals have none either.
- Open: the tester checks it on the G29.

## Issue #21 (2026-12-12): every control on every binding

- Report (log): the G29's clutch (gilrs: LeftTrigger2) could not be the hand brake. Bindings
  took only a pad's own controls, and with a learned brake pedal the wheel's triggers were
  replaced.
- Done: each Gamepad binding also takes devices' controls (`pad::DEVICES`, registry
  `<value>Devices`, `dinput::controls_to_bytes`): while a binding waits, a wheel's control
  (steering learned or a pedal bound: all of them) or one gilrs does not know on any pad is
  learned by moving it (`dinput::learned_binding`, buttons when pressed), else the pad's own
  control by our numbers as before. Analog as moved (`Pad::device`, up to 16, recorded and
  replayed as `pad@D0`...). `Wheel gas`/`Wheel brake` rows gone: their values move once into
  Accelerate and Brake (`dinput::old_pedals`). A device with a pedal bound: its gilrs
  triggers are not read. Only `Wheel steering` stays its own row.
- Open: the tester checks it on the G29 (here: the rec1 replay runs through; no wheel here).

## Issue #15 (2026-12-07): racing wheels (Logitech G29)

- Report: steering works, the car drives backwards or accelerates on its own. Likely cause
  (no log yet): a wheel's pedals rest at one end of their axis (often +1, pressed -1); read
  as a pad's trigger (`trigger_value` takes the lowest value seen as rest) a released pedal
  counts as fully pressed after one full press.
- Done: the F10 Gamepad page learns a wheel's steering, gas and brake (`Row::learn`, "Move
  it..."): the first control moved past half its travel, any way round (`dinput::WheelAxis`:
  device name, gilrs code, rest, full; registry `WheelSteering`, `WheelGas`, `WheelBrake`).
  On that device the learned controls replace the left stick's x and the triggers, its other
  stick values are 0. Steering linear without dead zone, `Wheel turn` (default 40% of the
  lock: 360 degrees of a G29's 900). Only checked in the menu (no wheel here); the tester
  has a G29.
- Done: the wheel's forces (`wheel_force.rs`), on the learned steering wheel, found by
  gilrs' vendor and product id. Centring (the report's point 2: Logitech's own is broken): a
  spring. The game's effects (point 3: "the pad's rumble on the wheel"): what the pad's two
  motors would do (`dinput::rumble`, after Force feedback / Road rumble) shakes the wheel,
  crashes and bumps slow (70 ms) and strong, the road fast (30 ms) at half. Windows: real
  DirectInput 8 (`windows` crate), the device exclusive in the foreground (force feedback
  wants it; taken back every 0.5 s after the window was away), a spring condition and two
  sines on x (their magnitude set as it changes). Linux: evdev; FF_AUTOCENTER for the
  centring, one FF_CONSTANT turned from side to side for the shakes (mainline lg4ff knows
  no spring and no periodic effect). Gamepad page `Wheel centring` and `Wheel effects`
  (REG_DWORD `WheelCentring`, `WheelEffects`, Off/10...100%, default 50%). Builds on both;
  not tried on a wheel (none here). The log says `wheel vvvv:pppp: centring n%, effects n%:
  on` or why not. The game's own directions (a crash's push to one side) are not used: the
  effects come as a pad's motors, without direction.
- Done (the user: binding missing in the menu): the launcher's Gamepad page binds pad
  buttons ("Add", then the button) and learns the wheel ("Learn", then move it), "Clear"
  unbinds. It reads the pads itself (`dinput::poll_outside`: no rumble, no wheel forces, no
  game needed; `dinput::held`). Learn rows are no longer `run_only`. Menu texts without
  semicolons (the user).
- Done (the user: steering must be bound like every other control): `Steer left` and `Steer
  right` are bindings (REG_DWORD `PadSteerLeft`, `PadSteerRight`; default the D-pad and the
  left stick, as before). Bindings take the sticks' directions too (`dinput::held`, bits 16
  to 23: `dinput::DIRECTIONS`, pushed past half binds), analog through the dead zone and the
  square (a learned wheel's steering linear), in the game's F10 menu and the launcher.
- Open: the tester's `motorhead.log` (the `pad 0: ...` line shows gilrs' mapping) and a test
  of the forces. Recordings of a wheel replay through the scripted pad (squared steering,
  not linear). Kit: wheels also into recomp_kit (ask).

## Issue #14 (2026-12-07): stutter at 60 Hz, the pad's dead zone

- Stutter on a 60 Hz TV with vsync: the logic by our clock (60 Hz) beside the display's
  (59.94) gave a refresh now two pictures, now none. Now, with vsync on a display of 58.5 to
  61.5 Hz, the logic runs once each refresh (`frames::locked`, `LogicClock::step`), no pictures
  between, each picture the newest frame (alpha None); the present thread waits for each swap
  (no pictures queued in the driver: `gl::set_queue(false)`); a pace at 1.02 x the refresh in case
  the driver ignores vsync. Checked only on 240 Hz with the range widened for the test (1.00
  pictures a logic frame, the race ran); not yet on a real 60 Hz display.
- Dead zone: gilrs' own dead zone filter (10% on Windows) is off (`dinput::new_gilrs`; the
  d-pad and jitter filters run by hand in `update`), ours is a choice on the Gamepad page
  (`PadDeadZone`, 0 to 20%, 12 by default). Before: 10% + 12% of the rest, ~21%.
- Kit: both (gilrs filter, `step`) belong into recomp_kit too (ask the user).
- Found on the way: rec1 replays do not give the same race twice (positions at frame 600
  differ between two runs without changes).

## Launcher (2026-12-05)

recomp_kit's launcher (kit 8407eb6 + 221e0f2) taken over: `crates/launcher` copied, the game
crate a library (`src/lib.rs`, `GAME`), `launcher/` a workspace of its own, built and packaged
by the release workflow. win32 got what it needs (as in the kit): `setup::found_image /
install_image / installed`, `platform::set_game_dir`, `Row::run_only / saved_choices /
choose_saved`, `options::window_sizes`, `splash::set_listener`. Its look (`launcher/src/look.rs`)
is the port's own (graphite, faint diagonal weave, slanted tabs and buttons, amber for what is
chosen, a chequered strip under the title, an amber double chevron as icon). A first look
after the game's main menu was dropped (the user: too close to the real menu, licence trouble):
no colours or motifs of the game's menus. Checked by screenshot.

CD music as Ogg Vorbis (kit a0e78b5, applied here; cdaudio's tracks/parse by hand): at the
launcher's install and at every start while it is missing, `setup::music` converts the .cue's
audio tracks once into `game_files/Music` (`trackNN.ogg`, `tracks.txt`); `cdaudio.rs` plays
only these. Tested: install from the launcher with an image outside `game_files` (USA .bin):
10 tracks, ~45 MB, the game played track 3 from them. Not checked yet: Play from the launcher,
the Linux build in CI (vorbis_rs builds C code).

## Now (2026-11-30): version 1.0 (the first European CD)

Next on 1.0: nothing open (all hooks ported). Pushed: motorhead_rust 2e75b79, recomp_kit
ec9f6bf. How to port a hook: CLAUDE.md "Two versions of motor.exe".

Issue #9 (2026-11-30, the race's menu not seen, sounds only): the race's mode record
(0x76e800, 1.0 0x72af3c) kept the port's resolution after `graphics::glide_open`, but the
race's 2D is in Glide's 1024x768: the menu centred on the port's width/2, height/2 (off the
middle at 1280x960, beyond the screen in larger ones), the camera's aspect (0x4731e3) from it
too. Now the race's record keeps 1024x768. Seen on the reference (1280x960 and a 1280x720
window: the menu in the middle). To check: 1.0 by hand (statically the same record, 0x458517).
The race's menu 1.5x larger (`race_menu.rs`, the user: hard to read): its two text calls
(known by their return addresses, 1.0's own) get the text scale 1.5 and their place 1.5x away
from the middle. Seen on the reference; 1.0 checked in its code only (same loop at 0x45d024).

Issue #10 (2026-12-01, the HUD to the window's aspect): in a wide race the dashboard (speed,
gear, times, lap, place, map) goes to the window's edges. It is one call, Glide's +0x94
(0x4be268 -> 0x422af8; 1.0 +0x90 0x48e6b4 -> 0x413008): in it each triangle wholly in the
screen's left third goes to the frame's left edge, wholly in its right third to the right edge
(`glide::hud_each`, `wide::dashboard`). The rest of the HUD (countdown, race menu, names over
the cars) stays in the 4:3 middle. F10 page Display row "HUD at the edges" (registry
`HudEdges`, on). Larger too: each corner's part drawn larger around its corner (top or
bottom by the triangle's half; `View::Scaled`), row "HUD size" 100..200% (registry `HudSize`,
150 by default; also at 4:3). The countdown (+0x98, 0x4be310) and the lap messages (+0x9c,
+0xa0: Lap, Lap Ever, Race Ever) grow by it too, centred, around the top / middle / bottom by
their third (`HudPart::Middle`, one place for the whole call). The dashboard's middle parts
(Wrong way!) too, each triangle by its box (a quad's two triangles have the same). Seen: the
countdown and Wrong way 1.5x (a scripted wrong-way drive, 1.0). Released as v0.7.2; the Glide part
(`hud_part`, `View::Scaled`) taken over into recomp_kit 2770c06. Seen on 1.0 (rec1, 1280x720). To check: the reference in a race (statically the
same: 0x422af8 draws speed, times and map).

The first European CD (ReadMe V1.0) has an earlier `motor.exe` (built April 1998, 940 544 bytes,
SHA-256 9dd30386...d481e173; sections AUTO/DGROUP/.bss at 0x401000/0x4a4000/0x4db000) and
fewer files (8 tracks, no a3dapi.dll, no phong/ref .iff). The later CDs (USA too) have the
reference EXE. Its code is the same sources nine months earlier: functions mostly in the same
link order, many changed, some new or gone.

- `rtools vermatch` (new) makes the map function by function: equal unique functions, then
  what their aligned instructions use (calls, data), then the gaps between pairs in link
  order by similarity. `data/map-v10.txt`, version "1.0" in `main.rs`. Run with
  `--seeds` = every `Us(0x...)` of src: it reports each one as same / changed / not found;
  `--pairs data/pairs-v10.txt`: pairs found by hand (functions, data), they win. Data
  addresses from the votes can be a field off (the music's flags were 4 bytes off): check
  each one used and put it into pairs-v10.txt.
- Only the hooks in `hooks::V10` run on 1.0; each one checked against the 1.0 code first.
- Done: menu, videos, CD music, sounds, a race with Glide. Hooks: font, sprites, graphics
  (renderers, Glide modes and open, renderer changed, sprintf), project (checked: 0 differ),
  frames (race frame 45a210, clock 48a78c, race draw 45c7c4: 60 Hz logic, pictures between,
  cars and camera interpolated: players 0x2ab4 apart, statics per version), pad (control
  value 426970, joystick poll 41fb88: analog steering, bindings, the race's menu, the menus'
  D-pad). 1.0 has no force feedback of its own (no CreateEffect in it, issue #21): the
  reference version's per-frame effects (0x434ad4) worked out in `force_v10.rs` from the
  same car fields (all at the same place in 1.0's car, checked), the 1.0 track's surfaces
  (0x37c apart) and the car crash's push taken at 0x42b6d8 (1.0 keeps it nowhere); played
  through `dinput::PortEffect`. Tested by script on 1.0: road 0.109 standing up to 0.269 flat
  out, 0.80 spinning start, wall crashes up to 1.0 (as measured on the reference). Felt by the
  user on the Xbox pad (road and crashes). Sound (`sound.rs`): 1.0 mixes into the primary buffer
  from a timer, a block ahead; kept two ahead and started again when the play cursor passed
  them. The race's sound was silent after its start: the picture's buffer swap paced in
  `without_turn`, which gave the turn away inside `hold_turn`; the sound timer ran inside the
  picture and its lock ([0x757cc0]) was put back taken. `without_turn` keeps a held turn
  (taken over into recomp_kit ec9f6bf, 2026-11-30, with the mixer, WRITEPRIMARY and
  vermatch).
- 1.0's volume options set the Windows mixer: the speakers' sources wave out (its sounds) and
  CD (its music), found by going through the speakers' lines. The mixer has both now (wave
  volume: all DirectSound buffers). Its own mix (8 voices added into 16 bits) is quiet: the
  primary buffer played 3x louder, peaks rounded off (`dsound::PRIMARY_GAIN`). Its control codes: joystick buttons
  bits 0x10000.. (the later 0x100000..), 0x400 joystick, 0x200 key as before.
- 1.0's renderer: `[0x73656c]`, its table at +0x288 (not +0x298), its entries 4 earlier (swap
  +0x24, view +0x2c, 3D +0x30, 2D +0x64). Glide's table 0x4d9f24, its 3D 0x48c774, its view
  copy 0x77a340 (vermatch said 0x77a33c), Camera_Make 0x40b5e4 (vermatch said 0x40aa0c).
  Widescreen works on 1.0 (2026-11-30, the demo race at 1920x1080). Blur too (its
  grConstantColorValue returns 0x48c905 and 0x48ea5a, the scene's other way 0x48e964).
  Lights visible too (0x48e8a4, the same code, its depth scale at 0x4d8f16). The mouse poll
  (0x41f9d0: the menus' mouse off, graphics::sync, the menu's music again): 1.0 has two mouse
  axes, [0x4e7398] after them is its last raw x (not zeroed there).
  The control options (key name 0x44e61c, menu step 0x45fdac, find files 0x4199fc): 1.0's
  screen 0x468f10 has one column and one key name call (vermatch had it a function off),
  its assignment state [0x7529dc] (0 none, 1..3; vermatch said 0x750678). Tested: the
  layouts Custom and Keyboard only, the names shown.
  Path nearest (0x45604c, the same; its race log works). The pow10 table: 1.0's runtime has
  no `call` into a table (no target `pop edi; ret`), nothing to hook. `rtools missing` on
  1.0: two `enter` in 0x406a39, decoded off the real instructions (fld/fsub/fmul), harmless.
- `rtools vermatch`: a hand pair that is a function start on one side only (a return address
  the discovery took for a function) was dropped, now it counts as an address. Kit: also into
  recomp_kit.
- Imports 1.0 needs: VirtualQuery (Watcom's stack check), GetModuleFileNameW, CharUpperBuffA.
- Polygons (2026-11-30): 1.0's Render_Polygons (0x43faac) is its own (1279 lines against
  1821: no detail level, modes 2/4 with [+1] flag 0x10 the colour bytes only, a list by alpha,
  the reflection with near points), so `polygons_v10.rs`. Its callers read none of eax..edx
  after it: the check compares only esi, edi, ebp, esp there. Not written: an object with
  [+0xa8] (none in the demos). `MOTORHEAD_CHECK_POLYGONS=300` on demo races: 0 differ after
  the race's start (the first ~40 checks: other threads' counters, 0x4a77a0.., 0x4e74..).
  Measured (VSync off, no limit, demo races, a window on the 240 Hz screen): 1.0 ~480 fps
  before, ~560 after; the reference ~720 (another track); the reference without its polygon
  hook ~600. Measuring: the settings must be VSync off and no limit (the log's "settings:"
  line), else the display's rate is all one sees.
- Without them on 1.0: the polygons are the game's own code (slower).

## Before (2026-11-28): frame rate (issue #1)

Next, in this order:
1. 0x456d4c's remaining ways in Rust (`src/polygons.rs`, see the entry below): a textured
   face with [+1] flag 4 (the list by alpha, 0x458625), modes 2/4 with [+1] flag 0x10
   (0x4577a1, 0x457b2e), the reflection cut at the near plane (0x458433), [obj+0xa8] != 0
   (0x45705d), the low detail level; maybe the cutter 0x4566b8 itself (still the game's,
   called from Rust). Done: the reflection (0x45839e), mode 2 (0x45778e), the near plane cut
   (0x458794). Each way: write it, `MOTORHEAD_CHECK_POLYGONS=2000` on rec8 (0 differ),
   the ways' counts in the check's summary (which way is still the game's).
2. Issue #1: v0.3.3 out (2026-11-28): its reporter has 120 fps (frame limit) on an i7-3770.
   Reported there: the race's CD track not played again at its end. Fixed (frames.rs
   `music_again`: the game's 0x41e63c called after each race frame; the game gates it on
   [0x73ae18], which nothing writes, so also the original played the race's track once).
   The menu (no such check in the game) the same after the mouse's poll 0x434170 (once a
   menu frame). Tested with the length cut to 10 s (local only): race (rec8) track 4 and
   menu track 3 again every 10 s.
3. Issue #3 (2026-11-28, no text): "analog triggers still not working". To ask: the pad,
   system, version and motorhead.log. The log now always has each pad once (`dinput.rs`
   `describe`: name, vendor/product, gilrs' mapping, the codes of RT/LT and of the axes
   LeftZ/RightZ), the first move of each trigger and each input gilrs does not know (an
   axis we do not read). The user's Xbox One pad: RT Axis(4), LT Axis(3) (analog buttons).
   If his triggers are axes: read LeftZ/RightZ too. Kit: the log also into recomp_kit.
   Controls (2026-11-28, the user: in the game's control options the D-pad, the triggers,
   Select and other buttons could not be assigned; the mouse should not work the menus):
   - The game reads 8 joystick buttons. `controls.rs`: after its joystick poll our buttons
     8..14 (Back, R3, L3, D-pad) go into its key array as its unused codes 0xe2..0xe8
     ("UndefinedE2"..: the .clo files keep these names); on the control options' screen
     every pad code shows as "Pad A", "Pad Up", "Stick Left"... (0x468150 hooked by
     return address). In the assignment ([0x737e74] = 0) the buttons are reported as in the
     race (`pad::buttons`), not A/B first. A layout's joystick buttons 1/2 (RT/LT) give the
     triggers' strength (`pad::control_value`).
   - Menus: D-pad the arrows, Back (Select) Escape, Start Enter (kit: `Game::pad_start` /
     `PadStart`; Escape in a race and videos, in a race nothing when the layout gives Start a
     task; nothing as a key while the control options assign: there Start is the game's
     unused code 0xe1, "Pad Start", was "Return"; tested). Sliders (0x47bb24 hooked): the game moved ~3.5% a frame, over
     20% in a tap (the user could not set 100%); now a tap is 1% (mouse speed), then 350 ms
     nothing, then 20% of the game's speed up to all of it in 1 s. Tested: taps 1% each. The mouse never works the menus (the user: a move alone
     changed settings; an F10 switch, on by default, was dropped): its movement and buttons
     zeroed after its poll outside a race; tested: scripted moves turn the main menu's needle
     without, not with it. (A pad binding page in F10 was
     built and dropped: the user assigns in the game's control options.)
   - Tested with the scripted pad: Back and D-pad down assigned (shown "Pad Back", "Pad
     Down"), X as "JoyButton5" before; D-pad, Start, Select in the menus. Not tested: a race
     with a layout using 0xe2..0xe8 (the game's keyboard way, [0x51c3d4 + code]), a real pad's triggers in the assignment. Kit: `pad_start` and the
     pad log also into recomp_kit.
   - Force feedback (2026-11-28, asked in #3): the game's own DirectInput effects (0x435164
     starts them at a race's start: EnumEffects callback 0x4344e4 makes a constant force
     0x51c2fc, a triangle 0x51c348, a spring 0x51c394; 0x434ad4 sets them each race frame,
     every 0.16 s; 0x434a34 stops them). Constant force = collisions (150 ms), triangle = road
     (always ~10.5%, period 60 ms falling slightly with speed up to 25; more on contacts),
     spring = a wheel's centring. `dinput.rs`: the effects onto the pad's motors through gilrs
     (crashes the big motor, the triangle beyond its rest the small one, the spring nothing);
     their state in the effect objects (savestates). On the user's Xbox One pad gilrs' "weak"
     is the big motor (felt). The game turns force feedback on only with a layout saying
     "ForceFeedback On" (only Joystick.clo): `pad::ff_start` turns it on always ([0x73ad14]).
     Tested by the user (Joystick layout): quiet standing, road on the small, crashes on the
     big motor. Not tested: the Custom layout by hand (a replay shows the effects made). No
     engine rumble: the game's effects know nothing of the engine (the user: fine). Kit: the
     effects also into recomp_kit.
   - Recordings (2026-11-28, the user): the triggers were recorded as held only
     (`pad@RT*n`, replayed as fully pulled); now as far as pulled (`pad@RT=0.4*n`, held
     fully: `pad@RT*n`; `record.rs`, test `triggers_analog`). Recordings before: triggers wrong.
     Kit: also into recomp_kit.
   - Pad bindings (2026-11-29, the user: X fixed on the cinematic camera, no camera task in the
     game's control options, Start sent Escape): F10 page "Gamepad" (`pad::options`, REG_DWORD
     `Pad<Task>`, bit n our control n, 15 Start): Accelerate RT, Brake LT, Gear up RB, Gear down
     LB, Hand brake A, Horn B, Rear view Y, Next camera X, Game menu Start (bindings add, X or
     Delete clears). The game's control options cannot get a row: only 9 tasks there, the rest
     "Not changeable in menu". Next camera: the layout's InCarView/OutCarView/CameraView
     (asked each frame, held), the view on in [0x739f30] (out-car) / [0x739f34] (cinematic):
     a press answers the next one once. In a race the layout's pad codes (joystick 0x400,
     0xe1..0xe8) get no answer: only the page's bindings (the game's control options' pad
     assignments no longer count in a race). Start sends no key in a race; the race's menu
     ([0x520cd8], opened by the GameMenu task, closed by its Escape) by the pad: D-pad/stick
     arrows, A Enter, B and Start Escape, the game's own pad codes cleared there (its joystick
     button 1 = RT confirmed). No pause: the game has none besides that menu (the user: leave
     it out). Kit: `options_pad` Start bindable while a row waits (`Menu::capturing`). Tested
     (rec1, scripted): X cycles out-car, cinematic, in-car; Start opens and closes the menu,
     Down + A restarts the race; F10 binding of Start and LB saved.
     The game's control options the keyboard's only (the user): its layout list from the file
     search 0x42af80 ("game\*.clo", at the start) cut to custom.clo and Keyboard.clo
     (`controls::find_files`; a config naming Joystick/Mouse/SteeringWheel: the game takes
     Custom and saves it, tested); its assignment sees no code from 0xe1 on (pad, joystick,
     mouse cleared in the key array while [0x7ddbfc]); such codes in a layout show as "-". The
     pad no longer puts Start/Back/R3/L3/D-pad into the key array as 0xe1..0xe8. Not tested by
     script: the control options' screen itself (by hand).
     Force feedback switch on the Gamepad page (REG_DWORD `ForceFeedback`, on by default; the
     user: needed now that the Joystick layout is gone): kit `dinput::set_rumble` (motors
     silent at once, also mid-race), set at each race's start (`pad::ff_start`) and by the row.
     Kit: also into recomp_kit.
     Road rumble (the user: rumbles all the time while driving): measured flat out, the
     triangle's magnitude grows with the speed (0.105 standing, 0.27 flat out: 18% beyond its
     rest, set every 0.16 s), 0.8 on a spinning start; crashes 1.0, pushing a wall 0.45 (the
     constant force). Kit `dinput::road`: a share of the periodic effect (`set_road_rumble`),
     a bump (a rise over its steady part, following in 0.5 s, beyond 0.15) all; Gamepad page
     "Road rumble" Off / Light (1/4, default) / Medium (1/2) / Full (REG_DWORD `RoadRumble`
     0..3). First
     try (every rise felt) was uneven (the user: sometimes on, sometimes not, straight on): the
     speed's steps while speeding up and its dips to the rest and back (one step) counted as
     rises. Test `road_steady_and_rises`; the user's pad by hand. Kit: also into recomp_kit.
4. A new recording whose savestate loads (rec8's does not): bit-exact race logs again.
5. The depth read's remaining wait (~5%), then the next hot functions (0x4bc2f8 Glide_Scene,
   0x455e40, 0x414b68).

All below is committed (250515c, 9f91d2a) and pushed, the lifter also in recomp_kit
(c86f16a).

- Pacing (replaced 2026-12-28, "Vsync not smooth"): with vsync the swap paces (interval = refreshes a picture), our clock only for a
  limit that is no whole number of refreshes or without vsync; the rate is the window's
  display (winit, kept by the window's thread), not the compositor's (it said 240 Hz for a
  display at 60). Was: our pace on the compositor's refreshes beside the swap, pictures of
  33 ms now and then at 60 Hz. To check: the user's 60 Hz display and the laptop with vsync.
- `glide.rs` `read_back`: grLfbLock reads straight into guest memory (the GPU scales, turns
  and converts; was pixel by pixel here, ~30% of a race); the depth buffer (0x4be458, every
  picture) a picture late through two pixel buffers, read as floats (as 16-bit the driver
  waited all the same): GPU wait 18-26% -> 3%. rec8 on the 5800X3D: race start 112 -> 177
  fps, later ~140 -> 210-280. The laptop (Iris Xe, v0.3.2) had 30 fps with vsync, "the game
  and drawing" 25 ms of 33: the depth read waiting behind the swap. To check: halos and lens
  flares still right (a picture late).
- Lights (0x4be458, `hooks.rs` `lights_visible`): in Rust, the depth read at the lights'
  points only (`glide::depth_at`, the same picture-late read); converting the whole screen
  each picture was ~10%. Beside the screen a light is hidden (the game read beside the
  buffer). To check: halos and lens flares.
- Lifter (`lift/x87.rs` `floats`): 24 bits to nearest (0x07f, the renderer sets it at
  0x414ca4) with operands that are floats' values: the double result rounded to a float
  (exact: 53 >= 2*24+2), if a float's normal number; else the general way (~60 instructions
  an operation). Test `x87_floats_to_nearest`. It found a fault in `rt_fpu_round`: a tie
  beyond a float's range went by `lo as f32` (infinity, "even"); now by the 24-bit number's
  own last bit (`even24`).
- rec8 on the 5800X3D, all together: race start 112 -> 235 fps, later ~140 -> 280-355.
- The frame rate follows what the game draws, no cache: rec8 counted 4730 points a picture
  (0x414e54 calls) at the start (240 fps), 524 at the end (1000 fps); the whole field in
  view (the start, looking back) is the worst case. Issue #1's 18 fps is probably there.
- Measured with: `MOTORHEAD_SAMPLE=1` (or `=insn`), `MOTORHEAD_VSYNC=0`,
  `MOTORHEAD_INPUT=@rec8.txt`, run from the project folder (`cargo run` there; the exe in
  target\release finds no game files from its own folder). Our own code shows as
  `motorhead.exe+0x...`: resolved with dbghelp (SymFromAddrW) on target\release\motorhead.pdb
  (PowerShell Add-Type, module loaded at a base of choice, base + offset). `MOTORHEAD_DUMP=hex`
  shows a function's machine code (0x414e54 was 32 KB before the x87 change).
- The laptop (i5-1145G7, Iris Xe) with this state: vsync 60 fps (was 30). Fullscreen stays at
  60 with vsync off too (borderless through the compositor: GL cannot go faster than the
  display there; not a fault). Window at 1920x1080 ~80 fps (GPU bound there).
- 0x414e54 (Project_Point) in Rust (`src/project.rs`): the same operations in the same
  order on doubles, each rounded to a float (the FPU at 24 bits while the result is a float's
  normal number; else, or another control word, the game's code runs). x87 registers and TOP
  left as the game leaves them (the behind case ends with ffree: two slots stay pushed).
  `MOTORHEAD_CHECK_PROJECT=1` runs both and compares registers, x87 registers, [eax], [ecx]:
  rec8 95 million calls, 0 differ, 0 by the game's code. rec8 with vsync off, same build
  without/with: 285-316 -> 305-399 fps early, ~980 -> ~1050 later (~5-10%).
- 0x456d4c (Render_Polygons, 1820 instructions, 7 callees): ~20% of a race, its lifted code
  254 KB (x30). By instruction (`MOTORHEAD_SAMPLE=insn`) the time is in five per-vertex loops
  (0x456ea7-0x457035 the biggest: cache check, 0x414e54, copy to the vertex buffer
  [0x521220], z compare; 0x45783c, 0x457f83-0x457fe7, 0x45847e-0x45861e, 0x458921). The
  machine code (`MOTORHEAD_DUMP=456d4c`) showed the lifter's x87 under 0x07f: a plain
  `fld dword; fstp dword` was ~150 instructions (the control word read and its mode worked
  out again after each branch; a store always went the general rounding way). Lifter changes
  (also for recomp_kit): a float loaded and stored again is stored as it is (`promoted`); a
  store of a float's value needs no rounding (`is_float`); straight runs get a version for
  0x07f (`Lifter::near24`, beside 0xc7f's and the usual one: no mode per operation, `floats`
  first). Test `x87_store_floats`. rec8: early 311-365 -> 335-415 fps, 0x456d4c 21.8% ->
  20.3%.
- Lifter (2026-11-28): synced with recomp_kit both ways (three-way merge per file, base
  97d9c36): from the kit rustcoil's x87 speed (TOP read once a run, status word and control
  word in variables, rare rounding ways cold, rep movs as a loop; tests `alias.rs`,
  `string.rs`); into the kit this port's 24-bit way, the 0x07f versions, float stores, the
  overlapping instructions as joins, the "not compiled" warning. The x87 registers carried
  over jumps (`x87_edge`) were dropped: beside the control word's variables no gain (2.18
  against 2.28 ms a picture, as rustcoil found). Test `x87_loops` (the game's loops and the
  overlap, cache on and off).
- Traps found: switches such as `NO_NEAR24`, `NO_USUAL87` are not in the compiled code's
  key: delete `game_files/Motorhead/compiled.bin` between A/B runs (else the second loads
  the first's code). rec8's savestate is never loaded ("not loaded: this mission started
  otherwise (heap blocks)"), so the race follows the menu part's real-time input: race logs
  of two runs differ (also with the same code) and a run sometimes ends in the menu
  (ExitProcess after writing MotorHead.CFG); no bit-exact check of the game possible with it.
- 0x456d4c in Rust (`src/polygons.rs`, started 2026-11-28), piece by piece: a face (eax:
  [+0] [+1] flags, [+8] its points' indices (u16), [+0xc] its normals' indices, [+0x10]
  colour bytes, [+0x14] texture, [+0x18] uvs) of an object (edx: [+0x34] matrix, [+0x8c]
  points (12 bytes), [+0x94] normals, [+0xa8], [+0x64..] camera, [+0xe4]); ebx, ecx (shading
  mode, [esp+108]). Caches: 0x5e12b4 projected points (16 bytes, [+0] = -1 empty),
  0x6e12b4 their clip flags, 0x5212b4 light per normal (12 bytes; filled by 0x455fb8 or
  0x455e40). Output: the polygon at [0x521220] (0xc0 bytes: flags, points of 0x20 at +4,
  colours of 12 at +0x84, texture +0xb4, next +0xbc), put in the list [0x521224] and
  [0x521220] += 0xc0; 0x4566b8 clips at the near plane (points flagged 0x10). Callees:
  0x441d0c clamps a colour (stdcall, lo/hi), 0x441dc8, 0x4c17d6 trunc. Everything before
  the polygon is put in its list is done again the same by the game's code (caches filled,
  the polygon's record overwritten): the Rust code does what it has, and calls the game's
  function for ways not yet done. The x87 arithmetic as the lifter does it (`floats` or
  `rt_fpu_round`). Check: `MOTORHEAD_CHECK_POLYGONS=n` every n-th call both ways on a
  memory copy (`MemoryCopy`), compared but the stack below esp.
  Done (2026-11-28, `MOTORHEAD_CHECK_POLYGONS=2000` on rec8: 1024 checks, 0 differ): the
  points (0x456d4c..0x45703b, both early ends), colour mode 1 close (0x457617, fog
  0x457832, texture 0x4585b7, 0x458909), far (0x4574d2..0x45802b, any mode), colour mode 4
  close without [+1] flags 1 and 0x10 (0x457bc4, light 0x455e40 called as the game's).
  0x441d0c (clamp) and 0x4c17d6 (trunc) in Rust. Ways on rec8: behind 196k, outside 97k,
  mode 1 454k, far 332k, mode 4 443k, the game's 525k (465k of it mode 4 with [+1] flag 1:
  0x458092 / 0x45839e with 0x441dc8; mode 2 48k; cut at the near plane 12k). 0x456d4c
  18.4% -> 8.9% of a race. `src/fpu.rs`: the lifter's x87 rounding for Rust code.
  Then (2026-11-28) mode 4 with [+1] flag 1, [0x739f2c] != 1 (`reflection`: texture
  [0x520f08], uvs from the screen place and the normal turned by the matrix, 0x441dc8, list
  0x520f0c; with [0x739f2c] = 1 the face is drawn twice, 0x45896b, still the game's): rec8
  3000 checks, 0 differ; ways behind 371k, outside 510k, mode 1 2.63M, far 690k, mode 4
  884k, reflect 772k, the game's 142k (mode 1 cut 67k, mode 2 75k).
  Then mode 2 (0x45787b: base colour times the light of 0x455fb8, no light factor), and
  modes 1, 2, 4 one way in the code (colours, fog, reflection or texture, finish): rec8 2048
  checks, 0 differ; ways behind 368k, outside 408k, mode 1 1.01M, far 490k, mode 4 886k,
  reflect 788k, mode 2 71k, the game's 74k (nearly all mode 1 cut at the near plane).
  Not written: modes 2/4 with [+1] flag 0x10 (0x4577a1, 0x457b2e), modes 0 and 3, the
  reflection drawn twice ([0x739f2c] = 1): none seen on rec8.
  Then the near plane cut (`cut`, 0x4587a2: the points not beyond it back from the screen,
  then the game's 0x4566b8 called with the clip flags' bytes, ecx as the loop leaves it, the
  list written first): rec8 1024 checks, 0 differ; ways behind 125k, outside 194k, mode 1
  584k, far 268k, mode 4 408k, reflect 432k, mode 2 2k, cut 20k, the game's 12k (this run
  went another way through the menu: the list by alpha 8.5k, mode 2 flag 0x10 3.6k, the
  reflection cut 0.3k). A check every 2000th call makes the game very slow (a
  memory copy each): fine for a check, the window looks hung.
- Then the depth read's remaining ~5% wait.

## Before (2026-11-26, end of session)

- Pictures between logic frames work: ~220–240 fps on the user's 480 Hz display (limit 240),
  cars and camera interpolated, the race log of rec3 unchanged. The user saw no problems
  (sound, gameplay). Next: the user plays a race and looks for stutter or lag (the names over
  the cars, the wheels, the HUD's map are not interpolated); then widescreen / resolution.
- Camera interpolation fixed (2026-11-26): its rotation is at +0x1c, not +0x10 (three of its
  nine values were never interpolated).
- Test runs need no asking any more (the user's standing go, 2026-11-25; CLAUDE.md said
  otherwise until 2026-11-26 and the permission filter blocked runs because of it). Launch with
  `Start-Process -Wait` (GUI exe: PowerShell does not wait otherwise).
- Replays: `MOTORHEAD_INPUT=@rec3.txt` (+ `rec3.txt.1.state`), `MOTORHEAD_RACE_LOG=60`;
  compare the `race *` lines with an earlier run (1342 lines). Times after `sync@0` are ms.
  `RACE_LOG` itself causes ~50 ms spikes: measure speed without it.
- Profiling our own code: build with a link map into `target-map` (GUIDE 8a), run with
  `MOTORHEAD_SAMPLE=1 MOTORHEAD_SAMPLE_RAW=<file>` (a file per 2 s), resolve against the map.
- Open: rec3's savestate is no longer loaded ("heap blocks saved 460, now 504", the same up to
  block 12): seen 2026-11-26 before and after the kit merge, so older than it; the menu part
  of the replay going another way (real time), or a change to what the game allocates.
- The crash in 0x46fc88 (path object) was the copy protection (see 3. Playing). Recordings
  made before 2026-11-26 16:00 ran with it failed (their savestates keep it so). The
  menu part of a replay runs in real time (an early Enter may miss the intro skip); kit
  changes below not yet in recomp_kit.

The way through: recomp_kit's docs/GUIDE.md. Tick off what is done, note what was learned.
Framework in `crates/`: copied from recomp_kit 29f5eb9 2026-11-25, brought up to 800729a
2026-11-26 (three-way merge per file, no conflicts: settings menu, setup from cabinets, ...).

## 1. Start

- [x] EXE's SHA-256 in `VERSIONS`, `Identity` filled in (title, exe, folder, registry key)
- [x] functions found: ~2200 by `find_functions` (no Ghidra export; Watcom, no debug names)
- [x] every instruction supported (`rtools missing`: only data after 0x4cde6f, hooked)
- [x] imports listed; all of motor.exe's and SMACKW32.DLL's implemented or stubbed

## 2. Window and menu

- [x] the game opens its window
- [x] intro videos (Smacker) play (`MOTORHEAD_SHOT`)
- [x] the main menu shows (2026-11-25)
- [x] the menu answers to mouse and keys (`MOTORHEAD_INPUT`); Escape works
- [x] first-start config: which renderer the game picks (want Glide), its graphics menu

## 3. Playing

- [x] the attract demo races in Glide (512x384) with textures (2026-11-25: P_8 textures and
  grTexDownloadTable were missing in glide.rs)
- [x] fixed logic rate (60 Hz, `src/frames.rs`: the clock 0x4bab5c a frame a call, the loop
  0x474a10 paced) and recordings that play the same: input in logic frames
  (`input_clock`), a savestate at the race's first frame next to the recording
  (`recN.txt.1.state`). Checked 2026-11-25: two replays the same for 3540 frames.
- [x] a race of the player's own recorded with this: rec3 replays the same twice over the
  whole race (2026-11-25)
- [x] pictures between logic frames (2026-11-26): the race's drawing 0x4775d8 runs again
  while the next frame is not due, the static data put back (`frames.rs`); cars and camera
  interpolated (`pictures.rs`)
- [x] crash at the race's end (and now and then in the demo) in 0x46fc88: the copy
  protection 0x43b890 reads HKLM\Software\Digital Illusions\Motorhead InstallDir; without
  it ([0x4da8e8] = 0) 0x43ac19 and two more add rand()*80 to the track's path pointer
  [0x79eebc]. The value is seeded now (`registry_seed`, 2026-11-26). To check: a race played
  to the finish (rec4's replay cannot: recorded with the protection failed).
- [x] sound effects (DirectSound), CD music (cue: tracks start), video sound: waveOut plays
  into the mixer's stream (`waveout.rs`, 2026-11-26: Smacker opens 44100 Hz stereo 16 bit,
  CALLBACK_NULL, writes 11264 frames at a time and polls WHDR_DONE); the user heard it.
- [x] saving and loading (league, records)
  2026-11-26: after a race the game writes HiScores\<track>.CL, <track>01.CR, *.MHI; the
  folder HiScores is not in the cab, and `inside_game` refused writes into a missing folder
  (32 tries per file). Now: the nearest existing folder decides, a missing one is made
  (test in kernel32.rs; in recomp_kit 92f1a06). Seen in the user's own game: after a race
  HiScores\Goldbridge* written and shown again as the best lap, a league saved
  (League\League20000.LGF) and loaded again (2026-11-26).
  Open: rec7's replay (a race to the finish, savestate loaded) does not reach the finish:
  the replay goes another way than the recording.
- [ ] the whole game played through

## 4. Port

- [x] setup from the CD image (2026-11-26): the game is in an InstallShield cab
  (`Motor/disk1/data1.cab`), installed by the kit's setup (`cab_left_out: Some(&["Spawned"])`:
  groups Program Executable Files, Data; Spawned = motorm.exe left out), the CD's Movies folder
  copied (`video_marker: movies.pak`). Tried: .bin + .cue alone in an empty game_files: 1208
  files, the same as installed by hand; demos and CD music ran. The image stays (CD audio).
- [x] widescreen (2026-11-26, `wide.rs`): the camera's focal length (+0) and height over
  width (+0x18) times (4/3)/aspect, the camera made again (0x41a608), the 3D (Glide's +0x34)
  over the whole frame, the HUD in the 4:3 middle with the camera's own values. Seen in a
  1280x720 window with rec3: wide, nothing stretched, HUD and names over the cars right.
  F10 page Display row Widescreen. Fixed 2026-11-26: the game projects y with the focal length
  too, so the 3D came out lower by k (looked stretched sideways); now drawn 1/k times the
  frame's height around the middle (`View::Tall`). Checked rec7 960x720 against 1280x720: the
  car's proportions and the horizon the same.
- [x] high resolution, settings (the kit's F10 menu: page Display with fullscreen,
  resolution, anti-aliasing, textures, frame rate): the user checked it with widescreen
  (2026-11-26)
- [x] vsync and frame limit in the F10 menu, page Display (2026-11-27, `frames.rs`): Vsync
  on/off (registry `VSync`), Frame limit Display / 60..480 / Unlimited (registry `FpsLimit`, 0
  Display, 1 Unlimited). Only the race's pictures, the menus stay at 60 (the game counts their
  frames). No choice under 60: each logic frame draws a picture.
- [x] gamepad (2026-11-26, `pad.rs`): the game asks for each race task through 0x43bd60
  (Control_Value, codes in 0x73ad18): hooked, the pad answers besides the chosen layout:
  stick/D-pad steer and RT/LT gas/brake analog (strength 0..1, as the game's joystick axes),
  RB/LB gears, A handbrake, B horn, Y rear view, X camera. In the menus A confirms, B is the
  second button (the game confirms with the first: was RT). Kit: `Game::pad_buttons`,
  `Pad::triggers` (analog, recorded as `pad@RT=0.4`). Tested with the scripted pad: RT 0.4
  gives 40 mph where full gives 117. The user: menu with A works, analog fine; steering squared (linear was twitchy).
- [x] the game's graphic options (2026-11-28, `graphics.rs`): Render device only Glide (the
  renderer chain of 0x4a9c74 without cliff/Direct3D/psgl); Screen size lists the F10 menu's
  resolutions (`options::resolutions`: those that fit the display, the chosen one) instead of
  Glide's five; the menu's choice ([0x7d92d8]) is the port's resolution both ways (`sync` in
  the mouse poll: a change in the menu resizes the window like F10, an F10 change moves the
  menu's). The game itself always opens Glide at 1024x768 (its coordinates; drawn at the
  port's size). Checked: list 9 entries on 2560x1440, 1600x900 chosen in the menu resized the
  window and wrote RenderSize, the demo then raced in 1600x900. Seen in that run's stderr:
  "Domain error in acos" during the demo (not known if new; the race path is unchanged).
  Then: the list's last entry "Fullscreen" (the display's size; the label through the game's
  sprintf), the others a window; the Render device row (0x4840c8 took the "nearest"
  resolution by |dw*dh|, so 1920x1080 became 1440x1080) keeps the chosen one. Checked both.
- [x] release (tag `v*`): v0.3.0, v0.3.1, v0.3.2 (2026-11-27), v0.3.3, v0.4.0 (2026-11-28)
- [x] Linux under Wayland hung at the loading screen (2026-11-27): EGL lets the window's
  surface be current in one thread only; the present thread's shared context got
  EGL_BAD_ACCESS and died at the first Glide picture. Off Windows a context now holds the
  surface only while drawing into the window (`gl.rs` take_surface/release_surface), else
  current surfaceless. Checked in WSL: the panic gone, rec8 races under X11. Wayland in WSLg
  itself crashes in libEGL_mesa in the menu (old build too): not ours.
- [x] Linux: the loading picture stayed over the race (2026-12-12, NVIDIA, Wayland): the present
  thread's context, first current surfaceless, kept GL_NONE as draw/read buffer once it got the
  window, so Glide's pictures never reached it (`MOTORHEAD_PRESENT=0` showed the race).
  `Shared::present` sets BACK after `take_surface`, as recomp_kit (Expendable's issue #2).

## Kit (taken over into recomp_kit 358ec43, 2026-11-25)

- `tools/new-game.ps1` does not copy `crates/indeo` (the workspace lists it): copied by hand.
- `image.rs`: Watcom's virtual sizes 0 (the raw size is the size) and .bss with a raw size
  but no raw data (was read from file offset 0). Without it discovery found 55 functions.
- `discover.rs`: `plausible` accepts cs:/es:/ds: prefixes (Watcom), wants a usual first
  instruction (a data word into the middle of an instruction blocked a real callback, 0x433764
  over 0x433624); data scanned at 2-byte steps in DGROUP (Watcom's 6-byte start-up tables),
  and DGROUP's code pointers made entries in `Program::build`.
- `lift.rs`: les/lds (offset only), aam; test in `tests/misc.rs` (`farptr`).
- `ddraw.rs`: surface QueryInterface adds a reference (COM; the game releases the first
  interface after the query and lost its flip chain); 8-bit display modes enumerated;
  GetDC of a surface is the surface (StretchDIBits draws into it), ReleaseDC shows the primary.
- `gdi32.rs`: palettes (CreatePalette, SelectPalette), StretchDIBits into surfaces, small stubs.
- `cdaudio.rs` + `misc.rs`: the mixer (CD volume) from rustschweine; winsock (no sockets),
  VERSION (none), DirectPlay 1 (unavailable), waveOut (no device).
- `kernel32.rs`: ReleaseMutex, CopyFileA/MoveFileA (game folder only), GetTempFileNameA,
  CreateProcessA/LoadModule (not started), console (none), GetProfileIntA.
- `user32.rs`: keyboard (GetKeyNameTextA, MapVirtualKeyA, ToAscii, Get/SetKeyboardState,
  layout name), clipboard (none), small ones. `advapi32.rs`: RegOpenKeyA.

## Kit (taken over into recomp_kit 800729a, 2026-11-26)

- `glide.rs` `read_depth`: grLfbLock of the depth buffer (AUXBUFFER, read) gives the z values
  (ooz) at the screen's size; was the picture's colours. Motorhead tests each light's
  visibility with it (0x4be458): halos and lens flares were seldom seen and flickered
  (2026-11-26, the user saw them all, steady).

- `glide.rs`: palette textures (P_8, AP_88) through grTexDownloadTable(/Partial), converted
  again when drawn with another palette than they were converted with (`palette_hash`: by
  content, not a count of changes; Motorhead switches palettes and had every texture
  converted and uploaded again at each switch, ~60% of a race); grGlideGetVersion,
  grBufferNumPending.
- `glide.rs` `read_screen` (grLfbLock for reading, grLfbReadRegion): the view brought down to
  the Glide screen's size on the GPU (blit, nearest) and only that read back (`read_fbo`):
  reading the whole window-sized target was ~30% of a race.

## Kit (not yet taken over)

- `gl.rs`: off Windows the window surface current in one thread at a time (see 4. Port,
  Wayland). Not yet in recomp_kit.
- `waveout.rs` (new, WINMM): one waveOut device into `dsound::stream_*` (was: no device);
  headers done when the mixer has played them (a host thread), callbacks none/event/function.
  Taken over into recomp_kit 02e4dcb (2026-11-26).
- `glide.rs` `View::Tall(s)`: the whole width, s times the frame's height around its middle,
  scissor cut to the frame (widescreen through a focal length shared by x and y). Taken over
  into recomp_kit 45d2512 with GUIDE 8c (2026-11-26).
- `dinput.rs` `Pad::triggers` (analog, recorded), `game.rs` `Game::pad_buttons`. Taken over into
  recomp_kit 8beefe0 + ce30ecf (GUIDE 8f, 2026-11-26).

- `glide.rs`/`options.rs`: `texture_lod` (REG_DWORD `TextureLod`, 0...3): the mipmap level
  0.5 levels larger per step (gradients scaled in `sample_mip`), row "Distance sharpness",
  on Motorhead's page Advanced. Tests at the start and at 116 mph: the bias works (+4 blurs
  everything), -1 shows more grain on the road. Close to the car the blur is the original's
  low-resolution textures, no bias helps there (2026-11-26).
- `glide.rs` `sample_mip`: the level for the clamp margin and `top` is now the one the GPU
  picks with anisotropy (max(long / aniso, short), uniform `aniso`), not the long axis.
  With the long axis a lane line far ahead was pulled into the middle of its rectangle and
  vanished (rec5: line on the start straight, fine with point sampling) (2026-11-26).
  The clamp margin is per axis: half the footprint's reach on that axis (|dx| + |dy|) / 2
  plus half a texel of the level. Seen flat along a road, the anisotropic samples reached
  the atlas rows above and below the road's rectangle (black, brown): flickering dark
  cross lines between the road pieces, only when looking along the road (2026-11-26).

- `glide.rs`/`options.rs`: `SOFT_LIGHTS` (REG_DWORD `SoftLights`, default on), row "Soft lights"
  on Motorhead's page Advanced: blend one, one (halos, lens flares, sparks) drawn as screen
  (one, 1 - source colour). RedRock's start: seven cars in a row face the camera, ~14 halos on
  one spot burnt out to a white blot (2026-11-26, rec8). Checked first and ruled out: blur,
  60 vs 240 pictures, ZRead, MSAA, colour format (ARGB); the light test is right (each light
  just in front of its car's body, all visible over the cars ahead).

- `game.rs`/`glide.rs`: `GlideExt::constant_color(value, from)` (a game sees where a
  constant colour is set), `glide::keep_picture` / `restore_picture` (the colour of the
  picture drawn so far kept, and put back). Motorhead's motion blur draws the scene at alpha
  0x80 over the last picture, meant for 60 a second: at 240 the trail faded four times as fast,
  and with a time-based alpha the added halos summed up to six times their light (overexposed).
  `src/blur.rs`: each picture starts from the last logic frame's, as in the original
  (2026-11-26).

- `advapi32.rs`/`game.rs`: a `registry_seed` name with a backslash is a value of another key
  (its full path). `record.rs` `crashed`: keys still held are written at a crash (rec4 lost
  its throttle).

- `ddraw.rs` `s_flip`: a flip waits for the next refresh at 60 Hz (`FLIP_HZ`, the same as
  GetMonitorFrequency) unless DDFLIP_NOVSYNC. Motorhead's menus count frames and ran at
  ~520 frames a second, far too fast (2026-11-26).
- `gdi32.rs` `stretch_dibits`: ySrc counted from the image's bottom for top-down DIBs too
  (as Windows does). Smacker draws each frame's changed part, which came from the wrong rows:
  the videos jumped up and down (2026-11-26).
- `input_clock.rs`: the logic loop counts as left after 6 frames without one (at least
  100 ms), was a second. "Quit to menu" left Enter pressed for the menu (its release held back
  by the gate, a script's by the standing time), and the menu went on into a new race. A
  stall over 100 ms in a race now lets the time run on (a replay could go another way there).

- `setup.rs` `videos`: the videos' folder keeps its name on the CD (Motorhead reads
  `D:\Movies\movies.pak`; was always `game_files/Video`). Other games' CDs call it Video.
- `tween.rs` `Statics`: a buffer per range (an image with a gap between its parts needs one
  `Statics` per part: Motorhead's DGROUP and .bss; reading the gap crashed).
- `sample.rs`: `SAMPLE_RAW` writes a file per 2 s (`<path>.<n>`), not only the last.
- `input_clock.rs` (new): the time INPUT and RECORD count in (logic frames in a game's loop,
  input let through at frames' starts), `sync` points, `start` (savestate saved with a
  recording, loaded in its replay). `record.rs` (stamps, `sync@v`, `path`), `window.rs`
  (`Input::Sync`, `script_sync`, `script_file`), `user32.rs` (`poll_now`, gated input).
- `savestate.rs`: `save_to` / `load_from` a file; the heap fingerprint by the blocks' places
  only. `mod.rs` `MemoryCopy::read`: DLLs above the arena are guest memory (was refused).

## Learned (frames)

- The race's time step comes from QueryPerformanceCounter: replays drifted. Fixing the clock
  was not enough: the starting grid comes from `rand`, whose state the menus change, and the
  heap's order differs. A savestate at the race's first frame made replays exact.
- Dead ends: setting the clock to 0 at a race's start (0x474210 runs every frame of the
  countdown: it never ended; later at the first frame: the countdown waited for the clock to
  catch up with start times taken before); pacing at 0x47241c (it also runs many times a frame
  while loading); 0x4745b4 as the race's setup (not on the normal way to a race).
- The race's drawing was found through the renderer's function table: Glide's at 0x505eb0
  (found by searching the data for the address of the function that calls grBufferSwap),
  `[[0x77d95c] + 0x298]` points at it, +0x28 is the swap; its only caller in the race frame is
  0x4775d8, the frame's last call. Static call graphs miss such calls through tables.

## Learned

- Watcom EXE with all virtual sizes 0: the kit's discovery found 55 functions until
  `image.rs` took the raw size (2026-11-25).
- The game's fonts and sprites are machine code in data files; the kit cannot run code it
  did not compile. Replacing the callers and interpreting the (tiny) loaded code was enough
  for the menu. A JIT for loaded code would be the general answer if more turns up.
- Smacker: compiling SMACKW32.DLL with the EXE works (`Game::dlls`, rebased); no Smacker
  decoder needed.
