# Stock Ticker · 多市场行情侧边栏

在 OpenIDEA 右侧边栏盯盘：沪深京 A 股、港股与美股的自选股报价一眼看完，鼠标移到任意一行就能看到它当天的分时图。

- **四列自选行情** — `代码 | 名称 | 现价 | 涨跌%`。默认用 `▲▼` 表达方向（可在设置里改为 `±`），不靠颜色区分，色弱也能读；港股/美股代码列显示 `HK.00700`、`US.AAPL`，行悬停与状态栏显示市场与币种（HKD/USD）。
- **悬停看分时** — 鼠标移入（或键盘聚焦）某一行，右侧即显示该股当日走势：昨收虚线、最新价标记与数值摘要；X 轴按市场交易时段渲染（A 股 09:30–15:00、港股 09:30–12:00/13:00–16:00、美股 09:30–16:00 美东时间），移出列表即收起，切股不会残留上一只的图。
- **加股票不用记代码** — 工具栏「添加」或命令面板打开同一个 `add-stock` 对话框；输入 `600519`、`贵州茅台`、`gzmt`、`00700`/`腾讯`、`AAPL`/`苹果` 都会即时出候选（250 ms 防抖），方向键或鼠标选择后按 Enter 添加。支持沪深京 A 股、港股与美股；跨市场同名代码以市场前缀区分。
- **拖拽排序** — 顺手拖成你的习惯顺序，刷新、重载、重启 IDE 都记得；点表头排序只是临时视图，不会改写你存下的顺序。
- **面板内自动刷新（插件侧调度）** — 默认 10 秒（可设 3–300 秒），由插件用宿主一次性定时器安排；面板隐藏即暂停，连续失败按 2 倍退避、上限 60 秒，权限被拒则停止自动刷新并给出「打开权限设置」入口。工具栏、`Ctrl+Alt+S` 与状态栏仍可手动刷新。
- **能力申请克制** — 只要自选存储（required）与 4 个低/中风险可选能力：`events` 和 3 个腾讯行情域名。每个能力在安装页都有申请理由；任何网络授权被拒都只是降级提示，面板不会坏掉。

> 数据来自腾讯财经公开接口（行情 / 检索 / 分时）。分时为非官方公开接口，不保证
> 长期可用；请求失败只提示错误并保留已有行情，不会清空你的列表。

## 技术说明

- 视图是一个 WebView 页面（`web/index.html`，`[[contributes.views]] web = …`），页面只负责渲染和上报可见性，不再运行刷新计时器。
- 刷新节奏由插件侧 `RefreshSchedule` 与 API 1.21 的 `host::schedule("refresh", ms)` / `Event::Timer` 驱动；页面发送的 `visibility` 消息决定排期或取消。
- 页面与插件通过 `openidea.postMessage` / `host::post_view_message` 通信，所有消息是带版本号的 JSON：`{"v":1,"type":"…", …}`。缺版本、错版本、畸形或超过 64 KiB 的入站消息直接忽略。
- 添加股票由 `[[contributes.dialogs]]` 的 `add-stock`（`web/add.html`）承载，使用 `search` / `searchResult` 与 `add` / `addResult` 消息；完整代码在插件本地规范化，不发起检索请求。
- 插件运行在 wasm32-wasip2，SDK 按路径 vendor 在 `../vendor/openidea-plugin`（tag `v0.1.58`，插件 API `1.21.0`），构建不依赖 IDE 仓库。

## Features

