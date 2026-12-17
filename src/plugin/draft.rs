//! 模型自产插件 draft 隔离区。
//!
//! `source=model_generated` 的插件走 draft 隔离区：**只在内存**（不入盘，服务重启即失），
//! **权限一律清空**（最低权限，连 notify 都没有），工具可编译进 WASM 引擎供当前使用。
//! 用户一键「转正」后落盘持久化、来源改 `user`。
//!
//! 与定稿的差异（如实记录）：定稿说「仅当前会话生效」；v1 的生命周期是「到重启」——
//! 多会话同见。会话级隔离要给清单/面板/总线全链路加 session 过滤，在还没有真实生产者
//! （模型生成插件的工具链属 ）之前是纯成本，故先做重启粒度，语义留口。
//!
//! 隔离边界：draft 插件能做什么由「权限清空 + WASM 纯计算沙箱（零宿主函数）」物理保证，
//! 不靠自觉；面板 iframe 不透明源、postMessage 白名单校验权限（全部为空 ⇒ 全拒）。

use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

use serde_json::{Value, json};

use crate::observability::{EventType, try_event};

/// 单个 draft 插件：规范化后的清单 + 内存文件（相对路径 → 内容，全部文本）。
#[derive(Debug, Clone)]
pub struct Draft {
    pub name: String,
    /// 已规范化：apiVersion=1、source=model_generated
    pub manifest: Value,
    pub files: BTreeMap<String, Vec<u8>>,
    /// 已编译进 WASM 引擎的工具文件名（None = 纯面板草稿）
    pub tool_file: Option<String>,
    /// 转正时工具文件应去的目录（由 wasm 引擎登记时回填）
    pub tool_loaded: bool,
}

static DRAFTS: OnceLock<RwLock<BTreeMap<String, Draft>>> = OnceLock::new();

fn store() -> &'static RwLock<BTreeMap<String, Draft>> {
    DRAFTS.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// 单文件大小上限与数量上限（draft 是模型现场生成的，卡死爆炸面）。
const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 32;

/// 插件目录名合法性（draft 提交与插件页「新建插件」共用同一把尺子）。
pub(crate) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && !crate::storage::is_dos_reserved_name(name)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// draft 内文件键必须是**纯相对路径**：只允许 Normal 组件，拒绝盘符/根/父级/分隔符/冒号。
///
/// 2026-11-02 审计实测：原校验只查 `..`、反斜杠和打头 `/`，`C:/Users/.../x.bat` 这种
/// 盘符绝对路径全部放行；`promote()` 的 `dir.join(rel)` 在 Windows 上遇到绝对路径会
/// 整体替换基目录 → 任意文件写（且 install 判 Normal，默认档静默执行）。
/// 文件表键是否是清单文件（任意目录下的 manifest.json，大小写不敏感）。
fn is_manifest_key(rel: &str) -> bool {
    rel.rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("manifest.json"))
}

fn safe_file_key(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > 128 || rel.contains('\\') || rel.contains('\0') {
        return false;
    }
    let p = std::path::Path::new(rel);
    let mut segs = 0usize;
    for c in p.components() {
        // Prefix(RootDir 前面那个盘符/UNC) / RootDir / CurDir / ParentDir 一律拒
        if !matches!(c, std::path::Component::Normal(_)) {
            return false;
        }
        segs += 1;
    }
    // 空段（`a//b`、`a/`）与总段数为 0 都拒：键要和 files 里完全一致，别留歧义
    if segs == 0
        || !rel
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
    {
        return false;
    }
    // DOS 设备名（CON/PRN/AUX/NUL/COM1-9/LPT1-9，任意扩展名）整段拒：
    // Windows 下 `dir/CON` 仍会触发设备重定向（storage 里同一把尺子）
    !rel.split('/').any(crate::storage::is_dos_reserved_name)
}

