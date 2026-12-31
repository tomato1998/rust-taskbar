use crate::config::{AppConfig, StockWatchItem};
use crate::http_client::{http_get_gbk, http_get_utf8};
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::win_util::{get_tick_ms, local_now_ymd_hm};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct StockQuote {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub change_pct: f64,
}

#[derive(Debug, Clone)]
pub struct CachedStockQuote {
    pub quote: StockQuote,
    pub display_name: String,
    pub market_open: bool,
}

/// Shared stock quote store + on-demand instant refresh trigger (used by the click Flyout).
pub struct StockQuoteStore {
    latest: RwLock<Vec<CachedStockQuote>>,
    last_refresh_hm: RwLock<String>,
    refreshing: AtomicBool,
    wake_lock: Mutex<u64>,
    wake_cv: Condvar,
}

impl StockQuoteStore {
    pub fn new() -> Self {
        Self {
            latest: RwLock::new(Vec::new()),
            last_refresh_hm: RwLock::new(String::new()),
            refreshing: AtomicBool::new(false),
            wake_lock: Mutex::new(0),
            wake_cv: Condvar::new(),
        }
    }

    pub fn snapshot(&self) -> (Vec<CachedStockQuote>, String, bool) {
        let quotes = self.latest.read().map(|g| g.clone()).unwrap_or_default();
        let hm = self
            .last_refresh_hm
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let busy = self.refreshing.load(Ordering::Relaxed);
        (quotes, hm, busy)
    }

    /// Wakes the stock collector thread immediately to fetch fresh live quotes right now.
    pub fn request_immediate_refresh(&self) {
        self.refreshing.store(true, Ordering::Relaxed);
        if let Ok(mut seq) = self.wake_lock.lock() {
            *seq = seq.wrapping_add(1);
            self.wake_cv.notify_all();
        }
    }

    fn set_quotes(&self, list: Vec<CachedStockQuote>) {
        if let Ok(mut g) = self.latest.write() {
            *g = list;
        }
        let (_, _, _, hh, mm, _) = local_now_ymd_hm();
        if let Ok(mut g) = self.last_refresh_hm.write() {
            *g = format!("{hh:02}:{mm:02}");
        }
        self.refreshing.store(false, Ordering::Relaxed);
    }

    fn wait_or_stop(&self, stop: &AtomicBool, total_ms: u64, last_seq: &mut u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(total_ms);
        let Ok(mut guard) = self.wake_lock.lock() else {
            return false;
        };
        while !stop.load(Ordering::Relaxed) {
            if *guard != *last_seq {
                *last_seq = *guard;
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let step = (deadline - now).min(Duration::from_millis(250));
            let Ok((g, _)) = self.wake_cv.wait_timeout(guard, step) else {
                return false;
            };
            guard = g;
        }
        false
    }
}

pub fn spawn_stock_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    store: Arc<StockQuoteStore>,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        // Per-symbol sliding time-window samples: VecDeque<(Instant, change_pct)>
        let mut pct_windows: HashMap<String, VecDeque<(Instant, f64)>> = HashMap::new();
        let mut last_alert_time: HashMap<String, Instant> = HashMap::new();
        let mut last_wake_seq = 0u64;

        while !stop.load(Ordering::Relaxed) {
            let mut stk_cfg = cfg
                .read()
                .ok()
                .map(|g| g.modules.stock.clone())
                .unwrap_or_default();
            stk_cfg.sync_watch_list();

            let active_rules: Vec<StockWatchItem> = stk_cfg
                .watch_list
                .iter()
                .filter(|w| w.enabled && !w.symbol.is_empty())
                .cloned()
                .collect();

            if !stk_cfg.playback.enabled || active_rules.is_empty() {
                hub.update_snapshot(ModuleSnapshot::empty(ModuleId::Stock));
                store.wait_or_stop(&stop, 1500, &mut last_wake_seq);
                continue;
            }

            let all_symbols: Vec<String> = active_rules.iter().map(|w| w.symbol.clone()).collect();
            let quotes = fetch_quotes_tencent(&all_symbols)
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| fetch_quotes_eastmoney(&all_symbols));

