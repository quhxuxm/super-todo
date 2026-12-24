# Super Todo

一个使用 **Rust + Tauri 2 + Dioxus 0.7 + SQLite** 构建的跨平台待办应用，支持 macOS、Windows、Linux 与 Android。除了常规项目与任务管理，它支持在任务之间建立**前置依赖**（有向无环图），提供可自由排布与编辑的**项目依赖图谱**、任务 AI 动作与本机 MCP 接入，还可以选择性地开启 **GitHub 仓库同步**，把本地 SQLite 直接备份到你指定的 Git 仓库文件。

界面由 Dioxus 编译为 WebAssembly，后端通过 Tauri 命令读写本机 SQLite；应用本地优先，无需依赖任何在线服务。桌面端启动时会静默检查 GitHub Releases 更新；主动开启 GitHub 同步后还会访问 GitHub API。AI 相关能力由本机 Agent 或本机 MCP 服务提供。

![依赖图谱总览：侧栏、项目备注面板、布局与工具栏、任务卡片与跨项目节点](docs/graph-overview.png)

## 功能

### 界面风格

- 侧栏底部的「设置」按钮打开配置菜单，显示「界面风格」（暖纸）、「界面语言」（简体中文）、「GitHub 配置」（如 `quhuxm/super-todo`）、「AI Agent 接入」（未启动 / 已启动）、「数据存储位置」（SQLite 数据库）以及桌面端的「检查更新」（手动检查），点击菜单外任意位置或再次点击按钮即可收起。后续配置项统一加在这个菜单里。
- 在配置菜单中点击「界面语言」，可在简体中文与 English 之间切换：侧栏、视图、弹窗、依赖图谱、日期格式、提示消息以及后端返回的校验与同步错误都会使用所选语言；切换立即生效并保存在本机，下次打开自动恢复。
- 在配置菜单中点击「界面风格」，可预览并选择 **暖纸（默认）**、**GitHub 浅色**、**GitHub 深色**、**VS Code 浅色**、**VS Code 深色**或 **Nord 深色**共 6 套主题；切换立即应用到任务列表、依赖图谱和弹窗，主题保存在当前设备，下次打开自动恢复。
- **数据存储位置（桌面端）**：在配置菜单中点击「数据存储位置」，可以手动输入或用系统文件夹选择器指定 `super-todo.db` 所在目录。保存后重启应用生效；目标目录已有 `super-todo.db` 时直接使用该文件，否则通过 `VACUUM INTO` 把当前数据完整复制过去。选择保存在平台配置目录的 `app-settings.json`（Unix 下文件权限 `0600`），移动后独立 `super-todo-mcp` 也会自动读取该位置；Android 仍使用应用私有数据目录。
- 桌面版将鼠标移到侧栏右边缘即可看到拖动提示，可拖动边缘调整宽度，也可用 Tab 聚焦边缘后按左右方向键调整。点击侧栏顶部的箭头可收起或展开侧栏，收起后仍可通过图标切换视图和项目。宽度和展开状态保存在当前设备。
- **智能视图与固定项目**：侧栏「智能视图」包含全部任务、今天、即将到来、依赖图谱与已完成；「我的项目」区域只显示已固定的项目，右侧网格图标按钮打开「项目列表」弹窗。在弹窗中可以搜索项目，按「名字 / 创建日期 / 任务数」列排序，展开或折叠名称含 `/` 的项目组（例如 `a/b`、`a/c` 归入 `a` 组），逐个或整组固定/取消固定项目，当前选中的项目会优先排列，也可以点击「+ 新建项目」。底部显示「已固定 N 个项目」。拖拽侧栏中的已固定项目可调整顺序，并映射回完整项目列表顺序（通过 `reorder_lists` 持久化）。手机端的项目条改为横向滑动，放不下时显示「展开全部项目」按钮。

![界面风格弹窗：暖纸（默认）等 6 套主题](docs/themes.png)

![侧栏底部「设置」配置菜单及各项当前取值](docs/menu.png)

![项目列表弹窗：搜索、按名字/创建日期/任务数排序、已固定项目与固定开关](docs/projects.png)

### 系统托盘（Windows / macOS / Linux 桌面端）

- 最小化主窗口时，窗口从任务栏收起，只在系统托盘（macOS 为菜单栏）保留图标；应用继续在后台运行并按时发送提醒
- 单击托盘图标，或在托盘菜单中选「显示主窗口」，即可恢复并聚焦窗口；菜单中的「退出 Super Todo」真正退出应用
- macOS 收起到托盘时会同时隐藏 Dock 图标，恢复后重新显示；此时关闭窗口也是收起到托盘，仍可用 `⌘Q` 或托盘菜单退出
- Windows / Linux 上关闭窗口仍是退出应用；Linux 的托盘（AppIndicator）只响应菜单，请用「显示主窗口」恢复（GNOME 需要安装 AppIndicator 扩展才能显示托盘图标）
- 应用已在运行时，再次从 Finder、Launchpad 或桌面快捷方式启动，不会打开第二个实例，而是恢复并聚焦当前窗口；macOS 点击 Dock 图标同样会唤回窗口

### 任务 AI 动作

- 每个任务可以为「风险阈值触发」和「截止时间触发」分别配置一个 AI 动作：在「编辑任务」弹窗切换到「AI 动作」标签，或从任务详情/概况弹窗打开「配置 AI 动作」，在独立对话框中设置开关与动作说明（Prompt）。
- 到达风险阈值时间或截止时间且任务未完成时，后端调度器会自动生成一条待执行的 AI 动作请求；同一任务、触发时机与时间点只触发一次，修改日期后可重新触发，应用关闭期间错过的触发会在下次启动补触发一次，任务完成或禁用动作会取消未执行的请求。
- **结果记录到任务**：AI 执行结果单独保存在任务的 AI 记录中，不修改原有备注；任务行显示状态标签（待执行 / 执行中 / AI 已完成 / 失败）与结果摘要，任务列表内可展开查看 AI 结果卡片，任务详情展示完整结果、触发时间、来源与历史记录，并支持「重新执行」。图谱节点与卡片也会显示 AI 标记。
- **与 AI Agent 沟通**：应用会自动检测本机安装的 Codex、OpenCode 和 WorkBuddy（桌面应用或命令行版，自动处理 GUI 应用的 PATH 与常见安装位置）。「设置 → AI Agent 接入」弹窗分为 **「MCP 接入」** 与 **「AI 动作自动执行」** 两个标签：在后者中可搜索 Agent、查看检测状态、选择 AI 模型（通过 `ai_list_models` / `ai_list_all_models` 获取模型列表）、保存设置与重新检测；开启并选择检测到的 Agent 后，到点即自动调用并把输出/错误写回任务。也可以不选择本机 Agent，由接入的 MCP Agent 通过 `list_ai_actions` 查看待执行请求、`claim_ai_action` 领取、`complete_ai_action` 回写结果；未检测到本机 Agent 时界面会给出说明与重新检测入口。相关 MCP 接口见 [docs/MCP.md](docs/MCP.md)。
- 任务 AI 配置、执行记录随 SQLite 数据库一起保存并参与 GitHub 备份同步。

