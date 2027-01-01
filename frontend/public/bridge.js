// Thin IPC bridge between the Dioxus (WASM) frontend and Tauri 2.
// Every command is serialized as JSON so Rust only has to deal with strings.
(function () {
  const PREVIEW_DB_KEY = "__super_todo_preview_db_v1";
  const PREVIEW_SYNC_KEY = "__super_todo_preview_sync_v1";
  const PREVIEW_STORAGE_KEY = "__super_todo_preview_storage_v1";
  const PREVIEW_UPDATE_DIR_KEY = "__super_todo_preview_update_dir_v1";
  const PREVIEW_AI_AGENT_KEY = "__super_todo_preview_ai_agent_v1";
  const THEME_KEY = "__super_todo_theme_v1";
  const LANG_KEY = "__super_todo_lang_v1";
  const SIDEBAR_KEY = "__super_todo_sidebar_collapsed";
  const SIDEBAR_WIDTH_KEY = "__super_todo_sidebar_width_v1";
  const PINNED_PROJECTS_KEY = "__super_todo_pinned_projects_v1";
  const GRAPH_STATE_KEY = "__super_todo_graph_state_v1";
  const LEGACY_GRAPH_POSITIONS_KEY = "__super_todo_graph_positions_v1";
  const LEGACY_GRAPH_LAYOUT_KEY = "__super_todo_graph_layout_v1";
  const THEMES = {
    paper: "light",
    "github-light": "light",
    "github-dark": "dark",
    "vscode-light": "light",
    "vscode-dark": "dark",
    "nord-dark": "dark",
  };

  // Counts visible characters in rich-text notes, matching todo-core's
  // validation: markup and embedded image data are ignored.
  function richTextLength(html) {
    const template = document.createElement("template");
    template.innerHTML = String(html || "");
    return [...(template.content.textContent || "")].length;
  }

  function applyTheme(value) {
    const id = Object.prototype.hasOwnProperty.call(THEMES, value) ? value : "paper";
    document.documentElement.dataset.theme = id;
    document.documentElement.style.colorScheme = THEMES[id];
    return id;
  }

  try {
    applyTheme(localStorage.getItem(THEME_KEY) || "paper");
  } catch (_) {
    applyTheme("paper");
  }

  window.__superTodoSetTheme = function (value) {
    const id = applyTheme(value);
    try {
      localStorage.setItem(THEME_KEY, id);
    } catch (_) {}
    return id;
  };

  window.__superTodoLang = function () {
    try {
      return localStorage.getItem(LANG_KEY) === "en" ? "en" : "zh";
    } catch (_) {
      return "zh";
    }
  };

  window.__superTodoSetLang = function (value) {
    const id = value === "en" ? "en" : "zh";
    try {
      localStorage.setItem(LANG_KEY, id);
    } catch (_) {}
    document.documentElement.lang = id === "en" ? "en" : "zh-CN";
    return id;
  };

  try {
    document.documentElement.lang = window.__superTodoLang() === "en" ? "en" : "zh-CN";
  } catch (_) {}

  window.__superTodoSidebarCollapsed = function () {
    try {
      return localStorage.getItem(SIDEBAR_KEY) === "true";
    } catch (_) {
      return false;
    }
  };

  window.__superTodoSetSidebarCollapsed = function (collapsed) {
    try {
      localStorage.setItem(SIDEBAR_KEY, String(collapsed));
    } catch (_) {}
  };

  window.__superTodoSidebarWidth = function () {
    try {
      const width = Number(localStorage.getItem(SIDEBAR_WIDTH_KEY));
      return Number.isInteger(width) && width > 0 && width <= 0x7fffffff ? width : 0;
    } catch (_) {
      return 0;
    }
  };

  window.__superTodoSetSidebarWidth = function (width) {
    try {
      localStorage.setItem(SIDEBAR_WIDTH_KEY, String(width));
    } catch (_) {}
  };

  window.__superTodoTaskPageSize = function () {
    try {
      const size = Number(localStorage.getItem("__super_todo_task_page_size_v1"));
      return Number.isInteger(size) && size > 0 && size <= 0x7fffffff ? size : 0;
    } catch (_) {
      return 0;
    }
  };

  window.__superTodoSetTaskPageSize = function (size) {
    try {
      localStorage.setItem("__super_todo_task_page_size_v1", String(size));
    } catch (_) {}
  };

  window.__superTodoRunningPageSize = function () {
    try {
      const size = Number(localStorage.getItem("__super_todo_running_page_size_v1"));
      return Number.isInteger(size) && size > 0 && size <= 0x7fffffff ? size : 0;
    } catch (_) {
      return 0;
    }
  };

  window.__superTodoSetRunningPageSize = function (size) {
    try {
      localStorage.setItem("__super_todo_running_page_size_v1", String(size));
    } catch (_) {}
  };

  window.__superTodoStoppedPageSize = function () {
    try {
      const size = Number(localStorage.getItem("__super_todo_stopped_page_size_v1"));
      return Number.isInteger(size) && size > 0 && size <= 0x7fffffff ? size : 0;
    } catch (_) {
      return 0;
    }
  };

  window.__superTodoSetStoppedPageSize = function (size) {
    try {
      localStorage.setItem("__super_todo_stopped_page_size_v1", String(size));
    } catch (_) {}
  };

  window.__superTodoResultPageSize = function () {
    try {
      const size = Number(localStorage.getItem("__super_todo_result_page_size_v1"));
      return Number.isInteger(size) && size > 0 && size <= 0x7fffffff ? size : 0;
    } catch (_) {
      return 0;
    }
  };

  window.__superTodoSetResultPageSize = function (size) {
    try {
      localStorage.setItem("__super_todo_result_page_size_v1", String(size));
    } catch (_) {}
  };

  // Project ids pinned to the sidebar project list. An empty string means the
  // user has never picked any, so the UI falls back to the default project.
  window.__superTodoPinnedProjects = function () {
    try {
      const raw = localStorage.getItem(PINNED_PROJECTS_KEY);
      if (!raw) return "";
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return "";
      return JSON.stringify(
        parsed.filter((id) => Number.isInteger(id) && id > 0)
      );
    } catch (_) {
      return "";
    }
  };

  window.__superTodoSetPinnedProjects = function (json) {
    try {
      const parsed = JSON.parse(json);
      if (!Array.isArray(parsed)) return;
      const ids = parsed.filter((id) => Number.isInteger(id) && id > 0);
      localStorage.setItem(PINNED_PROJECTS_KEY, JSON.stringify(ids));
    } catch (_) {}
  };

  // The whole graph canvas state lives in one JSON object. The frontend
  // mirrors it to SQLite so it can be restored on another machine.
  let graphStateCache = null;
  function emptyGraphState() {
    return { positions: {}, sizes: {}, viewports: {}, edgeRoutes: {}, layoutMode: "horizontal" };
  }
  function normalizeGraphState(value) {
    const state = emptyGraphState();
    if (!value || typeof value !== "object") return state;
    if (value.positions && typeof value.positions === "object") state.positions = value.positions;
    if (value.sizes && typeof value.sizes === "object") state.sizes = value.sizes;
    if (value.viewports && typeof value.viewports === "object") state.viewports = value.viewports;
    if (value.edgeRoutes && typeof value.edgeRoutes === "object") state.edgeRoutes = value.edgeRoutes;
    if (typeof value.layoutMode === "string" && value.layoutMode) state.layoutMode = value.layoutMode;
    if (typeof value.layout_mode === "string" && value.layout_mode) state.layoutMode = value.layout_mode;
    return state;
  }
  function readGraphState() {
    if (graphStateCache) return graphStateCache;
    let state = null;
    try {
      const raw = localStorage.getItem(GRAPH_STATE_KEY);
      if (raw) state = JSON.parse(raw);
    } catch (_) {}
    if (!state) {
      state = emptyGraphState();
      // Migrate the old separate localStorage keys on first run.
      try {
        const oldPositions = localStorage.getItem(LEGACY_GRAPH_POSITIONS_KEY);
        if (oldPositions) state.positions = JSON.parse(oldPositions) || {};
        const oldLayout = localStorage.getItem(LEGACY_GRAPH_LAYOUT_KEY);
        if (oldLayout) state.layoutMode = oldLayout;
      } catch (_) {}
    }
    graphStateCache = normalizeGraphState(state);
    return graphStateCache;
  }
  function writeGraphState() {
    try {
      localStorage.setItem(GRAPH_STATE_KEY, JSON.stringify(graphStateCache));
    } catch (_) {}
  }

  window.__superTodoGraphState = function () {
    return JSON.stringify(readGraphState());
  };

  window.__superTodoSetGraphState = function (json) {
    try {
      graphStateCache = normalizeGraphState(JSON.parse(json));
      writeGraphState();
    } catch (_) {}
  };

  window.__superTodoGraphLayout = function () {
    return readGraphState().layoutMode;
  };

  window.__superTodoSetGraphLayout = function (mode) {
    readGraphState().layoutMode = String(mode || "horizontal");
    writeGraphState();
  };

  window.__superTodoGraphPositions = function (projectId) {
    const positions = readGraphState().positions[String(projectId)];
    return JSON.stringify(positions || {});
  };

  window.__superTodoSetGraphPositions = function (projectId, positionsJson) {
    const state = readGraphState();
    if (positionsJson) {
      state.positions[String(projectId)] = JSON.parse(positionsJson);
    } else {
      delete state.positions[String(projectId)];
    }
    writeGraphState();
  };

  window.__superTodoGraphNodeSizes = function (projectId) {
    const sizes = readGraphState().sizes[String(projectId)];
    return JSON.stringify(sizes || {});
  };

  window.__superTodoSetGraphNodeSizes = function (projectId, sizesJson) {
    const state = readGraphState();
    if (sizesJson) {
      state.sizes[String(projectId)] = JSON.parse(sizesJson);
    } else {
      delete state.sizes[String(projectId)];
    }
    writeGraphState();
  };

  window.__superTodoGraphEdgeRoutes = function (projectId) {
    const routes = readGraphState().edgeRoutes[String(projectId)];
    return JSON.stringify(routes || {});
  };

  window.__superTodoSetGraphEdgeRoutes = function (projectId, routesJson) {
    const state = readGraphState();
    if (routesJson && routesJson !== "{}") {
      state.edgeRoutes[String(projectId)] = JSON.parse(routesJson);
    } else {
      delete state.edgeRoutes[String(projectId)];
    }
    writeGraphState();
  };

  window.__superTodoGraphViewport = function (projectId) {
    const viewport = readGraphState().viewports[String(projectId)];
    return JSON.stringify(viewport || [1, 0, 0]);
  };

  window.__superTodoSetGraphViewport = function (projectId, viewportJson) {
    readGraphState().viewports[String(projectId)] = JSON.parse(viewportJson);
    writeGraphState();
  };

  // WebKit (Safari and Tauri's WKWebView on macOS) reports a trackpad pinch
  // as gesturestart/gesturechange/gestureend instead of the ctrl-modified
  // wheel Chromium and Firefox use. Turn each gesture step into a ctrl-wheel
  // so the graph has a single zoom path, and keep WebKit from magnifying the
  // whole page instead.
  (function installGraphPinchZoom() {
    const graphScrollUnder = (x, y) => {
      const hit = document.elementFromPoint(x, y);
      return hit && hit.closest ? hit.closest(".graph-scroll") : null;
    };

    let gestureActive = false;
    let gestureTarget = null;
    let lastScale = 1;
    let lastAt = 0;

    const prevent = (event) => {
      if (event.cancelable) event.preventDefault();
    };

    window.addEventListener(
      "gesturestart",
      (event) => {
        const target = graphScrollUnder(event.clientX, event.clientY);
        if (!target) return;
        prevent(event);
        gestureActive = true;
        gestureTarget = target;
        lastScale = event.scale || 1;
        lastAt = Date.now();
      },
      { passive: false, capture: true },
    );

    window.addEventListener(
      "gesturechange",
      (event) => {
        if (!gestureActive) return;
        prevent(event);
        lastAt = Date.now();
        const scale = event.scale || 1;
        const ratio = scale / (lastScale || 1);
        lastScale = scale;
        if (!(ratio > 0) || ratio === 1) return;
        const target =
          graphScrollUnder(event.clientX, event.clientY) || gestureTarget;
        if (!target) return;
        const wheel = new WheelEvent("wheel", {
          bubbles: true,
          cancelable: true,
          ctrlKey: true,
          deltaMode: 0,
          deltaY: (1 - ratio) * 200,
          clientX: event.clientX,
          clientY: event.clientY,
        });
        wheel.__superTodoPinch = true;
        target.dispatchEvent(wheel);
      },
      { passive: false, capture: true },
    );

    window.addEventListener(
      "gestureend",
      (event) => {
        if (!gestureActive) return;
        prevent(event);
        gestureActive = false;
        gestureTarget = null;
      },
      { passive: false, capture: true },
    );

    // Some WebKit builds also emit a ctrl-wheel during a pinch. Swallow that
    // duplicate so one pinch is not applied twice.
    window.addEventListener(
      "wheel",
      (event) => {
        if (!event.ctrlKey || event.__superTodoPinch) return;
        if (!graphScrollUnder(event.clientX, event.clientY)) return;
        if (!gestureActive && Date.now() - lastAt > 400) return;
        prevent(event);
        event.stopPropagation();
      },
      { passive: false, capture: true },
    );
  })();

  const projectMenuTrigger = "[data-project-menu-trigger]";
  const openProjectMenuTrigger = projectMenuTrigger + '[aria-expanded="true"]';
  const projectMenuFor = (trigger) => document.getElementById(trigger.getAttribute("aria-controls"));

  function closeProjectMenusOutside(event) {
    for (const trigger of document.querySelectorAll(openProjectMenuTrigger)) {
      if (!trigger.contains(event.target) && !projectMenuFor(trigger)?.contains(event.target)) {
        trigger.click();
      }
    }
  }

  // Keep drag events on the task button so they still bubble to the canvas
  // outside its bounds, while clicks and double-clicks target the task.
  document.addEventListener("pointerdown", (event) => {
    if (!event.isPrimary || event.button !== 0) return;
    // Let controls, text selection and scrolling inside the enlarged detail
    // preview keep their normal pointer/click targets.
    if (event.target?.closest?.(".node-detail-preview")) return;
    const node = event.target?.closest?.(".graph-node");
    try {
      node?.setPointerCapture(event.pointerId);
    } catch (_) {}
  });

  document.addEventListener("pointerdown", closeProjectMenusOutside);
  document.addEventListener("focusin", closeProjectMenusOutside);
  document.addEventListener("keydown", (event) => {
    const { key, target } = event;
    const trigger = target.closest?.(projectMenuTrigger) ||
      [...document.querySelectorAll(openProjectMenuTrigger)].find((button) => projectMenuFor(button)?.contains(target));
    if (!trigger) return;
    const menu = projectMenuFor(trigger);

    if (!menu) {
      if (key === "ArrowDown" || key === "ArrowUp") {
        event.preventDefault();
        trigger.click();
      }
      return;
    }
    if (key === "Escape" || key === "Tab") {
      if (key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
      }
      trigger.focus();
      trigger.click();
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(key)) return;

    event.preventDefault();
    const items = [...menu.querySelectorAll('[role="menuitemradio"]')];
    const current = items.indexOf(target);
    let next;
    if (key === "Home" || (key === "ArrowDown" && current === -1)) next = 0;
    else if (key === "End" || (key === "ArrowUp" && current === -1)) next = items.length - 1;
    else next = (current + (key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  });

  function hasTauri() {
    return !!(
      window.__TAURI_INTERNALS__ &&
      typeof window.__TAURI_INTERNALS__.invoke === "function"
    );
  }

  // A tiny localStorage-backed mock used only when the UI is opened in a plain
  // browser (for example `dx serve --web`). The desktop app always talks to the
  // Rust + SQLite backend.
  const preview = (function () {
    const PRIORITIES = { low: 1, medium: 2, high: 3 };
    const INBOX_ID = 1;

    function now() {
      return Date.now();
    }

    function seed() {
      const ts = now();
      return {
        nextTodoId: 1,
        nextListId: 4,
        lists: [
          { id: 1, name: "默认项目", notes: "", color: "#E8663D", position: 0, createdAt: ts },
          { id: 2, name: "工作", notes: "", color: "#5B7CFA", position: 1, createdAt: ts },
          { id: 3, name: "生活", notes: "", color: "#3F9B72", position: 2, createdAt: ts },
        ],
        todos: [],
        dependencies: [],
        arrowDirection: "forward",
      };
    }

    function load() {
      try {
        const raw = localStorage.getItem(PREVIEW_DB_KEY);
        if (raw) {
          const parsed = JSON.parse(raw);
          if (parsed && Array.isArray(parsed.lists) && Array.isArray(parsed.todos)) {
            if (!Array.isArray(parsed.dependencies)) parsed.dependencies = [];
            let changed = false;
            if (parsed.arrowDirection !== "forward" && parsed.arrowDirection !== "reverse") {
              parsed.arrowDirection = "forward";
              changed = true;
            }
            parsed.lists.forEach((list) => {
              if (typeof list.notes !== "string") {
                list.notes = "";
                changed = true;
              }
            });
            parsed.todos.forEach((todo) => {
              if (todo.riskDate === undefined && todo.dueDate) {
                todo.riskDate = todo.dueDate;
                changed = true;
              }
            });
            const inbox = parsed.lists.find((list) => list.id === INBOX_ID);
            if (inbox && inbox.name === "收集箱") {
              inbox.name = "默认项目";
              changed = true;
            }
            if (changed) save(parsed);
            return parsed;
          }
        }
      } catch (_) {
        // Ignore corrupt preview data and start fresh.
      }
      const fresh = seed();
      save(fresh);
      return fresh;
    }

    function save(db) {
      try {
        localStorage.setItem(PREVIEW_DB_KEY, JSON.stringify(db));
      } catch (_) {
        // Storage is best-effort in the browser preview.
      }
    }

    function cleanTodoFields(input) {
      const title = String(input.title || "").trim();
      if (!title) throw "任务标题不能为空";
      if ([...title].length > 200) throw "任务标题不能超过 200 个字符";
      const notes = String(input.notes || "").trim();
      if (richTextLength(notes) > 40000) throw "备注不能超过 40000 个字符";
      function cleanDate(value, label) {
        const text = value ? String(value).trim() : null;
        if (!text) return null;
        // Matches todo-core: accept YYYY-MM-DD (legacy) or YYYY-MM-DD[T ]HH:MM,
        // normalize legacy values to midnight and reject invalid components.
        const match = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2}))?$/.exec(text);
        if (!match) throw `${label}格式应为 YYYY-MM-DDTHH:MM`;
        const year = Number(match[1]);
        const month = Number(match[2]);
        const day = Number(match[3]);
        const hour = match[4] === undefined ? 0 : Number(match[4]);
        const minute = match[5] === undefined ? 0 : Number(match[5]);
        const valid =
          year >= 1 &&
          month >= 1 &&
          month <= 12 &&
          day >= 1 &&
          day <= new Date(year, month, 0).getDate() &&
          hour <= 23 &&
          minute <= 59;
        if (!valid) throw `${label}格式应为 YYYY-MM-DDTHH:MM`;
        return `${match[1]}-${match[2]}-${match[3]}T${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
      }
      const dueDate = cleanDate(input.dueDate, "截止日期");
      const riskDate = cleanDate(input.riskDate, "风险阈值日期");
      return { title, notes, dueDate, riskDate };
    }

    function ensureList(db, id) {
      if (!db.lists.some((list) => list.id === id)) throw "所选项目不存在";
    }

    function resolveListId(db, id) {
      const numeric = Number(id) || 0;
      if (numeric <= 0) return INBOX_ID;
      ensureList(db, numeric);
      return numeric;
    }

    function cleanList(input, excludingId) {
      const name = String(input.name || "").trim();
      if (!name) throw "项目名称不能为空";
      if ([...name].length > 48) throw "项目名称不能超过 48 个字符";
      const color = String(input.color || "").trim().toUpperCase();
      if (!/^#[0-9A-F]{6}$/.test(color)) throw "项目颜色应为 #RRGGBB 格式";
      let notes;
      if (input.notes !== undefined && input.notes !== null) {
        notes = String(input.notes).trim();
        if (richTextLength(notes) > 40000) throw "项目备注不能超过 40000 个字符";
      }
      if (dbHasName(name, excludingId)) {
        throw `已存在名为「${name}」的项目`;
      }
      return { name, color, notes };
    }

    let currentDb = null;
    function dbHasName(name, excludingId) {
      return (
        currentDb &&
        currentDb.lists.some(
          (list) =>
            list.id !== excludingId &&
            list.name.toLowerCase() === name.toLowerCase()
        )
      );
    }

    // ------------------------------------------------------- dependency helpers

    function uniqueSorted(values) {
      return [...new Set((values || []).map(Number))].sort((a, b) => a - b);
    }

    function directDependencies(db, todoId) {
      return uniqueSorted(
        (db.dependencies || [])
          .filter((edge) => edge.todoId === todoId && edge.todoId !== edge.dependsOnId)
          .map((edge) => edge.dependsOnId)
      );
    }

    function reaches(edges, start, target) {
      const adjacency = new Map();
      for (const edge of edges) {
        if (edge.todoId === edge.dependsOnId) continue;
        if (!adjacency.has(edge.todoId)) adjacency.set(edge.todoId, []);
        adjacency.get(edge.todoId).push(edge.dependsOnId);
      }
      const stack = [start];
      const seen = new Set();
      while (stack.length) {
        const node = stack.pop();
        if (node === target) return true;
        if (seen.has(node)) continue;
        seen.add(node);
        for (const next of adjacency.get(node) || []) stack.push(next);
      }
      return false;
    }

    function wouldCreateCycle(edges, todoId, candidate) {
      if (todoId === candidate) return true;
      return reaches(edges, candidate, todoId);
    }

    function validateDependencyIds(db, todoId, proposed, edgesWithoutSelf) {
      const ids = uniqueSorted(proposed);
      for (const id of ids) {
        if (id === todoId) throw "任务不能依赖自己";
        if (!db.todos.some((todo) => todo.id === id)) throw "所选前置任务不存在";
        if (wouldCreateCycle(edgesWithoutSelf, todoId, id)) {
          throw "不能添加该依赖：会形成循环依赖";
        }
      }
      return ids;
    }

    function snapshot(db) {
      const todos = db.todos.slice().sort((a, b) => {
        if (a.completed !== b.completed) return a.completed ? 1 : -1;
        if (a.completed) {
          return (b.completedAt || 0) - (a.completedAt || 0);
        }
        const dueA = a.dueDate || "9999-12-31";
        const dueB = b.dueDate || "9999-12-31";
        if (dueA !== dueB) return dueA < dueB ? -1 : 1;
        const priorityDiff =
          (PRIORITIES[b.priority] || 2) - (PRIORITIES[a.priority] || 2);
        if (priorityDiff !== 0) return priorityDiff;
        if (a.createdAt !== b.createdAt) return b.createdAt - a.createdAt;
        return a.id - b.id;
      });
      const dependencies = (db.dependencies || [])
        .filter((edge) => edge.todoId !== edge.dependsOnId)
        .slice()
        .sort((a, b) => a.todoId - b.todoId || a.dependsOnId - b.dependsOnId);
      return {
        lists: db.lists
          .slice()
          .sort((a, b) => a.position - b.position || a.id - b.id),
        todos,
        dependencies,
        arrowDirection: db.arrowDirection === "reverse" ? "reverse" : "forward",
        aiRuns: db.aiRuns || [],
      };
    }

    // ---------------------------------------------------- preview GitHub sync
    // Simulates the Rust backend closely enough to exercise the UI. Tokens
    // "bad-token" and "offline-token" trigger deterministic errors so the error
    // states can be tested in the browser preview.

    function loadSync() {
      const defaults = {
        enabled: false,
        token: "",
        repository: "",
        branch: "main",
        path: "super-todo.db.b64",
        lastSyncAt: null,
        lastSyncUrl: null,
        lastSyncError: null,
      };
      try {
        const raw = localStorage.getItem(PREVIEW_SYNC_KEY);
        if (raw) {
          const parsed = JSON.parse(raw);
          if (parsed && typeof parsed === "object") return { ...defaults, ...parsed };
        }
      } catch (_) {
        // Ignore corrupt preview data.
      }
      return defaults;
    }

    function saveSync(state) {
      try {
        localStorage.setItem(PREVIEW_SYNC_KEY, JSON.stringify(state));
      } catch (_) {
        // Best-effort in the browser preview.
      }
    }

    function syncView(state) {
      return {
        enabled: !!state.enabled,
        tokenConfigured: !!(state.token && state.token.trim()),
        repository: state.repository || null,
        branch: state.branch || null,
        path: state.path || null,
        lastSyncAt: state.lastSyncAt || null,
        lastSyncUrl: state.lastSyncUrl || null,
        lastSyncError: state.lastSyncError || null,
      };
    }

    function handleSync(cmd, args) {
      if (cmd === "github_sync_get_settings") {
        return syncView(loadSync());
      }
      if (cmd === "github_sync_save_settings") {
        const input = args.input || {};
        const state = loadSync();
        const tokenInput = String(input.token || "").trim();
        const token = tokenInput || state.token || "";
        if (input.enabled && !token.trim()) {
          throw "启用 GitHub 同步前，请先填写访问令牌";
        }
        let repository = String(input.repository || "").trim();
        for (const prefix of [
          "https://github.com/",
          "http://github.com/",
          "https://www.github.com/",
          "github.com/",
        ]) {
          if (repository.startsWith(prefix)) {
            repository = repository.slice(prefix.length);
            break;
          }
        }
        repository = repository.replace(/^\/+|\/+$/g, "").replace(/\.git$/, "");
        if (input.enabled && !repository) {
          throw "启用仓库同步前，请填写仓库，例如 owner/repo";
        }
        if (repository) {
          const parts = repository.split("/");
          if (
            parts.length !== 2 ||
            !parts[0] ||
            !parts[1] ||
            parts.some((part) => !/^[A-Za-z0-9._-]+$/.test(part))
          ) {
            throw "仓库格式不正确，应为 owner/repo";
          }
        }
        const branch = String(input.branch || "").trim() || "main";
        if (branch.includes("..") || branch.includes("//")) throw "分支名称格式不正确";
        const path = String(input.path || "").trim().replace(/^\/+/, "") || "super-todo.db.b64";
        if (path.includes("..")) throw "仓库文件路径格式不正确";
        const changed =
          repository !== (state.repository || "") ||
          branch !== (state.branch || "main") ||
          path !== (state.path || "super-todo.db.b64");
        state.enabled = !!input.enabled;
        state.token = token;
        state.repository = repository;
        state.branch = branch;
        state.path = path;
        if (changed) {
          state.lastSyncAt = null;
          state.lastSyncUrl = null;
          state.lastSyncError = null;
        }
        if (!state.enabled) state.lastSyncError = null;
        saveSync(state);
        return syncView(state);
      }
      if (cmd === "set_ui_language") {
        return args.lang === "en" ? "en" : "zh";
      }
      if (cmd === "export_graph_image") {
        if (!args.data || !args.fileName) throw "缺少图片数据";
        return "~/Pictures/" + args.fileName;
      }
      if (cmd === "github_sync_now") {
        const state = loadSync();
        if (!state.enabled) throw "请先在 GitHub 配置中启用 GitHub 同步";
        if (!state.token || !state.token.trim()) throw "尚未配置 GitHub 访问令牌";
        const fail = (message) => {
          state.lastSyncError = message;
          saveSync(state);
          throw message;
        };
        const token = state.token.trim();
        if (token === "bad-token") {
          fail("GitHub 令牌无效或已过期（HTTP 401），请重新生成并更新访问令牌");
        }
        if (token === "offline-token") {
          fail("无法连接 GitHub，请检查网络后重试");
        }
        if (!state.repository) fail("尚未配置同步仓库，请填写 owner/repo");
        const branch = state.branch || "main";
        const path = state.path || "super-todo.db.b64";
        const url = `https://github.com/${state.repository}/blob/${branch}/${path}`;
        const syncedAt = now();
        state.lastSyncAt = syncedAt;
        state.lastSyncUrl = url;
        state.lastSyncError = null;
        saveSync(state);
        return {
          repository: state.repository,
          url,
          syncedAt,
          sizeBytes: 4096,
          fileName: path,
          direction: "uploaded",
        };
      }
      return undefined;
    }

    // Browser preview has no updater. Report "no update" so the UI can be
    // exercised with `dx serve --web` without hitting the desktop bridge.
    function updateLocationView(dir) {
      const defaultDir = "/preview/update-packages";
      const folder = String(dir || defaultDir);
      return { dir: folder, defaultDir, custom: folder !== defaultDir };
    }

    function handleUpdate(cmd, args) {
      if (cmd === "app_version") return "preview";
      if (cmd === "check_update") return null;
      if (cmd === "install_update") return { savedPath: null };
      if (cmd === "relaunch_app") return null;
      if (cmd === "update_progress") return { downloaded: 0, total: null };
      if (cmd === "update_get_download_location") {
        let saved = "";
        try {
          saved = localStorage.getItem(PREVIEW_UPDATE_DIR_KEY) || "";
        } catch (_) {}
        return updateLocationView(saved);
      }
      if (cmd === "update_choose_download_directory") return null;
      if (cmd === "update_save_download_location") {
        const defaultDir = "/preview/update-packages";
        const dir = String((args && args.dir) || "").trim();
        try {
          if (!dir || dir === defaultDir) {
            localStorage.removeItem(PREVIEW_UPDATE_DIR_KEY);
          } else {
            localStorage.setItem(PREVIEW_UPDATE_DIR_KEY, dir);
          }
        } catch (_) {}
        return updateLocationView(dir);
      }
      return undefined;
    }

    // Browser preview has no native folder picker; keep the selected folder
    // in localStorage so the modal can be exercised.
    function storageView(dir) {
      const folder = String(dir || "/preview/super-todo-data");
      return {
        dir: folder,
        dbPath: folder.replace(/\/+$/, "") + "/super-todo.db",
        currentDir: folder,
        defaultDir: "/preview/super-todo-data",
        restartRequired: false,
      };
    }

    function handleStorage(cmd, args) {
      if (cmd === "sqlite_get_location") {
        let saved = "";
        try {
          saved = localStorage.getItem(PREVIEW_STORAGE_KEY) || "";
        } catch (_) {}
        return storageView(saved);
      }
      if (cmd === "sqlite_choose_directory") return null;
      if (cmd === "sqlite_save_location") {
        const dir = String((args && args.dir) || "").trim() || "/preview/super-todo-data";
        try {
          localStorage.setItem(PREVIEW_STORAGE_KEY, dir);
        } catch (_) {}
        return storageView(dir);
      }
      return undefined;
    }

    function handle(cmd, args) {
      const syncResult = handleSync(cmd, args);
      if (syncResult !== undefined) return syncResult;
      const updateResult = handleUpdate(cmd, args);
      if (updateResult !== undefined) return updateResult;
      const storageResult = handleStorage(cmd, args);
      if (storageResult !== undefined) return storageResult;
      if (cmd === "external_change_stamp") return "";
      if (cmd === "agent_mcp_status") return { enabled: false, port: 0, url: "" };
      if (cmd === "agent_mcp_start_and_configure") return [{ enabled: false, port: 0, url: "" }, []];
      if (cmd === "agent_mcp_stop") return { enabled: false, port: 0, url: "" };

      if (cmd === "ai_detect_agents") {
        return [
          { id: "codex", name: "Codex", available: true, path: "/preview/bin/codex" },
          { id: "opencode", name: "OpenCode", available: true, path: "/preview/bin/opencode" },
          { id: "workbuddy", name: "WorkBuddy", available: false, path: null },
        ];
      }
      if (cmd === "ai_get_agent_settings") {
        try {
          const raw = localStorage.getItem(PREVIEW_AI_AGENT_KEY);
          if (raw) {
            const parsed = JSON.parse(raw);
            return { enabled: parsed.enabled !== false, agent: String(parsed.agent || "") };
          }
        } catch (_) {}
        return { enabled: true, agent: "" };
      }
      if (cmd === "ai_save_agent_settings") {
        const input = (args && args.input) || {};
        const settings = {
          enabled: input.enabled !== false,
          agent: String(input.agent || "").trim().toLowerCase(),
        };
        try {
          localStorage.setItem(PREVIEW_AI_AGENT_KEY, JSON.stringify(settings));
        } catch (_) {}
        return settings;
      }

      const db = load();
      if (!Array.isArray(db.dependencies)) db.dependencies = [];
      if (!Array.isArray(db.aiRuns)) db.aiRuns = [];
      if (!Number.isInteger(db.nextAiRunId)) db.nextAiRunId = 1;
      currentDb = db;
      const ts = now();
      switch (cmd) {
        case "bootstrap":
          break;
        case "create_todo": {
          const input = args.input || {};
          const clean = cleanTodoFields(input);
          const listId = resolveListId(db, input.listId);
          db.todos.push({
            id: db.nextTodoId++,
            title: clean.title,
            notes: clean.notes,
            completed: false,
            priority: input.priority || "medium",
            dueDate: clean.dueDate,
            riskDate: clean.riskDate,
            external: Boolean(input.external),
            listId,
            createdAt: ts,
            updatedAt: ts,
            completedAt: null,
          });
          break;
        }
        case "update_todo": {
          const input = args.input || {};
          const todo = db.todos.find((item) => item.id === input.id);
          if (!todo) throw "任务不存在或已被删除";
          const clean = cleanTodoFields(input);
          const listId = resolveListId(db, input.listId);

          let replacement = null;
          if (Array.isArray(input.dependsOnIds)) {
            const others = db.dependencies.filter((edge) => edge.todoId !== todo.id);
            const validated = validateDependencyIds(db, todo.id, input.dependsOnIds, others);
            if (todo.completed) {
              const incomplete = validated
                .map((id) => db.todos.find((item) => item.id === id))
                .filter((item) => item && !item.completed)
                .map((item) => item.title);
              if (incomplete.length) {
                throw `已完成的任务不能依赖未完成的任务：${incomplete.join("、")}`;
              }
            }
            replacement = { others, validated };
          }

          todo.title = clean.title;
          todo.notes = clean.notes;
          todo.priority = input.priority || "medium";
          todo.dueDate = clean.dueDate;
          todo.riskDate = clean.riskDate;
          todo.external = Boolean(input.external);
          todo.listId = listId;
          todo.updatedAt = ts;

          if (replacement) {
            db.dependencies = replacement.others.concat(
              replacement.validated.map((id) => ({ todoId: todo.id, dependsOnId: id }))
            );
          }
          break;
        }
        case "toggle_todo": {
          let reopenedDependents = 0;
          const todo = db.todos.find((item) => item.id === args.id);
          if (!todo) throw "任务不存在或已被删除";
          if (!todo.completed) {
            const blockers = directDependencies(db, todo.id)
              .map((id) => db.todos.find((item) => item.id === id))
              .filter((item) => item && !item.completed)
              .map((item) => item.title);
            if (blockers.length) {
              throw `还有未完成的前置任务：${blockers.join("、")}`;
            }
            todo.completed = true;
            todo.completedAt = ts;
            todo.updatedAt = ts;
          } else {
            const dependents = new Map();
            for (const edge of db.dependencies) {
              if (!dependents.has(edge.dependsOnId)) dependents.set(edge.dependsOnId, []);
              dependents.get(edge.dependsOnId).push(edge.todoId);
            }
            const affected = new Set([todo.id]);
            for (const id of affected) {
              for (const dependent of dependents.get(id) || []) affected.add(dependent);
            }
            for (const item of db.todos) {
              if (item.completed && affected.has(item.id)) {
                item.completed = false;
                item.completedAt = null;
                item.updatedAt = ts;
                if (item.id !== todo.id) reopenedDependents++;
              }
            }
          }
          save(db);
          schedulePreviewNotifications(db);
          return { ...snapshot(db), reopenedDependents };
        }
        case "restore_todo_completion": {
          const states = (args.input && args.input.states) || [];
          const target = new Map(db.todos.map((item) => [item.id, item.completed]));
          for (const state of states) {
            if (target.has(state.id)) target.set(state.id, !!state.completed);
          }
          for (const edge of db.dependencies) {
            if (target.get(edge.todoId) === true && target.get(edge.dependsOnId) === false) {
              const name = (db.todos.find((item) => item.id === edge.todoId) || {}).title || "";
              throw `已完成的任务不能依赖未完成的任务：${name}`;
            }
          }
          for (const state of states) {
            const todo = db.todos.find((item) => item.id === state.id);
            if (!todo) continue;
            todo.completed = !!state.completed;
            todo.completedAt = todo.completed ? (state.completedAt || ts) : null;
            todo.updatedAt = ts;
          }
          break;
        }
        case "delete_todo":
          db.todos = db.todos.filter((item) => item.id !== args.id);
          db.dependencies = db.dependencies.filter(
            (edge) => edge.todoId !== args.id && edge.dependsOnId !== args.id
          );
          break;
        case "restore_todo": {
          const input = args.input || {};
          const todo = input.todo;
          if (!todo) throw "缺少要恢复的任务";
          if (db.todos.some((item) => item.id === todo.id)) {
            throw "无法撤销：该任务已经存在";
          }
          const clean = cleanTodoFields(todo);
          const listId =
            Number(todo.listId) > 0 && db.lists.some((list) => list.id === todo.listId)
              ? todo.listId
              : INBOX_ID;
          const completion = new Map(db.todos.map((item) => [item.id, item.completed]));
          const graph = db.dependencies.slice();
          const completed = !!todo.completed;

          for (const dependsOnId of uniqueSorted(input.dependsOnIds)) {
            if (dependsOnId === todo.id || !completion.has(dependsOnId)) continue;
            if (completed && !completion.get(dependsOnId)) continue;
            if (wouldCreateCycle(graph, todo.id, dependsOnId)) continue;
            graph.push({ todoId: todo.id, dependsOnId });
          }
          for (const dependentId of uniqueSorted(input.dependentIds)) {
            if (dependentId === todo.id || !completion.has(dependentId)) continue;
            if (completion.get(dependentId) && !completed) continue;
            if (wouldCreateCycle(graph, dependentId, todo.id)) continue;
            graph.push({ todoId: dependentId, dependsOnId: todo.id });
          }

          db.todos.push({
            id: todo.id,
            title: clean.title,
            notes: clean.notes,
            completed,
            priority: todo.priority || "medium",
            dueDate: clean.dueDate,
            riskDate: clean.riskDate,
            listId,
            createdAt: todo.createdAt || ts,
            updatedAt: ts,
            completedAt: completed ? todo.completedAt || ts : null,
          });
          db.dependencies = graph;
          db.nextTodoId = Math.max(db.nextTodoId || 1, todo.id + 1);
          break;
        }
        case "clear_completed": {
          const removed = new Set(
            db.todos.filter((item) => item.completed).map((item) => item.id)
          );
          db.todos = db.todos.filter((item) => !item.completed);
          db.dependencies = db.dependencies.filter(
            (edge) => !removed.has(edge.todoId) && !removed.has(edge.dependsOnId)
          );
          break;
        }
        case "create_list": {
          const clean = cleanList(args.input || {});
          db.lists.push({
            id: db.nextListId++,
            name: clean.name,
            notes: clean.notes || "",
            color: clean.color,
            position: Math.max(-1, ...db.lists.map((list) => list.position)) + 1,
            createdAt: ts,
          });
          break;
        }
        case "update_list": {
          const input = args.input || {};
          const list = db.lists.find((item) => item.id === input.id);
          if (!list) throw "所选项目不存在";
          const clean = cleanList(input, input.id);
          list.name = clean.name;
          if (clean.notes !== undefined) list.notes = clean.notes;
          list.color = clean.color;
          break;
        }
        case "reorder_lists": {
          const ids = Array.isArray(args.ids) ? args.ids.map(Number) : [];
          const current = db.lists
            .slice()
            .sort((a, b) => a.position - b.position || a.id - b.id)
            .map((list) => list.id);
          const unique = new Set(ids);
          if (
            ids.length !== unique.size ||
            ids.length !== current.length ||
            ids.some((id) => !current.includes(id))
          ) {
            throw "项目排序无效";
          }
          ids.forEach((id, position) => {
            const list = db.lists.find((item) => item.id === id);
            if (list) list.position = position;
          });
          break;
        }
        case "complete_list": {
          if (!db.lists.some((list) => list.id === args.id)) {
            throw "所选项目不存在";
          }
          db.todos.forEach((todo) => {
            if (todo.listId === args.id && !todo.completed) {
              todo.completed = true;
              todo.completedAt = ts;
              todo.updatedAt = ts;
            }
          });
          break;
        }
        case "delete_list": {
          if (args.id === INBOX_ID) throw "默认项目不能删除";
          if (!db.lists.some((list) => list.id === args.id)) {
            throw "所选项目不存在";
          }
          db.todos.forEach((todo) => {
            if (todo.listId === args.id) {
              todo.listId = INBOX_ID;
              todo.updatedAt = ts;
            }
          });
          db.lists = db.lists.filter((list) => list.id !== args.id);
          break;
        }
        case "set_graph_arrow_direction": {
          const direction = args.direction;
          if (direction !== "forward" && direction !== "reverse") throw "无效的箭头方向";
          db.arrowDirection = direction;
          break;
        }
        case "ai_delete_run": {
          const run = db.aiRuns.find((item) => item.id === args.runId);
          if (!run) throw "智能流程请求不存在";
          if (run.status === "pending" || run.status === "running") {
            throw "正在执行的 AI 动作不能删除";
          }
          run.dismissed = true;
          run.prompt = "";
          run.result = "";
          run.error = "";
          if (!run.finishedAt) run.finishedAt = ts;
          break;
        }
        case "ai_clear_finished_runs": {
          db.aiRuns.forEach((run) => {
            if (run.dismissed) return;
            if (run.status === "pending" || run.status === "running") return;
            run.dismissed = true;
            run.prompt = "";
            run.result = "";
            run.error = "";
            if (!run.finishedAt) run.finishedAt = ts;
          });
          break;
        }
        case "ai_clear_stopped_runs": {
          db.aiRuns.forEach((run) => {
            if (run.dismissed || run.status !== "cancelled") return;
            run.dismissed = true;
            run.prompt = "";
            run.result = "";
            run.error = "";
            if (!run.finishedAt) run.finishedAt = ts;
          });
          break;
        }
        default:
          throw `未知命令：${cmd}`;
      }
      save(db);
      schedulePreviewNotifications(db);
      return snapshot(db);
    }

    // Browser preview has no OS scheduler. Best effort only: when the Web
    // Notification API is available and already permitted, mirror the same
    // per-kind reminders with timers. Any failure is swallowed so the e2e
    // preview and localStorage backend keep working unchanged.
    const previewTimers = new Map();
    function schedulePreviewNotifications(db) {
      for (const timer of previewTimers.values()) clearTimeout(timer);
      previewTimers.clear();
      if (typeof Notification === "undefined" || Notification.permission !== "granted") return;
      const now = Date.now();
      for (const todo of db.todos || []) {
        if (todo.completed) continue;
        for (const [kind, raw] of [
          ["截止", todo.dueDate],
          ["风险", todo.riskDate],
        ]) {
          if (!raw) continue;
          const match = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}):(\d{2})$/.exec(String(raw).trim());
          if (!match) continue;
          const at = new Date(`${match[1]}T${match[2]}:${match[3]}`).getTime();
          if (!Number.isFinite(at) || at <= now) continue;
          const key = `${todo.id}:${kind}`;
          const timer = setTimeout(() => {
            try {
              new Notification(`任务${kind}提醒`, { body: `「${todo.title}」已到${kind}时间` });
            } catch (_) {
              /* Browser notifications are optional in preview. */
            }
            previewTimers.delete(key);
          }, at - now);
          previewTimers.set(key, timer);
        }
      }
    }

    return { handle };
  })();

  // ------------------------------------------------------------ graph export
  // Draws the dependency graph on a canvas (same states, colours and badges as
  // the on-screen view) and returns the PNG as base64 for the backend to save.
  const GRAPH_FONT = '"PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Segoe UI", sans-serif';
  const GRAPH_NODE_W = 236;
  const GRAPH_NODE_H = 112;
  // Reads the palette straight from the stylesheet so the exported PNG matches
  // the current theme (paper, GitHub/VSCode light and dark) and state colours.
  function createGraphPaletteProbe() {
    const host = document.createElement("div");
    host.style.cssText =
      "position:absolute;left:-99999px;top:0;width:400px;height:300px;visibility:hidden;pointer-events:none;";
    document.body.appendChild(host);
    const computed = (el, pseudo) => getComputedStyle(el, pseudo || null);
    const add = (tag, cls, parent, text) => {
      const el = document.createElement(tag);
      if (cls) el.className = cls;
      if (text !== undefined) el.textContent = text;
      (parent || host).appendChild(el);
      return el;
    };
    const parseColor = (value) => {
      const match = /rgba?\(([^)]+)\)/i.exec(String(value || ""));
      if (!match) return null;
      const parts = match[1]
        .split(/[,\s/]+/)
        .filter(Boolean)
        .map(Number);
      if (parts.length < 3 || parts.slice(0, 4).some((n) => Number.isNaN(n))) return null;
      return [parts[0], parts[1], parts[2], parts.length > 3 ? parts[3] : 1];
    };
    const formatColor = (color) => {
      const a = Math.max(0, Math.min(1, color[3]));
      if (a >= 0.999) {
        return `rgb(${Math.round(color[0])}, ${Math.round(color[1])}, ${Math.round(color[2])})`;
      }
      return `rgba(${Math.round(color[0])}, ${Math.round(color[1])}, ${Math.round(color[2])}, ${a.toFixed(3)})`;
    };
    const effectiveBg = (el) => {
      const style = computed(el);
      const base = parseColor(style.backgroundColor) || [0, 0, 0, 0];
      const image = style.backgroundImage || "none";
      if (image === "none" || image === "") return formatColor(base);
      const match = /rgba?\([^)]+\)/i.exec(image);
      const top = match ? parseColor(match[0]) : null;
      if (!top || top[3] <= 0) return formatColor(base);
      const alpha = top[3];
      const outAlpha = alpha + base[3] * (1 - alpha);
      if (outAlpha <= 0) return formatColor(base);
      const mix = (i) => (top[i] * alpha + base[i] * base[3] * (1 - alpha)) / outAlpha;
      return formatColor([mix(0), mix(1), mix(2), outAlpha]);
    };
    const firstColor = (value) => {
      const match = /rgba?\([^)]+\)/i.exec(String(value || ""));
      return match ? match[0] : null;
    };
    const nodeProbe = (classes) => {
      const el = add("button", "graph-node " + classes, host);
      const title = add("span", "node-title", el, "Title");
      const meta = add("div", "node-meta", el);
      const status = add("span", "node-status", el, "Status");
      const due = add("span", "node-due", el, "Due");
      const state = add("span", "node-state", el);
      const risk = add("span", "node-risk-flag", el);
      const ext = add("span", "node-external", el, "Ext");
      return { el, title, meta, status, due, state, risk, ext };
    };

    const ready = nodeProbe("state-ready");
    const completed = nodeProbe("state-completed");
    const blocked = nodeProbe("state-blocked");
    const external = nodeProbe("state-ready external");
    const atRisk = nodeProbe("state-ready at-risk");
    const critical = nodeProbe("state-ready critical");
    const criticalDimmed = nodeProbe("state-ready critical-dimmed");
    const dueToday = add("span", "node-due due-today", ready.el, "Today");
    const dueOverdue = add("span", "node-due due-overdue", ready.el, "Overdue");

    const projectEl = add("button", "graph-node graph-project", host);
    const projectIcon = add("span", "project-node-icon", projectEl);
    const projectTitle = add("span", "node-title project-node-title", projectEl, "Project");
    const projectBadge = add("span", "project-node-badge", projectEl, "Other");
    const projectWaiting = add("span", "node-status project-node-waiting", projectEl, "1 task");
    const projectPrereq = add("span", "node-due project-node-prereq", projectEl, "1 prereq");
    const notesProbe = add("div", "node-notes-preview notes-rich", ready.el, "Notes");

    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    host.appendChild(svg);
    const readEdge = (classes) => {
      const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
      path.setAttribute("class", "graph-edge " + classes);
      svg.appendChild(path);
      const arrow = document.createElementNS("http://www.w3.org/2000/svg", "path");
      arrow.setAttribute("class", "graph-arrow " + classes);
      svg.appendChild(arrow);
      const ps = computed(path);
      const as = computed(arrow);
      const dashText = ps.strokeDasharray;
      const dash =
        dashText && dashText !== "none"
          ? dashText
              .split(/[,\s]+/)
              .map(Number)
              .filter((n) => !Number.isNaN(n))
          : [];
      const edgeOpacity = parseFloat(ps.opacity);
      const arrowOpacity = parseFloat(as.opacity);
      return {
        stroke: ps.stroke,
        fill: as.fill && as.fill !== "none" ? as.fill : ps.stroke,
        opacity: Number.isNaN(edgeOpacity) ? 0.78 : edgeOpacity,
        arrowOpacity: Number.isNaN(arrowOpacity) ? 1 : arrowOpacity,
        width: parseFloat(ps.strokeWidth) || 2,
        dash,
      };
    };
    const edgeCache = new Map();
    const edgeStyle = (edge) => {
      const classes = [edge.done ? "edge-done" : "edge-blocking"];
      if (edge.critical) classes.push("critical");
      else if (edge.dimmed) classes.push("critical-dimmed");
      if (edge.project) classes.push("edge-project");
      if (edge.risk) classes.push("is-risk");
      const key = classes.join(" ");
      if (!edgeCache.has(key)) edgeCache.set(key, readEdge(key));
      return edgeCache.get(key);
    };

    const readyStateStyle = computed(ready.state);
    const completedStateStyle = computed(completed.state);
    const blockedStateStyle = computed(blocked.state);
    const readyBorderWidth = parseFloat(computed(ready.el).borderTopWidth) || 1.5;
    const dimmedOpacity = parseFloat(computed(criticalDimmed.el).opacity);
    const pal = {
      bg: effectiveBg(add("div", "graph-scroll", host)),
      card: effectiveBg(ready.el),
      text: computed(ready.title).color,
      muted: computed(ready.meta).color,
      border: computed(ready.el).borderTopColor,
      borderWidth: readyBorderWidth,
      completedBg: effectiveBg(completed.el),
      completedBorder: computed(completed.el).borderTopColor,
      completedTitle: computed(completed.title).color,
      completedStrike: computed(completed.title).textDecorationColor,
      blockedBg: effectiveBg(blocked.el),
      blockedBorder: computed(blocked.el).borderTopColor,
      completedChip: computed(completed.status).backgroundColor,
      completedText: computed(completed.status).color,
      blockedChip: computed(blocked.status).backgroundColor,
      blockedText: computed(blocked.status).color,
      readyChip: computed(ready.status).backgroundColor,
      readyText: computed(ready.status).color,
      externalStatusBg: computed(external.status).backgroundColor,
      externalStatusText: computed(external.status).color,
      dueBg: computed(ready.due).backgroundColor,
      dueText: computed(ready.due).color,
      dueTodayBg: computed(dueToday).backgroundColor,
      dueTodayText: computed(dueToday).color,
      dueOverdueBg: computed(dueOverdue).backgroundColor,
      dueOverdueText: computed(dueOverdue).color,
      readyStateBg: readyStateStyle.backgroundColor,
      readyStateBorder: readyStateStyle.borderTopColor,
      readyStateDot: computed(ready.state, "::after").backgroundColor,
      completedStateBg: completedStateStyle.backgroundColor,
      completedStateBorder: completedStateStyle.borderTopColor,
      completedStateFg: completedStateStyle.color,
      blockedStateBg: blockedStateStyle.backgroundColor,
      blockedStateBorder: blockedStateStyle.borderTopColor,
      blockedStateFg: blockedStateStyle.color,
      externalBg: effectiveBg(external.el),
      externalBorder: computed(external.el).borderTopColor,
      externalBorderWidth: parseFloat(computed(external.el).borderTopWidth) || 2,
      extBadge: computed(external.ext).backgroundColor,
      extText: computed(external.ext).color,
      atRiskBg: effectiveBg(atRisk.el),
      atRiskBorder: computed(atRisk.el).borderTopColor,
      flagBg: computed(ready.risk).backgroundColor,
      flagText: computed(ready.risk).color,
      criticalBorder: computed(critical.el).borderTopColor,
      criticalRing: firstColor(computed(critical.el).boxShadow) || "rgba(123, 107, 214, 0.16)",
      dimmedOpacity: Number.isNaN(dimmedOpacity) ? 0.2 : dimmedOpacity,
      nodeShadow: firstColor(computed(ready.el).boxShadow) || "rgba(30, 22, 12, 0.10)",
      projectBg: effectiveBg(projectEl),
      projectBorder: computed(projectEl).borderTopColor,
      projectText: computed(projectTitle).color,
      projectIconBg: computed(projectIcon).backgroundColor,
      projectBadgeBg: computed(projectBadge).backgroundColor,
      projectBadgeText: computed(projectBadge).color,
      projectWaitingBg: computed(projectWaiting).backgroundColor,
      projectWaitingText: computed(projectWaiting).color,
      projectPrereqBg: computed(projectPrereq).backgroundColor,
      projectPrereqText: computed(projectPrereq).color,
      notesBg: effectiveBg(notesProbe),
      notesBorder: computed(notesProbe).borderTopColor,
      notesText: computed(notesProbe).color,
      doneColor: readEdge("edge-done").stroke,
      blockingColor: readEdge("edge-blocking").stroke,
      riskColor: readEdge("edge-blocking is-risk").stroke,
      criticalColor: readEdge("edge-blocking critical").stroke,
      projectColor: readEdge("edge-blocking edge-project").stroke,
    };
    return {
      pal,
      edgeStyle,
      dispose: () => host.remove(),
    };
  }

  window.__superTodoGraphPng = function (payloadJson) {
    const probe = createGraphPaletteProbe();
    try {
      const data = JSON.parse(payloadJson);
      const nodes = Array.isArray(data.nodes) ? data.nodes : [];
      const edges = Array.isArray(data.edges) ? data.edges : [];
      const english = document.documentElement.lang === "en";
      const pal = probe.pal;
      const PAD = 36, HEAD = 92, LEGEND = 46, R = 16;
      // Cards can be resized individually, so use each node's stored size
      // instead of the default dimensions for bounds and drawing.
      const nodeSize = (node) => ({
        w: Number.isFinite(node.w) && node.w > 0 ? node.w : GRAPH_NODE_W,
        h: Number.isFinite(node.h) && node.h > 0 ? node.h : GRAPH_NODE_H,
      });
      let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
      for (const node of nodes) {
        const { w, h } = nodeSize(node);
        minX = Math.min(minX, node.x);
        minY = Math.min(minY, node.y);
        maxX = Math.max(maxX, node.x + w);
        maxY = Math.max(maxY, node.y + h);
      }
      if (!isFinite(minX)) {
        minX = 0; minY = 0; maxX = GRAPH_NODE_W; maxY = GRAPH_NODE_H;
      }
      const graphW = maxX - minX, graphH = maxY - minY;
      const width = Math.max(760, Math.ceil(graphW + PAD * 2));
      const height = Math.ceil(HEAD + PAD + graphH + PAD + LEGEND);
      const scale = 2;
      const canvas = document.createElement("canvas");
      canvas.width = width * scale;
      canvas.height = height * scale;
      const ctx = canvas.getContext("2d");
      if (!ctx) return "";
      ctx.scale(scale, scale);
      ctx.fillStyle = pal.bg;
      ctx.fillRect(0, 0, width, height);

      const roundRect = (x, y, w, h, r) => {
        ctx.beginPath();
        ctx.moveTo(x + r, y);
        ctx.arcTo(x + w, y, x + w, y + h, r);
        ctx.arcTo(x + w, y + h, x, y + h, r);
        ctx.arcTo(x, y + h, x, y, r);
        ctx.arcTo(x, y, x + w, y, r);
        ctx.closePath();
      };
      const fitText = (text, maxWidth) => {
        if (ctx.measureText(text).width <= maxWidth) return text;
        const chars = Array.from(text);
        while (chars.length && ctx.measureText(chars.join("") + "…").width > maxWidth) chars.pop();
        return chars.join("") + "…";
      };
      const wrapTitle = (text, maxWidth) => {
        const chars = Array.from(text || "");
        const lines = [];
        let line = "";
        let index = 0;
        while (index < chars.length && lines.length < 2) {
          const next = line + chars[index];
          if (line === "" || ctx.measureText(next).width <= maxWidth) {
            line = next;
            index += 1;
          } else {
            lines.push(line);
            line = "";
          }
        }
        if (lines.length < 2 && line) lines.push(line);
        if (lines.length === 2 && index < chars.length) {
          let last = lines[1];
          while (last && ctx.measureText(last + "…").width > maxWidth) last = Array.from(last).slice(0, -1).join("");
          lines[1] = last + "…";
        }
        return lines;
      };
      // Use the browser's own rich-text layout to get wrapped lines that match
      // the on-screen notes preview (lists, paragraphs, bold, etc.).
      const notesLines = (html, boxWidth) => {
        if (!html) return [];
        const probe = document.createElement("div");
        probe.className = "node-notes-preview notes-rich";
        probe.style.cssText =
          "position:absolute;left:-99999px;top:0;width:" + boxWidth +
          "px;box-sizing:border-box;opacity:0;pointer-events:none;";
        probe.innerHTML = html;
        // innerText omits generated list markers, so add them explicitly.
        for (const list of probe.querySelectorAll("ol")) {
          let index = parseInt(list.getAttribute("start") || "1", 10) || 1;
          for (const li of list.children) {
            if (li.tagName !== "LI") continue;
            li.insertBefore(document.createTextNode(index + ". "), li.firstChild);
            index += 1;
          }
        }
        for (const list of probe.querySelectorAll("ul")) {
          for (const li of list.children) {
            if (li.tagName !== "LI") continue;
            li.insertBefore(document.createTextNode("• "), li.firstChild);
          }
        }
        document.body.appendChild(probe);
        const text = probe.innerText || probe.textContent || "";
        probe.remove();
        return text.replace(/\r\n?/g, "\n").split("\n");
      };
      const drawNotes = (nx, ny, nw, nh, html) => {
        if (!html || nh < 36) return;
        roundRect(nx, ny, nw, nh, 9);
        ctx.fillStyle = pal.notesBg;
        ctx.fill();
        ctx.strokeStyle = pal.notesBorder;
        ctx.lineWidth = 1;
        ctx.stroke();
        ctx.save();
        roundRect(nx, ny, nw, nh, 9);
        ctx.clip();
        ctx.font = "400 13px " + GRAPH_FONT;
        ctx.fillStyle = pal.notesText;
        ctx.textAlign = "left";
        ctx.textBaseline = "top";
        const maxW = nw - 20;
        let ly = ny + 8;
        for (const line of notesLines(html, nw)) {
          if (ly > ny + nh - 8) break;
          ctx.fillText(fitText(line, maxW), nx + 10, ly);
          ly += 19.5;
        }
        ctx.restore();
      };

      // header
      ctx.textAlign = "left";
      ctx.textBaseline = "alphabetic";
      ctx.fillStyle = pal.text;
      ctx.font = "700 22px " + GRAPH_FONT;
      ctx.fillText(data.title || "依赖图谱", PAD, 42);
      ctx.fillStyle = pal.muted;
      ctx.font = "500 12.5px " + GRAPH_FONT;
      ctx.fillText(data.subtitle || "", PAD, 66);

      const ox = Math.max(PAD, (width - graphW) / 2) - minX;
      const oy = HEAD + PAD - minY;
      ctx.save();
      ctx.translate(ox, oy);

      // edges first, using the same computed styles as the live SVG edges
      for (const edge of edges) {
        const style = probe.edgeStyle(edge);
        ctx.save();
        ctx.globalAlpha = style.opacity;
        ctx.strokeStyle = style.stroke;
        ctx.lineWidth = style.width;
        ctx.lineCap = "round";
        ctx.setLineDash(style.dash);
        if (edge.path) ctx.stroke(new Path2D(edge.path));
        ctx.restore();
        if (edge.arrow) {
          ctx.save();
          ctx.globalAlpha = style.arrowOpacity;
          ctx.fillStyle = style.fill;
          ctx.fill(new Path2D(edge.arrow));
          ctx.restore();
        }
      }

      for (const node of nodes) {
        const x = node.x, y = node.y;
        const { w, h } = nodeSize(node);
        ctx.save();
        ctx.globalAlpha = node.dimmed ? pal.dimmedOpacity : 1;
        if (node.project) {
          ctx.save();
          ctx.shadowColor = pal.nodeShadow;
          ctx.shadowBlur = 14;
          ctx.shadowOffsetY = 4;
          roundRect(x, y, w, h, R);
          ctx.fillStyle = pal.projectBg;
          ctx.fill();
          ctx.restore();
          roundRect(x, y, w, h, R);
          ctx.strokeStyle = pal.projectBorder;
          ctx.lineWidth = 2;
          ctx.setLineDash([6, 4]);
          ctx.stroke();
          ctx.setLineDash([]);

          // project glyph
          roundRect(x + 13, y + 12, 20, 20, 6);
          ctx.fillStyle = pal.projectIconBg;
          ctx.fill();
          ctx.beginPath();
          ctx.arc(x + 23, y + 22, 4.6, 0, Math.PI * 2);
          ctx.fillStyle = node.color || pal.projectBorder;
          ctx.fill();

          // badge
          let reservedRight = 0;
          const label = english ? "Other project" : "外部项目";
          ctx.font = "700 10.5px " + GRAPH_FONT;
          const badgeW = ctx.measureText(label).width + 16;
          const bx = x + w - 9 - badgeW, by = y + 9;
          roundRect(bx, by, badgeW, 18, 9);
          ctx.fillStyle = pal.projectBadgeBg;
          ctx.fill();
          ctx.fillStyle = pal.projectBadgeText;
          ctx.textAlign = "left";
          ctx.textBaseline = "middle";
          ctx.fillText(label, bx + 8, by + 9.6);
          reservedRight += badgeW + 5;

          // title
          const titleX = x + 13 + 20 + 8;
          const titleMax = Math.max(48, x + w - 13 - titleX - reservedRight);
          ctx.font = "700 13px " + GRAPH_FONT;
          ctx.textAlign = "left";
          ctx.textBaseline = "top";
          ctx.fillStyle = pal.projectText;
          wrapTitle(node.title || "", titleMax).forEach((line, i) => {
            ctx.fillText(line, titleX, y + 13 + i * 18.5);
          });

          // bottom chips
          const chipY = y + h - 13 - 17;
          ctx.textBaseline = "middle";
          let cursor = x + 13;
          const waitingText = english
            ? (node.waiting === 1 ? "1 task waiting" : (node.waiting || 0) + " tasks waiting")
            : node.waiting + " 个任务等待";
          ctx.font = "700 10.5px " + GRAPH_FONT;
          let pw = ctx.measureText(waitingText).width + 14;
          roundRect(cursor, chipY, pw, 17, 8.5);
          ctx.fillStyle = pal.projectWaitingBg;
          ctx.fill();
          ctx.fillStyle = pal.projectWaitingText;
          ctx.fillText(waitingText, cursor + 7, chipY + 9);
          cursor += pw + 6;
          if (node.prerequisites) {
            const preText = english
              ? node.prerequisites + (node.prerequisites === 1 ? " prerequisite" : " prerequisites")
              : node.prerequisites + " 个前置任务";
            ctx.font = "500 10.5px " + GRAPH_FONT;
            ctx.fillStyle = pal.projectPrereqText;
            ctx.fillText(fitText(preText, x + w - 13 - cursor), cursor + 2, chipY + 9);
          }
          const projectNotesY = y + 12 + 40 + 8 + 17 + 8;
          drawNotes(x + 13, projectNotesY, w - 26, y + h - 12 - projectNotesY, node.notes);
          ctx.restore();
          continue;
        }
        let border = pal.border, fill = pal.card, borderWidth = pal.borderWidth;
        if (node.state === "completed") { border = pal.completedBorder; fill = pal.completedBg; }
        else if (node.state === "blocked") { border = pal.blockedBorder; fill = pal.blockedBg; }
        if (node.external) {
          border = pal.externalBorder;
          fill = pal.externalBg;
          borderWidth = pal.externalBorderWidth;
        }
        if (node.atRisk) { border = pal.atRiskBorder; fill = pal.atRiskBg; }
        if (node.critical) {
          roundRect(x - 4, y - 4, w + 8, h + 8, R + 4);
          ctx.fillStyle = pal.criticalRing;
          ctx.fill();
          border = pal.criticalBorder;
        }
        ctx.save();
        ctx.shadowColor = pal.nodeShadow;
        ctx.shadowBlur = 14;
        ctx.shadowOffsetY = 4;
        roundRect(x, y, w, h, R);
        ctx.fillStyle = fill;
        ctx.fill();
        ctx.restore();
        roundRect(x, y, w, h, R);
        ctx.strokeStyle = border;
        ctx.lineWidth = borderWidth;
        ctx.stroke();

        ctx.save();
        roundRect(x, y, w, h, R);
        ctx.clip();

        // state glyph
        const stateX = x + 13, stateY = y + 12;
        const glyphX = stateX + 10, glyphY = stateY + 10;
        const glyphBg = node.state === "completed"
          ? pal.completedStateBg
          : node.state === "blocked" ? pal.blockedStateBg : pal.readyStateBg;
        const glyphBorder = node.state === "completed"
          ? pal.completedStateBorder
          : node.state === "blocked" ? pal.blockedStateBorder : pal.readyStateBorder;
        const glyphFg = node.state === "completed"
          ? pal.completedStateFg
          : node.state === "blocked" ? pal.blockedStateFg : pal.readyStateDot;
        ctx.beginPath();
        ctx.arc(glyphX, glyphY, 9.5, 0, Math.PI * 2);
        ctx.fillStyle = glyphBg;
        ctx.fill();
        ctx.strokeStyle = glyphBorder;
        ctx.lineWidth = 1.6;
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        ctx.stroke();
        if (node.state === "completed") {
          ctx.beginPath();
          ctx.moveTo(glyphX - 4.4, glyphY + 0.6);
          ctx.lineTo(glyphX - 1.2, glyphY + 3.8);
          ctx.lineTo(glyphX + 4.6, glyphY - 2.4);
          ctx.stroke();
        } else if (node.state === "blocked") {
          roundRect(glyphX - 4, glyphY - 0.8, 8, 7, 1.4);
          ctx.stroke();
          ctx.beginPath();
          ctx.arc(glyphX, glyphY - 0.6, 3, Math.PI, 0);
          ctx.stroke();
        } else {
          ctx.beginPath();
          ctx.arc(glyphX, glyphY, 3.4, 0, Math.PI * 2);
          ctx.fillStyle = glyphFg;
          ctx.fill();
        }

        // badges on the top-right corner
        let reservedRight = 0;
        if (node.external) {
          ctx.font = "700 10.5px " + GRAPH_FONT;
          const label = "外部";
          const tw = ctx.measureText(label).width;
          const badgeW = 10 + 7 + tw + 8, badgeH = 18;
          const bx = x + w - 9 - badgeW, by = y + 9;
          roundRect(bx, by, badgeW, badgeH, 9);
          ctx.fillStyle = pal.extBadge;
          ctx.fill();
          ctx.strokeStyle = pal.extText;
          ctx.lineWidth = 1.4;
          ctx.lineCap = "round";
          ctx.lineJoin = "round";
          const gx = bx + 8, gy = by + 5;
          ctx.beginPath();
          ctx.moveTo(gx + 3.2, gy);
          ctx.lineTo(gx + 7.5, gy);
          ctx.lineTo(gx + 7.5, gy + 4.3);
          ctx.stroke();
          ctx.beginPath();
          ctx.moveTo(gx + 7.2, gy + 0.3);
          ctx.lineTo(gx + 2.6, gy + 4.9);
          ctx.stroke();
          ctx.beginPath();
          ctx.moveTo(gx + 4.2, gy + 2.6);
          ctx.lineTo(gx + 1.6, gy + 2.6);
          ctx.lineTo(gx + 1.6, gy + 7.4);
          ctx.lineTo(gx + 6.4, gy + 7.4);
          ctx.lineTo(gx + 6.4, gy + 4.8);
          ctx.stroke();
          ctx.fillStyle = pal.extText;
          ctx.textAlign = "left";
          ctx.textBaseline = "middle";
          ctx.fillText(label, bx + 10 + 7, by + badgeH / 2 + 0.6);
          reservedRight += badgeW + 5;
        }
        if (node.atRisk) {
          const fw = 20;
          const fx = x + w - 9 - fw - reservedRight, fy = y + 9;
          roundRect(fx, fy, fw, fw, 7);
          ctx.fillStyle = pal.flagBg;
          ctx.fill();
          ctx.strokeStyle = pal.flagText;
          ctx.fillStyle = pal.flagText;
          ctx.lineWidth = 1.6;
          ctx.lineCap = "round";
          ctx.beginPath();
          ctx.arc(fx + fw / 2, fy + fw / 2, 5.6, 0, Math.PI * 2);
          ctx.stroke();
          ctx.beginPath();
          ctx.moveTo(fx + fw / 2, fy + 7.2);
          ctx.lineTo(fx + fw / 2, fy + 10.6);
          ctx.stroke();
          ctx.beginPath();
          ctx.arc(fx + fw / 2, fy + 13.4, 0.95, 0, Math.PI * 2);
          ctx.fill();
          reservedRight += fw + 4;
        }

        // title (two lines max)
        const titleX = x + 13 + 20 + 8;
        const titleMax = Math.max(48, x + w - 13 - titleX - reservedRight);
        ctx.font = "600 13px " + GRAPH_FONT;
        ctx.textAlign = "left";
        ctx.textBaseline = "top";
        ctx.fillStyle = node.state === "completed" ? pal.completedTitle : pal.text;
        const titleLines = wrapTitle(node.title || "", titleMax);
        titleLines.forEach((line, i) => {
          const ty = y + 13 + i * 18.5;
          ctx.fillText(line, titleX, ty);
          if (node.state === "completed") {
            const tw = ctx.measureText(line).width;
            ctx.strokeStyle = pal.completedStrike;
            ctx.lineWidth = 1;
            ctx.beginPath();
            ctx.moveTo(titleX, ty + 8.6);
            ctx.lineTo(titleX + tw, ty + 8.6);
            ctx.stroke();
          }
        });

        // On enlarged cards the meta sits under the header and the notes
        // preview fills the rest; on normal cards the meta is pinned to bottom.
        const notesTop = y + 92;
        const hasNotes = h >= GRAPH_NODE_H * 1.5 && !!node.notes;
        const chipY = hasNotes ? notesTop - 25 : y + h - 13 - 17;
        ctx.textBaseline = "middle";
        ctx.textAlign = "left";
        const listY = chipY - 11;
        ctx.beginPath();
        ctx.arc(x + 13 + 3, listY, 3, 0, Math.PI * 2);
        ctx.fillStyle = node.listColor || pal.muted;
        ctx.fill();
        ctx.font = "500 11px " + GRAPH_FONT;
        ctx.fillStyle = pal.muted;
        ctx.fillText(fitText(node.list || "", w - 26 - 10), x + 13 + 10, listY + 0.5);

        let cursor = x + 13;
        if (node.due) {
          ctx.font = "600 10.5px " + GRAPH_FONT;
          const text = fitText(node.due, w - 26 - 60);
          const pw = ctx.measureText(text).width + 14;
          let dueBg = pal.dueBg, dueText = pal.dueText;
          if (node.dueState === "overdue") {
            dueBg = pal.dueOverdueBg;
            dueText = pal.dueOverdueText;
          } else if (node.dueState === "today") {
            dueBg = pal.dueTodayBg;
            dueText = pal.dueTodayText;
          }
          roundRect(cursor, chipY, pw, 17, 8.5);
          ctx.fillStyle = dueBg;
          ctx.fill();
          ctx.fillStyle = dueText;
          ctx.fillText(text, cursor + 7, chipY + 9);
          cursor += pw + 6;
        }
        if (node.status) {
          ctx.font = "700 10.5px " + GRAPH_FONT;
          const text = fitText(node.status, w - 26 - 60);
          const pw = ctx.measureText(text).width + 14;
          let chipBg = pal.readyChip, chipText = pal.readyText;
          if (node.state === "completed") { chipBg = pal.completedChip; chipText = pal.completedText; }
          else if (node.state === "blocked") { chipBg = pal.blockedChip; chipText = pal.blockedText; }
          else if (node.external) { chipBg = pal.externalStatusBg; chipText = pal.externalStatusText; }
          roundRect(cursor, chipY, pw, 17, 8.5);
          ctx.fillStyle = chipBg;
          ctx.fill();
          ctx.fillStyle = chipText;
          ctx.fillText(text, cursor + 7, chipY + 9);
        }
        if (hasNotes) {
          drawNotes(x + 13, notesTop, w - 26, y + h - 12 - notesTop, node.notes);
        }
        ctx.restore();
        ctx.restore();
      }
      ctx.restore();

      // legend
      const legendY = HEAD + PAD + graphH + PAD + 14;
      ctx.save();
      ctx.textBaseline = "middle";
      ctx.textAlign = "left";
      ctx.font = "500 11.5px " + GRAPH_FONT;
      let lx = PAD;
      const legendLine = (color, dash, label) => {
        ctx.strokeStyle = color;
        ctx.lineWidth = 2;
        ctx.lineCap = "round";
        ctx.setLineDash(dash || []);
        ctx.beginPath();
        ctx.moveTo(lx, legendY + 1);
        ctx.lineTo(lx + 22, legendY + 1);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = pal.muted;
        ctx.fillText(label, lx + 28, legendY + 1.5);
        lx += 28 + ctx.measureText(label).width + 18;
      };
      legendLine(pal.doneColor, [], english ? "Done" : "已完成");
      legendLine(pal.blockingColor, [5, 5], english ? "Open" : "未完成");
      legendLine(pal.riskColor, [7, 4], english ? "Risk" : "风险");
      legendLine(pal.criticalColor, [], english ? "Key" : "关键");
      if (edges.some((edge) => edge.project)) {
        legendLine(pal.projectColor, [2, 5], english ? "Project" : "跨项目");
      }
      ctx.restore();

      return (canvas.toDataURL("image/png").split(",")[1] || "");
    } catch (err) {
      console.error("graph PNG export failed", err);
      return "";
    } finally {
      probe.dispose();
    }
  };

  window.__superTodoInvoke = async function (cmd, argsJson) {
    try {
      const args = argsJson ? JSON.parse(argsJson) : {};
      let data;
      if (hasTauri()) {
        data = await window.__TAURI_INTERNALS__.invoke(cmd, args);
      } else {
        // Let the loading state paint before returning preview data.
        await new Promise((resolve) => setTimeout(resolve, 120));
        data = preview.handle(cmd, args);
      }
      return JSON.stringify({ ok: true, data: data === undefined ? null : data });
    } catch (error) {
      return JSON.stringify({
        ok: false,
        error:
          typeof error === "string"
            ? error
            : (error && (error.message || error.error)) || String(error),
      });
    }
  };

  // The notes editor is a contenteditable surface driven by a small toolbar.
  // Keeping the selection-aware commands here avoids racing Dioxus re-renders
  // with the browser's own editing operations.
  (function installRichTextEditor() {
    let savedRange = null;

    const IMAGE_MAX_CHARS = 1400000;

    function updateCount(el) {
      const counter = document.getElementById(el.id + "-count");
      if (counter) counter.textContent = String(richTextLength(el.innerHTML));
    }

    function caretToEnd(el) {
      const range = document.createRange();
      range.selectNodeContents(el);
      range.collapse(false);
      const selection = window.getSelection();
      if (selection) {
        selection.removeAllRanges();
        selection.addRange(range);
      }
    }

    // Shrinks large pictures before embedding them in the note so notes stay
    // light enough to store and sync.
    function prepareImage(src, original) {
      return new Promise((resolve) => {
        if (!src) {
          resolve("");
          return;
        }
        if (original && /^data:image\/gif/i.test(original) && original.length <= IMAGE_MAX_CHARS) {
          resolve(original);
          return;
        }
        const img = new Image();
        img.onload = () => {
          const width0 = img.naturalWidth || 1;
          const height0 = img.naturalHeight || 1;
          const maxDim = 1600;
          const scale = Math.min(1, maxDim / Math.max(width0, height0));
          if (scale === 1 && original && original.length <= 700000) {
            resolve(original);
            return;
          }
          let width = Math.max(1, Math.round(width0 * scale));
          let height = Math.max(1, Math.round(height0 * scale));
          while (true) {
            const canvas = document.createElement("canvas");
            canvas.width = width;
            canvas.height = height;
            const ctx = canvas.getContext("2d");
            if (!ctx) {
              resolve(original || src);
              return;
            }
            ctx.fillStyle = "#ffffff";
            ctx.fillRect(0, 0, width, height);
            ctx.drawImage(img, 0, 0, width, height);
            let quality = 0.82;
            let out = canvas.toDataURL("image/jpeg", quality);
            while (out.length > IMAGE_MAX_CHARS && quality > 0.42) {
              quality -= 0.1;
              out = canvas.toDataURL("image/jpeg", quality);
            }
            if (out.length <= IMAGE_MAX_CHARS || Math.max(width, height) <= 640) {
              resolve(out);
              return;
            }
            width = Math.max(1, Math.round(width * 0.75));
            height = Math.max(1, Math.round(height * 0.75));
          }
        };
        img.onerror = () => resolve("");
        img.src = src;
      });
    }

    function insertImage(el, src) {
      if (!src) return false;
      el.focus();
      const selection = window.getSelection();
      if (savedRange && el.contains(savedRange.commonAncestorContainer)) {
        selection.removeAllRanges();
        selection.addRange(savedRange);
      }
      let inserted = false;
      try {
        inserted = document.execCommand("insertImage", false, src);
      } catch (_) {}
      if (!inserted) {
        const img = document.createElement("img");
        img.src = src;
        const range =
          selection && selection.rangeCount && el.contains(selection.anchorNode)
            ? selection.getRangeAt(0)
            : null;
        if (range) {
          range.deleteContents();
          range.insertNode(img);
          range.setStartAfter(img);
          range.collapse(true);
          selection.removeAllRanges();
          selection.addRange(range);
        } else {
          el.appendChild(img);
        }
      }
      savedRange = null;
      updateCount(el);
      el.dispatchEvent(new Event("input", { bubbles: true }));
      return true;
    }

    function rememberRange(el) {
      const selection = window.getSelection();
      if (selection && selection.rangeCount && el.contains(selection.anchorNode)) {
        savedRange = selection.getRangeAt(0).cloneRange();
      }
    }

    function restoreSelection(el) {
      const range = savedRange;
      el.focus();
      const selection = window.getSelection();
      if (range && el.contains(range.commonAncestorContainer)) {
        selection.removeAllRanges();
        selection.addRange(range);
      }
      return selection;
    }

    function placeCaretInCell(cell, atEnd) {
      if (!cell) return;
      const range = document.createRange();
      range.selectNodeContents(cell);
      range.collapse(!atEnd);
      const selection = window.getSelection();
      if (selection) {
        selection.removeAllRanges();
        selection.addRange(range);
      }
    }

    function createEmptyCell(tag) {
      const cell = document.createElement(tag);
      cell.appendChild(document.createElement("br"));
      return cell;
    }

    function columnCount(table) {
      let max = 1;
      for (const row of table.rows) {
        let count = 0;
        for (const cell of row.cells) {
          count += Math.max(1, parseInt(cell.getAttribute("colspan") || "1", 10) || 1);
        }
        max = Math.max(max, count);
      }
      return max;
    }

    function createTable(rows, cols) {
      const table = document.createElement("table");
      const head = document.createElement("thead");
      const headRow = document.createElement("tr");
      for (let col = 0; col < cols; col += 1) {
        headRow.appendChild(createEmptyCell("th"));
      }
      head.appendChild(headRow);
      table.appendChild(head);
      if (rows > 1) {
        const body = document.createElement("tbody");
        for (let row = 1; row < rows; row += 1) {
          const tr = document.createElement("tr");
          for (let col = 0; col < cols; col += 1) {
            tr.appendChild(createEmptyCell("td"));
          }
          body.appendChild(tr);
        }
        table.appendChild(body);
      }
      return table;
    }

    function finishTableEdit(el) {
      rememberRange(el);
      updateCount(el);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }

    function insertTable(el, rows, cols) {
      rows = Math.max(1, Math.min(20, rows | 0));
      cols = Math.max(1, Math.min(20, cols | 0));
      const selection = restoreSelection(el);
      let range =
        selection && selection.rangeCount ? selection.getRangeAt(0) : null;
      if (
        range &&
        !el.contains(range.commonAncestorContainer)
      ) {
        range = null;
      }
      let node = range ? range.startContainer : null;
      if (node && node.nodeType === Node.TEXT_NODE) node = node.parentNode;
      let block = null;
      if (node && node.nodeType === Node.ELEMENT_NODE && node !== el) {
        let candidate = node;
        while (candidate && candidate.parentNode !== el && candidate !== el) {
          candidate = candidate.parentNode;
        }
        if (candidate && candidate !== el && candidate.parentNode === el) {
          block = candidate;
        }
      }
      const table = createTable(rows, cols);
      if (
        block &&
        (block.tagName === "P" || block.tagName === "DIV") &&
        block.textContent.trim() === "" &&
        !block.querySelector("img,table,hr")
      ) {
        block.replaceWith(table);
      } else if (block && block.parentNode === el) {
        block.after(table);
      } else if (range) {
        range.deleteContents();
        range.insertNode(table);
        while (table.parentNode && table.parentNode !== el) {
          const parent = table.parentNode;
          parent.after(table);
        }
      } else {
        el.appendChild(table);
      }
      let after = table.nextSibling;
      while (
        after &&
        after.nodeType === Node.TEXT_NODE &&
        after.textContent.trim() === ""
      ) {
        after = after.nextSibling;
      }
      if (
        !after ||
        after.nodeType !== Node.ELEMENT_NODE ||
        !/^(P|DIV|H[1-6]|UL|OL|BLOCKQUOTE|PRE|TABLE|HR)$/.test(after.tagName)
      ) {
        const trailing = document.createElement("p");
        trailing.appendChild(document.createElement("br"));
        table.after(trailing);
      }
      const firstCell = table.querySelector("th,td");
      if (firstCell) placeCaretInCell(firstCell, false);
      finishTableEdit(el);
      return true;
    }

    function currentCell(el) {
      const selection = window.getSelection();
      if (!selection || !selection.rangeCount) return null;
      const range = selection.getRangeAt(0);
      if (!el.contains(range.commonAncestorContainer)) return null;
      let node = range.startContainer;
      if (node.nodeType === Node.TEXT_NODE) node = node.parentNode;
      if (!node || !node.closest) return null;
      const cell = node.closest("td,th");
      return cell && el.contains(cell) ? cell : null;
    }

    function addTableRowBelow(el, cell, table) {
      const row = cell.parentElement;
      const newRow = document.createElement("tr");
      const count = Math.max(1, row.cells.length);
      for (let index = 0; index < count; index += 1) {
        newRow.appendChild(createEmptyCell("td"));
      }
      if (row.parentElement && row.parentElement.tagName === "THEAD") {
        let body = table.tBodies[0];
        if (!body) {
          body = document.createElement("tbody");
          table.appendChild(body);
        }
        body.insertBefore(newRow, body.firstChild);
      } else {
        row.after(newRow);
      }
      const target =
        newRow.cells[Math.min(cell.cellIndex, newRow.cells.length - 1)] ||
        newRow.cells[0];
      placeCaretInCell(target, false);
    }

    function addTableColumnRight(cell, table) {
      const index = cell.cellIndex;
      const currentRow = cell.parentElement;
      let targetCell = null;
      for (const row of Array.from(table.rows)) {
        const inHead = row.parentElement && row.parentElement.tagName === "THEAD";
        const newCell = createEmptyCell(inHead ? "th" : "td");
        const ref = row.cells[index];
        if (ref) ref.after(newCell);
        else row.appendChild(newCell);
        if (row === currentRow) targetCell = newCell;
      }
      placeCaretInCell(targetCell, false);
    }

    function deleteTable(el, table) {
      if (!table || !table.parentNode) return;
      const paragraph = document.createElement("p");
      paragraph.appendChild(document.createElement("br"));
      table.replaceWith(paragraph);
      placeCaretInCell(paragraph, false);
    }

    function deleteTableRow(el, cell, table) {
      const row = cell.parentElement;
      const rows = Array.from(table.rows);
      if (rows.length <= 1) {
        deleteTable(el, table);
        return;
      }
      const rowIndex = rows.indexOf(row);
      const colIndex = cell.cellIndex;
      row.remove();
      const remainingRows = Array.from(table.rows);
      if (!remainingRows.length) {
        deleteTable(el, table);
        return;
      }
      const targetRow =
        remainingRows[Math.min(rowIndex, remainingRows.length - 1)] ||
        remainingRows[remainingRows.length - 1];
      const target =
        (targetRow &&
          targetRow.cells[Math.min(colIndex, targetRow.cells.length - 1)]) ||
        table.querySelector("th,td");
      if (target) placeCaretInCell(target, false);
    }

    function deleteTableColumn(el, cell, table) {
      if (columnCount(table) <= 1) {
        deleteTable(el, table);
        return;
      }
      const index = cell.cellIndex;
      const row = cell.parentElement;
      for (const tr of Array.from(table.rows)) {
        const target = tr.cells[index];
        if (target) target.remove();
      }
      for (const tr of Array.from(table.rows)) {
        if (!tr.cells.length) tr.remove();
      }
      if (!table.rows.length) {
        deleteTable(el, table);
        return;
      }
      const targetRow = row.isConnected ? row : table.rows[Math.min(index, table.rows.length - 1)];
      const target =
        (targetRow &&
          targetRow.cells[Math.min(index, targetRow.cells.length - 1)]) ||
        table.querySelector("th,td");
      if (target) placeCaretInCell(target, false);
    }

    function runTableOp(el, op) {
      restoreSelection(el);
      const cell = currentCell(el);
      if (!cell) return false;
      const table = cell.closest("table");
      if (!table) return false;
      if (op === "row-below") addTableRowBelow(el, cell, table);
      else if (op === "col-right") addTableColumnRight(cell, table);
      else if (op === "row-delete") deleteTableRow(el, cell, table);
      else if (op === "col-delete") deleteTableColumn(el, cell, table);
      else if (op === "table-delete") deleteTable(el, table);
      else return false;
      finishTableEdit(el);
      return true;
    }

    function handleEditorKeydown(el, event) {
      if (event.key !== "Tab" || event.ctrlKey || event.metaKey || event.altKey) {
        return;
      }
      const cell = currentCell(el);
      if (!cell) return;
      event.preventDefault();
      const table = cell.closest("table");
      const cells = Array.from(table.querySelectorAll("th,td"));
      let index = cells.indexOf(cell);
      let nextIndex = index + (event.shiftKey ? -1 : 1);
      if (nextIndex >= cells.length && !event.shiftKey) {
        const lastRow = table.rows[table.rows.length - 1];
        const newRow = document.createElement("tr");
        const count = Math.max(1, lastRow ? lastRow.cells.length : columnCount(table));
        for (let col = 0; col < count; col += 1) {
          newRow.appendChild(createEmptyCell("td"));
        }
        if (lastRow && lastRow.parentElement && lastRow.parentElement.tagName === "THEAD") {
          let body = table.tBodies[0];
          if (!body) {
            body = document.createElement("tbody");
            table.appendChild(body);
          }
          body.appendChild(newRow);
        } else if (lastRow) {
          lastRow.after(newRow);
        } else {
          const body = table.tBodies[0] || table.appendChild(document.createElement("tbody"));
          body.appendChild(newRow);
        }
        cells.push(...Array.from(newRow.cells));
        nextIndex = index + 1;
        finishTableEdit(el);
      }
      if (nextIndex < 0) nextIndex = 0;
      if (nextIndex >= cells.length) nextIndex = cells.length - 1;
      placeCaretInCell(cells[nextIndex], false);
      rememberRange(el);
    }

    function mdEscapeText(text) {
      return String(text || "").replace(/([\\`*_{}\[\]<>])/g, "\\$1");
    }

    function mdColorStyle(node) {
      const parts = [];
      const style = node.style || {};
      const color = (style.color || (node.tagName === "FONT" ? node.getAttribute("color") : "") || "").trim();
      const background = (style.backgroundColor || "").trim();
      if (color) parts.push("color: " + color);
      if (background) parts.push("background-color: " + background);
      return parts
        .join("; ")
        .replace(/&/g, "&amp;")
        .replace(/"/g, "&quot;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;");
    }

    function mdInline(node) {
      if (node.nodeType === Node.TEXT_NODE) {
        return mdEscapeText((node.textContent || "").replace(/\s+/g, " "));
      }
      if (node.nodeType !== Node.ELEMENT_NODE) return "";
      const tag = node.tagName;
      if (tag === "BR") return "  \n";
      if (tag === "IMG") {
        const alt = mdEscapeText(node.getAttribute("alt") || "");
        return "![" + alt + "](" + (node.getAttribute("src") || "") + ")";
      }
      const inner = () =>
        Array.from(node.childNodes)
          .map(mdInline)
          .join("");
      if (tag === "STRONG" || tag === "B") return "**" + inner() + "**";
      if (tag === "EM" || tag === "I") return "*" + inner() + "*";
      if (tag === "S" || tag === "STRIKE" || tag === "DEL") return "~~" + inner() + "~~";
      if (tag === "U") return "<u>" + inner() + "</u>";
      if (tag === "MARK") {
        const markStyle = mdColorStyle(node);
        if (markStyle) return '<span style="' + markStyle + '">' + inner() + "</span>";
        return "<mark>" + inner() + "</mark>";
      }
      if (tag === "SPAN" || tag === "FONT") {
        const spanStyle = mdColorStyle(node);
        if (spanStyle) return '<span style="' + spanStyle + '">' + inner() + "</span>";
        return inner();
      }
      if (tag === "CODE") {
        const text = node.textContent || "";
        if (text.indexOf("`") >= 0) return "`` " + text + " ``";
        return "`" + text + "`";
      }
      if (tag === "A") {
        const href = node.getAttribute("href") || "";
        const label = inner().trim() || mdEscapeText(href);
        return "[" + label + "](" + href + ")";
      }
      return inner();
    }

    function mdInlineChildren(node) {
      return Array.from(node.childNodes)
        .map(mdInline)
        .join("");
    }

    function hasBlockChild(node) {
      return Array.from(node.children || []).some((child) =>
        /^(P|DIV|H[1-6]|UL|OL|BLOCKQUOTE|PRE|HR|TABLE)$/.test(child.tagName)
      );
    }

    function mdList(node, ordered, depth) {
      const lines = [];
      let index = ordered ? parseInt(node.getAttribute("start") || "1", 10) || 1 : 1;
      for (const child of Array.from(node.children || [])) {
        if (child.tagName !== "LI") continue;
        let inline = "";
        const nested = [];
        for (const part of Array.from(child.childNodes)) {
          if (part.nodeType === 1 && (part.tagName === "UL" || part.tagName === "OL")) {
            nested.push(part);
          } else {
            inline += mdInline(part);
          }
        }
        inline = inline.trim().replace(/\n+/g, " ");
        const indent = "  ".repeat(depth);
        lines.push(indent + (ordered ? index + ". " : "- ") + inline);
        for (const sub of nested) {
          lines.push(...mdList(sub, sub.tagName === "OL", depth + 1).split("\n").filter(Boolean));
        }
        index += 1;
      }
      return lines.join("\n");
    }

    function mdTable(node) {
      const rows = Array.from(node.querySelectorAll("tr"));
      if (!rows.length) return "";
      const cells = rows.map((row) =>
        Array.from(row.cells).map((cell) =>
          mdInlineChildren(cell)
            .trim()
            .replace(/\|/g, "\\|")
            .replace(/\n+/g, " ")
        )
      );
      const cols = Math.max(1, ...cells.map((row) => row.length));
      const normalize = (row) => {
        const next = row.slice(0, cols);
        while (next.length < cols) next.push("");
        return next;
      };
      const lines = [
        "| " + normalize(cells[0]).join(" | ") + " |",
        "| " + Array(cols).fill("---").join(" | ") + " |",
      ];
      for (let i = 1; i < cells.length; i += 1) {
        lines.push("| " + normalize(cells[i]).join(" | ") + " |");
      }
      return lines.join("\n");
    }

    function mdBlock(node, depth) {
      const tag = node.tagName;
      if (/^H[1-6]$/.test(tag)) {
        return "#".repeat(Number(tag[1])) + " " + mdInlineChildren(node).trim() + "\n\n";
      }
      if (tag === "UL" || tag === "OL") {
        return mdList(node, tag === "OL", depth) + "\n\n";
      }
      if (tag === "BLOCKQUOTE") {
        const inner = mdBlocks(node, depth).trim();
        return inner
          .split("\n")
          .map((line) => (line ? "> " + line : ">"))
          .join("\n") + "\n\n";
      }
      if (tag === "PRE") {
        const text = (node.textContent || "").replace(/\n$/, "");
        const fence = text.indexOf("```") >= 0 ? "~~~" : "```";
        return fence + "\n" + text + "\n" + fence + "\n\n";
      }
      if (tag === "HR") return "---\n\n";
      if (tag === "TABLE") return mdTable(node) + "\n\n";
      if (tag === "P" || tag === "DIV") {
        if (hasBlockChild(node)) return mdBlocks(node, depth);
        const text = mdInlineChildren(node).trim();
        return text ? text + "\n\n" : "";
      }
      return mdInline(node);
    }

    function mdBlocks(container, depth) {
      let out = "";
      for (const child of Array.from(container.childNodes)) {
        if (child.nodeType === Node.TEXT_NODE) {
          const text = mdEscapeText((child.textContent || "").replace(/\s+/g, " "));
          out += text;
        } else if (child.nodeType === Node.ELEMENT_NODE) {
          if (/^(P|DIV|H[1-6]|UL|OL|BLOCKQUOTE|PRE|HR|TABLE)$/.test(child.tagName)) {
            if (out && !out.endsWith("\n\n")) out += "\n";
            out += mdBlock(child, depth);
          } else {
            out += mdInline(child);
          }
        }
      }
      return out;
    }

    function editorToMarkdown(el) {
      return mdBlocks(el, 0).replace(/\n{3,}/g, "\n\n").trim();
    }

    function handlePaste(event) {
      const items = event.clipboardData && event.clipboardData.items;
      if (!items) return;
      let file = null;
      for (const item of items) {
        if (item.type && item.type.indexOf("image/") === 0) {
          file = item.getAsFile();
          if (file) break;
        }
      }
      if (!file) return;
      event.preventDefault();
      const el = event.currentTarget;
      const selection = window.getSelection();
      if (selection && selection.rangeCount && el.contains(selection.anchorNode)) {
        savedRange = selection.getRangeAt(0).cloneRange();
      }
      const reader = new FileReader();
      reader.onload = () => {
        const raw = String(reader.result || "");
        prepareImage(raw, raw).then((src) => insertImage(el, src));
      };
      reader.readAsDataURL(file);
    }

    window.__superTodoRichText = function (action, id, value, extra) {
      const el = document.getElementById(id);
      if (!el) return "";

      if (action === "mount") {
        el.innerHTML = value || "";
        el.setAttribute("data-placeholder", extra || "");
        try { document.execCommand("styleWithCSS", false, false); } catch (_) {}
        if (!el.__superTodoRichInput) {
          el.__superTodoRichInput = () => updateCount(el);
          el.addEventListener("input", el.__superTodoRichInput);
        }
        if (!el.__superTodoRichPaste) {
          el.__superTodoRichPaste = handlePaste;
          el.addEventListener("paste", el.__superTodoRichPaste);
        }
        if (!el.__superTodoRichKeydown) {
          el.__superTodoRichKeydown = (event) => handleEditorKeydown(el, event);
          el.addEventListener("keydown", el.__superTodoRichKeydown);
        }
        if (!el.__superTodoRichSelection) {
          el.__superTodoRichSelection = () => rememberRange(el);
          document.addEventListener("selectionchange", el.__superTodoRichSelection);
        }
        // Do not summon the Android soft keyboard merely by opening the
        // editor; let the user tap into the surface when ready to type.
        const touchOnly =
          window.matchMedia &&
          window.matchMedia("(hover: none), (pointer: coarse)").matches;
        if (!touchOnly) {
          el.focus();
          caretToEnd(el);
        }
        updateCount(el);
        return String(richTextLength(el.innerHTML));
      }

      if (action === "save-range") {
        const selection = window.getSelection();
        if (selection && selection.rangeCount && el.contains(selection.anchorNode)) {
          savedRange = selection.getRangeAt(0).cloneRange();
        }
        return "";
      }

      if (action === "image-data") {
        const raw = String(value || "");
        prepareImage(raw, raw).then((src) => insertImage(el, src));
        return "";
      }

      if (action === "image") {
        const url = String(value || "").trim();
        if (!url) return "";
        el.focus();
        const selection = window.getSelection();
        if (savedRange && el.contains(savedRange.commonAncestorContainer)) {
          selection.removeAllRanges();
          selection.addRange(savedRange);
        }
        insertImage(el, url);
        return String(richTextLength(el.innerHTML));
      }

      if (action === "exec" || action === "link" || action === "color") {
        el.focus();
        const selection = window.getSelection();
        if (savedRange && el.contains(savedRange.commonAncestorContainer)) {
          selection.removeAllRanges();
          selection.addRange(savedRange);
        }
        try {
          if (action === "link") document.execCommand("createLink", false, extra || "");
          else if (action === "color") {
            try { document.execCommand("styleWithCSS", false, false); } catch (_) {}
            document.execCommand(value === "hiliteColor" ? "hiliteColor" : "foreColor", false, extra || null);
          } else document.execCommand(value, false, extra || null);
        } catch (_) {}
        if (action === "color") rememberRange(el);
        else savedRange = null;
        updateCount(el);
        return String(richTextLength(el.innerHTML));
      }

      if (action === "table") {
        const match = /^(\d+)x(\d+)$/i.exec(String(value || "3x3").trim());
        const rows = match ? parseInt(match[1], 10) : 3;
        const cols = match ? parseInt(match[2], 10) : 3;
        insertTable(el, rows, cols);
        return String(richTextLength(el.innerHTML));
      }

      if (action === "table-op") {
        runTableOp(el, String(value || ""));
        return String(richTextLength(el.innerHTML));
      }

      if (action === "read") return el.innerHTML;
      if (action === "to-markdown") return editorToMarkdown(el);
      if (action === "count") return String(richTextLength(el.innerHTML));

      if (action === "destroy") {
        if (el.__superTodoRichInput) {
          el.removeEventListener("input", el.__superTodoRichInput);
          el.__superTodoRichInput = null;
        }
        if (el.__superTodoRichPaste) {
          el.removeEventListener("paste", el.__superTodoRichPaste);
          el.__superTodoRichPaste = null;
        }
        if (el.__superTodoRichKeydown) {
          el.removeEventListener("keydown", el.__superTodoRichKeydown);
          el.__superTodoRichKeydown = null;
        }
        if (el.__superTodoRichSelection) {
          document.removeEventListener("selectionchange", el.__superTodoRichSelection);
          el.__superTodoRichSelection = null;
        }
        savedRange = null;
        return "";
      }
      return "";
    };

    // Local image picks go through the file input rendered by the editor
    // toolbar. Reading the file here keeps large pictures out of the
    // Rust/WASM bridge.
    document.addEventListener(
      "change",
      (event) => {
        const input = event.target;
        if (!input || input.id !== "notes-image-input") return;
        const file = input.files && input.files[0];
        input.value = "";
        if (!file || (file.type && file.type.indexOf("image/") !== 0)) return;
        const el = document.getElementById("notes-rich-editor");
        if (!el) return;
        const reader = new FileReader();
        reader.onload = () => {
          const raw = String(reader.result || "");
          prepareImage(raw, raw).then((src) => insertImage(el, src));
        };
        reader.readAsDataURL(file);
      },
      true
    );
  })();

  function detectPlatform() {
    const ua = (navigator && navigator.userAgent) || "";
    if (/Android/i.test(ua)) return "android";
    if (/iPhone|iPad|iPod/i.test(ua)) return "ios";
    if (/Macintosh/i.test(ua) && navigator.maxTouchPoints > 1) return "ios";
    return "desktop";
  }

  window.__superTodoIsMobile = function () {
    return detectPlatform() !== "desktop";
  };

  window.__superTodoIsIOS = function () {
    return detectPlatform() === "ios";
  };

  // The desktop shell is a native WebView, but right-click still brings up
  // the browser's own context menu. The app already renders custom menus for
  // graph nodes/edges/canvas (those handlers call preventDefault themselves);
  // this listener removes the leftover native menu everywhere else. Mobile
  // WebViews (Android and iOS) and plain browser previews keep their native
  // menu.
  if (hasTauri() && !window.__superTodoIsMobile()) {
    document.addEventListener("contextmenu", (event) => {
      event.preventDefault();
    });
  }

  // Native WebViews do not follow target="_blank" links (docs, AI results,
  // notes previews), so route external links through the desktop opener.
  document.addEventListener("click", (event) => {
    if (!hasTauri() || event.defaultPrevented) return;
    const target = event.target;
    const anchor = target && target.closest ? target.closest("a[href]") : null;
    if (!anchor) return;
    const editable = anchor.closest('[contenteditable="true"]');
    if (editable && !(event.metaKey || event.ctrlKey)) return;
    const href = anchor.href || anchor.getAttribute("href") || "";
    if (!/^(https?:|mailto:)/i.test(href)) return;
    event.preventDefault();
    window.__TAURI_INTERNALS__.invoke("open_external_url", { url: href }).catch(
      (error) => console.error("open external link failed", error)
    );
  });
})();
