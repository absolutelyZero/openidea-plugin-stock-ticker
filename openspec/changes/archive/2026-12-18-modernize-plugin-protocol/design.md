# Design

## Context

见 `proposal.md - Why`。当前实现的关键约束如下：

- 插件是 `wasm32-wasip2` 组件，vendored SDK 为 v0.1.39 / `openidea:plugin@1.3.0`，本机 CLI 0.1.39，CI 使用最新 Release CLI。目标 SDK 为 v0.1.58 / `openidea:plugin@1.21.0`（`API_VERSION = "1.21"`）。
- API 1.21 SDK 已确认提供：`host::schedule(id, after_ms)`、`host::cancel_schedule(id)`、`Event::Timer(String)`、`EventKind::SettingsChanged`、`host::open_permissions()`、`host::open_settings(Option<&str>)`、`views::reveal()`、对话框 `ViewEvent::closed()`，以及设置 schema 的 `minimum` / `maximum` / `step` / `presentation` / `enumOptions`。
- 1.x 调用是同步且按实例串行排队：插件处理一个 view 消息时，新消息和 `closed` 事件只能排队等待。进行中的 `host::fetch` 无法被新查询抢占；因此检索的“取消”采用协作失效（`reqId` + 对话框打开代次），而不是真正中断网络请求。
- `host::schedule` 的约束（SDK 文档）：`after_ms` 为 250–86,400,000，`id` 1–128 字节且不含控制字符，每插件最多 16 个待触发项，同 id 再次调用即替换；触发后结束，窗口关闭、插件停止或 `cancel_schedule` 时结束；空闲回收保留定时器；本身不需要能力。`on-schedule` 仍只对 Inactive 插件投递，不能作为可见面板的刷新来源。
- 当前 WebView 页面负责 `setInterval`，插件用 `refresh` 消息触发 `sync(force=true)`；`THROTTLE_SECS = 55` 只约束 `force=false` 的 `hello`。`search_symbols` 未包 `begin_task`；`settings/general.json` 含无消费者的 `colorScheme`，`changeStyle` 默认 `"sign"`；`state.rs` 注释仍写“API 1.3 没有 settings-changed 事件”。

## Goals / Non-Goals

**Goals:**

- 在 API 1.21 基线上把刷新节奏、失败退避与权限拒绝处理统一为插件侧单一状态机，页面只渲染与上报可见性。
- 把权限恢复、设置即时生效与类型化搜索做成协议支持的正常路径，并保留所有降级行为。
- 让 `plugin.toml`、SDK、WIT、CLI 与文档声明的版本互相匹配，构建可复现。

**Non-Goals:**

- 不引入 WebSocket、`net:ask`、项目扩展点、`frames`、web tabs 或 `modeless` 对话框；这些不在本变更范围。
- 不重写行情/分时解析逻辑、不改存储键结构、不改四列布局与拖拽语义。
- 不做整站国际化；`locales/` 只覆盖 manifest 声明的能力理由与宿主展示的贡献标题，页面内现有中文文案沿用现有风格。
- 不把旧版 v0.4.5 从发布渠道移除；旧 IDE 继续使用仍声明 `^1.3` 的旧包。

## Decisions

### 1. 版本基线：v0.1.58 / API 1.21，单独发布 0.5.0

- `vendor/openidea-plugin/` 整体替换为 tag `v0.1.58` 的 SDK 与 `wit/` 副本；`Cargo.toml` 注释、`lib.rs` 顶部文档、`plugin.toml` 的 `engines.openidea = "^1.21"` 同步更新。
- 选择 1.21 而不是 1.24：本变更只依赖 1.18 对话框、1.19 权限接口、1.21 宿主定时器与设置控件；1.22–1.24 的新增项（隐藏命令、web tabs、modeless dialog 等）与需求无关。SDK minor 会写入组件导入版本，用 1.24 SDK 配 `^1.21` 会被 `check` 拒绝；因此必须使用 v0.1.58 而不是最新 SDK。
- CI 的 `.github/workflows/release.yml` 将 CLI 固定为 `v0.1.58`（下载该 tag 的 `openidea-plugin-linux-x86_64.gz`，失败时回退到同一 tag 的 `cargo install --git ... --tag v0.1.58`），并新增一个非阻断的“最新稳定 CLI 对产物执行 `check`”任务，用于提前发现上游收紧的校验。
- 发布版本号升至 `0.5.0`。市场索引按 API 需求保留每个插件的最新版本；旧 IDE 仍可获取 0.4.5。安装 0.5.0 时因新增 optional `events` 能力，宿主可能展示一次授权确认页，需在发布说明中写明。

