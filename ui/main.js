const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const statusBadge = $("statusBadge");
const customUrlRow = $("customUrlRow");
const customUrlInput = $("customUrlInput");
const chkSaveToDisk = $("chkSaveToDisk");
const btnOpenLogin = $("btnOpenLogin");
const btnCloseLogin = $("btnCloseLogin");
const btnRefreshDevices = $("btnRefreshDevices");
const btnInstallApk = $("btnInstallApk");
const btnSyncDevice = $("btnSyncDevice");
const btnClearSession = $("btnClearSession");
const btnClearLogs = $("btnClearLogs");
const deviceSelect = $("deviceSelect");
const chkAutoSync = $("chkAutoSync");
const chkLaunchApp = $("chkLaunchApp");
const sessionBox = $("sessionBox");
const sessStatus = $("sessStatus");
const sessSource = $("sessSource");
const sessStorage = $("sessStorage");
const sessDigest = $("sessDigest");
const photonStatusBox = $("photonStatusBox");
const photonStatusText = $("photonStatusText");
const logList = $("logList");

const apkModal = $("apkModal");
const apkModalTitle = $("apkModalTitle");
const apkModalDesc = $("apkModalDesc");
const btnModalCancel = $("btnModalCancel");
const btnModalPickApk = $("btnModalPickApk");
const btnOpenHelp = $("btnOpenHelp");
const helpModal = $("helpModal");
const btnHelpCloseX = $("btnHelpCloseX");
const btnHelpDone = $("btnHelpDone");

let hasSession = false;
let currentPhotonStatus = null;
let promptedMissingForSerial = "";
let isInstallingApk = false;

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
  if (!summary) return;
  hasSession = Boolean(summary.has_session);
  chkSaveToDisk.checked = Boolean(summary.save_to_disk);

  if (hasSession) {
    sessionBox.className = "session-box ready";
    sessStatus.textContent = summary.saved_on_disk ? "已就绪（本机已保存）" : "已捕获（就绪）";
    sessSource.textContent = summary.source || "-";
    sessStorage.textContent = summary.saved_on_disk
      ? "已保存到电脑本机（下次自动加载）"
      : "仅驻留进程内存（未落盘）";
    sessDigest.textContent = `access(${summary.access_len}B) / refresh(${summary.refresh_len}B) [REDACTED]`;
    btnClearSession.disabled = false;
  } else {
    sessionBox.className = "session-box empty";
    sessStatus.textContent = "尚未捕获";
    sessSource.textContent = "-";
    sessStorage.textContent = summary.save_to_disk
      ? "已开启本机保存（登录后自动落盘）"
      : "仅驻留进程内存（未落盘）";
    sessDigest.textContent = "日志与界面全程脱敏";
    btnClearSession.disabled = !summary.saved_on_disk;
  }
  updateActionButtons();
}

function renderPhotonStatus(status, customMsg = null, clsOverride = null) {
  currentPhotonStatus = status;
  if (customMsg !== null) {
    photonStatusBox.className = `photon-status ${clsOverride || "neutral"}`;
    photonStatusText.textContent = customMsg;
    updateActionButtons();
    return;
  }
  if (!status) {
    photonStatusBox.className = "photon-status neutral";
    photonStatusText.textContent = "连接头显后自动检测 Photon 安装状态";
  } else if (!status.installed) {
    photonStatusBox.className = "photon-status missing";
    photonStatusText.textContent = status.detail || "未检测到 Photon，请先安装适配版 APK";
  } else if (!status.debuggable) {
    photonStatusBox.className = "photon-status warn";
    photonStatusText.textContent = status.detail;
  } else {
    photonStatusBox.className = "photon-status ok";
    photonStatusText.textContent = status.detail;
  }
  updateActionButtons();
}

function updateActionButtons() {
  const hasDev = Boolean(deviceSelect.value);
  btnInstallApk.disabled = !hasDev || isInstallingApk;
  btnSyncDevice.disabled = !hasSession || !hasDev || isInstallingApk;
}

