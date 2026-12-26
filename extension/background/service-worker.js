const HELPER_BASE = 'http://127.0.0.1:47891';
const OFFSCREEN_PATH = 'offscreen/offscreen.html';

// Transient per-tab AbortControllers only (no persistent state in globals)
const inFlightControllers = new Map();

async function ensureOffscreenDocument() {
  const existing = await chrome.runtime.getContexts({
    contextTypes: ['OFFSCREEN_DOCUMENT'],
    documentUrls: [chrome.runtime.getURL(OFFSCREEN_PATH)]
  });
  if (existing.length > 0) return;

  const { offscreenCreating = false } = await chrome.storage.session.get('offscreenCreating');
  if (offscreenCreating) {
    // Wait briefly for concurrent creation to finish
    await new Promise((r) => setTimeout(r, 120));
    return;
  }

  await chrome.storage.session.set({ offscreenCreating: true });
  try {
    await chrome.offscreen.createDocument({
      url: OFFSCREEN_PATH,
      reasons: ['USER_MEDIA'],
      justification: 'Capture tab video frames to OCR hardcoded subtitles on cross-origin video players.'
    });
  } catch (err) {
    if (!String(err?.message || '').includes('Only a single offscreen')) {
      throw err;
    }
  } finally {
    await chrome.storage.session.set({ offscreenCreating: false });
  }
}

async function startTabCapture(tabId) {
  const { captureState = 'idle', capturedTabId = null } =
    await chrome.storage.session.get(['captureState', 'capturedTabId']);

  if (captureState === 'starting' || captureState === 'stopping') {
    return { ok: false, error: 'Capture busy, try again' };
  }

  if (captureState === 'capturing' && capturedTabId === tabId) {
    return { ok: true, alreadyActive: true };
  }

  // Stop previous tab capture if switching tabs
  if (captureState === 'capturing') {
    await stopTabCapture();
  }

  await chrome.storage.session.set({ captureState: 'starting' });
  try {
    const streamId = await chrome.tabCapture.getMediaStreamId({ targetTabId: tabId });
    await ensureOffscreenDocument();
    const res = await chrome.runtime.sendMessage({
      target: 'offscreen',
      type: 'OFFSCREEN_START_STREAM',
      streamId,
      tabId
    });
    if (!res?.ok) {
      throw new Error(res?.error || 'Offscreen stream failed');
    }
    await chrome.storage.session.set({
      captureState: 'capturing',
      capturedTabId: tabId
    });
    await chrome.action.setBadgeText({ tabId, text: 'ON' });
    await chrome.action.setBadgeBackgroundColor({ tabId, color: '#10b981' });
    return { ok: true };
  } catch (err) {
    await chrome.storage.session.set({
      captureState: 'idle',
      capturedTabId: null
    });
    return { ok: false, error: String(err?.message || err) };
  }
}

async function stopTabCapture() {
  const { captureState = 'idle', capturedTabId = null } =
    await chrome.storage.session.get(['captureState', 'capturedTabId']);

  if (captureState === 'idle') {
    return { ok: true };
  }

  await chrome.storage.session.set({ captureState: 'stopping' });
  try {
    const existing = await chrome.runtime.getContexts({
      contextTypes: ['OFFSCREEN_DOCUMENT'],
      documentUrls: [chrome.runtime.getURL(OFFSCREEN_PATH)]
    });
    if (existing.length > 0) {
      await chrome.runtime.sendMessage({
        target: 'offscreen',
        type: 'OFFSCREEN_STOP_STREAM'
      });
    }
  } catch (_) {
    // Ignore if offscreen already closed
  } finally {
    if (capturedTabId) {
      try {
        await chrome.action.setBadgeText({ tabId: capturedTabId, text: '' });
      } catch (_) {}
    }
    await chrome.storage.session.set({
      captureState: 'idle',
      capturedTabId: null
    });
  }
  return { ok: true };
}

chrome.tabs.onRemoved.addListener(async (tabId) => {
  const { capturedTabId = null } = await chrome.storage.session.get('capturedTabId');
  if (capturedTabId === tabId) {
    await stopTabCapture();
  }
  inFlightControllers.delete(tabId);
});

function base64ToUint8Array(base64) {
  const bin = atob(base64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    bytes[i] = bin.charCodeAt(i);
  }
  return bytes;
}

async function proxyHelperOcr(tabId, payload) {
  const prev = inFlightControllers.get(tabId);
  if (prev) prev.abort();

  const controller = new AbortController();
  inFlightControllers.set(tabId, controller);

  try {
    const bytes = base64ToUint8Array(payload.imageBase64);
    const headers = {
      'Content-Type': payload.mimeType || 'image/jpeg',
      'X-Translate-Mode': payload.translateMode || 'helper',
      'X-Engine': payload.engine || 'auto',
      'X-Target-Lang': payload.targetLang || 'vi',
      'X-High-Contrast': payload.highContrast ? '1' : '0'
    };
    if (payload.geminiApiKey) headers['X-Gemini-Key'] = payload.geminiApiKey;
    if (payload.geminiModel) headers['X-Gemini-Model'] = payload.geminiModel;

    const resp = await fetch(`${HELPER_BASE}/ocr-translate`, {
      method: 'POST',
      headers,
      body: bytes,
      signal: controller.signal
    });
    const data = await resp.json();
    return { ...data, seq: payload.seq };
  } catch (err) {
    if (err?.name === 'AbortError') {
      return { ok: false, aborted: true, seq: payload.seq };
    }
    return { ok: false, error: String(err?.message || err), seq: payload.seq };
  } finally {
    if (inFlightControllers.get(tabId) === controller) {
      inFlightControllers.delete(tabId);
    }
  }
}

