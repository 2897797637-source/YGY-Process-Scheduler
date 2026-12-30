# YGY Process Scheduler 2.10.0 — Rust 原生版

> **English:** A native Windows process scheduler, system tweaks, power plan and interrupt diagnostics tool written in Rust (Win32 API + egui). One EXE, no Python, no WebView2, no browser, no external runtime. 2.0.6 added system-tray residency (close to tray, single instance, tray menu), a bilingual Simplified Chinese / English UI (follows the Windows display language by default), and improved Game Boost game detection. 2.10.0 makes scheduling always-on (saved rules stay enabled until deleted; no start/pause/apply-now controls, no tray scheduling toggle, no per-rule enable checkbox), shows live CPU load and memory in the tray menu with a quick power-plan switch submenu, translates legacy Chinese activity-log entries in the English UI, aligns the process table columns, marks installed/active embedded power plans, keeps Game Boost active while the game runs in the background, lists all system tweaks in the main page scroll instead of a small inner box, and hides scrollbars on panels whose content fits. 2.0.7 removes the Overview page (Processes is now the first page), fixes the rule editor overflowing off-screen (the rule target now sits in its own fixed-width box), restyles the capsule scrollbar (track blends into the background, thumb spans only the content), keeps detected and manually listed games active while they run in the background (switching to the YGY window no longer ends the game session), restores all session changes when the window is closed with tray disabled, and adds motion polish: glass cards with soft shadows, springy switches, animated nav pills, page fade-in, rolling diagnostics numbers, hover-reactive scrollbar thumbs and a slow ambient backdrop. MIT licensed — see [LICENSE](LICENSE).

单进程、原生 EXE 的 Windows 进程调度 / 系统微调 / 电源 / 中断诊断工具，使用 Rust 2021 + Win32 API + egui 0.28（glow 渲染）。
没有 Python、没有 WebView2、没有浏览器、没有托盘宿主 + 子进程；C 运行库静态链接（`+crt-static`），不需要安装 Visual C++ 运行库。
关闭主窗口后驻留系统托盘继续调度（可从托盘重新打开、切换电源计划、退出并恢复）；规则保存后自动永久生效，无需手动启动/暂停调度；界面支持简体中文 / English，默认跟随 Windows 显示语言，可在设置页即时切换。

## 系统要求

- Windows 10 / Windows 11，x64（Windows 8.1 及更早版本不受支持；CPU Sets 接口需要 Windows 10 1709+）。
- 普通用户权限即可启动与查看；系统微调、规则写入、设备中断 / MSI / RSS、重启设备等操作需要“以管理员身份运行”。
- 设备枚举与设备重启使用 Windows 自带的 PS 5.1（`Get-PnpDevice` / `Get-NetAdapter`），无需额外安装；不可用时中断页给出明确错误，其余功能不受影响。
- 不依赖本机特定路径、账号或硬件：CPU 厂商（AMD / Intel）运行时自动检测，内置电源计划随包提供（外置 `assets/PowerPlans` 优先，EXE 内嵌副本兜底）。

## 发布包结构

```
YGY-Process-Scheduler-2.10.0-Windows-x64/
├─ ygy.exe                     主程序（原生 x64，静态 CRT）
├─ assets/PowerPlans/          内置电源计划（可替换，删除后使用 EXE 内嵌副本）
│  ├─ YGY(AMD).power
│  └─ YGY(INTEL).power
├─ README.md
└─ LICENSE
```

## 架构

```
ygy.exe（唯一进程，约数 MB）
├─ 界面线程   egui / eframe 0.28 + glow(OpenGL)
│             顶部胶囊导航（9 页）· 进程页为默认首页 · 微调卡片 + 拨动开关
│             纯灰胶囊滚动条（自绘，轨道与背景一体，只覆盖内容高度，鼠标滚轮 + 拖动）
├─ 采样线程   std::thread（同一进程内）
│              进程枚举与 CPU/内存采样 · 规则引擎 · Game Boost
│              系统微调读写与回滚 · 电源计划 · 中断计数
│              通过 mpsc 命令通道 + 不可变快照与界面线程通信
└─ 托盘线程   std::thread（隐藏顶层窗口 + Shell_NotifyIconW）
               托盘图标 / 右键菜单（CPU 总负载 · 内存占用 · 电源计划快捷切换 · 打开主窗口 · 退出并恢复）
               命名事件单实例唤醒（再次启动 ygy.exe 会唤出已驻留的主窗口）
```

