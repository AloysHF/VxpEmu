//! VxpEmu standalone desktop frontend.
//!
//! Loads a `.vxp`/`.axf` application package and displays the emulated
//! feature-phone screen in a minifb window. Headless modes (`--info`,
//! `--headless`, `--exec-steps`, `--screenshot`) drive deterministic package
//! inspection and capture for the compatibility corpus.

use anyhow::{bail, Context, Result};
use clap::Parser;
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use std::collections::HashSet;
use std::path::PathBuf;

use vxpemu_core::display::ScreenSize;
use vxpemu_core::virtual_keypad::{self, KeypadHold, Layout};

mod gamepad;
mod input;
mod launcher;
use input::{KeyboardMapper, RemapSpec};
use vxpemu_core::{read_package_info, VxpKey, VxpMachine, FRAME_RATE};

/// VxpEmu — Vogins VRE / MediaTek MRE (.vxp) feature-phone application emulator.
#[derive(Debug, Parser)]
#[command(name = "vxpemu", version, about)]
struct Args {
    /// Path to the `.vxp` (or `.axf`) application package to run.
    package_path: PathBuf,

    /// Print package metadata and exit without running.
    #[arg(long)]
    info: bool,

    /// Positive integer scale factor for the interactive window.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..))]
    scale: u32,

    /// Draw an on-screen phone keypad below the guest screen. Click or drag
    /// on it to press keys; the guest screen keeps its touch/pen input.
    #[arg(long)]
    virtual_keypad: bool,

    /// Emulated panel size as `WIDTHxHEIGHT`. Defaults to the size named by
    /// the package path, then to 240x320.
    #[arg(long, value_name = "WxH")]
    screen: Option<String>,

    /// Run without opening a window; print frame statistics and exit.
    #[arg(long)]
    headless: bool,

    /// Number of frames to run in --headless mode.
    #[arg(long, default_value_t = 60)]
    frames: u32,

    /// Load the machine, run this many frames headlessly, print CPU state.
    #[arg(long, value_name = "FRAMES")]
    exec_steps: Option<u64>,

    /// Print one line per executed instruction (with --exec-steps).
    #[arg(long)]
    trace: bool,

    /// Headless run length in frames, then write the presented frame as PNG.
    #[arg(long, value_name = "FRAMES")]
    screenshot_frames: Option<u32>,

    /// Save a PNG of the presented frame and exit (implies headless).
    #[arg(short = 'S', long, value_name = "FILE")]
    screenshot: Option<PathBuf>,

    /// Directory where guest-created files persist across runs. Without
    /// it the machine runs on a purely in-memory file system.
    #[arg(long, value_name = "DIR")]
    persist_dir: Option<PathBuf>,

    /// Scripted key presses as `frame:key` pairs, e.g. `30:lsk,65:ok`.
    #[arg(long, value_name = "SCHEDULE", value_delimiter = ',')]
    press: Vec<String>,

    /// Scripted screen taps as `frame:x:y` triples, e.g. `20:120:160`.
    #[arg(long, value_name = "SCHEDULE", value_delimiter = ',')]
    tap: Vec<String>,

    /// Remap a guest key in GUEST_KEY:KEY format.
    #[arg(long = "remap", value_name = "GUEST_KEY:KEY")]
    remappings: Vec<RemapSpec>,
}

fn parse_key(name: &str) -> Option<VxpKey> {
    let key = match name {
        "up" => VxpKey::Up,
        "down" => VxpKey::Down,
        "left" => VxpKey::Left,
        "right" => VxpKey::Right,
        "ok" => VxpKey::Ok,
        "lsk" => VxpKey::Lsk,
        "rsk" => VxpKey::Rsk,
        "star" => VxpKey::Star,
        "pound" => VxpKey::Pound,
        other => other.parse::<u8>().ok().map(VxpKey::N)?,
    };
    Some(key)
}

