# RustTaskbar

**把 Windows 11 任务栏的空闲空白区利用起来，无感展示你最关心的实时信息。**

使用纯 **Rust + Win32 API + GDI+ + WASAPI** 打造的超轻量级 Windows 11 任务栏信息条（单文件约 1 MB，零 Electron、零 WebView2、零 C/C++ 编译依赖，无背景透明原生融入任务栏，配备全套官方高清品牌图标）。

> **设计初衷**：宽屏显示器上 Windows 任务栏常常有大片空闲空白。`RustTaskbar` 利用这块空闲区域，按 **「常驻信息 + 即时通知」** 双轨展示网易云实时歌词、开市股票、多款 AI Agent 任务进度与完成提醒、微信新消息与待办提醒——不遮挡工作窗口、不打断专注，抬眼即得；所有模块空闲时自动隐身，零存在感干扰。

---

## 实机效果预览

### 1. 任务栏空闲区无背景融入效果（v0.4 官方品牌图标 & 动态频谱）

| 场景 | 任务栏实机效果 |
| :--- | :--- |
| **网易云实时歌词（官方红标 + 5 柱动态频谱 + 拖动实时同步）** | ![任务栏网易云实时歌词](docs/screenshots/taskbar-lyrics.png) |
| **开市股票行情（同花顺图标 + 不放歌常驻分批展示）** | ![任务栏实时股票行情](docs/screenshots/taskbar-stock.png) |
| **AI 任务执行/完成通知（按 Agent 自动切换对应官方图标）** | ![任务栏 AI 执行通知](docs/screenshots/taskbar-ai-notify.png) |
| **微信新消息通知（无绿框双层悬浮气泡 + 点击一键弹出微信）** | ![任务栏微信新消息通知](docs/screenshots/taskbar-wechat-notify.png) |

### 2. 左键点击任务栏 → 上方悬浮总览弹窗（即点即刷行情）

播放音乐或处于任意常驻状态时，左键点击任务栏条即可在上方弹出原生 Windows 11 Fluent 卡片，集中查看所有折叠的常驻信息（当前播放、**全部自选股实时涨跌并立刻刷新**、常驻待办一键勾选完成、活跃 AI 状态）：

<p align="center">
  <img src="docs/screenshots/flyout-overview.png" alt="点击任务栏上方悬浮总览弹窗" width="420" />
</p>

### 3. 原生 7 页签 Fluent 设置中心

每个模块独立配置页 + 全局模块与优先级总控，双缓冲零闪烁、高 DPI 精准适配：

| 常规与停靠 | 模块与优先级（总控） |
| :---: | :---: |
| ![常规与停靠](docs/screenshots/settings-general.png) | ![模块与优先级](docs/screenshots/settings-modules.png) |

| 网易云歌词 | 股票行情（单股预警 + 高对比配色） |
| :---: | :---: |
| ![网易云歌词](docs/screenshots/settings-lyrics.png) | ![股票行情](docs/screenshots/settings-stock.png) |

| AI 任务监控 | 微信通知 |
| :---: | :---: |
| ![AI 任务监控](docs/screenshots/settings-ai.png) | ![微信通知](docs/screenshots/settings-wechat.png) |

| 待办提醒（常驻 / 到点通知双模式） |
| :---: |
| <img src="docs/screenshots/settings-todo.png" alt="待办提醒" width="640" /> |

---

## 核心特性

### 双轨调度机制：常驻展示 vs 通知事件
- **常驻展示（按优先级展示，低优自动折叠至点击弹窗）**：
  - 默认优先级：**网易云歌词 (90) > 开市股票 (70) > 常驻待办 (50)**。
  - 放歌时常驻展示歌词；不放歌且市场开市时自动展示自选股（分批静态替换，不滚动）；所有模块空闲时任务栏条自动隐藏。
- **通知事件（不分优先级，触发即通知）**：
  - 微信新消息、AI 任务执行/完成/待确认、单只股票波动/价格预警、待办到点提醒——谁最新触发就立刻弹出，即使正在放歌也能第一时间提醒，超时自动恢复原常驻内容（无底部横线）。

