use super::*;

/// 页面结构深度抽取（支持 Open Shadow DOM + 同源 iframe + cursor:pointer 识别 + ARIA 状态）：
/// - `elements`（可交互元素，带 ref/selector/rect/inViewport/parentRef/disabled/checked/
///   expanded/selected/invalid/scrollable），并同步登记到隔离世界 `globalThis.__pawchRefs`
///   供跨 Shadow DOM / 同源 iframe 的 O(1) 定位、选择、上传、标注使用。
/// - `dom`（语义正文节点，不占 action ref）。
pub(crate) const SNAPSHOT_JS: &str = r#"((MAXN_IN, INCLUDE_HIDDEN) => {
  const MAXN = MAXN_IN || 400, MAXTEXT = 120, MAXDEPTH = 28;
  const out = [];
  const dom = [];
  const refMap = Object.create(null);
  const seenInteractive = new WeakSet();
  let seq = 0;

  const INTERACTIVE_SEL = 'a[href],button,input,textarea,select,[role],[onclick],[tabindex],summary,details,label,[contenteditable]';
  const SKIP_TAGS = new Set(['script','style','noscript','template','svg','path','head','meta','link','canvas']);
  const CONTAINER_SKIP_CURSOR = new Set(['html','body','main','section','article','header','footer','nav','ul','ol','form','table','tbody','thead']);
  const SEMANTIC = new Set(['p','li','td','th','label','blockquote','figcaption','dd','dt','summary','span','h1','h2','h3','h4','h5','h6','pre','code','strong','em','b','i','a']);

  // 先扫描已有 data-agent-ref 保持编号单调稳定（跨 Shadow DOM 与同源 iframe）
  const scanExistingSeq = (root) => {
    if (!root) return;
    const all = root.querySelectorAll ? root.querySelectorAll('*') : [];
    for (let i = 0; i < all.length; i++) {
      const el = all[i];
      const existing = el.getAttribute && el.getAttribute('data-agent-ref');
      if (existing && existing[0] === 'e') {
        const n = parseInt(existing.slice(1), 10);
        if (!isNaN(n) && n > seq) seq = n;
      }
      if (el.shadowRoot) scanExistingSeq(el.shadowRoot);
      if (el.tagName === 'IFRAME') {
        try {
          if (el.contentDocument && el.contentDocument.documentElement) {
            scanExistingSeq(el.contentDocument);
          }
        } catch (e) {}
      }
    }
  };
  scanExistingSeq(document);

  const inViewRect = (r, offX, offY) => {
    if (r.width <= 0 || r.height <= 0) return false;
    const l = r.left + offX, t = r.top + offY, rr = r.right + offX, b = r.bottom + offY;
    return b > 0 && rr > 0 && t < innerHeight && l < innerWidth;
  };

  const roleOf = (el, pointerFallback) => {
    const r = el.getAttribute && el.getAttribute('role');
    if (r) return r;
    const t = el.tagName.toLowerCase();
    if (t === 'a') return 'link';
    if (t === 'button' || (t === 'input' && (el.type === 'button' || el.type === 'submit' || el.type === 'reset'))) return 'button';
    if (t === 'input' && (el.type === 'checkbox')) return 'checkbox';
    if (t === 'input' && (el.type === 'radio')) return 'radio';
    if (t === 'input' && (el.type === 'file')) return 'file';
    if (t === 'input' || t === 'textarea') return 'textbox';
    if (t === 'select') return 'combobox';
    if (/^h[1-6]$/.test(t)) return 'heading';
    if (t === 'img') return 'image';
    if (pointerFallback) return 'clickable';
    return null;
  };

  const nameOf = (el) => {
    let s = (el.getAttribute && (el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('alt'))) || '';
    return s.trim().slice(0, MAXTEXT);
  };

  const directText = (el) => {
    let s = '';
    for (const n of el.childNodes) if (n.nodeType === 3) s += n.textContent;
    return s.replace(/\s+/g, ' ').trim();
  };

  const compactInnerText = (el) => {
    try {
      const t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
      return t.slice(0, MAXTEXT);
    } catch (e) { return ''; }
  };

  const parentRefOf = (el) => {
    let p = el.parentElement || (el.getRootNode && el.getRootNode().host) || null;
    while (p) {
      const r = p.getAttribute && p.getAttribute('data-agent-ref');
      if (r) return r;
      p = p.parentElement || (p.getRootNode && p.getRootNode().host) || null;
    }
    return null;
  };

  const selOf = (el) => {
    try {
      if (el.id) return '#' + CSS.escape(el.id);
      const t = el.getAttribute('data-testid'); if (t) return '[data-testid="' + t + '"]';
      const a = el.getAttribute('aria-label'); if (a) return '[aria-label="' + a + '"]';
      const n = el.getAttribute('name');
      if (n && ['INPUT','TEXTAREA','SELECT'].includes(el.tagName)) return el.tagName.toLowerCase() + '[name="' + n + '"]';
      let node = el, path = el.tagName.toLowerCase(), hop = 0;
      while (node.parentElement && hop < 4) {
        const p = node.parentElement;
        const sibs = Array.prototype.filter.call(p.children, (c) => c.tagName === node.tagName);
        if (sibs.length > 1) { path += ':nth-of-type(' + (sibs.indexOf(node) + 1) + ')'; break; }
        node = p; hop++;
      }
      return path;
    } catch (e) { return el.tagName.toLowerCase(); }
  };

  const isScrollable = (el, win) => {
    try {
      if (el.scrollHeight <= el.clientHeight + 12 && el.scrollWidth <= el.clientWidth + 12) return false;
      if (el.clientHeight < 40 && el.clientWidth < 40) return false;
      const cs = (win || window).getComputedStyle(el);
      return /(auto|scroll|overlay)/.test((cs.overflowY || '') + ' ' + (cs.overflowX || ''));
    } catch (e) { return false; }
  };

  let styleBudget = 500;
  const isPointerClickable = (el, tag, win) => {
    if (styleBudget <= 0) return false;
    if (CONTAINER_SKIP_CURSOR.has(tag)) return false;
    if (el.children && el.children.length > 5) return false;
    const label = nameOf(el) || directText(el) || (el.children.length <= 2 ? compactInnerText(el) : '');
    if (!label && tag !== 'img') return false;
    if (label.length > 80) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 8 || r.height < 8 || r.width > innerWidth * 0.95 || r.height > innerHeight * 0.85) return false;
    styleBudget--;
    try {
      const cs = (win || window).getComputedStyle(el);
      if (cs.cursor !== 'pointer' || cs.visibility === 'hidden' || cs.pointerEvents === 'none') return false;
      // 避免把已包裹标准可交互子元素的容器重复标成 clickable
      if (el.querySelector && el.querySelector('a[href],button,input,select,textarea,[role="button"],[role="link"]')) return false;
      return true;
    } catch (e) { return false; }
  };

  const pushEl = (el, depth, offX, offY, win, pointerFallback) => {
    if (out.length >= MAXN || seenInteractive.has(el)) return;
    seenInteractive.add(el);
    const tag = el.tagName.toLowerCase();
    const rect = el.getBoundingClientRect();
    let ref = el.getAttribute('data-agent-ref');
    if (!ref) { seq += 1; ref = 'e' + seq; try { el.setAttribute('data-agent-ref', ref); } catch (e) {} }
    refMap[ref] = { el, offX, offY };

    const ariaExp = el.getAttribute('aria-expanded');
    const expanded = ariaExp === 'true' ? true : ariaExp === 'false' ? false : (tag === 'details' ? !!el.open : null);
    const ariaSel = el.getAttribute('aria-selected');
    const ariaCur = el.getAttribute('aria-current');
    const selected = (ariaSel === 'true' || ariaCur === 'page' || ariaCur === 'true')
      ? true : (ariaSel === 'false' ? false : null);
    let invalid = el.getAttribute('aria-invalid') === 'true';
    if (!invalid && (tag === 'input' || tag === 'textarea' || tag === 'select')) {
      try { if (el.validity && el.validity.valid === false) invalid = true; } catch (e) {}
    }
    const text = directText(el) || ((tag === 'button' || tag === 'a' || pointerFallback || el.getAttribute('role') === 'button' || el.getAttribute('role') === 'tab' || el.getAttribute('role') === 'menuitem') ? compactInnerText(el) : '');

    out.push({
      ref,
      tag,
      role: roleOf(el, pointerFallback),
      name: nameOf(el),
      text: text.slice(0, MAXTEXT),
      value: (tag === 'input' || tag === 'textarea' || tag === 'select') ? String(el.value ?? '').slice(0, MAXTEXT) : null,
      href: tag === 'a' && el.href ? el.href.slice(0, 200) : null,
      disabled: !!(el.disabled || el.getAttribute('aria-disabled') === 'true'),
      checked: (tag === 'input' && (el.type === 'checkbox' || el.type === 'radio'))
        ? !!el.checked
        : (el.getAttribute('aria-checked') === 'true' ? true : el.getAttribute('aria-checked') === 'false' ? false : null),
      expanded,
      selected,
      invalid,
      scrollable: isScrollable(el, win),
      selector: selOf(el),
      rect: [Math.round(rect.x + offX), Math.round(rect.y + offY), Math.round(rect.width), Math.round(rect.height)],
      inViewport: inViewRect(rect, offX, offY),
      parentRef: parentRefOf(el),
      depth,
    });
  };

  const walk = (el, depth, offX, offY, win) => {
    if (!el || depth > MAXDEPTH) return;
    if (out.length >= MAXN && dom.length >= MAXN) return;
    const tag = el.tagName ? el.tagName.toLowerCase() : '';
    if (!tag || SKIP_TAGS.has(tag)) return;

    if (tag === 'iframe') {
      try {
        const cdoc = el.contentDocument;
        const cwin = el.contentWindow;
        if (cdoc && cdoc.body) {
          const ir = el.getBoundingClientRect();
          if (INCLUDE_HIDDEN || (ir.width > 0 && ir.height > 0)) {
            walk(cdoc.body, depth + 1, offX + ir.left, offY + ir.top, cwin || win);
          }
        }
      } catch (e) {}
      return;
    }

    const visible = INCLUDE_HIDDEN || (el.getClientRects && el.getClientRects().length > 0);
    if (visible && out.length < MAXN) {
      let matched = false;
      try { matched = !!(el.matches && el.matches(INTERACTIVE_SEL)); } catch (e) {}
      if (matched) {
        pushEl(el, depth, offX, offY, win, false);
      } else if (isPointerClickable(el, tag, win)) {
        pushEl(el, depth, offX, offY, win, true);
      }
    }

    if (dom.length < MAXN && SEMANTIC.has(tag)) {
      const text = directText(el);
      if (text) {
        const r = el.getBoundingClientRect();
        if (INCLUDE_HIDDEN || (r.width > 0 && r.height > 0)) {
          dom.push({
            tag,
            depth,
            text: text.slice(0, MAXTEXT),
            ref: el.getAttribute('data-agent-ref') || null,
            role: el.getAttribute('role') || null,
            name: nameOf(el),
            inViewport: inViewRect(r, offX, offY),
          });
        }
      }
    }

    if (el.shadowRoot && el.shadowRoot.children) {
      for (const sc of el.shadowRoot.children) walk(sc, depth + 1, offX, offY, win);
    }
    if (el.children) {
      for (const c of el.children) walk(c, depth + 1, offX, offY, win);
    }
  };

  if (document.body) walk(document.body, 0, 0, 0, window);
  globalThis.__pawchRefs = refMap;

  return {
    url: location.href,
    title: document.title,
    elements: out,
    dom,
    truncated: out.length >= MAXN,
    domTruncated: dom.length >= MAXN,
  };
})"#;

