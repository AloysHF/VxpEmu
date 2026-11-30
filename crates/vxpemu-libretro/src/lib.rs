//! Libretro core for the VxpEmu VRE/MRE emulator.
//!
//! Presents the RGB565 phone screen. RetroPad buttons drive the guest
//! keypad; touchscreen/pointer mapping lands with the interactive
//! interpreter work.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Mutex;

use vxpemu_core::emulator::FRAME_RATE;
use vxpemu_core::{VxpKey, VxpMachine};

/// Libretro API version this core implements.
pub const RETRO_API_VERSION: u32 = 1;

/// Accepted content extensions, mirroring the info file.
pub const SUPPORTED_EXTENSIONS: &str = "vxp|axf";

type EnvironmentCallback = unsafe extern "C" fn(cmd: u32, data: *mut c_void) -> bool;
type VideoRefreshCallback =
    unsafe extern "C" fn(data: *const c_void, width: u32, height: u32, pitch: usize);
type AudioSampleCallback = unsafe extern "C" fn(left: i16, right: i16);
type AudioSampleBatchCallback = unsafe extern "C" fn(data: *const i16, frames: usize) -> usize;
type InputPollCallback = unsafe extern "C" fn();
type InputStateCallback =
    unsafe extern "C" fn(port: usize, device: usize, index: usize, id: usize) -> i16;

/// libretro environment command subset used by this core.
///
/// Declared as the full ABI surface the core addresses; entries referenced
/// only by later work stay listed here for completeness.
#[allow(dead_code)]
mod cmd {
    pub const SET_PERFORMANCE_LEVEL: u32 = 3;
    pub const GET_SYSTEM_DIRECTORY: u32 = 9;
    pub const GET_SAVE_DIRECTORY: u32 = 31;
    pub const SET_SUPPORT_ACHIEVEMENTS: u32 = 66;
}

/// libretro pixel format values.
#[allow(dead_code)]
mod pixfmt {
    pub const RGB565: u32 = 1;
}

/// RetroPad device ids used for the keypad map.
#[allow(dead_code)]
mod pad {
    pub const B: usize = 0;
    pub const Y: usize = 1;
    pub const SELECT: usize = 2;
    pub const START: usize = 3;
    pub const UP: usize = 4;
    pub const DOWN: usize = 5;
    pub const LEFT: usize = 6;
    pub const RIGHT: usize = 7;
    pub const A: usize = 8;
    pub const X: usize = 9;
    pub const L: usize = 10;
    pub const R: usize = 11;
    pub const DEVICE_JOYPAD: usize = 1;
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
    aspect_ratio: f64,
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
}

impl Core {
    const fn new() -> Self {
        Self {
            callbacks: Callbacks::empty(),
            emulator: None,
            content: Vec::new(),
            content_path: None,
            save_dir: None,
        }
    }

    fn load(&mut self, data: &[u8]) -> Result<(), vxpemu_core::VxpError> {
        let extension = self
            .content_path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str());
        let info = vxpemu_core::read_package_info(data, extension)?;
        self.emulator = Some(VxpMachine::new(info)?);
        self.content = data.to_vec();
        Ok(())
    }

    fn pad_to_key(id: usize) -> Option<VxpKey> {
        match id {
            pad::UP => Some(VxpKey::Up),
            pad::DOWN => Some(VxpKey::Down),
            pad::LEFT => Some(VxpKey::Left),
            pad::RIGHT => Some(VxpKey::Right),
            pad::A | pad::B => Some(VxpKey::Ok),
            pad::Y => Some(VxpKey::Lsk),
            pad::X => Some(VxpKey::Rsk),
            pad::START => Some(VxpKey::N(5)),
            pad::SELECT => Some(VxpKey::Star),
            _ => None,
        }
    }
}

static CORE: Mutex<Core> = Mutex::new(Core::new());

const LIBRARY_NAME: &str = "VxpEmu\0";
const LIBRARY_VERSION: &str = "0.1.0\0";