### 2. 刷新调度：插件状态机 + 单一定时器 id

新增纯逻辑模块 `src/schedule.rs`，把时间决策与宿主调用分离，便于原生单测：

```text
RefreshSchedule {
  visible: bool,          // 页面最近一次 visibility 上报
  interval_secs: u32,     // 3..=300，来自 storage 的 web.intervalSec
  failures: u32,          // 连续临时失败次数
  denied: Option<String>, // 被拒能力（如 net:qt.gtimg.cn）；Some 时停止自动刷新
  timer_armed: bool,      // 插件视角是否已安排 "refresh" 定时器
}
```

状态转换：

| 触发 | 行为 |
| --- | --- |
| `activate` | 读取存储与设置、订阅 `settings-changed`；`visible=false`、不排期、不抓取。 |
| 页面 `hello` | 仅推送当前快照与状态栏；不抓取，避免与 `visibility` 重复触发。 |
| 页面 `visibility(visible=true)` | 置 `visible=true`；若 `denied` 为空且自选股非空，立即以自动语义抓取一次，完成后按结果排下一次；若 `denied` 非空则保持暂停，不抓取。 |
| 页面 `visibility(visible=false)` / `pagehide` | 置 `visible=false`，`cancel_schedule("refresh")`，`timer_armed=false`；在途调用返回后不再排期。 |
| 定时器 `Event::Timer("refresh")` | `timer_armed=false`；若仍可见且未被拒，则以自动语义抓取一次并排下一次。 |
| 页面 `refresh` / 命令 / 快捷键 | 作为手动刷新：忽略 `denied` 与退避，立即 `sync`；成功则清 `denied`、`failures=0` 并按配置间隔排期；失败则按结果进入退避或拒绝态。 |
| `prefs.intervalSec` | clamp 到 3–300 并写 storage；更新 `interval_secs`；若可见且未暂停，取消并按新间隔/当前退避重排。 |
| 自选股增删/重排 | 不改变排期节奏；增删本身完成后发一次抓取（沿用现有行为），定时器仍按既定状态重排。 |

延迟计算（`schedule.rs` 纯函数）：

- 成功：`interval_secs * 1000`。
- 第 `n >= 1` 次连续临时失败：`min(interval_secs * 1000 * 2^n, 60_000)`。间隔 10 秒时依次为 20、40、60 秒；间隔 5 秒时为 10、20、40、60 秒。
- `denied.is_some()`、`!visible` 或自选股为空：不排期，调用 `cancel_schedule`。
- 定时器 id 固定为 `"refresh"`；安排前统一走一个 `arm()` 辅助函数，保证最多一个待触发项，重复调用由宿主按 id 覆盖。
- 删除现有 `THROTTLE_SECS` 55 秒节流：它原本只用于 `hello` 的非强制路径，迁移后 `hello` 不再抓取，自动与手动刷新都由状态机收敛。

`Plugin` 需要新增 `handle_events` 处理 `Event::Timer` 与 `EventKind::SettingsChanged`；现有 `activate` 不安排定时器，页面 `hello` 之后由 `visibility` 上报推动首轮。这样空闲插件不会仅因视图激活就自动排期。

备选方案：保留页面 `setInterval` 并在其中实现退避。否决，因为 WebView 后台计时器降频、页面与插件各维护一份节奏，且无法统一权限暂停与设置变更；API 1.21 的宿主定时器已覆盖这些需求。

### 3. 权限恢复：理由 + 声明命令 + 页面动作

- `plugin.toml`：