/// Parse `frame:key` pairs into an ordered schedule.
fn parse_press_schedule(specs: &[String]) -> Result<Vec<(u32, VxpKey)>> {
    let mut schedule = Vec::new();
    for spec in specs {
        let (frame, key) = spec
            .split_once(':')
            .with_context(|| format!("invalid --press entry {spec:?}: expected frame:key"))?;
        let frame: u32 = frame.parse().context("invalid frame number in --press")?;
        let key = parse_key(key)
            .with_context(|| format!("unknown key {key:?} in --press (valid: up down left right ok lsk rsk 0-9 star pound)"))?;
        schedule.push((frame, key));
    }
    schedule.sort_by_key(|(frame, _)| *frame);
    Ok(schedule)
}

/// Parse `frame:x:y` triples into an ordered tap schedule.
fn parse_tap_schedule(specs: &[String]) -> Result<Vec<(u32, i32, i32)>> {
    let mut schedule = Vec::new();
    for spec in specs {
        let parts: Vec<&str> = spec.split(':').collect();
        let (frame, x, y) = match parts.as_slice() {
            [frame, x, y] => (*frame, *x, *y),
            _ => bail!("invalid --tap entry {spec:?}: expected frame:x:y"),
        };
        let frame: u32 = frame.parse().context("invalid frame number in --tap")?;
        let x: i32 = x.parse().context("invalid x coordinate in --tap")?;
        let y: i32 = y.parse().context("invalid y coordinate in --tap")?;
        schedule.push((frame, x, y));
    }
    schedule.sort_by_key(|(frame, ..)| *frame);
    Ok(schedule)
}

/// Nonzero-pixel and distinct-color counts used by the corpus capture gate.
fn frame_statistics(screen: &vxpemu_core::Screen) -> (usize, usize) {
    let mut nonzero = 0usize;
    let mut colors = HashSet::new();
    for px in screen.pixels() {
        if *px != 0 {
            nonzero += 1;
        }
        colors.insert(*px);
    }
    (nonzero, colors.len())
}

/// Expand an RGB565 pixel to the 0RGB u32 layout minifb expects.
fn rgb565_to_0rgb(pixel: u16) -> u32 {
    let r = ((pixel >> 11) & 0x1F) as u32;
    let g = ((pixel >> 5) & 0x3F) as u32;
    let b = (pixel & 0x1F) as u32;
    0xFF00_0000 | ((r << 3) | (r >> 2)) << 16 | ((g << 2) | (g >> 4)) << 8 | ((b << 3) | (b >> 2))
}

/// Presented canvas size: guest size, or the guest plus the keypad dock
/// (portrait) / side rails (landscape).
fn canvas_size(guest_width: u32, guest_height: u32, keypad: bool) -> (u32, u32) {
    if !keypad {
        return (guest_width, guest_height);
    }
    if guest_width > guest_height {
        (
            Layout::canvas_width(guest_width, guest_height),
            guest_height,
        )
    } else {
        (
            guest_width,
            Layout::canvas_height(guest_width, guest_height),
        )
    }
}

/// Compose the presented canvas: guest pixels at the layout's guest origin,
/// with the keypad area (dock below or side rails) painted around it when
/// enabled. Returns the canvas width and height.
fn compose_frame(
    canvas: &mut Vec<u16>,
    machine: &VxpMachine,
    keypad: bool,
    held: Option<VxpKey>,
) -> (usize, usize) {
    let (width, height) = (
        usize::from(machine.screen().width()),
        usize::from(machine.screen().height()),
    );
    let (canvas_width, canvas_height) = canvas_size(width as u32, height as u32, keypad);
    let (canvas_width, canvas_height) = (canvas_width as usize, canvas_height as usize);
    canvas.clear();
    canvas.resize(canvas_width * canvas_height, 0);
    let layout = Layout::new(width as u32, height as u32);
    let (guest_x, guest_y) = if keypad {
        (layout.guest_x() as usize, layout.guest_y() as usize)
    } else {
        (0, 0)
    };
    let guest = machine.screen().pixels();
    for row in 0..height {
        let src = row * width;
        let dst = (row + guest_y) * canvas_width + guest_x;
        canvas[dst..dst + width].copy_from_slice(&guest[src..src + width]);
    }
    if keypad {
        virtual_keypad::draw(
            canvas,
            canvas_width as u32,
            canvas_height as u32,
            width as u32,
            height as u32,
            held,
        );
    }
    (canvas_width, canvas_height)
}

