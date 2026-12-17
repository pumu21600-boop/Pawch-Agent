//! ask：阻塞式提问（ZCode AskUserQuestion 同款，2026-11-03 交接清单第 2 项）。
//!
//! 语义（ZCode 源码 ask-user-question.ts）：agent 需要用户决策时调用，未回答前
//! 本轮挂起；一次可问 1~4 题（2026-11-25 补齐），每题 2~4 个选项 + Other 自由输入
//! （界面自动提供，参数里不许自带）+ 可多选。**无人值守（定时/子代理/组件总线）禁用**
//! ——ZCode 同款：没人在场不许挂起等答案，模型应按已有信息自己决定并说明。
//! 与审批门并存不混淆：审批是权限闸，提问是方案决策。
//!
//! 挂起机制与审批门同构：oneshot + 全局注册表，答案经 POST /api/ask 回写；
//! 取消/打断由 exec_with_cancel 丢弃本 future，Drop 守卫负责清注册表；
//! 界面断流（壳/页签关闭）用 500ms 探测发现后作废。无硬超时（ZCode 语义：挂到
//! 回答为止），用户想放弃就点提问卡上的「跳过」或「停止」。
//!
//! 一次调用的数据形状：参数 `questions:[{question,header,options,multiSelect}]`
//! （旧单题平铺参数继续接受）；SSE `ask_request` 带整组 `questions`；作答
//! `{answers:[{selected:[],other:""}]}`（旧的 `{selected,other}` 继续接受）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

use super::ExecConfig;

type Sender = tokio::sync::oneshot::Sender<Value>;

fn pending() -> &'static Mutex<HashMap<String, Sender>> {
    static P: OnceLock<Mutex<HashMap<String, Sender>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// POST /api/ask：用户答案回写（server 层调用）。false = id 不存在（已过期/已作废）。
pub fn decide(id: &str, answer: Value) -> bool {
    let tx = pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
    match tx {
        Some(tx) => tx.send(answer).is_ok(),
        None => false,
    }
}

struct PendingGuard(String);
impl Drop for PendingGuard {
    fn drop(&mut self) {
        pending()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// 一题的校验结果。header 截到 12 字（与 ZCode 的 chip 口径一致）。
struct Question {
    question: String,
    header: String,
    options: Vec<(String, String)>,
    multi: bool,
}

impl Question {
    fn options_json(&self) -> Vec<Value> {
        self.options
            .iter()
            .map(|(l, d)| json!({"label": l, "description": d}))
            .collect()
    }

    fn json(&self) -> Value {
        json!({
            "header": self.header,
            "question": self.question,
            "multiSelect": self.multi,
            "options": self.options_json(),
        })
    }
}

/// 用户对一题的回答；selected 与 other 都空 = 没答（跳过）。
#[derive(Default, Clone)]
struct Answer {
    selected: Vec<String>,
    other: String,
}

impl Answer {
    fn is_empty(&self) -> bool {
        self.selected.is_empty() && self.other.is_empty()
    }

    fn text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.selected.is_empty() {
            parts.push(self.selected.join("、"));
        }
        if !self.other.is_empty() {
            parts.push(format!("用户补充：{}", self.other));
        }
        parts.join("；")
    }
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 解析参数：新形状 questions:[...]；旧单题平铺形状（question/options/...）也接受。
fn parse_questions(v: &Value) -> Result<Vec<Question>, String> {
    let items: Vec<&Value> = match v.get("questions") {
        Some(qs) => {
            let arr = qs.as_array().ok_or("questions 要是数组：一次 1~4 个问题")?;
            if arr.is_empty() || arr.len() > 4 {
                return Err(format!("questions 要 1~4 个问题（给了 {}）", arr.len()));
            }
            arr.iter().collect()
        }
        None => {
            if v.get("question").is_none() {
                return Err("缺少 questions：给 1~4 个问题（每个问题 2~4 个选项）".to_string());
            }
            vec![v]
        }
    };

    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        out.push(parse_one(item, i + 1)?);
    }
    // 题目文本唯一（ZCode 同款）：回给模型按题面区分答案，重复会分不清
    for i in 0..out.len() {
        for j in (i + 1)..out.len() {
            if out[i].question == out[j].question {
                return Err(format!(
                    "第 {} 题与第 {} 题的 question 重复：{}（同一轮里题目必须互不相同）",
                    i + 1,
                    j + 1,
                    out[i].question
                ));
            }
        }
    }
    Ok(out)
}

fn parse_one(v: &Value, idx: usize) -> Result<Question, String> {
    let question = v
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if question.is_empty() {
        return Err(format!(
            "第 {idx} 题缺少 question：把问题完整问出来（具体、以问号结尾）"
        ));
    }
    let opts = v
        .get("options")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("第 {idx} 题缺少 options：2~4 个选项数组"))?;
    if !(2..=4).contains(&opts.len()) {
        return Err(format!(
            "第 {idx} 题的 options 要 2~4 个（给了 {}）",
            opts.len()
        ));
    }
    let mut options: Vec<(String, String)> = Vec::with_capacity(opts.len());
    for (i, o) in opts.iter().enumerate() {
        let label = o
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if label.is_empty() {
            return Err(format!("第 {idx} 题第 {} 个选项缺 label", i + 1));
        }
        if label.eq_ignore_ascii_case("other") {
            return Err(format!(
                "第 {idx} 题不要自带 Other 选项：自由输入由界面自动提供"
            ));
        }
        if options.iter().any(|(l, _)| l == label) {
            return Err(format!(
                "第 {idx} 题选项 label 重复：{label}（同一题内 label 必须唯一）"
            ));
        }
        let desc = o.get("description").and_then(Value::as_str).unwrap_or("");
        options.push((label.to_string(), desc.to_string()));
    }
    let multi = v
        .get("multiSelect")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let header = v
        .get("header")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(12).collect::<String>())
        .unwrap_or_default();
    Ok(Question {
        question: question.to_string(),
        header,
        options,
        multi,
    })
}

