//! VxpEmu standalone desktop frontend.
//!
//! Loads a `.vxp`/`.axf` application package and runs the emulated feature
//! phone. Headless mode (`--info`, `--screenshot`) drives deterministic
//! package inspection and screenshot capture for the compatibility corpus;
//! the minifb window lands with the framebuffer-producing interpreter.

use anyhow::{Context, Result};
use clap::Parser;
use std::path::PathBuf;

use vxpemu_core::{read_package_info, VxpKey, VxpMachine};

/// VxpEmu — Vogins VRE / MediaTek MRE (.vxp) feature-phone application emulator.
#[derive(Debug, Parser)]
#[command(name = "vxpemu", version, about)]
struct Args {
    /// Path to the `.vxp` (or `.axf`) application package to run.
    package_path: PathBuf,

    /// Print package metadata and exit without running.
    #[arg(long)]
    info: bool,

    /// Load the machine, run this many frames headlessly, print CPU state.
    #[arg(long, value_name = "FRAMES")]
    exec_steps: Option<u64>,

    /// Print one line per executed instruction (with --exec-steps).
    #[arg(long)]
    trace: bool,

    /// Headless run length in frames, then write the presented frame as PNG.
    #[arg(long, value_name = "FRAMES")]
    screenshot_frames: Option<u32>,

    /// Output path for the PNG captured by `--screenshot-frames`.
    #[arg(long, value_name = "FILE")]
    screenshot: Option<PathBuf>,

    /// Directory where guest-created files persist across runs. Without
    /// it the machine runs on a purely in-memory file system.
    #[arg(long, value_name = "DIR")]
    persist_dir: Option<PathBuf>,

    /// Scripted key presses as `frame:key` pairs, e.g. `30:lsk,65:ok`.
    #[arg(long, value_name = "SCHEDULE", value_delimiter = ',')]
    press: Vec<String>,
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

fn main() -> Result<()> {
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
        return Ok(());
    }

    let mut machine = VxpMachine::new(info)?;
    if let Some(dir) = args.persist_dir.clone() {
        machine.set_persist_dir(dir);
    }
    let schedule = parse_press_schedule(&args.press)?;
    machine.set_press_schedule(schedule);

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
            let before = machine.cpu().instructions;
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
            let _ = before;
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

    if let (Some(frames_total), out) = (args.screenshot_frames, args.screenshot) {
        for _ in 0..frames_total {
            machine.run_frame();
        }
        let screen = machine.screen();
        // Corpus gates (scripts/batch-screenshots.ps1) parse this line to
        // distinguish a rendered frame from a blank or single-color one.
        let mut nonzero = 0usize;
        let mut colors = std::collections::HashSet::new();
        for px in screen.pixels() {
            if *px != 0 {
                nonzero += 1;
            }
            colors.insert(*px);
        }
        println!("frame nonzero={} colors={}", nonzero, colors.len());
        let png = encode_png(screen)?;
        if let Some(path) = out {
            std::fs::write(&path, png)
                .with_context(|| format!("writing screenshot {}", path.display()))?;
            println!("wrote {}", path.display());
        }
        return Ok(());
    }

    anyhow::bail!(
        "nothing to do: pass --info for package inspection or --screenshot-frames/--screenshot \
         for a headless run (the interactive window arrives with the interpreter)"
    );
}

/// Encode the screen as an RGB8 PNG (expand RGB565 on the way out).
fn encode_png(screen: &vxpemu_core::Screen) -> Result<Vec<u8>> {
    use image::{ExtendedColorType, ImageEncoder};

    let (w, h) = (usize::from(screen.width()), usize::from(screen.height()));
    let mut rgb = Vec::with_capacity(w * h * 3);
    for px in screen.pixels() {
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
    encoder.write_image(&rgb, w as u32, h as u32, ExtendedColorType::Rgb8)?;
    Ok(buf)
}
