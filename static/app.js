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
};

let session = 0;
let polling = false;
let lastStatus = null;

function setBusy(isBusy) {
  els.startButton.disabled = isBusy;
  els.resetButton.disabled = !isBusy;
}

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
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
  const time = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  item.innerHTML = `<span>${time}</span><p>${message}</p>`;
  els.eventLog.prepend(item);
}

async function requestJson(url, options = {}) {
  const response = await fetch(url, {
    cache: "no-store",
    ...options,
    headers: {
      "Content-Type": "application/json",
      ...(options.headers || {}),
    },
  });
  const data = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(data?.detail || `请求失败：${response.status}`);
  }
  return data;
}

function resetCanvas() {
  els.qrImage.removeAttribute("src");
  els.qrImage.classList.remove("ready");
  els.qrPlaceholder.hidden = false;
}

function resetFlow() {
  session += 1;
  polling = false;
  lastStatus = null;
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

async function drawQr(dataUrl) {
  if (!dataUrl) {
    throw new Error("二维码图片生成失败");
  }
  els.qrImage.src = dataUrl;
  await new Promise((resolve, reject) => {
    els.qrImage.onload = resolve;
    els.qrImage.onerror = () => reject(new Error("二维码图片加载失败"));
  });
  els.qrImage.classList.add("ready");
  els.qrPlaceholder.hidden = true;
}

async function startFlow() {
  const current = ++session;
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
      body: JSON.stringify({ app: els.appType.value }),
    });
    const payload = token?.data;
    if (!payload?.qrcode || !payload?.uid || !payload?.time || !payload?.sign) {
      throw new Error("115 返回的二维码数据不完整");
    }
    if (current !== session) return;
    await drawQr(payload.qrcode_png);
    setStatus("请使用 115 App 扫码", "active");
    log("二维码已生成");
    await pollStatus(current, payload);
  } catch (error) {
    if (current !== session) return;
    polling = false;
    setStatus(error.message || "生成失败", "error");
    log(error.message || "生成失败");
    setBusy(false);
  }
}

function getStatus(response) {
  const value = response?.data?.status ?? response?.status ?? response?.data?.state ?? response?.state;
  const numeric = Number(value);
  return Number.isNaN(numeric) ? value : numeric;
}

function getCookiePayload(result) {
  return result?.data?.cookie || result?.data?.cookie_header || result?.cookie || result?.cookie_header;
}

async function pollStatus(current, payload) {
  let failures = 0;
  while (polling && current === session) {
    try {
      const params = new URLSearchParams({ uid: payload.uid, time: payload.time, sign: payload.sign });
      const response = await requestJson(`${API.status}?${params.toString()}`);
      failures = 0;
      const status = getStatus(response);
      if (status !== lastStatus) {
        lastStatus = status;
        const message = statusText[status] || `未知状态：${status}`;
        setStatus(message, status === 1 ? "active" : "neutral");
        if (!response?.data?.transient) {
          log(message);
        }
      }

      if (status === 2) {
        await fetchCookie(current, payload.uid);
        return;
      }
      if (status === -1 || status === -2) {
        polling = false;
        setBusy(false);
        return;
      }
    } catch (error) {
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
    await delay(1800);
  }
}

async function fetchCookie(current, uid) {
  try {
    const result = await requestJson(API.result, {
      method: "POST",
      body: JSON.stringify({ uid, app: els.appType.value }),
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
    await navigator.clipboard.writeText(value);
    showToast("已复制到剪贴板");
    log("已复制 Cookie");
  } catch {
    els.cookieOutput.select();
    document.execCommand("copy");
    showToast("已尝试复制");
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

resetFlow();
