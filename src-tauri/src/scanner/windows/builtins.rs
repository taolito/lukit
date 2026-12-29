use std::path::PathBuf;

use crate::scanner::ScannedApp;

pub(super) fn builtin_windows_system_apps() -> Vec<ScannedApp> {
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

    let mut list = vec![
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
            &["Command Prompt", "CMD"],
        ),
        mk(
            "powershell",
            "Windows PowerShell",
            "powershell.exe",
            &[],
            &format!(r"{sys32}\WindowsPowerShell\v1.0\powershell.exe"),
            "Windows PowerShell 终端",
            &["PowerShell", "ps"],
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
            "cleanmgr",
            "磁盘清理",
            "cleanmgr.exe",
            &[],
            &format!(r"{sys32}\cleanmgr.exe"),
            "清理系统临时文件与释放磁盘空间",
            &["Disk Cleanup", "cleanmgr", "清理磁盘"],
        ),
        mk(
            "eventvwr",
            "事件查看器",
            "eventvwr.msc",
            &[],
            &format!(r"{sys32}\miguiresource.dll,0"),
            "查看 Windows 系统与应用日志",
            &["Event Viewer", "eventvwr"],
        ),
        mk(
            "taskschd",
            "任务计划程序",
            "taskschd.msc",
            &[],
            &format!(r"{sys32}\miguiresource.dll,1"),
            "管理 Windows 定时任务与触发器",
            &["Task Scheduler", "taskschd"],
        ),
        mk(
            "dfrgui",
            "碎片整理和优化驱动器",
            "dfrgui.exe",
            &[],
            &format!(r"{sys32}\dfrgui.exe"),
            "优化磁盘驱动器与整理碎片",
            &["Defragment and Optimize Drives", "dfrgui", "磁盘碎片整理"],
        ),
        mk(
            "resmon",
            "资源监视器",
            "resmon.exe",
            &[],
            &format!(r"{sys32}\wdc.dll,0"),
            "实时监控 CPU、内存、磁盘与网络资源",
            &["Resource Monitor", "resmon"],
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
    ];

    // 兜底检测 Windows Terminal App Execution Alias（即使 PowerShell 受限也能搜到“终端”）
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let wt_path = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WindowsApps")
            .join("wt.exe");
        if wt_path.exists() {
            list.push(mk(
                "windows-terminal",
                "终端",
                &wt_path.to_string_lossy(),
                &[],
                &wt_path.to_string_lossy(),
                "Windows 终端",
                &["Windows Terminal", "terminal", "wt"],
            ));
        }
    }

    list
}
