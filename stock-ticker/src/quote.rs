//! Tencent `qt.gtimg.cn` response parser. The endpoint answers one
//! `v_<code>="…"` statement per symbol in a `~`-separated, GBK-encoded body.
//! Field positions differ between markets, so each market carries its own
//! index table. Everything is optional: a suspended symbol still yields a row,
//! and a malformed body never overwrites a good snapshot.

use crate::{
    market::{Market, Symbol, days_from_civil, utc_offset_hours},
    model::Quote,
};
use encoding_rs::GBK;

/// Field layout for one market. A-share positions are the values confirmed
/// against a live response on 2026-11-16 and must stay unchanged.
struct Fields {
    name: usize,
    code: usize,
    price: usize,
    prev_close: usize,
    open: usize,
    volume: usize,
    time: usize,
    change: usize,
    change_pct: usize,
    high: usize,
    low: usize,
    turnover_wan: usize,
    min: usize,
}

const CN: Fields = Fields {
    name: 1,
    code: 2,
    price: 3,
    prev_close: 4,
    open: 5,
    volume: 6,
    time: 30,
    change: 31,
    change_pct: 32,
    high: 33,
    low: 34,
    turnover_wan: 37,
    min: 35,
};

/// HK/US share the common Tencent layout but expose fewer trailing fields;
/// time / change live at the same positions as A-share in the public feed.
/// Kept as a separate table so a market-specific shift never corrupts CN.
const HK_US: Fields = Fields {
    name: 1,
    code: 2,
    price: 3,
    prev_close: 4,
    open: 5,
    volume: 6,
    time: 30,
    change: 31,
    change_pct: 32,
    high: 33,
    low: 34,
    turnover_wan: 37,
    min: 35,
};

fn fields_for(market: Market) -> &'static Fields {
    match market {
        Market::Cn => &CN,
        Market::Hk | Market::Us => &HK_US,
    }
}

