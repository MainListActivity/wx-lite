(function () {
  'use strict';

  if (typeof globalThis.global === 'undefined') {
    globalThis.global = globalThis;
  }

  // =========================================================================
  // 1. State & DOM References
  // =========================================================================
  const viewportEl = document.getElementById('wx-app-viewport');
  const phoneFrameEl = document.getElementById('wx-phone-frame');
  const statusBarEl = document.getElementById('wx-statusbar');
  const navbarEl = document.getElementById('wx-navbar');
  const navBackEl = document.getElementById('wx-nav-back');
  const navTitleEl = document.getElementById('wx-nav-title');
  const tabbarEl = document.getElementById('wx-tabbar');
  const overlayRootEl = document.getElementById('wx-overlay-root');
  const tbRouteEl = document.getElementById('tb-route');
  const tbWsStatusEl = document.getElementById('tb-ws-status');
  const devicePresetEl = document.getElementById('device-preset');
  const btnReloadEl = document.getElementById('btn-reload');
  const btnToggleInspectorEl = document.getElementById('btn-toggle-inspector');
  const inspectorEl = document.getElementById('wx-inspector');
  const appdataJsonEl = document.getElementById('appdata-json');
  const stackListEl = document.getElementById('stack-list');
  const mocksEditorEl = document.getElementById('mocks-editor');
  const mocksStatusEl = document.getElementById('mocks-status');
  const consoleListEl = document.getElementById('console-list');

  const runtimeState = {
    bundle: null,
    jsSources: Object.create(null),
    moduleCache: Object.create(null),
    evaluatingStack: [],
    appConfig: null,
    appInstance: null,
    pageDefs: Object.create(null),
    componentDefs: Object.create(null),
    behaviors: Object.create(null),
    pageStack: [],
    mocks: { apis: {}, urls: {} },
    ws: null,
    wsConnected: false,
    renderScheduled: false,
    renderCallbacks: [],
    renderWaiters: [],
    injectedCssIds: new Set(),
    wxsCache: Object.create(null),
    activeNavTitle: null,
    activeNavStyle: null,
    logs: [],
    pendingWsLogs: [],
    toastTimer: null,
    loadingEl: null,
    booted: false,
  };

  const elementMetaMap = new WeakMap();

  // =========================================================================
  // 2. Logging & Server WS Bridge
  // =========================================================================
  const origConsole = {
    log: console.log.bind(console),
    warn: console.warn.bind(console),
    error: console.error.bind(console),
  };

  function safeSerialize(value, maxDepth = 12) {
    const seen = new WeakSet();
    function clone(val, depth) {
      if (val === null || val === undefined) return val;
      const t = typeof val;
      if (t === 'string' || t === 'number' || t === 'boolean') return val;
      if (t === 'bigint') return val.toString();
      if (t === 'function' || t === 'symbol') return undefined;
      if (depth > maxDepth) return '[MaxDepth]';
      if (val instanceof Date) return val.toISOString();
      if (val instanceof RegExp) return val.toString();
      if (typeof Node !== 'undefined' && val instanceof Node) return `[DOM ${val.nodeName}]`;
      if (typeof val === 'object') {
        if (seen.has(val)) return '[Circular]';
        seen.add(val);
        if (Array.isArray(val)) {
          return val.map((item) => clone(item, depth + 1));
        }
        const out = {};
        for (const k of Object.keys(val)) {
          const cloned = clone(val[k], depth + 1);
          if (cloned !== undefined) out[k] = cloned;
        }
        return out;
      }
      return String(val);
    }
    return clone(value, 0);
  }

  function formatLogArgs(args) {
    return args
      .map((a) => {
        if (typeof a === 'string') return a;
        if (a instanceof Error) return a.stack || a.message;
        try {
          return JSON.stringify(safeSerialize(a, 5));
        } catch {
          return String(a);
        }
      })
      .join(' ');
  }

  function emitLog(level, message) {
    const entry = {
      level,
      message,
      route: currentRoute(),
      timestamp: Date.now(),
    };
    runtimeState.logs.push(entry);
    if (runtimeState.logs.length > 300) {
      runtimeState.logs.shift();
    }
    appendConsoleEntry(entry);
    const wsPayload = {
      type: 'log',
      level: entry.level,
      message: entry.message,
      route: entry.route,
      timestamp: entry.timestamp,
    };
    if (runtimeState.ws && runtimeState.ws.readyState === WebSocket.OPEN) {
      sendWs(wsPayload);
    } else {
      runtimeState.pendingWsLogs.push(wsPayload);
      if (runtimeState.pendingWsLogs.length > 100) {
        runtimeState.pendingWsLogs.shift();
      }
    }
  }

  function appendConsoleEntry(entry) {
    if (!consoleListEl) return;
    const div = document.createElement('div');
    div.className = `console-entry ${entry.level}`;
    const time = entry.timestamp ? new Date(entry.timestamp).toISOString().slice(11, 19) : '';
    div.textContent = `[${time}] [${entry.level}] ${entry.message}`;
    consoleListEl.appendChild(div);
    while (consoleListEl.children.length > 200) {
      consoleListEl.removeChild(consoleListEl.firstChild);
    }
    consoleListEl.scrollTop = consoleListEl.scrollHeight;
  }

  console.log = function (...args) {
    origConsole.log(...args);
    emitLog('log', formatLogArgs(args));
  };
  console.warn = function (...args) {
    origConsole.warn(...args);
    emitLog('warn', formatLogArgs(args));
  };
  console.error = function (...args) {
    origConsole.error(...args);
    emitLog('error', formatLogArgs(args));
  };

  window.addEventListener('error', (ev) => {
    const msg = ev.error ? (ev.error.stack || ev.error.message) : ev.message;
    emitLog('error', `Uncaught Error: ${msg}`);
  });
  window.addEventListener('unhandledrejection', (ev) => {
    const r = ev.reason;
    const msg = r instanceof Error ? (r.stack || r.message) : String(r);
    emitLog('error', `Unhandled Rejection: ${msg}`);
  });

  function sendWs(payload) {
    if (runtimeState.ws && runtimeState.ws.readyState === WebSocket.OPEN) {
      try {
        runtimeState.ws.send(JSON.stringify(payload));
      } catch (err) {
        origConsole.error('WS send error', err);
      }
    }
  }

  function syncStateToServer() {
    const active = currentPage();
    sendWs({
      type: 'state_sync',
      route: currentRoute(),
      page_stack: serializePageStack(),
      data: active ? safeSerialize(active.data) : {},
    });
    updateInspector();
  }

  // =========================================================================
  // 3. Path & Utility Helpers
  // =========================================================================
  function normalizePath(p) {
    if (!p) return '';
    const cleaned = String(p).replace(/\\/g, '/').replace(/^\/+/, '');
    const parts = cleaned.split('/');
    const out = [];
    for (const part of parts) {
      if (!part || part === '.') continue;
      if (part === '..') {
        if (out.length > 0) out.pop();
      } else {
        out.push(part);
      }
    }
    return out.join('/');
  }

  function dirname(p) {
    const norm = normalizePath(p);
    const idx = norm.lastIndexOf('/');
    return idx === -1 ? '' : norm.slice(0, idx);
  }

  function resolvePath(baseFile, target) {
    if (!target) return '';
    if (target.startsWith('/')) {
      return normalizePath(target);
    }
    const dir = dirname(baseFile);
    return normalizePath(dir ? `${dir}/${target}` : target);
  }

  function stripLeadingSlash(p) {
    return String(p || '').replace(/^\/+/, '');
  }

  function parseUrlAndQuery(url) {
    const str = String(url || '');
    const qIdx = str.indexOf('?');
    const pathPart = qIdx === -1 ? str : str.slice(0, qIdx);
    const queryStr = qIdx === -1 ? '' : str.slice(qIdx + 1);
    const options = {};
    if (queryStr) {
      for (const pair of queryStr.split('&')) {
        if (!pair) continue;
        const eqIdx = pair.indexOf('=');
        if (eqIdx === -1) {
          options[decodeURIComponent(pair)] = '';
        } else {
          const k = decodeURIComponent(pair.slice(0, eqIdx));
          const v = decodeURIComponent(pair.slice(eqIdx + 1));
          options[k] = v;
        }
      }
    }
    return { path: normalizePath(pathPart), options };
  }

  function resolveRelativeUrl(baseRoute, targetUrl) {
    const str = String(targetUrl || '').trim();
    if (!str) return '';
    if (str.startsWith('/')) return str;
    const qIdx = str.indexOf('?');
    const pathPart = qIdx === -1 ? str : str.slice(0, qIdx);
    const queryPart = qIdx === -1 ? '' : str.slice(qIdx);
    const resolved = resolvePath(baseRoute, pathPart);
    return '/' + resolved + queryPart;
  }

  function camelCaseDatasetKey(rawKey) {
    const stripped = String(rawKey).replace(/^data-/i, '');
    return stripped
      .toLowerCase()
      .replace(/-([a-z0-9])/g, (_, ch) => ch.toUpperCase());
  }

  function camelCasePropName(rawName) {
    return String(rawName).replace(/-([a-zA-Z0-9])/g, (_, ch) => ch.toUpperCase());
  }

  function convertRpxInStyle(styleStr) {
    if (!styleStr || typeof styleStr !== 'string') return '';
    return styleStr.replace(/(-?\d+(?:\.\d+)?)rpx\b/gi, (_, num) => {
      return `calc(var(--wx-rpx, 0.5px) * ${num})`;
    });
  }

  function resolveAssetUrl(baseFile, src) {
    if (!src || typeof src !== 'string') return '';
    const trimmed = src.trim();
    if (
      trimmed.startsWith('http://') ||
      trimmed.startsWith('https://') ||
      trimmed.startsWith('data:') ||
      trimmed.startsWith('blob:') ||
      trimmed.startsWith('/__wx_lite/')
    ) {
      return trimmed;
    }
    const resolved = trimmed.startsWith('/')
      ? normalizePath(trimmed)
      : resolvePath(baseFile, trimmed);
    return `/__wx_lite/file/${resolved}`;
  }

  function deepClone(val) {
    if (val === null || val === undefined || typeof val !== 'object') return val;
    if (val instanceof Date) return new Date(val.getTime());
    if (val instanceof RegExp) return new RegExp(val.source, val.flags);
    if (Array.isArray(val)) return val.map((item) => deepClone(item));
    const copy = {};
    for (const key of Object.keys(val)) {
      copy[key] = deepClone(val[key]);
    }
    return copy;
  }

  function isPlainObject(v) {
    return v !== null && typeof v === 'object' && !Array.isArray(v) && !(v instanceof Date) && !(v instanceof RegExp);
  }

  function getRegExpFn(pattern, flags) {
    return new RegExp(pattern, flags);
  }

  function getDateFn(...args) {
    return args.length === 0 ? new Date() : new Date(...args);
  }

  // =========================================================================
  // 4. CommonJS Module Loader with wx:// sourceURL
  // =========================================================================
  function fetchFileSync(filePath) {
    const norm = normalizePath(filePath);
    if (Object.prototype.hasOwnProperty.call(runtimeState.jsSources, norm)) {
      return runtimeState.jsSources[norm];
    }
    try {
      const xhr = new XMLHttpRequest();
      xhr.open('GET', `/__wx_lite/file/${norm}`, false);
      xhr.send(null);
      if (xhr.status >= 200 && xhr.status < 300) {
        runtimeState.jsSources[norm] = xhr.responseText;
        return xhr.responseText;
      }
    } catch {
      // ignore
    }
    return null;
  }

  function resolveJsModulePath(callerPath, reqId) {
    const base = reqId.startsWith('/')
      ? normalizePath(reqId)
      : resolvePath(callerPath || 'app.js', reqId);

    const candidates = [];
    if (base.endsWith('.js') || base.endsWith('.json')) {
      candidates.push(base);
    } else {
      candidates.push(base, `${base}.js`, `${base}/index.js`, `${base}.json`);
    }

    for (const cand of candidates) {
      if (Object.prototype.hasOwnProperty.call(runtimeState.jsSources, cand)) {
        return cand;
      }
    }
    for (const cand of candidates) {
      if (cand.endsWith('.js') || cand.endsWith('.json')) {
        const fetched = fetchFileSync(cand);
        if (fetched !== null) return cand;
      }
    }
    return null;
  }

  function requireModule(reqId, callerPath) {
    const resolved = resolveJsModulePath(callerPath, reqId);
    if (!resolved) {
      throw new Error(`Cannot find module '${reqId}' from '${callerPath || 'root'}'`);
    }
    if (Object.prototype.hasOwnProperty.call(runtimeState.moduleCache, resolved)) {
      return runtimeState.moduleCache[resolved].exports;
    }

    const source = runtimeState.jsSources[resolved];
    const mod = { exports: {} };
    runtimeState.moduleCache[resolved] = mod;

    if (resolved.endsWith('.json')) {
      try {
        mod.exports = JSON.parse(source);
      } catch (e) {
        delete runtimeState.moduleCache[resolved];
        throw e;
      }
      return mod.exports;
    }

    const wrapped =
      `(function(module, exports, require, wx, App, Page, Component, Behavior, getApp, getCurrentPages, getRegExp, getDate){\n` +
      `${source}\n` +
      `})\n//# sourceURL=wx://${resolved}`;

    runtimeState.evaluatingStack.push(resolved);
    try {
      const factory = (0, eval)(wrapped);
      const localRequire = (childId) => requireModule(childId, resolved);
      factory.call(
        mod.exports,
        mod,
        mod.exports,
        localRequire,
        wxApi,
        AppFn,
        PageFn,
        ComponentFn,
        BehaviorFn,
        getAppFn,
        getCurrentPagesFn,
        getRegExpFn,
        getDateFn
      );
    } finally {
      runtimeState.evaluatingStack.pop();
    }
    return mod.exports;
  }

  function currentModuleRoute() {
    if (runtimeState.evaluatingStack.length === 0) return '';
    const file = runtimeState.evaluatingStack[runtimeState.evaluatingStack.length - 1];
    return file.replace(/\.js$/, '');
  }

  // =========================================================================
  // 5. WXS Runtime
  // =========================================================================
  function getWxsSource(srcPath) {
    const norm = normalizePath(srcPath);
    const mods = (runtimeState.bundle && runtimeState.bundle.wxs_modules) || {};
    if (Object.prototype.hasOwnProperty.call(mods, norm)) return mods[norm];
    if (Object.prototype.hasOwnProperty.call(mods, srcPath)) return mods[srcPath];
    return fetchFileSync(norm);
  }

  function executeWxsCode(code, wxsFilePath) {
    if (wxsFilePath && Object.prototype.hasOwnProperty.call(runtimeState.wxsCache, wxsFilePath)) {
      return runtimeState.wxsCache[wxsFilePath];
    }
    const mod = { exports: {} };
    if (wxsFilePath) {
      runtimeState.wxsCache[wxsFilePath] = mod.exports;
    }
    const localRequire = (rel) => {
      const target = resolvePath(wxsFilePath || 'app.wxs', rel);
      const targetNorm = target.endsWith('.wxs') ? target : `${target}.wxs`;
      const src = getWxsSource(targetNorm);
      if (src == null) throw new Error(`WXS require not found: ${rel}`);
      return executeWxsCode(src, targetNorm);
    };

    const sourceTag = wxsFilePath ? `\n//# sourceURL=wx://wxs/${wxsFilePath}` : '';
    const fn = new Function(
      'module',
      'exports',
      'require',
      'getRegExp',
      'getDate',
      'console',
      'JSON',
      'Math',
      'Date',
      'Array',
      'Object',
      'String',
      'Number',
      'Boolean',
      'RegExp',
      'parseInt',
      'parseFloat',
      'isNaN',
      'isFinite',
      'decodeURI',
      'decodeURIComponent',
      'encodeURI',
      'encodeURIComponent',
      `"use strict";\n${code}${sourceTag}`
    );

    fn.call(
      mod.exports,
      mod,
      mod.exports,
      localRequire,
      getRegExpFn,
      getDateFn,
      console,
      JSON,
      Math,
      Date,
      Array,
      Object,
      String,
      Number,
      Boolean,
      RegExp,
      parseInt,
      parseFloat,
      isNaN,
      isFinite,
      decodeURI,
      decodeURIComponent,
      encodeURI,
      encodeURIComponent
    );

    if (wxsFilePath) {
      runtimeState.wxsCache[wxsFilePath] = mod.exports;
    }
    return mod.exports;
  }

  function getWxsModulesForFile(wxmlPath) {
    const fileIr = getTemplateFileIr(wxmlPath);
    if (!fileIr || !Array.isArray(fileIr.wxs)) return {};
    const out = {};
    for (const tag of fileIr.wxs) {
      if (!tag || !tag.module) continue;
      try {
        if (tag.inline != null && tag.inline !== '') {
          out[tag.module] = executeWxsCode(tag.inline, `${wxmlPath}#${tag.module}.wxs`);
        } else if (tag.src) {
          const normSrc = normalizePath(tag.src);
          const code = getWxsSource(normSrc);
          if (code != null) {
            out[tag.module] = executeWxsCode(code, normSrc);
          } else {
            console.warn(`Missing WXS source: ${normSrc}`);
            out[tag.module] = {};
          }
        }
      } catch (err) {
        console.error(`WXS execution error (${tag.module} in ${wxmlPath}):`, err);
        out[tag.module] = {};
      }
    }
    return out;
  }

  // =========================================================================
  // 6. WXML Expression Evaluator & Template Lookup
  // =========================================================================
  function lookupScopeVar(name, scopeStack) {
    for (let i = scopeStack.length - 1; i >= 0; i--) {
      const frame = scopeStack[i];
      if (frame && typeof frame === 'object' && Object.prototype.hasOwnProperty.call(frame, name)) {
        return frame[name];
      }
    }
    if (name === 'undefined') return undefined;
    if (name === 'NaN') return NaN;
    if (name === 'Infinity') return Infinity;
    if (name === 'true') return true;
    if (name === 'false') return false;
    if (name === 'null') return null;
    return undefined;
  }

  function evalExpr(expr, scopeStack) {
    if (!expr || typeof expr !== 'object') return undefined;
    switch (expr.op) {
      case 'lit':
        return expr.value;
      case 'var':
        return lookupScopeVar(expr.name, scopeStack);
      case 'member': {
        const obj = evalExpr(expr.obj, scopeStack);
        if (obj === null || obj === undefined) return undefined;
        return obj[expr.prop];
      }
      case 'index': {
        const obj = evalExpr(expr.obj, scopeStack);
        if (obj === null || obj === undefined) return undefined;
        const idx = evalExpr(expr.index, scopeStack);
        return obj[idx];
      }
      case 'call': {
        const args = Array.isArray(expr.args)
          ? expr.args.map((a) => evalExpr(a, scopeStack))
          : [];
        const callee = expr.callee;
        if (!callee) return undefined;
        if (callee.op === 'member') {
          const receiver = evalExpr(callee.obj, scopeStack);
          if (receiver === null || receiver === undefined) return undefined;
          const fn = receiver[callee.prop];
          return typeof fn === 'function' ? fn.apply(receiver, args) : undefined;
        }
        if (callee.op === 'index') {
          const receiver = evalExpr(callee.obj, scopeStack);
          if (receiver === null || receiver === undefined) return undefined;
          const key = evalExpr(callee.index, scopeStack);
          const fn = receiver[key];
          return typeof fn === 'function' ? fn.apply(receiver, args) : undefined;
        }
        const fn = evalExpr(callee, scopeStack);
        return typeof fn === 'function' ? fn.apply(undefined, args) : undefined;
      }
      case 'unary': {
        const argVal = evalExpr(expr.arg, scopeStack);
        switch (expr.operator) {
          case '!':
            return !argVal;
          case '+':
            return +argVal;
          case '-':
            return -argVal;
          case '~':
            return ~argVal;
          case 'typeof':
            return typeof argVal;
          case 'void':
            return undefined;
          default:
            return undefined;
        }
      }
      case 'binary': {
        const op = expr.operator;
        if (op === '&&') {
          const l = evalExpr(expr.left, scopeStack);
          return l ? evalExpr(expr.right, scopeStack) : l;
        }
        if (op === '||') {
          const l = evalExpr(expr.left, scopeStack);
          return l ? l : evalExpr(expr.right, scopeStack);
        }
        if (op === '??') {
          const l = evalExpr(expr.left, scopeStack);
          return l !== null && l !== undefined ? l : evalExpr(expr.right, scopeStack);
        }
        const left = evalExpr(expr.left, scopeStack);
        const right = evalExpr(expr.right, scopeStack);
        switch (op) {
          case '+':
            return left + right;
          case '-':
            return left - right;
          case '*':
            return left * right;
          case '/':
            return left / right;
          case '%':
            return left % right;
          case '**':
            return left ** right;
          case '==':
            // eslint-disable-next-line eqeqeq
            return left == right;
          case '!=':
            // eslint-disable-next-line eqeqeq
            return left != right;
          case '===':
            return left === right;
          case '!==':
            return left !== right;
          case '<':
            return left < right;
          case '<=':
            return left <= right;
          case '>':
            return left > right;
          case '>=':
            return left >= right;
          case '&':
            return left & right;
          case '|':
            return left | right;
          case '^':
            return left ^ right;
          case '<<':
            return left << right;
          case '>>':
            return left >> right;
          case '>>>':
            return left >>> right;
          case 'in':
            return right != null && typeof right === 'object' ? left in right : false;
          default:
            return undefined;
        }
      }
      case 'cond':
        return evalExpr(expr.test, scopeStack)
          ? evalExpr(expr.cons, scopeStack)
          : evalExpr(expr.alt, scopeStack);
      case 'array': {
        const arr = [];
        for (const item of expr.items || []) {
          const val = evalExpr(item.expr, scopeStack);
          if (item.spread) {
            if (val != null && typeof val[Symbol.iterator] === 'function') {
              arr.push(...val);
            }
          } else {
            arr.push(val);
          }
        }
        return arr;
      }
      case 'object': {
        const obj = {};
        for (const field of expr.fields || []) {
          const val = evalExpr(field.expr, scopeStack);
          if (field.key === null || field.key === undefined) {
            if (val && typeof val === 'object') {
              Object.assign(obj, val);
            }
          } else {
            obj[field.key] = val;
          }
        }
        return obj;
      }
      default:
        return undefined;
    }
  }

  function formatWxmlText(val) {
    if (val === null || val === undefined) return '';
    if (typeof val === 'object') {
      try {
        return JSON.stringify(val);
      } catch {
        return String(val);
      }
    }
    return String(val);
  }

  function evalValueRaw(valIr, scopeStack) {
    if (valIr === null || valIr === undefined) return undefined;
    if (typeof valIr !== 'object') return valIr;
    switch (valIr.mode) {
      case 'static':
        return valIr.value;
      case 'expr':
        return evalExpr(valIr.expr, scopeStack);
      case 'interp':
        return (valIr.parts || [])
          .map((part) => {
            if (part.t === 'lit') return part.v;
            if (part.t === 'expr') return formatWxmlText(evalExpr(part.e, scopeStack));
            return '';
          })
          .join('');
      default:
        return undefined;
    }
  }

  function evalValueString(valIr, scopeStack) {
    return formatWxmlText(evalValueRaw(valIr, scopeStack));
  }

  function getTemplateFileIr(wxmlPath) {
    const templates = (runtimeState.bundle && runtimeState.bundle.templates) || {};
    const norm = normalizePath(wxmlPath);
    if (templates[norm]) return templates[norm];
    if (templates[`${norm}.wxml`]) return templates[`${norm}.wxml`];
    return null;
  }

  function resolveSubTemplate(templateName, fromWxmlPath, visited = new Set()) {
    if (!templateName || !fromWxmlPath) return null;
    const norm = normalizePath(fromWxmlPath);
    if (visited.has(norm)) return null;
    visited.add(norm);

    const fileIr = getTemplateFileIr(norm);
    if (!fileIr) return null;

    if (fileIr.sub_templates && Object.prototype.hasOwnProperty.call(fileIr.sub_templates, templateName)) {
      return {
        nodes: fileIr.sub_templates[templateName],
        ownerWxmlPath: norm,
      };
    }

    for (const imp of fileIr.imports || []) {
      const found = resolveSubTemplate(templateName, imp, visited);
      if (found) return found;
    }
    return null;
  }

  // =========================================================================
  // 7. setData Path Engine & App/Page/Component Runtime
  // =========================================================================
  function parseDataPath(path) {
    const tokens = [];
    const str = String(path);
    let i = 0;
    const n = str.length;
    while (i < n) {
      if (str[i] === '.') {
        i++;
        continue;
      }
      if (str[i] === '[') {
        i++;
        const quote = str[i] === '"' || str[i] === "'" ? str[i] : null;
        if (quote) {
          i++;
          let key = '';
          while (i < n && str[i] !== quote) key += str[i++];
          if (str[i] === quote) i++;
          if (str[i] === ']') i++;
          tokens.push(key);
        } else {
          let idxStr = '';
          while (i < n && str[i] !== ']') idxStr += str[i++];
          if (str[i] === ']') i++;
          const num = Number(idxStr);
          tokens.push(Number.isInteger(num) && idxStr !== '' ? num : idxStr);
        }
      } else {
        let key = '';
        while (i < n && str[i] !== '.' && str[i] !== '[') key += str[i++];
        tokens.push(key);
      }
    }
    return tokens;
  }

  function applyPathSet(rootObj, path, value) {
    const tokens = parseDataPath(path);
    if (tokens.length === 0) return;
    let cur = rootObj;
    for (let i = 0; i < tokens.length - 1; i++) {
      const tok = tokens[i];
      const nextTok = tokens[i + 1];
      if (cur[tok] === null || cur[tok] === undefined || typeof cur[tok] !== 'object') {
        cur[tok] = typeof nextTok === 'number' ? [] : {};
      }
      cur = cur[tok];
    }
    const last = tokens[tokens.length - 1];
    cur[last] = deepClone(value);
  }

  function getValueAtPath(rootObj, tokens) {
    let cur = rootObj;
    for (const tok of tokens) {
      if (cur === null || cur === undefined) return undefined;
      cur = cur[tok];
    }
    return cur;
  }

  function matchObserverPattern(pattern, changedPaths) {
    const pat = pattern.trim();
    if (pat === '**') return true;
    for (const changed of changedPaths) {
      if (changed === pat) return true;
      if (pat.endsWith('.**')) {
        const prefix = pat.slice(0, -3);
        if (changed === prefix || changed.startsWith(prefix + '.') || changed.startsWith(prefix + '[')) {
          return true;
        }
      }
      if (changed.startsWith(pat + '.') || changed.startsWith(pat + '[')) {
        return true;
      }
    }
    return false;
  }

  function runObservers(instance, changedPaths) {
    const observers = instance.__observers;
    if (!observers || changedPaths.length === 0) return;
    for (const key of Object.keys(observers)) {
      const fn = observers[key];
      if (typeof fn !== 'function') continue;
      const fields = key.split(',').map((s) => s.trim()).filter(Boolean);
      const matched = fields.some((f) => matchObserverPattern(f, changedPaths));
      if (matched) {
        const args = fields.map((f) => {
          if (f === '**') return instance.data;
          const clean = f.replace(/\.\*\*$/, '');
          return getValueAtPath(instance.data, parseDataPath(clean));
        });
        try {
          fn.apply(instance, args);
        } catch (err) {
          console.error(`Observer error (${key}):`, err);
        }
      }
    }
  }

  function scheduleRender(cb) {
    if (typeof cb === 'function') {
      runtimeState.renderCallbacks.push(cb);
    }
    if (runtimeState.renderScheduled) return;
    runtimeState.renderScheduled = true;
    queueMicrotask(() => {
      runtimeState.renderScheduled = false;
      performRender();
      const cbs = runtimeState.renderCallbacks.splice(0);
      for (const fn of cbs) {
        try {
          fn();
        } catch (err) {
          console.error('setData callback error:', err);
        }
      }
      const waiters = runtimeState.renderWaiters.splice(0);
      for (const resolve of waiters) {
        resolve();
      }
    });
  }

  function flushRender() {
    return new Promise((resolve) => {
      if (runtimeState.renderScheduled) {
        runtimeState.renderWaiters.push(resolve);
      } else {
        queueMicrotask(() => {
          if (runtimeState.renderScheduled) {
            runtimeState.renderWaiters.push(resolve);
          } else {
            requestAnimationFrame(() => resolve());
          }
        });
      }
    });
  }

  function makeSetData(instance) {
    return function setData(patch, callback) {
      if (!patch || typeof patch !== 'object') {
        if (typeof callback === 'function') scheduleRender(callback);
        return;
      }
      const changedPaths = Object.keys(patch);
      for (const path of changedPaths) {
        applyPathSet(instance.data, path, patch[path]);
      }
      runObservers(instance, changedPaths);
      scheduleRender(callback);
    };
  }

  function AppFn(options) {
    runtimeState.appConfig = options || {};
    const inst = Object.assign({}, options || {});
    inst.globalData = deepClone((options && options.globalData) || {});
    runtimeState.appInstance = inst;
    return inst;
  }

  function getAppFn() {
    if (!runtimeState.appInstance) {
      runtimeState.appInstance = { globalData: {} };
    }
    return runtimeState.appInstance;
  }

  function BehaviorFn(options) {
    return options || {};
  }

  function flattenBehaviors(behaviors, acc) {
    if (!Array.isArray(behaviors)) return;
    for (const b of behaviors) {
      if (!b || typeof b !== 'object') continue;
      if (Array.isArray(b.behaviors)) {
        flattenBehaviors(b.behaviors, acc);
      }
      acc.push(b);
    }
  }

  function mergeComponentDefinition(options) {
    const chain = [];
    flattenBehaviors(options.behaviors, chain);
    chain.push(options);

    const properties = {};
    const data = {};
    const methods = {};
    const observers = {};
    const lifetimes = {};
    const pageLifetimes = {};

    for (const def of chain) {
      if (def.properties) Object.assign(properties, def.properties);
      if (def.data) Object.assign(data, deepClone(def.data));
      if (def.methods) Object.assign(methods, def.methods);
      if (def.observers) Object.assign(observers, def.observers);
      if (def.lifetimes) Object.assign(lifetimes, def.lifetimes);
      for (const lt of ['created', 'attached', 'ready', 'moved', 'detached', 'error']) {
        if (typeof def[lt] === 'function' && !lifetimes[lt]) {
          lifetimes[lt] = def[lt];
        }
      }
      if (def.pageLifetimes) Object.assign(pageLifetimes, def.pageLifetimes);
    }

    return {
      properties,
      data,
      methods,
      observers,
      lifetimes,
      pageLifetimes,
      options: options.options || {},
    };
  }

  function getPropDefaultValue(propDef) {
    if (propDef === null || propDef === undefined) return undefined;
    if (typeof propDef === 'function') {
      if (propDef === String) return '';
      if (propDef === Number) return 0;
      if (propDef === Boolean) return false;
      if (propDef === Array) return [];
      if (propDef === Object) return {};
      return null;
    }
    if (typeof propDef === 'object' && Object.prototype.hasOwnProperty.call(propDef, 'value')) {
      return deepClone(propDef.value);
    }
    if (typeof propDef === 'object' && typeof propDef.type === 'function') {
      return getPropDefaultValue(propDef.type);
    }
    return undefined;
  }

  function createComponentInstance(compPath, rawDef, initialProps = {}, hostDomRef = null) {
    const merged = mergeComponentDefinition(rawDef || {});
    const inst = {
      is: compPath,
      __isComponent: true,
      __def: merged,
      __observers: merged.observers,
      __childComponents: new Map(),
      __domEl: hostDomRef,
      properties: {},
      data: deepClone(merged.data),
      methods: merged.methods,
    };

    // Copy properties defaults & initial values
    for (const propName of Object.keys(merged.properties)) {
      const def = merged.properties[propName];
      const val = Object.prototype.hasOwnProperty.call(initialProps, propName)
        ? initialProps[propName]
        : getPropDefaultValue(def);
      inst.properties[propName] = val;
      inst.data[propName] = deepClone(val);
    }
    // Also copy extra initialProps (important for page query options passed to Component-based pages)
    for (const k of Object.keys(initialProps)) {
      if (!Object.prototype.hasOwnProperty.call(inst.properties, k)) {
        inst.properties[k] = initialProps[k];
      }
      if (!Object.prototype.hasOwnProperty.call(inst.data, k)) {
        inst.data[k] = deepClone(initialProps[k]);
      }
    }

    for (const mName of Object.keys(merged.methods)) {
      inst[mName] = merged.methods[mName];
    }

    inst.setData = makeSetData(inst);
    inst.triggerEvent = function (eventName, detail = {}, eventOption = {}) {
      const targetEl = inst.__domEl;
      if (!targetEl) return;
      dispatchWeChatEvent(targetEl, eventName, detail, {
        bubbles: Boolean(eventOption.bubbles),
        composed: Boolean(eventOption.composed),
        capturePhase: Boolean(eventOption.capturePhase),
      });
    };
    inst.selectComponent = function (selector) {
      const root = inst.__domEl || viewportEl;
      if (!root) return null;
      const el = root.querySelector(selector);
      const meta = el && elementMetaMap.get(el);
      return meta && meta.componentInstance ? meta.componentInstance : null;
    };
    inst.selectAllComponents = function (selector) {
      const root = inst.__domEl || viewportEl;
      if (!root) return [];
      const out = [];
      for (const el of root.querySelectorAll(selector)) {
        const meta = elementMetaMap.get(el);
        if (meta && meta.componentInstance) out.push(meta.componentInstance);
      }
      return out;
    };
    inst.createSelectorQuery = function () {
      return wxApi.createSelectorQuery().in(inst);
    };
    inst.getRelationNodes = function () {
      return [];
    };

    if (typeof merged.lifetimes.created === 'function') {
      try {
        merged.lifetimes.created.call(inst);
      } catch (err) {
        console.error(`Component created error (${compPath}):`, err);
      }
    }
    return inst;
  }

  function updateComponentProps(inst, newProps) {
    const propsDef = inst.__def.properties || {};
    const changed = [];
    for (const k of Object.keys(newProps)) {
      const val = newProps[k];
      const oldVal = inst.properties[k];
      if (val !== oldVal) {
        inst.properties[k] = val;
        inst.data[k] = deepClone(val);
        changed.push(k);
        const def = propsDef[k];
        if (def && typeof def === 'object' && typeof def.observer === 'function') {
          try {
            def.observer.call(inst, val, oldVal, [k]);
          } catch (err) {
            console.error(`Property observer error (${k}):`, err);
          }
        }
      }
    }
    if (changed.length > 0) {
      runObservers(inst, changed);
    }
  }

  function PageFn(options) {
    const route = currentModuleRoute();
    if (route) {
      runtimeState.pageDefs[route] = options || {};
    }
  }

  function ComponentFn(options) {
    const route = currentModuleRoute();
    if (route) {
      runtimeState.componentDefs[route] = options || {};
    }
  }

  function getCurrentPagesFn() {
    return runtimeState.pageStack.slice();
  }

  function currentPage() {
    const len = runtimeState.pageStack.length;
    return len > 0 ? runtimeState.pageStack[len - 1] : null;
  }

  function currentRoute() {
    const p = currentPage();
    return p ? p.route : '';
  }

  function serializePageStack() {
    return runtimeState.pageStack.map((p) => ({
      route: p.route,
      options: p.options || {},
    }));
  }

  // =========================================================================
  // 8. CSS Injection & Navigation Chrome
  // =========================================================================
  function injectStyle(id, cssText) {
    if (!cssText) return;
    let el = document.getElementById(id);
    if (!el) {
      el = document.createElement('style');
      el.id = id;
      document.head.appendChild(el);
    }
    el.textContent = cssText;
  }

  function getPageCss(route) {
    const map = (runtimeState.bundle && runtimeState.bundle.page_css) || {};
    return map[route] || map[`${route}.wxss`] || '';
  }

  function getPageConfig(route) {
    const pages = (runtimeState.bundle && runtimeState.bundle.project && runtimeState.bundle.project.pages) || [];
    return pages.find((p) => p.route === route) || null;
  }

  function getComponentConfig(compPath) {
    const comps = (runtimeState.bundle && runtimeState.bundle.project && runtimeState.bundle.project.components) || {};
    return comps[compPath] || comps[compPath.replace(/\.json$/, '')] || null;
  }

  function updateChrome() {
    const route = currentRoute();
    const project = runtimeState.bundle && runtimeState.bundle.project;
    const globalWin = (project && project.global_window) || {};
    const pageEntry = getPageConfig(route);
    const pageWin = (pageEntry && pageEntry.window) || {};

    const title =
      runtimeState.activeNavTitle ||
      pageWin.navigation_bar_title_text ||
      globalWin.navigation_bar_title_text ||
      'MiniProgram';
    const bgColor =
      (runtimeState.activeNavStyle && runtimeState.activeNavStyle.backgroundColor) ||
      pageWin.navigation_bar_background_color ||
      globalWin.navigation_bar_background_color ||
      '#ffffff';
    const textStyle =
      (runtimeState.activeNavStyle && runtimeState.activeNavStyle.frontColor) ||
      pageWin.navigation_bar_text_style ||
      globalWin.navigation_bar_text_style ||
      'black';
    const navStyle = pageWin.navigation_style || globalWin.navigation_style || 'default';
    const pageBg = pageWin.background_color || globalWin.background_color || '#f6f6f6';

    if (tbRouteEl) tbRouteEl.textContent = route ? `/${route}` : 'none';
    if (navTitleEl) navTitleEl.textContent = title;
    if (viewportEl) viewportEl.style.backgroundColor = pageBg;

    const isLightText = textStyle === 'white' || textStyle === '#ffffff';
    if (navbarEl) {
      navbarEl.classList.toggle('hidden', navStyle === 'custom');
      navbarEl.style.backgroundColor = bgColor;
      navbarEl.style.color = isLightText ? '#ffffff' : '#000000';
    }
    if (statusBarEl) {
      statusBarEl.style.backgroundColor = bgColor;
      statusBarEl.style.color = isLightText ? '#ffffff' : '#000000';
    }
    if (navBackEl) {
      navBackEl.classList.toggle('hidden', runtimeState.pageStack.length <= 1);
    }

    // TabBar
    const tabBar = project && project.tab_bar;
    if (tabBar && Array.isArray(tabBar.list) && tabBar.list.length > 0 && tabbarEl) {
      const isTabPage = tabBar.list.some((item) => normalizePath(item.page_path) === route);
      if (isTabPage) {
        tabbarEl.classList.remove('hidden');
        tabbarEl.style.backgroundColor = tabBar.background_color || '#ffffff';
        tabbarEl.innerHTML = '';
        for (const item of tabBar.list) {
          const itemPath = normalizePath(item.page_path);
          const active = itemPath === route;
          const tabEl = document.createElement('div');
          tabEl.className = 'wx-tab-item';
          tabEl.style.color = active
            ? tabBar.selected_color || '#07c160'
            : tabBar.color || '#6b7280';

          const iconPath = active ? item.selected_icon_path || item.icon_path : item.icon_path;
          if (iconPath) {
            const img = document.createElement('img');
            img.className = 'wx-tab-icon';
            img.src = resolveAssetUrl(itemPath, '/' + normalizePath(iconPath));
            img.alt = item.text || '';
            tabEl.appendChild(img);
          }
          const lbl = document.createElement('span');
          lbl.textContent = item.text || itemPath;
          tabEl.appendChild(lbl);
          tabEl.addEventListener('click', () => {
            wxApi.switchTab({ url: '/' + itemPath });
          });
          tabbarEl.appendChild(tabEl);
        }
      } else {
        tabbarEl.classList.add('hidden');
      }
    } else if (tabbarEl) {
      tabbarEl.classList.add('hidden');
    }
  }

  // =========================================================================
  // 9. WXML Renderer & Custom Component / Slot Projection
  // =========================================================================
  function bindWeChatEvents(domEl, events, scopeStack, ownerInstance) {
    if (!Array.isArray(events) || events.length === 0) return [];
    const compiled = [];
    for (const ev of events) {
      const handlerName = evalValueString(ev.handler, scopeStack).trim();
      if (!handlerName) continue;
      compiled.push({
        name: ev.name,
        handlerName,
        catch: Boolean(ev.catch),
        capture: Boolean(ev.capture),
        mutBind: Boolean(ev.mut_bind),
        ownerInstance,
      });
    }
    return compiled;
  }

  function buildEventDetailFromDom(eventName, domEl) {
    if (!domEl) return {};
    if (eventName === 'input') {
      return { value: domEl.value || '', cursor: domEl.selectionStart || 0 };
    }
    if (eventName === 'change') {
      const tag = domEl.dataset.wxTag;
      if (tag === 'switch') return { value: Boolean(domEl.checked) };
      if (tag === 'slider') return { value: Number(domEl.value) };
      if (tag === 'checkbox-group') {
        const vals = Array.from(domEl.querySelectorAll('input[type="checkbox"]:checked')).map(
          (c) => c.value
        );
        return { value: vals };
      }
      if (tag === 'radio-group') {
        const checked = domEl.querySelector('input[type="radio"]:checked');
        return { value: checked ? checked.value : '' };
      }
      if (tag === 'picker') {
        return { value: domEl.value };
      }
      return { value: domEl.value };
    }
    if (eventName === 'submit') {
      const values = {};
      for (const input of domEl.querySelectorAll('[name]')) {
        const name = input.getAttribute('name');
        if (!name) continue;
        if (input.type === 'checkbox') {
          if (!values[name]) values[name] = [];
          if (input.checked) values[name].push(input.value);
        } else if (input.type === 'radio') {
          if (input.checked) values[name] = input.value;
        } else {
          values[name] = input.value;
        }
      }
      return { value: values };
    }
    return {};
  }

  function invokeEventHandler(handlerName, ownerInstance, eventObj) {
    if (!ownerInstance || !handlerName) return;
    const fn =
      typeof ownerInstance[handlerName] === 'function'
        ? ownerInstance[handlerName]
        : ownerInstance.methods && typeof ownerInstance.methods[handlerName] === 'function'
          ? ownerInstance.methods[handlerName]
          : null;
    if (fn) {
      try {
        fn.call(ownerInstance, eventObj);
      } catch (err) {
        console.error(`Event handler '${handlerName}' error:`, err);
      }
    }
  }

  function dispatchWeChatEvent(targetEl, eventName, detail = {}, opts = {}) {
    if (!targetEl) return false;
    const path = [];
    let cur = targetEl;
    while (cur && cur !== document.body) {
      path.push(cur);
      if (cur === viewportEl) break;
      cur = cur.parentElement;
    }

    const targetMeta = elementMetaMap.get(targetEl) || {};
    const targetInfo = {
      id: targetEl.id || '',
      dataset: targetMeta.dataset ? deepClone(targetMeta.dataset) : {},
    };

    let stopped = false;
    let handledAny = false;
    const makeEvent = (currentEl, currentMeta) => ({
      type: eventName,
      mpType: eventName,
      timeStamp: Date.now(),
      target: targetInfo,
      currentTarget: {
        id: currentEl.id || '',
        dataset: currentMeta && currentMeta.dataset ? deepClone(currentMeta.dataset) : {},
      },
      detail: detail || {},
      stopPropagation() {
        stopped = true;
      },
    });

    // Capture phase (top -> down)
    for (let i = path.length - 1; i >= 0; i--) {
      if (stopped) break;
      const el = path[i];
      const meta = elementMetaMap.get(el);
      if (!meta || !meta.events) continue;
      for (const binding of meta.events) {
        if (binding.capture && binding.name === eventName) {
          handledAny = true;
          invokeEventHandler(binding.handlerName, binding.ownerInstance, makeEvent(el, meta));
          if (binding.catch) stopped = true;
        }
      }
    }

    // Bubble phase (bottom -> up)
    const canBubble = opts.bubbles !== false;
    for (let i = 0; i < path.length; i++) {
      if (stopped) break;
      if (i > 0 && !canBubble) break;
      const el = path[i];
      const meta = elementMetaMap.get(el);
      if (!meta || !meta.events) continue;
      for (const binding of meta.events) {
        if (!binding.capture && binding.name === eventName) {
          handledAny = true;
          invokeEventHandler(binding.handlerName, binding.ownerInstance, makeEvent(el, meta));
          if (binding.catch) stopped = true;
        }
      }
    }

    return handledAny;
  }

  function attachDomListeners(domEl, compiledEvents) {
    const names = new Set(compiledEvents.map((e) => e.name));
    if (names.has('tap')) {
      domEl.addEventListener('click', (e) => {
        e.stopPropagation();
        dispatchWeChatEvent(domEl, 'tap', { x: e.clientX || 0, y: e.clientY || 0 });
      });
    }
    for (const evName of ['input', 'change', 'focus', 'blur', 'submit', 'reset']) {
      if (names.has(evName)) {
        domEl.addEventListener(evName, (e) => {
          if (evName === 'submit') e.preventDefault();
          e.stopPropagation();
          dispatchWeChatEvent(domEl, evName, buildEventDetailFromDom(evName, domEl));
        });
      }
    }
    if (names.has('confirm')) {
      domEl.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') {
          dispatchWeChatEvent(domEl, 'confirm', { value: domEl.value || '' });
        }
      });
    }
  }

  function mapBuiltinTag(tag) {
    switch (tag) {
      case 'text':
        return 'span';
      case 'image':
        return 'img';
      case 'button':
        return 'button';
      case 'input':
      case 'switch':
      case 'slider':
      case 'checkbox':
      case 'radio':
        return 'input';
      case 'textarea':
        return 'textarea';
      case 'progress':
        return 'progress';
      case 'form':
        return 'form';
      case 'label':
        return 'label';
      case 'canvas':
        return 'canvas';
      case 'web-view':
        return 'iframe';
      case 'navigator':
      case 'view':
      case 'scroll-view':
      case 'swiper':
      case 'swiper-item':
      case 'icon':
      case 'picker':
      case 'rich-text':
      case 'checkbox-group':
      case 'radio-group':
      default:
        return 'div';
    }
  }

  function renderRichTextNodes(nodes) {
    const frag = document.createDocumentFragment();
    if (typeof nodes === 'string') {
      const span = document.createElement('span');
      span.innerHTML = nodes;
      frag.appendChild(span);
      return frag;
    }
    if (!Array.isArray(nodes)) return frag;
    for (const item of nodes) {
      if (!item || typeof item !== 'object') continue;
      if (item.type === 'text') {
        frag.appendChild(document.createTextNode(item.text || ''));
      } else if (item.name) {
        const el = document.createElement(item.name);
        if (item.attrs) {
          for (const [k, v] of Object.entries(item.attrs)) {
            if (k === 'style') el.setAttribute('style', convertRpxInStyle(String(v)));
            else el.setAttribute(k, String(v));
          }
        }
        if (item.children) {
          el.appendChild(renderRichTextNodes(item.children));
        }
        frag.appendChild(el);
      }
    }
    return frag;
  }

  function renderNodeList(nodes, ctx, condState = { active: false, satisfied: false }) {
    const frag = document.createDocumentFragment();
    if (!Array.isArray(nodes)) return frag;

    for (let idx = 0; idx < nodes.length; idx++) {
      const node = nodes[idx];
      if (!node) continue;

      if (node.kind === 'text') {
        const textVal = evalValueString(node.value, ctx.scopeStack);
        // Whitespace text nodes between wx:if / wx:elif / wx:else must not break the chain
        if (textVal.trim() !== '') {
          condState.active = false;
          condState.satisfied = false;
        }
        if (textVal !== '') {
          frag.appendChild(document.createTextNode(textVal));
        }
        continue;
      }

      if (node.kind === 'slot') {
        condState.active = false;
        condState.satisfied = false;
        const slotName = node.name ? evalValueString(node.name, ctx.scopeStack) : '';
        const slotNodes = ctx.slots && ctx.slots[slotName];
        if (slotNodes && slotNodes.length > 0) {
          for (const slotEntry of slotNodes) {
            frag.appendChild(renderNodeList([slotEntry.node], slotEntry.ctx));
          }
        } else {
          frag.appendChild(renderNodeList(node.children || [], ctx));
        }
        continue;
      }

      // Evaluate wx:if / wx:elif / wx:else chain
      const hasIf = node.wx_if !== null && node.wx_if !== undefined;
      const hasElif = node.wx_elif !== null && node.wx_elif !== undefined;
      const hasElse = Boolean(node.wx_else);

      if (hasIf) {
        const matched = Boolean(evalValueRaw(node.wx_if, ctx.scopeStack));
        condState.active = true;
        condState.satisfied = matched;
        if (!matched) continue;
      } else if (hasElif) {
        if (!condState.active || condState.satisfied) continue;
        const matched = Boolean(evalValueRaw(node.wx_elif, ctx.scopeStack));
        condState.satisfied = matched;
        if (!matched) continue;
      } else if (hasElse) {
        if (!condState.active || condState.satisfied) continue;
        condState.satisfied = true;
      } else {
        condState.active = false;
        condState.satisfied = false;
      }

      // Handle wx:for
      if (node.wx_for) {
        const listVal = evalValueRaw(node.wx_for.list, ctx.scopeStack);
        const itemVar = node.wx_for.item || 'item';
        const indexVar = node.wx_for.index || 'index';
        const pairs = [];
        if (Array.isArray(listVal)) {
          for (let i = 0; i < listVal.length; i++) pairs.push([i, listVal[i]]);
        } else if (typeof listVal === 'number' && listVal > 0) {
          const count = Math.floor(listVal);
          for (let i = 0; i < count; i++) pairs.push([i, i]);
        } else if (typeof listVal === 'string') {
          for (let i = 0; i < listVal.length; i++) pairs.push([i, listVal[i]]);
        } else if (isPlainObject(listVal)) {
          for (const k of Object.keys(listVal)) pairs.push([k, listVal[k]]);
        }

        for (let iterIdx = 0; iterIdx < pairs.length; iterIdx++) {
          const [k, v] = pairs[iterIdx];
          const loopScope = { [itemVar]: v, [indexVar]: k };
          const loopCtx = {
            ...ctx,
            treeKey: `${ctx.treeKey}:${idx}#${iterIdx}`,
            scopeStack: [...ctx.scopeStack, loopScope],
          };
          frag.appendChild(renderSingleNonForNode(node, loopCtx));
        }
        continue;
      }

      const itemCtx = {
        ...ctx,
        treeKey: `${ctx.treeKey}:${idx}`,
      };
      frag.appendChild(renderSingleNonForNode(node, itemCtx));
    }

    return frag;
  }

  function renderSingleNonForNode(node, ctx) {
    const frag = document.createDocumentFragment();

    if (node.kind === 'template_ref') {
      const tmplName = evalValueString(node.is_name, ctx.scopeStack);
      const resolved = resolveSubTemplate(tmplName, ctx.wxmlPath);
      if (!resolved) {
        return frag;
      }
      let tmplData = {};
      if (node.data) {
        const evaluated = evalValueRaw(node.data, ctx.scopeStack);
        if (evaluated && typeof evaluated === 'object') {
          tmplData = evaluated;
        }
      }
      const tmplWxs = getWxsModulesForFile(resolved.ownerWxmlPath);
      const nextCtx = {
        ...ctx,
        wxmlPath: resolved.ownerWxmlPath,
        scopeStack: [tmplWxs, tmplData],
      };
      frag.appendChild(renderNodeList(resolved.nodes, nextCtx));
      return frag;
    }

    if (node.kind !== 'element') return frag;

    if (node.tag === 'block') {
      frag.appendChild(renderNodeList(node.children || [], ctx));
      return frag;
    }

    // Check if tag is a custom component
    const compPath = ctx.usingComponents && ctx.usingComponents[node.tag];
    if (compPath) {
      return renderCustomComponentNode(node, compPath, ctx);
    }

    // Built-in element
    const htmlTag = mapBuiltinTag(node.tag);
    const el = document.createElement(htmlTag);
    el.dataset.wxTag = node.tag;

    const rawAttrs = node.attrs || {};
    let userClass = '';
    const evalAttrs = {};
    for (const [k, vIr] of Object.entries(rawAttrs)) {
      evalAttrs[k] = evalValueRaw(vIr, ctx.scopeStack);
    }

    if (evalAttrs.id !== undefined && evalAttrs.id !== null && evalAttrs.id !== '') {
      el.id = String(evalAttrs.id);
    }
    if (evalAttrs.class) {
      userClass = String(evalAttrs.class);
    }
    el.className = `wx-${node.tag}${userClass ? ' ' + userClass : ''}`;

    if (evalAttrs.style) {
      el.setAttribute('style', convertRpxInStyle(String(evalAttrs.style)));
    }
    if (evalAttrs.hidden) {
      el.style.display = 'none';
    }

    // Dataset
    const datasetObj = {};
    if (node.dataset) {
      for (const [dk, dvIr] of Object.entries(node.dataset)) {
        const camelKey = camelCaseDatasetKey(dk);
        const val = evalValueRaw(dvIr, ctx.scopeStack);
        if (val !== undefined) {
          datasetObj[camelKey] = val;
        }
      }
    }

    // Tag-specific attributes
    if (node.tag === 'image') {
      el.src = resolveAssetUrl(ctx.wxmlPath, String(evalAttrs.src || ''));
      el.alt = String(evalAttrs.alt || '');
      const mode = evalAttrs.mode || 'scaleToFill';
      if (mode === 'aspectFit') el.style.objectFit = 'contain';
      else if (mode === 'aspectFill') el.style.objectFit = 'cover';
      else if (mode === 'widthFix') {
        el.style.width = '100%';
        el.style.height = 'auto';
      } else if (mode === 'heightFix') {
        el.style.height = '100%';
        el.style.width = 'auto';
      } else {
        el.style.objectFit = 'fill';
      }
    } else if (node.tag === 'button') {
      const formType = evalAttrs['form-type'];
      el.type = formType === 'submit' || formType === 'reset' ? formType : 'button';
      if (evalAttrs.type) el.setAttribute('data-type', String(evalAttrs.type));
      if (evalAttrs.size) el.setAttribute('data-size', String(evalAttrs.size));
      if (evalAttrs.plain) el.setAttribute('data-plain', 'true');
      if (evalAttrs.disabled) el.disabled = true;
    } else if (node.tag === 'input') {
      const t = evalAttrs.type || 'text';
      el.type = t === 'number' || t === 'digit' ? 'number' : evalAttrs.password ? 'password' : 'text';
      if (evalAttrs.value !== undefined && evalAttrs.value !== null) el.value = String(evalAttrs.value);
      if (evalAttrs.placeholder !== undefined) el.placeholder = String(evalAttrs.placeholder);
      if (evalAttrs.name) el.name = String(evalAttrs.name);
      if (evalAttrs.disabled) el.disabled = true;
      if (evalAttrs.maxlength != null && Number(evalAttrs.maxlength) > 0) {
        el.maxLength = Number(evalAttrs.maxlength);
      }
    } else if (node.tag === 'textarea') {
      if (evalAttrs.value !== undefined && evalAttrs.value !== null) el.value = String(evalAttrs.value);
      if (evalAttrs.placeholder !== undefined) el.placeholder = String(evalAttrs.placeholder);
      if (evalAttrs.name) el.name = String(evalAttrs.name);
      if (evalAttrs.disabled) el.disabled = true;
    } else if (node.tag === 'scroll-view') {
      if (evalAttrs['scroll-x']) el.style.overflowX = 'auto';
      if (evalAttrs['scroll-y']) el.style.overflowY = 'auto';
    } else if (node.tag === 'switch') {
      el.type = 'checkbox';
      el.checked = Boolean(evalAttrs.checked);
      if (evalAttrs.disabled) el.disabled = true;
    } else if (node.tag === 'checkbox' || node.tag === 'radio') {
      el.type = node.tag;
      el.checked = Boolean(evalAttrs.checked);
      if (evalAttrs.value !== undefined) el.value = String(evalAttrs.value);
      if (evalAttrs.disabled) el.disabled = true;
    } else if (node.tag === 'slider') {
      el.type = 'range';
      el.min = evalAttrs.min != null ? String(evalAttrs.min) : '0';
      el.max = evalAttrs.max != null ? String(evalAttrs.max) : '100';
      el.step = evalAttrs.step != null ? String(evalAttrs.step) : '1';
      el.value = evalAttrs.value != null ? String(evalAttrs.value) : '0';
      if (evalAttrs.disabled) el.disabled = true;
    } else if (node.tag === 'progress') {
      el.max = 100;
      el.value = Number(evalAttrs.percent || 0);
    } else if (node.tag === 'web-view') {
      if (evalAttrs.src) el.src = String(evalAttrs.src);
    } else if (node.tag === 'rich-text') {
      el.appendChild(renderRichTextNodes(evalAttrs.nodes));
    } else if (node.tag === 'navigator') {
      const navUrl = evalAttrs.url ? String(evalAttrs.url) : '';
      const openType = evalAttrs['open-type'] || 'navigate';
      el.setAttribute('data-url', navUrl);
      el.setAttribute('data-open-type', openType);
      el.addEventListener('click', (e) => {
        e.stopPropagation();
        dispatchWeChatEvent(el, 'tap', { x: e.clientX || 0, y: e.clientY || 0 });
        if (openType === 'navigateBack') {
          wxApi.navigateBack({ delta: Number(evalAttrs.delta || 1) });
        } else if (navUrl) {
          const methodMap = {
            navigate: 'navigateTo',
            redirect: 'redirectTo',
            switchTab: 'switchTab',
            reLaunch: 'reLaunch',
          };
          const fn = wxApi[methodMap[openType] || 'navigateTo'];
          if (fn) fn({ url: resolveRelativeUrl(currentRoute(), navUrl) });
        }
      });
    } else if (node.tag === 'icon') {
      const iconMap = {
        success: '✓',
        info: 'ℹ',
        warn: '⚠',
        waiting: '⏱',
        cancel: '✕',
        clear: '⊗',
        search: '🔍',
      };
      el.textContent = iconMap[evalAttrs.type] || '●';
      if (evalAttrs.color) el.style.color = String(evalAttrs.color);
      if (evalAttrs.size) el.style.fontSize = `${Number(evalAttrs.size)}px`;
    }

    // Bind events
    const compiledEvents = bindWeChatEvents(el, node.events, ctx.scopeStack, ctx.ownerInstance);
    elementMetaMap.set(el, {
      tag: node.tag,
      dataset: datasetObj,
      events: compiledEvents,
      attrs: evalAttrs,
    });
    if (node.tag !== 'navigator') {
      attachDomListeners(el, compiledEvents);
    }

    if (node.tag !== 'rich-text') {
      el.appendChild(renderNodeList(node.children || [], ctx));
    }
    return el;
  }

  function renderCustomComponentNode(node, compPathRaw, ctx) {
    const compPath = normalizePath(compPathRaw).replace(/\.json$/, '');
    const compWxmlPath = `${compPath}.wxml`;
    const compCss = getPageCss(compPath);
    if (compCss && !runtimeState.injectedCssIds.has(compPath)) {
      runtimeState.injectedCssIds.add(compPath);
      injectStyle(`wx-comp-css-${compPath.replace(/[^a-zA-Z0-9_-]/g, '_')}`, compCss);
    }

    // Evaluate passed props
    const props = {};
    for (const [k, vIr] of Object.entries(node.attrs || {})) {
      if (k === 'id' || k === 'class' || k === 'style' || k === 'hidden') continue;
      const val = evalValueRaw(vIr, ctx.scopeStack);
      props[k] = val;
      const camel = camelCasePropName(k);
      if (camel !== k) props[camel] = val;
    }

    // Reuse or create persistent component instance
    const parentChildren = ctx.ownerInstance.__childComponents;
    let compInst = parentChildren.get(ctx.treeKey);
    if (!compInst || compInst.is !== compPath) {
      const compJsPath = `${compPath}.js`;
      if (
        !runtimeState.componentDefs[compPath] &&
        (Object.prototype.hasOwnProperty.call(runtimeState.jsSources, compJsPath) ||
          fetchFileSync(compJsPath) !== null)
      ) {
        requireModule(compJsPath, 'app.js');
      }
      const def = runtimeState.componentDefs[compPath] || {};
      compInst = createComponentInstance(compPath, def, props, null);
      parentChildren.set(ctx.treeKey, compInst);
      if (compInst.__def.lifetimes.attached) {
        try {
          compInst.__def.lifetimes.attached.call(compInst);
        } catch (err) {
          console.error(`Component attached error (${compPath}):`, err);
        }
      }
      if (compInst.__def.lifetimes.ready) {
        try {
          compInst.__def.lifetimes.ready.call(compInst);
        } catch (err) {
          console.error(`Component ready error (${compPath}):`, err);
        }
      }
    } else {
      updateComponentProps(compInst, props);
    }

    const hostEl = document.createElement('div');
    hostEl.dataset.wxTag = node.tag;
    hostEl.dataset.wxComponent = compPath;
    compInst.__domEl = hostEl;

    const idVal = node.attrs && node.attrs.id ? evalValueString(node.attrs.id, ctx.scopeStack) : '';
    if (idVal) hostEl.id = idVal;
    const classVal = node.attrs && node.attrs.class ? evalValueString(node.attrs.class, ctx.scopeStack) : '';
    hostEl.className = `wx-component wx-${node.tag}${classVal ? ' ' + classVal : ''}`;
    if (node.attrs && node.attrs.style) {
      hostEl.setAttribute('style', convertRpxInStyle(evalValueString(node.attrs.style, ctx.scopeStack)));
    }

    const datasetObj = {};
    if (node.dataset) {
      for (const [dk, dvIr] of Object.entries(node.dataset)) {
        datasetObj[camelCaseDatasetKey(dk)] = evalValueRaw(dvIr, ctx.scopeStack);
      }
    }
    const compiledEvents = bindWeChatEvents(hostEl, node.events, ctx.scopeStack, ctx.ownerInstance);
    elementMetaMap.set(hostEl, {
      tag: node.tag,
      dataset: datasetObj,
      events: compiledEvents,
      componentInstance: compInst,
    });
    attachDomListeners(hostEl, compiledEvents);

    // Collect slots from parent children
    const slots = Object.create(null);
    for (const childNode of node.children || []) {
      let slotName = '';
      if (childNode.kind === 'element') {
        if (childNode.slot) {
          slotName = evalValueString(childNode.slot, ctx.scopeStack);
        } else if (childNode.attrs && childNode.attrs.slot) {
          slotName = evalValueString(childNode.attrs.slot, ctx.scopeStack);
        }
      }
      if (!slots[slotName]) slots[slotName] = [];
      slots[slotName].push({ node: childNode, ctx });
    }

    const compFileIr = getTemplateFileIr(compWxmlPath);
    if (compFileIr) {
      const compMeta = getComponentConfig(compPath);
      const compWxs = getWxsModulesForFile(compWxmlPath);
      const compCtx = {
        wxmlPath: compWxmlPath,
        ownerInstance: compInst,
        usingComponents: (compMeta && compMeta.using_components) || {},
        slots,
        treeKey: `comp:${compPath}`,
        scopeStack: [compInst.data, compWxs],
      };
      hostEl.appendChild(renderNodeList(compFileIr.nodes, compCtx));
    }

    return hostEl;
  }

  function performRender() {
    const page = currentPage();
    if (!page || !viewportEl) return;

    const wxmlPath = `${page.route}.wxml`;
    const fileIr = getTemplateFileIr(wxmlPath);
    const pageEntry = getPageConfig(page.route);
    const pageCss = getPageCss(page.route);
    injectStyle('wx-page-css', pageCss);

    viewportEl.innerHTML = '';
    const pageRoot = document.createElement('div');
    pageRoot.className = 'wx-page-root';
    pageRoot.dataset.route = page.route;

    if (fileIr) {
      const pageWxs = getWxsModulesForFile(wxmlPath);
      const ctx = {
        wxmlPath,
        ownerInstance: page,
        usingComponents: (pageEntry && pageEntry.using_components) || {},
        slots: null,
        treeKey: `page:${page.route}`,
        scopeStack: [page.data, pageWxs],
      };
      pageRoot.appendChild(renderNodeList(fileIr.nodes, ctx));
    } else {
      const msg = document.createElement('div');
      msg.style.padding = '16px';
      msg.style.color = '#ef4444';
      msg.textContent = `Template not found: ${wxmlPath}`;
      pageRoot.appendChild(msg);
    }

    viewportEl.appendChild(pageRoot);
    updateChrome();
    syncStateToServer();
  }

  // =========================================================================
  // 10. Navigation & Page Lifecycle
  // =========================================================================
  function createPageInstance(route, queryOptions) {
    const jsPath = `${route}.js`;
    if (
      !runtimeState.pageDefs[route] &&
      !runtimeState.componentDefs[route] &&
      (Object.prototype.hasOwnProperty.call(runtimeState.jsSources, jsPath) || fetchFileSync(jsPath) !== null)
    ) {
      requireModule(jsPath, 'app.js');
    }

    let inst;
    if (runtimeState.pageDefs[route]) {
      const rawDef = runtimeState.pageDefs[route];
      inst = Object.assign({}, rawDef);
      inst.route = route;
      inst.options = deepClone(queryOptions || {});
      inst.data = deepClone(rawDef.data || {});
      inst.__childComponents = new Map();
      inst.setData = makeSetData(inst);
      inst.selectComponent = function (selector) {
        const el = viewportEl && viewportEl.querySelector(selector);
        const meta = el && elementMetaMap.get(el);
        return meta && meta.componentInstance ? meta.componentInstance : null;
      };
      inst.selectAllComponents = function (selector) {
        if (!viewportEl) return [];
        const out = [];
        for (const el of viewportEl.querySelectorAll(selector)) {
          const meta = elementMetaMap.get(el);
          if (meta && meta.componentInstance) out.push(meta.componentInstance);
        }
        return out;
      };
      inst.createSelectorQuery = function () {
        return wxApi.createSelectorQuery().in(inst);
      };
    } else if (runtimeState.componentDefs[route]) {
      inst = createComponentInstance(route, runtimeState.componentDefs[route], queryOptions || {}, viewportEl);
      inst.route = route;
      inst.options = deepClone(queryOptions || {});
    } else {
      throw new Error(`Page not registered: ${route}`);
    }

    return inst;
  }

  function callPageLifecycle(page, name, arg) {
    if (!page) return;
    const fn =
      typeof page[name] === 'function'
        ? page[name]
        : page.methods && typeof page.methods[name] === 'function'
          ? page.methods[name]
          : null;
    if (fn) {
      try {
        fn.call(page, arg);
      } catch (err) {
        console.error(`Page ${page.route} ${name} error:`, err);
      }
    }
  }

  function mountPage(page, isNew) {
    runtimeState.activeNavTitle = null;
    runtimeState.activeNavStyle = null;
    if (isNew) {
      if (page.__isComponent && page.__def.lifetimes.attached) {
        try {
          page.__def.lifetimes.attached.call(page);
        } catch (err) {
          console.error(`Page component attached error (${page.route}):`, err);
        }
      }
      callPageLifecycle(page, 'onLoad', page.options || {});
      if (page.__isComponent && page.__def.lifetimes.ready) {
        try {
          page.__def.lifetimes.ready.call(page);
        } catch (err) {
          console.error(`Page component ready error (${page.route}):`, err);
        }
      }
    }
    callPageLifecycle(page, 'onShow');
    performRender();
    if (isNew) {
      callPageLifecycle(page, 'onReady');
    }
  }

  function unmountPage(page, destroy) {
    if (!page) return;
    callPageLifecycle(page, 'onHide');
    if (destroy) {
      callPageLifecycle(page, 'onUnload');
      if (page.__childComponents) {
        for (const comp of page.__childComponents.values()) {
          if (comp.__def && comp.__def.lifetimes.detached) {
            try {
              comp.__def.lifetimes.detached.call(comp);
            } catch (err) {
              console.error('Component detached error:', err);
            }
          }
        }
        page.__childComponents.clear();
      }
    }
  }

  function navigateInternal(mode, urlOrDelta) {
    if (mode === 'navigateBack') {
      const delta = Math.max(1, Number((urlOrDelta && urlOrDelta.delta) || 1));
      if (runtimeState.pageStack.length <= 1) return;
      const popCount = Math.min(delta, runtimeState.pageStack.length - 1);
      for (let i = 0; i < popCount; i++) {
        const popped = runtimeState.pageStack.pop();
        unmountPage(popped, true);
      }
      const top = currentPage();
      if (top) mountPage(top, false);
      return;
    }

    const { path, options } = parseUrlAndQuery(urlOrDelta);
    if (!path) throw new Error('Invalid navigation url');

    if (mode === 'navigateTo') {
      const prev = currentPage();
      if (prev) unmountPage(prev, false);
      const next = createPageInstance(path, options);
      runtimeState.pageStack.push(next);
      mountPage(next, true);
    } else if (mode === 'redirectTo') {
      const prev = runtimeState.pageStack.pop();
      if (prev) unmountPage(prev, true);
      const next = createPageInstance(path, options);
      runtimeState.pageStack.push(next);
      mountPage(next, true);
    } else if (mode === 'reLaunch' || mode === 'switchTab') {
      while (runtimeState.pageStack.length > 0) {
        unmountPage(runtimeState.pageStack.pop(), true);
      }
      const next = createPageInstance(path, mode === 'switchTab' ? {} : options);
      runtimeState.pageStack.push(next);
      mountPage(next, true);
    }
  }

  // =========================================================================
  // 11. UI Overlays (Toast, Loading, Modal, ActionSheet)
  // =========================================================================
  function clearOverlaysByClass(cls) {
    if (!overlayRootEl) return;
    for (const el of overlayRootEl.querySelectorAll(`.${cls}`)) {
      el.remove();
    }
  }

  function showToastOverlay(title, duration = 1500) {
    if (!overlayRootEl) return;
    clearOverlaysByClass('wx-toast');
    if (runtimeState.toastTimer) clearTimeout(runtimeState.toastTimer);
    const box = document.createElement('div');
    box.className = 'wx-toast';
    box.textContent = title || '';
    overlayRootEl.appendChild(box);
    runtimeState.toastTimer = setTimeout(() => {
      box.remove();
    }, duration);
  }

  function showLoadingOverlay(title) {
    if (!overlayRootEl) return;
    clearOverlaysByClass('wx-loading-toast');
    const box = document.createElement('div');
    box.className = 'wx-toast wx-loading-toast';
    box.textContent = `⏳ ${title || 'Loading...'}`;
    overlayRootEl.appendChild(box);
  }

  function showModalOverlay(opts) {
    return new Promise((resolve) => {
      if (!overlayRootEl) {
        resolve({ confirm: true, cancel: false, errMsg: 'showModal:ok' });
        return;
      }
      const backdrop = document.createElement('div');
      backdrop.className = 'wx-modal-backdrop';
      const box = document.createElement('div');
      box.className = 'wx-modal-box';

      if (opts.title) {
        const titleEl = document.createElement('div');
        titleEl.className = 'wx-modal-title';
        titleEl.textContent = String(opts.title);
        box.appendChild(titleEl);
      }
      if (opts.content) {
        const contentEl = document.createElement('div');
        contentEl.className = 'wx-modal-content';
        contentEl.textContent = String(opts.content);
        box.appendChild(contentEl);
      }

      const actions = document.createElement('div');
      actions.className = 'wx-modal-actions';

      if (opts.showCancel !== false) {
        const cancelBtn = document.createElement('button');
        cancelBtn.className = 'wx-modal-btn';
        cancelBtn.textContent = opts.cancelText || 'Cancel';
        cancelBtn.addEventListener('click', () => {
          backdrop.remove();
          resolve({ confirm: false, cancel: true, errMsg: 'showModal:ok' });
        });
        actions.appendChild(cancelBtn);
      }

      const confirmBtn = document.createElement('button');
      confirmBtn.className = 'wx-modal-btn confirm';
      confirmBtn.textContent = opts.confirmText || 'OK';
      confirmBtn.addEventListener('click', () => {
        backdrop.remove();
        resolve({ confirm: true, cancel: false, errMsg: 'showModal:ok' });
      });
      actions.appendChild(confirmBtn);

      box.appendChild(actions);
      backdrop.appendChild(box);
      overlayRootEl.appendChild(backdrop);
    });
  }

  function showActionSheetOverlay(opts) {
    return new Promise((resolve, reject) => {
      if (!overlayRootEl) {
        resolve({ tapIndex: 0, errMsg: 'showActionSheet:ok' });
        return;
      }
      const backdrop = document.createElement('div');
      backdrop.className = 'wx-modal-backdrop';
      const box = document.createElement('div');
      box.className = 'wx-actionsheet-box';

      const list = Array.isArray(opts.itemList) ? opts.itemList : [];
      list.forEach((item, index) => {
        const btn = document.createElement('button');
        btn.className = 'wx-actionsheet-item';
        btn.textContent = String(item);
        btn.addEventListener('click', () => {
          backdrop.remove();
          resolve({ tapIndex: index, errMsg: 'showActionSheet:ok' });
        });
        box.appendChild(btn);
      });

      const cancelBtn = document.createElement('button');
      cancelBtn.className = 'wx-actionsheet-cancel';
      cancelBtn.textContent = 'Cancel';
      cancelBtn.addEventListener('click', () => {
        backdrop.remove();
        reject({ errMsg: 'showActionSheet:fail cancel' });
      });
      box.appendChild(cancelBtn);

      backdrop.appendChild(box);
      overlayRootEl.appendChild(backdrop);
    });
  }

  // =========================================================================
  // 12. wx.* MiniProgram API Layer
  // =========================================================================
  const STORAGE_PREFIX = 'wx_lite:';

  function wrapAsyncApi(opts, fn) {
    const promise = Promise.resolve().then(fn);
    promise.then(
      (res) => {
        if (opts && typeof opts.success === 'function') opts.success(res);
        if (opts && typeof opts.complete === 'function') opts.complete(res);
      },
      (err) => {
        if (opts && typeof opts.fail === 'function') opts.fail(err);
        if (opts && typeof opts.complete === 'function') opts.complete(err);
      }
    );
    return promise;
  }

  function getMockedApiResult(apiName, fallbackVal) {
    const apis = (runtimeState.mocks && runtimeState.mocks.apis) || {};
    if (Object.prototype.hasOwnProperty.call(apis, apiName)) {
      return deepClone(apis[apiName]);
    }
    return fallbackVal;
  }

  const wxApi = {
    env: { USER_DATA_PATH: 'wxfile://usr' },

    request(opts = {}) {
      let aborted = false;
      const promise = (async () => {
        const method = (opts.method || 'GET').toUpperCase();
        const headers = opts.header || opts.headers || {};
        emitLog('network', `${method} ${opts.url}`);
        const resp = await fetch('/__wx_lite/proxy', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            url: opts.url,
            method,
            headers,
            data: opts.data,
            timeout_ms: opts.timeout,
          }),
        });
        if (aborted) throw { errMsg: 'request:fail abort' };
        const json = await resp.json();
        const result = {
          statusCode: json.status || resp.status,
          header: json.headers || {},
          data: json.data !== undefined && json.data !== null ? json.data : json.raw_text,
          cookies: [],
          errMsg: 'request:ok',
        };
        if (typeof opts.success === 'function') opts.success(result);
        if (typeof opts.complete === 'function') opts.complete(result);
        return result;
      })().catch((err) => {
        const failRes = err && err.errMsg ? err : { errMsg: `request:fail ${err.message || err}` };
        if (typeof opts.fail === 'function') opts.fail(failRes);
        if (typeof opts.complete === 'function') opts.complete(failRes);
        throw failRes;
      });

      // Hybrid RequestTask + Promise for both native callback and Taro 3 await usage
      promise.abort = () => {
        aborted = true;
      };
      promise.onHeadersReceived = () => {};
      promise.offHeadersReceived = () => {};
      return promise;
    },

    // Storage
    setStorageSync(key, data) {
      localStorage.setItem(STORAGE_PREFIX + key, JSON.stringify(data));
    },
    getStorageSync(key) {
      const raw = localStorage.getItem(STORAGE_PREFIX + key);
      if (raw === null) return '';
      try {
        return JSON.parse(raw);
      } catch {
        return raw;
      }
    },
    removeStorageSync(key) {
      localStorage.removeItem(STORAGE_PREFIX + key);
    },
    clearStorageSync() {
      const toRemove = [];
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k && k.startsWith(STORAGE_PREFIX)) toRemove.push(k);
      }
      for (const k of toRemove) localStorage.removeItem(k);
    },
    getStorageInfoSync() {
      const keys = [];
      let totalSize = 0;
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k && k.startsWith(STORAGE_PREFIX)) {
          keys.push(k.slice(STORAGE_PREFIX.length));
          totalSize += (localStorage.getItem(k) || '').length;
        }
      }
      return { keys, currentSize: Math.ceil(totalSize / 1024), limitSize: 10240 };
    },
    setStorage(opts = {}) {
      return wrapAsyncApi(opts, () => {
        wxApi.setStorageSync(opts.key, opts.data);
        return { errMsg: 'setStorage:ok' };
      });
    },
    getStorage(opts = {}) {
      return wrapAsyncApi(opts, () => {
        const raw = localStorage.getItem(STORAGE_PREFIX + opts.key);
        if (raw === null) throw { errMsg: 'getStorage:fail data not found' };
        let data;
        try {
          data = JSON.parse(raw);
        } catch {
          data = raw;
        }
        return { data, errMsg: 'getStorage:ok' };
      });
    },
    removeStorage(opts = {}) {
      return wrapAsyncApi(opts, () => {
        wxApi.removeStorageSync(opts.key);
        return { errMsg: 'removeStorage:ok' };
      });
    },
    clearStorage(opts = {}) {
      return wrapAsyncApi(opts, () => {
        wxApi.clearStorageSync();
        return { errMsg: 'clearStorage:ok' };
      });
    },

    // Navigation
    navigateTo(opts = {}) {
      return wrapAsyncApi(opts, () => {
        navigateInternal('navigateTo', resolveRelativeUrl(currentRoute(), opts.url));
        return { errMsg: 'navigateTo:ok' };
      });
    },
    redirectTo(opts = {}) {
      return wrapAsyncApi(opts, () => {
        navigateInternal('redirectTo', resolveRelativeUrl(currentRoute(), opts.url));
        return { errMsg: 'redirectTo:ok' };
      });
    },
    reLaunch(opts = {}) {
      return wrapAsyncApi(opts, () => {
        navigateInternal('reLaunch', resolveRelativeUrl(currentRoute(), opts.url));
        return { errMsg: 'reLaunch:ok' };
      });
    },
    switchTab(opts = {}) {
      return wrapAsyncApi(opts, () => {
        navigateInternal('switchTab', resolveRelativeUrl(currentRoute(), opts.url));
        return { errMsg: 'switchTab:ok' };
      });
    },
    navigateBack(opts = {}) {
      return wrapAsyncApi(opts, () => {
        navigateInternal('navigateBack', opts);
        return { errMsg: 'navigateBack:ok' };
      });
    },
    setNavigationBarTitle(opts = {}) {
      return wrapAsyncApi(opts, () => {
        runtimeState.activeNavTitle = opts.title || '';
        updateChrome();
        return { errMsg: 'setNavigationBarTitle:ok' };
      });
    },
    setNavigationBarColor(opts = {}) {
      return wrapAsyncApi(opts, () => {
        runtimeState.activeNavStyle = {
          frontColor: opts.frontColor || '#000000',
          backgroundColor: opts.backgroundColor || '#ffffff',
        };
        updateChrome();
        return { errMsg: 'setNavigationBarColor:ok' };
      });
    },

    // UI Feedback
    showToast(opts = {}) {
      return wrapAsyncApi(opts, () => {
        showToastOverlay(opts.title || '', opts.duration || 1500);
        return { errMsg: 'showToast:ok' };
      });
    },
    hideToast(opts = {}) {
      return wrapAsyncApi(opts, () => {
        clearOverlaysByClass('wx-toast');
        return { errMsg: 'hideToast:ok' };
      });
    },
    showLoading(opts = {}) {
      return wrapAsyncApi(opts, () => {
        showLoadingOverlay(opts.title || 'Loading...');
        return { errMsg: 'showLoading:ok' };
      });
    },
    hideLoading(opts = {}) {
      return wrapAsyncApi(opts, () => {
        clearOverlaysByClass('wx-loading-toast');
        return { errMsg: 'hideLoading:ok' };
      });
    },
    showModal(opts = {}) {
      return wrapAsyncApi(opts, () => showModalOverlay(opts));
    },
    showActionSheet(opts = {}) {
      return wrapAsyncApi(opts, () => showActionSheetOverlay(opts));
    },

    // System / Window / Query
    getWindowInfo() {
      const rect = viewportEl ? viewportEl.getBoundingClientRect() : { width: 375, height: 680 };
      const winW = Math.round(rect.width || 375);
      const winH = Math.round(rect.height || 680);
      return {
        pixelRatio: window.devicePixelRatio || 2,
        screenWidth: winW,
        screenHeight: winH + 120,
        windowWidth: winW,
        windowHeight: winH,
        statusBarHeight: 28,
        safeArea: { left: 0, right: winW, top: 28, bottom: winH, width: winW, height: winH - 28 },
      };
    },
    getAppBaseInfo() {
      return {
        SDKVersion: '3.4.0',
        enableDebug: true,
        language: navigator.language || 'zh_CN',
        version: '8.0.48',
        theme: 'light',
      };
    },
    getDeviceInfo() {
      return {
        brand: 'wx-lite',
        model: 'Simulator',
        system: 'iOS 17.0',
        platform: 'devtools',
        abi: 'arm64',
      };
    },
    getSystemInfoSync() {
      return Object.assign(
        {},
        wxApi.getWindowInfo(),
        wxApi.getAppBaseInfo(),
        wxApi.getDeviceInfo()
      );
    },
    getSystemInfo(opts = {}) {
      return wrapAsyncApi(opts, () => wxApi.getSystemInfoSync());
    },
    getMenuButtonBoundingClientRect() {
      const win = wxApi.getWindowInfo();
      return { width: 87, height: 32, top: 34, right: win.windowWidth - 10, bottom: 66, left: win.windowWidth - 97 };
    },
    getAccountInfoSync() {
      return { miniProgram: { appId: 'wx-lite-simulator', envVersion: 'develop', version: '1.0.0' } };
    },
    canIUse() {
      return true;
    },
    nextTick(fn) {
      Promise.resolve().then(() => {
        if (typeof fn === 'function') fn();
      });
    },
    createSelectorQuery() {
      let scopeRoot = viewportEl;
      const tasks = [];
      const q = {
        in(comp) {
          if (comp && comp.__domEl) scopeRoot = comp.__domEl;
          return q;
        },
        select(sel) {
          const entry = { sel, all: false, fields: { rect: true, size: true }, cb: null };
          tasks.push(entry);
          return nodeRef(entry);
        },
        selectAll(sel) {
          const entry = { sel, all: true, fields: { rect: true, size: true }, cb: null };
          tasks.push(entry);
          return nodeRef(entry);
        },
        selectViewport() {
          const entry = { viewport: true, all: false, fields: { size: true, scrollOffset: true }, cb: null };
          tasks.push(entry);
          return nodeRef(entry);
        },
        exec(finalCb) {
          const run = () => {
            const results = tasks.map((t) => {
              const res = evaluateQueryTask(t, scopeRoot || viewportEl);
              if (typeof t.cb === 'function') t.cb(res);
              return res;
            });
            if (typeof finalCb === 'function') finalCb(results);
          };
          queueMicrotask(run);
        },
      };
      function nodeRef(entry) {
        return {
          boundingClientRect(cb) {
            entry.fields = { rect: true, size: true };
            entry.cb = cb;
            return q;
          },
          scrollOffset(cb) {
            entry.fields = { scrollOffset: true };
            entry.cb = cb;
            return q;
          },
          fields(fields, cb) {
            entry.fields = fields || {};
            entry.cb = cb;
            return q;
          },
          exec(cb) {
            return q.exec(cb);
          },
        };
      }
      function evaluateQueryTask(task, root) {
        if (task.viewport) {
          const r = viewportEl.getBoundingClientRect();
          return {
            width: r.width,
            height: r.height,
            scrollLeft: viewportEl.scrollLeft,
            scrollTop: viewportEl.scrollTop,
          };
        }
        const readEl = (el) => {
          if (!el) return null;
          const r = el.getBoundingClientRect();
          const meta = elementMetaMap.get(el);
          const out = { id: el.id || '', dataset: meta ? deepClone(meta.dataset) : {} };
          if (task.fields.rect || task.fields.size) {
            out.left = r.left;
            out.right = r.right;
            out.top = r.top;
            out.bottom = r.bottom;
            out.width = r.width;
            out.height = r.height;
          }
          if (task.fields.scrollOffset) {
            out.scrollLeft = el.scrollLeft;
            out.scrollTop = el.scrollTop;
          }
          return out;
        };
        if (task.all) {
          return Array.from(root.querySelectorAll(task.sel)).map(readEl);
        }
        return readEl(root.querySelector(task.sel));
      }
      return q;
    },

    // Mocked WeChat platform APIs
    login(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('login', { code: 'wx_lite_mock_code', errMsg: 'login:ok' })
      );
    },
    checkSession(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('checkSession', { errMsg: 'checkSession:ok' })
      );
    },
    getUserProfile(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('getUserProfile', {
          userInfo: { nickName: 'wx-lite User', avatarUrl: '', gender: 0, country: '', province: '', city: '' },
          errMsg: 'getUserProfile:ok',
        })
      );
    },
    getUserInfo(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('getUserInfo', {
          userInfo: { nickName: 'wx-lite User', avatarUrl: '', gender: 0 },
          errMsg: 'getUserInfo:ok',
        })
      );
    },
    requestPayment(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('requestPayment', { errMsg: 'requestPayment:ok' })
      );
    },
    getSetting(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('getSetting', {
          authSetting: { 'scope.userInfo': true },
          errMsg: 'getSetting:ok',
        })
      );
    },
    authorize(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('authorize', { errMsg: 'authorize:ok' })
      );
    },
    setClipboardData(opts = {}) {
      return wrapAsyncApi(opts, () => {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(String(opts.data || '')).catch(() => {});
        }
        return { errMsg: 'setClipboardData:ok' };
      });
    },
    getClipboardData(opts = {}) {
      return wrapAsyncApi(opts, () =>
        getMockedApiResult('getClipboardData', { data: '', errMsg: 'getClipboardData:ok' })
      );
    },
  };

  // =========================================================================
  // 13. AI Control Command Handlers & DOM Serializer
  // =========================================================================
  function serializeDomNode(el) {
    if (!el) return null;
    if (el.nodeType === Node.TEXT_NODE) {
      const txt = el.textContent.trim();
      return txt ? txt : null;
    }
    if (el.nodeType !== Node.ELEMENT_NODE) return null;

    const meta = elementMetaMap.get(el);
    const tag = (meta && meta.tag) || el.dataset.wxTag || el.tagName.toLowerCase();
    const children = [];
    const directTexts = [];

    for (const child of el.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        const t = child.textContent.trim();
        if (t) directTexts.push(t);
      } else if (child.nodeType === Node.ELEMENT_NODE) {
        const serialized = serializeDomNode(child);
        if (serialized) children.push(serialized);
      }
    }

    const attrs = {};
    for (const attrName of ['src', 'type', 'value', 'placeholder', 'data-url', 'data-open-type']) {
      if (el.hasAttribute(attrName)) attrs[attrName] = el.getAttribute(attrName);
    }
    if (el.disabled) attrs.disabled = true;

    const node = { tag };
    if (el.id) node.id = el.id;
    if (el.className) node.className = el.className;
    if (meta && meta.dataset && Object.keys(meta.dataset).length > 0) {
      node.dataset = safeSerialize(meta.dataset);
    }
    if (directTexts.length > 0) node.text = directTexts.join(' ');
    if (Object.keys(attrs).length > 0) node.attrs = attrs;
    if (children.length > 0) node.children = children;
    return node;
  }

  async function handleAiCommand(msg) {
    const id = msg.id;
    const action = msg.action;
    const payload = msg.payload || {};

    try {
      let result;
      if (action === 'get_state') {
        const active = currentPage();
        result = {
          route: currentRoute(),
          page_stack: serializePageStack(),
          data: active ? safeSerialize(active.data) : {},
        };
      } else if (action === 'navigate') {
        const method = payload.method || 'navigateTo';
        if (method === 'navigateBack') {
          await wxApi.navigateBack({ delta: payload.delta || 1 });
        } else {
          const navFn = wxApi[method];
          if (typeof navFn !== 'function') {
            throw new Error(`Unsupported navigation method: ${method}`);
          }
          await navFn({ url: payload.url });
        }
        await flushRender();
        const active = currentPage();
        result = {
          route: currentRoute(),
          page_stack: serializePageStack(),
          data: active ? safeSerialize(active.data) : {},
        };
      } else if (action === 'set_data') {
        const active = currentPage();
        if (!active) throw new Error('No active page');
        active.setData(payload);
        await flushRender();
        result = {
          route: currentRoute(),
          page_stack: serializePageStack(),
          data: safeSerialize(active.data),
        };
      } else if (action === 'tap') {
        const selector = payload.selector;
        if (!selector) throw new Error('Missing selector');
        const target = viewportEl ? viewportEl.querySelector(selector) : null;
        if (!target) throw new Error(`Element not found: ${selector}`);
        const rect = target.getBoundingClientRect();
        const handled = dispatchWeChatEvent(target, 'tap', {
          x: Math.round(rect.left + rect.width / 2),
          y: Math.round(rect.top + rect.height / 2),
        });
        if (!handled && (target.dataset.wxTag === 'navigator' || target.tagName === 'BUTTON' || target.tagName === 'INPUT')) {
          target.click();
        }
        await flushRender();
        const active = currentPage();
        result = {
          tapped: true,
          route: currentRoute(),
          data: active ? safeSerialize(active.data) : {},
        };
      } else if (action === 'get_dom') {
        const root = payload.selector && viewportEl
          ? viewportEl.querySelector(payload.selector)
          : viewportEl;
        if (!root) throw new Error(`Selector not found: ${payload.selector}`);
        result = serializeDomNode(root);
      } else {
        throw new Error(`Unknown command action: ${action}`);
      }

      sendWs({ type: 'cmd_result', id, ok: true, data: result, error: null });
    } catch (err) {
      sendWs({
        type: 'cmd_result',
        id,
        ok: false,
        data: null,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  }

  // =========================================================================
  // 14. Inspector UI & Toolbar Bindings
  // =========================================================================
  function updateInspector() {
    if (appdataJsonEl) {
      const page = currentPage();
      const view = {
        route: currentRoute(),
        options: page ? page.options : {},
        data: page ? safeSerialize(page.data) : {},
        globalData: runtimeState.appInstance ? safeSerialize(runtimeState.appInstance.globalData) : {},
      };
      appdataJsonEl.textContent = JSON.stringify(view, null, 2);
    }
    if (stackListEl) {
      stackListEl.innerHTML = '';
      runtimeState.pageStack.forEach((p, idx) => {
        const card = document.createElement('div');
        card.className = `stack-card ${idx === runtimeState.pageStack.length - 1 ? 'current' : ''}`;
        const r = document.createElement('div');
        r.className = 'stack-route';
        r.textContent = `[${idx}] /${p.route}`;
        const m = document.createElement('div');
        m.className = 'stack-meta';
        m.textContent = `options: ${JSON.stringify(p.options || {})}`;
        card.appendChild(r);
        card.appendChild(m);
        stackListEl.appendChild(card);
      });
    }
  }

  function updateRpxVariable() {
    if (!phoneFrameEl) return;
    const width = phoneFrameEl.clientWidth || 375;
    document.documentElement.style.setProperty('--wx-rpx', `${width / 750}px`);
  }

  function initShellControls() {
    if (devicePresetEl && phoneFrameEl) {
      devicePresetEl.addEventListener('change', () => {
        phoneFrameEl.className = `preset-${devicePresetEl.value}`;
        setTimeout(updateRpxVariable, 220);
      });
    }
    window.addEventListener('resize', updateRpxVariable);
    updateRpxVariable();

    if (navBackEl) {
      navBackEl.addEventListener('click', () => {
        wxApi.navigateBack({ delta: 1 });
      });
    }

    if (btnReloadEl) {
      btnReloadEl.addEventListener('click', () => {
        bootMiniProgram(true);
      });
    }

    if (btnToggleInspectorEl && inspectorEl) {
      btnToggleInspectorEl.addEventListener('click', () => {
        const collapsed = inspectorEl.classList.toggle('collapsed');
        btnToggleInspectorEl.classList.toggle('active', !collapsed);
        setTimeout(updateRpxVariable, 50);
      });
    }

    document.querySelectorAll('.insp-tab').forEach((tabBtn) => {
      tabBtn.addEventListener('click', () => {
        const target = tabBtn.dataset.tab;
        document.querySelectorAll('.insp-tab').forEach((b) => b.classList.toggle('active', b === tabBtn));
        document.querySelectorAll('.insp-panel').forEach((p) => {
          p.classList.toggle('active', p.id === `panel-${target}`);
        });
      });
    });

    const btnRefreshAppData = document.getElementById('btn-refresh-appdata');
    if (btnRefreshAppData) btnRefreshAppData.addEventListener('click', updateInspector);

    const btnClearLogs = document.getElementById('btn-clear-logs');
    if (btnClearLogs && consoleListEl) {
      btnClearLogs.addEventListener('click', () => {
        runtimeState.logs = [];
        consoleListEl.innerHTML = '';
      });
    }

    const btnSaveMocks = document.getElementById('btn-save-mocks');
    if (btnSaveMocks && mocksEditorEl) {
      btnSaveMocks.addEventListener('click', async () => {
        try {
          const parsed = JSON.parse(mocksEditorEl.value || '{}');
          const res = await fetch('/__wx_lite/api/mocks', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(parsed),
          });
          if (!res.ok) throw new Error(`HTTP ${res.status}`);
          runtimeState.mocks = await res.json();
          if (mocksStatusEl) mocksStatusEl.textContent = 'Mocks updated';
        } catch (err) {
          if (mocksStatusEl) mocksStatusEl.textContent = `Error: ${err.message}`;
        }
      });
    }
  }

  // =========================================================================
  // 15. Boot & Hot Reload + WebSocket Connection
  // =========================================================================
  async function loadMocks() {
    try {
      const res = await fetch('/__wx_lite/api/mocks', { cache: 'no-store' });
      if (res.ok) {
        runtimeState.mocks = await res.json();
        if (mocksEditorEl) {
          mocksEditorEl.value = JSON.stringify(runtimeState.mocks, null, 2);
        }
      }
    } catch (err) {
      origConsole.warn('Failed to fetch mocks', err);
    }
  }

  async function loadBundleAndSources() {
    const bundleRes = await fetch('/__wx_lite/bundle.json', { cache: 'no-store' });
    if (!bundleRes.ok) throw new Error(`Failed to load bundle.json (${bundleRes.status})`);
    const bundle = await bundleRes.json();
    runtimeState.bundle = bundle;

    const jsFiles = (bundle.project && bundle.project.js_files) || [];
    const newSources = Object.create(null);
    await Promise.all(
      jsFiles.map(async (f) => {
        const norm = normalizePath(f);
        const res = await fetch(`/__wx_lite/file/${norm}`, { cache: 'no-store' });
        if (res.ok) {
          newSources[norm] = await res.text();
        }
      })
    );
    runtimeState.jsSources = newSources;
    runtimeState.moduleCache = Object.create(null);
    runtimeState.wxsCache = Object.create(null);
    runtimeState.pageDefs = Object.create(null);
    runtimeState.componentDefs = Object.create(null);
    runtimeState.injectedCssIds.clear();
  }

  async function bootMiniProgram(preserveRoute = false) {
    const prevRoute = preserveRoute ? currentRoute() : '';
    const prevOptions = preserveRoute && currentPage() ? deepClone(currentPage().options || {}) : {};

    // Unmount existing pages cleanly on reload
    while (runtimeState.pageStack.length > 0) {
      unmountPage(runtimeState.pageStack.pop(), true);
    }

    await Promise.all([loadBundleAndSources(), loadMocks()]);

    const bundle = runtimeState.bundle;
    injectStyle('wx-app-css', bundle.app_css || '');

    for (const diag of bundle.diagnostics || []) {
      if (diag.level === 'error') {
        emitLog('error', `[compiler] ${diag.file}:${diag.line}:${diag.column} ${diag.message}`);
      } else {
        emitLog('warn', `[compiler] ${diag.file}:${diag.line}:${diag.column} ${diag.message}`);
      }
    }

    // Load app.js
    if (Object.prototype.hasOwnProperty.call(runtimeState.jsSources, 'app.js')) {
      requireModule('app.js', '');
    }

    const entryRoute =
      prevRoute ||
      (bundle.project && bundle.project.entry_page_path) ||
      (bundle.project && bundle.project.pages && bundle.project.pages[0] && bundle.project.pages[0].route) ||
      'pages/index/index';

    if (runtimeState.appInstance) {
      const launchOpts = { path: entryRoute, query: prevOptions, scene: 1001 };
      if (typeof runtimeState.appInstance.onLaunch === 'function') {
        try {
          runtimeState.appInstance.onLaunch(launchOpts);
        } catch (err) {
          console.error('App onLaunch error:', err);
        }
      }
      if (typeof runtimeState.appInstance.onShow === 'function') {
        try {
          runtimeState.appInstance.onShow(launchOpts);
        } catch (err) {
          console.error('App onShow error:', err);
        }
      }
    }

    const page = createPageInstance(entryRoute, prevOptions);
    runtimeState.pageStack.push(page);
    mountPage(page, true);
    runtimeState.booted = true;
    sendWs({ type: 'hello', route: currentRoute() });
  }

  function connectWebSocket() {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/__wx_lite/ws`);
    runtimeState.ws = ws;

    ws.addEventListener('open', () => {
      runtimeState.wsConnected = true;
      if (tbWsStatusEl) {
        tbWsStatusEl.textContent = 'Connected';
        tbWsStatusEl.className = 'tb-status online';
      }
      sendWs({ type: 'hello', route: currentRoute() });
      const pending = runtimeState.pendingWsLogs.splice(0);
      for (const logMsg of pending) {
        sendWs(logMsg);
      }
      if (runtimeState.booted) {
        syncStateToServer();
      }
    });

    ws.addEventListener('message', async (ev) => {
      let msg;
      try {
        msg = JSON.parse(ev.data);
      } catch {
        return;
      }
      if (!msg || !msg.type) return;

      if (msg.type === 'reload') {
        emitLog('log', '[hot-reload] Recompiling bundle...');
        try {
          await bootMiniProgram(true);
        } catch (err) {
          console.error('Hot reload failed:', err);
        }
      } else if (msg.type === 'mock_updated') {
        if (msg.mocks) {
          runtimeState.mocks = msg.mocks;
          if (mocksEditorEl) {
            mocksEditorEl.value = JSON.stringify(runtimeState.mocks, null, 2);
          }
        } else {
          await loadMocks();
        }
      } else if (msg.type === 'cmd') {
        await handleAiCommand(msg);
      }
    });

    ws.addEventListener('close', () => {
      runtimeState.wsConnected = false;
      if (tbWsStatusEl) {
        tbWsStatusEl.textContent = 'Reconnecting';
        tbWsStatusEl.className = 'tb-status offline';
      }
      setTimeout(connectWebSocket, 1200);
    });

    ws.addEventListener('error', () => {
      // handled by close
    });
  }

  // Expose globals for debugging in DevTools
  window.wx = wxApi;
  window.getApp = getAppFn;
  window.getCurrentPages = getCurrentPagesFn;
  window.getRegExp = getRegExpFn;
  window.getDate = getDateFn;

  initShellControls();
  connectWebSocket();
  bootMiniProgram(false).catch((err) => {
    origConsole.error('Boot failed:', err);
    if (viewportEl) {
      viewportEl.innerHTML = `<div style="padding:16px;color:#ef4444;font-family:monospace;">Boot Error: ${err.message}</div>`;
    }
  });
})();
