use std::collections::HashSet;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::ScannedApp;

/// 扫描 Windows 开始菜单、桌面快捷方式 (.lnk) 以及常用系统内置应用
/// 直接以 .lnk 或系统命令路径作为启动目标交由 Windows Shell 执行
pub fn scan_apps() -> Vec<ScannedApp> {
    let mut roots: Vec<PathBuf> = Vec::new();

    // 1. 系统级开始菜单（支持 ProgramData / ALLUSERSPROFILE 与默认 C:\ProgramData 兜底）
    let program_data = std::env::var("ProgramData")
        .or_else(|_| std::env::var("ALLUSERSPROFILE"))
        .unwrap_or_else(|_| r"C:\ProgramData".to_string());
    roots.push(
        PathBuf::from(&program_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs"),
    );

    // 2. 当前用户开始菜单
    if let Ok(app_data) = std::env::var("APPDATA") {
        roots.push(
            PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    } else if let Some(data_dir) = dirs::data_dir() {
        roots.push(
            data_dir
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    // 3. 当前用户桌面与公共桌面
    if let Some(desktop) = dirs::desktop_dir() {
        roots.push(desktop);
    }
    roots.push(PathBuf::from(r"C:\Users\Public\Desktop"));

    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    // 先注入 Windows 常用系统应用与控制面板工具，确保“设置”、“控制面板”等可直接搜到
    for sys_app in builtin_windows_system_apps() {
        if seen_ids.insert(sys_app.id.clone()) {
            apps.push(sys_app);
        }
    }

    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root).max_depth(5).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !is_lnk {
                continue;
            }
            if let Some(app) = build_app_from_shortcut(path) {
                if seen_ids.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
    }

    apps
}

fn builtin_windows_system_apps() -> Vec<ScannedApp> {
    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let sys32 = format!(r"{win_dir}\System32");

    let mk = |id: &str,
              name: &str,
              exec: &str,
              args: &[&str],
              icon: &str,
              desc: &str,
              aliases: &[&str]|
     -> ScannedApp {
        ScannedApp {
            id: format!("app:sys:{id}"),
            name: name.to_string(),
            exec: exec.to_string(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            working_dir: None,
            icon_path: Some(icon.to_string()),
            description: desc.to_string(),
            aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
        }
    };

    vec![
        mk(
            "settings",
            "设置",
            "ms-settings:",
            &[],
            &format!(r"{sys32}\shell32.dll,21"),
            "Windows 系统设置",
            &["Settings", "Windows 设置", "系统设置", "ms-settings"],
        ),
        mk(
            "control-panel",
            "控制面板",
            "control.exe",
            &[],
            &format!(r"{sys32}\control.exe"),
            "Windows 控制面板",
            &["Control Panel", "control"],
        ),
        mk(
            "task-manager",
            "任务管理器",
            "taskmgr.exe",
            &[],
            &format!(r"{sys32}\Taskmgr.exe"),
            "查看与管理系统进程和性能",
            &["Task Manager", "taskmgr"],
        ),
        mk(
            "calculator",
            "计算器",
            "calc.exe",
            &[],
            &format!(r"{sys32}\calc.exe"),
            "Windows 系统计算器",
            &["Calculator", "calc"],
        ),
        mk(
            "notepad",
            "记事本",
            "notepad.exe",
            &[],
            &format!(r"{sys32}\notepad.exe"),
            "Windows 记事本",
            &["Notepad", "notepad"],
        ),
        mk(
            "explorer",
            "文件资源管理器",
            "explorer.exe",
            &[],
            &format!(r"{win_dir}\explorer.exe"),
            "浏览本机文件与文件夹",
            &["File Explorer", "资源管理器", "explorer"],
        ),
        mk(
            "cmd",
            "命令提示符",
            "cmd.exe",
            &[],
            &format!(r"{sys32}\cmd.exe"),
            "Windows 命令行终端",
            &["Command Prompt", "CMD", "终端"],
        ),
        mk(
            "powershell",
            "Windows PowerShell",
            "powershell.exe",
            &[],
            &format!(r"{sys32}\WindowsPowerShell\v1.0\powershell.exe"),
            "Windows PowerShell 终端",
            &["PowerShell", "ps", "终端"],
        ),
        mk(
            "mspaint",
            "画图",
            "mspaint.exe",
            &[],
            &format!(r"{sys32}\mspaint.exe"),
            "Windows 画图工具",
            &["Paint", "mspaint"],
        ),
        mk(
            "snipping-tool",
            "截图工具",
            "ms-screenclip:",
            &[],
            &format!(r"{sys32}\SnippingTool.exe"),
            "屏幕截图与批注",
            &["Snipping Tool", "截图", "screenshot"],
        ),
        mk(
            "regedit",
            "注册表编辑器",
            "regedit.exe",
            &[],
            &format!(r"{win_dir}\regedit.exe"),
            "Windows 注册表编辑器",
            &["Registry Editor", "regedit"],
        ),
        mk(
            "devmgmt",
            "设备管理器",
            "devmgmt.msc",
            &[],
            &format!(r"{sys32}\devmgr.dll,4"),
            "管理硬件设备与驱动程序",
            &["Device Manager", "devmgmt"],
        ),
        mk(
            "services",
            "服务",
            "services.msc",
            &[],
            &format!(r"{sys32}\filemgmt.dll,0"),
            "管理 Windows 系统后台服务",
            &["Services", "系统服务", "services"],
        ),
        mk(
            "diskmgmt",
            "磁盘管理",
            "diskmgmt.msc",
            &[],
            &format!(r"{sys32}\dmdskres.dll,0"),
            "管理磁盘分区与卷",
            &["Disk Management", "diskmgmt"],
        ),
        mk(
            "mstsc",
            "远程桌面连接",
            "mstsc.exe",
            &[],
            &format!(r"{sys32}\mstsc.exe"),
            "远程桌面协议 (RDP) 客户端",
            &["Remote Desktop", "远程桌面", "mstsc", "rdp"],
        ),
        mk(
            "msinfo32",
            "系统信息",
            "msinfo32.exe",
            &[],
            &format!(r"{sys32}\msinfo32.exe"),
            "查看硬件与操作系统详细信息",
            &["System Information", "msinfo32"],
        ),
        mk(
            "env-vars",
            "环境变量",
            "rundll32.exe",
            &["sysdm.cpl,EditEnvironmentVariables"],
            &format!(r"{sys32}\sysdm.cpl,0"),
            "编辑系统与用户环境变量",
            &["Environment Variables", "env", "path"],
        ),
        mk(
            "appwiz",
            "程序和功能",
            "appwiz.cpl",
            &[],
            &format!(r"{sys32}\appwiz.cpl,0"),
            "卸载或更改已安装的程序",
            &["Programs and Features", "卸载程序", "appwiz"],
        ),
        mk(
            "ncpa",
            "网络连接",
            "ncpa.cpl",
            &[],
            &format!(r"{sys32}\ncpa.cpl,0"),
            "查看与配置网络适配器",
            &["Network Connections", "网络适配器", "ncpa"],
        ),
    ]
}

fn build_app_from_shortcut(path: &Path) -> Option<ScannedApp> {
    let name = path.file_stem()?.to_string_lossy().trim().to_string();
    if name.is_empty() {
        return None;
    }

    let lower = name.to_lowercase();
    if lower.contains("uninstall")
        || lower.contains("卸载")
        || lower.contains("readme")
        || lower.contains("help")
    {
        return None;
    }

    let parent_name = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Windows 应用".to_string());

    let mut aliases = Vec::new();
    if !parent_name.eq_ignore_ascii_case("Programs")
        && !parent_name.eq_ignore_ascii_case("Desktop")
        && !parent_name.eq_ignore_ascii_case(&name)
    {
        aliases.push(parent_name.clone());
    }

    Some(ScannedApp {
        id: format!("app:{lower}"),
        name,
        exec: path.to_string_lossy().to_string(),
        args: Vec::new(),
        working_dir: None,
        icon_path: None,
        description: parent_name,
        aliases,
    })
}
