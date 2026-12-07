//! A wheel's centring force (issue #15): a spring that pulls the learned steering wheel back
//! to its middle, as strong as chosen on the settings menu. A wheel's own centring (its maker's
//! software) often does not work, and games of the time made none of their own outside a race.
//! gilrs moves only a pad's rumble motors, so the force goes to the wheel past it: on Windows a
//! DirectInput spring (exclusive, while the game's window is in front), on Linux evdev's
//! autocentre. The wheel is found by its vendor and product id (gilrs' pad of the learned name).

use super::log;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The strengths offered (percent of the wheel's strongest spring) and the one at first.
pub const STRENGTHS: [u32; 6] = [0, 10, 25, 50, 75, 100];
const DEFAULT: u32 = 50;
/// Its registry value (REG_DWORD, percent).
const VALUE: &str = "WheelCentring";

/// The strength chosen (`u32::MAX`: not read from the registry yet).
static STRENGTH: AtomicU32 = AtomicU32::new(u32::MAX);

/// The strength chosen, in percent.
pub fn strength() -> u32 {
    let v = STRENGTH.load(Ordering::Relaxed);
    if v != u32::MAX {
        return v;
    }
    let v = super::advapi32::value("", VALUE)
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
        .filter(|v| STRENGTHS.contains(v))
        .unwrap_or(DEFAULT);
    STRENGTH.store(v, Ordering::Relaxed);
    v
}

/// Choose the strength (percent) and save it; the wheel follows at the next `update`.
pub fn set_strength(v: u32) {
    STRENGTH.store(v, Ordering::Relaxed);
    super::advapi32::set_value("", VALUE, 4, &v.to_le_bytes());
}

/// What the force is made for: the wheel's vendor and product id, the strength in percent.
type Target = (u16, u16, u32);

struct State {
    /// The target of the force made (or tried: `force` None when it failed).
    target: Target,
    force: Option<imp::Force>,
    /// When the force was last looked after (`imp::Force::keep`).
    kept: Instant,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Look after the force (main thread, at every pad read): `wheel` is the learned steering
/// wheel's vendor and product id when it is connected. A failed try is not repeated until the
/// wheel or the strength change.
pub fn update(wheel: Option<(u16, u16)>) {
    let target = wheel
        .map(|(v, p)| (v, p, strength()))
        .filter(|t| t.2 > 0);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().map(|s| s.target) != target {
            // the old force goes first (a wheel takes one exclusive user)
            *s = None;
            if let Some(t) = target {
                let force = imp::Force::new(t.0, t.1, t.2 as f32 / 100.0);
                log!(
                    "wheel {:04x}:{:04x}: centring {}% {}",
                    t.0,
                    t.1,
                    t.2,
                    if force.is_some() { "on" } else { "not possible" }
                );
                *s = Some(State {
                    target: t,
                    force,
                    kept: Instant::now(),
                });
            }
        }
        if let Some(s) = s.as_mut()
            && let Some(f) = s.force.as_mut()
            && s.kept.elapsed() > Duration::from_millis(500)
        {
            s.kept = Instant::now();
            f.keep();
        }
    });
}

#[cfg(windows)]
mod imp {
    //! DirectInput 8: the wheel's device, exclusive in the foreground (force feedback wants
    //! that), a spring condition on its x axis. DirectInput takes the device away when the
    //! window leaves the front: `keep` takes it back and starts the spring again.

    use super::log;
    use std::ffi::c_void;
    use windows::Win32::Devices::HumanInterfaceDevice::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::core::{BOOL, GUID, Interface};

    pub struct Force {
        device: IDirectInputDevice8W,
        effect: Option<IDirectInputEffect>,
        level: f32,
    }

    const DI8DEVCLASS_GAMECTRL: u32 = 4;
    const DIEDFL_ATTACHEDONLY: u32 = 1;
    const DIEDFL_FORCEFEEDBACK: u32 = 0x100;
    const DIDFT_AXIS: u32 = 3;
    const DIDFT_ANYINSTANCE: u32 = 0x00ff_ff00;
    const DIDF_ABSAXIS: u32 = 1;
    const DISCL_EXCLUSIVE: u32 = 1;
    const DISCL_FOREGROUND: u32 = 4;
    const DIEFF_OBJECTOFFSETS: u32 = 2;
    const DIEFF_CARTESIAN: u32 = 0x10;
    const DIEB_NOTRIGGER: u32 = 0xffff_ffff;
    const DIEGES_PLAYING: u32 = 1;
    const INFINITE: u32 = 0xffff_ffff;
    const FULL: u32 = 10_000;

