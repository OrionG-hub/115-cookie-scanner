const API = {
  token: "/api/qrcode/token",
  status: "/api/qrcode/status",
  result: "/api/qrcode/result",
};

const statusText = {
  0: "等待扫码",
  1: "已扫描，请在 115 App 中确认",
  2: "登录成功，正在获取 Cookie",
  "-1": "二维码已过期，请重新生成",
  "-2": "已取消，请重新生成",
};

const els = {
  appType: document.getElementById("appType"),
  startButton: document.getElementById("startButton"),
  resetButton: document.getElementById("resetButton"),
  copyButton: document.getElementById("copyButton"),
  clearButton: document.getElementById("clearButton"),
  clearLogButton: document.getElementById("clearLogButton"),
  qrImage: document.getElementById("qrImage"),
  qrPlaceholder: document.getElementById("qrPlaceholder"),
  statusText: document.getElementById("statusText"),
  cookieOutput: document.getElementById("cookieOutput"),
  eventLog: document.getElementById("eventLog"),
  toast: document.getElementById("toast"),
  themeToggle: document.getElementById("themeToggle"),
};

const themeQuery = window.matchMedia("(prefers-color-scheme: dark)");

function getSystemTheme() {
  return themeQuery.matches ? "dark" : "light";
}

function getActiveTheme() {
  return document.documentElement.dataset.theme || getSystemTheme();
}

function renderThemeButton() {
  if (!els.themeToggle) return;
  const isDark = getActiveTheme() === "dark";
  const label = isDark ? "浅色" : "深色";
  const action = isDark ? "切换为浅色模式" : "切换为深色模式";
  const icon = isDark
    ? '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>'
    : '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79Z"/></svg>';
  els.themeToggle.innerHTML = `${icon}<span>${label}</span>`;
  els.themeToggle.setAttribute("aria-label", action);
  els.themeToggle.setAttribute("title", action);
}

function toggleTheme() {
  const next = getActiveTheme() === "dark" ? "light" : "dark";
  if (next === getSystemTheme()) {
    delete document.documentElement.dataset.theme;
    try {
      localStorage.removeItem("theme");
    } catch {}
  } else {
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem("theme", next);
    } catch {}
  }
  renderThemeButton();
}

let session = 0;
let polling = false;
let lastStatus = null;
let abortController = null;

function setBusy(isBusy) {
  els.startButton.disabled = isBusy;
  els.resetButton.disabled = !isBusy;
}

