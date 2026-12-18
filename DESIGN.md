# OpenIDEA 股票行情插件 — 设计方案（v0.6.0 · 多市场 WebView + 宿主定时器 + 添加对话框）

> 状态：**0.6.0 / 插件 API 1.21（OpenIDEA 0.1.58+）**。新增沪深京 A 股、港股与美股支持，共用统一市场模型。106 个原生单测通过；`wasm32-wasip2` release 构建通过；使用 v0.1.58 的 `ide-extension` / `ide-plugin` 校验 manifest 与组件 API 1.21 通过；`openidea-plugin 0.1.58` CLI 的 `build` / `check` 由 CI 与 Linux 发布环境执行（本机 Windows 环境未能编译出 CLI）。旧版本 0.4.5（API 1.3）保留给旧 IDE。本文只描述当前实现；被淘汰的方案统一放在文末「历史附录」。

## 1. 目标与固定决策

| 编号 | 决策 | 说明 |
| -- | -- | -- |
| ① | 目标 API 1.21，SDK tag `v0.1.58` | 组件导入 `openidea:plugin@1.21.0`；`engines.openidea = "^1.21"`；最低 IDE 0.1.58 |
| ② | 数据源只走腾讯公开接口 | 行情 `qt.gtimg.cn`、检索 `proxy.finance.qq.com`、分时 `web.ifzq.gtimg.cn`；全部 HTTPS、可选授权 |
| ③ | A 股 + 港股 + 美股，四列纯文本 | `代码 | 名称 | 现价 | 涨跌%`；A 股沿用 `1./0.` secid，港股 `hk.00700`、美股 `us.AAPL`；代码列带市场前缀，市场/币种在悬停与状态栏体现；涨跌方向默认 `▲▼`（设置可改为 `±`），列表不使用红绿；分时图红涨绿跌并同时给文本摘要 |
| ④ | 自选上限 200 条 | 收录沪深京 A 股、港股与美股；判重按完整 symbol（含市场前缀），跨市场同名代码可共存；存储与界面都按 200 截断/拒绝 |
| ⑤ | 刷新间隔 3–300 秒，默认 10 秒 | 持久化键 `web.intervalSec`；插件侧宿主定时器调度，页面不计时 |
| ⑥ | 失败 2 倍退避、上限 60 秒；权限拒绝停止自动重试 | 手动刷新不受退避/拒绝状态限制；授权后手动重试成功即恢复 |
| ⑦ | 添加自选统一走 `add-stock` Web 对话框 | 250 ms 防抖 + `reqId`；工具按钮与 `add` 命令打开同一对话框 |
| ⑧ | 消息协议 `v: 1` | 页面与插件、watchlist 与对话框全部使用带版本的 JSON 信封，入站严格校验 |

## 2. 架构与数据流

```
┌──────────────────────── OpenIDEA 宿主 (API 1.21) ────────────────────────┐
│  host::storage   host::schedule/cancel_schedule   events(settings-changed) │
│  host::fetch     open_permissions/open_settings   views::reveal/post_message│
│        ▲                    ▲                            ▲                 │
│        │                    │ Event::Timer("refresh")    │ ViewEvent::Message
│  ┌─────┴────────────────────┴────────────────────────────┴──────────────┐ │
│  │ StockPlugin (src/lib.rs)                                               │ │
│  │  State(watch/snapshot/sort/mode/config)  RefreshSchedule  dialog state │ │
│  │  sync.rs → SyncOutcome      search.rs → SearchError     minute.rs      │ │
│  └─────┬──────────────────────────────────────┬──────────────────────────┘ │
│        │ host::post_view_message              │ host::post_view_message     │
│  ┌─────▼──────────────────┐            ┌──────▼──────────────────────┐      │
│  │ web/index.html (视图)   │            │ web/add.html (模态对话框)    │      │
│  │ 渲染 / 可见性上报 / 手动 │            │ 输入即搜 / 选择添加 / 关闭    │      │
│  └────────────────────────┘            └─────────────────────────────┘      │
└────────────────────────────────────────────────────────────────────────────┘
```

页面运行在宿主 `openidea-plugin` 协议的 sandbox iframe（opaque origin，无网络、无 storage、仅能读 `web/` 目录）；所有行情、分时、检索请求都由插件经宿主 `net:<host>` 能力发起。

### 模块职责

