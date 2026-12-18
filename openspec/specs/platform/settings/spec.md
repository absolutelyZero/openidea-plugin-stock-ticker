# settings Specification

## Purpose

让设置页的默认值、取值范围、选项呈现与实际运行行为保持同一份契约，并让设置修改在行情面板打开时无需重启或重开面板即可生效。

## Requirements

### Requirement: 设置 schema 与运行时一致
系统 SHALL 只暴露被运行时实际消费的设置项；`changeStyle` 的默认值 MUST 为 `arrow`，可选值为 `arrow` 与 `sign`，且 MUST 移除无运行时消费者的 `colorScheme`。

#### Scenario: 全新安装默认显示箭头
- **WHEN** 用户从未修改过涨跌样式设置并打开行情面板
- **THEN** 涨跌列默认使用 `▲▼` 表达方向

#### Scenario: 选择符号样式
- **WHEN** 用户在设置页把涨跌样式选为 `sign`
- **THEN** 后续快照只使用 `+−` 与百分号表达涨跌，不带箭头

#### Scenario: 设置页不再出现无效项
- **WHEN** 用户打开 Stock Ticker 的「常规」设置页
- **THEN** 页面只显示小数位数、陈旧阈值与涨跌样式，不显示涨跌配色选项

### Requirement: 数值设置的范围由 schema 声明并强制执行
系统 SHALL 在 schema 中为 `precision` 声明 `minimum = 0`、`maximum = 6`、`step = 1`，为 `staleAfterSecs` 声明 `minimum = 30`、`maximum = 3600`、`step = 1`；宿主 MUST 将越界存储值回退为默认值，运行时仍 MUST 对读到的值做边界防护。

#### Scenario: 存储值越界回退默认
- **WHEN** 项目或全局设置文件中保存了 `precision = 99`
- **THEN** 宿主读取结果回退到默认值 2，面板不会按 99 位小数格式化

#### Scenario: 边界值被接受
- **WHEN** 用户分别把小数位数设为 0 与 6，或把陈旧阈值设为 30 与 3600
- **THEN** 设置页接受这些值，运行时按对应边界生效

#### Scenario: schema 元数据完整
- **WHEN** 官方 `check` 校验设置 schema
- **THEN** 两个数值设置都带有合法的 `minimum`、`maximum` 与 `step`，且 `minimum` 小于 `maximum`

### Requirement: 涨跌样式使用明确的选项控件
系统 SHALL 为 `changeStyle` 提供 `enumOptions`，为 `arrow` 与 `sign` 分别显示「箭头（▲▼）」与「符号（±）」标签及简短说明，并使用适合两项选择的选项控件呈现。

#### Scenario: 设置页显示带说明的选项
- **WHEN** 用户打开「常规」设置页查看涨跌样式
- **THEN** 两个选项显示可读标签与说明，而不是直接暴露 `arrow`、`sign` 原始值

#### Scenario: 控件不改变存储值
- **WHEN** 用户选择「符号（±）」
- **THEN** 设置存储与运行时读取到的值仍为 `sign`

### Requirement: 设置变更即时生效
系统 SHALL 订阅 `settings-changed` 事件；当本插件任一设置键变化时，若行情面板可见，MUST 立即重新读取有效值、重新格式化当前快照并推送页面，无需用户手动刷新或重开面板。

#### Scenario: 修改小数位数
- **WHEN** 行情面板打开时用户把小数位数从 2 改为 3 并应用
- **THEN** 面板在事件到达后立即按 3 位小数显示现价与涨跌，不等待下一次行情请求

#### Scenario: 项目级覆盖生效
- **WHEN** 当前窗口所在项目把陈旧阈值覆盖为 60 秒而全局值为 180 秒
- **THEN** 该窗口面板使用 60 秒判断陈旧，其它未覆盖窗口仍使用各自的有效值

#### Scenario: 设置变更不触发行情请求
- **WHEN** `settings-changed` 事件仅包含 `precision` 或 `changeStyle`
- **THEN** 系统只重新格式化并推送现有快照，不发起网络请求，也不改写自选股或排序
