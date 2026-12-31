# RustTaskbar

使用纯 **Rust + Win32 API + GDI+ + WinRT (SMTC)** 打造的超轻量级 Windows 11 任务栏模块化信息展示条（零 Electron、零 WebView2、零 C/C++ 编译依赖）。

An ultra-lightweight modular Windows 11 taskbar ticker & status bar written in pure Rust.

---

## 核心特性

- **任务栏双模停靠**：
  - 默认采用 `SetParent` 内嵌到 `Shell_TrayWnd`（自动探测开始菜单与托盘位置，适配 Windows 11 原生居中/左对齐任务栏及 StartAllBack），并支持一键切换「悬浮覆盖模式（Overlay）」。
  - 支持 `Alt + 左键拖拽` 微调水平位置、右边缘拖拽实时调整宽度、全屏自动隐藏以及 Explorer 重启自动重挂。
- **模块化展示与独立滚动配置**：
  - 支持 **单槽轮播模式（Carousel）** 与 **多槽并排模式（Multi-Slot）**。
  - 每个模块独立可配：启用开关、轮播顺序、停留秒数、滚动模式（**超宽跑马灯 / 连续走马灯 / 静态省略**）、跑马灯速度（px/s）、首尾停顿时间、条目切换间隔、空内容自动跳过、高优事件抢占打断时长。
  - 支持鼠标滚轮手动切换模块、中键固定/继续轮播、悬停暂停。
- **五大信息模块**：
  1. **🎵 网易云歌词**：通过 Windows SMTC 获取实时播放状态与毫秒时间轴，自动匹配网易云本地 `playingList`/`history` 曲目 ID 并拉取/缓存 LRC 原词与翻译（无需开启网易云桌面歌词）。
  2. **📈 股票行情**：支持 A 股 / 港股 / 美股自选股（腾讯行情主源 + 东方财富备源，内置 Win32 GBK 解码），支持红涨绿跌 / 绿涨红跌配色与连续走马灯播报。
  3. **🤖 AI 任务执行监控**：内置 **Antigravity、Cursor、Qoder CN、DeepSeek Harness** 本地状态自动探测 + `127.0.0.1:17329` 本地 HTTP Hook 推送接口（支持精确步骤与进度百分比，完成/报错自动抢占提醒）。
  4. **💬 微信消息通知**：基于系统内置 `winsqlite3.dll` 只读快照监听 Windows 系统通知库 `wpndatabase.db`（不触碰微信加密数据库），支持完整预览 / 仅发件人 / 仅未读数量三级隐私脱敏与新消息抢占展示。
  5. **✅ 待办提醒**：本地 `todos.toml` 持久化，支持截止时间、优先级、每天/工作日重复、到点脉冲高亮与提示音提醒、一键完成与延后 10 分钟。
- **原生 7 页签 Fluent 设置中心**：常规与停靠 / 模块与优先级（总控） / 网易云歌词 / 股票行情 / AI 任务监控 / 微信通知 / 待办提醒，双缓冲防闪烁、按需创建、关闭即销毁。

---

## 安装与运行

### 方式 1：安装/卸载程序（推荐）
运行安装包 `dist\RustTaskbar-Setup-0.3.0-x64.exe`（支持安装向导内直接勾选 **开机自动启动**，覆盖升级自动关闭旧实例，卸载时自动清理开机自启项）。

### 方式 2：便携版（免安装）
解压 `dist\RustTaskbar-0.3.0-portable-x64.zip` 后运行 `rust-taskbar.exe`。在同目录放置 `config.toml` 将自动启用便携模式；在设置中心可随时勾选/取消 **随 Windows 开机自动启动**。

### 方式 3：从源码编译与打包

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
ISCC.exe installer\rust-taskbar.iss
```

编译产物位于 `target\release\rust-taskbar.exe`，也支持命令行参数：

```powershell
rust-taskbar.exe --config D:\my\config.toml
rust-taskbar.exe --export-config backup.toml
rust-taskbar.exe --import-config backup.toml
```

---

## 本地 HTTP Hook API（默认 `127.0.0.1:17329`）

### 1. 推送 AI 任务实时执行过程
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/ai/status" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"tool":"cursor","session_id":"s1","task":"重构登录模块","step":"运行 cargo test","status":"running","progress":75,"ttl_secs":60}'
```

### 2. 推送外部微信/自定义通知
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/notify" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"source":"wechat","sender":"产品群","message":"下午 3 点需求评审"}'
```

### 3. 添加或查询待办
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/todos" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"title":"提交周报","due_at":"18:00","priority":"high","repeat":"weekdays"}'

Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:17329/api/status"
```

---

## 交互快捷键

| 操作 | 效果 |
| :--- | :--- |
| 鼠标滚轮 | 手动切换上/下一个模块 |
| 鼠标中键 | 暂停/恢复轮播（固定当前模块） |
| 鼠标左键 | 展开/收起上方悬浮总览弹窗（展示所有折叠常驻信息并立刻刷新股票涨跌）；通知态时微信/AI 直达对应窗口 |
| `Alt` + 左键拖拽 | 在任务栏内水平拖动位置 |
| 右边缘左键拖拽 | 实时调整显示条宽度 |
| 鼠标右键 | 打开精简快捷菜单（打开设置 / 重新启动 / 退出） |

## License

[MIT](LICENSE) © 2026 tomato
