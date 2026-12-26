const HELPER_BASE = 'http://127.0.0.1:47891';

const videoEl = document.getElementById('tab-video');
const cropCanvas = document.createElement('canvas');
const cropCtx = cropCanvas.getContext('2d', { willReadFrequently: true });
const diffCanvas = document.createElement('canvas');
diffCanvas.width = 64;
diffCanvas.height = 16;
const diffCtx = diffCanvas.getContext('2d', { willReadFrequently: true });

let activeStream = null;
let lastFingerprint = null;
let activeAbort = null;

async function startStream(streamId) {
  stopStream();
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: false,
    video: {
      mandatory: {
        chromeMediaSource: 'tab',
        chromeMediaSourceId: streamId,
        maxWidth: 1920,
        maxHeight: 1080,
        maxFrameRate: 15
      }
    }
  });

  activeStream = stream;
  videoEl.srcObject = stream;
  await videoEl.play();
  lastFingerprint = null;

  // Wait briefly for video dimensions to populate
  for (let i = 0; i < 20 && videoEl.videoWidth === 0; i++) {
    await new Promise((r) => setTimeout(r, 30));
  }
  return { ok: true, width: videoEl.videoWidth, height: videoEl.videoHeight };
}

function stopStream() {
  if (activeAbort) {
    activeAbort.abort();
    activeAbort = null;
  }
  if (activeStream) {
    for (const track of activeStream.getTracks()) {
      track.stop();
    }
    activeStream = null;
  }
  videoEl.srcObject = null;
  lastFingerprint = null;
}

function computeFingerprint(canvas) {
  diffCtx.drawImage(canvas, 0, 0, diffCanvas.width, diffCanvas.height);
  const data = diffCtx.getImageData(0, 0, diffCanvas.width, diffCanvas.height).data;
  const out = new Uint8Array(diffCanvas.width * diffCanvas.height);
  for (let i = 0, p = 0; i < data.length; i += 4, p++) {
    const r = data[i];
    const g = data[i + 1];
    const b = data[i + 2];
    const lum = (r * 77 + g * 150 + b * 29) >> 8;
    // Track bright white/yellow subtitle pixels only so moving backgrounds don't re-trigger OCR
    const isBright = lum >= 182 || (r >= 185 && g >= 175 && b <= 135);
    out[p] = isBright ? 255 : 0;
  }
  return out;
}

function fingerprintDiffRatio(a, b) {
  if (!a || !b || a.length !== b.length) return 1.0;
  let changed = 0;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) changed++;
  }
  return changed / a.length;
}

async function sampleRoiAndOcr(payload) {
  if (!activeStream || videoEl.videoWidth === 0 || videoEl.videoHeight === 0) {
    return { ok: false, needsCapture: true, seq: payload.seq };
  }

  const { rect, viewport, force, settings, seq } = payload;
  if (!rect || !viewport || viewport.width <= 0 || viewport.height <= 0) {
    return { ok: false, error: 'Invalid ROI coordinates', seq };
  }

  const scaleX = videoEl.videoWidth / viewport.width;
  const scaleY = videoEl.videoHeight / viewport.height;

  const sx = Math.max(0, Math.round(rect.x * scaleX));
  const sy = Math.max(0, Math.round(rect.y * scaleY));
  const sw = Math.min(videoEl.videoWidth - sx, Math.max(16, Math.round(rect.width * scaleX)));
  const sh = Math.min(videoEl.videoHeight - sy, Math.max(16, Math.round(rect.height * scaleY)));

  if (sw < 16 || sh < 16) {
    return { ok: true, unchanged: true, seq };
  }

  cropCanvas.width = sw;
  cropCanvas.height = sh;
  cropCtx.drawImage(videoEl, sx, sy, sw, sh, 0, 0, sw, sh);

  const fp = computeFingerprint(cropCanvas);
  const diffRatio = fingerprintDiffRatio(lastFingerprint, fp);
  if (!force && diffRatio < 0.018) {
    return { ok: true, unchanged: true, seq };
  }
  lastFingerprint = fp;

  const blob = await new Promise((resolve) => cropCanvas.toBlob(resolve, 'image/jpeg', 0.86));
  if (!blob) {
    return { ok: false, error: 'Canvas toBlob failed', seq };
  }

  if (activeAbort) activeAbort.abort();
  const controller = new AbortController();
  activeAbort = controller;

  try {
    const headers = {
      'Content-Type': 'image/jpeg',
      'X-Translate-Mode': settings.translateMode || 'helper',
      'X-Engine': settings.engine || 'auto',
      'X-Target-Lang': settings.targetLang || 'vi',
      'X-High-Contrast': settings.highContrast ? '1' : '0'
    };
    if (settings.geminiApiKey) headers['X-Gemini-Key'] = settings.geminiApiKey;
    if (settings.geminiModel) headers['X-Gemini-Model'] = settings.geminiModel;

    const resp = await fetch(`${HELPER_BASE}/ocr-translate`, {
      method: 'POST',
      headers,
      body: blob,
      signal: controller.signal
    });
    const data = await resp.json();
    return { ...data, unchanged: false, seq };
  } catch (err) {
    if (err?.name === 'AbortError') {
      return { ok: false, aborted: true, seq };
    }
    return { ok: false, error: String(err?.message || err), seq };
  } finally {
    if (activeAbort === controller) {
      activeAbort = null;
    }
  }
}

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg?.target !== 'offscreen') return false;

  (async () => {
    try {
      switch (msg.type) {
        case 'OFFSCREEN_START_STREAM': {
          sendResponse(await startStream(msg.streamId));
          break;
        }
        case 'OFFSCREEN_STOP_STREAM': {
          stopStream();
          sendResponse({ ok: true });
          break;
        }
        case 'OFFSCREEN_SAMPLE_ROI': {
          sendResponse(await sampleRoiAndOcr(msg.payload));
          break;
        }
        default:
          sendResponse({ ok: false, error: 'Unknown offscreen action' });
      }
    } catch (err) {
      sendResponse({ ok: false, error: String(err?.message || err) });
    }
  })();

  return true;
});
