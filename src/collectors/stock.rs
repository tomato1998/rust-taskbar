use crate::config::AppConfig;
use crate::http_client::{http_get_gbk, http_get_utf8};
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::win_util::{get_tick_ms, local_now_ymd_hm};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct StockQuote {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub change_pct: f64,
}

pub fn spawn_stock_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut prev_pcts: HashMap<String, f64> = HashMap::new();
        let mut last_alert_time: HashMap<String, Instant> = HashMap::new();
        let mut last_periodic = Instant::now() - Duration::from_secs(9999);
        let mut seeded_startup = false;

        while !stop.load(Ordering::Relaxed) {
            let stk_cfg = cfg
                .read()
                .ok()
                .map(|g| g.modules.stock.clone())
                .unwrap_or_default();

            if !stk_cfg.playback.enabled || stk_cfg.symbols.is_empty() {
                sleep_interruptible(&stop, 1500);
                continue;
            }

            let quotes = fetch_quotes_tencent(&stk_cfg.symbols)
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| fetch_quotes_eastmoney(&stk_cfg.symbols));

            if !quotes.is_empty() {
                let batch_size = stk_cfg.display_batch_size.clamp(1, 6);
                let items = build_stock_batch_items(&quotes, &stk_cfg.aliases, batch_size, false);

                let snap = ModuleSnapshot {
                    module: ModuleId::Stock,
                    badge: "行情".to_string(),
                    badge_color: ModuleId::Stock.default_badge_color(),
                    items: items.clone(),
                    has_active_work: false,
                    unread_count: 0,
                    updated_at_ms: get_tick_ms(),
                };
                hub.update_snapshot(snap);

                // 1. Check volatility alerts for watched symbols
                let mut alert_quotes: Vec<StockQuote> = Vec::new();
                let now = Instant::now();
                for q in &quotes {
                    let prev = prev_pcts.get(&q.symbol).copied();
                    let triggered = should_trigger_stock_alert(
                        q,
                        prev,
                        &stk_cfg.alert_symbols,
                        stk_cfg.alert_abs_pct,
                        stk_cfg.alert_delta_pct,
                    );
                    prev_pcts.insert(q.symbol.clone(), q.change_pct);

                    if triggered {
                        let cooled = last_alert_time
                            .get(&q.symbol)
                            .is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(90));
                        if cooled {
                            last_alert_time.insert(q.symbol.clone(), now);
                            alert_quotes.push(q.clone());
                        }
                    }
                }

                if !alert_quotes.is_empty() {
                    let alert_items =
                        build_stock_batch_items(&alert_quotes, &stk_cfg.aliases, batch_size, true);
                    let first = alert_items[0].clone();
                    hub.push_interrupt(InterruptEvent {
                        module: ModuleId::Stock,
                        badge: "异动预警".to_string(),
                        badge_color: 0xFFD9_2D20,
                        item: first,
                        items: alert_items,
                        duration_secs: stk_cfg.playback.notify_secs,
                        priority_override: stk_cfg.playback.priority.max(75),
                        play_sound: false,
                    });
                    on_updated();
                } else if stk_cfg.periodic_interval_secs > 0 {
                    // 2. Periodic long-interval broadcast (default every 180s = 3 minutes)
                    let interval = Duration::from_secs(stk_cfg.periodic_interval_secs as u64);
                    let due_periodic = !seeded_startup || last_periodic.elapsed() >= interval;
                    if due_periodic {
                        seeded_startup = true;
                        last_periodic = now;
                        if let Some(first) = items.first().cloned() {
                            hub.push_interrupt(InterruptEvent {
                                module: ModuleId::Stock,
                                badge: "行情播报".to_string(),
                                badge_color: ModuleId::Stock.default_badge_color(),
                                item: first,
                                items,
                                duration_secs: stk_cfg.playback.notify_secs,
                                priority_override: stk_cfg.playback.priority,
                                play_sound: false,
                            });
                            on_updated();
                        }
                    }
                } else {
                    on_updated();
                }
            }

            let sleep_s = if is_likely_trading_hour() {
                stk_cfg.refresh_secs.max(5)
            } else {
                stk_cfg.refresh_secs.max(30)
            };
            sleep_interruptible(&stop, (sleep_s as u64) * 1000);
        }
    })
}