/// 解析快照 JS 返回值 → (elements, dom)。
pub(crate) fn parse_snapshot(value: &Value) -> Result<(Vec<OutlineNode>, Vec<DomNode>), String> {
    let mut elements = Vec::new();
    if let Some(arr) = value.get("elements").and_then(Value::as_array) {
        for n in arr {
            elements.push(OutlineNode {
                reference: n
                    .get("ref")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                tag: n
                    .get("tag")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                role: n.get("role").and_then(Value::as_str).map(str::to_string),
                name: n
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                text: n
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                value: n.get("value").and_then(Value::as_str).map(str::to_string),
                href: n.get("href").and_then(Value::as_str).map(str::to_string),
                depth: n.get("depth").and_then(Value::as_u64).unwrap_or(0) as usize,
                selector: n
                    .get("selector")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                in_viewport: n
                    .get("inViewport")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                disabled: n.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                checked: n.get("checked").and_then(Value::as_bool),
                expanded: n.get("expanded").and_then(Value::as_bool),
                selected: n.get("selected").and_then(Value::as_bool),
                invalid: n.get("invalid").and_then(Value::as_bool).unwrap_or(false),
                scrollable: n
                    .get("scrollable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                parent_reference: n
                    .get("parentRef")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    let mut dom = Vec::new();
    if let Some(arr) = value.get("dom").and_then(Value::as_array) {
        for n in arr {
            dom.push(DomNode {
                tag: n
                    .get("tag")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                depth: n.get("depth").and_then(Value::as_u64).unwrap_or(0) as usize,
                in_viewport: n
                    .get("inViewport")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reference: n.get("ref").and_then(Value::as_str).map(str::to_string),
                role: n.get("role").and_then(Value::as_str).map(str::to_string),
                name: n
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                text: n
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
    }
    Ok((elements, dom))
}

/// 渲染一行可交互元素。
pub(crate) fn render_node(n: &OutlineNode) -> String {
    let indent = "  ".repeat(n.depth.min(12));
    let role = n.role.clone().unwrap_or_else(|| n.tag.clone());
    let mut line = format!("{indent}[{role} {}]", n.reference);
    if n.disabled {
        line.push_str(" 禁用");
    }
    if n.checked == Some(true) {
        line.push_str(" 已选");
    }
    if let Some(exp) = n.expanded {
        line.push_str(if exp { " 已展开" } else { " 已折叠" });
    }
    if n.selected == Some(true) {
        line.push_str(" 当前选中");
    }
    if n.invalid {
        line.push_str(" 校验未通过");
    }
    if n.scrollable {
        line.push_str(" 可滚动");
    }
    if !n.in_viewport {
        line.push_str(" 屏外");
    }
    if !n.name.is_empty() {
        line.push_str(&format!(" \"{}\"", n.name));
    }
    if n.name.is_empty() && !n.text.is_empty() {
        line.push_str(&format!(" \"{}\"", n.text));
    }
    if let Some(v) = &n.value {
        line.push_str(&format!(" value={v:?}"));
    }
    if let Some(h) = &n.href {
        line.push_str(&format!(" → {h}"));
    }
    line
}

/// 渲染一行语义正文节点。
pub(crate) fn render_dom_node(n: &DomNode) -> String {
    let indent = "  ".repeat(n.depth.min(12));
    let role = n.role.clone().unwrap_or_else(|| n.tag.clone());
    let mut line = format!("{indent}⟨{role}");
    if let Some(r) = &n.reference {
        line.push_str(&format!(" {r}"));
    }
    line.push('⟩');
    if !n.name.is_empty() {
        line.push_str(&format!(" \"{}\"", n.name));
    }
    if !n.text.is_empty() {
        line.push_str(&format!(" {}", n.text));
    }
    if !n.in_viewport {
        line.push_str("（屏外）");
    }
    line
}

/// 与上次快照按 ref 做 diff，返回（摘要行, 明细行列表）。
pub(crate) fn diff_outline(old: &[OutlineNode], new: &[OutlineNode]) -> (String, Vec<String>) {
    let old_map: std::collections::HashMap<&str, &OutlineNode> =
        old.iter().map(|n| (n.reference.as_str(), n)).collect();
    let new_map: std::collections::HashMap<&str, &OutlineNode> =
        new.iter().map(|n| (n.reference.as_str(), n)).collect();
    let added: Vec<&OutlineNode> = new
        .iter()
        .filter(|n| !old_map.contains_key(n.reference.as_str()))
        .collect();
    let removed: Vec<&OutlineNode> = old
        .iter()
        .filter(|n| !new_map.contains_key(n.reference.as_str()))
        .collect();
    let changed: Vec<(&OutlineNode, &OutlineNode)> = new
        .iter()
        .filter_map(|n| old_map.get(n.reference.as_str()).map(|o| (o, n)))
        .filter(|(o, n)| {
            o.text != n.text
                || o.name != n.name
                || o.value != n.value
                || o.href != n.href
                || o.checked != n.checked
                || o.expanded != n.expanded
                || o.selected != n.selected
                || o.disabled != n.disabled
                || o.invalid != n.invalid
        })
        .map(|(o, n)| (*o, n))
        .collect();

    if old.is_empty() {
        return ("首次快照（无基线可比）".into(), vec![]);
    }
    let summary = format!(
        "增量: +{} 新增 -{} 移除 ~{} 变化",
        added.len(),
        removed.len(),
        changed.len()
    );
    let mut detail = Vec::new();
    for n in added.iter().take(15) {
        detail.push(format!("  + {}", render_node(n).trim_start()));
    }
    for n in removed.iter().take(15) {
        detail.push(format!("  - [{}]", n.reference));
    }
    for (o, n) in changed.iter().take(15) {
        let before = o.value.clone().unwrap_or_else(|| o.text.clone());
        let after = n.value.clone().unwrap_or_else(|| n.text.clone());
        let mut flags = String::new();
        if o.checked != n.checked {
            flags.push_str(if n.checked == Some(true) {
                " [已选]"
            } else {
                " [未选]"
            });
        }
        if o.expanded != n.expanded {
            flags.push_str(if n.expanded == Some(true) {
                " [已展开]"
            } else {
                " [已折叠]"
            });
        }
        if o.selected != n.selected {
            flags.push_str(if n.selected == Some(true) {
                " [当前选中]"
            } else {
                " [取消选中]"
            });
        }
        detail.push(format!(
            "  ~ [{}] \"{}\" → \"{}\"{flags}",
            n.reference,
            truncate_str(&before, 40),
            truncate_str(&after, 40)
        ));
    }
    (summary, detail)
}

pub(crate) fn truncate_str(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max).collect();
        format!("{t}…")
    }
}

/// 快照：隔离世界深度抽结构 → diff → 渲染（elements + dom 双结构）。
pub(crate) async fn take_snapshot(
    tab: &WebTab,
    max_chars: usize,
    max_elements: Option<usize>,
    include_hidden: bool,
) -> Result<String, String> {
    const MAX_ELEMENTS_CAP: usize = 2_000;
    let expr = format!(
        "{SNAPSHOT_JS}({}, {})",
        max_elements.unwrap_or(0).min(MAX_ELEMENTS_CAP),
        include_hidden
    );
    let value = tab
        .cdp
        .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
        .await
        .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e).to_string())?;
    let url = value
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let truncated = value
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dom_truncated = value
        .get("domTruncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (nodes, dom) = parse_snapshot(&value)?;

    for n in &nodes {
        tab.remember_selector(&n.reference, &n.selector).await;
    }

    let mut guard = tab.last_outline.lock().await;
    let (summary, detail) = diff_outline(&guard, &nodes);
    *guard = nodes.clone();
    drop(guard);

    let mut out = format!("页面: {title}（{url}）\n{summary}\n");
    if !detail.is_empty() {
        out.push_str(&detail.join("\n"));
        out.push('\n');
    }
    out.push_str("--- 可交互元素（ref 供 click/type/fill/hover/select/check/upload_file 定位；「屏外」需先 scroll）---\n");
    out.push_str(&nodes.iter().map(render_node).collect::<Vec<_>>().join("\n"));
    if truncated {
        out.push_str("\n（元素过多，快照已截断——可用更精确的 ref 操作已知元素）");
    }
    if !dom.is_empty() {
        out.push_str("\n--- 页面正文 ---\n");
        out.push_str(
            &dom.iter()
                .map(render_dom_node)
                .collect::<Vec<_>>()
                .join("\n"),
        );
        if dom_truncated {
            out.push_str("\n（正文节点过多，已截断）");
        }
    }
    Ok(crate::context::compress(&out, max_chars))
}

// —— Set-of-Marks (SoM) 视觉标注层（screenshot { annotate: true }）——

/// 在页面可见可交互元素上短暂叠加高对比度编号框 `[eN]`，供多模态视觉精准对齐；
/// 返回被标注元素的紧凑图例列表。调用方截图后必须立即执行 `SOM_HIDE_JS` 清理。
pub(crate) const SOM_SHOW_JS: &str = r#"(() => {
  const ID = '__pawch_som_overlay';
  const old = document.getElementById(ID);
  if (old) old.remove();
  const map = globalThis.__pawchRefs || {};
  const keys = Object.keys(map);
  if (!keys.length) return [];

  const frameOffset = (node) => {
    let ox = 0, oy = 0;
    try {
      let win = node && node.ownerDocument && node.ownerDocument.defaultView;
      while (win && win !== window) {
        const fe = win.frameElement;
        if (!fe) break;
        const fr = fe.getBoundingClientRect();
        ox += fr.left; oy += fr.top;
        win = win.parent;
      }
    } catch (e) {}
    return [ox, oy];
  };

  const host = document.createElement('div');
  host.id = ID;
  host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;overflow:hidden;';
  const palette = ['#e11d48', '#2563eb', '#059669', '#d97706'];
  const legend = [];
  let idx = 0;

  for (const ref of keys) {
    if (legend.length >= 120) break;
    const entry = map[ref];
    const el = entry && entry.el;
    if (!el || !el.isConnected) continue;
    let r;
    try { r = el.getBoundingClientRect(); } catch (e) { continue; }
    if (r.width < 4 || r.height < 4) continue;
    const [ox, oy] = frameOffset(el);
    const x = r.left + ox, y = r.top + oy, w = r.width, h = r.height;
    if (x + w <= 0 || y + h <= 0 || x >= innerWidth || y >= innerHeight) continue;

    const color = palette[idx % palette.length];
    idx++;
    const box = document.createElement('div');
    box.style.cssText =
      'position:fixed;box-sizing:border-box;pointer-events:none;' +
      'left:' + Math.max(0, x) + 'px;top:' + Math.max(0, y) + 'px;' +
      'width:' + Math.min(w, innerWidth - Math.max(0, x)) + 'px;' +
      'height:' + Math.min(h, innerHeight - Math.max(0, y)) + 'px;' +
      'border:1.5px solid ' + color + ';border-radius:3px;' +
      'background:transparent;';

    const tag = document.createElement('span');
    tag.textContent = ref;
    const topInside = y < 16 ? '0px' : '-15px';
    tag.style.cssText =
      'position:absolute;left:-1px;top:' + topInside + ';' +
      'padding:0 4px;border-radius:3px;font:700 10px/14px ui-monospace,Consolas,monospace;' +
      'color:#fff;background:' + color + ';white-space:nowrap;box-shadow:0 1px 2px rgba(0,0,0,.45);';
    box.appendChild(tag);
    host.appendChild(box);

    const role = el.getAttribute('role') || el.tagName.toLowerCase();
    const label = (el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.innerText || el.value || '')
      .replace(/\s+/g, ' ').trim().slice(0, 40);
    legend.push({ ref, role, label });
  }
  const root = document.documentElement || document.body;
  if (root) root.appendChild(host);
  return legend;
})()"#;

pub(crate) const SOM_HIDE_JS: &str = r#"(() => {
  const el = document.getElementById('__pawch_som_overlay');
  if (el) el.remove();
  return true;
})()"#;

// —— 元素定位（跨 Shadow DOM / 同源 iframe + 遮挡诊断）——

/// 定位结果：视口中心坐标 + 目标描述 + 可选遮挡诊断（`elementsFromPoint` 检出弹窗/吸顶遮盖时有值）。
#[derive(Clone, Debug)]
pub(crate) struct LocatedTarget {
    pub x: i64,
    pub y: i64,
    pub desc: String,
    pub occluded_by: Option<String>,
}

/// 定位 JS 返回：{ok, x, y, tag, name, how, occluded, occluder} 或 {ok:false}。
/// 顺序：__pawchRefs → 深度属性扫描 ref → 深度 selector → 深度文本/占位符语义匹配。
pub(crate) const LOCATE_JS: &str = r#"((ref, selector, text, label) => {
  const frameOffset = (node) => {
    let ox = 0, oy = 0;
    try {
      let win = node && node.ownerDocument && node.ownerDocument.defaultView;
      while (win && win !== window) {
        const fe = win.frameElement;
        if (!fe) break;
        const fr = fe.getBoundingClientRect();
        ox += fr.left; oy += fr.top;
        win = win.parent;
      }
    } catch (e) {}
    return [ox, oy];
  };

  const collectRoots = (root, acc) => {
    if (!root) return;
    acc.push(root);
    const nodes = root.querySelectorAll ? root.querySelectorAll('*') : [];
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.shadowRoot) collectRoots(n.shadowRoot, acc);
      if (n.tagName === 'IFRAME') {
        try { if (n.contentDocument) collectRoots(n.contentDocument, acc); } catch (e) {}
      }
    }
  };

  let el = null, how = '';
  if (ref) {
    const cached = globalThis.__pawchRefs && globalThis.__pawchRefs[ref];
    if (cached && cached.el && cached.el.isConnected) {
      el = cached.el;
      how = 'ref';
    }
  }
  let roots = null;
  const getRoots = () => {
    if (!roots) { roots = []; collectRoots(document, roots); }
    return roots;
  };
  if (!el && ref) {
    for (const r of getRoots()) {
      const all = r.querySelectorAll ? r.querySelectorAll('[data-agent-ref]') : [];
      for (const n of all) {
        if (n.getAttribute('data-agent-ref') === ref) { el = n; how = 'ref'; break; }
      }
      if (el) break;
    }
  }
  if (!el && selector) {
    for (const r of getRoots()) {
      try {
        const hit = r.querySelector && r.querySelector(selector);
        if (hit) { el = hit; how = 'selector'; break; }
      } catch (e) {}
    }
  }
  const want = (text || label || '').trim().toLowerCase();
  if (!el && want) {
    const cands = [];
    for (const r of getRoots()) {
      const list = r.querySelectorAll ? r.querySelectorAll('a,button,input,textarea,select,[role],[onclick],[tabindex],[data-agent-ref]') : [];
      for (const el2 of list) {
        const role = el2.getAttribute('role') || el2.tagName.toLowerCase();
        const t2 = (el2.innerText || el2.value || el2.getAttribute('placeholder') || el2.getAttribute('aria-label') || el2.getAttribute('title') || '').trim().toLowerCase();
        const hit = text
          ? (t2 === want || (t2.includes(want) && want.length >= 2))
          : label
            ? (t2.includes(want) || (el2.placeholder || '').toLowerCase().includes(want))
            : false;
        if (hit && el2.getClientRects().length > 0) {
          let w = 0, x3 = el2;
          while (x3) { w++; x3 = x3.parentElement; }
          cands.push({ el: el2, w, role });
        }
      }
    }
    const rank = (r) => (r === 'button' || r === 'link' || r === 'textbox' || r === 'combobox') ? 0 : 1;
    cands.sort((a, b) => (rank(a.role) - rank(b.role)) || (a.w - b.w));
    el = cands[0] ? cands[0].el : null;
    if (el) how = text ? 'text' : 'label';
  }
  if (!el) return { ok: false };

  try { el.scrollIntoView({ block: 'center', inline: 'center' }); } catch (e) {}
  const r = el.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return { ok: false };
  const [offX, offY] = frameOffset(el);
  const localCx = r.left + r.width / 2;
  const localCy = r.top + r.height / 2;
  const cx = Math.round(offX + localCx);
  const cy = Math.round(offY + localCy);

  // 遮挡检测：检查目标中心点最顶层命中节点是否不是目标或其亲缘节点
  let occluded = false;
  let occluder = '';
  try {
    const doc = el.ownerDocument || document;
    let topEl = doc.elementFromPoint ? doc.elementFromPoint(localCx, localCy) : null;
    while (topEl && topEl.shadowRoot && topEl.shadowRoot.elementFromPoint) {
      const inner = topEl.shadowRoot.elementFromPoint(localCx, localCy);
      if (!inner || inner === topEl) break;
      topEl = inner;
    }
    if (topEl && topEl !== el && !el.contains(topEl) && !topEl.contains(el)) {
      // label 关联目标 input 不算遮挡
      const isBoundLabel = topEl.tagName === 'LABEL' && (topEl.control === el);
      if (!isBoundLabel) {
        occluded = true;
        const oRef = topEl.getAttribute && topEl.getAttribute('data-agent-ref');
        const oRole = (topEl.getAttribute && topEl.getAttribute('role')) || topEl.tagName.toLowerCase();
        const oText = (topEl.getAttribute && (topEl.getAttribute('aria-label') || topEl.getAttribute('title')) || topEl.innerText || '')
          .replace(/\s+/g, ' ').trim().slice(0, 40);
        occluder = '[' + oRole + (oRef ? ' ' + oRef : '') + ']' + (oText ? ' "' + oText + '"' : '');
      }
    }
  } catch (e) {}

  return {
    ok: true,
    x: cx,
    y: cy,
    tag: el.tagName.toLowerCase(),
    name: (el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 60),
    how,
    occluded,
    occluder,
  };
})"#;