/// Present the guest screen in an interactive window until Escape or close.
fn run_window(
    machine: &mut VxpMachine,
    scale: u32,
    keypad: bool,
    remappings: &[RemapSpec],
) -> Result<()> {
    let (width, height) = (
        usize::from(machine.screen().width()),
        usize::from(machine.screen().height()),
    );
    let (canvas_width, canvas_height) = canvas_size(width as u32, height as u32, keypad);
    let (canvas_width, canvas_height) = (canvas_width as usize, canvas_height as usize);
    let layout = Layout::new(width as u32, height as u32);
    let scale_i32 = scale as i32;
    let title = machine
        .package()
        .app_name
        .clone()
        .unwrap_or_else(|| "VxpEmu".to_owned());
    let mut window = Window::new(
        &format!("VxpEmu — {title}"),
        canvas_width * scale as usize,
        canvas_height * scale as usize,
        WindowOptions::default(),
    )
    .context("failed to open window")?;
    window.set_target_fps(FRAME_RATE as usize);

    let mut canvas = vec![0u16; canvas_width * canvas_height];
    let mut buffer = vec![0u32; canvas_width * canvas_height];
    let mut hold = KeypadHold::new();
    let mut halt_logged = false;
    let keyboard = KeyboardMapper::new(remappings);
    let mut gamepad = gamepad::GamepadMapper::new();

    while window.is_open() {
        if window.is_key_down(Key::Escape) {
            break;
        }
        let mut pressed = keyboard.pressed_keys(|key| window.is_key_down(key));
        for key in gamepad.pressed_keys() {
            if !pressed.contains(&key) {
                pressed.push(key);
            }
        }

        // The emulated panel is a touch screen: a mouse button held over the
        // window is a finger on the glass, and dragging is a pen move. With
        // the keypad on, a press in the keypad area (dock below or side rails)
        // lands on a key instead.
        let point = window
            .get_mouse_pos(MouseMode::Discard)
            .map(|(x, y)| (x as i32 / scale_i32, y as i32 / scale_i32));
        match (keypad, window.get_mouse_down(MouseButton::Left), point) {
            (true, true, Some(point)) if layout.in_keypad_area(point.0, point.1) => {
                hold.set(layout.button_at(point.0, point.1).map(|button| button.key));
                machine.pen_lift();
            }
            (true, true, Some(point)) => {
                hold.clear();
                machine.pen_to(point.0 - layout.guest_x(), point.1 - layout.guest_y());
            }
            (true, _, _) => {
                hold.clear();
                machine.pen_lift();
            }
            (false, true, Some(point)) => machine.pen_to(point.0, point.1),
            (false, _, _) => machine.pen_lift(),
        }
        if let Some(key) = hold.held() {
            if !pressed.contains(&key) {
                pressed.push(key);
            }
        }
        for key in virtual_keypad::keys() {
            if pressed.contains(&key) {
                machine.keypad_mut().press(key);
            } else {
                machine.keypad_mut().release(key);
            }
        }

        machine.run_frame();
        if machine.halt().is_some() && !halt_logged {
            log::warn!("guest halted; press Escape to close the window");
            halt_logged = true;
        }

        compose_frame(&mut canvas, machine, keypad, hold.held());
        for (output, &pixel) in buffer.iter_mut().zip(&canvas) {
            *output = rgb565_to_0rgb(pixel);
        }
        window
            .update_with_buffer(&buffer, canvas_width, canvas_height)
            .context("failed to present frame")?;
    }
    Ok(())
}