- Win32 调用全部是 `extern "system"` 直接绑定（kernel32 / user32 / shell32 / advapi32 / ntdll），无第三方 Win32 包装库。
- 依赖仅 5 个：`eframe`（egui 窗口与渲染）、`image`（PNG 解码）、`serde` / `serde_json`（JSON 持久化）、`winreg`（注册表）。
- 发布配置：`opt-level = "z"`、LTO、`panic = "abort"`、`strip = true`，无控制台窗口（`windows_subsystem = "windows"`）。

## 功能

| 页面 | 说明 |
| --- | --- |
| 进程 | 实时进程表（PID、名称、CPU%、工作集、优先级、效率模式），支持搜索、筛选（全部/可编辑/前台）、排序（CPU/名称/PID/内存）、重采样；右侧进程详情 + 直接进程控制（优先级、内存优先级、I/O 优先级、效率模式、CPU 策略、分配方式、核心/掩码）可应用、撤销上次、存为规则；表格只读展示优先级与效率模式，修改统一走右侧直接控制 |
| CPU 掩码 | CPU Sets 拓扑表（逻辑 CPU、物理核心、缓存域、性能等级、CPU Set ID、可选），支持最高/最低性能等级选择、用于新建规则；命名掩码支持名称/说明、保存、载入、设为默认、复制、删除 |
| 规则 | 新建/编辑/删除持久规则（始终/前台/后台，优先级、CPU 策略、内存优先级、I/O 优先级、效率模式、CPU 分配、通配符、阻止睡眠），浏览 EXE、重载规则；保存后自动永久生效（删除规则才停用），高优先级保存前确认 |
| 电源 | 内置电源计划（AMD / Intel `.pow` 内嵌于 EXE，一键导入并启用，标注本机 CPU 厂商推荐；卡片状态实时显示“未导入 / 已在本机 / 已启用”，已启用时按钮置灰；启用旧版名称的计划（如 `YGY1.1`）时统一重命名为 `YGY（Intel）` / `YGY（AMD）` 并切换为当前计划）；应用电源联动（按列表顺序匹配进程名或完整路径，会话内自动切换并在无匹配时恢复原计划，外部改动优先，可停用并恢复）；列出/切换电源计划，恢复上次计划，导入 `.pow`，设为默认计划，删除所选计划（不能删除当前计划，联动引用的计划不可删除） |
| 诊断 | CPU 总负载、内存占用、进程/线程数；CPU + 内存双曲线图；会话性能基线（记录/清除、基线 vs 对比均值与峰值）、导出 CSV；占用最高的进程 |
| 活动 | 规则应用、跳过、失败、恢复、Game Boost 与微调操作的审计记录，导出完整审计 |
| 系统微调 | 睡眠抑制（关闭/系统保持唤醒/系统及显示器唤醒）；Windows 图形设置快捷入口；17 项微调卡片（状态点 + 说明 + 拨动开关 / “打开设置”），写入前备份，支持单项还原/全部还原，风险项（HAGS、核心停泊、C-States、GPU MSI、网卡节能/中断节流、SysMain）操作前确认；Game Boost 面板（启用、自动开启、高于正常优先级、后台抑制、模式、后台列表/手动游戏/排除游戏/APO 游戏）与检测方式说明 |
| 中断 | 按需测量（5/10/15 秒）：每颗逻辑 CPU 的程序/驱动时间占比、ISR/DPC 时间、中断次数/秒、相对基准的变化，自动热点检测，可设为基准；设备中断布局：设备列表（显卡/USB/网络/音频/存储，状态、中断核心、MSI）、设中断核心（G0:n / 0x 掩码 / 0 恢复默认）、切换 MSI、启用/禁用、还原所选/还原全部（自动备份到 `device_tweak_backups.json`）、建议布局预览与应用（可重启受影响设备）、网络 RSS（起始核心/最大处理器，重启网卡）；实时每核心负载、DPC、ISR、中断/秒 |
| 设置 | 关于（版本、权限、数据目录）、登录启动、窗口与托盘（关闭主窗口时最小化到系统托盘、显示系统托盘图标）、语言（跟随系统 / 简体中文 / English）、采样间隔、立即采样、打开数据目录、编辑设置文件、导出/导入设置、刷新微调状态、重置设置、退出并恢复 |

### Game Boost 自动开启

