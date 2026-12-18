//! Fuzzy stock search via Tencent's JSON smartbox endpoint. Accepts a code
//! fragment, a Chinese name or pinyin initials (e.g. `gzmt` -> 贵州茅台) and
//! returns `(symbol, name)` candidates for the add dialog.
//!
//! `/s3/` on `smartbox.gtimg.cn` is the lighter text endpoint, but it only
//! returns ETFs for broad Chinese words like 银行 (and nothing for `t=gp-a`),
//! so name search uses the JSON endpoint whose `data.stock` lists up to 50
//! instruments with a `GP-A` type tag.

use openidea_plugin::{Error, HttpRequest, host};

pub const SEARCH_HOST: &str = "proxy.finance.qq.com";
pub const SEARCH_TASK_TITLE: &str = "搜索股票";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    Denied(String),
    Cancelled,
    Http(u16),
    Failed(String),
}

impl SearchError {
    /// Status string used by the add-dialog `searchResult` message.
    pub fn status(&self) -> &'static str {
        match self {
            SearchError::Denied(_) => "denied",
            SearchError::Cancelled => "cancelled",
            SearchError::Http(_) | SearchError::Failed(_) => "error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            SearchError::Denied(cap) => {
                format!("股票搜索需要网络权限，请在插件权限中授权 {cap}")
            }
            SearchError::Cancelled => "已取消".into(),
            SearchError::Http(code) => format!("搜索行情源返回 HTTP {code}"),
            SearchError::Failed(text) => text.clone(),
        }
    }

    pub fn grant(&self) -> Option<&str> {
        match self {
            SearchError::Denied(cap) => Some(cap),
            _ => None,
        }
    }
}

/// `(symbol, name)` pairs matching `keyword`. The symbol is the `market.code`
/// secid the quote fetch and `model::normalize` use.
///
/// Every call runs inside a cancellable task with a 4 second timeout, so the
/// command/dialog budget stays bounded and the progress indicator can be
/// cancelled by the user.
pub fn search_symbols(keyword: &str) -> Result<Vec<(String, String)>, SearchError> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Ok(Vec::new());
    }
    let task = host::begin_task(SEARCH_TASK_TITLE, true);
    task.report(0, Some(2), Some("检索股票"));
    if task.is_cancelled() {
        return Err(SearchError::Cancelled);
    }

    let url = format!(
        "https://{SEARCH_HOST}/ifzqgtimg/appstock/smartbox/search/get?q={}",
        urlencode(kw)
    );
    let request = HttpRequest {
        timeout_ms: Some(4000),
        ..HttpRequest::get(&url).header("Accept", "application/json")
    };
    let response = match host::fetch(&request) {
        Ok(response) => response,
        Err(Error::Denied(cap)) => {
            task.report(2, Some(2), None);
            return Err(SearchError::Denied(cap));
        }
        Err(Error::Cancelled) => {
            task.report(2, Some(2), None);
            return Err(SearchError::Cancelled);
        }
        Err(other) => {
            task.report(2, Some(2), None);
            return Err(SearchError::Failed(format!("搜索行情源不可达：{other}")));
        }
    };
    if task.is_cancelled() {
        task.report(2, Some(2), None);
        return Err(SearchError::Cancelled);
    }
    if response.status != 200 {
        task.report(2, Some(2), None);
        return Err(SearchError::Http(response.status));
    }
    task.report(1, Some(2), Some("解析结果"));
    let result =
        parse_search(&response.body).map_err(|e| SearchError::Failed(format!("搜索解析失败：{e}")));
    task.report(2, Some(2), None);
    result
}