/// `retro_get_api_version`
#[no_mangle]
extern "C" fn retro_get_api_version() -> u32 {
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
            env(
                cmd::SET_SUPPORT_ACHIEVEMENTS,
                &false as *const bool as *mut c_void,
            );
        }
    }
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
    info.library_name = LIBRARY_NAME.as_ptr() as *const c_char;
    info.library_version = LIBRARY_VERSION.as_ptr() as *const c_char;
    info.valid_extensions = SUPPORTED_EXTENSIONS.as_ptr() as *const c_char;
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
    info.geometry = Geometry {
        base_width: w,
        base_height: h,
        max_width: 480,
        max_height: 800,
        aspect_ratio: f64::from(w) / f64::from(h),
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
extern "C" fn retro_set_controller_port_device(_port: usize, _device: usize) {
    // Only the joypad is read; nothing to reconfigure.
}

/// `retro_reset`
#[no_mangle]
extern "C" fn retro_reset() {
    let mut core = CORE.lock().unwrap();
    let content = core.content.clone();
    if let Err(err) = core.load(&content) {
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
    let path = unsafe { CStr::from_ptr(game.path) };
    let path = PathBuf::from(path.to_string_lossy().into_owned());
    let data = match std::fs::read(&path) {
        Ok(data) => data,
        Err(err) => {
            log::error!("reading {}: {err}", path.display());
            return false;
        }
    };
    core.content_path = Some(path);
    let result = core.load(&data);
    // Guest save files persist under the frontend save directory; apply
    // after the machine exists so the VFS picks the files up before the
    // first frame runs.
    let save_dir = core.save_dir.clone();
    if result.is_ok() {
        if let (Some(machine), Some(dir)) = (core.emulator.as_mut(), save_dir) {
            machine.set_persist_dir(dir);
        }
    }
    match result {
        Ok(()) => true,
        Err(err) => {
            log::error!("loading package: {err}");
            false
        }
    }
}

/// `retro_unload_game`
#[no_mangle]
extern "C" fn retro_unload_game() {
    let mut core = CORE.lock().unwrap();
    core.emulator = None;
    core.content.clear();
    core.content_path = None;
}

/// `retro_run`
#[no_mangle]
extern "C" fn retro_run() {
    // Copy the callback pointers out first: they are plain fn pointers, and
    // borrowing them through the guard would conflict with the machine
    // borrow below.
    let (poll, input_state, video_refresh) = {
        let core = CORE.lock().unwrap();
        (
            core.callbacks.input_poll,
            core.callbacks.input_state,
            core.callbacks.video_refresh,
        )
    };
    let mut core = CORE.lock().unwrap();
    if let Some(machine) = core.emulator.as_mut() {
        if let Some(poll) = poll {
            unsafe { poll() };
        }
        if let Some(input_state) = input_state {
            for id in [
                pad::UP,
                pad::DOWN,
                pad::LEFT,
                pad::RIGHT,
                pad::A,
                pad::B,
                pad::X,
                pad::Y,
                pad::START,
                pad::SELECT,
            ] {
                let pressed = unsafe { input_state(0, pad::DEVICE_JOYPAD, 0, id) };
                if let Some(key) = Core::pad_to_key(id) {
                    if pressed != 0 {
                        machine.keypad_mut().press(key);
                    } else {
                        machine.keypad_mut().release(key);
                    }
                }
            }
        }
        machine.run_frame();
        let screen = machine.screen();
        if let Some(video) = video_refresh {
            unsafe {
                video(
                    screen.pixels().as_ptr() as *const c_void,
                    u32::from(screen.width()),
                    u32::from(screen.height()),
                    usize::from(screen.width()) * 2,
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
extern "C" fn retro_cheat_set(_index: usize, _enabled: bool, _code: *const c_char) {}

/// `retro_get_memory_data`
#[no_mangle]
extern "C" fn retro_get_memory_data(_id: usize) -> *mut c_void {
    std::ptr::null_mut()
}

/// `retro_get_memory_size`
#[no_mangle]
extern "C" fn retro_get_memory_size(_id: usize) -> usize {
    0
}

/// Keep a CString alive pattern check in one place: lib names are static.
#[allow(dead_code)]
fn _static_cstring(s: &'static str) -> CString {
    CString::new(s.trim_end_matches('\0')).unwrap()
}