fn num(field: Option<&str>) -> Option<f64> {
    let field = field?.trim();
    if field.is_empty() || field == "-" {
        return None;
    }
    field.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse the `v_<code>` statement key into a canonical internal secid by going
/// through `Symbol::parse` after prefixing the market scope.
fn secid(prefix: &str, code: &str, market: Market) -> Option<String> {
    let sym = match market {
        Market::Cn => {
            if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let m = match prefix {
                "sh" => "1",
                "sz" | "bj" => "0",
                _ => return None,
            };
            format!("{m}.{code}")
        }
        Market::Hk => {
            if prefix != "hk" || code.is_empty() || code.len() > 5 {
                return None;
            }
            if !code.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            format!("hk.{:0>5}", code)
        }
        Market::Us => {
            if prefix != "us" || code.is_empty() {
                return None;
            }
            if !code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.')
            {
                return None;
            }
            format!("us.{}", crate::market::us_base_ticker(code))
        }
    };
    Symbol::parse(&sym).ok().map(|s| s.secid)
}

fn market_of_prefix(prefix: &str) -> Option<Market> {
    match prefix {
        "sh" | "sz" | "bj" => Some(Market::Cn),
        "hk" => Some(Market::Hk),
        "us" => Some(Market::Us),
        _ => None,
    }
}

/// Quote time in the market's local time → UTC epoch seconds.
/// A-share uses compact `yyyyMMddHHmmss`; HK/US use `yyyy/MM/dd HH:mm:ss`
/// or `yyyy-MM-dd HH:mm:ss`.
fn ts_of(field: Option<&str>, market: Market) -> Option<i64> {
    let raw = field?.trim();
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 14 {
        return None;
    }
    let y: i64 = digits[0..4].parse().ok()?;
    let mo: i64 = digits[4..6].parse().ok()?;
    let d: i64 = digits[6..8].parse().ok()?;
    let h: i64 = digits[8..10].parse().ok()?;
    let mi: i64 = digits[10..12].parse().ok()?;
    let s: i64 = digits[12..14].parse().ok()?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let local = days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + s;
    // Approximate the offset at local time; quote timestamps never sit on a
    // DST boundary, so a single evaluation is sufficient here.
    Some(local - utc_offset_hours(market, local) as i64 * 3_600)
}

/// Parse a response body. Returns an error when the frame is unusable; the
/// caller then keeps its previous snapshot.
pub fn parse_tencent(bytes: &[u8]) -> Result<Vec<Quote>, String> {
    let (text, _, _) = GBK.decode(bytes);
    let mut quotes = Vec::new();
    for statement in text.split(';') {
        let statement = statement.trim();
        let Some((key, value)) = statement.split_once('=') else {
            continue;
        };
        let Some(prefix) = key.trim().strip_prefix("v_").and_then(|k| k.get(0..2)) else {
            continue;
        };
        let Some(market) = market_of_prefix(prefix) else {
            continue;
        };
        let f = fields_for(market);
        let fields: Vec<&str> = value.trim().trim_matches('"').split('~').collect();
        if fields.len() < f.min {
            continue;
        }
        let Some(symbol) = secid(prefix, fields[f.code].trim(), market) else {
            continue;
        };
        let change_pct = num(fields.get(f.change_pct).copied());
        let anomaly = market
            .price_limit(&Symbol::parse(&symbol).map(|s| s.code).unwrap_or_default())
            .and_then(|limit| change_pct.map(|pct| pct.abs() > limit + 0.5));
        quotes.push(Quote {
            currency: Some(market.currency().to_string()),
            anomaly,
            symbol,
            name: fields[f.name].trim().to_string(),
            price: num(fields.get(f.price).copied()),
            prev_close: num(fields.get(f.prev_close).copied()),
            open: num(fields.get(f.open).copied()),
            high: num(fields.get(f.high).copied()),
            low: num(fields.get(f.low).copied()),
            change: num(fields.get(f.change).copied()),
            change_pct,
            volume: num(fields.get(f.volume).copied()),
            turnover: num(fields.get(f.turnover_wan).copied()).map(|v| v * 10_000.0),
            ts: ts_of(fields.get(f.time).copied(), market),
        });
    }
    if quotes.is_empty() {
        return Err("no usable quotes in the Tencent response".into());
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbk(s: &str) -> Vec<u8> {
        let (bytes, _, _) = GBK.encode(s);
        bytes.into_owned()
    }

    /// Shape captured from the live endpoint on 2026-11-16 (fields kept in
    /// their original positions).
    fn body() -> Vec<u8> {
        gbk(concat!(
            "v_sh600519=\"1~贵州茅台~600519~1438.55~1435.26~1426.30~18370~10067~8302~",
            "1438.55~1~1438.54~1~1438.45~1~1438.44~1~1438.34~1~1439.00~3~1439.04~1~",
            "1439.20~1~1439.50~3~1439.55~1~~20261116113253~3.29~0.23~1445.60~1425.00~",
            "1438.55/18370/2640163153~18370~264016~0.15~21.89\";",
            "v_sz000001=\"51~平安银行~000001~12.16~12.07~12.06~1141378~596211~545167~",
            "12.16~1357~12.15~463~12.14~2918~12.13~1305~12.12~1582~12.17~707~12.18~3164~",
            "12.19~1947~12.20~4254~12.21~2292~~20261116113306~0.09~0.75~12.23~12.05~",
            "12.16/1141378/1387037682~1141378~138704~0.59~5.43\";"
        ))
    }

    #[test]
    fn parses_a_live_shape_response() {
        let q = parse_tencent(&body()).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].symbol, "1.600519");
        assert_eq!(q[0].name, "贵州茅台");
        assert_eq!(q[0].price, Some(1438.55));
        assert_eq!(q[0].prev_close, Some(1435.26));
        assert_eq!(q[0].open, Some(1426.30));
        assert_eq!(q[0].change, Some(3.29));
        assert_eq!(q[0].change_pct, Some(0.23));
        assert_eq!(q[0].high, Some(1445.60));
        assert_eq!(q[0].low, Some(1425.00));
        assert_eq!(q[0].volume, Some(18_370.0));
        assert_eq!(q[0].turnover, Some(2_640_160_000.0));
        assert!(q[0].ts.is_some());
        assert_eq!(q[0].currency.as_deref(), Some("CNY"));
        assert_eq!(q[1].symbol, "0.000001");
        assert_eq!(q[1].name, "平安银行");
    }

    #[test]
    fn suspended_symbol_still_yields_a_row() {
        let b = gbk(concat!(
            "v_sh600519=\"1~停牌股~600519~0.00~10.00~0.00~0~0~0~0.00~0~0.00~0~0.00~0~",
            "0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~~20261116150000~0.00~0.00~",
            "0.00~0.00~0~0~0~0~0\";"
        ));
        let q = parse_tencent(&b).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].price, Some(0.0));
        assert_eq!(q[0].name, "停牌股");
    }

    #[test]
    fn index_rows_map_back_to_secids() {
        let b = gbk("v_sh000001=\"1~上证指数~000001~3620.00~3634.35~3611.54~277036290~0~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~~20261116113200~-14.35~-0.39~3623.12~3593.45~3620.00/277036290/421756737368~277036290~42175674~0.57~16.50~~3623.12~3593.45~0.82~569675.08~634958.76~0.00~-1~-1~1.24~0~3605.81~~~~~~42175673.7368~0.0000~0~ ~ZS~-8.79~-1.11~~~~4258.86~3574.27~-0.50~-2.97~-7.82~4865879337250~~11.04~-12.43~4865879337250~~~-9.28~-0.03~~CNY~0~~0.00~0~\";");
        let q = parse_tencent(&b).unwrap();
        assert_eq!(q[0].symbol, "1.000001");
        assert_eq!(q[0].name, "上证指数");
        assert_eq!(q[0].change_pct, Some(-0.39));
    }

    #[test]
    fn rejects_unusable_bodies() {
        for body in [
            b"not a quote".as_slice(),
            b"v_sh600519=\"1~x\"".as_slice(),
            b"".as_slice(),
        ] {
            assert!(parse_tencent(body).is_err(), "should reject");
        }
    }

    #[test]
    fn timestamp_conversion_is_market_aware() {
        // A/HK fixed +8; US DST-aware via the shared market model.
        assert!(ts_of(Some("20261116113253"), Market::Cn).is_some());
        assert!(ts_of(Some("20261316113253"), Market::Cn).is_none());
        assert!(ts_of(Some("bad"), Market::Cn).is_none());
        let summer = ts_of(Some("20260701100000"), Market::Us).unwrap();
        let winter = ts_of(Some("20260115100000"), Market::Us).unwrap();
        // 10:00 ET is 14:00 UTC in summer (DST) and 15:00 UTC in winter.
        assert_eq!((summer % 86_400) / 3_600, 14);
        assert_eq!((winter % 86_400) / 3_600, 15);
    }

    #[test]
    fn hk_and_us_quotes_parse_with_currency() {
        let b = gbk(concat!(
            "v_hk00700=\"100~腾讯控股~00700~500.00~495.00~496.00~12345~6000~6345~",
            "500.00~1~499.80~1~499.60~1~499.40~1~499.20~1~500.20~1~500.40~1~",
            "500.60~1~500.80~1~501.00~1~~20261116110000~5.00~1.01~501.00~495.00~",
            "500.00/12345/6172500~12345~617~0.13~20.00\";",
            "v_usAAPL=\"200~苹果~AAPL~230.50~228.00~229.00~5432100~2700000~2732100~",
            "230.50~1~230.40~1~230.30~1~230.20~1~230.10~1~230.60~1~230.70~1~",
            "230.80~1~230.90~1~231.00~1~~20261115160000~2.50~1.10~231.00~228.00~",
            "230.50/5432100/1251092550~5432100~1251092~0.35~30.00\";"
        ));
        let q = parse_tencent(&b).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].symbol, "hk.00700");
        assert_eq!(q[0].currency.as_deref(), Some("HKD"));
        assert_eq!(q[0].price, Some(500.0));
        assert_eq!(q[0].change_pct, Some(1.01));
        assert_eq!(q[1].symbol, "us.AAPL");
        assert_eq!(q[1].currency.as_deref(), Some("USD"));
        assert_eq!(q[1].price, Some(230.50));
        assert_eq!(q[1].change_pct, Some(1.10));
    }

    #[test]
    fn live_hk_us_shapes_resolve_to_base_tickers_and_parse_time() {
        // Mirrors the real endpoint: quote key `v_usAAPL`, code field `AAPL.OQ`,
        // and a dashed timestamp; HK uses a slash timestamp.
        let b = gbk(concat!(
            "v_usAAPL=\"200~苹果~AAPL.OQ~328.73~326.57~326.05~62634391~0~0~",
            "329.60~1000~0~0~0~0~0~0~0~0~329.70~280~0~0~0~0~0~0~0~0~~",
            "2026-12-17 16:00:01~2.16~0.66~329.90~324.96~USD~62634391~20556802740~",
            "0.43~36.61\";",
            "v_hk00700=\"100~腾讯控股~00700~341.000~342.000~343.400~19393266.0~0~0~",
            "341.000~0~0~0~0~0~0~0~0~0~341.000~0~0~0~0~0~0~0~0~0~19393266.0~",
            "2026/12/18 16:08:51~-1.000~-0.29~347.600~339.000~341.000~19393266.0\";"
        ));
        let q = parse_tencent(&b).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].symbol, "us.AAPL");
        assert_eq!(q[0].change_pct, Some(0.66));
        assert!(q[0].ts.is_some(), "US dashed timestamp must parse");
        assert_eq!(q[1].symbol, "hk.00700");
        assert_eq!(q[1].change_pct, Some(-0.29));
        assert!(q[1].ts.is_some(), "HK slash timestamp must parse");
    }

    #[test]
    fn market_prefix_is_validated() {
        assert_eq!(market_of_prefix("sh"), Some(Market::Cn));
        assert_eq!(market_of_prefix("hk"), Some(Market::Hk));
        assert_eq!(market_of_prefix("us"), Some(Market::Us));
        assert_eq!(market_of_prefix("jp"), None);
        assert!(secid("hk", "00700", Market::Hk).is_some());
        assert!(secid("sh", "00700", Market::Cn).is_none());
    }
}
