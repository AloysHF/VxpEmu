//! Libretro core for the VxpEmu VRE/MRE emulator.
//!
//! Presents the RGB565 phone screen. RetroPad buttons drive the guest
//! keypad; the pointer device either touches the guest screen or presses an
//! optional on-screen keypad dock, selected by a core option.

#[cfg(feature = "libnx")]
mod newlib;
// Used by newlib.rs, and tested on the host
#[cfg_attr(not(feature = "libnx"), allow(dead_code))]
mod switch_dirent;
#[cfg(all(
    feature = "libnx",
    not(all(target_arch = "aarch64", target_os = "linux"))
))]
compile_error!("the libnx feature is only for the Switch build (aarch64-unknown-linux-gnu, see .gitlab-ci.yml)");

use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::ptr;
use std::sync::Mutex;

use vxpemu_core::emulator::FRAME_RATE;
use vxpemu_core::virtual_keypad::{self, KeypadHold, KeypadOrientation, Layout};
use vxpemu_core::{ScreenSize, VxpKey, VxpMachine};

/// Libretro API version this core implements.
pub const RETRO_API_VERSION: u32 = 1;

/// Accepted content extensions, mirroring the info file.
pub const SUPPORTED_EXTENSIONS: &CStr = c"vxp|axf";

type EnvironmentCallback = unsafe extern "C" fn(cmd: u32, data: *mut c_void) -> bool;
type VideoRefreshCallback =
    unsafe extern "C" fn(data: *const c_void, width: u32, height: u32, pitch: usize);
type AudioSampleCallback = unsafe extern "C" fn(left: i16, right: i16);
type AudioSampleBatchCallback = unsafe extern "C" fn(data: *const i16, frames: usize) -> usize;
type InputPollCallback = unsafe extern "C" fn();
type InputStateCallback = unsafe extern "C" fn(port: u32, device: u32, index: u32, id: u32) -> i16;

/// libretro environment command subset used by this core.
mod cmd {
    pub const SET_PERFORMANCE_LEVEL: u32 = 3;
    pub const SET_PIXEL_FORMAT: u32 = 10;
    pub const SET_INPUT_DESCRIPTORS: u32 = 11;
    pub const GET_VARIABLE: u32 = 15;
    pub const SET_VARIABLES: u32 = 16;
    pub const GET_VARIABLE_UPDATE: u32 = 17;
    pub const GET_SAVE_DIRECTORY: u32 = 31;
    pub const SET_GEOMETRY: u32 = 37;
    /// Private extension shared with frontends: ask which way the host
    /// display is oriented. `data` points to a `u32` filled with 0 for
    /// portrait and 1 for landscape. Frontends without support return false,
    /// leaving the keypad layout on the guest screen aspect ratio.
    pub const GET_HOST_ORIENTATION: u32 = 0x2_0000 | 1;
}

const PIXEL_FORMAT_RGB565: u32 = 2;

/// `struct retro_variable`, laid out per the libretro ABI.
#[repr(C)]
struct Variable {
    key: *const c_char,
    value: *const c_char,
}

/// `struct retro_input_descriptor`, laid out per the libretro ABI.
#[repr(C)]
struct InputDescriptor {
    port: u32,
    device: u32,
    index: u32,
    id: u32,
    description: *const c_char,
}

/// Core option selecting the on-screen keypad dock.
const OPTION_VIRTUAL_KEYPAD: &CStr = c"vxpemu_virtual_keypad";

/// Resolved core option values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CoreOptions {
    virtual_keypad: bool,
}

/// RetroPad device ids used for the keypad map.
mod pad {
    pub const B: u32 = 0;
    pub const Y: u32 = 1;
    pub const START: u32 = 3;
    pub const UP: u32 = 4;
    pub const DOWN: u32 = 5;
    pub const LEFT: u32 = 6;
    pub const RIGHT: u32 = 7;
    pub const A: u32 = 8;
    pub const X: u32 = 9;
    pub const L: u32 = 10;
    pub const L3: u32 = 14;
    pub const DEVICE_JOYPAD: u32 = 1;
    pub const DEVICE_KEYBOARD: u32 = 3;
    pub const DEVICE_ANALOG: u32 = 5;
    pub const DEVICE_POINTER: u32 = 6;
    pub const ANALOG_INDEX_LEFT: u32 = 0;
    pub const ANALOG_INDEX_RIGHT: u32 = 1;
    pub const ANALOG_X: u32 = 0;
    pub const ANALOG_Y: u32 = 1;
    pub const POINTER_X: u32 = 0;
    pub const POINTER_Y: u32 = 1;
    pub const POINTER_PRESSED: u32 = 2;
}

/// Keyboard keysyms used by `RETRO_DEVICE_KEYBOARD` (SDL 1.2-compatible).
mod retrok {
    pub const RETURN: u32 = 13;
    pub const KEY_0: u32 = 48;
    pub const A: u32 = 97;
    pub const S: u32 = 115;
    pub const X: u32 = 120;
    pub const Z: u32 = 122;
    pub const UP: u32 = 273;
    pub const DOWN: u32 = 274;
    pub const RIGHT: u32 = 275;
    pub const LEFT: u32 = 276;
}

/// struct retro_system_info, laid out per the libretro ABI.
#[repr(C)]
struct SystemInfo {
    library_name: *const c_char,
    library_version: *const c_char,
    valid_extensions: *const c_char,
    need_fullpath: bool,
    block_extract: bool,
}

/// struct retro_system_timing, laid out per the libretro ABI.
#[repr(C)]
struct SystemTiming {
    fps: f64,
    sample_rate: f64,
}

/// struct retro_system_av_info, laid out per the libretro ABI.
#[repr(C)]
struct SystemAvInfo {
    geometry: Geometry,
    timing: SystemTiming,
}

/// struct retro_game_geometry, laid out per the libretro ABI.
#[repr(C)]
struct Geometry {
    base_width: u32,
    base_height: u32,
    max_width: u32,
    max_height: u32,
    aspect_ratio: f32,
}

#[derive(Default)]
struct Callbacks {
    environment: Option<EnvironmentCallback>,
    video_refresh: Option<VideoRefreshCallback>,
    audio_sample: Option<AudioSampleCallback>,
    audio_sample_batch: Option<AudioSampleBatchCallback>,
    input_poll: Option<InputPollCallback>,
    input_state: Option<InputStateCallback>,
}