- **4 columns only**: `代码 | 名称 | 现价 | 涨跌%`. Direction defaults to `▲▼` (`+−` is an option in Settings); the right-hand intraday chart uses the red-up/green-down convention together with a `▲▼` text summary, and its X axis covers the selected market's full session (A-share 09:30–15:00, HK 09:30–12:00/13:00–16:00, US 09:30–16:00 ET). HK/US rows show `HK.`/`US.` code prefixes and market/currency on hover.
- **Plugin-owned refresh**: a single host timer (`host::schedule`) is armed after each fetch. Hidden panels cancel it; transient failures back off 2× per attempt capped at 60 s; a denied capability pauses automatic refresh until a manual attempt succeeds.
- **Hover-linked intraday chart**: hovering (or keyboard-focusing) a row shows that stock's current-day minute chart in the right pane; switching rows cancels stale responses, and moving the mouse out of the list (or tabbing away) clears the pane back to its placeholder. Denied states show an actionable permission button.
- **Type-ahead add dialog**: `[[contributes.dialogs]]` `add-stock` with a 250 ms debounce, request ids that discard stale results, keyboard/mouse selection, duplicate and 200-item limit messages. Closing the dialog invalidates in-flight results.
- **Drag to reorder**: drag any row to a new position to define your own watchlist order. The dragged order is persisted (`watch.v1`) and survives refresh, reload and IDE restarts. Clicking a header switches to a transient column sort that never rewrites the stored order.
- **Tencent `qt.gtimg.cn` batched quotes**: one `q=sh600519,hk00700,usAAPL,…` request for the whole watchlist across all three markets, `~`-separated GBK text; `begin_task` + 4 s timeout; graceful degradation when `net:*` is revoked. US exchange suffixes are stripped to base tickers so search, direct input and quotes agree.
- **Watchlist, last snapshot, sort order and alert de-duplication survive idle reclaim and IDE restarts** via `host::storage`.
- **Settings apply live**: precision 0–6 (default 2), stale threshold 30–3600 s (default 180), change style `arrow` (default) or `sign`. The plugin subscribes to `settings-changed` when `events` is granted; without it, settings apply on the next refresh/command.
- **Permission recovery**: `[capabilities.reasons]` (localized via `locales/zh-CN.json` and `locales/en.json`) explains each capability; errors offer「打开权限设置」which calls `host::open_permissions()` through the declared `open-permissions` / `open-settings` commands.

## Layout

```
stock-ticker/
├─ plugin.toml             # contributions, dialog, capabilities + reasons
├─ Cargo.toml              # standalone crate, cdylib for wasm32-wasip2
├─ settings/general.json   # settings schema (defaults + bounds + enumOptions)
├─ locales/                # capability reason translations
├─ web/index.html          # panel: table, toolbar, intraday chart, visibility
├─ web/add.html            # type-ahead add dialog
├─ src/
│  ├─ lib.rs               # Plugin + Views, protocol v1, timers, dialog, commands
│  ├─ market.rs            # market model: symbols, timezone, sessions, currency, errors
│  ├─ schedule.rs          # pure refresh/backoff state machine
│  ├─ model.rs             # domain model, normalize, ordered_rows
│  ├─ minute.rs            # intraday JSON parsing, fetch, error classification
│  ├─ quote.rs             # Tencent GBK quote parsing (per-market field map)
│  ├─ search.rs            # fuzzy lookup in a cancellable task; SearchError
│  ├─ state.rs             # storage + live settings
│  └─ sync.rs              # fetch, SyncOutcome, alerts
└─ ../vendor/openidea-plugin/   # SDK vendored from tag v0.1.58 (API 1.21.0)
```

The SDK is vendored by path so the build does not depend on a git checkout of the whole IDE repository.

## Commands

```sh
# CLI must be 0.1.58 (plugin API 1.21): `openidea-plugin --version`
cargo test                       # 106 native tests against the SDK mock host
openidea-plugin build            # -> dist/plugin.wasm, then check
openidea-plugin check            # validate manifest + component (API 1.21)
openidea-plugin link .           # load this folder in the IDE
openidea-plugin links            # list linked folders
openidea-plugin unlink .         # remove the link (rollback)
```

`openidea-plugin 0.1.58` can be installed from the release binary on Linux or built from the tag:

```sh
cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.58 \
  ide-host --bin openidea-plugin
```

## Capabilities and why

The plugin requests only what its features need. `storage` is required; everything else is optional so revoking a grant degrades instead of breaking the view. `[capabilities.reasons]` carries one sentence per capability (localized by `locales/`).

