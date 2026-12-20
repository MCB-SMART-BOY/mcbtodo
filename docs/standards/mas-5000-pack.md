# MAS-5000 · Pack 标准（软件包与环境管理）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §3 的 Environment Authority 与 §2 的 Ecosystem 层：包模型、解析与安装、环境与配置、锁定与迁移、Doctor、生态组件标识与供应链安全。对齐记录见 §12。

## 1. 职责与范围

**Pack 是 mcbtodo 的软件包与环境管理权威**（MAS-0000 §3 Environment Authority）：管理 application、provider、契约与依赖的安装、版本、配置、环境与升级。

**边界**：

- Pack 不重复开发操作系统级包管理器；系统包管理器提供的外部组件（如 ffmpeg、rustc）被引用，而非重新安装。
- 运行时 Registry（MAS-2000 §2）消费 Pack 注册的 Operation／Provider；安装不等于运行授权（RBIC-2200）。
- 契约语义归 RBIC-1200；配置中的安全策略与秘密托管细节归 MAS-6000（Draft）；界面与 Profile UX 归 MAS-8000（Planned）。
- 现有用户配置路径与数据目录以 [README](../../README.md) 与 [命名规范](../naming.md) 为准；路径解析由 Platform PathsBackend 负责。

**非目标**：首版不做公共包 registry；不执行任意安装脚本；不替代操作系统包管理器；不做公共插件市场（见 §10）。

## 2. 包模型

Manifest 至少包含：

| 字段 | 内容 |
| --- | --- |
| id | `publisher/component`（官方组件如 `mcbtodo/flow`）；类型标识带命名空间 |
| version | 包版本；与语义契约版本、协议版本、定义 Revision 独立 |
| provides | 提供的 Operation ID 与 Provider ID |
| dependencies | 工具、包与契约依赖（可引用系统包管理器组件） |
| contracts | 契约版本要求 |
| platforms | 支持平台与能力声明 |
| permissions | 申请的权限（只是请求） |
| resource / effects | 资源控制与效果／重试声明 |
| entrypoint / digest | 入口与内容摘要 |
| trust | 信任级别（builtin／external）；声明不等于保证 |
| schema_version | 清单格式版本；未知关键字段拒绝 |

示例：

```toml
[package]
id = "community/video"
version = "1.0.0"

[provides]
operations = ["video.encode.av1"]
providers = ["ffmpeg-av1"]

[dependencies]
tools = ["ffmpeg"]

[contracts]
operation = "1"
runtime = "1"
```

规则：Operation ID 使用发布者或标准领域命名空间；安装包后 Registry 才能发现新的 Operation／Provider，而 Flow、Shell、Planner、AI 只在其权能范围内使用这些能力。

## 3. 解析、安装与激活

管线：manifest → 解析依赖 → 锁定 digest／version → 检查来源／信任／权限差异 → staging → 原子激活 → 回滚或 drain。

1. 首版支持从本地受信任目录安装；不做公共 registry；不执行任意安装脚本。
2. 依赖解析同时校验当前协议匹配、语义契约版本与包版本；三者独立失败、独立报错。
3. 安装、升级、卸载不得删除运行中执行引用的契约与实现版本；需要 drain 或保持旧版本可用。
4. 卸载保留用户 Vault 与执行证据；旧执行引用的版本保持可核对。
5. 权限差异在安装前展示给用户；声明权限不等于授权；真正使用仍需 Mandate／Grant／Permit。
6. 供应链：pin digest、校验签名／来源、审查权限差异；签名只证明来源与完整性，不证明语义正确。

## 4. 环境、配置与锁定

1. **Profile**：Personal／Automation／Compute／Research 是同一生态的不同装配（MAS-0000 §5）；Profile 只选择组件与配置预设，不改变语义。
2. **配置入口**：单一用户可发现入口（TOML 候选）；解析优先级为内建默认 < 系统配置 < 用户配置 < 项目配置 < 显式 CLI 参数。
3. **安全上限不可降级**：安全策略与预算上限不能被低权限来源覆盖；未知的安全关键配置拒绝，不猜测。
4. **凭据**：通过 secret reference 引用，不保存实际值，不写入 Markdown、日志或普通配置。
5. **锁定**：`environment.lock` 记录精确版本与 digest；激活切换 generation 原子完成；失败回滚到上一 generation。
6. **物理目录**：遵循平台原生目录约定（配置、数据、缓存、运行时分离）；目标分类（config／environment、packages／generations／registry、cache、sockets／locks）见设计基线 §39；当前路径以实现文档为准，Pack 不硬编码路径。

## 5. 迁移、升级与 Doctor

1. **迁移显式执行**。备份并试恢复，核对精确契约。需要时离线转换一次。包激活失败可恢复原绑定。用户库接纳新事实后须先对账，不能直接恢复旧副本。
2. **快速演进边界**：pre-1.0 允许快速变更，但已发布定义 Revision 与已发生外部效果不被重写；运行中执行固定其版本（MAS-3000 §6）。
3. **Doctor**：展示本机支持等级、注册／连接状态、数据库完整性与权限限制；不打印秘密；支持机器可读输出（`--json`）。

## 6. 安全与权限