            if !quotes.is_empty() {
                let now_local = local_now_ymd_hm();
                let now = Instant::now();
                let rule_map: HashMap<String, &StockWatchItem> = active_rules
                    .iter()
                    .map(|w| (w.symbol.to_ascii_lowercase(), w))
                    .collect();

                // Update full live quote cache for the click Flyout (includes market_open badge)
                let mut cached_all: Vec<CachedStockQuote> = Vec::with_capacity(quotes.len());
                let mut open_quotes: Vec<StockQuote> = Vec::new();
                for q in &quotes {
                    let rule = rule_map.get(&q.symbol.to_ascii_lowercase()).copied();
                    let m_open = is_symbol_market_open(&q.symbol, now_local);
                    let display_name = rule
                        .and_then(|r| {
                            if !r.alias.trim().is_empty() {
                                Some(r.alias.trim().to_string())
                            } else {
                                None
                            }
                        })
                        .or_else(|| {
                            stk_cfg
                                .aliases
                                .get(&q.symbol)
                                .filter(|s| !s.trim().is_empty())
                                .cloned()
                        })
                        .unwrap_or_else(|| q.name.clone());

                    cached_all.push(CachedStockQuote {
                        quote: q.clone(),
                        display_name,
                        market_open: m_open,
                    });

                    if !stk_cfg.hide_when_market_closed || m_open {
                        open_quotes.push(q.clone());
                    }
                }
                store.set_quotes(cached_all);

                // Persistent taskbar display ONLY shows currently open markets (empty during A-share/HK close!)
                let batch_size = stk_cfg.display_batch_size.clamp(1, 6);
                if open_quotes.is_empty() {
                    hub.update_snapshot(ModuleSnapshot::empty(ModuleId::Stock));
                } else {
                    let items =
                        build_stock_batch_items(&open_quotes, &stk_cfg.aliases, batch_size, false);
                    let snap = ModuleSnapshot {
                        module: ModuleId::Stock,
                        badge: "行情".to_string(),
                        badge_color: ModuleId::Stock.default_badge_color(),
                        items,
                        has_active_work: false,
                        unread_count: 0,
                        updated_at_ms: get_tick_ms(),
                    };
                    hub.update_snapshot(snap);
                }

                // Per-stock sliding-window volatility / daily % / price alerts (ONLY for open markets!)
                for q in &open_quotes {
                    let Some(rule) = rule_map.get(&q.symbol.to_ascii_lowercase()).copied() else {
                        continue;
                    };
                    if !rule.alert_enabled {
                        continue;
                    }
                    let hist = pct_windows.entry(q.symbol.clone()).or_default();
                    let reason = evaluate_stock_watch_alert(q, rule, hist, now);
                    if let Some(reason_text) = reason {
                        let cooldown_secs = (rule.alert_window_secs as u64).clamp(60, 300);
                        let cooled = last_alert_time
                            .get(&q.symbol)
                            .is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(cooldown_secs));
                        if cooled {
                            last_alert_time.insert(q.symbol.clone(), now);
                            let alert_item =
                                build_single_alert_item(q, rule, &reason_text);
                            hub.push_interrupt(InterruptEvent {
                                module: ModuleId::Stock,
                                badge: "股票预警".to_string(),
                                badge_color: 0xFFD9_2D20,
                                item: alert_item,
                                items: Vec::new(),
                                duration_secs: stk_cfg.playback.notify_secs,
                                priority_override: 0,
                                play_sound: false,
                            });
                        }
                    }
                }