`gameBoostAutoEnable` 默认开启：当 Game Boost 关闭且前台进程被识别为游戏时自动开启并写入设置、记录活动日志。手动游戏列表中的进程只要在运行（即使被切到后台）就视为活动游戏，手动游戏优先于自动识别。自动识别的游戏同样在进程存活期间保持活动：切到 YGY 窗口或其他程序查看面板不会结束游戏会话，只有游戏进程真正退出（或加入排除列表）才恢复会话影响。手动关闭 Game Boost 后，`auto_suppressed` 会阻止同一游戏把它立刻重新打开；重新开启或重新打开“检测到游戏自动开启”后恢复自动检测。

2.10.0 的游戏识别顺序（先排除列表，再手动游戏列表，其余按下列特征判断）：

1. **平台目录**：`\steamapps\common\`、`\epic games\`、`\xboxgames\`、`\gog games\`、`\gog galaxy\games\`、`\ea games\`、`\ubisoft game launcher\games\`、`\riot games\`、`\battle.net\`、`\blizzard entertainment\`、`\wegameapps\`、`\tencent games\`、`\amazon games\`、`\rockstar games\`、`\bethesda.net launcher\games\`、`\paradox interactive\games\`、`\itch games\`、`\games\`。
2. **平台安装记录**（每 2 分钟刷新一次索引）：Steam 注册表 + `libraryfolders.vdf` + `appmanifest_*.acf` 的 `installdir`；Epic `ProgramData\Epic\EpicGamesLauncher\Data\Manifests\*.item` 的 `InstallLocation`；GOG / Ubisoft / EA / Blizzard 的安装路径注册表项。
3. **可执行文件特征**：文件名以 `-win64-shipping`、`-win32-shipping`、`-shipping` 结尾（Unreal 打包游戏）。
4. **引擎标记**：EXE 同目录存在 `UnityPlayer.dll`（Unity）、`data.win`（GameMaker）、`<exe>.pck` / `*.pck`（Godot），或 `Content\Paks` 目录（Unreal）。
5. **排除**：名称含 launcher、update、crash、report、setup、install、unins、redist、prereq、easyanticheat、battleye、beservice、vanguard、riotclient、helper、overlay、bootstrap、cefsharp、service、repair、patcher、webhelper、subprocess、cef、dxsetup、vcredist、oalinst、eac_、start_protected_game、steamerrorreporter、steamwebhelper、gameoverlayui、galaxyclient、epicgameslauncher、ubisoftconnect、upc、battle.net、wegame、txgameassistant、tencentdl、riotclientservices、riotclientux、unrealcefsubprocess、crashpad、handler、editor、steamworks、steamvr、unityplayer 的进程不算游戏。

### 系统托盘与后台驻留

- 默认（`closeToTray=true` 且 `showTrayIcon=true`）点击主窗口关闭按钮只是隐藏到系统托盘，采样线程、规则调度、Game Boost 与电源联动继续运行，活动记录写入“主窗口已关闭，后台仍在托盘运行。”。
- 托盘图标：左键单击 / 双击重新打开主窗口；右键菜单顶部显示与诊断页同源的实时读数“CPU 总负载”“内存占用”（只读置灰），随后是“电源计划”子菜单（列出本机全部计划，当前活动计划前标 `●` 且置灰，点击其他计划立即切换并记录活动日志），再往下是“打开主窗口”“退出并恢复”。菜单语言跟随界面语言，托盘提示固定显示“调度运行中”（调度始终自动运行）。
- 关闭 `showTrayIcon` 或 `closeToTray` 后，关闭主窗口会执行“退出并恢复”（停止调度、还原本会话写入的进程 / 微调 / 电源 / 睡眠设置后退出）。
- 单实例：再次运行 `ygy.exe` 不会启动第二份，而是通过命名事件（`Local\YGY.ProcessScheduler.OpenDesktop.v1`）唤出已驻留的主窗口并退出自身。
- `ygy.exe --tray`（或 `--minimized`）启动后不显示主窗口，直接驻留托盘；Explorer 重启后会自动重新注册托盘图标。

### 界面语言

- 设置 → 语言：跟随系统 / 简体中文 / English。默认 `language="system"`，按 Windows 显示语言（`GetUserDefaultUILanguage`）自动选择中文或英文。
- 切换后界面立即更新并写入 `settings.json`，下次启动保持；托盘菜单与提示同步切换。命令行 `--help` 等文本同样遵循该设置。
- 英文词条内嵌于 EXE（`assets/lang_en.json`，约 850 条），无外部语言文件依赖。
- 活动日志在英文界面下显示英文：切换语言前写入的历史中文条目由 `src/log_i18n.rs` 的 121 条中英模板实时翻译（静态条目查字典，参数化条目按占位符匹配并递归翻译参数，支持英文占位符重排），“导出完整审计”同步输出英文；中文界面保持原文。

### 与 Python 2.0.5 数据兼容

两者共用同一数据目录（`%LOCALAPPDATA%\YGY Process Scheduler`，可用 `YGY_DATA_DIR` 覆盖）：

- `settings.json`：与 Python 版相同的 57 个键与默认值
- `rules.json`：`{"version": 1, "rules": [...]}`，字段与 Python `Rule` 一致
- `core_masks.json`：`{"version": 1, "masks": [...]}`
- `tweak_history.json`：微调备份与回滚记录（注册表 / 电源 / 服务）
- `activity.json`：活动记录
- `device_tweak_backups.json`：设备中断 / MSI / RSS 写入前的自动备份（与 Python 版同结构）

## 构建

要求：Rust 1.80+（实测 1.88.0，`x86_64-pc-windows-msvc`，链接器使用随工具链附带的 `rust-lld`，无需安装 Visual Studio）。

```powershell
cd ygy-rust
cargo build --release
# 产物：target\release\ygy.exe
```

`build.rs` 会自动调用 Windows SDK 的 `rc.exe`（在 `PATH` 或 `Windows Kits\10\bin\<版本>\x64\` 中查找，也可用环境变量 `YGY_RC_EXE` 指定），把 `assets\ygy.rc` 编译为资源并链接进 exe，使资源管理器、任务栏、Alt-Tab 与文件属性显示 YGY 面具图标和版本信息。找不到 `rc.exe` 时构建仍会成功，只是 exe 不带图标资源。

## 命令行

```
ygy                         启动图形界面
ygy --version               显示版本
ygy --list-tweaks           列出 17 项系统微调及状态
ygy --tweak NAME on|off     设置系统微调（写入前自动备份）
ygy --restore-tweaks        还原全部未还原的微调
ygy --list-processes        列出进程
ygy --list-rules            列出已保存规则
ygy --list-plans            列出电源计划
ygy --self-test             运行本机只读自检
ygy --resume-rules          兼容旧版登录启动项的图形界面参数（调度始终自动运行）
ygy --tray                  启动后隐藏主窗口，直接驻留系统托盘
```

部分微调（核心停泊、C-States、HAGS、USB 选择性暂停、网卡节能/中断节流、GPU MSI、SysMain、预读取、电源节流、高调度类别）需要以管理员身份运行。

## 目录

```
ygy-rust/
├─ Cargo.toml / Cargo.lock
├─ build.rs           编译 assets/ygy.rc，把图标与版本信息嵌入 exe
├─ assets/            scene-native.png · hero-emblem.png · ygy-icon.png · ygy-icon.ico · ygy.rc · lang_en.json · PowerPlans/YGY(AMD).power · YGY(INTEL).power
└─ src/
   ├─ main.rs         入口、CLI、窗口与图标、启动时应用语言设置
   ├─ ui.rs           egui 界面（进程 / 掩码 / 规则 / 电源 / 诊断 / 活动 / 微调 / 中断 / 设置）
   ├─ worker.rs       采样线程、命令处理、快照发布
   ├─ engine.rs       规则匹配、调度引擎、Game Boost（游戏识别索引）、电源计划（含内置计划）
   ├─ tray.rs         系统托盘图标 / 右键菜单 / 关闭到托盘 / 单实例唤醒（Win32 直绑）
   ├─ i18n.rs         运行时中英切换（tr / apply_pref / normalize_pref）
   ├─ tweaks.rs       17 项系统微调与回滚
   ├─ interrupts.rs   设备中断布局 / MSI / 设备开关 / RSS / 建议布局
   ├─ store.rs        settings / rules / masks / activity 持久化
   └─ winapi.rs       Win32 绑定（进程、CPU Sets、效率模式、内存优先级、中断计数等）
```

## 许可证

MIT License，见 [LICENSE](LICENSE)。

## 免责声明

本工具会按用户操作修改进程优先级 / CPU 分配、注册表微调、电源计划、设备中断（MSI / 亲和性 / RSS）与设备开关。所有修改在写入前自动备份并可还原，但仍请在了解风险的前提下使用；因使用本工具造成的系统不稳定或数据损失，作者不承担责任。
