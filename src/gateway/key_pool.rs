//! 多 Key 池管理：粘性保缓存（Sticky-first）+ 进程内冷却熔断（Cooldown Circuit Breaker）。
//!
//! 设计要点：
//! 1. 健康时粘性锁定同一把 Key，保住 Anthropic / OpenAI / Gemini 按 Key 隔离的 Prompt Cache；
//! 2. 命中 429 限流按 `Retry-After`（缺失则 60s 指数退避）冷却；401/402/403 等鉴权/配额错误不写全局冷却，仅在本次请求内跳过；
//! 3. 下一步请求直接跳过冷却中的 Key（零无效往返）；若池内全部冷却，则兜底选最快到期的一把；
//! 4. 内存状态按 `sha256(base_url | key)` 索引，原始 Key 绝不进状态快照或日志。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFailKind {
    RateLimit,
    AuthOrQuota,
}

impl KeyFailKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            KeyFailKind::RateLimit => "rate_limit",
            KeyFailKind::AuthOrQuota => "auth_or_quota",
        }
    }
}

#[derive(Debug, Clone)]
struct KeyHealth {
    cooldown_until: Option<Instant>,
    reason: Option<KeyFailKind>,
    consecutive_failures: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyStatusDto {
    pub index: usize,
    pub hint: String,
    pub active: bool,
    pub state: String,
    pub cooldown_remaining_secs: u64,
    pub reason: Option<String>,
}

#[derive(Default)]
pub struct KeyPool {
    sticky: HashMap<String, usize>,
    health: HashMap<String, KeyHealth>,
}

fn norm_base(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn key_fp(base_url: &str, key: &str) -> String {
    let mut h = Sha256::new();
    h.update(norm_base(base_url).as_bytes());
    h.update(b"|");
    h.update(key.trim().as_bytes());
    hex::encode(&h.finalize()[..12])
}

pub fn key_tail_hint(key: &str) -> String {
    let k = key.trim();
    let n = k.chars().count();
    if n > 4 {
        let tail: String = k.chars().skip(n - 4).collect();
        format!("••••{tail}")
    } else if n > 0 {
        format!("••••{k}")
    } else {
        String::new()
    }
}

/// 从错误文本识别是否属于可轮换 Key 的故障类型。
pub fn classify_key_error(msg: &str) -> Option<KeyFailKind> {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("too many requests")
        || lower.contains("resource_exhausted")
    {
        return Some(KeyFailKind::RateLimit);
    }
    if lower.contains("401")
        || lower.contains("402")
        || lower.contains("403")
        || lower.contains("invalid_api_key")
        || lower.contains("api_key_invalid")
        || lower.contains("insufficient_quota")
        || lower.contains("insufficient_balance")
        || lower.contains("payment required")
        || lower.contains("quota")
        || lower.contains("unauthorized")
    {
        return Some(KeyFailKind::AuthOrQuota);
    }
    None
}

/// 从网关错误文本中解析 `(retry-after: Ns)` 提示。
pub fn parse_retry_after_secs(msg: &str) -> Option<u64> {
    let lower = msg.to_ascii_lowercase();
    let idx = lower.find("retry-after:")?;
    let rest = lower[idx + "retry-after:".len()..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok().filter(|&v| v > 0)
}

impl KeyPool {
    /// 返回按「粘性优先 + 跳过冷却中 Key」排序后的候选下标列表。
    /// 若所有 Key 都在冷却中，按剩余冷却时间从短到长返回兜底序列。
    pub fn select_ordered_indices(&self, base_url: &str, keys: &[&str]) -> Vec<usize> {
        self.select_ordered_indices_at(base_url, keys, Instant::now())
    }

    fn select_ordered_indices_at(&self, base_url: &str, keys: &[&str], now: Instant) -> Vec<usize> {
        let n = keys.len();
        if n == 0 {
            return Vec::new();
        }
        let start = self.sticky.get(&norm_base(base_url)).copied().unwrap_or(0) % n;
        let mut ready = Vec::with_capacity(n);
        let mut cooling: Vec<(usize, Duration)> = Vec::new();
        for offset in 0..n {
            let idx = (start + offset) % n;
            let fp = key_fp(base_url, keys[idx]);
            if let Some(until) = self.health.get(&fp).and_then(|h| h.cooldown_until)
                && until > now
            {
                cooling.push((idx, until.saturating_duration_since(now)));
            } else {
                ready.push(idx);
            }
        }
        if !ready.is_empty() {
            ready
        } else {
            cooling.sort_by_key(|(_, rem)| *rem);
            cooling.into_iter().map(|(i, _)| i).collect()
        }
    }

    pub fn mark_success(&mut self, base_url: &str, key: &str, idx: usize) {
        self.sticky.insert(norm_base(base_url), idx);
        let fp = key_fp(base_url, key);
        self.health.insert(
            fp,
            KeyHealth {
                cooldown_until: None,
                reason: None,
                consecutive_failures: 0,
            },
        );
    }

    pub fn mark_failure(
        &mut self,
        base_url: &str,
        key: &str,
        idx: usize,
        total_keys: usize,
        kind: KeyFailKind,
        retry_after_secs: Option<u64>,
    ) -> u64 {
        self.mark_failure_at(
            base_url,
            key,
            idx,
            total_keys,
            kind,
            retry_after_secs,
            Instant::now(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn mark_failure_at(
        &mut self,
        base_url: &str,
        key: &str,
        idx: usize,
        total_keys: usize,
        kind: KeyFailKind,
        retry_after_secs: Option<u64>,
        now: Instant,
    ) -> u64 {
        let fp = key_fp(base_url, key);
        let prev_fails = self
            .health
            .get(&fp)
            .map(|h| h.consecutive_failures)
            .unwrap_or(0);
        let next_fails = prev_fails.saturating_add(1);
        let cooldown_secs = match kind {
            KeyFailKind::RateLimit => {
                if let Some(ra) = retry_after_secs {
                    ra.clamp(5, 600)
                } else {
                    (60u64 << prev_fails.min(3)).min(300)
                }
            }
            // 鉴权/欠费/配额错误不写全局冷却：本次请求内由调用方跳过，用户充值或修复后下次请求可立即重试
            KeyFailKind::AuthOrQuota => return 0,
        };
        self.health.insert(
            fp,
            KeyHealth {
                cooldown_until: Some(now + Duration::from_secs(cooldown_secs)),
                reason: Some(kind),
                consecutive_failures: next_fails,
            },
        );
        if total_keys > 1 {
            let nb = norm_base(base_url);
            let cur = self.sticky.get(&nb).copied().unwrap_or(0) % total_keys;
            if cur == idx {
                self.sticky.insert(nb, (idx + 1) % total_keys);
            }
        }
        cooldown_secs
    }

    pub fn set_sticky(&mut self, base_url: &str, idx: usize) {
        self.sticky.insert(norm_base(base_url), idx);
    }

    pub fn clear_pool(&mut self, base_url: &str, keys: &[&str]) {
        self.sticky.remove(&norm_base(base_url));
        for k in keys {
            self.health.remove(&key_fp(base_url, k));
        }
    }

    pub fn snapshot(&self, base_url: &str, keys: &[&str]) -> Vec<KeyStatusDto> {
        let now = Instant::now();
        let n = keys.len();
        let sticky_idx = if n == 0 {
            0
        } else {
            self.sticky.get(&norm_base(base_url)).copied().unwrap_or(0) % n
        };
        keys.iter()
            .enumerate()
            .map(|(i, k)| {
                let fp = key_fp(base_url, k);
                let h = self.health.get(&fp);
                let rem = h
                    .and_then(|x| x.cooldown_until)
                    .filter(|&u| u > now)
                    .map(|u| u.saturating_duration_since(now).as_secs().max(1))
                    .unwrap_or(0);
                let is_active = i == sticky_idx && rem == 0;
                let state = if rem > 0 {
                    "cooling"
                } else if is_active {
                    "active"
                } else {
                    "ready"
                };
                KeyStatusDto {
                    index: i,
                    hint: key_tail_hint(k),
                    active: is_active,
                    state: state.to_string(),
                    cooldown_remaining_secs: rem,
                    reason: if rem > 0 {
                        h.and_then(|x| x.reason).map(|r| r.as_str().to_string())
                    } else {
                        None
                    },
                }
            })
            .collect()
    }
}

pub fn global() -> &'static Mutex<KeyPool> {
    static POOL: OnceLock<Mutex<KeyPool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(KeyPool::default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_preserves_cache_and_skips_cooling_key() {
        let mut pool = KeyPool::default();
        let keys = ["sk-1111", "sk-2222", "sk-3333"];
        let base = "https://api.example.com/v1";
        let t0 = Instant::now();

        // 初始粘性在 0
        assert_eq!(
            pool.select_ordered_indices_at(base, &keys, t0),
            vec![0, 1, 2]
        );
        pool.mark_success(base, keys[0], 0);
        assert_eq!(
            pool.select_ordered_indices_at(base, &keys, t0),
            vec![0, 1, 2]
        );

        // Key 0 触发 429 (Retry-After 45s) → 粘性切到 1，Key 0 在冷却期内被跳过
        let cd = pool.mark_failure_at(base, keys[0], 0, 3, KeyFailKind::RateLimit, Some(45), t0);
        assert_eq!(cd, 45);
        assert_eq!(
            pool.select_ordered_indices_at(base, &keys, t0 + Duration::from_secs(10)),
            vec![1, 2]
        );

        // 冷却到期后 Key 0 恢复可用，但粘性仍停在 1（保缓存）
        assert_eq!(
            pool.select_ordered_indices_at(base, &keys, t0 + Duration::from_secs(50)),
            vec![1, 2, 0]
        );
    }

    #[test]
    fn all_cooling_falls_back_to_soonest_expiring() {
        let mut pool = KeyPool::default();
        let keys = ["sk-aaaa", "sk-bbbb"];
        let base = "https://api.example.com";
        let t0 = Instant::now();

        pool.mark_failure_at(base, keys[0], 0, 2, KeyFailKind::RateLimit, Some(120), t0);
        pool.mark_failure_at(base, keys[1], 1, 2, KeyFailKind::RateLimit, Some(30), t0);

        // Key 1 的 30s 冷却比 Key 0 的 120s 更早到期 → 优先兜底 Key 1
        assert_eq!(
            pool.select_ordered_indices_at(base, &keys, t0 + Duration::from_secs(5)),
            vec![1, 0]
        );
    }

    #[test]
    fn auth_or_quota_does_not_globally_cooldown() {
        let mut pool = KeyPool::default();
        let keys = ["sk-1111", "sk-2222"];
        let base = "https://api.example.com";
        let t0 = Instant::now();

        let cd = pool.mark_failure_at(base, keys[0], 0, 2, KeyFailKind::AuthOrQuota, None, t0);
        assert_eq!(cd, 0);
        assert_eq!(pool.select_ordered_indices_at(base, &keys, t0), vec![0, 1]);
    }

    #[test]
    fn parses_retry_after_and_classifies_errors() {
        assert_eq!(
            parse_retry_after_secs("渠道返回 429 (retry-after: 42s): rate limit"),
            Some(42)
        );
        assert_eq!(
            classify_key_error("HTTP 429 Too Many Requests"),
            Some(KeyFailKind::RateLimit)
        );
        assert_eq!(
            classify_key_error("HTTP 401: Incorrect API key provided"),
            Some(KeyFailKind::AuthOrQuota)
        );
        assert_eq!(
            classify_key_error("HTTP 402: Payment Required"),
            Some(KeyFailKind::AuthOrQuota)
        );
        assert_eq!(classify_key_error("HTTP 404: Not Found"), None);
        assert_eq!(classify_key_error("HTTP 400: maximum context length"), None);
    }
}
