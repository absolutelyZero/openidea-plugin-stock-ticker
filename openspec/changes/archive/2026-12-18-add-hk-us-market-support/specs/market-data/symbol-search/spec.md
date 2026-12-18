# Spec Delta

## MODIFIED Requirements

### Requirement: 多形式检索
系统 SHALL 支持以中文名称、拼音首字母或股票代码片段检索 A 股标的，并扩展支持港股与美股；返回的每条候选 MUST 携带完整 market-prefixed symbol 与所属市场，供添加对话框区分跨市场同名代码。

#### Scenario: 中文名称
- **WHEN** 用户输入「茅台」
- **THEN** 返回名称包含「茅台」的 A 股标的

#### Scenario: 拼音首字母
- **WHEN** 用户输入「gzmt」
- **THEN** 返回贵州茅台

#### Scenario: 代码片段
- **WHEN** 用户输入「600519」
- **THEN** 返回代码为 600519 的标的

#### Scenario: 港股名称或代码
- **WHEN** 用户输入「腾讯」或「00700」
- **THEN** 返回港股候选，symbol 为 `hk.00700` 且市场标识为港股

#### Scenario: 美股名称或代码
- **WHEN** 用户输入「AAPL」或「苹果」
- **THEN** 返回美股候选，symbol 为 `us.AAPL` 且市场标识为美股

### Requirement: 无匹配与失败反馈
系统 SHALL 在检索无结果或请求失败时给出明确反馈，且不影响当前自选股数据。

#### Scenario: 无匹配结果
- **WHEN** 检索词没有任何匹配标的
- **THEN** 对话框或面板提示无匹配，并保留原自选股列表

#### Scenario: 检索 host 未授权
- **WHEN** 用户未授权 `net:proxy.finance.qq.com`
- **THEN** 系统显示权限原因与「打开权限设置」入口，说明按完整代码直接添加仍可用，且不影响自选股与行情

## REMOVED Requirements

### Requirement: 仅返回 A 股
**Reason**: 系统现已支持港股与美股，继续过滤这两个市场会导致新增能力不可用，与多市场检索行为冲突。
**Migration**: 由新增的「仅返回受支持市场的证券」承接过滤职责；用户在添加对话框中选择港股/美股候选即可获得 market-prefixed symbol，无需迁移既有自选股数据。

## ADDED Requirements

### Requirement: 仅返回受支持市场的证券
系统 SHALL 只返回沪深京 A 股、港股与美股标的，过滤基金、债券、指数以及其它不受支持市场的证券；同名标的在不同市场 MUST 各自作为独立候选返回。

#### Scenario: 结果中混有基金或债券
- **WHEN** 数据源同时返回股票与基金、债券、指数结果
- **THEN** 候选列表只包含三个受支持市场的股票标的

#### Scenario: 同名标的跨市场共存
- **WHEN** 检索词命中港股与美股的同名标的
- **THEN** 每个候选以各自市场前缀的 symbol 独立返回，带市场标识供用户区分