| Capability | Risk | Why this plugin needs it | If revoked |
| --- | --- | --- | --- |
| `storage` (required) | low | Persist the watchlist, last quote snapshot, sort order, refresh interval and alert de-duplication across IDE restarts and the 5-minute idle reclaim | plugin cannot load |
| `events` (optional, new in 0.5.0) | low | Receive `settings-changed` so precision/style edits reformat the visible panel immediately | panel still works; settings apply on next refresh/command |
| `net:qt.gtimg.cn` (optional) | medium | Batched A-share / HK / US quotes: one HTTPS request per refresh for the whole watchlist | no quotes; cached snapshot + error + permission button |
| `net:proxy.finance.qq.com` (optional) | medium | Type-ahead lookup by Chinese name, pinyin initials or partial code across all three markets | full symbol still adds locally; search shows a permission prompt |
| `net:web.ifzq.gtimg.cn` (optional) | medium | Current-day minute series for the hover-linked intraday chart, per market session | quotes and list interactions keep working; chart shows a permission prompt |

No `process:*`, `fs.*`, `secrets`, `project.write`, `ide.commands` or clipboard access is used. All network requests are read-only HTTPS with a 4 s timeout.

## Building from source

`dist/plugin.wasm` is **not** checked in; it is built from the Rust sources in `src/` and the vendored SDK in `../vendor/openidea-plugin`:

```sh
cargo test
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
# or, with CLI 0.1.58 (which also runs check):
openidea-plugin build
```

The published `.oiplugin` is produced from exactly these sources with `openidea-plugin pack`; it contains no obfuscated or minified code.

## Network endpoints

| Purpose | Host | Capability |
|---|---|---|
| Batched quotes | `qt.gtimg.cn` | `net:qt.gtimg.cn` |
| Fuzzy symbol search | `proxy.finance.qq.com` | `net:proxy.finance.qq.com` |
| Intraday minute chart | `web.ifzq.gtimg.cn` | `net:web.ifzq.gtimg.cn` |

All three are **optional** capabilities. Quote requests are `~`-separated GBK text decoded to UTF-8 on the plugin side; search and minute endpoints are UTF-8 JSON. The minute endpoint is an unofficial public interface with no availability guarantee; failures never overwrite the quote list.

## Settings

`settings/general.json` exposes three keys; values are read through `host::setting*` (project override wins over global, then schema default):

| Key | Type | Default | Range / options |
| --- | --- | --- | --- |
| `precision` | integer | 2 | 0–6 |
| `staleAfterSecs` | integer | 180 | 30–3600 |
| `changeStyle` | string | `arrow` | `arrow` (▲▼) / `sign` (±) |

Out-of-range stored values fall back to defaults in the host; the plugin clamps defensively as well. `settings-changed` triggers an immediate reformat and snapshot push without a network request. The `测试连接` action applies pending settings first and then runs `test-connection`.

## Plugin icon

`icon.svg` (light theme) and `icon_dark.svg` (dark theme) are declared in `plugin.toml`. Both are plain-geometry SVGs under the IDE's 16 KiB cap, with no scripts, external references, `url()`, gradients or `foreignObject`. `icon` requires plugin API ≥ 1.2; this plugin declares `^1.21`.

The **side rail** uses a separate icon: `[[contributes.views]].icon`, here `view.svg` — the same motif redrawn for a 24 px box. The view icon takes no `icon-dark` (the IDE rejects that key), so it carries its own tile readable on both light and dark rails.

## Development status

**0.6.0 targets OpenIDEA 0.1.58+ (plugin API 1.21) and adds Hong Kong and US stocks.** `cargo test` passes (106 tests) and the `wasm32-wasip2` release build succeeds. The manifest and component were checked with the v0.1.58 `ide-extension` / `ide-plugin` libraries (API `1.21` recognized, `check_component` ok); the `openidea-plugin 0.1.58` CLI `check` is run in CI/release (its Linux binary is attached to the upstream release). Older IDEs keep the 0.4.5 package line (`engines.openidea = "^1.3"`). Rolling back to an older version leaves HK/US watch entries intact but invisible until 0.6.0 is restored. See [`../DESIGN.md`](../DESIGN.md) for the current design, scheduler state machine and historical appendix.
