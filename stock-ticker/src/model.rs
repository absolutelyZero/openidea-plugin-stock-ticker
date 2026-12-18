//! Domain model and pure presentation helpers. No host calls here, so every
//! function can be unit-tested on the native target.

use crate::market::{self, Market, Symbol};
use openidea_plugin::views::TableSort;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub const COLUMNS: [&str; 4] = ["代码", "名称", "现价", "涨跌%"];
pub const MAX_WATCH: usize = 200;

/// Internal secid → the code Tencent's endpoints expect. Shared by batch
/// quotes and intraday so both address the same instrument:
/// A-share `1.600519` → `sh600519`, `0.430047` → `bj430047`;
/// HK `hk.00700` → `hk00700`; US `us.AAPL` → `usAAPL` (ticker keeps dots).
pub(crate) fn tencent_code(secid: &str) -> Option<String> {
    let sym = Symbol::parse(secid).ok()?;
    match sym.market {
        Market::Cn => {
            if sym.code.len() != 6 || !sym.code.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let secid_prefix = secid.split_once('.').map(|(p, _)| p)?;
            let prefix = match secid_prefix {
                "1" => "sh",
                // Beijing listings share the 0. channel in the stored secid.
                "0" if sym.code.starts_with('4') || sym.code.starts_with('8') => "bj",
                "0" => "sz",
                _ => return None,
            };
            Some(format!("{prefix}{}", sym.code))
        }
        Market::Hk => {
            if sym.code.is_empty()
                || sym.code.len() > 5
                || !sym.code.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            Some(format!("hk{}", sym.code))
        }
        Market::Us => {
            if sym.code.is_empty()
                || !sym
                    .code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.')
            {
                return None;
            }
            // Strip any exchange suffix defensively (canonical symbols are
            // already base tickers, but tolerate `us.AAPL.OQ` from old data).
            Some(format!("us{}", market::us_base_ticker(&sym.code)))
        }
    }
}

/// One intraday sample. `time` is "HHMM"; `volume` is cumulative volume.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MinutePoint {
    pub time: String,
    pub price: f64,
    pub volume: f64,
}

/// One symbol's intraday series for a single trading day. `date` is
/// "YYYYMMDD" and is used to invalidate cached data across sessions/days.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MinuteSeries {
    pub symbol: String,
    pub date: String,
    pub prev_close: Option<f64>,
    pub points: Vec<MinutePoint>,
    pub fetched_at: i64,
    pub source: String,
}

/// Which order the watchlist rows are displayed in. `Column` sorts by the
/// selected header (a transient view); `Custom` follows the persisted `watch`
/// array order defined by drag-and-drop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrderMode {
    #[default]
    Column,
    Custom,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WatchItem {
    pub symbol: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub cost: Option<f64>,
    #[serde(default)]
    pub qty: Option<f64>,
    #[serde(default)]
    pub above: Option<f64>,
    #[serde(default)]
    pub below: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub name: String,
    /// Optional for backward compatibility: old `quotes.v1` snapshots have no
    /// currency field and fall back to the value inferred from the symbol.
    #[serde(default)]
    pub currency: Option<String>,
    /// True when an A-share quote moves beyond its board's price limit.
    /// Flagged only — the row is never dropped or value silently corrected.
    #[serde(default)]
    pub anomaly: Option<bool>,
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    pub turnover: Option<f64>,
    pub ts: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub fetched_at: i64,
    pub source: String,
    pub quotes: Vec<Quote>,
}

/// One rendered row for the native `sortable_table`. Plain text only — no
/// per-cell color (the IDE owns cell styling). `symbol` maps a table row back
/// to a watch item so clicks/activations can open the right quote page.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Row {
    pub symbol: String,
    pub cells: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct RenderOptions {
    pub precision: usize,
    pub sort: TableSort,
    pub arrow_style: bool,
    pub order_mode: OrderMode,
}

