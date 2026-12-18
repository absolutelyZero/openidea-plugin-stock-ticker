# Stock Ticker · OpenIDEA 多市场行情插件

OpenIDEA 编辑器的行情侧边栏插件：在右侧边栏盯沪深京 A 股、港股与美股的自选股报价，鼠标悬停任意一行即可查看该股当日分时图。

> 插件标识：`absolutelyzero.stock-ticker` · 当前版本 **0.6.0** · 插件 API **1.21**（OpenIDEA 0.1.58+）
> 最新发布：[Releases · v0.6.0](https://github.com/absolutelyZero/openidea-plugin-stock-ticker/releases)

## 功能一览

- **四列自选行情** — `代码 | 名称 | 现价 | 涨跌%`；港股/美股代码列带 `HK.`/`US.` 前缀，市场与币种（HKD/USD）在行悬停与状态栏显示
- **三市场统一** — 代码解析、交易时段、时区（含美股夏令时）、币种、价格精度与涨跌停规则集中在统一市场模型；跨市场同名代码以完整 symbol 区分
- **悬停看分时** — X 轴按市场时段渲染（A 股 240 分钟、港股 330 分钟、美股 390 分钟），昨收虚线、最新价标记与文本摘要
- **即输即加** — 输入 `600519`、`贵州茅台`、`gzmt`、`00700`、`AAPL` 都会即时出候选；完整代码在本地规范化，不发起检索请求
- **克制的能力申请** — 仅必需的自选存储 + 4 个可选低/中风险能力（`events` 与 3 个腾讯行情域名），被拒只是降级提示

完整功能、设置项与能力风险说明见 **[stock-ticker/README.md](stock-ticker/README.md)**。

## 仓库结构

```
├── stock-ticker/     # 插件本体（Rust → wasm32-wasip2 + WebView）
│   ├── src/          # lib/model/market/quote/search/minute/sync/state/schedule
│   ├── web/          # watchlist 与 add-stock 对话框页面
│   ├── plugin.toml   # manifest（能力声明与申请理由）
│   └── README.md     # 插件详细文档
├── vendor/           # 按路径 vendor 的 SDK（openidea-plugin，API 1.21.0）
├── openspec/         # 规范驱动开发：能力规格（specs/）与变更提案（changes/）
├── DESIGN.md         # 设计方案：决策记录、调度状态机与历史沿革
└── .github/          # tag 触发的构建、签名与发布流水线
```

## 开发

```bash
cd stock-ticker

# 测试（106 个原生单测，走 SDK mock host）
RUSTUP_TOOLCHAIN=1.100.0-x86_64-pc-windows-msvc cargo test

# wasm 构建
RUSTUP_TOOLCHAIN=1.100.0-x86_64-pc-windows-msvc cargo build --release --target wasm32-wasip2
```

工具链与权限约定、模块职责、协议消息格式等详见 [DESIGN.md](DESIGN.md)。

## 发布

推送 `v*` 标签触发 GitHub Actions：校验 tag 与 manifest 版本一致 → 测试 → 构建 → 签名打包 `.oiplugin` → `check` → 创建 GitHub Release。签名密钥由仓库 `SIGNING_KEY` secret 提供。

## 规范驱动开发

能力行为以 [OpenSpec](openspec/) 管理并严格校验：`openspec/specs/` 是主规格（市场模型、行情、检索、分时、添加对话框、自选列表等），已归档变更在 `openspec/changes/archive/`。改动代码前先在变更提案中明确 delta 规格，归档时同步回主规格。

## 许可证

[MIT](LICENSE) © 2026 absolutelyZero