impl Callbacks {
    const fn empty() -> Self {
        Self {
            environment: None,
            video_refresh: None,
            audio_sample: None,
            audio_sample_batch: None,
            input_poll: None,
            input_state: None,
        }
    }
}

struct Core {
    callbacks: Callbacks,
    emulator: Option<VxpMachine>,
    /// Raw package bytes so `retro_reset` can reload the game.
    content: Vec<u8>,
    content_path: Option<PathBuf>,
    save_dir: Option<PathBuf>,
    /// Current frontend core option selection.
    options: CoreOptions,
    /// Pointer-held keypad button, merged into the RetroPad input each frame.
    keypad: KeypadHold,
    /// Presented canvas, reused so the pointer handed to the frontend stays
    /// valid after `retro_run` returns.
    canvas: Vec<u16>,
    /// Last geometry reported through `SET_GEOMETRY`.
    presented_size: (u32, u32),
}

impl Core {
    const fn new() -> Self {
        Self {
            callbacks: Callbacks::empty(),
            emulator: None,
            content: Vec::new(),
            content_path: None,
            save_dir: None,
            options: CoreOptions {
                virtual_keypad: false,
            },
            keypad: KeypadHold::new(),
            canvas: Vec::new(),
            presented_size: (0, 0),
        }
    }

    fn load(&mut self, data: Vec<u8>, path: Option<PathBuf>) -> Result<(), vxpemu_core::VxpError> {
        let extension = path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str());
        let info = vxpemu_core::read_package_info(&data, extension)?;
        let screen_size = path
            .as_deref()
            .and_then(ScreenSize::from_path)
            .unwrap_or_default();
        let mut machine = VxpMachine::with_screen(info, screen_size)?;
        if let Some(dir) = &self.save_dir {
            machine.set_persist_dir(dir.clone());
        }
        self.emulator = Some(machine);
        self.content = data;
        self.content_path = path;
        Ok(())
    }
}

static CORE: Mutex<Core> = Mutex::new(Core::new());

const LIBRARY_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");

/// Register the core's configurable options with the frontend.
///
/// Uses the legacy `RETRO_ENVIRONMENT_SET_VARIABLES` interface, which every
/// libretro frontend supports. Each value string is "Description; " plus a
/// pipe-separated list of choices whose first entry is the default.
fn set_core_options(environment: Option<EnvironmentCallback>) {
    let Some(environment) = environment else {
        return;
    };
    let variables = core_option_variables();
    // The frontend copies the data during the call, so a stack array is fine.
    unsafe {
        environment(
            cmd::SET_VARIABLES,
            variables.as_ptr() as *const _ as *mut c_void,
        );
    }
}

/// The option list advertised to the frontend, terminated by a null entry.
fn core_option_variables() -> [Variable; 2] {
    [
        Variable {
            key: OPTION_VIRTUAL_KEYPAD.as_ptr(),
            value: c"Virtual Phone Keypad; disabled|enabled".as_ptr(),
        },
        // Terminator.
        Variable {
            key: ptr::null(),
            value: ptr::null(),
        },
    ]
}

/// Read a single core option value from the frontend by key.
fn get_core_option(environment: Option<EnvironmentCallback>, key: &CStr) -> Option<String> {
    let environment = environment?;
    let mut variable = Variable {
        key: key.as_ptr(),
        value: ptr::null(),
    };
    let ok = unsafe { environment(cmd::GET_VARIABLE, &mut variable as *mut _ as *mut c_void) };
    if ok && !variable.value.is_null() {
        unsafe {
            CStr::from_ptr(variable.value)
                .to_str()
                .ok()
                .map(str::to_owned)
        }
    } else {
        None
    }
}

/// Ask the frontend which way its display is oriented.
///
/// Frontends without this private extension return false, leaving the keypad
/// layout on the guest screen aspect ratio.
fn host_keypad_orientation(environment: Option<EnvironmentCallback>) -> KeypadOrientation {
    let Some(environment) = environment else {
        return KeypadOrientation::Auto;
    };
    let mut landscape: u32 = 0;
    let ok = unsafe {
        environment(
            cmd::GET_HOST_ORIENTATION,
            ptr::from_mut(&mut landscape).cast(),
        )
    };
    if !ok {
        return KeypadOrientation::Auto;
    }
    if landscape != 0 {
        KeypadOrientation::Landscape
    } else {
        KeypadOrientation::Portrait
    }
}

/// Ask the frontend whether any core option changed since the last query.
fn core_options_changed(environment: Option<EnvironmentCallback>) -> bool {
    let Some(environment) = environment else {
        return false;
    };
    let mut updated = false;
    let ok = unsafe {
        environment(
            cmd::GET_VARIABLE_UPDATE,
            &mut updated as *mut _ as *mut c_void,
        )
    };
    ok && updated
}

/// Parse the current frontend selections, falling back to defaults for any
/// option the frontend leaves unset or reports with an invalid value.
fn read_core_options(mut get: impl FnMut(&CStr) -> Option<String>) -> CoreOptions {
    let mut options = CoreOptions::default();
    if let Some(keypad) = get(OPTION_VIRTUAL_KEYPAD) {
        if keypad == "enabled" {
            options.virtual_keypad = true;
        } else if keypad == "disabled" {
            options.virtual_keypad = false;
        }
    }
    options
}

/// Presented frame size: the guest screen alone, or the screen plus the
/// keypad area (dock below in portrait, side rails in landscape) when the
/// virtual keypad is enabled.
fn presented_size(
    virtual_keypad: bool,
    width: u32,
    height: u32,
    orientation: KeypadOrientation,
) -> (u32, u32) {
    if !virtual_keypad {
        return (width, height);
    }
    Layout::with_orientation(width, height, orientation).canvas_size()
}

/// Map a RetroArch pointer coordinate (-0x7fff..0x7fff) onto a canvas axis.
fn pointer_to_canvas(value: i16, size: u32) -> i32 {
    let numerator = i32::from(value).saturating_add(0x7fff) as i64 * size as i64 + 0x7fff;
    (numerator / 0xFFFF).clamp(0, size.saturating_sub(1) as i64) as i32
}

/// What a pointer sample means for the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointerTarget {
    /// Touch/pen coordinates on the guest screen.
    Pen { x: i32, y: i32 },
    /// A keypad dock button under the pointer.
    Key(VxpKey),
    /// Nothing to deliver.
    None,
}