pub fn should_trigger_stock_alert(
    q: &StockQuote,
    prev_pct: Option<f64>,
    alert_symbols: &[String],
    abs_threshold: f64,
    delta_threshold: f64,
) -> bool {
    if !alert_symbols.is_empty()
        && !alert_symbols
            .iter()
            .any(|s| s.trim().eq_ignore_ascii_case(&q.symbol))
    {
        return false;
    }
    if abs_threshold > 0.0 && q.change_pct.abs() >= abs_threshold {
        return true;
    }
    if let Some(prev) = prev_pct {
        if delta_threshold > 0.0 && (q.change_pct - prev).abs() >= delta_threshold {
            return true;
        }
    }
    false
}

fn sleep_interruptible(stop: &AtomicBool, total_ms: u64) {
    let mut left = total_ms;
    while left > 0 && !stop.load(Ordering::Relaxed) {
        let step = left.min(250);
        std::thread::sleep(Duration::from_millis(step));
        left -= step;
    }
}

fn is_likely_trading_hour() -> bool {
    let (_, _, _, hour, _, dow) = local_now_ymd_hm();
    if dow == 0 || dow == 6 {
        return false;
    }
    (9..=16).contains(&hour) || hour >= 21 || hour <= 5
}

/// Groups stock quotes into static pages of at most `batch_size` quotes each, so the bar
/// swaps cleanly between batches without horizontal scrolling.
pub fn build_stock_batch_items(
    quotes: &[StockQuote],
    aliases: &BTreeMap<String, String>,
    batch_size: usize,
    is_alert: bool,
) -> Vec<DisplayItem> {
    let per_page = batch_size.clamp(1, 6);
    quotes
        .chunks(per_page)
        .enumerate()
        .map(|(page_idx, chunk)| {
            let mut spans = Vec::with_capacity(chunk.len() * 5);
            for (i, q) in chunk.iter().enumerate() {
                if i > 0 {
                    spans.push(TextSpan::secondary("  |  "));
                }
                append_stock_spans(&mut spans, q, aliases, is_alert);
            }
            DisplayItem {
                id: format!("batch-{page_idx}"),
                spans,
                click_process: None,
                alert: is_alert,
            }
        })
        .collect()
}

fn append_stock_spans(
    spans: &mut Vec<TextSpan>,
    q: &StockQuote,
    aliases: &BTreeMap<String, String>,
    is_alert: bool,
) {
    let label = aliases
        .get(&q.symbol)
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| q.name.clone());

    let tone = if q.change_pct > 0.0001 {
        SpanTone::Positive
    } else if q.change_pct < -0.0001 {
        SpanTone::Negative
    } else {
        SpanTone::StockFlat
    };
    let sign = if q.change_pct > 0.0 { "+" } else { "" };

    if is_alert {
        spans.push(TextSpan::bold("! ", SpanTone::Warning));
    }
    spans.push(TextSpan::bold(format!("{label} "), SpanTone::StockName));
    spans.push(TextSpan::colored(format!("{:.2} ", q.price), tone));
    spans.push(TextSpan::bold(format!("{sign}{:.2}%", q.change_pct), tone));
}

fn fetch_quotes_tencent(symbols: &[String]) -> Option<Vec<StockQuote>> {
    let joined: Vec<String> = symbols
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if joined.is_empty() {
        return None;
    }
    let url = format!("https://qt.gtimg.cn/q={}", joined.join(","));
    let body = http_get_gbk(&url, &[("Referer", "https://gu.qq.com/")], 4500).ok()?;
    Some(parse_tencent_quotes(&body))
}

pub fn parse_tencent_quotes(body: &str) -> Vec<StockQuote> {
    let mut out = Vec::new();
    for raw_line in body.split(';') {
        let line = raw_line.trim();
        let Some(rest) = line.strip_prefix("v_") else {
            continue;
        };
        let Some((sym, quoted)) = rest.split_once('=') else {
            continue;
        };
        let inner = quoted.trim().trim_matches('"');
        if inner.is_empty() {
            continue;
        }
        let fields: Vec<&str> = inner.split('~').collect();
        if fields.len() < 33 {
            continue;
        }
        let name = fields[1].trim().to_string();
        let price = fields[3].trim().parse::<f64>().unwrap_or(0.0);
        let prev_close = fields[4].trim().parse::<f64>().unwrap_or(0.0);
        let change = fields[31]
            .trim()
            .parse::<f64>()
            .unwrap_or(price - prev_close);
        let fallback_pct = if prev_close > 0.0 {
            (price - prev_close) / prev_close * 100.0
        } else {
            0.0
        };
        let change_pct = fields[32].trim().parse::<f64>().unwrap_or(fallback_pct);
        if price > 0.0 {
            out.push(StockQuote {
                symbol: sym.trim().to_string(),
                name,
                price,
                change,
                change_pct,
            });
        }
    }
    out
}

