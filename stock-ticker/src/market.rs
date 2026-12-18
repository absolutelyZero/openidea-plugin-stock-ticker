//! Unified market model: market identity, symbol normalization, timezone /
//! session rules, currency / precision / price-limit metadata, and classified
//! input errors. This module is the single source of truth shared by quotes,
//! search, intraday rendering and the UI. No host calls live here, so every
//! helper is unit-testable on the native target.

/// The three supported markets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Market {
    Cn,
    Hk,
    Us,
}

/// A parsed internal symbol. `secid` is the full identifier used as the unique
/// key everywhere (watch / snapshot / cache / alerts); `code` is the payload
/// after the first dot, so US tickers may themselves contain dots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub market: Market,
    pub code: String,
    pub secid: String,
}

impl Symbol {
    /// Split on the **first** dot only, so `us.BRK.B` keeps `BRK.B` as code.
    pub fn parse(secid: &str) -> Result<Self, String> {
        let (prefix, code) = secid
            .split_once('.')
            .ok_or_else(|| SymbolError::InvalidFormat(secid.into()).message())?;
        let market = match prefix {
            "1" | "0" => Market::Cn,
            "hk" => Market::Hk,
            "us" => Market::Us,
            other => return Err(SymbolError::UnsupportedMarket(other.into()).message()),
        };
        if code.is_empty() || code.trim() != code {
            return Err(SymbolError::InvalidFormat(secid.into()).message());
        }
        Ok(Self {
            market,
            code: code.to_string(),
            secid: secid.to_string(),
        })
    }
}

/// Classified input errors, distinct from network / permission / empty-data
/// failures so callers can give an actionable, localized message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolError {
    Empty,
    UnsupportedMarket(String),
    InvalidFormat(String),
}

impl SymbolError {
    pub fn message(&self) -> String {
        match self {
            SymbolError::Empty => {
                "股票代码不能为空（示例 600519 / hk.00700 / us.AAPL）".into()
            }
            SymbolError::UnsupportedMarket(prefix) => format!(
                "暂不支持市场「{prefix}」；支持 1./0.（沪深京）、hk.（港股）、us.（美股）"
            ),
            SymbolError::InvalidFormat(raw) => format!(
                "无法识别的股票代码：{raw}（示例 600519 / sh600519 / hk00700 / us.AAPL）"
            ),
        }
    }
}

impl Market {
    pub fn label(self) -> &'static str {
        match self {
            Market::Cn => "沪深京",
            Market::Hk => "港股",
            Market::Us => "美股",
        }
    }

    pub fn currency(self) -> &'static str {
        match self {
            Market::Cn => "CNY",
            Market::Hk => "HKD",
            Market::Us => "USD",
        }
    }

    /// Market-native display precision. The user's `precision` setting remains
    /// the authoritative override at render time; this is the fallback and
    /// observation value kept as part of the market-model contract.
    #[allow(dead_code)]
    pub fn default_precision(self) -> usize {
        2
    }

    /// Trading spans as minutes from local midnight.
    pub fn sessions(self) -> &'static [(u32, u32)] {
        match self {
            // 09:30-11:30, 13:00-15:00
            Market::Cn => &[(570, 690), (780, 900)],
            // 09:30-12:00, 13:00-16:00
            Market::Hk => &[(570, 720), (780, 960)],
            // 09:30-16:00 (Eastern time, incl. DST via the offset)
            Market::Us => &[(570, 960)],
        }
    }

    /// A-share price-limit percentage; `None` for markets without limits.
    /// Limits only flag anomalous quotes, never drop or silently correct them.
    pub fn price_limit(self, code: &str) -> Option<f64> {
        match self {
            Market::Cn => {
                if code.starts_with("688") || code.starts_with("300") {
                    Some(20.0)
                } else if code.starts_with('4') || code.starts_with('8') {
                    Some(30.0)
                } else {
                    Some(10.0)
                }
            }
            Market::Hk | Market::Us => None,
        }
    }
}

