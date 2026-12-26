const DEFAULT_SETTINGS = {
  enabled: false,
  translateEngine: 'auto',
  targetLang: 'vi',
  geminiApiKey: '',
  geminiModel: 'gemini-2.5-flash-lite',
  highContrast: false,
  scanIntervalMs: 120,
  showOriginal: false,
  coverOriginalInDirect: true,
  fontSize: 24,
  textColor: '#ffffff',
  bgStyle: 'dark',
  bgColor: '#080a0e',
  bgOpacity: 78,
  bgRadius: 8,
  strokeStyle: 'cinema'
};

const elHelperPill = document.getElementById('helper-pill');
const elVideoInfo = document.getElementById('video-info');
const elToggleEnabled = document.getElementById('toggle-enabled');
const elBtnRoi = document.getElementById('btn-roi');
const elBtnCors = document.getElementById('btn-cors');
const elSelectEngine = document.getElementById('select-engine');
const elGeminiBox = document.getElementById('gemini-box');
const elGeminiKey = document.getElementById('input-gemini-key');
const elRangeInterval = document.getElementById('range-interval');
const elValInterval = document.getElementById('val-interval');
const elChkContrast = document.getElementById('chk-contrast');

// Decor controls
const elBgPresets = document.querySelectorAll('#bg-presets .seg-btn');
const elStrokePresets = document.querySelectorAll('#stroke-presets .seg-btn');
const elSwatches = document.querySelectorAll('.swatch');
const elRangeOpacity = document.getElementById('range-opacity');
const elValOpacity = document.getElementById('val-opacity');
const elTextColor = document.getElementById('input-text-color');
const elBgColor = document.getElementById('input-bg-color');
const elRangeFont = document.getElementById('range-font');
const elValFont = document.getElementById('val-font');
const elRangeRadius = document.getElementById('range-radius');
const elValRadius = document.getElementById('val-radius');
const elChkOriginal = document.getElementById('chk-original');

// Footer
const elBtnResetRoi = document.getElementById('btn-reset-roi');
const elBtnClearCache = document.getElementById('btn-clear-cache');
const elBtnStopHelper = document.getElementById('btn-stop-helper');
const elCacheCount = document.getElementById('cache-count');
const elToast = document.getElementById('toast');

// Tabs
const tabs = document.querySelectorAll('.tab');
const panels = {
  control: document.getElementById('panel-control'),
  decor: document.getElementById('panel-decor')
};

let currentTab = null;
let settings = { ...DEFAULT_SETTINGS };
let corsActive = false;

for (const btn of tabs) {
  btn.addEventListener('click', () => {
    const target = btn.dataset.tab;
    for (const t of tabs) t.classList.toggle('active', t === btn);
    for (const [key, panel] of Object.entries(panels)) {
      panel.classList.toggle('active', key === target);
    }
  });
}

function showToast(msg) {
  elToast.textContent = msg;
  setTimeout(() => {
    if (elToast.textContent === msg) elToast.textContent = '';
  }, 2200);
}

async function getActiveTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab || null;
}

async function sendToTabFrames(tabId, message) {
  try {
    return await chrome.tabs.sendMessage(tabId, message);
  } catch (_) {
    return null;
  }
}

async function refreshHelperStatus() {
  const res = await chrome.runtime.sendMessage({ type: 'HELPER_HEALTH' });
  if (res?.ok) {
    elHelperPill.textContent = `WinOCR (${res.ocr_language || 'en'})`;
    elHelperPill.className = 'pill online';
    elCacheCount.textContent = String(res.cached_lines ?? 0);
  } else {
    elHelperPill.textContent = 'Helper Offline';
    elHelperPill.className = 'pill offline';
  }
}

async function refreshCaptureStatus() {
  if (!currentTab?.id) return;
  const res = await chrome.runtime.sendMessage({
    type: 'GET_CAPTURE_STATUS',
    tabId: currentTab.id
  });
  corsActive = Boolean(res?.active);
  elBtnCors.classList.toggle('active', corsActive);
  elBtnCors.textContent = corsActive ? 'Vượt CORS: BẬT' : 'Bật Vượt CORS';
}

async function refreshVideoInfo() {
  if (!currentTab?.id) {
    elVideoInfo.textContent = 'Không tìm thấy tab hiện tại';
    return;
  }
  const ping = await sendToTabFrames(currentTab.id, { type: 'CONTENT_PING' });
  if (ping?.hasVideo) {
    const playerTag = ping.isJwPlayer ? 'JW Player' : 'Video';
    const modeTag = ping.captureMode === 'tab' ? 'Tab Capture' : 'Direct';
    const aiTag = ping.chromeOfflineReady ? ' • Offline ~25ms' : '';
    elVideoInfo.textContent = `Đã bắt ${playerTag} (${modeTag}${aiTag})`;
  } else {
    elVideoInfo.textContent = 'Mở phim bất kỳ • Alt+S / Alt+R';
  }
}