/// Normalize any accepted form across all three markets. Kept here as a
/// re-export so existing callers (`model::normalize`) remain unchanged.
pub fn normalize(input: &str) -> Result<String, String> {
    market::normalize(input)
}

/// Code payload after the first dot, so `us.BRK.B` → `BRK.B`.
pub fn code_of(symbol: &str) -> &str {
    symbol.split_once('.').map(|(_, code)| code).unwrap_or(symbol)
}

/// Display short code for the four-column table: A-share keeps its bare six
/// digits (unchanged), HK/US get an uppercase market prefix for disambiguation.
pub fn display_code(symbol: &str) -> String {
    match Symbol::parse(symbol) {
        Ok(sym) => match sym.market {
            Market::Cn => sym.code,
            Market::Hk => format!("HK.{}", sym.code),
            Market::Us => format!("US.{}", sym.code),
        },
        Err(_) => symbol.to_string(),
    }
}

/// Currency for a symbol, defaulting to CNY when the secid is unparseable.
pub fn currency_of(symbol: &str) -> &'static str {
    Symbol::parse(symbol)
        .map(|s| s.market.currency())
        .unwrap_or("CNY")
}

/// Market label for a symbol, defaulting to the A-share label.
pub fn market_label(symbol: &str) -> &'static str {
    Symbol::parse(symbol)
        .map(|s| s.market.label())
        .unwrap_or("沪深京")
}

fn fixed(value: Option<f64>, precision: usize) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{:.*}", precision, v),
        _ => "—".to_string(),
    }
}

fn signed(value: Option<f64>, precision: usize, suffix: &str, arrow_style: bool) -> String {
    match value {
        Some(v) if v.is_finite() => {
            let sign = if v > 0.0 { "+" } else { "" };
            let mark = if !arrow_style {
                ""
            } else if v > 0.0 {
                " ▲"
            } else if v < 0.0 {
                " ▼"
            } else {
                ""
            };
            format!("{sign}{:.*}{suffix}{mark}", precision, v)
        }
        _ => "—".to_string(),
    }
}

