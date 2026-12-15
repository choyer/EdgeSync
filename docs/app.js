(() => {
  "use strict";

  // -------------------------------------------------------------------------
  // 1. Light / Dark Theme Toggle (defaults to sleek dark to frame app UI)
  // -------------------------------------------------------------------------
  const root = document.documentElement;
  const themeBtn = document.getElementById("theme-toggle");
  const sunIcon = document.getElementById("theme-icon-sun");
  const moonIcon = document.getElementById("theme-icon-moon");

  function applyTheme(mode) {
    root.setAttribute("data-theme", mode);
    if (sunIcon && moonIcon) {
      sunIcon.hidden = mode === "light";
      moonIcon.hidden = mode !== "light";
    }
  }

  try {
    const saved = localStorage.getItem("edgesync-site-theme");
    if (saved === "light" || saved === "dark") {
      applyTheme(saved);
    }
  } catch {
    // Ignore storage access errors in private contexts.
  }

  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const next = root.getAttribute("data-theme") === "light" ? "dark" : "light";
      applyTheme(next);
      try {
        localStorage.setItem("edgesync-site-theme", next);
      } catch {
        // Ignore storage errors.
      }
    });
  }

  // -------------------------------------------------------------------------
  // 2. Interactive Visual App Tour Tabs
  // -------------------------------------------------------------------------
  const tourMedia = {
    activities: {
      src: "screenshots/activities.png",
      alt: "EdgeSync Activities view showing connected Garmin Edge 500, Monthly and Year-to-Date totals, and activity sync statuses",
      caption: "Activities & Dashboard — live Garmin Edge telemetry, Monthly & YTD totals, and status filters.",
      width: 1710,
      height: 1110,
    },
    editor: {
      src: "screenshots/activity-editor.png",
      alt: "EdgeSync Edit Activity Details sheet showing ride stats grid, sport icon picker, and Garmin and Strava equipment selectors",
      caption: "Pre-Sync Activity Editor — name rides, pick cycling disciplines, and assign Garmin & Strava bikes before uploading.",
      width: 1710,
      height: 1110,
    },
    analysis: {
      src: "screenshots/activity-analysis.png",
      alt: "EdgeSync Analysis tab showing a GPS cycling route on OpenStreetMap tiles above an interactive speed and elevation chart",
      caption: "Maps, Charts & GPX Export — explore your GPS route over OpenStreetMap or CyclOSM tiles with synced telemetry scrubbing.",
      width: 1710,
      height: 1110,
    },
    settings: {
      src: "screenshots/settings.png",
      alt: "EdgeSync Settings screen showing auto-sync toggles, Omarchy live theme controls, Garmin Connect profile card, and Strava settings",
      caption: "Settings & Live Themes — hands-free auto-sync, Omarchy desktop themes, 1Password sign-in, and Strava integration.",
      width: 1710,
      height: 1230,
    },
  };

  const tabs = Array.from(document.querySelectorAll(".tour-tab"));
  const panels = Array.from(document.querySelectorAll(".tour-panel"));
  const tourImage = document.getElementById("tour-image");
  const tourFrame = document.getElementById("tour-frame");

  function activateTour(key) {
    const media = tourMedia[key];
    if (!media) return;

    tabs.forEach((tab) => {
      const selected = tab.dataset.tourKey === key;
      tab.setAttribute("aria-selected", selected ? "true" : "false");
      tab.tabIndex = selected ? 0 : -1;
    });

    panels.forEach((panel) => {
      panel.classList.toggle("active", panel.id === `panel-${key}`);
    });

    if (tourImage) {
      tourImage.src = media.src;
      tourImage.alt = media.alt;
      tourImage.width = media.width;
      tourImage.height = media.height;
    }

    if (tourFrame) {
      tourFrame.dataset.lightboxSrc = media.src;
      tourFrame.dataset.lightboxCaption = media.caption;
    }
  }

  tabs.forEach((tab, idx) => {
    tab.addEventListener("click", () => activateTour(tab.dataset.tourKey));
    tab.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
      e.preventDefault();
      const nextIdx =
        e.key === "ArrowRight"
          ? (idx + 1) % tabs.length
          : (idx - 1 + tabs.length) % tabs.length;
      tabs[nextIdx].focus();
      activateTour(tabs[nextIdx].dataset.tourKey);
    });
  });

  // -------------------------------------------------------------------------
  // 3. Screenshot Lightbox (Hero + Tour frames)
  // -------------------------------------------------------------------------
  const lightbox = document.getElementById("lightbox");
  const lightboxImg = document.getElementById("lightbox-img");
  const lightboxCaption = document.getElementById("lightbox-caption");
  const lightboxClose = document.getElementById("lightbox-close");
  let lastTrigger = null;

  function openLightbox(src, alt, caption, trigger) {
    if (!lightbox || !lightboxImg || !lightboxCaption) return;
    lastTrigger = trigger || null;
    lightboxImg.src = src;
    lightboxImg.alt = alt || caption || "EdgeSync screenshot";
    lightboxCaption.textContent = caption || "";
    lightbox.classList.add("open");
    document.body.style.overflow = "hidden";
    if (lightboxClose) lightboxClose.focus();
  }

  function closeLightbox() {
    if (!lightbox) return;
    lightbox.classList.remove("open");
    document.body.style.overflow = "";
    if (lastTrigger) {
      lastTrigger.focus();
      lastTrigger = null;
    }
  }

  document.querySelectorAll(".zoomable").forEach((el) => {
    const triggerOpen = () => {
      const img = el.querySelector("img");
      const src = el.dataset.lightboxSrc || (img ? img.src : "");
      const caption = el.dataset.lightboxCaption || "";
      const alt = img ? img.alt : caption;
      if (src) openLightbox(src, alt, caption, el);
    };
    el.addEventListener("click", triggerOpen);
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        triggerOpen();
      }
    });
  });

  if (lightboxClose) {
    lightboxClose.addEventListener("click", closeLightbox);
  }
  if (lightbox) {
    lightbox.addEventListener("click", (e) => {
      if (e.target === lightbox) closeLightbox();
    });
  }
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && lightbox && lightbox.classList.contains("open")) {
      closeLightbox();
    }
  });

  // -------------------------------------------------------------------------
  // 4. Copy-to-Clipboard Buttons for Install Commands
  // -------------------------------------------------------------------------
  document.querySelectorAll(".copy-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const targetId = btn.dataset.copyTarget;
      const codeEl = targetId ? document.getElementById(targetId) : null;
      if (!codeEl) return;

      const text = codeEl.textContent.trim();
      const label = btn.querySelector("span");
      const original = label ? label.textContent : "Copy";

      try {
        await navigator.clipboard.writeText(text);
        btn.classList.add("copied");
        if (label) label.textContent = "Copied!";
        setTimeout(() => {
          btn.classList.remove("copied");
          if (label) label.textContent = original;
        }, 1800);
      } catch {
        // Fallback selection if Clipboard API is unavailable on file://
        const range = document.createRange();
        range.selectNodeContents(codeEl);
        const sel = window.getSelection();
        if (sel) {
          sel.removeAllRanges();
          sel.addRange(range);
        }
      }
    });
  });
})();