    /// The x axis' offset in our data format (the only object in it).
    const X: u32 = 0;

    /// Our data format: the x axis only (the wheel is read through gilrs; DirectInput wants a
    /// format before it gives the device).
    fn format() -> DIDATAFORMAT {
        static mut OBJECT: DIOBJECTDATAFORMAT = DIOBJECTDATAFORMAT {
            pguid: &GUID_XAxis,
            dwOfs: X,
            dwType: DIDFT_AXIS | DIDFT_ANYINSTANCE,
            dwFlags: 0,
        };
        DIDATAFORMAT {
            dwSize: size_of::<DIDATAFORMAT>() as u32,
            dwObjSize: size_of::<DIOBJECTDATAFORMAT>() as u32,
            dwFlags: DIDF_ABSAXIS,
            dwDataSize: 4,
            dwNumObjs: 1,
            rgodf: &raw mut OBJECT,
        }
    }

    /// The first attached force feedback game controller of this vendor and product.
    fn find(di: &IDirectInput8W, vendor: u16, product: u16) -> Option<GUID> {
        struct Search {
            product: u32,
            found: Option<GUID>,
        }
        unsafe extern "system" fn each(d: *mut DIDEVICEINSTANCEW, s: *mut c_void) -> BOOL {
            let (d, s) = unsafe { (&*d, &mut *(s as *mut Search)) };
            // a HID device's product guid starts with its product and vendor id
            if d.guidProduct.data1 == s.product {
                s.found = Some(d.guidInstance);
                return BOOL(0);
            }
            BOOL(1)
        }
        let mut s = Search {
            product: (product as u32) << 16 | vendor as u32,
            found: None,
        };
        unsafe {
            di.EnumDevices(
                DI8DEVCLASS_GAMECTRL,
                Some(each),
                &mut s as *mut Search as *mut c_void,
                DIEDFL_ATTACHEDONLY | DIEDFL_FORCEFEEDBACK,
            )
            .ok()?;
        }
        s.found
    }

    impl Force {
        pub fn new(vendor: u16, product: u16, level: f32) -> Option<Force> {
            // the window to be in front of (ours, when it is the active one)
            let hwnd = unsafe { GetActiveWindow() };
            if hwnd == HWND::default() {
                log!("warn: wheel centring: the game's window is not in front");
                return None;
            }
            let warn = |what: &str, e: windows::core::Error| {
                log!("warn: wheel centring: {what}: {e}");
            };
            unsafe {
                let module = GetModuleHandleW(None).map_err(|e| warn("module", e)).ok()?;
                let mut di: Option<IDirectInput8W> = None;
                DirectInput8Create(
                    module.into(),
                    0x0800,
                    &IDirectInput8W::IID,
                    &mut di as *mut _ as *mut *mut c_void,
                    None,
                )
                .map_err(|e| warn("DirectInput", e))
                .ok()?;
                let di = di?;
                let Some(guid) = find(&di, vendor, product) else {
                    log!("warn: wheel centring: DirectInput has no force feedback on it");
                    return None;
                };
                let mut device = None;
                di.CreateDevice(&guid, &mut device, None)
                    .map_err(|e| warn("device", e))
                    .ok()?;
                let device: IDirectInputDevice8W = device?;
                device
                    .SetDataFormat(&mut format())
                    .map_err(|e| warn("data format", e))
                    .ok()?;
                device
                    .SetCooperativeLevel(hwnd, DISCL_EXCLUSIVE | DISCL_FOREGROUND)
                    .map_err(|e| warn("exclusive use", e))
                    .ok()?;
                let mut f = Force {
                    device,
                    effect: None,
                    level,
                };
                f.keep();
                Some(f)
            }
        }

        /// Make sure the spring plays: the device acquired (lost when the window left the
        /// front), the spring made (it needs the device acquired) and started.
        pub fn keep(&mut self) {
            unsafe {
                if let Some(e) = &self.effect {
                    let mut status = 0;
                    if e.GetEffectStatus(&mut status).is_ok() && status & DIEGES_PLAYING != 0 {
                        return;
                    }
                }
                if self.device.Acquire().is_err() {
                    // not in front: again later
                    return;
                }
                if self.effect.is_none() {
                    self.effect = self.spring();
                }
                if let Some(e) = &self.effect {
                    let _ = e.Start(1, 0);
                }
            }
        }

