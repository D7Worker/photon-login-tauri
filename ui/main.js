const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const statusBadge = $("statusBadge");
const customUrlRow = $("customUrlRow");
const customUrlInput = $("customUrlInput");
const btnOpenLogin = $("btnOpenLogin");
const btnCloseLogin = $("btnCloseLogin");
const btnRefreshDevices = $("btnRefreshDevices");
const btnSyncDevice = $("btnSyncDevice");
const btnClearSession = $("btnClearSession");
const btnClearLogs = $("btnClearLogs");
const deviceSelect = $("deviceSelect");
const chkAutoSync = $("chkAutoSync");
const chkLaunchApp = $("chkLaunchApp");
const sessionBox = $("sessionBox");
const sessStatus = $("sessStatus");
const sessSource = $("sessSource");
const sessDigest = $("sessDigest");
const logList = $("logList");

let hasSession = false;

function timeStr() {
  return new Date().toLocaleTimeString("zh-CN", { hour12: false });
}

function addLog(msg, cls = "") {
  const row = document.createElement("div");
  row.className = `log-line ${cls}`.trim();
  const ts = document.createElement("span");
  ts.className = "log-time";
  ts.textContent = `[${timeStr()}]`;
  row.appendChild(ts);
  row.appendChild(document.createTextNode(msg));
  logList.appendChild(row);
  logList.scrollTop = logList.scrollHeight;
}

function setBadge(text, cls) {
  statusBadge.textContent = text;
  statusBadge.className = `badge ${cls}`;
}

function renderSession(summary) {
  hasSession = Boolean(summary && summary.has_session);
  if (hasSession) {
    sessionBox.className = "session-box ready";
    sessStatus.textContent = "已捕获（就绪）";
    sessSource.textContent = summary.source || "-";
    sessDigest.textContent = `access(${summary.access_len}B) / refresh(${summary.refresh_len}B) [REDACTED]`;
    btnClearSession.disabled = false;
  } else {
    sessionBox.className = "session-box empty";
    sessStatus.textContent = "尚未捕获";
    sessSource.textContent = "-";
    sessDigest.textContent = "仅驻留进程内存（脱敏显示）";
    btnClearSession.disabled = true;
  }
  updateSyncButton();
}

function updateSyncButton() {
  btnSyncDevice.disabled = !hasSession || !deviceSelect.value;
}

function selectedMode() {
  const checked = document.querySelector('input[name="mode"]:checked');
  return checked ? checked.value : "meta_oauth";
}

document.querySelectorAll('input[name="mode"]').forEach((el) => {
  el.addEventListener("change", () => {
    customUrlRow.classList.toggle("hidden", selectedMode() !== "custom");
  });
});

async function refreshDevices() {
  try {
    const devs = await invoke("list_adb_devices");
    const prev = deviceSelect.value;
    deviceSelect.innerHTML = "";
    if (!devs.length) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "未检测到已连接的 ADB 设备";
      deviceSelect.appendChild(opt);
    } else {
      for (const d of devs) {
        const opt = document.createElement("option");
        opt.value = d.serial;
        const label = [d.model, d.device].filter(Boolean).join(" / ");
        opt.textContent = `${d.is_pico ? "[PICO] " : ""}${label ? label + " · " : ""}${d.serial}`;
        deviceSelect.appendChild(opt);
      }
      if (prev && devs.some((d) => d.serial === prev)) {
        deviceSelect.value = prev;
      }
    }
    updateSyncButton();
  } catch (e) {
    deviceSelect.innerHTML = `<option value="">ADB 检测失败</option>`;
    addLog(`ADB 检测失败: ${e}`, "err");
    updateSyncButton();
  }
}

async function syncToDevice() {
  const serial = deviceSelect.value;
  if (!serial) {
    addLog("请先连接并选择 PICO 头显设备", "err");
    return;
  }
  setBadge("同步中...", "active");
  btnSyncDevice.disabled = true;
  try {
    const msg = await invoke("sync_session_to_pico", {
      serial,
      launchApp: chkLaunchApp.checked,
    });
    setBadge("已同步", "ok");
    addLog(msg, "ok");
  } catch (e) {
    setBadge("同步失败", "err");
    addLog(`写入头显失败: ${e}`, "err");
  } finally {
    updateSyncButton();
  }
}

btnOpenLogin.addEventListener("click", async () => {
  const mode = selectedMode();
  const customUrl = mode === "custom" ? customUrlInput.value.trim() : null;
  setBadge("等待登录...", "active");
  try {
    await invoke("open_login_webview", { mode, customUrl });
  } catch (e) {
    setBadge("打开失败", "err");
    addLog(`打开内嵌 WebView 失败: ${e}`, "err");
  }
});

btnCloseLogin.addEventListener("click", async () => {
  await invoke("close_login_webview");
});

btnRefreshDevices.addEventListener("click", refreshDevices);
deviceSelect.addEventListener("change", updateSyncButton);
btnSyncDevice.addEventListener("click", syncToDevice);

btnClearSession.addEventListener("click", async () => {
  await invoke("clear_session");
  setBadge("待机", "idle");
});

btnClearLogs.addEventListener("click", () => {
  logList.innerHTML = "";
});

async function bootstrap() {
  await listen("capture-event", async (event) => {
    const ev = event.payload || {};
    if (ev.summary) renderSession(ev.summary);

    if (ev.stage === "opened" || ev.stage === "exchanging") {
      setBadge(ev.stage === "exchanging" ? "换票中..." : "等待登录...", "active");
      addLog(ev.message, "nav");
    } else if (ev.stage === "navigating") {
      addLog(ev.message, "nav");
    } else if (ev.stage === "captured") {
      setBadge("捕获成功", "ok");
      addLog(ev.message, "ok");
      if (chkAutoSync.checked && deviceSelect.value) {
        addLog("已勾选自动同步，正在写入选中头显...", "nav");
        await syncToDevice();
      }
    } else if (ev.stage === "synced") {
      setBadge("已同步", "ok");
    } else if (ev.stage === "error") {
      setBadge("捕获异常", "err");
      addLog(ev.message, "err");
    } else if (ev.stage === "closed" || ev.stage === "cleared") {
      if (!hasSession) setBadge("待机", "idle");
      addLog(ev.message);
    } else if (ev.message) {
      addLog(ev.message);
    }
  });

  const summary = await invoke("get_session_summary");
  renderSession(summary);
  await refreshDevices();
  addLog("就绪：点击「打开内嵌登录窗口」开始 WebView 自动捕获测试");
}

bootstrap();