### 任务依赖

- **设置前置依赖**：在任务编辑弹窗的「前置依赖」区域按标题搜索、按所属项目筛选并添加必须先完成的任务；候选列表会显示任务所属项目，一个任务可以有多个前置，也可以被多个后续任务依赖
- **创建依赖任务**：在前置依赖区域点击「创建依赖任务」会打开完整的新任务编辑弹窗（标题、备注、所属项目、截止日期、优先级）；保存后自动创建任务并选为当前任务的前置依赖，同时保留原编辑弹窗中尚未保存的内容；取消或按 `Esc` 仅关闭新建弹窗并返回原任务编辑框；已完成任务不提供创建入口
- **阻塞保护**：存在未完成前置时，任务显示「等待 N 项前置」，复选框被锁定且后端会拒绝直接完成
- **完成不变量**：已完成任务不能新增未完成的前置；恢复前置任务时，所有已完成的下游任务会一并恢复为待办，并显示提醒
- **循环依赖防护**：后端校验 + 编辑弹窗候选列表双重拦截；会形成循环或违反完成不变量的候选任务不可选择并显示原因
- **自动清理与撤销恢复**：删除任务会级联移除相关依赖边；点击 Toast 的「撤销」会同时恢复任务本身、它的前置依赖和依赖它的后续任务
- **列表状态可见**：任务行显示等待 / 前置已就绪 / 被 N 项依赖等标签

![编辑任务弹窗：「任务信息」与「AI 动作」标签、外部开关、富文本备注、日期与前置依赖](docs/graph.png)

### 项目依赖图谱

- 侧栏「依赖图谱」视图：参与依赖的任务按拓扑层级**从左到右**排布，箭头由前置任务指向后续任务；同一层级超过 3 项时自动折成多列网格，不会堆成一长列
- **按项目切换**：默认接续最近查看的项目。在侧栏「我的项目」中选择其他项目，图谱会切换到该项目；点击项目行的「打开任务列表」图标可直接进入该项目的任务列表。侧栏收起时，点击图谱顶部的当前项目名可临时展开侧栏，选中项目后自动收回
- **项目备注面板**：图谱页头同样显示当前项目的富文本备注摘要与「更多 >」入口，点击可打开完整的项目备注弹窗；下方显示「N 个任务 · M 条依赖」统计与「横排 / 竖排 / 树形 / 星形」排列方式切换
- **跨项目依赖**：前置任务属于其他项目时，图谱中会出现一个标明项目名的虚线方块，并用紫色点线与等待它的任务相连；单击方块聚焦这条跨项目链路，双击（触屏连续轻点两下）切换到该项目的图谱。详情弹窗和任务状态仍会标注前置所属项目
- **拖拽节点与整体移动**：按住任务卡片或跨项目方块即可拖到任意位置，连线会跟随节点，并根据两个节点的相对位置动态切换连接边；可在画布空白处框选多个节点并整体拖动。节点位置固定在编辑后保持，直到显式点击「重新排列任务」才恢复自动布局；位置按项目持久化到 SQLite 的 `graphState`，重启后仍会恢复。点击「重新排列任务」可清除手动位置、恢复自动布局并将图谱居中
- **卡片尺寸与内容**：任务卡片右下角有拖拽手柄，可调整卡片大小并持久化；卡片内显示富文本备注摘要、AI 标记与外部/风险等状态标识
- **外部项目依赖**：当前项目任务依赖其他项目中的任务时，依赖图谱会把外部项目显示为一个独立节点。当外部项目中被依赖的任务全部完成、外部依赖就绪后，指向它的跨项目连线会由紫色变为绿色
- **连线样式与折点**：可切换「直线 / 曲线」连接线；双击线段添加折点，拖动折点调整走线；连线或折点的右键菜单提供「清除折点」与「删除依赖」
- **拖拽连线改依赖**：鼠标悬停任务卡片时，其右侧（竖排/树形为下方）出现「+」连接点；按住它拖到另一个任务，即把原任务设为目标的前置依赖，原有连线不变。也可以直接按住任意依赖连线拖到另一个任务：该连线会从原目标改接到新目标（原目标去掉该前置，新目标增加该前置）。拖拽时显示虚线预览并高亮目标卡片，连接端会动态调整到节点朝向目标的合适边缘并吸附到目标连接点；自依赖、重复连线、循环依赖以及已完成任务新增未完成前置会被拦截。触屏上连接点常驻显示
- **边缘自动滚动**：拖动任务时，指针进入画布边缘区域后画布开始滚动，越靠近边缘越快（最高约 420 像素/秒），移回区域中间立即停止；任务卡片始终停留在可视区内，到达画布尽头时画布会继续向外扩展
- **画布滚动**：画布随可视区和任务位置调整大小；任务超出可视区时图内出现滚动条，可用鼠标滚轮或触摸滑动浏览，也可按住空白处拖拽平移
- 节点状态一目了然：绿色已完成、琥珀色虚线框等待中、珊瑚色圆点可开始；连线区分「前置已完成」（绿色实线）与「前置未完成」（琥珀色虚线），图例说明流向、已完成、未完成、风险、关键与跨项目
- **单击聚焦完整链路**：单击节点即高亮它的全部上游前置与下游后续，淡化无关任务，并把相关连线提升到节点上方避免被卡片遮挡；拖拽任务时自动聚焦被拖拽的任务，拖拽连线或画布时保持焦点不变；单击空白处、按 `Esc` 或切换到其他节点即可取消或更改焦点
- **回退与重做**：点击图谱工具栏的「回退 / 重做」，或按 `⌘Z` / `Ctrl+Z` 与 `⌘⇧Z` / `Ctrl+Shift+Z`（或 `Ctrl+Y`），可连续回退/重做最近 100 步图谱相关更改，不受 Toast 消失限制；覆盖依赖连线新增/删除/改接、节点位置与尺寸调整、折点与连线样式、重新排列与排列方式切换、箭头方向反转，以及图谱内任务编辑与完成状态切换。Toast 上的「撤销」与工具栏「回退」共享同一历史栈
- **禅模式**：点击工具栏的全屏/禅模式按钮隐藏周围界面，专注展示图谱画布；按 `Esc` 退出
- **右键菜单**：画布右键可「新建任务」「取消聚焦」；节点菜单可打开「任务概况」、编辑任务与依赖、标记完成/恢复待办、删除当前任务；连线菜单可「清除折点」「删除依赖」
- **双击节点查看详情**：鼠标双击或触屏连续轻点两下节点，即可在弹窗中查看前置与后续任务并直接操作
- 风险标识：超过风险阈值且未完成的任务在任务行、图谱节点和详情弹窗中显示红色风险标记
- **箭头方向与关键路径**：工具栏可在「前置→后续 / 后续→前置」之间切换箭头流向；点击「关键路径」直接在画布中高亮项目内最长的前置依赖链及其任务节点
- **缩放画布**：支持 50%–200% 缩放及一键重置。鼠标滚轮、触摸板双指滑动或捏合手势都能直接缩放，缩放以指针位置为中心，画面不会跳动；WebKit/macOS 上的捏合手势已做防重复处理，缩放后仍可拖拽平移
- **排列方式**：图谱上方可切换「横排 / 竖排 / 树形 / 星形」四种自动布局。横排按拓扑层级从左到右（默认）；竖排按层级从上到下；树形把根任务放在顶部，子任务居中排在其主前置下方；星形把关联最多的任务放在中心，其余任务按相隔层数分布在外圈，孤立的依赖对放在外圈。连线随布局改为横向曲线、纵向曲线或直线，切换后清除该项目的手动拖拽位置并记住选择，导出的图片也使用当前排列方式
- **导出图片**：图谱右上角「导出图片」把整张图谱生成 2 倍分辨率的 PNG（不受当前滚动位置影响），包含标题、项目名、任务与依赖数量、导出时间、当前主题配色、关键路径高亮状态、外部任务标识、跨项目方块与连线以及图例。桌面端导出时弹出系统保存对话框，默认定位到「图片」文件夹（不可用时依次回退到「下载」、主目录）并预填文件名，可自行选择任意保存位置，取消则不保存，覆盖已有文件由系统对话框确认；Android 保存到应用数据目录下的 exports；保存后自动补齐 `.png` 扩展名，完成后 Toast 显示完整保存路径
- 弹窗展示任务状态、风险阈值、前置/后续任务列表，可直接「标记为完成 / 恢复为待办」或「编辑任务与依赖」
- 尚未参与依赖的任务也以卡片显示在同一画布上，默认排在依赖链下方；双击卡片可查看详情并编辑依赖，导出的图片也包含这些任务
- 支持搜索过滤、空状态引导；画布内容超出时可滚动查看

