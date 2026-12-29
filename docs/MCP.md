# 接入 AI Agent（MCP）

Super Todo 桌面端内置一个 **Streamable HTTP MCP server**，通过 `http://127.0.0.1:39393/mcp` 把项目、任务与任务依赖暴露给 AI agent。codex、opencode、workbuddy 等支持 MCP 的 agent 都可以接入，让 AI 帮你：

- **建立项目和任务**：创建项目、创建任务、设置截止日期/优先级、建立前置依赖
- **查询状态**：列出项目与任务、查看任务详情与统计、读取任务之间的依赖关系、查看关键路径
- **执行任务 AI 流程**：为任务编写执行描述或绘制流程图，配置流程定时触发，领取自动或手动生成的请求并回写执行结果

MCP server 与桌面 App 共用同一个 SQLite 数据库和同一套校验规则，AI 的写入会立即反映到桌面端；桌面端也会在约 1 秒内感知外部写入并刷新界面与提醒。

> 不包含 GitHub 同步工具。同步仍由桌面 App 负责。
> **桌面 App 启动时会自动启动内置 MCP server，并自动更新 agent 配置文件中的端点。**

## 1. 启动并配置

桌面 App 启动时会自动启动内置 HTTP MCP server，并把端点写入已安装的 agent 配置文件。在侧栏底部打开「设置」菜单 → 「AI Agent 接入」，在弹出的配置界面中：

- 启动后服务状态会显示已启动及端点地址；点击「**重新配置 Agent**」可再次写入配置（幂等，不覆盖其他配置），并显示每个 agent 的配置结果。
- 若服务已被手动停止，点击「**启动并配置 Agent**」会重新启动服务并写入配置。
- 点击「**停止 MCP 服务**」：临时停止本次运行的 MCP server，直到下次点击启动或重新启动桌面 App；重新启动时会再次自动写入配置。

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
| `get_task_ai_actions` | 查看任务的全部 AI 执行记录（含结果和错误）；流程触发与手动执行使用 `trigger=flow`，旧记录可能保留历史触发标记 |
| `list_ai_actions` | 列出 AI 执行请求，默认只返回 `pending`；支持按状态、触发时机（`flow` 或旧版标记）、任务过滤，附带任务上下文与 Prompt |
| `get_task_flow` | 读取任务的执行流程（可用 `flowId` 指定某条，默认第一条）：执行模式（`description` 描述 / `flow` 流程图）、描述文本、步骤与分支节点、连线、触发配置与渲染后的 Prompt |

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
| `create_step` | 在任务流程中创建步骤：默认追加到主流程末尾（end 前）；传 `decisionId` + `branchId` 时追加到对应分支末尾 |
| `update_step` | 修改步骤描述或完成状态 |
| `update_task_flow` | 更新任务流程（可用 `flowId` 指定某条，默认第一条）的执行模式（`name` 为流程名称，`flowMode` 取 `description`/`flow`）与任务描述（`description`）；`manualProgress` 更新任务的手动进度百分比 |
| `set_flow_trigger` | 配置任务流程触发：到达 `startAt` 时按任务描述/流程图启动一次 AI 执行；提供 `intervalMinutes` 可重复，可选 `repeatEndAt` |
| `run_task_flow` | 立即按任务某条执行流程的描述或流程图手动发起一次 AI 执行（可用 `flowId` 指定）；内容为空时失败 |
| `delete_step` | 删除步骤，并自动把其主流程上下游重新连接 |
| `claim_ai_action` | 原子领取一条待执行请求（`pending` → `running`），返回任务上下文与 Prompt；已被领取时失败 |
| `complete_ai_action` | 回写执行结果：`runId` + `status`（`succeeded` / `failed`）+ `result` 或 `error`；标记 `succeeded` 时必须提供非空 `result`，结果保存在任务内 |
| `cancel_ai_action` | 取消一条待执行的 AI 执行请求 |

### 任务流程 AI 执行

每个任务可以添加多个 AI 执行（`task_flows`），每条执行都有自己的内容与定时触发，分别在不同时间点运行；不再支持风险日期、截止日期或重复规则的个人 AI 动作。任务进度仅由用户手动填写：

1. 每条执行用 `flowMode` 选择 `description`（描述模式）或 `flow`（流程图模式）。描述模式下 AI 使用任务描述；流程图模式（高级）下在流程画布中绘制步骤、判断分支和循环，系统会把流程图渲染成文字大纲作为 AI 的 Prompt；流程节点本身不再配置单独的 AI 动作，步骤也不参与进度计算。
2. 用 `set_flow_trigger` 为当前执行配置定时触发（`startAt` 为本地时间 `YYYY-MM-DDTHH:MM`，可选 `intervalMinutes` 与重复结束时间 `repeatEndAt`）。到达触发时间且任务未完成时会生成一条 `pending` 的 AI 执行请求；同一执行上一轮请求仍为 `pending` / `running` 时新槽位会跳过，不同执行互不影响。
3. 也可以调用 `run_task_flow` 手动发起某条执行的请求；描述和流程图为空时触发会被跳过或拒绝。
4. Agent 使用 `list_ai_actions` 查看待执行请求（包含任务标题、备注、项目、日期、Prompt），用 `claim_ai_action` 领取，然后执行动作。
5. 使用 `complete_ai_action` 提交 `result`（或 `error`）与 `agent` 名称，结果写入执行记录并显示在任务界面；标记 `succeeded` 必须带非空 `result`。
6. 如需自动执行，可在桌面端「设置 → AI Agent 接入 → AI 自动执行」开启自动执行并选择本机 Agent。桌面端会自动检测已安装的 Codex、OpenCode、WorkBuddy（包括桌面应用内置 CLI 与常见的命令行安装位置），无需填写命令；未检测到本机 Agent 时请求会保持 `pending`，等待接入的 MCP Agent 领取，界面会显示安装/登录提示与「重新检测」。

桌面端任务行的 AI 状态标签、任务流程面板和任务概况会实时显示最近执行状态与结果；任务进度只在任务信息页手动输入；`complete_ai_action` 写入后会刷新桌面界面并参与 GitHub 备份同步。旧版本遗留的 `risk` / `due` / `step` 等执行记录仍可读取，但不会再产生新的触发请求。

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