/// UTC hour offset for a market at a given UTC epoch second. Mainland China
/// and Hong Kong are fixed +8; US Eastern observes DST (-4 summer / -5 winter).
pub fn utc_offset_hours(market: Market, epoch_secs: i64) -> i32 {
    match market {
        Market::Cn | Market::Hk => 8,
        Market::Us => {
            if us_is_dst(epoch_secs) {
                -4
            } else {
                -5
            }
        }
    }
}

/// Market-local trading day as `YYYYMMDD`, used to invalidate intraday caches.
pub fn market_date(market: Market, epoch_secs: i64) -> String {
    let local = epoch_secs + utc_offset_hours(market, epoch_secs) as i64 * 3_600;
    let days = local.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}")
}

/// Whether US Eastern daylight time applies at a UTC epoch second. Uses the
/// US rule (2nd Sunday of March 02:00 -> 1st Sunday of November 02:00) with a
/// day-granularity approximation; quote timestamps are never near 02:00 ET.
pub fn us_is_dst(epoch_secs: i64) -> bool {
    let days = epoch_secs.div_euclid(86_400);
    let (y, _, _) = civil_from_days(days);
    let start = days_from_civil(y, 3, nth_sunday(y, 3, 2));
    let end = days_from_civil(y, 11, nth_sunday(y, 11, 1));
    days >= start && days < end
}

/// The n-th Sunday (1-based) of a given month.
fn nth_sunday(year: i64, month: i64, n: i64) -> i64 {
    let first = days_from_civil(year, month, 1);
    // 1970-01-01 was a Thursday; weekday with Sunday = 0.
    let weekday = (4 + first.rem_euclid(7)) % 7;
    let first_sunday = 1 + (7 - weekday) % 7;
    first_sunday + (n - 1) * 7
}

/// Days since 1970-01-01 (Hinnant's proleptic Gregorian algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of `days_from_civil`: (year, month, day).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    if m <= 2 {
        y += 1;
    }
    (y, m, d)
}

/// Normalize any accepted input form into a canonical secid.
/// Keeps the `Result<String, String>` boundary used across the plugin.
pub fn normalize(input: &str) -> Result<String, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err(SymbolError::Empty.message());
    }
    let lower = s.to_ascii_lowercase();
    // 1) explicit dotted prefix (prefix matched case-insensitively)
    if let Some((prefix, code)) = lower.split_once('.') {
        // Only a *known* market prefix is a dotted secid. A bare US ticker with
        // an exchange suffix (e.g. `AAPL.OQ`) falls through to US handling.
        if matches!(prefix, "1" | "0" | "hk" | "us") {
            let raw_code = &s[prefix.len() + 1..];
            return match prefix {
                "1" | "0" => normalize_cn(code, Some(prefix)),
                "hk" => normalize_hk(code),
                "us" => normalize_us(raw_code),
                _ => unreachable!(),
            };
        }
        // A bare US ticker with an exchange suffix: both segments are letters
        // (e.g. `AAPL.OQ`, `BRK.B`). `jp.7203`-style (numeric tail) is an
        // unsupported market prefix and must be reported as such.
        let tail = code.split('.').next().unwrap_or("");
        if prefix.bytes().all(|b| b.is_ascii_alphabetic())
            && tail.bytes().all(|b| b.is_ascii_alphabetic())
            && !tail.is_empty()
        {
            return normalize_us(s);
        }
        return Err(SymbolError::UnsupportedMarket(prefix.into()).message());
    }
    // 2) explicit alphabetic prefix without a dot
    if let Some(rest) = lower.strip_prefix("sh") {
        return normalize_cn(rest, Some("1"));
    }
    if let Some(rest) = lower.strip_prefix("sz") {
        return normalize_cn(rest, Some("0"));
    }
    if let Some(rest) = lower.strip_prefix("bj") {
        return normalize_cn(rest, Some("0"));
    }
    if let Some(rest) = lower.strip_prefix("hk") {
        return normalize_hk(rest);
    }
    if let Some(_rest) = lower.strip_prefix("us") {
        return normalize_us(&s[2..]);
    }
    // 3) no prefix: digits or letters
    if lower.bytes().all(|b| b.is_ascii_digit()) {
        if s.len() == 6 {
            return normalize_cn(&lower, None);
        }
        if (1..=5).contains(&s.len()) {
            return normalize_hk(&lower);
        }
        return Err(SymbolError::InvalidFormat(s.into()).message());
    }
    if lower
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.')
    {
        return normalize_us(s);
    }
    Err(SymbolError::InvalidFormat(s.into()).message())
}