| 模块 | 职责 |
| --- | --- |
| `src/lib.rs` | `Plugin` / `Views` 实现、消息协议与校验、定时器接入、对话框状态、命令、快照/分时序列化、单元测试 |
| `src/schedule.rs` | 纯刷新状态机：可见性、间隔、失败次数、拒绝态、下一延迟计算、间隔 clamp |
| `src/sync.rs` | 批量行情抓取；`SyncOutcome`（Updated / TransientFailure / Denied / Cancelled / Empty）；预警去重 |
| `src/market.rs` | 统一市场模型：三市场 symbol 规范化、时区/夏令时与交易时段、币种/精度/涨跌停元数据、错误分类 |
| `src/search.rs` | 腾讯检索解析（A 股 `GP-A` + 港股/美股 `GP`、最多 50 条）；在 `begin_task("搜索股票", true)` 中执行；`SearchError` 分类 |
| `src/minute.rs` | 当日分时解析、60 秒缓存、5 秒 force 最小间隔、按市场交易日失效、错误分类 |
| `src/state.rs` | 持久化键、`DisplayConfig` 设置读取与防御性 clamp、按市场时区的状态栏文本 |
| `src/model.rs` | 自选/快照/分时模型、代码规范化委托、展示短码、排序与格式化；腾讯代码按市场映射 |
| `web/index.html` | 表格、图表、页脚、权限按钮、`visibility` 上报；无计时器 |
| `web/add.html` | 添加对话框；防抖、结果渲染、键盘选择、关闭 |
| `plugin.toml` / `settings/general.json` / `locales/` | 贡献点、能力与理由、设置 schema、理由译文 |

## 3. manifest 与贡献点

- 标识：`absolutelyzero.stock-ticker`，版本 `0.6.0`，`engines.openidea = "^1.21"`，`wasm = "dist/plugin.wasm"`，`activation = ["on-view:watchlist"]`。
- 能力：`required = ["storage"]`；`optional = ["events", "net:qt.gtimg.cn", "net:proxy.finance.qq.com", "net:web.ifzq.gtimg.cn"]`。`[capabilities.reasons]` 为每项提供 1–500 字符英文理由，`locales/zh-CN.json` 与 `locales/en.json` 提供译文。
- 命令：`refresh`、`add`、`open`、`remove`、`reveal`、`test-connection`、`open-permissions`、`open-settings`。
- 视图：`watchlist`（right / group `stock` / `icon = view.svg` / `web = web/index.html`）。
- 对话框：`add-stock`（标题「添加自选股」、`web = web/add.html`、460×520、非 popup）。不使用 `popup`，避免误点外部丢失输入；输入框使用 `autofocus`。
- 状态栏 `index`（点击 `refresh`）；快捷键 `Ctrl+Alt+S` → `refresh`；设置页 `general` + 动作 `测试连接`。
- 图标：`icon.svg` / `icon_dark.svg`（≤16 KiB、无脚本/外链/渐变）；侧栏 `view.svg` 自带底色。

## 4. 刷新调度与失败处理

### 4.1 状态

`RefreshSchedule { visible, has_watch, interval_secs, failures, denied, timer_armed }`。宿主定时器 id 固定为 `"refresh"`，同一时刻最多一个待触发项。

### 4.2 状态转换

| 触发 | 行为 |
| --- | --- |
| `activate` | `State::load`，`RefreshSchedule::new(interval_sec)` 继承 `meta.failures`，`visible=false`；订阅 `EventKind::SettingsChanged`（无 `events` 时记 warning 继续）；发布快照；不排期 |
| 页面 `hello` | 同步 `has_watch` 并推送快照；**不抓取**（首轮由 `visibility` 触发） |
| `visibility(true)` 首次/隐藏后恢复 | `visible=true`；若 `auto_allowed` 则立即自动抓取一次，按结果退避/暂停/排期；若已 `denied` 则只重发暂停状态，不抓取 |
| `visibility(false)` / `pagehide` | `visible=false`，`cancel_schedule("refresh")`，`timer_armed=false`；后续到达的抓取结果不再排期 |
| `Event::Timer("refresh")` | `timer_fired`；若仍允许自动刷新则抓取并排下一次；否则 `reschedule` 确保取消 |
| 页面 `refresh` / 命令 / 快捷键 | 手动刷新：忽略退避与 `denied`，立即 `sync`；成功后清 `denied/failures` 并按配置间隔排期 |
| `prefs.intervalSec` | clamp 3–300、写 storage、更新状态机；若可见且未暂停，取消并按新延迟重排 |
| `settings-changed` | 只重读设置并重发快照；不抓取、不改排期 |
| 增删自选 | 更新 `has_watch`；空列表取消排期；添加对话框成功后立即手动抓取一次 |
| `deactivate` | `cancel_schedule("refresh")` 并重置对话框状态 |

