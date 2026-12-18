# 接入 AI Agent（MCP）

Super Todo 桌面端内置一个 **Streamable HTTP MCP server**，通过 `http://127.0.0.1:39393/mcp` 把项目、任务与任务依赖暴露给 AI agent。codex、opencode、workbuddy 等支持 MCP 的 agent 都可以接入，让 AI 帮你：

- **建立项目和任务**：创建项目、创建任务、设置截止日期/优先级、建立前置依赖
- **查询状态**：列出项目与任务、查看任务详情与统计、读取任务之间的依赖关系、查看关键路径

MCP server 与桌面 App 共用同一个 SQLite 数据库和同一套校验规则，AI 的写入会立即反映到桌面端；桌面端也会在约 1 秒内感知外部写入并刷新界面与提醒。

> 不包含 GitHub 同步工具。同步仍由桌面 App 负责。
> **桌面 App 启动时不会自动启动 MCP server，也不会写任何 agent 配置文件。**

## 1. 启动并配置

在桌面端侧栏底部打开「设置」菜单 → 「AI Agent 接入」，在弹出的配置界面中：

- 点击「**启动并配置 Agent**」：启动内置 HTTP MCP server，并把端点写入已安装的 agent 配置文件（幂等，不覆盖其他配置）。界面会显示服务状态、端点地址和每个 agent 的配置结果。
- 服务已启动时，点击「**重新配置 Agent**」：再次写入配置（用于安装新 agent 后补写）。
- 点击「**停止 MCP 服务**」：停止本次运行的 MCP server，直到下次点击「启动并配置 Agent」。

关闭桌面 App 时 MCP server 也随之停止。配置会自动创建缺失的配置文件，并合并到已有配置中，不会覆盖其他条目；已有 JSONC 注释也会保留。

端口默认 39393；若被占用会依次尝试后续端口，实际端口以配置界面显示为准。

## 2. 自动写入的 agent 配置

自动配置会**合并**到以下文件（不会覆盖已有内容，已含 `super-todo` 条目会自动更新端点）：

| Agent | Windows | macOS / Linux | 写入条目 |
| --- | --- | --- | --- |
| codex (CLI / IDE / 桌面) | `%USERPROFILE%\.codex\config.toml` | `~/.codex/config.toml`（或 `$CODEX_HOME/config.toml`） | `[mcp_servers.super-todo]` 表，`url = "http://127.0.0.1:<port>/mcp"` |
| opencode | `%USERPROFILE%\.config\opencode\opencode.json(c)` | `~/.config/opencode/opencode.json(c)`（或 `$XDG_CONFIG_HOME/opencode/...`、`$OPENCODE_CONFIG`） | `mcp.super-todo`，`type: "remote"` |
| workbuddy | `%USERPROFILE%\.workbuddy\mcp.json` | `~/.workbuddy/mcp.json` | `mcpServers.super-todo`，`type: "streamableHttp"` |
| workbuddy-code | `%USERPROFILE%\.codebuddy\mcp.json` | `~/.codebuddy/mcp.json`（或已有的 `.mcp.json` / `~/.codebuddy.json`） | `mcpServers.super-todo`，`type: "streamableHttp"` |

配置文件不存在时会自动创建。opencode 若已有 `opencode.jsonc` 会写入该文件并保留注释。

## 3. 手动配置（兜底）

如果自动配置未生效（例如 agent 安装在自定义位置），可以按下面格式手动添加一次。端点地址从桌面端设置菜单读取。

### codex

编辑 `~/.codex/config.toml`：

```toml
[mcp_servers.super-todo]
url = "http://127.0.0.1:39393/mcp"
```

或用命令行：

```bash
codex mcp add super-todo --url http://127.0.0.1:39393/mcp
```

运行 `codex mcp list` 或在 TUI 中输入 `/mcp` 查看连接状态。

### opencode

编辑 `~/.config/opencode/opencode.json`：

```json
{
  "mcp": {
    "super-todo": {
      "type": "remote",
      "url": "http://127.0.0.1:39393/mcp",
      "enabled": true
    }
  }
}
```

### workbuddy

编辑 `~/.workbuddy/mcp.json`：

```json
{
  "mcpServers": {
    "super-todo": {
      "type": "streamableHttp",
      "url": "http://127.0.0.1:39393/mcp"
    }
  }
}
```

