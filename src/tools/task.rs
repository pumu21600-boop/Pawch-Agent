//! `task` 工具：管理当前会话的异步后台任务（list / status / logs / kill）。

use serde_json::Value;

pub async fn run(args: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let action = v
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list")
        .trim()
        .to_ascii_lowercase();
    let mgr = crate::bg_tasks::global();
    let cur_sid = crate::core::agent::current_tool_session().unwrap_or_default();

    match action.as_str() {
        "list" => {
            let sid_filter = if cur_sid.is_empty() {
                None
            } else {
                Some(cur_sid.as_str())
            };
            let list = mgr.list(sid_filter);
            if list.is_empty() {
                return Ok("当前会话没有后台任务。".to_string());
            }
            let lines: Vec<String> = list
                .iter()
                .map(|t| {
                    let kind = if t.is_daemon { "daemon" } else { "task" };
                    let code = t
                        .exit_code
                        .map(|c| format!(" exit={c}"))
                        .unwrap_or_default();
                    let secs = (t.duration_ms as f64) / 1000.0;
                    format!(
                        "- {} [{}][{}]{} ({:.1}s) {}",
                        t.id, kind, t.status, code, secs, t.label
                    )
                })
                .collect();
            Ok(format!(
                "后台任务（{} 个）：\n{}",
                list.len(),
                lines.join("\n")
            ))
        }
        "status" | "logs" => {
            let id = v
                .get("task_id")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("缺少 task_id 参数")?;
            let tail_lines = v.get("tail_lines").and_then(Value::as_u64).unwrap_or(60) as usize;
            let (sum, text) = mgr.read_logs(id, tail_lines)?;
            let code = sum
                .exit_code
                .map(|c| format!("exit={c}"))
                .unwrap_or_else(|| "exit=-".to_string());
            let secs = (sum.duration_ms as f64) / 1000.0;
            let body = if text.trim().is_empty() {
                "（暂无输出）".to_string()
            } else {
                text
            };
            Ok(format!(
                "任务 {} | 状态={} | {} | 耗时={:.1}s | daemon={}\n命令：{}\n日志：{}\n--- 输出尾部 ---\n{}",
                sum.id, sum.status, code, secs, sum.is_daemon, sum.command, sum.log_path, body
            ))
        }
        "kill" | "stop" => {
            let id = v
                .get("task_id")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("缺少 task_id 参数")?;
            let sum = mgr.kill(id)?;
            Ok(format!(
                "已停止后台任务 {}（状态={}）。",
                sum.id, sum.status
            ))
        }
        other => Err(format!(
            "未知 action: {other}（支持 list / status / logs / kill）"
        )),
    }
}
