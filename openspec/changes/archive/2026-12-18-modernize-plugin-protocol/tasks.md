# Tasks

## 1. 协议基线、SDK 与发布工具链

- [x] 1.1 安装并确认 `openidea-plugin` CLI `0.1.58`（`openidea-plugin --version` 输出 `0.1.58` 且 API 1.21），将 `vendor/openidea-plugin/` 的 SDK 源码与 `wit/` 整体替换为 `v0.1.58`；验证：`grep '^package' vendor/openidea-plugin/wit/plugin.wit` 为 `openidea:plugin@1.21.0`，`API_VERSION` 为 `"1.21"`，`cargo test --no-run` 可编译。
- [x] 1.2 更新 `stock-ticker/Cargo.toml` 的 SDK 注释、`stock-ticker/plugin.toml` 的 `engines.openidea = "^1.21"` 与版本号 `0.5.0`，同步 `lib.rs` 顶部 API 说明；验证：用 CLI `0.1.58` 运行 `openidea-plugin check`，输出 `plugin API 1.21` 且 `ok`。
- [x] 1.3 修改 `.github/workflows/release.yml`，把 CLI 下载与回退安装固定到 `v0.1.58`，并增加非阻断的最新稳定 CLI `check` 校验；验证：本地以固定 tag 执行与工作流相同的 `openidea-plugin build`、`openidea-plugin check` 成功，YAML 语法检查通过。

## 2. 权限恢复与能力说明

- [x] 2.1 在 `stock-ticker/plugin.toml` 将 `events` 加入 optional 能力，补齐 `[capabilities.reasons]` 五条理由，新增 `open-permissions` 与 `open-settings` 命令声明；创建 `locales/zh-CN.json` 与 `locales/en.json`（英文源文本到译文）；验证：`openidea-plugin check` 显示 `events` 为 optional 且通过 `locales` 校验，`reasons` 每条 1–500 字符。
- [x] 2.2 在 `src/lib.rs` 实现 `open-permissions` → `host::open_permissions()` 与 `open-settings` → `host::open_settings(Some("general"))`，并为页面消息增加对应的 `open-permissions` / `open-settings` 分发与错误回推；验证：新增原生单测覆盖命令成功调用与宿主拒绝/无窗口错误分支，`cargo test` 通过。
- [x] 2.3 在 `web/index.html` 的页脚错误区与分时错误区加入「打开权限设置」按钮并发送 `open-permissions` 消息，授权后的手动/重新悬停路径清除拒绝提示；在 `README.md` 的 Capabilities 表补充 `events` 与权限入口说明；验证：`cargo test` 覆盖命令分发，真实 IDE 中点击按钮打开本插件权限页。

## 3. 设置契约与即时生效

- [x] 3.1 更新 `stock-ticker/settings/general.json`：删除 `colorScheme`，将 `changeStyle` 默认值改为 `"arrow"` 并添加 `presentation: "segmented"` 与 `enumOptions`，为 `precision`、`staleAfterSecs` 增加 `minimum` / `maximum` / `step`；验证：`openidea-plugin check` 接受 schema，新增单测解析该 JSON 断言键集合、默认值与范围。
- [x] 3.2 更新 `src/state.rs` 的设置读取说明与防御性 clamp，确认箭头默认逻辑为“非 sign 即箭头”；验证：`cargo test state` 覆盖无设置时默认箭头、显式 `sign` 关闭箭头、越界值被限制。
- [x] 3.3 在 `activate` 中订阅 `EventKind::SettingsChanged`（未授权时记录 warning 并降级），在 `handle_events` 中重新读取设置并调用 `publish` 且不发起网络请求；验证：新增原生单测模拟 settings-changed 后精度/样式立即反映到快照，`cargo test` 通过。
- [x] 3.4 更新 `README.md` 设置说明与 `plugin.toml` 的 `change-notes`，写明默认箭头样式、范围与 live 更新；验证：文档中的默认值/范围与 `settings/general.json` 逐项一致。

## 4. 插件侧刷新调度与失败退避

- [x] 4.1 新增 `stock-ticker/src/schedule.rs` 纯状态机（可见性、间隔、失败次数、denied、是否已排期）与延迟计算；验证：`cargo test schedule` 覆盖 10 秒间隔连续失败得到 20/40/60 秒、成功后恢复、隐藏/拒绝/空列表不排期、间隔边界 3–300。
- [x] 4.2 改造 `src/sync.rs` 返回 `SyncOutcome`（成功、临时失败、权限拒绝、取消、空列表），移除 55 秒 `THROTTLE_SECS` 节流并更新现有测试；验证：`cargo test sync` 覆盖成功、HTTP 失败、Denied、取消与空列表分支。
- [x] 4.3 在 `src/lib.rs` 接入 `host::schedule("refresh", ms)`、`host::cancel_schedule("refresh")` 与 `Event::Timer("refresh")` 处理，按 design 的状态转换处理 `hello`、`visibility`、`refresh`、`prefs` 与自选股增删；在 `deactivate` 中取消定时器；验证：原生单测覆盖首次可见立即抓取、隐藏取消、定时触发、手动刷新忽略退避、拒绝后不排期、修改间隔重排。
- [x] 4.4 在 `web/index.html` 删除 `setInterval` / `restartTimer`，改为监听 `visibilitychange` 与 `pagehide` 发送 `visibility` 消息，初始化后发送 `hello` 与可见性，手动刷新与间隔修改消息保持；验证：源码中不再存在 `setInterval`，真实 IDE 中隐藏面板后网络请求停止、恢复可见后重新刷新。
- [x] 4.5 更新 `README.md` 自动刷新与失败处理说明（含退避与暂停语义）；验证：文档不再声称页面内计时器驱动刷新，描述与状态机一致。

