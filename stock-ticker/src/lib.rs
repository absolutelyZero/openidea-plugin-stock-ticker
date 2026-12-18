//! Stock Ticker — A-share, Hong Kong and US quotes in a WebView panel.
//! Plugin API 1.21 (`engines.openidea = "^1.21"`).
//!
//! The panel is a WebView page (`[[contributes.views]] web = "web/index.html"`).
//! The page renders snapshots and reports visibility; it owns no timer. The
//! plugin schedules refreshes with the host one-shot timer (`host::schedule`),
//! backs off on failures, pauses automatic refresh on a permission denial, and
//! hosts the type-ahead add dialog (`web/add.html`).
//! Page <-> plugin messages are versioned JSON (`v: 1`).

mod market;
mod minute;
mod model;
mod quote;
mod schedule;
mod search;
mod state;
mod sync;

use model::{RenderOptions, Row, WatchItem};
use openidea_plugin::{
    Context, Error, Event, EventKind, Invocation, LogLevel, PickItem, Plugin, StatusItem, host,
    register_plugin,
    views::{TableSort, View, ViewEvent, Viewport, Views},
};
use schedule::{RefreshSchedule, clamp_interval};
use state::State;
use sync::SyncOutcome;

const VIEW_WATCHLIST: &str = "watchlist";
const DIALOG_ADD: &str = "add-stock";
const REFRESH_TIMER: &str = "refresh";
const DEFAULT_INTERVAL_SECS: u32 = 10;
/// Storage key for the page's refresh interval.
const INTERVAL_KEY: &str = "web.intervalSec";
const PROTOCOL_VERSION: u64 = 1;
const MAX_INBOUND_BYTES: usize = 64 * 1024;

pub struct StockPlugin {
    state: State,
    schedule: RefreshSchedule,
    dialog_open: bool,
    dialog_generation: u64,
    latest_search_req: i64,
}

impl Default for StockPlugin {
    fn default() -> Self {
        Self {
            state: State::default(),
            schedule: RefreshSchedule::default(),
            dialog_open: false,
            dialog_generation: 0,
            latest_search_req: -1,
        }
    }
}

pub(crate) fn render_options(state: &State) -> RenderOptions {
    RenderOptions {
        precision: state.config.precision,
        sort: state.sort,
        arrow_style: state.config.arrow_style,
        order_mode: state.order_mode,
    }
}

/// The watchlist rows in their current order.
pub(crate) fn current_rows(state: &State) -> Vec<Row> {
    model::ordered_rows(&state.watch, state.snapshot.as_ref(), render_options(state))
}

/// `(symbols, rows)` in display order: the sorted watchlist. The two vectors
/// share an index so a page row maps to its symbol for double-click / removal.
pub(crate) fn table_rows(state: &State) -> (Vec<String>, Vec<Vec<String>>) {
    current_rows(state)
        .into_iter()
        .map(|r| (r.symbol, r.cells))
        .unzip()
}

/// The browser URL for a symbol's quote page, per market.
/// A-share keeps the existing eastmoney layout; HK/US use their own paths.
fn quote_url(symbol: &str) -> String {
    let Ok(sym) = market::Symbol::parse(symbol) else {
        return format!("https://quote.eastmoney.com/{symbol}.html");
    };
    match sym.market {
        market::Market::Cn => {
            let (m, code) = symbol.split_once('.').unwrap_or(("1", symbol));
            let prefix = match m {
                "1" => "sh",
                "0" if code.starts_with('4') || code.starts_with('8') => "bj",
                _ => "sz",
            };
            format!("https://quote.eastmoney.com/{prefix}{code}.html")
        }
        market::Market::Hk => format!("https://quote.eastmoney.com/hk/{}.html", sym.code),
        market::Market::Us => format!("https://quote.eastmoney.com/us/{}.html", sym.code),
    }
}

fn interval_sec() -> u32 {
    let stored = host::storage::get(INTERVAL_KEY)
        .ok()
        .flatten()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    clamp_interval(stored)
}

/// Local-market clock for a quote timestamp; A-share keeps Beijing time.
fn clock_of(ts: i64, symbol: &str) -> String {
    let market = market::Symbol::parse(symbol)
        .map(|s| s.market)
        .unwrap_or(market::Market::Cn);
    let offset = market::utc_offset_hours(market, ts) as i64 * 3_600;
    let secs = (ts + offset).rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3_600,
        (secs % 3_600) / 60,
        secs % 60
    )
}

/// Keep the status bar item in sync with the latest snapshot.
fn set_index_status(state: &State) {
    let text = if state.watch.is_empty() {
        "行情 —".to_string()
    } else {
        format!("{} 只", state.watch.len())
    };
    host::set_status_item(
        "index",
        &StatusItem {
            text,
            tooltip: Some(format!("点击刷新 · {}", state.status_text())),
            command: Some("refresh".into()),
        },
    );
}

/// One message shape for the page: formatted rows plus everything the header,
/// footer and timer need. The page only renders; it never fetches.
fn snapshot_json(state: &State, schedule: &RefreshSchedule) -> String {
    let (symbols, rows) = table_rows(state);
    // Per-row market / currency metadata for hover titles and the status bar.
    // A-share rows stay identical to the pre-change snapshot shape.
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .zip(symbols.iter())
        .map(|(cells, symbol)| {
            serde_json::json!({
                "symbol": symbol,
                "cells": cells,
                "market": model::market_label(symbol),
                "currency": model::currency_of(symbol),
                "displayCode": model::display_code(symbol),
            })
        })
        .collect();
    let (clock, age) = match &state.snapshot {
        Some(s) => {
            // Use the freshest timestamp's own market timezone.
            let clock = s
                .quotes
                .iter()
                .filter_map(|q| q.ts.map(|t| (t, q.symbol.as_str())))
                .max_by_key(|(t, _)| *t)
                .map(|(t, sym)| clock_of(t, sym))
                .unwrap_or_default();
            (clock, state::now_secs().saturating_sub(s.fetched_at))
        }
        None => (String::new(), -1),
    };
    let denied = schedule.denied();
    serde_json::json!({
        "v": PROTOCOL_VERSION,
        "type": "snapshot",
        "columns": model::COLUMNS,
        "rows": rows,
        "config": {
            "intervalSec": schedule.interval_secs(),
            "orderMode": match state.order_mode {
                model::OrderMode::Custom => "custom",
                model::OrderMode::Column => "column",
            },
        },
        "source": state.snapshot.as_ref().map(|s| s.source.clone()).unwrap_or_default(),
        "clock": clock,
        "ageSec": age,
        "error": state.meta.last_error,
        "denied": denied,
        "status": state.status_text(),
    })
    .to_string()
}

