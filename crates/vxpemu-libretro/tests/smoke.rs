//! Exercise the libretro C ABI with a synthetic ARM guest.

// Link the core while resolving its entry points by their C symbol names.
extern crate vxpemu as _;

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

#[repr(C)]
#[derive(Default)]
struct SystemInfo {
    library_name: *const c_char,
    library_version: *const c_char,
    valid_extensions: *const c_char,
    need_fullpath: bool,
    block_extract: bool,
}

#[repr(C)]
#[derive(Default)]
struct Geometry {
    width: u32,
    height: u32,
    max_width: u32,
    max_height: u32,
    aspect_ratio: f32,
}

#[repr(C)]
#[derive(Default)]
struct SystemAvInfo {
    geometry: Geometry,
    fps: f64,
    sample_rate: f64,
}

#[repr(C)]
struct GameInfo {
    path: *const c_char,
    data: *const c_void,
    size: usize,
    meta: *const c_char,
}

extern "C" {
    fn retro_api_version() -> u32;
    fn retro_get_region() -> u32;
    fn retro_get_system_info(info: *mut SystemInfo);
    fn retro_get_system_av_info(info: *mut SystemAvInfo);
    fn retro_set_environment(callback: unsafe extern "C" fn(u32, *mut c_void) -> bool);
    fn retro_set_video_refresh(callback: unsafe extern "C" fn(*const c_void, u32, u32, usize));
    fn retro_set_input_state(callback: extern "C" fn(u32, u32, u32, u32) -> i16);
    fn retro_init();
    fn retro_deinit();
    fn retro_load_game(game: *const GameInfo) -> bool;
    fn retro_load_game_special(kind: u32, games: *const GameInfo, count: usize) -> bool;
    fn retro_run();
    fn retro_unload_game();
}

const NO_BUTTON: u32 = u32::MAX;
const RED: u16 = 0xF800;

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    width: u32,
    height: u32,
    pitch: usize,
    first_pixel: Option<u16>,
}

static BUTTON: AtomicU32 = AtomicU32::new(NO_BUTTON);
static FORMATS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static FRAMES: Mutex<Vec<Frame>> = Mutex::new(Vec::new());
static KEYPAD_ENABLED: AtomicBool = AtomicBool::new(false);
/// Pointer sample as (x, y, pressed), in libretro's -0x7fff..0x7fff range.
static POINTER: Mutex<Option<(i16, i16, bool)>> = Mutex::new(None);
static GEOMETRIES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

#[repr(C)]
struct Variable {
    key: *const c_char,
    value: *const c_char,
}

#[repr(C)]
struct ReportedGeometry {
    base_width: u32,
    base_height: u32,
    _max_width: u32,
    _max_height: u32,
    _aspect_ratio: f32,
}

unsafe extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
    match command {
        10 => {
            if data.is_null() {
                return false;
            }
            let format = unsafe { *data.cast::<u32>() };
            FORMATS.lock().unwrap().push(format);
            format == 2 // RETRO_PIXEL_FORMAT_RGB565
        }
        15 => {
            // RETRO_ENVIRONMENT_GET_VARIABLE: answer the keypad option only.
            if data.is_null() {
                return false;
            }
            let variable = unsafe { &mut *data.cast::<Variable>() };
            if variable.key.is_null() {
                return false;
            }
            let key = unsafe { CStr::from_ptr(variable.key) };
            if key == c"vxpemu_virtual_keypad" && KEYPAD_ENABLED.load(Ordering::Relaxed) {
                variable.value = c"enabled".as_ptr();
                true
            } else {
                false
            }
        }
        37 => {
            // RETRO_ENVIRONMENT_SET_GEOMETRY.
            if !data.is_null() {
                let geometry = unsafe { &*data.cast::<ReportedGeometry>() };
                GEOMETRIES
                    .lock()
                    .unwrap()
                    .push((geometry.base_width, geometry.base_height));
            }
            true
        }
        11 | 16 => true,
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    let first_pixel = (!data.is_null() && width > 0 && height > 0 && pitch >= 2)
        .then(|| unsafe { data.cast::<u16>().read_unaligned() });
    FRAMES.lock().unwrap().push(Frame {
        width,
        height,
        pitch,
        first_pixel,
    });
}

