# Proposal

## Why

插件仍停留在 OpenIDEA API 1.3（SDK 与本地 CLI 均为 v0.1.39），而最新稳定宿主已是 v0.1.61 / API 1.24。现状不仅缺少权限恢复、设置即时生效、宿主定时器和类型化搜索对话框等能力，还存在可观察的契约漂移：权限被拒后页面定时器仍每 10 秒重试、设置 schema 默认值与运行时意图相反、搜索请求不在任务预算内、WebView 消息无版本与校验，以及 DESIGN 和部分主 spec 仍描述已废弃的原生表格与 60 秒/15 秒心跳方案。

本变更为下一版本建立清晰的 API 1.21（OpenIDEA 0.1.58）基线，把刷新调度、失败退避、权限恢复、设置和搜索体验收敛到协议推荐路径，同时让文档与规范重新成为可信依据。

## What Changes

- **BREAKING（兼容性）**：将 vendored SDK 升到 `v0.1.58`（`openidea:plugin@1.21.0`），`plugin.toml` 的 `engines.openidea` 改为 `^1.21`；低于 0.1.58 的 IDE 不再能安装该版本。CI 固定 CLI tag，并另设最新 CLI 的兼容校验。
- **刷新调度迁移到插件侧**：用 API 1.21 的 `host::schedule` / `cancel_schedule` 取代页面 `setInterval`。插件在每次刷新结束后安排下一次刷新，失败按退避延迟；`Error::Denied` 不自动重试，手动刷新可立即重试；面板隐藏或关闭时暂停或取消定时器。
- **权限可恢复**：为 4 个已声明能力补充 `[capabilities.reasons]` 与中英文 `locales/`；Denied 状态提供“打开权限设置”动作，经由声明命令调用 `host::open_permissions()` 或 `host::open_settings(Some("general"))`。
- **设置契约统一并即时生效**：删除无效的 `colorScheme`，把 `changeStyle` 默认值统一为箭头样式，为数值设置增加 `minimum` / `maximum` / `step` 与可读描述，使用 API 1.21 的 `presentation` 改善选项控件；订阅 `settings-changed`，设置变化后立即重新格式化并推送快照。
- **搜索纳入预算并支持输入即搜**：`search_symbols` 的网络请求包进可取消任务；新增 `[[contributes.dialogs]]` Web 对话框承载“添加自选股”，输入防抖后查询、按请求序号丢弃迟到响应、选择后添加并关闭，移除原先 `input → 搜索 → pick` 的多步弹窗路径。
- **WebView 消息协议加固**：所有页面与插件消息统一带上 `v: 1`，对 `sort`、`open`、`remove`、`reorder`、`minute`、`prefs` 等字段做范围与成员校验，并限制消息体积。
- **文档与规范收敛**：重写 DESIGN 的当前架构部分、把旧原生表格方案移入历史附录；更新 README 与主 spec 中过时的刷新节奏、指数/成交量、API 版本与工具链描述。

## Capabilities

### New Capabilities

- `platform/permission-recovery`: 能力申请理由、拒绝后的可操作恢复路径，以及打开权限设置或插件设置页的命令行为。
- `platform/settings`: 设置 schema 的默认值与边界、选项呈现、变更即时生效以及移除无效设置项。
- `ui/stock-add-dialog`: 面板与命令共用的添加自选股 Web 对话框，包括即时搜索、防抖、迟到响应丢弃、选择添加与关闭。

### Modified Capabilities

- `market-data/quotes`: 刷新节奏改由插件侧定时器驱动并支持失败退避；权限拒绝后不自动重试；移除指数与成交量的过时要求。
- `market-data/symbol-search`: 检索请求必须在可取消任务预算内执行，并为输入即搜提供防抖与结果顺序约束。
- `ui/webview-watchlist`: 页面不再承担刷新计时；页面只负责渲染与可见性上报；消息协议带版本；隐藏与关闭时停止调度。
- `ui/intraday-chart`: 分时权限未授予时提供直达权限设置的入口，且迟到响应与消息版本遵循统一协议。

## Impact

- 依赖与工具链：`vendor/openidea-plugin/`（v0.1.39 → v0.1.58）、`stock-ticker/Cargo.toml`、`stock-ticker/plugin.toml`、`.github/workflows/release.yml`。
- 插件代码：`src/lib.rs`（定时器、设置事件、权限命令、消息校验、对话框消息）、`src/sync.rs`（退避与 Denied 状态）、`src/search.rs`（任务预算）、`src/state.rs`（设置读取、调度状态）、`src/minute.rs`（Denied 分类复用）。
- 页面与配置：`web/index.html`（移除计时器、可见性上报、消息版本、权限按钮）、新增 `web/add.html`、`settings/general.json`、新增 `locales/zh-CN.json` 与 `locales/en.json`。
- 文档与规范：`DESIGN.md`、`stock-ticker/README.md`、`openspec/specs/` 下相关主 spec。
- 无新增网络主机、无新增高风险能力；`storage` 仍为唯一 required 能力，三个 `net:<host>` 仍为 optional；`events` 作为低风险能力新增，用于 `settings-changed` 与定时器事件处理。