/// Push a snapshot to the page and refresh the status bar.
pub(crate) fn publish(state: &State, schedule: &RefreshSchedule) {
    let _ = host::post_view_message(VIEW_WATCHLIST, &snapshot_json(state, schedule));
    set_index_status(state);
}

/// Build an intraday response. The page echoes `reqId` back to discard stale
/// responses, so this function never keeps request state on the plugin side.
fn minute_json(
    req_id: i64,
    symbol: &str,
    result: Result<&model::MinuteSeries, &minute::MinuteError>,
) -> String {
    let (status, date, prev_close, points, source, fetched_at, error, grant) = match result {
        Ok(series) => (
            "ok",
            series.date.clone(),
            serde_json::to_value(series.prev_close).unwrap_or(serde_json::Value::Null),
            series
                .points
                .iter()
                .map(|p| serde_json::json!([p.time, p.price, p.volume]))
                .collect::<Vec<_>>(),
            series.source.clone(),
            series.fetched_at,
            serde_json::Value::Null,
            serde_json::Value::Null,
        ),
        Err(e) => (
            e.status(),
            String::new(),
            serde_json::Value::Null,
            Vec::new(),
            String::new(),
            0,
            serde_json::Value::String(e.message()),
            serde_json::to_value(e.grant()).unwrap_or(serde_json::Value::Null),
        ),
    };
    let market = market::Symbol::parse(symbol)
        .map(|s| s.market)
        .unwrap_or(market::Market::Cn);
    let sessions: Vec<serde_json::Value> = market
        .sessions()
        .iter()
        .map(|(a, b)| serde_json::json!([a, b]))
        .collect();
    serde_json::json!({
        "v": PROTOCOL_VERSION,
        "type": "minute",
        "reqId": req_id,
        "symbol": symbol,
        "status": status,
        "date": date,
        "prevClose": prev_close,
        "points": points,
        "source": source,
        "fetchedAt": fetched_at,
        "error": error,
        "grant": grant,
        "market": market.label(),
        "sessions": sessions,
    })
    .to_string()
}

/// Intraday responses are independent of snapshots: never touch the status bar
/// or rewrite quote rows when only a chart is being updated.
pub(crate) fn publish_minute(json: &str) {
    let _ = host::post_view_message(VIEW_WATCHLIST, json);
}

/// Parse and validate the versioned JSON envelope shared by the page bridge.
/// Missing/malformed/unsupported messages are ignored without changing state.
fn parse_message(text: &str) -> Option<serde_json::Value> {
    if text.len() > MAX_INBOUND_BYTES {
        return None;
    }
    let msg: serde_json::Value = serde_json::from_str(text).ok()?;
    let obj = msg.as_object()?;
    if obj.get("v").and_then(serde_json::Value::as_u64) != Some(PROTOCOL_VERSION) {
        return None;
    }
    obj.get("type").and_then(serde_json::Value::as_str)?;
    Some(msg)
}

fn reorder_watch(watch: &[WatchItem], order: &[String]) -> Vec<WatchItem> {
    use std::collections::HashSet;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut result: Vec<WatchItem> = Vec::with_capacity(watch.len());
    for symbol in order {
        if !seen.insert(symbol.as_str()) {
            continue;
        }
        if let Some(item) = watch.iter().find(|w| w.symbol == *symbol) {
            result.push(item.clone());
        }
    }
    for item in watch {
        if !seen.contains(item.symbol.as_str()) {
            result.push(item.clone());
        }
    }
    result
}

fn pick_symbol(state: &State, arg: Option<&str>, title: &str) -> Result<Option<String>, Error> {
    if let Some(a) = arg {
        let a = a.trim();
        if !a.is_empty() {
            return Ok(Some(a.to_string()));
        }
    }
    let items: Vec<PickItem> = state
        .watch
        .iter()
        .map(|w| PickItem::new(&w.symbol, w.alias.as_deref().unwrap_or(&w.symbol)))
        .collect();
    Ok(host::pick(title, &items)?)
}

impl StockPlugin {
    fn close_dialog_state(&mut self) {
        self.dialog_open = false;
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        self.latest_search_req = -1;
    }

    fn open_add_dialog(&mut self) -> Result<(), Error> {
        host::reveal_view(DIALOG_ADD)?;
        if !self.dialog_open {
            self.dialog_open = true;
            self.dialog_generation = self.dialog_generation.wrapping_add(1);
            self.latest_search_req = -1;
        }
        Ok(())
    }

    fn open_host_page(&mut self, view: &str, result: Result<(), Error>) {
        if let Err(e) = result {
            self.post_notice(view, &format!("无法打开宿主设置页：{e}"));
        }
    }

    fn send_view(&mut self, view: &str, msg: &serde_json::Value) {
        if host::post_view_message(view, &msg.to_string()).is_err()
            && view == DIALOG_ADD
            && self.dialog_open
        {
            self.close_dialog_state();
        }
    }

    fn post_notice(&mut self, view: &str, message: &str) {
        let msg = serde_json::json!({
            "v": PROTOCOL_VERSION,
            "type": "notice",
            "message": message,
        });
        self.send_view(view, &msg);
    }

    fn post_add_result(&mut self, status: &str, message: Option<&str>) {
        let msg = serde_json::json!({
            "v": PROTOCOL_VERSION,
            "type": "addResult",
            "status": status,
            "message": message,
        });
        self.send_view(DIALOG_ADD, &msg);
    }

    fn search_result_is_current(&self, generation: u64, req_id: i64) -> bool {
        self.dialog_open && self.dialog_generation == generation && self.latest_search_req == req_id
    }

