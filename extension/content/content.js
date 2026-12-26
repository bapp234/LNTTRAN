(() => {
  'use strict';

  if (window.__INSTANT_HARDSUB_LOADED__) return;
  window.__INSTANT_HARDSUB_LOADED__ = true;

  // =========================================================================
  // 1. Cross-origin iframe offset handshake (runs in EVERY frame, incl. top)
  // =========================================================================
  const pendingOffsetReqs = new Map();

  window.addEventListener('message', (event) => {
    const data = event.data;
    if (!data || typeof data !== 'object') return;

    if (data.__subTrOffsetReq) {
      const iframes = document.querySelectorAll('iframe');
      for (const frame of iframes) {
        if (frame.contentWindow === event.source) {
          const rect = frame.getBoundingClientRect();
          if (window === window.top) {
            event.source.postMessage(
              {
                __subTrOffsetRes: data.__subTrOffsetReq,
                x: rect.left,
                y: rect.top,
                topW: window.innerWidth,
                topH: window.innerHeight
              },
              '*'
            );
          } else {
            getFrameViewportOffset().then((parentOff) => {
              event.source.postMessage(
                {
                  __subTrOffsetRes: data.__subTrOffsetReq,
                  x: parentOff.x + rect.left,
                  y: parentOff.y + rect.top,
                  topW: parentOff.topW,
                  topH: parentOff.topH
                },
                '*'
              );
            });
          }
          break;
        }
      }
      return;
    }

    if (data.__subTrOffsetRes && pendingOffsetReqs.has(data.__subTrOffsetRes)) {
      const resolve = pendingOffsetReqs.get(data.__subTrOffsetRes);
      pendingOffsetReqs.delete(data.__subTrOffsetRes);
      resolve({
        x: data.x || 0,
        y: data.y || 0,
        topW: data.topW || window.innerWidth,
        topH: data.topH || window.innerHeight
      });
    }
  });

  function getFrameViewportOffset() {
    if (window === window.top) {
      return Promise.resolve({
        x: 0,
        y: 0,
        topW: window.innerWidth,
        topH: window.innerHeight
      });
    }
    return new Promise((resolve) => {
      const id = `off_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
      const timer = setTimeout(() => {
        pendingOffsetReqs.delete(id);
        resolve({ x: 0, y: 0, topW: window.innerWidth, topH: window.innerHeight });
      }, 150);
      pendingOffsetReqs.set(id, (res) => {
        clearTimeout(timer);
        resolve(res);
      });
      try {
        window.parent.postMessage({ __subTrOffsetReq: id }, '*');
      } catch (_) {
        clearTimeout(timer);
        pendingOffsetReqs.delete(id);
        resolve({ x: 0, y: 0, topW: window.innerWidth, topH: window.innerHeight });
      }
    });
  }

  // =========================================================================
  // 2. Settings, ROI & Draggable Output Position
  // =========================================================================
  const DEFAULT_ROI = { x: 0.10, y: 0.75, w: 0.80, h: 0.16 };
  const DEFAULT_SETTINGS = {
    enabled: false,
    translateEngine: 'auto', // 'auto' | 'chrome-local' | 'google' | 'gemini'
    targetLang: 'vi',
    geminiApiKey: '',
    geminiModel: 'gemini-2.5-flash-lite',
    highContrast: false,
    scanIntervalMs: 120,
    showOriginal: false,
    coverOriginalInDirect: true,
    // Subtitle Decor settings
    fontSize: 24,
    textColor: '#ffffff',
    bgStyle: 'dark', // 'none' | 'dark' | 'glass' | 'solid'
    bgColor: '#080a0e',
    bgOpacity: 78, // 0..100 (0 = transparent / no background)
    bgRadius: 8,
    strokeStyle: 'cinema' // 'none' | 'medium' | 'cinema'
  };

  let settings = { ...DEFAULT_SETTINGS };
  let roi = { ...DEFAULT_ROI };
  let customSubPos = null; // null = auto, or { x: 0..1, y: 0..1 } relative to video rect
  let editRoiMode = false;
  let activeVideo = null;
  let captureMode = 'direct'; // 'direct' | 'tab'
  let pollTimer = null;
  let seekTimer = null;
  let requestSeq = 0;
  let appliedSeq = 0;
  let inFlight = false;
  let emptyStreak = 0;
  let lastDirectFingerprint = null;
  let lastDisplayedSource = '';
  let lastDisplayedTranslated = '';
  let chromeTranslator = null;
  let chromeTranslatorState = 'unknown'; // 'unknown' | 'ready' | 'unavailable'
  let chromeTranslatorPromise = null;
  let layoutRafId = null;

  const localCache = new Map();

  const sampleCanvas = document.createElement('canvas');
  const sampleCtx = sampleCanvas.getContext('2d', { willReadFrequently: true });
  const diffCanvas = document.createElement('canvas');
  diffCanvas.width = 64;
  diffCanvas.height = 16;
  const diffCtx = diffCanvas.getContext('2d', { willReadFrequently: true });

  // =========================================================================
  // 3. Chrome Built-in On-Device Translator (Tier 1: ~20ms, 0 network)
  // =========================================================================
  async function ensureChromeTranslator(allowDownload) {
    if (chromeTranslatorState === 'ready' && chromeTranslator) return chromeTranslator;
    if (chromeTranslatorState === 'unavailable') return null;
    if (chromeTranslatorPromise) return chromeTranslatorPromise;

    chromeTranslatorPromise = (async () => {
      try {
        const api = globalThis.Translator;
        if (!api || typeof api.availability !== 'function') {
          chromeTranslatorState = 'unavailable';
          return null;
        }
        const status = await api.availability({
          sourceLanguage: 'en',
          targetLanguage: settings.targetLang || 'vi'
        });
        if (status === 'available' || (allowDownload && status === 'downloadable')) {
          chromeTranslator = await api.create({
            sourceLanguage: 'en',
            targetLanguage: settings.targetLang || 'vi'
          });
          chromeTranslatorState = 'ready';
          return chromeTranslator;
        }
        if (status === 'unavailable') {
          chromeTranslatorState = 'unavailable';
        }
      } catch (_) {
        chromeTranslatorState = 'unavailable';
      } finally {
        chromeTranslatorPromise = null;
      }
      return null;
    })();

    return chromeTranslatorPromise;
  }

  // =========================================================================
  // 4. Video Detection & Content-Box Geometry
  // =========================================================================
  function findBestVideo() {
    const videos = Array.from(document.querySelectorAll('video'));
    if (videos.length === 0) return null;

    let best = null;
    let bestScore = -1;
    for (const v of videos) {
      const r = v.getBoundingClientRect();
      if (r.width < 180 || r.height < 100) continue;
      let score = r.width * r.height;
      if (v.classList.contains('jw-video')) score *= 3;
      if (!v.paused && !v.ended) score *= 2;
      if (v.readyState >= 2) score *= 1.5;
      if (score > bestScore) {
        bestScore = score;
        best = v;
      }
    }
    return best;
  }

  function getVideoContentRect(video) {
    const elRect = video.getBoundingClientRect();
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    if (!vw || !vh || !elRect.width || !elRect.height) {
      return {
        left: elRect.left,
        top: elRect.top,
        width: elRect.width,
        height: elRect.height
      };
    }

    const fit = getComputedStyle(video).objectFit || 'contain';
    if (fit === 'fill' || fit === 'cover') {
      return {
        left: elRect.left,
        top: elRect.top,
        width: elRect.width,
        height: elRect.height
      };
    }

    const elRatio = elRect.width / elRect.height;
    const vidRatio = vw / vh;
    let width = elRect.width;
    let height = elRect.height;
    let left = elRect.left;
    let top = elRect.top;

    if (vidRatio > elRatio) {
      height = elRect.width / vidRatio;
      top = elRect.top + (elRect.height - height) / 2;
    } else {
      width = elRect.height * vidRatio;
      left = elRect.left + (elRect.width - width) / 2;
    }
    return { left, top, width, height };
  }

  function hexToRgba(hex, alpha) {
    const clean = (hex || '#080a0e').replace('#', '');
    const full =
      clean.length === 3
        ? clean
            .split('')
            .map((c) => c + c)
            .join('')
        : clean.padEnd(6, '0').slice(0, 6);
    const num = parseInt(full, 16);
    const r = (num >> 16) & 255;
    const g = (num >> 8) & 255;
    const b = num & 255;
    return `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(3)})`;
  }

  // =========================================================================
  // 5. Shadow DOM Overlay + Draggable Subtitle Output + ROI Editor
  // =========================================================================
  let shadowHost = null;
  let shadowRoot = null;
  let subWrap = null;
  let subBoxEl = null;
  let subTranslatedEl = null;
  let subOriginalEl = null;
  let subDragHintEl = null;
  let statusPill = null;
  let roiBoxEl = null;
  let roiToolbarEl = null;

  function ensureOverlayUi() {
    if (shadowHost) {
      attachHostToFullscreenOrDoc();
      return;
    }

    shadowHost = document.createElement('div');
    shadowHost.id = 'instant-hardsub-translator-host';
    shadowHost.style.cssText =
      'position:fixed;inset:0;pointer-events:none;z-index:2147483647;margin:0;padding:0;border:0;';

    shadowRoot = shadowHost.attachShadow({ mode: 'open' });
    shadowRoot.innerHTML = `
      <style>
        :host { all: initial; }
        * { box-sizing: border-box; font-family: "Segoe UI", system-ui, -apple-system, sans-serif; }
        .sub-wrap {
          position: fixed;
          display: none;
          flex-direction: column;
          align-items: center;
          justify-content: center;
          text-align: center;
          pointer-events: auto;
          cursor: grab;
          user-select: none;
          transform: translateX(-50%);
          max-width: 92%;
          z-index: 25;
          transition: opacity 75ms ease;
        }
        .sub-wrap:active { cursor: grabbing; }
        .sub-wrap.visible { display: flex; }
        .sub-wrap.dimmed { opacity: 0.35; }
        .sub-wrap.editing .sub-box {
          outline: 2px dashed #34d399;
          outline-offset: 3px;
        }
        .sub-drag-hint {
          display: none;
          margin-bottom: 4px;
          background: #059669;
          color: #fff;
          font-size: 11px;
          font-weight: 700;
          padding: 2px 8px;
          border-radius: 4px;
          white-space: nowrap;
        }
        .sub-wrap.editing .sub-drag-hint { display: inline-block; }
        .sub-box {
          display: inline-block;
          padding: 6px 14px;
          max-width: 100%;
          transition: background 120ms ease, border-radius 120ms ease;
        }
        .sub-vi {
          font-weight: 700;
          line-height: 1.32;
          letter-spacing: 0.01em;
          white-space: pre-line;
          word-break: break-word;
        }
        .sub-en {
          margin-top: 3px;
          color: #cbd5e1;
          font-size: 13px;
          font-weight: 500;
          line-height: 1.25;
          white-space: pre-line;
          display: none;
          text-shadow: 0 1px 3px rgba(0,0,0,0.95);
        }
        .sub-en.show { display: block; }
        .status-pill {
          position: fixed;
          display: none;
          pointer-events: auto;
          background: rgba(15, 23, 42, 0.92);
          color: #f8fafc;
          border: 1px solid rgba(56, 189, 248, 0.45);
          border-radius: 999px;
          padding: 6px 14px;
          font-size: 12px;
          font-weight: 600;
          box-shadow: 0 4px 16px rgba(0,0,0,0.45);
          z-index: 20;
        }
        .status-pill.show { display: block; }
        .status-pill.warn { border-color: rgba(251, 191, 36, 0.7); color: #fde68a; }
        .roi-box {
          position: fixed;
          display: none;
          pointer-events: auto;
          border: 2px dashed #38bdf8;
          background: rgba(56, 189, 248, 0.14);
          box-shadow: 0 0 0 1px rgba(0,0,0,0.6) inset;
          cursor: move;
          z-index: 22;
          user-select: none;
        }
        .roi-box.show { display: block; }
        .roi-label {
          position: absolute;
          top: -24px;
          left: 0;
          background: #0284c7;
          color: #fff;
          font-size: 11px;
          font-weight: 700;
          padding: 2px 8px;
          border-radius: 4px;
          white-space: nowrap;
        }
        .roi-handle {
          position: absolute;
          width: 14px;
          height: 14px;
          background: #38bdf8;
          border: 2px solid #0f172a;
          border-radius: 3px;
        }
        .roi-handle.nw { top: -7px; left: -7px; cursor: nwse-resize; }
        .roi-handle.ne { top: -7px; right: -7px; cursor: nesw-resize; }
        .roi-handle.sw { bottom: -7px; left: -7px; cursor: nesw-resize; }
        .roi-handle.se { bottom: -7px; right: -7px; cursor: nwse-resize; }
        .roi-toolbar {
          position: fixed;
          display: none;
          gap: 6px;
          pointer-events: auto;
          background: rgba(15, 23, 42, 0.94);
          border: 1px solid rgba(56, 189, 248, 0.5);
          border-radius: 8px;
          padding: 6px 8px;
          z-index: 35;
          box-shadow: 0 4px 16px rgba(0,0,0,0.5);
        }
        .roi-toolbar.show { display: flex; align-items: center; }
        .roi-btn {
          border: 0;
          border-radius: 5px;
          padding: 5px 10px;
          font-size: 12px;
          font-weight: 600;
          cursor: pointer;
          color: #fff;
          background: #0284c7;
        }
        .roi-btn.secondary { background: #334155; }
        .roi-btn:hover { filter: brightness(1.12); }
      </style>
      <div class="sub-wrap" id="sub-wrap" title="Kéo để di chuyển vị trí phụ đề tiếng Việt">
        <div class="sub-drag-hint" id="sub-drag-hint">Vị trí sub tiếng Việt (kéo thả tự do)</div>
        <div class="sub-box" id="sub-box">
          <div class="sub-vi" id="sub-vi"></div>
          <div class="sub-en" id="sub-en"></div>
        </div>
      </div>
      <div class="status-pill" id="status-pill"></div>
      <div class="roi-box" id="roi-box">
        <div class="roi-label">Khung quét phụ đề gốc (kéo / chỉnh góc)</div>
        <div class="roi-handle nw" data-handle="nw"></div>
        <div class="roi-handle ne" data-handle="ne"></div>
        <div class="roi-handle sw" data-handle="sw"></div>
        <div class="roi-handle se" data-handle="se"></div>
      </div>
      <div class="roi-toolbar" id="roi-toolbar">
        <button class="roi-btn" id="roi-done">Lưu vị trí (Xong)</button>
        <button class="roi-btn secondary" id="roi-reset">Mặc định</button>
      </div>
    `;

    subWrap = shadowRoot.getElementById('sub-wrap');
    subBoxEl = shadowRoot.getElementById('sub-box');
    subTranslatedEl = shadowRoot.getElementById('sub-vi');
    subOriginalEl = shadowRoot.getElementById('sub-en');
    subDragHintEl = shadowRoot.getElementById('sub-drag-hint');
    statusPill = shadowRoot.getElementById('status-pill');
    roiBoxEl = shadowRoot.getElementById('roi-box');
    roiToolbarEl = shadowRoot.getElementById('roi-toolbar');

    setupRoiDragHandlers();
    setupSubtitleDragHandlers();
    applySubtitleDecor();

    shadowRoot.getElementById('roi-done').addEventListener('click', () => setEditRoiMode(false));
    shadowRoot.getElementById('roi-reset').addEventListener('click', async () => {
      roi = { ...DEFAULT_ROI };
      customSubPos = null;
      await saveLayoutForHost();
      syncOverlayGeometry();
      triggerImmediateCapture(true);
    });

    attachHostToFullscreenOrDoc();
  }

  function applySubtitleDecor() {
    if (!subBoxEl || !subTranslatedEl) return;

    const bgStyle = settings.bgStyle || 'dark';
    const opacity = bgStyle === 'none' ? 0 : Math.max(0, Math.min(100, Number(settings.bgOpacity ?? 78))) / 100;
    const radius = Math.max(0, Math.min(24, Number(settings.bgRadius ?? 8)));
    const bgColor = settings.bgColor || '#080a0e';

    if (bgStyle === 'none' || opacity <= 0.01) {
      subBoxEl.style.background = 'transparent';
      subBoxEl.style.border = 'none';
      subBoxEl.style.boxShadow = 'none';
      subBoxEl.style.backdropFilter = 'none';
      subBoxEl.style.padding = '2px 8px';
    } else if (bgStyle === 'glass') {
      subBoxEl.style.background = hexToRgba(bgColor, Math.min(opacity, 0.72));
      subBoxEl.style.border = '1px solid rgba(255, 255, 255, 0.18)';
      subBoxEl.style.boxShadow = '0 6px 24px rgba(0, 0, 0, 0.45)';
      subBoxEl.style.backdropFilter = 'blur(8px)';
      subBoxEl.style.padding = '6px 14px';
    } else if (bgStyle === 'solid') {
      subBoxEl.style.background = hexToRgba(bgColor, Math.max(opacity, 0.94));
      subBoxEl.style.border = '1px solid rgba(255, 255, 255, 0.08)';
      subBoxEl.style.boxShadow = '0 4px 16px rgba(0, 0, 0, 0.65)';
      subBoxEl.style.backdropFilter = 'none';
      subBoxEl.style.padding = '6px 16px';
    } else {
      // 'dark'
      subBoxEl.style.background = hexToRgba(bgColor, opacity);
      subBoxEl.style.border = '1px solid rgba(255, 255, 255, 0.10)';
      subBoxEl.style.boxShadow = '0 4px 16px rgba(0, 0, 0, 0.5)';
      subBoxEl.style.backdropFilter = 'none';
      subBoxEl.style.padding = '6px 14px';
    }
    subBoxEl.style.borderRadius = `${radius}px`;

    subTranslatedEl.style.fontSize = `${settings.fontSize || 24}px`;
    subTranslatedEl.style.color = settings.textColor || '#ffffff';

    const stroke = settings.strokeStyle || 'cinema';
    if (stroke === 'none') {
      subTranslatedEl.style.textShadow = 'none';
      subTranslatedEl.style.webkitTextStroke = '0px transparent';
    } else if (stroke === 'medium') {
      subTranslatedEl.style.webkitTextStroke = '0px transparent';
      subTranslatedEl.style.textShadow =
        '0 1px 3px rgba(0,0,0,0.95), 0 0 2px rgba(0,0,0,0.95), 1px 1px 0 rgba(0,0,0,0.85)';
    } else {
      // 'cinema': crisp 8-direction thick black outline + soft shadow (super legible with NO background!)
      subTranslatedEl.style.webkitTextStroke = '0.8px rgba(0,0,0,0.85)';
      subTranslatedEl.style.textShadow = [
        '-2px -2px 0 #000',
        '2px -2px 0 #000',
        '-2px 2px 0 #000',
        '2px 2px 0 #000',
        '0 -2px 0 #000',
        '0 2px 0 #000',
        '-2px 0 0 #000',
        '2px 0 0 #000',
        '0 3px 8px rgba(0,0,0,0.9)'
      ].join(', ');
    }
  }

  function attachHostToFullscreenOrDoc() {
    if (!shadowHost) return;
    const fsEl = document.fullscreenElement || document.webkitFullscreenElement;
    const targetParent = fsEl || document.documentElement;
    if (shadowHost.parentNode !== targetParent) {
      targetParent.appendChild(shadowHost);
    }
  }

  function showStatusPill(text, isWarn = false, autoHideMs = 0) {
    ensureOverlayUi();
    statusPill.textContent = text;
    statusPill.classList.toggle('warn', isWarn);
    statusPill.classList.add('show');
    syncOverlayGeometry();
    if (autoHideMs > 0) {
      setTimeout(() => {
        if (statusPill && statusPill.textContent === text) {
          statusPill.classList.remove('show');
        }
      }, autoHideMs);
    }
  }

  function hideStatusPill() {
    if (statusPill) statusPill.classList.remove('show');
  }

  function renderSubtitle(translated, original, dimmed = false) {
    ensureOverlayUi();
    applySubtitleDecor();

    if (!translated && !editRoiMode) {
      subWrap.classList.remove('visible', 'dimmed');
      return;
    }

    const displayText = translated || 'Mẫu phụ đề tiếng Việt — Kéo để đặt vị trí!';
    const displayOriginal = original || (editRoiMode ? 'Sample English hardsub line' : '');

    subTranslatedEl.textContent = displayText;
    if (settings.showOriginal && displayOriginal) {
      subOriginalEl.textContent = displayOriginal;
      subOriginalEl.classList.add('show');
    } else {
      subOriginalEl.classList.remove('show');
    }
    subWrap.classList.add('visible');
    subWrap.classList.toggle('dimmed', dimmed && !editRoiMode);
    subWrap.classList.toggle('editing', editRoiMode);
    syncOverlayGeometry();
  }

  function syncOverlayGeometry() {
    if (!shadowHost || !activeVideo) return;
    const vRect = getVideoContentRect(activeVideo);
    if (vRect.width < 50 || vRect.height < 50) {
      subWrap.classList.remove('visible');
      roiBoxEl.classList.remove('show');
      roiToolbarEl.classList.remove('show');
      return;
    }

    const roiLeft = vRect.left + roi.x * vRect.width;
    const roiTop = vRect.top + roi.y * vRect.height;
    const roiW = roi.w * vRect.width;
    const roiH = roi.h * vRect.height;

    subWrap.style.maxWidth = `${Math.round(vRect.width * 0.92)}px`;

    if (customSubPos) {
      // User-dragged custom position (normalized to video box so fullscreen scales perfectly!)
      const px = vRect.left + customSubPos.x * vRect.width;
      const pyBottom = vRect.top + customSubPos.y * vRect.height;
      const bottomFromViewport = window.innerHeight - pyBottom;
      subWrap.style.left = `${Math.round(px)}px`;
      subWrap.style.top = 'auto';
      subWrap.style.bottom = `${Math.max(8, Math.round(bottomFromViewport))}px`;
    } else {
      const centerX = vRect.left + vRect.width / 2;
      subWrap.style.left = `${Math.round(centerX)}px`;
      if (captureMode === 'tab' || !settings.coverOriginalInDirect) {
        const bottomFromViewport = window.innerHeight - (roiTop - 8);
        subWrap.style.top = 'auto';
        subWrap.style.bottom = `${Math.max(12, Math.round(bottomFromViewport))}px`;
      } else {
        const bottomFromViewport = window.innerHeight - (roiTop + roiH);
        subWrap.style.top = 'auto';
        subWrap.style.bottom = `${Math.max(8, Math.round(bottomFromViewport))}px`;
      }
    }

    statusPill.style.left = `${Math.max(12, Math.round(vRect.left + 14))}px`;
    statusPill.style.top = `${Math.max(12, Math.round(vRect.top + 14))}px`;

    if (editRoiMode) {
      roiBoxEl.classList.add('show');
      roiBoxEl.style.left = `${Math.round(roiLeft)}px`;
      roiBoxEl.style.top = `${Math.round(roiTop)}px`;
      roiBoxEl.style.width = `${Math.round(roiW)}px`;
      roiBoxEl.style.height = `${Math.round(roiH)}px`;

      roiToolbarEl.classList.add('show');
      roiToolbarEl.style.left = `${Math.max(12, Math.round(vRect.left + 14))}px`;
      roiToolbarEl.style.top = `${Math.max(12, Math.round(vRect.top + 14))}px`;
    } else {
      roiBoxEl.classList.remove('show');
      roiToolbarEl.classList.remove('show');
    }
  }

  function startLayoutLoop() {
    if (layoutRafId) return;
    const step = () => {
      if (!settings.enabled && !editRoiMode) {
        layoutRafId = null;
        return;
      }
      if (activeVideo) syncOverlayGeometry();
      layoutRafId = requestAnimationFrame(step);
    };
    layoutRafId = requestAnimationFrame(step);
  }

  function setupSubtitleDragHandlers() {
    let dragging = false;
    let startX = 0;
    let startY = 0;
    let startCenterPx = 0;
    let startBottomPx = 0;
    let startVRect = null;

    subWrap.addEventListener('pointerdown', (e) => {
      if (!activeVideo) return;
      e.preventDefault();
      e.stopPropagation();
      dragging = true;
      startX = e.clientX;
      startY = e.clientY;
      startVRect = getVideoContentRect(activeVideo);
      const wrapRect = subWrap.getBoundingClientRect();
      startCenterPx = wrapRect.left + wrapRect.width / 2;
      startBottomPx = wrapRect.bottom;
      subWrap.setPointerCapture(e.pointerId);
    });

    subWrap.addEventListener('pointermove', (e) => {
      if (!dragging || !startVRect || startVRect.width <= 0 || startVRect.height <= 0) return;
      e.preventDefault();
      const newCenterPx = startCenterPx + (e.clientX - startX);
      const newBottomPx = startBottomPx + (e.clientY - startY);
      const nx = Math.min(0.92, Math.max(0.08, (newCenterPx - startVRect.left) / startVRect.width));
      const ny = Math.min(0.98, Math.max(0.08, (newBottomPx - startVRect.top) / startVRect.height));
      customSubPos = {
        x: Number(nx.toFixed(4)),
        y: Number(ny.toFixed(4))
      };
      syncOverlayGeometry();
    });

    subWrap.addEventListener('pointerup', async (e) => {
      if (!dragging) return;
      dragging = false;
      try {
        subWrap.releasePointerCapture(e.pointerId);
      } catch (_) {}
      await saveLayoutForHost();
    });
  }

  function setupRoiDragHandlers() {
    let dragMode = null;
    let startX = 0;
    let startY = 0;
    let startRoi = null;
    let startVRect = null;

    roiBoxEl.addEventListener('pointerdown', (e) => {
      if (!activeVideo) return;
      e.preventDefault();
      e.stopPropagation();
      dragMode = e.target?.dataset?.handle || 'move';
      startX = e.clientX;
      startY = e.clientY;
      startRoi = { ...roi };
      startVRect = getVideoContentRect(activeVideo);
      roiBoxEl.setPointerCapture(e.pointerId);
    });

    roiBoxEl.addEventListener('pointermove', (e) => {
      if (!dragMode || !startVRect || startVRect.width <= 0 || startVRect.height <= 0) return;
      e.preventDefault();
      const dx = (e.clientX - startX) / startVRect.width;
      const dy = (e.clientY - startY) / startVRect.height;

      let { x, y, w, h } = startRoi;
      const minW = 0.15;
      const minH = 0.06;

      if (dragMode === 'move') {
        x = Math.min(1 - w, Math.max(0, x + dx));
        y = Math.min(1 - h, Math.max(0, y + dy));
      } else {
        if (dragMode.includes('w')) {
          const newX = Math.min(x + w - minW, Math.max(0, x + dx));
          w = w + (x - newX);
          x = newX;
        }
        if (dragMode.includes('e')) {
          w = Math.min(1 - x, Math.max(minW, w + dx));
        }
        if (dragMode.includes('n')) {
          const newY = Math.min(y + h - minH, Math.max(0, y + dy));
          h = h + (y - newY);
          y = newY;
        }
        if (dragMode.includes('s')) {
          h = Math.min(1 - y, Math.max(minH, h + dy));
        }
      }

      roi = {
        x: Number(x.toFixed(4)),
        y: Number(y.toFixed(4)),
        w: Number(w.toFixed(4)),
        h: Number(h.toFixed(4))
      };
      syncOverlayGeometry();
    });

    roiBoxEl.addEventListener('pointerup', async (e) => {
      if (!dragMode) return;
      dragMode = null;
      try {
        roiBoxEl.releasePointerCapture(e.pointerId);
      } catch (_) {}
      await saveLayoutForHost();
      lastDirectFingerprint = null;
      triggerImmediateCapture(true);
    });
  }

  async function saveLayoutForHost() {
    const host = location.hostname || 'default';
    const { roiByHost = {}, subPosByHost = {} } = await chrome.storage.local.get([
      'roiByHost',
      'subPosByHost'
    ]);
    roiByHost[host] = roi;
    if (customSubPos) {
      subPosByHost[host] = customSubPos;
    } else {
      delete subPosByHost[host];
    }
    await chrome.storage.local.set({ roiByHost, subPosByHost });
  }

  function setEditRoiMode(enabled) {
    editRoiMode = enabled;
    ensureOverlayUi();
    if (enabled && !activeVideo) {
      activeVideo = findBestVideo();
      if (activeVideo) attachVideoListeners(activeVideo);
    }
    renderSubtitle(lastDisplayedTranslated, lastDisplayedSource, false);
    syncOverlayGeometry();
    if (enabled) startLayoutLoop();
  }

  // =========================================================================
  // 6. Frame Diff & Capture Pipeline (Fast JPEG + Auto Tab Capture)
  // =========================================================================
  function computeDirectFingerprint(canvas) {
    diffCtx.drawImage(canvas, 0, 0, diffCanvas.width, diffCanvas.height);
    const data = diffCtx.getImageData(0, 0, diffCanvas.width, diffCanvas.height).data;
    const fp = new Uint8Array(diffCanvas.width * diffCanvas.height);
    for (let i = 0, p = 0; i < data.length; i += 4, p++) {
      const r = data[i];
      const g = data[i + 1];
      const b = data[i + 2];
      const lum = (r * 77 + g * 150 + b * 29) >> 8;
      const isBright = lum >= 182 || (r >= 185 && g >= 175 && b <= 135);
      fp[p] = isBright ? 255 : 0;
    }
    return fp;
  }

  function fingerprintDiffRatio(a, b) {
    if (!a || !b || a.length !== b.length) return 1.0;
    let changed = 0;
    for (let i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) changed++;
    }
    return changed / a.length;
  }

  function getVisibleControlBarTop(vRect) {
    const selectors = '.jw-controlbar, .jw-slider-time, .vjs-control-bar, .plyr__controls';
    let minTop = Infinity;
    for (const el of document.querySelectorAll(selectors)) {
      const style = getComputedStyle(el);
      if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) < 0.08) {
        continue;
      }
      const r = el.getBoundingClientRect();
      if (r.height < 8 || r.width < 80) continue;
      if (r.top > vRect.top + vRect.height * 0.5 && r.top < vRect.top + vRect.height) {
        if (r.top < minTop) minTop = r.top;
      }
    }
    return minTop;
  }

  function tryCaptureDirectJpeg(video, force) {
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    if (!vw || !vh) return { status: 'not-ready' };

    const sx = Math.max(0, Math.round(roi.x * vw));
    const sy = Math.max(0, Math.round(roi.y * vh));
    const sw = Math.min(vw - sx, Math.max(16, Math.round(roi.w * vw)));
    const sh = Math.min(vh - sy, Math.max(16, Math.round(roi.h * vh)));

    const scale = sw > 900 ? 900 / sw : 1;
    const dw = Math.max(16, Math.round(sw * scale));
    const dh = Math.max(16, Math.round(sh * scale));

    sampleCanvas.width = dw;
    sampleCanvas.height = dh;
    sampleCtx.drawImage(video, sx, sy, sw, sh, 0, 0, dw, dh);

    try {
      const fp = computeDirectFingerprint(sampleCanvas);
      const diff = fingerprintDiffRatio(lastDirectFingerprint, fp);
      if (!force && diff < 0.016) {
        return { status: 'unchanged' };
      }
      lastDirectFingerprint = fp;
      // JPEG encoding is ~5x faster than PNG and decodes in <1ms in Rust
      const dataUrl = sampleCanvas.toDataURL('image/jpeg', 0.86);
      const base64 = dataUrl.slice(dataUrl.indexOf(',') + 1);
      return { status: 'ok', base64, mimeType: 'image/jpeg' };
    } catch (err) {
      if (err?.name === 'SecurityError' || String(err).includes('Tainted')) {
        return { status: 'tainted' };
      }
      return { status: 'error', error: String(err) };
    }
  }

  async function finalizeTranslationAndRender(res, seq, isSeekForce) {
    if (seq < appliedSeq) return;
    appliedSeq = seq;

    if (!res || res.aborted || res.unchanged) return;

    if (res.needsCapture) {
      captureMode = 'tab';
      syncOverlayGeometry();
      showStatusPill(
        'Video chặn CORS — Bấm icon Extension trên thanh Chrome → Bật Dịch để vượt CORS',
        true
      );
      return;
    }

    if (!res.ok) {
      if (String(res.error || '').includes('Failed to fetch') || String(res.error || '').includes('offline')) {
        showStatusPill('Windows Helper chưa chạy! Hãy mở start-helper.bat', true);
      }
      return;
    }

    hideStatusPill();
    const source = (res.source || '').trim();
    if (!source) {
      emptyStreak++;
      if (isSeekForce || emptyStreak >= 2) {
        lastDisplayedSource = '';
        lastDisplayedTranslated = '';
        renderSubtitle('', '');
      }
      return;
    }

    emptyStreak = 0;
    let translated = (res.translated || '').trim();

    if (!translated && source) {
      if (localCache.has(source)) {
        translated = localCache.get(source);
      } else {
        const allowDl =
          settings.translateEngine === 'chrome-local' || settings.translateEngine === 'auto';
        const tr = await ensureChromeTranslator(allowDl);
        if (tr) {
          try {
            translated = (await tr.translate(source)).trim();
            if (translated) {
              localCache.set(source, translated);
              chrome.runtime.sendMessage({
                type: 'HELPER_CACHE_PUT',
                source,
                translated
              });
            }
          } catch (_) {}
        }
        if (!translated) {
          const fb = await chrome.runtime.sendMessage({
            type: 'HELPER_TRANSLATE_ONLY',
            payload: {
              text: source,
              engine: settings.translateEngine === 'gemini' ? 'gemini' : 'auto',
              target_lang: settings.targetLang,
              gemini_api_key: settings.geminiApiKey,
              gemini_model: settings.geminiModel
            }
          });
          translated = fb?.translated || source;
        }
      }
    }

    if (translated) {
      localCache.set(source, translated);
      if (localCache.size > 2000) {
        const firstKey = localCache.keys().next().value;
        localCache.delete(firstKey);
      }
      lastDisplayedSource = source;
      lastDisplayedTranslated = translated;
      renderSubtitle(translated, source, false);
    }
  }

  async function captureAndTranslate(force = false) {
    if (!settings.enabled || !activeVideo) return;
    if (!force && inFlight) return;
    if (activeVideo.readyState < 2) return;

    const seq = ++requestSeq;
    inFlight = true;

    let useChromeLocal = false;
    if (settings.translateEngine === 'chrome-local') {
      useChromeLocal = Boolean(await ensureChromeTranslator(true));
    } else if (settings.translateEngine === 'auto') {
      // Kick off on-device model initialization in background; use immediately once ready!
      if (chromeTranslatorState === 'ready') {
        useChromeLocal = true;
      } else if (chromeTranslatorState === 'unknown') {
        ensureChromeTranslator(true);
      }
    }

    const helperSettings = {
      translateMode: useChromeLocal ? 'ocr-only' : 'helper',
      engine: settings.translateEngine === 'gemini' ? 'gemini' : 'auto',
      targetLang: settings.targetLang || 'vi',
      geminiApiKey: settings.geminiApiKey || '',
      geminiModel: settings.geminiModel || 'gemini-2.5-flash-lite',
      highContrast: Boolean(settings.highContrast)
    };

    try {
      if (captureMode === 'direct') {
        const cap = tryCaptureDirectJpeg(activeVideo, force);
        if (cap.status === 'unchanged' || cap.status === 'not-ready') {
          return;
        }
        if (cap.status === 'tainted') {
          captureMode = 'tab';
          syncOverlayGeometry();
        } else if (cap.status === 'ok') {
          const res = await chrome.runtime.sendMessage({
            type: 'HELPER_OCR_TRANSLATE',
            payload: {
              ...helperSettings,
              imageBase64: cap.base64,
              mimeType: cap.mimeType,
              seq
            }
          });
          await finalizeTranslationAndRender(res, seq, force);
          return;
        } else {
          return;
        }
      }

      const vRect = getVideoContentRect(activeVideo);
      if (vRect.width < 50 || vRect.height < 50) return;

      const offset = await getFrameViewportOffset();
      const roiTopLocal = vRect.top + roi.y * vRect.height;
      let roiHeightLocal = roi.h * vRect.height;

      const ctrlTop = getVisibleControlBarTop(vRect);
      if (Number.isFinite(ctrlTop) && roiTopLocal + roiHeightLocal > ctrlTop - 4) {
        roiHeightLocal = Math.max(24, ctrlTop - 4 - roiTopLocal);
      }

      const absRect = {
        x: offset.x + vRect.left + roi.x * vRect.width,
        y: offset.y + roiTopLocal,
        width: roi.w * vRect.width,
        height: roiHeightLocal
      };

      const res = await chrome.runtime.sendMessage({
        type: 'CAPTURE_TAB_ROI_AND_OCR',
        payload: {
          rect: absRect,
          viewport: { width: offset.topW, height: offset.topH },
          force,
          settings: helperSettings,
          seq
        }
      });
      await finalizeTranslationAndRender(res, seq, force);
    } catch (_) {
    } finally {
      inFlight = false;
    }
  }

  function triggerImmediateCapture(force = true) {
    if (!settings.enabled || !activeVideo) return;
    lastDirectFingerprint = null;
    captureAndTranslate(force);
  }

  // =========================================================================
  // 7. Video Event Binding (Ultra-fast Seek Support!)
  // =========================================================================
  const boundVideos = new WeakSet();

  function attachVideoListeners(video) {
    if (!video || boundVideos.has(video)) return;
    boundVideos.add(video);

    video.addEventListener('seeking', () => {
      if (!settings.enabled || video !== activeVideo) return;
      requestSeq++;
      lastDirectFingerprint = null;
      if (lastDisplayedTranslated) {
        renderSubtitle(lastDisplayedTranslated, lastDisplayedSource, true);
      }
    });

    video.addEventListener('seeked', () => {
      if (!settings.enabled || video !== activeVideo) return;
      clearTimeout(seekTimer);
      seekTimer = setTimeout(() => {
        triggerImmediateCapture(true);
      }, 50);
    });

    video.addEventListener('play', () => {
      if (!settings.enabled || video !== activeVideo) return;
      triggerImmediateCapture(true);
    });

    video.addEventListener('loadeddata', () => {
      if (!settings.enabled || video !== activeVideo) return;
      captureMode = 'direct';
      triggerImmediateCapture(true);
    });
  }

  function startScanner() {
    stopScanner();
    activeVideo = findBestVideo();
    if (activeVideo) {
      attachVideoListeners(activeVideo);
      ensureOverlayUi();
      startLayoutLoop();
      triggerImmediateCapture(true);
    }

    const interval = Math.max(80, Math.min(800, Number(settings.scanIntervalMs) || 120));
    pollTimer = setInterval(() => {
      if (!settings.enabled) return;

      if (!activeVideo || !activeVideo.isConnected) {
        const found = findBestVideo();
        if (found) {
          activeVideo = found;
          captureMode = 'direct';
          attachVideoListeners(activeVideo);
          ensureOverlayUi();
          startLayoutLoop();
          triggerImmediateCapture(true);
        }
        return;
      }

      if (!activeVideo.paused && !activeVideo.ended) {
        captureAndTranslate(false);
      }
    }, interval);
  }

  function stopScanner() {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    clearTimeout(seekTimer);
    requestSeq++;
    lastDirectFingerprint = null;
    lastDisplayedSource = '';
    lastDisplayedTranslated = '';
    if (subWrap && !editRoiMode) subWrap.classList.remove('visible', 'dimmed');
    hideStatusPill();
  }

  document.addEventListener('fullscreenchange', () => {
    attachHostToFullscreenOrDoc();
    syncOverlayGeometry();
    if (settings.enabled) {
      setTimeout(() => triggerImmediateCapture(true), 120);
    }
  });
  document.addEventListener('webkitfullscreenchange', () => {
    attachHostToFullscreenOrDoc();
    syncOverlayGeometry();
  });
  window.addEventListener('resize', () => syncOverlayGeometry(), { passive: true });

  document.addEventListener('keydown', async (e) => {
    if (!e.altKey || e.ctrlKey || e.metaKey) return;
    const key = e.key.toLowerCase();
    if (key === 's') {
      e.preventDefault();
      settings.enabled = !settings.enabled;
      await chrome.storage.local.set({ settings });
      if (settings.enabled) {
        startScanner();
        showStatusPill('Đã BẬT dịch phụ đề (Alt+S)', false, 1600);
      } else {
        stopScanner();
      }
    } else if (key === 'r') {
      e.preventDefault();
      setEditRoiMode(!editRoiMode);
    }
  });

  // =========================================================================
  // 8. Messaging with Popup & Storage Sync
  // =========================================================================
  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    (async () => {
      switch (msg?.type) {
        case 'CONTENT_PING': {
          const vid = findBestVideo();
          if (!vid && window === window.top && document.querySelector('iframe')) {
            await new Promise((r) => setTimeout(r, 70));
          }
          const finalVid = findBestVideo();
          sendResponse({
            ok: true,
            hasVideo: Boolean(finalVid),
            isJwPlayer: Boolean(finalVid?.classList.contains('jw-video')),
            captureMode,
            enabled: settings.enabled,
            editRoiMode,
            chromeOfflineReady: chromeTranslatorState === 'ready'
          });
          break;
        }
        case 'CONTENT_APPLY_SETTINGS': {
          const prevEnabled = settings.enabled;
          const prevInterval = settings.scanIntervalMs;
          const prevContrast = settings.highContrast;
          const prevEngine = settings.translateEngine;
          settings = { ...DEFAULT_SETTINGS, ...msg.settings };
          if (msg.captureMode === 'tab') {
            captureMode = 'tab';
          }
          applySubtitleDecor();
          if (settings.enabled) {
            if (!prevEnabled || prevInterval !== settings.scanIntervalMs) {
              startScanner();
            } else {
              renderSubtitle(lastDisplayedTranslated, lastDisplayedSource, false);
              syncOverlayGeometry();
              if (prevContrast !== settings.highContrast || prevEngine !== settings.translateEngine) {
                triggerImmediateCapture(true);
              }
            }
          } else {
            stopScanner();
            if (editRoiMode) {
              renderSubtitle('', '', false);
            }
          }
          sendResponse({ ok: true, hasVideo: Boolean(activeVideo || findBestVideo()), captureMode });
          break;
        }
        case 'CONTENT_TOGGLE_ROI': {
          const vid = activeVideo || findBestVideo();
          if (!vid) return;
          setEditRoiMode(typeof msg.enabled === 'boolean' ? msg.enabled : !editRoiMode);
          sendResponse({ ok: true, editRoiMode });
          break;
        }
        case 'CONTENT_RESET_ROI': {
          roi = { ...DEFAULT_ROI };
          customSubPos = null;
          await saveLayoutForHost();
          if (activeVideo || findBestVideo()) {
            syncOverlayGeometry();
            triggerImmediateCapture(true);
          }
          sendResponse({ ok: true });
          break;
        }
        default:
          sendResponse({ ok: false });
      }
    })();
    return true;
  });

  async function init() {
    const host = location.hostname || 'default';
    const stored = await chrome.storage.local.get(['settings', 'roiByHost', 'subPosByHost']);
    if (stored.settings) {
      settings = { ...DEFAULT_SETTINGS, ...stored.settings };
    }
    if (stored.roiByHost?.[host]) {
      roi = { ...DEFAULT_ROI, ...stored.roiByHost[host] };
    }
    if (stored.subPosByHost?.[host]) {
      customSubPos = stored.subPosByHost[host];
    }
    if (settings.enabled) {
      startScanner();
    }
  }

  init();
})();
