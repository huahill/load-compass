# LoadCompass · 只读采集

`collect`（以及只读的 `traces`、`profile` 与 `discover` 可选反压遥测）均严格只读访问观测后端；`collect` 支持经可信 `--kubeconfig` + `kubectl` 查询集群，也支持经 `--telemetry-url` 直连任意环境（裸机/虚拟机/Docker）的 Prometheus。Kubernetes 客户端可能执行 kubeconfig 中的认证插件。不要读取、复制、上传凭据或输出 kubectl 原始响应。以下是合成示例，每个输出目录必须尚不存在。

## 当前资源

```sh
lc collect --kubeconfig "$LAB_CONFIG" --context lab --environment lab \
  --namespace shop --deployment catalog --container api \
  --out /tmp/catalog-snapshot
```

每次指定一个 kubeconfig，默认用该文件的当前 context。多 context 文件建议明确指定。环境别名只负责标注报告，不能验证集群身份。未安装全局短命令时，从 LoadCompass 仓库根目录使用 `./target/release/lc collect`。

- 未指定 Deployment 时只接受命名空间里恰好一个 Deployment。多容器必须指定容器名。仅支持带 matchLabels 的 Deployment。先用标签筛选，再按 Deployment、ReplicaSet、Pod 的控制器 UID 核对归属。只纳入未终止且处于 Running 的 Pod。
- 展示当前 Deployment 修订号、期望、就绪、可用副本数，以及指定容器模板的 request 和 limit。副本的上限占比根据实际 Pod 计算，要求同一资源的 limit 已配置且各副本一致。
- CPU 是各副本采样窗口的平均核数。内存是工作集。当前运行容器重启数及最近终止原因不代表完整事件历史。当前状态不能用来估算历史峰值。

## 历史观测

```sh
lc collect --kubeconfig "$LAB_CONFIG" --context lab --environment lab \
  --namespace shop --deployment catalog --container api \
  --days 7 --prom-namespace monitoring --out /tmp/catalog-7d
```

- `--days` 取 1 至 30。1 至 7 天每 5 分钟评估一次，8 至 30 天每 15 分钟一次，截止时间向下取整到最近的步长。CPU 为 5 分钟平均核数。采样峰值可能低于瞬时峰值。
- 与 L1 压测主窗对齐时，可改用短窗口模式 `--minutes <2..120>`（与 `--days` 互斥）及可选 `--step-seconds <5..300>`（默认 15 秒），使用至少 150 秒防抓取抖动的 `rate` 窗口，并自动启用后端诊断采集（`--days` 模式可通过 `--diagnostics` 显式开启），补充历史容器限额、CFS CPU 限流比例、Pod 网络丢包、主窗重启、宿主机节点 CPU（不落盘节点名与 IP）以及 Prometheus 可选能力探测（NGINX Ingress / Envoy、JVM/HikariCP 及 Go/Node.js/Python/Rust/.NET 运行时、多标准应用 HTTP 流量占比、MySQL/PostgreSQL、Redis、Kafka/RabbitMQ/RocketMQ、ES/MongoDB/Memcached，并支持 `--signal-profile <JSON>` 零代码扩展）。注意上游 cAdvisor 实际抓取间隔若为 60 秒，细步长查询仍可能沿用最近一次抓取样本。
- 默认只在业务命名空间发现监控服务。可用 `--prom-namespace` 指定另一个授权命名空间。按 Service 标签 `app.kubernetes.io/name=prometheus` 或 `app=prometheus`、`app=kube-prometheus-stack-prometheus` 发现唯一候选。多个候选或标签不同时用 `--prom-service` 明确选择可信服务。限带 selector、HTTP 9090 的非 ExternalName 服务。需要 Kubernetes API 可代理到根路径下的 Prometheus。其他地址、认证网关或无法使用代理时，请用 [离线导入](baseline.md)。
- 多集群 Prometheus 必须显式提供 `--cluster` 匹配实际 cluster 标签。没有可靠集群标签的共享数据源应先隔离查询范围，不能仅靠 namespace 推定集群。
- 依赖 kube-state-metrics 的 kube_pod_owner、kube_replicaset_owner、kube_pod_status_phase 和 kube_deployment_spec_replicas，及 cAdvisor 的 container_cpu_usage_seconds_total、container_memory_working_set_bytes。历史关联使用每个时间点的控制器名称与运行状态。历史期间同名重建的 Deployment 或跨版本发布需分段解读。
- 服务 CPU 和内存按时间点合计。副本数不匹配、运行状态未知、无运行副本或存在缺测时，总量保留缺口。不同时间的容器资源序列允许合并，重叠采集则停止。当前模板配置单独展示，不用当前 limit 计算历史占比。
- QPS 和队列积压为可选项。确认指标语义后可追加 `--service catalog --qps-counter http_requests_total --backlog-gauge jobs_pending`。指标必须有 namespace 和 service 标签。QPS 先按各序列求 5 分钟速率再求和，使用者需确认采集来源无重复。积压值要求已聚合为单条服务级序列。未提供业务指标时仅展示资源，缺失值不代表零。

## 所需权限及边界

| 场景 | 授权范围内的读取 |
| --- | --- |
| 两种模式 | 业务命名空间 apps/deployments 的 get，省略名称时使用 list |
| 当前资源 | apps/replicasets、核心 pods 和 metrics.k8s.io/pods 的 list |
| 历史查询 | 监控命名空间 services 的 get（明确指定服务）或 list（发现），以及 services/proxy 的 get |

只调用 kubectl get --raw。历史模式只经指定监控 Service 请求 Prometheus query_range，固定查询模板，不访问被测 HTTP 接口。services/proxy 的权限可能涵盖其他路径，按现有授权使用，禁止自动扩权。单次调用设超时，遇到不明确的目标、权限不足、缺少关键指标或查询警告时停止。不会回退到其他集群或用快照替代历史。

每次结果为本地 summary.json 和 report.html。不会保存 kubeconfig、原始对象、Pod 名、环境变量或自由格式标签。报告含 Deployment 名、版本和运行指标，仅在授权范围内使用。