function openApkModal(title, desc) {
  apkModalTitle.textContent = title;
  apkModalDesc.textContent = desc;
  apkModal.classList.remove("hidden");
}

function closeApkModal() {
  apkModal.classList.add("hidden");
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

async function checkPhotonOnSelectedDevice(autoPrompt = true) {
  const serial = deviceSelect.value;
  if (!serial) {
    renderPhotonStatus(null);
    return null;
  }
  renderPhotonStatus(null, "正在检测头显端 Photon 安装状态...", "neutral");
  try {
    const st = await invoke("check_photon_installed", { serial });
    renderPhotonStatus(st);
    if (!st.installed) {
      addLog(`设备 ${serial} 未检测到 Photon（com.interdime.photon）`, "err");
      if (autoPrompt && promptedMissingForSerial !== serial) {
        promptedMissingForSerial = serial;
        openApkModal(
          "未检测到 Photon 应用",
          `当前头显（${serial}）尚未安装 Photon。是否现在从电脑选择一个 Photon 适配版 .apk 文件直接安装到头显？`
        );
      }
    } else if (!st.debuggable) {
      addLog(`设备 ${serial}：${st.detail}`, "err");
      if (autoPrompt && promptedMissingForSerial !== serial) {
        promptedMissingForSerial = serial;
        openApkModal(
          "Photon 需要覆盖安装适配版 APK",
          `当前头显上的 Photon 未开启 debuggable，无法直接写入登录态。是否现在选择适配版 .apk 覆盖安装（保留已有数据）？`
        );
      }
    } else {
      addLog(`设备 ${serial}：${st.detail}`, "ok");
    }
    return st;
  } catch (e) {
    renderPhotonStatus(null, `检测失败: ${e}`, "missing");
    addLog(`检测 Photon 状态失败: ${e}`, "err");
    return null;
  }
}

async function installApkFlow() {
  const serial = deviceSelect.value;
  if (!serial || isInstallingApk) return;
  closeApkModal();
  isInstallingApk = true;
  updateActionButtons();
  setBadge("安装 APK 中...", "active");
  try {
    const res = await invoke("pick_and_install_apk", { serial });
    if (res.cancelled) {
      addLog("已取消选择 APK 文件");
      setBadge(hasSession ? "捕获成功" : "待机", hasSession ? "ok" : "idle");
    } else {
      if (res.photon_status) {
        renderPhotonStatus(res.photon_status);
      } else {
        await checkPhotonOnSelectedDevice(false);
      }
      setBadge("安装完成", "ok");
      addLog(res.message, "ok");
    }
  } catch (e) {
    setBadge("安装失败", "err");
    addLog(`${e}`, "err");
  } finally {
    isInstallingApk = false;
    updateActionButtons();
  }
}

async function refreshDevices(autoPrompt = true) {
  try {
    const devs = await invoke("list_adb_devices");
    const prev = deviceSelect.value;
    deviceSelect.innerHTML = "";
    if (!devs.length) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "未检测到已连接的 ADB 设备";
      deviceSelect.appendChild(opt);
      renderPhotonStatus(null);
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
      await checkPhotonOnSelectedDevice(autoPrompt);
    }
    updateActionButtons();
  } catch (e) {
    deviceSelect.innerHTML = `<option value="">ADB 检测失败</option>`;
    renderPhotonStatus(null, "ADB 检测失败", "missing");
    addLog(`ADB 检测失败: ${e}`, "err");
    updateActionButtons();
  }
}