fn numeric(cell: &str) -> Option<f64> {
    let cleaned: String = cell
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
        .collect();
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Missing values always sort last, in both directions.
fn cmp_numeric(a: &str, b: &str, descending: bool) -> Ordering {
    match (numeric(a), numeric(b)) {
        (Some(x), Some(y)) => {
            let ord = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
            if descending { ord.reverse() } else { ord }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Pure: watchlist + last snapshot -> sorted, formatted rows.
pub fn ordered_rows(
    watch: &[WatchItem],
    snapshot: Option<&Snapshot>,
    opts: RenderOptions,
) -> Vec<Row> {
    let quotes: std::collections::HashMap<&str, &Quote> = snapshot
        .map(|s| s.quotes.iter().map(|q| (q.symbol.as_str(), q)).collect())
        .unwrap_or_default();

    let mut rows: Vec<Row> = watch
        .iter()
        .map(|item| {
            let q = quotes.get(item.symbol.as_str()).copied();
            let price = q.and_then(|x| x.price);
            let change_pct = q.and_then(|x| x.change_pct);
            let name = item
                .alias
                .clone()
                .or_else(|| q.map(|x| x.name.clone()).filter(|n| !n.is_empty()))
                .unwrap_or_else(|| item.symbol.clone());

            Row {
                symbol: item.symbol.clone(),
                cells: vec![
                    display_code(&item.symbol),
                    name,
                    fixed(price, opts.precision),
                    signed(change_pct, opts.precision, "%", opts.arrow_style),
                ],
            }
        })
        .collect();

    // Custom order follows the persisted watchlist order verbatim; column
    // sorting is a transient view and never reorders the underlying list.
    if opts.order_mode == OrderMode::Custom {
        return rows;
    }
    let col = (opts.sort.column as usize).min(COLUMNS.len() - 1);
    let descending = opts.sort.descending;
    rows.sort_by(|a, b| {
        let ord = if col <= 1 {
            let o = a.cells[col].cmp(&b.cells[col]);
            if descending { o.reverse() } else { o }
        } else {
            cmp_numeric(&a.cells[col], &b.cells[col], descending)
        };
        ord.then_with(|| a.symbol.cmp(&b.symbol))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sort(column: u32, descending: bool) -> TableSort {
        TableSort { column, descending }
    }

    #[test]
    fn normalize_accepts_common_forms() {
        assert_eq!(normalize("600519").unwrap(), "1.600519");
        assert_eq!(normalize("sh600519").unwrap(), "1.600519");
        assert_eq!(normalize(" 1.600519 ").unwrap(), "1.600519");
        assert_eq!(normalize("sz000001").unwrap(), "0.000001");
        assert_eq!(normalize("300750").unwrap(), "0.300750");
        assert_eq!(normalize("AAPL").unwrap(), "us.AAPL");
        assert_eq!(normalize("700").unwrap(), "hk.00700");
        assert!(normalize("").is_err());
        assert!(normalize("2.600519").is_err());
    }

    #[test]
    fn display_code_distinguishes_markets() {
        assert_eq!(display_code("1.600519"), "600519");
        assert_eq!(display_code("0.000001"), "000001");
        assert_eq!(display_code("hk.00700"), "HK.00700");
        assert_eq!(display_code("us.AAPL"), "US.AAPL");
        assert_eq!(display_code("us.BRK.B"), "US.BRK.B");
        assert_eq!(code_of("us.BRK.B"), "BRK.B");
    }

    #[test]
    fn cross_market_watch_rows_are_distinct_and_stable() {
        let watch: Vec<WatchItem> = ["0.000001", "hk.00001", "us.AAPL"]
            .iter()
            .map(|s| WatchItem {
                symbol: (*s).into(),
                ..Default::default()
            })
            .collect();
        let snap = Snapshot {
            quotes: vec![
                quote("0.000001", 12.0, 1.0),
                quote("hk.00001", 60.0, -1.0),
                quote("us.AAPL", 200.0, 2.0),
            ],
            ..Snapshot::default()
        };
        let rows = ordered_rows(
            &watch,
            Some(&snap),
            RenderOptions {
                precision: 2,
                sort: sort(0, false),
                arrow_style: true,
                order_mode: OrderMode::Column,
            },
        );
        let codes: Vec<&str> = rows.iter().map(|r| r.cells[0].as_str()).collect();
        assert_eq!(codes, ["000001", "HK.00001", "US.AAPL"]);
        let symbols: Vec<&str> = rows.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(symbols, ["0.000001", "hk.00001", "us.AAPL"]);
    }

    fn quote(symbol: &str, price: f64, pct: f64) -> Quote {
        Quote {
            symbol: symbol.into(),
            name: "贵州茅台".into(),
            price: Some(price),
            prev_close: Some(1500.0),
            change: Some(price - 1500.0),
            change_pct: Some(pct),
            ..Quote::default()
        }
    }

    #[test]
    fn renders_four_columns_with_the_change_arrow() {
        let watch = vec![WatchItem {
            symbol: "1.600519".into(),
            ..WatchItem::default()
        }];
        let snap = Snapshot {
            quotes: vec![quote("1.600519", 1520.0, 1.33)],
            ..Snapshot::default()
        };
        let rows = ordered_rows(
            &watch,
            Some(&snap),
            RenderOptions {
                precision: 2,
                sort: sort(0, false),
                arrow_style: true,
                order_mode: OrderMode::Column,
            },
        );
        assert_eq!(COLUMNS, ["代码", "名称", "现价", "涨跌%"]);
        assert_eq!(rows[0].cells.len(), 4);
        assert_eq!(rows[0].cells[2], "1520.00");
        assert_eq!(rows[0].cells[3], "+1.33% ▲");
    }

    #[test]
    fn falling_quotes_are_marked_down() {
        let watch = vec![WatchItem {
            symbol: "1.600519".into(),
            ..WatchItem::default()
        }];
        let snap = Snapshot {
            quotes: vec![quote("1.600519", 1480.0, -1.33)],
            ..Snapshot::default()
        };
        let rows = ordered_rows(
            &watch,
            Some(&snap),
            RenderOptions {
                precision: 2,
                sort: sort(0, false),
                arrow_style: true,
                order_mode: OrderMode::Column,
            },
        );
        assert!(rows[0].cells[3].contains('▼'));
    }

    #[test]
    fn no_quote_renders_placeholders_without_panicking() {
        let watch = vec![WatchItem {
            symbol: "1.600519".into(),
            ..WatchItem::default()
        }];
        let rows = ordered_rows(
            &watch,
            None,
            RenderOptions {
                precision: 2,
                sort: sort(2, true),
                arrow_style: false,
                order_mode: OrderMode::Column,
            },
        );
        assert_eq!(rows[0].cells[2], "—");
    }

    #[test]
    fn missing_values_sort_last_in_both_directions() {
        let watch: Vec<WatchItem> = ["1.600519", "0.000001", "0.300750"]
            .iter()
            .map(|s| WatchItem {
                symbol: (*s).into(),
                ..WatchItem::default()
            })
            .collect();
        let snap = Snapshot {
            quotes: vec![quote("1.600519", 100.0, 1.0), quote("0.300750", 50.0, -1.0)],
            ..Snapshot::default()
        };
        for desc in [false, true] {
            let rows = ordered_rows(
                &watch,
                Some(&snap),
                RenderOptions {
                    precision: 2,
                    sort: sort(2, desc),
                    arrow_style: true,
                    order_mode: OrderMode::Column,
                },
            );
            assert_eq!(rows.last().unwrap().symbol, "0.000001");
        }
    }

    #[test]
    fn arrow_style_can_be_turned_off() {
        let watch = vec![WatchItem {
            symbol: "1.600519".into(),
            ..WatchItem::default()
        }];
        let snap = Snapshot {
            quotes: vec![quote("1.600519", 1520.0, 1.33)],
            ..Snapshot::default()
        };
        let rows = ordered_rows(
            &watch,
            Some(&snap),
            RenderOptions {
                precision: 2,
                sort: sort(0, false),
                arrow_style: false,
                order_mode: OrderMode::Column,
            },
        );
        assert_eq!(rows[0].cells[3], "+1.33%");
    }

    #[test]
    fn custom_mode_follows_watch_order_and_ignores_column_sort() {
        // 代码按字典序会是 000001 < 300750 < 600519；watch 顺序刻意相反。
        let watch: Vec<WatchItem> = ["1.600519", "0.300750", "0.000001"]
            .iter()
            .map(|s| WatchItem {
                symbol: (*s).into(),
                ..WatchItem::default()
            })
            .collect();
        let snap = Snapshot {
            quotes: vec![
                quote("1.600519", 100.0, 1.0),
                quote("0.300750", 50.0, -1.0),
                quote("0.000001", 10.0, 2.0),
            ],
            ..Snapshot::default()
        };
        let rows = ordered_rows(
            &watch,
            Some(&snap),
            RenderOptions {
                precision: 2,
                sort: sort(0, false), // 列排序会按代码重排
                arrow_style: true,
                order_mode: OrderMode::Custom,
            },
        );
        let got: Vec<&str> = rows.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(got, ["1.600519", "0.300750", "0.000001"]);
    }

    #[test]
    fn column_mode_still_sorts_by_selected_column() {
        let watch: Vec<WatchItem> = ["1.600519", "0.300750", "0.000001"]
            .iter()
            .map(|s| WatchItem {
                symbol: (*s).into(),
                ..WatchItem::default()
            })
            .collect();
        let rows = ordered_rows(
            &watch,
            None,
            RenderOptions {
                precision: 2,
                sort: sort(0, false),
                arrow_style: true,
                order_mode: OrderMode::Column,
            },
        );
        let got: Vec<&str> = rows.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(got, ["0.000001", "0.300750", "1.600519"]);
    }
}