/// 答案解析：新形状 answers 数组按题序对齐（缺项 = 没答）；旧单题形状
/// 顶层 selected/other 落到第一题。
fn parse_answers(v: &Value, n: usize) -> Vec<Answer> {
    let mut out = vec![Answer::default(); n];
    if let Some(arr) = v.get("answers").and_then(Value::as_array) {
        for (i, item) in arr.iter().take(n).enumerate() {
            if let Some(obj) = item.as_object() {
                out[i].selected = str_list(obj.get("selected"));
                out[i].other = obj
                    .get("other")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
            }
        }
        return out;
    }
    if let Some(first) = out.first_mut() {
        first.selected = str_list(v.get("selected"));
        first.other = v
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
    }
    out
}

/// 回给模型的文本：三分支照现有口径（零回答不视为拒绝、不编造偏好）；
/// 多题时逐题列出已答，未答的题单独点名。
fn format_answer(questions: &[Question], answers: &[Answer], dismissed: bool) -> String {
    let answered: Vec<(usize, String)> = answers
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.is_empty())
        .map(|(i, a)| (i, a.text()))
        .collect();

    if answered.is_empty() {
        if questions.len() == 1 {
            return if dismissed {
                format!(
                    "用户没有回答这个问题（直接关掉了提问）：「{}」。请按你自己的最佳判断继续，\
                     不要把这当成拒绝，也不要编造用户偏好。",
                    questions[0].question
                )
            } else {
                format!(
                    "用户没有给出答案：「{}」。请按你自己的最佳判断继续，\
                     不要把这当成拒绝，也不要编造用户偏好。",
                    questions[0].question
                )
            };
        }
        let list = questions
            .iter()
            .map(|q| format!("「{}」", q.question))
            .collect::<Vec<_>>()
            .join("");
        return if dismissed {
            format!(
                "用户没有回答这些问题（直接关掉了提问）：{list}。请按你自己的最佳判断继续，\
                 不要把这当成拒绝，也不要编造用户偏好。"
            )
        } else {
            format!(
                "用户没有给出任何答案：{list}。请按你自己的最佳判断继续，\
                 不要把这当成拒绝，也不要编造用户偏好。"
            )
        };
    }

    let answered_text = answered
        .iter()
        .map(|(i, t)| format!("「{}」= {}", questions[*i].question, t))
        .collect::<Vec<_>>()
        .join("；");
    if answered.len() == questions.len() {
        let tail = if questions.len() == 1 {
            "这个回答"
        } else {
            "这些回答"
        };
        return format!("用户已回答：{answered_text}。请基于{tail}继续。");
    }
    let skipped: Vec<String> = (0..questions.len())
        .filter(|i| !answered.iter().any(|(j, _)| j == i))
        .map(|i| format!("「{}」", questions[i].question))
        .collect();
    format!(
        "用户已回答：{answered_text}。还有 {} 个问题没有回答：{}——请按你自己的最佳判断处理，\
         不要编造用户偏好。",
        skipped.len(),
        skipped.join("")
    )
}