### 4.3 延迟与退避

- 正常：`interval_secs * 1000`。
- 连续第 `n ≥ 1` 次临时失败：`min(interval_secs * 1000 * 2^n, 60_000)`。间隔 10 秒依次为 20 / 40 / 60 / 60 秒；间隔 5 秒为 10 / 20 / 40 / 60 秒。
- `denied.is_some()`、`!visible` 或自选为空：不排期，调用 `cancel_schedule`。
- `SyncOutcome::Cancelled` 不改失败次数或拒绝态，正常重排。
- 原 55 秒 `THROTTLE_SECS` 已移除：`hello` 不再抓取，自动与手动刷新都由状态机统一收敛。

### 4.4 快照中的调度状态

`snapshot` 携带 `config.intervalSec`、`denied`（被拒能力或 null）、`error`。页面据此显示「自动刷新已暂停」与「打开权限设置」按钮。

## 5. 消息协议 v1

信封：`{"v":1,"type":"…", …}`。`parse_message` 规则：文本长度 ≤ 64 KiB；必须是 JSON 对象；`v` 为整数 1；`type` 为字符串。缺版本、错版本、畸形或超大消息全部忽略且不改变状态。出站 `snapshot` / `minute` / `searchResult` / `addResult` / `notice` 同样带 `v:1`。

### 5.1 watchlist 视图消息

| 方向 | 消息 | 说明 / 校验 |
| --- | --- | --- |
| 页面→插件 | `hello` | 只回推当前快照 |
| 页面→插件 | `visibility` `{visible: bool}` | 驱动排期/取消；`visible` 非布尔则忽略 |
| 页面→插件 | `refresh` | 手动刷新 |
| 页面→插件 | `sort` `{column, descending}` | `column` clamp 到 0–3；非布尔 `descending` 视为 false；写入列排序模式 |
| 页面→插件 | `reorder` `{order:[symbol]}` | 仅取前 200 个字符串；忽略不存在/重复项，缺失项按原相对顺序补尾 |
| 页面→插件 | `open` `{symbol}` | 仅当 symbol 已在自选股中才调用 `host::open_url` |
| 页面→插件 | `remove` `{symbol}` | 仅处理自选股内 symbol；确认后删除、持久化、必要时取消排期 |
| 页面→插件 | `add` | 打开 `add-stock` 对话框；已打开时不重置其状态 |
| 页面→插件 | `prefs` `{intervalSec}` | clamp 3–300、持久化、重排定时器 |
| 页面→插件 | `open-permissions` / `open-settings` | 分别调用 `host::open_permissions()` / `host::open_settings(Some("general"))`；失败回推 `notice` |
| 页面→插件 | `minute` `{symbol, reqId, force}` | symbol 不在自选股时回推 `invalid_symbol`，不发请求 |
| 插件→页面 | `snapshot` | 含 `v/type/columns/rows/config/source/clock/ageSec/error/denied/status` |
| 插件→页面 | `minute` | 含 `v/type/reqId/symbol/status/date/prevClose/points/source/fetchedAt/error/grant` |
| 插件→页面 | `notice` | 权限/设置命令失败提示 |

`quote_url` 规则：`1.*` → `sh`；`0.4*` / `0.8*` → `bj`；其余 `0.*` → `sz`。浏览器打开 `quote.eastmoney.com/{prefix}{code}.html`，由系统浏览器打开，不需要 `net:` 能力。

### 5.2 对话框消息

| 方向 | 消息 | 说明 |
| --- | --- | --- |
| 页面→插件 | `hello` | 无操作（页面自行管理初始态） |
| 页面→插件 | `search` `{query, reqId}` | 输入防抖 250 ms 后发送；空 query 回 `empty` 且不发请求 |
| 插件→页面 | `searchResult` `{reqId, status, items, error?, grant?}` | `status`: `ok` / `empty` / `denied` / `error` / `cancelled`（cancelled 不发送）；item 为 `{symbol, name, direct}` |
| 页面→插件 | `add` `{symbol}` | 校验、判重、200 上限、持久化；成功回 `addResult(ok)` 后页面 `openidea.dialog.close()`，插件随后刷新行情 |
| 插件→页面 | `addResult` `{status, message?}` | `ok` 或 `error`，错误保持对话框打开 |
| 宿主→插件 | `closed`（`ViewEvent::closed()`） | 清 `dialog_open`、递增 `dialog_generation`、`latest_search_req=-1` |

