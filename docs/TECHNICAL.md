# Super Todo 技术文档

面向开发者的架构、构建、发版与数据实现说明。面向用户的功能与安装介绍见 [README.md](../README.md)，MCP 工具详见 [MCP.md](MCP.md)。

## 目录

- [依赖规则与不变量](#依赖规则与不变量)
- [技术架构](#技术架构)
- [跨平台支持](#跨平台支持)
- [数据存储](#数据存储)
- [GitHub 仓库同步实现](#github-仓库同步实现)
- [MCP 接入实现](#mcp-接入实现)
- [自动更新与全自动发版](#自动更新与全自动发版)
- [环境要求与快速开始](#环境要求与快速开始)
- [Android 构建](#android-构建)
- [iOS 构建](#ios-构建)
- [仅浏览器预览前端](#仅浏览器预览前端)
- [测试与检查](#测试与检查)
- [说明](#说明)

## 依赖规则与不变量

依赖边 `todo -> depends_on` 表示「`todo` 的前置是 `depends_on`」。系统始终保持以下不变量：

1. 依赖图必须是有向无环图：不能依赖自己，也不能形成直接或间接循环。
2. 未完成的任务只有在所有直接前置都完成后才能被完成。
3. 已完成的任务只能依赖已完成的任务；「完成项目」批量操作是唯一例外，会忽略未完成的跨项目前置依赖。
4. 恢复已完成的任务时，直接或间接依赖它的已完成任务会一并恢复为待办，包括其他项目中的任务。
5. 删除任务会级联删除所有相关依赖边；撤销删除时，仍有效的原始依赖边一并恢复。

校验在共享存储层（`crates/todo-store/src/db.rs`）和共享核心库（`crates/todo-core/src/graph.rs`）中完成；浏览器预览用的 localStorage 模拟后端也实现了相同规则。

## 技术架构

```
super-todo/
├── crates/todo-core/          # 共享领域模型与纯逻辑
│   ├── src/lib.rs             # 模型、校验、排序、筛选、统计、IPC 类型
│   ├── src/ai.rs              # 任务流程 AI 执行记录与触发标记
│   ├── src/graph.rs           # 依赖 DAG 校验、阻塞/后续计算、拓扑分层布局
│   ├── src/i18n.rs            # 中英文文本表
│   └── src/sync.rs            # GitHub 同步配置/结果类型（不含令牌）
├── crates/todo-store/         # 共享 SQLite 存储层（桌面端与 MCP server 共用）
│   ├── src/lib.rs
│   └── src/db.rs              # rusqlite 数据访问、迁移、事务、级联、VACUUM INTO 快照
├── crates/todo-mcp/           # MCP server（stdio 二进制 + HTTP 服务）
│   ├── src/lib.rs             # TodoMcpServer 与工具实现
│   ├── src/server.rs          # rmcp 工具定义：项目/任务/依赖/执行流程/AI 执行
│   ├── src/args.rs            # CLI 参数
│   └── src/main.rs            # CLI 入口与数据库路径解析（读取 sqliteDir）
├── src-tauri/                 # Tauri 2 后端
│   ├── src/lib.rs             # #[tauri::command]、状态管理与异步同步
│   ├── src/acp.rs             # ACP 官方 Agent 清单、检测与 agent-client-protocol 客户端
│   ├── src/ai_actions.rs      # 任务流程 AI 执行调度器（通过 ACP 驱动 Agent）
│   ├── src/agent_config.rs    # 检测本机 Agent 并写入 MCP 配置
│   ├── src/github.rs          # 同步配置存储、仓库提交、错误映射
│   ├── src/notifications.rs   # 提醒计划计算与系统通知调度
│   ├── src/notifications/macos.rs  # macOS 系统通知实现
│   ├── src/storage.rs         # SQLite 数据存储位置迁移
│   ├── src/updater.rs         # 自动更新检查、下载、安装与重启
│   ├── src/tray.rs            # 系统托盘
│   ├── src/ipc_tests.rs       # Tauri mock IPC 冒烟测试
│   ├── tauri.conf.json        # 窗口、构建钩子、打包与 updater 配置
│   └── gen/                   # Tauri 生成的 Android / iOS 工程（已 gitignore，按需 init）
├── frontend/                  # Dioxus 0.7 Web 前端（WASM）
│   ├── src/main.rs            # 应用状态、事件处理、自动同步与外部变更轮询、Toast
│   ├── src/api.rs             # 类型化 IPC 调用
│   ├── src/richtext.rs        # 富文本清理与 HTML 渲染
│   ├── src/date.rs            # 本地日期与紧凑日期标签
│   ├── src/i18n.rs            # 前端国际化辅助
│   ├── src/components/        # sidebar / project_tree / project_menu / composer / task_row /
│   │                          # graph / modals / android / mcp_modal / ai_action_modal /
│   │                          # sync_modal / storage_modal / theme_modal / language_modal /
│   │                          # update_modal / date_field / icons
│   ├── assets/main.css, android.css  # 桌面与移动端界面样式
│   └── public/bridge.js       # Tauri IPC 桥接 + 浏览器预览用 localStorage mock
├── scripts/                   # release.sh / release.cmd（release.ps1）/ setup-signing.sh / setup-android-signing.sh / install-macos.sh / build-android-release.* / run-dx.cmd
└── docs/                      # 截图、MCP.md 与本技术文档
```

数据流：

1. `cargo tauri dev` 启动 `dx serve`（开发服务器，端口 `1420`），随后运行桌面窗口；Windows 下 `scripts/run-dx.cmd` 对 `dx` 做了一层封装。
2. 前端通过 `bridge.js` 调用 `window.__TAURI_INTERNALS__.invoke`，将命令参数序列化为 JSON。
3. Tauri 命令在 `Mutex<Database>` 上执行 SQLite 操作，并返回完整的 `AppSnapshot`（含项目、任务、依赖、流程、AI 执行记录、箭头方向与 `graphState`）；前端无需处理局部状态合并。
4. 同步开启时，每次本地写入成功后前端调用 `github_sync_now`；后端在数据库锁之外发起 HTTPS 请求，比较版本后按需导入或导出快照。
5. 桌面端每约 1 秒轮询 `external_change_stamp`；MCP server 或独立 `super-todo-mcp` 写入后，UI 会近乎实时地重新加载快照并重排提醒。图谱画布状态（位置、卡片尺寸、视口与布局）以 JSON 存入 SQLite 的 `app_settings.graphState`，因此也随 GitHub 备份一起迁移。
6. `cargo tauri build` 时，`dx build --release --web` 将 WASM、JS、CSS 输出到 `frontend/target/dx/super-todo-ui/release/web/public`，Tauri 会把该目录嵌入安装包。

全部 Tauri 命令（`src-tauri/src/lib.rs` 的 `generate_handler!`，按类别）：

- 启动与外部变更：`bootstrap`、`external_change_stamp`
- 内置 MCP 服务：`agent_mcp_status`、`agent_mcp_start_and_configure`、`agent_mcp_stop`
- 任务：`create_todo`、`update_todo`、`toggle_todo`、`delete_todo`、`restore_todo`、`restore_todo_completion`、`clear_completed`
- 项目：`create_list`、`update_list`、`reorder_lists`、`complete_list`、`delete_list`
- GitHub 同步：`github_sync_get_settings`、`github_sync_save_settings`、`github_sync_now`
- 图谱与界面：`export_graph_image`、`set_ui_language`、`set_graph_arrow_direction`、`save_graph_state`、`set_graph_fullscreen`
- 自动更新：`updater::app_version`、`updater::check_update`、`updater::install_update`、`updater::update_progress`、`updater::relaunch_app`、`updater::update_get_download_location`、`updater::update_choose_download_directory`、`updater::update_save_download_location`
- 数据存储位置：`sqlite_get_location`、`sqlite_save_location`、`sqlite_choose_directory`
- 任务流程与 AI 执行：`save_task_flow`、`delete_task_flow`、`run_task_flow`、`set_task_progress`、`ai_detect_agents`、`ai_list_models`、`ai_list_all_models`、`ai_get_agent_settings`、`ai_save_agent_settings`

其中 `update_todo` 的 `dependsOnIds` 为 `null` 时保留原有依赖，传入数组时整体替换该任务的前置依赖；`restore_todo` 接收 `{ todo, dependsOnIds, dependentIds }` 以支持带依赖的撤销。

## 跨平台支持

应用的全部功能（任务、依赖图谱、GitHub 同步）在桌面端与移动端（Android / iOS）使用同一套核心代码：

- 界面：Tauri 2 使用系统 WebView（macOS WKWebView、Windows WebView2、Linux WebKitGTK、Android 系统 WebView、iOS WKWebView），Dioxus 输出标准 WASM/JS/CSS；Android 与 iOS 共用独立的 `AndroidShell` 路由与 `android.css`，`bridge.js` 的 `detectPlatform()` 区分 `android` / `ios` / `desktop`，Rust 侧通过 `api::is_mobile()` / `api::is_ios()` 隐藏桌面专属的 MCP、更新与数据存储位置入口
- 移动端界面：表单控件统一 `font-size: 16px`，避免 iOS WKWebView 聚焦输入时自动放大页面；主题卡片 `.a-theme-card` 使用 `align-items: stretch`，保证 `<button>` 内的预览在 Chromium 与 WebKit 中都铺满卡片宽度
- 数据库：`rusqlite` 使用内置 `bundled` SQLite，不依赖系统 SQLite；快照导出对 Windows 路径分隔符做了归一化；Android 与 iOS 上同样直接使用应用私有目录中的 `super-todo.db`
- 网络：`octocrab` 提供 GitHub REST API 类型化客户端，底层复用应用内 `reqwest` + `rustls`（ring）的代理感知连接，不依赖系统 OpenSSL 或本机 git；桌面端与移动端使用同一套 HTTPS 实现
- 配置：通过 Tauri 的 `app_data_dir` / `app_config_dir` 获取各平台标准目录；Unix（macOS/Linux/Android/iOS）下同步配置文件权限设为 `0600`，Windows 下保存在当前用户配置目录
- 移动端：`src-tauri/gen/android/` 与 `src-tauri/gen/apple/` 分别由 `cargo tauri android init` / `cargo tauri ios init` 生成（已加入 `.gitignore`）；Android Manifest 声明了 `INTERNET` 权限，通知权限由 `tauri-plugin-notification` 在启动时申请（Android 为 `POST_NOTIFICATIONS` 运行时权限，iOS 为本地通知授权弹窗）；两端均使用同一通知插件进行系统本地通知调度
- 打包：桌面端使用 `cargo tauri build`，Android 使用 `cargo tauri android build`，iOS 使用 `cargo tauri ios build`

| 平台 | 构建依赖 | 默认数据 / 配置目录 | 典型产物 |
| --- | --- | --- | --- |
| macOS | Xcode Command Line Tools | `~/Library/Application Support/com.supertodo.desktop/` | `.app`、`.dmg` |
| Windows | MSVC Build Tools、WebView2 Runtime | `%APPDATA%\com.supertodo.desktop\` | `.msi`、NSIS `.exe` |
| Linux | `libwebkit2gtk-4.1-dev`、`libgtk-3-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`、`patchelf` 等（见 Tauri prerequisites） | `~/.local/share/com.supertodo.desktop/`（数据）、`~/.config/com.supertodo.desktop/`（配置） | `.deb`、`.rpm`、`.AppImage`（取决于系统工具） |
| Android | JDK 17+（已验证 JDK 25）、Android SDK（Platform 37 / Build Tools）、NDK 28、Rust Android targets、Gradle（wrapper 自动下载） | `/data/user/0/com.supertodo.desktop/`（`super-todo.db` 与 `github-sync.json`） | Debug/Release `.apk`、`.aab` |
| iOS | macOS + Xcode（含 iOS SDK 与模拟器）、Rust iOS targets（`aarch64-apple-ios`、`aarch64-apple-ios-sim`） | 应用沙盒内 `Library/Application Support/com.supertodo.desktop/` | Simulator `.app`、未签名 `.ipa` |

> 本项目在 macOS（Apple Silicon）上完成了桌面打包与真实桌面交互验证，在 Windows 11（x64）上完成了构建、安装与真实桌面运行验证，在 Android 模拟器（API 35）中完成了 APK 构建、安装、运行与 GitHub 请求验证，并在 iOS 模拟器（iPhone 18 Pro / iOS 27.3）中完成了模拟器构建、安装与全 Tab/弹窗交互验证。iOS 端尚未接入自动发版与签名 IPA 发布流程，真机安装需自行配置 Apple 签名。Linux 版本使用跨平台 API 和依赖，尚未在对应系统上实际运行验证，需在对应系统准备环境后执行相同构建命令。

## 数据存储

- 位置：Tauri 应用数据目录下的 `com.supertodo.desktop/`
  - macOS：`~/Library/Application Support/com.supertodo.desktop/`
  - Windows：`%APPDATA%\com.supertodo.desktop\`
  - Linux：`~/.local/share/com.supertodo.desktop/`（数据），`~/.config/com.supertodo.desktop/`（同步配置）
  - Android：`/data/user/0/com.supertodo.desktop/`（应用私有目录，`super-todo.db` 与 `github-sync.json` 位于此处）
  - iOS：应用沙盒内 `Library/Application Support/com.supertodo.desktop/`（模拟器位于对应模拟器设备的数据容器下）
- SQLite 表（`SCHEMA_VERSION = 16`）：`lists`、`todos`（含手动 `progress`）、`todo_dependencies(todo_id, depends_on_id, created_at)`、`sync_revision`、`app_settings`、`task_ai_runs`（含关联执行的 `flow_id`）、`task_flows`（一个任务可有多条执行记录：`id`、`todo_id`、`name`、`flow_mode`、`description`、`trigger`）；外键 `ON DELETE CASCADE` 保证删除任务时依赖边、执行流程与 AI 执行记录自动清理；升级时迁移旧单流程数据、把原进度迁入任务行，并删除已废弃的 `task_ai_actions` 表
  - `lists` 包含 `notes`、`color`、`position`、`created_at`；`todos` 包含 `priority`、`risk_date`、`external`、`completed_at` 等字段
  - `app_settings` 以键值形式保存 `graphState` JSON（节点位置、卡片尺寸、视口与布局等），因此图谱画布状态持久化在 SQLite 中并随 GitHub 备份一起迁移，而不只存在于浏览器 localStorage
- 同步配置：`github-sync.json`，与数据库分开保存；数据存储位置记录在平台配置目录的 `app-settings.json` 中
- 首次启动自动创建 3 个项目：默认项目（不可删除）、工作、生活；旧版本的「收集箱」会自动重命名为「默认项目」
- 时间戳为 Unix 毫秒；截止日期与风险阈值为本地时间 `YYYY-MM-DDTHH:MM`（旧版 `YYYY-MM-DD` 升级后补 `T00:00`）

## GitHub 仓库同步实现

- **快照**：`VACUUM INTO` 生成完整 SQLite 一致性快照，base64 编码后提交为仓库中的 `super-todo.db.b64`，只提交到用户指定的仓库文件。上传前会生成临时导出文件，读取后立即删除，不残留临时文件。
- **权限**：令牌只需具备目标仓库的 Contents 读写权限；需要自动创建仓库时还需创建仓库权限（classic token 勾选 `repo`，fine-grained token 授予 Administration 读写且仓库范围为 All repositories）。
- **版本规则**：每次修改任务、依赖或项目都会记录数据库修改时间，包括删除和撤销。同步以设备时钟记录的最后修改时间为准，同一时间的不同版本以 GitHub 为准。同步替换整个数据库，各设备的独立修改不会合并。旧备份没有数据库修改时间时，使用其中已有的记录时间估算。
- **自动/手动同步**：应用启动和每次本地数据变更后都会后台同步，连续修改合并为一次后续同步；点击侧栏「GitHub 同步」按钮立即比较两边版本，仓库没有备份时上传本机数据库。
- **错误映射**：令牌无效（401）、缺少 Contents 权限或限流（403）、仓库/分支/文件不存在（404）、网络不可用等情况有对应中文提示。
- **令牌安全**：访问令牌只保存在本机配置文件中，不会写入 SQLite，不会返回给前端回显（前端只能读取 `token_configured` 布尔值），也不会随备份上传。
- **配置文件**：数据/配置目录下的 `github-sync.json`，字段包括 `enabled`、`token`、`repository`、`branch`、`path`、`last_sync_at`、`last_sync_url`、`last_sync_error`。

## MCP 接入实现

桌面端内置 Streamable HTTP MCP server，默认端点 `http://127.0.0.1:39393/mcp`（桌面 App 启动时会自动启动并把端点合并写入已安装的 codex、opencode、workbuddy 与 workbuddy-code 配置文件，包括 `~/.codebuddy/mcp.json`；端口被占用时依次尝试后续端口，实际端口以界面显示为准）。在「设置 → AI Agent 接入 → MCP 接入」中仍可点击「重新配置 Agent」或「启动并配置 Agent」手动覆盖更新，也可临时停止服务，下次启动桌面 App 时会再次自动启动并更新配置。

### 任务流程自动执行（ACP）

桌面端调用本机 AI Agent 走官方 [Agent Client Protocol](https://agentclientprotocol.com/) 的 Rust SDK `agent-client-protocol`（stdio JSON-RPC v1）：`initialize` → `session/new` → 可选 `session/set_config_option` 选择模型 → `session/prompt`，流式汇总 `AgentMessageChunk`，按 `AllowOnce` 自动放行权限请求；用户停止时发送 `session/cancel`，超时或会话结束时销毁连接并终止子进程树。

`src-tauri/src/acp.rs` 收录 ACP 官方 Agent 目录的全部 Agent，并补充官方 ACP Registry 中的 WorkBuddy Code（原生 ACP：`codebuddy --acp`；同时接受 `codebuddy` / `codebuddy-code` 别名）（均含启动命令、安装命令、配置说明与官方文档链接），检测本机已安装项；设置 → AI Agent 接入的「自动执行」标签以搜索 + 筛选 + 详情面板展示清单，选中任意 Agent 即可查看对应配置方法与命令。模型列表直接来自 ACP `session/new` 返回的 `config_options`（类别 `model`），不再依赖各 CLI 私有命令。

MCP 工具覆盖项目备注、任务流程与 AI 执行：`update_project`、`get_task_ai_actions`、`list_ai_actions`、`claim_ai_action`、`complete_ai_action`、`cancel_ai_action`、`get_task_flow`、`update_task_flow`、`set_flow_trigger`、`run_task_flow`、`create_step`、`update_step`、`delete_step`，以及 `get_snapshot`、`list_projects`、`list_tasks`、`get_task`、`get_stats`、`list_dependencies`、`get_task_dependencies`、`get_critical_path`、`query_tasks`、`create_project`、`delete_project`、`complete_project`、`create_task`、`update_task`、`complete_task`、`delete_task`、`add_dependency`、`remove_dependency`、`clear_completed`。MCP server 与桌面 App 共用同一个 SQLite 数据库和同一套校验规则；桌面端每约 1 秒轮询 `external_change_stamp`，因此 AI 的写入会近乎实时地反映到桌面界面、提醒与同步。另提供独立 stdio 二进制 `super-todo-mcp`，它会从平台配置目录的 `app-settings.json` 读取 `sqliteDir` 以跟随自定义数据存储位置（也可用 `--db` 或 `SUPER_TODO_DB` 覆盖）。完整工具协议见 [MCP.md](MCP.md)。

## 自动更新与全自动发版

三个桌面平台都使用 Tauri 2 内置 updater：启动时静默检查 GitHub Releases 上的更新 manifest，发现新版本会弹出提示；也可以随时从侧栏「设置 → 检查更新」手动检查。下载的安装包会先用内置公钥验签，通过后写入安装包保存位置，再交给插件安装；macOS / Linux 安装完成后点「立即重启」生效，Windows 的 NSIS / MSI 安装器会自行重启应用。安装包保存位置默认为系统下载目录，可在更新弹窗中修改并持久化到 `app-settings.json` 的 `updateDownloadDir`；设置为空时恢复默认目录，保存前会校验绝对路径、目录创建与可写权限，下载得到的文件保留在目标目录。Android 与 iOS 端不参与此机制：Android 通过应用市场或安装包更新，iOS 目前需在 macOS 上本地构建安装。

更新源固定为 GitHub Releases 的 `latest.json`：

```
https://github.com/quhxuxm/super-todo/releases/latest/download/latest.json
```

各平台更新的产物与 manifest 平台键：

| 平台 | manifest 平台键 | 更新产物 |
| --- | --- | --- |
| macOS（Apple Silicon） | `darwin-aarch64` | `bundle/macos/*.app.tar.gz` |
| Windows x64 | `windows-x86_64`（含 `-nsis` / `-msi`） | `bundle/nsis/*-setup.exe`、`bundle/msi/*.msi` |
| Windows ARM64 | `windows-aarch64`（含 `-nsis`） | `bundle/nsis/*-setup.exe` |
| Linux x64 | `linux-x86_64`（含 `-appimage` / `-deb` / `-rpm`） | `bundle/appimage/*.AppImage.tar.gz`（或 `*.AppImage`）、`.deb`、`.rpm` |
| Linux ARM64 | `linux-aarch64`（含 `-appimage` / `-deb` / `-rpm`） | `bundle/appimage/*.AppImage.tar.gz`（或 `*.AppImage`）、`.deb`、`.rpm` |

`latest.json` 结构（示例包含三个平台）：

```json
{
  "version": "0.2.0",
  "notes": "更新说明",
  "pub_date": "2026-12-20T12:00:00Z",
  "platforms": {
    "darwin-aarch64": {
      "signature": "<.sig 文件内容>",
      "url": "https://github.com/quhxuxm/super-todo/releases/download/v0.2.0/Super%20Todo.app.tar.gz"
    },
    "windows-x86_64": {
      "signature": "<.sig 文件内容>",
      "url": "https://github.com/quhxuxm/super-todo/releases/download/v0.2.0/Super%20Todo_0.2.0_x64-setup.exe"
    },
    "linux-x86_64": {
      "signature": "<.sig 文件内容>",
      "url": "https://github.com/quhxuxm/super-todo/releases/download/v0.2.0/Super%20Todo_0.2.0_amd64.AppImage"
    }
  }
}
```

macOS 上 updater 使用的是 `.app.tar.gz`（在 `bundle/macos/` 下），不是 `.dmg`；DMG 仍保留给用户手动下载。Linux 的 AppImage 支持就地自更新，deb / rpm 安装会调用系统包管理器并可能请求管理员权限；Windows 默认使用 NSIS 安装包升级。

### 首次准备（只需一次）

```bash
# 生成签名密钥对，私钥默认保存在 ~/.tauri/super-todo.key（Windows 为 %USERPROFILE%\.tauri\super-todo.key），公钥在 .key.pub
cargo tauri signer generate -w "$HOME/.tauri/super-todo.key" --ci
```

把 `.key.pub` 的内容填入 `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey`。私钥不要提交到仓库；丢失后无法再为更新包签名。本地构建优先读取环境变量 `TAURI_SIGNING_PRIVATE_KEY`（私钥完整内容），未设置时再读取上述默认文件；若私钥设置了密码，可通过 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 传入。在 GitHub 仓库的 Settings → Secrets and variables → Actions 中添加 `TAURI_SIGNING_PRIVATE_KEY`（私钥文件完整内容），如设置了密码再添加 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。

### 全自动发版

```bash
# macOS / Linux
./scripts/release.sh 0.2.0 "本次更新说明"
```

```bat
rem Windows（与 release.sh 行为一致）
scripts\release.cmd 0.2.0 "本次更新说明"
```

这两个入口行为一致：都会校验版本号与 `main` 分支、要求工作区干净、确认新版本不同于当前版本，然后同步三处版本号（`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`、`frontend/Cargo.toml`）、提交并推送到 `main`。脚本本身不进行本地构建，也不要求本地安装签名密钥。`.github/workflows/release.yml` 检测到 `src-tauri/tauri.conf.json` 的版本尚无对应 GitHub Release 时，会自动创建 `v<version>` 标签，分别在 macOS（`aarch64-apple-darwin`）、Windows（`x86_64-pc-windows-msvc`）、Linux（`x86_64-unknown-linux-gnu`）构建签名，并在 Ubuntu 上构建 Android 自签名 release APK；随后合并三桌面平台的签名与下载地址生成唯一的 `latest.json`，连同 `Super.Todo_<version>_android-universal.apk` 一起发布到 GitHub Release。iOS 暂未接入该自动发版流程，需按 [iOS 构建](#ios-构建) 本地生成。普通提交不涉及版本变更时不会触发构建；也可在 Actions 页面手动运行 `Release` 工作流重发当前版本。

注意：在第一次发布 GitHub Release（并上传 `latest.json`）之前，更新检查会提示无法获取更新信息，这是正常的；发布首个 Release 后即可正常检查更新。

单平台本地构建请直接运行 `cargo tauri build`（仅用于本地打包校验，不替代全平台自动发版流程）。

### macOS 代码签名与公证

从浏览器下载 GitHub Release 的 DMG 会带上 `com.apple.quarantine` 属性。若应用没有 Apple Developer ID 签名和公证，Gatekeeper 会报「"Super Todo.app" 已损坏，无法打开。你应该将它移到废纸篓。」——文件本身并未损坏，而是签名校验失败。

- **默认（无需开发者账号）**：workflow 用 `APPLE_SIGNING_IDENTITY=-` 做完整 bundle ad-hoc 签名（`codesign --verify --deep --strict` 通过），跳过公证。安装入口为 `scripts/install-macos.sh`（`curl` 下载 DMG，不带隔离属性）。之后应用内更新由 HTTP 客户端下载 `.app.tar.gz`，同样不带隔离属性。
- **可选（付费 Apple Developer 账号）**：在 App Store Connect → 用户和访问 → 集成 中创建一枚 **Team Key**（Admin 或 App Manager 角色）并下载 `.p8`，然后运行 `./scripts/setup-signing.sh`。脚本通过 App Store Connect API 创建 `Developer ID Application` 证书、导出 `.p12` 并上传以下 secrets（也支持 `--cert` 复用已有 `.p12`），之后 workflow 自动改用 Developer ID 签名并公证：

| Secret | 说明 |
| --- | --- |
| `APPLE_CERTIFICATE` | `Developer ID Application` 证书 `.p12` 的单行 base64 |
| `APPLE_CERTIFICATE_PASSWORD` | `.p12` 密码（自动生成） |
| `APPLE_SIGNING_IDENTITY` | 从证书自动提取的签名身份 |
| `APPLE_API_KEY` | App Store Connect API 密钥的 Key ID |
| `APPLE_API_ISSUER` | App Store Connect 的 Issuer ID |
| `APPLE_API_KEY_P8` | `.p8` 私钥内容 |
| `TAURI_SIGNING_PRIVATE_KEY` | 更新包签名私钥（缺失时自动生成并同步 `pubkey`） |

若 Apple secrets 配置不完整，workflow 会在编译前校验报错。

**本地联调**：在 `src-tauri/tauri.conf.json` 中把 `plugins.updater.endpoints` 临时改成本地静态服务地址，并加上 `"dangerousInsecureTransportProtocol": true`（HTTP 必需，仅用于本地测试），构建后用旧版本启动即可验证「检查 → 下载 → 安装 → 重启」全链路。验证完记得改回 GitHub 地址。

### Android 自签名发布

`build-android` job 在 `ubuntu-latest` 上安装 JDK 21、Android SDK Platform `android-37.0`、Build-Tools `37.0.0` 与 NDK `28.2.13676358`，调用 `scripts/build-android-release.sh --targets aarch64,armv7` 生成包含 arm64-v8a 与 armeabi-v7a 的通用 release APK，重命名为 `Super.Todo_<version>_android-universal.apk` 并随 Release 一起发布。该 APK 使用自签名证书，不参与桌面端的 `latest.json` 更新机制。构建脚本注入的 release `signingConfig` 显式启用 v1 / v2 / v3 签名（`enableV1Signing` / `enableV2Signing` / `enableV3Signing`）：AGP 在 `minSdk >= 24` 时默认只打 v2 签名，部分国产 ROM 安装器或旧版安装器解析不到包信息（提示缺少 package info / packageInfo is null），同时带 JAR 签名可保证手工下载后直接安装。

- **零配置**：未配置 secrets 时，workflow 每次运行都会临时生成一个新的自签名 keystore。APK 可以正常安装，但不同版本签名不同，用户升级时需要先卸载旧版。
- **保持升级兼容（推荐一次配置）**：在本机运行 `./scripts/setup-android-signing.sh`，脚本会用 `keytool` 生成固定自签名 JKS（也支持 `--keystore` 复用已有密钥）并上传以下 secrets，之后每个 Release 的 APK 都用同一证书签名，可直接覆盖安装升级：

| Secret | 说明 |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | JKS 文件的单行 base64 |
| `ANDROID_KEYSTORE_PASSWORD` | keystore 密码 |
| `ANDROID_KEY_ALIAS` | 签名别名（默认 `supertodo`） |

请离线备份该 keystore；丢失后无法再用同一签名发布升级包。

## 环境要求与快速开始

- Rust 稳定版（本项目验证于 Rust 1.100）与 `wasm32-unknown-unknown` 目标
- Dioxus CLI `dx` 0.7.x：`cargo binstall dioxus-cli` 或 `cargo install dioxus-cli`
- Tauri CLI 2.x：`cargo install tauri-cli --version "^2"`
- 平台依赖：macOS 需 Xcode Command Line Tools；Windows 需 MSVC 工具链与 WebView2；Linux 需 WebKitGTK 4.1 等（见 [Tauri prerequisites](https://tauri.app/start/prerequisites/)）
- Android：JDK 17+、Android SDK、NDK、Gradle（Tauri CLI 会使用 `ANDROID_HOME` / `NDK_HOME`），以及 `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android`
- iOS：macOS + Xcode（含 iOS SDK 与模拟器），Rust iOS targets（`aarch64-apple-ios`、`aarch64-apple-ios-sim`；`cargo tauri ios init` 可自动安装）

```bash
rustup target add wasm32-unknown-unknown
```

在仓库根目录执行：

```bash
# 开发模式：启动 dx serve 并打开桌面窗口（支持前端热重载）
cargo tauri dev

# 生产构建：在 macOS 上生成 .app 与 .dmg；在 Windows / Linux 上生成对应安装包
cargo tauri build
```

macOS / Apple Silicon 构建产物：

- `src-tauri/target/release/bundle/macos/Super Todo.app`
- `src-tauri/target/release/bundle/dmg/Super Todo_0.1.0_aarch64.dmg`

在本机测试 macOS 通知时，可用 `APPLE_SIGNING_IDENTITY=- cargo tauri build` 生成临时签名的应用，再将它安装到「应用程序」。

Windows 与 Linux 的产物位于 `src-tauri/target/release/bundle/` 下对应格式的目录。

## Android 构建

仓库已包含初始化好的 `src-tauri/gen/android` 工程，无需再次执行 `android init`。构建调试 APK：

```bash
cargo tauri android build --debug --apk --target aarch64
```

产物位于：

- `src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`

安装到已连接设备或模拟器：

```bash
adb install -r src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
adb shell am start -n com.supertodo.desktop/.MainActivity
```

开发调试可使用 `cargo tauri android dev`。构建自签名 Release APK：

- macOS / Linux：`scripts/build-android-release.sh`
- Windows：`scripts\build-android-release.cmd`（调用同目录的 PowerShell 脚本）

脚本兼容 macOS、Windows、Linux，不依赖 Python；会自动检测 Android SDK / NDK / JDK、补齐 Rust Android targets、把 `src-tauri/icons/android` 的启动图标同步到 Android 工程，并在缺少签名密钥时用 `keytool` 生成自签名 keystore（默认位于 `src-tauri/android-keystore/`，已加入 `.gitignore`，请妥善备份）。默认构建包含全部 ABI（arm64-v8a、armeabi-v7a、x86、x86_64）的 universal release APK，产物位于 `src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk`。

常用参数：

```bash
# 只构建 arm64
scripts/build-android-release.sh --targets aarch64
# 按 ABI 拆分 APK，并同时构建 AAB
scripts/build-android-release.sh --split-per-abi --aab
# 使用已有 keystore
scripts/build-android-release.sh --keystore /path/to/release.jks --key-alias my-key
```

Windows 下将参数改为 PowerShell 写法，例如 `scripts\build-android-release.cmd -Targets aarch64`。也可用环境变量 `ANDROID_HOME`、`NDK_HOME`、`JAVA_HOME` 指定工具链，用 `ANDROID_KEYSTORE_PATH` / `ANDROID_KEYSTORE_PASSWORD` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` 指定签名信息。如本机缺少 `src-tauri/gen/android`，脚本会自动执行 `cargo tauri android init --ci` 并重新应用签名配置与图标。

## iOS 构建

iOS 工程位于 `src-tauri/gen/apple/`（已加入 `.gitignore`，不随仓库提交）。首次构建前若目录不存在，在 `src-tauri` 下生成：

```bash
cargo tauri ios init --ci
```

模拟器调试构建（无需签名）：

```bash
cargo tauri ios build --debug --target aarch64-sim --no-sign
```

产物位于 `src-tauri/gen/apple/build/arm64-sim/Super Todo.app`。安装到已启动的模拟器前先做 ad-hoc 签名，然后安装并启动：

```bash
codesign --force --deep --sign - --identifier com.supertodo.desktop \
  "src-tauri/gen/apple/build/arm64-sim/Super Todo.app"
xcrun simctl install booted "src-tauri/gen/apple/build/arm64-sim/Super Todo.app"
xcrun simctl launch booted com.supertodo.desktop
```

真机调试构建使用 `--target aarch64`，产物为 `src-tauri/gen/apple/build/arm64/Super Todo.ipa`，需配置 Apple 开发者签名后才能安装到设备。开发调试也可使用 `cargo tauri ios dev`。

> 若重新运行 `cargo tauri ios init` 或 `xcodegen`，需确认 `project.yml` 的 `Externals` sources 排除了 `**/*.a`，避免已构建的 `libapp.a` 被当作资源重复拷贝导致构建失败。iOS 端目前未接入 `.github/workflows/release.yml` 与签名 IPA 发布流程。

## 仅浏览器预览前端

没有 Tauri 运行时也可以调试界面：

```bash
cd frontend
dx serve --web
```

此时 `bridge.js` 会自动切换到 localStorage 模拟后端（包含项目、任务、依赖图校验、撤销恢复与模拟 GitHub 同步状态），数据只保存在浏览器中；通过 `cargo tauri dev` 打开桌面应用时始终使用 Rust + SQLite + 真实 GitHub API 后端。

## 测试与检查

```bash
cd crates/todo-core && cargo test                  # 校验、筛选、排序、DAG 规则与图谱布局
cd crates/todo-store && cargo test                # SQLite、依赖、VACUUM 快照与撤销恢复
cd src-tauri && cargo test --lib                   # 同步配置/权限/错误映射、Tauri mock IPC 冒烟测试
cd crates/todo-mcp && cargo check                  # MCP server 编译检查
cd frontend && cargo check --target wasm32-unknown-unknown
```

## 说明

- `dx` 0.7.12 与 crates.io 上的 `dioxus` 0.7.10 属于同一 0.7 系列，但 CLI 的补丁版本检查会打印 `dx and dioxus versions are incompatible!` 警告；这是上游已知的过严检查，不影响构建和运行（见 Dioxus 讨论 #5454）。若要消除该提示，可安装与依赖一致的 `dioxus-cli 0.7.10`。
- `frontend/public/bridge.js` 中的 localStorage 模拟后端与模拟 GitHub 同步仅用于无 Tauri 运行时的浏览器预览；桌面端不会执行该路径。
- 本仓库的自动化测试不会访问真实 GitHub：真实桌面、Android 与 iOS 模拟器验证覆盖了快照导出、异步请求、401 鉴权失败映射与配置权限；真实仓库文件创建/更新需要你填入自己的 Contents 读写令牌。
- Android 验证记录：`cargo tauri android build --debug --apk --target aarch64` 成功生成 APK，在 API 35 arm64 模拟器中安装启动，通过 `adb` 实际操作验证了新增任务并写入私有 SQLite、打开同步设置并发出真实 GitHub API 请求、配置以 `0600` 权限落盘且令牌不进入 SQLite。
- iOS 验证记录：`cargo tauri ios build --debug --target aarch64-sim --no-sign` 成功生成模拟器 App，在 iPhone 18 Pro（iOS 27.3）模拟器中安装启动；通过 XCUITest 实际操作验证了任务/今天/图谱/我的四个 Tab、搜索、新建任务与语言/同步/项目弹窗，并对比 Android 确认输入框 16px 后聚焦不再自动缩放、主题卡片预览铺满。iOS 真机签名与自动发版尚未验证。