### AI Agent 接入（MCP）

桌面端内置 Streamable HTTP MCP server，默认端点 `http://127.0.0.1:39393/mcp`（默认不启动，端口被占用时依次尝试后续端口，实际端口以界面显示为准）。在「设置 → AI Agent 接入 → MCP 接入」中点击「启动并配置 Agent」后，会启动服务并把端点合并写入已安装的 codex、opencode、workbuddy 与 workbuddy-code 配置文件（包括 `~/.codebuddy/mcp.json`）；还可随时「重新配置 Agent」或「停止 MCP 服务」。

MCP 工具覆盖项目备注与任务 AI 动作：`update_project`、`get_task_ai_actions`、`set_task_ai_action`、`clear_task_ai_action`、`list_ai_actions`、`claim_ai_action`、`complete_ai_action`、`cancel_ai_action`，以及 `get_snapshot`、`list_projects`、`list_tasks`、`get_task`、`get_stats`、`list_dependencies`、`get_task_dependencies`、`get_critical_path`、`query_tasks`、`create_project`、`delete_project`、`complete_project`、`create_task`、`update_task`、`complete_task`、`delete_task`、`add_dependency`、`remove_dependency`、`clear_completed`。MCP server 与桌面 App 共用同一个 SQLite 数据库和同一套校验规则；桌面端每约 1 秒轮询 `external_change_stamp`，因此 AI 的写入会近乎实时地反映到桌面界面、提醒与同步。另提供独立 stdio 二进制 `super-todo-mcp`，它会从平台配置目录的 `app-settings.json` 读取 `sqliteDir` 以跟随自定义数据存储位置（也可用 `--db` 或 `SUPER_TODO_DB` 覆盖）。详见 [docs/MCP.md](docs/MCP.md)。

### GitHub 仓库同步（可选）

