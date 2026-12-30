use crate::config::AppConfig;
use crate::http_client::{http_get_gbk, http_get_utf8};
use crate::model::{DisplayItem, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan};
use crate::win_util::{get_tick_ms, local_now_ymd_hm};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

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
        while !stop.load(Ordering::Relaxed) {
            let (enabled, symbols, aliases, refresh_secs) = {
                let c = cfg.read().ok();
                c.map(|g| {
                    (
                        g.modules.stock.playback.enabled,
                        g.modules.stock.symbols.clone(),
                        g.modules.stock.aliases.clone(),
                        g.modules.stock.refresh_secs,
                    )
                })
                .unwrap_or((true, Vec::new(), BTreeMap::new(), 5))
            };

            if !enabled || symbols.is_empty() {
                sleep_interruptible(&stop, 1500);
                continue;
            }

            let quotes = fetch_quotes_tencent(&symbols)
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| fetch_quotes_eastmoney(&symbols));

            if !quotes.is_empty() {
                let items: Vec<DisplayItem> = quotes
                    .iter()
                    .map(|q| build_stock_item(q, &aliases))
                    .collect();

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
                on_updated();
            }

            let sleep_s = if is_likely_trading_hour() {
                refresh_secs.max(3)
            } else {
                refresh_secs.max(25)
            };
            sleep_interruptible(&stop, (sleep_s as u64) * 1000);
        }
    })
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
    // Covers CN/HK (9:00-16:30) and US (21:00-05:00 Beijing time)
    if dow == 0 || dow == 6 {
        return false;
    }
    (9..=16).contains(&hour) || hour >= 21 || hour <= 5
}

fn build_stock_item(q: &StockQuote, aliases: &BTreeMap<String, String>) -> DisplayItem {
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
        SpanTone::Secondary
    };
    let sign = if q.change_pct > 0.0 { "+" } else { "" };

    DisplayItem {
        id: q.symbol.clone(),
        spans: vec![
            TextSpan::bold(format!("{label} "), SpanTone::Primary),
            TextSpan::colored(format!("{:.2} ", q.price), tone),
            TextSpan::bold(format!("{sign}{:.2}%", q.change_pct), tone),
        ],
        click_process: None,
        alert: false,
    }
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

/// Parses Tencent Finance `qt.gtimg.cn` semicolon-separated quote lines.
/// Example: `v_sh000001="1~上证指数~000001~3385.20~3363.65~...~21.55~0.64~...";`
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

/// Fallback EastMoney quote fetcher for A-shares / HK / US.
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
}