/// 提交一个 draft（模型自产插件的唯一入口）。规范化清单并做完整性校验；
/// 带 tool_file 时现场编译，编译失败整体拒绝。
pub fn submit(
    name: &str,
    manifest: &Value,
    files: &BTreeMap<String, String>,
) -> Result<(), String> {
    if !safe_name(name) {
        return Err("插件名非法（仅字母数字与 - _ .，且不能是 . 或 ..）".into());
    }
    if !manifest.is_object() {
        return Err("manifest 必须是 JSON 对象".into());
    }
    // 契约校验：apiVersion 不匹配直接拒（与磁盘插件同一把尺子）
    crate::plugin::contract::check_api_version(manifest)?;
    // 与磁盘插件重名 → 拒（避免「同名覆盖内置」的迷惑性）
    if crate::plugin::ui::resolve_asset(name, "manifest.json").is_ok() {
        return Err(format!("已存在同名插件（{name}），换一个名字"));
    }
    if crate::plugin::wasm::has_plugin(name) {
        return Err(format!("已存在同名工具插件（{name}），换一个名字"));
    }
    if files.is_empty() {
        return Err("files 为空：至少要有 UI 文件或工具文件".into());
    }
    if files.len() > MAX_FILES {
        return Err(format!("文件数超上限（{MAX_FILES}）"));
    }
    let mut bin: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (rel, content) in files {
        if !safe_file_key(rel) {
            return Err(format!("文件名非法: {rel}（只允许纯相对路径）"));
        }
        // manifest.json 只能由 manifest 参数生成、由本函数规范化；files 里夹带同名
        // 文件会在 promote 时覆盖净化后的清单（伪造权限/来源），一律拒（C09）。
        if is_manifest_key(rel) {
            return Err("files 不能包含 manifest.json（清单只认 manifest 参数）".into());
        }
        if content.len() > MAX_FILE_BYTES {
            return Err(format!("文件过大（{rel}，上限 {MAX_FILE_BYTES} 字节）"));
        }
        bin.insert(rel.clone(), content.as_bytes().to_vec());
    }
    // 规范化：来源强制 model_generated
    let mut mf = manifest.clone();
    mf["source"] = json!(crate::plugin::contract::ORIGIN_MODEL);

    // host UI 完整性：ui.mount / ui.install 指向的文件必须真实存在
    let ui = mf.get("ui").and_then(Value::as_object);
    let mount = ui
        .and_then(|o| o.get("mount"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let install = ui
        .and_then(|o| o.get("install"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !mount.is_empty() && !bin.contains_key(&mount) {
        return Err(format!("ui.mount {mount} 不在 files 里"));
    }
    if !install.is_empty() && !bin.contains_key(&install) {
        return Err(format!("ui.install {install} 不在 files 里"));
    }

    // 工具：tool_file 指向 files 里的 .wat/.wasm，现场编译（失败整体拒绝）
    let tool_file = mf
        .get("tool_file")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut tool_loaded = false;
    if let Some(tf) = &tool_file {
        let bytes = bin
            .get(tf)
            .ok_or_else(|| format!("tool_file {tf} 不在 files 里"))?
            .clone();
        crate::plugin::wasm::load_inline(name, &bytes).map_err(|e| format!("工具编译失败: {e}"))?;
        tool_loaded = true;
    }

    let draft = Draft {
        name: name.to_string(),
        manifest: mf,
        files: bin,
        tool_file,
        tool_loaded,
    };
    store()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name.to_string(), draft);
    try_event(
        EventType::State,
        json!({ "kind": "plugin.draft_submitted", "plugin": name, "files": files.len(), "tools": tool_loaded }),
    );
    Ok(())
}

/// 全部 draft（按名字序，稳定）。
pub fn list() -> Vec<Draft> {
    store()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect()
}

pub fn get(name: &str) -> Option<Draft> {
    store()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .cloned()
}

/// draft 内文件读取（serve_ext 的内存 overlay；rel 为空 = 默认 UI 文件）。
/// 键必须与 files 里的键完全一致（不做路径拼接 ⇒ 构造上无穿越）。
pub fn read_file(name: &str, rel: &str) -> Option<Vec<u8>> {
    let d = get(name)?;
    let rel = rel.trim().replace('\\', "/");
    let rel = if rel.is_empty() {
        d.manifest
            .get("ui")
            .and_then(Value::as_object)
            .and_then(|o| o.get("mount").or_else(|| o.get("install")))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else {
        rel
    };
    if rel.is_empty() {
        None
    } else {
        d.files.get(&rel).cloned()
    }
}

/// draft 的默认 UI 文件名（serve_ext 的空 rel 用；优先 mount，其次 install）。
pub fn default_ui_file(name: &str) -> Option<String> {
    get(name).and_then(|d| {
        d.manifest
            .get("ui")
            .and_then(Value::as_object)
            .and_then(|o| o.get("mount").or_else(|| o.get("install")))
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

/// 一键转正：全部文件落 `plugins/<name>/`（目录合并：manifest.json + 面板页 +
/// 工具文件同住一个目录，一次写盘），来源改 `user`；随后重扫 WASM 注册表并移除
/// draft。返回落盘路径列表。
pub fn promote(name: &str) -> Result<Vec<String>, String> {
    let d = get(name).ok_or_else(|| format!("没有名为 {name} 的 draft"))?;
    let app_root = crate::config::data_root();
    let mut written: Vec<String> = Vec::new();

    let mut mf = d.manifest.clone();
    mf["source"] = json!(crate::plugin::contract::ORIGIN_USER);

    // 目录合并：一个插件一个目录，manifest + 面板页 + 工具文件一次写盘
    let dir = crate::plugin::wasm::plugins_dir()
        .unwrap_or_else(|| app_root.join(crate::plugin::ui::DIR))
        .join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("建插件目录失败: {e}"))?;
    let mf_path = dir.join("manifest.json");
    crate::fsx::write_atomic_str(
        &mf_path,
        &serde_json::to_string_pretty(&mf).unwrap_or_default(),
    )
    .map_err(|e| format!("写 manifest 失败: {e}"))?;
    written.push(mf_path.display().to_string());
    for (rel, bytes) in &d.files {
        // 双保险：提交时已经校验过一次；转正落盘前再验一次（构造上杜绝 join 逃逸，
        // 哪怕 draft 是旧版本内存里留下的 / 未来有别的写入面）。
        if !safe_file_key(rel) {
            return Err(format!("文件名非法: {rel}（拒绝落盘）"));
        }
        // 旧版本内存里留下的 draft / 其他写入面兜底：清单只认上面这份净化版
        if is_manifest_key(rel) {
            return Err("草稿文件表不能包含 manifest.json（拒绝覆盖净化清单）".into());
        }
        let p = dir.join(rel);
        crate::fsx::write_atomic(&p, bytes).map_err(|e| format!("写 {rel} 失败: {e}"))?;
        written.push(p.display().to_string());
    }
    if d.tool_file.is_some() {
        crate::plugin::wasm::rescan();
    }

    store()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(name);
    try_event(
        EventType::State,
        json!({ "kind": "plugin.draft_promoted", "plugin": name, "paths": written.len() }),
    );
    Ok(written)
}

/// 丢弃一个 draft（用户不要了 / 换会话清理）。返回是否确有删除。
pub fn discard(name: &str) -> bool {
    let removed = store()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(name)
        .is_some();
    if removed {
        crate::plugin::wasm::remove_inline(name);
        try_event(
            EventType::State,
            json!({ "kind": "plugin.draft_discarded", "plugin": name }),
        );
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ECHO_WAT: &str = r#"
(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "{\"tools\":[{\"name\":\"echo\",\"description\":\"echo\",\"schema\":{\"type\":\"object\"}}]}\00")
  (func (export "alloc") (param $n i32) (result i32) (i32.const 4096))
  (func $pack (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "describe") (result i64) (call $pack (i32.const 1024) (i32.const 0)))
  (func (export "run") (param i32 i32 i32 i32) (result i64) (call $pack (i32.const 0) (i32.const 0))))"#;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn submit_normalizes_source_and_validates_ui() {
        let mf = json!({
            "apiVersion": 1,
            "source": "user", // 提交者自称 user 也会被强制改成 model_generated
            "title": "草稿面板",
            "ui": { "mount": "ui.js" },
        });
        let f = files(&[("ui.js", "export function mount(){}")]);
        submit("draft-a", &mf, &f).unwrap();
        let d = get("draft-a").unwrap();
        assert_eq!(
            d.manifest["source"], "model_generated",
            "来源强制 model_generated"
        );
        assert!(d.tool_file.is_none());
        assert!(read_file("draft-a", "").is_some(), "rel 空 = 默认 UI");
        assert!(read_file("draft-a", "ui.js").is_some());
        assert!(
            read_file("draft-a", "../evil").is_none(),
            "非键名一律取不到"
        );
        discard("draft-a");
    }

    #[test]
    fn submit_rejects_manifest_in_files() {
        // files 里夹 manifest.json 会在 promote 时覆盖净化清单（提权）
        let mf = json!({"apiVersion": 1, "ui": {"mount": "ui.js"}});
        for name in ["manifest.json", "sub/manifest.json", "Manifest.JSON"] {
            let f = files(&[("ui.js", "x"), (name, "{\"x\":1}")]);
            assert!(submit("draft-mf", &mf, &f).is_err(), "{name} 应被拒");
        }
        assert!(get("draft-mf").is_none());
        discard("draft-mf");
    }

    #[test]
    fn submit_rejects_bad_contract_and_conflicts() {
        let f = files(&[("ui.js", "x")]);
        // apiVersion 不匹配 → 拒（与磁盘插件同一把尺子）
        let mf = json!({"apiVersion": 9, "ui": {"mount": "ui.js"}});
        assert!(submit("draft-bad", &mf, &f).is_err());
        // UI 文件缺失 → 拒
        let mf = json!({"apiVersion": 1, "ui": {"mount": "ui.js"}});
        assert!(submit("draft-bad", &mf, &files(&[])).is_err());
        // 非法名字 → 拒
        assert!(submit("../evil", &json!({"apiVersion": 1}), &f).is_err());
    }

    #[test]
    fn tool_draft_compiles_inline_and_promotes_to_disk() {
        // 与 wasm 测试族同一把注册表锁：promote 后有 has_plugin 断言，并行测试的
        // scan_and_load 会整表换掉注册表（实测曾在断言与清理之间插入，断言挂、
        // 落盘残留 plugins/draft-calc，后续所有跑全撞同名冲突）
        let _g = crate::plugin::REGISTRY_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mf = json!({"apiVersion": 1, "title": "草稿计算器", "tool_file": "calc.wat"});
        let f = files(&[("calc.wat", ECHO_WAT)]);
        submit("draft-calc", &mf, &f).unwrap();
        assert!(get("draft-calc").unwrap().tool_loaded, "工具应已编译进引擎");
        assert!(crate::plugin::wasm::has_plugin("draft-calc"));

        let paths = promote("draft-calc").unwrap();
        assert!(
            paths.iter().any(|p| p.contains("plugins")),
            "工具半边应落 plugins 目录: {paths:?}"
        );
        assert!(get("draft-calc").is_none(), "转正后 draft 移除");
        assert!(
            crate::plugin::wasm::has_plugin("draft-calc"),
            "重扫后仍在注册表"
        );
        // 落盘的 manifest 来源应为 user
        let mf_path = paths.iter().find(|p| p.ends_with("manifest.json")).unwrap();
        let text = std::fs::read_to_string(mf_path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["source"], "user");
        assert_eq!(v["apiVersion"], 1);
        // 清理落盘产物（测试不污染源码树）
        let dir = std::path::Path::new(mf_path).parent().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 2026-11-02 审计 P0：文件键只许纯相对路径——盘符/根/UNC/`..`/DOS 设备名全拒。
    #[test]
    fn file_keys_must_be_plain_relative_paths() {
        for bad in [
            "C:/Windows/System32/x.bat",
            r"C:\Windows\x.bat",
            "/etc/passwd",
            "../escape.html",
            "a/../../b.html",
            "//server/share/x.html",
            "con.json",
            "a//b.html",
            "a/",
            "sub/../../x.html",
        ] {
            assert!(!safe_file_key(bad), "{bad} 应被拒");
        }
        for ok in ["index.html", "assets/app.js", "a-b_c.d"] {
            assert!(safe_file_key(ok), "{ok} 应放行");
        }
    }

    /// 转正落盘前再验一次：就算 draft 内存里被塞了绝对路径，也不能写出去。
    #[test]
    fn promote_refuses_escaped_file_key() {
        let mut files = BTreeMap::new();
        files.insert("C:/pawch-escape-test.txt".to_string(), b"x".to_vec());
        let d = Draft {
            name: "escape-test".into(),
            manifest: json!({ "apiVersion": 1 }),
            files,
            tool_file: None,
            tool_loaded: false,
        };
        store()
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert("escape-test".into(), d);
        let target = std::path::Path::new("C:/pawch-escape-test.txt");
        let existed = target.exists();
        let err = promote("escape-test").unwrap_err();
        assert!(err.contains("文件名非法"), "应拒绝落盘: {err}");
        assert_eq!(target.exists(), existed, "绝不能写出目标文件");
        if let Some(dir) = crate::plugin::wasm::plugins_dir() {
            let _ = std::fs::remove_dir_all(dir.join("escape-test"));
        }
        discard("escape-test");
    }
}