extern "C" fn input(port: u32, device: u32, index: u32, id: u32) -> i16 {
    if (port, device, index) == (0, 6, 0) {
        let pointer = POINTER.lock().unwrap();
        return match (pointer.as_ref(), id) {
            (Some((x, _, _)), 0) => *x,
            (Some((_, y, _)), 1) => *y,
            (Some((_, _, down)), 2) => i16::from(*down),
            _ => 0,
        };
    }
    i16::from((port, device, index, id) == (0, 1, 0, BUTTON.load(Ordering::Relaxed)))
}

/// Inverse of the core's pointer mapping: a sample landing on `pixel`.
fn pointer_for(pixel: i32, size: u32) -> i16 {
    let start = i64::from(pixel) * 0xFFFF - 0x7FFF;
    let steps = (start + i64::from(size) - 1).div_euclid(i64::from(size));
    (steps - 0x7FFF).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

/// Build an ELF32 guest that paints one red pixel when OK is pressed.
fn keyboard_guest() -> Vec<u8> {
    let arm: [u32; 24] = [
        0xE92D_4010, // push {r4, lr}
        0xE1A0_4000, // mov r4, r0 (symbol resolver)
        0xE28F_0050, // adr r0, register_keyboard
        0xE12F_FF34, // blx r4
        0xE1A0_2000, // mov r2, r0
        0xE28F_001C, // adr r0, keyboard_callback
        0xE12F_FF32, // blx r2
        0xE28F_0055, // adr r0, get_buffer
        0xE12F_FF34, // blx r4
        0xE1A0_2000, // mov r2, r0
        0xE3A0_0000, // mov r0, #0
        0xE12F_FF32, // blx r2
        0xE58F_0020, // str r0, canvas
        0xE8BD_8010, // pop {r4, pc}
        0xE350_0002, // keyboard_callback: cmp r0, #KEY_DOWN
        0x112F_FF1E, // bxne lr
        0xE371_0005, // cmn r1, #5 (OK is -5)
        0x112F_FF1E, // bxne lr
        0xE59F_2008, // ldr r2, canvas
        0xE59F_0008, // ldr r0, red
        0xE1C2_00B0, // strh r0, [r2]
        0xE12F_FF1E, // bx lr
        0,           // canvas
        u32::from(RED),
    ];
    let mut payload: Vec<u8> = arm.into_iter().flat_map(u32::to_le_bytes).collect();
    payload.extend_from_slice(b"vm_reg_keyboard_callback\0vm_graphic_get_buffer\0");

    let mut elf = b"\x7fELF\x01\x01\x01".to_vec();
    elf.resize(16, 0);
    for field in [2u16, 40] {
        // ET_EXEC, EM_ARM
        elf.extend_from_slice(&field.to_le_bytes());
    }
    for field in [1u32, 0, 52, 0, 0] {
        // Version, entry, phoff, shoff, flags
        elf.extend_from_slice(&field.to_le_bytes());
    }
    for field in [52u16, 32, 1, 0, 0, 0] {
        // Header size and table metadata
        elf.extend_from_slice(&field.to_le_bytes());
    }
    let size = payload.len() as u32;
    for field in [1u32, 84, 0, 0, size, size, 7, 4] {
        // PT_LOAD
        elf.extend_from_slice(&field.to_le_bytes());
    }
    elf.extend(payload);
    elf
}

#[test]
fn libretro_loads_packages_and_presents_retropad_input() {
    let package = keyboard_guest();

    // The declarations above match the libretro ABI. All arguments and
    // callback pointers stay valid for the duration of their calls.
    unsafe {
        assert_eq!(retro_api_version(), 1);
        assert_eq!(retro_get_region(), 0);
        assert!(!retro_load_game_special(0, ptr::null(), 0));

        let mut info = SystemInfo::default();
        retro_get_system_info(&mut info);
        assert!(!info.library_name.is_null() && !info.valid_extensions.is_null());
        assert_eq!(CStr::from_ptr(info.library_name), c"VxpEmu");
        assert_eq!(CStr::from_ptr(info.valid_extensions), c"vxp|axf");
        assert!(info.need_fullpath);

        retro_set_environment(environment);
        retro_set_video_refresh(video);
        retro_set_input_state(input);
        retro_init();
        for (extension, button, profile, width, height) in
            [("axf", 8, "", 240, 320), ("vxp", 0, "-480x800", 480, 800)]
        {
            let path = std::env::temp_dir().join(format!(
                "vxpemu-libretro-{}{profile}.{extension}",
                std::process::id()
            ));
            let c_path = CString::new(path.to_str().unwrap()).unwrap();
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            let result = file.write_all(&package);
            drop(file);
            let game = GameInfo {
                path: c_path.as_ptr(),
                data: ptr::null(),
                size: 0,
                meta: ptr::null(),
            };
            let loaded = result.is_ok() && retro_load_game(&game);
            fs::remove_file(path).unwrap();
            result.unwrap();
            assert!(loaded, "load .{extension} package");

            let mut av = SystemAvInfo::default();
            retro_get_system_av_info(&mut av);
            assert_eq!((av.geometry.width, av.geometry.height), (width, height));
            assert_eq!(av.geometry.aspect_ratio, width as f32 / height as f32);
            assert_eq!((av.fps, av.sample_rate), (30.0, 44_100.0));

            BUTTON.store(NO_BUTTON, Ordering::Relaxed);
            retro_run();
            BUTTON.store(button, Ordering::Relaxed);
            retro_run();
            retro_run();
            retro_unload_game();

            let frames = std::mem::take(&mut *FRAMES.lock().unwrap());
            assert_eq!(
                frames,
                [0, 0, RED].map(|pixel| Frame {
                    width,
                    height,
                    pitch: width as usize * 2,
                    first_pixel: Some(pixel),
                }),
                "RGB565 output for .{extension} with RetroPad button {button}",
            );
        }

        // Virtual keypad phase: the option grows the presented frame by the
        // dock, and a pointer press on the OK chip drives the guest OK key.
        let layout = vxpemu_core::virtual_keypad::Layout::new(240, 320);
        let canvas_height = vxpemu_core::virtual_keypad::Layout::canvas_height(240, 320);
        KEYPAD_ENABLED.store(true, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("vxpemu-libretro-keypad-{}.vxp", std::process::id()));
        let c_path = CString::new(path.to_str().unwrap()).unwrap();
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let result = file.write_all(&package);
        drop(file);
        let game = GameInfo {
            path: c_path.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        let loaded = result.is_ok() && retro_load_game(&game);
        fs::remove_file(path).unwrap();
        result.unwrap();
        assert!(loaded, "load package with the keypad option enabled");

        let mut av = SystemAvInfo::default();
        retro_get_system_av_info(&mut av);
        assert_eq!(
            (av.geometry.width, av.geometry.height),
            (240, canvas_height)
        );
        assert!(av.geometry.max_height >= canvas_height);

        FRAMES.lock().unwrap().clear();
        GEOMETRIES.lock().unwrap().clear();
        BUTTON.store(NO_BUTTON, Ordering::Relaxed);
        retro_run();
        assert_eq!(
            *GEOMETRIES.lock().unwrap(),
            [(240, canvas_height)],
            "keypad dock geometry must be reported",
        );

        let ok = layout.button_rect(1, 1).unwrap();
        *POINTER.lock().unwrap() = Some((
            pointer_for(ok.x + ok.width / 2, 240),
            pointer_for(ok.y + ok.height / 2, canvas_height),
            true,
        ));
        retro_run();
        retro_run();
        *POINTER.lock().unwrap() = None;
        retro_run();
        retro_unload_game();
        KEYPAD_ENABLED.store(false, Ordering::Relaxed);

        let frames = std::mem::take(&mut *FRAMES.lock().unwrap());
        assert!(
            frames
                .iter()
                .all(|frame| (frame.width, frame.height, frame.pitch)
                    == (240, canvas_height, 240 * 2)),
            "keypad frames must include the dock: {frames:?}",
        );
        assert!(
            frames.iter().any(|frame| frame.first_pixel == Some(RED)),
            "a pointer press on the OK chip must reach the guest: {frames:?}",
        );
        retro_deinit();
    }
    assert_eq!(*FORMATS.lock().unwrap(), [2, 2, 2]);
}