function delay(ms, signal) {
  return new Promise((resolve) => {
    if (signal?.aborted) {
      resolve();
      return;
    }
    const timer = window.setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      window.clearTimeout(timer);
      resolve();
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function setStatus(message, tone = "neutral") {
  els.statusText.textContent = message;
  els.statusText.dataset.tone = tone;
}

function showToast(message) {
  els.toast.textContent = message;
  els.toast.classList.add("show");
  window.clearTimeout(showToast.timer);
  showToast.timer = window.setTimeout(() => els.toast.classList.remove("show"), 2200);
}

function log(message) {
  const item = document.createElement("li");
  const timeEl = document.createElement("span");
  timeEl.textContent = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  const textEl = document.createElement("p");
  textEl.textContent = String(message);
  item.append(timeEl, textEl);
  els.eventLog.prepend(item);
}

async function requestJson(url, options = {}) {
  const headers = {
    ...(options.headers || {}),
  };
  if (options.body && !headers["Content-Type"]) {
    headers["Content-Type"] = "application/json";
  }
  const response = await fetch(url, {
    cache: "no-store",
    ...options,
    headers,
  });
  const data = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(data?.detail || `请求失败：${response.status}`);
  }
  return data;
}

function resetCanvas() {
  els.qrImage.onload = null;
  els.qrImage.onerror = null;
  els.qrImage.removeAttribute("src");
  els.qrImage.classList.remove("ready");
  els.qrPlaceholder.hidden = false;
}

function abortActiveRequests() {
  if (abortController) {
    abortController.abort();
    abortController = null;
  }
}

function resetFlow() {
  session += 1;
  polling = false;
  lastStatus = null;
  abortActiveRequests();
  resetCanvas();
  setStatus("等待生成二维码");
  setBusy(false);
  els.copyButton.disabled = !els.cookieOutput.value;
}

function formatCookie(cookie) {
  if (typeof cookie === "string") return cookie;
  return Object.entries(cookie)
    .map(([key, value]) => `${key}=${value}`)
    .join("; ");
}

async function drawQr(dataUrl, signal) {
  if (!dataUrl) {
    throw new Error("二维码图片生成失败");
  }
  if (signal?.aborted) return;
  await new Promise((resolve, reject) => {
    const cleanup = () => {
      els.qrImage.onload = null;
      els.qrImage.onerror = null;
      signal?.removeEventListener("abort", onAbort);
    };
    const onAbort = () => {
      cleanup();
      resolve();
    };
    els.qrImage.onload = () => {
      cleanup();
      resolve();
    };
    els.qrImage.onerror = () => {
      cleanup();
      reject(new Error("二维码图片加载失败"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    els.qrImage.src = dataUrl;
  });
}

async function startFlow() {
  abortActiveRequests();
  const current = ++session;
  const controller = new AbortController();
  abortController = controller;
  const { signal } = controller;
  const app = els.appType.value;

  polling = true;
  lastStatus = null;
  setBusy(true);
  els.copyButton.disabled = true;
  els.cookieOutput.value = "";
  resetCanvas();
  setStatus("正在向 115 请求二维码");
  log("创建新的扫码会话");

  try {
    const token = await requestJson(API.token, {
      method: "POST",
      body: JSON.stringify({ app }),
      signal,
    });
    if (current !== session) return;

    const payload = token?.data;
    if (!payload?.qrcode || !payload?.uid || !payload?.time || !payload?.sign) {
      throw new Error("115 返回的二维码数据不完整");
    }

    await drawQr(payload.qrcode_png, signal);
    if (current !== session) return;

    els.qrImage.classList.add("ready");
    els.qrPlaceholder.hidden = true;
    setStatus("请使用 115 App 扫码", "active");
    log("二维码已生成");
    await pollStatus(current, payload, app, signal);
  } catch (error) {
    if (current !== session || error?.name === "AbortError") return;
    polling = false;
    setStatus(error.message || "生成失败", "error");
    log(error.message || "生成失败");
    setBusy(false);
  }
}

function getStatus(response) {
  if (response?.state === 0) {
    if (Number(response?.code) === 40199002) {
      return -1;
    }
    return { error: response?.message || response?.error || "状态查询异常" };
  }

  const raw = response?.data?.status ?? response?.status;
  if (raw === undefined || raw === null || raw === "") {
    if (response?.state === 1) {
      return 0;
    }
    return undefined;
  }

  const numeric = Number(raw);
  return Number.isNaN(numeric) ? raw : numeric;
}

function getCookiePayload(result) {
  return result?.data?.cookie || result?.data?.cookie_header || result?.cookie || result?.cookie_header;
}

async function pollStatus(current, payload, app, signal) {
  let failures = 0;
  while (polling && current === session && !signal.aborted) {
    try {
      const params = new URLSearchParams({
        uid: String(payload.uid),
        time: String(payload.time),
        sign: String(payload.sign),
      });
      const response = await requestJson(`${API.status}?${params.toString()}`, { signal });
      if (current !== session) return;

      const status = getStatus(response);
      if (status && typeof status === "object" && "error" in status) {
        throw new Error(status.error);
      }

      const hadFailures = failures > 0;
      failures = 0;
      if (status !== undefined && (status !== lastStatus || hadFailures)) {
        const changed = status !== lastStatus;
        lastStatus = status;
        const message = statusText[status] || `未知状态：${status}`;
        const tone = status === 1 ? "active" : (status === -1 || status === -2) ? "error" : "neutral";
        setStatus(message, tone);
        if (changed && !response?.data?.transient) {
          log(message);
        }
      }

      if (status === 2) {
        await fetchCookie(current, payload.uid, app, signal);
        return;
      }
      if (status === -1 || status === -2) {
        resetCanvas();
        polling = false;
        setBusy(false);
        return;
      }
    } catch (error) {
      if (current !== session || error?.name === "AbortError") return;
      failures += 1;
      if (failures === 1) {
        setStatus("状态查询暂时不稳定，正在重试", "neutral");
      }
      if (failures >= 5) {
        const message = error.message || "状态查询失败";
        polling = false;
        setStatus("状态查询失败，请重新生成二维码", "error");
        log(`${message}，请重新生成二维码`);
        setBusy(false);
        return;
      }
    }

    await delay(500, signal);
    if (current !== session) return;
  }
}

async function fetchCookie(current, uid, app, signal) {
  try {
    const result = await requestJson(API.result, {
      method: "POST",
      body: JSON.stringify({ uid: String(uid), app }),
      signal,
    });
    if (current !== session) return;

    const cookie = getCookiePayload(result);
    if (!cookie) {
      throw new Error("115 未返回 Cookie");
    }
    els.cookieOutput.value = formatCookie(cookie);
    els.copyButton.disabled = false;
    polling = false;
    setBusy(false);
    setStatus("Cookie 获取成功", "success");
    log("Cookie 已生成，请妥善保管");
    showToast("Cookie 获取成功");
  } catch (error) {
    if (current !== session || error?.name === "AbortError") return;
    setStatus(error.message || "Cookie 获取失败", "error");
    log(error.message || "Cookie 获取失败");
    polling = false;
    setBusy(false);
  }
}

async function copyCookie() {
  const value = els.cookieOutput.value.trim();
  if (!value) return;
  try {
    if (!navigator.clipboard?.writeText) {
      throw new Error("clipboard api unavailable");
    }
    await navigator.clipboard.writeText(value);
    showToast("已复制到剪贴板");
    log("已复制 Cookie");
  } catch {
    els.cookieOutput.focus();
    els.cookieOutput.select();
    els.cookieOutput.setSelectionRange(0, value.length);
    const copied = document.execCommand("copy");
    if (copied) {
      showToast("已复制到剪贴板");
      log("已复制 Cookie");
    } else {
      showToast("复制失败，请手动全选复制");
    }
  }
}

els.startButton.addEventListener("click", startFlow);
els.resetButton.addEventListener("click", () => {
  resetFlow();
  log("会话已重置");
});
els.copyButton.addEventListener("click", copyCookie);
els.clearButton.addEventListener("click", () => {
  els.cookieOutput.value = "";
  els.copyButton.disabled = true;
});
els.clearLogButton.addEventListener("click", () => {
  els.eventLog.innerHTML = "";
});

els.appType.addEventListener("change", () => {
  resetFlow();
  log(`已切换客户端：${els.appType.options[els.appType.selectedIndex].text}`);
});

if (els.themeToggle) {
  els.themeToggle.addEventListener("click", toggleTheme);
}

themeQuery.addEventListener("change", () => {
  if (document.documentElement.dataset.theme === getSystemTheme()) {
    delete document.documentElement.dataset.theme;
    try {
      localStorage.removeItem("theme");
    } catch {}
  }
  renderThemeButton();
});

renderThemeButton();
resetFlow();
