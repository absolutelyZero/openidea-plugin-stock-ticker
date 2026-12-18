# Spec Delta

## MODIFIED Requirements

### Requirement: 三态展示与可操作错误
系统 SHALL 为分时图提供加载中、无数据与接口失败三种可观察状态，错误文案 MUST 对用户可操作；权限未授予时 MUST 提供直达本插件权限页的入口，且在用户主动重试前不反复请求。

#### Scenario: 加载中
- **WHEN** 已发出分时请求且响应尚未到达
- **THEN** 图表区显示「加载中…」及目标股票名称，旧图保留在遮罩下

#### Scenario: 无数据
- **WHEN** 接口返回空的分时数组或该代码无数据
- **THEN** 图表区显示「暂无分时数据（非交易日或未开盘）」占位，SVG 被清空

#### Scenario: 接口失败
- **WHEN** 接口返回非 200、JSON 无法解析或 symbol 非法
- **THEN** 图表区显示具体错误原因；同股刷新失败保留旧图，切股失败清空并展示错误占位

#### Scenario: 网络权限未授予
- **WHEN** 宿主未授予 `net:web.ifzq.gtimg.cn` 能力
- **THEN** 图表区显示权限原因与「打开权限设置」按钮，行情列表与缓存报价继续正常工作；用户点击按钮时打开本插件权限页，授权后重新悬停或刷新即可恢复

### Requirement: 分时消息协议与错误分类
系统 SHALL 使用独立的 `minute` 消息在页面与插件间传递分时数据与状态，消息 MUST 带协议版本 `v: 1`，插件 MUST 原样回显请求序号；缺少或不受支持版本的消息 MUST 被忽略。

#### Scenario: 请求与响应字段
- **WHEN** 页面发送 `{"v":1,"type":"minute","symbol":"1.600519","reqId":7,"force":false}`
- **THEN** 插件回推 `{"v":1,"type":"minute","reqId":7,"symbol":"...","status":"...","points":[...],"error":...,"grant":...}` 且 `reqId` 一致

#### Scenario: 缺少或错误版本被忽略
- **WHEN** 页面消息没有 `v` 字段或 `v` 不等于 1
- **THEN** 插件不获取分时、不回推图表数据、不改写缓存或当前图表状态

#### Scenario: 未知代码不发起网络请求
- **WHEN** 请求中的 symbol 不在自选股列表中
- **THEN** 插件返回 `invalid_symbol` 状态且不发起任何网络请求

#### Scenario: 分时消息不影响快照
- **WHEN** 插件处理分时请求与响应
- **THEN** 现有快照、行情状态栏、自动刷新定时器与自选股数据均不被改写
