/* ============================================================
   Pawch Agent 官网 — 交互
   1. 顶栏（进度 / 自动收起 / 当前章节）  2. 滚动揭示  3. 左右切换
   ============================================================ */
(function () {
  "use strict";

  var reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var LITE = document.documentElement.classList.contains("lite");

  /* ---------- 1. 顶栏 ---------- */
  var nav = document.getElementById("nav");
  var navToggle = document.getElementById("navToggle");
  var navLinks = document.getElementById("navLinks");
  var navProgress = document.getElementById("navProgress");
  var lastY = window.scrollY;
  var downAcc = 0;
  var upAcc = 0;
  var docMax = 1;
  var navRaf = 0;

  function measure() {
    docMax = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
  }

  function paintNav() {
    navRaf = 0;
    if (!nav) return;
    var y = window.scrollY;
    nav.classList.toggle("scrolled", y > 8);

    if (navProgress) {
      var pct = Math.min(1, Math.max(0, y / docMax));
      navProgress.style.width = (pct * 100).toFixed(2) + "%";
    }

    if (y > lastY) {
      downAcc += y - lastY;
      upAcc = 0;
    } else if (y < lastY) {
      upAcc += lastY - y;
      downAcc = 0;
    }

    if (!nav.classList.contains("open")) {
      if (downAcc > 180 && y > 560) nav.classList.add("nav-hidden");
      else if (upAcc > 48 || y < 140) nav.classList.remove("nav-hidden");
    }
    lastY = y;
  }

  function onScrollNav() {
    if (!navRaf) navRaf = requestAnimationFrame(paintNav);
  }

  measure();
  paintNav();
  window.addEventListener("load", measure);
  window.addEventListener("scroll", onScrollNav, { passive: true });
  window.addEventListener("resize", function () {
    measure();
    onScrollNav();
  }, { passive: true });

  if (navToggle && nav) {
    function closeMobileNav() {
      if (!nav.classList.contains("open")) return;
      nav.classList.remove("open");
      navToggle.setAttribute("aria-expanded", "false");
      navToggle.setAttribute("aria-label", "展开菜单");
    }
    navToggle.addEventListener("click", function () {
      var open = nav.classList.toggle("open");
      nav.classList.remove("nav-hidden");
      navToggle.setAttribute("aria-expanded", open ? "true" : "false");
      navToggle.setAttribute("aria-label", open ? "收起菜单" : "展开菜单");
    });
    if (navLinks) {
      navLinks.addEventListener("click", function (e) {
        if (e.target.closest("a")) closeMobileNav();
      });
    }
    document.addEventListener("click", function (e) {
      if (nav.classList.contains("open") && !nav.contains(e.target)) {
        closeMobileNav();
      }
    });
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape") closeMobileNav();
    });
  }

  var sectionLinks = [];
  if (navLinks) {
    navLinks.querySelectorAll('a[href^="#"]').forEach(function (link) {
      var target = document.getElementById(link.getAttribute("href").slice(1));
      if (target) sectionLinks.push({ link: link, target: target });
    });
  }
  if (sectionLinks.length) {
    var activeRaf = 0;
    function paintActive() {
      activeRaf = 0;
      var probe = window.innerHeight * 0.32;
      var current = null;
      sectionLinks.forEach(function (s) {
        if (s.target.getBoundingClientRect().top <= probe) current = s;
      });
      sectionLinks.forEach(function (s) {
        s.link.classList.toggle("active", s === current);
      });
    }
    window.addEventListener("scroll", function () {
      if (!activeRaf) activeRaf = requestAnimationFrame(paintActive);
    }, { passive: true });
    paintActive();
  }

  /* ---------- 2. 滚动揭示 ---------- */
  var revealEls = document.querySelectorAll(".reveal");
  if (!reduceMotion && "IntersectionObserver" in window) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          entry.target.classList.add("in");
          io.unobserve(entry.target);
        }
      });
    }, { threshold: 0.12, rootMargin: "0px 0px -36px 0px" });
    revealEls.forEach(function (el) { io.observe(el); });
  } else {
    revealEls.forEach(function (el) { el.classList.add("in"); });
  }

  /* ---------- 3. 左右切换 ---------- */
  function initCarousel(root) {
    var viewport = root.querySelector(".car-viewport");
    var track = root.querySelector(".car-track");
    var dotsWrap = root.querySelector(".car-dots");
    var cur = root.querySelector("[data-car-cur]");
    var total = root.querySelector("[data-car-total]");
    var prev = root.querySelector("[data-car-prev]");
    var next = root.querySelector("[data-car-next]");
    if (!viewport || !track) return;

    var slides = Array.prototype.slice.call(track.children);
    var n = slides.length;
    if (!n) return;

    var index = 0;
    var dragging = false;
    var moved = false;
    var pid = null;
    var startX = 0;
    var startY = 0;
    var dx = 0;
    var lastX = 0;
    var lastT = 0;
    var velocity = 0;

    if (total) total.textContent = String(n).padStart(2, "0");

    var dots = [];
    if (dotsWrap) {
      dots = slides.map(function (_, i) {
        var b = document.createElement("button");
        b.type = "button";
        b.setAttribute("aria-label", "切换到第 " + (i + 1) + " 项");
        b.addEventListener("click", function () { go(i); });
        dotsWrap.appendChild(b);
        return b;
      });
    }

    function paint(animate) {
      track.style.transition = animate
        ? "transform .8s cubic-bezier(.22,1.22,.36,1)"
        : "none";
      track.style.transform = "translate3d(" + (-index * 100) + "%,0,0)";
      if (cur) cur.textContent = String(index + 1).padStart(2, "0");
      dots.forEach(function (d, i) { d.classList.toggle("on", i === index); });
      if (prev) prev.disabled = index === 0;
      if (next) next.disabled = index === n - 1;
      viewport.classList.toggle("at-start", index === 0);
      viewport.classList.toggle("at-end", index === n - 1);
    }

    function go(i) {
      index = Math.max(0, Math.min(n - 1, i));
      paint(true);
    }

    if (prev) prev.addEventListener("click", function () { go(index - 1); });
    if (next) next.addEventListener("click", function () { go(index + 1); });

    viewport.addEventListener("pointerdown", function (e) {
      if (e.pointerType === "mouse" && e.button !== 0) return;
      dragging = true;
      moved = false;
      pid = e.pointerId;
      startX = e.clientX;
      startY = e.clientY;
      lastX = e.clientX;
      lastT = performance.now();
      dx = 0;
      velocity = 0;
      viewport.classList.add("grabbing");
      track.style.transition = "none";
      if (viewport.setPointerCapture) {
        try { viewport.setPointerCapture(pid); } catch (err) {}
      }
    });

    viewport.addEventListener("pointermove", function (e) {
      if (!dragging || e.pointerId !== pid) return;
      var raw = e.clientX - startX;
      var dy = e.clientY - startY;
      if (!moved) {
        if (Math.abs(raw) < 6) return;
        if (Math.abs(raw) <= Math.abs(dy)) { endDrag(e); return; }
        moved = true;
      }
      var d = raw;
      if ((index === 0 && d > 0) || (index === n - 1 && d < 0)) d *= 0.3;
      dx = d;
      var now = performance.now();
      if (now - lastT > 12) {
        velocity = (e.clientX - lastX) / (now - lastT);
        lastX = e.clientX;
        lastT = now;
      }
      track.style.transform =
        "translate3d(calc(" + (-index * 100) + "% + " + dx + "px),0,0)";
    }, { passive: true });

    function endDrag(e) {
      if (!dragging) return;
      dragging = false;
      viewport.classList.remove("grabbing");
      if (pid !== null && viewport.releasePointerCapture) {
        try { viewport.releasePointerCapture(pid); } catch (err) {}
      }
      pid = null;
      if (!moved) return;
      var w = viewport.clientWidth || 1;
      var target = index;
      if (dx < -w * 0.16 || velocity < -0.45) target = index + 1;
      else if (dx > w * 0.16 || velocity > 0.45) target = index - 1;
      index = Math.max(0, Math.min(n - 1, target));
      paint(true);
      window.setTimeout(function () { moved = false; }, 80);
    }

    viewport.addEventListener("pointerup", endDrag);
    viewport.addEventListener("pointercancel", endDrag);

    /* 键盘：左右键切换 */
    viewport.tabIndex = 0;
    viewport.addEventListener("keydown", function (e) {
      if (e.key === "ArrowLeft") { e.preventDefault(); go(index - 1); }
      else if (e.key === "ArrowRight") { e.preventDefault(); go(index + 1); }
    });

    track.addEventListener("dragstart", function (e) { e.preventDefault(); });
    root.addEventListener("click", function (e) {
      if (moved) {
        e.preventDefault();
        e.stopPropagation();
      }
    }, true);

    var rt = 0;
    window.addEventListener("resize", function () {
      clearTimeout(rt);
      rt = setTimeout(function () { paint(false); }, 140);
    }, { passive: true });

    paint(false);
  }

  document.querySelectorAll("[data-carousel]").forEach(initCarousel);

  /* ---------- 3b. 界面预览：横向滚动卡片 ---------- */
  function initShotStrip(strip) {
    if (!strip) return;
    var wrap = strip.closest ? strip.closest(".shot-strip-wrap") : strip.parentElement;
    var prev = wrap ? wrap.querySelector("[data-strip-prev]") : null;
    var next = wrap ? wrap.querySelector("[data-strip-next]") : null;
    var bar = wrap ? wrap.querySelector(".shot-progress i") : null;
    var cards = Array.prototype.slice.call(strip.children);
    if (!cards.length) return;

    /* 自动横向漂移：到两头停一下再反向，拖拽/滚轮/箭头操作时暂停 */
    var AUTO_SPEED = 34; // px/s
    var autoTicker = 0;
    var autoDir = 1;
    var autoInView = false;
    var autoDown = false;
    var autoResumeAt = 0;
    var autoTimer = 0;
    var autoLast = 0;

    function canAuto() {
      return !LITE && autoInView && !document.hidden && !autoDown &&
        performance.now() >= autoResumeAt && maxScroll() > 4;
    }

    function stopAuto() {
      if (autoTicker) { clearInterval(autoTicker); autoTicker = 0; }
      autoLast = 0;
    }

    function startAuto() {
      if (autoTicker) return;
      if (!canAuto()) {
        // 只差暂停时间没到：补一个定时器，避免短暂停盖掉长暂停后不再恢复
        if (autoInView && !document.hidden && !autoDown &&
            autoResumeAt > performance.now() && !autoTimer) {
          autoTimer = setTimeout(function () {
            autoTimer = 0;
            startAuto();
          }, autoResumeAt - performance.now() + 40);
        }
        return;
      }
      autoLast = 0;
      autoTicker = setInterval(autoTick, 40);
    }

    function pauseAuto(ms) {
      if (ms) autoResumeAt = Math.max(autoResumeAt, performance.now() + ms);
      stopAuto();
      if (autoTimer) { clearTimeout(autoTimer); autoTimer = 0; }
      if (ms) startAuto();
    }

    function autoTick() {
      if (!canAuto()) { stopAuto(); return; }
      var now = performance.now();
      if (!autoLast) autoLast = now;
      var dt = Math.min(0.15, (now - autoLast) / 1000);
      autoLast = now;
      var max = maxScroll();
      if (max <= 4) { stopAuto(); return; }
      var pos = strip.scrollLeft + autoDir * AUTO_SPEED * dt;
      if (autoDir > 0 && pos >= max) {
        strip.scrollLeft = max;
        autoDir = -1;
        pauseAuto(1200);
        return;
      }
      if (autoDir < 0 && pos <= 0) {
        strip.scrollLeft = 0;
        autoDir = 1;
        pauseAuto(1200);
        return;
      }
      strip.scrollLeft = pos;
    }

    function maxScroll() {
      return Math.max(0, strip.scrollWidth - strip.clientWidth);
    }

    function paint() {
      var max = maxScroll();
      if (prev) prev.disabled = strip.scrollLeft <= 2;
      if (next) next.disabled = strip.scrollLeft >= max - 2;
      if (wrap) {
        wrap.classList.toggle("at-start", strip.scrollLeft <= 2 || max <= 4);
        wrap.classList.toggle("at-end", strip.scrollLeft >= max - 2 || max <= 4);
      }
      // 只给完整露出的卡片显示标题；手机上比视口还宽的卡片，靠左停住时也显示
      var viewL = strip.scrollLeft;
      var viewR = viewL + strip.clientWidth;
      for (var ci = 0; ci < cards.length; ci++) {
        var card = cards[ci];
        var cl = card.offsetLeft;
        var cr = cl + card.offsetWidth;
        var full = cl >= viewL - 12 && cr <= viewR + 12;
        var wideActive = card.offsetWidth > strip.clientWidth && cl <= viewL + 60;
        card.classList.toggle("cap-out", !(full || wideActive));
      }
      if (bar) {
        var total = strip.scrollWidth || 1;
        var thumb = Math.max(0.12, Math.min(1, strip.clientWidth / total));
        var p = max > 0 ? strip.scrollLeft / max : 0;
        bar.style.width = (thumb * 100).toFixed(2) + "%";
        var shift = thumb >= 1 ? 0 : (p * (1 - thumb) / thumb) * 100;
        bar.style.transform = "translateX(" + shift.toFixed(2) + "%)";
      }
    }

    function go(dir) {
      var x = strip.scrollLeft;
      var target = null;
      var i;
      var base = cards[0].offsetLeft;
      autoDir = dir;
      pauseAuto(4200);
      if (dir > 0) {
        for (i = 0; i < cards.length; i++) {
          if (cards[i].offsetLeft > x + 4) { target = cards[i]; break; }
        }
        strip.scrollTo({
          left: target ? target.offsetLeft - base : maxScroll(),
          behavior: reduceMotion ? "auto" : "smooth",
        });
      } else {
        for (i = 0; i < cards.length; i++) {
          if (cards[i].offsetLeft < x - 4) target = cards[i];
        }
        strip.scrollTo({
          left: target ? target.offsetLeft - base : 0,
          behavior: reduceMotion ? "auto" : "smooth",
        });
      }
      // 平滑滚动结束不一定再补一次 scroll 事件，进度与箭头状态兜底刷新
      requestAnimationFrame(paint);
      setTimeout(paint, 650);
    }

    if (prev) prev.addEventListener("click", function () { go(-1); });
    if (next) next.addEventListener("click", function () { go(1); });
    strip.addEventListener("scroll", paint, { passive: true });
    window.addEventListener("resize", function () { paint(); startAuto(); }, { passive: true });
    window.addEventListener("load", paint);

    /* 鼠标拖拽横滑；触屏交给原生滚动 */
    var down = false;
    var moved = false;
    var pid = null;
    var startX = 0;
    var startScroll = 0;

    strip.addEventListener("wheel", function () { pauseAuto(2600); }, { passive: true });

    strip.addEventListener("pointerdown", function (e) {
      autoDown = true;
      pauseAuto(0);
      if (e.pointerType !== "mouse" || e.button !== 0) return;
      down = true;
      moved = false;
      pid = e.pointerId;
      startX = e.clientX;
      startScroll = strip.scrollLeft;
      strip.classList.add("dragging");
      if (strip.setPointerCapture) {
        try { strip.setPointerCapture(pid); } catch (err) {}
      }
    });

    strip.addEventListener("pointermove", function (e) {
      if (!down || e.pointerId !== pid) return;
      var dx = e.clientX - startX;
      if (Math.abs(dx) > 5) moved = true;
      strip.scrollLeft = startScroll - dx;
    });

    function endDrag(e) {
      if (!down) return;
      down = false;
      strip.classList.remove("dragging");
      if (pid !== null && strip.releasePointerCapture) {
        try { strip.releasePointerCapture(pid); } catch (err) {}
      }
      pid = null;
    }

    strip.addEventListener("pointerup", endDrag);
    strip.addEventListener("pointercancel", endDrag);
    function releaseAuto() {
      if (!autoDown) return;
      autoDown = false;
      pauseAuto(3000);
    }
    window.addEventListener("pointerup", releaseAuto);
    window.addEventListener("pointercancel", releaseAuto);
    strip.addEventListener("click", function (e) {
      if (moved) {
        e.preventDefault();
        e.stopPropagation();
        moved = false;
      }
    }, true);
    strip.addEventListener("dragstart", function (e) { e.preventDefault(); });
    strip.addEventListener("keydown", function (e) {
      if (e.key === "ArrowRight") { e.preventDefault(); go(1); }
      else if (e.key === "ArrowLeft") { e.preventDefault(); go(-1); }
    });

    if ("IntersectionObserver" in window) {
      var autoIO = new IntersectionObserver(function (entries) {
        autoInView = entries[0].isIntersecting;
        if (autoInView) startAuto();
        else pauseAuto(0);
      }, { threshold: 0.08 });
      autoIO.observe(strip);
    } else {
      autoInView = true;
      startAuto();
    }
    document.addEventListener("visibilitychange", function () {
      if (document.hidden) pauseAuto(0);
      else startAuto();
    });

    paint();
  }

  document.querySelectorAll(".shot-strip").forEach(function (el) { initShotStrip(el); });

  /* ---------- 2d. 演示素材：深色/浅色界面切换（界面预览 / 特色功能各自一个开关） ---------- */
  document.querySelectorAll(".shot-strip-wrap").forEach(function (wrap) {
    var section = wrap.closest("section");
    var scope = section || wrap;
    var key = "pawchSiteUiTheme:" + (scope.id || "demo");
    var sw = scope.querySelector(".ui-switch");
    var btns = scope.querySelectorAll("[data-ui-theme]");
    var theme = "dark";
    try {
      theme = localStorage.getItem(key) === "light" ? "light" : "dark";
    } catch (e) {}

    function apply(next, silent) {
      theme = next === "light" ? "light" : "dark";
      scope.querySelectorAll("[data-dark-src]").forEach(function (el) {
        var src = el.getAttribute("data-" + theme + "-src");
        if (!src) return;
        if (el.tagName === "VIDEO") {
          var poster = el.getAttribute("data-" + theme + "-poster");
          if (poster) el.setAttribute("poster", poster);
          if (el.getAttribute("src") !== src) {
            el.setAttribute("src", src);
            el.load();
            var box = el.getBoundingClientRect();
            var near = box.top < window.innerHeight + 200 && box.bottom > -200;
            if (!silent && !LITE && near) {
              var p = el.play();
              if (p && p.catch) p.catch(function () {});
            }
          }
        } else if (el.getAttribute("src") !== src) {
          el.setAttribute("src", src);
        }
      });
      scope.querySelectorAll(".shot[data-ar-dark]").forEach(function (fig) {
        var ar = fig.getAttribute("data-ar-" + theme);
        if (ar) fig.style.setProperty("--ar", ar);
      });
      if (sw) sw.setAttribute("data-active", theme);
      btns.forEach(function (btn) {
        var on = btn.getAttribute("data-ui-theme") === theme;
        btn.classList.toggle("is-on", on);
        btn.setAttribute("aria-pressed", on ? "true" : "false");
      });
    }

    btns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        apply(btn.getAttribute("data-ui-theme"));
        try { localStorage.setItem(key, theme); } catch (e) {}
      });
    });
    apply(theme, true);
  });

  /* ---------- 3c. 文档目录：手机版折叠 ---------- */
  var tocToggle = document.querySelector(".toc-toggle");
  if (tocToggle) {
    var tocRoot = tocToggle.closest(".doc-toc");
    tocToggle.addEventListener("click", function () {
      if (!tocRoot) return;
      var open = tocRoot.classList.toggle("open");
      tocToggle.setAttribute("aria-expanded", open ? "true" : "false");
    });
    if (tocRoot) {
      tocRoot.querySelectorAll(".toc-links a").forEach(function (a) {
        a.addEventListener("click", function () {
          tocRoot.classList.remove("open");
          tocToggle.setAttribute("aria-expanded", "false");
        });
      });
    }
  }

  /* ---------- 4. 文档页目录高亮（左右两栏共用） ---------- */
  var tocLinks = document.querySelectorAll(".doc-toc a[href^='#']");
  if (tocLinks.length) {
    var tocIds = [];
    tocLinks.forEach(function (l) {
      var id = l.getAttribute("href").slice(1);
      if (tocIds.indexOf(id) < 0) tocIds.push(id);
    });
    var tocSections = [];
    tocIds.forEach(function (id) {
      var el = document.getElementById(id);
      if (el) tocSections.push(el);
    });
    if (tocSections.length) {
      var tocRaf = 0;
      function paintToc() {
        tocRaf = 0;
        var probe = window.innerHeight * 0.32;
        var current = tocSections[0];
        tocSections.forEach(function (sec) {
          if (sec.getBoundingClientRect().top <= probe) current = sec;
        });
        tocLinks.forEach(function (l) {
          l.classList.toggle("active", l.getAttribute("href") === "#" + current.id);
        });
      }
      window.addEventListener("scroll", function () {
        if (!tocRaf) tocRaf = requestAnimationFrame(paintToc);
      }, { passive: true });
      window.addEventListener("resize", paintToc, { passive: true });
      paintToc();
    }
  }

  /* ---------- 5. 桌面文档目录：滚到正文后浮动居中 ---------- */
  var docLayout = document.querySelector(".doc-layout");
  if (docLayout) {
    var docTocRaf = 0;
    function paintDocToc() {
      docTocRaf = 0;
      var navH = nav ? nav.offsetHeight : 64;
      var r = docLayout.getBoundingClientRect();
      docLayout.classList.toggle("toc-on", r.top <= navH + 8 && r.bottom >= 160);
    }
    window.addEventListener("scroll", function () {
      if (!docTocRaf) docTocRaf = requestAnimationFrame(paintDocToc);
    }, { passive: true });
    window.addEventListener("resize", paintDocToc, { passive: true });
    paintDocToc();
  }

  /* ---------- 6. 演示视频：可见才播；微信/低配改为点击播放 ---------- */
  var demoVideos = document.querySelectorAll(".shot-frame video");
  if (demoVideos.length) {
    if (LITE) {
      demoVideos.forEach(function (v) {
        v.autoplay = false;
        v.removeAttribute("autoplay");
        v.preload = "none";
        v.controls = true;
      });
    } else if ("IntersectionObserver" in window) {
      var vio = new IntersectionObserver(function (entries) {
        entries.forEach(function (en) {
          var v = en.target;
          if (en.isIntersecting) {
            var p = v.play();
            if (p && p.catch) p.catch(function () {});
          } else {
            v.pause();
          }
        });
      }, { rootMargin: "200px 0px" });
      demoVideos.forEach(function (v) { vio.observe(v); });
      document.addEventListener("visibilitychange", function () {
        if (document.hidden) {
          demoVideos.forEach(function (v) { v.pause(); });
        }
      });
    }
  }
})();
