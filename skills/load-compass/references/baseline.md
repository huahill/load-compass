# LoadCompass · L0 离线基线

离线模式仅需单个原生 `lc` 二进制文件，无需 Python、k6、kubectl、集群凭据或 AI。合成演示直接生成统计和图表，不会启动 HTTP 服务。CLI 所有路径相对于调用时的当前目录。在线模式另见 [只读采集](collect.md)。

```sh
# 在 LoadCompass 仓库根目录运行，输出目录必须不存在
./target/release/lc demo --out /tmp/l0-demo
./target/release/lc observe \
  --config /path/to/config.json --data /path/to/export --out /tmp/l0-observation
cargo test
```

在 macOS 或 Linux 上，`lc` 和 `loadcompass` 提供完全一致的入口。命令在 PATH 中可用时可直接执行 `lc` 或 `loadcompass`。Skill 主入口为 `$load-compass`，另有短入口 `$lc`。配置示例见下文。

## 选择目标和数据

一次观测只覆盖同一环境、版本、容器和固定副本集合。镜像、资源限额或副本集合发生变化时分段分析。不要把不同集群的导出放在同一目录。使用只含所需指标的脱敏副本，保留相同的标签映射。不要在项目中保存真实输入或结果。

配置示例使用合成标识符。服务名、环境名和版本会进入报告。环境和版本由使用者确认，工具不能仅凭标签验证真实集群身份。Pod 名与容器名用于过滤，报告按配置顺序显示 P01、P02。CPU 和内存上限是每个所选容器的 limit，未知、无限制或各副本不同则省略对应字段。不可填入 request。

```json
{
  "service": "catalog",
  "environment": "lab",
  "revision": "v1",
  "namespace": "example",
  "container": "api",
  "pods": ["catalog-a", "catalog-b"],
  "cpu_limit_cores": 1,
  "memory_limit_mib": 512,
  "range": {"start": 1735689600, "end": 1735693140, "step_seconds": 60}
}
```

### Kubernetes 单次观测

删除整个 `range` 字段。输入目录需要 `metrics.json`，为 [Kubernetes Metrics API](https://kubernetes.io/docs/tasks/debug/debug-cluster/resource-metrics-pipeline/) 的 PodMetricsList。不能使用 kubectl top 文本。按命名空间、Pod 名和容器名匹配，排除 sidecar。每个 Pod 保留独立时间戳和 CPU 统计窗口。CPU 是窗口平均核数，内存是采样时工作集。仅展示各副本快照及占上限百分比。

### Prometheus 历史观测

保留 `range`。起止均为 UTC Unix 整秒，包含两个端点，步长为正整数秒。示例对应 60 个采样点。文件为 [query_range API](https://prometheus.io/docs/prometheus/latest/querying/api/#range-queries) 的成功响应，保留外层 status 和 data。至少一个文件含有效样本。

| 本地文件 | 数值含义 | 所需标签 |
| --- | --- | --- |
| cpu.json | 每容器 CPU 秒累计量先做 rate 得到核数 | namespace、pod、container |
| memory.json | 每容器内存工作集字节数 | namespace、pod、container |
| qps.json | 全服务每秒请求数，各副本计数器分别做 rate 后求和 | namespace、service |
| backlog.json | 全服务当前待处理任务数，去除多个采集者对同一队列的重复观测 | namespace、service |

例如下列为一条资源序列的最小导出。仅一个 Pod 有数据时，可报告该副本，另一副本和服务总量仍然未知。

```json
{"status":"success","data":{"resultType":"matrix","result":[
  {"metric":{"namespace":"example","pod":"catalog-a","container":"api"},
   "values":[[1735689600,"0.25"],[1735689660,"0.5"]]}
]}}
```

导出前限定集群、时间窗、抓取来源和工作负载，先消除重复采集。对每个资源指标，每个 Pod 只能有一条序列。业务指标只能有一条服务级序列。时间点须严格递增且对齐步长。标签不符、重复、越界、Prometheus 告警响应或负数会拒绝导入。缺口、null、字符串 NaN 和 ±Inf 均视为缺样，零是有效数据。query_range 的有效点数只反映返回结果，无法检测上游沿用旧样本的情况。

## 解读输出

- `summary.json` 为 schema 1，含运行编号、目标别名、时间范围、单位、各副本统计、服务聚合序列和缺测项。仅对同一时间所有指定副本都有值的资源求和。内存统一除以 1048576 得到 MiB。峰值取有效样本最大值，并列取最早时间。快照中的 peak 字段仅代表单次读数。
- P95 采用最近秩，取升序第 ceil(0.95 × N) 个有效时间点，少于 20 点省略。这里的 P95 指某个指标的时间分布，不能当作单次请求的延迟分位数。
- `report.html` 可离线打开。曲线按完整区间绘制，缺测不补零。报告不会写出原始标签、凭据或 Pod 名。真实结果依然可能包含敏感容量信息，按内部数据处理。
- L0 不会生成可承载用户数或 CPU、内存配额建议。要评估稳定容量还需业务成功率、延迟、任务完成量、排空时间和受控负载数据。