fn fetch_quotes_eastmoney(symbols: &[String]) -> Vec<StockQuote> {
    let mut secids = Vec::new();
    let mut sym_map = Vec::new();
    for s in symbols {
        let st = s.trim();
        if let Some(code) = st.strip_prefix("sh") {
            secids.push(format!("1.{code}"));
            sym_map.push(st.to_string());
        } else if let Some(code) = st.strip_prefix("sz") {
            secids.push(format!("0.{code}"));
            sym_map.push(st.to_string());
        } else if let Some(code) = st.strip_prefix("hk") {
            secids.push(format!("116.{code}"));
            sym_map.push(st.to_string());
        } else if let Some(code) = st.strip_prefix("us") {
            secids.push(format!("105.{code}"));
            sym_map.push(st.to_string());
        }
    }
    if secids.is_empty() {
        return Vec::new();
    }
    let url = format!(
        "https://push2.eastmoney.com/api/qt/ulist.np/get?fltt=2&fields=f2,f3,f4,f12,f14&secids={}",
        secids.join(",")
    );
    let Ok(body) = http_get_utf8(&url, &[], 4500) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Vec::new();
    };
    let Some(diff) = val
        .get("data")
        .and_then(|d| d.get("diff"))
        .and_then(|a| a.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, item) in diff.iter().enumerate() {
        let price = item.get("f2").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let pct = item.get("f3").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let chg = item.get("f4").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let name = item
            .get("f14")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if price > 0.0 {
            out.push(StockQuote {
                symbol: sym_map.get(idx).cloned().unwrap_or_default(),
                name,
                price,
                change: chg,
                change_pct: pct,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tencent_quote_payload() {
        let mut fields = vec!["0"; 40];
        fields[0] = "1";
        fields[1] = "上证指数";
        fields[2] = "000001";
        fields[3] = "3385.20";
        fields[4] = "3363.65";
        fields[31] = "21.55";
        fields[32] = "0.64";
        let payload = format!("v_sh000001=\"{}\";", fields.join("~"));

        let parsed = parse_tencent_quotes(&payload);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].symbol, "sh000001");
        assert_eq!(parsed[0].name, "上证指数");
        assert!((parsed[0].price - 3385.20).abs() < 0.001);
        assert!((parsed[0].change_pct - 0.64).abs() < 0.001);
    }

    #[test]
    fn triggers_volatility_alert_on_threshold_or_delta_for_watched_symbol() {
        let q = StockQuote {
            symbol: "usNVDA".into(),
            name: "英伟达".into(),
            price: 145.0,
            change: 3.5,
            change_pct: 2.45,
        };
        assert!(should_trigger_stock_alert(&q, Some(2.4), &["usNVDA".into()], 2.0, 0.5));
        assert!(!should_trigger_stock_alert(&q, Some(2.4), &["hk00700".into()], 2.0, 0.5));
        // Delta trigger even below abs threshold
        let q2 = StockQuote {
            symbol: "hk00700".into(),
            name: "腾讯".into(),
            price: 410.0,
            change: 4.0,
            change_pct: 1.1,
        };
        assert!(should_trigger_stock_alert(&q2, Some(0.4), &[], 2.0, 0.5));
        assert!(!should_trigger_stock_alert(&q2, Some(0.9), &[], 2.0, 0.5));
    }

    #[test]
    fn batches_quotes_by_max_display_count_without_scrolling() {
        let quotes = vec![
            StockQuote { symbol: "sh000001".into(), name: "上证".into(), price: 3500.0, change: 10.0, change_pct: 0.3 },
            StockQuote { symbol: "sz399001".into(), name: "深证".into(), price: 10000.0, change: -20.0, change_pct: -0.2 },
            StockQuote { symbol: "hk00700".into(), name: "腾讯".into(), price: 380.0, change: 5.0, change_pct: 1.3 },
        ];
        let batches = build_stock_batch_items(&quotes, &BTreeMap::new(), 2, false);
        assert_eq!(batches.len(), 2);
        assert!(batches[0].plain_text().contains("上证"));
        assert!(batches[0].plain_text().contains("深证"));
        assert!(!batches[0].plain_text().contains("腾讯"));
        assert!(batches[1].plain_text().contains("腾讯"));
    }
}