/// Resolve a frontend pointer sample against the presented canvas.
///
/// Presses on the guest screen are pen input, which titles with touch
/// controls rely on. With the virtual keypad enabled the keypad area is hit
/// in the same presented-canvas coordinates it is drawn in.
fn pointer_target(
    virtual_keypad: bool,
    width: u32,
    height: u32,
    x: i16,
    y: i16,
    pressed: bool,
    orientation: KeypadOrientation,
) -> PointerTarget {
    if !pressed {
        return PointerTarget::None;
    }
    let layout = Layout::with_orientation(width, height, orientation);
    let (canvas_width, canvas_height) = presented_size(virtual_keypad, width, height, orientation);
    let canvas_x = pointer_to_canvas(x, canvas_width);
    let canvas_y = pointer_to_canvas(y, canvas_height);
    if virtual_keypad && layout.in_keypad_area(canvas_x, canvas_y) {
        match layout.button_at(canvas_x, canvas_y) {
            Some(button) => PointerTarget::Key(button.key),
            None => PointerTarget::None,
        }
    } else {
        let (guest_x, guest_y) = if virtual_keypad {
            (layout.guest_x(), layout.guest_y())
        } else {
            (0, 0)
        };
        PointerTarget::Pen {
            x: canvas_x - guest_x,
            y: canvas_y - guest_y,
        }
    }
}

const ANALOG_DEADZONE: i16 = 0x4000;

/// Maps RetroPad buttons and analog sticks onto all 19 guest key states.
///
/// The layout mirrors the standalone gamepad mapper: D-pad and sticks move,
/// Start confirms, A/B/X/Y are the left soft key, right soft key, `*` and
/// `#`, and holding L3 turns the pad into a numeric keypad (directions 1-4,
/// A/B/X/Y 5-8, Start 9, L 0). Unused buttons have no aliases.
fn retro_pad_key_states(
    is_pressed: impl Fn(u32) -> bool,
    analog: impl Fn(u32, u32) -> i16,
) -> Vec<(VxpKey, bool)> {
    let stick_up = analog(pad::ANALOG_INDEX_LEFT, pad::ANALOG_Y) < -ANALOG_DEADZONE
        || analog(pad::ANALOG_INDEX_RIGHT, pad::ANALOG_Y) < -ANALOG_DEADZONE;
    let stick_down = analog(pad::ANALOG_INDEX_LEFT, pad::ANALOG_Y) > ANALOG_DEADZONE
        || analog(pad::ANALOG_INDEX_RIGHT, pad::ANALOG_Y) > ANALOG_DEADZONE;
    let stick_left = analog(pad::ANALOG_INDEX_LEFT, pad::ANALOG_X) < -ANALOG_DEADZONE
        || analog(pad::ANALOG_INDEX_RIGHT, pad::ANALOG_X) < -ANALOG_DEADZONE;
    let stick_right = analog(pad::ANALOG_INDEX_LEFT, pad::ANALOG_X) > ANALOG_DEADZONE
        || analog(pad::ANALOG_INDEX_RIGHT, pad::ANALOG_X) > ANALOG_DEADZONE;

    let up = is_pressed(pad::UP) || stick_up;
    let down = is_pressed(pad::DOWN) || stick_down;
    let left = is_pressed(pad::LEFT) || stick_left;
    let right = is_pressed(pad::RIGHT) || stick_right;

    if is_pressed(pad::L3) {
        return virtual_keypad::keys()
            .map(|key| {
                let pressed = match key {
                    VxpKey::N(1) => up,
                    VxpKey::N(2) => down,
                    VxpKey::N(3) => left,
                    VxpKey::N(4) => right,
                    VxpKey::N(5) => is_pressed(pad::A),
                    VxpKey::N(6) => is_pressed(pad::B),
                    VxpKey::N(7) => is_pressed(pad::X),
                    VxpKey::N(8) => is_pressed(pad::Y),
                    VxpKey::N(9) => is_pressed(pad::START),
                    VxpKey::N(0) => is_pressed(pad::L),
                    _ => false,
                };
                (key, pressed)
            })
            .collect();
    }

    virtual_keypad::keys()
        .map(|key| {
            let pressed = match key {
                VxpKey::Up => up,
                VxpKey::Down => down,
                VxpKey::Left => left,
                VxpKey::Right => right,
                VxpKey::Ok => is_pressed(pad::START),
                VxpKey::Lsk => is_pressed(pad::A),
                VxpKey::Rsk => is_pressed(pad::B),
                VxpKey::Star => is_pressed(pad::X),
                VxpKey::Pound => is_pressed(pad::Y),
                VxpKey::N(_) => false,
            };
            (key, pressed)
        })
        .collect()
}

/// Maps polled keyboard keys onto guest key states.
///
/// Mirrors the standalone frontend's default key map: digits 0–9, X/Z for
/// the soft keys, S/A for `*`/`#`, Enter for OK, and arrow keys. Every guest
/// key has exactly one host key; Q, W and Right Shift are unused.
fn keyboard_key_states(is_pressed: impl Fn(u32) -> bool) -> Vec<(VxpKey, bool)> {
    virtual_keypad::keys()
        .map(|key| {
            let pressed = match key {
                VxpKey::N(digit) if digit <= 9 => is_pressed(retrok::KEY_0 + u32::from(digit)),
                VxpKey::Lsk => is_pressed(retrok::X),
                VxpKey::Rsk => is_pressed(retrok::Z),
                VxpKey::Star => is_pressed(retrok::S),
                VxpKey::Pound => is_pressed(retrok::A),
                VxpKey::Ok => is_pressed(retrok::RETURN),
                VxpKey::Up => is_pressed(retrok::UP),
                VxpKey::Down => is_pressed(retrok::DOWN),
                VxpKey::Left => is_pressed(retrok::LEFT),
                VxpKey::Right => is_pressed(retrok::RIGHT),
                _ => false,
            };
            (key, pressed)
        })
        .collect()
}

/// Combines RetroPad, analog sticks and keyboard as a logical OR per guest
/// key.
fn combined_key_states(
    pad: impl Fn(u32) -> bool,
    analog: impl Fn(u32, u32) -> i16,
    keyboard: impl Fn(u32) -> bool,
) -> Vec<(VxpKey, bool)> {
    let mut states = retro_pad_key_states(&pad, analog);
    for (key, pressed) in keyboard_key_states(keyboard) {
        if let Some((_, pad_pressed)) = states.iter_mut().find(|(pad_key, _)| *pad_key == key) {
            *pad_pressed |= pressed;
        }
    }
    states
}

