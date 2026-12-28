# CLAUDE.md — Motorhead in Rust

Hand-over for future sessions. What is done and what is open: **PLAN.md** (keep it current).

## Goal

A native port of Motorhead (1998) with recomp_kit: the player's own EXE recompiled to native
code (Cranelift), Windows and DirectX in Rust (`win32` crate), playable on Windows and Linux.
Only code is shared; players supply their own game files. **Never commit anything derived
from the EXE** (translated code, extracted data). `game_files/` is git-ignored. Function
boundaries (`data/functions.json`) and our notes by address (`data/symbols.txt`) are fine.

## The user

- New to reverse engineering; explain in plain words, give a recommendation, not a survey.
- Speaks German; works in short sessions and watches usage limits.
- Confirm before anything outward-facing or destructive (pushing, deleting).
- Clean Rust first, performance later.
- The GPU is never the limit with this old game: a low frame rate is CPU side (game code,
  our code, draw calls, driver). Measure (recomp_kit GUIDE 8a).
- Better than the original: glitches are fixed whether or not the original has them.
- No environment variables for what the user tests by hand (cheat keys: Cargo feature
  `cheats`, never in a release; settings: menu or registry). Replay the user's recordings with
  exactly their settings.

## How it works

- The framework, copied from recomp_kit into `crates/` (`recomp`: discovery, lifter, JIT,
  runtime; `win32`: the Windows layer; `tools`: `rtools`). This project's own copy: change it
  freely, with a test for the lifter (`crates/recomp/tests/`). recomp_kit's docs/GUIDE.md is
  the way through a new port, docs/LESSONS.md the known traps. A fix that other games need
  too: also into recomp_kit (ask the user).
- `src/lib.rs`: `Identity` (names, paths, registry key, CD) and `impl Game` (functions,
  self-modifying code, hooks, extensions), `GAME`; `src/main.rs` runs it.
- `launcher/`: recomp_kit's launcher (`crates/launcher`, egui; install from a CD image, the
  F10 pages outside the game, backups, Play), a workspace of its own:
  `cargo build --release --manifest-path launcher/Cargo.toml`. Its look (`launcher/src/look.rs`)
  is the port's own racing look (graphite, slanted tabs, amber, a chequered strip), never the
  game's menus: their pictures, colours and motifs belong to the game's makers (licence). Option rows that need
  the running game: `Row::run_only`.
- `src/hooks.rs`: game functions replaced by Rust (`call_original` runs the game's own).
- `data/symbols.txt`: what we know about the game's functions and data, by address.
- Switches (prefix `MOTORHEAD_`): `TRACE_API=1` every import call, `TRACE_MSG=1` window
  messages, `WATCH=1` where the game is every 2 s, `SHOT=file.png` screenshots,
  `INPUT="5000:click@320,240 8000:Enter"` scripted input, `RECORD=file.txt` records input,
  `NO_VIDEO=1`, `WINDOW=1280x960`, `COUNT=file` calls per function, `BACKGROUND=1` (test runs:
  no start window, the window on the second monitor without taking the focus).

## Known facts about the game

- CD (`game_files/Motorhead.bin/.cue`, Mode1/2352 + 10 audio tracks, volume `Motorhead`):
  `Motor/disk1/data1.cab` (InstallShield 5: groups Data, Program Executable Files = motor.exe,
  Spawned = motorm.exe, the Mplayer version), `Movies/movies.pak` (Smacker videos, read from
  the CD: `game_files/Movies/movies.pak`), CD audio tracks 2-11 (music: taken once from the .cue
  as Ogg Vorbis into `game_files/Music`, `win32::music`; `cdaudio.rs` plays these). Install layout: motor.exe next to Cars, Data, Demos, Game, League, Sounds,
  Tracks, SMACKW32.DLL, a3dapi.dll. Settings in `game\MotorHead.CFG` (made at first start).
- `motor.exe` (1 081 344 bytes, SHA-256 `c27411fd...4d7a1c`): **Watcom C** (BEGTEXT 0x410000,
  DGROUP 0x4d0000, .bss 0x510000 without raw data; all virtual sizes 0), no debug names.
  Entry 0x4c5d0e, WinMain 0x471678. Functions found without Ghidra (~2200, `find_functions`).
- Renderers: DirectDraw for menus (640x480 or 640x400 at **8 bits**, palette), 3D through
  Glide (loads glide2x.dll), Direct3D (DX5 IDirect3D2) or PowerVR (sgl.dll); the choice is in
  the config. Sound: DirectSound (A3D/EAX optional: a3dapi.dll, CoCreateInstance fails).
- Videos: RAD's Smacker, `SMACKW32.DLL` compiled with the EXE (`Game::dlls`, at 0x5f400000:
  it wants 0x10000000, inside our heap). It draws each frame with GetDC on the primary
  surface + StretchDIBits (8-bit DIB, palette); its own sound uses waveOut (none yet).