/// ask 等待策略：一直等（默认）或 N 秒后自动继续。
fn wait_policy() -> (bool, u64) {
    let (forever, secs) = crate::config::settings::shared_settings()
        .and_then(|h| {
            h.read()
                .ok()
                .map(|s| (s.ask_wait_forever, s.ask_timeout_secs))
        })
        .unwrap_or((None, None));
    let secs = secs.filter(|n| *n > 0).unwrap_or(300).min(86400);
    (forever.unwrap_or(true), secs)
}

fn timeout_text(questions: &[Question], secs: u64) -> String {
    let list = questions
        .iter()
        .map(|q| format!("「{}」", q.question))
        .collect::<Vec<_>>()
        .join("");
    if questions.len() == 1 {
        format!(
            "用户 {secs} 秒内没有回答这个问题：{list}。已自动继续，请按你自己的最佳判断处理，\
             不要编造用户偏好。"
        )
    } else {
        format!(
            "用户 {secs} 秒内没有回答这些问题：{list}。已自动继续，请按你自己的最佳判断处理，\
             不要编造用户偏好。"
        )
    }
}

async fn wait_deadline(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending::<()>().await,
    }
}

pub async fn run(args: &str, cfg: &ExecConfig) -> Result<String, String> {
    let sink = match &cfg.ask {
        Some(s) => s.clone(),
        None => return Err(
            "ask 提问工具在无人值守任务（定时任务/子代理/程序化调用）中不可用：没有用户在场回答。\
                 请按已有信息自己定一个合理的默认值继续，并在回答里说明你的选择。"
                .to_string(),
        ),
    };
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let questions = parse_questions(&v)?;
    let (wait_forever, timeout_secs) = wait_policy();
    let deadline = (!wait_forever)
        .then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_secs));

    let id = uuid::Uuid::new_v4().simple().to_string();
    let (tx, mut rx) = tokio::sync::oneshot::channel::<Value>();
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), tx);
    let _guard = PendingGuard(id.clone());

    // 推给前端（本轮 SSE 流）：与 approval_request 同通道同风格。
    // questions 是整组题；平铺的第一题字段留着兼容旧前端（旧版本只会渲染一题）。
    let first = &questions[0];
    (sink.send)(json!({
        "ask_request": {
            "id": id, "session": sink.session, "count": questions.len(),
            "header": first.header, "question": first.question,
            "multiSelect": first.multi, "options": first.options_json(),
            "questions": questions.iter().map(Question::json).collect::<Vec<_>>(),
            // 0 = 一直等；>0 = 到点自动继续（界面显示提示用）
            "timeout_secs": if wait_forever { 0 } else { timeout_secs },
        }
    }));
    crate::observability::event(
        crate::observability::EventType::State,
        json!({
            "kind": "ask.requested", "id": id, "session": sink.session,
            "count": questions.len(), "question": first.question,
        }),
    );

    // 等答案：无超时（挂到回答/跳过为止）；界面断流 = 没人能看到这个问题，作废
    let answer = loop {
        tokio::select! {
            r = &mut rx => {
                break r.map_err(|_| "提问通道已关闭".to_string())?;
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {
                if (sink.closed)() {
                    return Err("提问已作废：界面连接断开，没人能看到这个问题".to_string());
                }
            }
            _ = wait_deadline(deadline) => {
                (sink.send)(json!({
                    "ask_timeout": { "id": id, "session": sink.session }
                }));
                crate::observability::event(
                    crate::observability::EventType::State,
                    json!({
                        "kind": "ask.timeout", "id": id, "session": sink.session,
                        "count": questions.len(), "timeout_secs": timeout_secs,
                    }),
                );
                return Ok(timeout_text(&questions, timeout_secs));
            }
        }
    };

    let dismissed = answer
        .get("dismissed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let answers = parse_answers(&answer, questions.len());
    let answered_n = answers.iter().filter(|a| !a.is_empty()).count();
    crate::observability::event(
        crate::observability::EventType::State,
        json!({
            "kind": "ask.answered", "id": id,
            "answered": answered_n, "skipped": questions.len() - answered_n,
        }),
    );

    Ok(format_answer(&questions, &answers, dismissed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SandboxConfig;
    use std::sync::Arc;

    /// 挂起测试共用全局注册表（pending() 是进程级的），必须串行跑；
    /// 否则两个测试会抢到对方的 id。
    static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn cfg(sink: Option<Arc<crate::core::agent::AskSink>>) -> ExecConfig {
        ExecConfig {
            sandbox: SandboxConfig::default(),
            max_chars: 8000,
            unsandboxed: false,
            fs_unconfined: false,
            cpu_percent: 0,
            workspace: crate::tools::workspace_root(),
            cancel: None,
            ask: sink,
        }
    }

    fn sink_capture() -> (Arc<crate::core::agent::AskSink>, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let sent2 = sent.clone();
        let sink = Arc::new(crate::core::agent::AskSink {
            session: "s1".into(),
            send: Box::new(move |v| {
                sent2.lock().unwrap_or_else(|e| e.into_inner()).push(v);
            }),
            closed: Box::new(|| false),
        });
        (sink, sent)
    }

    /// 单测里事件日志器可能还没初始化；按其他模块测试的惯例落到临时目录，
    /// 已有 logger 时 init 会失败但无碍（全局只能设一次）。
    fn ensure_logger() {
        let dir = std::env::temp_dir().join(format!("pawch-ask-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::observability::init(
            &dir,
            "ask-test.jsonl",
            format!("ask-test-{}", uuid::Uuid::new_v4()),
        );
    }

    /// 跑一次提问，等注册表出现 id 后回写答案；返回（模型可见结果, 推给界面的事件）。
    async fn ask_with_answer(args: &str, answer: Value) -> (String, Vec<Value>) {
        let _guard = TEST_LOCK.lock().await;
        ensure_logger();
        let (sink, sent) = sink_capture();
        let c = cfg(Some(sink));
        let args = args.to_string();
        let h = tokio::spawn(async move { run(&args, &c).await });
        let mut id = String::new();
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            if let Some(k) = pending()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .next()
                .cloned()
            {
                id = k;
                break;
            }
        }
        assert!(!id.is_empty(), "提问应已注册");
        assert!(decide(&id, answer), "回写应命中");
        let out = h.await.unwrap().unwrap();
        let events = sent.lock().unwrap_or_else(|e| e.into_inner()).clone();
        (out, events)
    }

    fn q(text: &str) -> Value {
        json!({
            "question": text,
            "options": [
                {"label": "a", "description": ""},
                {"label": "b", "description": ""},
            ]
        })
    }

    #[tokio::test]
    async fn headless_disabled() {
        let err = run(r#"{"questions":[{"question":"？","options":[{"label":"a","description":""},{"label":"b","description":""}]}]}"#, &cfg(None))
            .await
            .unwrap_err();
        assert!(err.contains("无人值守"), "{err}");
    }

    #[tokio::test]
    async fn validates_shape() {
        let sink = cfg(Some(test_sink()));
        // 旧单题形状：缺 question / label 重复 / 自带 Other / 选项太少
        assert!(
            run(r#"{"options":[{"label":"a"},{"label":"b"}]}"#, &sink)
                .await
                .is_err()
        );
        assert!(
            run(
                r#"{"question":"？","options":[{"label":"a"},{"label":"b"},{"label":"a"}]}"#,
                &sink
            )
            .await
            .is_err(),
            "label 重复要报错"
        );
        assert!(
            run(
                r#"{"question":"？","options":[{"label":"Other"},{"label":"b"}]}"#,
                &sink
            )
            .await
            .is_err(),
            "不许自带 Other"
        );
        assert!(
            run(r#"{"question":"？","options":[{"label":"a"}]}"#, &sink)
                .await
                .is_err()
        );

        // 新形状：0 题 / 5 题 / 题目重复 / 第 2 题选项重复都要拒
        assert!(run(r#"{"questions":[]}"#, &sink).await.is_err());
        let five = json!({"questions": [q("1？"), q("2？"), q("3？"), q("4？"), q("5？")]});
        assert!(run(&five.to_string(), &sink).await.is_err(), "最多 4 题");
        let dup = json!({"questions": [q("同一个？"), q("同一个？")]});
        assert!(
            run(&dup.to_string(), &sink).await.is_err(),
            "题目文本要唯一"
        );
        let dup_opt = json!({"questions": [{
            "question": "选一个？",
            "options": [{"label": "a"}, {"label": "a"}]
        }]});
        assert!(run(&dup_opt.to_string(), &sink).await.is_err());
    }

    #[tokio::test]
    async fn waits_for_answer_and_formats() {
        let (out, events) = ask_with_answer(
            r#"{"question":"用哪个？","header":"方案","options":[{"label":"甲","description":"快"},{"label":"乙","description":"稳"}],"multiSelect":false}"#,
            json!({"selected": ["乙"]}),
        )
        .await;
        assert!(out.contains("用户已回答"), "{out}");
        assert!(out.contains("乙"), "{out}");
        // 旧形状事件仍带平铺首题字段
        let ev = &events[0]["ask_request"];
        assert_eq!(ev["count"], 1);
        assert_eq!(ev["question"], "用哪个？");
        assert_eq!(ev["header"], "方案");
    }

    #[tokio::test]
    async fn multi_questions_event_and_partial_answers() {
        let args = json!({"questions": [
            {
                "question": "用哪个库？", "header": "库",
                "options": [{"label": "甲", "description": "快"}, {"label": "乙", "description": "稳"}]
            },
            {
                "question": "要测试吗？", "header": "测试",
                "options": [{"label": "要", "description": ""}, {"label": "不要", "description": ""}],
                "multiSelect": true
            }
        ]})
        .to_string();
        let (out, events) = ask_with_answer(
            &args,
            json!({"answers": [{"selected": ["乙"]}, {"selected": [], "other": ""}]}),
        )
        .await;
        let ev = &events[0]["ask_request"];
        assert_eq!(ev["count"], 2);
        assert_eq!(ev["questions"][1]["question"], "要测试吗？");
        assert_eq!(ev["question"], "用哪个库？", "平铺首题兼容旧前端");
        assert!(out.contains("「用哪个库？」= 乙"), "{out}");
        assert!(out.contains("还有 1 个问题没有回答"), "{out}");
        assert!(out.contains("「要测试吗？」"), "{out}");
    }

    #[tokio::test]
    async fn multi_questions_all_answered_and_dismissed() {
        let args = json!({"questions": [
            {"question": "Q1？", "options": [{"label": "甲"}, {"label": "乙"}]},
            {"question": "Q2？", "options": [{"label": "丙"}, {"label": "丁"}]}
        ]})
        .to_string();
        let (out, _) = ask_with_answer(
            &args,
            json!({"answers": [
                {"selected": ["甲", "乙"]},
                {"selected": [], "other": "只测核心"}
            ]}),
        )
        .await;
        assert!(out.contains("「Q1？」= 甲、乙"), "{out}");
        assert!(out.contains("「Q2？」= 用户补充：只测核心"), "{out}");
        assert!(!out.contains("没有回答"), "{out}");
        assert!(out.contains("这些回答"), "{out}");

        let (out, _) = ask_with_answer(&args, json!({"dismissed": true})).await;
        assert!(
            out.contains("用户没有回答这些问题（直接关掉了提问）"),
            "{out}"
        );
        assert!(out.contains("「Q1？」"), "{out}");
        assert!(out.contains("「Q2？」"), "{out}");
    }

    #[test]
    fn timeout_text_says_auto_continue() {
        let qs = vec![Question {
            question: "用哪个？".into(),
            header: String::new(),
            options: vec![("甲".into(), String::new()), ("乙".into(), String::new())],
            multi: false,
        }];
        let t = timeout_text(&qs, 30);
        assert!(t.contains("30 秒"), "{t}");
        assert!(t.contains("用哪个？"), "{t}");
        assert!(t.contains("已自动继续"), "{t}");
        assert!(t.contains("不要编造用户偏好"), "{t}");
    }

    fn test_sink() -> Arc<crate::core::agent::AskSink> {
        Arc::new(crate::core::agent::AskSink {
            session: "s1".into(),
            send: Box::new(|_| {}),
            closed: Box::new(|| false),
        })
    }
}