## 5. 消息协议 v1 与输入校验

- [x] 5.1 在 `src/lib.rs` 建立入站消息校验入口（JSON 对象、`v == 1`、`type` 为字符串、64 KiB 上限），所有出站 `snapshot` / `minute` 增加 `v:1`；在 `web/index.html` 的 `send` 与 `onMessage` 中同样发送并校验 `v:1`；验证：新增单测覆盖缺版本、错版本、畸形 JSON、超大消息均不改变状态，`cargo test` 通过。
- [x] 5.2 为各消息增加字段校验：`sort.column` clamp 到 0–3、`descending` 非布尔回退 false、`prefs` clamp 3–300、`reorder.order` 限字符串数组且最多 200 项、`open` 仅允许已存在于自选股的合法 symbol；同时修正 `quote_url` 对 `0.4*` / `0.8*` 的 `bj` 前缀；验证：单测覆盖越界排序、非自选股 open 不调用 `open_url`、北交所 URL 正确。
- [x] 5.3 更新 `README.md` 技术说明中的消息协议版本与校验描述；验证：README 示例消息带 `v:1`，与 `web/index.html` 实际发送字段一致。

## 6. 添加自选股对话框与检索任务

- [x] 6.1 在 `src/search.rs` 为外部检索增加 `begin_task("搜索股票", true)` 包装、4 秒超时与取消检查；验证：新增单测断言发起检索时创建任务、超时/HTTP 失败分类正确、取消后返回取消状态，`cargo test search` 通过。
- [x] 6.2 新增 `web/add.html`：`autofocus` 输入框、250 毫秒防抖、`reqId`、加载/无结果/失败/权限态、鼠标与方向键加 Enter 选择、Escape/取消关闭、成功后调用 `openidea.dialog.close()`；验证：页面无外部资源且只用 `textContent` 渲染，手工在 IDE 中验证即时搜索、键盘操作与关闭。
- [x] 6.3 在 `plugin.toml` 增加 `[[contributes.dialogs]]` 的 `add-stock`（`web/add.html`、合理宽高、非 popup），在 `src/lib.rs` 按 `view` 分支处理 `watchlist` 与 `add-stock`，实现 `dialog_open` / `dialog_generation` / `latest_req_id`、`closed` 清理、`search`/`searchResult` 与 `add`/`addResult` 流程，并把工具栏与 `add` 命令改为 `views::reveal("add-stock")`；验证：原生单测覆盖打开、搜索、选择添加、重复/200 上限、关闭后迟到结果不发布，`cargo test` 通过。
- [x] 6.4 移除 `add` 分支中的 `host::input` 与 `host::pick` 多步路径（保留 `open`/`remove` 对 `pick` 的使用），确认命令面板与工具栏都只打开同一对话框；验证：`grep` 生产代码中不再有添加路径的 `host::input`，真实 IDE 两个入口打开同一 `add-stock`。
- [x] 6.5 更新 `README.md` 的添加流程、搜索任务预算与“输入即搜”说明；验证：README 不再描述“需提交一次、无 type-ahead”，并说明对话框关闭后的结果处理。

## 7. 文档与规范收敛

- [x] 7.1 重写 `DESIGN.md` 的当前架构、数据流、manifest、模块清单与测试说明，使其对应 0.5.0 / API 1.21 / WebView + 宿主定时器 + 对话框；把原生表格、60 秒心跳、旧东方财富域名等旧方案移入明确的“历史附录”；验证：文档中“当前方案”不再出现 `sortable_table`、`on-schedule:60`、`host::input` 添加流程或旧 manifest。
- [x] 7.2 全量校对 `README.md`：版本、SDK/CLI tag、测试数量、能力表、构建命令、对话框与权限入口、无 `dist/plugin.wasm` 入库声明；验证：README 中每个版本号与 `Cargo.toml`、`plugin.toml`、`vendor/openidea-plugin/wit/plugin.wit` 一致，测试数量与 `grep -R '#\[test\]' stock-ticker/src | wc -l` 一致。
- [x] 7.3 确认探明的协议差异已在 `openspec/changes/modernize-plugin-protocol/` 的 specs 中覆盖，运行 `openspec validate "modernize-plugin-protocol" --strict` 通过；确认 `openspec/specs/ui/webview-watchlist/spec.md` 的 Purpose 已更新为插件侧调度（主 spec 的其余需求由归档同步）。

## 8. 集成验证与发布准备

- [x] 8.1 运行完整验证：`cargo test`、`openidea-plugin build`、`openidea-plugin check`（固定 CLI `0.1.58`），以及最新稳定 CLI 对产物的 `check`；验证：全部通过且 `check` 报告 API 1.21、无新增网络 host、`storage` 仍为唯一 required 能力。
- [x] 8.2 在真实 OpenIDEA `0.1.58` 及以上版本手工验收：默认箭头样式、隐藏/恢复可见的刷新停止与恢复、撤销权限后的自动重试停止与一键打开权限、授权后手动刷新恢复、设置改动即时重算、添加对话框即时搜索/键盘/取消/重复与 200 上限、旧版本消息被忽略；记录验收结果与宿主版本。
- [x] 8.3 生成 `0.5.0` 发布准备：确认 `change-notes` 写明最低 IDE `0.1.58`、新增 optional `events` 授权确认、默认涨跌样式变化；验证：`openidea-plugin check` 与签名的 `.oiplugin` 校验成功（签名步骤在具备发布密钥的环境执行）。

## Workflow follow-up

- 评审通过后运行 `/opsx:apply` 或要求助手按本变更实施。
- 实现完成并通过集成验证后再归档变更、同步主 specs，并复核归档结果。