/// Write the merged RetroPad, keyboard and keypad state into the machine.
///
/// Every key the keypad can press is written each poll, so releases
/// propagate. `Keypad::press` ignores repeats and `release` ignores missing
/// keys, so an unchanged state never produces duplicate guest events.
fn update_keys(machine: &mut VxpMachine, hold: Option<VxpKey>, pad_states: &[(VxpKey, bool)]) {
    for key in virtual_keypad::keys() {
        let pad_pressed = pad_states
            .iter()
            .any(|&(pad_key, pressed)| pad_key == key && pressed);
        if hold == Some(key) || pad_pressed {
            machine.keypad_mut().press(key);
        } else {
            machine.keypad_mut().release(key);
        }
    }
}

/// The RetroPad/pointer descriptors advertised to the frontend.
fn input_descriptors() -> [InputDescriptor; 12] {
    let descriptor = |device, id, description: &'static CStr| InputDescriptor {
        port: 0,
        device,
        index: 0,
        id,
        description: description.as_ptr(),
    };
    [
        descriptor(pad::DEVICE_JOYPAD, pad::UP, c"D-pad Up"),
        descriptor(pad::DEVICE_JOYPAD, pad::DOWN, c"D-pad Down"),
        descriptor(pad::DEVICE_JOYPAD, pad::LEFT, c"D-pad Left"),
        descriptor(pad::DEVICE_JOYPAD, pad::RIGHT, c"D-pad Right"),
        descriptor(pad::DEVICE_JOYPAD, pad::START, c"OK / Confirm"),
        descriptor(pad::DEVICE_JOYPAD, pad::A, c"Left soft key"),
        descriptor(pad::DEVICE_JOYPAD, pad::B, c"Right soft key"),
        descriptor(pad::DEVICE_JOYPAD, pad::X, c"Star (*) key"),
        descriptor(pad::DEVICE_JOYPAD, pad::Y, c"Hash (#) key"),
        descriptor(pad::DEVICE_JOYPAD, pad::L3, c"Number layer (hold)"),
        descriptor(
            pad::DEVICE_POINTER,
            pad::POINTER_PRESSED,
            c"Touch / Virtual Keypad",
        ),
        // Terminator.
        InputDescriptor {
            port: 0,
            device: 0,
            index: 0,
            id: 0,
            description: ptr::null(),
        },
    ]
}

fn register_input_descriptors(environment: Option<EnvironmentCallback>) {
    let Some(environment) = environment else {
        return;
    };
    let descriptors = input_descriptors();
    unsafe {
        environment(
            cmd::SET_INPUT_DESCRIPTORS,
            descriptors.as_ptr() as *const _ as *mut c_void,
        );
    }
}

/// Report a changed presented geometry so the frontend resizes instead of
/// stretching the previous viewport.
fn notify_display_geometry(
    environment: Option<EnvironmentCallback>,
    width: u32,
    height: u32,
    orientation: KeypadOrientation,
) {
    let Some(environment) = environment else {
        return;
    };
    let (max_width, max_height) = presented_size(true, width, height, orientation);
    let geometry = Geometry {
        base_width: width,
        base_height: height,
        max_width: max_width.max(width).max(480),
        // The keypad can be toggled at runtime, so the maximum already
        // covers the taller/wider keypad canvas.
        max_height: max_height.max(height.max(800)),
        aspect_ratio: width as f32 / height as f32,
    };
    if unsafe { environment(cmd::SET_GEOMETRY, &geometry as *const _ as *mut c_void) } {
        log::info!("frontend accepted display geometry {width}x{height}");
    } else {
        log::warn!("frontend did not accept display geometry {width}x{height}");
    }
}

/// `retro_api_version`
#[no_mangle]
extern "C" fn retro_api_version() -> u32 {
    RETRO_API_VERSION
}

/// `retro_set_environment`
#[no_mangle]
extern "C" fn retro_set_environment(cb: Option<EnvironmentCallback>) {
    let mut core = CORE.lock().unwrap();
    core.callbacks.environment = cb;
    if let Some(env) = cb {
        let perf: u32 = 1;
        unsafe {
            env(
                cmd::SET_PERFORMANCE_LEVEL,
                &perf as *const u32 as *mut c_void,
            );
        }
    }
    set_core_options(cb);
}

/// `retro_set_video_refresh`
#[no_mangle]
extern "C" fn retro_set_video_refresh(cb: Option<VideoRefreshCallback>) {
    CORE.lock().unwrap().callbacks.video_refresh = cb;
}

/// `retro_set_audio_sample`
#[no_mangle]
extern "C" fn retro_set_audio_sample(cb: Option<AudioSampleCallback>) {
    CORE.lock().unwrap().callbacks.audio_sample = cb;
}

/// `retro_set_audio_sample_batch`
#[no_mangle]
extern "C" fn retro_set_audio_sample_batch(cb: Option<AudioSampleBatchCallback>) {
    CORE.lock().unwrap().callbacks.audio_sample_batch = cb;
}

/// `retro_set_input_poll`
#[no_mangle]
extern "C" fn retro_set_input_poll(cb: Option<InputPollCallback>) {
    CORE.lock().unwrap().callbacks.input_poll = cb;
}

/// `retro_set_input_state`
#[no_mangle]
extern "C" fn retro_set_input_state(cb: Option<InputStateCallback>) {
    CORE.lock().unwrap().callbacks.input_state = cb;
}

/// `retro_init`
#[no_mangle]
extern "C" fn retro_init() {
    let mut core = CORE.lock().unwrap();
    if let Some(env) = core.callbacks.environment {
        let mut dir: *const c_char = std::ptr::null();
        unsafe {
            if env(cmd::GET_SAVE_DIRECTORY, &mut dir as *mut _ as *mut c_void) && !dir.is_null() {
                let path = CStr::from_ptr(dir);
                core.save_dir = Some(PathBuf::from(path.to_string_lossy().into_owned()));
            }
        }
    }
}

/// `retro_deinit`
#[no_mangle]
extern "C" fn retro_deinit() {
    *CORE.lock().unwrap() = Core::new();
}

/// `retro_get_system_info`
#[no_mangle]
extern "C" fn retro_get_system_info(info: *mut SystemInfo) {
    let info = unsafe { &mut *info };
    info.library_name = c"VxpEmu".as_ptr();
    info.library_version = LIBRARY_VERSION.as_ptr() as *const c_char;
    info.valid_extensions = SUPPORTED_EXTENSIONS.as_ptr();
    // The loader needs the file extension to tell `.axf` from `.vxp`.
    info.need_fullpath = true;
    info.block_extract = false;
}