1. 未受信任的包不在 daemon 内部加载；外部 Provider 走进程隔离（MAS-2000 §3）。
2. 安装本身不授予 Scope 管理权、资源授予权、执行许可或网络访问；这些仍由运行时的对应权威决定。
3. 环境权威与运行授权分离：Pack 改变"有什么可安装、当前激活哪个环境"，不改变"某次计算被允许做什么"。
4. 包清单中的平台与能力声明必须可检测；不支持的能力明确 Unsupported。

## 7. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| K1 | 环境权威与运行授权分离：安装／激活不产生 Mandate、Grant 或 Permit | MAS-0000 C2、RBIC-2200 M4 |
| K2 | 不可变与保留：运行中引用的契约／实现版本不被删除；卸载不删除用户数据与执行证据 | RBIC-4000 E6、存储与同步模型 |
| K3 | 锁定与可回滚：精确版本与 digest 锁定；激活原子；失败回滚 | MAS-0000 §6 |
| K4 | 安全配置不可降级：上限不可被低权限覆盖；未知安全关键配置拒绝；schema 不静默转换 | MAS-0000 C6、MAS-3000 §6 |
| K5 | 供应链诚实：digest／签名验证；声明不等于保证；信任级别如实 | RBIC-1200 O2 |

## 8. 失败语义

| 情形 | 处理 |
| --- | --- |
| 清单无效或含未知安全关键字段 | 拒绝安装并诊断 |
| 依赖冲突或版本不可满足 | 拒绝并给出冲突路径 |
| digest／签名不匹配 | 拒绝 |
| 权限差异被拒绝 | 不安装／不激活 |
| 降级或卸载影响运行中引用 | 阻止，要求 drain 或保留旧版本 |
| 不支持的 schema_version | 显式拒绝，不静默转换 |
| 配置试图覆盖安全上限 | 拒绝并指出来源 |
| 迁移失败 | 核对启用点及新增事实，无新增且已封写才可恢复原库 |
| Doctor 发现损坏 | 报告，不修复用户数据 |

## 9. 验收标准

1. 配置优先级与安全上限不可降级（T-19）。
2. 版本 pin 与 digest 校验；依赖冲突诊断。
3. 权限差异展示与安装不授权验证。
4. 卸载保护用户 Vault、执行证据与运行中引用的版本。
5. 激活／回滚原子性；迁移前备份与失败回滚。
6. 无任意安装脚本；系统包管理器组件被引用而非重装。
7. Doctor 输出支持等级与完整性诊断，且不泄露秘密。

## 10. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 公共 registry 的治理、签名信任链与来源政策 | MAS-9000（Planned）／MAS-6000（Draft） |
| 2 | 依赖解析算法与冲突最小化 | MAS-5000 修订 |
| 3 | 组件 ID 注册与保留策略 | MAS-9000（Planned） |
| 4 | Profile 默认值与装配矩阵 | MAS-8000（Planned） |
| 5 | generation 与未引用内容的 GC 策略 | MAS-7000（Draft） |
| 6 | `mcbtodo` 命令与包名的商标／名称查验 | MAS-9000／[命名规范](../naming.md) |

## 11. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[MAS-2000](mas-2000-runtime.md)、[MAS-3000](mas-3000-protocol-sdk.md)、[标准索引](README.md)。
- RBIC：[1200](rbic-1200-operation.md)、[2200](rbic-2200-mandate.md)、[4000](rbic-4000-execution.md)。
- 现有文档：[README](../../README.md)（用户配置与命令）、[命名规范](../naming.md)、[架构说明](../architecture.md)。

## 12. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §28、§37–41（Pack、命名、物理目录、CLI）及外部 Greenfield 规范 `08-ecosystem/02-config-pack-cli.md`、`08-ecosystem/01-provider-sdk.md`（manifest 部分）、`10-governance/01-decisions.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Manifest 字段与示例（package／provides／dependencies／contracts） | 采纳 | §2 |
| `publisher/component` 命名空间与 Operation ID 规则 | 采纳；官方组件 `mcbtodo/flow` 形式 | §2 |
| 安装管线（解析→锁定→信任／权限差异→staging→原子激活→回滚／drain） | 采纳 | §3 |
| 首版本地受信任目录安装、无公共 registry、无任意脚本 | 采纳 | §3 |
| 系统包管理器组件被引用而非重装 | 采纳 | §1、§3 |
| 配置优先级与安全上限不可覆盖、未知安全关键配置拒绝 | 采纳 | §4 |
| 凭据 secret reference | 采纳 | §4 |
| 锁定与 generation 原子激活／回滚 | 采纳 | §4 |
| 迁移显式、备份、schema_version 拒绝、运行中版本固定 | 采纳 | §5 |
| Doctor 范围与机器输出 | 采纳 | §5 |
| 卸载保留用户数据与证据；运行中引用版本保留 | 采纳 | §3、§7 |
| 公共 registry、依赖解析算法、GC、Profile 矩阵 | 延期，归属见 §10 | §10 |
| 现有 `~/.config/mcbtodo/` 与 `~/.mcbtodo/` 路径 | 作为当前实现基线；不硬编码，由 PathsBackend 解析 | §4 |