- **默认关闭**：不开启时所有数据只保存在本机 SQLite，GitHub 同步本身不产生网络请求；但桌面端启动时仍会静默检查 GitHub Releases 更新（见「自动更新」）
- **指定仓库**：在「GitHub 仓库同步」弹窗中填写 `owner/repo`（或粘贴 GitHub 仓库地址）、分支和文件路径，即可把本地 SQLite 以 `VACUUM INTO` 生成一致性快照，base64 编码后提交为仓库中的 `super-todo.db.b64`
- **私有仓库可用**：令牌只需具备目标仓库的 Contents 读写权限；需要自动创建仓库时，还需创建仓库权限（classic token 勾选 `repo`，fine-grained token 授予 Administration 读写且仓库范围为 All repositories）
- **自动创建仓库与分支**：同步时若配置的仓库或分支不存在，会使用令牌自动创建私有仓库和分支（空仓库会以首次备份建立初始提交），无需预先手动创建
- **自动同步**：应用启动和每次本地数据变更后都会后台同步，同样以较新的一方为准。同步期间的连续修改会合并为一次后续同步
- **手动同步**：点击侧栏底部的「GitHub 同步」按钮，立即比较两边版本：GitHub 数据较新时获取 GitHub 最新数据并替换本机，本机数据较新时把本机数据更新到 GitHub，两边一致时不做改动；仓库没有备份时上传本机数据库。完成后提示实际发生的是拉取、上传还是无需更新
- **侧栏状态与配置**：底部常驻「GitHub 同步」按钮和状态点（未启用 / 正在同步 / 已同步 / 同步失败），点击按钮立即同步，未启用时会打开配置。设置菜单中的「GitHub 配置」与弹窗中的「保存设置」只负责保存仓库、分支、令牌等配置，不会触发同步
- **错误可读**：令牌无效（401）、缺少 Contents 权限或限流（403）、仓库/分支/文件不存在（404）、网络不可用等情况有对应中文提示
- **令牌安全**：访问令牌只保存在本机配置文件中，不会写入 SQLite，不会返回给前端回显（令牌框显示「已保存在本机，留空表示不修改」），也不会随备份上传
- **版本规则**：每次修改任务、依赖或项目都会记录数据库修改时间，包括删除和撤销。同步以设备时钟记录的最后修改时间为准，同一时间的不同版本以 GitHub 为准。同步替换整个数据库，各设备的独立修改不会合并。旧备份没有数据库修改时间时，使用其中已有的记录时间估算

![GitHub 仓库同步弹窗：启用开关、令牌提示、仓库/分支/文件路径与上次同步信息](docs/sync.png)

### Android 应用

- Android 使用独立的 `AndroidShell` 界面与专属样式（`frontend/assets/android.css`），并非桌面端侧栏的紧凑复用；任务、依赖规则、SQLite 数据库、GitHub 同步与通知逻辑与桌面端共用
- 底部导航固定为 **任务 / 今天 / +（新建任务）/ 图谱 / 我的** 五项
- **任务页**：标题「我的任务」，顶部「今日进度」卡片显示完成比例（如 `2/7 已完成 29%`），下面是搜索框与可横向滑动的已固定项目标签（含「全部」与「展开全部项目」），任务按「待办 / 已完成」分区；点击任务打开任务详情底部抽屉，点击 `+` 打开新建任务底部抽屉
- **今天页**：按日历选择日期展示当天任务与进度；**图谱页**：展示依赖链路、节点聚焦与关键路径；**我的页**：提供界面风格、界面语言、GitHub 仓库同步、立即同步、管理项目列表与新建项目
- 触控友好：输入框使用 16px 字体避免 WebView 自动缩放，适配刘海/手势条安全区域；切换视图时不自动弹出软键盘，弹窗自适应窄屏并支持内部滚动

![Android「我的任务」：今日进度卡片、已固定项目横向标签、待办/已完成分区与底部导航](docs/android.png)

### 系统通知与声音

- 提醒标题区分「任务截止提醒」和「任务风险提醒」，正文带任务标题。每个未完成任务按两种类型各安排一条提醒，通知 ID 由任务 ID 与类型决定
- 应用启动、任务增删改/完成/恢复/清空、项目变更、MCP 外部写入以及 GitHub 同步拉回新数据后都会重新计算整批提醒：按最新任务状态取消旧提醒并更新调度
- 声音与弹窗：Android 使用「任务提醒」通知通道（`High` 重要性，系统默认提示音 + 抬头弹窗 + 振动）；若需要自定义铃声，把音频放到 `gen/android/app/src/main/res/raw/` 后为通道设置对应资源名即可
- Android 13+（API 33）在启动时通过 `tauri-plugin-notification` 请求 `POST_NOTIFICATIONS` 运行时权限；拒绝后系统不显示通知，应用其余功能不受影响
- 平台限制（如实说明）：
  - macOS 使用系统通知中心安排截止和风险提醒。将签名后的应用复制到「应用程序」后打开，首次安排提醒时允许横幅与声音，退出应用后系统也可投递。可在「系统设置 → 通知 → Super Todo」调整横幅和声音
  - Windows/Linux 使用应用内定时器，应用运行时通过 Tauri 插件发出提醒
  - Android 使用插件的 OS 调度，到点提醒可由系统 AlarmManager 触发，应用退到后台或进程被系统回收后仍可显示（需已授予通知权限）。Android 12+ 可在系统设置的「闹钟和提醒」中允许精确提醒，否则系统可能延迟投递
  - 浏览器预览在支持 Web Notification API 且已授权时使用页面内定时器提醒，关闭页面后定时器即停止

### 项目与任务