        fn spring(&self) -> Option<IDirectInputEffect> {
            let k = (self.level * FULL as f32) as i32;
            let mut condition = DICONDITION {
                lOffset: 0,
                lPositiveCoefficient: k,
                lNegativeCoefficient: k,
                dwPositiveSaturation: FULL,
                dwNegativeSaturation: FULL,
                lDeadBand: 0,
            };
            let mut axes = [X];
            let mut direction = [0i32];
            let mut fx = DIEFFECT {
                dwSize: size_of::<DIEFFECT>() as u32,
                dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
                dwDuration: INFINITE,
                dwSamplePeriod: 0,
                dwGain: FULL,
                dwTriggerButton: DIEB_NOTRIGGER,
                dwTriggerRepeatInterval: 0,
                cAxes: 1,
                rgdwAxes: axes.as_mut_ptr(),
                rglDirection: direction.as_mut_ptr(),
                lpEnvelope: std::ptr::null_mut(),
                cbTypeSpecificParams: size_of::<DICONDITION>() as u32,
                lpvTypeSpecificParams: &mut condition as *mut _ as *mut c_void,
                dwStartDelay: 0,
            };
            let mut effect = None;
            unsafe { self.device.CreateEffect(&GUID_Spring, &mut fx, &mut effect, None) }
                .map_err(|e| log!("warn: wheel centring: spring: {e}"))
                .ok()?;
            effect
        }
    }

    impl Drop for Force {
        fn drop(&mut self) {
            unsafe {
                if let Some(e) = self.effect.take() {
                    let _ = e.Stop();
                    let _ = e.Unload();
                }
                let _ = self.device.Unacquire();
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    //! evdev: the wheel's event device (vendor and product as gilrs saw them), its autocentre
    //! set (EV_FF FF_AUTOCENTER, 0...0xffff; Linux' Logitech driver knows no spring effect, but
    //! this). Put back to 0 when dropped.

    use super::log;
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    const EV_FF: u16 = 0x15;
    const FF_AUTOCENTER: u16 = 0x61;

    /// ioctl number `_IOR('E', nr, size)`.
    const fn ior(nr: u32, size: u32) -> u32 {
        2 << 30 | size << 16 | (b'E' as u32) << 8 | nr
    }
    const EVIOCGID: u32 = ior(0x02, size_of::<libc::input_id>() as u32);
    /// EVIOCGBIT(EV_FF, 16): the force feedback kinds the device knows (128 bits).
    const EVIOCGBIT_FF: u32 = ior(0x20 + EV_FF as u32, 16);

    pub struct Force {
        file: File,
    }

    impl Force {
        pub fn new(vendor: u16, product: u16, level: f32) -> Option<Force> {
            let mut found = None;
            for e in std::fs::read_dir("/dev/input").ok()?.flatten() {
                if !e.file_name().to_string_lossy().starts_with("event") {
                    continue;
                }
                let Ok(file) = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(e.path())
                else {
                    continue;
                };
                let mut id: libc::input_id = unsafe { std::mem::zeroed() };
                let mut bits = [0u8; 16];
                let fd = file.as_raw_fd();
                let ok = unsafe {
                    libc::ioctl(fd, EVIOCGID as _, &mut id) >= 0
                        && libc::ioctl(fd, EVIOCGBIT_FF as _, bits.as_mut_ptr()) >= 0
                };
                if !ok || id.vendor != vendor || id.product != product {
                    continue;
                }
                let k = FF_AUTOCENTER as usize;
                if bits[k / 8] >> (k % 8) & 1 == 0 {
                    log!("warn: wheel centring: {:?} has no autocentre", e.path());
                    continue;
                }
                found = Some(file);
                break;
            }
            let Some(file) = found else {
                log!("warn: wheel centring: no event device of it to write to");
                return None;
            };
            let mut f = Force { file };
            f.set((level * 65535.0) as i32)?;
            Some(f)
        }

        fn set(&mut self, value: i32) -> Option<()> {
            let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
            ev.type_ = EV_FF;
            ev.code = FF_AUTOCENTER;
            ev.value = value;
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    &ev as *const _ as *const u8,
                    size_of::<libc::input_event>(),
                )
            };
            self.file
                .write_all(bytes)
                .map_err(|e| log!("warn: wheel centring: {e}"))
                .ok()
        }

        /// The autocentre stays set: nothing to look after.
        pub fn keep(&mut self) {}
    }

    impl Drop for Force {
        fn drop(&mut self) {
            let _ = self.set(0);
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub struct Force;

    impl Force {
        pub fn new(_: u16, _: u16, _: f32) -> Option<Force> {
            None
        }

        pub fn keep(&mut self) {}
    }
}