    fn post_search_result(
        &mut self,
        generation: u64,
        req_id: i64,
        status: &str,
        items: Vec<serde_json::Value>,
        error: Option<&str>,
        grant: Option<&str>,
    ) {
        if !self.search_result_is_current(generation, req_id) {
            return;
        }
        let msg = serde_json::json!({
            "v": PROTOCOL_VERSION,
            "type": "searchResult",
            "reqId": req_id,
            "status": status,
            "items": items,
            "error": error,
            "grant": grant,
        });
        self.send_view(DIALOG_ADD, &msg);
    }

    fn display_name(&self, symbol: &str) -> String {
        if let Some(item) = self.state.watch.iter().find(|w| w.symbol == symbol)
            && let Some(alias) = &item.alias
            && !alias.trim().is_empty()
        {
            return alias.clone();
        }
        if let Some(quote) = self
            .state
            .snapshot
            .as_ref()
            .and_then(|s| s.quotes.iter().find(|q| q.symbol == symbol))
            && !quote.name.is_empty()
        {
            return quote.name.clone();
        }
        model::code_of(symbol).to_string()
    }

    fn reschedule(&mut self) {
        match self.schedule.next_delay_ms() {
            Some(ms) => match host::schedule(REFRESH_TIMER, ms) {
                Ok(()) => self.schedule.mark_armed(),
                Err(e) => {
                    self.schedule.clear_armed();
                    host::log(LogLevel::Warn, &format!("cannot schedule refresh: {e}"));
                }
            },
            None => {
                host::cancel_schedule(REFRESH_TIMER);
                self.schedule.clear_armed();
            }
        }
    }

    fn apply_outcome(&mut self, outcome: &SyncOutcome) {
        match outcome {
            SyncOutcome::Updated => self.schedule.record_success(),
            SyncOutcome::TransientFailure => self.schedule.record_transient_failure(),
            SyncOutcome::Denied(cap) => self.schedule.record_denied(cap.clone()),
            SyncOutcome::Cancelled => self.schedule.record_cancelled(),
            SyncOutcome::Empty => self.schedule.set_has_watch(false),
        }
        self.schedule.set_has_watch(!self.state.watch.is_empty());
    }

    /// User-triggered refresh: ignores backoff and a previous denial, updates
    /// the schedule from the outcome, and publishes.
    fn manual_refresh(&mut self) -> SyncOutcome {
        let outcome = sync::sync(&mut self.state);
        self.apply_outcome(&outcome);
        self.reschedule();
        publish(&self.state, &self.schedule);
        outcome
    }

    /// Automatic refresh from visibility/timer: gated by `auto_allowed`.
    fn auto_refresh(&mut self) {
        if !self.schedule.auto_allowed() {
            self.reschedule();
            publish(&self.state, &self.schedule);
            return;
        }
        let outcome = sync::sync(&mut self.state);
        self.apply_outcome(&outcome);
        self.reschedule();
        publish(&self.state, &self.schedule);
    }

    fn on_visibility(&mut self, visible: bool) {
        let was_visible = self.schedule.is_visible();
        self.schedule.set_visible(visible);
        if !visible {
            host::cancel_schedule(REFRESH_TIMER);
            self.schedule.clear_armed();
            return;
        }
        if !was_visible {
            self.auto_refresh();
        } else {
            self.reschedule();
        }
    }

    fn handle_minute(&mut self, msg: &serde_json::Value) {
        let symbol = msg
            .get("symbol")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let req_id = msg.get("reqId").and_then(|v| v.as_i64()).unwrap_or(-1);
        let force = msg.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
        if self.state.watch.iter().any(|w| w.symbol == symbol) {
            let result = minute::fetch_minute(&self.state, &symbol, force);
            if let Ok(series) = &result {
                self.state
                    .minute_cache
                    .insert(symbol.clone(), series.clone());
            }
            let json = minute_json(req_id, &symbol, result.as_ref());
            publish_minute(&json);
        } else {
            let error = minute::MinuteError::InvalidSymbol;
            let json = minute_json(req_id, &symbol, Err(&error));
            publish_minute(&json);
        }
    }