### 五大信息模块与官方品牌图标
1. **网易云歌词（官方网易云红标 + 岛仔同款 5 柱动态频谱）**
   - 参考 [岛仔 Daozai](https://github.com/Renly1994/xiaotang-daozai) 原生增量日志方案，只读解码 `%LOCALAPPDATA%\NetEase\CloudMusic\cloudmusic.elog` + **严格零 SMTC 隔离**；
   - **内置网易云最小化防冻结守护**：自动将网易云 Chromium 渲染子进程从 `IDLE_PRIORITY_CLASS` 与 Windows 11 效率模式（EcoQoS）解除限频（零弹窗、不抢焦点），彻底解决网易云最小化时切歌卡死 1~8 分钟的问题；同时支持**拖动进度条实时秒级同步**、播放/暂停即时响应、精确 `songId` 匹配完整 LRC（支持 `[offset]` 与 `mm:ss:xx`）及 YRC 逐字歌词。
2. **股票行情（官方同花顺图标）**
   - 支持 A 股 / 港股 / 美股自选股（腾讯行情主源 + 东方财富备源）；
   - 支持**逐股独立配置**时间窗口（秒）波动预警、日涨跌幅预警与价格上下限预警；
   - **A 股 / 港股 / 美股收市期间自动隐藏已收市标的**；支持每次最多展示只数静态分批切换、独立字体与高对比度涨跌自定义取色。
3. **AI 任务监控（按不同 Agent 自动切换对应官方图标）**
   - 内置 **Antigravity、T3 Code、DeepSeek Harness、Cursor、Qoder CN** 原生实时监听（启动记录基线，空闲零误报）：
     - **DeepSeek Harness**：实时监听 `~/.dsh/storages/session_projcache/sessions/*.json` 与 `~/.dsh/sessions/*/*/session.v4.jsonl.zstd`，支持运行中、回合完成与待确认提问通知；
     - **T3 Code**：双通道监听 `~/.t3/userdata/statev2.sqlite` 与桌面通知库，支持执行中、已完成、失败与待确认授权审批通知；
     - **Antigravity / Cursor / Qoder CN**：原生会话增量活动探测，点击通知一键置前对应窗口；
   - 同时内置本地 HTTP Hook 接口，支持接入任意自定义 CLI/Agent/脚本。
4. **微信通知（无绿框双层悬浮绿气泡图标）**
   - 原生三通道监听——纯 Rust Windows **UI Automation (UIA)** 实时读取微信 4.x（`Weixin.exe`）/ 3.x 会话新消息（自动跳过「消息免打扰」与「折叠的聊天」），叠加后台 WAL 变更兜底与系统通知库兼容；
   - **左键点击一下直接弹出微信窗口**（无论在后台、最小化还是缩在系统托盘里均可秒速唤起），支持三级隐私脱敏。
5. **待办提醒（官方 Microsoft To Do 图标）**
   - 本地 `todos.toml` 持久化，支持独立勾选 **常驻展示** 与 **到点通知**，支持提前提醒窗口、到点提示音、每天/工作日重复与一键完成/延后。

---

## 下载与安装

前往 [**GitHub Releases**](https://github.com/tomato1998/rust-taskbar/releases/latest) 下载最新版本：

### 方式 1：安装/卸载程序（推荐）
下载并运行 `RustTaskbar-Setup-0.4.3-x64.exe`：
- 安装向导内可直接勾选 **开机自动启动**；
- 覆盖升级自动关闭旧实例并平滑迁移配置；
- 卸载时自动清理开机启动项。

### 方式 2：便携版（免安装）
下载并解压 `RustTaskbar-0.4.3-portable-x64.zip` 后直接运行 `rust-taskbar.exe`。在同目录放置 `config.toml` 将自动启用便携模式。

### 方式 3：从源码编译与打包

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
ISCC.exe installer\rust-taskbar.iss
```

---

## 本地 HTTP Hook API（默认 `127.0.0.1:17329`）

### 它是干什么的？有什么用？
本地 HTTP Hook API 是软件内置的一个**仅本机可访问**的轻量推送入口。日常使用**完全无需配置**（五大模块均已自带自动探测）；当你希望把**外部脚本、编译任务、AI CLI 工具或机器人告警**主动推送到任务栏时，只需发一个本地 HTTP POST 请求即可立刻弹出提醒：

### 1. 推送 AI 任务或脚本执行进度
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/ai/status" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"tool":"deepseek","session_id":"s1","task":"重构登录模块","step":"运行 cargo test","status":"running","progress":75,"ttl_secs":60}'
```

### 2. 推送自定义通知（如构建完成、服务器告警、机器人消息）
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/notify" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"source":"wechat","sender":"产品群","message":"下午 3 点需求评审"}'
```

### 3. 添加待办或查询各模块实时状态
```powershell
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:17329/api/todos" `
  -ContentType "application/json; charset=utf-8" `
  -Body '{"title":"提交周报","due_at":"18:00","priority":"high","repeat":"weekdays","pin_persistent":true,"notify_on_due":true}'

Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:17329/api/status"
```

---

## 交互说明

| 操作 | 效果 |
| :--- | :--- |
| 鼠标左键（微信/AI 通知时） | 一键弹出对应微信窗口（含托盘隐藏态唤醒）或置前对应 AI 工具窗口 |
| 鼠标左键（常驻展示时） | 展开/收起上方悬浮总览弹窗（展示所有折叠常驻信息并立刻刷新股票涨跌） |
| 鼠标右键 | 打开极简菜单（打开设置 / 重新启动 / 退出） |
| 鼠标滚轮 | 手动临时切换查看上/下一个模块 |
| 鼠标中键 | 暂停/恢复自动轮换 |
| `Alt` + 左键拖拽 | 在任务栏内水平微调显示位置 |
| 右边缘左键拖拽 | 实时调整信息条宽度 |

## 致谢

- 网易云原生 `cloudmusic.elog` 零 SMTC 播放事件方案与动态音律频谱设计灵感参考自开源项目 [Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai)。

## License

[MIT](LICENSE) © 2026 tomato