```toml
[capabilities]
required = ["storage"]
optional = ["events", "net:qt.gtimg.cn", "net:proxy.finance.qq.com", "net:web.ifzq.gtimg.cn"]

[capabilities.reasons]
storage = "Persist your watchlist, sort order, refresh interval and alert history between IDE sessions."
events = "React to settings changes so the panel reformats immediately."
"net:qt.gtimg.cn" = "Fetch A-share quotes for your watchlist."
"net:proxy.finance.qq.com" = "Search A-shares by code, Chinese name or pinyin initials."
"net:web.ifzq.gtimg.cn" = "Load the current day's intraday chart for the hovered stock."
```

- `locales/zh-CN.json` 与 `locales/en.json` 以英文源文本为键，分别给出中文与英文译文（英文目录保持一一对应，便于后续替换源文案）；`check` 会拒绝非字符串值的目录。
- 新增命令 `open-permissions` 与 `open-settings`：前者调用 `host::open_permissions()`，后者调用 `host::open_settings(Some("general"))`。两者在命令面板与页面动作（`ViewEvent::Message` 的 `open-permissions`/`open-settings`）中执行，不在 `activate` 或定时器回调中调用；宿主返回 `Invalid`/`Denied` 时向页面回推一条带错误文本的状态消息并保留原提示。
- 页面在页脚错误区（行情）、图表错误区（分时）与搜索对话框错误区（搜索）显示「打开权限设置」按钮，点击后发送 `{v:1,type:"open-permissions"}`；`handler` 只接受当前窗口内的事件。
- 页面文案不整体国际化；权限原因本身来自插件的 `Denied(cap)` / 固定中文提示，按钮文案沿用中文 UI。能力申请理由由宿主按 `locales/` 本地化。

### 4. 设置：schema 即契约，事件驱动刷新

`settings/general.json` 调整：

- `precision`: `type=integer`, `default=2`, `minimum=0`, `maximum=6`, `step=1`。
- `staleAfterSecs`: `type=integer`, `default=180`, `minimum=30`, `maximum=3600`, `step=1`。
- `changeStyle`: `enum=["arrow","sign"]`, `default="arrow"`, `presentation="segmented"`, `enumOptions` 为两项提供中文标签与简短说明。
- 删除 `colorScheme`。

`state.rs`：

- `DisplayConfig::read()` 继续做防御性 clamp（处理 `MockHost` 或旧宿主不校验 bounds 的情况）；`arrow_style = setting_string("changeStyle").as_deref() != Some("sign")`，默认值现由 schema 保证为 `arrow`。
- `activate` 中调用 `host::subscribe(EventKind::SettingsChanged)`；若 `events` 未授权则记录 warning 并继续，降级为原有“下次刷新/命令时读取”。不把 `on-event:settings-changed` 放入 `activation`，避免面板未打开时因设置变化唤醒插件。
- `handle_events` 收到 `SettingsChanged` 后执行 `state.refresh_config()`，并 `publish(&state)`；不发起网络请求、不改定时器。

### 5. 添加自选股：Web dialog + 版本化检索消息

`plugin.toml` 新增：

```toml
[[contributes.dialogs]]
id = "add-stock"
title = "添加自选股"
web = "web/add.html"
width = 460
height = 520
```

- 不设置 `popup = true`：对话框承载输入与候选列表，误点外部不应丢失输入；依赖 `openidea.dialog` 的关闭按钮/Escape 与页面内取消。页面输入框加 `autofocus`，因为沙箱页面在用户输入前不能由脚本抢焦点。
- `add` 命令与工具栏 `add` 消息统一调用 `views::reveal("add-stock")`；若对话框已打开则宿主不重复打开。`Views::handle` 按 `view` 分支处理 `watchlist` 与 `add-stock`。
- 打开时插件记录 `dialog_open = true` 与 `dialog_generation += 1`；`ViewEvent::closed()` 时置 `dialog_open=false`、递增代次并清空该对话框的临时状态。所有发往 `add-stock` 的消息都带当前代次或请求序号，迟到结果在插件侧即被丢弃，不依赖页面是否还活着。
- 消息：