    fn handle_watchlist_message(&mut self, text: &str) -> Result<(), Error> {
        let Some(msg) = parse_message(text) else {
            return Ok(());
        };
        let kind = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "hello" => {
                self.schedule.set_has_watch(!self.state.watch.is_empty());
                publish(&self.state, &self.schedule);
            }
            "visibility" => {
                if let Some(visible) = msg.get("visible").and_then(|v| v.as_bool()) {
                    self.on_visibility(visible);
                }
            }
            "refresh" => {
                let _ = self.manual_refresh();
            }
            "sort" => {
                let last = model::COLUMNS.len() as u64 - 1;
                let column = msg
                    .get("column")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    .min(last) as u32;
                let descending = msg
                    .get("descending")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                self.state.sort = TableSort { column, descending };
                self.state.order_mode = model::OrderMode::Column;
                let _ = self.state.save_sort();
                let _ = self.state.save_order_mode();
                publish(&self.state, &self.schedule);
            }
            "reorder" => {
                let order: Vec<String> = msg
                    .get("order")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .take(model::MAX_WATCH)
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if !order.is_empty() {
                    self.state.watch = reorder_watch(&self.state.watch, &order);
                    let _ = self.state.save_watch();
                    self.state.order_mode = model::OrderMode::Custom;
                    let _ = self.state.save_order_mode();
                    self.schedule.set_has_watch(!self.state.watch.is_empty());
                }
                publish(&self.state, &self.schedule);
            }
            "open" => {
                if let Some(symbol) = msg.get("symbol").and_then(|v| v.as_str())
                    && self.state.watch.iter().any(|w| w.symbol == symbol)
                {
                    if let Err(e) = host::open_url(&quote_url(symbol)) {
                        host::log(LogLevel::Warn, &format!("cannot open quote page: {e}"));
                    }
                }
            }
            "remove" => {
                let Some(symbol) = msg.get("symbol").and_then(|v| v.as_str()) else {
                    return Ok(());
                };
                if !self.state.watch.iter().any(|w| w.symbol == symbol) {
                    return Ok(());
                }
                let name = self
                    .state
                    .watch
                    .iter()
                    .find(|w| w.symbol == symbol)
                    .and_then(|w| w.alias.clone())
                    .unwrap_or_else(|| symbol.to_string());
                if host::confirm(
                    "移除自选股",
                    &format!("确定移除 {}（{}）？", name, model::code_of(symbol)),
                )? {
                    self.state.watch.retain(|w| w.symbol != symbol);
                    let _ = self.state.save_watch();
                    self.schedule.set_has_watch(!self.state.watch.is_empty());
                    self.reschedule();
                }
                publish(&self.state, &self.schedule);
            }
            "add" => {
                if let Err(e) = self.open_add_dialog() {
                    self.post_notice(VIEW_WATCHLIST, &format!("无法打开添加对话框：{e}"));
                }
            }
            "prefs" => {
                if let Some(n) = msg.get("intervalSec").and_then(|v| v.as_u64()) {
                    let v = clamp_interval(u32::try_from(n).unwrap_or(u32::MAX));
                    let _ = host::storage::set(INTERVAL_KEY, &v.to_string());
                    self.schedule.set_interval(v);
                    self.reschedule();
                }
                publish(&self.state, &self.schedule);
            }
            "open-permissions" => {
                self.open_host_page(VIEW_WATCHLIST, host::open_permissions());
            }
            "open-settings" => {
                self.open_host_page(VIEW_WATCHLIST, host::open_settings(Some("general")));
            }
            "minute" => self.handle_minute(&msg),
            _ => {}
        }
        Ok(())
    }

    fn handle_dialog_message(&mut self, text: &str) {
        let Some(msg) = parse_message(text) else {
            return;
        };
        let kind = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "search" => {
                if !self.dialog_open {
                    return;
                }
                let query = msg
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let req_id = msg.get("reqId").and_then(|v| v.as_i64()).unwrap_or(-1);
                self.latest_search_req = req_id;
                let generation = self.dialog_generation;
                if query.is_empty() {
                    self.post_search_result(generation, req_id, "empty", Vec::new(), None, None);
                    return;
                }
                if let Ok(symbol) = model::normalize(&query) {
                    let name = self.display_name(&symbol);
                    let item = serde_json::json!({
                        "symbol": symbol,
                        "name": name,
                        "direct": true,
                    });
                    self.post_search_result(generation, req_id, "ok", vec![item], None, None);
                    return;
                }
                match search::search_symbols(&query) {
                    Ok(found) => {
                        let items: Vec<serde_json::Value> = found
                            .iter()
                            .map(|(symbol, name)| {
                                serde_json::json!({
                                    "symbol": symbol,
                                    "name": name,
                                    "direct": false,
                                })
                            })
                            .collect();
                        let status = if items.is_empty() { "empty" } else { "ok" };
                        self.post_search_result(generation, req_id, status, items, None, None);
                    }
                    Err(search::SearchError::Cancelled) => {}
                    Err(e) => {
                        self.post_search_result(
                            generation,
                            req_id,
                            e.status(),
                            Vec::new(),
                            Some(&e.message()),
                            e.grant(),
                        );
                    }
                }
            }
            "add" => {
                if !self.dialog_open {
                    return;
                }
                let raw = msg.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let symbol = match model::normalize(raw) {
                    Ok(s) => s,
                    Err(reason) => {
                        self.post_add_result("error", Some(&reason));
                        return;
                    }
                };
                if self.state.watch.len() >= model::MAX_WATCH {
                    self.post_add_result("error", Some("自选股已达 200 条上限"));
                    return;
                }
                if self.state.watch.iter().any(|w| w.symbol == symbol) {
                    self.post_add_result("error", Some("该股票已在自选股中"));
                    return;
                }
                self.state.watch.push(WatchItem {
                    symbol: symbol.clone(),
                    ..Default::default()
                });
                if let Err(e) = self.state.save_watch() {
                    self.state.watch.pop();
                    self.post_add_result("error", Some(&format!("保存自选股失败：{e}")));
                    return;
                }
                self.schedule.set_has_watch(true);
                self.post_add_result("ok", None);
                let _ = self.manual_refresh();
            }
            _ => {}
        }
    }
}

impl Plugin for StockPlugin {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        self.state = State::load();
        let mut schedule =
            RefreshSchedule::new(interval_sec()).with_failures(self.state.meta.failures);
        schedule.set_has_watch(!self.state.watch.is_empty());
        self.schedule = schedule;
        if let Err(e) = host::subscribe(EventKind::SettingsChanged) {
            host::log(
                LogLevel::Warn,
                &format!("settings-changed subscription unavailable: {e}"),
            );
        }
        publish(&self.state, &self.schedule);
        Ok(())
    }

    fn deactivate(&mut self) {
        host::cancel_schedule(REFRESH_TIMER);
        self.schedule.clear_armed();
        self.close_dialog_state();
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        for event in events {
            match event {
                Event::Timer(id) if id == REFRESH_TIMER => {
                    self.schedule.timer_fired();
                    if self.schedule.auto_allowed() {
                        self.auto_refresh();
                    } else {
                        self.reschedule();
                    }
                }
                Event::Other { kind, .. } if kind == "settings-changed" => {
                    self.state.refresh_config();
                    publish(&self.state, &self.schedule);
                }
                _ => {}
            }
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        _ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.state.refresh_config();
        match id {
            "refresh" => {
                let _ = self.manual_refresh();
                Ok(Some(self.state.status_text()))
            }
            "test-connection" => match self.manual_refresh() {
                SyncOutcome::Updated => Ok(Some("行情源连接正常".into())),
                SyncOutcome::Cancelled => Err(Error::Cancelled),
                SyncOutcome::Empty => Err(Error::Invalid("自选股为空，无法测试行情源".into())),
                SyncOutcome::TransientFailure | SyncOutcome::Denied(_) => Err(Error::Invalid(
                    self.state
                        .meta
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "行情源不可达".into()),
                )),
            },
            "reveal" => {
                host::reveal_view(VIEW_WATCHLIST)?;
                Ok(None)
            }
            "add" => {
                self.open_add_dialog()?;
                Ok(None)
            }
            "open" => match pick_symbol(&self.state, arg, "打开行情")? {
                Some(s) => {
                    host::open_url(&quote_url(&s))?;
                    Ok(Some(format!("已打开 {s}")))
                }
                None => Ok(None),
            },
            "remove" => {
                let symbol = match pick_symbol(&self.state, arg, "移除自选股")? {
                    Some(s) => s,
                    None => return Ok(None),
                };
                let name = self
                    .state
                    .watch
                    .iter()
                    .find(|w| w.symbol == symbol)
                    .and_then(|w| w.alias.clone())
                    .unwrap_or_else(|| symbol.clone());
                if !host::confirm(
                    "移除自选股",
                    &format!("确定移除 {}（{}）？", name, model::code_of(&symbol)),
                )? {
                    return Ok(None);
                }
                self.state.watch.retain(|w| w.symbol != symbol);
                let _ = self.state.save_watch();
                self.schedule.set_has_watch(!self.state.watch.is_empty());
                self.reschedule();
                publish(&self.state, &self.schedule);
                Ok(Some(format!("已移除 {symbol}")))
            }
            "open-permissions" => {
                self.open_host_page(VIEW_WATCHLIST, host::open_permissions());
                Ok(None)
            }
            "open-settings" => {
                self.open_host_page(VIEW_WATCHLIST, host::open_settings(Some("general")));
                Ok(None)
            }
            _ => Err(format!("unknown command {id}").into()),
        }
    }
}