/// `retro_get_system_av_info`
#[no_mangle]
extern "C" fn retro_get_system_av_info(info: *mut SystemAvInfo) {
    let core = CORE.lock().unwrap();
    let (w, h) = core
        .emulator
        .as_ref()
        .map(|m| {
            (
                u32::from(m.screen().width()),
                u32::from(m.screen().height()),
            )
        })
        .unwrap_or((240, 320));
    let info = unsafe { &mut *info };
    let orientation = host_keypad_orientation(core.callbacks.environment);
    let (width, height) = presented_size(core.options.virtual_keypad, w, h, orientation);
    let (max_width, max_height) = presented_size(true, w, h, orientation);
    info.geometry = Geometry {
        base_width: width,
        base_height: height,
        max_width: max_width.max(480).max(width),
        // The keypad can be toggled at runtime, so the maximum already
        // covers the taller/wider keypad canvas.
        max_height: max_height.max(h.max(800)),
        aspect_ratio: width as f32 / height as f32,
    };
    info.timing = SystemTiming {
        fps: f64::from(FRAME_RATE),
        // No audio samples are produced yet; a standard rate keeps the
        // frontend timing sane and is ready for the audio bridge.
        sample_rate: 44100.0,
    };
}

/// `retro_set_controller_port_device`
#[no_mangle]
extern "C" fn retro_set_controller_port_device(_port: u32, _device: u32) {
    // The joypad is always read and the pointer is polled every frame;
    // nothing to reconfigure.
}

/// `retro_reset`
#[no_mangle]
extern "C" fn retro_reset() {
    let mut core = CORE.lock().unwrap();
    let content = core.content.clone();
    let path = core.content_path.clone();
    if let Err(err) = core.load(content, path) {
        log::error!("reset failed: {err}");
    }
}

/// `retro_load_game`
///
/// # Safety
///
/// `game` must be a valid `struct retro_game_info` pointer per the ABI.
#[no_mangle]
unsafe extern "C" fn retro_load_game(game: *const c_void) -> bool {
    #[repr(C)]
    struct GameInfo {
        path: *const c_char,
        data: *const c_void,
        size: usize,
        meta: *const c_char,
    }
    let mut core = CORE.lock().unwrap();
    if game.is_null() {
        return false;
    }
    let game = unsafe { &*(game as *const GameInfo) };
    if game.path.is_null() {
        return false;
    }
    if let Some(env) = core.callbacks.environment {
        let mut format = PIXEL_FORMAT_RGB565;
        if !unsafe { env(cmd::SET_PIXEL_FORMAT, (&mut format as *mut u32).cast()) } {
            log::error!("frontend rejected RGB565");
            return false;
        }
    }
    register_input_descriptors(core.callbacks.environment);
    core.options = read_core_options(|key| get_core_option(core.callbacks.environment, key));
    core.keypad.clear();
    core.presented_size = (0, 0);
    let path = unsafe { CStr::from_ptr(game.path) };
    let path = PathBuf::from(path.to_string_lossy().into_owned());
    let data = match std::fs::read(&path) {
        Ok(data) => data,
        Err(err) => {
            log::error!("reading {}: {err}", path.display());
            return false;
        }
    };
    match core.load(data, Some(path)) {
        Ok(()) => true,
        Err(err) => {
            log::error!("loading package: {err}");
            false
        }
    }
}

#[no_mangle]
extern "C" fn retro_load_game_special(_kind: u32, _games: *const c_void, _count: usize) -> bool {
    false
}

#[no_mangle]
extern "C" fn retro_get_region() -> u32 {
    0 // RETRO_REGION_NTSC, also used for handhelds.
}

/// `retro_unload_game`
#[no_mangle]
extern "C" fn retro_unload_game() {
    let mut core = CORE.lock().unwrap();
    core.emulator = None;
    core.content.clear();
    core.content_path = None;
    core.keypad.clear();
}

/// `retro_run`
#[no_mangle]
extern "C" fn retro_run() {
    // Copy the callback pointers out first: they are plain fn pointers, and
    // borrowing them through the guard would conflict with the machine
    // borrow below.
    let (poll, input_state, video_refresh, environment) = {
        let core = CORE.lock().unwrap();
        (
            core.callbacks.input_poll,
            core.callbacks.input_state,
            core.callbacks.video_refresh,
            core.callbacks.environment,
        )
    };
    let mut guard = CORE.lock().unwrap();
    let core = &mut *guard;
    if let Some(machine) = core.emulator.as_mut() {
        if core_options_changed(environment) {
            core.options = read_core_options(|key| get_core_option(environment, key));
            core.keypad.clear();
        }
        if let Some(poll) = poll {
            unsafe { poll() };
        }

        let width = u32::from(machine.screen().width());
        let height = u32::from(machine.screen().height());
        let orientation = host_keypad_orientation(environment);
        let joypad =
            |id| input_state.is_some_and(|read| unsafe { read(0, pad::DEVICE_JOYPAD, 0, id) != 0 });
        let analog = |index, id| {
            input_state.map_or(0, |read| unsafe { read(0, pad::DEVICE_ANALOG, index, id) })
        };
        let keyboard = |id| {
            input_state.is_some_and(|read| unsafe { read(0, pad::DEVICE_KEYBOARD, 0, id) != 0 })
        };
        let pad_states = combined_key_states(joypad, analog, keyboard);
        let pointer =
            |id| input_state.map_or(0, |read| unsafe { read(0, pad::DEVICE_POINTER, 0, id) });
        let target = pointer_target(
            core.options.virtual_keypad,
            width,
            height,
            pointer(pad::POINTER_X),
            pointer(pad::POINTER_Y),
            pointer(pad::POINTER_PRESSED) != 0,
            orientation,
        );
        match target {
            PointerTarget::Pen { x, y } => {
                core.keypad.clear();
                machine.pen_to(x, y);
            }
            PointerTarget::Key(key) => {
                core.keypad.set(Some(key));
                machine.pen_lift();
            }
            PointerTarget::None => {
                core.keypad.clear();
                machine.pen_lift();
            }
        }
        update_keys(machine, core.keypad.held(), &pad_states);

        machine.run_frame();

        // Toggling the keypad or rotating the host changes the presented
        // frame size; tell the frontend so it resizes instead of stretching
        // the old viewport.
        let (presented_width, presented_height) =
            presented_size(core.options.virtual_keypad, width, height, orientation);
        if (presented_width, presented_height) != core.presented_size {
            notify_display_geometry(environment, presented_width, presented_height, orientation);
            core.presented_size = (presented_width, presented_height);
        }

        let screen = machine.screen();
        core.canvas.clear();
        if core.options.virtual_keypad {
            core.canvas
                .resize((presented_width * presented_height) as usize, 0);
            let layout = Layout::with_orientation(width, height, orientation);
            let guest_x = layout.guest_x() as usize;
            let guest_y = layout.guest_y() as usize;
            let guest = screen.pixels();
            for row in 0..height as usize {
                let src = row * width as usize;
                let dst = (row + guest_y) * presented_width as usize + guest_x;
                core.canvas[dst..dst + width as usize]
                    .copy_from_slice(&guest[src..src + width as usize]);
            }
            virtual_keypad::draw_with_orientation(
                &mut core.canvas,
                presented_width,
                presented_height,
                width,
                height,
                orientation,
                core.keypad.held(),
            );
        } else {
            core.canvas.extend_from_slice(screen.pixels());
        }
        if let Some(video) = video_refresh {
            unsafe {
                video(
                    core.canvas.as_ptr() as *const c_void,
                    presented_width,
                    presented_height,
                    presented_width as usize * 2,
                );
            }
        }
    }
}