async function saveAndBroadcast(extra = {}) {
  await chrome.storage.local.set({ settings });
  if (currentTab?.id) {
    await sendToTabFrames(currentTab.id, {
      type: 'CONTENT_APPLY_SETTINGS',
      settings,
      ...extra
    });
    await chrome.runtime.sendMessage({
      type: 'SET_TAB_BADGE',
      tabId: currentTab.id,
      text: settings.enabled ? 'ON' : '',
      color: '#10b981'
    });
  }
}

function syncUiFromSettings() {
  elToggleEnabled.checked = Boolean(settings.enabled);
  elSelectEngine.value = settings.translateEngine || 'auto';
  elGeminiBox.classList.toggle('hidden', settings.translateEngine !== 'gemini');
  elGeminiKey.value = settings.geminiApiKey || '';
  elRangeInterval.value = String(settings.scanIntervalMs || 120);
  elValInterval.textContent = `${settings.scanIntervalMs || 120}ms`;
  elChkContrast.checked = Boolean(settings.highContrast);

  // Decor
  for (const b of elBgPresets) {
    b.classList.toggle('active', b.dataset.bg === (settings.bgStyle || 'dark'));
  }
  for (const b of elStrokePresets) {
    b.classList.toggle('active', b.dataset.stroke === (settings.strokeStyle || 'cinema'));
  }
  const textCol = (settings.textColor || '#ffffff').toLowerCase();
  elTextColor.value = textCol;
  for (const s of elSwatches) {
    s.classList.toggle('active', s.dataset.color.toLowerCase() === textCol);
  }
  elBgColor.value = settings.bgColor || '#080a0e';
  const op = settings.bgStyle === 'none' ? 0 : Number(settings.bgOpacity ?? 78);
  elRangeOpacity.value = String(op);
  elValOpacity.textContent = `${op}%`;
  elRangeFont.value = String(settings.fontSize || 24);
  elValFont.textContent = `${settings.fontSize || 24}px`;
  elRangeRadius.value = String(settings.bgRadius ?? 8);
  elValRadius.textContent = `${settings.bgRadius ?? 8}px`;
  elChkOriginal.checked = Boolean(settings.showOriginal);
}

// Control Listeners
elToggleEnabled.addEventListener('change', async () => {
  settings.enabled = elToggleEnabled.checked;
  if (settings.enabled && currentTab?.id && !corsActive) {
    const capRes = await chrome.runtime.sendMessage({
      type: 'START_TAB_CAPTURE',
      tabId: currentTab.id
    });
    if (capRes?.ok) {
      corsActive = true;
      await refreshCaptureStatus();
    }
  } else if (!settings.enabled && corsActive) {
    await chrome.runtime.sendMessage({ type: 'STOP_TAB_CAPTURE' });
    corsActive = false;
    await refreshCaptureStatus();
  }
  await saveAndBroadcast();
  await refreshVideoInfo();
  showToast(settings.enabled ? 'Đã bật dịch phụ đề!' : 'Đã tắt dịch phụ đề');
});

elBtnCors.addEventListener('click', async () => {
  if (!currentTab?.id) return;
  if (corsActive) {
    await chrome.runtime.sendMessage({ type: 'STOP_TAB_CAPTURE' });
    corsActive = false;
    await refreshCaptureStatus();
    showToast('Đã tắt Vượt CORS');
  } else {
    const res = await chrome.runtime.sendMessage({
      type: 'START_TAB_CAPTURE',
      tabId: currentTab.id
    });
    if (res?.ok) {
      corsActive = true;
      settings.enabled = true;
      syncUiFromSettings();
      await refreshCaptureStatus();
      await saveAndBroadcast({ captureMode: 'tab' });
      showToast('Đã bật Vượt CORS cho tab này!');
    } else {
      showToast(`Lỗi Tab Capture: ${res?.error || 'Thử lại'}`);
    }
  }
});

elBtnRoi.addEventListener('click', async () => {
  if (!currentTab?.id) return;
  await sendToTabFrames(currentTab.id, { type: 'CONTENT_TOGGLE_ROI' });
  window.close();
});

elSelectEngine.addEventListener('change', async () => {
  settings.translateEngine = elSelectEngine.value;
  elGeminiBox.classList.toggle('hidden', settings.translateEngine !== 'gemini');
  await saveAndBroadcast();
});