impl Views for StockPlugin {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        Ok(View::message("正在加载行情…"))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, _ctx: &Invocation) -> Result<(), Error> {
        if view == DIALOG_ADD {
            if event.closed() {
                self.close_dialog_state();
                return Ok(());
            }
            if let ViewEvent::Message(text) = event {
                self.handle_dialog_message(&text);
            }
            return Ok(());
        }
        if view != VIEW_WATCHLIST {
            return Ok(());
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        self.handle_watchlist_message(&text)
    }
}

register_plugin!(StockPlugin, views);

#[cfg(test)]
mod tests {
    use super::*;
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
        MockHost::install().with_capabilities(&[
            "storage",
            "events",
            "net:qt.gtimg.cn",
            "net:proxy.finance.qq.com",
            "net:web.ifzq.gtimg.cn",
        ])
    }

    fn plugin() -> (MockHost, StockPlugin) {
        let h = mock();
        let mut p = StockPlugin::default();
        p.activate(&h.context("absolutelyzero.stock-ticker"))
            .unwrap();
        (h, p)
    }

    fn message(p: &mut StockPlugin, h: &MockHost, json: &str) {
        p.handle(
            VIEW_WATCHLIST,
            ViewEvent::Message(json.into()),
            &h.invocation(),
        )
        .unwrap();
    }

    fn dialog_message(p: &mut StockPlugin, h: &MockHost, json: &str) {
        p.handle(DIALOG_ADD, ViewEvent::Message(json.into()), &h.invocation())
            .unwrap();
    }

    fn last_snapshot(h: &MockHost) -> String {
        h.view_messages()
            .iter()
            .rev()
            .filter_map(|(_, m)| serde_json::from_str::<serde_json::Value>(m).ok())
            .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("snapshot"))
            .map(|v| v.to_string())
            .unwrap_or_default()
    }

    fn last_search_result(h: &MockHost) -> serde_json::Value {
        h.view_messages()
            .iter()
            .rev()
            .filter_map(|(_, m)| serde_json::from_str::<serde_json::Value>(m).ok())
            .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("searchResult"))
            .unwrap_or_default()
    }

    fn last_add_result(h: &MockHost) -> serde_json::Value {
        h.view_messages()
            .iter()
            .rev()
            .filter_map(|(_, m)| serde_json::from_str::<serde_json::Value>(m).ok())
            .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("addResult"))
            .unwrap_or_default()
    }

    #[test]
    fn activation_publishes_a_versioned_snapshot_and_subscribes_to_settings() {
        let (h, _p) = plugin();
        let snap = last_snapshot(&h);
        assert!(snap.contains("\"type\":\"snapshot\""), "snap: {snap}");
        assert!(snap.contains("\"v\":1"), "snap: {snap}");
        assert!(h.status_items().contains_key("index"));
        assert!(h.subscriptions().contains(&EventKind::SettingsChanged));
    }

    #[test]
    fn activation_survives_a_missing_events_capability() {
        let h = MockHost::install().with_capabilities(&["storage"]);
        let mut p = StockPlugin::default();
        p.activate(&h.context("absolutelyzero.stock-ticker"))
            .unwrap();
        assert!(!h.subscriptions().contains(&EventKind::SettingsChanged));
    }

    #[test]
    fn hello_only_pushes_the_snapshot_without_fetching() {
        let (h, mut p) = plugin();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        message(&mut p, &h, r#"{"v":1,"type":"hello"}"#);
        assert!(h.requests().is_empty());
        assert!(h.timers().is_empty());
        assert!(last_snapshot(&h).contains("\"intervalSec\":10"));
    }

    #[test]
    fn first_visible_fetches_and_arms_the_host_timer() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert_eq!(h.requests().len(), 1);
        let snap = last_snapshot(&h);
        assert!(snap.contains("贵州茅台"), "snap: {snap}");
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&10_000));
    }

    #[test]
    fn hiding_cancels_the_timer_and_does_not_reschedule() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert_eq!(h.timers().len(), 1);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":false}"#);
        assert!(h.timers().is_empty());
        assert!(!p.schedule.timer_armed());
        // Showing again refreshes once and rearms.
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert_eq!(h.requests().len(), 2);
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&10_000));
    }

    #[test]
    fn timer_event_refreshes_and_rearms() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        let ev = h.fire_timer(REFRESH_TIMER).expect("refresh timer armed");
        assert!(h.timers().is_empty());
        p.handle_events(&[ev], &h.invocation());
        assert_eq!(h.requests().len(), 2);
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&10_000));
    }

    #[test]
    fn repeated_failures_back_off_via_the_timer() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 503,
                headers: vec![],
                body: vec![],
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&20_000));
        let ev = h.fire_timer(REFRESH_TIMER).unwrap();
        p.handle_events(&[ev], &h.invocation());
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&40_000));
        let ev = h.fire_timer(REFRESH_TIMER).unwrap();
        p.handle_events(&[ev], &h.invocation());
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&60_000));
    }

    #[test]
    fn denied_auto_refresh_pauses_and_manual_refresh_ignores_backoff() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| Err(Error::Denied("net:qt.gtimg.cn".into())));
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert!(h.timers().is_empty(), "denied must not arm a timer");
        let snap = last_snapshot(&h);
        assert!(
            snap.contains("\"denied\":\"net:qt.gtimg.cn\""),
            "snap: {snap}"
        );
        assert_eq!(h.requests().len(), 1);
        // Hiding/showing again does not retry while denied.
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":false}"#);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        assert_eq!(h.requests().len(), 1);
        assert!(h.timers().is_empty());
        // After a grant, a manual refresh succeeds and resumes the schedule.
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        message(&mut p, &h, r#"{"v":1,"type":"refresh"}"#);
        assert_eq!(h.requests().len(), 2);
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&10_000));
        assert!(last_snapshot(&h).contains("\"denied\":null"));
    }

    #[test]
    fn manual_refresh_runs_even_during_backoff() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        p.schedule.set_visible(true);
        p.schedule.record_transient_failure();
        p.schedule.record_transient_failure();
        message(&mut p, &h, r#"{"v":1,"type":"refresh"}"#);
        assert_eq!(h.requests().len(), 1);
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&10_000));
    }

    #[test]
    fn prefs_clamps_the_interval_and_rearms_the_timer() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.schedule.set_has_watch(true);
        message(&mut p, &h, r#"{"v":1,"type":"visibility","visible":true}"#);
        message(&mut p, &h, r#"{"v":1,"type":"prefs","intervalSec":5}"#);
        assert_eq!(h.storage()["web.intervalSec"], "5");
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&5_000));
        message(&mut p, &h, r#"{"v":1,"type":"prefs","intervalSec":9999}"#);
        assert_eq!(h.storage()["web.intervalSec"], "300");
        assert_eq!(h.timers().get(REFRESH_TIMER), Some(&300_000));
        message(&mut p, &h, r#"{"v":1,"type":"prefs","intervalSec":1}"#);
        assert_eq!(h.storage()["web.intervalSec"], "3");
    }

    #[test]
    fn sort_message_clamps_column_and_persists() {
        let (h, mut p) = plugin();
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"sort","column":99,"descending":"yes"}"#,
        );
        assert_eq!(
            p.state.sort,
            TableSort {
                column: 3,
                descending: false
            }
        );
        assert!(h.storage().contains_key("sort.v1"));
    }

    #[test]
    fn reorder_message_reorders_watch_and_persists_in_custom_mode() {
        let (h, mut p) = plugin();
        for s in ["1.600519", "0.000001", "0.300750"] {
            p.state.watch.push(WatchItem {
                symbol: s.into(),
                ..Default::default()
            });
        }
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"reorder","order":["0.300750","1.600519","0.000001"]}"#,
        );
        let got: Vec<&str> = p.state.watch.iter().map(|w| w.symbol.as_str()).collect();
        assert_eq!(got, ["0.300750", "1.600519", "0.000001"]);
        assert_eq!(p.state.order_mode, model::OrderMode::Custom);
        assert_eq!(h.storage()["order-mode.v1"], "\"custom\"");
        let stored: Vec<serde_json::Value> =
            serde_json::from_str(&h.storage()["watch.v1"]).unwrap();
        let stored_symbols: Vec<&str> = stored
            .iter()
            .map(|v| v["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(stored_symbols, ["0.300750", "1.600519", "0.000001"]);
    }

    #[test]
    fn reorder_ignores_duplicates_unknown_and_appends_missing() {
        let (h, mut p) = plugin();
        for s in ["1.600519", "0.000001", "0.300750"] {
            p.state.watch.push(WatchItem {
                symbol: s.into(),
                ..Default::default()
            });
        }
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"reorder","order":["0.300750","0.300750","9.999999","1.600519"]}"#,
        );
        let got: Vec<&str> = p.state.watch.iter().map(|w| w.symbol.as_str()).collect();
        assert_eq!(got, ["0.300750", "1.600519", "0.000001"]);
    }

    #[test]
    fn reorder_caps_the_order_array_at_the_watch_limit() {
        let (h, mut p) = plugin();
        p.state.watch = (0..model::MAX_WATCH)
            .map(|i| WatchItem {
                symbol: format!("1.{:06}", 600000 + i),
                ..Default::default()
            })
            .collect();
        // 200 unknown symbols fill the cap, so a valid symbol after them is ignored
        // and the omitted watchlist items keep their original relative order.
        let mut order: Vec<String> = (0..model::MAX_WATCH)
            .map(|_| "9.999999".to_string())
            .collect();
        order.push("1.600000".to_string());
        let msg = serde_json::json!({"v": 1, "type": "reorder", "order": order}).to_string();
        message(&mut p, &h, &msg);
        assert_eq!(p.state.watch[0].symbol, "1.600000");
        assert_eq!(p.state.watch[model::MAX_WATCH - 1].symbol, "1.600199");
    }

    #[test]
    fn sort_message_switches_to_column_mode_without_changing_watch_order() {
        let (h, mut p) = plugin();
        for s in ["0.300750", "1.600519"] {
            p.state.watch.push(WatchItem {
                symbol: s.into(),
                ..Default::default()
            });
        }
        p.state.order_mode = model::OrderMode::Custom;
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"sort","column":2,"descending":true}"#,
        );
        let got: Vec<&str> = p.state.watch.iter().map(|w| w.symbol.as_str()).collect();
        assert_eq!(got, ["0.300750", "1.600519"]);
        assert_eq!(p.state.order_mode, model::OrderMode::Column);
        assert_eq!(h.storage()["order-mode.v1"], "\"column\"");
    }

    #[test]
    fn remove_message_confirms_then_deletes() {
        let (h, mut p) = plugin();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        h.answer_next_prompt(Some(&["yes"]));
        message(&mut p, &h, r#"{"v":1,"type":"remove","symbol":"1.600519"}"#);
        assert!(p.state.watch.is_empty());
        assert!(!h.storage()["watch.v1"].contains("1.600519"));
    }

    #[test]
    fn open_message_only_opens_watchlist_symbols() {
        let (h, mut p) = plugin();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        message(&mut p, &h, r#"{"v":1,"type":"open","symbol":"9.999999"}"#);
        assert!(
            h.opened_urls().is_empty(),
            "unknown symbols must not open a URL"
        );
        message(&mut p, &h, r#"{"v":1,"type":"open","symbol":"1.600519"}"#);
        assert_eq!(
            h.opened_urls(),
            vec!["https://quote.eastmoney.com/sh600519.html".to_string()]
        );
        assert_eq!(
            quote_url("0.430047"),
            "https://quote.eastmoney.com/bj430047.html"
        );
        assert_eq!(
            quote_url("0.830799"),
            "https://quote.eastmoney.com/bj830799.html"
        );
        assert_eq!(
            quote_url("0.000001"),
            "https://quote.eastmoney.com/sz000001.html"
        );
        assert_eq!(
            quote_url("hk.00700"),
            "https://quote.eastmoney.com/hk/00700.html"
        );
        assert_eq!(
            quote_url("us.AAPL"),
            "https://quote.eastmoney.com/us/AAPL.html"
        );
        assert_eq!(
            quote_url("us.BRK.B"),
            "https://quote.eastmoney.com/us/BRK.B.html"
        );
    }

    #[test]
    fn open_permissions_command_and_message_reach_the_host() {
        let (h, mut p) = plugin();
        p.run_command("open-permissions", &h.invocation(), None)
            .unwrap();
        assert_eq!(h.opened_permissions(), 1);
        message(&mut p, &h, r#"{"v":1,"type":"open-permissions"}"#);
        assert_eq!(h.opened_permissions(), 2);

        p.run_command("open-settings", &h.invocation(), None)
            .unwrap();
        assert_eq!(h.opened_settings(), vec![Some("general".to_string())]);

        p.open_host_page(
            VIEW_WATCHLIST,
            Err(Error::Invalid("outside a command".into())),
        );
        let last = h.view_messages().last().cloned().unwrap_or_default();
        assert!(last.1.contains("\"type\":\"notice\""), "notice: {}", last.1);
        assert!(last.1.contains("outside a command"), "notice: {}", last.1);
    }

    #[test]
    fn invalid_or_unsupported_envelopes_are_ignored() {
        let (h, mut p) = plugin();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        let before = last_snapshot(&h);
        for bad in [
            r#"{"type":"sort","column":3,"descending":true}"#,
            r#"{"v":2,"type":"sort","column":3,"descending":true}"#,
            r#"{"v":1,"type":"sort","column":3,"descending":true"#,
            r#"not json"#,
        ] {
            message(&mut p, &h, bad);
        }
        let mut big = format!(
            r#"{{"v":1,"type":"sort","column":3,"descending":true,"pad":"{}"}}"#,
            "x".repeat(MAX_INBOUND_BYTES)
        );
        message(&mut p, &h, &big);
        big.clear();
        assert_eq!(
            p.state.sort,
            TableSort {
                column: 0,
                descending: false
            }
        );
        assert_eq!(last_snapshot(&h), before);
    }

    #[test]
    fn settings_changed_reformats_immediately_without_fetching() {
        let (h, mut p) = plugin();
        h.set_setting("precision", "3");
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        p.state.snapshot = Some(model::Snapshot {
            fetched_at: 1,
            source: "test".into(),
            quotes: vec![model::Quote {
                symbol: "1.600519".into(),
                name: "贵州茅台".into(),
                price: Some(1520.0),
                change_pct: Some(1.33),
                ..Default::default()
            }],
        });
        let ev = Event::Other {
            kind: "settings-changed".into(),
            data: r#"["precision"]"#.into(),
        };
        p.handle_events(&[ev], &h.invocation());
        assert!(h.requests().is_empty());
        let snap = last_snapshot(&h);
        assert!(snap.contains("1520.000"), "snap: {snap}");
    }

    #[test]
    fn add_message_opens_the_dialog() {
        let (h, mut p) = plugin();
        message(&mut p, &h, r#"{"v":1,"type":"add"}"#);
        assert!(p.dialog_open);
        p.run_command("add", &h.invocation(), None).unwrap();
        assert_eq!(
            p.dialog_generation, 1,
            "revealing an open dialog keeps its state"
        );
    }

    fn open_dialog(h: &MockHost, p: &mut StockPlugin) {
        message(p, h, r#"{"v":1,"type":"add"}"#);
        assert!(p.dialog_open);
    }

    #[test]
    fn dialog_search_normalizes_full_code_without_network() {
        let (h, mut p) = plugin();
        open_dialog(&h, &mut p);
        dialog_message(
            &mut p,
            &h,
            r#"{"v":1,"type":"search","query":"600519","reqId":1}"#,
        );
        let r = last_search_result(&h);
        assert_eq!(r["reqId"], 1);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["items"][0]["symbol"], "1.600519");
        assert_eq!(r["items"][0]["direct"], true);
        assert!(h.requests().is_empty());
    }

    #[test]
    fn dialog_search_queries_the_endpoint_with_a_request_id() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: r#"{"data":{"stock":[["sh","600519","贵州茅台","","GP-A"]]}}"#
                    .as_bytes()
                    .to_vec(),
            })
        });
        open_dialog(&h, &mut p);
        dialog_message(
            &mut p,
            &h,
            r#"{"v":1,"type":"search","query":"茅台","reqId":7}"#,
        );
        let r = last_search_result(&h);
        assert_eq!(r["reqId"], 7);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["items"][0]["symbol"], "1.600519");
        assert_eq!(r["items"][0]["name"], "贵州茅台");
        assert_eq!(h.requests().len(), 1);
    }

    #[test]
    fn dialog_search_reports_denied_with_grant() {
        let h = MockHost::install().with_capabilities(&["storage"]);
        let mut p = StockPlugin::default();
        p.activate(&h.context("absolutelyzero.stock-ticker"))
            .unwrap();
        open_dialog(&h, &mut p);
        dialog_message(
            &mut p,
            &h,
            r#"{"v":1,"type":"search","query":"茅台","reqId":3}"#,
        );
        let r = last_search_result(&h);
        assert_eq!(r["status"], "denied");
        assert_eq!(r["grant"], "net:proxy.finance.qq.com");
        assert_eq!(r["items"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn dialog_search_ignores_empty_query_and_old_generations() {
        let (h, mut p) = plugin();
        open_dialog(&h, &mut p);
        dialog_message(
            &mut p,
            &h,
            r#"{"v":1,"type":"search","query":"  ","reqId":1}"#,
        );
        let r = last_search_result(&h);
        assert_eq!(r["status"], "empty");
        assert!(h.requests().is_empty());

        let generation = p.dialog_generation;
        p.latest_search_req = 5;
        assert!(!p.search_result_is_current(generation, 4));
        assert!(p.search_result_is_current(generation, 5));
    }

    #[test]
    fn dialog_add_persists_refreshes_and_closes_on_success() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: good(),
            })
        });
        open_dialog(&h, &mut p);
        dialog_message(&mut p, &h, r#"{"v":1,"type":"add","symbol":"600519"}"#);
        assert!(p.state.watch.iter().any(|w| w.symbol == "1.600519"));
        assert_eq!(last_add_result(&h)["status"], "ok");
        assert!(last_snapshot(&h).contains("贵州茅台"));
        assert_eq!(h.requests().len(), 1);
    }

    #[test]
    fn dialog_add_rejects_duplicate_and_full_list() {
        let (h, mut p) = plugin();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        open_dialog(&h, &mut p);
        dialog_message(&mut p, &h, r#"{"v":1,"type":"add","symbol":"600519"}"#);
        assert_eq!(last_add_result(&h)["status"], "error");
        assert_eq!(p.state.watch.len(), 1);

        p.state.watch = (0..model::MAX_WATCH)
            .map(|i| WatchItem {
                symbol: format!("1.{:06}", 600000 + i),
                ..Default::default()
            })
            .collect();
        dialog_message(&mut p, &h, r#"{"v":1,"type":"add","symbol":"000001"}"#);
        assert_eq!(last_add_result(&h)["status"], "error");
        assert!(
            last_add_result(&h)["message"]
                .as_str()
                .unwrap()
                .contains("200")
        );
        assert_eq!(p.state.watch.len(), model::MAX_WATCH);
    }

    #[test]
    fn closing_the_dialog_invalidates_late_work() {
        let (h, mut p) = plugin();
        open_dialog(&h, &mut p);
        let generation = p.dialog_generation;
        p.handle(
            DIALOG_ADD,
            ViewEvent::Other {
                kind: "closed".into(),
                data: "{}".into(),
            },
            &h.invocation(),
        )
        .unwrap();
        assert!(!p.dialog_open);
        assert!(!p.search_result_is_current(generation, 1));
        let before = h.view_messages().len();
        dialog_message(
            &mut p,
            &h,
            r#"{"v":1,"type":"search","query":"600519","reqId":1}"#,
        );
        dialog_message(&mut p, &h, r#"{"v":1,"type":"add","symbol":"600519"}"#);
        assert_eq!(
            h.view_messages().len(),
            before,
            "closed dialog gets no late results"
        );
        assert!(p.state.watch.is_empty());
    }

    fn minute_body() -> Vec<u8> {
        r#"{"data":{"sh600519":{"date":"20261120","data":["0930 1438.55 1 1"],
            "qt":{"sh600519":["1","贵州茅台","600519","1438.55","1435.26"]}}}}"#
            .as_bytes()
            .to_vec()
    }

    fn last_minute(h: &MockHost) -> serde_json::Value {
        h.view_messages()
            .iter()
            .rev()
            .filter_map(|(_, text)| serde_json::from_str::<serde_json::Value>(text).ok())
            .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("minute"))
            .unwrap_or_default()
    }

    #[test]
    fn minute_message_echoes_req_id_and_caches_the_series() {
        let (h, mut p) = plugin();
        h.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: minute_body(),
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"minute","symbol":"1.600519","reqId":7,"force":true}"#,
        );

        let response = last_minute(&h);
        assert_eq!(response["v"], 1);
        assert_eq!(response["reqId"], 7);
        assert_eq!(response["symbol"], "1.600519");
        assert_eq!(response["status"], "ok");
        assert_eq!(response["prevClose"], 1435.26);
        assert_eq!(response["points"].as_array().unwrap().len(), 1);
        assert!(p.state.minute_cache.contains_key("1.600519"));
        assert!(h.requests()[0].url.contains("web.ifzq.gtimg.cn"));
    }

    #[test]
    fn minute_message_rejects_unknown_symbol_without_fetching() {
        let (h, mut p) = plugin();
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"minute","symbol":"9.999999","reqId":3}"#,
        );
        assert_eq!(last_minute(&h)["status"], "invalid_symbol");
        assert_eq!(last_minute(&h)["reqId"], 3);
        assert!(h.requests().is_empty());
    }

    #[test]
    fn minute_message_reports_denied_with_an_actionable_grant() {
        let h = MockHost::install().with_capabilities(&["storage"]);
        let mut p = StockPlugin::default();
        p.activate(&h.context("absolutelyzero.stock-ticker"))
            .unwrap();
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"minute","symbol":"1.600519","reqId":9}"#,
        );
        let response = last_minute(&h);
        assert_eq!(response["status"], "denied");
        assert_eq!(response["grant"], "net:web.ifzq.gtimg.cn");
        assert!(response["error"].as_str().unwrap().contains("授权"));
    }

    #[test]
    fn minute_does_not_disturb_snapshot_or_status_bar() {
        let (h, mut p) = plugin();
        h.on_fetch(|req| {
            let body = if req.url.contains("web.ifzq.gtimg.cn") {
                minute_body()
            } else {
                good()
            };
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body,
            })
        });
        p.state.watch.push(WatchItem {
            symbol: "1.600519".into(),
            ..Default::default()
        });
        message(&mut p, &h, r#"{"v":1,"type":"refresh"}"#);
        let before: Vec<String> = h
            .view_messages()
            .iter()
            .filter(|(_, m)| m.contains("\"type\":\"snapshot\""))
            .map(|(_, m)| m.clone())
            .collect();
        let status_before = h.status_items().get("index").unwrap().text.clone();

        message(
            &mut p,
            &h,
            r#"{"v":1,"type":"minute","symbol":"1.600519","reqId":11}"#,
        );
        let after: Vec<String> = h
            .view_messages()
            .iter()
            .filter(|(_, m)| m.contains("\"type\":\"snapshot\""))
            .map(|(_, m)| m.clone())
            .collect();
        assert_eq!(before, after);
        assert_eq!(h.status_items().get("index").unwrap().text, status_before);
        assert_eq!(last_minute(&h)["reqId"], 11);
    }
}