fn main() -> Result<()> {
    // Bare executable (for example a Windows double-click) opens the shared
    // launcher instead of printing a CLI error into a console that vanishes.
    // Any argument keeps the existing command-line behaviour unchanged.
    if std::env::args_os().len() == 1 {
        return launcher::run();
    }
    run_cli()
}

fn run_cli() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = Args::parse();

    let data = std::fs::read(&args.package_path)
        .with_context(|| format!("reading package {}", args.package_path.display()))?;
    let extension = args
        .package_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_owned);
    let info = read_package_info(&data, extension.as_deref())
        .with_context(|| format!("parsing package {}", args.package_path.display()))?;

    if args.info {
        println!("kind:      {:?}", info.kind);
        println!("payload:   {} bytes", info.payload.len());
        println!("app name:  {:?}", info.app_name);
        println!("dimension: {:?}", info.width.zip(info.height));
        if let Some(tags) = info.tags.as_ref() {
            println!("tag block: offset {} ({} records)", tags.offset, tags.len());
            if let Some(ram) = tags.ram_kb() {
                println!("ram:       {} KiB", ram);
            }
        } else {
            println!("tag block: none");
        }
        let (res_base, res_size) = info.resources.region();
        println!(
            "resources: {} entries at {:#x} (+{} bytes)",
            info.resources.len(),
            res_base,
            res_size
        );
        for entry in info.resources.entries() {
            println!(
                "  {:<32} {:#010x} {:>8}",
                entry.name, entry.offset, entry.size
            );
        }
        return Ok(());
    }

    let screen_size = match args.screen.as_deref().map(ScreenSize::parse) {
        Some(Some(size)) => size,
        Some(None) => anyhow::bail!(
            "--screen expects WIDTHxHEIGHT, e.g. 240x400 (got {:?})",
            args.screen.as_deref().unwrap_or_default()
        ),
        None => ScreenSize::resolve(Some(&args.package_path)),
    };
    let mut machine = VxpMachine::with_screen(info, screen_size)?;
    if let Some(dir) = args.persist_dir.clone() {
        machine.set_persist_dir(dir);
    }
    let schedule = parse_press_schedule(&args.press)?;
    machine.set_press_schedule(schedule);
    let taps = parse_tap_schedule(&args.tap)?;
    machine.set_tap_schedule(taps);

    if let Some(frames_total) = args.exec_steps {
        println!("boot:      entry {:#010x}", machine.boot_info.entry);
        println!(
            "layout:    data {:#010x} heap {:#010x} stack-top {:#010x} ram {} KiB",
            machine.boot_info.data_base,
            machine.boot_info.heap_base,
            machine.boot_info.stack_top,
            machine.boot_info.ram_size / 1024
        );
        for _ in 0..frames_total {
            machine.run_frame();
            if args.trace {
                let cpu = machine.cpu();
                println!(
                    "frame {} pc={:#010x} r0={:#010x} r1={:#010x} sp={:#010x} instr={}",
                    machine.frames(),
                    cpu.pc(),
                    cpu.regs[0],
                    cpu.regs[1],
                    cpu.regs[13],
                    cpu.instructions
                );
            }
            if machine.halt().is_some() {
                break;
            }
        }
        let cpu = machine.cpu();
        println!(
            "ran:       {} frames, {} instructions, pc {:#010x}",
            machine.frames(),
            cpu.instructions,
            cpu.pc()
        );
        if let Some(halt) = machine.halt() {
            println!("halt:      {halt:?}");
        } else {
            println!("halt:      none (budget exhausted)");
        }
        return Ok(());
    }

    if let (Some(frames_total), Some(out)) = (args.screenshot_frames, args.screenshot) {
        for _ in 0..frames_total {
            machine.run_frame();
        }
        let (nonzero, colors) = frame_statistics(machine.screen());
        println!("frame nonzero={} colors={}", nonzero, colors);
        let mut canvas = Vec::new();
        let (width, height) = compose_frame(&mut canvas, &machine, args.virtual_keypad, None);
        let png = encode_png(&canvas, width, height)?;
        std::fs::write(&out, png)
            .with_context(|| format!("writing screenshot {}", out.display()))?;
        println!("wrote {}", out.display());
        if let Some(halt) = machine.halt() {
            println!("halt: {halt:?}");
        }
        return Ok(());
    }

    if args.headless {
        for _ in 0..args.frames {
            machine.run_frame();
        }
        let (nonzero, colors) = frame_statistics(machine.screen());
        println!(
            "ran: {} frames, {} instructions, frame nonzero={} colors={}",
            machine.frames(),
            machine.cpu().instructions,
            nonzero,
            colors
        );
        if let Some(halt) = machine.halt() {
            println!("halt: {halt:?}");
        }
        return Ok(());
    }

    run_window(
        &mut machine,
        args.scale,
        args.virtual_keypad,
        &args.remappings,
    )
}