fn parse_search(bytes: &[u8]) -> Result<Vec<(String, String)>, Error> {
    // Unparseable or empty bodies mean "no matches" rather than a hard error,
    // so the dialog can answer with a friendly "未找到匹配".
    let root: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let Some(stocks) = root
        .get("data")
        .and_then(|d| d.get("stock"))
        .and_then(|s| s.as_array())
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in stocks {
        let Some(fields) = item.as_array() else {
            continue;
        };
        let Some(market) = fields.first().and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(code) = fields.get(1).and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(name) = fields.get(2).and_then(|v| v.as_str()) else {
            continue;
        };
        // `[4]` is the instrument type: `GP-A` for A-shares, `GP` for HK/US
        // listings, `ETF` for funds. Only stocks from the three supported
        // markets are kept; funds, bonds and indices are filtered out.
        let Some(kind) = fields.get(4).and_then(|v| v.as_str()) else {
            continue;
        };
        let symbol = match market {
            "sh" if kind == "GP-A" && code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) => {
                format!("1.{code}")
            }
            "sz" | "bj"
                if kind == "GP-A"
                    && code.len() == 6
                    && code.bytes().all(|b| b.is_ascii_digit()) =>
            {
                format!("0.{code}")
            }
            "hk" if kind == "GP"
                && !code.is_empty()
                && code.len() <= 5
                && code.bytes().all(|b| b.is_ascii_digit()) =>
            {
                format!("hk.{code:0>5}")
            }
            "us" if kind == "GP"
                && !code.is_empty()
                && code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.') =>
            {
                format!("us.{}", crate::market::us_base_ticker(code))
            }
            _ => continue,
        };
        out.push((symbol, name.to_string()));
        if out.len() >= 50 {
            break;
        }
    }
    Ok(out)
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{:02X}", b));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{HttpResponse, mock::MockHost};

    // Shape captured from the live endpoint on 2026-11-16 (a few of the 50
    // `stock` rows, including the HK/US/ETF rows the parser must drop).
    const SEARCH: &str = r#"{"code":0,"msg":"","data":{"sector":[["pt","01801780","银行","","BK-HY-1"]],"stock":[
        ["sh","601988","中国银行","","GP-A"],
        ["hk","03988","中国银行","","GP"],
        ["sz","002142","宁波银行","","GP-A"],
        ["us","BACHY.PS","中国银行","","GP"],
        ["sh","512800","银行ETF华宝","yhetfhb","ETF"]
    ]}}"#;

    fn mock() -> MockHost {
        MockHost::install().with_capabilities(&["net:proxy.finance.qq.com"])
    }

    #[test]
    fn parses_live_shape_and_keeps_supported_stocks() {
        let r = parse_search(SEARCH.as_bytes()).unwrap();
        // Two A-shares + one HK + one US; the ETF is still filtered out.
        assert_eq!(r.len(), 4);
        assert_eq!(r[0], ("1.601988".into(), "中国银行".into()));
        assert_eq!(r[1], ("hk.03988".into(), "中国银行".into()));
        assert_eq!(r[2], ("0.002142".into(), "宁波银行".into()));
        assert_eq!(r[3], ("us.BACHY".into(), "中国银行".into()));
        assert!(!r.iter().any(|(s, _)| s.contains("512800")));
    }

    #[test]
    fn filters_funds_bonds_indices_and_unknown_markets() {
        let body = r#"{"data":{"stock":[
            ["sh","601988","中国银行","","GP-A"],
            ["hk","00700","腾讯控股","","GP"],
            ["us","AAPL","苹果","","GP"],
            ["sh","512800","银行ETF","","ETF"],
            ["sh","019999","某债券","","Bond"],
            ["jp","7203","丰田","","GP"]
        ]}}"#;
        let r = parse_search(body.as_bytes()).unwrap();
        let symbols: Vec<&str> = r.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(symbols, ["1.601988", "hk.00700", "us.AAPL"]);
    }

    #[test]
    fn no_match_and_malformed_bodies_are_empty() {
        for body in [
            "not json",
            "{}",
            r#"{"data":{}}"#,
            r#"{"data":{"stock":[]}}"#,
            r#"{"code":1,"msg":"error"}"#,
        ] {
            assert!(
                parse_search(body.as_bytes()).unwrap().is_empty(),
                "should be empty: {body}"
            );
        }
    }

    #[test]
    fn query_hits_the_json_endpoint_inside_a_task() {
        let h = mock();
        h.on_fetch(|req| {
            assert!(
                req.url.starts_with(
                    "https://proxy.finance.qq.com/ifzqgtimg/appstock/smartbox/search/get?q="
                ),
                "url: {}",
                req.url
            );
            assert!(
                req.url.contains("%E9%93%B6%E8%A1%8C"),
                "keyword must be urlencoded: {}",
                req.url
            );
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: SEARCH.as_bytes().to_vec(),
            })
        });
        let got = search_symbols("银行").unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!(h.tasks().len(), 1);
        assert_eq!(h.tasks()[0].title, SEARCH_TASK_TITLE);
    }

    #[test]
    fn pinyin_initials_are_forwarded_unchanged() {
        let h = mock();
        h.on_fetch(|req| {
            assert!(req.url.contains("q=gzmt"), "url: {}", req.url);
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: SEARCH.as_bytes().to_vec(),
            })
        });
        assert_eq!(search_symbols("gzmt").unwrap().len(), 4);
    }

    #[test]
    fn missing_grant_is_reported_as_denied_with_its_capability() {
        let _h = MockHost::install().with_capabilities(&["storage"]);
        let err = search_symbols("银行").unwrap_err();
        assert_eq!(err, SearchError::Denied("net:proxy.finance.qq.com".into()));
        assert_eq!(err.status(), "denied");
        assert_eq!(err.grant(), Some("net:proxy.finance.qq.com"));
        assert!(err.message().contains("net:proxy.finance.qq.com"));
    }

    #[test]
    fn http_failure_and_timeout_are_classified_as_errors() {
        let h = mock();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 502,
                headers: vec![],
                body: vec![],
            })
        });
        let err = search_symbols("银行").unwrap_err();
        assert_eq!(err, SearchError::Http(502));
        assert_eq!(err.status(), "error");
        assert!(err.message().contains("502"));

        let h2 = mock();
        h2.on_fetch(|_| Err(Error::Failed("request timed out".into())));
        let err2 = search_symbols("银行").unwrap_err();
        assert!(matches!(err2, SearchError::Failed(_)), "err: {err2:?}");
        assert_eq!(err2.status(), "error");
        assert!(err2.message().contains("timed out"));
    }

    #[test]
    fn cancelled_fetch_returns_cancelled_status() {
        let h = mock();
        h.on_fetch(|_| Err(Error::Cancelled));
        let err = search_symbols("银行").unwrap_err();
        assert_eq!(err, SearchError::Cancelled);
        assert_eq!(err.status(), "cancelled");
        assert_eq!(err.grant(), None);
    }
}