/// `retro_serialize_size`
#[no_mangle]
extern "C" fn retro_serialize_size() -> usize {
    vxpemu_core::save_state::SERIALIZED_SIZE
}

/// `retro_serialize`
///
/// # Safety
/// `data` must be null or point to writable storage of at least `size` bytes.
#[no_mangle]
unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    let core = CORE.lock().unwrap();
    let Some(machine) = core.emulator.as_ref() else {
        return false;
    };
    if data.is_null() || size < vxpemu_core::save_state::SERIALIZED_SIZE {
        log::error!("save-state buffer too small: {size}");
        return false;
    }
    let buffer = std::slice::from_raw_parts_mut(data.cast::<u8>(), size);
    match vxpemu_core::save_state::encode_machine(machine, buffer) {
        Ok(()) => true,
        Err(err) => {
            log::error!("failed to encode save state: {err}");
            false
        }
    }
}

/// `retro_unserialize`
///
/// # Safety
/// `data` must be null or point to at least `size` readable bytes.
#[no_mangle]
unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    let mut core = CORE.lock().unwrap();
    if data.is_null() || size == 0 {
        return false;
    }
    let buffer = std::slice::from_raw_parts(data.cast::<u8>(), size);
    let expected_crc = core
        .emulator
        .as_ref()
        .map(vxpemu_core::save_state::content_crc32)
        .unwrap_or(0);
    match vxpemu_core::save_state::decode_machine(buffer, expected_crc) {
        Ok(restored) => {
            core.emulator = Some(restored);
            true
        }
        Err(err) => {
            log::error!("failed to restore save state: {err}");
            false
        }
    }
}

/// `retro_cheat_reset`
#[no_mangle]
extern "C" fn retro_cheat_reset() {}

/// `retro_cheat_set`
#[no_mangle]
extern "C" fn retro_cheat_set(_index: u32, _enabled: bool, _code: *const c_char) {}

/// `retro_get_memory_data`
#[no_mangle]
extern "C" fn retro_get_memory_data(_id: u32) -> *mut c_void {
    std::ptr::null_mut()
}