/// Encode RGB565 pixels as an RGB8 PNG.
fn encode_png(pixels: &[u16], width: usize, height: usize) -> Result<Vec<u8>> {
    use image::{ExtendedColorType, ImageEncoder};

    let mut rgb = Vec::with_capacity(width * height * 3);
    for &px in pixels {
        let r = ((px >> 11) & 0x1F) as u8;
        let g = ((px >> 5) & 0x3F) as u8;
        let b = (px & 0x1F) as u8;
        rgb.extend_from_slice(&[
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
        ]);
    }
    let mut buf = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut buf);
    encoder.write_image(&rgb, width as u32, height as u32, ExtendedColorType::Rgb8)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_and_headless_flags() {
        let args = Args::try_parse_from(["vxpemu", "app.vxp"]).unwrap();
        assert_eq!(args.package_path, PathBuf::from("app.vxp"));
        assert_eq!(args.scale, 2);
        assert_eq!(args.frames, 60);
        assert!(!args.headless);
        assert!(!args.info);
        assert!(!args.virtual_keypad);

        let args =
            Args::try_parse_from(["vxpemu", "app.vxp", "--headless", "--virtual-keypad"]).unwrap();
        assert!(args.virtual_keypad);

        let args = Args::try_parse_from([
            "vxpemu",
            "app.vxp",
            "--headless",
            "--frames",
            "12",
            "--scale",
            "3",
        ])
        .unwrap();
        assert!(args.headless);
        assert_eq!(args.frames, 12);
        assert_eq!(args.scale, 3);
    }

    #[test]
    fn rejects_zero_scale() {
        assert!(Args::try_parse_from(["vxpemu", "app.vxp", "--scale", "0"]).is_err());
    }

    #[test]
    fn key_map_covers_every_feature_phone_key_once() {
        let mapper = KeyboardMapper::new(&[]);
        let mut guests = mapper.pressed_keys(|_| true);
        let mut expected: Vec<VxpKey> = virtual_keypad::keys().collect();
        assert_eq!(guests.len(), expected.len());
        guests.sort();
        expected.sort();
        assert_eq!(guests, expected);

        let mut unique = guests.clone();
        unique.dedup();
        assert_eq!(unique.len(), 19);
    }

    #[test]
    fn parses_key_remappings() {
        let args = Args::try_parse_from([
            "vxpemu",
            "app.vxp",
            "--remap",
            "enter:space",
            "--remap",
            "up:w",
        ])
        .unwrap();

        assert_eq!(args.remappings.len(), 2);
        assert_eq!(args.remappings[0].to_string(), "enter:space");
    }

    #[test]
    fn rejects_invalid_key_remappings() {
        assert!(Args::try_parse_from(["vxpemu", "app.vxp", "--remap", "enter:escape"]).is_err());
    }

    #[test]
    fn rgb565_expands_to_opaque_0rgb() {
        assert_eq!(rgb565_to_0rgb(0x0000), 0xFF00_0000);
        assert_eq!(
            rgb565_to_0rgb(0xFFFF),
            0xFF00_0000 | (255 << 16) | (255 << 8) | 255
        );
        assert_eq!(rgb565_to_0rgb(0xF800), 0xFF00_0000 | (255 << 16));
    }
}
