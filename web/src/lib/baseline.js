// 当前任务基线的解析（2026-12-02）：
// 消息流里的检查点 cp 可能是上一轮的——新一轮任务开跑后、收尾统计条到达前，
// 当前用户消息还没有 cp。旧实现从末尾一路扫到上一轮的 cp 并拿它当基线，
// git 面板于是把上一轮起点以来的历史改动全算进本任务（用户实锤：任务中显示
// 几千行，收尾 summary 一到又归零）。
//
// 口径：只认最后一条用户消息（含）之后的 cp。扫不到就返回空，让调用方去
// /api/checkpoints 取最新「任务起点」（任务起点检查点服务端开跑就拍好了）。
//
// cp 两种形态都要认：实时流的 cp 消息是对象 {id,...}，落盘再读回来的用户
// 消息 cp 是字符串（核心 json!(cp_id)）。只认对象会让刷新会话后的面板假空
// （2026-11-21 实锤）。
export function cpIdOf(v) {
  if (typeof v === 'string') return v;
  return v && typeof v === 'object' && typeof v.id === 'string' ? v.id : '';
}

export function currentBaselineFrom(messages) {
  const list = Array.isArray(messages) ? messages : [];
  let start = 0;
  for (let i = list.length - 1; i >= 0; i--) {
    if (list[i] && list[i].role === 'user') {
      start = i;
      break;
    }
  }
  for (let i = list.length - 1; i >= start; i--) {
    const id = cpIdOf(list[i] && list[i].cp);
    if (id) return id;
  }
  return '';
}