### 5.3 对话框检索与 1.x 串行边界

- 完整六位代码先经 `model::normalize` 本地规范化：命中则直接返回单项 `direct:true`，不发起检索。
- 其余关键词调用 `search::search_symbols`：在 `begin_task("搜索股票", true)` 中执行、4 秒超时、取消状态映射为 `SearchError::Cancelled`、仅保留 `GP-A`、最多 50 条。
- 1.x 宿主调用同步且按实例串行，已发出的 `fetch` 不能被后来的消息抢占。因此“取消防卫”是协作式的：插件在结果返回后检查 `dialog_open && dialog_generation == generation && latest_search_req == req_id`，页面再用 `reqId` 过滤；关闭对话框后到达的结果不会添加股票或更新页面。每轮请求以 4 秒超时封顶。
- 页面在 `query` 变化时立即递增 `activeReq`，旧请求的迟到响应直接丢弃；清空输入也会作废旧请求。

## 6. 设置、权限与存储

### 6.1 设置 schema

| 键 | 类型 | 默认 | 约束 / 选项 |
| --- | --- | --- | --- |
| `precision` | integer | 2 | minimum 0 / maximum 6 / step 1 |
| `staleAfterSecs` | integer | 180 | minimum 30 / maximum 3600 / step 1 |
| `changeStyle` | string | `arrow` | `arrow`（▲▼）/ `sign`（±）；`presentation: segmented`；带 `enumOptions` 标签与说明 |

`colorScheme` 已删除。宿主按 schema 拒绝/回退越界存储值；`DisplayConfig::read` 仍做 clamp 防护。`activate` 订阅 `EventKind::SettingsChanged`，`handle_events` 收到 `Event::Other { kind: "settings-changed" }` 后 `refresh_config()` + `publish()`，不抓取。未授权 `events` 时保持旧行为：下一次命令/刷新读取设置。

### 6.2 权限恢复

- `[capabilities.reasons]` 为 `storage`、`events`、三个网络 host 各写一句理由；`locales/zh-CN.json` 将英文源文本译为中文，`locales/en.json` 提供英文对应与对话框/设置页标题译文。
- `open-permissions` → `host::open_permissions()`；`open-settings` → `host::open_settings(Some("general"))`。命令与视图事件都可触发；失败经 `notice` 回推，不崩溃。
- 拒绝后的自动重试停止（状态机 `denied`），页面页脚与分时错误区显示「打开权限设置」；手动刷新、重新悬停或重新搜索会再次尝试并再次显示拒绝原因，成功则清除 `denied` 并恢复间隔。

### 6.3 存储键

| 键 | 内容 |
| --- | --- |
| `watch.v1` | 自选股数组（symbol、alias、cost、qty、above、below） |
| `quotes.v1` | 最近一次成功快照 |
| `sort.v1` | 列排序 `{column, descending}` |
| `order-mode.v1` | `column` / `custom` |
| `meta.v1` | `last_fetch_at`、`failures`、`last_error` |
| `alert.<symbol>` | 预警去重日期（UTC 日序号） |
| `web.intervalSec` | 刷新间隔字符串（3–300） |

键结构在 0.4.5 → 0.5.0 间未变；更新失败回滚旧版本时可读取同一份数据。`minute_cache` 仅在实例内存中，不持久化。

## 7. 界面、分时与可访问性

- 列表：四列、表头排序（临时列视图，不改写自定义顺序）、选中行删除、双击打开行情页、指针拖拽重排（自定义顺序，持久化到 `watch.v1`）。拖拽中缓冲快照，结束后再应用。
- 分时：悬停/键盘聚焦触发；120 ms 防抖后发送 `minute`；`minuteSeq` 作为 `reqId`，迟到响应丢弃；移出列表或失焦清空并作废在途请求；加载/无数据/失败/权限态分别展示；权限态显示「打开权限设置」。
- 图表：内联 SVG，X 轴固定 09:30–11:30 / 13:00–15:00 共 240 分钟；昨收虚线、最新点与价格标签；红涨绿跌配合 `▲▼` 文本与 `aria-label`；`aria-live` 状态区播报状态。
- 主题：使用 `--openidea-*` CSS 变量并带回退；无外部字体、脚本、图片。

## 8. 构建、测试与发布