async function syncToDevice() {
  const serial = deviceSelect.value;
  if (!serial) {
    addLog("请先连接并选择 PICO 头显设备", "err");
    return;
  }
  // Ensure Photon is installed & debuggable before writing
  if (!currentPhotonStatus || !currentPhotonStatus.installed) {
    const st = await checkPhotonOnSelectedDevice(false);
    if (!st || !st.installed) {
      openApkModal(
        "未检测到 Photon 应用",
        `设备 ${serial} 尚未安装 Photon，无法写入登录信息。是否立即选择本地 .apk 文件进行安装？`
      );
      return;
    }
    if (!st.debuggable) {
      openApkModal(
        "需覆盖安装适配版 Photon APK",
        `设备 ${serial} 上的 Photon 未开启 debuggable，是否选择适配版 .apk 覆盖安装？`
      );
      return;
    }
  } else if (!currentPhotonStatus.debuggable) {
    openApkModal(
      "需覆盖安装适配版 Photon APK",
      `设备 ${serial} 上的 Photon 未开启 debuggable，是否选择适配版 .apk 覆盖安装？`
    );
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
    updateActionButtons();
  }
}

chkSaveToDisk.addEventListener("change", async () => {
  const enabled = chkSaveToDisk.checked;
  const serial = deviceSelect.value || null;
  try {
    const summary = await invoke("set_save_to_disk", { enabled, serial });
    renderSession(summary);
  } catch (e) {
    chkSaveToDisk.checked = !enabled;
    addLog(`切换本机保存失败: ${e}`, "err");
  }
});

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

btnRefreshDevices.addEventListener("click", () => {
  promptedMissingForSerial = "";
  refreshDevices(true);
});

deviceSelect.addEventListener("change", () => {
  promptedMissingForSerial = "";
  checkPhotonOnSelectedDevice(true);
});

btnInstallApk.addEventListener("click", installApkFlow);
btnModalPickApk.addEventListener("click", installApkFlow);
btnModalCancel.addEventListener("click", closeApkModal);
apkModal.addEventListener("click", (e) => {
  if (e.target === apkModal) closeApkModal();
});

const openHelpModal = () => helpModal.classList.remove("hidden");
const closeHelpModal = () => helpModal.classList.add("hidden");
btnOpenHelp.addEventListener("click", openHelpModal);
btnHelpCloseX.addEventListener("click", closeHelpModal);
btnHelpDone.addEventListener("click", closeHelpModal);
helpModal.addEventListener("click", (e) => {
  if (e.target === helpModal) closeHelpModal();
});

btnSyncDevice.addEventListener("click", syncToDevice);

btnClearSession.addEventListener("click", async () => {
  await invoke("clear_session", { deleteSaved: true });
  setBadge("待机", "idle");
});

btnClearLogs.addEventListener("click", () => {
  logList.innerHTML = "";
});

async function bootstrap() {
  await listen("capture-event", async (event) => {
    const ev = event.payload || {};
    if (ev.summary) renderSession(ev.summary);

    if (ev.stage === "opened" || ev.stage === "exchanging" || ev.stage === "installing") {
      const label =
        ev.stage === "exchanging"
          ? "换票中..."
          : ev.stage === "installing"
          ? "安装 APK 中..."
          : "等待登录...";
      setBadge(label, "active");
      addLog(ev.message, "nav");
    } else if (ev.stage === "navigating") {
      addLog(ev.message, "nav");
    } else if (ev.stage === "captured") {
      setBadge("捕获成功", "ok");
      addLog(ev.message, "ok");
      const fromHeadset = ev.summary && ev.summary.source && ev.summary.source.startsWith("从头显读取");
      if (!fromHeadset && chkAutoSync.checked && deviceSelect.value) {
        addLog("已勾选自动同步，正在写入选中头显...", "nav");
        await syncToDevice();
      }
    } else if (ev.stage === "synced" || ev.stage === "installed") {
      setBadge(ev.stage === "installed" ? "安装完成" : "已同步", "ok");
    } else if (ev.stage === "error") {
      setBadge("操作异常", "err");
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
  if (summary && summary.has_session && summary.saved_on_disk) {
    setBadge("已加载本机保存", "ok");
    addLog("已自动加载本机电脑保存的登录会话（可直接写入头显，日志已脱敏）", "ok");
  }
  await refreshDevices(true);
  addLog("就绪：连接头显后自动检测 Photon，点击「打开内嵌登录窗口」开始捕获");
}

bootstrap();