/// `retro_get_memory_size`
#[no_mangle]
extern "C" fn retro_get_memory_size(_id: u32) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD_SELECT: u32 = 2;
    const PAD_R: u32 = 11;
    const PAD_L2: u32 = 12;
    const PAD_R2: u32 = 13;
    const PAD_R3: u32 = 15;
    const KEY_Q: u32 = 113;
    const KEY_W: u32 = 119;
    const KEY_RSHIFT: u32 = 303;

    /// Build a fake option getter that answers from a key-value map.
    fn fake_get<'a>(values: &'a [(&'a CStr, &'a str)]) -> impl FnMut(&CStr) -> Option<String> + 'a {
        move |key| {
            values
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, value)| value.to_string())
        }
    }

    /// Inverse of `pointer_to_canvas`: a pointer sample that lands on `pixel`.
    fn pointer_for(pixel: i32, size: u32) -> i16 {
        let start = i64::from(pixel) * 0xFFFF - 0x7FFF;
        let steps = (start + i64::from(size) - 1).div_euclid(i64::from(size));
        (steps - 0x7FFF).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
    }

    #[test]
    fn variable_list_is_terminated_and_defaults_first() {
        let variables = core_option_variables();
        let first = &variables[0];
        assert!(!first.key.is_null());
        assert_eq!(unsafe { CStr::from_ptr(first.key) }, OPTION_VIRTUAL_KEYPAD);
        let value = unsafe { CStr::from_ptr(first.value) }.to_str().unwrap();
        let choices = value.split("; ").nth(1).unwrap();
        assert_eq!(choices.split('|').next().unwrap(), "disabled");
        assert!(variables.last().unwrap().key.is_null());
        assert!(variables.last().unwrap().value.is_null());
    }

    #[test]
    fn unset_options_fall_back_to_defaults() {
        assert_eq!(read_core_options(fake_get(&[])), CoreOptions::default());
    }

    #[test]
    fn frontend_values_override_defaults() {
        assert_eq!(
            read_core_options(fake_get(&[(OPTION_VIRTUAL_KEYPAD, "enabled")])),
            CoreOptions {
                virtual_keypad: true,
            }
        );
        assert_eq!(
            read_core_options(fake_get(&[(OPTION_VIRTUAL_KEYPAD, "disabled")])),
            CoreOptions::default()
        );
        assert_eq!(
            read_core_options(fake_get(&[(OPTION_VIRTUAL_KEYPAD, "sometimes")])),
            CoreOptions::default()
        );
    }

    #[test]
    fn presented_size_adds_the_dock_only_when_enabled() {
        assert_eq!(
            presented_size(false, 240, 320, KeypadOrientation::Auto),
            (240, 320)
        );
        let (width, height) = presented_size(true, 240, 320, KeypadOrientation::Auto);
        assert_eq!(width, 240);
        assert!(height > 320);
        assert_eq!(height, Layout::canvas_height(240, 320));
        // A landscape screen grows sideways instead of downwards.
        let (width, height) = presented_size(true, 320, 240, KeypadOrientation::Auto);
        assert!(width > 320);
        assert_eq!(height, 240);
        assert_eq!(width, Layout::canvas_width(320, 240));
    }

    #[test]
    fn pointer_maps_onto_the_presented_canvas() {
        assert_eq!(pointer_to_canvas(i16::MIN, 240), 0);
        assert_eq!(pointer_to_canvas(i16::MAX, 240), 239);
        assert_eq!(pointer_to_canvas(0, 240), 120);
    }

    #[test]
    fn pointer_on_the_guest_screen_is_pen_input() {
        let target = pointer_target(
            false,
            240,
            320,
            pointer_for(120, 240),
            pointer_for(160, 320),
            true,
            KeypadOrientation::Auto,
        );
        match target {
            PointerTarget::Pen { x, y } => {
                assert_eq!(x, 120);
                assert_eq!(y, 160);
            }
            other => panic!("expected pen input, got {other:?}"),
        }

        // Enabling the keypad keeps screen presses as pen input.
        let canvas = presented_size(true, 240, 320, KeypadOrientation::Auto).1;
        let target = pointer_target(
            true,
            240,
            320,
            pointer_for(120, 240),
            pointer_for(160, canvas),
            true,
            KeypadOrientation::Auto,
        );
        assert!(matches!(target, PointerTarget::Pen { x: 120, y: 160 }));
    }

    #[test]
    fn pointer_on_the_dock_presses_its_button() {
        let layout = Layout::new(240, 320);
        let canvas = presented_size(true, 240, 320, KeypadOrientation::Auto).1;
        for (row, row_buttons) in virtual_keypad::BUTTONS.iter().enumerate() {
            for (column, button) in row_buttons.iter().enumerate() {
                let Some(button) = button else {
                    continue;
                };
                let rect = layout.button_rect(row, column).unwrap();
                let target = pointer_target(
                    true,
                    240,
                    320,
                    pointer_for(rect.x + rect.width / 2, 240),
                    pointer_for(rect.y + rect.height / 2, canvas),
                    true,
                    KeypadOrientation::Auto,
                );
                assert_eq!(
                    target,
                    if button.decorative {
                        PointerTarget::None
                    } else {
                        PointerTarget::Key(button.key)
                    },
                    "row {row} column {column}"
                );
            }
        }
    }

    #[test]
    fn released_pointer_and_dock_gaps_are_no_ops() {
        let dock_x = pointer_for(120, 240);
        let dock_height = presented_size(true, 240, 320, KeypadOrientation::Auto).1;
        let dock_y = pointer_for(dock_height as i32 - 10, dock_height);
        assert_eq!(
            pointer_target(
                true,
                240,
                320,
                dock_x,
                dock_y,
                false,
                KeypadOrientation::Auto
            ),
            PointerTarget::None
        );

        let layout = Layout::new(240, 320);
        let canvas = presented_size(true, 240, 320, KeypadOrientation::Auto).1;
        let cell = layout.button_rect(2, 0).unwrap();
        assert_eq!(
            pointer_target(
                true,
                240,
                320,
                pointer_for(cell.x + cell.width / 2, 240),
                pointer_for(cell.y + cell.height / 2, canvas),
                true,
                KeypadOrientation::Auto,
            ),
            PointerTarget::None
        );
    }

    #[test]
    fn descriptor_list_is_terminated_and_covers_the_mapping() {
        let descriptors = input_descriptors();
        let terminator = descriptors.last().unwrap();
        assert!(terminator.description.is_null());

        let joypad: Vec<u32> = descriptors
            .iter()
            .filter(|descriptor| {
                !descriptor.description.is_null() && descriptor.device == pad::DEVICE_JOYPAD
            })
            .map(|descriptor| descriptor.id)
            .collect();
        for id in [
            pad::UP,
            pad::DOWN,
            pad::LEFT,
            pad::RIGHT,
            pad::START,
            pad::A,
            pad::B,
            pad::X,
            pad::Y,
            pad::L3,
        ] {
            assert!(joypad.contains(&id), "missing joypad descriptor {id}");
        }
        for id in [pad::L, PAD_SELECT, PAD_R, PAD_L2, PAD_R2, PAD_R3] {
            assert!(!joypad.contains(&id), "unused button {id} has a descriptor");
        }
        let mut unique = joypad.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), joypad.len(), "duplicate joypad descriptors");
        assert!(descriptors.iter().any(|descriptor| {
            descriptor.device == pad::DEVICE_POINTER && descriptor.id == pad::POINTER_PRESSED
        }));
    }

    fn keyboard_only(is_pressed: impl Fn(u32) -> bool) -> Vec<(VxpKey, bool)> {
        keyboard_key_states(is_pressed)
    }

    fn pad_states(is_pressed: impl Fn(u32) -> bool) -> Vec<(VxpKey, bool)> {
        retro_pad_key_states(is_pressed, |_, _| 0)
    }

    fn pressed_keys(states: &[(VxpKey, bool)]) -> Vec<VxpKey> {
        states
            .iter()
            .filter(|(_, pressed)| *pressed)
            .map(|(key, _)| *key)
            .collect()
    }

    #[test]
    fn keyboard_mapping_matches_the_standalone_layout() {
        for (keysym, guest) in [
            (retrok::X, VxpKey::Lsk),
            (retrok::Z, VxpKey::Rsk),
            (retrok::S, VxpKey::Star),
            (retrok::A, VxpKey::Pound),
            (retrok::RETURN, VxpKey::Ok),
            (retrok::UP, VxpKey::Up),
            (retrok::DOWN, VxpKey::Down),
            (retrok::LEFT, VxpKey::Left),
            (retrok::RIGHT, VxpKey::Right),
        ] {
            assert_eq!(
                pressed_keys(&keyboard_only(|key| key == keysym)),
                [guest],
                "keysym {keysym} should map to {guest:?}"
            );
        }
        for digit in 0..=9u8 {
            assert_eq!(
                pressed_keys(&keyboard_only(|key| key == retrok::KEY_0 + u32::from(digit))),
                [VxpKey::N(digit)]
            );
        }
        for keysym in [KEY_Q, KEY_W, KEY_RSHIFT, 42, 35] {
            assert!(
                pressed_keys(&keyboard_only(|key| key == keysym)).is_empty(),
                "keysym {keysym} should be unused"
            );
        }
    }

    #[test]
    fn keyboard_covers_every_guest_key_exactly_once() {
        let digits = (0..10u32).map(|digit| retrok::KEY_0 + digit);
        let buttons = [
            retrok::X,
            retrok::Z,
            retrok::S,
            retrok::A,
            retrok::RETURN,
            retrok::UP,
            retrok::DOWN,
            retrok::LEFT,
            retrok::RIGHT,
        ];
        let mut seen = Vec::new();
        for keysym in digits.chain(buttons) {
            let keys = pressed_keys(&keyboard_only(|key| key == keysym));
            assert_eq!(keys.len(), 1, "keysym {keysym} should map to one guest key");
            assert!(
                !seen.contains(&keys[0]),
                "{:?} has more than one keyboard entry",
                keys[0]
            );
            seen.push(keys[0]);
        }
        let all: Vec<VxpKey> = virtual_keypad::keys().collect();
        assert_eq!(seen.len(), all.len());
        for key in all {
            assert!(seen.contains(&key), "{key:?} missing from the keyboard map");
        }
    }

    #[test]
    fn retroarch_default_keyboard_bindings_agree_with_the_keyboard_table() {
        let cases: &[(u32, u32, &[VxpKey])] = &[
            (retrok::X, pad::A, &[VxpKey::Lsk]),
            (retrok::Z, pad::B, &[VxpKey::Rsk]),
            (retrok::S, pad::X, &[VxpKey::Star]),
            (retrok::A, pad::Y, &[VxpKey::Pound]),
            (KEY_Q, pad::L, &[]),
            (KEY_W, PAD_R, &[]),
            (KEY_RSHIFT, PAD_SELECT, &[]),
            (retrok::RETURN, pad::START, &[VxpKey::Ok]),
            (retrok::UP, pad::UP, &[VxpKey::Up]),
            (retrok::DOWN, pad::DOWN, &[VxpKey::Down]),
            (retrok::LEFT, pad::LEFT, &[VxpKey::Left]),
            (retrok::RIGHT, pad::RIGHT, &[VxpKey::Right]),
        ];
        for &(keysym, pad_id, expected) in cases {
            let direct = pressed_keys(&keyboard_only(|key| key == keysym));
            assert_eq!(
                direct.as_slice(),
                expected,
                "direct keyboard keysym {keysym}"
            );
            let via_pad = pressed_keys(&pad_states(|id| id == pad_id));
            assert_eq!(
                via_pad.as_slice(),
                expected,
                "RetroPad button {pad_id} for default keysym {keysym}"
            );
            let combined = pressed_keys(&combined_key_states(
                |id| id == pad_id,
                |_, _| 0,
                |key| key == keysym,
            ));
            assert_eq!(
                combined.as_slice(),
                expected,
                "combined input for default keysym {keysym}"
            );
        }
    }

    #[test]
    fn joypad_uses_unified_retropad_layout() {
        for (id, guest) in [
            (pad::UP, VxpKey::Up),
            (pad::DOWN, VxpKey::Down),
            (pad::LEFT, VxpKey::Left),
            (pad::RIGHT, VxpKey::Right),
            (pad::START, VxpKey::Ok),
            (pad::A, VxpKey::Lsk),
            (pad::B, VxpKey::Rsk),
            (pad::X, VxpKey::Star),
            (pad::Y, VxpKey::Pound),
        ] {
            assert_eq!(
                pressed_keys(&pad_states(|pressed_id| pressed_id == id)),
                [guest],
                "button {id} should map to {guest:?}"
            );
        }
        for id in [pad::L, PAD_SELECT, PAD_R, PAD_L2, PAD_R2, PAD_R3] {
            assert!(
                pressed_keys(&pad_states(|pressed_id| pressed_id == id)).is_empty(),
                "button {id} must be unused"
            );
        }
    }

    #[test]
    fn joypad_analog_sticks_move_and_use_libretro_y_axis() {
        let states = retro_pad_key_states(
            |_| false,
            |index, id| {
                if index == pad::ANALOG_INDEX_LEFT && id == pad::ANALOG_Y {
                    -0x5000
                } else if index == pad::ANALOG_INDEX_RIGHT && id == pad::ANALOG_X {
                    0x5000
                } else {
                    0
                }
            },
        );
        assert_eq!(pressed_keys(&states), [VxpKey::Up, VxpKey::Right]);
    }

    #[test]
    fn joypad_number_layer_maps_digits_and_suppresses_normal_keys() {
        let layer = |id: u32| id == pad::L3;
        for (id, digit) in [
            (pad::UP, 1),
            (pad::DOWN, 2),
            (pad::LEFT, 3),
            (pad::RIGHT, 4),
            (pad::A, 5),
            (pad::B, 6),
            (pad::X, 7),
            (pad::Y, 8),
            (pad::START, 9),
            (pad::L, 0),
        ] {
            assert_eq!(
                pressed_keys(&pad_states(
                    |pressed_id| layer(pressed_id) || pressed_id == id
                )),
                [VxpKey::N(digit)],
                "L3 + button {id} should map to digit {digit}"
            );
        }
        assert!(pressed_keys(&pad_states(layer)).is_empty());
        assert_eq!(
            pressed_keys(&pad_states(|id| layer(id) || id == pad::X)),
            [VxpKey::N(7)]
        );
    }

    #[test]
    fn joypad_covers_every_guest_key_exactly_once() {
        let singles = [
            pad::UP,
            pad::DOWN,
            pad::LEFT,
            pad::RIGHT,
            pad::START,
            pad::A,
            pad::B,
            pad::X,
            pad::Y,
        ];
        let chords = [
            pad::UP,
            pad::DOWN,
            pad::LEFT,
            pad::RIGHT,
            pad::A,
            pad::B,
            pad::X,
            pad::Y,
            pad::START,
            pad::L,
        ];
        let mut reached = Vec::new();
        for id in singles {
            let keys = pressed_keys(&pad_states(|pressed_id| pressed_id == id));
            assert_eq!(keys.len(), 1, "button {id} should map to one guest key");
            assert!(
                !reached.contains(&keys[0]),
                "{:?} has more than one pad entry",
                keys[0]
            );
            reached.push(keys[0]);
        }
        for id in chords {
            let keys = pressed_keys(&pad_states(|pressed_id| {
                pressed_id == pad::L3 || pressed_id == id
            }));
            assert_eq!(
                keys.len(),
                1,
                "L3 + button {id} should map to one guest key"
            );
            assert!(
                !reached.contains(&keys[0]),
                "{:?} has more than one pad entry",
                keys[0]
            );
            reached.push(keys[0]);
        }
        let all: Vec<VxpKey> = virtual_keypad::keys().collect();
        assert_eq!(reached.len(), all.len());
        for key in all {
            assert!(
                reached.contains(&key),
                "{key:?} not reachable from RetroPad"
            );
        }
    }
}