/// 修饰键 → CDP 位掩码（Alt=1, Ctrl=2, Meta=4, Shift=8）。
pub(crate) fn modifier_mask(modifiers: &Option<Vec<KeyModifier>>) -> i64 {
    let Some(list) = modifiers else { return 0 };
    let mut mask = 0;
    for m in list {
        mask |= match m {
            KeyModifier::Alt => 1,
            KeyModifier::Control => 2,
            KeyModifier::Meta => 4,
            KeyModifier::Shift => 8,
        };
    }
    mask
}

/// 解析定位参数 → 视口坐标、目标描述与可选遮挡提示。
pub(crate) async fn locate(
    tab: &WebTab,
    reference: &str,
    text: &str,
    label: &str,
) -> Result<LocatedTarget, BrowserError> {
    let reference = reference.trim();
    let text = text.trim();
    let label = label.trim();
    let mut selector = String::new();
    if !reference.is_empty() {
        selector = tab.selector_for(reference).await.unwrap_or_default();
    }
    if !reference.is_empty() || !selector.is_empty() || !text.is_empty() || !label.is_empty() {
        let expr = format!(
            "{LOCATE_JS}({}, {}, {}, {})",
            serde_json::to_string(reference).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(&selector).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(label).unwrap_or_else(|_| "\"\"".into())
        );
        let val = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
            .await
            .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
        if val.get("ok").and_then(Value::as_bool) == Some(true) {
            let x = val.get("x").and_then(Value::as_i64).unwrap_or(0);
            let y = val.get("y").and_then(Value::as_i64).unwrap_or(0);
            let tag = val
                .get("tag")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string();
            let name = val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let how = val.get("how").and_then(Value::as_str).unwrap_or("?");
            let occluded_by = if val.get("occluded").and_then(Value::as_bool) == Some(true) {
                val.get("occluder")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            return Ok(LocatedTarget {
                x,
                y,
                desc: format!("{tag} \"{name}\"（{how} 定位）"),
                occluded_by,
            });
        }
        if !reference.is_empty() {
            return Err(BrowserError::new(
                ErrorCode::RefNotFound,
                format!(
                    "ref {reference} 在页面上已不存在（DOM 变了）。先 browser snapshot 拿最新 ref；或给 text/label 语义定位、x/y 坐标兜底"
                ),
            ));
        }
        return Err(BrowserError::new(
            ErrorCode::RefNotFound,
            "语义定位失败：文本/占位符没有可见匹配。可先 browser snapshot 拿最新 ref，或用坐标 x/y 兜底",
        ));
    }
    Err(BrowserError::new(
        ErrorCode::CapabilityUnsupported,
        "缺少定位参数：给 ref（快照编号）、text/label（语义匹配）或 x/y（视口坐标）之一",
    ))
}

pub(crate) async fn dispatch_click(
    tab: &WebTab,
    x: i64,
    y: i64,
    button: MouseButton,
    modifiers: i64,
) -> Result<(), String> {
    let (x, y) = (x as f64, y as f64);
    tab.cdp
        .call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y, "modifiers": modifiers }),
        )
        .await?;
    for t in ["mousePressed", "mouseReleased"] {
        tab.cdp
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": t, "x": x, "y": y, "button": button.as_str(), "clickCount": 1, "modifiers": modifiers }),
            )
            .await?;
    }
    Ok(())
}