- **Code in data files**: fonts (`Data/FONT*.FNT`) and sprites (`*.SPR`) are machine code
  (a run per glyph / per row). The game jumps into them; they are not compiled. Their
  callers are replaced (`font.rs`: 0x415878, `sprites.rs`: 0x410010, 0x41009a, 0x410113)
  and the loaded code runs in a small interpreter (`loaded.rs`: mov, add/sub/and/or/xor,
  inc/dec, lea, fst qword, ret/jmp). If other code jumps into loaded code: "call to unknown
  address" in the heap; find the caller and do the same.
- Glide (config `Renderer voodoo`, `TextureFormat 8`): textures are P_8 with a palette
  (grTexDownloadTable). In the menu the game plays a demo after a while (Demos\*.MDE): a
  race to look at without a recording.
- Race loop in WinMain (0x471678): 0x47241c (state machine, also loading) then 0x474a10 (a
  logic frame: clock 0x4bab5c, time step `[0x739f7c]` = float-ms difference x 0.001). Fixed
  at 60 Hz in `src/frames.rs`. Replays: `MOTORHEAD_INPUT=@recN.txt` loads
  `recN.txt.1.state` at the race's first frame (made by `MOTORHEAD_RECORD=recN.txt`). Test
  switches: `MOTORHEAD_RACE_LOG=n` (positions every n frames), `MOTORHEAD_STATE_DUMP=file`.
- Test runs of the game need no asking (the user's standing go): launch with PowerShell
  `Start-Process -Wait` (a GUI exe, PowerShell does not wait otherwise), always with
  `MOTORHEAD_BACKGROUND=1` (the user keeps working on the main monitor).
- Watcom runtime 0x4cde6f: `call +x` over a table, `pop edi; ret` (hooked: `pow10_table`).

## Two versions of motor.exe

- Reference ("EU", built January 1999): the later CDs, the USA one too. Every `Us(0x...)` is
  its address.
- "1.0" (first European CD, ReadMe V1.0, built April 1998, SHA-256 `9dd30386...d481e173`):
  earlier code, AUTO 0x401000, DGROUP 0x4a4000, .bss 0x4db000. Supported since 2026-11-29:
  `data/map-v10.txt` (made by `rtools vermatch`), `data/pairs-v10.txt` (pairs checked by hand,
  they win), only the hooks in `hooks::V10` run there, `hooks::v10()` for differences
  (players 0x2ab4 apart, statics, its own `sound.rs`). Status and what is open: PLAN.md "Now".
- Porting one more hook to 1.0 (the way it went each time):
  1. Get both EXEs (scratchpad, never into the repo): `rtools iso <image.bin> --extract d`,
     then `rtools iscab d/MOTOR/DISK1/DATA1.CAB --extract c` (motor.exe in "Program
     Executable Files"). The reference from `game_images/Motorhead (USA)` (Track 01).
  2. `rtools dis <exe> all > file` for both; find the function in 1.0 by its pattern (an
     import it calls, a constant, a caller), compare both side by side.
  3. Check every data address the hook uses (vermatch's data votes can be a field off),
     write function and data pairs into `data/pairs-v10.txt`, then
     `rtools vermatch ref.exe new.exe --seeds us.txt --pairs data/pairs-v10.txt > data/map-v10.txt`
     (us.txt: every `Us(0x...)` of src, one per line; it reports each as same/changed/not found).
  4. Add the hook to `hooks::V10`, test on 1.0 (game_files holds the 1.0 image now) and make sure
     the reference still works.

## How it works (this game's own)

- `src/frames.rs` the race at 60 Hz logic, pictures between logic frames (0x4775d8 drawn
  again, static data put back), with vsync each on a refresh of the display and drawn for its
  time (`frames::pace`, `vblank.rs`, from recomp_kit; max 240 fps); `src/pictures.rs` cars
  and camera interpolated while drawing. Vsync on a ~60 Hz display: no pictures between, a logic
  frame each refresh instead (`frames::locked`, issue #14).
- Game functions in Rust, identical to the lifted original (each with a check switch that
  runs both and compares): `src/project.rs` 0x414e54 (`MOTORHEAD_CHECK_PROJECT=1`),
  `src/polygons.rs` 0x456d4c, its common ways, the game's function for the rest
  (`MOTORHEAD_CHECK_POLYGONS=n`: every n-th call on a memory copy; the window looks hung
  then). `src/fpu.rs`: x87 rounding as the lifter does it, for such code.
- `src/pad.rs` the pad in a race (analog steering, gas, brake; its bindings on the F10 page
  Gamepad, next camera), `src/controls.rs` the race's menu by the pad,
  the pad and mouse in the game's menus and its control options (key array 0x51c3d4).
- `src/graphics.rs` the game's graphic options: only Glide offered, the port's resolutions in
  its Screen size list (kept the same as F10's), Glide always opened at 1024x768.
- `src/loaded.rs` the interpreter for loaded code; `src/font.rs`, `src/sprites.rs` the
  replaced drawers (each the game's loop, registers carried as in the original).
- Framework changes made here (not yet in recomp_kit, see PLAN.md "Kit"): Watcom sections
  (`image.rs`), discovery (`discover.rs`), les/lds/aam (`lift.rs`), win32 imports.

## Next steps

See PLAN.md.
