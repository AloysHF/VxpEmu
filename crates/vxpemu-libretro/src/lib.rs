//! Libretro core for the VxpEmu VRE/MRE emulator.
//!
//! Presents the RGB565 phone screen. RetroPad buttons drive the guest
//! keypad; touchscreen/pointer mapping lands with the interactive
//! interpreter work.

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
use std::sync::Mutex;

use vxpemu_core::emulator::FRAME_RATE;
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
    pub const GET_SAVE_DIRECTORY: u32 = 31;
}

const PIXEL_FORMAT_RGB565: u32 = 2;

/// RetroPad device ids used for the keypad map.
mod pad {
    pub const B: u32 = 0;
    pub const Y: u32 = 1;
    pub const SELECT: u32 = 2;
    pub const START: u32 = 3;
    pub const UP: u32 = 4;
    pub const DOWN: u32 = 5;
    pub const LEFT: u32 = 6;
    pub const RIGHT: u32 = 7;
    pub const A: u32 = 8;
    pub const X: u32 = 9;
    pub const DEVICE_JOYPAD: u32 = 1;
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
    info.geometry = Geometry {
        base_width: w,
        base_height: h,
        max_width: w.max(480),
        max_height: h.max(800),
        aspect_ratio: w as f32 / h as f32,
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
    // Only the joypad is read; nothing to reconfigure.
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
            let held = |id| unsafe { input_state(0, pad::DEVICE_JOYPAD, 0, id) != 0 };
            for (key, pressed) in [
                (VxpKey::Up, held(pad::UP)),
                (VxpKey::Down, held(pad::DOWN)),
                (VxpKey::Left, held(pad::LEFT)),
                (VxpKey::Right, held(pad::RIGHT)),
                (VxpKey::Ok, held(pad::A) || held(pad::B)),
                (VxpKey::Rsk, held(pad::X)),
                (VxpKey::Lsk, held(pad::Y)),
                (VxpKey::N(5), held(pad::START)),
                (VxpKey::Star, held(pad::SELECT)),
            ] {
                if pressed {
                    machine.keypad_mut().press(key);
                } else {
                    machine.keypad_mut().release(key);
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