/// 短暂等待 SPA DOM 变更归于安静（连续 120ms 无 DOM mutation 即返回，上限 600ms）。
const DOM_QUIET_JS: &str = r#"new Promise((resolve) => {
  if (!document.body || typeof MutationObserver === 'undefined') return resolve(true);
  let settled = false;
  const finish = () => {
    if (settled) return;
    settled = true;
    try { obs.disconnect(); } catch (e) {}
    clearTimeout(quietTimer);
    clearTimeout(capTimer);
    resolve(true);
  };
  let quietTimer = setTimeout(finish, 120);
  const capTimer = setTimeout(finish, 600);
  const obs = new MutationObserver(() => {
    clearTimeout(quietTimer);
    quietTimer = setTimeout(finish, 120);
  });
  try {
    obs.observe(document.body, { childList: true, subtree: true, attributes: true, characterData: true });
  } catch (e) { finish(); }
})"#;

pub(crate) async fn settle_dom_quiet(tab: &WebTab) {
    let _ = tokio::time::timeout(
        Duration::from_millis(800),
        tab.cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, DOM_QUIET_JS),
    )
    .await;
}

/// 点击后的「沉降」：多数点击不触发导航，不能死等——轮询 readyState，
/// 没出现 loading（约 360ms 内）即走 DOM quiet wait 返回；真导航了则等到加载完成（上限 6s）。
pub(crate) async fn click_and_settle(
    tab: &WebTab,
    x: i64,
    y: i64,
    button: MouseButton,
    modifiers: i64,
) -> Result<(), String> {
    dispatch_click(tab, x, y, button, modifiers).await?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut navigated = false;
    let mut polls = 0u32;
    loop {
        if Instant::now() > deadline {
            break;
        }
        let state = tab
            .cdp
            .call(
                "Runtime.evaluate",
                json!({ "expression": "document.readyState", "returnByValue": true }),
            )
            .await
            .ok()
            .and_then(|v| {
                v.get("result")
                    .and_then(|r| r.get("value"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        match state.as_deref() {
            None => navigated = true,
            Some("loading") => navigated = true,
            Some("complete") if navigated || polls >= 1 => break,
            _ => {}
        }
        polls += 1;
        tokio::time::sleep(Duration::from_millis(160)).await;
    }
    if navigated {
        tokio::time::sleep(Duration::from_millis(150)).await;
        tab.cdp.invalidate_worlds();
    } else {
        settle_dom_quiet(tab).await;
    }
    Ok(())
}
