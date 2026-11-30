> 项目来源记录。私有包 `originals/roadmap.txt` 的原始 SHA-256 为 `84dfc6980b52b21d77a2caf24a71841cbd751e9ec8d99e71319ce0eb70a41752`。公开版省略个人路径、主机标识和 URL 跟踪参数。

# **mcbtodo 架构审计与下一代产品重构方案**

## **一、首先给出整体判断**

我已经定位到你的 GitHub 仓库：[MCB-SMART-BOY/mcbtodo](https://github.com/MCB-SMART-BOY/mcbtodo)。

本次审查基于 `main` 分支的以下版本，而不是我们前几天讨论架构时的旧版本。

| 审查项                | 内容                                                                                                                           |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------- |
| 分支                 | `main`                                                                                                                       |
| Commit             | [`[a429008](https://github.com/MCB-SMART-BOY/mcbtodo/commit/a429008d03c11e425aaf3b9b6039a5a93baa5244)`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/a429008d03c11e425aaf3b9b6039a5a93baa5244) |
| 提交时间               | 2026 年 11 月 24 日 13:16（北京时间）                                                                                                 |
| 提交说明               | `feat: unify proposal decision commands`                                                                                     |
| Cargo workspace 成员 | 17 个                                                                                                                         |
| 审查方式               | GitHub 源码与架构文档静态审查                                                                                                           |

### **1.1 我不认为当前项目整体架构过于简单**

实际上，相比上一次讨论，项目已经增加了相当多的架构基础设施：

- Ports 与 Adapter。
- 独立 SQLite 存储。
- Codex Agent Adapter。
- Plugin 协议。
- Client 与 Protocol。
- Workflow 编译和执行。
- ScreenModel 与 Theme。
- 跨平台基础设施。
- Proposal 审批机制。
- 持久化工作流运行状态。

**真正的问题是：基础设施层的复杂度已经不低，但产品领域模型、工作流表达能力和用户交互能力还没有发展到与之匹配的程度。**

当前项目存在一种不平衡：你已经在建设一个比较严谨的执行基础设施，但使用者实际能够通过这个基础设施完成的事情还不够多。

这意味着下一轮不应该继续以增加 crate、trait、Provider 和协议为主要目标，而应该转向**产品语义、业务抽象和用户能力的重构**。

## **二、基于实际源码的架构问题诊断**

### **2.1 当前的工程结构**

当前项目已经形成以下主要模块：

重点重构区域

已有基础设施

逻辑职责示意图，不代表完整的 Cargo 依赖关系。

问题不在于没有分层，而在于分层之后，每个模块内部仍然存在职责过度集中的情况。

### **2.2 源码已经出现大型中心模块**

| 源码文件                              | 当前规模     |
| --------------------------------- | -------- |
| `tui/src/tui/mod.rs`              | 约 118 KB |
| `[application/src/lib.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/application/src/lib.rs)`          | 约 108 KB |
| `vault/src/persistence.rs`        | 约 84 KB  |
| `client/src/proposal.rs`          | 约 68 KB  |
| `daemon/src/[runtime.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/apps/mcbtodo-daemon/src/runtime.rs)`           | 约 62 KB  |
| `tui/src/tui/screen_model.rs`     | 约 55 KB  |
| `storage-sqlite/src/run_store.rs` | 约 49 KB  |
| `tui/src/tui/render.rs`           | 约 48 KB  |
| `execution/src/sandbox.rs`        | 约 44 KB  |

以上规模来自 GitHub 文件树，包含文件内部测试等内容，不能直接等同于生产代码复杂度。

文件大本身不是问题，但查看具体职责后，可以确认其中一些模块已经出现了进一步拆分的必要性。

例如：

- [`application/src/lib.rs`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/application/src/lib.rs) 同时承担项目创建、任务捕获、依赖图修改、提醒、周期任务、日历投影、Inbox 和大量查询逻辑。
- [`runtime.rs`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/apps/mcbtodo-daemon/src/runtime.rs) 同时负责调度、工作流状态推进、Worker 生命周期、Vault 刷新、执行结果提交与恢复。
- [`[tui/mod.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/mod.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/mod.rs) 已经接近 3000 行，集中处理状态、输入事件、命令、视图切换和交互流程。

这说明当前项目正在形成一种现象：

**在宏观上有很多 crate，在微观上却仍然依赖几个大型中心对象。**

增加更多 crate 不会自动解决这个问题。需要按照业务职责重新划分内部模块。

### **2.3 当前成熟度评估**

以下是根据本次静态审查给出的工程判断，满分为 10 分，不是实测跑分。

执行安全与故障恢复

8/10

基础设施与模块分层

7/10

存储一致性

7/10

Agent 扩展能力

5/10

日历与时间管理

5/10

待办事项领域模型

4/10

工作流表达能力

4/10

TUI 产品体验

4/10

项目知识与上下文管理

2/10

跨设备协作与同步

2/10

你不缺少进一步提高执行安全性的能力，而是需要提高系统的功能上限。

# **三、重新定义 mcbtodo 的产品定位**

如果只是开发待办事项工具，当前架构已经显得偏重；如果只是开发工作流引擎，当前领域模型又过于局限。

我建议将 mcbtodo 定义为：

> **Local-first, programmable personal workspace：本地优先、可编程、可自动化、支持 Agent 协作的个人工作管理系统。**

它不是简单把 Todoist、n8n 和 CodeGraph 的功能堆叠在一起，而应该有一个统一的工作模型。

四个核心子系统应该分别回答：

| 子系统                 | 解决的问题            |
| ------------------- | ---------------- |
| Task Management     | 我要做什么？           |
| Time Management     | 我什么时候做？          |
| Workflow Automation | 哪些事情可以自动完成？      |
| Context & Agent     | 系统如何理解我的工作并辅助决策？ |

这比将 mcbtodo 定义为「带 AI 的待办事项软件」拥有更清晰的架构目标。

# **四、与其他成熟产品之间的差距**

## **4.1 与 n8n 的差距**

n8n 真正值得参考的地方，不是它拥有多少第三方集成，而是其工作流表达模型。

它支持数据项处理、节点参数表达式、循环、等待与恢复、子工作流、错误处理等能力。


GitHub+3



| 能力       | mcbtodo 当前状态           | 下一步目标            |
| -------- | ---------------------- | ---------------- |
| DAG      | 已实现                    | 保留               |
| 条件分支     | 标量相等判断                 | 类型化表达式           |
| 数据传递     | Boolean、Integer、String | 结构化类型            |
| 脚本节点     | 已实现                    | 扩展为通用节点适配器       |
| Agent 节点 | 已实现                    | 上下文与工具调用模型       |
| 审批节点     | 已实现                    | 通用持久化暂停机制        |
| 循环       | DAG 禁止控制环              | 有界结构化循环          |
| 子工作流     | 已有 revision 间触发        | 真正的工作流调用         |
| 并行分支     | 已有多个 Worker 槽          | 同一 Run 的节点级并发    |
| 数据合并     | 固定前驱判断                 | 显式 Join 与 Merge  |
| 错误处理     | Failure 分支             | Retry、Catch、补偿策略 |
| 外部触发     | 已有时钟、完成事件等             | 通用 Event Trigger |
| 节点扩展     | 固定节点枚举                 | Node Registry    |
| 工作流编辑    | YAML 为主要定义形式           | TUI 结构化编辑器       |

mcbtodo 不需要复制 n8n 的全部集成生态，但工作流核心至少需要具备类似的可组合性。

## **4.2 与 CodeGraph 的差距**

这里暂时以 [codegraph-ai/CodeGraph](https://github.com/codegraph-ai/CodeGraph) 为参照。如果你指的是另一个同名项目，这部分对标需要相应调整。

CodeGraph 的核心价值是将源代码解析为具有语义的代码关系图，并为 Agent 提供符号、调用关系、项目文档和持久化上下文。


GitHub+1



mcbtodo 已有 WorkUnit 依赖图，但依赖图与知识图谱并不是同一种东西。

例如：

```
任务 A
  └── depends_on → 任务 B
```

这是任务执行依赖。

而项目上下文应该可以表达：

```
任务 A
  ├── relates_to → 研究论文
  ├── implements → GitHub Issue
  ├── modifies   → Rust module
  ├── produces   → 实验结果
  ├── verified_by → 测试报告
  └── depends_on → 任务 B
```

你目前缺少的是这种多关系、多实体的上下文管理能力。

## **4.3 与成熟待办工具的差距**

建议认真研究 Taskwarrior 的过滤器、自定义报表和任务属性模型。它的重要设计特点是将任务数据与展示方式分离，同一批任务可以通过不同的查询、排序、过滤和报表呈现。


Taskwarrior+3



这是 mcbtodo 目前特别缺乏的抽象。

你已经实现 Month、Week、Day、Agenda、Outline、Graph、Timeline、Workflow、Inbox 九种视图，但仍然缺少一个足够强大的任务查询层来支撑灵活的用户自定义工作视图。

# **五、最重要的重构：领域模型 Domain 2.0**

## **5.1 当前领域模型过于刚性**

查看 [`[domain/src/lib.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/domain/src/lib.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/domain/src/lib.rs)，当前主要存在以下实体：

```
Project
Task
WorkUnit
InboxEntry
CalendarEvent
TimeBlock
```

当前任务层次基本是：

源码中，`Task` 必须拥有 `project_id`，`WorkUnit` 必须拥有 `project_id` 和 `parent_task_id`。

同时：

- Task 拥有状态、优先级、活动期、Deadline、周期规则。
- WorkUnit 拥有状态、优先级、依赖关系、预计时间、时间块、工作流绑定和 Evidence。
- Task 与 WorkUnit 都存在可以表达工作状态的属性。
- 但两者能够使用的功能并不对称。

这会带来非常明显的产品问题。

假设我仅仅想记录：

```
明天去取快递
```

我不应该先创建一个 Project，再创建 Task，再考虑它是否需要 WorkUnit。

但如果是：

```
完成 FERRUM 论文实验
    实现实验框架
        构造 benchmark
        执行实验
        分析结果
    撰写论文
        Related Work
        Methodology
        Evaluation
```

当前固定三层结构又显得不够灵活。

### **5.2 建议使用统一的 WorkItem**

将 Task 与 WorkUnit 的公共业务语义统一为 `WorkItem`，但不要把所有领域实体都强行统一。

建议保留独立的 Project、Goal、CalendarEvent、Workflow 等聚合。

```
pub struct WorkItem {
    pub id: WorkItemId,
    pub title: String,

    pub project: Option<ProjectId>,
    pub parent: Option<WorkItemId>,

    pub kind: WorkItemKind,
    pub status: WorkStatus,
    pub priority: Priority,

    pub tags: Vec<TagId>,
    pub schedule: WorkSchedule,
    pub estimate: Option<Duration>,

    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

其中 `WorkItemKind` 用于描述工作语义，而不是固定层级。

```
pub enum WorkItemKind {
    Task,
    Milestone,
    Deliverable,
    ChecklistItem,
}
```

建议采用如下关系结构：

这样可以实现：

- 不属于任何 Project 的独立任务。
- 任意合理深度的子任务。
- 跨项目依赖。
- 任意可执行 WorkItem 绑定 Workflow。
- 任意适用 WorkItem 绑定 Focus Session、时间块和 Evidence。
- 普通待办事项不需要额外创建 WorkUnit。

这里的核心是**消除人为固定的业务层次，而不是消除所有实体之间的差异**。

Project 仍然有自己的生命周期、目标、成员与时间范围。CalendarEvent 仍然是独立的时间对象。

## **5.3 重新设计任务状态机**

当前 `TaskStatus` 包含：

```
Todo
InProgress
WaitingReview
Completed
Cancelled
Archived
```

建议重新区分：

1. 用户工作状态。
2. 依赖计算状态。
3. 时间状态。
4. 归档状态。
5. 自动化执行状态。

不要将所有状态都塞进同一个枚举。

```
pub enum WorkStatus {
    Todo,
    InProgress,
    Waiting,
    InReview,
    Done,
    Cancelled,
}
```

另外定义派生状态：

```
pub struct WorkReadiness {
    pub dependency_blocked: bool,
    pub scheduled_for_future: bool,
    pub overdue: bool,
    pub actionable: bool,
}
```

例如，一个任务可以同时是：

```
Status: InProgress
Blocked: true
Overdue: true
```

如果将 `Blocked`、`Overdue` 都放进 `WorkStatus`，这些信息就无法自然共存。

#### **推荐的核心任务状态机**

示意主要状态转换；实际还需定义重新打开、跳过审核、取消等合法转换。

尤其应该支持：

- 完成和重新打开任务。
- 用户主动暂停。
- 等待外部事项。
- 审核。
- 取消与恢复。
- 批量状态修改。
- 父子任务进度计算。
- 可配置的父任务完成规则。
- 完成事件审计。

## **5.4 为任务功能建立完整的业务服务**

不要再把全部业务继续塞进 `VaultCommands`。

建议将 Application 拆分为：

```
application/
├── work/
│   ├── commands.rs
│   ├── queries.rs
│   ├── lifecycle.rs
│   ├── hierarchy.rs
│   └── dependencies.rs
├── projects/
├── inbox/
├── scheduling/
├── calendar/
├── recurrence/
├── focus/
├── reminders/
├── workflow/
├── proposals/
├── artifacts/
└── search/
```

每个模块拥有自己的业务操作、查询、验证和测试。

其中任务子系统至少应该提供以下完整能力：

| 功能                      | 优先级 |
| ----------------------- | --- |
| 独立任务与快速创建               | P0  |
| 完成、重新打开、取消              | P0  |
| 标题、正文、属性的直接编辑           | P0  |
| 任意层次的子任务                | P0  |
| 多选与批量修改                 | P0  |
| 删除、软删除与恢复               | P0  |
| 移动任务与重新排序               | P0  |
| 今日、下一步、逾期视图             | P0  |
| 标签、优先级、项目筛选             | P0  |
| 周期任务与单次例外               | P1  |
| 任务模板                    | P1  |
| 自定义字段                   | P1  |
| 自定义保存视图                 | P1  |
| 任务历史与撤销                 | P1  |
| Milestone 和 Deliverable | P1  |
| 项目进度与负载分析               | P2  |

这些功能对日用体验的贡献，会远远高于再增加三个 Provider Adapter。

# **六、建立统一的查询系统 Query Engine**

这是目前最值得补充、但此前架构方案中没有充分讨论的抽象。

## **6.1 为什么需要 Query Engine**

当前源码中存在：

```
project_calendar(...)
project_outline(...)
project_inbox(...)
project_work_unit_graph(...)
```

以及：

```
VaultQueries::list_projects(...)
VaultQueries::list_tasks(...)
VaultQueries::list_work_units(...)
VaultQueries::calendar(...)
```

这些查询和投影是合理的起点，但如果以后每增加一个视图，就要新增一整套查询函数，维护成本将持续提高。

例如：

```
今天必须完成的任务
本周 FERRUM 项目中的高优先级任务
尚未被安排时间的任务
所有等待审核的任务
预计耗时小于30分钟的可执行任务
被其他任务阻塞的所有研究任务
```

这些本质上应该是同一个查询系统的不同表达式。

## **6.2 建议引入 Query AST**

```
pub enum Predicate {
    Status(WorkStatus),
    Priority(Priority),
    Project(ProjectId),
    Tag(TagId),
    Deadline(DatePredicate),
    Scheduled(DatePredicate),
    Blocked(bool),
    Estimate(DurationPredicate),

    And(Vec<Predicate>),
    Or(Vec<Predicate>),
    Not(Box<Predicate>),
}
```

然后定义查询对象：

```
pub struct WorkQuery {
    pub filter: Predicate,
    pub sort: Vec<SortRule>,
    pub group_by: Option<GroupRule>,
    pub limit: Option<usize>,
}
```

用户可以通过 CLI、TUI 或配置文件表达：

```
status != done
and project = "FERRUM"
and priority >= high
and blocked = false
```

进一步可以提供：

```
mcbtodo query 'due <= today and status != done'
```

或者在 TUI 中：

```
:filter project:FERRUM priority:high
:sort deadline
:group status
```

## **6.3 Saved Views**

在查询系统基础上，视图就可以成为用户自定义资源。

```
[[views]]
id = "next-actions"
name = "Next Actions"
filter = "status = todo and blocked = false"
sort = ["priority desc", "deadline asc"]
layout = "list"

[[views]]
id = "research"
name = "Research"
filter = "tag = research and status != done"
group_by = "project"
layout = "board"
```

同一个查询可以使用不同的渲染方式：

**List**

任务清单

**Board**

Kanban 看板

**Calendar**

日历投影

**Timeline**

项目时间线

这意味着视图不再直接等于业务模块。

```
Query
  ↓
Read Model
  ↓
View Specification
  ↓
Renderer
```

这是一个能够明显提高系统扩展能力的设计。

# **七、重构时间管理系统**

当前已有 `DateSpan`、`DateTimeSpan`、`Deadline`、`TimeBlock` 以及周期规则，而且对时区和夏令时的处理相当认真。这些实现值得保留。

真正需要扩展的是业务层如何理解时间。

## **7.1 时间不能只有开始和结束**

建议正式区分以下时间语义：

| 类型              | 含义       | 示例            |
| --------------- | -------- | ------------- |
| Active Period   | 工作有效期间   | 9月至12月进行科研实习  |
| Scheduled Date  | 计划执行日期   | 周五修改论文        |
| Scheduled Start | 计划开始时刻   | 周五14:00开始     |
| Deadline        | 最晚完成时间   | 周日23:59前提交    |
| Time Block      | 保留给工作的时间 | 周五14:00–16:00 |
| Event           | 已确定的活动   | 周五15:00组会     |
| Reminder        | 通知触发时间   | 提交前24小时提醒     |
| Estimate        | 预计耗时     | 需要4小时         |
| Actual Duration | 实际耗时     | 已专注2小时        |
| Recurrence      | 重复规则     | 每周日学习 Rust    |

当前部分概念已经存在，不需要重新实现，而是应该统一它们的关系。

## **7.2 建立 Scheduling Service**

```
pub trait SchedulingService {
    fn availability(
        &self,
        query: AvailabilityQuery,
    ) -> Result<Availability>;

    fn find_slots(
        &self,
        request: SlotRequest,
    ) -> Result<Vec<TimeSlot>>;

    fn preview_schedule(
        &self,
        request: ScheduleRequest,
    ) -> Result<ScheduleProposal>;
}
```

注意这里需要处理的不只是日历展示，而是实际的时间分配问题。

例如：

```
任务：
    完成实验分析

Deadline：
    周五18:00

预计耗时：
    6小时

已完成：
    2小时

剩余：
    4小时

约束：
    每次至少连续1小时
    不与课程冲突
    不占用睡眠时间
```

系统应该能够根据当前日历生成建议：

#### **自动时间安排示例**

假设需要在周五前分配剩余4小时工作量。

建议时间块

已有活动

这里甚至不一定需要 Agent。

常规的可用时间查询、约束检查、Deadline 排序和基础任务分配，都可以通过确定性算法完成。Agent 只参与更复杂的优先级判断和用户偏好理解。

## **7.3 建立独立的 TimeBlock 实体**

目前 `WorkUnit` 中包含：

```
pub time_blocks: Vec<TimeBlock>
```

建议未来将 TimeBlock 提升为独立实体：

```
pub struct TimeBlock {
    pub id: TimeBlockId,
    pub target: Option<WorkItemId>,
    pub span: DateTimeSpan,
    pub availability: Availability,
    pub source: SchedulingSource,
}
```

这样可以支持直接拖动或重新安排时间块、一个任务多次分配时间、取消某次安排、独立审计以及周期时间块。

# **八、工作流引擎需要真正的架构升级**

这是第二个应该进行大规模重构的地方。

## **8.1 当前 Workflow 的实际限制**

在 [`[workflow/src/definition.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/definition.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/definition.rs) 中，节点目前主要是：

```
enum Node {
    Action { ... },
    Script { ... },
    Condition { ... },
    Approval {},
    Agent { ... },
}
```

内建 Action 只有：

```
enum Action {
    ReportCreate,
    TaskCreate,
}
```

数据类型则是：

```
enum Scalar {
    Boolean(bool),
    Integer(i64),
    String(String),
}
```

在 [`[workflow/src/compile.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/compile.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/compile.rs) 中会建立拓扑排序并拒绝控制环。

在 [`[workflow/src/traverse.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/traverse.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/workflow/src/traverse.rs) 中，执行推进依赖：

```
self.plan.order.get(self.steps.len())
```

而节点访问记录基于：

```
BTreeMap<&str, Visit>
```

这意味着当前引擎本质上是：

**具有类型检查、审批、持久化记录和故障恢复能力的静态 DAG 顺序遍历执行器。**

它已经不是简单脚本运行器，但还不足以成为通用的工作流引擎。

## **8.2 建立 Workflow IR**

我建议借鉴编译器的设计，而不是直接解释 YAML 中的 Node。

```
Workflow YAML / TUI Editor
             ↓
         Parse / AST
             ↓
       Semantic Analysis
             ↓
       Typed Workflow IR
             ↓
         Execution Plan
             ↓
        Durable Runtime
```

现有的 `Definition`、`compile`、`ExecutionPlan` 和 `RevisionStore` 已经提供了基础。下一步应该明确并扩展这些层次，而不是推翻它们。

目标结构：

```
workflow/
├── syntax/
│   ├── v1.rs
│   └── v2.rs
├── ir/
├── types/
├── expressions/
├── compiler/
├── validation/
├── registry/
├── simulation/
└── execution/
```

编译器应该负责：

- 节点存在性检查。
- 数据端口类型检查。
- 控制流检查。
- 表达式类型检查。
- 权限需求分析。
- 副作用识别。
- 循环边界检查。
- 子工作流引用检查。
- 生成不可变的执行计划。

## **8.3 引入结构化 Value System**

当前 `Scalar` 不足以表达真实任务数据。

建议扩展到：

```
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    String(String),

    Date(NaiveDate),
    DateTime(DateTime<Utc>),
    Duration(Duration),

    List(Vec<Value>),
    Record(BTreeMap<String, Value>),

    EntityRef(EntityRef),
    ArtifactRef(ArtifactRef),
}
```

配套类型系统：

```
pub enum ValueType {
    Null,
    Bool,
    Int,
    String,
    Date,
    DateTime,
    Duration,

    List(Box<ValueType>),
    Record(RecordSchema),
    Optional(Box<ValueType>),

    EntityRef(EntityKind),
    ArtifactRef,
}
```

例如，查询任务节点就可以输出：

```
List<WorkItemRef>
```

而不是必须把所有任务序列化为 String，再通过脚本解析。

必须同时建立：

- Schema 校验。
- 最大数据大小。
- 最大递归深度。
- 列表元素数量限制。
- 数据序列化规范。
- 敏感字段标记。
- Artifact 引用机制。

大型文件和执行产物不应直接塞入普通节点输出。

## **8.4 Node Registry：节点类型不应该继续硬编码**

现在增加一种新的 Action，需要修改核心枚举、编译逻辑和运行逻辑。

建议让普通可执行节点通过版本化节点描述符注册。

```
pub struct NodeDescriptor {
    pub id: NodeTypeId,
    pub version: NodeVersion,

    pub inputs: PortSchema,
    pub outputs: PortSchema,

    pub config_schema: ConfigSchema,
    pub capabilities: CapabilitySet,

    pub effects: EffectSet,
}
```

```
pub trait NodeExecutor: Send + Sync {
    fn descriptor(&self) -> &NodeDescriptor;

    fn execute(
        &self,
        input: NodeInput,
        context: ExecutionContext,
    ) -> Result<NodeResult, ExecutionError>;
}
```

这样可以增加：

```
work.query
work.create
work.update
work.complete
work.assign

calendar.query
calendar.find_slot
calendar.create_event

focus.start
focus.report

artifact.create
artifact.read

notification.send

http.request
file.read
git.status
github.issue.list

agent.analyze
agent.plan
agent.propose
```

但是 `If`、`Join`、`Loop`、`Wait` 等控制结构应继续由编译器和 Runtime 掌握核心语义，而不是任意第三方插件自行定义执行规则。

## **8.5 为工作流引入表达式系统**

目前 Condition 主要支持标量相等。

建议支持：

```
task.priority == "high"

task.deadline < now()

count(tasks) > 0

all(results, result.success)

task.remaining_minutes <= 30
```

第一版表达式语言应保持：

- 无外部副作用。
- 无任意进程执行。
- 有明确类型。
- 有执行预算。
- 可序列化与重放。
- 可静态检查。

可以研究 CEL（Common Expression Language）或其他受限表达式求值器的设计思想。

不建议在 Workflow 表达式中直接开放任意 JavaScript、Python 或 Shell 执行。真正的脚本执行继续由受控 Script 节点承担。

## **8.6 从固定遍历升级到节点实例调度**

当前 `RunSummary` 中存在：

```
current_node: Option<String>
step_count: u32
```

对顺序 DAG 执行足够，但未来无法自然表示：

```
Node A：Running
Node B：Running
Node C：WaitingApproval
Node D：Ready
```

建议引入：

```
pub struct NodeInstance {
    pub id: NodeInstanceId,
    pub run_id: RunId,
    pub node_id: NodeId,
    pub invocation_path: InvocationPath,
    pub state: NodeState,
}
```

每次节点调用拥有独立的 `NodeInstanceId`。

每个节点实例可以有多个 Attempt：

```
WorkflowRun
  ├── NodeInstance A
  │      ├── Attempt 1
  │      └── Attempt 2
  ├── NodeInstance B
  └── NodeInstance C
```

建议节点状态：

```
pub enum NodeState {
    Pending,
    Ready,
    Claimed,
    Running,
    Waiting,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
    OutcomeUnknown,
}
```

保留当前 Attempt 的持久化 release fence、epoch、幂等提交和 `OutcomeUnknown` 机制。

这些是现有项目的重要资产，不能因为引入并发就放弃。

## **8.7 支持更丰富的控制结构**

#### **目标工作流执行能力**

优先增加以下控制能力：

| 控制结构          | 作用        |
| ------------- | --------- |
| If / Switch   | 多条件分支     |
| Map / ForEach | 处理任务集合    |
| Join          | 等待多个分支    |
| Merge         | 合并不同分支的数据 |
| Wait          | 等待时间或外部事件 |
| CallWorkflow  | 调用子工作流    |
| Retry         | 按策略重试     |
| Catch         | 错误处理      |
| Approval      | 人工审核      |
| EmitEvent     | 发布业务事件    |
| Return        | 返回子工作流结果  |

不建议直接允许任意控制环。优先使用结构化、可限制迭代次数的循环，保留工作流编译阶段的可分析性。

## **8.8 引入副作用类型系统**

这一点可以成为 mcbtodo 区别于普通自动化工具的设计特色。

```
pub enum Effect {
    Pure,
    WorkspaceRead,
    WorkspaceWrite,
    NetworkRead,
    NetworkWrite,
    ProcessExecution,
    UserNotification,
}
```

节点需要声明可能产生的副作用。

编译阶段就可以检查：

```
Agent Plan
    ↓
Workspace Write
```

是否缺少必要审批。

执行阶段再次检查真实能力和用户权限。

不过，静态 Effect 声明只是分析依据，不是安全证明。实际文件系统、网络访问和进程执行仍然需要由宿主安全边界约束。

# **九、建立真正的事件驱动架构**

当前项目已经存在 `CompletionEventStore`、完成事件触发、周期触发等机制。

但目前最主要的业务事件还是 WorkUnit 完成。

建议将其推广为通用 Domain Event。

## **9.1 Domain Events**

```
pub enum DomainEvent {
    WorkItemCreated(WorkItemCreated),
    WorkItemUpdated(WorkItemUpdated),
    WorkItemCompleted(WorkItemCompleted),
    WorkItemReopened(WorkItemReopened),

    DeadlineChanged(DeadlineChanged),
    WorkItemOverdue(WorkItemOverdue),

    TimeBlockCreated(TimeBlockCreated),
    FocusSessionEnded(FocusSessionEnded),

    WorkflowSucceeded(WorkflowSucceeded),
    WorkflowFailed(WorkflowFailed),

    ProposalApproved(ProposalApproved),
    ProposalRejected(ProposalRejected),
}
```

统一事件封装：

```
pub struct EventEnvelope<T> {
    pub event_id: EventId,
    pub origin_device: DeviceId,
    pub occurred_at: DateTime<Utc>,
    pub correlation_id: CorrelationId,
    pub causation_id: Option<EventId>,
    pub payload: T,
}
```

## **9.2 Event Router**

```
Domain Event
    ↓
Durable Event Journal
    ↓
Event Router
    ├── Workflow Trigger
    ├── Notification
    ├── Search Index
    ├── Statistics Projection
    ├── Audit History
    └── Future Sync Adapter
```

例如：

```
TaskCompleted
    ├── 更新项目进度
    ├── 解除后继任务阻塞
    ├── 更新每日完成统计
    ├── 触发后续自动化
    └── 更新 Agent 上下文
```

这些功能不应该分别硬编码在 `complete_work_unit()` 中。

## **9.3 通用触发器**

未来工作流应支持：

```
pub enum Trigger {
    Manual,
    Schedule(ScheduleRule),
    DomainEvent(EventFilter),
    Filesystem(FileEventFilter),
    Webhook(WebhookSpec),
    WorkflowResult(WorkflowFilter),
}
```

这样你可以实现：

- 每天早上自动整理今日任务。
- 任务逾期时自动生成调整建议。
- GitHub Issue 关闭时提示完成对应任务。
- 论文文件修改后自动更新项目资料。
- 专注计时结束后自动记录工作日志。
- 每周自动生成学习总结。

同时必须处理事件循环、重复触发、去重、重放和最大递归触发深度。

不需要为了事件驱动架构引入 Kafka、RabbitMQ 或 Redis。当前单机产品完全可以基于 SQLite 持久化事件日志和进程内事件分发实现。

也不建议立即将整个系统改成 Event Sourcing。继续以 Markdown Vault 为工作对象的权威数据来源，以事件日志记录已提交事实即可。需要解决的是 Vault 写入与事件持久化之间的恢复一致性，不能假定二者天然具有同一个数据库事务。

# **十、构建统一的关系图与项目上下文系统**

## **10.1 不要将所有 Graph 混在一起**

当前存在 WorkUnit TaskGraph、Workflow Graph 等概念。

未来应当明确区分三种图。

**Dependency Graph**

表达工作先后关系、阻塞、拓扑排序、关键路径。通常需要保持无环。

**Workflow Graph**

表达执行控制流、数据流、条件分支、并行与节点调用。

**Context Graph**

表达工作与文件、研究资料、代码、Issue、报告之间的多种语义关系，可以存在环。

三者可以共享图算法和索引基础设施，但不能共享同一套业务不变量。

## **10.2 Context Graph 数据模型**

```
pub struct EntityRef {
    pub kind: EntityKind,
    pub id: EntityId,
}
```

```
pub enum RelationKind {
    DependsOn,
    RelatesTo,
    Implements,
    References,
    Produces,
    Verifies,
    DerivedFrom,
    Supersedes,
}
```

```
pub struct Relation {
    pub id: RelationId,
    pub source: EntityRef,
    pub target: EntityRef,
    pub kind: RelationKind,
    pub provenance: RelationProvenance,
}
```

可关联的实体：

```
WorkItem
Project
Goal
Document
Note
Workflow
WorkflowRun
Artifact
ExternalResource
Repository
GitHubIssue
CodeSymbol
```

建议把 Markdown 文档、GitHub、代码索引、研究资料分别通过 Context Provider 接入。

## **10.3 不要自己重新实现 CodeGraph**

你完全可以设计：

```
pub trait ContextProvider {
    fn search(
        &self,
        query: ContextQuery,
    ) -> Result<Vec<ContextItem>>;

    fn resolve(
        &self,
        reference: &EntityRef,
    ) -> Result<ContextItem>;
}
```

然后逐步提供：

```
MarkdownContextProvider
GitContextProvider
GitHubContextProvider
CodeGraphContextProvider
McpContextProvider
```

其中代码符号解析、调用图构建可以交给已有成熟工具。

mcbtodo 自己应该专注于：

**如何把外部上下文与当前的任务、时间安排、工作流及 Agent 执行关联起来。**

# **十一、Agent 系统需要从调用接口升级为工作协作系统**

## **11.1 当前 Agent 实际具备什么**

当前代码已经有：

```
AgentProvider
AgentRequest
AgentResult
ProviderMetadata
AgentExecutionContext
AgentPolicy
Codex Adapter
Unix Socket Adapter
Stdio Plugin Adapter
```

这部分相较于旧版已经进步很多。

但在 [`[ports/src/lib.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/ports/src/lib.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/ports/src/lib.rs) 中，Agent 请求本质上仍然是：

```
pub struct AgentRequest {
    pub capability: String,
    pub revision: String,
    pub inputs: BTreeMap<String, Scalar>,
}
```

而 [`[execution/src/agent.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/execution/src/agent.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/execution/src/agent.rs) 中，通过 `AgentBackend` 的枚举匹配选择 Unix Socket、Codex 或 Stdio Plugin。

所以它当前主要还是：

```
输入几个参数
    ↓
调用指定能力
    ↓
获得结构化结果
```

这是 Agent Invocation，不是完整的 Agent Workspace。

## **11.2 建立 Agent Job**

建议支持具有明确任务目标、上下文和结果约束的 Agent Job。

```
pub struct AgentJob {
    pub id: AgentJobId,
    pub objective: Objective,
    pub context: ContextSnapshot,

    pub allowed_tools: ToolPolicy,
    pub budget: ExecutionBudget,

    pub expected_output: OutputContract,
    pub approval_policy: ApprovalPolicy,
}
```

Agent Job 可以绑定：

- Project。
- WorkItem。
- Workflow Run。
- 用户查询。
- 指定文档。
- Git Repository。

并且支持独立的生命周期和审计记录。

## **11.3 Context Assembly**

Agent 不应该每次都接收完整 Vault。

建立：

```
Agent Objective
    ↓
Context Query
    ↓
Relevant WorkItems
    ↓
Related Documents
    ↓
Project Graph
    ↓
Context Budget
    ↓
ContextSnapshot
```

例如用户要求：

> 根据当前科研进度安排下周实验任务。

系统应该向 Agent 提供相关项目的当前任务、Deadline、剩余工作量、实验产物及可用日历时间，而不是将全部个人文件发送给模型。

## **11.4 将 Proposal 提升为独立业务域**

当前 [`[client/src/proposal.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/client/src/proposal.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/client/src/proposal.rs) 包含提案数据、验证、审批、持久化和应用逻辑。

这实际上已经是一个独立业务域，不应该长期属于 Client 实现。

建议迁移：

```
application/proposals/
```

或者在规模充分增长时建立：

```
crates/proposal/
```

让普通用户、Agent、MCP、Workflow 都能够产生统一的变更提案。

```
pub struct ChangeSet {
    pub id: ChangeSetId,
    pub source: ChangeSource,
    pub expected_revisions: RevisionSet,
    pub operations: Vec<Operation>,
}
```

可以形成：

```
Agent 生成变更
    ↓
ChangeSet
    ↓
Validate
    ↓
Preview Diff
    ↓
用户审批
    ↓
Apply
    ↓
Domain Events
```

当前已有的 revision 校验、提案预览、确认命令统一等实现，应作为这个系统的基础。

对于跨文件变更，必须明确哪些操作能够原子提交，哪些只能通过 journal 和恢复协议协调完成。

## **11.5 Agent 的适合应用场景**

| Agent 能力            | 对 mcbtodo 的价值 |
| ------------------- | ------------- |
| Task Decomposition  | 将大型目标拆解为可执行任务 |
| Daily Planning      | 制定每日计划        |
| Weekly Review       | 分析本周完成情况      |
| Dependency Analysis | 发现潜在任务依赖      |
| Research Assistant  | 整理项目研究资料      |
| Code Context        | 关联代码和 Issue   |
| Workflow Authoring  | 生成工作流草稿       |
| Schedule Revision   | 建议调整任务时间      |
| Risk Detection      | 识别可能无法按时完成的任务 |

Agent 应当成为所有业务能力的调用者，而不是每一项业务内部都分别嵌入 AI。

# **十二、TUI 需要产品级重构，而不只是更换主题**

## **12.1 当前 TUI 的问题**

当前源码已经具备：

- `ScreenModel`
- `Theme`
- `ScreenData`
- 可配置 Keymap。
- 多种终端尺寸的渲染测试。
- 高对比度和单色模式。
- 多视图、搜索、命令和 Overlay。

因此不能再说当前 TUI 没有视觉系统。

真正的问题是交互模型仍然偏向于一系列彼此切换的独立页面。

在 [`[tui/mod.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/mod.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/mod.rs) 中，统一的 `State` 包含日期、当前 View、Overlay、选中对象、Graph、Proposal、Workflow 和 Keymap 等状态。

与此同时，输入由大型的 `State::handle()` 分发。

这很容易在增加更多视图、操作和模式以后形成组合复杂度。

## **12.2 从 View Switching 升级为 Workspace Layout**

你之前提出以日历为首页，同时保留 Helix 风格的模态交互和 Space Mode。这个方向值得继续发展。

但我建议不再让日历、任务列表、项目详情只能作为完全独立的页面存在，而是建立 Pane Workspace。

下面是我建议的新首页概念原型。

**mcbtodo**

\~/workspace

● Online

NOR

Today

Calendar

Projects

Automation

November 2026

‹  ›

TODAY · 3 / 7 completed

Focus 2h 15m · Remaining 3h

Tue, Nov 24

AGENDA

09:00 — 10:30

Systems lecture

14:00 — 16:00

Research

NEXT ACTIONS

› Run benchmark

○ Read paper

○ Review results

! 1 overdue

SPC

Actions

/

Search

Enter

Open

Asia/Shanghai

日历首页设计原型，非当前项目截图。以双栏工作区同时展示时间和下一步任务。

核心变化：

- 日历是主面板。
- 右侧显示当前日期的任务、活动和状态。
- 选中对象后可以打开详情面板。
- 视图共享当前焦点和选择状态。
- 面板能够按快捷键关闭、打开和重新组织。

## **12.3 任务工作区**

mcbtodo / Tasks

NOR

WORKSPACE

Inbox

4

Today

7

Upcoming

18

Next

12

Waiting

3

PROJECTS

FERRUM

mcbtodo

CodeFlow

Today

7 items

HIGH PRIORITY

› Run benchmark

FERRUM · 2h · 16:00

○ Review experiment

FERRUM · 45m

NORMAL

○ Refactor workflow IR

○ Read CSAPP

✓ Write weekly notes

⊘ 1 blocked task

a

Add

x

Done

v

Select

SPC

Actions

这里不需要用户打开外部编辑器才能完成所有基本修改。

`e` 可以继续保留编辑 Markdown 源文件的能力，但常规修改应该在 TUI 中直接完成。

## **12.4 工作流工作区**

mcbtodo / Workflow

EDIT

Weekly Research Review

INSPECTOR

Agent analyze

PROVIDER

codex

INPUT

tasks: List

OUTPUT

review: Record

PERMISSIONS

workspace.read

TIMEOUT

120 seconds

a

Node

e

Edit

r

Run

Valid graph

不必在终端中强行实现 n8n 那样的自由画布。可以先实现基于拓扑结构布局的节点图、节点选择器、Inspector、端口连接编辑和运行状态显示。

这是非常适合 TUI 的工作流交互形式。

## **12.5 建立统一 Command Registry**

目前已有 Keymap，但源码中的 `BTreeMap<Action, char>` 主要支持单字符映射，部分上下文和操作仍然由固定键处理。

要真正实现 Helix 风格，建议建立：

```
pub struct CommandDescriptor {
    pub id: CommandId,
    pub title: String,
    pub description: String,

    pub contexts: ContextSet,
    pub modes: ModeSet,
    pub arguments: ArgumentSchema,
}
```

例如：

```
work.complete
work.create
work.reopen
work.move
work.set_priority

view.calendar.month
view.calendar.week
view.task.board

pane.focus.left
pane.focus.right
pane.split

workflow.run
workflow.add_node
workflow.inspect
```

然后所有交互入口共享同一个命令系统：

```
Keymap
Command Palette
Space Menu
Context Menu
Command Line
        ↓
Command Registry
        ↓
Application Command
```

避免：

```
快捷键调用一套逻辑
命令模式调用另一套逻辑
MCP 再实现第三套逻辑
```

## **12.6 真正的 Modal Keymap**

建议支持：

```
pub enum Mode {
    Normal,
    Select,
    Insert,
    Command,
}
```

Overlay、Picker 和各种表单属于交互组件状态，不需要全部提升为全局 Mode。

参考配置：

```
[keys.normal]
h = "navigation.left"
j = "navigation.down"
k = "navigation.up"
l = "navigation.right"

v = "mode.select"
i = "mode.insert"

":" = "command.open"
"/" = "picker.search"
space = "menu.space"

[keys.normal.space]
c = "menu.create"
u = "menu.views"
p = "menu.projects"
w = "menu.workflow"
t = "menu.time"
g = "menu.graph"
```

并支持真正的按键序列、上下文覆盖、冲突检查和动态帮助。

下面是一个可交互的 Space 菜单结构示例。

Space

cCreate

uViews

pProjects

wWorkflow

tTime

gGraph

点击任意菜单项，查看下一层按键提示。

实际实现时，这些提示需要从 Command Registry 和 Keymap 自动生成，而不是单独硬编码帮助文本。

## **12.7 TUI 内部架构**

建议使用类似 Elm Architecture 的单向数据流思想，不需要引入额外框架。

```
Terminal Event
      ↓
Input Resolver
      ↓
UiMessage
      ↓
Reducer / Update
      ├── New UiState
      └── Effect
              ↓
       Application Client
              ↓
          UiMessage
```

可以表达为：

```
fn update(
    state: &mut AppState,
    message: Message,
) -> Vec<Effect>;
```

真正的 I/O 在 Effect Runner 中执行。

Renderer 只处理 `ScreenModel`。

建议目录：

```
tui/
├── app/
│   ├── state.rs
│   ├── message.rs
│   ├── update.rs
│   └── effects.rs
├── input/
│   ├── modes.rs
│   ├── keymap.rs
│   └── resolver.rs
├── commands/
├── workspace/
│   ├── panes.rs
│   ├── layout.rs
│   └── navigation.rs
├── components/
│   ├── list.rs
│   ├── table.rs
│   ├── tree.rs
│   ├── picker.rs
│   ├── form.rs
│   ├── dialog.rs
│   ├── statusline.rs
│   └── graph.rs
├── screens/
│   ├── dashboard/
│   ├── calendar/
│   ├── tasks/
│   ├── projects/
│   ├── workflows/
│   └── agents/
└── theme/
```

应重点建立可复用的列表、表格、树、表单、模态窗口、搜索选择器、Inspector 和状态栏组件。

否则每个新页面都会重新发明同一种交互。

# **十三、存储系统应该进一步演进，但不应该放弃 Markdown Vault**

## **13.1 当前 Vault 的局限**

查看 [`[vault/src/lib.rs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/vault/src/lib.rs)`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/vault/src/lib.rs)，`Vault` 持有多个实体映射、TaskGraph 和 Revision Map。

`Vault::load()` 根据目录结构扫描和解析 Markdown，构建验证后的 Vault。

这一方式对小型个人数据完全合理，也有利于一致性检查。

但随着项目规模扩大，需要考虑：

- 大量文件的增量加载。
- 修改单个文件时避免不必要的全量计算。
- 全文搜索。
- 跨实体查询。
- 上下文关系索引。
- 大量历史数据。
- 用户自定义视图。

现有缓存和 VaultWatcher 可以继续使用，但需要为更大的工作负载设计增量索引。

## **13.2 建立 Workspace Index**

```
Markdown Vault
      ↓
Document Parser
      ↓
Semantic Validation
      ↓
Workspace Index
      ├── WorkItem Index
      ├── Relation Index
      ├── Calendar Index
      ├── Tag Index
      ├── Full-text Search
      └── Revision Index
```

SQLite 可以承担可重建查询索引，例如 FTS5 全文搜索。

建议区分不同的数据所有权：

| 数据                      | 权威存储           |
| ----------------------- | -------------- |
| Task、Project、Note 等用户内容 | Markdown Vault |
| 查询索引                    | 可重建 SQLite     |
| Workflow Runtime        | 持久化 SQLite     |
| Agent Run               | 持久化运行记录        |
| Event Journal           | 持久化事件日志        |
| Artifacts               | 内容寻址存储或现有受控存储  |
| Credentials             | 独立安全存储         |
| UI 临时状态                 | 本地配置或缓存        |

当前 `vault` 模块直接重新导出 SQLite completion journal 的类型，这也是一个值得进一步审查的边界。完成事件存储相关的业务类型和契约应该尽量与具体 SQLite 实现分离。

## **13.3 不建议现在迁移至复杂数据库**

现阶段没有必要因为追求更成熟的产品架构而更换 SQLite。

也不建议立刻引入：

- PostgreSQL Server。
- Neo4j。
- Redis。
- 独立向量数据库。
- 分布式消息队列。

这些会使本地工具的安装、运行与调试复杂度大幅增加。

当前 SQLite、Markdown、Rust 内存数据结构足以支撑相当丰富的个人工作管理功能。

# **十四、建立统一的资源调度与执行 Runtime**

之前讨论的资源调度层依旧有价值，但现在需要与新的 Workflow Engine 配合。

## **14.1 拆分 Daemon Runtime**

当前 `Runtime` 中同时包含：

```
store
revisions
paths
worker_launcher
workers
worker_limit
completions
vault_watcher
validated_vault
reminders
```

它还负责执行推进和 Worker 消息处理。

建议将 Runtime 分解为：

```
runtime/
├── engine/
│   ├── scheduler.rs
│   ├── run_manager.rs
│   ├── node_manager.rs
│   └── recovery.rs
├── workers/
│   ├── supervisor.rs
│   ├── process.rs
│   └── protocol.rs
├── resources/
│   ├── registry.rs
│   ├── budget.rs
│   └── leases.rs
├── events/
├── timers/
├── notifications/
└── workspace/
```

Daemon 主程序逐渐退化为 Composition Root，负责装配服务和平台适配器。

## **14.2 Resource Scheduler**

不同任务需要不同资源。

```
pub struct ResourceRequest {
    pub cpu_slots: u32,
    pub process_slots: u32,
    pub agent_slots: u32,

    pub required_capabilities: CapabilitySet,
    pub deadline: Instant,

    pub priority: ExecutionPriority,
}
```

例如：

| 节点类型            | 主要资源                |
| --------------- | ------------------- |
| Query           | 本地读取                |
| Pure Expression | CPU                 |
| Script          | Worker 进程、Sandbox   |
| Agent           | Provider、Token、时间预算 |
| HTTP Request    | 网络、请求频率             |
| Approval        | 持久化等待               |
| Wait            | 定时器，不占 Worker 槽     |

当前 1–4 个 Worker 槽解决了基础并发问题。

下一步应该让系统明确：

**等待用户审批的 Workflow 不需要占用一个执行资源，正在等待网络的节点也不应该阻塞无关的本地查询。**

需要注意，资源声明和资源强制限制仍然必须区分。仅仅在 `ResourceRequest` 中设置 CPU、网络或者内存限制，并不意味着底层已经实施这些限制。

# **十五、推荐的最终项目架构**

不建议现在一次性创建二三十个新 crate。

当前已有 17 个 workspace 成员，工程规模足够大。应该先在现有 crate 内建立清晰模块，只有在独立依赖、独立发布或独立测试边界确实成立时再拆成新 crate。

建议最终形成以下逻辑架构。

目标逻辑架构：模块可独立演进，但保持单机模块化应用的部署形态。

## **15.1 推荐的 Cargo Workspace**

```
mcbtodo/
├── apps/
│   ├── mcbtodo/
│   ├── mcbtodo-daemon/
│   └── mcbtodo-worker/
│
├── crates/
│   ├── domain/
│   ├── application/
│   ├── vault/
│   ├── query/
│   ├── context/
│   ├── workflow/
│   ├── runtime/
│   ├── execution/
│   ├── ports/
│   ├── platform/
│   ├── storage-sqlite/
│   ├── agent-codex/
│   ├── plugin/
│   ├── protocol/
│   ├── client/
│   └── tui/
│
├── examples/
├── tests/
├── docs/
├── distro/
└── xtask/
```

真正值得考虑新增的独立 crate 只有三个：

| Crate     | 理由                    |
| --------- | --------------------- |
| `query`   | 查询语义、索引接口与自定义视图       |
| `context` | 多实体关系、外部资源与上下文组装      |
| `runtime` | 将业务执行引擎从 Daemon 应用中提取 |

在实现初期，它们完全可以先作为现有 crate 的内部模块。

## **15.2 保持模块化单体**

我不建议采用微服务架构。

当前最合适的架构是：

```
Modular Monolith
    +
Daemon / Worker Process Isolation
    +
Optional External Providers
```

这是本地桌面/TUI 工具比较合理的部署形式。

内部模块可以有稳定端口，外部脚本与 Agent 可以具有进程隔离，但不代表每个业务域都需要独立 Server。

# **十六、需要改变的工程开发思路**

当前仓库在架构文档、Agent 工作流、发布验证、测试及故障恢复上已经投入了相当多工作。

文件树甚至存在：

```
docs/architecture-assessment.md
```

其规模约为 156 KB。

这并不意味着文档不重要，但需要防止工程演进变成持续的自我架构审查，而没有同步增加实际产品能力。

下一阶段建议采用 Vertical Slice（纵向功能切片）的开发方式。

例如不要这样开发：

```
先写完所有 Domain 类型
再写所有 Ports
再写所有 Runtime
最后开始做 TUI
```

而是：

```
独立任务创建
    ↓
Domain
    ↓
Application Command
    ↓
Vault Persistence
    ↓
Query
    ↓
TUI
    ↓
完整测试
```

完成后用户立刻拥有一项真正可以使用的新功能。

再继续下一项：

```
任务完成
    ↓
状态转换
    ↓
持久化
    ↓
Domain Event
    ↓
任务视图刷新
    ↓
Workflow Trigger
```

这会让架构在真实业务需求中自然演化，而不是先建立大量抽象，再寻找使用它们的理由。

# **十七、完整的实施路线**

以下是我建议的真实重构顺序。

0

1

2

3

4

5

6

7

8



## **Phase 0：固定现有基线**

任务：

- 固定当前 main commit 作为重构参考。
- 梳理 v1 Markdown schema。
- 梳理 CLI、MCP 和 Daemon Protocol。
- 建立真实 Vault fixture。
- 建立已有任务、工作流和提案的回归测试。
- 明确兼容与迁移策略。
- 记录当前性能基线。

验收标准：

- 现有测试与实际行为得到记录。
- 用户数据有备份及恢复路径。
- 旧工作流 revision 不会因新编译器而被静默改变。

## **Phase 1：重构任务领域**

任务：

- 建立 WorkItem 模型。
- 支持无 Project 的任务。
- 支持递归子任务。
- 统一 Task 和 WorkUnit 生命周期。
- 引入状态转换规则。
- 支持完成与重新打开。
- 统一估时、依赖、计划和 Evidence 关联。
- 设计 v1 到 v2 的迁移。

验收标准：

- 用户可以在不创建 Project 的情况下快速记录任务。
- 任意合理层级的子任务可以正常管理。
- 旧 Task、WorkUnit UUID 和引用得到保留。
- Workflow Binding 与 Evidence 不丢失。
- 不允许产生非法父子环或依赖环。

不建议直接删除 v1 数据。先提供兼容读取和迁移预览，再由显式迁移命令生成 v2 数据。

## **Phase 2：查询与待办产品化**

任务：

- Query AST。
- Filter、Sort、Group。
- Saved Views。
- 今日、逾期、Next、Waiting、Completed。
- 直接编辑。
- 批量操作。
- 搜索。
- 任务移动及恢复。

验收标准：

- 一般待办事项功能不依赖外部编辑器。
- 任意合法过滤器可用于 CLI 和 TUI。
- 不同视图使用同一个任务查询语义。
- 批量操作能够进行 revision 校验和冲突报告。

## **Phase 3：TUI 重构**

任务：

- Command Registry。
- Modal Keymap。
- Pane Workspace。
- List、Tree、Board、Inspector 组件。
- 日历首页。
- Task Workspace。
- Project Workspace。
- Quick Capture。
- Command Palette。
- Undo 入口。

验收标准：

- 常见任务可以在少量操作内创建、完成和修改。
- `Space` 菜单与所有真实快捷键保持同步。
- 不同面板拥有独立焦点与选择状态。
- Unicode、高对比度和窄终端测试通过。
- 不因后台查询而长时间阻塞输入。

## **Phase 4：时间管理**

任务：

- WorkSchedule。
- 独立 TimeBlock。
- Availability Query。
- 冲突检测。
- 基础自动时间安排。
- 周期规则及例外。
- 时间安排提案。

验收标准：

- 区分长期活动期、截止时间、计划日期和实际占用。
- 一个任务可以拥有多个独立时间块。
- 自动排程不会静默覆盖已有活动。
- Focus 时间能够关联任意适用任务。

## **Phase 5：Workflow Engine 2.0**

任务：

- Workflow AST / IR。
- Structured Value。
- Type System。
- Expression Engine。
- Node Registry。
- NodeInstance。
- Node-level Scheduling。
- Subworkflow。
- Wait。
- Join。
- 有界 ForEach。
- Retry 与错误策略。
- Effect Analysis。

验收标准：

- 一个查询节点能够输出任务列表。
- 可以对任务列表逐项执行操作。
- 可以安全暂停并在 Daemon 重启后恢复。
- 独立节点能够并行执行。
- 失败节点能够按正确策略处理。
- 对未知副作用不进行盲目重试。
- 旧工作流可以继续运行或显式迁移。

## **Phase 6：事件与资源调度**

任务：

- Domain Event。
- Durable Event Journal。
- Event Router。
- 通用 Trigger。
- Subscription。
- Resource Registry。
- Resource Lease。
- Budget Enforcement。
- Worker Supervisor。

验收标准：

- 完成、创建、更新等事件可以触发自动化。
- 同一个事件重复投递不会产生重复业务结果。
- 资源不足时正确排队。
- Wait 和 Approval 不占用执行 Worker。
- 事件循环能够被限制和诊断。

## **Phase 7：Context & Agent**

任务：

- EntityRef 与 Relation。
- Context Index。
- Context Provider。
- GitHub / Git / MCP 集成。
- Agent Job。
- Context Assembly。
- 统一 ChangeSet。
- Artifact 与 Evidence 管理。

验收标准：

- Agent 可以理解指定 Project 的任务、文件和相关记录。
- Agent 可以提出多操作变更。
- 所有变更遵守统一权限和 revision 约束。
- 用户可以审查实际变更差异。
- 无关 Vault 内容不会被默认发送给外部模型。

## **Phase 8：产品成熟度**

任务：

- 大型 Vault 测试。
- TUI 性能测试。
- 数据迁移验证。
- Linux 安装体验。
- macOS / Windows 实际平台验证。
- 逻辑同步协议。
- 插件文档与 SDK。
- 实际日用反馈。

不应该等到 Phase 8 才开始日常使用。Phase 2 和 Phase 3 完成以后，就应该开始让真实日用场景驱动后面的设计。

# **十八、下一阶段必须制定的硬指标**

我建议不要使用「完成架构重构」这种无法量化的 Goal。

可以先使用下面这些目标作为验收门槛。

| 指标            | 建议目标                       |
| ------------- | -------------------------- |
| 快速创建普通任务      | 不需要预先创建 Project            |
| 完成当前任务        | Normal Mode 下单键操作          |
| 常用视图切换        | 不超过三次按键                    |
| 常规任务修改        | 不需要外部编辑器                   |
| 支持任务层级        | 不再固定为 Task/WorkUnit 两层     |
| 测试 Vault 规模   | 至少 10,000 个 WorkItem       |
| 热索引常用查询       | P95 不超过 50ms               |
| 本地输入响应        | P95 不超过 50ms               |
| 常规 TUI 渲染     | 目标控制在 16.7ms 以内            |
| Workflow 节点类型 | 首批约 15–20 种真实可用节点          |
| 节点数据          | 支持类型化集合及 Record            |
| Workflow 恢复   | Wait、Approval、Attempt 重启测试 |
| 数据迁移          | 保留已有 UUID、引用和执行证据          |
| 安全性           | 不退化既有 fail-closed 语义       |

性能指标是建议的目标，不是当前已测得的数据。必须在明确硬件、数据集和测量方法的情况下建立 benchmark。

另外，至少建立五个端到端真实使用案例：

### **Case 1：普通个人待办**

```
快速捕获 → 安排日期 → 完成 → 查看历史
```

### **Case 2：大型科研项目**

```
创建项目 → 拆分任务 → 建立依赖
→ 安排时间 → 专注计时 → 关联实验产物
```

### **Case 3：每日自动规划**

```
每天08:00触发
→ 查询当前任务
→ 查询可用时间
→ 生成计划提案
→ 用户确认
→ 写入时间块
```

### **Case 4：研究工作流**

```
读取实验配置
→ 执行实验脚本
→ 校验结果
→ 生成报告
→ Agent 分析
→ 人工审核
→ 创建后续任务
```

### **Case 5：代码项目管理**

```
读取 GitHub Issue
→ 关联项目任务
→ 获取代码上下文
→ 生成实现计划
→ 记录执行证据
→ 更新任务状态
```

如果这些场景无法顺畅完成，那么无论项目拥有多少 Ports、Traits、Adapter 或测试文件，都不能说明它已经是成熟的效率管理工具。

# **十九、哪些地方应该重写，哪些应该保留？**

这是本次审查最终的重构决策表。

| 模块                  | 决策     | 主要理由                       |
| ------------------- | ------ | -------------------------- |
| Domain              | 大幅重构   | Task/WorkUnit 结构过于刚性       |
| Application         | 大幅拆分   | 业务用例与查询集中                  |
| Vault               | 渐进升级   | 原有一致性设计有价值                 |
| Query               | 重点新增   | 缺少统一任务查询抽象                 |
| Workflow Definition | 建立 v2  | 节点及数据表达能力有限                |
| Workflow Compiler   | 扩展重构   | 已有编译基础值得保留                 |
| Workflow Traversal  | 核心重构   | 固定拓扑遍历限制执行能力               |
| Run Store           | 扩展迁移   | 支持 NodeInstance 与多 Attempt |
| Daemon Runtime      | 大幅拆分   | 多种职责集中在 Runtime            |
| Worker Protocol     | 保留并扩展  | 进程隔离与执行安全基础                |
| Ports               | 保留     | 已经完成基础抽象                   |
| SQLite              | 保留     | 当前没有必要更换数据库                |
| Agent Adapter       | 保留并扩展  | Codex、Unix、Plugin 已有实现     |
| Agent Runtime       | 重点升级   | 需要 Job、Context、ChangeSet   |
| Proposal            | 提升为业务域 | 不应长期由 Client 主导            |
| Context Graph       | 新增     | 支撑项目知识和 Agent              |
| TUI State           | 大幅重构   | 需要 Workspace 和单向数据流        |
| TUI Theme           | 保留并升级  | 已有视觉 token 基础              |
| TUI Renderer        | 渐进重构   | 建立独立组件系统                   |
| Keymap              | 大幅重构   | 完整支持模式、序列和上下文              |
| Platform            | 保留     | 不应牺牲现有安全适配                 |
| CI / Tests          | 保留并扩展  | 是安全迁移的重要保障                 |

# **二十、最终建议**

现阶段，mcbtodo 最需要补充的是五个真正有价值的核心抽象：

**WorkItem**

消除固定任务层次，统一任务生命周期、依赖、时间和执行绑定。

**Query Engine**

让任务数据、过滤规则、排序分组和视图表现真正解耦。

**Typed Workflow IR**

让工作流具备结构化数据、节点扩展、组合控制流和持久化执行能力。

**Context Graph**

将任务、代码、文档、研究资料和执行证据建立语义关联。

**Command & Workspace System**

将 Helix 风格的模式、快捷键、面板、命令和业务操作统一起来。

我的优先级建议是：

**先将 mcbtodo 做成一个足够好用的待办与时间管理工具，再将它做成具有强大自动化能力的个人工作平台。**

不需要立刻追赶 n8n 所有节点，也不需要重新实现 CodeGraph 的代码分析引擎。你应该建立比单纯待办工具更强的工作模型，并让工作流、Agent 与外部工具围绕这个模型提供能力。

尤其下一轮开发，我建议暂时停止以新增平台 Adapter、完善插件协议、扩大架构文档为主要任务，集中解决：

```
WorkItem 2.0
    ↓
完整任务生命周期
    ↓
Query Engine
    ↓
TUI Workspace
    ↓
Workflow Engine 2.0
```

这才是当前项目最需要的关键路径。

本次审查读取了实际 GitHub 文件树、核心 Rust 源码、README 和相关竞品资料，但没有在本地构建项目、运行测试或实际启动 TUI，因此上述 UI 为目标设计原型，性能和运行时行为仍需要工程验证。本轮未修改仓库中的任何文件。