                on_updated();
            }

            let any_open = active_rules
                .iter()
                .any(|w| is_symbol_market_open(&w.symbol, local_now_ymd_hm()));
            let sleep_s = if any_open {
                stk_cfg.refresh_secs.max(5)
            } else {
                stk_cfg.refresh_secs.max(45)
            };
            store.wait_or_stop(&stop, (sleep_s as u64) * 1000, &mut last_wake_seq);
        }
    })
}

/// Evaluates whether a single stock's market is currently in trading hours (local time = UTC+8 Beijing Time).
/// - A-share (`sh*` / `sz*` / `bj*`): Mon–Fri `09:15–11:30` & `13:00–15:00`
/// - HK (`hk*`): Mon–Fri `09:30–12:00` & `13:00–16:00`
/// - US (`us*`): Mon–Fri `21:30–23:59` & Tue–Sat `00:00–05:00`
pub fn is_symbol_market_open(symbol: &str, local_now: (i32, u32, u32, u32, u32, u32)) -> bool {
    let (_, _, _, hh, mm, dow) = local_now;
    let mins = hh * 60 + mm;
    let s = symbol.trim().to_ascii_lowercase();
    if s.starts_with("sh") || s.starts_with("sz") || s.starts_with("bj") {
        if dow == 0 || dow == 6 {
            return false;
        }
        (9 * 60 + 15..=11 * 60 + 30).contains(&mins) || (13 * 60..=15 * 60).contains(&mins)
    } else if s.starts_with("hk") {
        if dow == 0 || dow == 6 {
            return false;
        }
        (9 * 60 + 30..=12 * 60).contains(&mins) || (13 * 60..=16 * 60).contains(&mins)
    } else if s.starts_with("us") {
        let night_open = (1..=5).contains(&dow) && mins >= 21 * 60 + 30;
        let early_morning_open = (2..=6).contains(&dow) && mins <= 5 * 60;
        night_open || early_morning_open
    } else {
        // Unknown market prefix: treat Mon–Fri daytime as open
        dow != 0 && dow != 6
    }
}

/// Evaluates per-stock sliding time-window volatility, daily change %, and price bounds.
/// Returns `Some(reason)` when an alert condition is met.
pub fn evaluate_stock_watch_alert(
    q: &StockQuote,
    rule: &StockWatchItem,
    history: &mut VecDeque<(Instant, f64)>,
    now: Instant,
) -> Option<String> {
    let win = Duration::from_secs(rule.alert_window_secs.clamp(10, 3600) as u64);
    while let Some((ts, _)) = history.front() {
        if now.saturating_duration_since(*ts) > win {
            history.pop_front();
        } else {
            break;
        }
    }
    let oldest_pct = history.front().map(|(_, p)| *p);
    history.push_back((now, q.change_pct));

    if rule.alert_price_high > 0.0 && q.price >= rule.alert_price_high {
        return Some(format!("突破上限 {:.2}", rule.alert_price_high));
    }
    if rule.alert_price_low > 0.0 && q.price <= rule.alert_price_low {
        return Some(format!("跌破下限 {:.2}", rule.alert_price_low));
    }
    if let Some(base_pct) = oldest_pct {
        let delta = q.change_pct - base_pct;
        if rule.alert_delta_pct > 0.0 && delta.abs() >= rule.alert_delta_pct {
            let sign = if delta >= 0.0 { "+" } else { "" };
            return Some(format!("{}秒 {sign}{delta:.2}%", rule.alert_window_secs));
        }
    }
    if rule.alert_abs_pct > 0.0 && q.change_pct.abs() >= rule.alert_abs_pct {
        return Some(format!("日波动≥{:.1}%", rule.alert_abs_pct));
    }
    None
}