保存后在 WorkBuddy 的 MCP 管理界面找到 `super-todo`，点击「信任」启用。

## 4. 独立 stdio 二进制（可选）

仓库仍提供独立的 stdio MCP server，供不使用内置 HTTP 端点的场景：

```bash
cd crates/todo-mcp
cargo build --release
# 产物：crates/todo-mcp/target/release/super-todo-mcp
```

它读取桌面 App 的数据目录数据库（macOS: `~/Library/Application Support/com.supertodo.desktop/super-todo.db`），可用 `--db <路径>` 或 `SUPER_TODO_DB` 环境变量覆盖。stdio server 与内置 HTTP server 共用同一套工具实现。

## 5. 工具列表

### 只读工具

| 工具 | 说明 |
| --- | --- |
| `get_snapshot` | 获取完整状态：所有项目、任务和依赖边 |
| `list_projects` | 列出项目，含待办/总任务数 |
| `list_tasks` | 列出任务及丰富状态（项目、前置、后续、阻塞、风险）；支持按项目、完成状态、智能视图、文本过滤 |
| `get_task` | 按 id 查看单个任务及其状态 |
| `get_stats` | 聚合统计：总数、今日/即将到来/风险、项目与依赖数量 |
| `list_dependencies` | 列出所有依赖边，含任务标题与前置是否完成 |
| `get_task_dependencies` | 查看单个任务的完整依赖上下文：前置、后续、未完成阻塞、关键路径位置 |
| `get_critical_path` | 找出最长前置依赖链（关键路径），返回有序任务 id |
| `query_tasks` | 按标题与备注做不区分大小写的文本搜索 |

### 写入工具

| 工具 | 说明 |
| --- | --- |
| `create_project` | 创建项目（名称唯一，最长 48 字） |
| `update_project` | 重命名/改色项目 |
| `delete_project` | 删除项目；任务移入默认项目，依赖保留；默认项目（id 1）不可删 |
| `complete_project` | 一次把项目内所有未完成任务标记完成 |
| `create_task` | 创建任务；可带 `dependsOnIds` 前置依赖；日期格式 `YYYY-MM-DDTHH:MM` |
| `update_task` | 更新任务；传 `dependsOnIds` 整体替换前置，省略则保持不变 |
| `complete_task` | 切换任务完成状态；有未完成前置时会被拒绝；恢复时会级联恢复已完成后续 |
| `delete_task` | 删除任务；相关依赖边一并移除 |
| `add_dependency` | 为一个任务添加前置依赖；自动拦截自依赖、重复、循环 |
| `remove_dependency` | 移除任务的一个前置依赖 |
| `clear_completed` | 永久删除所有已完成任务 |

### 依赖语义

依赖边 `todo -> depends_on` 表示「`todo` 的前置是 `depends_on`」。系统始终保持这些不变量（MCP server 与桌面 App 共用同一套校验）：

1. 依赖图是有向无环图，禁止自依赖与循环。
2. 未完成的任务只有在所有直接前置完成后才能完成。
3. 已完成任务不能新增未完成的前置。
4. 恢复已完成任务时，所有已完成的下游任务会一并恢复为待办。
5. 删除任务会级联删除相关依赖边。

## 6. 使用示例

接入后，可以直接用自然语言让 AI 操作，例如：

- 「新建一个项目叫‘Q1 发布’，在里面创建一个任务‘写设计文档’，截止本周五 18:00」
- 「把‘写设计文档’设为‘评审设计’的前置依赖」
- 「列出‘工作’项目里所有未完成且已逾期的任务」
- 「现在有哪些任务处于风险状态？给我统计」
- 「查看任务 12 依赖了哪些任务，它在关键路径上吗？」

## 7. 即时刷新机制

MCP server 在每次成功写入后，会在数据库旁写入一个变更戳文件 `super-todo.mcp-changed`。桌面 App 通过 Tauri 命令 `external_change_stamp` 轮询该文件（前端每秒一次）：

- 发现变更戳变化 → 重新拉取 `bootstrap` 快照并刷新整个界面；
- 同时后端重新计算系统提醒，使 AI 的改动也反映到通知计划中；
- 若开启了 GitHub 同步，刷新后会自动触发一次合并同步。

浏览器预览模式（`dx serve`，无 Tauri 运行时）下该命令返回空串，轮询不会产生错误。