- 本地工具链：Rust 1.100.0（`rustup` 的 stable 缺少 `rustc` 时用 `RUSTUP_TOOLCHAIN=1.100.0-x86_64-pc-windows-msvc`）；`rustup target add wasm32-wasip2`。
- CLI 固定 `0.1.58`（API 1.21）；`openidea-plugin build` 生成 `dist/plugin.wasm` 并 `check`。
- 测试：`cargo test` 共 106 个原生测试，覆盖调度纯逻辑、`SyncOutcome`、消息信封与字段校验、设置事件、权限命令、对话框检索/添加/关闭、分时缓存、三市场代码规范化/冲突防护/时区夏令时/币种/错误分类/行情检索展示与分时等；`minute` 缓存测试使用当前北京日期而非固定样本日期。
- CI（`.github/workflows/release.yml`）：构建、签名与打包固定 CLI `v0.1.58`；额外一个 `continue-on-error` 任务用最新稳定 CLI 对签名包执行 `check`，提前发现上游收紧规则。
- 发布：版本 `0.6.0`；`change-notes` 写明新增港股（`hk.`）/美股（`us.`）与 A 股共存、按市场区分时区/币种/交易时段、A 股数据兼容，以及回滚期间多市场条目暂不可见。旧 IDE 继续从市场获取 0.4.5（`^1.3`）。

## 9. 已验证与待人工验证

已自动验证：106 个原生测试；`cargo build --release --target wasm32-wasip2` 通过；使用 v0.1.58 的 `Manifest::load` 与 `PluginEngine::check_component` 校验通过（manifest 理由、能力、对话框与组件 API 1.21 被识别）；`openspec validate --strict` 通过；腾讯检索/行情接口用 curl 真实验证港股 `hk`、美股 `us` 基础 ticker 与带分隔符时间戳的解析。待 Linux/CI 验证：`openidea-plugin 0.1.58 build/check`（本机 Windows 编译 `ide-host` 时 rustc 在代码生成阶段栈溢出，未能在本机构建该 CLI）。

需真实 IDE 人工验证（见 `openspec/changes/modernize-plugin-protocol/tasks.md` 8.2）：工具窗隐藏时 WebView 是否稳定派发 `visibilitychange`；隐藏后是否停止自动刷新、恢复可见是否重新排期；权限页跳转与授权后恢复；添加对话框焦点/键盘/关闭；设置改动即时刷新。若某宿主不派发 `visibilitychange`，按风险预案评估 `pagehide` + `blur` 或页面心跳降级，不改变协议。

## 10. 历史附录（已淘汰方案）

以下内容仅用于解释演化，不是当前方案：

- **原生 `sortable_table`（M0–M6，0.2.x–0.3.x）**：早期因 HTML 帧在部分 IDE 构建中不随 `refresh_view` 重绘、消息桥不通而退回原生表格与 `refresh_view`。0.4.0 起 WebView 消息桥稳定后重新采用 WebView，原生表格方案整体废弃；`Table` 无 per-cell 样式不再是约束。
- **`on-schedule:60` / 15 秒活动心跳**：旧版依赖 `on-schedule` 后台刷新与文件事件心跳；宿主只在插件 Inactive 时投递 `on-schedule`，面板可见时不生效。现由 API 1.21 的 `host::schedule` 宿主一次性定时器替代。
- **页面 `setInterval` 计时（0.4.0–0.4.5）**：曾在 `web/index.html` 内按 3–300 秒 `setInterval` 发 `refresh`。存在 WebView 后台降频、页面/插件双份节奏、权限拒绝仍每周期重试的问题；0.5.0 已移除。
- **东方财富接口与 `clipboard` 能力（≤0.2.0）**：`push2.eastmoney.com`、`push2delay.eastmoney.com`、`searchapi.eastmoney.com` 与未使用的 `clipboard` 能力已删除；现只用腾讯三个 HTTPS host。
- **`host::input → 搜索 → host::pick` 添加流程（0.4.x）**：无 type-ahead，需先提交关键词；0.5.0 由 `add-stock` 对话框替代，命令与工具栏共用。
- **`Body::Html` 彩色帧（早期实验）**：因刷新/消息桥问题被弃用；现使用 `[[contributes.views]] web` 独立页面。
- **WebSocket 实时行情（评估后未采用）**：API 1.6 的 `WebSocket` 绑定项目窗口，且腾讯无确认受支持的 WSS 行情端点；`events.schedule` 轮询已满足 10 秒级需求。
- **`net:ask`（API 1.5，未采用）**：固定 3 个精确 host 的声明比运行时询问更符合最小权限。
- **旧执行记录**：M0–M6 里程碑、旧 manifest 快照与像素级设计稿对照记录保存在 git 历史与本变更之前的归档提交中，不再在本文件重复。