fn build_single_alert_item(q: &StockQuote, rule: &StockWatchItem, reason: &str) -> DisplayItem {
    let label = if !rule.alias.trim().is_empty() {
        rule.alias.trim().to_string()
    } else {
        q.name.clone()
    };
    let tone = if q.change_pct > 0.0001 {
        SpanTone::Positive
    } else if q.change_pct < -0.0001 {
        SpanTone::Negative
    } else {
        SpanTone::StockFlat
    };
    let sign = if q.change_pct > 0.0 { "+" } else { "" };
    DisplayItem {
        id: format!("alert-{}", q.symbol),
        spans: vec![
            TextSpan::bold(format!("{label} "), SpanTone::StockName),
            TextSpan::colored(format!("{:.2} ", q.price), tone),
            TextSpan::bold(format!("{sign}{:.2}%", q.change_pct), tone),
            TextSpan::secondary(format!(" · {reason}")),
        ],
        click_process: None,
        alert: true,
    }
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
    fn market_hours_hides_closed_ashare_and_hk() {
        // Wednesday 10:30 -> A-share & HK open, US closed
        let wed_1030 = (2026, 12, 30, 10, 30, 3);
        assert!(is_symbol_market_open("sh000001", wed_1030));
        assert!(is_symbol_market_open("hk00700", wed_1030));
        assert!(!is_symbol_market_open("usNVDA", wed_1030));

        // Wednesday 12:15 -> A-share & HK lunch break (closed!)
        let wed_1215 = (2026, 12, 30, 12, 15, 3);
        assert!(!is_symbol_market_open("sh000001", wed_1215));
        assert!(!is_symbol_market_open("hk00700", wed_1215));

        // Wednesday 15:30 -> A-share closed, HK still open (until 16:00)
        let wed_1530 = (2026, 12, 30, 15, 30, 3);
        assert!(!is_symbol_market_open("sh000001", wed_1530));
        assert!(is_symbol_market_open("hk00700", wed_1530));

        // Wednesday 16:30 -> Both A-share & HK closed
        let wed_1630 = (2026, 12, 30, 16, 30, 3);
        assert!(!is_symbol_market_open("sh000001", wed_1630));
        assert!(!is_symbol_market_open("hk00700", wed_1630));

        // Sunday 10:30 -> All closed
        let sun_1030 = (2026, 12, 27, 10, 30, 0);
        assert!(!is_symbol_market_open("sh000001", sun_1030));
        assert!(!is_symbol_market_open("hk00700", sun_1030));
        assert!(!is_symbol_market_open("usNVDA", sun_1030));
    }

    #[test]
    fn sliding_window_volatility_and_price_alerts_trigger_per_stock() {
        let rule = StockWatchItem {
            symbol: "hk00700".into(),
            alias: "腾讯".into(),
            enabled: true,
            alert_enabled: true,
            alert_window_secs: 60,
            alert_delta_pct: 0.8,
            alert_abs_pct: 3.0,
            alert_price_high: 420.0,
            alert_price_low: 0.0,
        };
        let mut hist = VecDeque::new();
        let t0 = Instant::now();
        let q1 = StockQuote { symbol: "hk00700".into(), name: "腾讯".into(), price: 400.0, change: 2.0, change_pct: 0.5 };
        assert!(evaluate_stock_watch_alert(&q1, &rule, &mut hist, t0).is_none());

        // Within 30s, change_pct jumps by +0.9% -> triggers sliding-window volatility alert!
        let q2 = StockQuote { symbol: "hk00700".into(), name: "腾讯".into(), price: 404.0, change: 5.6, change_pct: 1.4 };
        let res = evaluate_stock_watch_alert(&q2, &rule, &mut hist, t0 + Duration::from_secs(30));
        assert!(res.is_some());
        assert!(res.unwrap().contains("60秒"));

        // Price crosses upper limit 420.0 -> triggers price alert!
        let q3 = StockQuote { symbol: "hk00700".into(), name: "腾讯".into(), price: 421.0, change: 8.0, change_pct: 1.5 };
        let res2 = evaluate_stock_watch_alert(&q3, &rule, &mut hist, t0 + Duration::from_secs(40));
        assert!(res2.unwrap().contains("突破上限"));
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
