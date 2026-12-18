//! Quote fetching from Tencent's public `qt.gtimg.cn` endpoint, with a task
//! budget, alerting and graceful degradation. Nothing here runs during
//! `render()`.

use crate::{
    model::{Quote, Snapshot, tencent_code},
    state::{State, now_secs},
};
use openidea_plugin::{Error, HttpRequest, NotificationAction, NotificationLevel, host};

const QUOTE_HOST: &str = "qt.gtimg.cn";
const SOURCE_LABEL: &str = "腾讯行情";

/// How one quote fetch ended. The caller owns rescheduling and publishing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Fresh quotes were parsed and stored.
    Updated,
    /// Network, HTTP or parse failure: retry with backoff.
    TransientFailure,
    /// A capability was refused: pause automatic refresh until a user attempt.
    Denied(String),
    /// The task was cancelled: neither failures nor denial state change.
    Cancelled,
    /// The watchlist is empty; no request was made.
    Empty,
}

fn build_codes(state: &State) -> Vec<String> {
    let mut ids: Vec<String> = state.watch.iter().map(|w| w.symbol.clone()).collect();
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|s| seen.insert(s.clone()));
    ids.iter().filter_map(|s| tencent_code(s)).collect()
}

fn build_url(codes: &[String]) -> String {
    format!("https://{QUOTE_HOST}/q={}", codes.join(","))
}

fn check_alerts(state: &State) {
    let Some(snapshot) = &state.snapshot else {
        return;
    };
    for item in &state.watch {
        let Some(q) = snapshot.quotes.iter().find(|q| q.symbol == item.symbol) else {
            continue;
        };
        let Some(price) = q.price else { continue };
        let hit = item.above.map(|v| price >= v).unwrap_or(false)
            || item.below.map(|v| price <= v).unwrap_or(false);
        if !hit || state.alert_fired(&item.symbol) {
            continue;
        }
        let name = item.alias.clone().unwrap_or_else(|| q.name.clone());
        let body = format!("{name} 现价 {price:.2}，已触及设定的预警阈值");
        let _ = host::notify_with_actions(
            NotificationLevel::Warning,
            &format!("{name} 触及预警"),
            &body,
            &[NotificationAction::new("打开面板", "reveal")],
        );
        state.mark_alert(&item.symbol);
    }
}