async function proxyHelperHealth() {
  try {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 1800);
    const resp = await fetch(`${HELPER_BASE}/health`, { signal: controller.signal });
    clearTimeout(timer);
    if (!resp.ok) return { ok: false, error: `HTTP ${resp.status}` };
    return await resp.json();
  } catch (err) {
    return { ok: false, error: 'Helper offline' };
  }
}

async function proxyHelperClearCache() {
  try {
    const resp = await fetch(`${HELPER_BASE}/cache/clear`, { method: 'POST' });
    return await resp.json();
  } catch (err) {
    return { ok: false, error: String(err?.message || err) };
  }
}

async function proxyHelperShutdown() {
  try {
    const resp = await fetch(`${HELPER_BASE}/shutdown`, { method: 'POST' });
    return await resp.json();
  } catch (err) {
    return { ok: false, error: String(err?.message || err) };
  }
}

async function proxyHelperCachePut(source, translated) {
  try {
    await fetch(`${HELPER_BASE}/cache/put`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ source, translated })
    });
    return { ok: true };
  } catch (_) {
    return { ok: false };
  }
}

async function proxyHelperTranslateOnly(payload) {
  try {
    const resp = await fetch(`${HELPER_BASE}/translate`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
    return await resp.json();
  } catch (err) {
    return { ok: false, error: String(err?.message || err) };
  }
}

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (msg?.target === 'offscreen') return false;

  (async () => {
    try {
      switch (msg?.type) {
        case 'HELPER_HEALTH': {
          sendResponse(await proxyHelperHealth());
          break;
        }
        case 'HELPER_CLEAR_CACHE': {
          sendResponse(await proxyHelperClearCache());
          break;
        }
        case 'HELPER_SHUTDOWN': {
          sendResponse(await proxyHelperShutdown());
          break;
        }
        case 'HELPER_CACHE_PUT': {
          sendResponse(await proxyHelperCachePut(msg.source, msg.translated));
          break;
        }
        case 'HELPER_TRANSLATE_ONLY': {
          sendResponse(await proxyHelperTranslateOnly(msg.payload));
          break;
        }
        case 'HELPER_OCR_TRANSLATE': {
          const tabId = sender.tab?.id ?? msg.tabId ?? 0;
          sendResponse(await proxyHelperOcr(tabId, msg.payload));
          break;
        }
        case 'START_TAB_CAPTURE': {
          const tabId = msg.tabId ?? sender.tab?.id;
          if (!tabId) {
            sendResponse({ ok: false, error: 'Missing tabId' });
            break;
          }
          sendResponse(await startTabCapture(tabId));
          break;
        }
        case 'STOP_TAB_CAPTURE': {
          sendResponse(await stopTabCapture());
          break;
        }
        case 'GET_CAPTURE_STATUS': {
          const tabId = msg.tabId ?? sender.tab?.id ?? null;
          const { captureState = 'idle', capturedTabId = null } =
            await chrome.storage.session.get(['captureState', 'capturedTabId']);
          sendResponse({
            ok: true,
            active: captureState === 'capturing' && capturedTabId === tabId,
            captureState,
            capturedTabId
          });
          break;
        }
        case 'CAPTURE_TAB_ROI_AND_OCR': {
          const tabId = sender.tab?.id ?? msg.tabId;
          const { captureState = 'idle', capturedTabId = null } =
            await chrome.storage.session.get(['captureState', 'capturedTabId']);
          if (captureState !== 'capturing' || capturedTabId !== tabId) {
            sendResponse({ ok: false, needsCapture: true });
            break;
          }
          const res = await chrome.runtime.sendMessage({
            target: 'offscreen',
            type: 'OFFSCREEN_SAMPLE_ROI',
            payload: msg.payload
          });
          sendResponse(res || { ok: false, error: 'Offscreen unreachable' });
          break;
        }
        case 'SET_TAB_BADGE': {
          const tabId = msg.tabId ?? sender.tab?.id;
          if (tabId) {
            await chrome.action.setBadgeText({ tabId, text: msg.text || '' });
            if (msg.color) {
              await chrome.action.setBadgeBackgroundColor({ tabId, color: msg.color });
            }
          }
          sendResponse({ ok: true });
          break;
        }
        default:
          sendResponse({ ok: false, error: 'Unknown message type' });
      }
    } catch (err) {
      sendResponse({ ok: false, error: String(err?.message || err) });
    }
  })();

  return true;
});
