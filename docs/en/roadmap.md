# LoadCompass Roadmap & Stage Boundaries

**English** | [简体中文](../zh-CN/roadmap.md)

LoadCompass separates performance engineering into four explicit verification levels so teams never mistake read-only snapshots or mocked tests for production capacity guarantees.

| Level | Question Answered | Acceptance Criteria | Conclusion Boundary |
| --- | --- | --- | --- |
| **L0 · Observe** | Where are resources spent under current traffic? | Reports target, source, revision, sampling step, valid sample coverage, and gaps; distinguishes snapshots, history, and synthetic demos. | Cannot infer maximum capacity or scaling factors. |
| **L1 · Read-Only Load** | Which read-only queries stay healthy at a target rate? | Reviewed plan runs within hard budgets; proves actual arrival rate, business accuracy, latency breakdown, 6-layer resource status, stop guards, and regression comparability. | Covers only the tested read-only query mix. |
| **L2 · Isolated Writes** | Can writes and async jobs complete, drain, and clean up safely? | Verifies 6-domain isolation, pre-flight misrouting rejection, submit vs. terminal completion, graceful drain, automatic cleanup, and zero residue. | Capacity behind mocked dependencies cannot be extrapolated. |
| **L3 · Full-Chain** | Where is the bottleneck across real cooperating services? | Traverses `>= 2` real isolated services with end-to-end correlation, late-callback rejection, hop-level bottleneck attribution, retries/restarts tracking, drain, and zero residue. | Explicitly discloses remaining mocks and production environment differences. |

## Stage Upgrade Gates

- **L0 → L1**: Complete offline plan review first. Remote non-production execution requires explicit host authorization, budgets, and active error-rate + staleness stop guards.
- **L1 → L2**: Prove credentials, database, cache, queue, scheduler, and external calls are isolated/mocked/blocked, misrouting is rejected, and cleanup leaves zero residue.
- **L2 → L3**: Replace mocks with real isolated services step by step; verify missing-marker and late-callback rejection, consumer restarts, duplicate deliveries, and full-chain drain.
