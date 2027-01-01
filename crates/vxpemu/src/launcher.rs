//! GUI launcher used when `vxpemu` is started without command-line arguments.
//!
//! Any argument (including `--help`, `--version`, a package path, or a
//! headless flag) keeps the existing CLI path untouched. Only the bare
//! executable opens the shared [`emu_shell`] window, which collects the VXP
//! package and spawns this same executable with explicit CLI arguments.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::CommandFactory;
use emu_shell::{ArgCategory, ArgSpec, FirmwareState, LaunchRequest, LauncherSpec, SystemDirMode};

/// Open the launcher window.
pub fn run() -> anyhow::Result<()> {
    emu_shell::run(launcher_spec()).map_err(anyhow::Error::msg)
}

fn launcher_spec() -> LauncherSpec {
    LauncherSpec {
        app_id: "vxpemu",
        window_title: "VxpEmu 启动器".to_string(),
        heading: "VxpEmu 启动器".to_string(),
        intro: "选择 VXP 应用 (.vxp) 后启动。命令行用法保持不变：vxpemu --help。".to_string(),
        models: Vec::new(),
        default_model: None,
        system_dir_mode: SystemDirMode::Hidden,
        default_system_dir: PathBuf::new(),
        system_dir_label: "系统目录".to_string(),
        firmware_hint: String::new(),
        game_label: "VXP 应用 (.vxp)".to_string(),
        game_extensions: vec!["vxp".to_string(), "axf".to_string()],
        allow_launch_without_game: false,
        game_accepts_directory: false,
        args: cli_arg_specs(),
        firmware_check: firmware_state,
        build_args,
    }
}

struct ArgMeta {
    help: &'static str,
    value_hint: Option<&'static str>,
    category: ArgCategory,
}

fn arg_meta(long: &str) -> Option<ArgMeta> {
    let (help, value_hint, category) = match long {
        "info" => ("打印包元数据后退出，不运行应用", None, ArgCategory::Batch),
        "scale" => (
            "交互窗口的整数缩放倍数（≥ 1）",
            Some("倍数"),
            ArgCategory::Interactive,
        ),
        "virtual-keypad" => (
            "在客户机画面下方绘制可点击的屏幕键盘",
            None,
            ArgCategory::Interactive,
        ),
        "screen" => (
            "模拟面板尺寸（WIDTHxHEIGHT），默认取包路径提示，否则 240x320",
            Some("WxH"),
            ArgCategory::Interactive,
        ),
        "headless" => ("无窗口运行，打印帧统计后退出", None, ArgCategory::Batch),
        "frames" => ("无界面模式运行的帧数", Some("帧数"), ArgCategory::Batch),
        "exec-steps" => (
            "无界面加载并运行指定帧数后打印 CPU 状态",
            Some("帧数"),
            ArgCategory::Batch,
        ),
        "trace" => (
            "配合 --exec-steps 逐条打印已执行指令",
            None,
            ArgCategory::Batch,
        ),
        "screenshot-frames" => (
            "截图前无界面运行的帧数（配合 --screenshot）",
            Some("帧数"),
            ArgCategory::Batch,
        ),
        "screenshot" => (
            "保存呈现画面的 PNG 并退出（隐含无界面）",
            Some("文件"),
            ArgCategory::Batch,
        ),
        "persist-dir" => (
            "客户机创建文件的持久化目录（未设置时仅使用内存文件系统）",
            Some("目录"),
            ArgCategory::Interactive,
        ),
        "press" => (
            "脚本化按键（frame:key，如 30:lsk,65:ok，可重复）",
            Some("按键计划"),
            ArgCategory::Batch,
        ),
        "tap" => (
            "脚本化屏幕点击（frame:x:y，如 20:120:160，可重复）",
            Some("点击计划"),
            ArgCategory::Batch,
        ),
        "remap" => (
            "将客户机按键重映射为宿主按键（GUEST_KEY:KEY，可重复）",
            Some("GUEST_KEY:KEY"),
            ArgCategory::Interactive,
        ),
        _ => return None,
    };
    Some(ArgMeta {
        help,
        value_hint,
        category,
    })
}