/// Fetch the whole watchlist in one request. Every failure degrades: the cached
/// snapshot is kept and the reason is recorded, so callers never turn a network
/// outage into a command error. Scheduling and the explicit user retry live in
/// `lib.rs` / `schedule.rs`.
pub fn sync(state: &mut State) -> SyncOutcome {
    let codes = build_codes(state);
    if codes.is_empty() {
        state.meta.last_error = Some("自选股为空".into());
        let _ = state.save_meta();
        return SyncOutcome::Empty;
    }

    let task = host::begin_task("刷新行情", true);
    task.report(0, Some(3), Some("请求行情"));
    if task.is_cancelled() {
        return SyncOutcome::Cancelled;
    }

    let request = HttpRequest {
        timeout_ms: Some(4000),
        ..HttpRequest::get(&build_url(&codes)).header("Accept", "text/plain")
    };

    let mut outcome: Option<Vec<Quote>> = None;
    let mut last_error: Option<String> = None;
    let mut failure: SyncOutcome = SyncOutcome::TransientFailure;
    match host::fetch(&request) {
        Ok(response) if response.status == 200 => {
            match crate::quote::parse_tencent(&response.body) {
                Ok(quotes) => outcome = Some(quotes),
                Err(e) => last_error = Some(format!("腾讯行情解析失败：{e}")),
            }
        }
        Ok(response) => last_error = Some(format!("腾讯行情 HTTP {}", response.status)),
        Err(Error::Denied(cap)) => {
            last_error = Some(format!("网络权限未授予（{cap}）"));
            failure = SyncOutcome::Denied(cap.to_string());
        }
        Err(Error::Cancelled) => return SyncOutcome::Cancelled,
        Err(e) => last_error = Some(format!("腾讯行情：{e}")),
    }

    let now = now_secs();
    match outcome {
        Some(quotes) => {
            state.snapshot = Some(Snapshot {
                fetched_at: now,
                source: SOURCE_LABEL.to_string(),
                quotes,
            });
            state.meta.last_fetch_at = now;
            state.meta.failures = 0;
            state.meta.last_error = None;
            let _ = state.save_snapshot();
            let _ = state.save_meta();
            task.report(2, Some(3), Some("检查预警"));
            check_alerts(state);
            task.report(3, Some(3), None);
            SyncOutcome::Updated
        }
        None => {
            state.meta.failures = state.meta.failures.saturating_add(1);
            state.meta.last_error = last_error.or_else(|| Some("行情源不可达".into()));
            let _ = state.save_meta();
            task.report(3, Some(3), None);
            failure
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WatchItem;
    use encoding_rs::GBK;
    use openidea_plugin::HttpResponse;
    use openidea_plugin::mock::MockHost;

    fn gbk(s: &str) -> Vec<u8> {
        let (bytes, _, _) = GBK.encode(s);
        bytes.into_owned()
    }

    fn good() -> Vec<u8> {
        gbk(concat!(
            "v_sh600519=\"1~贵州茅台~600519~1438.55~1435.26~1426.30~18370~10067~8302~",
            "1438.55~1~1438.54~1~1438.45~1~1438.44~1~1438.34~1~1439.00~3~1439.04~1~",
            "1439.20~1~1439.50~3~1439.55~1~~20261116113253~3.29~0.23~1445.60~1425.00~",
            "1438.55/18370/2640163153~18370~264016~0.15~21.89\";",
            "v_sh000001=\"1~上证指数~000001~3620.00~3634.35~3611.54~277036290~0~0~",
            "0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~0.00~0~~",
            "20261116113200~-14.35~-0.39~3623.12~3593.45~3620.00/277036290/421756737368~",
            "277036290~42175674~0.57~16.50\";"
        ))
    }

    fn mock() -> MockHost {
        MockHost::install().with_capabilities(&["storage", "events", "net:qt.gtimg.cn"])
    }

    #[test]
    fn builds_one_batched_request_for_the_watchlist() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        assert_eq!(sync(&mut s), SyncOutcome::Updated);
        let requests = h.requests();
        assert_eq!(requests.len(), 1);
        assert!(
            requests[0].url.starts_with("https://qt.gtimg.cn/q="),
            "url: {}",
            requests[0].url
        );
        assert!(requests[0].url.contains("sh600519"));
        assert!(
            !requests[0].url.contains("sh000001"),
            "indices are no longer fetched"
        );
        assert_eq!(requests[0].timeout_ms, Some(4000));
        assert_eq!(s.snapshot.as_ref().unwrap().quotes.len(), 2);
        assert_eq!(s.snapshot.as_ref().unwrap().source, "腾讯行情");
        assert_eq!(s.meta.failures, 0);
    }

    #[test]
    fn one_batched_request_covers_all_three_markets() {
        let h = mock();
        let mut s = State::load();
        for sym in ["1.600519", "hk.00700", "us.AAPL"] {
            s.watch.push(WatchItem {
                symbol: sym.into(),
                ..Default::default()
            });
        }
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        assert_eq!(sync(&mut s), SyncOutcome::Updated);
        let requests = h.requests();
        assert_eq!(requests.len(), 1, "still a single batched request");
        let url = &requests[0].url;
        assert!(url.contains("sh600519"), "A-share code: {url}");
        assert!(url.contains("hk00700"), "HK code: {url}");
        assert!(url.contains("usAAPL"), "US code: {url}");
        assert_eq!(requests[0].timeout_ms, Some(4000));
    }

    #[test]
    fn hk_us_quotes_match_watch_symbols_from_live_shapes() {
        let h = mock();
        let mut s = State::load();
        for sym in ["hk.00700", "us.AAPL"] {
            s.watch.push(WatchItem {
                symbol: sym.into(),
                ..Default::default()
            });
        }
        // Real endpoint shapes: US code field carries an exchange suffix while
        // the request key is the base ticker; timestamps use separators.
        let body = gbk(concat!(
            "v_usAAPL=\"200~苹果~AAPL.OQ~328.73~326.57~326.05~62634391~0~0~",
            "329.60~1000~0~0~0~0~0~0~0~0~329.70~280~0~0~0~0~0~0~0~0~~",
            "2026-12-17 16:00:01~2.16~0.66~329.90~324.96~USD~62634391~20556802740~",
            "0.43~36.61\";",
            "v_hk00700=\"100~腾讯控股~00700~341.000~342.000~343.400~19393266.0~0~0~",
            "341.000~0~0~0~0~0~0~0~0~0~341.000~0~0~0~0~0~0~0~0~0~19393266.0~",
            "2026/12/18 16:08:51~-1.000~-0.29~347.600~339.000~341.000~19393266.0\";"
        ));
        h.on_fetch(move |_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: body.clone(),
            })
        });
        assert_eq!(sync(&mut s), SyncOutcome::Updated);
        let url = &h.requests()[0].url;
        assert!(url.contains("usAAPL"), "base ticker in request: {url}");
        assert!(!url.contains("usAAPL.OQ"), "no suffix in request: {url}");
        assert!(url.contains("hk00700"));
        let snap = s.snapshot.as_ref().unwrap();
        // Each quoted symbol must exactly match a watch symbol, otherwise the
        // row renders as "—" even though data was fetched.
        for sym in ["hk.00700", "us.AAPL"] {
            let q = snap.quotes.iter().find(|q| q.symbol == sym);
            assert!(q.is_some(), "quote for {sym} must match watch symbol");
            assert!(q.unwrap().price.is_some(), "{sym} must have a price");
            assert!(q.unwrap().ts.is_some(), "{sym} must have a parsed time");
        }
    }

    #[test]
    fn empty_watchlist_makes_no_request_and_reports_empty() {
        let h = mock();
        let mut s = State::load();
        assert_eq!(sync(&mut s), SyncOutcome::Empty);
        assert!(h.requests().is_empty());
        assert!(h.tasks().is_empty());
        assert!(s.status_text().contains("自选股为空"));
    }

    #[test]
    fn bad_payload_keeps_the_previous_snapshot_and_is_transient() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        s.snapshot = Some(Snapshot {
            fetched_at: 1,
            source: "旧缓存".into(),
            quotes: vec![],
        });
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: b"not a quote".to_vec(),
            })
        });
        assert_eq!(sync(&mut s), SyncOutcome::TransientFailure);
        assert_eq!(s.snapshot.as_ref().unwrap().source, "旧缓存");
        assert!(s.status_text().contains("解析失败"));
        assert_eq!(s.meta.failures, 1);
    }

    #[test]
    fn http_error_keeps_the_previous_snapshot_and_is_transient() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 503,
                headers: vec![],
                body: vec![],
            })
        });
        assert_eq!(sync(&mut s), SyncOutcome::TransientFailure);
        assert!(s.snapshot.is_none());
        assert!(s.status_text().contains("503"));
        assert_eq!(s.meta.failures, 1);
    }

    #[test]
    fn denied_network_degrades_and_reports_capability() {
        let h = MockHost::install().with_capabilities(&["storage"]);
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        assert_eq!(sync(&mut s), SyncOutcome::Denied("net:qt.gtimg.cn".into()));
        assert!(s.status_text().contains("权限"));
        assert_eq!(s.meta.failures, 1);
        assert!(!h.tasks().is_empty());
    }

    #[test]
    fn cancellation_does_not_count_as_a_failure() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        h.on_fetch(|_| Err(Error::Cancelled));
        assert_eq!(sync(&mut s), SyncOutcome::Cancelled);
        assert_eq!(s.meta.failures, 0);
        assert!(s.meta.last_error.is_none());
    }

    #[test]
    fn every_call_fetches_without_the_old_fifty_five_second_throttle() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        sync(&mut s);
        sync(&mut s);
        assert_eq!(h.requests().len(), 2);
    }

    #[test]
    fn alert_fires_once_per_day() {
        let h = mock();
        let mut s = State::load();
        s.watch.push(WatchItem {
            symbol: "1.600519".into(),
            above: Some(1400.0),
            ..Default::default()
        });
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        sync(&mut s);
        assert_eq!(h.notifications_with_actions().len(), 1);
        sync(&mut s);
        assert_eq!(h.notifications_with_actions().len(), 1);
    }
}
