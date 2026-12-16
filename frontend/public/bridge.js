// Thin IPC bridge between the Dioxus (WASM) frontend and Tauri 2.
// Every command is serialized as JSON so Rust only has to deal with strings.
(function () {
  const PREVIEW_DB_KEY = "__super_todo_preview_db_v1";
  const PREVIEW_SYNC_KEY = "__super_todo_preview_sync_v1";
  const THEME_KEY = "__super_todo_theme_v1";
  const SIDEBAR_KEY = "__super_todo_sidebar_collapsed";
  const GRAPH_POSITIONS_KEY = "__super_todo_graph_positions_v1";
  const THEMES = {
    paper: "light",
    "github-light": "light",
    "github-dark": "dark",
    "vscode-light": "light",
    "vscode-dark": "dark",
  };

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

  // Manually dragged graph node positions, stored per project.
  window.__superTodoGraphPositions = function (projectId) {
    try {
      const raw = localStorage.getItem(GRAPH_POSITIONS_KEY);
      if (!raw) return "{}";
      const parsed = JSON.parse(raw);
      return JSON.stringify((parsed && parsed[String(projectId)]) || {});
    } catch (_) {
      return "{}";
    }
  };

  window.__superTodoSetGraphPositions = function (projectId, positionsJson) {
    try {
      const raw = localStorage.getItem(GRAPH_POSITIONS_KEY);
      let parsed = {};
      if (raw) {
        try {
          parsed = JSON.parse(raw) || {};
        } catch (_) {}
      }
      if (positionsJson) {
        parsed[String(projectId)] = JSON.parse(positionsJson);
      } else {
        delete parsed[String(projectId)];
      }
      localStorage.setItem(GRAPH_POSITIONS_KEY, JSON.stringify(parsed));
    } catch (_) {}
  };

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
          { id: 1, name: "默认项目", color: "#E8663D", position: 0, createdAt: ts },
          { id: 2, name: "工作", color: "#5B7CFA", position: 1, createdAt: ts },
          { id: 3, name: "生活", color: "#3F9B72", position: 2, createdAt: ts },
        ],
        todos: [],
        dependencies: [],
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
      if ([...notes].length > 5000) throw "备注不能超过 5000 个字符";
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
      if ([...name].length > 24) throw "项目名称不能超过 24 个字符";
      const color = String(input.color || "").trim().toUpperCase();
      if (!/^#[0-9A-F]{6}$/.test(color)) throw "项目颜色应为 #RRGGBB 格式";
      if (dbHasName(name, excludingId)) {
        throw `已存在名为「${name}」的项目`;
      }
      return { name, color };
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
      if (cmd === "github_sync_now") {
        const state = loadSync();
        if (!state.enabled) throw "请先在同步设置中启用 GitHub 同步";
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

    function handle(cmd, args) {
      const syncResult = handleSync(cmd, args);
      if (syncResult !== undefined) return syncResult;

      const db = load();
      if (!Array.isArray(db.dependencies)) db.dependencies = [];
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
          list.color = clean.color;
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
})();
