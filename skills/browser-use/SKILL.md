---
name: browser-use
description: 用内置浏览器打开并点击输入或测试网页与本地页面
---

# browser-use 技能（内置浏览器）

适用：打开网页、读 JS 渲染后的页面、点击/输入/填表、等待页面变化、调试响应式视口、验证本地服务界面。
纯读静态内容用 `web_fetch` 更快；凡是要「看到渲染后的页面」或在页面上动手，都用 `browser` 工具。

## 工具形态

一个 `browser` 工具，按 `method` 判别动作：

- 导航：`navigate` / `preview_file` / `reload`（均支持 `screenshot: true` + `wait_ms` 一步加载并截图，且自动回显新产生的页面报错）/ `back` / `forward` / `wait_for`
- 观察：`snapshot`（已穿透 Open Shadow DOM 与同源 `iframe`，含 `cursor:pointer` 与展开/选中/校验/可滚动状态）/ `get_state` / `get_errors`（控制台报错、未捕获异常、HTTP>=400 与网络加载失败）/ `element_info` / `page_text` / `list`
- 视口：`set_viewport`（`preset`: `auto` / `desktop` 1280px / `tablet` 820px / `mobile` 390px，或自定义 `width`/`height`；窄侧栏自动等比硬件缩放）
- 操作：`click` / `fill` / `type` / `press` / `scroll`（`ref` + `delta_x`/`delta_y` 可滚动内部容器）/ `hover` / `select` / `check` / `drag` / `upload_file`（上传工作区内文件到 `<input type="file">`）/ `batch`（一次顺序执行最多 12 步，支持末尾带 `screenshot`）
- 视觉与脚本：`screenshot`（默认交付到对话；`silent:true` 内部自检；`annotate:true` 叠加 Set-of-Marks `[eN]` 编号框与图例，截完立即清除）/ `evaluate`（隔离世界执行 JS）/ `get_dialog` / `handle_dialog`
- 标签页：`new_tab`（支持直接传 `url` 与 `screenshot: true` 一步建页直达）/ `activate_tab` / `close`（支持单关 `tab_id`、批量关 `tab_ids: [...]`、关其他 `others: true`） / `list`
- 收尾：`close_browser`（关掉整个浏览器进程，不等 10 分钟空转回收）

定位优先级：**ref（快照编号，跨 Shadow DOM / 同源 iframe）→ text/label（语义）→ x/y（视口坐标）**。
`click`/`fill`/`type` 会自动检测目标中心点是否被遮挡（弹窗/吸顶栏），若命中遮挡会在返回里明确提示遮挡层 ref。

## 工作流纪律

1. **减少多余往返**：预览/验证页面效果时直接在 `preview_file` / `navigate` / `reload` / `new_tab` 里带 `screenshot: true`（需要等动画渲染时加 `wait_ms`），1 步拿到快照+截图+报错摘要，无需再单独跟 `wait_for` + `screenshot`；`navigate` 已自带快照，不要紧接着再 `snapshot`。
2. **点击/输入前先 snapshot 拿最新 ref**；不要凭记忆用旧 ref。
3. **表单连填用 `batch`，探索交互仍单步验证**：已知稳定表单的多字段填表 + 提交可用 `batch{actions:[...]}` 一次完成（省往返与 token）；不确定页面跳转或动态分支的动作仍单步执行，看返回的增量 diff 再决策。
4. **视觉复杂页用 `screenshot{annotate:true,silent:true}`**：遇到无语义图标、复杂画布或视觉布局看不清对应 ref 时，开 Set-of-Marks 编号框对齐视觉与 ref，然后用对应 ref 操作。
5. **响应式与窄侧栏检查用 `set_viewport`**：桌面版排版切 `preset:"desktop"`，移动端切 `preset:"mobile"`，平板切 `preset:"tablet"`，恢复随侧栏自适应切 `preset:"auto"`。
6. **ref 失效就换定位方式**：用 `text`/`label` 语义匹配或 `x`/`y` 坐标兜底；绝不重试同一个已失败的 ref。出现遮挡警告时先关闭或滚开遮挡层。
7. **等待页面用 `wait_for`**（`selector`/`text`/`text_gone` + `timeout_ms`，已穿透 Open Shadow DOM 与多层同源 `iframe`），不要用 `evaluate` 写 `setTimeout` 轮询或反复 `snapshot` 碰运气。
8. **直接在当前可见页操作，不要把 `iframe.src` 拎到后台新标签页**：`snapshot` 与 `wait_for` 已支持穿透多层同源 `iframe`。点击左侧导航后子 `iframe` 若异步加载未就绪，先 `wait_for` 目标文本/选择器再 `snapshot`；若确需切换标签页（尤其是播放视频/动画），必须确保该页在面板前台可见（`activate_tab`），因为隐藏后台标签页会被 WebView2 节流导致视频卡在 `readyState=0`。
9. **少用 `evaluate`，真实交互走 `click`**：`evaluate` 仅用于读取快照拿不到的自定义 JS 状态或计算指标；禁止用 `evaluate` 连续扒 DOM 或调 `video.play()`（会被浏览器自动播放策略拦截——播放视频直接用 `click` 点播放器按钮）。
10. **前端排错先看 `get_errors`**：验证页面功能或页面空白/报错时，直接调 `get_errors` 查看已捕获的 JS 异常、console.error 与 4xx/5xx/失败请求（`get_state` 也会自动汇总条数）。
11. **默认固定在同一个 agent 标签页里迭代**，`navigate` / `preview_file` 会直接复用当前工作页，不要频繁 `new_tab` 开新标签页；只有确实需要并行对照多个页面时再 `new_tab`。
12. **弹窗**：页面弹了 alert/confirm/prompt 会卡住页面——`get_dialog` 看内容，`handle_dialog` 接受/取消。用户也会在右侧「网页」面板看到弹窗条并可直接处理。
13. **标签页与批量关闭**：`list` 看全部标签页（面板当前页带 `[可见]`、agent 页带 `[agent]`）；用户说「关闭其他标签页」时直接 1 步调 `close { others: true }`（默认保留用户当前 `[可见]` 页，绝不额外 `auto` / `screenshot` / `computer` 扫标签栏）；若要关闭指定多页用 `close { tab_ids: [...] }`；`tab_id` 参数可指定保留/操作的目标页；`activate_tab` 可把某页切到面板前台。
14. **用户可见**：agent 对浏览器的一切操作实时显示在右侧「网页」面板（agent 专用页带徽章）——重要破坏性操作（提交表单、下单、删除）先用 snapshot 确认目标。
15. **读页面用 `snapshot` / `page_text`**；`screenshot` 用于视觉验收或 SoM 辅助定位，纯读文字不要截图。
16. **截图分交付/内部两种**：默认 `screenshot` 是交付——图直接显示在对话里给用户看；`screenshot{silent:true}` 是内部截图——只内联给你自己看，对话里不出现。做前端/网页改动时用 silent 截图自检，确认无误后再拍默认图交付。
17. `evaluate` 在隔离世界执行，页面脚本无法篡改结果；但它算页面操作，会走审批。
18. 任务收尾：自己的 agent 页可以留着（复用更快），明确结束再 `close`；确认再也不用了再 `close_browser` 释放进程。