- **智能视图**：全部任务、今天（含逾期）、即将到来、依赖图谱、已完成
- **项目组织**：每个任务都必须属于一个项目；未指定或项目不可用时自动归入「默认项目」；项目视图显示待办数量
- **进度统计**：侧栏可切换整体与各项目的进度，显示完成比例和任务数量；打开项目或切换依赖图谱的项目时自动查看对应进度
- **自定义项目**：新建、改名、换色、编辑项目富文本备注，项目视图与依赖图谱页头以内联 `ProjectNotesPanel`（含「更多 >」按钮）展示摘要，点击可打开独立的 `ProjectNotesModal` 查看全文并编辑；删除项目时任务自动移入「默认项目」，依赖关系保持不变
- **任务管理**：快速添加栏提供项目、优先级与日期选项；「编辑任务」弹窗分为「任务信息」与「AI 动作」标签，可编辑标题（右侧「外部」开关）、备注、所属项目、截止日期、风险阈值、优先级与前置依赖；备注使用独立弹窗中的富文本编辑器，任务列表直接渲染富文本摘要，单击任务弹出只读富文本备注页面（任务概况），双击进入任务编辑页面
- **富文本编辑器**：支持标题（H2）、正文、加粗/斜体/下划线/删除线、有序/无序列表、增加/减少缩进、引用、代码、插入链接与移除链接、清除格式、插入图片（图片 URL 或本地文件）、撤销/重做，并显示可见字符计数；任务备注与项目备注上限均为 40000 字（`NOTES_MAX_CHARS` / `LIST_NOTES_MAX_CHARS`）
- **外部任务**：任务编辑弹窗和「创建依赖任务」弹窗的任务标题输入框右侧有「外部」标签开关，用来标记需要等待其他人或外部条件、自己无法直接推进的任务。标记后任务行左侧出现蓝色竖条并显示蓝底「外部」标签；依赖图谱中该节点使用加粗亮蓝色边框与淡蓝底色、蓝底「外部」角标（与关键路径的紫色区分开），状态显示为「等待外部」，详情弹窗中也有对应标识。该标记随任务保存并参与同步，旧数据库升级后默认不是外部任务
- **风险阈值**：默认为截止日期，可单独提前；超过阈值且未完成的任务标记为风险，当天不计入风险
- **视图分组**：今天按「已逾期 / 今天」分组，即将到来按日期分组，项目内区分「待完成 / 已完成」；所有任务分组均可点击分组标题折叠或展开
- **搜索**：按标题与备注实时过滤（不区分大小写），支持 `/` 与 `⌘K` / `Ctrl+K` 聚焦搜索框
- **完成项目**：项目视图提供「完成项目」按钮，一次把项目内所有未完成任务标记为已完成；操作前有确认弹窗并显示任务数量，其他项目不受影响
- **安全删除**：单条删除提供 6.5 秒「撤销」；删除项目与清除已完成均有确认弹窗
- **本地持久化**：SQLite（WAL 模式）+ 数据库迁移 + 默认项目种子；重启后任务、项目与依赖关系仍在
- **界面细节**：自适应窗口（最小 980×660）、随主题配色的日历选择器（切换月份、用上下按钮分别调整小时和分钟、今天/清除快捷操作）、醒目的日期卡片与「今天 / 明天」快捷按钮、空状态、加载/错误重试、操作 Toast、`prefers-reduced-motion` 适配、应用图标
- **分钟级日期**：截止日期与风险阈值保存为本地时间 `YYYY-MM-DDTHH:MM`；新建时默认 `09:00`，旧版仅含日期的数据升级后补为当天 `00:00`。任务行、即将到来分组、图谱节点与详情中的短标签只在设置了非午夜时间时追加 `HH:MM`，整天截止保持简洁
- **到点提醒**：每个未完成任务按「截止」和「风险」各安排一条系统通知（弹窗 + 声音），到设定分钟触发；完成任务、删除、修改日期或撤销删除后重新计算，不会重复或残留。过去的日期不会补发提醒

![全部任务视图：快速添加栏、可折叠「待完成」分组、富文本备注与依赖/AI/风险标签及 AI 结果卡片](docs/preview.png)