fn normalize_cn(code: &str, market: Option<&str>) -> Result<String, String> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SymbolError::InvalidFormat(code.into()).message());
    }
    let market = match market {
        Some(m) => m,
        None if code.starts_with('6') => "1",
        None if code.starts_with('0') || code.starts_with('3') => "0",
        None => return Err(SymbolError::InvalidFormat(code.into()).message()),
    };
    Ok(format!("{market}.{code}"))
}

fn normalize_hk(code: &str) -> Result<String, String> {
    if code.is_empty() || code.len() > 5 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SymbolError::InvalidFormat(code.into()).message());
    }
    Ok(format!("hk.{code:0>5}"))
}

/// Tencent's US quote endpoint uses the base ticker without the exchange
/// suffix (`AAPL.OQ` -> `AAPL`, `TCEHY.PS` -> `TCEHY`). We use that base as the
/// canonical symbol so search results, direct input and quote rows agree.
pub fn us_base_ticker(code: &str) -> String {
    let upper = code.to_ascii_uppercase();
    match upper.rsplit_once('.') {
        // Share-class tickers like BRK.B keep the dot; a suffix is a short
        // uppercase exchange tag such as OQ / N / PS / AM.
        Some((base, suffix))
            if !base.is_empty()
                && suffix.len() >= 2
                && suffix.len() <= 4
                && suffix.bytes().all(|b| b.is_ascii_alphabetic()) =>
        {
            base.to_string()
        }
        _ => upper,
    }
}