```text
页面 -> 插件  {v:1,type:"search",query,reqId}        // 250ms 防抖后发送
插件 -> 页面  {v:1,type:"searchResult",reqId,status,items:[{symbol,name,direct}],error?,grant?}
页面 -> 插件  {v:1,type:"add",symbol}
插件 -> 页面  {v:1,type:"addResult",status,message?}
```

`search` 处理：空 query 直接返回空结果且不发请求；先用 `model::normalize(query)` 判断是否为完整代码，是则返回单个 `direct:true` 候选（不发网络请求，名称取缓存或代码）；否则调用 `search_symbols` 取得最多 50 个 A 股候选。检索在 `begin_task("搜索股票", true)` 内执行并输出 `reqId` 对应的结果；由于 1.x 调用串行，旧请求可能在新请求入队后完成，插件先检查 `reqId == latest_req_id` 且 `dialog_open` 再发送；页面仍以 `reqId` 二次过滤。
`add` 处理：校验 symbol 合法且不在列表中、列表未满 200；通过后复用 `add_symbol`（持久化、抓取、发布快照），回推 `addResult`，页面收到成功即调用 `openidea.dialog.close()`；重复、超限或写入失败时回推错误并保持打开。
- 移除 `add` 分支中的 `host::input` 与 `host::pick` 多步路径；`pick` 仍被 `open`/`remove` 命令使用。

备选方案：继续使用 `host::input` + `host::pick`。否决，因为它无法输入即搜，且两次系统弹窗割裂；API 1.18 对话框与 1.21 版 SDK 已可直接承载同一套消息桥。

### 6. WebView 消息协议 v1 与校验

- 所有消息统一 `{"v":1,"type":"...", ...}`；插件入站入口先检查 JSON 对象、`v == 1`、`type` 为字符串，再按类型校验。解析失败、缺版本、未知版本、超过 64 KiB 的入站消息直接丢弃，不写日志刷屏（debug 级别除外）。
- `sort`: `column` 先 clamp 到 `0..=3` 再写 `TableSort`，`descending` 必须为 bool，否则用 false。
- `open`: 仅接受 `model::normalize` 可解析且已在 `watchlist` 内的 symbol；否则忽略，不调用 `host::open_url`。`quote_url` 同步修正北交所前缀：`0.4*`/`0.8*` 用 `bj`，其余 `0.` 用 `sz`（当前代码把所有非 `1.` 都当前 `sz`，会打开错误的北交所页面）。
- `remove` / `minute`: symbol 必须存在于自选股；`minute` 否则回推 `invalid_symbol`。`prefs.intervalSec` clamp 到 3–300。`reorder.order` 必须是字符串数组、最多 200 项，沿用 `reorder_watch` 的去重与补尾规则。
- 出站 `snapshot` 与 `minute` 均带 `v:1`；页面 `onMessage` 同样检查 `v === 1`，不匹配则忽略。
- 页面移除 `restartTimer` / `setInterval`；`visibility` 通过 `document.addEventListener('visibilitychange', ...)` 与 `window.addEventListener('pagehide', ...)` 上报，脚本初始化后发送 `hello` 与 `visibility(true)`。手动刷新按钮和 `secs` 修改仍发 `refresh` / `prefs`。

### 7. 检索任务与取消边界

- `search_symbols` 保持纯函数式解析；新增外层 `run_search` 或改造调用点，在 command / dialog 路径中统一 `begin_task("搜索股票", true)`，任务内检查 `is_cancelled()` 并在 4 秒 timeout 下 fetch，结束后 `report` 完成。
- 1.x 串行约束下不做“中断网络请求”的承诺：`dialog_generation` 与 `latest_req_id` 在结果返回后决定是否发布；页面 `reqId` 决定是否渲染。关闭对话框后到达的结果被插件直接丢弃，保证不添加股票、不弹结果、不改变已关闭状态。

## Risks / Trade-offs