/// Build the launcher's option list from the real CLI definition so the
/// picker, autocomplete and validation never drift from `vxpemu --help`.
fn cli_arg_specs() -> Vec<ArgSpec> {
    let command = crate::Args::command();
    let mut specs = Vec::new();
    for arg in command.get_arguments() {
        let id = arg.get_id().as_str();
        if arg.is_positional() || arg.is_hide_set() || matches!(id, "help" | "version") {
            continue;
        }
        let Some(long) = arg.get_long() else {
            continue;
        };
        let meta = arg_meta(long);
        let takes_value = arg.get_action().takes_values();
        let category = meta
            .as_ref()
            .map(|meta| meta.category)
            .unwrap_or(ArgCategory::Interactive);
        let value_name = if takes_value {
            Some(
                meta.as_ref()
                    .and_then(|meta| meta.value_hint)
                    .map(str::to_string)
                    .or_else(|| {
                        arg.get_value_names()
                            .and_then(|names| names.first())
                            .map(|name| name.to_string())
                    })
                    .unwrap_or_else(|| id.to_ascii_uppercase()),
            )
        } else {
            None
        };
        let choices = arg
            .get_possible_values()
            .into_iter()
            .filter(|value| !value.is_hide_set())
            .map(|value| value.get_name().to_string())
            .collect();
        let default = arg
            .get_default_values()
            .first()
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty());
        let help = meta
            .as_ref()
            .map(|meta| meta.help.to_string())
            .or_else(|| arg.get_help().map(|help| help.to_string()))
            .unwrap_or_default();
        let multiple = matches!(
            arg.get_action(),
            clap::ArgAction::Append | clap::ArgAction::Count
        );
        specs.push(ArgSpec {
            long: long.to_string(),
            short: arg.get_short(),
            takes_value,
            value_name,
            choices,
            default,
            multiple,
            help,
            category,
        });
    }
    specs
}

fn firmware_state(_model_id: &str, _system_dir: &Path) -> FirmwareState {
    FirmwareState::NotRequired
}

fn build_args(request: &LaunchRequest) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(game) = &request.game_file {
        args.push(game.as_os_str().to_os_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_args_maps_request_to_existing_cli() {
        let request = LaunchRequest {
            model: None,
            system_dir: PathBuf::new(),
            game_file: Some(PathBuf::from("D:/apps/demo.vxp")),
            firmware_only: false,
        };
        assert_eq!(
            build_args(&request),
            vec![OsString::from("D:/apps/demo.vxp")]
        );
    }

    #[test]
    fn build_args_without_game_is_empty() {
        let request = LaunchRequest {
            model: None,
            system_dir: PathBuf::new(),
            game_file: None,
            firmware_only: false,
        };
        assert!(build_args(&request).is_empty());
    }

    #[test]
    fn firmware_is_not_required() {
        assert_eq!(
            firmware_state("", Path::new("missing-system")),
            FirmwareState::NotRequired
        );
    }

    #[test]
    fn launcher_spec_hides_system_dir_and_has_no_models() {
        let spec = launcher_spec();
        assert_eq!(spec.system_dir_mode, SystemDirMode::Hidden);
        assert!(spec.models.is_empty());
        assert!(spec.default_model.is_none());
        assert!(!spec.allow_launch_without_game);
        assert!(!spec.game_accepts_directory);
        assert_eq!(
            spec.game_extensions,
            vec!["vxp".to_string(), "axf".to_string()]
        );
    }

    #[test]
    fn arg_specs_cover_every_cli_option() {
        let specs = cli_arg_specs();
        let mut cli_longs: Vec<String> = crate::Args::command()
            .get_arguments()
            .filter(|arg| !arg.is_positional() && !arg.is_hide_set())
            .filter_map(|arg| arg.get_long().map(str::to_string))
            .filter(|long| long != "help" && long != "version")
            .collect();
        cli_longs.sort();
        let mut spec_longs: Vec<String> = specs.iter().map(|spec| spec.long.clone()).collect();
        spec_longs.sort();
        assert_eq!(spec_longs, cli_longs);

        let info = specs
            .iter()
            .find(|spec| spec.long == "info")
            .expect("--info missing");
        assert_eq!(info.category, ArgCategory::Batch);

        let scale = specs
            .iter()
            .find(|spec| spec.long == "scale")
            .expect("--scale missing");
        assert!(scale.takes_value);
        assert_eq!(scale.default.as_deref(), Some("2"));
        assert_eq!(scale.category, ArgCategory::Interactive);
        assert!(scale.help.contains("缩放"), "{}", scale.help);

        let screenshot = specs
            .iter()
            .find(|spec| spec.long == "screenshot")
            .expect("--screenshot missing");
        assert_eq!(screenshot.short, Some('S'));
        assert_eq!(screenshot.category, ArgCategory::Batch);

        let press = specs
            .iter()
            .find(|spec| spec.long == "press")
            .expect("--press missing");
        assert!(press.multiple);
        assert_eq!(press.category, ArgCategory::Batch);

        let tap = specs
            .iter()
            .find(|spec| spec.long == "tap")
            .expect("--tap missing");
        assert!(tap.multiple);
        assert_eq!(tap.category, ArgCategory::Batch);

        let remap = specs
            .iter()
            .find(|spec| spec.long == "remap")
            .expect("--remap missing");
        assert!(remap.multiple);
        assert_eq!(remap.category, ArgCategory::Interactive);
        assert_eq!(remap.value_name.as_deref(), Some("GUEST_KEY:KEY"));

        let persist = specs
            .iter()
            .find(|spec| spec.long == "persist-dir")
            .expect("--persist-dir missing");
        assert_eq!(persist.category, ArgCategory::Interactive);
        assert_eq!(persist.value_name.as_deref(), Some("目录"));
    }
}