## 依赖规则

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
│   ├── src/ai.rs              # 任务 AI 动作类型、触发计算与 Prompt 校验
│   ├── src/graph.rs           # 依赖 DAG 校验、阻塞/后续计算、拓扑分层布局
│   ├── src/i18n.rs            # 中英文文本表
│   └── src/sync.rs            # GitHub 同步配置/结果类型（不含令牌）
├── crates/todo-store/         # 共享 SQLite 存储层（桌面端与 MCP server 共用）
│   ├── src/lib.rs
│   └── src/db.rs              # rusqlite 数据访问、迁移、事务、级联、VACUUM INTO 快照
├── crates/todo-mcp/           # MCP server（stdio 二进制 + HTTP 服务）
│   ├── src/lib.rs             # TodoMcpServer 与工具实现
│   ├── src/server.rs          # rmcp 工具定义：项目/任务/依赖/AI 动作
│   ├── src/args.rs            # CLI 参数
│   └── src/main.rs            # CLI 入口与数据库路径解析（读取 sqliteDir）
├── src-tauri/                 # Tauri 2 后端
│   ├── src/lib.rs             # #[tauri::command]、状态管理与异步同步
│   ├── src/ai_actions.rs      # AI 动作调度器与 Agent CLI 自动执行
│   ├── src/agent_config.rs    # 检测本机 Agent 并写入 MCP 配置
│   ├── src/github.rs          # 同步配置存储、仓库提交、错误映射
│   ├── src/notifications.rs   # 提醒计划计算与系统通知调度
│   ├── src/notifications/macos.rs  # macOS 系统通知实现
│   ├── src/storage.rs         # SQLite 数据存储位置迁移
│   ├── src/updater.rs         # 自动更新检查、下载、安装与重启
│   ├── src/tray.rs            # 系统托盘
│   ├── src/ipc_tests.rs       # Tauri mock IPC 冒烟测试
│   ├── tauri.conf.json        # 窗口、构建钩子、打包与 updater 配置
│   └── gen/android/           # Tauri Android 工程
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
│   ├── assets/main.css, android.css  # 桌面与 Android 界面样式
│   └── public/bridge.js       # Tauri IPC 桥接 + 浏览器预览用 localStorage mock
├── scripts/                   # release.sh / build-android-release.* / run-dx.cmd
└── docs/                      # 截图与 MCP 文档
```

数据流：

1. `cargo tauri dev` 启动 `dx serve`（开发服务器，端口 `1420`），随后运行桌面窗口；Windows 下 `scripts/run-dx.cmd` 对 `dx` 做了一层封装。
2. 前端通过 `bridge.js` 调用 `window.__TAURI_INTERNALS__.invoke`，将命令参数序列化为 JSON。
3. Tauri 命令在 `Mutex<Database>` 上执行 SQLite 操作，并返回完整的 `AppSnapshot`（含项目、任务、依赖、AI 动作与执行记录、箭头方向与 `graphState`）；前端无需处理局部状态合并。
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
- 自动更新：`updater::app_version`、`updater::check_update`、`updater::install_update`、`updater::update_progress`、`updater::relaunch_app`
- 数据存储位置：`sqlite_get_location`、`sqlite_save_location`、`sqlite_choose_directory`
- 任务 AI 动作：`save_task_ai_actions`、`run_task_ai_action`、`ai_detect_agents`、`ai_list_models`、`ai_list_all_models`、`ai_get_agent_settings`、`ai_save_agent_settings`

其中 `update_todo` 的 `dependsOnIds` 为 `null` 时保留原有依赖，传入数组时整体替换该任务的前置依赖；`restore_todo` 接收 `{ todo, dependsOnIds, dependentIds }` 以支持带依赖的撤销。

## 跨平台支持（macOS · Windows · Linux · Android）

应用的全部功能（任务、依赖图谱、GitHub 同步）在四个平台上使用同一套核心代码：

- 界面：Tauri 2 使用系统 WebView（macOS WKWebView、Windows WebView2、Linux WebKitGTK、Android 系统 WebView），Dioxus 输出标准 WASM/JS/CSS；Android 使用独立的 `AndroidShell` 路由与 `android.css`
- 数据库：`rusqlite` 使用内置 `bundled` SQLite，不依赖系统 SQLite；快照导出对 Windows 路径分隔符做了归一化；Android 上同样直接使用应用私有目录中的 `super-todo.db`
- 网络：`reqwest` + `rustls`（ring），不依赖系统 OpenSSL；桌面端与 Android 使用同一套 HTTPS 实现
- 配置：通过 Tauri 的 `app_data_dir` / `app_config_dir` 获取各平台标准目录；Unix（macOS/Linux/Android）下同步配置文件权限设为 `0600`，Windows 下保存在当前用户配置目录
- 移动端：Tauri Android 工程位于 `src-tauri/gen/android/`，Manifest 声明了 `INTERNET` 权限，通知权限由 `tauri-plugin-notification` 在启动时申请
- 打包：桌面端使用 `cargo tauri build`，Android 使用 `cargo tauri android build`

| 平台 | 构建依赖 | 默认数据 / 配置目录 | 典型产物 |
| --- | --- | --- | --- |
| macOS | Xcode Command Line Tools | `~/Library/Application Support/com.supertodo.desktop/` | `.app`、`.dmg` |
| Windows | MSVC Build Tools、WebView2 Runtime | `%APPDATA%\com.supertodo.desktop\` | `.msi`、NSIS `.exe` |
| Linux | `libwebkit2gtk-4.1-dev`、`libgtk-3-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`、`patchelf` 等（见 Tauri prerequisites） | `~/.local/share/com.supertodo.desktop/`（数据）、`~/.config/com.supertodo.desktop/`（配置） | `.deb`、`.rpm`、`.AppImage`（取决于系统工具） |
| Android | JDK 17+（已验证 JDK 25）、Android SDK（Platform 37 / Build Tools）、NDK 28、Rust Android targets、Gradle（wrapper 自动下载） | `/data/user/0/com.supertodo.desktop/`（`super-todo.db` 与 `github-sync.json`） | Debug/Release `.apk`、`.aab` |

> 本项目在 macOS（Apple Silicon）上完成了桌面打包与真实桌面交互验证，并在 Android 模拟器（API 35）中完成了 APK 构建、安装、运行与 GitHub 请求验证。Windows 与 Linux 版本使用跨平台 API 和依赖，但未在对应系统上实际运行验证，需在对应系统准备环境后执行相同构建命令。

## GitHub 仓库同步配置说明

1. 无需预先准备仓库和分支：同步时会自动创建私有仓库（若不存在）与指定分支。仓库中无需预先创建备份文件，首次同步会自动创建。
2. 创建访问令牌：classic token 勾选 `repo`，或 fine-grained token 授予 **Contents: Read and write** 权限；要自动创建仓库还需 **Administration: Read and write**，且仓库范围为 **All repositories**（仅同步已有仓库时只需 Contents 权限）。
3. 点击侧栏底部的「GitHub 同步」按钮（未启用时会先打开配置），或打开设置菜单中的「GitHub 配置」。
4. 打开「使用 GitHub 仓库同步」开关，填写仓库（`owner/repo` 或仓库 URL）、分支（默认 `main`）和文件路径（默认 `super-todo.db.b64`），粘贴令牌。
5. 点击「保存设置」（这里只保存配置，不会立即同步）。然后点击侧栏底部的「GitHub 同步」按钮开始首次同步。在新机器上使用与原机器相同的仓库、分支和路径，已有备份中的项目、任务和依赖会立即显示。成功后按钮状态点变为绿色，弹窗中可看到上次同步时间、仓库与文件路径；之后在应用启动和本地修改时都会自动比较版本。

备份文件为 `super-todo.db.b64`，内容是 `VACUUM INTO` 导出的完整 SQLite 文件的 base64 文本，只提交到你指定的仓库文件。

同步相关文件：

- 配置文件（含令牌）：数据/配置目录下的 `github-sync.json`。字段包括 `enabled`、`token`、`repository`、`branch`、`path`、`last_sync_at`、`last_sync_url`、`last_sync_error`。它**不在** SQLite 中，也不会被上传；前端只能读取 `token_configured` 布尔值。
- 本地数据库：`super-todo.db`。上传前会生成临时导出文件，读取后立即删除，不残留临时文件。

## 环境要求

- Rust 稳定版（本项目验证于 Rust 1.100）与 `wasm32-unknown-unknown` 目标
- Dioxus CLI `dx` 0.7.x：`cargo binstall dioxus-cli` 或 `cargo install dioxus-cli`
- Tauri CLI 2.x：`cargo install tauri-cli --version "^2"`
- 平台依赖：macOS 需 Xcode Command Line Tools；Windows 需 MSVC 工具链与 WebView2；Linux 需 WebKitGTK 4.1 等（见 [Tauri prerequisites](https://tauri.app/start/prerequisites/)）
- Android：JDK 17+、Android SDK、NDK、Gradle（Tauri CLI 会使用 `ANDROID_HOME` / `NDK_HOME`），以及 `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android`

```bash
rustup target add wasm32-unknown-unknown
```

## 快速开始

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

### 自动更新（macOS / Windows / Linux 桌面端）

三个桌面平台都使用 Tauri 2 内置 updater：启动时静默检查 GitHub Releases 上的更新 manifest，发现新版本会弹出提示；也可以随时从侧栏「设置 → 检查更新」手动检查。下载的安装包会先用内置公钥验签，通过后才会安装；macOS / Linux 安装完成后点「立即重启」生效，Windows 的 NSIS / MSI 安装器会自行重启应用。Android 端不参与此机制，仍通过应用市场或安装包更新。

更新源固定为 GitHub Releases 的 `latest.json`：

```
https://github.com/quhxuxm/super-todo/releases/latest/download/latest.json
```

各平台更新的产物与 manifest 平台键：

| 平台 | manifest 平台键 | 更新产物 |
| --- | --- | --- |
| macOS（Apple Silicon） | `darwin-aarch64` | `bundle/macos/*.app.tar.gz` |
| Windows x64 | `windows-x86_64`（含 `-nsis` / `-msi`） | `bundle/nsis/*-setup.exe`、`bundle/msi/*.msi` |
| Linux x64 | `linux-x86_64`（含 `-appimage` / `-deb` / `-rpm`） | `bundle/appimage/*.AppImage.tar.gz`（或 `*.AppImage`）、`.deb`、`.rpm` |

**首次准备（只需一次）**

```bash
# 生成签名密钥对，私钥默认保存在 ~/.tauri/super-todo.key（Windows 为 %USERPROFILE%\.tauri\super-todo.key），公钥在 .key.pub
cargo tauri signer generate -w "$HOME/.tauri/super-todo.key" --ci
```

把 `.key.pub` 的内容填入 `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey`。私钥不要提交到仓库；丢失后无法再为更新包签名。本地脚本优先读取环境变量 `TAURI_SIGNING_PRIVATE_KEY`（私钥完整内容），未设置时再读取上述默认文件；若私钥设置了密码，可通过 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 传入；macOS 正式签名可通过 `APPLE_SIGNING_IDENTITY` 指定证书身份。在 GitHub 仓库的 Settings → Secrets and variables → Actions 中添加 `TAURI_SIGNING_PRIVATE_KEY`（私钥文件完整内容），如设置了密码再添加 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。

**三平台发版（推荐）**

```bash
# macOS / Linux / Windows Git Bash
./scripts/release.sh 0.2.0 "本次更新说明"   # 同步三处版本号并本地校验签名构建
# Windows（PowerShell / CMD，无需 python3）
scripts\release.cmd 0.2.0 "本次更新说明"

git add src-tauri/tauri.conf.json src-tauri/Cargo.toml frontend/Cargo.toml
git commit -m 'chore: release v0.2.0'
git tag v0.2.0 && git push && git push origin v0.2.0
```

注意：在第一次发布 GitHub Release（并上传 `latest.json`）之前，更新检查会提示无法获取更新信息，这是正常的；发布首个 Release 后即可正常检查更新。

推送 `v*` 标签会触发 `.github/workflows/release.yml`：分别在 macOS（`aarch64-apple-darwin`）、Windows（`x86_64-pc-windows-msvc`）和 Linux（`x86_64-unknown-linux-gnu`）构建签名产物，随后合并三个平台的签名与下载地址生成唯一的 `latest.json` 并创建 GitHub Release。发布完成后各端启动时都会读取同一份 manifest 并选中自己的平台键。

单平台本地构建直接运行上述脚本即可（Windows 用 `scripts\release.cmd`，macOS / Linux 用 `./scripts/release.sh`，Windows Git Bash 下也可运行 `./scripts/release.sh`）：脚本只打包当前系统，生成或合并到 `src-tauri/latest.json`，仅替换本次构建所属平台的条目并保留已有其他平台的条目，同时打印打 tag 与 `gh release create` 的提示；把 `latest.json` 以及其中引用的每个产物和对应 `.sig` 文件一并上传即可。要让三个平台同时具备自动更新，请使用上面的 `git tag` + Actions 流程或手动合并各平台条目。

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

**macOS 代码签名与公证**

从浏览器下载 GitHub Release 的 DMG 会带上 `com.apple.quarantine` 属性。若应用没有 Apple Developer ID 签名和公证，Gatekeeper 会报「"Super Todo.app" 已损坏，无法打开。你应该将它移到废纸篓。」——文件本身并未损坏，而是签名校验失败。

正式发版需在 GitHub 仓库 Settings → Secrets and variables → Actions 中配置以下 secrets，`.github/workflows/release.yml` 会自动完成签名与公证：

| Secret | 说明 |
| --- | --- |
| `APPLE_CERTIFICATE` | `Developer ID Application` 证书导出的 `.p12` 文件 base64 内容（`openssl base64 -A -in cert.p12`） |
| `APPLE_CERTIFICATE_PASSWORD` | 导出 `.p12` 时设置的密码 |
| `APPLE_SIGNING_IDENTITY` | 可选，证书身份名（`security find-identity -v -p codesigning`），留空则由 Tauri 从证书自动识别 |
| `APPLE_API_KEY` | App Store Connect API 密钥的 Key ID |
| `APPLE_API_ISSUER` | App Store Connect 的 Issuer ID |
| `APPLE_API_KEY_P8` | 上述密钥对应的 `.p8` 私钥文件内容 |

导出 `APPLE_CERTIFICATE` 时，须在「钥匙串访问 → 我的证书」中选中证书及其私钥一起导出为 `.p12`（只下载 `.cer` 不含私钥，无法用于签名），再转成单行 base64：

```bash
openssl base64 -A -in certificate.p12 -out certificate-base64.txt
# 上传前自检：解码后应与原 .p12 完全一致，且密码正确
base64 -D -i certificate-base64.txt -o check.p12 && cmp certificate.p12 check.p12
openssl pkcs12 -in check.p12 -passin pass:'导出密码' -noout -info
```

常见失败原因：把 `.p12` 做了两次 base64、secret 里带了引号或 `APPLE_CERTIFICATE=` 前缀、密码与导出时不一致、或导出了不含私钥的 `.cer`。workflow 会在编译前校验该 secret 并直接报出具体原因。

没有上述证书时，workflow 只能做 ad-hoc 签名（相当于 `APPLE_SIGNING_IDENTITY=-`），下载后仍会被 Gatekeeper 拦截。此时用户可手动放行：

```bash
xattr -dr com.apple.quarantine "/Applications/Super Todo.app"
```

也可以在「系统设置 → 隐私与安全性」中点击「仍要打开」。

**本地联调**

在 `src-tauri/tauri.conf.json` 中把 `plugins.updater.endpoints` 临时改成本地静态服务地址，并加上 `"dangerousInsecureTransportProtocol": true`（HTTP 必需，仅用于本地测试），构建后用旧版本启动即可验证「检查 → 下载 → 安装 → 重启」全链路。验证完记得改回 GitHub 地址。

### Android 构建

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

### 仅浏览器预览前端

没有 Tauri 运行时也可以调试界面：

```bash
cd frontend
dx serve --web
```

此时 `bridge.js` 会自动切换到 localStorage 模拟后端（包含项目、任务、依赖图校验、撤销恢复与模拟 GitHub 同步状态），数据只保存在浏览器中；通过 `cargo tauri dev` 打开桌面应用时始终使用 Rust + SQLite + 真实 GitHub API 后端。

### 测试与检查

```bash
cd crates/todo-core && cargo test                  # 校验、筛选、排序、DAG 规则与图谱布局
cd crates/todo-store && cargo test                # SQLite、依赖、VACUUM 快照与撤销恢复
cd src-tauri && cargo test --lib                   # 同步配置/权限/错误映射、Tauri mock IPC 冒烟测试
cd crates/todo-mcp && cargo check                  # MCP server 编译检查
cd frontend && cargo check --target wasm32-unknown-unknown
```

## 键盘操作

| 操作 | 快捷键 / 行为 |
| --- | --- |
| 快速添加任务 | 在输入框按 `Enter` |
| 聚焦搜索 | `/`（非输入状态）或 `⌘K` / `Ctrl+K` |
| 打开任务编辑 | 点击任务正文，或聚焦任务后按 `Enter` |
| 关闭弹窗 / 取消聚焦 | `Esc` 或点击遮罩；图谱中若无弹窗或项目选择器，`Esc` 取消节点聚焦，禅模式下 `Esc` 退出禅模式 |
| 保存编辑 | 在编辑弹窗中按 `Enter`；备注在独立的富文本弹窗中编辑，点「完成」写回，再点「保存修改」提交 |
| 图谱详情 | 鼠标双击、触屏连续轻点两下，或聚焦节点后按 `Enter` / 空格打开详情。点击关闭按钮或遮罩关闭，点击弹窗中的任务标签跳转；节点右键菜单中的「任务概况」打开只读富文本备注概况 |
| 图谱回退 | 点击图谱工具栏的「回退」，或按 `⌘Z` / `Ctrl+Z`；可连续多步回退（约 100 步），输入框与弹窗内不触发 |
| 图谱重做 | 点击图谱工具栏的「重做」，或按 `⌘⇧Z` / `Ctrl+Shift+Z` / `Ctrl+Y` |
| 禅模式 | 点击图谱工具栏的全屏/禅模式按钮进入，按 `Esc` 退出 |
| 删除选中的依赖连线 | 在图谱中选中连线后按 `Delete` / `Backspace`（输入框、日期选择器与弹窗打开时不触发） |
| 调整节点位置 | 按住任务卡片拖到合适位置，松手后自动保存；空白处拖动可框选多个节点整体移动，卡片右下角手柄可调整大小。需要移动到可视区之外时，把指针停在画布边缘附近，等画布滚动到位后再移回并松手；点击「重新排列任务」恢复自动布局 |
| 图谱缩放 | 使用图谱右上角的 `− / 百分比 / +` 控件，点击百分比重置为 100%，支持 50%–200% |

在「今天」视图添加任务时，截止日期默认为今天；在「即将到来」视图添加时默认为明天；在项目视图添加时自动归入当前项目；未指定项目时回落到「默认项目」。

## 数据存储

- 位置：Tauri 应用数据目录下的 `com.supertodo.desktop/`
  - macOS：`~/Library/Application Support/com.supertodo.desktop/`
  - Windows：`%APPDATA%\com.supertodo.desktop\`
  - Linux：`~/.local/share/com.supertodo.desktop/`（数据），`~/.config/com.supertodo.desktop/`（同步配置）
  - Android：`/data/user/0/com.supertodo.desktop/`（应用私有目录，`super-todo.db` 与 `github-sync.json` 位于此处）
- SQLite 表（`SCHEMA_VERSION = 9`）：`lists`、`todos`、`todo_dependencies(todo_id, depends_on_id, created_at)`、`sync_revision`、`app_settings`、`task_ai_actions`、`task_ai_runs`；外键 `ON DELETE CASCADE` 保证删除任务时依赖边与 AI 配置/记录自动清理
  - `lists` 包含 `notes`、`color`、`position`、`created_at`；`todos` 包含 `priority`、`risk_date`、`external`、`completed_at` 等字段
  - `app_settings` 以键值形式保存 `graphState` JSON（节点位置、卡片尺寸、视口与布局等），因此图谱画布状态持久化在 SQLite 中并随 GitHub 备份一起迁移，而不只存在于浏览器 localStorage
- 同步配置：`github-sync.json`，与数据库分开保存；数据存储位置记录在平台配置目录的 `app-settings.json` 中
- 首次启动自动创建 3 个项目：默认项目（不可删除）、工作、生活；旧版本的「收集箱」会自动重命名为「默认项目」
- 时间戳为 Unix 毫秒；截止日期与风险阈值为本地时间 `YYYY-MM-DDTHH:MM`（旧版 `YYYY-MM-DD` 升级后补 `T00:00`）

## 说明

- `dx` 0.7.12 与 crates.io 上的 `dioxus` 0.7.10 属于同一 0.7 系列，但 CLI 的补丁版本检查会打印 `dx and dioxus versions are incompatible!` 警告；这是上游已知的过严检查，不影响构建和运行（见 Dioxus 讨论 #5454）。若要消除该提示，可安装与依赖一致的 `dioxus-cli 0.7.10`。
- `frontend/public/bridge.js` 中的 localStorage 模拟后端与模拟 GitHub 同步仅用于无 Tauri 运行时的浏览器预览；桌面端不会执行该路径。
- 本仓库的自动化测试不会访问真实 GitHub：真实桌面与 Android 验证覆盖了快照导出、异步请求、401 鉴权失败映射与配置权限；真实仓库文件创建/更新需要你填入自己的 Contents 读写令牌。
- Android 验证记录：`cargo tauri android build --debug --apk --target aarch64` 成功生成 APK，在 API 35 arm64 模拟器中安装启动，通过 `adb` 实际操作验证了新增任务并写入私有 SQLite、打开同步设置并发出真实 GitHub API 请求、配置以 `0600` 权限落盘且令牌不进入 SQLite。

## License

[MIT](LICENSE)