fn normalize_us(code: &str) -> Result<String, String> {
    if code.is_empty()
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.')
        || code.split('.').any(|part| part.is_empty())
    {
        return Err(SymbolError::InvalidFormat(code.into()).message());
    }
    Ok(format!("us.{}", us_base_ticker(code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn epoch(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400
    }

    #[test]
    fn symbol_parses_first_dot_only() {
        assert_eq!(
            Symbol::parse("1.600519").unwrap(),
            Symbol {
                market: Market::Cn,
                code: "600519".into(),
                secid: "1.600519".into()
            }
        );
        assert_eq!(Symbol::parse("hk.00700").unwrap().market, Market::Hk);
        let us = Symbol::parse("us.BRK.B").unwrap();
        assert_eq!(us.market, Market::Us);
        assert_eq!(us.code, "BRK.B");
        assert!(Symbol::parse("jp.7203").is_err());
        assert!(Symbol::parse("nodot").is_err());
    }

    #[test]
    fn market_metadata_covers_all_three() {
        assert_eq!(Market::Cn.currency(), "CNY");
        assert_eq!(Market::Hk.currency(), "HKD");
        assert_eq!(Market::Us.currency(), "USD");
        assert_eq!(Market::Cn.sessions(), &[(570, 690), (780, 900)]);
        assert_eq!(Market::Hk.sessions(), &[(570, 720), (780, 960)]);
        assert_eq!(Market::Us.sessions(), &[(570, 960)]);
        assert_eq!(Market::Cn.price_limit("600519"), Some(10.0));
        assert_eq!(Market::Cn.price_limit("688981"), Some(20.0));
        assert_eq!(Market::Cn.price_limit("300750"), Some(20.0));
        assert_eq!(Market::Cn.price_limit("430047"), Some(30.0));
        assert_eq!(Market::Hk.price_limit("00700"), None);
        assert_eq!(Market::Us.price_limit("AAPL"), None);
        assert_eq!(Market::Cn.label(), "沪深京");
    }

    #[test]
    fn normalize_accepts_all_market_forms() {
        // A-share legacy forms unchanged.
        assert_eq!(normalize("600519").unwrap(), "1.600519");
        assert_eq!(normalize("sh600519").unwrap(), "1.600519");
        assert_eq!(normalize(" 1.600519 ").unwrap(), "1.600519");
        assert_eq!(normalize("sz000001").unwrap(), "0.000001");
        assert_eq!(normalize("300750").unwrap(), "0.300750");
        assert_eq!(normalize("bj430047").unwrap(), "0.430047");
        // HK
        assert_eq!(normalize("hk.00700").unwrap(), "hk.00700");
        assert_eq!(normalize("hk00700").unwrap(), "hk.00700");
        assert_eq!(normalize("HK00700").unwrap(), "hk.00700");
        assert_eq!(normalize("700").unwrap(), "hk.00700");
        // US
        assert_eq!(normalize("AAPL").unwrap(), "us.AAPL");
        assert_eq!(normalize("usAAPL").unwrap(), "us.AAPL");
        assert_eq!(normalize("us.BRK.B").unwrap(), "us.BRK.B");
        // Exchange suffixes are stripped so search, direct input and quotes agree.
        assert_eq!(normalize("AAPL.OQ").unwrap(), "us.AAPL");
        assert_eq!(normalize("us.TCEHY.PS").unwrap(), "us.TCEHY");
        assert_eq!(us_base_ticker("BACHY.PS"), "BACHY");
        assert_eq!(us_base_ticker("BRK.B"), "BRK.B");
    }

    #[test]
    fn normalize_reports_classified_errors() {
        assert_eq!(normalize(""), Err(SymbolError::Empty.message()));
        assert_eq!(
            normalize("jp.7203"),
            Err(SymbolError::UnsupportedMarket("jp".into()).message())
        );
        assert_eq!(normalize("60051").unwrap(), "hk.60051"); // 5 digits -> HK
        assert!(normalize("1234567").is_err()); // 7 digits -> invalid
        assert!(normalize("!!bad!!").is_err());
        assert!(normalize("2.600519").is_err());
        assert!(normalize("us..AAPL").is_err());
    }

    #[test]
    fn timezone_and_dst_are_correct() {
        assert_eq!(utc_offset_hours(Market::Cn, 0), 8);
        assert_eq!(utc_offset_hours(Market::Hk, 0), 8);
        // 2026-03-08 is the 2nd Sunday of March; 2026-11-01 the 1st of November.
        assert_eq!(nth_sunday(2026, 3, 2), 8);
        assert_eq!(nth_sunday(2026, 11, 1), 1);
        assert!(!us_is_dst(epoch(2026, 3, 7)));
        assert!(us_is_dst(epoch(2026, 3, 8)));
        assert!(us_is_dst(epoch(2026, 7, 1)));
        assert!(!us_is_dst(epoch(2026, 11, 1)));
        assert!(!us_is_dst(epoch(2026, 1, 15)));
        assert_eq!(utc_offset_hours(Market::Us, epoch(2026, 7, 1)), -4);
        assert_eq!(utc_offset_hours(Market::Us, epoch(2026, 1, 15)), -5);
    }

    #[test]
    fn market_date_uses_local_day() {
        // 2026-07-01 02:00 UTC is still 2026-06-30 in New York.
        let t = epoch(2026, 7, 1) + 2 * 3_600;
        assert_eq!(market_date(Market::Us, t), "20260630");
        assert_eq!(market_date(Market::Cn, t), "20260701");
        assert_eq!(market_date(Market::Hk, t), "20260701");
    }

    #[test]
    fn cross_market_symbols_are_distinct_keys() {
        let a = normalize("000001").unwrap();
        let hk = normalize("hk.00001").unwrap();
        let us = normalize("us.AAPL").unwrap();
        assert_eq!(a, "0.000001");
        assert_eq!(hk, "hk.00001");
        assert_eq!(us, "us.AAPL");
        assert_ne!(a, hk);
        assert_ne!(a, us);
        assert_ne!(hk, us);
        // Same numeric body across markets stays distinct.
        assert_eq!(normalize("hk00001").unwrap(), "hk.00001");
        assert_ne!(normalize("hk00001").unwrap(), a);
    }
}