elGeminiKey.addEventListener('change', async () => {
  settings.geminiApiKey = elGeminiKey.value.trim();
  await saveAndBroadcast();
  showToast('Đã lưu Gemini API Key');
});

elRangeInterval.addEventListener('input', () => {
  settings.scanIntervalMs = Number(elRangeInterval.value);
  elValInterval.textContent = `${settings.scanIntervalMs}ms`;
});
elRangeInterval.addEventListener('change', () => saveAndBroadcast());

elChkContrast.addEventListener('change', () => {
  settings.highContrast = elChkContrast.checked;
  saveAndBroadcast();
});

// Decor Listeners (live-preview on video!)
for (const btn of elBgPresets) {
  btn.addEventListener('click', async () => {
    const style = btn.dataset.bg;
    settings.bgStyle = style;
    if (style === 'none') {
      settings.bgOpacity = 0;
    } else if (style === 'dark' && settings.bgOpacity < 20) {
      settings.bgOpacity = 78;
    } else if (style === 'glass' && settings.bgOpacity < 20) {
      settings.bgOpacity = 60;
    } else if (style === 'solid') {
      settings.bgOpacity = 96;
    }
    syncUiFromSettings();
    await saveAndBroadcast();
  });
}

for (const btn of elStrokePresets) {
  btn.addEventListener('click', async () => {
    settings.strokeStyle = btn.dataset.stroke;
    syncUiFromSettings();
    await saveAndBroadcast();
  });
}

for (const sw of elSwatches) {
  sw.addEventListener('click', async () => {
    settings.textColor = sw.dataset.color;
    syncUiFromSettings();
    await saveAndBroadcast();
  });
}

elTextColor.addEventListener('input', async () => {
  settings.textColor = elTextColor.value;
  for (const s of elSwatches) s.classList.remove('active');
  await saveAndBroadcast();
});

elBgColor.addEventListener('input', async () => {
  settings.bgColor = elBgColor.value;
  if (settings.bgStyle === 'none') {
    settings.bgStyle = 'dark';
    if (settings.bgOpacity === 0) settings.bgOpacity = 78;
    syncUiFromSettings();
  }
  await saveAndBroadcast();
});

elRangeOpacity.addEventListener('input', async () => {
  const val = Number(elRangeOpacity.value);
  settings.bgOpacity = val;
  settings.bgStyle = val === 0 ? 'none' : settings.bgStyle === 'none' ? 'dark' : settings.bgStyle;
  elValOpacity.textContent = `${val}%`;
  for (const b of elBgPresets) {
    b.classList.toggle('active', b.dataset.bg === settings.bgStyle);
  }
  await saveAndBroadcast();
});

elRangeFont.addEventListener('input', async () => {
  settings.fontSize = Number(elRangeFont.value);
  elValFont.textContent = `${settings.fontSize}px`;
  await saveAndBroadcast();
});

elRangeRadius.addEventListener('input', async () => {
  settings.bgRadius = Number(elRangeRadius.value);
  elValRadius.textContent = `${settings.bgRadius}px`;
  await saveAndBroadcast();
});

elChkOriginal.addEventListener('change', () => {
  settings.showOriginal = elChkOriginal.checked;
  saveAndBroadcast();
});

// Footer Listeners
elBtnResetRoi.addEventListener('click', async () => {
  if (!currentTab?.id) return;
  await sendToTabFrames(currentTab.id, { type: 'CONTENT_RESET_ROI' });
  showToast('Đã reset khung ROI & vị trí sub Việt');
});

elBtnClearCache.addEventListener('click', async () => {
  const res = await chrome.runtime.sendMessage({ type: 'HELPER_CLEAR_CACHE' });
  if (res?.ok) {
    elCacheCount.textContent = '0';
    showToast('Đã xóa cache dịch!');
  } else {
    showToast('Helper đang tắt, không thể xóa cache');
  }
});

elBtnStopHelper.addEventListener('click', async () => {
  const res = await chrome.runtime.sendMessage({ type: 'HELPER_SHUTDOWN' });
  if (res?.ok) {
    showToast('Đã tắt Helper chạy ngầm');
    setTimeout(() => refreshHelperStatus(), 400);
  } else {
    showToast('Helper đã tắt sẵn');
  }
});

async function init() {
  currentTab = await getActiveTab();
  const stored = await chrome.storage.local.get('settings');
  if (stored.settings) {
    settings = { ...DEFAULT_SETTINGS, ...stored.settings };
  }
  syncUiFromSettings();
  await Promise.all([
    refreshHelperStatus(),
    refreshCaptureStatus(),
    refreshVideoInfo()
  ]);
}

init();