- **隐藏面板仍被宿主视为可见**：部分平台的 WebView 可能不派发 `visibilitychange`（工具窗被其它面板遮挡时尤其不确定）。→ 页面同时监听 `pagehide` 与 `visibilitychange`；实现任务先在真实 IDE 验证该信号，若某平台缺失，记录为已知限制并改用页面 `blur` + 定时心跳的降级方案（仅在验证失败后启用，不改协议）。
- **定时器遗留会唤醒空闲插件**：页面崩溃/被宿主卸载且未送达 `visibility(false)` 时，`refresh` 定时器会继续按间隔唤醒插件并请求网络。→ 窗口关闭时宿主自动清理定时器；页面 `pagehide` 尽力发送 hidden；插件在每次 `Timer` 时只在 `visible` 且 `dialog` 未改变状态机的前提下抓取；为 `visible=true` 后连续多次抓取失败设置退避上限，避免高频。
- **增加 `events` 能力触发更新授权页**：低风险能力仍可能在升级时要求用户确认一次。→ 设为 optional 并保留未授权降级；发布说明写明，只有 `storage` 是 required。
- **API 1.21 抬高最低 IDE 版本**：0.1.58 之前的 IDE 将无法安装 0.5.0。→ 保留 0.4.5 作为旧 API 线；市场按 API 需求分别提供版本；主分支 README 标明最低 IDE。
- **设置默认值变化**：`changeStyle` 默认由 `sign` 变 `arrow`，未显式设置的用户会看到箭头。→ 在 `change-notes` 说明，设置页的 `sign` 选项保持不变；`precision` / `staleAfterSecs` 的越界存储值回退默认，不自动写回。
- **对话框网络频率**：输入即搜会在 250ms 防抖后请求腾讯检索接口。→ 仅非空且非完整代码时请求；同一 `reqId` 只发一次；关闭后不再发新请求；超时 4 秒；结果上限 50。
- **1.x 同步调用的延迟**：检索/行情/分时 fetch 会串行占用实例，最长 4 秒。→ 各请求均有 4 秒超时；检索不进自动定时器回调；若实测 UI 卡顿，后续可评估降低检索超时或引入本地缓存，不改变本变更的协议契约。

## Migration Plan

1. 替换 SDK 与 WIT，更新 `Cargo.toml`、`plugin.toml` 与 CLI 固定版本；先跑通 `cargo test`（原生 mock）与 `openidea-plugin build/check`（v0.1.58 CLI），确认真实宿主 0.1.58+ 可加载 API 1.21 组件。
2. 以 `schedule.rs` 纯函数和单测先落地调度状态机，再接入 `host::schedule` / `Event::Timer` 与页面 `visibility`；删除页面计时器与 55 秒节流。
3. 落地 manifest 的 `events`、`capabilities.reasons`、`locales/`、权限命令与页面权限按钮；验证四种 Denied 路径都不再触发自动重试。
4. 更新设置 schema 与 `settings-changed` 处理；验证默认值、越界回退、项目级覆盖与即时重新格式化。
5. 新增 `web/add.html` 与 dialog 贡献、检索消息、`begin_task`；移除旧 `input`/`pick` 添加路径。
6. 全量消息加 `v:1` 与校验（含 `quote_url` 北交所修正），补协议单测；运行 `cargo test`、`openidea-plugin build`、`openidea-plugin check`、最新 CLI 兼容检查，并在真实 IDE 手工验证隐藏/恢复/权限撤销/对话框。
7. 最后更新 `DESIGN.md`、`README.md` 与主 spec 中过时内容；版本号改为 `0.5.0` 并发布。

回滚策略：发布包整体替换，`storage` 键 `watch.v1`、`quotes.v1`、`sort.v1`、`order-mode.v1`、`meta.v1` 与 `web.intervalSec` 结构不变，回退到 0.4.5 可读取同一份数据。0.5.0 首次启动失败时宿主会自动回滚；因新版本只在 `plugin.toml` 增加 optional `events`，回退后旧包能力集合仍可满足。若 0.1.58 宿主上的真实测试发现 `Timer` 或对话框行为不符，回滚到 0.4.5 并在 `openspec/changes/archive/` 记录原因，不降级保留半迁移状态。

## Open Questions

- 真实宿主 WebView 在工具窗隐藏时是否稳定派发 `document.visibilitychange`；实现第 2 步时实测，若不稳定，按风险节的降级方案处理，不改变协议与 spec。
